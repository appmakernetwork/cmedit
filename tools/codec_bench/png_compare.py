#!/usr/bin/env python3
"""Benchmark PNG reading against the stock image crate and a direct png decoder."""
import argparse
import datetime
import json
import os
from pathlib import Path
import platform
import re
import shutil
import struct
import subprocess
import tempfile
import zlib

import PIL
from PIL import Image

from run import (HERE, METRICS, ROOT, PHOTO, digest, environment, fixtures as jpeg_fixtures, jobs, prepare_sources,
                 rasters, source_hash, summarize, trial)

KODAK = tuple(f"kodim{i:02}.png" for i in range(1, 25))
EXTRA = {
    "workshop.png": "Workshop RGBA", "photo.png": "Painting RGB", "screen.png": "Interface RGBA",
    "noise.png": "RGB noise", "large.png": "Large painting", "contact.png": "Kodak contact sheet",
    "gray.png": "Grayscale", "gray-alpha.png": "Grayscale with alpha", "mono.png": "1-bit",
    "palette.png": "4-bit palette with transparency", "adam7.png": "Interlaced RGB",
    "alpha.png": "Translucent RGBA",
}
ALL = (*KODAK, *EXTRA)
JPEG = {file:group for group,file,scale,_ in jobs() if scale == 1 and file.endswith(".jpg")}
NATIVE = {"native", "png-native"}
PEERS = ("cmedit", "image", "png", "native", "png-native")
SOURCES = ("probe.rs", "png_probe.rs", "heap.rs", "manifest.in", "defaults.lock", "run.py",
           "photos.sha256", "png_compare.py")


