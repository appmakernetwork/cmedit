#!/usr/bin/env python3
"""Compare CMeDit with Rust image decoders in a disposable Cargo project.

This is a manual, independent Linux benchmark. No third-party crate is
linked into CMeDit. Input validation, heap accounting, hashes and output
transport run outside the measured interval.
"""
import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile

import PIL
from PIL import Image, ImageChops, ImageStat, JpegImagePlugin, features

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from format_bench import PHOTO, ROOT, digest, environment, source_hash
from format_fixtures import rasters

SOURCES = ["probe.rs", "heap.rs", "manifest.in", "versions.lock", "photos.sha256", "run.py"]
METRICS = ["wall_ns", "cpu_ns", "peak_rss_kib"]
JPEG = ("cmedit", "image", "native", "zune", "jpeg-decoder")
PNG = ("cmedit", "image", "native")


def photos():
    for line in (HERE/"photos.sha256").read_text().splitlines():
        sha, name = line.split()
        if re.fullmatch(r"kodim\d\d\.png", name):
            url = "https://r0k.us/graphics/kodak/kodak/" + name
        elif re.fullmatch(r"iss\d+e\d+\.jpg", name):
            stem = name[:-4]
            url = f"https://images-assets.nasa.gov/image/{stem}/{stem}~orig.jpg"
        else:
            raise ValueError("unexpected fixture name")
        yield sha, name, url


def prepare_sources(folder, download, suffix=""):
    folder.mkdir(exist_ok=True, parents=True)
    for sha, name, url in photos():
        if not name.endswith(suffix):
            continue
        src = folder/name
        if not src.exists() and download:
            with tempfile.NamedTemporaryFile(dir=folder) as tmp:
                subprocess.run(["curl", "-fsSL", "--max-time", "60", "--retry", "2",
                                "--max-filesize", "40000000", "-o", tmp.name, url], check=True)
                if digest(Path(tmp.name)) != sha:
                    raise ValueError(f"download changed for {name}")
                shutil.copyfile(tmp.name, src)
        if not src.is_file() or digest(src) != sha:
            raise ValueError(f"missing or changed {name} in {folder}")


def build(folder, fetch):
    """Use a separate Cargo home and target. Only the explicit fetch can go online."""
    env = dict(os.environ, CARGO_HOME=str(folder/"cargo"), CARGO_TARGET_DIR=str(folder/"target"))
    project = folder/"peers"
    (project/"src").mkdir(exist_ok=True, parents=True)
    manifest = (HERE/"manifest.in").read_text().replace("@CMEDIT@", json.dumps(str(ROOT)))
    (project/"Cargo.toml").write_text(manifest)
    shutil.copyfile(HERE/"versions.lock", project/"Cargo.lock")
    shutil.copyfile(HERE/"probe.rs", project/"src/main.rs")
    shutil.copyfile(HERE/"heap.rs", project/"src/heap.rs")
    if fetch:
        subprocess.run(["cargo", "fetch", "--locked"], check=True, cwd=project,
                       env=dict(env, CARGO_NET_OFFLINE="false"))
    for name, flags in [("timed", []), ("meter", ["--features", "heap"])]:
        subprocess.run(["cargo", "build", "--locked", "--offline", "--release", *flags],
                       cwd=project, env=env, check=True)
        shutil.copy2(folder/"target/release/codec-comparison", folder/name)
    subprocess.run([os.environ.get("CC", "cc"), "-O2", ROOT/"tools/decoder_rss.c", "-o",
                    folder/"measure"], check=True)


def fixtures(sources, dest, photo):
    rasters(dest, photo, False)
    for _, name, _ in photos():
        shutil.copyfile(sources/name, dest/name)
        if name.endswith(".png"):
            with Image.open(dest/name) as im:
                if sorted(im.size) != [512, 768]:
                    raise ValueError("unexpected Kodak dimensions")
                for suffix, progressive in [("base", False), ("prog", True)]:
                    im.convert("RGB").save(dest/(name[:-4]+"-"+suffix+".jpg"), quality=90,
                                           subsampling=2, progressive=progressive)
    with Image.open(dest/"photo.png") as painting:
        painting.save(dest/"photo-444.jpg", quality=90, subsampling=0)
        painting.convert("L").save(dest/"gray.jpg", quality=90)
    shutil.copyfile(ROOT/"assets/workshop.png", dest/"workshop.png")


def jobs():
    for index in range(1, 25):
        stem = f"kodim{index:02}"
        yield "Kodak baseline", stem+"-base.jpg", 1, JPEG
        yield "Kodak progressive", stem+"-prog.jpg", 1, JPEG
        yield "Kodak PNG", stem+".png", 1, PNG
    for name in ["photo-420.jpg", "photo-prog.jpg", "photo-444.jpg", "gray.jpg", "large.jpg",
                 "iss036e036451.jpg", "iss040e063570.jpg"]:
        yield "JPEG", name, 1, JPEG
    for name in ["workshop.png", "photo.png", "screen.png", "large.png"]:
        yield "PNG", name, 1, PNG
    for name, den in [("large.jpg", 2), ("iss036e036451.jpg", 2), ("iss040e063570.jpg", 2),
                      ("iss059e042046.jpg", 4)]:
        yield "Reduced JPEG", name, den, ("cmedit", "zune")


