#!/usr/bin/env python3
"""Integration check for auto-reload (a clean buffer follows its file on disk).

Drives the real ./cmedit over a PTY (pty_journal's Session and VT emulator)
and asserts, on the rebuilt screen and on disk:

  1. a clean file rewritten on disk reloads by itself within a poll or two,
     and the status line says Ctrl+Z restores the previous version;
  2. Ctrl+Z brings back the old text, Ctrl+Y the new one;
  3. a buffer with unsaved edits is never replaced: the status line points
     at Revert and the typed text stays;
  4. a file appended to while the caret sits on its last line follows the
     end (tail -f), even when the new end is off screen;
  5. a file kept growing in small writes is not installed half-written:
     the reload lands once it goes quiet, with every line;
  6. with auto-reload = off in the config, nothing reloads and the Revert
     hint shows instead.

    python3 docs/plans/bench/pty_autoreload.py

Exit status is 1 if any step failed.
"""

import os
import shutil
import sys
import tempfile
import time

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from pty_journal import Failure, Session, check   # noqa: E402

CTRL_Q = b"\x11"
CTRL_Z = b"\x1a"
CTRL_Y = b"\x19"
CTRL_END = b"\x1b[1;5F"
NEXT_FILE = b"\x1b."             # Alt+.: next file


def write(path, body):
    """Replace a file's bytes in place (no rename), as many tools do."""
    with open(path, "w") as f:
        f.write(body)


def scratch_root():
    base = os.path.join(os.path.expanduser("~"), ".cache", "cmedit-work")
    os.makedirs(base, exist_ok=True)
    return tempfile.mkdtemp(prefix="autoreload-", dir=base)


def run_main(home):
    a = os.path.join(home, "a.txt")
    log = os.path.join(home, "b.log")
    write(a, "first-version\n")
    write(log, "".join("line-%03d\n" % i for i in range(1, 101)))
    s = Session(home, [a, log])
    try:
        check(s.wait_screen("first-version", 10), "a.txt did not open")
        time.sleep(0.1)

        # 1: rewrite the clean file; it reloads by itself.
        write(a, "second-version\n")
        check(s.wait_screen("second-version", 6), "clean buffer did not reload")
        check(s.wait_screen("Ctrl+Z restores", 2), "no reload notice on the status line")

        # 2: undo and redo the reload.
        s.send(CTRL_Z)
        check(s.wait_screen("first-version", 3), "Ctrl+Z did not restore the old text")
        s.send(CTRL_Y)
        check(s.wait_screen("second-version", 3), "Ctrl+Y did not return to the disk text")

        # 3: a dirty buffer keeps its edits.
        s.type("EDIT-")
        check(s.wait_screen("EDIT-second-version", 3), "typing did not land")
        write(a, "third-version\n")
        check(s.wait_screen("Revert", 6), "dirty buffer: no Revert hint")
        s.pump(2.5)
        check(s.screen.has("EDIT-second-version") and not s.screen.has("third-version"),
              "a dirty buffer was replaced")

        # 4: tail -f on the log. Switch to it, caret to the end, append.
        s.send(NEXT_FILE)
        check(s.wait_screen("line-001", 5), "b.log did not come up")
        s.send(CTRL_END)
        check(s.wait_screen("line-100", 3), "Ctrl+End did not reach the end")
        with open(log, "a") as f:
            f.write("".join("line-%03d\n" % i for i in range(101, 161)))
        check(s.wait_screen("line-160", 6), "the caret did not follow the end of the log")

        # 5: a writer that keeps going in small steps; the reload waits for
        # it to finish and then shows every line.
        with open(log, "a") as f:
            for i in range(161, 181):
                f.write("line-%03d\n" % i)
                f.flush()
                time.sleep(0.15)
                s.pump(0)
        check(s.wait_screen("line-180", 6), "the reload never caught up with the writer")

        print(s.screen.text())
        print("OK: auto-reload (reload, undo/redo, dirty kept, tail, settle)")
        return 0
    except Failure as e:
        print(s.screen.text())
        print("FAIL:", e)
        return 1
    finally:
        try:
            s.kill()
            s.pump(0.3)
        except OSError:
            pass


def run_off(home):
    cfgdir = os.path.join(home, ".config", "cmedit")
    os.makedirs(cfgdir, exist_ok=True)
    write(os.path.join(cfgdir, "config"), "auto-reload = off\n")
    c = os.path.join(home, "c.txt")
    write(c, "kept-version\n")
    s = Session(home, [c])
    try:
        check(s.wait_screen("kept-version", 10), "c.txt did not open")
        time.sleep(0.1)
        write(c, "disk-version\n")
        check(s.wait_screen("Revert", 6), "auto-reload off: no Revert hint")
        s.pump(2.5)
        check(s.screen.has("kept-version") and not s.screen.has("disk-version"),
              "auto-reload off still reloaded")
        print("OK: auto-reload = off leaves the buffer alone")
        return 0
    except Failure as e:
        print(s.screen.text())
        print("FAIL:", e)
        return 1
    finally:
        try:
            s.send(CTRL_Q)
            s.pump(0.5)
            s.kill()
        except OSError:
            pass


def main():
    rc = 0
    for fn in (run_main, run_off):
        home = scratch_root()
        try:
            rc |= fn(home)
        finally:
            shutil.rmtree(home, ignore_errors=True)
    return rc


if __name__ == "__main__":
    sys.exit(main())
