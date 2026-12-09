"""PTY verification of the graphical folder view (plan 0047,
docs/architecture/folder-view.md).

Drives the real ./cmedit binary over a pseudo-terminal (the VT emulator and
Session of pty_journal.py, the byte-keeping RawSession of pty_svg.py, the
capability replies of pty_imageedit.py) and checks:

  a. kitty: `cmedit DIR` on a kitty terminal opens the folder as the first
     document once the replies are in: breadcrumbs, tile labels; pictures
     are uploaded under ids from 3000000000 and placed per tile; the two
     PNGs get thumbnails (two more uploads than there are icon kinds);
     Right + Enter goes into a folder (the crumb follows), Backspace comes
     back; a menu deletes the placements and Esc places them again without
     uploading anything; `/` searches (the Ctrl+P walk) and Enter on a hit
     opens the file as a document.
  b. sixel: the same folder on a sixel terminal: one sixel per tile, a
     selection move re-sends only the tiles it touched, and no sixel pixels
     are left where no picture should be.
  c. dumb: no replies: the explorer shows the folder, no folder view.
  d. ctxmenu: kitty; a right click on a file tile opens the context menu,
     Duplicate copies the file and the view shows the copy.
  e. reveal: kitty with the explorer open; entering alpha, then alpha/beta,
     in the folder view expands both in the explorer (deep.txt appears in
     the panel) and selects beta there: Ctrl+B moves the keys to the
     explorer and Enter collapses beta (deep.txt goes) and expands it again.

Scratch homes go under ~/.cache/cmedit-work (/tmp is RAM).
"""

import os
import re
import shutil
import sys
import tempfile
import time

from PIL import Image as PILImage

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_journal as pj  # noqa: E402
import pty_svg as ps  # noqa: E402
import pty_imageedit as ie  # noqa: E402

WORK = os.path.expanduser("~/.cache/cmedit-work")
ROWS, COLS = ie.ROWS, ie.COLS
FIRST_ID = 3000000000

UPLOAD = re.compile(rb"\x1b_Ga=t,f=32,(?:t=.,)?q=2,i=(\d+)")
PLACE = re.compile(rb"\x1b_Ga=p,q=2,C=1,i=(\d+),p=(\d+),c=(\d+),r=(\d+)")
UNPLACE = re.compile(rb"\x1b_Ga=d,d=i,q=2,i=(\d+),p=(\d+)")
SIXEL = re.compile(rb"\x1bP[0-9;]*q")

check = ps.check
key = ie.key
ESC = b"\x1b"
ENTER = b"\r"
RIGHT = b"\x1b[C"
BS = b"\x7f"
F10 = b"\x1b[21~"


def new_home():
    os.makedirs(WORK, exist_ok=True)
    return tempfile.mkdtemp(prefix="cmedit-folderview-", dir=WORK)


def make_folder(home):
    d = os.path.join(home, "proj")
    os.makedirs(os.path.join(d, "alpha"))
    with open(os.path.join(d, "alpha", "inner.txt"), "w") as f:
        f.write("inside\n")
    with open(os.path.join(d, "notes.md"), "w") as f:
        f.write("# Notes\n\nfolder view harness\n")
    for name, size, col in (("big.png", (2400, 1600), (200, 40, 40)),
                            ("small.png", (300, 200), (40, 160, 40))):
        im = PILImage.new("RGB", size, col)
        im.save(os.path.join(d, name))
    return d


def screen_text(s):
    return "\n".join("".join(r) for r in s.screen.grid)


def has(s, needle):
    return needle in screen_text(s)


def find_cell(s, needle, first_row=0):
    """1-based (col, row) of the first occurrence of @needle@ on screen."""
    for y, row in enumerate(s.screen.grid):
        if y < first_row:
            continue
        x = "".join(row).find(needle)
        if x >= 0:
            return x + 1, y + 1
    return None


def uploads(s, since=0):
    return [int(m.group(1)) for m in UPLOAD.finditer(s.raw, since)]


