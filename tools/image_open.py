#!/usr/bin/env python3
"""Time complete pictures on a 120 × 40 Linux PTY, with and without graphics.

The same small C launcher measures each editor or viewer by wait4. Stop the
clock before parsing, decompressing or hashing the first finished picture.
"""
import argparse
import base64
import datetime
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import select
import shutil
import statistics
import subprocess
import tempfile
import time
import zlib

from compare import FRAME
from format_bench import ROOT, PHOTO, digest, environment
from format_fixtures import curves, rasters, vector_pages
from page_bench import REPLY
import pty_session as pty

CANDIDATE = ROOT/"cmedit"
END = b"\x1b\\"
BLOCKS = "▀▄"
KITTY = b"\x1b_Ga=T,"
SIXEL = b"\x1bP0;1;0q"
SHOW = b"\x1b[?25h"
EDITORS = ("current", "before")
INPUTS = ["small.jpg", "workshop.png", "photo-420.jpg", "photo-prog.jpg", "photo.png",
          "screen.png", "large.jpg", "large.png", "adwaita.jpg", "photo-lossy.webp",
          "photo-lossless.webp", "photo.gif", "calculator.svg",
          "gradients.svg", "chart.svg", "curves.svg"]
LIMIT = 12 << 20


def inputs(folder, photo):
    rasters(folder, photo, False)
    vector_pages(folder)
    curves(folder)
    ref = Path(os.getenv("REFERENCE", "../cmedit-haskell"))
    for name, src in [
        ("small.jpg", Path("/usr/share/doc/gjs/examples/test.jpg")),
        ("workshop.png", ROOT/"assets/workshop.png"),
        ("adwaita.jpg", Path("/usr/share/backgrounds/gnome/adwaita-d.jpg")),
        ("calculator.svg", Path("/usr/share/icons/hicolor/scalable/apps/org.gnome.Calculator.svg")),
        ("gradients.svg", ref/"docs/plans/bench/svg/gradients.svg"),
    ]:
        if src.is_file():
            shutil.copyfile(src, folder/name)


def options(mode, cpus):
    kitty = mode == "kitty"
    chafa = ["--size=120x37", "--animate=off", f"--threads={cpus}", "--scale=1"]
    chafa += ["-f", "kitty"] if kitty else ["-f", "symbols", "--symbols=vhalf", "--colors=256"]
    timg = ["-g120x37", "--frames=1", f"--threads={cpus}"]
    timg += ["-pk", "-bnone"] if kitty else ["-ph", "--color8", "-bblack"]
    return dict(current=[], before=[], chafa=chafa, timg=timg)


def receive(child, editor, kitty, compressed=False, telemetry=None, pace=None, *, limit=LIMIT,
            sixel=False):
    buf = bytearray()
    deadline = time.monotonic()+15
    responded = False
    first_picture = preview = -1
    while len(buf) < limit and time.monotonic() < deadline:
        if not select.select([child.fd], [], [], .2)[0]:
            continue
        start = max(0, len(buf)-32)
        try:
            data = os.read(child.fd, 65536)
        except OSError:
            break
        if not data:
            break
        if pace:
            pace(len(data))
        buf.extend(data)
        if (telemetry is not None and editor and kitty and first_picture < 0
                and "preview_ns" not in telemetry):
            if preview < 0:
                preview = max(buf.find(c.encode(), start) for c in BLOCKS)
            if preview >= 0:
                marker = buf.find(FRAME, max(start, preview))
                if marker >= 0 and buf.find(KITTY, 0, marker) < 0:
                    telemetry.update(preview_ns=time.perf_counter_ns(), preview_bytes=marker+len(FRAME))
        if kitty and not responded:
            if editor and buf.find(b"\x1b[16t", start) >= 0:
                child.send(REPLY + (b"\x1b_Gi=33;OK\x1b\\" if compressed else b""))
                responded = True
            elif not editor and buf.find(b"\x1b[5n", start) >= 0:
                # Answer the terminal version and status probes from timg.
                child.send(b"\x1bP>|kitty(0.39.1)\x1b\\\x1b[0n")
                responded = True
        if first_picture < 0:
            if sixel:
                first_picture = buf.find(SIXEL, start)
            elif kitty:
                first_picture = buf.find(KITTY, start)
            else:
                first_picture = max(buf.find(c.encode(), start) for c in BLOCKS)
        if first_picture >= 0:
            marker = FRAME if editor else SHOW
            end = buf.find(marker, max(start, first_picture))
            if end >= 0:
                finished = time.perf_counter_ns()
                if telemetry is not None:
                    telemetry["frame_bytes"] = end + len(marker)
                return finished, bytes(buf)
    raise RuntimeError(f"missing complete picture after {len(buf)} bytes, tail {buf[-120:]!r}")


