"""First visible text edit across Linux PTYs that ignore every terminal probe."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import select
import shutil
import statistics
import subprocess
import tempfile
import time

import pty_session as pty
from compare import BINS, describe, rss, workloads
from format_bench import digest

MARKER = b"BENCHMARK"
EDIT = "λ".encode()
FLAGS = {
    "Previous": [], "Rust": [],
    "Vim": ["-N", "-n", "-u", "NONE", "-i", "NONE", "--noplugin"],
    "nano": ["--ignorercfiles"],
}


def receive(session, marker):
    """Stop on the same literal UTF-8 bytes, independent of frame protocol."""
    until = time.monotonic() + 15
    output = bytearray()
    while len(output) < 2 << 20 and time.monotonic() < until:
        if not select.select([session.fd], [], [], 0.2)[0]:
            continue
        start = max(0, len(output) - len(marker))
        data = os.read(session.fd, 65536)
        if not data:
            break
        output.extend(data)
        if output.find(marker, start) >= 0:
            return
    raise RuntimeError(f"missing {marker!r} in {pty.BINARY}: {output[-400:]!r}")


def sample(exe, name, filename, body, timed):
    pty.BINARY = str(exe)
    with tempfile.TemporaryDirectory(prefix="cm-edit-") as home:
        path = Path(home)/filename
        path.write_bytes(body)
        if timed:
            start = time.perf_counter_ns()
        child = pty.Session(home, [*FLAGS[name], filename], rows=40, cols=120,
                            extra_env={"LC_ALL": "C.UTF-8"})
        try:
            receive(child, MARKER)
            if timed:
                seen = time.perf_counter_ns()
            child.send((b"i" if name == "Vim" else b"") + EDIT)
            receive(child, EDIT)
            if timed:
                edited = time.perf_counter_ns()
                memory = rss(child)
            # Save and quit outside the timing interval. Refuse a fast
            # terminal echo if the edit never reached the intended position.
            if name == "Vim":
                child.send(b"\x1b:wq\r")
            else:
                child.send(b"\x13")
                receive(child, b"Wrote" if name == "nano" else b"Saved")
                child.send(b"\x18" if name == "nano" else b"\x11")
            if not child.wait_exit(10) or child.status != 0 or path.read_bytes() != EDIT + body:
                raise RuntimeError(f"{name} did not save the expected edit to {filename}")
            if timed:
                return dict(text_ms=(seen-start)/1e6, edit_ms=(edited-start)/1e6,
                            peak_rss_mib=memory["VmHWM"], rss_mib=memory["VmRSS"])
        finally:
            child.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous", type=Path, required=True)
    parser.add_argument("--runs", type=int, default=12)
    parser.add_argument("--preflight", action="store_true")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if not args.preflight and (args.runs < 2 or not args.output):
        parser.error("specify --output and at least two runs")
    bins = {"Previous": args.previous.resolve(), "Rust": BINS["Rust"]}
    for tool in ["Vim", "nano"]:
        exe = shutil.which(tool.lower())
        if not exe:
            parser.error(f"missing {tool}")
        bins[tool] = Path(exe)
    info = {}
    for k, exe in bins.items():
        if k in ("Previous", "Rust"):
            info[k] = describe(exe, archived=k == "Previous")
        else:
            version = subprocess.check_output([exe, "--version"], text=True).splitlines()
            info[k] = dict(version=version[0].strip(), binary_sha256=digest(exe), size=exe.stat().st_size)
    report = dict(platform=platform.platform(), runs=args.runs, warmups=1, binaries=info, flags=FLAGS,
                  rows=40, cols=120, edit=EDIT.decode(), workloads={})
    for filename, body in workloads(short_lines=True):
        if filename not in ("small.txt", "eight-mib.log", "readings.txt"):
            continue
        if not body.startswith(MARKER) or EDIT in body:
            raise ValueError("ambiguous terminal marker")
        for name, exe in bins.items():
            sample(exe, name, filename, body, False)
        print("Validated the saved edit in", filename, "with", ", ".join(bins), flush=True)
        if args.preflight:
            continue
        samples = {k: [] for k in bins}
        for i in range(args.runs):
            names = list(bins)
            offset = i % len(names)
            for k in names[offset:]+names[:offset]:
                samples[k].append(sample(bins[k], k, filename, body, True))
        medians = {k: {v: round(statistics.median(t[v] for t in values), 4) for v in values[0]}
                   for k, values in samples.items()}
        report["workloads"][filename] = dict(bytes=len(body), fixture_sha256=hashlib.sha256(body).hexdigest(),
                                             samples=samples, medians=medians)
        print(filename, medians, flush=True)
    if not args.preflight:
        args.output.write_text(json.dumps(report, indent=2)+"\n")


if __name__ == "__main__":
    main()
