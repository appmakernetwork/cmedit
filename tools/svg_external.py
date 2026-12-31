#!/usr/bin/env python3
"""Compare CMeDit's static SVG output against two independent renderers.

Only run on the trusted local fixture and installed artwork trees. Each
drawing is copied to a separate working directory without other resources.
The fraction of pixels with RGB RMS error above 15% is the project's
icon metric. Also check a dark background and the two references together.
"""
import argparse
import csv
import hashlib
import io
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import numpy as np
from PIL import Image

from format_bench import ROOT, environment
from format_outputs import pam

CHECK = ROOT/"target/release/examples/svgcheck"
FONTS = ["--font-family", "DejaVu Serif", "--serif-family", "DejaVu Serif",
         "--sans-serif-family", "DejaVu Sans", "--monospace-family", "DejaVu Sans Mono"]
MAX_BYTES = 16 << 20
FIELDS = ["set", "file", "sha256", "width", "height", "resvg_white", "librsvg_white",
          "between_white", "resvg_dark", "librsvg_dark", "between_dark", "notes"]


def flatten(rgba, bg):
    a = np.asarray(rgba, dtype=np.float32)
    return bg + (a[:, :, :3]-bg)*(a[:, :, 3:4]/255)


def different(a, b):
    error = a - b
    pct = 100*(np.sum(error*error, axis=2) > 3*(255*.15)**2).mean()
    return f"{pct:.5f}"


def render(args, cwd, env):
    path = cwd/"out.png"
    with path.open("wb") as sink:
        subprocess.run(args, check=True, stdin=subprocess.DEVNULL, stdout=sink, env=env,
                       stderr=subprocess.DEVNULL, cwd=cwd, timeout=30)
    with Image.open(path) as image:
        if image.width*image.height > 2_000_000:
            raise ValueError("oversize comparison")
        return image.convert("RGBA")


def compare(data, width, checker=CHECK, fit_pixels=False):
    with tempfile.TemporaryDirectory() as home:
        cwd = Path(home)
        env = environment(cwd)
        (cwd/"case.svg").write_bytes(data)
        size = ["-w", str(width)] if width else []
        ref = render(["resvg", *FONTS, *size, "case.svg", "-c"], cwd, env)
        w, h = ref.size
        second = render(["rsvg-convert", "-w", str(w), "-h", str(h), "case.svg"], cwd, env)
        if second.size != ref.size:
            raise ValueError("reference size mismatch")
        mode = " pixels" if fit_pixels else ""
        job = f"case.svg {w} {h} ours.pam{mode}\n"
        result = subprocess.run([checker], input=job, text=True, check=True, env=env, cwd=cwd,
                                capture_output=True, timeout=30)
        status = result.stdout.strip().split(maxsplit=4)
        if not status or status[0] != "OK":
            raise ValueError("CMeDit render failed")
        pic = pam((cwd/"ours.pam").read_bytes())
        if pic.size != ref.size:
            raise ValueError("CMeDit size mismatch")
        stats = []
        for bg in [255, 0]:
            a, b, c = (flatten(image, bg) for image in (pic, ref, second))
            stats.extend([different(a, b), different(a, c), different(b, c)])
        return [w, h, *stats, status[4]]


def corpus(ref, icons_only):
    if icons_only:
        yield "icons", Path("/usr/share/icons"), icons_only
        return
    yield "fixtures", ref/"docs/plans/bench/svg", 0
    yield "icons", Path("/usr/share/icons"), 256
    yield "wallpapers", Path("/usr/share/backgrounds/gnome"), 960


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--svgcheck", type=Path, default=CHECK, help="release SVG pixel adapter")
    p.add_argument("--fit-pixels", action="store_true",
                   help="fit both axes to the output dimensions instead of using Haskell width scaling")
    p.add_argument("--icons-only", type=int, metavar="WIDTH", help="repeat only the installed icon set at this width")
    p.add_argument("--reference", type=Path, default=Path(os.environ.get("REFERENCE", "../cmedit-haskell")))
    args = p.parse_args()
    if args.icons_only is not None and not 1 <= args.icons_only <= 1024:
        p.error("choose an icon width from 1 to 1024")
    checker = args.svgcheck.resolve()
    if not checker.exists() or not all(shutil.which(name) for name in ["resvg", "rsvg-convert"]):
        p.error("build the release example svgcheck and install resvg and rsvg-convert")
    with args.output.open("w", encoding="utf-8", newline="") as f:
        writer = csv.writer(f, delimiter="\t", lineterminator="\n")
        writer.writerow(FIELDS)
        for name, folder, width in corpus(args.reference, args.icons_only):
            cache = {}
            files = sorted(folder.rglob("*.svg"))
            if not files:
                raise ValueError(f"no {name} in {folder}")
            for i, path in enumerate(files, 1):
                with path.open("rb") as stream:
                    data = stream.read(MAX_BYTES + 1)
                if len(data) > MAX_BYTES:
                    raise ValueError(f"oversized SVG in {name}")
                sha = hashlib.sha256(data).hexdigest()
                if sha not in cache:
                    try:
                        cache[sha] = compare(data, width, checker, args.fit_pixels)
                    except subprocess.CalledProcessError as exc:
                        cache[sha] = [""]*8 + [f"error {Path(exc.cmd[0]).name} exited {exc.returncode}"]
                    except (subprocess.SubprocessError, OSError, ValueError) as exc:
                        cache[sha] = [""]*8 + ["error " + str(exc).splitlines()[0][:100]]
                writer.writerow([name, path.relative_to(folder), sha, *cache[sha]])
                if i % 250 == 0 or i == len(files):
                    print(name, i, "paths", len(cache), "distinct inputs", flush=True)
                    f.flush()


if __name__ == "__main__":
    main()
