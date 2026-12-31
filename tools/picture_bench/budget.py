#!/usr/bin/env python3
"""Check complete graphics under an address-space limit and through repeated opens."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time

from fixtures import HERE, LABELS, ROOT, generate
from format_bench import digest, environment, source_hash
import image_open
from page_bench import REPLY
import pty_session as pty

CYCLE = ("grid", "curves", "shadow", "rules")
MEMORY = ("VmPeak", "VmSize", "VmHWM", "VmRSS")
REPLY_ZLIB = REPLY + b"\x1b_Gi=33;OK\x1b\\"


def status(pid):
    text = Path(f"/proc/{pid}/status").read_text()
    fields = re.findall(r"^(VmHWM|VmRSS|VmSize|VmPeak):\s*(\d+) kB$", text, re.M)
    stats = {k: int(n) for k, n in fields}
    return [stats[k] for k in MEMORY]


def anonymous_kib(pid):
    """Exclude executable pages and libraries first touched by the renderer."""
    proc = Path(f"/proc/{pid}")
    try:
        lines = (proc / "smaps_rollup").read_text().splitlines()
        field = "Anonymous:"
    except (FileNotFoundError, PermissionError):
        lines = (proc / "status").read_text().splitlines()
        field = "RssAnon:"
    return next(int(line.split()[1]) for line in lines if line.startswith(field))


def command(exe, limit):
    if not limit:
        return exe, []
    return Path(shutil.which("prlimit")), [f"--as={limit << 20}", "--core=0:0", "--", str(exe)]


def cycles(exe, limit, sources, expected, count, cases=CYCLE, *, profile=False):
    """One continuous editor, including the normal Open dialog and tab close."""
    with tempfile.TemporaryDirectory(prefix="repeat-") as home:
        folder = Path(home)
        memo = folder/"memo.txt"
        memo.write_text("Waiting on the dock.\n")
        for key in cases:
            shutil.copyfile(sources[key], folder/sources[key].name)
        binary, args = command(exe, limit)
        pty.BINARY = str(binary)
        child = pty.Session(home, [*args, memo.name], rows=40, cols=120, cell=(8, 16))
        try:
            if not child.wait_screen("Waiting on the dock.", 5):
                raise ValueError("missing memo")
            child.send(REPLY_ZLIB)
            child.pump(.05)
            report = dict(limit_mib=limit, initial=status(child.pid), rows=[])
            if profile:
                report["anonymous_kib"] = anonymous_kib(child.pid)
            for key in cases * count:
                keys = b"\x0f\x0c" + sources[key].name.encode() + b"\r"
                start = time.perf_counter_ns()
                child.send(keys)
                end, data = image_open.receive(child, True, True, True)
                frame = image_open.verify(data, True, True)
                if expected is not None and frame["rgba_sha256"] != expected[key]:
                    raise ValueError(f"wrong picture on reopening {key}")
                opened = status(child.pid)
                child.screen.feed(data)
                if child.screen.has("Waiting on the dock."):
                    raise ValueError(f"stale memo while viewing {key}")
                child.send(b"\x17")
                if not child.wait_screen("Waiting on the dock.", 5):
                    raise ValueError(f"did not return to memo after {key}")
                # Allow the display driver to finish the close. No clocked
                # comparison includes this wait or the screen parser.
                child.pump(.05)
                row = dict(id=key, rgba=frame["rgba_sha256"], opened=opened, closed=status(child.pid))
                if profile:
                    row.update(open_ms=(end-start)/1e6, anonymous_kib=anonymous_kib(child.pid))
                report["rows"].append(row)
            child.send(pty.CTRL_Q)
            if not child.wait_exit(6) or child.status != 0:
                raise ValueError("unclean exit after close cycles")
            for key in cases:
                if digest(sources[key]) != digest(folder/sources[key].name):
                    raise ValueError(f"changed drawing {key}")
            return report
        finally:
            child.close()


def check(report):
    runs = report["runs"]
    if (set(report["inputs"]) != set(LABELS) or set(report["rgba"]) != set(LABELS)
            or runs < 1 or tuple(report["memory_columns_kib"]) != MEMORY
            or not report["limit_mib"] or report["repeats"] < 1):
        raise ValueError("incomplete memory run")
    for key, trials in report["fresh"].items():
        if len(trials) != runs:
            raise ValueError("missing capped samples")
        for frame in trials:
            if (frame["rgba_sha256"] != report["rgba"][key]
                    or not 0 < frame["peak_kib"] <= report["limit_mib"]*1024):
                raise ValueError(f"bad capped sample {key}")
    if set(report["fresh"]) != set(LABELS) or len(report["cycles"]) != 2:
        raise ValueError("missing capped inputs or close cycles")
    for group, limit in zip(report["cycles"], [0, report["cycle_limit_mib"]], strict=True):
        if group["limit_mib"] != limit:
            raise ValueError("incorrect cycle limit")
        snapshots = [group["initial"]]
        for row, key in zip(group["rows"], CYCLE * report["repeats"], strict=True):
            if row["id"] != key or row["rgba"] != report["rgba"][key]:
                raise ValueError("changed picture during close cycles")
            snapshots.extend((row["opened"], row["closed"]))
        for snapshot in snapshots:
            if (len(snapshot) != 4 or min(snapshot) <= 0 or snapshot[0] < snapshot[1]
                    or limit and snapshot[0] > limit * 1024):
                raise ValueError(f"bad process accounting {snapshot}")


def main():
    from render import host, version
    from terminal import viewport

    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--output", type=Path, required=True)
    cli.add_argument("--editor", type=Path, default=ROOT/"cmedit")
    cli.add_argument("--svgcheck", type=Path, default=ROOT/"target/release/examples/svgcheck")
    cli.add_argument("--limit-mib", type=int, default=40)
    cli.add_argument("--cycle-limit-mib", type=int, default=48)
    cli.add_argument("--runs", type=int, default=3)
    cli.add_argument("--repeats", type=int, default=5)
    args = cli.parse_args()
    if min(args.runs, args.repeats, args.limit_mib, args.cycle_limit_mib) < 1:
        cli.error("positive limits and counts required")
    report = host()
    exe = args.editor.resolve()
    report.update(source=source_hash(ROOT), editor=digest(exe), svgcheck=digest(args.svgcheck),
                  scripts={p.name:digest(p) for p in (Path(__file__), HERE/"fixtures.py", HERE/"terminal.py",
                           ROOT/"tools/pty_session.py", ROOT/"tools/image_open.py", ROOT/"tools/decoder_rss.c",
                           ROOT/"tools/format_bench.py", ROOT/"tools/format_fixtures.py", ROOT/"examples/svgcheck.rs")},
                  prlimit=version(["prlimit", "--version"]), memory_columns_kib=MEMORY,
                  runs=args.runs, repeats=args.repeats, limit_mib=args.limit_mib,
                  cycle_limit_mib=args.cycle_limit_mib, fresh={}, cycles=[])
    with tempfile.TemporaryDirectory(prefix="budget-") as home:
        root = Path(home)
        helper = root/"measure"
        subprocess.run(["cc", "-O2", "-DFORMAT_TIMINGS", ROOT/"tools/decoder_rss.c", "-o", helper], check=True)
        env = environment(root)
        os.environ.clear()
        os.environ.update(env)
        folder = root/"docs"
        folder.mkdir()
        sources = generate(folder)
        report["inputs"] = {key:digest(p) for key,p in sources.items()}
        report["rgba"] = {key: hashlib.sha256(viewport(args.svgcheck.resolve(), p).tobytes()).hexdigest()
                          for key,p in sources.items()}
        program, flags = command(exe, args.limit_mib)
        for key, source in sources.items():
            rows = []
            for i in range(args.runs):
                try:
                    (_, peak, _), frame = image_open.sample(program, flags, source, "zlib", True, helper)
                except Exception as exc:
                    raise ValueError(f"{key} round {i+1}, limit {args.limit_mib} MiB") from exc
                if frame["rgba_sha256"] != report["rgba"][key]:
                    raise ValueError(f"incomplete image under limit on {key}")
                rows.append(dict(**frame, peak_kib=round(peak*1024)))
            report["fresh"][key] = rows
            print(key, max(d["peak_kib"] for d in rows), "KiB", flush=True)
        for limit in (0, args.cycle_limit_mib):
            report["cycles"].append(cycles(exe, limit, sources, report["rgba"], args.repeats))
    check(report)
    args.output.parent.mkdir(exist_ok=True, parents=True)
    args.output.write_text(json.dumps(report, indent=2)+"\n")


if __name__ == "__main__":
    main()
