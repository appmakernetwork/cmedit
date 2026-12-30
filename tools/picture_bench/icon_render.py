#!/usr/bin/env python3
"""One-core, fixed-width startup and export across the independently audited icon set."""
import argparse
import csv
import gzip
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from fixtures import HERE, ROOT
from format_bench import digest, environment, source_hash, summarize
from render import COLUMNS, errors, execute, host, timed, version
from svg_external import FONTS

ENGINES = ("current", "resvg", "librsvg")


def eligibility(row):
    if row["notes"] != "-":
        return row["notes"]
    if any(float(row[f"{engine}_{bg}"]) > 1 for engine in ENGINES[1:] for bg in ("white", "dark")):
        return "outside the 1% limit"
    return None


def artwork(tsv):
    inputs = {}
    with tsv.open(encoding="utf-8") as stream:
        for row in csv.DictReader(stream, delimiter="\t"):
            if row["set"] == "icons":
                inputs.setdefault(row["sha256"], row)
    if not inputs:
        raise ValueError("no icon results")
    return inputs


def preflight(path, expected, binaries):
    width, height = expected["width"], expected["height"]
    dims = ["-w", width, "-h", height]
    if width != "256" or not 0 < int(height) <= 2048:
        raise ValueError("expected the 256-pixel audit")
    commands = dict(current=[binaries["current"], "svg-icon", path.name, width, height],
                    resvg=[binaries["resvg"], *FONTS, "-w", width, path.name, "-c"],
                    librsvg=[binaries["librsvg"], *dims, path.name])
    row = dict(file=expected["file"], sha256=expected["sha256"], tools={})
    images = {}
    for name in ENGINES:
        images[name], row["tools"][name] = execute(commands[name], path.parent)
    for name in ENGINES[1:]:
        proof = errors(images["current"], images[name])
        for bg, key in (("white", "white"), ("black", "dark")):
            if proof.get(bg) != float(expected[f"{name}_{key}"]):
                raise ValueError(f"icon export differs from independent audit for {expected['file']}")
    return row, commands


def check(info, audit):
    inputs = artwork(audit)
    if info["runs"] < 2 or info["columns"] != COLUMNS or info["audit"] != digest(audit):
        raise ValueError("invalid icon measurements")
    tested = [k for k, v in inputs.items() if eligibility(v) is None]
    expected = tested[:info.get("limit")]
    if ([r["sha256"] for r in info["rows"]] != expected or not info["rows"]
            or info["excluded"] != {k:eligibility(v) for k,v in inputs.items() if eligibility(v)}):
        raise ValueError("missing or ineligible icon inputs")
    for item in info["rows"]:
        source = inputs[item["sha256"]]
        if item["file"] != source["file"] or list(item["tools"]) != list(ENGINES):
            raise ValueError("changed icon file or renderer")
        for result in item["tools"].values():
            samples = result["samples"]
            if (len(samples) != info["runs"] or any(len(r) != 3 or min(r) <= 0 for r in samples)
                    or summarize(samples) != result["median"] or len(result["rgba_sha256"]) != 64
                    or result["size"] != [int(source["width"]), int(source["height"])]
                    or len(result["sha256"]) != 64 or result["file_bytes"] <= 0):
                raise ValueError("changed samples in icon survey")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--audit", type=Path, required=True, help="256-pixel TSV from tools/svg_external.py")
    parser.add_argument("--output", type=Path, required=True, help="gzip-compressed JSON")
    parser.add_argument("--current", type=Path, default=ROOT/"target/release/examples/format_io")
    parser.add_argument("--runs", type=int, default=6)
    parser.add_argument("--limit", type=int, help="smoke test on the first few eligible icons")
    args = parser.parse_args()
    if args.runs < 2 or args.limit is not None and args.limit <= 0:
        parser.error("at least two runs and one icon required")
    inputs = artwork(args.audit)
    exes = dict(current=args.current.resolve(), resvg=Path(shutil.which("resvg")),
                librsvg=Path(shutil.which("rsvg-convert")))
    info = host()
    info.update(columns=COLUMNS, runs=args.runs, limit=args.limit, warmups=1, source=source_hash(ROOT),
                audit=digest(args.audit), binaries={k:digest(v) for k,v in exes.items()},
                scripts={p.name:digest(p) for p in (Path(__file__), HERE/"render.py", ROOT/"tools/svg_external.py",
                         ROOT/"tools/format_bench.py", ROOT/"tools/decoder_rss.c", ROOT/"examples/format_io.rs")},
                versions={k:version([v, "--version"]) for k,v in exes.items() if k != "current"},
                excluded={k:eligibility(v) for k,v in inputs.items() if eligibility(v)}, rows=[])
    with tempfile.TemporaryDirectory(prefix="icons-") as home:
        root = Path(home)
        helper = root/"measure"
        subprocess.run(["cc", "-O2", "-DFORMAT_TIMINGS", ROOT/"tools/decoder_rss.c", "-o", helper], check=True)
        env = environment(root)
        os.environ.clear()
        os.environ.update(env)
        folder = root/"icon"
        folder.mkdir()
        path = folder/"case.svg"
        for sha, source in inputs.items():
            if sha in info["excluded"]:
                continue
            original = Path("/usr/share/icons")/source["file"]
            if ".." in Path(source["file"]).parts or not original.is_relative_to("/usr/share/icons"):
                raise ValueError("unexpected icon path")
            shutil.copyfile(original, path)
            if digest(path) != sha:
                raise ValueError(f"changed icon {source['file']}")
            row, cmds = preflight(path, source, exes)
            index = len(info["rows"])
            timed(row, path, cmds, helper, args.runs, index)
            info["rows"].append(row)
            if (index+1) % 100 == 0:
                print(index+1, "icons", flush=True)
            if index+1 == args.limit:
                break
    check(info, args.audit)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    raw = json.dumps(info, separators=(",", ":")).encode()
    args.output.write_bytes(gzip.compress(raw, mtime=0))
    print(len(info["rows"]), "distinct timed,", len(info["excluded"]), "outside the visual gate")


if __name__ == "__main__":
    main()
