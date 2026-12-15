"""Measure folder selection on the original and ported editors in a private PTY.

Linux, one synchronized frame per key. The PTY acknowledges inline Kitty
graphics and compression, without access to a display or shared memory.
"""
import argparse
import json
import os
from pathlib import Path
import platform
import re
import select
import statistics
import tempfile
import time

import pty_session as pty
from compare import BINS, FRAME, describe, percentile, rss

KITTY = b"\x1b_Gi=31;OK\x1b\\\x1b[6;16;8t\x1b[?62;22c\x1b_Gi=33;OK\x1b\\"
PLACE = b"\x1b_Ga=p,q=2,C=1,i=3"
DIRECTORIES, WARMUP, KEYS = 100, 6, 60
ICON = re.compile(rb"\x1b_Ga=p,q=2,C=1,i=3\d+,p=\d{1,5},")


def read_until(session, ready):
    received = bytearray()
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if not select.select([session.fd], [], [], .5)[0]:
            continue
        chunk = os.read(session.fd, 65536)
        if not chunk:
            break
        received.extend(chunk)
        if ready(received):
            return received
    raise RuntimeError(f"No completed folder frame from {pty.BINARY}")


def frame_ready(data):
    end = data.rfind(FRAME)
    return end >= 0 and data.find(PLACE, 0, end) >= 0


def run(binary, folder, graphics):
    pty.BINARY = str(binary)
    args = (['--text-render=kitty'] if graphics else []) + [str(folder)]
    with tempfile.TemporaryDirectory(prefix='cm-folder-home-') as home:
        start = time.perf_counter_ns()
        s = pty.Session(home, args, rows=40, cols=120)
        try:
            read_until(s, lambda data: b'i=31' in data)
            s.send(KITTY)
            initial = read_until(s, frame_ready)
            opened = (time.perf_counter_ns() - start) / 1e6
            assert len(ICON.findall(initial)) >= 2
            s.pump(.25)
            latency, sizes, uploads = [], [], []
            placements = 0
            for i in range(WARMUP + KEYS):
                key = b"\x1b[D" if i % 2 else b"\x1b[C"
                start = time.perf_counter_ns()
                s.send(key)
                frame = read_until(s, frame_ready)
                elapsed = (time.perf_counter_ns() - start) / 1e6
                if i >= WARMUP:
                    latency.append(elapsed)
                    sizes.append(len(frame))
                    placements += len(ICON.findall(frame))
                    uploads.append(frame.count(b"\x1b_Ga=t,"))
            memory = rss(s)
            s.send(pty.CTRL_Q)
            assert s.wait_exit(5)
            return dict(open_ms=opened, key_ms=statistics.median(latency),
                        p95_ms=percentile(latency, .95), bytes_per_key=statistics.median(sizes),
                        uploads_per_key=statistics.median(uploads), icon_placements=placements,
                        resident_mib=memory['VmRSS'], peak_mib=memory['VmHWM'])
        finally:
            s.close()


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--baseline', type=Path, help='also run a previous optimized Rust binary')
    ap.add_argument('--runs', type=int, default=5)
    ap.add_argument('--output', type=Path)
    ap.add_argument('--report', type=Path, help='include executable identities for the offline comparison')
    args = ap.parse_args()
    if args.runs < 1:
        ap.error('--runs must be positive')
    bins = dict(BINS)
    if args.baseline:
        bins['Previous Rust'] = args.baseline.resolve()
    samples = {}
    with tempfile.TemporaryDirectory(prefix='cm-folder-list-') as tmp:
        folder = Path(tmp) / 'folders'
        folder.mkdir()
        for i in range(DIRECTORIES):
            (folder / f'Archive-{i:03}').mkdir()
        for graphics in (False, True):
            mode = 'graphics' if graphics else 'cells'
            for n in range(args.runs):
                for key in (reversed(bins) if n % 2 else bins):
                    result = run(bins[key], folder, graphics)
                    samples.setdefault(f'{key} ({mode})', []).append(result)
    for label, rows in samples.items():
        print(label, {k: round(statistics.median(r[k] for r in rows), 3) for k in rows[0]})
    if args.output:
        args.output.write_text(json.dumps(samples, indent=2) + '\n')
    if args.report:
        info = dict(platform=platform.platform(), runs=args.runs, directories=DIRECTORIES, keys=KEYS, warmup=WARMUP,
                    binaries={k: describe(v, archived=k=="Previous Rust") for k, v in bins.items()},
                    samples=samples)
        args.report.write_text(json.dumps(info, indent=2) + '\n')


if __name__ == '__main__':
    main()
