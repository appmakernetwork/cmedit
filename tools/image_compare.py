"""Paired Linux decoder benchmarks. Hash all output pixels after timing."""
import argparse
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tempfile

from jxl_parity import hsdecode, reference, utility
from check_codecs import digest, validate, plans

root = Path("target/images")
fixtures = root / "fixtures"
binary = {"Rust": Path("target/release/examples/image_decode"), "Haskell": hsdecode}
source = reference / "Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg"


def generate():
    from jpeg_parity import prepare
    prepare()
    subprocess.run([sys.executable, "-B", reference/"docs/plans/bench/gen_images.py",
                    source, fixtures], check=True)
    for name in ("photo", "screen"):
        for distance, kind in enumerate(("modular", "vardct")):
            subprocess.run([utility("cjxl"), fixtures/f"{name}.png", fixtures/f"{name}-{kind}.jxl",
                            "-d", str(distance), "-e", "7", "--num_threads=3", "--quiet"], check=True)


def measure(executable, path, home, scale, *, raw=False):
    env = {"HOME": home, "XDG_CONFIG_HOME": home, "XDG_CACHE_HOME": home,
           "PATH": os.environ["PATH"], "LC_ALL": "C", "FRAMES": str(int(path.name == "anim.gif"))}
    if scale > 1:
        env["IMAGE_SCALE"] = str(scale)
    if raw:
        env["IMAGE_RAW"] = "1"
    result = subprocess.run([root/"decoder-rss", executable, path],
                            text=True, env=env, capture_output=True, timeout=90)
    line = re.search(r": ([\d.]+) ms, .+?, (\d+) frame\(s\), RGBA FNV-1a ([0-9a-f]{16})",
                     result.stdout)
    peak = re.search(r"peak_rss_kib=(\d+)", result.stderr)
    if result.returncode or line is None or peak is None:
        raise RuntimeError(f"{executable} {path.name} failed\n{result.stdout}\n{result.stderr}")
    ms, frames, fnv = line.groups()
    return {"decode_ms": float(ms), "peak_rss_mib": int(peak[1])/1024,
            "frames": int(frames), "fnv1a": fnv}


def run(large, runs, dest, *, png_only=False, previous=None):
    commits = {lang: subprocess.check_output(["git", "-C", folder, "rev-parse", "HEAD"], text=True).strip()
               for lang, folder in [("Rust", "."), ("Haskell", reference)]}
    paths = [(path, den) for fmt, _, path, den in plans(large) if not png_only or fmt=="PNG"]
    if png_only:
        paths.extend((fixtures/name,1) for name in ("photo-gray.png","photo-pal.png"))
    binaries = dict(binary)
    if previous:
        binaries["Previous"] = previous.resolve()
    results = dict(platform=platform.platform(), runs=runs, commits=commits, large=large,
                   binaries={k: digest(v) for k, v in binaries.items()},
                   source_sha256=digest(source), workloads=[])
    with tempfile.TemporaryDirectory(prefix="cmedit-images-") as tmp:
        for index, (path, scale) in enumerate(paths):
            label = path.name + (f" 1/{scale}" if scale != 1 else "")
            row = dict(file=path.name, scale=scale, bytes=path.stat().st_size, sha256=digest(path),
                       frames=24 if path.name == "anim.gif" else 1,
                       samples={lang: [] for lang in binaries})
            for i in range(runs):
                order = list(binaries)
                first = (i+index) % len(order)
                for lang in order[first:]+order[:first]:
                    row["samples"][lang].append(measure(binaries[lang], path, tmp, scale))
            row["medians"] = s = validate(row, runs, tuple(binaries))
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
    parser.add_argument("--png-only", action="store_true", help="the five PNG cases plus grey and paletted photos")
    parser.add_argument("--previous", type=Path, help="include a saved Rust image_decode release")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.runs <= 0:
        parser.error("--runs must be positive")
    if args.output is None:
        suffix = "png-bench" if args.png_only else "previous-codecs" if args.previous else "codec-bench"
        args.output = Path(f"target/{suffix}.json")
    if not args.reuse and args.png_only:
        subprocess.run([sys.executable, "-B", reference/"docs/plans/bench/gen_images.py",
                        source, fixtures], check=True)
    elif not args.reuse:
        generate()
    run(args.large, args.runs, args.output, png_only=args.png_only, previous=args.previous)
