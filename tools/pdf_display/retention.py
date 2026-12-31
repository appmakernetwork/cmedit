"""Compare the saved PDF study build with a change to its memory policy."""

import argparse
import gzip
import itertools
import json
import os
from pathlib import Path
import platform
import resource
import runpy
import shutil
import subprocess
import tempfile

from reopen import HERE, MEMORY, ORDER, cycles, digest, environment
from format_bench import source_hash


def child_cpu_ms():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return 1000 * (usage.ru_utime + usage.ru_stime)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("output", type=Path, help="new .json.gz file")
    cli.add_argument(
        "--before", type=Path, required=True, help="saved PDF study editor"
    )
    cli.add_argument("--current", type=Path, default=Path("target/release/cmedit"))
    cli.add_argument(
        "--allocator-only",
        type=Path,
        help="intermediate build with only the glibc change",
    )
    cli.add_argument(
        "--inputs", type=Path, default=Path("docs/benchmarks/pdf/inputs.json")
    )
    cli.add_argument("--sessions", type=int, default=6)
    cli.add_argument("--repeats", type=int, default=8)
    cli.add_argument("--rounds", type=int, default=18)
    args = cli.parse_args()
    prev = json.loads(args.inputs.read_text())
    cpus = prev["meta"]["cpus"]
    if min(args.sessions, args.repeats, args.rounds) < 1 or args.output.exists():
        cli.error("positive sample counts and a new output file required")
    if digest(args.before) != prev["meta"]["binaries"]["current"]:
        cli.error("the saved editor differs from the one recorded in the PDF study")
    if not set(cpus).issubset(os.sched_getaffinity(0)):
        cli.error("the study CPUs must be available")
    report = dict(
        cpus=cpus,
        libc=platform.libc_ver(),
        inputs=digest(args.inputs),
        sources=source_hash(Path.cwd()),
        binaries={},
        columns_kib=MEMORY,
        order=ORDER,
        repeats=args.repeats,
        sessions=args.sessions,
        rounds=args.rounds,
        fresh={},
        limits={},
        cycles=[],
    )
    ref = Path(os.environ.get("REFERENCE", "../cmedit-haskell")).resolve()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        env = environment(root)
        os.environ.clear()
        os.environ.update(env, S=tmp, REFERENCE=str(ref), OPENBLAS_NUM_THREADS="1")
        os.sched_setaffinity(0, cpus)
        (root / "docs").mkdir()
        binaries = root / "bin"
        binaries.mkdir()
        programs = {"before": args.before, "current": args.current}
        if args.allocator_only:
            programs["allocator"] = args.allocator_only
        for label, path in programs.items():
            shutil.copy2(path, binaries / label)
            report["binaries"][label] = digest(binaries / label)
        subprocess.run(
            [
                "cc",
                "-O2",
                "-DFORMAT_TIMINGS",
                "tools/decoder_rss.c",
                "-o",
                binaries / "meter",
            ],
            check=True,
        )
        subprocess.run(
            ["cc", "-O2", "tools/picture_bench/limited.c", "-o", binaries / "limited"],
            check=True,
        )
        runpy.run_path(str(HERE / "make_inputs.py"))
        # The timing harness resolves its working directory from S on import.
        import measure

        measure.EDITORS = tuple(programs)
        cases = prev["inputs"]
        sources = {k: root / "docs" / (k + ".pdf") for k in cases}
        for key, path in sources.items():
            if digest(path) != cases[key]["input_sha256"]:
                raise ValueError(f"changed input {key}")
        for group in (cpus[:1], cpus):
            os.sched_setaffinity(0, group)
            print("CPUs", group, flush=True)
            report["fresh"][len(group)] = measure.timings(cases, "pty", args.rounds)
            checks = measure.limits(cases)
            if any(
                outcomes != ["match"] * 3
                for grid in checks.values()
                for outcomes in grid.values()
            ):
                raise ValueError("incomplete image under the 40 MiB limit")
            report["limits"][len(group)] = checks
        report["zoom"] = measure.interactions(cases)
        if any(
            frames != run["current"]
            for run in report["zoom"].values()
            for frames in run.values()
        ):
            raise ValueError("changed zoom result")

        expected = {k: cases[k]["frame"][2] for k in ORDER}
        orders = list(itertools.permutations(programs))
        for n in range(args.sessions):
            for limit in (0, 40):
                for label in orders[n % len(orders)]:
                    # This is the only child between the two CPU snapshots.
                    start = child_cpu_ms()
                    run = cycles(
                        binaries / label,
                        limit,
                        sources,
                        expected,
                        args.repeats,
                        ORDER,
                        profile=True,
                    )
                    run.update(cpu_ms=child_cpu_ms() - start, editor=label, pair=n + 1)
                    report["cycles"].append(run)
                    print(
                        n + 1,
                        label,
                        limit,
                        "MiB, final KiB",
                        run["rows"][-1]["closed"],
                        flush=True,
                    )
    with args.output.open("xb") as f:
        f.write(gzip.compress(json.dumps(report, sort_keys=True).encode(), mtime=0))


if __name__ == "__main__":
    main()
