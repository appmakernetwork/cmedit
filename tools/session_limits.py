#!/usr/bin/env python3
"""Compare low-memory open outcomes in disposable Linux terminal sessions."""

import argparse
from collections import Counter
import csv
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import tempfile

from compare import FRAME
from format_bench import ROOT, digest, environment
import pty_session_memory as memory


class AllocationAbort(RuntimeError):
    """A historical executable can terminate before sending a frame."""

    def __init__(self, path, limit, size):
        super().__init__(f"{path.name} at {limit} MiB aborted allocating {size} bytes")
        self.size = size


def trial(work, editor, path, marker, limit, expected=None):
    """Require a usable editor after either a complete frame or an explicit refusal."""
    with memory.session(work, editor, path, limit=limit, graphics=marker is None) as (child, root):
        (root / "next.txt").write_text("Ready for another file.\n")
        before = memory.settle(child)
        start = len(child.received)
        child.send(b"\x0f\x0c" + path.name.encode() + b"\r")

        def ready():
            if child.reap() or child.screen.has("Open failed"):
                return True
            if not child.screen.has("[2/2]"):
                return False
            if marker:
                return child.screen.has(marker)
            # The first tab header can precede the last animation packet.
            command = b"\x1b_Ga=a,i=1,q=2,s=3,v=1" if path.name == "anim.gif" else b"\x1b_Ga=T,"
            pos = child.received.find(command, start)
            return pos >= start and child.received.find(FRAME, pos) >= 0

        complete = child.until(ready, 12)
        if child.reap():
            child.wait_exit()
            failed = re.search(rb"memory allocation of (\d+) bytes failed", child.received)
            if failed and os.waitstatus_to_exitcode(child.status) == -signal.SIGABRT:
                raise AllocationAbort(path, limit, int(failed[1]))
            raise ValueError(f"{path.name} at {limit} MiB exited unexpectedly")
        if not complete:
            raise ValueError(f"{path.name} at {limit} MiB stopped responding")
        opened = memory.settle(child)
        if child.screen.has("Open failed"):
            if "memory" not in child.screen.text().lower():
                raise ValueError(f"unexpected refusal for {path.name}: {child.screen.text()}")
            outcome = "refused"
            memory.measure_key(child, b"\x1b", lambda s: s.has(memory.MEMO) and not s.has("Open failed"))
        else:
            outcome = "opened"
            if child.screen.has(memory.MEMO):
                raise ValueError(f"stale memo on {path.name}")
            if path.suffix == ".csv" and child.screen.has("Not enough memory for the table index"):
                outcome = "text"
            elif expected is not None:
                frame = (memory.text_frame(child) if marker else
                         memory.kitty_frame(path.name, bytes(child.received[start:]), (960, 640)))
                if frame != expected:
                    raise ValueError(f"inconsistent display of {path.name} at {limit} MiB")
            memory.close_file(child)
        memory.open_file(child, "next.txt", "Ready for another file.")
        memory.close_file(child)
        after = memory.settle(child)
        return dict(file=path.name, limit_mib=limit, outcome=outcome,
                    initial_anon_kib=before["anon"], peak_virtual_kib=opened["virtual_peak"],
                    peak_rss_kib=max(opened["peak"], opened["rss"]), closed_anon_kib=after["anon"])


def compare(work, editor, before, path, marker, limit, expected=None):
    row = trial(work, editor, path, marker, limit, expected)
    # Only an explicit archived control may abort. Any unexpected
    # signal, timeout or missing frame still fails the comparison.
    if before:
        try:
            old = trial(work, before, path, marker, limit, expected)
            row.update(before=old["outcome"], before_failed_bytes="")
        except AllocationAbort as error:
            row.update(before="aborted", before_failed_bytes=error.size)
    return row


def run(work, editor, before, photo):
    from session_bench import CASES, documents

    folder = work / "docs"
    folder.mkdir()
    documents(folder, photo)
    rows = []
    for key, marker in CASES.items():
        if "/" in key:
            continue
        path = folder / key
        ref = memory.cycles(work, editor, path, marker, 1)["rows"][0]["frame"]
        sha = digest(path)
        for cap in (40, 48):
            result = compare(work, editor, before, path, marker, cap, ref)
            rows.append(dict(**result, input_sha256=sha, reference_frame=ref))
        print(key, *(r["outcome"] for r in rows[-2:]), flush=True)
    for cap in (40, 48):
        for label in ("before", "outcome"):
            print(cap, label, dict(Counter(r[label] for r in rows if r["limit_mib"] == cap)))
    return rows


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--editor", type=Path, default=ROOT / "cmedit")
    cli.add_argument("--before", type=Path, required=True)
    cli.add_argument("--csv", type=Path, required=True)
    cli.add_argument("--photo", type=Path, default=ROOT / "assets/workshop.png")
    args = cli.parse_args()
    if platform.system() != "Linux" or platform.libc_ver()[0] != "glibc" or not shutil.which("prlimit"):
        cli.error("requires Linux with glibc and prlimit")
    with tempfile.TemporaryDirectory(prefix="session-limits-") as tmp:
        root = Path(tmp)
        env = environment(root)
        os.environ.clear()
        os.environ.update(env)
        data = run(root, args.editor.resolve(), args.before.resolve(), args.photo)
    with args.csv.open("w", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(data[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(data)
