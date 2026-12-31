#!/usr/bin/env python3
"""Interleave release builds in fresh Linux PTYs and sample after each close."""

import argparse
from datetime import datetime, timezone
import gzip
import itertools
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import statistics
import tempfile
from types import SimpleNamespace

import compare
from format_bench import ROOT, digest, document_memory, environment, source_hash
import format_fixtures as fixtures
import pty_session_memory as memory
import reader_bench

GRIDS = range(120, 301, 30)
BATCHED = ("book.epub", "tree.zip")

# A marker identifies actual content in the cell grid. None selects a
# graphics-capable PTY and hashes the decoded Kitty pixels or the Sixel DCS.
CASES = {
    "small.txt": "BENCHMARK", memory.LOG: "BENCHMARK", "readings.txt": "BENCHMARK",
    "large.rs": "fn bench()", "orders.csv": "North & South", "orders.xlsx": "North & South",
    "multiline.csv": "North", "wide.csv": "South",
    "orders.ods": "North & South", "totals.xlsx": "24000 formulas computed",
    "tree.zip": "30000 files", "book.docx": "Para 000000", "book.epub": "Para 000000",
    "book.odt": "Para 000000", "book.rtf": "Para 000000",
    "photo-420.jpg": None, "photo-prog.jpg": None, "large.jpg": None, "photo.png": None,
    "screen.png": None, "large.png": None, "noise.png": None, "large.bmp": None,
    "indexed.bmp": None, "large.ppm": None, "photo-lossy.webp": None,
    "photo-lossless.webp": None, "alpha.webp": None,
    "photo.gif": None, "anim.gif": None, "curves.svg": None, "log.pdf": None,
    "raw/large.png": None, "raw/anim.gif": None,
    "sixel/large.png": None, "sixel/random.ppm": None,
    "cells/photo-420.jpg": "JPEG 1280x1014", "cells/photo.png": "PNG 1280x1014",
    "cells/screen.png": "PNG 1920x1080", "cells/photo-lossy.webp": "WebP 1280x1014",
    "cells/anim.gif": "GIF 640x507",
}


MIX = {
    "cells": [memory.LOG, "orders.csv", "orders.ods", "tree.zip", "large.rs", "book.epub",
              "cells/photo-420.jpg", "cells/screen.png", "cells/anim.gif", "cells/photo-lossy.webp"],
    "graphics": [memory.LOG, "orders.csv", "orders.ods", "tree.zip", "large.rs", "book.epub",
                 "photo-420.jpg", "photo.png", "large.jpg", "photo-lossy.webp", "photo.gif",
                 "anim.gif", "curves.svg", "log.pdf", "large.bmp", "large.png"],
}


def documents(folder, photo):
    (folder / "large.rs").write_text("fn bench() {\n" +
        '    let p = ((17.0,24.0), "hello"); // New note\n' * 240000 + "}\n")
    for name, data in compare.workloads(True):
        (folder / name).write_bytes(data)
    for name, data, _ in reader_bench.fixtures(12000):
        (folder / name).write_bytes(data)
    fixtures.sheets(folder)
    fixtures.archives(folder)
    fixtures.curves(folder)
    fixtures.prose(folder, 6200)
    fixtures.rasters(folder, photo, False)
    memory.noisy_picture(folder)
    (folder / "multiline.csv").write_bytes(b'1,"North\nIsland",3,"C",5,6,7\n' * 53000)
    (folder / "wide.csv").write_bytes(b"1,South,3,4,5,6,7,8,9,10\n" * 150000)


def edit(work, editor):
    # Undo, redo and undo once more before invalidating redo with an edit.
    with memory.session(work, editor, flags=("--no-journal",)) as (child, _):
        key = lambda data, text: compare.measure_key(child, data, lambda s: s.has(text))
        key(b"\x0e", "[2/2] untitled")
        result = dict(initial=memory.settle(child))
        body = (b"bench data " + b"01234567" * 12 + b"\n") * 72000
        memory.paste(child, body)
        if not child.wait_screen("Pasted", 10):
            raise ValueError("missing paste")
        result["paste"] = memory.settle(child)
        key(b"\x1a", "Ln 1, Col 1")
        result["undo"] = memory.settle(child)
        key(b"\x19", "Ln 72001, Col 1")
        result["redo"] = memory.settle(child)
        key(b"\x1a", "Ln 1, Col 1")
        result["edit_ms"] = key(b"X", "Ln 1, Col 2")
        result["edited"] = memory.settle(child)
        key(b"\x1a", "Ln 1, Col 1")
        memory.close_file(child)
        result["closed"] = memory.settle(child)
    return result


