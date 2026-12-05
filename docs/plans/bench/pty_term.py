#!/usr/bin/env python3
"""PTY verification of the terminal panel (plan 0046, phases H1 and H3).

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
  d. activity (phase H3): `python3 -c "b=bytearray(200 MiB); sleep(2)"`
     shows in the header while it runs (name, time, memory over 100 MiB);
     Shift+F9 opens the Terminal Activity report, whose row for it reads
     about 2 s and a peak of 170..260 MiB; `sleep 30`, then `k` on its
     line in the report, ends with INT; `e` opens the history as a CSV
     table. PTY_TERM_SHOW=1 prints the screens.
  e. headermenu (phase H3): a right press on the header opens its menu and
     Interrupt ends a `sleep 30`; with terminal-notify-after = 1, a
     `sleep 2` that ends while the document has the keys is announced on
     the status bar.
  f. vtwire: OSC 0 sets the tab title in the header; ?2026 synchronized
     output repaints via the 150 ms timeout before a 1.5 s sleep finishes
     and then finishes on release; OSC 9 emitted while the panel is hidden
     announces on the status bar.
  g. signals (review fixes): in a job-control bash shell, an idle prompt
     omits Terminate/Kill/Pause/Resume from the header menu and survives;
     pausing `sh -c 'sleep 2; echo RESUMED_DONE'` stops it while bash
     reclaims the foreground, Resume wakes the recorded group in the
     background and prints RESUMED_DONE, then clears once gone; Kill ends
     `sleep 30` without harming the shell; a long command finishing via
     shell marks while the panel is hidden repaints its status note.
  h. paste (driver review fixes): a 200 KB bracketed paste from the outer
     terminal into the panel, once while `cat > got1.txt` reads and once
     while `sleep 3; cat > got2.txt` does not read yet: within a second of
     each the editor still repaints (Ctrl+` moves the keys to the document
     and back, the header says so), and once the child reads, every byte
     arrives in order (`wc -c`, and the file equals the payload). Before
     the writer thread the event loop waited in write(2) and froze for good.
  i. restart: `exit` and Enter five times; the editor holds one /dev/ptmx
     (each restart closes the exited pty), and under umask 002 with a
     0775 ~/.cache/cmedit (the journal's) the control socket still works
     (the cache directory is narrowed to 0700; CMEDIT_SOCKET is set).

  h. uifix (UI review fixes): with `less` on the alternate screen over
     lines the shell printed, a drag over a row and Terminal > Open
     Selection as Document give the text less shows, not the shell's line
     behind it; a child that turned mouse reporting on (a small Python
     program echoing what it reads) gets a press in the grid, the drag
     and, with the pointer over the document by then, the release.

The shell is /bin/sh with a known prompt, in a throwaway HOME under
~/.cache/cmedit-work.

    python3 docs/plans/bench/pty_term.py [scenario...]

Exit status is the number of failed scenarios.
"""

import os
import select
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_journal as pj  # noqa: E402

if os.environ.get("CMEDIT_BIN"):
    pj.BINARY = os.path.abspath(os.environ["CMEDIT_BIN"])

WORK = os.environ.get("PTY_TERM_WORK") or os.path.expanduser("~/.cache/cmedit-work")   # scratch homes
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


SHIFT_F9 = b"\x1b[20;2~"    # Terminal Activity, from the panel too
MEM_CMD = 'python3 -c "b=bytearray(200*1024*1024); import time; time.sleep(2)"'


def show(title, s):
    """Print the screen when PTY_TERM_SHOW is set (for a report or a look)."""
    if os.environ.get("PTY_TERM_SHOW"):
        print("---- %s ----" % title)
        print("\n".join(l.rstrip() for l in lines(s)))
        print("----")
        sys.stdout.flush()


def run_rows(s, run_id):
    """The screen rows of the report that are command #run_id's."""
    tag = "#%d " % run_id
    return [(i, l) for i, l in enumerate(lines(s)) if tag in l[:24]]


def parse_bytes(num, unit):
    return float(num) * {"KiB": 1 / 1024, "MiB": 1, "GiB": 1024}[unit]


