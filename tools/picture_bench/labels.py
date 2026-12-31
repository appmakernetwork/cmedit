#!/usr/bin/env python3
"""Open the same SVG labels from two releases, then verify capped PTY and SSH output.

Each frame must equal an uncapped full-font svgcheck rendering, including every
transparent pixel. Time only identical complete graphics. Use a single idle CPU.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from fixtures import HERE, ROOT
import budget
from format_bench import digest, environment, source_hash
from render import host
import image_open
import ssh_link
import terminal

SANS = "Noto Sans CJK JP"
SERIF = "Noto Serif CJK JP"
FONT_DIR = Path("/usr/share/fonts/opentype/noto")
FONTS = ("NotoSansCJK-Regular.ttc", "NotoSerifCJK-Regular.ttc", "NotoSansCJK-Bold.ttc")
LABELS = {
    "latin": ("DejaVu Sans", "Vault 038"),
    "child": (SANS, "<tspan font-family='DejaVu Serif'>Normal</tspan>"),
    "sans": (SANS, "東京の街"),
    "serif": (SERIF, "東京の街"),
    "mixed": (SANS, f"東京<tspan font-family='{SERIF}'>中文</tspan>"),
    "weights": (SANS, "東京<tspan font-weight='bold'>中文</tspan>"),
    "aliases": (SANS, "東<tspan font-family='Noto Sans JP'>京</tspan>の街"),
    "entities": (SANS, "&#x6771;&#20140;の街"),
}
CYCLE = ("sans", "serif", "weights", "mixed", "grid")
LIMIT = 40


def drawings():
    for name, (family, words) in LABELS.items():
        yield name, (f'<svg xmlns="http://www.w3.org/2000/svg" width="360" height="80">'
                     f'<text x="10" y="53" font-size="38px" font-family="{family}">'
                     f'{words}</text></svg>')
    yield "grid", grid(SANS, False, 0x4e00, 512)


def grid(family, bold, first, count):
    """Arrange up to 512 consecutive ideographs in a fitted editor view."""
    weight = "font-weight='bold' " if bold else ""
    rows = "".join(f"<text x='2' y='{i*28+25}'>" +
                   "".join(chr(first+j) for j in range(32*i, min(count, 32*i+32))) + "</text>"
                   for i in range((count+31)//32))
    return (f"<svg xmlns='http://www.w3.org/2000/svg' width='900' height='450' "
            f"font-size='27px' {weight}font-family='{family}'>{rows}</svg>")


def adapter(folder):
    path = folder / "examples/svgcheck"
    return path if path.is_file() else folder / "svgcheck"


def expected(source, checkers):
    frames = [terminal.viewport(exe, source) for exe in checkers]
    if (frames[0].size != frames[1].size or not frames[0].getbbox()
            or frames[0].tobytes() != frames[1].tobytes()):
        raise ValueError(f"different or empty uncapped controls for {source.name}")
    return hashlib.sha256(frames[0].tobytes()).hexdigest()


def check(report):
    if (report["limit_mib"] != LIMIT or report["runs"] < 2 or report["repeats"] < 1
            or tuple(report["memory_columns_kib"]) != budget.MEMORY or report["warmups"] != 1
            or tuple(report["columns"]) != terminal.COLUMNS
            or [r["id"] for r in report["rows"]] != [k for k, _ in drawings()]):
        raise ValueError("incomplete label experiment")
    hashes = {}
    for row in report["rows"]:
        hashes[row["id"]] = row["rgba"]
        if row["silent"]["rows"] < 2 or row["silent"]["blocks"] < 10:
            raise ValueError("missing fallback on a terminal ignoring every probe")
        if len(row["rgba"]) != 64 or set(row["tools"]) != {"before", "current", "capped", *report["links"]}:
            raise ValueError("missing label control")
        for name, record in row["tools"].items():
            data = record["samples"]
            if (record["first"]["rgba_sha256"] != row["rgba"] or len(data) != report["runs"]
                    or terminal.summary(data) != record["median"]
                    or any(len(t) != len(terminal.COLUMNS) or min(t[:4]) <= 0 for t in data)
                    or name not in ("before", "current") and max(t[1] for t in data) > LIMIT):
                raise ValueError(f"invalid {name} samples for {row['id']}")
    if hashes["entities"] != hashes["sans"] or hashes["aliases"] != hashes["sans"]:
        raise ValueError("literal, character reference and family aliases must agree")
    if hashes["serif"] == hashes["sans"] or hashes["mixed"] == hashes["weights"]:
        raise ValueError("font substitution invalidates the large-font comparison")
    cycle = report["cycle"]
    if cycle["limit_mib"] != LIMIT or tuple(r["id"] for r in cycle["rows"]) != CYCLE * report["repeats"]:
        raise ValueError("incomplete open/close series")
    snapshots = [cycle["initial"]]
    for row in cycle["rows"]:
        if row["rgba"] != hashes[row["id"]]:
            raise ValueError("bad capped reopen")
        snapshots.extend((row["opened"], row["closed"]))
    for snapshot in snapshots:
        if (len(snapshot) != 4 or min(snapshot) <= 0 or max(snapshot) > LIMIT*1024
                or snapshot[0] < snapshot[1]):
            raise ValueError("bad capped process measurement")


def run(args, temp):
    builds = [args.before.resolve(), args.current.resolve()]
    programs = [folder/"cmedit" for folder in builds]
    checkers = list(map(adapter, builds))
    data = host()
    data.update(runs=args.runs, warmups=1, repeats=args.repeats, limit_mib=LIMIT,
                columns=terminal.COLUMNS, memory_columns_kib=budget.MEMORY, source=source_hash(ROOT),
                editors=list(map(digest, programs)), adapters=list(map(digest, checkers)),
                scripts={p.name:digest(p) for p in [Path(__file__), HERE/"limited.c", HERE/"budget.py",
                         HERE/"terminal.py", HERE/"ssh_link.py", ROOT/"tools/image_open.py",
                         ROOT/"tools/pty_session.py", ROOT/"tools/decoder_rss.c"]},
                fonts={name:digest(FONT_DIR/name) for name in FONTS}, rows=[])
    uncapped, capped = temp/"measure", temp/"limited"
    subprocess.run(["cc", "-O2", "-DFORMAT_TIMINGS", ROOT/"tools/decoder_rss.c", "-o", uncapped], check=True)
    subprocess.run(["cc", "-O2", HERE/"limited.c", "-o", capped], check=True)
    isolated = environment(temp)
    os.environ.clear()
    os.environ.update(isolated)
    links = {}
    if args.ssh:
        data.update(mbps=10, rtt_ms=40, ssh={k:digest(Path(shutil.which(v))) for k,v in
                    (("ssh", "ssh"), ("sshd", ssh_link.SSHD), ("bwrap", "bwrap"))})
        links = {k:ssh_link.Link(temp/k, data["mbps"], data["rtt_ms"], k == "ssh-c")
                 for k in ("ssh", "ssh-c")}
    sources, controls = {}, {}
    for i, (key, contents) in enumerate(drawings()):
        path = sources[key] = temp/(key+".svg")
        path.write_text(contents, encoding="utf-8")
        controls[key] = expected(path, checkers)
        row = dict(id=key, input=digest(path), rgba=controls[key], tools={})
        # Keep failures and wrong images out of timings. Record the older
        # release's outcome under the limit separately, once per drawing.
        try:
            _, picture = image_open.sample(programs[0], [], path, "zlib", True, capped)
            row["before_capped"] = "match" if picture["rgba_sha256"] == controls[key] else "different"
        except (ValueError, RuntimeError) as e:
            row["before_capped"] = str(e).split(", tail")[0][:100]
        _, row["silent"] = image_open.sample(programs[1], [], path, "cells", True, capped)
        pair = [(name, exe, [], "zlib", True) for name, exe in zip(("before", "current"), programs)]
        terminal.exercise(row, path, pair, uncapped, args.runs, i, 0, None)
        for name, link in [("capped", None), *links.items()]:
            terminal.exercise(row, path, [(name, programs[1], [], "zlib", True)], capped, args.runs, i, 0, link)
        data["rows"].append(row)
        print(key, row["before_capped"], *(f"{name} {item['median']['display_ms']:.2f} ms "
              f"{item['median']['peak_mib']:.2f} MiB" for name, item in row["tools"].items()), flush=True)
    data["links"] = {name:link.negotiated for name, link in links.items()}
    data["cycle"] = budget.cycles(programs[1], LIMIT, sources, controls, args.repeats, CYCLE)
    check(data)
    return data


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--before", type=Path, required=True, help="baseline target/release directory")
    p.add_argument("--current", type=Path, default=ROOT/"target/release")
    p.add_argument("--runs", type=int, default=12)
    p.add_argument("--repeats", type=int, default=5)
    p.add_argument("--ssh", action="store_true")
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    if args.runs < 2 or args.repeats < 1:
        p.error("use two or more timed rounds and at least one close cycle")
    with tempfile.TemporaryDirectory(prefix="labels-") as folder:
        report = run(args, Path(folder))
    args.output.write_text(json.dumps(report, separators=(",", ":"))+"\n", encoding="utf-8")
