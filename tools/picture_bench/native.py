#!/usr/bin/env python3
"""Compare two release Rust renderers from resident SVG bytes to unencoded, native pixels."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import tempfile

import numpy as np
from PIL import Image

from fixtures import HERE, LABELS, ROOT, generate
from format_bench import digest, environment, source_hash
from render import host, passes
from svg_external import different, flatten

COLUMNS = ["wall_ns", "cpu_ns", "peak_kib", "parse_ns", "raster_ns"]
TOOLS = ("current", "resvg", "resvg-51")
HEAP = ROOT/"tools/codec_bench/heap.rs"


def build(folder, cache, fetch):
    project = folder/"driver"
    (project/"src").mkdir(parents=True)
    manifest = (HERE/"native.in").read_text().replace("@CMEDIT@", json.dumps(str(ROOT)))
    (project/"Cargo.toml").write_text(manifest)
    shutil.copyfile(HERE/"native.lock", project/"Cargo.lock")
    shutil.copyfile(HERE/"native.rs", project/"src/main.rs")
    shutil.copyfile(HEAP, project/"src/heap.rs")
    env = dict(os.environ, CARGO_HOME=str(cache/"cargo"), CARGO_TARGET_DIR=str(cache/"target"))
    if fetch:
        subprocess.run(["cargo", "fetch", "--locked"], cwd=project, check=True,
                       env=dict(env, CARGO_NET_OFFLINE="false"))
    for name, features in [("timed", []), ("meter", ["--features","heap"])]:
        subprocess.run(["cargo", "build", "--release", "--locked", "--offline", *features],
                       check=True, cwd=project, env=env)
        shutil.copy2(cache/"target/release/svg-comparison", folder/name)
    subprocess.run(["cc", "-O2", ROOT/"tools/decoder_rss.c", "-o", folder/"measure"], check=True)


def summarize(values):
    wall, cpu, peak, parsed, raster = zip(*values, strict=True)
    lo, ms, hi = statistics.quantiles(wall, n=4, method="inclusive")
    return dict(ms=round(ms/1e6, 6), cpu_ms=round(statistics.median(cpu)/1e6, 6),
                peak_mib=round(statistics.median(peak)/1024, 6),
                parse_ms=round(statistics.median(parsed)/1e6, 6),
                raster_ms=round(statistics.median(raster)/1e6, 6),
                q1_ms=round(lo/1e6, 6), q3_ms=round(hi/1e6, 6))


def execute(root, program, name, path, env, sink):
    with sink.open("wb") as out:
        cmd = [root/"measure", root/program, name, path.name]
        result = subprocess.run(cmd, cwd=path.parent, env=env, stdin=subprocess.DEVNULL,
                                stdout=out, stderr=subprocess.PIPE, timeout=30)
    if result.returncode:
        raise ValueError(f"bad {name} render of {path.name}, {result.stderr[-250:]!r}")
    metadata = {key.decode():int(n) for key,n in re.findall(rb"(\w+)=(-?\d+)", result.stderr)}
    size = metadata["width"]*metadata["height"]
    if not 0 < size <= 4_000_000 or sink.stat().st_size != 4*size:
        raise ValueError("invalid native render size")
    return metadata, digest(sink)


def compare(size, straight, premultiplied):
    """Compare without quantising through PNG or dividing by small alpha values."""
    current = Image.frombytes("RGBA", size, straight)
    ref = np.frombuffer(premultiplied, dtype=np.uint8).reshape(size[1],size[0],4).astype(np.float32)
    if np.any(ref[:,:,:3] > ref[:,:,3:]):
        raise ValueError("not premultiplied RGBA")
    stats = {}
    for name, level in (("white",255),("black",0)):
        back = ref[:,:,:3] + level*(1 - ref[:,:,3:]/255)
        actual = flatten(current,level)
        stats[name] = float(different(actual,back))
        stats[name+"_mae"] = round(float(np.abs(actual-back).mean()),5)
    return stats


def trial(root, path, key, runs, index, env):
    row = dict(id=key, sha256=digest(path), tools={})
    captured = {}
    sink = root/"output"
    for name in TOOLS:
        info, sha = execute(root, "timed", name, path, env, sink)
        size = [info["width"],info["height"]]
        if row.setdefault("size",size) != size:
            raise ValueError(f"mismatched dimensions on {key}")
        captured[name] = sink.read_bytes()
        meter, other = execute(root, "meter", name, path, env, sink)
        if other != sha:
            raise ValueError("instrumentation changed native pixels")
        row["tools"][name] = dict(sha256=sha, peak_bytes=meter["heap_peak"], live_bytes=meter["heap_live"],
                                  samples=[])
    row["error"] = {k:compare(tuple(size),captured["current"],captured[k]) for k in TOOLS[1:]}
    del captured
    for turn in range(runs):
        first = (turn+index) % len(TOOLS)
        for name in TOOLS[first:]+TOOLS[:first]:
            result = row["tools"][name]
            meta, sha = execute(root,"timed",name,path,env,sink)
            if result["sha256"] != sha or size != [meta["width"],meta["height"]]:
                raise ValueError("output changed during native test")
            result["samples"].append([meta["wall_ns"],meta["cpu_ns"],meta["peak_rss_kib"],meta["parse_ns"],
                                      meta["wall_ns"]-meta["parse_ns"]])
    for data in row["tools"].values():
        data["median"] = summarize(data["samples"])
    if digest(path) != row["sha256"]:
        raise ValueError("changed input")
    return row


def check(record):
    ids = [row["id"] for row in record["rows"]]
    if (len(set(ids)) != len(ids) or not ids or set(ids)-set(LABELS) or record["runs"] < 2
            or record["columns"] != COLUMNS):
        raise ValueError("bad native records")
    for row in record["rows"]:
        w, h = row["size"]
        if not 0 < w*h <= 4_000_000 or set(row["tools"]) != set(TOOLS):
            raise ValueError("bad native image")
        if set(row["error"]) != set(TOOLS[1:]) or any(
                not all(0 <= proof.get(bg,101) <= 100 and 0 <= proof.get(bg+"_mae",256) <= 255
                        for bg in ("white","black")) for proof in row["error"].values()):
            raise ValueError("missing independent native results")
        for tool in row["tools"].values():
            values = tool["samples"]
            if (len(values) != record["runs"] or any(len(v)!=5 or min(v)<=0 or v[3]+v[4]!=v[0] for v in values)
                    or tool["median"] != summarize(values) or len(tool["sha256"]) != 64
                    or not w*h*4 <= tool["live_bytes"] <= tool["peak_bytes"]):
                raise ValueError("bad native measurements")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", required=True, type=Path, help="disposable Cargo home and target")
    parser.add_argument("--fetch", action="store_true", help="fetch only the standalone project's locked crates")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--cpus", default="2,3,4,5")
    parser.add_argument("--runs", type=int, default=12)
    parser.add_argument("--only", choices=LABELS, nargs="+")
    args = parser.parse_args()
    cpus = list(map(int, args.cpus.split(",")))
    if len(cpus)!=4 or len(set(cpus))!=4 or not set(cpus)<=os.sched_getaffinity(0) or args.runs < 2:
        parser.error("select four CPUs and at least two measured rounds")
    if args.cache.resolve().is_relative_to(ROOT):
        parser.error("keep comparison builds outside the editor tree")
    args.output.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="native-") as tmp:
        root = Path(tmp)
        build(root,args.cache.resolve(),args.fetch)
        work = root/"documents"
        work.mkdir()
        hosts = {}
        for n in (1,4):
            os.sched_setaffinity(0, cpus[:n])
            hosts[n] = host()
        env = environment(root)
        os.environ.clear()
        os.environ.update(env)
        sources = generate(work,args.only)
        for n in (4,1):
            os.sched_setaffinity(0, cpus[:n])
            record = hosts[n]
            record.update(source=source_hash(ROOT), runs=args.runs, warmups=1, columns=COLUMNS,
                          binaries={name:digest(root/name) for name in ("timed", "meter", "measure")},
                          scripts={p.name:digest(p) for p in (Path(__file__), HERE/"native.rs", HERE/"native.in",
                                   HERE/"native.lock", HERE/"fixtures.py", HERE/"render.py", HEAP,
                                   ROOT/"tools/decoder_rss.c", ROOT/"tools/format_fixtures.py",
                                   ROOT/"tools/format_bench.py", ROOT/"tools/svg_external.py")}, rows=[])
            for i,(key,path) in enumerate(sources.items()):
                row = trial(root,path,key,args.runs,i,env)
                record["rows"].append(row)
                print(n, key, "checked" if all(map(passes,row["error"].values())) else "difference",
                      *(f"{r['median']['ms']:.3f}" for r in row["tools"].values()), flush=True)
            check(record)
            (args.output/f"native-{n}.json").write_text(json.dumps(record,separators=(",", ":"))+"\n")


if __name__ == "__main__":
    main()