def run_once(folder, exe, name, source, mode, den, output, env):
    command = [folder/"measure", folder/exe, name, source.name, mode, str(den)]
    with output.open("wb") as out:
        r = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.PIPE,
                           cwd=source.parent, env=env, timeout=60)
    if r.returncode != 0:
        raise RuntimeError(f"{exe} {name} {source.name} {mode} {den}: {r.stderr[-500:]!r}")
    info = {k.decode(): int(v) for k, v in re.findall(rb"(\w+)=(-?\d+)", r.stderr)}
    return info, digest(output)


def validate(source, output, den, name, info):
    with Image.open(source) as im:
        size = tuple((d+den-1)//den for d in im.size)
        if size != (info["width"], info["height"]):
            raise ValueError(f"wrong size from {name} for {source.name}: {info}")
        if den > 1:
            im.draft("RGB", size)
        ref = im.convert("RGBA")
    if ref.size != size:
        raise ValueError(f"wrong reference size for {source.name}")
    channels, rem = divmod(output.stat().st_size, size[0]*size[1])
    if rem or channels not in ([1, 2, 3, 4] if name in ("native", "png-native") else [4]):
        raise ValueError(f"{source.name}: wrong sample count for {name}")
    actual = Image.frombytes({1: "L", 2: "LA", 3: "RGB", 4: "RGBA"}[channels], size, output.read_bytes())
    actual = actual.convert("RGBA")
    diff = ImageStat.Stat(ImageChops.difference(ref, actual))
    error = sum(diff.mean[:3])/3
    maximum = max(hi for _, hi in diff.extrema[:3])
    if diff.extrema[3][1] or (source.suffix==".png" and maximum):
        raise ValueError(f"alpha or PNG changed in {name} for {source.name}")
    if error > 5:
        raise ValueError(f"inspect {name}, {source.name}, RGB MAE {error:.4f}")
    return dict(channels=channels, max_error=maximum, rgb_mae=round(error, 6),
                rgba_sha256=hashlib.sha256(actual.tobytes()).hexdigest())


def summarize(samples):
    wall, cpu, rss = zip(*samples)
    q1, median, q3 = statistics.quantiles(wall, n=4, method="inclusive")
    return dict(ms=round(median/1e6, 5), q1_ms=round(q1/1e6, 5), q3_ms=round(q3/1e6, 5),
                cpu_ms=round(statistics.median(cpu)/1e6, 5), peak_mib=round(statistics.median(rss)/1024, 5))


def trial(folder, source, job, mode, runs, index, env, output, known):
    group, file, den, names = job
    with Image.open(source) as im:
        dims = im.size
        sampling = JpegImagePlugin.get_sampling(im) if im.format=="JPEG" else None
        progressive = bool(im.info.get("progressive"))
    row = dict(group=group, file=file, mode=mode, scale=den, sampling=sampling,
               width=dims[0], height=dims[1], progressive=progressive, bytes=source.stat().st_size,
               sha256=digest(source), results={})
    for name in names:
        info, sha = run_once(folder, "timed", name, source, mode, den, output, env)
        if (info["width"], info["height"]) != tuple((d+den-1)//den for d in dims):
            raise ValueError(f"mismatched dimensions for {name} on {file}")
        key = (file, den, sha)
        if key not in known:
            known[key] = validate(source, output, den, name, info)
        expected = known[key]
        if name not in ("native", "png-native") and expected["channels"] != 4:
            raise ValueError("wrong output layout")
        heap, check = run_once(folder, "meter", name, source, mode, den, output, env)
        if sha != check:
            raise ValueError(f"heap probe changed output for {name} on {file}")
        row["results"][name] = dict(sha256=sha, validation=expected, peak_bytes=heap["heap_peak"],
                                     live_bytes=heap["heap_live"], samples=[])
    if "native" in names:
        if row["results"]["image"]["validation"]["rgba_sha256"] != row["results"]["native"]["validation"]["rgba_sha256"]:
            raise ValueError("image colour conversion changed pixel values")
    for i in range(runs):
        first = (index+i)%len(names)
        for name in names[first:]+names[:first]:
            info, sha = run_once(folder, "timed", name, source, mode, den, output, env)
            entry = row["results"][name]
            if sha != entry["sha256"]:
                raise ValueError(f"output changed in trial {i} of {file} with {name}")
            entry["samples"].append([info[key] for key in METRICS])
    for result in row["results"].values():
        result["median"] = summarize(result["samples"])
    return row


def check(r):
    expected = list(jobs())
    rounds = r["runs"]
    if rounds < 2 or not r["cpus"] or len(expected) != len(r["cases"]):
        raise ValueError("missing trials")
    for row, (group, name, den, tools) in zip(r["cases"], expected, strict=True):
        if (row["group"], row["file"], row["scale"], row["mode"]) != (group, name, den, r["mode"]):
            raise ValueError("wrong workload metadata")
        if tuple(row["results"]) != tools:
            raise ValueError(f"wrong decoder list for {name}")
        for tool, item in row["results"].items():
            samples = item["samples"]
            if len(samples)!=rounds or any(len(s)!=3 or min(s)<=0 for s in samples):
                raise ValueError(f"incomplete samples for {tool} on {name}")
            if item["median"] != summarize(samples):
                raise ValueError(f"invalid median for {tool} on {name}")
            if not (0 < item["live_bytes"] <= item["peak_bytes"]) or len(item["sha256"])!=64:
                raise ValueError("bad output or allocation counts")
            v = item["validation"]
            if v["rgb_mae"] > 5 or (name.endswith(".png") and v["max_error"]):
                raise ValueError("image comparison failed")
            if tool != "native" and (v["channels"]!=4 or v["rgba_sha256"]!=item["sha256"]):
                raise ValueError("not RGBA")
        if "native" in tools and row["results"]["native"]["validation"]["rgba_sha256"] != row["results"]["image"]["sha256"]:
            raise ValueError("native output changed when converted to RGBA")


def execution(folder, files, cpus, mode, runs, known):
    os.sched_setaffinity(0, cpus)
    target = sorted(os.sched_getaffinity(0))
    model = next(line.split(":", 1)[-1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                 if line.startswith("model name"))
    record = dict(utc=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
                  platform=platform.platform(), model=model, cpus=target, mode=mode,
                  rustc=subprocess.check_output(["rustc","--version"], text=True).strip(),
                  python=platform.python_version(), pillow=PIL.__version__,
                  libjpeg_turbo=features.version_feature("libjpeg_turbo"),
                  binaries={f: digest(folder/f) for f in ["timed", "meter", "measure"]},
                  sources={f: digest(HERE/f) for f in SOURCES},
                  helpers={name: digest(HERE.parent/name) for name in ["format_fixtures.py","format_bench.py","decoder_rss.c"]},
                  cmedit=source_hash(ROOT), sample_columns=METRICS, runs=runs, warmups=1, cases=[])
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        env = environment(Path(tmp))
        output = Path(tmp)/"pixels"
        for i, job in enumerate(jobs()):
            row = trial(folder, files/job[1], job, mode, runs, i, env, output, known)
            record["cases"].append(row)
            print(len(target),mode,job[1],job[2],*(f"{name} {e['median']['ms']:.3f}" for name,e in
                                                  row["results"].items()),flush=True)
    check(record)
    return record


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fetch", action="store_true", help="fetch pinned public fixtures and Rust dependencies")
    parser.add_argument("--cpus", default="2,3,4,5", help="four logical CPUs on separate physical cores")
    parser.add_argument("--runs", type=int, default=12)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--photo", type=Path, default=PHOTO if PHOTO.is_file() else ROOT/"assets/workshop.png")
    parser.add_argument("--check", nargs="+", type=Path, help="validate saved records without building")
    parser.add_argument("--cache", type=Path, help="reuse the benchmark-only Cargo and photo caches")
    args = parser.parse_args()
    if args.check:
        for path in args.check:
            check(json.loads(path.read_text()))
            print("verified", path)
        return
    cpus = list(map(int,args.cpus.split(",")))
    if len(set(cpus))!=4 or not set(cpus)<=os.sched_getaffinity(0):
        parser.error("select four available CPUs")
    if not args.output or args.runs < 2:
        parser.error("specify an output directory and at least two runs")
    args.output.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="rust-picture-") as temp:
        folder = Path(temp).resolve()
        cache = args.cache.resolve() if args.cache else folder
        cache.mkdir(exist_ok=True,parents=True)
        if not args.fetch and not (cache/"cargo").is_dir():
            parser.error("populate an isolated --cache with --fetch first")
        if cache != folder:
            (folder/"cargo").symlink_to(cache/"cargo",target_is_directory=True)
            (cache/"cargo").mkdir(exist_ok=True)
        prepare_sources(cache/"sources",args.fetch)
        build(folder,args.fetch)
        files = folder/"fixtures"
        files.mkdir()
        fixtures(cache/"sources",files,args.photo)
        known = {}
        for mode in ("file", "bytes"):
            for use in (cpus,cpus[:1]):
                report = execution(folder,files,use,mode,args.runs,known)
                name = args.output/f"rust-{mode}-{len(use)}.json"
                name.write_text(json.dumps(report,separators=(",",":"))+"\n")
                print("Wrote",name,flush=True)


if __name__=="__main__":
    main()
