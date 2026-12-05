#!/usr/bin/env python3
"""PTY verification of the terminal panel (plan 0046, phase H1).

Drives the real ./cmedit over a pseudo-terminal (pty_journal.Session and
its small VT emulator, which answers no capability queries, so the editor
sees a terminal without the kitty keyboard protocol) and checks:

  a. panel: Ctrl+` (sent in its CSI u form, 96;5u) opens the panel and a
     shell starts in it (its prompt shows); `echo hi` runs and `hi` shows;
     Ctrl+` again gives the document the keys (typing lands in the
     buffer, not at the prompt) and once more gives them back; a drag of
     the header moves the panel's top edge; the maximise button leaves
     the document its three rows; `exit` shows "[exited 0]" and Ctrl+D
     closes the terminal and the panel.
     After the drag `stty size` in the shell matches the panel's grid (the
     pty is resized).
  b. teardown: with a long `sleep` in the foreground, Ctrl+Q asks
     ("Running Commands"); after Quit the job is gone (the pty is closed
     on the way out).
  c. idlequit: an idle shell does not hold up Ctrl+Q.

The shell is /bin/sh with a known prompt, in a throwaway HOME under
~/.cache/cmedit-work.

    python3 docs/plans/bench/pty_term.py [scenario...]

Exit status is the number of failed scenarios.
"""

import os
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_journal as pj  # noqa: E402

if os.environ.get("CMEDIT_BIN"):
    pj.BINARY = os.path.abspath(os.environ["CMEDIT_BIN"])

WORK = os.path.expanduser("~/.cache/cmedit-work")
ROWS, COLS = 30, 100
PROMPT = "hub$ "
TOGGLE = b"\x1b[96;5u"      # Ctrl+` as the kitty protocol reports it
CTRL_D = b"\x04"
CTRL_Q = b"\x11"
check = pj.check


def new_home():
    os.makedirs(WORK, exist_ok=True)
    return tempfile.mkdtemp(prefix="cmedit-term-", dir=WORK)


def session(home):
    os.environ["SHELL"] = "/bin/sh"
    os.environ["PS1"] = PROMPT
    os.environ.pop("ENV", None)
    return pj.Session(home, rows=ROWS, cols=COLS)


def lines(s):
    return s.screen.text().split("\n")


def header_row(s):
    """The panel's header: the row with its key hint (^`) and buttons."""
    for i, l in enumerate(lines(s)):
        if "^`" in l and "\u2715" in l:
            return i
    return None


def click(s, row, col, clicks=1):
    for _ in range(clicks):
        s.send(b"\x1b[<0;%d;%dM" % (col + 1, row + 1))
        s.send(b"\x1b[<0;%d;%dm" % (col + 1, row + 1))
    s.pump(0.2)


def drag(s, row, col, to_row):
    s.send(b"\x1b[<0;%d;%dM" % (col + 1, row + 1))
    s.pump(0.1)
    step = -1 if to_row < row else 1
    for r in range(row + step, to_row + step, step):
        s.send(b"\x1b[<32;%d;%dM" % (col + 1, r + 1))
        s.pump(0.05)
    s.send(b"\x1b[<0;%d;%dm" % (col + 1, to_row + 1))
    s.pump(0.3)


