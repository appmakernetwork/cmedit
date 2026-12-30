#!/usr/bin/env python3
"""Rebuild both releases and collect comparable pictures in isolated working directories."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from fixtures import HERE, ROOT
import format_bench
from format_bench import BASE, PHOTO, build_pair, environment
from format_fixtures import rasters

STAGES = ("svg", "native", "terminal", "ssh", "ssh-c", "ssh-one", "ssh-c-one",
          "pressure", "retention", "png", "audit", "icons", "raster")
RASTERS = ("jpeg", "progressive", "png", "png-large", "png-ui", "png-noise", "jpeg-large")
SSH_SVGS = ("calculator", "chart", "curves", "graph", "radial", "joy", "grid")
SSH_CASES = (*SSH_SVGS, "photo-420.jpg", "photo.png", "screen.png")
MBPS, RTT, SSH_RUNS = 10, 40, 8


def build(root):
    # Install the exact same adapters on both sides. The reference
    # checkout for parity is independent and is never modified.
    releases = build_pair(root, BASE)
    for name, release in releases.items():
        path = release.parent.parent
        if name == "before":
            shutil.copyfile(ROOT/"examples/svgcheck.rs", path/"examples/svgcheck.rs")
        subprocess.run(["cargo", "build", "--offline", "--release", "--example", "svgcheck",
                        "--target-dir", path/"target"], check=True, cwd=path)
    return releases


def raster_trials(root, builds, cpus, photo, output):
    """Repeat the raw-pixel subset of the earlier ImageMagick comparison."""
    docs = root/"raster-files"
    docs.mkdir()
    rasters(docs,photo,False)
    measure = root/"measure"
    subprocess.run(["cc", "-O2", "-DFORMAT_TIMINGS", ROOT/"tools/decoder_rss.c", "-o", measure], check=True)
    cases = [c for c in format_bench.cases() if c.key in RASTERS]
    for n in (4,1):
        os.sched_setaffinity(0, cpus[:n])
        report = format_bench.metadata(root,builds,BASE,photo,("magick","djpeg","pngtopnm"),12)
        report["source"] = report["builds"]["current"]["source_sha256"]
        report["scripts"]["suite.py"] = format_bench.digest(Path(__file__))
        for i,case in enumerate(cases):
            row = format_bench.measure(case,docs,measure,builds,12,True,i)
            report["workloads"].append(row)
            print(n,case.key,*(f"{k} {v['median']['wall_ms']:.2f}" for k,v in row["tools"].items()),flush=True)
        format_bench.check(report)
        (output/f"raster-{n}.json").write_text(json.dumps(report, separators=(",", ":"))+"\n")


def collect(args, cpus, root):
    out, stages = args.output, args.only
    out.mkdir(exist_ok=True, parents=True)
    env = environment(root)
    for key in ("CARGO_HOME", "RUSTUP_HOME"):
        env[key] = os.environ.get(key, str(Path.home()/("."+key.split("_")[0].lower())))
    env.update(CARGO_NET_OFFLINE="true", REFERENCE=str(args.reference),
               OPENBLAS_NUM_THREADS="1", CARGO_BUILD_JOBS=str(len(cpus)))
    os.environ.clear()
    os.environ.update(env)
    if set(stages)-{"png", "native"}:
        if args.before:
            builds = dict(before=args.before, current=args.current)
        else:
            builds = build(root)
        previous, current = builds["before"], builds["current"]
        exe = ["--before", previous/"cmedit", "--before-svgcheck", previous/"examples/svgcheck",
               "--current", current/"cmedit", "--svgcheck", current/"examples/svgcheck"]

    def run(tool, width, *params):
        script = (HERE/tool).resolve()
        affinity = ",".join(map(str, cpus[:width]))
        print(f"Running {script.name} on CPUs {affinity}", flush=True)
        subprocess.run(["taskset", "-c", affinity, sys.executable, "-B", script, *params],
                       cwd=ROOT, stdin=subprocess.DEVNULL, check=True)

    for n in (4, 1):
        if "svg" in stages:
            audit = ["--magick"] if n == 4 else []
            run("render.py", n, "--before", previous/"examples/format_io", "--current",
                current/"examples/format_io", "--output", out/f"svg-{n}.json", *audit)
        if "pressure" in stages:
            run("budget.py", n, "--editor", current/"cmedit", "--svgcheck", current/"examples/svgcheck",
                "--output", out/f"pressure-{n}.json")
        if "retention" in stages:
            run("budget.py", n, "--editor", current/"cmedit", "--svgcheck", current/"examples/svgcheck",
                "--runs", "1", "--repeats", "25", "--output", out/f"retention-{n}.json")
        if "terminal" in stages:
            run("terminal.py", n, *exe, "--output", out/f"terminal-{n}.json", "--photo", args.photo)
    for stage in ("ssh", "ssh-c"):
        for n, suffix, inputs in ((4, "", SSH_CASES), (1, "-one", SSH_SVGS)):
            if stage+suffix in stages:
                run("terminal.py", n, *exe, "--output", out/f"{stage}-{n}.json", "--photo", args.photo,
                    "--runs", str(SSH_RUNS), "--mbps", str(MBPS), "--ssh-rtt-ms", str(RTT),
                    *(["--ssh-compress"] if stage == "ssh-c" else []), "--only", *inputs)
    if "native" in stages:
        run("native.py", 4, "--cpus", ",".join(map(str, cpus)), "--cache", args.cache,
            "--output", out, *(["--fetch"] if args.fetch else []))
    if "png" in stages:
        run("../codec_bench/png_compare.py", 4, "--jpeg-control", "--cpus", ",".join(map(str, cpus)),
            "--cache", args.cache, "--output", out, "--photo", args.photo, *(["--fetch"] if args.fetch else []))
    if "audit" in stages:
        for width in (256, 64):
            run("../svg_external.py", 4, "--output", out/f"icons-{width}.tsv",
                "--svgcheck", current/"examples/svgcheck", "--reference", args.reference,
                *(["--icons-only", "64"] if width == 64 else []))
    if "icons" in stages:
        run("icon_render.py", 1, "--current", current/"examples/format_io",
            "--audit", out/"icons-256.tsv", "--output", out/"icons-1.json.gz")
    if "raster" in stages:
        raster_trials(root,builds,cpus,args.photo,out)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path, help="directory for the raw records")
    parser.add_argument("--only", nargs="+", choices=STAGES, default=STAGES)
    parser.add_argument("--cpus", default="2,3,4,5", help="four IDs on separate physical cores")
    parser.add_argument("--reference", type=Path, default=Path(os.environ.get("REFERENCE", "../cmedit-haskell")))
    parser.add_argument("--cache", type=Path, help="disposable comparison crate and Kodak cache outside the repo")
    parser.add_argument("--fetch", action="store_true", help="fetch locked comparison crates and verified pictures")
    parser.add_argument("--photo", type=Path, default=PHOTO, help="JPEG used to create the photographic cases")
    parser.add_argument("--before", type=Path, help="prebuilt target/release for the archived baseline")
    parser.add_argument("--current", type=Path, help="prebuilt target/release for the current source")
    args = parser.parse_args()
    for k, v in vars(args).items():
        if isinstance(v, Path):
            setattr(args, k, v.resolve())
    if bool(args.before) != bool(args.current):
        parser.error("supply both optimized directories or neither")
    if set(args.only) & {"png", "native"} and (not args.cache or args.cache.is_relative_to(ROOT)):
        parser.error("provide --cache outside the editor tree")
    if set(args.only) & {"terminal", "ssh", "ssh-c", "ssh-one", "ssh-c-one", "png", "raster"} and not args.photo.is_file():
        parser.error("provide --photo (see the study's reproduction instructions)")
    cpus = list(map(int, args.cpus.split(",")))
    if len(cpus) != 4 or len(set(cpus)) != 4 or not set(cpus) <= os.sched_getaffinity(0):
        parser.error("select four distinct available CPUs")
    topology = Path("/sys/devices/system/cpu")
    if len({(topology/f"cpu{i}/topology/thread_siblings_list").read_text() for i in cpus}) != 4:
        parser.error("the four CPUs must be on different cores")
    with tempfile.TemporaryDirectory(prefix="pictures-") as home:
        collect(args, cpus, Path(home))


if __name__ == "__main__":
    main()
