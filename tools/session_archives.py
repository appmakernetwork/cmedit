#!/usr/bin/env python3
"""Open ZIP listings in small Linux editors, then prove a second open still works."""

import argparse
import csv
import os
from pathlib import Path
import platform
import shutil
import sys
import tempfile
from zipfile import ZipFile, ZIP_STORED

from format_bench import ROOT, digest, environment
from format_fixtures import member
from session_limits import compare

# Entry count, name prefix, layout and editor address-space limits in MiB.
# An outlier widens the whole listing. All but the first entry stay short.
CASES = {
    "flat": (60000, "", "flat", [24, 28, 32, 40]),
    "unicode": (60000, "枝", "flat", [28, 32, 36, 40]),
    "fields": (50000, "q" * 200, "flat", [28, 32, 36, 40, 48, 64]),
    "long": (16000, "z" * 1500, "flat", [32, 40, 48, 60, 64, 65, 66, 68, 70, 72, 76]),
    "clients": (100000, "x", "tree", [32, 40, 48, 64]),
    "longutf": (26000, "界" * 120, "tree", [28, 32, 36, 40, 48, 64]),
    "tree": (30000, "", "reference", [24, 28]),
    "giant": (1100, "e" * 23750, "flat", [40, 60, 64, 68, 72, 80]),
    "mixed": (60000, "枝Apple", "flat", [28, 32, 34, 36, 40]),
    "sigmas": (14000, "ΟΣ" * 80, "flat", [28, 30, 34, 36, 40]),
    "branch": (150000, "entry", "tree", [28, 36, 40, 48, 52, 56, 64]),
    "normal": (30000, "x", "flat", [23, 24, 25, 26, 28]),
    "stress": (48000, "Α" * 250, "flat", [40, 48, 56, 60, 64, 72, 80, 96]),
    "padsmall": (12000, "x" * 1024, "outlier", [28, 32, 36, 40, 44, 48]),
    "padlarge": (30000, "x" * 1024, "outlier", [44, 48, 52, 56, 60, 64, 72, 76, 80]),
    "padmedium": (41000, "x" * 512, "tree-outlier", [36, 40, 44, 48, 52, 56, 60, 64]),
}
QUICK = {"unicode": [32], "fields": [28], "padlarge": [64]}


def fixture(path, count, prefix, layout):
    with ZipFile(path, "w") as archive:
        for i in range(count):
            if layout == "reference":
                name = f"year-{i%10}/area-{i%101:03d}/entry-{i:06d}.txt"
                member(archive, name, f"{i:06d}\n", ZIP_STORED)
            else:
                parent = f"y-{i%10}/a-{i%97:03d}/" if layout.startswith("tree") else ""
                start = "x" if i and layout.endswith("outlier") else prefix
                member(archive, f"{parent}{start}file-{i:06d}.txt", b"", ZIP_STORED)


def run(work, editor, quick, before=None):
    rows = []
    for key, (count, prefix, layout, limits) in CASES.items():
        if quick and key not in QUICK:
            continue
        path = work / (key + ".zip")
        fixture(path, count, prefix, layout)
        sha = digest(path)
        results = []
        for cap in QUICK[key] if quick else limits:
            probe = compare(work, editor, before, path, f"{count} files", cap)
            outcome = probe.pop("outcome")
            probe.update(entries=count, opened=int(outcome == "opened"))
            results.append(probe)
        if not quick and not any(r["opened"] for r in results):
            raise ValueError(f"{path.name} never opened at any limit")
        print(key, "opened at", [r["limit_mib"] for r in results if r["opened"]],
              "clean refusals", [r["limit_mib"] for r in results if not r["opened"]], flush=True)
        rows.extend(dict(**r, input_sha256=sha) for r in results)
        path.unlink()
    print(len(rows), "ZIP checks passed, including a second open in every updated editor")
    if before:
        print("Control", *(f"{sum(r['before'] == k for r in rows)} {k}"
                           for k in ("opened", "refused", "aborted")))
    return rows


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--editor", type=Path, default=ROOT / "cmedit")
    cli.add_argument("--before", type=Path, help="also record allocation aborts in an archived control")
    cli.add_argument("--quick", action="store_true")
    cli.add_argument("--csv", type=Path)
    args = cli.parse_args()
    if sys.platform != "linux" or platform.libc_ver()[0] != "glibc" or not shutil.which("prlimit"):
        print("Skipping the Linux glibc archive pressure test")
    else:
        with tempfile.TemporaryDirectory(prefix="za-") as tmp:
            work = Path(tmp)
            env = environment(work)
            os.environ.clear()
            os.environ.update(env)
            rows = run(work, args.editor.resolve(), args.quick, args.before and args.before.resolve())
        if args.csv:
            with args.csv.open("w", newline="") as out:
                writer = csv.DictWriter(out, fieldnames=list(rows[0]), lineterminator="\n")
                writer.writeheader()
                writer.writerows(rows)