def scenario_panel():
    home = new_home()
    s = session(home)
    try:
        s.pump(1.0)
        s.send(TOGGLE)
        check(s.wait_screen(PROMPT.strip(), 10), "no shell prompt in the panel:\n" + s.screen.text())
        hdr = header_row(s)
        check(hdr is not None, "no panel header:\n" + s.screen.text())
        s.type("echo hi\r")
        check(s.until(lambda: any(l == "hi" for l in lines(s)), 5),
              "`echo hi` did not print hi:\n" + s.screen.text())
        check("Editor" in lines(s)[hdr], "header does not offer the way back to the editor")
        # Ctrl+` again: the document has the keys
        s.send(TOGGLE)
        s.pump(0.3)
        check("Terminal" in lines(s)[header_row(s)], "header does not offer the way to the terminal")
        s.type("zq")
        s.pump(0.3)
        check(not any((PROMPT + "zq") in l for l in lines(s)), "typing went to the shell")
        check(any(l.lstrip(" 0123456789").startswith("zq") for l in lines(s)[:hdr]),
              "typing did not reach the document:\n" + s.screen.text())
        s.send(TOGGLE)
        s.pump(0.3)
        check("Editor" in lines(s)[header_row(s)], "toggle did not return to the panel")
        # drag the top edge up by 5 rows from a spot with no button on it
        # (the middle of the header shows the directory, which grabs too)
        top = header_row(s)
        drag(s, top, COLS // 2, top - 5)
        new_top = header_row(s)
        check(new_top == top - 5, "drag moved the header from %s to %s, wanted %s" % (top, new_top, top - 5))
        # the pty follows the panel: the grid under the header, less the
        # scroll bar column
        status = next(i for i, l in enumerate(lines(s)) if "Ln " in l and "Col " in l)
        want = "%d %d" % (status - new_top - 1, COLS - 1)
        s.type("clear; stty size\r")
        check(s.until(lambda: want in lines(s), 5),
              "stty size is not %r after the drag:\n%s" % (want, s.screen.text()))
        # the maximise button: the document keeps menu bar + 3 rows
        row = lines(s)[new_top]
        col = row.find("\u25b4")
        check(col >= 0, "no maximise button in %r" % row)
        click(s, new_top, col)
        maxed = header_row(s)
        check(maxed == 1 + 3, "maximised header at row %s, wanted 4" % maxed)
        click(s, maxed, lines(s)[maxed].find("\u25be"))
        check(header_row(s) == new_top, "restore did not return the height")
        # the shell exits; Ctrl+D closes the terminal and the panel
        s.type("exit\r")
        check(s.wait_screen("[exited 0]", 5), "no exit badge:\n" + s.screen.text())
        s.send(CTRL_D)
        s.pump(0.5)
        check(header_row(s) is None, "panel still showing after Ctrl+D:\n" + s.screen.text())
        s.send(CTRL_Q)
        s.pump(0.5)
        # the buffer is modified ("zq"): answer the save prompt with Don't Save
        if not s.reap():
            s.send(b"n")
            s.pump(0.3)
        if not s.reap():
            s.send(b"\x1b[C\r")
        check(s.wait_exit(5), "editor did not quit:\n" + s.screen.text())
    finally:
        s.close()


def scenario_teardown():
    home = new_home()
    s = session(home)
    marker = "317.25"
    try:
        s.pump(0.5)
        s.send(TOGGLE)
        check(s.wait_screen(PROMPT.strip(), 10), "no shell prompt")
        s.type("sleep %s\r" % marker)
        s.pump(0.5)
        running = subprocess.run(["pgrep", "-f", "sleep " + marker], capture_output=True).stdout
        check(running.strip(), "the sleep did not start")
        s.send(TOGGLE)
        s.pump(0.2)
        s.send(CTRL_Q)
        # the pty knows the foreground job is not the shell: Quit asks first
        check(s.wait_screen("Running Commands", 5) and s.screen.has("is running a command"),
              "no quit confirmation for a running command:\n" + s.screen.text())
        check(not s.reap(), "the editor quit without asking")
        s.send(b"\r")
        check(s.wait_exit(5), "editor did not quit:\n" + s.screen.text())
        deadline = time.monotonic() + 3
        left = b"x"
        while time.monotonic() < deadline and left.strip():
            left = subprocess.run(["pgrep", "-f", "sleep " + marker], capture_output=True).stdout
            time.sleep(0.1)
        check(not left.strip(), "the terminal's job outlived the editor: %r" % left)
    finally:
        s.close()
        subprocess.run(["pkill", "-f", "sleep " + marker])


def scenario_idlequit():
    """An idle shell is no reason to ask: Ctrl+Q quits at once."""
    home = new_home()
    s = session(home)
    try:
        s.pump(0.5)
        s.send(TOGGLE)
        check(s.wait_screen(PROMPT.strip(), 10), "no shell prompt")
        s.send(TOGGLE)
        s.pump(0.2)
        s.send(CTRL_Q)
        check(s.wait_exit(3), "an idle terminal held up the quit:\n" + s.screen.text())
    finally:
        s.close()


SCENARIOS = [("panel", scenario_panel), ("teardown", scenario_teardown), ("idlequit", scenario_idlequit)]


def main():
    want = sys.argv[1:]
    failed = 0
    for name, fn in SCENARIOS:
        if want and name not in want:
            continue
        t = time.monotonic()
        try:
            fn()
            print("%-10s PASS  (%.1f s)" % (name, time.monotonic() - t))
        except Exception as e:
            failed += 1
            print("%-10s FAIL  (%.1f s)  %s" % (name, time.monotonic() - t, e))
        sys.stdout.flush()
    return failed


if __name__ == "__main__":
    sys.exit(main())