def scenario_activity():
    """Process statistics, the header's live figures and the Terminal Activity
    report (phase H3). No shell integration here (/bin/sh): the samples find
    the command boundaries."""
    import re
    home = new_home()
    os.environ["SHELL"] = "/bin/sh"
    os.environ["PS1"] = PROMPT
    os.environ.pop("ENV", None)
    s = pj.Session(home, rows=46, cols=120)
    try:
        s.pump(1.0)
        s.send(TOGGLE)
        check(s.wait_screen(PROMPT.strip(), 10), "no shell prompt in the panel:\n" + s.screen.text())
        s.pump(1.2)   # an idle sample: the model knows the shell
        s.type(MEM_CMD + "\r")
        # the header shows the running command, its time and its memory
        def live_header():
            h = header_row(s)
            return h is not None and "\u25cf python3" in lines(s)[h] and "MiB" in lines(s)[h]
        check(s.until(live_header, 4), "the header shows no live figures:\n" + s.screen.text())
        show("panel header, command running", s)
        hdr = lines(s)[header_row(s)]
        m = re.search(r"(\d+(?:\.\d+)?) (MiB|GiB)", hdr)
        check(m and parse_bytes(*m.groups()) > 100, "header memory is off: %r" % hdr)
        # it ends; the header goes back to the directory
        check(s.until(lambda: "\u25cf" not in lines(s)[header_row(s)], 6),
              "the header still shows a running command:\n" + s.screen.text())
        # the report, from the panel
        s.send(SHIFT_F9)
        check(s.wait_screen("Recent commands", 5), "no Terminal Activity report:\n" + s.screen.text())
        check(s.until(lambda: len(run_rows(s, 1)) >= 1, 3), "no row for command #1:\n" + s.screen.text())
        show("Terminal Activity after the python run", s)
        row = run_rows(s, 1)[0][1]
        m = re.search(r"#1\s+\d\d:\d\d:\d\d\s+(\d+(?:\.\d+)?) (ms|s)\s+(\S+)\s+(\d+(?:\.\d+)?) (KiB|MiB|GiB)", row)
        check(m, "cannot read the recent-commands row: %r" % row)
        secs = float(m.group(1)) / (1000 if m.group(2) == "ms" else 1)
        peak = parse_bytes(m.group(4), m.group(5))
        check(1.7 <= secs <= 2.7, "duration %.2f s, wanted about 2 s: %r" % (secs, row))
        check(170 <= peak <= 260, "peak %.0f MiB, wanted 170..260: %r" % (peak, row))
        check("python3" in row, "the row does not name the command: %r" % row)
        # a long command, interrupted from the report
        s.send(TOGGLE)
        s.pump(0.3)
        s.type("sleep 30\r")
        s.pump(1.5)
        s.send(SHIFT_F9)
        check(s.until(lambda: any("\u25cf" in l and "#2" in l and "sleep 30" in l for l in lines(s)[:header_row(s)]), 5),
              "the report does not show the running sleep:\n" + s.screen.text())
        show("Terminal Activity, sleep 30 running", s)
        r, l = next((i, l) for i, l in enumerate(lines(s)) if "\u25cf" in l and "#2" in l and "sleep 30" in l)
        click(s, r, l.find("#2"))
        s.type("k")
        def interrupted():
            return any("INT" in l and "sleep 30" in l for _, l in run_rows(s, 2))
        check(s.until(interrupted, 6), "sleep 30 did not end with INT:\n" + s.screen.text())
        show("Terminal Activity after k", s)
        # e: the history as a CSV table
        s.type("e")
        check(s.wait_screen("terminal-activity.csv", 3) and s.screen.has("duration_s"),
              "no CSV table:\n" + s.screen.text())
        show("the CSV export", s)
        s.send(CTRL_Q)
        s.pump(0.5)
        if not s.reap():
            s.send(b"\r")
        check(s.wait_exit(5), "editor did not quit:\n" + s.screen.text())
    finally:
        s.close()


