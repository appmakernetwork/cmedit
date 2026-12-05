#!/usr/bin/env python3
"""PTY verification of the terminal panel's coupling (plan 0046, phase H2).

Drives the real ./cmedit over a pseudo-terminal (pty_journal.Session and
its small VT emulator) with bash as the panel's shell, so the shell
integration is loaded, and checks:

  marks:   `true` then `false` put a tick and a cross in the panel's mark
           gutter, left of their prompts; Ctrl+Shift+Up from the live
           screen scrolls back to the previous command and names it.
  editor:  `$EDITOR note.txt; echo done-$?` opens note.txt in the editor
           around the shell (the keys go to it, the status says who
           waits); typing, Ctrl+S and Ctrl+W hand it back: the shell
           prints done-0 and the file holds what was typed.
  pipe:    `echo hello | cmedit -` opens a read-only document named after
           the command ("echo hello.txt") holding hello; tabular text
           (`printf 'a,b\\n1,2\\n' | cmedit -`) opens in the table view.
  errors:  a gcc-style `x.c:3:3: error: boom` from a failing command
           becomes a problem: the status counts it, F8 opens x.c at line 3
           column 3 and the status bar has the terminal's problem count.
  links:   the pointer over `x.c:3:3` in output says Ctrl+Click opens it;
           Ctrl+Click does.
  rerun:   Terminal ▸ Rerun on Save (through the command palette) after
           `grep -c x l.txt` types it again when l.txt is saved, and the
           status bar says how it went; Edit ▸ Filter Selection Through
           Command with `sort` replaces the document with its output.
  socket:  the control socket is mode 0600 in a 0700 directory, and is
           gone after the editor quits.

The panel's cmedit is this checkout's (its directory goes first on PATH;
EDITOR is set to the running binary by the editor itself). Homes are
throwaway directories under ~/.cache/cmedit-work.

    python3 docs/plans/bench/pty_term_couple.py [scenario...]

Exit status is the number of failed scenarios.
"""

import os
import stat
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_journal as pj  # noqa: E402

if os.environ.get("CMEDIT_BIN"):
    pj.BINARY = os.path.abspath(os.environ["CMEDIT_BIN"])

WORK = os.path.expanduser("~/.cache/cmedit-work")
ROWS, COLS = 30, 100
TOGGLE = b"\x1b[96;5u"      # Ctrl+` as the kitty protocol reports it
CTRL_S, CTRL_W, CTRL_Q = b"\x13", b"\x17", b"\x11"
F8 = b"\x1b[19~"
CTRL_SHIFT_UP = b"\x1b[1;6A"
TICK, CROSS = "\u2713", "\u2717"
check = pj.check


def new_home():
    os.makedirs(WORK, exist_ok=True)
    return tempfile.mkdtemp(prefix="cpl-", dir=WORK)


def session(home):
    os.environ["SHELL"] = "/bin/bash"
    os.environ.pop("PS1", None)
    os.environ.pop("ENV", None)
    bindir = os.path.dirname(pj.BINARY)
    path = os.environ.get("PATH", "")
    if not path.startswith(bindir + ":"):
        os.environ["PATH"] = bindir + ":" + path
    # a plain prompt, ending in "$ ", from the user's own bashrc
    with open(os.path.join(home, ".bashrc"), "w") as f:
        f.write("PS1='cpl$ '\n")
    return pj.Session(home, rows=ROWS, cols=COLS)


def lines(s):
    return s.screen.text().split("\n")


def status_line(s):
    return next((l for l in lines(s) if "Ln " in l or "Cell " in l), "")


def open_panel(s):
    s.pump(1.0)
    s.send(TOGGLE)
    check(s.wait_screen("cpl$", 10), "no bash prompt in the panel:\n" + s.screen.text())


def run(s, cmd, settle=1.0):
    s.type(cmd + "\r")
    s.pump(settle)


def prompt_rows(s, cmd):
    return [l for l in lines(s) if ("cpl$ " + cmd) in l]


def quit_editor(s):
    # Ctrl+Q in a focused panel is the shell's: give the document the keys
    hdr = next((l for l in lines(s) if "\u2715" in l), "")
    if "^` Editor" in hdr:
        s.send(TOGGLE)
        s.pump(0.3)
    s.send(CTRL_Q)
    s.pump(0.5)
    for _ in range(3):
        if s.reap():
            break
        s.send(b"\r")      # Quit anyway / Don't Save
        s.pump(0.5)
    check(s.wait_exit(5), "editor did not quit:\n" + s.screen.text())


