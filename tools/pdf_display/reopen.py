"""Verify repeated PDF opens, Ctrl+W closes and Linux process memory."""

import argparse
import gzip
import json
import os
from pathlib import Path
import runpy
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE.parent / "picture_bench"), str(HERE.parent)]
from budget import MEMORY, cycles
from format_bench import digest, environment

ORDER = ("noto-serif", "scan", "noto-both", "inset", "spread", "embedded-text")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="completed benchmark directory")
    parser.add_argument(
        "--before", type=Path, help="saved release binary for the earlier revision"
    )
    parser.add_argument("--current", type=Path, default=Path("target/release/cmedit"))
    parser.add_argument("--repeats", type=int, default=8)
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("use a positive repeat count")
    metadata = json.loads((args.output / "inputs.json").read_text())
    expected = {k: v["frame"][2] for k, v in metadata["inputs"].items()}
    cpus = metadata["meta"]["cpus"]
    os.sched_setaffinity(0, cpus)
    report = dict(
        cpus=cpus, order=ORDER, repeats=args.repeats, columns_kib=MEMORY, cycles=[]
    )
    ref = Path(os.environ.get("REFERENCE", "../cmedit-haskell")).resolve()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        env = environment(root)
        os.environ.clear()
        os.environ.update(env, S=tmp, REFERENCE=str(ref))
        (root / "docs").mkdir()
        runpy.run_path(str(HERE / "make_inputs.py"))
        sources = {k: root / "docs" / (k + ".pdf") for k in ORDER}
        for key, path in sources.items():
            if digest(path) != metadata["inputs"][key]["input_sha256"]:
                raise ValueError(f"changed input {key}")
        for label, exe, limit in [
            ("before", args.before, 0),
            ("current", args.current, 0),
            ("current", args.current, 40),
        ]:
            if not exe:
                continue
            if digest(exe) != metadata["meta"]["binaries"][label]:
                raise ValueError(f"{label} editor differs from the measured build")
            record = cycles(
                exe.resolve(), limit, sources, expected, args.repeats, ORDER
            )
            record["editor"] = label
            report["cycles"].append(record)
            print(
                label,
                limit,
                "MiB",
                len(record["rows"]),
                "verified opens. Final KiB",
                record["rows"][-1]["closed"],
                flush=True,
            )
    (args.output / "reopen.json.gz").write_bytes(
        gzip.compress(json.dumps(report, sort_keys=True).encode(), mtime=0)
    )


if __name__ == "__main__":
    main()