def scenario_headermenu():
    """The header's menu interrupts the running command, and a long command
    that ends while the document has the keys is announced on the status bar
    (terminal-notify-after)."""
    home = new_home()
    cfgdir = os.path.join(home, ".config", "cmedit")
    os.makedirs(cfgdir, exist_ok=True)
    with open(os.path.join(cfgdir, "config"), "w") as f:
        f.write("terminal-notify-after = 1\n")
    s = session(home)
    try:
        s.pump(0.5)
        s.send(TOGGLE)
        check(s.wait_screen(PROMPT.strip(), 10), "no shell prompt in the panel:\n" + s.screen.text())
        s.pump(1.2)
        s.type("sleep 30\r")
        check(s.until(lambda: "\u25cf sleep 30" in lines(s)[header_row(s)], 4),
              "the header does not show the running sleep:\n" + s.screen.text())
        # a right press on the header: its menu, with the signals
        h = header_row(s)
        s.send(b"\x1b[<2;%d;%dM" % (30, h + 1))
        s.send(b"\x1b[<2;%d;%dm" % (30, h + 1))
        check(s.wait_screen("Interrupt (SIGINT)", 3) and s.screen.has("Pause (SIGSTOP)")
              and s.screen.has("Terminal Activity"), "no header menu:\n" + s.screen.text())
        show("the header's menu", s)
        r, l = next((i, l) for i, l in enumerate(lines(s)) if "Interrupt (SIGINT)" in l)
        click(s, r, l.find("Interrupt"))
        check(s.until(lambda: "\u25cf" not in lines(s)[header_row(s)], 5),
              "Interrupt did not end the sleep:\n" + s.screen.text())
        # a command of 2 s that ends while the document has the keys
        s.type("sleep 2\r")
        s.pump(0.3)
        s.send(TOGGLE)
        check(s.until(lambda: any("sleep 2" in l and "after 2" in l for l in lines(s)[-2:]), 6),
              "the long command was not announced:\n" + s.screen.text())
        show("a long command announced", s)
        s.send(CTRL_Q)
        check(s.wait_exit(5), "editor did not quit:\n" + s.screen.text())
    finally:
        s.close()


def scenario_vtwire():
    """Emulator-to-hub wiring: OSC 0 tab title, ?2026 sync-output 150 ms
    timeout and release, and OSC 9 notification while the panel is hidden."""
    home = new_home()
    s = session(home)
    try:
        s.pump(0.5)
        s.send(TOGGLE)
        check(s.wait_screen(PROMPT.strip(), 10), "no shell prompt in the panel:\n" + s.screen.text())
        # 1. OSC 0 title becomes the tab label in the header
        s.type("printf '\\033]0;%s-%s\\007' hello title\r")
        check(s.until(lambda: header_row(s) is not None and "hello-title" in lines(s)[header_row(s)], 5),
              "tab header did not show OSC 0 title:\n" + s.screen.text())
        show("OSC 0 title in tab header", s)
        # 2. ?2026 synchronized output: 150 ms timeout repaints without more
        #    output (before the 1.5 s sleep finishes), then release completes.
        s.type("printf '\\033[?2026h%s%s' SYNCHELD 1; sleep 1.5; printf '%s%s\\033[?2026l\\n' SYNCDONE 2\r")
        check(s.until(lambda: any("SYNCHELD1" in l for l in lines(s)), 1.0),
              "?2026 held text did not appear after 150 ms timeout:\n" + s.screen.text())
        check(not any("SYNCDONE2" in l for l in lines(s)),
              "SYNCDONE2 appeared before sleep finished:\n" + s.screen.text())
        check(s.until(lambda: any("SYNCDONE2" in l for l in lines(s)), 5),
              "?2026 released output did not appear:\n" + s.screen.text())
        show("after ?2026 release", s)
        # 3. OSC 9 emitted while the panel is hidden lands on the status bar
        h = header_row(s)
        check(h is not None, "no panel header before hide:\n" + s.screen.text())
        hide_col = lines(s)[h].find("\u2013")
        check(hide_col >= 0, "no hide button in %r" % lines(s)[h])
        s.type("sleep 0.6; printf '\\033]9;%s-%s\\007' wire done\r")
        s.pump(0.1)
        click(s, h, hide_col)
        check(header_row(s) is None, "panel did not hide:\n" + s.screen.text())
        check(s.until(lambda: any("wire-done" in l for l in lines(s)[-2:]), 5),
              "OSC 9 notification did not appear on status bar while hidden:\n" + s.screen.text())
        show("OSC 9 on status bar while hidden", s)
        s.pump(0.2)

        s.send(CTRL_Q)
        check(s.wait_exit(5), "editor did not quit:\n" + s.screen.text())
    finally:
        s.close()


