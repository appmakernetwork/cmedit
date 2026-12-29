"""Cross-check full-size installed JPEG XL images, retaining only metrics."""
from pathlib import Path
import os
import subprocess
import tempfile
import hashlib
import sys
import numpy as np
from PIL import Image
from jxl_parity import utility, hsdecode, root

rust = Path("target/release/examples/image_decode")


def run(cmd, folder):
    result = subprocess.run(cmd, env=dict(os.environ, IMAGE_RGBA_DIR=str(folder)),
                            capture_output=True, text=True, timeout=90)
    if result.returncode:
        raise RuntimeError(result.stderr[:320])
    return result.stdout


def compare(path):
    with tempfile.TemporaryDirectory(dir=root) as dst:
        tmp = Path(dst)
        ref = tmp/"expected.png"
        run([utility("djxl"), path, ref, "--num_threads=2", "--quiet", "--bits_per_sample=8"], tmp)
        with Image.open(ref) as image:
            w, h = image.size
            if w*h > 16777216:
                raise RuntimeError("unsupported wallpaper dimensions")
            c = np.array(image.convert("RGBA")).reshape(-1, 4)
        output = tmp / (path.name+".rgba")
        run([hsdecode, path], tmp)
        hs = output.rename(tmp/"reference.rgba")
        info = run([rust, path], tmp)
        assert f", {w}x{h}," in info, info
        assert hs.stat().st_size == output.stat().st_size == w*h*4
        a = np.memmap(output, dtype="uint8", mode="r").reshape(-1, 4)
        b = np.memmap(hs, dtype="uint8", mode="r").reshape(-1, 4)
        max_hs = max_lib = count_hs = count_lib = 0
        for i in range(0, w*h, 1 << 18):
            part = slice(i, i+(1 << 18))
            actual = a[part].astype(np.int16)
            delta = np.abs(actual-b[part])
            max_hs = max(max_hs, int(delta.max()))
            count_hs += int(np.count_nonzero(delta))
            delta = np.abs(actual-c[part])
            max_lib = max(max_lib, int(delta.max()))
            count_lib += int(np.count_nonzero(delta))
        return [path.name, w, h, max_hs, max_lib, count_hs, count_lib,
                hashlib.sha256(path.read_bytes()).hexdigest()]


if __name__ == "__main__":
    files = list(map(Path, sys.argv[1:])) or sorted(Path("/usr/share/backgrounds/gnome").glob("*.jxl"))
    if not files:
        sys.exit("No wallpapers found. Supply JPEG XL paths to tools/jxl_large.py.")
    root.mkdir(parents=True, exist_ok=True)
    failed = 0
    with (root / "large.tsv").open("w") as log:
        print("fixture\twidth\theight\tmax_HS\tmax_djxl\tdifferent_HS\tdifferent_djxl\tsha256", file=log)
        for path in files:
            try:
                row = compare(path)
                print(*row, file=log, sep="\t", flush=True)
                print(*row[:-1], flush=True)
                if max(row[3:5]) > 1:
                    failed += 1
            except (AssertionError, RuntimeError, subprocess.TimeoutExpired, ValueError) as error:
                failed += 1
                print(path.name, error, flush=True)
    print(f"{len(files)-failed}/{len(files)} large JPEG XL files within one channel level")
    sys.exit(int(failed > 0))
