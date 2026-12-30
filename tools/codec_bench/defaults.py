#!/usr/bin/env python3
"""Repeat JPEG file reads with the complete default feature set of image."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from run import HERE, ROOT, PHOTO, digest, environment, fixtures, jobs, prepare_sources, trial


def build(folder, cache, fetch):
    manifest = (HERE/"manifest.in").read_text().replace("@CMEDIT@", json.dumps(str(ROOT)))
    manifest = re.sub(r"(?m)^image = .*", 'image = "=0.25.10"', manifest)
    (folder/"Cargo.toml").write_text(manifest)
    (folder/"src").mkdir()
    shutil.copyfile(HERE/"defaults.lock", folder/"Cargo.lock")
    shutil.copyfile(HERE/"probe.rs", folder/"src/main.rs")
    shutil.copyfile(HERE/"heap.rs", folder/"src/heap.rs")
    env = dict(os.environ, CARGO_HOME=str(cache/"cargo"), CARGO_TARGET_DIR=str(folder/"target"))
    if fetch:
        subprocess.run(["cargo", "fetch", "--locked"], check=True, cwd=folder,
                       env=dict(env, CARGO_NET_OFFLINE="false"))
    for name, flags in [("timed", []), ("meter", ["--features", "heap"])]:
        subprocess.run(["cargo", "build", "--offline", "--locked", "--release", *flags],
                       check=True, env=env, cwd=folder)
        shutil.copy2(folder/"target/release/codec-comparison", folder/name)
    subprocess.run(["cc", "-O2", ROOT/"tools/decoder_rss.c", "-o", folder/"measure"], check=True)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--cache", type=Path, required=True)
    cli.add_argument("--output", type=Path, required=True, help="directory containing the primary results")
    cli.add_argument("--fetch", action="store_true")
    cli.add_argument("--photo", type=Path, default=PHOTO if PHOTO.is_file() else ROOT/"assets/workshop.png")
    args = cli.parse_args()
    cache = args.cache.resolve()
    prepare_sources(cache/"sources", args.fetch)
    with tempfile.TemporaryDirectory(prefix="stock-") as temp:
        root = Path(temp)
        build(root, cache, args.fetch)
        files = root/"images"
        files.mkdir()
        fixtures(cache/"sources", files, args.photo)
        report = dict(default_features=True, sources={s:digest(HERE/s) for s in
                      ["probe.rs", "heap.rs", "manifest.in", "run.py", "defaults.py", "defaults.lock"]},
                      binaries={s:digest(root/s) for s in ["timed","meter","measure"]}, trials=[])
        known = {}
        for n in (4, 1):
            ref = json.loads((args.output/f"rust-file-{n}.json").read_text())
            os.sched_setaffinity(0, ref["cpus"])
            test = dict(cpus=ref["cpus"], runs=ref["runs"], cases=[])
            with tempfile.TemporaryDirectory(dir=root) as private:
                env = environment(Path(private))
                for i, (job, case) in enumerate(zip(jobs(),ref["cases"],strict=True)):
                    group, name, den, _ = job
                    if den!=1 or not name.endswith(".jpg"):
                        continue
                    entry = trial(root,files/name,(group,name,den,("cmedit","image")),
                                  "file",ref["runs"],i,env,root/"pixels",known)
                    if entry["sha256"]!=case["sha256"] or any(
                           entry["results"][k]["sha256"]!=case["results"][k]["sha256"] for k in entry["results"]):
                        raise ValueError(f"changed input or output for {name}")
                    test["cases"].append(entry)
                    print(n, name, *[round(v["median"]["ms"], 3) for v in entry["results"].values()], flush=True)
            report["trials"].append(test)
        (args.output/"rust-defaults.json").write_text(json.dumps(report,separators=(",",":"))+"\n")


if __name__ == "__main__":
    main()