def scenario_signals():
    """Job-control shell signal rules: idle prompt hides destructive signals,
    Pause/Resume targets the recorded process group even after bash takes the
    foreground back, Kill leaves the shell alive, and a hidden panel's
    mark-driven long-command note repaints without a keypress."""
    home = new_home()
    cfgdir = os.path.join(home, ".config", "cmedit")
    os.makedirs(cfgdir, exist_ok=True)
    with open(os.path.join(cfgdir, "config"), "w") as f:
        f.write("terminal-notify-after = 1\n")
    with open(os.path.join(home, ".bashrc"), "w") as f:
        f.write("PS1='hub$ '\n")
    os.environ["SHELL"] = "/bin/bash"
    os.environ["PS1"] = PROMPT
    os.environ.pop("ENV", None)
    s = pj.Session(home, rows=ROWS, cols=COLS)
    try:
        s.pump(0.5)
        s.send(TOGGLE)
        check(s.wait_screen(PROMPT.strip(), 10), "no bash prompt in the panel:\n" + s.screen.text())
        s.pump(0.5)

        def open_header_menu():
            h = header_row(s)
            check(h is not None, "header row missing:\n" + s.screen.text())
            s.send(b"\x1b[<2;%d;%dM" % (30, h + 1))
            s.send(b"\x1b[<2;%d;%dm" % (30, h + 1))
            check(s.wait_screen("Interrupt (SIGINT)", 3), "header menu did not open:\n" + s.screen.text())

        # 1. Idle prompt: destructive signals and Resume are absent; shell survives.
        open_header_menu()
        show("signals: idle header menu", s)
        check(not s.screen.has("Terminate (SIGTERM)"), "Terminate shown at idle prompt:\n" + s.screen.text())
        check(not s.screen.has("Kill (SIGKILL)"), "Kill shown at idle prompt:\n" + s.screen.text())
        check(not s.screen.has("Pause (SIGSTOP)"), "Pause shown at idle prompt:\n" + s.screen.text())
        check(not s.screen.has("Resume (SIGCONT)"), "Resume shown at idle prompt:\n" + s.screen.text())
        s.send(b"\x1b")
        s.pump(0.2)
        s.type("echo SHELL_OK\r")
        check(s.until(lambda: any("SHELL_OK" in l and "echo" not in l for l in lines(s)), 5),
              "shell did not respond after idle menu:\n" + s.screen.text())

        # 2. Pause a command under job-control bash, then Resume the recorded group.
        s.type("sh -c 'sleep 2; echo RESUMED_DONE'\r")
        check(s.until(lambda: header_row(s) is not None and "\u25cf" in lines(s)[header_row(s)], 4),
              "header does not show running sh command:\n" + s.screen.text())
        open_header_menu()
        check(s.screen.has("Pause (SIGSTOP)") and s.screen.has("Kill (SIGKILL)")
              and not s.screen.has("Resume (SIGCONT)"),
              "running header menu wrong:\n" + s.screen.text())
        r, l = next((i, l) for i, l in enumerate(lines(s)) if "Pause (SIGSTOP)" in l)
        click(s, r, l.find("Pause"))
        # Wait past the 2 s sleep: while paused, RESUMED_DONE must not appear.
        s.pump(2.4)
        check(not any("RESUMED_DONE" in l and "echo" not in l for l in lines(s)),
              "command was not paused (RESUMED_DONE appeared):\n" + s.screen.text())
        # Bash reclaimed the foreground, so Resume must be offered and Pause/Kill absent.
        open_header_menu()
        show("signals: paused header menu", s)
        check(s.screen.has("Resume (SIGCONT)"), "Resume missing while paused:\n" + s.screen.text())
        check(not s.screen.has("Pause (SIGSTOP)") and not s.screen.has("Kill (SIGKILL)"),
              "Pause/Kill still shown after bash reclaimed foreground:\n" + s.screen.text())
        r, l = next((i, l) for i, l in enumerate(lines(s)) if "Resume (SIGCONT)" in l)
        click(s, r, l.find("Resume"))
        check(s.until(lambda: any("Resumed in the background" in l for l in lines(s)[-2:]), 3),
              "status bar did not note background resume:\n" + s.screen.text())
        check(s.until(lambda: any("RESUMED_DONE" in l and "echo" not in l for l in lines(s)), 6),
              "resumed command did not finish printing RESUMED_DONE:\n" + s.screen.text())
        # Once the resumed group exits (trigger bash reap via Enter), Resume clears.
        s.type("\r")
        s.pump(0.5)
        open_header_menu()
        check(not s.screen.has("Resume (SIGCONT)"),
              "Resume still offered after resumed group exited:\n" + s.screen.text())
        s.send(b"\x1b")
        s.pump(0.2)

        # 3. Kill a running sleep 30: sleep dies, shell survives.
        s.type("sleep 30\r")
        check(s.until(lambda: header_row(s) is not None and "\u25cf" in lines(s)[header_row(s)], 4),
              "header does not show running sleep 30:\n" + s.screen.text())
        open_header_menu()
        r, l = next((i, l) for i, l in enumerate(lines(s)) if "Kill (SIGKILL)" in l)
        click(s, r, l.find("Kill"))
        check(s.until(lambda: header_row(s) is not None and "\u25cf" not in lines(s)[header_row(s)], 5),
              "Kill did not end sleep 30:\n" + s.screen.text())
        s.type("echo STILL_ALIVE\r")
        check(s.until(lambda: any("STILL_ALIVE" in l and "echo" not in l for l in lines(s)), 5),
              "shell did not survive Kill:\n" + s.screen.text())

        # 4. Hidden panel + shell marks: long command finishing repaints status note.
        s.type("sleep 2\r")
        check(s.until(lambda: header_row(s) is not None and "\u25cf" in lines(s)[header_row(s)], 4),
              "header does not show running sleep 2:\n" + s.screen.text())
        h = header_row(s)
        hide_col = lines(s)[h].find("\u2013")
        check(hide_col >= 0, "hide button missing from header:\n" + lines(s)[h])
        click(s, h, hide_col)
        check(s.until(lambda: header_row(s) is None, 3), "panel did not hide:\n" + s.screen.text())
        # No further keys sent: the status bar must repaint when the mark arrives.
        check(s.until(lambda: any("sleep 2" in l and "finished" in l for l in lines(s)[-2:]), 6),
              "hidden panel long-command note did not repaint:\n" + s.screen.text())
        show("signals: hidden panel note", s)

        s.send(CTRL_Q)
        check(s.wait_exit(5), "editor did not quit:\n" + s.screen.text())
    finally:
        s.close()


