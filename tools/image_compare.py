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


def run(large, runs, dest):
    commits = {lang: subprocess.check_output(["git", "-C", folder, "rev-parse", "HEAD"], text=True).strip()
               for lang, folder in [("Rust", "."), ("Haskell", reference)]}
    paths = [(path, den) for _, _, path, den in plans(large)]
    results = dict(platform=platform.platform(), runs=runs, commits=commits, large=large,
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
                    row["samples"][lang].append(measure(binary[lang], path, tmp, scale))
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
    run(args.large, args.runs, args.output)