def browse(work, editor):
    with memory.session(work, editor) as (child, root):
        folder = root / "large-folder"
        folder.mkdir()
        for i in range(18000):
            (folder / f"entry-{i:06d}-sample-document.txt").touch()
        key = lambda data, pred: compare.measure_key(child, data, pred)
        key(b"\x02", lambda s: s.has("large-folder"))
        result = dict(initial=memory.settle(child))
        key(b"\x1b[C", lambda s: s.has("entry-000000"))
        result["expanded"] = memory.settle(child)
        key(b"\x1b[D", lambda s: not s.has("entry-000000"))
        result["collapsed"] = memory.settle(child)
        key(b"\x02\x10", lambda s: s.has("18001 results") and not s.has("searching…"))
        result["picker"] = memory.settle(child)
        key(b"\x1b", lambda s: s.has(memory.MEMO) and not s.has("Go to File"))
        result["dismissed"] = memory.settle(child)
    return result


def mixed(work, editor, cases, expected, protocol, laps, limit=0):
    keys = MIX[protocol]
    # The GIF fixture selects native animation replies for the whole session.
    seed = "anim.gif" if protocol == "graphics" else keys[0]
    with memory.session(work, editor, cases[seed], graphics=protocol == "graphics",
                        limit=limit) as (child, root):
        for key in keys:
            if key != seed:
                shutil.copyfile(cases[key], root / cases[key].name)
        report = dict(initial=memory.settle(child), rows=[])
        for key in keys * laps:
            ms, frame, wire = memory.open_file(child, cases[key].name, CASES[key])
            if frame != expected[key]:
                raise ValueError(f"changed frame for {key} in mixed session")
            close = memory.close_file(child)
            report["rows"].append(dict(name=key, open_ms=ms, close_ms=close, frame=frame,
                                       wire=wire, closed=memory.settle(child)))
        for key in keys:
            if digest(cases[key]) != digest(root / cases[key].name):
                raise ValueError(f"changed file {key} in mixed session")
    return report


def cpu_ms():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return 1000 * (usage.ru_utime + usage.ru_stime)


def cpu_pressure():
    """Host context only. Never drop or reweight a trial based on it."""
    try:
        line = Path("/proc/pressure/cpu").read_text().splitlines()[0]
        return float(next(item[6:] for item in line.split() if item.startswith("avg10=")))
    except (OSError, ValueError, StopIteration, IndexError):
        return None


