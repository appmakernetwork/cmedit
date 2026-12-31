#!/usr/bin/env python3
"""Time SVG file to complete PNG, after checking dimensions, pixels and warnings."""
import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tempfile

import numpy as np
from PIL import Image

from fixtures import DESKTOP, HERE, LABELS, ROOT, SUPPLEMENT, generate
from format_bench import BASE, build_pair, digest, environment, git, source_hash, summarize
from svg_external import different, flatten

RENDERERS = ("before", "current", "resvg", "librsvg")
WORKLOADS = LABELS | SUPPLEMENT
COLUMNS = ["wall_ns", "cpu_us", "peak_rss_kib"]
# The internal MSVG delegate can differ substantially. Check representative
# outputs separately. It is not part of the two-engine timing comparison.
AUDIT = ("chart", "curves", "vary", "linear", "radial", "blur", "shadow", "graph", "calculator", "joy")
CLOCK = re.compile(rb"wall_ns=(\d+) cpu_us=(\d+) peak_rss_kib=(\d+)\s*$")


def version(command):
    return subprocess.check_output(command, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                   text=True, timeout=10).splitlines()[0]


def binaries(before, current):
    return {"before": before, "current": current, "resvg": Path(shutil.which("resvg")),
            "librsvg": Path(shutil.which("rsvg-convert"))}


