"""Paired startup through a complete Kitty RGBA upload on a real Linux PTY.

Use the same probe reply, grid, file and view choice. Verify the entire image
payload after the clock stops. This measures time through terminal transport,
without charging either process for a terminal emulator's paint or decode.
"""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import select
import statistics
import subprocess
import sys
import tempfile
import time

import pty_session as pty
from compare import BINS, REF, describe, rss

REPLY = b"\x1b_Gi=31;OK\x1b\\\x1b[6;16;8t\x1b[?62;22c"
PREFIX = b"\x1b_Ga=T,f=32,i=1,q=2,s="
HEADER = re.compile(re.escape(PREFIX) + rb"(\d+),v=(\d+),c=(\d+),r=(\d+),m=[01];")
END = b"\x1b\\"
CONTINUATION = re.compile(rb"\x1b\\\x1b_Gm=[01];")
BENCH = REF / "docs" / "plans" / "bench"
FILES = ("gradients.svg", "text.pdf", "prose_05p_serif.docx")


def fixtures(documents=Path("target/docx/fixtures")):
    if not (documents / FILES[2]).is_file():
        documents.mkdir(parents=True, exist_ok=True)
        subprocess.run([sys.executable, "-B", BENCH / "docx/gen_docx.py", documents],
                       stdout=subprocess.DEVNULL, check=True)
    for path in [BENCH / "svg" / FILES[0], BENCH / "pdf" / FILES[1], documents / FILES[2]]:
        yield path.name, path.read_bytes()


def frame(session):
    sent = False
    prefix = last = -1
    buf = bytearray()
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        if not select.select([session.fd], [], [], 0.4)[0]:
            continue
        previous = max(0, len(buf) - 128)
        buf.extend(os.read(session.fd, 65536))
        if len(buf) > 12 * 1024 * 1024:
            raise RuntimeError("Oversized output before first upload")
        if not sent and buf.find(b"\x1b[16t", previous) != -1:
            sent = True
            session.send(REPLY)
        if prefix < 0:
            prefix = buf.find(PREFIX, previous)
        if prefix >= 0 and last < 0:
            last = buf.find(b"m=0;", max(prefix, previous))
        if last >= 0:
            end = buf.find(END, max(last, previous))
            if end >= 0:
                finished = time.perf_counter_ns()
                return finished, bytes(buf[prefix:end])
    raise RuntimeError(f"{pty.BINARY}: missing Kitty image (probes answered={sent}, "
                       f"{len(buf)} bytes, {buf[-180:]!r})")


def decode(data, capture=None):
    header = HEADER.match(data)
    if not header:
        raise RuntimeError(f"Unexpected graphics packet {data[:100]!r}")
    w, h, cols, rows = map(int, header.groups())
    assert 0 < cols <= 120 and 0 < rows <= 40
    assert 64 <= w <= 960 and 64 <= h <= 640, (w, h)
    image = base64.b64decode(CONTINUATION.sub(b"", data[header.end():]), validate=True)
    assert len(image) == w * h * 4, "short upload"
    assert image != image[:4] * (w * h), "empty page"
    if capture is not None:
        capture.append(image)
    return [w, h], hashlib.sha256(image).hexdigest()


def sample(exe, name, data, capture=None):
    pty.BINARY = str(exe)
    with tempfile.TemporaryDirectory(prefix="cm-page-") as temp:
        path = Path(temp, name)
        path.write_bytes(data)
        for key in ["cmedit"]:
            config = Path(temp, ".config", key)
            config.mkdir(parents=True)
            (config / "config").write_text("docx-view = page\npdf-view = page\n"
                                          "pdf-fit = page\nsvg-view = picture\n")
        start = time.perf_counter_ns()
        child = pty.Session(temp, [name], rows=40, cols=120)
        try:
            finished, body = frame(child)
            memory = rss(child)
            pixels, digest = decode(body, capture)
            # Give pagination and speculative rendering equal time to settle.
            deadline = finished + 500_000_000
            while (left := deadline - time.perf_counter_ns()) > 0:
                if select.select([child.fd], [], [], left / 1e9)[0]:
                    os.read(child.fd, 65536)
            after = rss(child)
            child.send(b"\x11")
            assert child.wait_exit(5) and child.status == 0, "unclean shutdown"
            assert path.read_bytes() == data
            return {"open_ms": (finished - start) / 1e6,
                    "open_rss_mib": memory["VmRSS"], "settled_rss_mib": after["VmRSS"],
                    "peak_rss_mib": after["VmHWM"], "pixels": pixels,
                    "rgba_sha256": digest, "transmitted": len(body) + 2}
        finally:
            child.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--output", type=Path, default=Path("target/page-bench.json"))
    parser.add_argument("--previous", type=Path, help="compare a saved Rust build with the current one")
    args = parser.parse_args()
    assert args.runs > 0
    bins = BINS if args.previous is None else {"Previous": args.previous.resolve(), "Rust": BINS["Rust"]}
    report = {"runs": args.runs, "platform": platform.platform(),
              "binaries": {k: describe(v, archived=k == "Previous") for k, v in bins.items()},
              "workloads": {}}
    for name, data in fixtures():
        samples = {label: [] for label in bins}
        first = {label: [] for label in bins}
        for i in range(args.runs):
            for label in list(bins)[::1 if i % 2 == 0 else -1]:
                samples[label].append(sample(bins[label], name, data, first[label] if i == 0 else None))
        medians = {}
        for label, records in samples.items():
            medians[label] = {k: round(statistics.median(r[k] for r in records), 4)
                              for k in ("open_ms", "open_rss_mib", "settled_rss_mib", "peak_rss_mib")}
            print(name, label, records[0]["pixels"], medians[label], flush=True)
        boxes={tuple(r["pixels"]) for records in samples.values() for r in records}
        if len(boxes)!=1:
            raise RuntimeError(f"{name}: page footprints differ {boxes}")
        if any(len({s["rgba_sha256"] for s in rows}) != 1 for rows in samples.values()):
            raise RuntimeError(f"{name}: page pixels changed during benchmark")
        extra = {}
        if args.previous and first["Previous"] != first["Rust"]:
            from PIL import Image
            import raster_compare
            size = next(iter(boxes))
            extra["antialias"] = raster_compare.compare(*(
                Image.frombytes("RGBA", size, first[k][0]) for k in ("Previous", "Rust")))
            raster_compare.check(extra["antialias"], size, samples["Previous"][0]["rgba_sha256"],
                                 samples["Rust"][0]["rgba_sha256"], scaled=True)
        report["workloads"][name] = {"bytes": len(data),
             "fixture_sha256": hashlib.sha256(data).hexdigest(),
             "medians": medians, "samples": samples, **extra}
    args.output.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