def scenario_marks():
    s = session(new_home())
    try:
        open_panel(s)
        run(s, "true")
        run(s, "false")
        t, f = prompt_rows(s, "true"), prompt_rows(s, "false")
        check(t and t[0].startswith(TICK), "no tick left of `true`:\n" + s.screen.text())
        check(f and f[0].startswith(CROSS), "no cross left of `false`:\n" + s.screen.text())
        # enough output to push both prompts into the scrollback
        run(s, "seq 80")
        check(not prompt_rows(s, "false"), "the prompts did not scroll away")
        s.send(CTRL_SHIFT_UP)
        s.pump(0.4)
        check(prompt_rows(s, "seq 80") and "seq 80" in status_line(s),
              "Ctrl+Shift+Up did not go back to `seq 80`:\n" + s.screen.text())
        s.send(CTRL_SHIFT_UP)
        s.pump(0.4)
        check(prompt_rows(s, "false"), "a second Ctrl+Shift+Up did not reach `false`:\n" + s.screen.text())
        quit_editor(s)
    finally:
        s.close()


def scenario_editor():
    home = new_home()
    s = session(home)
    try:
        open_panel(s)
        run(s, "$EDITOR note.txt; echo done-$?", 1.5)
        check("note.txt" in status_line(s) and "waiting" in status_line(s),
              "note.txt did not open in the editor:\n" + s.screen.text())
        check(not any(l.strip().startswith("done-") for l in lines(s)), "the client returned before the tab closed")
        s.type("hello from the panel")
        s.send(CTRL_S)
        s.pump(0.5)
        s.send(CTRL_W)
        check(s.until(lambda: any(l.strip() == "done-0" for l in lines(s)), 5),
              "the client did not return 0 after the tab closed:\n" + s.screen.text())
        with open(os.path.join(home, "note.txt")) as f:
            body = f.read()
        check(body.strip() == "hello from the panel", "note.txt holds %r" % body)
        check("Editor" in next(l for l in lines(s) if "\u2715" in l), "the keys did not go back to the terminal")
        quit_editor(s)
    finally:
        s.close()


def scenario_pipe():
    s = session(new_home())
    try:
        open_panel(s)
        run(s, "echo hello | cmedit -", 1.5)
        check("echo hello.txt" in status_line(s) and "[RO]" in status_line(s),
              "no read-only 'echo hello.txt' document:\n" + s.screen.text())
        check(lines(s)[1].strip() == "hello", "the document does not hold hello:\n" + s.screen.text())
        s.send(TOGGLE)
        s.pump(0.3)
        run(s, "printf 'a,b\\n1,2\\n' | cmedit -", 1.5)
        check("TABLE" in status_line(s) and "2 rows x 2 cols" in status_line(s),
              "tabular text did not open in the table view:\n" + s.screen.text())
        quit_editor(s)
    finally:
        s.close()


def scenario_errors():
    home = new_home()
    with open(os.path.join(home, "x.c"), "w") as f:
        f.write("int main() {\n  return 0;\n  oops;\n}\n")
    s = session(home)
    try:
        open_panel(s)
        run(s, "printf 'x.c:3:3: error: boom\\n'; false")
        check("1 error in 1 file" in s.screen.text() or "error" in status_line(s),
              "the error was not taken up:\n" + s.screen.text())
        # links: the pointer over the location, then Ctrl+Click
        out = next(i for i, l in enumerate(lines(s)) if l.strip() == "x.c:3:3: error: boom")
        col = lines(s)[out].index("x.c")
        s.send(b"\x1b[<35;%d;%dM" % (col + 2, out + 1))
        s.pump(0.5)
        check("Ctrl+Click to open x.c:3:3" in status_line(s), "no link hint over x.c:3:3:\n" + status_line(s))
        s.send(TOGGLE)        # the keys to the document
        s.pump(0.3)
        s.send(F8)
        s.pump(0.8)
        st = status_line(s)
        check("x.c" in st and "Ln 3, Col 3" in st and "terminal: 1E" in st,
              "F8 did not open x.c at 3:3 with the problem:\n" + s.screen.text())
        check(lines(s)[3].strip() == "oops;", "x.c is not showing:\n" + s.screen.text())
        # Ctrl+Click on the link from a fresh document opens it too
        s.send(CTRL_W)
        s.pump(0.5)
        s.send(b"\x1b[<16;%d;%dM" % (col + 2, out + 1))
        s.send(b"\x1b[<16;%d;%dm" % (col + 2, out + 1))
        s.pump(0.8)
        check("x.c" in status_line(s) and "Ln 3, Col 3" in status_line(s),
              "Ctrl+Click did not open x.c:\n" + s.screen.text())
        quit_editor(s)
    finally:
        s.close()