def payload(data, capture=None, *, bounds=(960, 640)):
    """Read raw CMeDit/Chafa chunks and timg's inline PNG, outside the clock."""
    start = pos = data.index(KITTY)
    raw = bytearray()
    while True:
        if not data.startswith(b"\x1b_G", pos):
            raise ValueError("non-contiguous Kitty transfer")
        end = data.index(END, pos+3)
        head, _, chunk = data[pos+3:end].partition(b";")
        params = dict(p.split(b"=", 1) for p in head.split(b","))
        if pos == start:
            header = params
        raw.extend(base64.b64decode(chunk, validate=True))
        pos = end+2
        if params.get(b"m", b"0") == b"0":
            break
    if header[b"f"] != b"32" or capture is not None:
        from PIL import Image
    if header[b"f"] in (b"32", b"24"):
        width, height = int(header[b"s"]), int(header[b"v"])
        if not (0 < width <= bounds[0] and 0 < height <= bounds[1]):
            raise ValueError("invalid pixel dimensions")
        if b"o" in header:
            if header[b"o"] != b"z":
                raise ValueError("unknown pixel compression")
            try:
                inflater = zlib.decompressobj()
                raw = inflater.decompress(raw, 4*width*height+1)
            except zlib.error as e:
                raise ValueError("broken zlib upload") from e
            if not inflater.eof or inflater.unused_data or inflater.unconsumed_tail:
                raise ValueError("invalid zlib extent")
        if header[b"f"] == b"24":
            if len(raw) != 3*width*height:
                raise ValueError("invalid RGB length")
            raw = Image.frombytes("RGB", (width, height), bytes(raw)).convert("RGBA").tobytes()
    elif header[b"f"] == b"100":
        with Image.open(io.BytesIO(raw)) as image:
            width, height = image.size
            if width*height > 1_000_000:
                raise ValueError("oversized inline image")
            raw = image.convert("RGBA").tobytes()
    else:
        raise ValueError("unknown pixel encoding")
    if not (0 < width <= bounds[0] and 0 < height <= bounds[1] and len(raw) == 4*width*height):
        raise ValueError("invalid pixel dimensions")
    if raw == raw[:4]*(width*height):
        raise ValueError("empty image")
    if capture is not None:
        capture.append(Image.frombytes("RGBA", (width, height), bytes(raw)))
    return dict(width=width, height=height, wire_bytes=pos-start,
                rgba_sha256=hashlib.sha256(raw).hexdigest())


def verify(data, editor, kitty, capture=None):
    if kitty:
        return payload(data, capture)
    if KITTY in data:
        raise ValueError("graphics sent without a reply")
    screen = pty.Screen(40, 120)
    screen.feed(data)
    lines = [line for line in screen.text().splitlines() if any(c in line for c in BLOCKS)]
    blocks = sum(line.count(c) for line in lines for c in BLOCKS)
    if len(lines) < 2 or blocks < 10 or (editor and b"IMAGE" not in data and b"SVG" not in data):
        raise ValueError(f"missing half-block rows ({len(lines)} rows, {blocks} blocks)")
    return dict(blocks=blocks, rows=len(lines))


def sample(exe, flags, source, mode, editor, launcher, capture=None, telemetry=None, pace=None,
           link=None):
    with tempfile.TemporaryDirectory(prefix="v-") as tmp:
        dst = Path(tmp)/source.name
        shutil.copyfile(source, dst)
        pty.BINARY = str(launcher)
        args = [str(exe), *flags, source.name]
        if link is None:
            start = time.perf_counter_ns()
            child = pty.Session(tmp, args, rows=40, cols=120, cell=(8, 16))
        else:
            start, child = link.start(tmp, launcher, args)
        try:
            ended, data = receive(child, editor, mode != "cells", mode == "zlib", telemetry, pace)
            if editor:
                child.send(pty.CTRL_Q)
            if not child.wait_exit(6) or child.status != 0:
                raise ValueError(f"unclean exit {child.status}")
            log = data + child.received
            peak = re.search(rb"peak_rss_kib=([0-9]+)", log)
            if not peak:
                raise ValueError("missing wait4 result")
            shape = verify(data, editor, mode != "cells", capture)
            if telemetry is not None:
                cpu = re.search(rb"cpu_us=([0-9]+)", log)
                telemetry["cpu_us"] = int(cpu[1]) if cpu else None
                if mode != "cells":
                    command = data.split(KITTY, 1)[1].split(b";", 1)[0]
                    telemetry["encoding"] = ("PNG" if b"f=100" in command else
                                             "zlib" if b"o=z" in command else "raw")
                if "preview_ns" in telemetry:
                    telemetry["preview_ms"] = (telemetry.pop("preview_ns") - start)/1e6
            if digest(dst) != digest(source):
                raise ValueError("document changed")
            return [(ended-start)/1e6, int(peak[1])/1024, len(data)], shape
        finally:
            child.close()