MOUSE_ECHO = r"""
import os, sys, termios, tty
old = termios.tcgetattr(0)
tty.setraw(0)
sys.stdout.write("\x1b[?1002h\x1b[?1006hREADY\r\n"); sys.stdout.flush()
try:
    while True:
        b = os.read(0, 64)
        if not b or b"q" in b:
            break
        sys.stdout.write("EV:" + b.decode("latin1").replace("\x1b", "E") + "\r\n"); sys.stdout.flush()
finally:
    sys.stdout.write("\x1b[?1002l\x1b[?1006l"); sys.stdout.flush()
    termios.tcsetattr(0, termios.TCSADRAIN, old)
"""


def scenario_uifix():
    """Selection on the alternate screen is of what shows; a press sent to
    the child gets its release when the drag ends over the document."""
    import re
    home = new_home()
    with open(os.path.join(home, "alt.txt"), "w") as f:
        f.write("".join("ALT-SCREEN-ROW-%d\n" % i for i in range(1, 60)))
    with open(os.path.join(home, "mouse_echo.py"), "w") as f:
        f.write(MOUSE_ECHO)
    s = session(home)
    try:
        s.pump(0.5)
        s.send(TOGGLE)
        check(s.wait_screen(PROMPT.strip(), 10), "no shell prompt in the panel:\n" + s.screen.text())
        # 1. the shell's own lines, then less over them on the alternate screen
        s.type("clear; printf 'PRIMARY-LINE-%s\\n' 1 2 3 4 5 6 7 8\r")
        check(s.wait_screen("PRIMARY-LINE-8", 5), "the shell's lines did not show:\n" + s.screen.text())
        s.type("LESS= less %s\r" % os.path.join(home, "alt.txt"))
        check(s.wait_screen("ALT-SCREEN-ROW-2", 5), "less did not show:\n" + s.screen.text())
        h = header_row(s)
        check(h is not None, "no panel header:\n" + s.screen.text())
        row = h + 2                                   # the grid's second row
        check(lines(s)[row].startswith("ALT-SCREEN-ROW-2"), "unexpected grid row %r" % lines(s)[row])
        s.send(b"\x1b[<0;1;%dM" % (row + 1))
        for c in range(2, 11):
            s.send(b"\x1b[<32;%d;%dM" % (c, row + 1))
        s.send(b"\x1b[<0;10;%dm" % (row + 1))
        s.pump(0.3)
        s.send(TOGGLE)                                # the keys to the document; the selection stays
        s.pump(0.2)
        s.send(b"\x1br")                              # Alt+R: the Terminal menu
        check(s.wait_screen("Open Selection as Document", 5),
              "the Terminal menu does not offer the selection:\n" + s.screen.text())
        s.send(b"o")
        check(s.until(lambda: any(l.strip() == "ALT-SCREEN" for l in lines(s)[:header_row(s) or 0]), 5),
              "the selection's document does not hold what less showed:\n" + s.screen.text())
        check(not any("PRIMARY-LI" in l for l in lines(s)[:header_row(s) or 0]),
              "the selection copied the shell's hidden line:\n" + s.screen.text())
        show("alternate-screen selection as a document", s)
        s.send(TOGGLE)
        s.type("q")
        check(s.until(lambda: lines(s)[(header_row(s) or 0) + 1].startswith(PROMPT.strip()) or
                      any(l.startswith(PROMPT.strip()) for l in lines(s)[(header_row(s) or 0) + 1:]), 5),
              "less did not quit:\n" + s.screen.text())
        # 2. a child with mouse reporting: press in the grid, release over the document
        s.type("clear; python3 %s\r" % os.path.join(home, "mouse_echo.py"))
        check(s.wait_screen("READY", 10), "the mouse echo did not start:\n" + s.screen.text())
        h = header_row(s)
        prow = h + 4
        s.send(b"\x1b[<0;6;%dM" % (prow + 1))
        check(s.wait_screen("EV:E[<0;6;4M", 5), "the child did not get the press:\n" + s.screen.text())
        for r in range(prow - 1, 1, -1):
            s.send(b"\x1b[<32;6;%dM" % (r + 1))
            s.pump(0.02)
        s.send(b"\x1b[<0;6;3m")                       # released over the document
        check(s.until(lambda: any(re.search(r"EV:.*E\[<0;6;1m", l) for l in lines(s)), 5),
              "the child never got the release of its press:\n" + s.screen.text())
        check(any(re.search(r"E\[<32;6;1M", l) for l in lines(s)),
              "the drag outside the grid was not clamped to it:\n" + s.screen.text())
        show("release forwarded to the child", s)
        # the mouse over the document is the document's again
        s.send(b"\x1b[<0;6;3M")
        s.send(b"\x1b[<0;6;3m")
        s.pump(0.3)
        check(not any(re.search(r"E\[<0;6;1M", l) for l in lines(s)),
              "a click in the document after the release went to the child:\n" + s.screen.text())
        s.send(TOGGLE)                                # (the click took the keys; back to the panel)
        s.type("q")
        check(s.until(lambda: any(l.startswith(PROMPT.strip()) for l in lines(s)[(header_row(s) or 0) + 1:]), 5),
              "the mouse echo did not quit:\n" + s.screen.text())
        s.send(TOGGLE)
        s.pump(0.2)
        s.send(CTRL_Q)
        check(s.wait_exit(5), "editor did not quit:\n" + s.screen.text())
    finally:
        s.close()


