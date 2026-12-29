#!/usr/bin/env python3
"""Measure complete layout and Linux peak RSS on the two large table fixtures."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def measure(binary, path):
    with tempfile.TemporaryDirectory(prefix="cmedit-docx-") as home:
        env = dict(PATH=os.environ["PATH"], HOME=home, XDG_CONFIG_HOME=home, XDG_CACHE_HOME=home,
                   XDG_RUNTIME_DIR=home, LANG="C.UTF-8", DOCX_LAYOUT_ONLY="1")
        # docxcheck's layout-only path writes one short line. wait4 supplies
        # the peak from this process even when a preceding run was larger.
        with subprocess.Popen([binary, home, path], env=env, cwd=home, stdout=subprocess.PIPE) as p:
            line = p.stdout.readline().decode().strip().split("\t")
            _, status, usage = os.wait4(p.pid, 0)
            p.returncode = os.waitstatus_to_exitcode(status)
            if p.returncode or len(line) != 4 or line[0] != path.stem:
                raise RuntimeError(f"Expected DOCX_LAYOUT_ONLY output from {binary}, got {line}")
        return dict(pages=int(line[1]), open_ms=float(line[2]),
                    display_list_mib=int(line[3]) / 2**20, peak_rss_mib=usage.ru_maxrss / 1024)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--runs", type=int, default=5)
    p.add_argument("--previous", type=Path, help="An earlier docxcheck supporting DOCX_LAYOUT_ONLY")
    p.add_argument("--output", type=Path)
    args = p.parse_args()
    if sys.platform != "linux" or args.runs < 1:
        p.error("Use Linux and a positive run count")
    binaries = {}
    if args.previous:
        binaries["before"] = args.previous.resolve()
    binaries["current"] = Path("target/release/examples/docxcheck").resolve()
    ref = Path(os.getenv("REFERENCE", "../cmedit-haskell")).resolve()
    generator = ref / "docs/plans/bench/docx/gen_hostile.py"
    report = {"runs": args.runs, "sha256": {k: sha(v) for k, v in binaries.items()}, "fixtures": {}}
    with tempfile.TemporaryDirectory(prefix="cmedit-docx-data-") as tmp:
        subprocess.run([sys.executable, "-B", generator, tmp], check=True, stdout=subprocess.DEVNULL)
        for stem in ("h_autofit_tables", "h_autofit_small_many"):
            path = Path(tmp) / (stem + ".docx")
            samples = {k: [] for k in binaries}
            for i in range(args.runs):
                for k in (reversed(binaries) if i % 2 else binaries):
                    samples[k].append(measure(binaries[k], path))
            if len({s["pages"] for runs in samples.values() for s in runs}) != 1:
                raise RuntimeError(f"Page counts differ on {stem}")
            medians = {k: {field: statistics.median(s[field] for s in runs)
                           for field in runs[0]} for k, runs in samples.items()}
            report["fixtures"][stem] = {"sha256": sha(path), "samples": samples, "median": medians}
            print(stem, medians, file=sys.stderr)
    output = json.dumps(report, indent=2) + "\n"
    if args.output:
        args.output.write_text(output)
    else:
        print(output, end="")


if __name__ == "__main__":
    main()