def check_picture(row, capture=None):
    old, new = (row["tools"][k]["first"] for k in ("before", "current"))
    if old == new:
        return
    name = row["file"]
    if row["mode"] == "cells":
        raise ValueError(f"changed cell footprint for {name}")
    size = old["width"], old["height"]
    if size != (new["width"], new["height"]):
        raise ValueError(f"changed placement for {name}")
    if old["rgba_sha256"] == new["rgba_sha256"]:
        return  # The wire encoding may have changed.
    if name not in INPUTS or not name.endswith(".svg"):
        raise ValueError(f"changed pixels for {name}")
    import raster_compare
    if capture is not None:
        row["antialias"] = raster_compare.compare(capture["before"][0], capture["current"][0])
    raster_compare.check(row.get("antialias"), size, old["rgba_sha256"], new["rgba_sha256"], scaled=True)


def summarize(samples):
    ms, rss, length = zip(*samples)
    lo, mid, hi = statistics.quantiles(ms, n=4, method="inclusive")
    return dict(open_ms=round(mid, 4), q1_ms=round(lo, 4), q3_ms=round(hi, 4),
                peak_mib=round(statistics.median(rss), 4), bytes=statistics.median(length))


def bench(root, folder, bins, runs, cases):
    launcher = root/"measure"
    subprocess.run(["cc", "-O2", ROOT/"tools/decoder_rss.c", "-o", launcher], check=True)
    cpus = sorted(os.sched_getaffinity(0))
    tools = {k: dict(sha256=digest(p), version=subprocess.check_output([p, "--version"],
             text=True, stderr=subprocess.STDOUT).strip().splitlines()[0]) for k, p in bins.items()}
    record = dict(utc=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
                  cpus=cpus, platform=platform.platform(), runs=runs, warmups=1,
                  scripts={n: digest(ROOT/"tools"/n) for n in ("image_open.py", "pty_session.py",
                           "page_bench.py", "raster_compare.py", "format_fixtures.py", "format_bench.py", "decoder_rss.c", "compare.py")},
                  tools=tools, sample_columns=["open_ms", "peak_mib", "terminal_bytes"], workloads=[])
    for mode in ["kitty", "cells"]:
        flags = options(mode, len(cpus))
        record[mode] = flags
        for index, name in enumerate(cases):
            source = folder/name
            if not source.is_file():
                raise ValueError(f"missing input {name}")
            row = dict(mode=mode, file=name, bytes=source.stat().st_size, sha256=digest(source), tools={})
            order = list(bins)
            capture = {k: [] for k in EDITORS}
            for rep in range(-1, runs):
                turn = (index+rep) % len(order)
                for k in order[turn:]+order[:turn]:
                    try:
                        values, shape = sample(bins[k], flags[k], source, mode, k in EDITORS, launcher,
                                               capture.get(k) if rep == -1 else None)
                    except Exception as e:
                        raise RuntimeError(f"failed {mode} {k} {name} run {rep}") from e
                    entry = row["tools"].setdefault(k, dict(first=shape, samples=[]))
                    if entry["first"] != shape:
                        raise ValueError(f"unstable {name} {k} {mode}: {entry['first']} vs {shape}")
                    if rep >= 0:
                        entry["samples"].append(values)
            check_picture(row, capture)
            for result in row["tools"].values():
                result["median"] = summarize(result["samples"])
            record["workloads"].append(row)
            print(mode, name, *(f"{k} {row['tools'][k]['median']['open_ms']:.2f}" for k in bins), flush=True)
    return record


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--previous", type=Path, required=True)
    cli.add_argument("--output", type=Path, required=True)
    cli.add_argument("--runs", type=int, default=12)
    cli.add_argument("--photo", type=Path, default=PHOTO if PHOTO.is_file() else ROOT/"assets/workshop.png")
    cli.add_argument("--only", nargs="+", choices=INPUTS, default=INPUTS)
    args = cli.parse_args()
    if args.runs < 2:
        cli.error("need at least two rounds")
    bins = dict(before=args.previous.resolve(), current=CANDIDATE, chafa=Path(shutil.which("chafa")),
                timg=Path(shutil.which("timg")))
    with tempfile.TemporaryDirectory(prefix="im-") as tmp:
        root = Path(tmp)
        folder = root/"data"
        folder.mkdir()
        inputs(folder, args.photo)
        isolated = environment(root)
        os.environ.clear()
        os.environ.update(isolated)
        record = bench(root, folder, bins, args.runs, args.only)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(record, indent=2)+"\n", encoding="utf-8")


if __name__ == "__main__":
    main()
