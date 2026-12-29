"""Time PDF scene creation and rasterization on synthetic scans, checking pixels."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import statistics
import subprocess
import tempfile

import numpy as np

from pdf_parity import reference

ROOT = Path("target/pdf-raster")
REF = Path(os.getenv("REFERENCE", "../cmedit-haskell"))
RUST = Path("target/release/examples/pdfcheck")
HASKELL = (ROOT / "reference/driver").resolve()


def fixtures(folder):
    page_doc = runpy.run_path(str(REF / "docs/plans/bench/gen_pdfrender.py"))["page_doc"]
    # Repeated fine lines, bars and gradients expose aliasing when zoomed out.
    # The inset has the same source dimensions as the scan at 1/12 its size.
    for kind, w, h, space, points in [
            ("scan", 3072, 4096, "Gray", (432, 576)),
            ("inset", 3072, 4096, "RGB", (36, 48)),
            ("spread", 2400, 1800, "RGB", (432, 324))]:
        x, y = np.ogrid[:w, :h]
        gray = np.where((x % 211 < 4) | ((y % 23 < 3) & (x % 41 < 31)),
                        13, 223 + ((x // 11 + y // 29) % 32)).T.astype("uint8")
        if space == "RGB":
            gray = np.stack([gray, gray ^ 31, np.roll(gray, 3, axis=1)], axis=2)
        attrs = (f"/Type /XObject /Subtype /Image /Width {w} /Height {h} "
                 f"/ColorSpace /Device{space} /BitsPerComponent 8")
        wide, tall = points
        stream = f"q {wide} 0 0 {tall} 0 0 cm /I Do Q"
        page = page_doc(stream, "/XObject << /I 5 0 R >>", media=f"[0 0 {wide} {tall}]",
                        extra_objs=[(5, (attrs, gray.tobytes()))])
        path = folder / f"{kind}.pdf"
        page.write(path)
        yield path


def measure(binary, path, output):
    job = f"{path}\t1\t144\t{output}\n"
    p = subprocess.run([ROOT / "rss", binary], input=job, text=True, capture_output=True,
                       check=True, timeout=90)
    row = p.stdout.strip().split("\t")
    if row[:2] != ["OK", str(output)] or row[-1] != "-":
        raise RuntimeError(p.stdout + p.stderr)
    raw = output.read_bytes().split(b"ENDHDR\n", 1)[1]
    data = {"scene_ms": float(row[2]), "raster_ms": float(row[3]),
            "peak_kib": int(re.search(r"peak_rss_kib=(\d+)", p.stderr)[1]),
            "sha256": hashlib.sha256(raw).hexdigest()}
    return data, np.frombuffer(raw, dtype=np.uint8).reshape((-1, 4))


def compare(actual, expected):
    assert actual.shape == expected.shape
    error = (actual.astype("int32") - expected.astype("int32"))[:, :3]
    return {"max_byte_error": int(np.max(np.abs(error))),
            "different_pct": 100 * float(np.mean(np.sum(error * error, axis=1) > 3 * (255 * .15) ** 2))}


def run(args):
    ROOT.mkdir(parents=True, exist_ok=True)
    subprocess.run([os.getenv("CC", "cc"), "-O2", "tools/decoder_rss.c", "-o", ROOT / "rss"], check=True)
    if args.haskell is None:
        reference("PdfRenderCheck.hs", HASKELL, optimization="-O2")
    bins = {"Rust": RUST, "Haskell": args.haskell or HASKELL}
    if args.previous:
        bins["Previous"] = args.previous
    report = {"sha256": {k: hashlib.sha256(p.read_bytes()).hexdigest() for k, p in bins.items()},
              "cpus": sorted(os.sched_getaffinity(0)),
              "runs": args.runs, "workloads": []}
    with tempfile.TemporaryDirectory(dir=ROOT) as temp:
        folder = Path(temp)
        for path in fixtures(folder):
            runs = {label: [] for label in bins}
            output = {}
            names = list(bins)
            for i in range(args.runs):
                for label in names:
                    result, pixels = measure(bins[label], path, folder / "out.pam")
                    runs[label].append(result)
                    output[label] = pixels
                names = names[1:] + names[:1]
            diff = {key: compare(value, output["Haskell"]) for key, value in output.items()
                    if key != "Haskell"}
            for key, samples in runs.items():
                assert len({s["sha256"] for s in samples}) == 1
                ms = statistics.median(s["scene_ms"] + s["raster_ms"] for s in samples)
                mib = statistics.median(s["peak_kib"] for s in samples) / 1024
                print(f"{path.name} {key} {ms:.1f} ms, {mib:.2f} MiB", diff.get(key, ""), flush=True)
            if runs["Rust"][0]["sha256"] != runs["Haskell"][0]["sha256"]:
                raise RuntimeError(f"{path.name} did not match Haskell byte for byte")
            report["workloads"].append({"file": path.name, "samples": runs, "vs_haskell": diff})
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--runs", type=int, default=5)
    cli.add_argument("--previous", type=Path, help="a saved release build of examples/pdfcheck")
    cli.add_argument("--haskell", type=Path, help="reuse a built PdfRenderCheck adapter")
    cli.add_argument("--output", type=Path, default=ROOT / "bench.json")
    args = cli.parse_args()
    if args.runs <= 0:
        cli.error("Use a positive run count")
    run(args)
