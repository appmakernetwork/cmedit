#!/usr/bin/env python3
"""Compare a pair of builds with isolated, generated inputs. See README.md."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
from statistics import median
import subprocess
import tempfile
from time import monotonic

import pty_workflows as w
from pty_pdf import make_pdf
from pty_docthumbs_bench import measure


def startup():
    times = []
    for _ in range(7):
        with tempfile.TemporaryDirectory() as home:
            start = monotonic()
            s = w.pj.Session(home)
            try:
                w.wait(s, lambda t: "Quit" in t)
                times.append((monotonic() - start) * 1000)
                s.send(b"\x11")
                assert s.wait_exit() and s.status == 0
            finally:
                s.close()
    return {"first_launch_ms": times[0], "startup_p50_ms": median(times)}


def quick(bench):
    values = {}
    for _ in range(5):
        out = subprocess.check_output([bench, "quick"], text=True)
        for q, ms, mib in re.findall(r"^(\w+): (\d+) ms, (\d+) MB allocated", out, re.M):
            values.setdefault(f"picker_{q}_ms", []).append(int(ms))
            values.setdefault(f"picker_{q}_mib", []).append(int(mib))
    if len(values) != 12:
        raise RuntimeError("expected six queries from bench quick")
    return {k: median(xs) for k, xs in values.items()}


def reader(s, home):
    s.send(b"\x1b2")
    w.wait_page(s, 1)
    s.send(b"]")
    w.wait_page(s, 2)
    times = []
    for _ in range(30):
        w.send(s, b"\x1b1", "[1/2] data.csv")
        start = monotonic()
        s.send(b"\x1b2")
        w.wait_page(s, 2)
        times.append((monotonic() - start) * 1000)
    return {"pdf_revisit_p50_ms": median(times), "pdf_revisit_p95_ms": sorted(times)[28]}


def collect(bench):
    metrics = startup()
    metrics.update(quick(bench))
    pdf = make_pdf(4)
    with tempfile.TemporaryDirectory() as home:
        path = Path(home, "four.pdf")
        path.write_bytes(pdf)
        metrics.update(measure(str(path), 100))
    grid = {"data.csv": b"a,b\n1,2\n", "sample.pdf": pdf}
    metrics.update(w.run(reader, grid))
    metrics.update(w.run(w.bench, {**grid, **{f"note{i}.txt": b"text\n" for i in range(98)}}))
    metrics.update(w.run(w.save_bench, {
        f"item{i}.txt": b"item%d\n" % i + b"body0123456789!\n" * 65536 for i in range(1, 9)}))
    # The shell fixture sets environment variables, so run it last.
    metrics.update(w.terminal_search())
    return {k: round(v, 3) for k, v in metrics.items()}


def report(path, previous, current):
    """Keep a readable report beside the machine-readable release data."""
    rows = [
        ("First launch", "first_launch_ms"),
        ("Startup median", "startup_p50_ms"),
        ("Quick Open, editor", "picker_editor_ms"),
        ("Quick Open, editor allocation", "picker_editor_mib"),
        ("Folder during thumbnail generation, p95", "folder_p95_ms"),
        ("Return to PDF, median", "pdf_revisit_p50_ms"),
        ("Return to PDF, p95", "pdf_revisit_p95_ms"),
        ("Cycle 100 documents, p95", "cycle_p95_ms"),
        ("Previous document, p95", "last_p95_ms"),
        ("Resident memory after switching", "switch_rss_kib"),
        ("Save eight 1 MiB documents", "save_8_mib_ms"),
        ("Search during terminal output", "terminal_search_ms"),
    ]
    lines = ["# CMeDit performance scorecard", "",
             "Lower values are better. Short timings can vary between runs.", "",
             "| Measurement | Previous | Current | Change |",
             "|---|---:|---:|---:|"]
    for title, key in rows:
        if key not in current:
            continue
        scale, unit = ((1024, "MiB") if key.endswith("kib") else
                       (1, "MiB") if key.endswith("mib") else (1, "ms"))
        old, now = previous.get(key), current[key]
        before = f"{old/scale:g} {unit}" if old is not None else "—"
        change = f"{now/old-1:+.1%}" if old else "—"
        lines.append(f"| {title} | {before} | {now/scale:g} {unit} | {change} |")
    lines += ["", "Quick Open uses the median of five runs on 50,000 synthetic paths. "
              "Startup uses seven new processes with clean home directories and the normal OS file cache. "
              "Interactive measurements include the PTY emulator. Save and search timings are single samples.", ""]
    path.write_text("\n".join(lines), encoding="utf-8")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=Path("./cmedit"))
    parser.add_argument("--bench", type=Path, default=Path("dist-scorecard/bench"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--compare", type=Path)
    args = parser.parse_args()
    previous = json.loads(args.compare.read_text())["metrics"] if args.compare else {}
    binary = str(args.binary.resolve())
    w.pj.BINARY = os.environ["CMEDIT_BIN"] = binary
    results = collect(str(args.bench.resolve()))
    record = {"schema": 1, "platform": platform.platform(),
              "binary_sha256": hashlib.sha256(args.binary.read_bytes()).hexdigest(),
              "bench_sha256": hashlib.sha256(args.bench.read_bytes()).hexdigest(),
              "metrics": results}
    args.output.write_text(json.dumps(record, sort_keys=True, indent=2) + "\n")
    report(args.output.with_suffix(".report.md"), previous, results)
    print(f"{'metric':<26} {'previous':>10} {'current':>10} {'change':>9}")
    for key, value in results.items():
        old = previous.get(key)
        delta = f"{value / old - 1:+.1%}" if old else ""
        print(f"{key:<26} {str(old) if old is not None else '':>10} {value:>10} {delta:>9}")


if __name__ == "__main__":
    main()
