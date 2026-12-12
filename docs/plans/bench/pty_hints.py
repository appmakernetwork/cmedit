#!/usr/bin/env python3
"""PTY verification of the picture views' `a` key (pixels, ASCII, colour)
and of the clickable hint bar (docs/architecture/images.md, "Pixels or
cells"; docs/architecture/ui-chrome.md, "Hint bar").

Drives the real ./cmedit over a pseudo-terminal (pty_svg.RawSession, the
sixel replay of pty_imageedit.py) and checks:

  a. kitty: a PNG is placed in pixels with no cells under it; `a` deletes
     the kitty image and the cells draw the picture in ASCII (the status
     and the hint name it); `a` again is colour half-blocks with nothing
     placed; `a` a third time places the picture again and blanks the
     cells.
  b. sixel: the same; sixel has no delete, so after `a` no cell may still
     hold the picture's pixels (sixel_cells replays the output: every cell
     it covered must have been written since); back to pixels, a new sixel
     image goes out.
  c. stripsix: a PDF's fit-width layout on sixel (one composite over the
     text area, desk grey between the pages): `a` repaints every cell under
     it, the blank gaps between pages included; back to pixels a new
     composite goes out.
  d. stripkitty: the same layout on kitty: `a` takes the bands' placements
     away, the cells draw the pages; back to pixels they are placed again
     without re-sending a band.
  e. click: the hint bar under the mouse. Hovering a hint shows the hand
     (OSC 22 pointer), a gap the arrow; clicking "a ASCII" is `a` (the kitty
     image deleted); clicking "E Edit" shows the edit toolbar and
     "E Done" leaves it; "F10 Menu" opens the menu, and a click on the bar
     while the menu is open only closes the menu; "^W Close" closes the
     picture; in the empty buffer left, "^Q Quit" quits.
  f. dragown: image edit mode; a rectangle drag released over "E Done" on
     the hint bar draws the rectangle and leaves the mode on.

Scratch (throwaway HOMEs, the pictures) goes under ~/.cache/cmedit-work.

    python3 docs/plans/bench/pty_hints.py [scenario...]

Exit status is the number of failed scenarios.
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_journal as pj  # noqa: E402
import pty_svg as ps  # noqa: E402
import pty_imageedit as ie  # noqa: E402
from pty_pdf import make_pdf  # noqa: E402

if os.environ.get("CMEDIT_BIN"):
    pj.BINARY = os.path.abspath(os.environ["CMEDIT_BIN"])

WORK = os.path.expanduser("~/.cache/cmedit-work")
ROWS, COLS = ie.ROWS, ie.COLS
CTRL_Q = b"\x11"

DELETE_ALL = b"\x1b_Ga=d,d=A"
UNPLACE = re.compile(rb"\x1b_Ga=d,d=i,q=2,i=(\d+)")
PLACE_AT = re.compile(rb"\x1b_Ga=p,q=2,C=1,i=(\d+)")
TRANSMIT = re.compile(rb"\x1b_Ga=t,f=32,(?:t=.,)?q=2,i=(\d+)")
PLACE = ie.PLACE
SIXEL = ie.SIXEL
check = ps.check

LAST = ie.LAST


def new_home(cfg=None):
    os.makedirs(WORK, exist_ok=True)
    home = tempfile.mkdtemp(prefix="cmedit-hints-", dir=WORK)
    if cfg is not None:
        os.makedirs(os.path.join(home, ".config", "cmedit"))
        with open(os.path.join(home, ".config", "cmedit", "config"), "w") as f:
            f.write(cfg)
    return home


def hint_row(s):
    return "".join(s.screen.grid[ROWS - 1])


def status_row(s):
    return "".join(s.screen.grid[ROWS - 2])


def hint_cell(s, text):
    """1-based SGR (col, row) of the first cell of @text@ on the hint bar."""
    row = hint_row(s)
    i = row.find(text)
    check(i >= 0, "no %r on the hint bar: %r" % (text, row))
    return (i + 1, ROWS)


def text_cells(s, chars):
    """How many text-area cells (between the menu bar and the status bar)
    hold one of @chars@."""
    return sum(1 for r in range(1, ROWS - 2) for ch in s.screen.grid[r] if ch in chars)


def last_pointer(raw):
    m = re.findall(rb"\x1b\]22;([a-z-]+)", raw)
    return m[-1].decode() if m else None


def mouse(s, code, col, row, release=False):
    s.send(b"\x1b[<%d;%d;%d%s" % (code, col, row, b"m" if release else b"M"))


def report_at(s, at):
    """SGR coordinates for the 1-based cell @at@: in pixels while image edit
    mode's canvas has SGR-Pixels (1016) on (the editor reads every report
    as pixels then, and hit-tests the chrome in the cells they fall in)."""
    if ie.pixel_live(s):
        return ((at[0] - 1) * ie.CELL[0] + 4, (at[1] - 1) * ie.CELL[1] + 8)
    return at


def click(s, at):
    x, y = report_at(s, at)
    mouse(s, 0, x, y)
    s.pump(0.05)
    mouse(s, 0, x, y, release=True)


def sixel_left(raw):
    """Cells still holding sixel pixels that no later write covered."""
    covered, _ = ie.sixel_cells(raw)
    return covered


def cycle_kitty_picture(s):
    """`a` three times on a picture placed on kitty: what goes out each time."""
    check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "the picture was never placed")
    ie.wait_quiet(s)
    check(ps.picture_cells(s.screen) == 0 and text_cells(s, "@") == 0, "cells under the pixels")
    check("a ASCII" in hint_row(s), "the hint does not offer ASCII: %r" % hint_row(s))
    # pixels -> ASCII
    mark = len(s.raw)
    ie.key(s, b"a")
    check(s.until(lambda: "Image view: ASCII" in status_row(s), 5), "a said %r" % status_row(s))
    check(s.until(lambda: DELETE_ALL in bytes(s.raw[mark:]), 5), "the kitty image was not deleted")
    check(s.until(lambda: text_cells(s, "@") > 50, 5), "the cells do not draw the picture in ASCII")
    check("a Colour" in hint_row(s) and "IMAGE/ASCII" in status_row(s), "hint %r / status %r" % (hint_row(s), status_row(s)))
    ie.wait_quiet(s)
    check(not PLACE.search(bytes(s.raw[mark:])), "a placement went out in ASCII")
    print("  a: kitty image deleted, %d ASCII cells" % text_cells(s, "@"))
    # ASCII -> colour
    mark = len(s.raw)
    ie.key(s, b"a")
    check(s.until(lambda: "Image view: colour (half-block)" in status_row(s), 5), "a said %r" % status_row(s))
    check(s.until(lambda: ps.picture_cells(s.screen) > 50, 5), "no half-block cells in colour")
    check("a Pixels" in hint_row(s), "the hint does not offer pixels: %r" % hint_row(s))
    ie.wait_quiet(s)
    check(not PLACE.search(bytes(s.raw[mark:])), "a placement went out in colour")
    print("  a a: %d half-block cells, nothing placed" % ps.picture_cells(s.screen))
    # colour -> pixels
    mark = len(s.raw)
    ie.key(s, b"a")
    check(s.until(lambda: "Image view: pixels" in status_row(s), 5), "a said %r" % status_row(s))
    check(s.until(lambda: PLACE.search(bytes(s.raw[mark:])) is not None, 10), "the picture was not placed again")
    check(s.until(lambda: ps.picture_cells(s.screen) == 0, 5), "half-block cells left under the pixels")
    print("  a a a: placed again, cells blank")


def scenario_kitty():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        ie.make_picture(pic)
        s = ie.session(home, [pic], ie.KITTY_REPLY, decrqm=None)
        try:
            cycle_kitty_picture(s)
            s.send(CTRL_Q)
            check(s.wait_exit(5), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_sixel():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        ie.make_picture(pic)
        s = ie.session(home, [pic], ie.SIXEL_REPLY, decrqm=None)
        try:
            check(s.until(lambda: SIXEL.search(bytes(s.raw)) is not None, 15), "no sixel image")
            ie.wait_quiet(s)
            check(sixel_left(bytes(s.raw)), "the replay finds no sixel pixels on screen")
            mark = len(s.raw)
            ie.key(s, b"a")
            check(s.until(lambda: "Image view: ASCII" in status_row(s), 5), "a said %r" % status_row(s))
            ie.wait_quiet(s)
            left = sixel_left(bytes(s.raw))
            check(not left, "%d cells still hold the picture's pixels, e.g. %r" % (len(left), sorted(left)[:4]))
            check(text_cells(s, "@") > 50, "the cells do not draw the picture in ASCII")
            check(not SIXEL.search(bytes(s.raw[mark:])), "a sixel image went out in ASCII")
            print("  a: every cell under the sixel picture repainted, ASCII drawn")
            ie.key(s, b"a")
            check(s.until(lambda: ps.picture_cells(s.screen) > 50, 5), "no half-block cells in colour")
            mark = len(s.raw)
            ie.key(s, b"a")
            check(s.until(lambda: SIXEL.search(bytes(s.raw[mark:])) is not None, 10), "the picture was not sent again")
            check(s.until(lambda: ps.picture_cells(s.screen) == 0, 5), "half-block cells left under the pixels")
            print("  a a a: a new sixel image, cells blank")
            s.send(CTRL_Q)
            check(s.wait_exit(5), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def pdf_home():
    home = new_home("pdf-fit = width\npdf-view = page\n")
    p = os.path.join(home, "doc.pdf")
    with open(p, "wb") as f:
        f.write(make_pdf(5))
    return home, p


def scenario_stripsix():
    home, p = pdf_home()
    try:
        s = ps.RawSession(home, [p], rows=ROWS, cols=COLS)
        LAST[0] = s
        try:
            s.pump(0.3)
            s.send(ie.SIXEL_REPLY)
            check(s.until(lambda: SIXEL.search(bytes(s.raw)) is not None, 15), "no sixel composite")
            s.until(lambda: "rendering" not in s.screen.text(), 10)
            ie.wait_quiet(s)
            before = sixel_left(bytes(s.raw))
            check(len(before) > (ROWS - 4) * (COLS - 2) // 2, "the composite covers only %d cells" % len(before))
            mark = len(s.raw)
            ie.key(s, b"a")
            check(s.until(lambda: "Page view: ASCII" in status_row(s), 5), "a said %r" % status_row(s))
            ie.wait_quiet(s)
            left = sixel_left(bytes(s.raw))
            check(not left, "%d cells still hold the composite's pixels, e.g. %r" % (len(left), sorted(left)[:4]))
            check(text_cells(s, "@") > 100, "the cells do not draw the pages in ASCII")
            check(not SIXEL.search(bytes(s.raw[mark:])), "a composite went out in ASCII")
            print("  a: all %d cells under the composite repainted (gaps too), pages in ASCII" % len(before))
            ie.key(s, b"a")
            mark = len(s.raw)
            ie.key(s, b"a")
            check(s.until(lambda: SIXEL.search(bytes(s.raw[mark:])) is not None, 10), "no composite back in pixels")
            print("  a a a: the composite again")
            s.send(CTRL_Q)
            check(s.wait_exit(5), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_stripkitty():
    home, p = pdf_home()
    try:
        s = ps.RawSession(home, [p], rows=ROWS, cols=COLS)
        LAST[0] = s
        try:
            ps.kitty_replies(s)
            check(s.until(lambda: len(PLACE_AT.findall(bytes(s.raw))) >= 3, 15), "no band placements")
            s.until(lambda: "rendering" not in s.screen.text(), 10)
            ie.wait_quiet(s, 1.0)
            ids = {int(m.group(1)) for m in TRANSMIT.finditer(bytes(s.raw)) if int(m.group(1)) >= 100000}
            mark = len(s.raw)
            ie.key(s, b"a")
            check(s.until(lambda: "Page view: ASCII" in status_row(s), 5), "a said %r" % status_row(s))
            ie.wait_quiet(s)
            gone = {int(i) for i in UNPLACE.findall(bytes(s.raw[mark:]))}
            check(gone and gone <= ids, "the bands' placements were not taken away (%r)" % sorted(gone)[:5])
            check(text_cells(s, "@") > 100, "the cells do not draw the pages in ASCII")
            print("  a: %d band placements taken away, pages in ASCII" % len(gone))
            ie.key(s, b"a")
            mark = len(s.raw)
            ie.key(s, b"a")
            check(s.until(lambda: PLACE_AT.search(bytes(s.raw[mark:])) is not None, 10), "the bands were not placed again")
            ie.wait_quiet(s)
            resent = {int(m.group(1)) for m in TRANSMIT.finditer(bytes(s.raw[mark:]))} & ids
            check(not resent, "%d bands were sent again" % len(resent))
            check(ps.picture_cells(s.screen) == 0 and text_cells(s, "@") == 0, "cells left under the pixels")
            print("  a a a: placed again, no band re-sent")
            s.send(CTRL_Q)
            check(s.wait_exit(5), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_click():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        ie.make_picture(pic)
        s = ie.session(home, [pic], ie.KITTY_REPLY, decrqm="track")
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "the picture was never placed")
            ie.wait_quiet(s)
            # the pointer: a hand over a hint, the arrow between two
            at = hint_cell(s, "a ASCII")
            mouse(s, 35, at[0] + 3, at[1])
            check(s.until(lambda: last_pointer(bytes(s.raw)) == "pointer", 3), "no hand over a hint")
            mouse(s, 35, at[0] - 1, at[1])
            check(s.until(lambda: last_pointer(bytes(s.raw)) == "default", 3), "no arrow between hints")
            # a ASCII
            mark = len(s.raw)
            click(s, (at[0] + 4, at[1]))
            check(s.until(lambda: "Image view: ASCII" in status_row(s), 5), "the click said %r" % status_row(s))
            check(s.until(lambda: DELETE_ALL in bytes(s.raw[mark:]), 5), "the kitty image was not deleted")
            print("  hover: pointer/default; click \"a ASCII\": ASCII, image deleted")
            # E Edit (back to pixels), E Done
            click(s, hint_cell(s, "E Edit"))
            check(s.until(lambda: "E Done" in hint_row(s), 5), "clicking E Edit did not enter edit mode")
            check(s.until(lambda: PLACE.search(bytes(s.raw[mark:])) is not None, 10), "the mode did not bring the pixels back")
            ie.wait_quiet(s)
            done = hint_cell(s, "E Done")
            click(s, done)
            check(s.until(lambda: "E Edit" in hint_row(s), 5), "clicking E Done did not leave the mode")
            print("  click \"E Edit\": the mode, in pixels; \"E Done\" leaves it")
            # F10 Menu (the menu bar takes the focus: the pixels give way to
            # the colour cells, as under any menu); then a click on the bar
            # with the menu up only leaves the menu (the pixels come back)
            ie.wait_quiet(s)
            mark = len(s.raw)
            click(s, hint_cell(s, "F10 Menu"))
            check(s.until(lambda: DELETE_ALL in bytes(s.raw[mark:]), 5), "clicking F10 Menu did not take the menu bar")
            check(s.until(lambda: ps.picture_cells(s.screen) > 50, 5), "no colour cells under the menu")
            mark = len(s.raw)
            click(s, hint_cell(s, "^W Close"))
            check(s.until(lambda: PLACE.search(bytes(s.raw[mark:])) is not None, 5), "the menu did not give the pixels back")
            check("IMAGE/" in status_row(s), "a click on the bar under the menu closed the picture")
            print("  click \"F10 Menu\": the menu bar; a click on the bar then only leaves it")
            # ^W Close
            click(s, hint_cell(s, "^W Close"))
            check(s.until(lambda: "IMAGE/" not in status_row(s) and "Ln 1" in status_row(s), 5),
                  "clicking ^W Close did not close the picture: %r" % status_row(s))
            # ^Q Quit, from the text view's bar
            click(s, hint_cell(s, "^Q Quit"))
            check(s.wait_exit(5), "clicking ^Q Quit did not quit")
            print("  click \"^W Close\" closed it; \"^Q Quit\" quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_dragown():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        ie.make_picture(pic)
        s = ie.session(home, [pic], ie.KITTY_REPLY, decrqm="track")
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "the picture was never placed")
            ie.wait_quiet(s)
            ie.key(s, b"e")
            check(s.until(lambda: "E Done" in hint_row(s), 5), "E did not enter edit mode")
            ie.wait_quiet(s)
            ie.key(s, b"r")
            box = ie.kitty_box(bytes(s.raw))
            done = hint_cell(s, "E Done")
            a = box.at(0.2, 0.2) if ie.pixel_live(s) else box.cell(0.2, 0.2)
            b = box.at(0.7, 0.7) if ie.pixel_live(s) else box.cell(0.7, 0.7)
            ie.drag(s, a, b)
            over = report_at(s, done)
            mark = len(s.raw)
            mouse(s, 32, over[0], over[1])
            s.pump(0.05)
            mouse(s, 0, over[0], over[1], release=True)
            # the rectangle lands in the picture: it is placed again with it
            check(s.until(lambda: PLACE.search(bytes(s.raw[mark:])) is not None, 10),
                  "the release over the bar drew nothing")
            ie.wait_quiet(s)
            check("E Done" in hint_row(s), "a drag released over E Done left the mode")
            check("Undo" in hint_row(s), "the bar changed: %r" % hint_row(s))
            # one annotation to take back, and only one
            ie.key(s, b"\x1a")
            s.pump(0.3)
            check("Nothing to undo" not in status_row(s), "no rectangle was drawn")
            ie.key(s, b"\x1a")
            check(s.until(lambda: "Nothing to undo" in status_row(s), 5), "more than one edit: %r" % status_row(s))
            print("  a drag released over \"E Done\" drew one rectangle and stayed in the mode")
            ie.quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


SCENARIOS = [("kitty", "kitty: a cycles pixels, ASCII, colour (image deleted, placed again)", scenario_kitty),
             ("sixel", "sixel: a repaints every cell under the picture", scenario_sixel),
             ("stripsix", "sixel fit-width PDF: a repaints the composite's cells, gaps too", scenario_stripsix),
             ("stripkitty", "kitty fit-width PDF: a unplaces the bands, re-places without re-sending", scenario_stripkitty),
             ("click", "hint bar: hover hand, a / E / F10 / ^W / ^Q clicks", scenario_click),
             ("dragown", "an edit drag released over the hint bar presses nothing", scenario_dragown)]


def main():
    if not os.path.exists(pj.BINARY):
        print("build ./cmedit first (make)")
        return 1
    want = sys.argv[1:] or [k for k, _, _ in SCENARIOS]
    print("binary: %s" % pj.BINARY)
    failed = 0
    for key, name, fn in SCENARIOS:
        if key not in want:
            continue
        print(name)
        try:
            fn()
            print("  PASS")
        except (pj.Failure, ValueError, IndexError, subprocess.CalledProcessError) as e:
            failed += 1
            print("  FAIL: %s" % e)
            if LAST[0] is not None:
                for line in LAST[0].screen.text().split("\n"):
                    if line.strip() and not any(ch in line for ch in ps.HALF_BLOCKS):
                        print("  | " + line.rstrip())
        LAST[0] = None
    print("%d failed" % failed)
    return failed


if __name__ == "__main__":
    sys.exit(main())
