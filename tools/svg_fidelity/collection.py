#!/usr/bin/env python3
"""Compare the bounded SVG font reader with complete Noto collections on a real PTY."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]/"picture_bench"))
from fixtures import HERE, ROOT
import budget
from format_bench import digest, environment, source_hash
import labels
from render import host
from terminal import viewport

# This range is common to the default faces of all four installed collections.
# Alternate families and weights to catch stale faces and incorrect aliases.
FIRST = 0x4e00
END = 0x9ff0
FACES = {
    "sans": (labels.SANS, False, "NotoSansCJK-Regular.ttc"),
    "serif": (labels.SERIF, False, "NotoSerifCJK-Regular.ttc"),
    "bold": (labels.SANS, True, "NotoSansCJK-Bold.ttc"),
    "serif-bold": (labels.SERIF, True, "NotoSerifCJK-Bold.ttc"),
}


def pages():
    for first in range(FIRST, END, 512):
        count = min(512, END-first)
        for name, (family, bold, _) in FACES.items():
            yield f"{name}-{first:x}", labels.grid(family, bold, first, count).encode()


def check(data):
    cycle = data["cycle"]
    if (cycle["limit_mib"] != labels.LIMIT or tuple(data["memory_columns_kib"]) != budget.MEMORY
            or set(data["fonts"]) != {v[2] for v in FACES.values()}
            or set(data["controls"]) != {key for key,_ in pages()}):
        raise ValueError("inconsistent font test")
    frames = set()
    readings = [cycle["initial"]]
    for row, (key, source) in zip(cycle["rows"], pages(), strict=True):
        target = data["controls"][key]
        if (row["id"] != key or hashlib.sha256(source).hexdigest() != target["input"]
                or row["rgba"] != target["rgba"] or len(row["rgba"]) != 64 or row["rgba"] in frames):
            raise ValueError(f"invalid collection frame {key}")
        frames.add(row["rgba"])
        readings.extend((row["opened"], row["closed"]))
    for r in readings:
        if len(r) != 4 or min(r) <= 0 or max(r) > labels.LIMIT*1024 or r[0] < r[1]:
            raise ValueError("invalid process samples")
    return len(frames)


def collect(exe, adapter, folder):
    data = host()
    data.update(source=source_hash(ROOT), editor=digest(exe), svgcheck=digest(adapter),
                scripts={p.name:digest(p) for p in [Path(__file__), HERE/"labels.py", HERE/"budget.py",
                         HERE/"terminal.py", ROOT/"tools/image_open.py", ROOT/"tools/pty_session.py"]},
                fonts={f:digest(labels.FONT_DIR/f) for _,_,f in FACES.values()},
                memory_columns_kib=budget.MEMORY, controls={})
    env = environment(folder)
    os.environ.clear()
    os.environ.update(env)
    paths, expected = {}, {}
    for key, src in pages():
        path = paths[key] = folder/(key+".svg")
        path.write_bytes(src)
        full = viewport(adapter, path)
        if not full.getbbox():
            raise ValueError(f"blank full-font control {key}")
        expected[key] = hashlib.sha256(full.tobytes()).hexdigest()
        data["controls"][key] = dict(input=digest(path), rgba=expected[key])
    print(f"Checked {len(paths)} uncapped full-font controls", flush=True)
    data["cycle"] = budget.cycles(exe, labels.LIMIT, paths, expected, 1, tuple(paths))
    print(f"Matched {check(data)} capped frames across {len(FACES)*(END-FIRST)} character placements")
    return data


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--editor", type=Path, default=ROOT/"target/release/cmedit")
    parser.add_argument("--svgcheck", type=Path, default=ROOT/"target/release/examples/svgcheck")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="faces-") as tmp:
        record = collect(args.editor.resolve(), args.svgcheck.resolve(), Path(tmp))
    args.output.write_text(json.dumps(record, separators=(",", ":"))+"\n", encoding="utf-8")