def run(args, work, editors):
    from PIL import __version__ as pillow
    docs = work / "docs"
    docs.mkdir()
    documents(docs, args.photo)
    cases = {key: docs / Path(key).name for key in CASES}
    report = dict(date=datetime.now(timezone.utc).isoformat(), cpus=sorted(os.sched_getaffinity(0)),
                  system=platform.platform(), libc=platform.libc_ver(), python=platform.python_version(),
                  pillow=pillow, source=source_hash(ROOT), photo=digest(args.photo),
                  editors={k: digest(p) for k, p in editors.items()},
                  inputs={k: digest(p) for k, p in cases.items()},
                  scripts={s: digest(ROOT / "tools" / (s + ".py")) for s in (
                      "session_bench", "pty_session_memory", "format_bench", "format_fixtures",
                      "reader_bench", "compare", "pty_session", "image_open", "page_bench")},
                  rounds=args.rounds, repeats=args.repeats, laps=args.laps, units="KiB", files={}, actions=[],
                  capped={}, limit_mib=args.limit_mib, host_cpu_pressure_avg10={})
    orders = list(itertools.permutations(editors))
    expected = {}
    for index, (key, source) in enumerate(cases.items()):
        records = {label: [] for label in editors}
        display = dict(compressed=not key.startswith("raw/"), sixel=key.startswith("sixel/"),
                       grid=(224, 74) if key == "sixel/random.ppm" else (120, 40))
        pressure = report["host_cpu_pressure_avg10"][key] = []
        for r in range(args.rounds):
            pressure.append(cpu_pressure())
            for label in orders[(r + index) % len(orders)]:
                start = cpu_ms()
                trial = memory.cycles(work, editors[label], source, CASES[key], args.repeats, **display)
                trial["session_cpu_ms"] = cpu_ms() - start
                records[label].append(trial)
        pressure.append(cpu_pressure())
        hashes = {r["rows"][0]["frame"] for group in records.values() for r in group}
        if args.limit_mib:
            cap = memory.cycles(work, editors["current"], source, CASES[key], args.repeats,
                                limit=args.limit_mib, **display)
            report["capped"][key] = cap
            hashes.add(cap["rows"][0]["frame"])
        if len(hashes) != 1:
            raise ValueError(f"different frames on {key}")
        expected[key] = hashes.pop()
        report["files"][key] = records
        print(key, *(f'{k} {statistics.median(t["rows"][-1]["closed"]["anon"] for t in v):.0f}'
                     for k, v in records.items()), flush=True)
    for key in ("anim.gif", "large.png"):
        if expected[key] != expected["raw/" + key]:
            raise ValueError(f"raw and compressed pixels differ for {key}")
    if args.laps:
        report["mixed"] = {}
        for protocol in MIX:
            group = {}
            for label, exe in editors.items():
                group[label] = mixed(work, exe, cases, expected, protocol, args.laps)
            if args.limit_mib:
                group["limited"] = mixed(work, editors["current"], cases, expected, protocol,
                                          args.laps, args.limit_mib)
            report["mixed"][protocol] = group
            print("Mixed", protocol, flush=True)
    if args.limit_mib:
        report["grids"] = {}
        for cols in GRIDS:
            trials = {}
            for cap in [0, args.limit_mib]:
                trials[cap] = memory.cycles(work, editors["current"], docs / "large.png", None,
                                            args.repeats, limit=cap, grid=(cols, cols // 3))
            if len({t["rows"][0]["frame"] for t in trials.values()}) != 1:
                raise ValueError(f"changed PNG at {cols} columns")
            report["grids"][cols] = trials
    for r in range(args.rounds):
        group = {}
        for label in orders[r % len(orders)]:
            exe = editors[label]
            log = docs / memory.LOG
            group[label] = dict(find_resize=memory.actions(work, exe, log),
                                replace=memory.replace_selection(work, exe, log, False),
                                replace_all=memory.replace_selection(work, exe, log, True),
                                paste=edit(work, exe), browse=browse(work, exe),
                                switched={k: memory.cycles(work, exe, cases[k], CASES[k],
                                                           args.repeats, batched=True)
                                          for k in BATCHED},
                                typing={name: compare.run(exe, name, data, 32)
                                        for name, data in compare.workloads(True)})
        report["actions"].append(group)
        print("Actions", r + 1, flush=True)
    if args.heap_before:
        # format_memory counts net heap bytes on one thread. Never use
        # the counting allocator in an editor during the timings above.
        builds = {"before": args.heap_before.resolve().parent.parent,
                  "current": args.heap_current.resolve().parent.parent}
        single = [SimpleNamespace(file=source.name) for source in cases.values()]
        try:
            os.sched_setaffinity(0, [report["cpus"][0]])
            report["heap"] = document_memory(docs, builds, single)
        finally:
            os.sched_setaffinity(0, report["cpus"])
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--editor", type=Path, default=ROOT / "cmedit")
    parser.add_argument("--before", type=Path, required=True, help="PDF allocator follow-up")
    parser.add_argument("--adaptive", type=Path, help="before that allocator change")
    parser.add_argument("--heap-before", type=Path, help="control examples/format_memory")
    parser.add_argument("--heap-current", type=Path, help="new examples/format_memory")
    parser.add_argument("--rounds", type=int, default=6)
    parser.add_argument("--repeats", type=int, default=4)
    parser.add_argument("--laps", type=int, default=10, help="repetitions of each mixed file sequence")
    parser.add_argument("--limit-mib", type=int, default=64, help="current editor only, 0 to skip")
    parser.add_argument("--photo", type=Path, default=ROOT / "assets/workshop.png")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if bool(args.heap_before) != bool(args.heap_current):
        parser.error("supply both heap probes or neither")
    for exe in (args.heap_before, args.heap_current):
        if exe and (not exe.is_file() or exe.name != "format_memory" or exe.parent.name != "examples"):
            parser.error("expected a compiled examples/format_memory probe")
    if min(args.rounds, args.repeats) < 1 or min(args.limit_mib, args.laps) < 0:
        parser.error("invalid counts or limit")
    editors = {k: exe.resolve() for k, exe in (("adaptive", args.adaptive), ("before", args.before),
                                              ("current", args.editor)) if exe}
    with tempfile.TemporaryDirectory(prefix="session-bench-") as tmp:
        work = Path(tmp)
        env = environment(work)
        os.environ.clear()
        os.environ.update(env)
        report = run(args, work, editors)
    args.output.parent.mkdir(exist_ok=True, parents=True)
    args.output.write_bytes(gzip.compress(json.dumps(report, separators=(",", ":")).encode(), mtime=0))


if __name__ == "__main__":
    main()