def host():
    cpus = sorted(os.sched_getaffinity(0))
    info = Path("/proc/cpuinfo").read_text()
    model = re.search(r"model name\s*:\s*(.+)", info)
    topology = Path("/sys/devices/system/cpu")
    siblings = [(topology/f"cpu{n}/topology/thread_siblings_list").read_text().strip() for n in cpus]
    return dict(cpu=model[1] if model else platform.machine(), cpus=cpus, siblings=siblings,
                platform=platform.platform(), rustc=version(["rustc", "--version"]),
                utc=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"))


def commands(exes, path):
    return dict(before=[exes["before"], "svg", path.name], current=[exes["current"], "svg", path.name],
                resvg=[exes["resvg"], path.name, "-c"], librsvg=[exes["librsvg"], path.name])


def read_frame(path):
    with Image.open(path) as image:
        if image.format != "PNG" or image.width*image.height > 4_000_000:
            raise ValueError("expected a bounded PNG")
        return image.convert("RGBA")


def errors(actual, ref):
    if actual.size != ref.size:
        return {"wrong_size": list(actual.size)}
    fields = {}
    for name, level in (("white", 255), ("black", 0)):
        a, b = flatten(actual, level), flatten(ref, level)
        fields[name] = float(different(a, b))
        fields[f"{name}_mae"] = round(float(np.abs(a-b).mean()), 5)
    return fields


def passes(record):
    return bool(record) and all(0 <= record.get(key, 101) <= 1 for key in ("white", "black"))


def check_comparison(record, actual, reference):
    if actual != reference:
        if record != {"wrong_size": actual}:
            raise ValueError("missing dimension mismatch")
        return
    if not all(0 <= record.get(bg, 101) <= 100 and 0 <= record.get(bg+"_mae", 256) <= 255
               for bg in ("white", "black")):
        raise ValueError("incomplete comparison on white and black")


def execute(cmd, folder, helper=None, expected=None):
    """A fresh child and a fresh home. Hashing and loading the output happen after wait4."""
    with tempfile.TemporaryDirectory(dir=folder.parent) as home:
        cwd = Path(home)
        env = environment(cwd)
        answer = cwd/"out.png"
        with answer.open("wb") as out:
            result = subprocess.run([helper, *cmd] if helper else cmd, cwd=folder, env=env, stdout=out,
                                    stdin=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=30)
        if result.returncode != 0:
            raise ValueError(f"exit {result.returncode}: {result.stderr[-250:].decode(errors='replace').strip()}")
        checksum = digest(answer)
        if helper:
            if checksum != expected:
                raise ValueError(f"unstable PNG from {cmd[0]} for {cmd[1:]}")
            match = CLOCK.search(result.stderr)
            if not match:
                raise ValueError("missing wait4 counters")
            return list(map(int, match.groups()))
        image = read_frame(answer)
        return image, dict(file_bytes=answer.stat().st_size, sha256=checksum, size=list(image.size),
                           rgba_sha256=hashlib.sha256(image.tobytes()).hexdigest(), samples=[])


def preflight(key, path, cmds, audit):
    row = dict(id=key, label=WORKLOADS[key], file=path.name, installed=DESKTOP.get(key), sha256=digest(path),
               bytes=path.stat().st_size, tools={}, comparisons={})
    images = {}
    for name, cmd in cmds.items():
        try:
            images[name], row["tools"][name] = execute(cmd, path.parent)
        except ValueError as e:
            if name != "before" or "incomplete render" not in str(e):
                raise
            row["before_incomplete"] = str(e)
    for name in ("before", "current"):
        if name in images:
            row["comparisons"][name] = {ref: errors(images[name], images[ref])
                                        for ref in ("resvg", "librsvg")}
    row["between"] = errors(images["resvg"], images["librsvg"])
    if audit and key in AUDIT:
        try:
            image, _ = execute(["magick", path.name, "png:-"], path.parent)
            row["magick"] = {ref: errors(image, images[ref]) for ref in ("resvg", "librsvg")}
        except (ValueError, OSError, subprocess.TimeoutExpired) as exc:
            row["magick"] = {"error": str(exc).splitlines()[0][:160]}
    return row


def timed(row, path, cmds, helper, runs, index):
    labels = list(row["tools"])
    for rep in range(runs):
        first = (rep+index) % len(labels)
        for name in labels[first:]+labels[:first]:
            out = row["tools"][name]
            out["samples"].append(execute(cmds[name], path.parent, helper, out["sha256"]))
    for out in row["tools"].values():
        if runs:
            out["median"] = summarize(out["samples"])
    if digest(path) != row["sha256"]:
        raise ValueError(f"modified SVG input {path.name}")


def check(report):
    runs = report["runs"]
    if runs < 2 or report["columns"] != COLUMNS or not report["rows"]:
        raise ValueError("missing SVG trials")
    found = set()
    for row in report["rows"]:
        if row["id"] in found or row["label"] != WORKLOADS[row["id"]]:
            raise ValueError("duplicate or unknown workload")
        found.add(row["id"])
        labels = set(RENDERERS)
        if "before_incomplete" in row:
            if "incomplete render" not in row["before_incomplete"]:
                raise ValueError("unexplained missing baseline")
            labels.remove("before")
        if set(row["tools"]) != labels or set(row["comparisons"]) != labels & {"current", "before"}:
            raise ValueError("missing renderer")
        for name, tool in row["tools"].items():
            data = tool["samples"]
            if (len(data) != runs or any(len(x) != 3 or min(x) <= 0 for x in data)
                    or tool["median"] != summarize(data) or len(tool["rgba_sha256"]) != 64
                    or len(tool["sha256"]) != 64 or tool["file_bytes"] <= 0
                    or len(tool["size"]) != 2 or min(tool["size"]) <= 0):
                raise ValueError(f"invalid {name} measurements for {row['id']}")
        check_comparison(row["between"], row["tools"]["resvg"]["size"], row["tools"]["librsvg"]["size"])
        for name, refs in row["comparisons"].items():
            if name not in labels or set(refs) != {"resvg", "librsvg"}:
                raise ValueError("missing SVG reference")
            for ref, measurement in refs.items():
                check_comparison(measurement, row["tools"][name]["size"], row["tools"][ref]["size"])


def run(info, helper, exes, files, runs, audit, baseline):
    info.update(runs=runs, columns=COLUMNS, warmups=1, baseline=baseline,
                source=source_hash(ROOT), binaries={k: digest(p) for k, p in exes.items()},
                scripts={p.name:digest(p) for p in (Path(__file__), HERE/"fixtures.py",
                        ROOT/"tools/decoder_rss.c", ROOT/"tools/format_bench.py", ROOT/"tools/format_fixtures.py",
                        ROOT/"tools/svg_external.py", ROOT/"examples/format_io.rs")},
                versions=dict(resvg=version(["resvg", "--version"]),
                              librsvg=version(["rsvg-convert", "--version"])),
                rows=[])
    if "graph" in files:
        info["versions"]["dot"] = version(["dot", "-V"])
    if audit:
        info["versions"]["magick"] = version(["magick", "-version"])
        info["binaries"]["magick"] = digest(Path(shutil.which("magick")))
    for index, (key, path) in enumerate(files.items()):
        cmds = commands(exes, path)
        row = preflight(key, path, cmds, audit)
        timed(row, path, cmds, helper, runs, index)
        info["rows"].append(row)
        quality = all(map(passes, row["comparisons"]["current"].values()))
        print(index+1, key, "checked" if quality else "difference", *(
            f"{k} {v['median']['wall_ms']:.2f}" for k, v in row["tools"].items() if runs), flush=True)
    if runs:
        check(info)
    return info


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--runs", type=int, default=12)
    parser.add_argument("--preflight", action="store_true")
    parser.add_argument("--magick", action="store_true", help="also audit ten ImageMagick outputs")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--only", nargs="+", choices=WORKLOADS)
    group.add_argument("--effects", action="store_true", help="run just the supplemental filter cases")
    parser.add_argument("--share", type=Path, default=Path("/usr/share"))
    parser.add_argument("--before", type=Path, help="prebuilt optimized examples/format_io from --baseline")
    parser.add_argument("--current", type=Path, help="prebuilt optimized examples/format_io for this tree")
    parser.add_argument("--baseline", default=BASE)
    args = parser.parse_args()
    if args.runs < 2 or bool(args.before) != bool(args.current):
        parser.error("use at least two rounds and supply both binaries or neither")
    with tempfile.TemporaryDirectory(prefix="svg-") as home:
        root = Path(home)
        if args.before:
            exes = binaries(args.before.resolve(), args.current.resolve())
            baseline = args.baseline
        else:
            baseline = git("rev-parse", args.baseline)
            builds = build_pair(root, baseline)
            exes = binaries(*(builds[k]/"examples/format_io" for k in ("before", "current")))
        helper = root/"measure"
        subprocess.run(["cc", "-O2", "-DFORMAT_TIMINGS", ROOT/"tools/decoder_rss.c", "-o", helper], check=True)
        folder = root/"documents"
        folder.mkdir()
        info = host()
        isolated = environment(root)
        os.environ.clear()
        os.environ.update(isolated)
        files = generate(folder, SUPPLEMENT if args.effects else args.only, args.share)
        report = run(info, helper, exes, files, 0 if args.preflight else args.runs, args.magick, baseline)
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(report, indent=2)+"\n", encoding="utf-8")


if __name__ == "__main__":
    main()
