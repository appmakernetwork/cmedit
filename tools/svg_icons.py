"""Sweep local SVG icons through both CMeDit implementations.

Build the two job adapters with make svg-parity first. Process small batches
so the temporary RGBA files stay bounded independent of the icon count.
The Haskell driver draws filters containing morphology or lighting as
unfiltered artwork. Verify that fallback separately and require both
independent renderers to agree with the full effect on light and dark.
For a missing font require the unchanged source to match librsvg and
check both CMeDit versions and resvg with fontconfig's substitute named explicitly.
"""
from pathlib import Path
import re
import subprocess
import tempfile
import sys

import numpy as np

from format_bench import environment
from format_outputs import pam
from svg_external import FONTS, MAX_BYTES, different, flatten, render

rust = Path("target/release/examples/svgcheck").resolve()
haskell = Path("target/svgcheck-hs/driver").resolve()
LIMIT = 1.0
MATTES = ((255, "white"), (0, "dark"))
FILTER_CHECKS = {"unfiltered", "resvg_white", "resvg_dark", "librsvg_white", "librsvg_dark"}
FONT_CHECKS = {"pinned_rust_changed", "original_librsvg_white", "original_librsvg_dark",
               "pinned_haskell_white", "pinned_haskell_dark", "pinned_resvg_white", "pinned_resvg_dark"}


def rgb(path):
    data = np.frombuffer(path.read_bytes().split(b"ENDHDR\n", 1)[1], dtype=np.uint8)
    rgba = data.reshape(-1, 4).astype(np.float32)
    return 255 + (rgba[:, :3] - 255) * (rgba[:, 3:4] / 255)


def filter_checks(src, width, actual, old):
    """Keep the Haskell geometry check and add two independent colour checks."""
    with src.open("rb") as stream:
        data = stream.read(MAX_BYTES + 1)
    if len(data) > MAX_BYTES:
        return {}
    # Haskell's Svg.hs resolves a filter containing an unknown primitive
    # to the unfiltered source. Trigger that path on a disposable copy.
    fallback = data.replace(b"feMorphology", b"feUnsupportedMorphology").replace(
        b"feDiffuseLighting", b"feUnsupportedDiffuseLighting")
    if fallback == data:
        return {}
    with tempfile.TemporaryDirectory() as home:
        cwd = Path(home)
        env = environment(cwd)
        (cwd/"case.svg").write_bytes(fallback)
        subprocess.run([rust], input=f"case.svg {width} {width} fallback.pam\n",
                       text=True, check=True, cwd=cwd, env=env, timeout=30, capture_output=True)
        out = pam((cwd/"fallback.pam").read_bytes())
        previous = pam(old.read_bytes())
        original = pam(actual.read_bytes())
        size = (width, width)
        if any(pic.size != size for pic in (out, previous, original)):
            raise ValueError(f"Wrong image size for {src}")
        checks = {"unfiltered": float(different(flatten(out, 255), flatten(previous, 255)))}
        (cwd/"case.svg").write_bytes(data)
        for name, cmd in (("resvg", ["resvg", *FONTS, "-w", str(width), "case.svg", "-c"]),
                          ("librsvg", ["rsvg-convert", "-w", str(width), "case.svg"])):
            ref = render(cmd, cwd, env)
            if ref.size != size:
                return {}
            for bg, label in MATTES:
                checks[name+"_"+label] = float(different(flatten(original, bg), flatten(ref, bg)))
        return checks


