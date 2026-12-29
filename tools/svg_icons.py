"""Sweep local SVG icons through both CMeDit implementations.

Build the two job adapters with make svg-parity first. Process small batches
so the temporary RGBA files stay bounded independent of the icon count.
"""
from pathlib import Path
import subprocess
import tempfile
import sys

import numpy as np

rust = Path("target/release/examples/svgcheck").resolve()
haskell = Path("target/svgcheck-hs/driver").resolve()
icons = sorted(Path(sys.argv[1] if len(sys.argv) > 1 else "/usr/share/icons").rglob("*.svg"))
width = int(sys.argv[2]) if len(sys.argv) > 2 else 256


def rgb(path):
    data = np.frombuffer(path.read_bytes().split(b"ENDHDR\n", 1)[1], dtype=np.uint8)
    rgba = data.reshape(-1, 4).astype(np.float32)
    return 255 + (rgba[:, :3] - 255) * (rgba[:, 3:4] / 255)


def batch(paths):
    with tempfile.TemporaryDirectory() as root:
        folder = Path(root)
        for i, src in enumerate(paths):
            (folder / f"{i}.svg").symlink_to(src.resolve())
        for binary, suffix in [(rust, "rust"), (haskell, "hs")]:
            jobs = "".join(f"{i}.svg {width} {width} {i}.{suffix}\n" for i in range(len(paths)))
            subprocess.run([binary], input=jobs, text=True, check=True, timeout=120,
                           stdout=subprocess.DEVNULL, cwd=root)
        for i, src in enumerate(paths):
            a, b = folder / f"{i}.rust", folder / f"{i}.hs"
            if a.exists() and b.exists():
                delta = rgb(a) - rgb(b)
                pct = 100 * (np.sum(delta * delta, axis=1) > 3 * (255 * .15) ** 2).mean()
                yield src, pct
            else:
                yield src, -1 if not a.exists() else -2


if __name__ == "__main__":
    results = []
    with Path("target/icon-comparison.tsv").open("w") as report:
        print("file\tdifferent_pct", file=report)
        for i in range(0, len(icons), 40):
            for name, diff in batch(icons[i:i + 40]):
                print(f"{name}\t{diff:.4f}", file=report)
                results.append((diff, name))
            report.flush()
    print(f"{sum(0 <= x <= 1 for x, _ in results)} / {len(icons)} within 1%, "
          f"{sum(x == -1 for x, _ in results)} Rust errors, "
          f"{sum(x == -2 for x, _ in results)} Haskell errors")
    for x, path in sorted(results, reverse=True)[:15]:
        print(f"{x:6.2f}%  {path}")
    if not results or any(not 0 <= x <= 1 for x, _ in results):
        raise SystemExit("SVG icon render failed, differed by over 1%, or no icons found")