def adam7(rgb, path):
    """Use unfiltered passes so the input is independent of an external encoder."""
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag+data))
    header = struct.pack(">IIBBBBB", *rgb.size, 8, 2, 0, 0, 1)
    data = bytearray()
    planes = [band.tobytes() for band in rgb.split()]
    for x, y, dx, dy in ((0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4),
                         (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)):
        for line in range(y, rgb.height, dy):
            start = line*rgb.width
            row = bytearray(3*((rgb.width-x+dx-1)//dx))
            for index, plane in enumerate(planes):
                row[index::3] = plane[start+x:start+rgb.width:dx]
            data.append(0)
            data.extend(row)
    path.write_bytes(b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR", header)+chunk(b"IDAT", zlib.compress(data))
                     +chunk(b"IEND", b""))


def fixtures(folder, photos, photo):
    rasters(folder, photo, False)
    sheet = Image.new("RGB", (6*768, 4*512))
    for i, name in enumerate(KODAK):
        shutil.copyfile(photos/name, folder/name)
        with Image.open(folder/name) as pic:
            if sorted(pic.size) != [512, 768]:
                raise ValueError("unexpected Kodak dimensions")
            tile = pic.transpose(Image.Transpose.ROTATE_90) if pic.width < pic.height else pic
            sheet.paste(tile, (i%6*768, i//6*512))
    sheet.save(folder/"contact.png")
    if (folder/"contact.png").stat().st_size < 8 << 20:
        raise ValueError("the streaming case is too small")
    shutil.copyfile(ROOT/"assets/workshop.png", folder/"workshop.png")
    with Image.open(folder/"photo.png") as rgb:
        adam7(rgb, folder/"adam7.png")
        rgb.convert("1").save(folder/"mono.png")
        pal = rgb.quantize(colors=16)
        pal.save(folder/"palette.png", bits=4, transparency=bytes(range(0, 256, 17)))
        gray = rgb.convert("L")
        gray.save(folder/"gray.png")
        mask = Image.linear_gradient("L").resize(rgb.size)
        gray.putalpha(mask)
        gray.save(folder/"gray-alpha.png")
        alpha = rgb.copy()
        alpha.putalpha(mask)
        alpha.save(folder/"alpha.png")


def build(folder, cache, fetch):
    """Build one binary containing all paths. The editor still builds offline by itself."""
    project = folder/"driver"
    (project/"src").mkdir(parents=True)
    manifest = (HERE/"manifest.in").read_text().replace("@CMEDIT@", json.dumps(str(ROOT)))
    manifest = re.sub(r"(?m)^image = .*", 'image = "=0.25.10"\npng = "=0.18.1"', manifest)
    (project/"Cargo.toml").write_text(manifest)
    # png is already locked as a transitive dependency of image. Add a
    # direct entry for our probe only, leaving its resolved version unchanged.
    lock = (HERE/"defaults.lock").read_text().replace(' "jpeg-decoder",\n "zune-core",',
                                                      ' "jpeg-decoder",\n "png",\n "zune-core",', 1)
    (project/"Cargo.lock").write_text(lock)
    for src, dest in [("heap.rs", "heap.rs"), ("probe.rs", "main.rs"), ("png_probe.rs", "png_probe.rs")]:
        shutil.copyfile(HERE/src, project/"src"/dest)
    env = dict(os.environ, CARGO_HOME=str(cache/"cargo"), CARGO_TARGET_DIR=str(cache/"target"))
    if fetch:
        subprocess.run(["cargo", "fetch", "--locked"], env=dict(env, CARGO_NET_OFFLINE="false"),
                       cwd=project, check=True)
    for name, features in [("timed", "png-peers"), ("meter", "png-peers,heap")]:
        subprocess.run(["cargo", "build", "--release", "--locked", "--offline", "--features", features],
                       check=True, cwd=project, env=env)
        shutil.copy2(cache/"target/release/codec-comparison", folder/name)
    subprocess.run(["cc", "-O2", ROOT/"tools/decoder_rss.c", "-o", folder/"measure"], check=True)


def decoders(mode, jpeg=False):
    if jpeg:
        return ("cmedit", "image", "native")
    return ("editor", *PEERS) if mode == "file" else PEERS


def check(record):
    jpeg = record.get("format") == "jpeg"
    paths = set(decoders(record["mode"], jpeg))
    n = record["runs"]
    if (n < 2 or record["mode"] not in ("file", "bytes") or not record["cpus"]
            or not record["cases"] or record["sample_columns"] != METRICS):
        raise ValueError("missing PNG trials")
    known = set()
    for row in record["cases"]:
        name = row["file"]
        if (name in known or name not in (JPEG if jpeg else ALL) or row["mode"] != record["mode"] or row["scale"] != 1
                or set(row["results"]) != paths or not 0 < row["width"] * row["height"] <= 16 << 20):
            raise ValueError(f"inconsistent PNG record for {name}")
        known.add(name)
        sha = row["results"]["cmedit"]["sha256"]
        for path, data in row["results"].items():
            samples = data["samples"]
            if (len(samples) != n or any(len(x) != 3 or min(x) <= 0 for x in samples)
                    or summarize(samples) != data["median"]):
                raise ValueError(f"invalid measurements for {path} on {name}")
            validation = data["validation"]
            output_size = row["width"] * row["height"] * validation["channels"]
            if not output_size <= data["live_bytes"] <= data["peak_bytes"]:
                raise ValueError(f"invalid allocation measurement for {path} on {name}")
            if (not jpeg and (validation["max_error"] or validation["rgb_mae"])
                    or validation["rgb_mae"] > 5 or validation["rgba_sha256"] != sha
                    or len(sha) != 64 or validation["channels"] not in (1, 2, 3, 4)
                    or path not in NATIVE and (validation["channels"] != 4 or data["sha256"] != sha)):
                raise ValueError(f"changed pixels in {path} on {name}")


def run(folder, files, cpus, mode, runs, names, known, jpeg=False):
    os.sched_setaffinity(0, cpus)
    model = next(line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                 if line.startswith("model name"))
    record = dict(utc=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
                  model=model, platform=platform.platform(), mode=mode, cpus=sorted(os.sched_getaffinity(0)),
                  format="jpeg" if jpeg else "png",
                  rustc=subprocess.check_output(["rustc", "--version"], text=True).strip(),
                  python=platform.python_version(), pillow=PIL.__version__, zlib=zlib.ZLIB_RUNTIME_VERSION,
                  binaries={s: digest(folder/s) for s in ("timed", "meter", "measure")},
                  sources={s: digest(HERE/s) for s in SOURCES},
                  helpers={s:digest(HERE.parent/s) for s in ("format_bench.py", "format_fixtures.py", "decoder_rss.c")},
                  lock=digest(folder/"driver/Cargo.lock"), cmedit=source_hash(ROOT),
                  sample_columns=METRICS, runs=runs, warmups=1, cases=[])
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        env = environment(Path(tmp))
        output = Path(tmp)/"pixels"
        for i, name in enumerate(names):
            group = JPEG[name] if jpeg else EXTRA.get(name, "Kodak PNG")
            job = group, name, 1, decoders(mode, jpeg)
            row = trial(folder, files/name, job, mode, runs, i, env, output, known)
            record["cases"].append(row)
            print(len(cpus), mode, name, *(f"{k} {v['median']['ms']:.3f}" for k, v in row["results"].items()),
                  flush=True)
    check(record)
    return record


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--cache", type=Path, required=True, help="isolated Rust build and photo cache")
    cli.add_argument("--output", type=Path, required=True)
    cli.add_argument("--fetch", action="store_true", help="fetch locked dependencies and verified Kodak PNGs")
    cli.add_argument("--jpeg-control", action="store_true",
                     help="also retest the 55 full-size JPEG file reads in this identical executable")
    cli.add_argument("--cpus", default="2,3,4,5", help="logical IDs on four physical cores")
    cli.add_argument("--mode", choices=["file", "bytes", "both"], default="both")
    cli.add_argument("--runs", type=int, help="default is 12 for files and 15 for in-memory decoding")
    cli.add_argument("--only", choices=ALL, nargs="+", default=ALL)
    cli.add_argument("--photo", type=Path, default=PHOTO if PHOTO.is_file() else ROOT/"assets/workshop.png")
    args = cli.parse_args()
    cache = args.cache.resolve()
    if cache.is_relative_to(ROOT):
        cli.error("keep the comparison Cargo home and target outside the editor checkout")
    cpus = list(map(int, args.cpus.split(",")))
    if len(set(cpus)) != 4 or len(cpus) != 4 or not set(cpus) <= os.sched_getaffinity(0):
        cli.error("select four available CPUs")
    if args.runs is not None and args.runs < 2:
        cli.error("at least two measured rounds required")
    args.output.mkdir(parents=True, exist_ok=True)
    prepare_sources(cache/"sources", args.fetch, "" if args.jpeg_control else ".png")
    with tempfile.TemporaryDirectory(prefix="png-") as temp:
        folder = Path(temp)
        build(folder, cache, args.fetch)
        files = folder/"documents"
        files.mkdir()
        fixtures(files, cache/"sources", args.photo)
        known = {}
        for mode in (("file", "bytes") if args.mode == "both" else [args.mode]):
            for cpuset in (cpus, cpus[:1]):
                runs = args.runs or (12 if mode == "file" else 15)
                data = run(folder, files, cpuset, mode, runs, args.only, known)
                path = args.output/f"png-{mode}-{len(cpuset)}.json"
                path.write_text(json.dumps(data, separators=(",", ":"))+"\n", encoding="utf-8")
        if args.jpeg_control:
            photos = folder/"jpeg"
            photos.mkdir()
            jpeg_fixtures(cache/"sources", photos, args.photo)
            for cpuset in (cpus, cpus[:1]):
                data = run(folder, photos, cpuset, "file", args.runs or 12, JPEG, known, jpeg=True)
                path = args.output/f"jpeg-file-{len(cpuset)}.json"
                path.write_text(json.dumps(data, separators=(",", ":"))+"\n", encoding="utf-8")


if __name__ == "__main__":
    main()
