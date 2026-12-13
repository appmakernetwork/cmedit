"""Paired Linux decoder benchmarks. Hash all output pixels after timing."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import statistics
import subprocess
import sys
import tempfile

from jxl_parity import hsdecode, reference, utility

root = Path("target/images")
fixtures = root / "fixtures"
binary = {"Rust": Path("target/release/examples/image_decode"), "Haskell": hsdecode}
source = reference / "Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg"
inputs = [
    "photo-420.jpg", "photo-444.jpg", "photo-prog.jpg",
    "photo.png", "photo-16.png", "photo-interlaced.png", "screen.png", "noise.png",
    "photo.gif", "anim.gif", "photo-lossless.webp", "photo-lossy.webp",
    "screen-lossless.webp", "screen-lossy-alpha.webp",
    "photo-modular.jxl", "photo-vardct.jxl", "screen-modular.jxl", "screen-vardct.jxl",
]
large = Path("/usr/share/backgrounds/gnome")


def generate():
    from jpeg_parity import prepare
    prepare()
    subprocess.run([sys.executable, "-B", reference/"docs/plans/bench/gen_images.py",
                    source, fixtures], check=True)
    for name in ("photo", "screen"):
        for distance, kind in enumerate(("modular", "vardct")):
            subprocess.run([utility("cjxl"), fixtures/f"{name}.png", fixtures/f"{name}-{kind}.jxl",
                            "-d", str(distance), "-e", "7", "--num_threads=3", "--quiet"], check=True)


def digest(path):
    with path.open("rb") as fp:
        return hashlib.file_digest(fp, "sha256").hexdigest()


def measure(lang, path, home, scale):
    env = {"HOME": home, "XDG_CONFIG_HOME": home, "XDG_CACHE_HOME": home,
           "PATH": os.environ["PATH"], "LC_ALL": "C", "FRAMES": str(int(path.name == "anim.gif"))}
    if scale > 1:
        env["IMAGE_SCALE"] = str(scale)
    result = subprocess.run([root/"decoder-rss", binary[lang], path],
                            text=True, env=env, capture_output=True, timeout=90)
    line = re.search(r": ([\d.]+) ms, .+?, (\d+) frame\(s\), RGBA FNV-1a ([0-9a-f]{16})",
                     result.stdout)
    peak = re.search(r"peak_rss_kib=(\d+)", result.stderr)
    if result.returncode or line is None or peak is None:
        raise RuntimeError(f"{lang} {path.name} failed\n{result.stdout}\n{result.stderr}")
    ms, frames, fnv = line.groups()
    return {"decode_ms": float(ms), "peak_rss_mib": int(peak[1])/1024,
            "frames": int(frames), "fnv1a": fnv}


def validate(item, runs):
    hashes = set()
    summaries = {}
    for lang in binary:
        row = item["samples"][lang]
        assert len(row) == runs
        for value in row:
            assert value["frames"] == item["frames"]
            assert value["decode_ms"] > 0 and value["peak_rss_mib"] > 0
            hashes.add(value["fnv1a"])
        summaries[lang] = {metric: statistics.median(s[metric] for s in row)
                           for metric in ("decode_ms", "peak_rss_mib")}
    assert len(hashes) == 1, (item["file"], hashes)
    return summaries


def run(paths, runs, dest):
    results = dict(platform=platform.platform(), runs=runs,
                   binaries={k: digest(v) for k, v in binary.items()},
                   source_sha256=digest(source), workloads=[])
    with tempfile.TemporaryDirectory(prefix="cmedit-images-") as tmp:
        for index, (path, scale) in enumerate(paths):
            label = path.name + (f" 1/{scale}" if scale != 1 else "")
            row = dict(file=path.name, scale=scale, bytes=path.stat().st_size, sha256=digest(path),
                       frames=24 if path.name == "anim.gif" else 1,
                       samples={lang: [] for lang in binary})
            for i in range(runs):
                for lang in (reversed(binary) if (i+index) % 2 else binary):
                    row["samples"][lang].append(measure(lang, path, tmp, scale))
            row["medians"] = s = validate(row, runs)
            results["workloads"].append(row)
            print(f"{label:<26}  "+", ".join(
                f"{k} {m['decode_ms']:.2f} ms {m['peak_rss_mib']:.2f} MiB" for k, m in s.items()),
                flush=True)
    dest.write_text(json.dumps(results, indent=2)+"\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--large", action="store_true", help="also compare 4096 × 4096 GNOME wallpapers")
    parser.add_argument("--reuse", action="store_true", help="keep already generated fixtures")
    parser.add_argument("--output", type=Path, default=Path("target/codec-bench.json"))
    args = parser.parse_args()
    if args.runs <= 0:
        parser.error("--runs must be positive")
    if not args.reuse:
        generate()
    paths = [(fixtures/name, 1) for name in inputs]
    paths[3:3] = [(Path("target/jpeg/big420.jpg"), d) for d in (4, 1)]
    if args.large:
        paths.extend((large/name, 1) for name in ("ring-l.jxl", "pills-l.jxl"))
    run(paths, args.runs, args.output)