def to_document(s):
    """Give the document the keys (a focused panel sends them to the shell)."""
    hdr = next((l for l in lines(s) if "\u2715" in l), "")
    if "^` Editor" in hdr:
        s.send(TOGGLE)
        s.pump(0.3)


def palette(s, query):
    to_document(s)
    s.send(b"\x1b[112;6u")      # Ctrl+Shift+P
    s.pump(0.4)
    s.type(query)
    s.pump(0.4)
    s.send(b"\r")
    s.pump(0.6)


def scenario_rerun():
    home = new_home()
    with open(os.path.join(home, "l.txt"), "w") as f:
        f.write("c\nb\nx\n")
    session(home).close()          # the PATH and the .bashrc
    s = pj.Session(home, args=["l.txt"], rows=ROWS, cols=COLS)
    try:
        open_panel(s)
        run(s, "grep -c x l.txt")
        check(any(l.strip() == "1" for l in lines(s)), "grep did not run:\n" + s.screen.text())
        palette(s, "rerun on save")
        check("Rerun on Save: " in status_line(s), "Rerun on Save is not on:\n" + s.screen.text())
        # the document: a line with an x, saved
        to_document(s)
        s.type("x")
        s.send(CTRL_S)
        check(s.until(lambda: len(prompt_rows(s, "grep -c x l.txt")) >= 2, 5),
              "the save did not run the command again:\n" + s.screen.text())
        check(s.until(lambda: "\u2713 grep -c x l.txt passed" in status_line(s), 5),
              "no pass on the status line:\n" + s.screen.text())
        check(any(l.strip() == "2" for l in lines(s)), "the rerun did not see the saved file:\n" + s.screen.text())
        palette(s, "filter selection")
        check("Filter Through Command" in s.screen.text(), "no filter dialog:\n" + s.screen.text())
        s.type("sort\r")
        check(s.until(lambda: "Replaced with 3 lines" in status_line(s), 5), "filter did not replace:\n" + s.screen.text())
        check([l.strip() for l in lines(s)[1:4]] == ["b", "x", "xc"], "filter output wrong:\n" + s.screen.text())
        quit_editor(s)
    finally:
        s.close()


def scenario_socket():
    home = new_home()
    s = session(home)
    try:
        open_panel(s)
        run(s, "echo SOCK=$CMEDIT_SOCKET")
        line = next((l.strip() for l in lines(s) if l.strip().startswith("SOCK=/")), None)
        check(line is not None, "CMEDIT_SOCKET is not set in the panel:\n" + s.screen.text())
        sock = line[len("SOCK="):]
        st = os.stat(sock)
        check(stat.S_ISSOCK(st.st_mode) and stat.S_IMODE(st.st_mode) == 0o600,
              "socket mode %o" % stat.S_IMODE(st.st_mode))
        check(stat.S_IMODE(os.stat(os.path.dirname(sock)).st_mode) == 0o700, "socket directory is not 0700")
        tag = os.path.basename(os.path.dirname(sock))
        check(len(tag) >= len("cmedit-") + 16, "socket directory name %r is guessable" % tag)
        quit_editor(s)
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline and os.path.exists(os.path.dirname(sock)):
            time.sleep(0.1)
        check(not os.path.exists(os.path.dirname(sock)), "the private directory outlived the editor")
    finally:
        s.close()


SCENARIOS = [("marks", scenario_marks), ("editor", scenario_editor), ("pipe", scenario_pipe),
             ("errors", scenario_errors), ("rerun", scenario_rerun), ("socket", scenario_socket)]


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