def places(s, since=0):
    return list(PLACE.finditer(s.raw, since))


def run_session(home, args, reply):
    s = ie.session(home, args, reply, decrqm=None)
    return s


def dump(s):
    print("----- screen -----")
    print(screen_text(s))
    print("------------------")


# ------------------------------------------------------------ scenarios

def scenario_kitty():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search"), 20),
              "the folder view never showed")
        check(has(s, "proj"), "no breadcrumb for the folder")
        check(s.until(lambda: places(s), 10), "no kitty placements")
        ie.wait_quiet(s, 1.0)
        ups = uploads(s)
        check(ups and all(i >= FIRST_ID for i in ups),
              "uploads outside the folder view's id range: %r" % ups[:8])
        # Kinds on screen: parent, folder, image, markdown = 4 icons; two
        # thumbnails on top. Wait for the thumbnails to land.
        check(s.until(lambda: len(set(uploads(s))) >= 6, 15),
              "thumbnails never replaced the icons (uploads: %d)" % len(set(uploads(s))))
        ie.wait_quiet(s, 0.8)
        nplaced = len({m.group(2) for m in places(s)})
        check(nplaced >= 5, "expected a placement per tile, got %d" % nplaced)

        # A menu covers the grid: placements are deleted; Esc places again
        # without a new upload.
        mark = len(s.raw)
        key(s, F10, 0.4)
        check(s.until(lambda: UNPLACE.search(s.raw, mark), 5), "menu left the pictures up")
        mark2 = len(s.raw)
        key(s, ESC, 0.2)
        check(s.until(lambda: not has(s, "Open Folder") and places(s, mark2), 5), "pictures not placed again after the menu")
        ie.wait_quiet(s, 0.6)
        check(not uploads(s, mark), "uncovering re-uploaded pictures: %r" % uploads(s, mark))

        # Into alpha and back.
        key(s, RIGHT, 0.3)
        key(s, ENTER, 0.3)
        check(s.until(lambda: has(s, "inner.txt"), 10), "Enter on alpha did not go in")
        check(has(s, "alpha"), "crumb does not show alpha")
        key(s, BS, 0.3)
        check(s.until(lambda: has(s, "notes.md") and has(s, "big.png"), 10),
              "Backspace did not come back")

        # Search with the Ctrl+P matcher and open a hit.
        key(s, b"/", 0.3)
        s.type("inner")
        check(s.until(lambda: has(s, "inner.txt"), 10), "search never found inner.txt")
        key(s, b"\x1b[B", 0.3)
        key(s, ENTER, 0.5)
        check(s.until(lambda: has(s, "inside"), 10), "Enter on the hit did not open it")
        print("  uploads %d, tiles placed %d" % (len(set(uploads(s))), nplaced))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_sixel():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        s = run_session(home, [d], ie.SIXEL_REPLY)
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search"), 20),
              "the folder view never showed")
        check(s.until(lambda: len(SIXEL.findall(s.raw)) >= 5, 10),
              "fewer sixels than tiles: %d" % len(SIXEL.findall(s.raw)))
        ie.wait_quiet(s, 1.5)
        mark = len(s.raw)
        key(s, RIGHT, 0.3)
        ie.wait_quiet(s, 0.6)
        n = len(SIXEL.findall(s.raw, mark))
        check(1 <= n <= 3, "a selection move re-sent %d sixels" % n)
        covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        # Rows 0..2 are the menu bar, the folder header and the counts line;
        # the last two the status and hint bars: no pixels there.
        bad = [c for c in covered if c[0] < 3 or c[0] >= ROWS - 2]
        check(not bad, "sixel pixels outside the grid: %r" % sorted(bad)[:6])
        print("  sixels re-sent on a move: %d" % n)
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_dumb():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        s = run_session(home, [d], None)
        check(s.until(lambda: has(s, "notes.md"), 20), "the explorer never listed the folder")
        ie.wait_quiet(s, 1.5)
        check(not has(s, "Search…"), "a folder view on a dumb terminal")
        check(not UPLOAD.search(s.raw) and not SIXEL.search(s.raw), "pictures on a dumb terminal")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_ctxmenu():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search"), 20),
              "the folder view never showed")
        ie.wait_quiet(s, 0.8)
        # The tile label in the grid (not the explorer's line): the last
        # occurrence on the screen is the grid's, which is right of it.
        pos = None
        for y, row in enumerate(s.screen.grid):
            line = "".join(row)
            x = line.rfind("notes.md")
            if x > 30:
                pos = (x + 2, y + 1)
        check(pos, "no notes.md tile label")
        x, y = pos
        s.send(b"\x1b[<2;%d;%dM" % (x, y - 2))
        s.send(b"\x1b[<2;%d;%dm" % (x, y - 2))
        check(s.until(lambda: has(s, "Duplicate"), 5), "no context menu on the tile")
        cx, cy = find_cell(s, "Duplicate")
        s.send(b"\x1b[<0;%d;%dM" % (cx + 1, cy))
        s.send(b"\x1b[<0;%d;%dm" % (cx + 1, cy))
        s.pump(0.5)
        # Duplicate may ask for a name; accept the proposal.
        if not any(n != "notes.md" and n.startswith("notes") for n in os.listdir(d)):
            key(s, ENTER, 0.5)
        check(s.until(lambda: any(n != "notes.md" and n.startswith("notes")
                                  for n in os.listdir(d)), 5),
              "Duplicate wrote no copy: %r" % os.listdir(d))
        copy = [n for n in os.listdir(d) if n != "notes.md" and n.startswith("notes")][0]
        check(s.until(lambda: has(s, copy[:10]), 5), "the view does not show %s" % copy)
        print("  duplicated as %s" % copy)
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def panel_has(s, needle, width=28):
    return any(needle in "".join(r[:width]) for r in s.screen.grid[2:ROWS - 2])


