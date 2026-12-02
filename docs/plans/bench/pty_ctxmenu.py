#!/usr/bin/env python3
"""Integration check for the right-click context menus (explorer and text).

Drives the real ./cmedit over a PTY (pty_journal's Session and VT emulator)
with a small workspace folder and asserts, on the rebuilt screen and on disk:

  1. a right-click on a file row opens the menu, with no Reload for a file
     that is not open;
  2. Duplicate copies the file beside itself as name-copy.ext and the tree
     shows it;
  3. a file that is open and then rewritten on disk offers Reload from Disk,
     and choosing it brings the new bytes into the buffer;
  4. Delete from the menu raises the confirmation, and confirming removes the
     file;
  5. Esc dismisses the menu and leaves everything alone;
  6. in the text area, a right-click on a drag-selected word offers Cut and
     Copy (and nothing off the selection), and Cut removes the word;
  7. with no selection, a right-click places the caret and a second one on
     the caret offers Paste, which puts the cut word back.

    python3 docs/plans/bench/pty_ctxmenu.py

Exit status is 1 if any step failed.
"""

import os
import shutil
import sys
import tempfile

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from pty_journal import ENTER, Failure, Session, check   # noqa: E402

ESC = b"\x1b"
DOWN = b"\x1b[B"
CTRL_Q = b"\x11"


def mouse(button, row, col, press=True):
    """SGR mouse report; row/col are 0-based screen cells."""
    return b"\x1b[<%d;%d;%d%s" % (button, col + 1, row + 1, b"M" if press else b"m")


def row_of(s, needle):
    for i, line in enumerate(s.screen.text().split("\n")):
        if needle in line:
            return i
    return None


def right_click(s, name):
    r = row_of(s, name)
    check(r is not None, "row for %s not on screen" % name)
    s.send(mouse(2, r, 4))
    s.send(mouse(2, r, 4, press=False))
    check(s.wait_screen("Copy Relative Path", 5), "menu did not open on " + name)


def pick(s, label):
    """Left-click a menu row by its label."""
    r = row_of(s, label)
    check(r is not None, "menu row %s not on screen" % label)
    line = s.screen.text().split("\n")[r]
    s.send(mouse(0, r, line.index(label)))
    s.send(mouse(0, r, line.index(label), press=False))
    s.pump(0.3)


def main():
    home = tempfile.mkdtemp(prefix="cmedit-ctx-")
    ws = os.path.join(home, "ws")
    os.makedirs(ws)
    for name, body in (("alpha.txt", "alpha-old\n"), ("beta.txt", "beta\n")):
        with open(os.path.join(ws, name), "w") as f:
            f.write(body)
    s = Session(home, [ws])
    try:
        check(s.wait_screen("alpha.txt", 10), "explorer did not list the folder")

        # 1 + 5: menu on an unopened file, Esc dismisses.
        right_click(s, "alpha.txt")
        check(not s.screen.has("Reload from Disk"), "Reload offered for an unopened file")
        check(s.screen.has("Duplicate"), "no Duplicate row")
        s.send(ESC)
        s.pump(0.5)
        check(not s.screen.has("Copy Relative Path"), "Esc did not close the menu")

        # 2: Duplicate.
        right_click(s, "beta.txt")
        pick(s, "Duplicate")
        check(s.wait_screen("beta-copy.txt", 5), "duplicate not shown in the tree")
        with open(os.path.join(ws, "beta-copy.txt")) as f:
            check(f.read() == "beta\n", "duplicate has the wrong bytes")

        # 3: open alpha, change it on disk, Reload from Disk.
        right_click(s, "alpha.txt")
        pick(s, "Open")
        check(s.wait_screen("alpha-old", 5), "alpha.txt did not open")
        with open(os.path.join(ws, "alpha.txt"), "w") as f:
            f.write("alpha-new\n")
        right_click(s, "alpha.txt")
        check(s.screen.has("Reload from Disk"), "no Reload for an open file")
        pick(s, "Reload from Disk")
        check(s.wait_screen("alpha-new", 5), "Reload did not bring in the new bytes")
        check(not s.screen.has("alpha-old"), "old contents still showing")

        # 4: Delete (Cancel is preselected; click the Delete button's row via keys).
        right_click(s, "beta-copy.txt")
        pick(s, "Delete")
        check(s.wait_screen("cannot be undone", 5), "no delete confirmation")
        s.send(b"\x1b[D")            # Left: onto the Delete button
        s.pump(0.2)
        s.send(ENTER)
        check(s.until(lambda: not os.path.exists(os.path.join(ws, "beta-copy.txt")), 5),
              "confirmed delete left the file on disk")

        # 6: text area. alpha.txt is open showing "alpha-new"; drag over
        # "alpha" (screen cols c .. c+4), right-click inside it.
        r = None
        for i, line in enumerate(s.screen.text().split("\n")):
            if "alpha-new" in line:
                r, c = i, line.index("alpha-new")
        check(r is not None, "alpha-new not in the text area")
        s.send(mouse(0, r, c))
        s.send(mouse(32, r, c + 5))
        s.send(mouse(0, r, c + 5, press=False))
        s.pump(0.3)
        s.send(mouse(2, r, c + 2))
        s.send(mouse(2, r, c + 2, press=False))
        check(s.wait_screen("Ctrl+X", 5), "no text menu on the selection")
        check(s.screen.has("Ctrl+C"), "text menu has no Copy")
        s.send(ESC)
        s.pump(0.3)
        check(not s.screen.has("Ctrl+X"), "Esc did not close the text menu")
        s.send(mouse(2, r, c + 7))      # off the selection: no menu
        s.send(mouse(2, r, c + 7, press=False))
        s.pump(0.5)
        check(not s.screen.has("Ctrl+X"), "text menu opened off the selection")
        # the right-click off the selection moved the caret; select again
        s.send(mouse(0, r, c))
        s.send(mouse(32, r, c + 5))
        s.send(mouse(0, r, c + 5, press=False))
        s.pump(0.3)
        s.send(mouse(2, r, c + 2))
        s.send(mouse(2, r, c + 2, press=False))
        check(s.wait_screen("Ctrl+X", 5), "no text menu the second time")
        pick(s, "Cut")
        check(s.wait_screen("-new", 5) and not s.screen.has("alpha-new"),
              "Cut did not remove the selection")

        # 7: the line is now "-new" at col c; caret to its start, right-click
        # it again for Paste.
        s.send(mouse(2, r, c + 2))       # first right-click: moves the caret
        s.send(mouse(2, r, c + 2, press=False))
        s.pump(0.5)
        check(not s.screen.has("Ctrl+V"), "first right-click opened a menu")
        s.send(mouse(0, r, c))           # caret before "-new"
        s.send(mouse(0, r, c, press=False))
        s.pump(0.3)
        s.send(mouse(2, r, c))
        s.send(mouse(2, r, c, press=False))
        check(s.wait_screen("Ctrl+V", 5), "no Paste menu on the caret")
        check(not s.screen.has("Ctrl+X"), "caret menu offers Cut")
        pick(s, "Paste")
        check(s.wait_screen("alpha-new", 5), "Paste did not put the word back")

        print(s.screen.text())
        print("OK: explorer and text context menus")
        return 0
    except Failure as e:
        print(s.screen.text())
        print("FAIL:", e)
        return 1
    finally:
        try:
            s.send(CTRL_Q)
            s.pump(0.5)
        except OSError:
            pass
        shutil.rmtree(home, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
