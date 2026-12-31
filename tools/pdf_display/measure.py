"""Serial, paired whole-process and terminal PDF measurements on Linux."""

import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import image_open
import pty_session as pty
from format_bench import digest, environment, source_hash
from picture_bench.ssh_link import Link

S = Path(os.environ["S"])
BIN = S / "bin"
EDITORS = ("before", "current")
FRAME = (120, 40)
SSH_CASES = (
    "text",
    "embedded-text",
    "mime-spec",
    "scan",
    "inset",
    "spread",
    "noto-serif",
    "noto-both",
)
COUNTERS = re.compile(rb"wall_ns=(\d+) cpu_us=(\d+) peak_rss_kib=(\d+)")


def counters(data):
    match = COUNTERS.search(data)
    if not match:
        raise ValueError("missing child accounting")
    ns, us, kib = map(int, match.groups())
    return [ns / 1e6, us / 1000, kib / 1024]


def open_page(path, build, capped=False, grid=FRAME, link=None):
    with tempfile.TemporaryDirectory() as folder:
        home = Path(folder)
        # The local PTY and the SSH sandbox set different XDG roots.
        config = home / ("config" if link else ".config") / "cmedit"
        config.mkdir(parents=True)
        (config / "config").write_text("pdf-view = page\npdf-fit = page\n")
        local = home / path.name
        shutil.copyfile(path, local)
        measure = BIN / ("limited" if capped else "meter")
        args = [str(BIN / build), path.name]
        if link:
            start, child = link.start(folder, measure, args)
        else:
            pty.BINARY = str(measure)
            start = time.perf_counter_ns()
            child = pty.Session(folder, args, cols=grid[0], rows=grid[1], cell=(8, 16))
        try:
            info = {}
            end, data = image_open.receive(child, True, True, True, info)
            child.send(pty.CTRL_Q)
            if not child.wait_exit(6) or child.status != 0:
                raise ValueError("unclean exit")
            _, cpu, rss = counters(data + child.received)
            picture = image_open.verify(data, True, True)
            if digest(local) != digest(path):
                raise ValueError("PDF changed")
            return [picture["width"], picture["height"], picture["rgba_sha256"]], [
                (end - start) / 1e6,
                cpu,
                rss,
                info["frame_bytes"],
            ]
        finally:
            child.close()


def raster(path, build):
    with tempfile.TemporaryDirectory() as folder:
        home = Path(folder)
        if build == "poppler":
            cmd = [
                "pdftoppm",
                "-f",
                "1",
                "-l",
                "1",
                "-singlefile",
                "-cropbox",
                "-r",
                "144",
                str(path),
            ]
        else:
            cmd = [BIN / (build + "-ppm"), path]
        out = home / "page.ppm"
        with out.open("wb") as dest:
            proc = subprocess.run(
                [BIN / "meter", *cmd],
                cwd=home,
                env=environment(home),
                stdin=subprocess.DEVNULL,
                stdout=dest,
                stderr=subprocess.PIPE,
                timeout=30,
                check=True,
            )
        return (
            out.read_bytes(),
            counters(proc.stderr),
            COUNTERS.sub(b"", proc.stderr).decode(errors="replace").strip()[:512],
        )


def parse_ppm(data):
    with Image.open(io.BytesIO(data)) as pic:
        if (
            pic.mode != "RGB"
            or pic.format != "PPM"
            or not any(a != b for a, b in pic.getextrema())
        ):
            raise ValueError("blank or invalid PPM")
        return np.array(pic)


def preflight(path):
    frames = {b: open_page(path, b)[0] for b in EDITORS}
    if frames["before"] != frames["current"]:
        raise ValueError(f"terminal pixels differ for {path.name}")
    hashes, notes, images = {}, {}, {}
    for b in (*EDITORS, "poppler"):
        data, _, warnings = raster(path, b)
        hashes[b] = hashlib.sha256(data).hexdigest()
        if warnings:
            notes[b] = warnings
        images[b] = parse_ppm(data)
    if hashes["before"] != hashes["current"]:
        raise ValueError(f"page raster differs for {path.name}")
    left, right = images["current"], images["poppler"]
    comparison = dict(sizes=[a.shape[:2][::-1] for a in (left, right)])
    if left.shape == right.shape:
        error = np.abs(left.astype(np.int16) - right)
        comparison.update(
            mean_abs_channel=float(error.mean()),
            different_pct=float((error.max(axis=2) > 38).mean() * 100),
        )
    return dict(frame=frames["before"], ppm=hashes, notes=notes, comparison=comparison)