def font_checks(src, width, actual):
    """Isolate a single plain family declaration, without changing any other markup."""
    with src.open("rb") as stream:
        data = stream.read(MAX_BYTES + 1)
    if len(data) > MAX_BYTES or not re.search(rb"<text\s", data) or data.count(b"font-family") != 1:
        return {}
    match = re.search(rb"""(?<![\w-])font-family\s*:\s*([A-Za-z][A-Za-z0-9 ._-]{0,79})(?=["';])""", data)
    if not match:
        return {}
    family = match[1].strip()
    with tempfile.TemporaryDirectory() as home:
        cwd = Path(home)
        env = environment(cwd)
        name = subprocess.check_output(["fc-match", "-f", "%{family[0]}", "--", family.decode("ascii")],
                                       cwd=cwd, env=env, timeout=10)
        if name == family or not re.fullmatch(rb"[A-Za-z][A-Za-z0-9 ._-]{0,79}", name):
            return {}
        original = pam(actual.read_bytes())
        if original.size != (width, width) or not original.getbbox():
            return {}
        case = cwd/"case.svg"
        case.write_bytes(data)
        refs = {"original_librsvg": render(["rsvg-convert", "-w", str(width), "case.svg"], cwd, env)}
        case.write_bytes(data[:match.start(1)] + name + data[match.end(1):])
        for tag, binary in (("pinned_rust", rust), ("pinned_haskell", haskell)):
            output = tag + ".pam"
            result = subprocess.run([binary], input=f"case.svg {width} {width} {output}\n", cwd=cwd,
                                    env=env, capture_output=True, text=True, check=True, timeout=30)
            if not result.stdout.startswith("OK "):
                return {}
            refs[tag] = pam((cwd/output).read_bytes())
        refs["pinned_resvg"] = render(["resvg", *FONTS, "-w", str(width), "case.svg", "-c"], cwd, env)
        if any(r.size != original.size or not r.getbbox() for r in refs.values()):
            return {}
        if refs.pop("pinned_rust").tobytes() != original.tobytes():
            return {}
        checks = {"pinned_rust_changed": 0.}
        for tag, ref in refs.items():
            for bg, label in MATTES:
                checks[tag+"_"+label] = float(different(flatten(original, bg), flatten(ref, bg)))
        return checks


def passes(pct, checks):
    if 0 <= pct <= LIMIT:
        return True
    if not LIMIT < pct <= 100 or not all(0 <= v <= LIMIT for v in checks.values()):
        return False
    return (checks.keys() == FILTER_CHECKS or
            (checks.keys() == FONT_CHECKS and checks["pinned_rust_changed"] == 0))


def batch(paths, width):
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
                checks = {}
                if pct > LIMIT:
                    checks = filter_checks(src, width, a, b) or font_checks(src, width, a)
                yield src, pct, checks
            else:
                yield src, -1 if not a.exists() else -2, {}


if __name__ == "__main__":
    icons = sorted(Path(sys.argv[1] if len(sys.argv) > 1 else "/usr/share/icons").rglob("*.svg"))
    width = int(sys.argv[2]) if len(sys.argv) > 2 else 256
    results = []
    confirmed = 0
    failed = 0
    with Path("target/icon-comparison.tsv").open("w") as report:
        print("file\tdifferent_pct\tindependent_checks", file=report)
        for i in range(0, len(icons), 40):
            for name, diff, checks in batch(icons[i:i + 40], width):
                detail = " ".join(f"{key}={v:.5f}" for key, v in checks.items())
                print(f"{name}\t{diff:.4f}\t{detail}", file=report)
                if not passes(diff, checks):
                    failed += 1
                elif checks:
                    confirmed += 1
                    print(f"Independent comparison for {name} {detail}")
                results.append((diff, name))
            report.flush()
    print(f"{sum(0 <= x <= 1 for x, _ in results)} / {len(icons)} within 1% of Haskell, "
          f"{confirmed} independently verified differences, "
          f"{sum(x == -1 for x, _ in results)} Rust errors, "
          f"{sum(x == -2 for x, _ in results)} Haskell errors")
    for x, path in sorted(results, reverse=True)[:15]:
        print(f"{x:6.2f}%  {path}")
    if not results or failed:
        raise SystemExit("SVG icon render failed, unverified difference over 1%, or no icons found")
