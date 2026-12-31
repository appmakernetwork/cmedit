"""Independent, untimed checks of full pages and resampled scan pixels."""

import gzip
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import zlib

import numpy as np
from PIL import Image

from measure import BIN, EDITORS, S, environment


def page_check(path, page, dpi, build):
    with tempfile.TemporaryDirectory() as d:
        root = Path(d)
        out = root / "page.pam"
        job = f"{path}\t{page}\t{dpi}\t{out}\n"
        result = subprocess.run(
            [BIN / (build + "-pdfcheck")],
            input=job,
            text=True,
            stdout=subprocess.PIPE,
            cwd=root,
            env=environment(root),
            check=True,
            timeout=30,
        )
        fields = result.stdout.rstrip().split("\t")
        if fields[0] != "OK":
            raise ValueError(result.stdout)
        return {
            "sha256": hashlib.sha256(out.read_bytes()).hexdigest(),
            "warning": fields[-1],
        }


def all_pages(cases):
    checked = {}
    for key in cases:
        path = S / "docs" / (key + ".pdf")
        count = 1
        if cases[key]["category"] == "installed":
            info = subprocess.check_output(["pdfinfo", path], text=True)
            count = int(re.search(r"^Pages:\s+(\d+)", info, re.M)[1])
        for page in range(1, count + 1):
            for dpi in (72, 144):
                control, updated = [page_check(path, page, dpi, b) for b in EDITORS]
                if control != updated:
                    raise ValueError(f"Changed {key} page {page} at {dpi} dpi")
                checked[f"{key} {page} {dpi}"] = updated
    return checked


def integrate(samples, length):
    """Resample axis 1 with exact integer overlap. Divide only after both axes."""
    n = samples.shape[1]
    index, remainder = divmod(np.arange(length + 1, dtype=np.uint64) * n, length)
    edge = np.minimum(index, n - 1)
    result = np.empty((samples.shape[0], length, samples.shape[2]), dtype=np.uint64)
    for start in range(0, len(samples), 64):
        band = samples[start : start + 64]
        prefix = np.zeros((len(band), n + 1, samples.shape[2]), dtype=np.uint64)
        np.cumsum(band, axis=1, out=prefix[:, 1:])
        integral = prefix[:, index] * length + band[:, edge] * remainder[None, :, None]
        result[start : start + len(band)] = np.diff(integral, axis=1)
    return result


def average(samples, w, h):
    area = samples.shape[0] * samples.shape[1]
    x = integrate(samples, w)
    xy = integrate(x.transpose(1, 0, 2), h).transpose(1, 0, 2)
    return ((xy + area // 2) // area).astype(np.uint8)


def scan_check(key):
    # Only the three known synthetic fixtures. Their one opaque 8-bit
    # image covers the entire page with no crop, mask, LUT or predictor.
    path = S / "docs" / (key + ".pdf")
    source = path.read_bytes()
    spec = re.search(
        rb"/Subtype /Image /Width (\d+) /Height (\d+) /ColorSpace /Device(Gray|RGB) [^\n]+\nstream\n",
        source,
    )
    w, h = map(int, spec.groups()[:2])
    channels = 1 if spec[3] == b"Gray" else 3
    raw = zlib.decompress(source[spec.end() :])
    original = np.frombuffer(raw, dtype=np.uint8).reshape(h, w, channels)
    commands = {
        "current": [BIN / "current-ppm", path],
        "pdftoppm": ["pdftoppm", "-singlefile", "-r", "144", path],
        "pdftocairo": ["pdftocairo", "-singlefile", "-r", "144", "-png", path, "-"],
    }
    report = {}
    expected = None
    for name, cmd in commands.items():
        with tempfile.TemporaryDirectory() as d:
            data = subprocess.check_output(
                cmd, cwd=d, env=environment(Path(d)), timeout=30
            )
        with Image.open(io.BytesIO(data)) as im:
            if expected is None:
                expected = average(original, *im.size)
            actual = np.array(im.convert("RGB"))
        if actual.shape[:2] != expected.shape[:2]:
            raise ValueError("renderer changed dimensions")
        delta = np.abs(actual.astype(np.int16) - expected)
        report[name] = {
            "mean_abs_channel": float(delta.mean()),
            "max": int(delta.max()),
            "pct_above_38": float((delta.max(axis=2) > 38).mean() * 100),
        }
    return report


def main(root):
    cases = json.loads((root / "inputs.json").read_text())["inputs"]
    pages = all_pages(cases)
    print(
        "Identical PAM and warnings",
        len(pages),
        "page and resolution pairs",
        flush=True,
    )
    scans = {k: scan_check(k) for k in ("scan", "spread", "inset")}
    print("Box filter checks", scans, flush=True)
    report = dict(pages=pages, scans=scans)
    (root / "checks.json.gz").write_bytes(
        gzip.compress(json.dumps(report, sort_keys=True).encode(), mtime=0)
    )


if __name__ == "__main__":
    main(Path(sys.argv[1]))
