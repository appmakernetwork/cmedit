#!/usr/bin/env python3
"""Time SVG text only when the PNGs reproduce the independently scored rasters."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"picture_bench"))
from fixtures import HERE, ROOT
from format_bench import digest, source_hash
import render
from visual import pairs

ENGINES = ("before", "current", "resvg")


def inputs(visual):
    with visual.open(encoding="utf-8") as f:
        records = {r["name"]:r for r in csv.DictReader(f, delimiter="\t") if r["group"] == "pairs"}
    for _, name, width, height, data in pairs():
        item = records[name]
        if hashlib.sha256(data).hexdigest() != item["sha256"] or not all(
                item[e+"_ink"] == "1" for e in (*ENGINES, "firefox")):
            raise ValueError(f"different or blank label {name}")
        yield item, data, [width, height]


def check(report, visual):
    if report["runs"] != 12 or report["columns"] != render.COLUMNS or len(report["rows"]) != 80:
        raise ValueError("incomplete text benchmarks")
    for row, (item, _, size) in zip(report["rows"], inputs(visual), strict=True):
        if (row["id"] != item["name"] or row["sha256"] != item["sha256"]
                or set(row["tools"]) != set(ENGINES)):
            raise ValueError("wrong label")
        for name, info in row["tools"].items():
            values = info["samples"]
            if (info["rgba_sha256"] != item[name+"_rgba"] or len(info["sha256"]) != 64
                    or info["size"] != size or info["file_bytes"] <= 0
                    or len(values) != report["runs"] or any(len(v) != 3 or min(v) <= 0 for v in values)
                    or info["median"] != render.summarize(values)):
                raise ValueError(f"incorrect lettering measurements on {row['id']} in {name}")


def collect(before, current, visual, root, preflight):
    files = root/"drawings"
    files.mkdir()
    tools = render.binaries(before, current)
    helper = root/"measure"
    subprocess.run(["cc","-O2","-DFORMAT_TIMINGS",ROOT/"tools/decoder_rss.c","-o",helper],check=True)
    report = render.host()
    report.update(source=source_hash(ROOT), runs=12, warmups=1, columns=render.COLUMNS, rows=[],
                  binaries={k:digest(tools[k]) for k in ENGINES},
                  scripts={p.name:digest(p) for p in (Path(__file__), Path(__file__).with_name("visual.py"),
                           HERE/"render.py", ROOT/"tools/decoder_rss.c", ROOT/"tools/format_bench.py")})
    for index, (item, data, size) in enumerate(inputs(visual)):
        src = files/"label.svg"
        src.write_bytes(data)
        commands = render.commands(tools, src)
        row = dict(id=item["name"], sha256=digest(src), tools={})
        for name in ENGINES:
            _, info = render.execute(commands[name], files)
            if info["size"] != size or info["rgba_sha256"] != item[name+"_rgba"]:
                raise ValueError(f"different PNG pixels on {item['name']} in {name}")
            row["tools"][name] = info
        if not preflight:
            render.timed(row, src, commands, helper, report["runs"], index)
        report["rows"].append(row)
        if (index+1)%20 == 0:
            print(index+1, "lettering controls complete", flush=True)
    if not preflight:
        check(report, visual)
    return report


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--before", type=Path, required=True)
    p.add_argument("--current", type=Path, required=True)
    p.add_argument("--visual", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--preflight", action="store_true", help="check pictures without timing")
    args = p.parse_args()
    with tempfile.TemporaryDirectory(prefix="letters-") as folder:
        data = collect(args.before.resolve(), args.current.resolve(), args.visual, Path(folder), args.preflight)
    if not args.preflight:
        args.output.write_text(json.dumps(data, separators=(",", ":"))+"\n", encoding="utf-8")