def send_big(s, data, chunk=4096):
    """Write a large input to the editor, draining its output meanwhile
    (a harness that only writes would stall a repainting editor)."""
    off = 0
    while off < len(data):
        _, w, _ = select.select([], [s.fd], [], 0.02)
        if w:
            off += os.write(s.fd, data[off:off + chunk])
        s.pump(0)


def scenario_paste():
    home = new_home()
    s = session(home)
    payload = "".join("%04d " % i + "p" * 94 + "\n" for i in range(2048)).encode()   # 200 KiB, lines of 100
    try:
        s.pump(0.5)
        s.send(TOGGLE)
        check(s.wait_screen(PROMPT.strip(), 10), "no shell prompt")

        def responsive(what):
            # the keys move to the document and back, each repainted at once
            s.send(TOGGLE)
            check(s.until(lambda: header_row(s) is not None and "Terminal" in lines(s)[header_row(s)], 1.0),
                  "%s: the editor did not respond within 1 s:\n%s" % (what, s.screen.text()))
            s.send(TOGGLE)
            check(s.until(lambda: header_row(s) is not None and "Editor" in lines(s)[header_row(s)], 1.0),
                  "%s: the keys did not come back within 1 s" % what)

        def got(name, timeout):
            path = os.path.join(home, name)
            end = time.monotonic() + timeout
            while time.monotonic() < end:
                if os.path.exists(path) and os.path.getsize(path) >= len(payload):
                    break
                s.pump(0.2)
            s.pump(0.5)
            return open(path, "rb").read() if os.path.exists(path) else b""

        for name, cmd, wait in (("got1.txt", "cat > got1.txt", 0.3), ("got2.txt", "sleep 3; cat > got2.txt", 0.3)):
            s.type("clear; %s\r" % cmd)
            s.pump(wait)
            t0 = time.monotonic()
            send_big(s, b"\x1b[200~" + payload + b"\x1b[201~")
            responsive(name)
            dt = time.monotonic() - t0
            # Ctrl+D ends cat: queued behind the paste, so after all of it
            s.send(b"\x04")
            body = got(name, 20)
            check(len(body) == len(payload), "%s: %d bytes arrived, wanted %d" % (name, len(body), len(payload)))
            check(body == payload, "%s: the bytes arrived out of order or changed" % name)
            check(s.until(lambda: lines(s)[header_row(s) - 0].find("Editor") >= 0 and
                          any(l.startswith(PROMPT.strip()) for l in lines(s)[header_row(s):]), 10),
                  "%s: no prompt after cat ended:\n%s" % (name, s.screen.text()))
            if os.environ.get("PTY_TERM_SHOW"):
                print("paste %s: sent and answered in %.2f s" % (name, dt))
        s.send(TOGGLE)
        s.pump(0.2)
        s.send(CTRL_Q)
        check(s.wait_exit(5), "editor did not quit:\n" + s.screen.text())
    finally:
        s.close()