def capped(path, build, grid, expected, link=None):
    try:
        result, _ = open_page(path, build, True, grid, link)
    except (ValueError, RuntimeError, OSError) as e:
        return str(e).split(", tail")[0][:80]
    return "match" if result == expected else "different"


def zoom(path, build, limit):
    # Use the editor's normal automatic page choice. A blank initial page
    # or zoom is a failure even if the child survives and resets correctly.
    with tempfile.TemporaryDirectory() as folder:
        src = Path(folder) / path.name
        shutil.copyfile(path, src)
        pty.BINARY = str(BIN / ("limited" if limit else "meter"))
        child = pty.Session(
            folder, [str(BIN / build), src.name], cols=120, rows=40, cell=(8, 16)
        )
        frames = []
        try:
            for cmd in [b"", b"+", b"+", b"0"]:
                if cmd:
                    child.send(cmd)
                _, data = image_open.receive(child, True, True, True)
                try:
                    frames.append(image_open.verify(data, True, True)["rgba_sha256"])
                except ValueError as exc:
                    if str(exc) != "empty image":
                        raise
                    frames.append("empty")
            child.send(pty.CTRL_Q)
            if (
                not child.wait_exit(6)
                or child.status != 0
                or digest(path) != digest(src)
            ):
                raise ValueError("zoom session failed")
            return frames
        finally:
            child.close()


def interactions(cases):
    checks = {}
    for key in (
        "noto-serif",
        "noto-both",
        "scan",
        "inset",
        "spread",
        "mime-spec",
        "cups-en",
        "embedded-text",
    ):
        if key not in cases:
            continue
        path = S / "docs" / (key + ".pdf")
        record = {b: zoom(path, b, False) for b in EDITORS}
        record["capped"] = zoom(path, "current", True)
        current = record["current"]
        if (
            "empty" in current
            or current != record["capped"]
            or current[0] != current[-1]
            or current[0] != cases[key]["frame"][2]
            or any(
                a != "empty" and a != b
                for a, b in zip(record["before"], current, strict=True)
            )
        ):
            raise ValueError(f"changed zoom result for {key}")
        checks[key] = record
    return checks


def limits(cases):
    checks = {}
    for key, info in cases.items():
        path = S / "docs" / (key + ".pdf")
        grids = [FRAME]
        if key == "noto-serif":
            grids.extend([(80, 24), (96, 30)])
        for grid in grids:
            expected = (
                info["frame"]
                if grid == FRAME
                else open_page(path, "before", grid=grid)[0]
            )
            name = f"{key} {grid[0]}x{grid[1]}"
            checks[name] = {
                b: [capped(path, b, grid, expected) for _ in range(3)] for b in EDITORS
            }
    return checks


def timings(cases, mode, rounds, link=None):
    names = [k for k in cases if not link or k in SSH_CASES]
    tools = (*EDITORS, "poppler") if mode == "ppm" else EDITORS
    metrics = {k: {b: [] for b in tools} for k in names}
    for j in range(rounds):
        first = j % len(names)
        for key in names[first:] + names[:first]:
            path = S / "docs" / (key + ".pdf")
            record = cases[key]
            if digest(path) != record["input_sha256"]:
                raise ValueError("fixture changed")
            shift = (j + names.index(key)) % len(tools)
            for b in tools[shift:] + tools[:shift]:
                if mode == "ppm":
                    data, sample, _ = raster(path, b)
                    if hashlib.sha256(data).hexdigest() != record["ppm"][b]:
                        raise ValueError(f"{b} PPM changed for {key}")
                else:
                    picture, sample = open_page(path, b, link=link)
                    if picture != record["frame"]:
                        raise ValueError(f"{b} frame changed for {key}")
                metrics[key][b].append(sample)
        print(mode, j + 1, "of", rounds, flush=True)
    return metrics


