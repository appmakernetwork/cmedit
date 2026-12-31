#!/usr/bin/env python3
"""Check a measured editor over the isolated, shaped OpenSSH link."""

import argparse
from datetime import datetime, timezone
import gzip
import json
import os
from pathlib import Path
import re
import shutil
from statistics import median
import subprocess
import tempfile

from format_bench import ROOT, digest, environment, source_hash
from page_bench import REPLY
from picture_bench import ssh_link
import pty_session as pty
import pty_session_memory as memory
from session_bench import documents

# In each row, compare the uncapped editors. For the two larger uploads
# also measure the new editor under pressure, checking the same pixels.
CASES = (("photo-420.jpg", 120, 0), ("photo.png", 120, 0), ("screen.png", 120, 0),
         ("curves.svg", 120, 0), ("log.pdf", 120, 0), ("anim.gif", 120, 48),
         ("large.png", 300, 64))
MBPS, RTT = 10, 40


def measure(link, work, editor, source, cols, cap):
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        root = Path(tmp)
        (root / "memo.txt").write_text(memory.MEMO + "\n")
        shutil.copyfile(source, root / source.name)
        shutil.copy2(work / "meter", root / "meter")
        launcher = root / "launch"
        rows = cols // 3
        limit = f"--as={cap << 20}:{cap << 20}" if cap else ""
        launcher.write_text(f'#!/bin/sh\nset -e\nstty rows {rows} cols {cols}\n'
                            f'exec prlimit --core=0:0 {limit} -- /job/meter "$@"\n')
        launcher.chmod(0o700)
        _, child = link.start(tmp, launcher, [str(editor), "memo.txt"])
        try:
            child.screen = pty.Screen(rows, cols)
            if not child.wait_screen(memory.MEMO, 8):
                raise ValueError("missing remote memo")
            child.send(REPLY + b"\x1b_Gi=33;OK\x1b\\")
            if source.name == "anim.gif":
                child.send(b"\x1bP>|kitty(0.39.1)\x1b\\")
            child.pump(.2)
            ms, frame, wire = memory.open_file(child, source.name, None)
            close = memory.close_file(child)
            child.send(pty.CTRL_Q)
            if not child.wait_exit(8) or child.status:
                raise ValueError("remote editor failed")
            counters = re.search(rb"cpu_us=(\d+) peak_rss_kib=(\d+)", child.received)
            if not counters or digest(root / source.name) != digest(source):
                raise ValueError("missing counters or changed remote document")
            return dict(open_ms=ms, close_ms=close, frame=frame, bytes=wire,
                        cpu_ms=int(counters[1]) / 1000, peak_kib=int(counters[2]))
        finally:
            child.close()


def validate(row, expected, cap):
    if row["frame"] != expected or min(row[k] for k in ("open_ms", "close_ms", "peak_kib", "cpu_ms")) <= 0:
        raise ValueError("different decoded pixels or missing remote measurement")
    if cap and row["peak_kib"] > cap * 1024:
        raise ValueError("unexpected remote peak")
    if not 0 < row["bytes"] * 8 <= (row["open_ms"] + 1) * MBPS * 1000:
        raise ValueError("transfer exceeded the link rate")


def run(args, work):
    from session_report import audit
    local = json.loads(gzip.decompress(args.study.read_bytes()))
    audit(local)
    programs = dict(before=args.before.resolve(), current=args.editor.resolve())
    if (local["photo"] != digest(args.photo) or local["source"] != source_hash(ROOT)
            or any(digest(exe) != local["editors"][k] for k, exe in programs.items())):
        raise ValueError("use the same source, binaries and artwork as the local run")
    if local["cpus"] != sorted(os.sched_getaffinity(0)):
        raise ValueError("use the same CPU affinity as the local run")
    docs = work / "docs"
    docs.mkdir()
    documents(docs, args.photo)
    subprocess.run(["cc", "-O2", "-DFORMAT_TIMINGS", ROOT / "tools/decoder_rss.c",
                    "-o", work / "meter"], check=True)
    link = ssh_link.Link(work / "channel", MBPS, RTT)
    result = dict(date=datetime.now(timezone.utc).isoformat(), study=digest(args.study),
                  cpus=local["cpus"], rounds=args.rounds, mbps=MBPS, rtt_ms=RTT, cases={},
                  scripts={f: digest(ROOT / "tools" / f) for f in (
                      "session_ssh.py", "picture_bench/ssh_link.py", "decoder_rss.c",
                      "pty_session_memory.py", "image_open.py")},
                  tools={k: digest(Path(shutil.which(p))) for k, p in (
                      ("ssh", "ssh"), ("sshd", ssh_link.SSHD), ("bwrap", "bwrap"))})
    for i, (key, cols, cap) in enumerate(CASES):
        if digest(docs / key) != local["inputs"][key]:
            raise ValueError(f"input changed for {key}")
        ref = local["grids"][str(cols)]["0"] if cols != 120 else local["files"][key]["current"][0]
        expected = ref["rows"][0]["frame"]
        runs = {k: [] for k in ("before", "current", "limited") if k != "limited" or cap}
        for j in range(args.rounds):
            order = list(runs)
            if (i + j) % 2:
                order.reverse()
            for label in order:
                limit = cap if label == "limited" else 0
                exe = programs.get(label, programs["current"])
                row = measure(link, work, exe, docs / key, cols, limit)
                validate(row, expected, limit)
                runs[label].append(row)
        result["cases"][key] = dict(cols=cols, rows=cols // 3, limit_mib=cap, trials=runs)
        print(key, *(f"{k} {median(r['open_ms'] for r in v):.1f} ms" for k, v in runs.items()), flush=True)
    result["negotiated"] = link.negotiated
    return result


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--study", type=Path, required=True)
    cli.add_argument("--before", type=Path, required=True)
    cli.add_argument("--editor", type=Path, default=ROOT / "cmedit")
    cli.add_argument("--rounds", type=int, default=4)
    cli.add_argument("--photo", type=Path, default=ROOT / "assets/workshop.png")
    cli.add_argument("--output", type=Path, required=True)
    args = cli.parse_args()
    if args.rounds < 1:
        cli.error("positive round count required")
    with tempfile.TemporaryDirectory(prefix="session-link-") as tmp:
        work = Path(tmp)
        env = environment(work)
        os.environ.clear()
        os.environ.update(env)
        report = run(args, work)
    args.output.write_bytes(gzip.compress(json.dumps(report, separators=(",", ":")).encode(), mtime=0))


if __name__ == "__main__":
    main()