def scenario_reveal():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        os.makedirs(os.path.join(d, "alpha", "beta"))
        with open(os.path.join(d, "alpha", "beta", "deep.txt"), "w") as f:
            f.write("deep\n")
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search"), 20),
              "the folder view never showed")
        ie.wait_quiet(s, 0.8)
        check(not panel_has(s, "inner.txt"), "alpha expanded in the explorer before any move")
        key(s, RIGHT, 0.3)              # .. -> alpha
        key(s, ENTER, 0.5)
        check(s.until(lambda: panel_has(s, "inner.txt"), 5),
              "entering alpha did not expand it in the explorer")
        key(s, RIGHT, 0.3)              # .. -> beta (folders first)
        key(s, ENTER, 0.5)
        check(s.until(lambda: has(s, "beta") and panel_has(s, "deep.txt"), 5),
              "entering alpha/beta did not expand beta in the explorer")
        key(s, b"\x02", 0.4)           # Ctrl+B: keys to the explorer
        key(s, ENTER, 0.5)
        check(s.until(lambda: not panel_has(s, "deep.txt"), 5),
              "Enter in the explorer did not collapse beta: beta is not the selected row")
        check(panel_has(s, "inner.txt"), "collapsing beta collapsed more than beta")
        key(s, ENTER, 0.5)
        check(s.until(lambda: panel_has(s, "deep.txt"), 5), "Enter did not expand beta again")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def main():
    if not os.path.exists(pj.BINARY):
        print("build ./cmedit first (make)")
        return 1
    only = sys.argv[1:]
    failed = 0
    for name, fn in [("kitty", scenario_kitty), ("sixel", scenario_sixel),
                     ("dumb", scenario_dumb), ("ctxmenu", scenario_ctxmenu),
                     ("reveal", scenario_reveal)]:
        if only and name not in only:
            continue
        print(name)
        try:
            fn()
            print("  PASS")
        except pj.Failure as e:
            failed += 1
            print("  FAIL: %s" % e)
    print("%d failed" % failed)
    return failed


if __name__ == "__main__":
    sys.exit(main())