def ptmx_fds(pid):
    n = 0
    for fd in os.listdir("/proc/%d/fd" % pid):
        try:
            if os.readlink("/proc/%d/fd/%s" % (pid, fd)) in ("/dev/ptmx", "/dev/pts/ptmx"):
                n += 1
        except OSError:
            pass
    return n


def scenario_restart():
    home = new_home()
    cache = os.path.join(home, ".cache", "cmedit")
    os.makedirs(cache)
    os.chmod(cache, 0o775)
    old = os.umask(0o002)
    try:
        s = session(home)
    finally:
        os.umask(old)
    try:
        s.pump(0.5)
        s.send(TOGGLE)
        check(s.wait_screen(PROMPT.strip(), 10), "no shell prompt")
        check(not s.screen.has("control socket"), "the private directory was refused:\n" + s.screen.text())
        s.type("clear; echo sock=${CMEDIT_SOCKET:+yes}\r")
        check(s.wait_screen("sock=yes", 5), "no control socket under umask 002:\n" + s.screen.text())
        check(os.stat(cache).st_mode & 0o777 == 0o700, "the cache directory is %o" % (os.stat(cache).st_mode & 0o777))
        base = ptmx_fds(s.pid)
        for i in range(5):
            s.type("exit\r")
            check(s.wait_screen("[exited 0]", 5), "no exit badge (%d)" % i)
            s.send(b"\r")
            check(s.until(lambda: not s.screen.has("[exited 0]") and s.screen.has(PROMPT.strip()), 5),
                  "no restart (%d):\n%s" % (i, s.screen.text()))
        s.pump(0.3)
        n = ptmx_fds(s.pid)
        check(base == 1 and n == 1, "ptmx descriptors: %d at the start, %d after five restarts" % (base, n))
        s.send(TOGGLE)
        s.pump(0.2)
        s.send(CTRL_Q)
        check(s.wait_exit(5), "editor did not quit:\n" + s.screen.text())
    finally:
        s.close()


SCENARIOS = [("panel", scenario_panel), ("teardown", scenario_teardown), ("idlequit", scenario_idlequit),
             ("activity", scenario_activity), ("headermenu", scenario_headermenu), ("vtwire", scenario_vtwire),
             ("signals", scenario_signals), ("uifix", scenario_uifix), ("paste", scenario_paste),
             ("restart", scenario_restart)]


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
