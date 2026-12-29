"""Measure PDF selection preparation on Linux, independent of raster speed."""
import argparse
import hashlib
import json
from pathlib import Path
import statistics
import subprocess
import time

from pdf_selection import pdf, ROOT


def sample(binary, page, count):
    start = time.perf_counter_ns()
    with subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        proc.stdin.write(f"{page}\n".encode())
        proc.stdin.close()
        # The adapter writes the page header once the scene is available,
        # before serialising the per-character data. The pipe stays full
        # until we have recorded the high-water mark.
        header = proc.stdout.readline()
        ms = (time.perf_counter_ns() - start) / 1e6
        if header != f"P\t{page}\n".encode():
            raise RuntimeError("no PDF selection data")
        status = Path("/proc", str(proc.pid), "status").read_text()
        peak = int(status.partition("VmHWM:")[2].split()[0])
        digest = hashlib.sha256()
        seen = 0
        for line in proc.stdout:
            if not line.startswith(b"G\t"):
                raise RuntimeError(f"unexpected output {line[:80]!r}")
            seen += 1
            digest.update(line)
        if proc.wait() or seen != count:
            raise RuntimeError(f"{binary} produced {seen} of {count} glyphs")
    return {"ms": ms, "peak_kib": peak, "glyph_sha256": digest.hexdigest()}


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--runs", type=int, default=5)
    cli.add_argument("--previous", type=Path, help="previous release build of examples/pdfselect")
    cli.add_argument("--output", type=Path, default=ROOT / "bench.json")
    args = cli.parse_args()
    if args.runs < 1:
        cli.error("--runs must be positive")
    ROOT.mkdir(parents=True, exist_ok=True)
    page = ROOT / "dense.pdf"
    # Text rendering mode 3, as in the text layer of a scanned book.
    line = "Sample Type " * 140
    count = len(line) * 100
    page.write_bytes(pdf("\n".join(
        f"BT 3 Tr /F1 0.55 Tf 10 {700-i*5} Td ({line}) Tj ET" for i in range(100))))
    bins = {"current": Path("target/release/examples/pdfselect")}
    if args.previous:
        bins["previous"] = args.previous
    results = {label: [] for label in bins}
    for i in range(args.runs):
        for label in (bins if i % 2 else reversed(bins)):
            results[label].append(sample(bins[label], page, count))
    if len({s["glyph_sha256"] for group in results.values() for s in group}) != 1:
        raise RuntimeError("PDF selection data differs across samples")
    for name, data in results.items():
        ms = statistics.median(s["ms"] for s in data)
        rss = statistics.median(s["peak_kib"] for s in data)
        print(f"{name} {count} glyphs, median {ms:.2f} ms, median peak {rss/1024:.2f} MiB")
    args.output.parent.mkdir(exist_ok=True, parents=True)
    args.output.write_text(json.dumps({"glyphs": count, "samples": results}, indent=2) + "\n")


if __name__ == "__main__":
    main()
