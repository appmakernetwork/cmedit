"""Generate a JPEG XL corpus, then compare the Rust decoder with djxl and CMeDit.

Only the optional test harness needs the reference checkout and JPEG XL tools.
"""
import argparse
import os
from pathlib import Path
import random
import shutil
import subprocess
import sys

from PIL import Image, ImageDraw
import numpy as np

root = Path("target/jxl")
samples = root / "samples"
lib = root / "lib"
hs = root / "hs"
reference = Path(os.environ.get("REFERENCE", "../cmedit-haskell"))
decode = Path(os.environ.get("RASTER", "target/release/examples/raster"))
hsdecode = Path("target/images/hs-decode")


def utility(name):
    return shutil.which(name) or str(root / "tools/root/usr/bin" / name)


def encode():
    src = root / "source"
    src.mkdir(parents=True, exist_ok=True)
    with Image.open(reference / "Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg") as photo:
        rgb = photo.convert("RGB").resize((289, 227))
    rgb.save(src / "colour.png")
    rgb.resize((719, 517)).save(src / "bands.png")
    small = rgb.resize((55, 35))
    small.save(src / "small.png")
    grey = rgb.convert("L")
    grey.save(src / "grey.png")
    alpha = rgb.convert("RGBA")
    alpha.putalpha(grey)
    alpha.save(src / "alpha.png")
    small_alpha = alpha.resize((37, 17))
    small_alpha.save(src / "rgba.png")
    im = Image.new("RGBA", (376, 257), (0, 0, 0, 0))
    draw = ImageDraw.Draw(im)
    for i in range(12):
        draw.rectangle((10, 5+i*20, 340, 21+i*20), fill=(12, 41, 73, 255))
        draw.text((18, 6+i*20), "CMeDit document preview", fill=(255, 245, 211, 210))
    im.save(src / "labels.png")
    data = random.Random(94350).randbytes(71*133*2)
    Image.frombytes("I;16", (71, 133), data).save(src / "grey16.png")
    for n, size in enumerate([(1, 1), (1, 12), (7, 1), (2, 3), (8, 8), (15, 17), (31, 32), (128, 129)]):
        rgb.resize(size).save(src / f"edge{n}.png")
    for k in (0, 1, 2):
        rgb.save(src / f"jpeg{k}.jpg", quality=89, subsampling=k)
    small.save(src / "motion.gif", save_all=True, append_images=[small.transpose(Image.Transpose.FLIP_LEFT_RIGHT)],
               duration=100, loop=1)
    for path in Path("tests/fixtures/images").glob("Jxl*.jxl"):
        shutil.copyfile(path, samples / path.name)

    def convert(name, base, *opts):
        path = src / (base if "." in base else base+".png")
        command = [utility("cjxl"), path, samples / (name+".jxl"), "--quiet", "--num_threads=2"]
        subprocess.run([*command, *opts], check=True, timeout=90)

    # Uneven row partitions, filters reading across boundaries, and noise
    # whose first two required samples belong to the previous group.
    convert("d-bands", "bands", "-d", "1.1", "--epf=3")
    convert("d-grain", "bands", "-d", "1.4", "--photon_noise_iso=800")
    convert("d-passes", "bands", "-d", "1.2", "--progressive_ac")
    convert("ll-bands", "bands", "-d", "0")
    convert("ll-bands-sq", "bands", "-d", "0", "--responsive=1")
    for eff in range(1, 10):
        convert("ll-effort"+str(eff), "colour", "-d", "0", "-e", str(eff))
        convert("d1-effort"+str(eff), "colour", "-d", "1", "-e", str(eff))
    for i in range(14):
        convert("ll-predictor"+str(i), "small", "-d", "0", "-P", str(i))
    for i in range(42):
        convert("ll-colour"+str(i), "small", "-d", "0", "-C", str(i))
    for mode in ["grey", "grey16", "alpha", "rgba", "labels", "small"] + [f"edge{i}" for i in range(8)]:
        convert("ll-"+mode, mode, "-d", "0", "--container=1")
        convert("d2-"+mode, mode, "-d", "2")
    for i in (0, 1, 2):
        convert(f"jpeg{i}", f"jpeg{i}.jpg", "-j", "1")
    for i in range(4):
        convert(f"d-epf{i}", "colour", "-d", "2", f"--epf={i}")
        convert(f"ll-g{i}", "alpha", "-d", "0", "-g", str(i), "--responsive=1")
    for i in (2, 4, 8):
        convert(f"d-scale{i}", "colour", "-d", "1", f"--resampling={i}")
    for i in (100, 800, 3200):
        convert(f"d-noise{i}", "colour", "-d", "1", f"--photon_noise_iso={i}")
    for name, flags in [
        ("mod", ["-m", "1"]), ("dc1", ["--progressive_dc=1"]), ("dc2", ["--progressive_dc=2"]),
        ("ac", ["--progressive_ac"]), ("qac", ["--qprogressive_ac"]),
        ("progressive", ["-p"]), ("nogab", ["--gaborish=0"]), ("centre", ["--group_order=1"]),
    ]:
        convert("d-"+name, "colour", "-d", "1.4", *flags)
    convert("ll-motion", "motion.gif", "-d", "0")
    convert("d-patches", "labels", "-d", "2", "--patches=1")
    convert("ll-patches", "labels", "-d", "0", "--patches=1")
    convert("ll-responsive", "colour", "-d", "0", "--responsive=1")
    convert("ll-grey16-sq", "grey16", "-d", "0", "--responsive=1")