def store(root, name, data):
    raw = json.dumps(
        data, sort_keys=True, ensure_ascii=False, separators=(",", ":")
    ).encode()
    (root / f"{name}.json.gz").write_bytes(gzip.compress(raw, mtime=0))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--cpus", default="2,3,4,5")
    parser.add_argument("--rounds", type=int, default=12)
    parser.add_argument("--ssh-rounds", type=int, default=0)
    args = parser.parse_args()
    cpus = list(map(int, args.cpus.split(",")))
    if (
        not set(cpus).issubset(os.sched_getaffinity(0))
        or len(set(cpus)) != 4
        or args.rounds < 1
        or args.ssh_rounds < 0
    ):
        parser.error("choose four available logical CPUs and positive rounds")
    root = args.output
    cases = json.loads((S / "inputs.json").read_text())
    hardware = next(
        line.split(":", 1)[1].strip()
        for line in Path("/proc/cpuinfo").read_text().splitlines()
        if line.startswith("model name")
    )
    programs = [*EDITORS, "before-ppm", "current-ppm", "meter", "limited"]
    meta = dict(
        baseline="b67ebbaf40eb3278d277ed06481765ddcec4654b",
        sources={"before": source_hash(S / "base"), "current": source_hash(Path.cwd())},
        scripts={
            f.name: digest(f)
            for f in Path(__file__).parent.glob("*")
            if f.suffix in (".rs", ".py", ".sh")
        },
        fonts={
            p.name: digest(p)
            for p in [
                Path("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
                *Path("/usr/share/fonts/opentype/noto").glob("Noto*CJK-Regular.ttc"),
            ]
        },
        cpu=hardware,
        system=platform.platform(),
        cpus=cpus,
        rounds=args.rounds,
        versions={
            tool: subprocess.check_output(
                cmd, text=True, stderr=subprocess.STDOUT
            ).splitlines()[0]
            for tool, cmd in {
                "rustc": ["rustc", "-Vv"],
                "poppler": ["pdftoppm", "-v"],
                "python": [sys.executable, "--version"],
            }.items()
        },
        binaries={b: digest(BIN / b) for b in programs},
        columns=["wall_ms", "cpu_ms", "peak_rss_mib", "terminal_bytes_if_applicable"],
    )
    os.sched_setaffinity(0, [cpus[0]])
    for key, info in cases.items():
        info.update(preflight(S / "docs" / (key + ".pdf")))
        print("matched", key, info["frame"][:2], flush=True)
    (root / "inputs.json").write_text(
        json.dumps(dict(meta=meta, inputs=cases), indent=2) + "\n"
    )
    for group in (cpus[:1], cpus):
        os.sched_setaffinity(0, group)
        print("CPU", group, flush=True)
        for mode in ("pty", "ppm"):
            store(root, f"{mode}-{len(group)}", timings(cases, mode, args.rounds))
        checks = limits(cases)
        store(root, f"limits-{len(group)}", checks)
        bad = [
            key for key, v in checks.items() if any(x != "match" for x in v["current"])
        ]
        print("40 MiB mismatches", bad, flush=True)
    store(root, "zoom", interactions(cases))
    if args.ssh_rounds:
        with tempfile.TemporaryDirectory() as d:
            link = Link(Path(d) / "keys", 10, 40)
            metrics = timings(cases, "ssh", args.ssh_rounds, link)
            checks = {
                key: capped(
                    S / "docs" / (key + ".pdf"),
                    "current",
                    FRAME,
                    cases[key]["frame"],
                    link,
                )
                for key in metrics
            }
            store(
                root,
                "ssh",
                dict(
                    rounds=args.ssh_rounds,
                    transport=link.negotiated,
                    mbps=link.mbps,
                    rtt=link.rtt,
                    samples=metrics,
                    capped=checks,
                ),
            )


if __name__ == "__main__":
    main()