def reference_pixels(files):
    for file in files:
        out = lib / (file.stem+".png")
        subprocess.run([utility("djxl"), file, out, "--quiet", "--num_threads=2", "--bits_per_sample=8"],
                       check=True, timeout=40)
    for start in range(0, len(files), 25):
        subprocess.run([hsdecode, *files[start:start+25]], env=dict(os.environ, IMAGE_RGBA_DIR=str(hs)),
                       stdout=subprocess.DEVNULL, check=True, timeout=180)


def compare(files):
    errors = []
    rows = ["fixture\twidth\theight\tmax_HS\tmax_djxl\tdifferent_HS\tdifferent_djxl"]
    exact_hs = exact_lib = 0
    for file in files:
        p = subprocess.run([decode], input=file.read_bytes(), capture_output=True, timeout=40)
        if p.returncode:
            print(file.name, "failed", p.stderr.decode(errors="replace").strip()[:200])
            errors.append(file.name)
            continue
        dim, pixels = p.stdout.split(b"\n", 1)
        with Image.open(lib / (file.stem+".png")) as image:
            size = tuple(map(int, dim.split()))
            assert size == image.size, (file, size, image.size)
            expected = image.convert("RGBA").tobytes()
        if (size[0]*size[1] >= 256*1024 and shutil.which("taskset")
                and hasattr(os, "sched_getaffinity")):
            core = str(min(os.sched_getaffinity(0)))
            serial = subprocess.run(["taskset", "-c", core, decode], input=file.read_bytes(),
                                    capture_output=True, check=True, timeout=40)
            assert serial.stdout == p.stdout, f"one-core output mismatch for {file.name}"
        original = (hs / (file.name+".rgba")).read_bytes()
        loaded = np.frombuffer(pixels, dtype=np.uint8).astype(np.int16)

        def diff(reference):
            delta = np.abs(loaded - np.frombuffer(reference, dtype=np.uint8))
            return int(delta.max()), int(np.count_nonzero(delta))
        high, a = diff(original)
        other, b = diff(expected)
        exact_hs += int(not a)
        exact_lib += int(not b)
        rows.append("\t".join(map(str, [file.name, *size, high, other, a, b])))
        tolerance = 0 if file.stem.startswith(("ll-", "JxlLossless")) and "16" not in file.stem else 1
        # 0.17.0 writes RCT type 2's reconstructed green into blue. Require
        # both the original source bytes and djxl to agree with the port.
        transform = file.stem.removeprefix("ll-colour")
        rct2 = transform.isdigit() and int(transform) % 7 == 2
        if rct2:
            with Image.open(root / "source/small.png") as original_image:
                assert pixels == expected == original_image.convert("RGBA").tobytes()
        if other > tolerance or (high > tolerance and not rct2):
            print(file.name, f"max error Haskell {high} ({a} bytes), djxl {other} ({b} bytes)")
            errors.append(file.name)
    print(f"JPEG XL: {len(files)-len(errors)}/{len(files)} within tolerance, "
          f"{exact_hs} identical to Haskell, {exact_lib} identical to djxl")
    (root / "parity.tsv").write_text("\n".join(rows)+"\n")
    return int(not files or bool(errors))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reuse", action="store_true")
    parser.add_argument("--prepare", action="store_true")
    parser.add_argument("--prefix", default="")
    args = parser.parse_args()
    for directory in (samples, hs, lib):
        directory.mkdir(parents=True, exist_ok=True)
    if not args.reuse:
        encode()
    files = sorted(samples.glob(args.prefix+"*.jxl"))
    if not args.reuse:
        print(f"Generated {len(files)} JPEG XL fixtures")
        reference_pixels(files)
    if not args.prepare:
        sys.exit(compare(files))
