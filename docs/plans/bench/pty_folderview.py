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
  f. dblclick: kitty, folder-font = terminal; a click on a folder tile
     selects it (the status bar's position moves) and stays put, two clicks
     far apart do too, and a double click goes into the folder.
  g. ctxmenu_gfx: kitty, folder-font = fine (default); right-clicking a tile
     keeps all tile/label placements intact (none deleted), uploads and
     places the graphical context menu on layer z=1 under its own id range,
     re-places on Down arrow, and deletes the menu placement on Esc.
  h. ctxmenu_sixel: sixel, folder-font = fine (default); right-clicking a
     tile paints the context menu as a sixel without cell-menu text, Down
     repaints only the menu sixel, and Esc returns damage that re-sends
     the tiles underneath with no pixels left outside the grid.

Moving files (plan 0050, docs/plans/completed/0050-folder-view-flow.md):

  cutpaste: kitty; Ctrl+X uploads the tile's faded picture and says "cut";
     Ctrl+V in alpha moves the file on disk, shows it, says "Moved"; a
     second Ctrl+V has nothing to paste.
  copydup: Ctrl+C, Ctrl+V twice in the same folder makes notes-copy.md and
     notes-copy2.md, the newest selected.
  clash: a taken name raises the clash dialog; Cancel keeps both files,
     Replace (second time) replaces; no part or set-aside files remain.
  drag_tile / drag_sixel: a press-and-drag onto the alpha tile says "Move
     ... to alpha" (sixel: the target tile is re-sent) and the release moves.
  drag_crumb: inside alpha, a drag onto the "proj" crumb moves a file up.
  drag_copy: Esc mid-drag cancels; Ctrl held at the release copies.
  explorer_paste: a folder-view cut pasted with the explorer's "Paste into
     Folder", an explorer Ctrl+X pasted in the folder view, and a tile
     dropped on an explorer folder row.
  cut_sixel: sixel; cutting and Esc (un-cut) each re-send the tile, and no
     sixel pixels are left outside the grid.
  progress_cancel: a 4 GB sparse file copy shows "Copying ... of 4.0 GB —
     Esc to cancel"; Esc cancels and leaves nothing behind.
  quit_replace: in the middle of a Replace (4 GB onto alpha/huge.bin),
     Ctrl+Q asks first and Stop and Quit exits; SIGTERM exits too; either
     way the original is intact and no working file is left.
  slow_unlink: "the freeze". An LD_PRELOAD shim (compiled here; skipped
     without a C compiler) makes unlink(2) and rename(2) of part files sleep
     3 s, as a slow disk can (on Linux a part's rename into place is now
     the renameat2 system call, which the libc shim does not see; the
     unlink is what the scenario measures). Esc on a copy: the editor answers keys at once
     while its job removes the part (an unsafe foreign call there stops
     every thread), "Cancelled" follows the removal, and no part file was
     ever truncated (GHC's WriteMode truncates, and ext4 then flushes the
     whole file on close and makes the unlink wait for it). Quitting during
     a copy exits once the part is gone.

Navigation (plan 0050, section 3):

  nav_backfwd: kitty; into alpha, Alt+Left back (alpha is selected again,
     so Enter goes back in), Alt+Right forward; the header's [‹] and [›] buttons; the mouse's
     buttons 8 and 9; Back from a file opened out of the folder view
     returns to the folder view.
  path_field: Ctrl+V in the field pastes the copied path as text (no file
     is pasted); Ctrl+L shows ~/proj/; Tab completes "al" to alpha/ and Enter
     goes in; "../rep" Tab gives the common prefix, a second Tab lists both,
     a third picks the first; Enter on a file selects it in its folder
     (nothing opens); a missing path is a message and the field stays; Esc
     gives the breadcrumbs back.
  crumb_drop / crumb_drop_sixel: the separator after "proj" opens the list
     of its subfolders as a picture (kitty: own id range, z=1, no tile
     unplaced; sixel: one sixel, no cell text); Enter goes into alpha;
     Alt+Down opens it from the keyboard and Esc closes it.
  crumb_drop_cells: folder-font = terminal: the same list as cells, the
     separator before "proj" lists the home folder with proj highlighted.
  term_here: Open Terminal Here on a folder tile starts a shell in that
     folder, on the empty area in the folder shown (pwd says so).
  follow_terminal: folder-follow-terminal = on; a cd in the panel's shell
     (reported with OSC 7) moves the folder view; a missing directory and
     another host's (existing here) are not followed; Back comes back.

Quick Look and document thumbnails (plan 0050, section 4a):

  quicklook: kitty; Space on big.png uploads a picture under Quick Look's
     own ids (2700000000..) placed at slot 300000, unplacing the tiles under
     the panel; the title bar says "2400 × 1600". Right steps to doc.pdf (a
     new picture, "page 1 of 2"), PgDn turns to page 2, Right to
     letter.docx (its first page), Right to notes.md (text in cells, the
     picture freed). F10 takes the keys to the menu bar with the panel
     kept, and Esc from there leaves it up. Esc closes: the panel goes, the last Quick Look image
     is freed and the tiles are placed again. With two tiles marked, Esc
     closes Quick Look first and keeps "2 selected"; the next Esc clears
     the marks. Enter in Quick Look opens the file.
  quicklook_sixel: sixel; Space on big.png paints one large sixel in the
     panel; Right to notes.md shows its text; Esc closes and every sixel
     cell left on the screen belongs to a tile painted after the close (no
     stray pixels), none on the bars.
  doc_thumbs: kitty; doc.pdf, letter.docx and readme.txt get thumbnails
     (three uploads more than the icon kinds), each page-shaped and mostly
     paper-white.
  doc_thumbs_sixel: the same on sixel: the document tiles are re-sent once
     their thumbnails land and no sixel pixels are outside the grid.

Sorting, the details list and totals (plan 0050, section 4b):

  sort_menu: kitty; natural name order; the empty area's menu sorts by
     size, View > Sort by Date Modified by date (newest first), Alt+Shift+S
     reverses, Alt+S steps on; the selection stays on its file.
  details / details_sixel: Ctrl+2 shows headers and rows (kitty: icons
     placed 2x1; sixel: no pixels outside the rows); header clicks sort and
     reverse; Down, Shift+Down with the marked total; a row's menu; a file
     dragged onto a folder's row moves; Ctrl+1 back to the grid.
  status_totals: the parent tile's counts, one file's size and time,
     Ctrl+A's total with "+ 1 folder".

Quick Look with the details list (plan 0050, 4a with 4b):

  quicklook_details / quicklook_details_sixel: after the grid's document
     thumbnails, Ctrl+2 leaves only 2x1 icons (kitty: no thumbnail or label
     placement survives; sixel: no pixels outside the icon column); Space
     previews a row over the whole list (kitty: every row unplaced), Down
     steps a row (PDF, DOCX, text), footer and hints name Up/Down, the
     status follows; Ctrl+1 and Alt+S in Quick Look close it and act; Esc
     closes it before the marks; nothing is left behind at the end.

Polish (plan 0050, section 5):

  inline_rename / inline_rename_sixel: F2 on notes.md puts its name in a
     field in the label row, the stem selected; typing "readme" and Enter
     renames it on disk (readme.md, the tile and the status follow); F2,
     typing and Esc changes nothing; renaming onto small.png is refused
     ("that name is taken", the field stays, both files untouched); Ins
     shows a placeholder untitled.txt and Enter creates todo.txt only then;
     Esc on a new folder (Ctrl+Shift+N) creates nothing; the empty grid's
     menu New Folder, "build", Enter creates the folder.
  inline_fine: kitty with CMeDit Fine labels (pictures): F2 draws the
     field in cells over the label (the name appears as text, which it
     never is otherwise) and Enter takes it away again.
  git_badges / git_badges_sixel: a scratch repository (under
     ~/.cache/cmedit-work/p49/s5): a modified, a staged, an untracked file,
     a folder with a change inside and an ignored file each get a picture
     of their own (kitty: image ids differ from a clean file's, two clean
     files share theirs); `git add` in another program moves the untracked
     file's badge within the freshness poll (a new picture; sixel: the tile
     is re-sent).
  details_git_inline / details_git_inline_sixel (sections 4 and 5
     together): the scratch repository in the details list (Ctrl+2): each
     row's badge is a coloured letter in the cell before its name (M a.py,
     A b.py, U c.py, a dot on sub, nothing on clean d.py or ignored x.py),
     kitty places only 2x1 icons and sixel paints nothing outside the rows;
     a click on d.py's row, F2, "renamed", Enter renames it on disk and the
     new row gets the untracked badge once git has run again; Ins shows the
     untitled.txt placeholder row and Esc takes it away, nothing created.
  typeahead: typing "no" selects notes.md and the counts line says
     "Go to: no"; a second later it is back to the counts.

Review fixes after the section 5 review:

  git_hostile: a repository whose own configuration would run commands
     through `git status` (a required clean filter, a long-running process
     filter, a filter defined in a file the repository includes, a
     submodule with its own clean filter; every file's mtime moved so the
     index is stale and status must re-read through the filters). The
     folder view shows its badges (mod.py's picture differs from clean.py's)
     and the marker file the commands would write never appears; afterwards
     plain `git status` in the same repository does run them (the control).
     Then repositories whose filter is named e-acute, CJK or raw bytes
     (x\xff\xfe): nothing runs (no badges), plain git runs each.
  git_exit: a repository including a FIFO blocks git; Ctrl+Q exits at once
     and no git process is left.
  git_dos: core.attributesFile = /dev/zero; git dies under the address
     space cap (well under 1.1 GB, gone within 3 s) and keys are answered.
  inline_case_clash: notes.md and Notes.md are distinct files (a
     case-sensitive file system); renaming notes.md to Notes.md is refused
     ("that name is taken") and both keep their contents; so is a case-only
     rename between two hard links of one file (small.png, SMALL.png).
  inline_keys: while a name is edited, Ctrl+Z (puts the original back),
     F5, PgDn, Ctrl+U, Ctrl+K, Ctrl+S and F10 + Esc rename nothing; Enter
     then renames.
  inline_vanish: the file is deleted by another program while its name is
     edited: the edit ends with "no longer there" and nothing is created; a
     new file's name taken by another program meanwhile is refused and the
     other file keeps its contents.
  inline_badname: F2 and Enter on a name that is not valid UTF-8
     (bad\xff.txt) leave it exactly as it was.
  full_graphics: with text-render = kitty (plan 0049), the folder view
     places only its own pictures (no text strips or graphical chrome);
     opening notes.md from it unplaces every tile and places text strips;
     Alt+, back frees the strips and places the tiles again. The terminal
     answers DECRQM 1016: the text view switches SGR-Pixels on, the folder
     view never does, and coming back sends ?1016l with a DECRQM fence.

Scenarios that find tiles by their label text run with folder-font =
terminal; with CMeDit Fine the labels are pictures.

Scratch homes go under ~/.cache/cmedit-work (/tmp is RAM).
"""

import base64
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
MENU_FIRST_ID = 2500000000
MENU_LAST_ID = 2600000000
MENU_SLOT = 200000

UPLOAD = re.compile(rb"\x1b_Ga=t,f=32,(?:t=.,)?q=2,i=(\d+)")
PLACE = re.compile(rb"\x1b_Ga=p,q=2,C=1,i=(\d+),p=(\d+),c=(\d+),r=(\d+)")
PLACE_MENU = re.compile(rb"\x1b_Ga=p,q=2,C=1,i=(\d+),p=(\d+),c=(\d+),r=(\d+),z=(\d+)")
CUP_PLACE = re.compile(rb"\x1b\[(\d+);(\d+)H\x1b_Ga=p,q=2,C=1,i=(\d+),p=(\d+),c=(\d+),r=(\d+)")
CUP_SIXEL = re.compile(rb"\x1b\[(\d+);(\d+)H\x1bP[0-9;]*q")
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


def terminal_font(home):
    """Labels as terminal text (folder-font = terminal), for scenarios that
    find tiles by their label on the screen."""
    cfg = os.path.join(home, ".config", "cmedit")
    os.makedirs(cfg, exist_ok=True)
    with open(os.path.join(cfg, "config"), "w") as f:
        f.write("folder-font = terminal\n")


def tile_label(s, name):
    """A cell on the grid's label for name: the last occurrence on the
    screen is the grid's (the explorer's line is left of it)."""
    for y, row in enumerate(s.screen.grid):
        x = "".join(row).rfind(name)
        if x > 30:
            return (x + 2, y + 1)
    return None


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

        # A menu-bar dropdown overlapping part of the grid deletes only the
        # overlapped tiles' placements; Esc places them again without a new upload.
        mark = len(s.raw)
        key(s, F10, 0.2)
        key(s, RIGHT, 0.1)  # Edit
        key(s, RIGHT, 0.1)  # Find
        key(s, RIGHT, 0.1)  # View (dropdown spills right over the grid)
        key(s, b"\x1b[B", 0.4)  # Down opens dropdown
        check(s.until(lambda: UNPLACE.search(s.raw, mark), 5), "menu dropdown left overlapped pictures up")
        ie.wait_quiet(s, 0.3)
        dels = {int(m.group(2)) for m in UNPLACE.finditer(s.raw, mark) if int(m.group(2)) < 100000}
        check(1 <= len(dels) < nplaced,
              "expected partial occlusion under View dropdown (deleted %d of %d)" % (len(dels), nplaced))
        mark2 = len(s.raw)
        key(s, ESC, 0.2)
        check(s.until(lambda: not has(s, "Folder View") and places(s, mark2), 5), "pictures not placed again after the menu")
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
        # the two tiles' pictures and, with Fine labels, their label pictures
        check(1 <= n <= 6, "a selection move re-sent %d sixels" % n)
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
        terminal_font(home)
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


def scenario_dblclick():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        terminal_font(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search"), 20),
              "the folder view never showed")
        ie.wait_quiet(s, 0.8)
        pos = tile_label(s, "alpha")
        check(pos, "no alpha tile label")
        x, y = pos

        def click():
            s.send(b"\x1b[<0;%d;%dM" % (x, y))
            s.send(b"\x1b[<0;%d;%dm" % (x, y))

        def status():
            return "".join(s.screen.grid[ROWS - 2])

        # the breadcrumbs, not the status message: that one is cut short when
        # the scratch path is long and the totals on the right take the room
        inside = lambda: has(s, "proj \u203a alpha")
        click()
        check(s.until(lambda: " 2/" in status(), 3),
              "a click did not select alpha: %r" % status().strip())
        check(not s.until(inside, 0.8), "a single click went into alpha")
        click()                          # a second single click, well apart
        check(not s.until(inside, 0.8), "two slow clicks went into alpha")
        click()
        s.pump(0.05)
        click()
        check(s.until(inside, 3), "a double click did not go into alpha")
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



def decode_kitty_upload(raw, iid, start=0):
    """Decode a raw kitty a=t,f=32 RGBA upload for image id iid from raw bytes."""
    pat = re.compile(
        rb"\x1b_Ga=t,f=32,q=2,i=%d,s=(\d+),v=(\d+),m=([01]);([^\x1b]*)\x1b\\" % iid)
    m = pat.search(raw, start)
    if not m:
        return None
    w, h = int(m.group(1)), int(m.group(2))
    more = m.group(3) == b"1"
    chunks = [m.group(4)]
    pos = m.end()
    cont = re.compile(rb"\x1b_Gm=([01]);([^\x1b]*)\x1b\\")
    while more:
        mc = cont.match(raw, pos)
        if not mc:
            return None
        chunks.append(mc.group(2))
        more = mc.group(1) == b"1"
        pos = mc.end()
    rgba = base64.b64decode(b"".join(chunks))
    return (w, h, rgba)


def scenario_ctxmenu_gfx():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        # Reply to OSC 4 index 4 (ANSI Blue) with #81a2be before DA1 so the
        # graphical menu's highlight bar uses the terminal's palette colour.
        pal_rgb = (0x81, 0xa2, 0xbe)
        reply = b"\x1b]4;4;rgb:8181/a2a2/bebe\x1b\\" + ie.KITTY_REPLY
        s = run_session(home, [d], reply)
        check(b"\x1b]4;4;?\x07" in s.raw, "startup probes did not query OSC 4 palette")
        check(s.until(lambda: has(s, "Search") and len(places(s)) >= 4, 20),
              "the folder view never placed tiles")
        ie.wait_quiet(s, 0.8)
        # Locate a non-parent tile placement directly from the kitty stream.
        tile_pos = None
        for m in CUP_PLACE.finditer(s.raw):
            r, c, iid, pid = int(m.group(1)), int(m.group(2)), int(m.group(3)), int(m.group(4))
            if iid >= FIRST_ID and 2 <= pid < 100000:
                tile_pos = (c + 1, r + 1)
                break
        check(tile_pos, "no tile placement found to right-click")
        tx, ty = tile_pos
        # Select the tile first so right-clicking it does not also swap two
        # label colours for the selection change; then ZERO tile or label
        # placements may be deleted on right-click.
        key(s, RIGHT, 0.3)
        ie.wait_quiet(s, 0.4)
        mark0 = len(s.raw)
        s.send(b"\x1b[<2;%d;%dM" % (tx, ty))
        s.send(b"\x1b[<2;%d;%dm" % (tx, ty))
        check(s.until(lambda: any(
            int(m.group(2)) == MENU_SLOT and int(m.group(5)) == 1
            for m in PLACE_MENU.finditer(s.raw, mark0)), 5),
            "no graphical context menu placement appeared on right-click")
        ie.wait_quiet(s, 0.4)
        tile_unplaces = [m for m in UNPLACE.finditer(s.raw, mark0)
                         if int(m.group(2)) != MENU_SLOT]
        check(not tile_unplaces,
              "tile/label placements were deleted on right-click: %d" % len(tile_unplaces))
        menu_ups = [iid for iid in uploads(s, mark0)
                    if MENU_FIRST_ID <= iid < MENU_LAST_ID]
        check(menu_ups, "no menu image upload in menu id range")
        dec = decode_kitty_upload(bytes(s.raw), menu_ups[0], mark0)
        check(dec is not None, "could not decode uploaded kitty menu RGBA")
        mw, mh, mrgba = dec
        check(len(mrgba) == mw * mh * 4, "decoded menu RGBA length mismatch")
        pal_px = bytes([pal_rgb[0], pal_rgb[1], pal_rgb[2], 255])
        xterm_blue_px = bytes([0, 0, 238, 255])
        n_pal = sum(1 for off in range(0, len(mrgba), 4) if mrgba[off:off + 4] == pal_px)
        n_xterm = sum(1 for off in range(0, len(mrgba), 4) if mrgba[off:off + 4] == xterm_blue_px)
        check(n_pal >= 100 and n_xterm == 0,
              "menu highlight did not follow OSC 4 palette (osc4_px=%d, xterm_blue_px=%d)" % (n_pal, n_xterm))
        menu_pls = [m for m in PLACE_MENU.finditer(s.raw, mark0)
                    if int(m.group(2)) == MENU_SLOT and int(m.group(5)) == 1]
        check(menu_pls and MENU_FIRST_ID <= int(menu_pls[-1].group(1)) < MENU_LAST_ID,
              "menu placement did not use menu id range and z=1")
        grid_txt = "\n".join("".join(r[29:]) for r in s.screen.grid[2:ROWS - 2])
        check("Duplicate" not in grid_txt and "Rename" not in grid_txt and "\u250c" not in grid_txt,
              "cell-mode context menu text showed under graphical menu")
        # Move highlight with Down arrow: menu repaints, tiles stay untouched.
        mark1 = len(s.raw)
        key(s, b"\x1b[B", 0.4)
        ie.wait_quiet(s, 0.3)
        menu_pls2 = [m for m in PLACE_MENU.finditer(s.raw, mark1)
                     if int(m.group(2)) == MENU_SLOT and int(m.group(5)) == 1]
        check(menu_pls2, "Down arrow did not repaint the graphical context menu")
        tile_unplaces2 = [m for m in UNPLACE.finditer(s.raw, mark1)
                          if int(m.group(2)) != MENU_SLOT]
        check(not tile_unplaces2,
              "tile/label placements were deleted on menu highlight move")
        # Esc deletes the menu placement and leaves tiles untouched.
        mark2 = len(s.raw)
        key(s, ESC, 0.4)
        ie.wait_quiet(s, 0.3)
        menu_dels = [m for m in UNPLACE.finditer(s.raw, mark2)
                     if int(m.group(2)) == MENU_SLOT
                     and MENU_FIRST_ID <= int(m.group(1)) < MENU_LAST_ID]
        check(menu_dels, "Esc did not delete the context menu placement")
        tile_unplaces3 = [m for m in UNPLACE.finditer(s.raw, mark2)
                          if int(m.group(2)) != MENU_SLOT]
        check(not tile_unplaces3,
              "tile/label placements were deleted on Esc")
        print("  menu uploads: %d, id=%d, z=1, osc4_px=%d, deleted on Esc" % (len(menu_ups), menu_ups[0], n_pal))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_ctxmenu_sixel():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        s = run_session(home, [d], ie.SIXEL_REPLY)
        check(s.until(lambda: has(s, "Search") and len(SIXEL.findall(s.raw)) >= 4, 20),
              "the folder view never sent sixels")
        ie.wait_quiet(s, 0.8)
        # Pick the 2nd sixel tile position in the grid (top row of tiles).
        seen = []
        for m in CUP_SIXEL.finditer(s.raw):
            r, c = int(m.group(1)), int(m.group(2))
            if r >= 4 and (r, c) not in seen:
                seen.append((r, c))
        check(len(seen) >= 2, "not enough sixel tiles found")
        tr, tc = seen[1]
        mark0 = len(s.raw)
        s.send(b"\x1b[<2;%d;%dM" % (tc + 2, tr + 1))
        s.send(b"\x1b[<2;%d;%dm" % (tc + 2, tr + 1))
        check(s.until(lambda: len(SIXEL.findall(s.raw, mark0)) >= 1, 5),
              "right-click sent no sixel for the context menu")
        ie.wait_quiet(s, 0.4)
        grid_txt = "\n".join("".join(r[29:]) for r in s.screen.grid[2:ROWS - 2])
        check("Duplicate" not in grid_txt and "Rename" not in grid_txt and "\u250c" not in grid_txt,
              "cell-mode context menu text showed under sixel menu")
        # Down arrow repaints only the menu sixel (1 sixel).
        mark1 = len(s.raw)
        key(s, b"\x1b[B", 0.4)
        ie.wait_quiet(s, 0.3)
        n_down = len(SIXEL.findall(s.raw, mark1))
        check(n_down == 1, "Down arrow sent %d sixels (expected 1)" % n_down)
        # Esc clears the menu via damage and re-sends uncovered tiles underneath.
        mark2 = len(s.raw)
        key(s, ESC, 0.4)
        ie.wait_quiet(s, 0.4)
        n_esc = len(SIXEL.findall(s.raw, mark2))
        check(n_esc >= 1, "Esc did not re-send tiles underneath the closed sixel menu")
        covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        bad = [c for c in covered if c[0] < 3 or c[0] >= ROWS - 2]
        check(not bad, "sixel pixels left outside the grid after menu close: %r" % sorted(bad)[:6])
        # Finding 1: open small.png from the sixel graphical context menu and
        # verify the old menu and tile sixels are damaged/wiped (zero ghosts
        # outside the newly opened small image).
        top_row = seen[0][0]
        top_icons = sorted({c for (r, c) in seen if r == top_row})
        check(len(top_icons) >= 5, "expected 5 top-row tiles (got %d)" % len(top_icons))
        small_col = top_icons[4]
        mark3 = len(s.raw)
        s.send(b"\x1b[<2;%d;%dM" % (small_col + 2, top_row + 1))
        s.send(b"\x1b[<2;%d;%dm" % (small_col + 2, top_row + 1))
        check(s.until(lambda: len(SIXEL.findall(s.raw, mark3)) >= 1, 5),
              "right-click on small.png sent no sixel context menu")
        ie.wait_quiet(s, 0.4)
        mark4 = len(s.raw)
        key(s, ENTER, 0.5)
        check(s.until(lambda: has(s, "small.png") and has(s, "300x200")
                      and len(SIXEL.findall(s.raw, mark4)) >= 1, 10),
              "Open from sixel menu did not open small.png")
        ie.wait_quiet(s, 0.5)
        after_open, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        img_only, _ = ie.sixel_cells(bytes(s.raw[mark4:]), ROWS, COLS)
        ghosts = after_open - img_only
        check(not ghosts,
              "sixel ghost pixels left after Open from menu: %d cells (%r)" % (len(ghosts), sorted(ghosts)[:6]))
        print("  sixel menu: 1 on Down, %d tile sixels on Esc, 0 ghost cells after Open" % n_esc)
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def explorer_cell(s, needle):
    """1-based (col, row) of @needle@ inside the explorer panel (cols < 28)."""
    for y, row in enumerate(s.screen.grid):
        if y < 2 or y >= ROWS - 2:
            continue
        x = "".join(row[:28]).find(needle)
        if x >= 0:
            return (x + 1, y + 1)
    return None


def scenario_explorer_ctx_occlusion():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search") and len(places(s)) >= 5, 20),
              "the folder view never placed tiles")
        ie.wait_quiet(s, 1.0)
        # Focus explorer and move to small.png (End) so selection is already
        # synced on the rightmost tile (uncovered by the explorer's context menu).
        ep = explorer_cell(s, "small.png")
        check(ep, "small.png not found in explorer")
        ex, ey = ep
        key(s, b"\x02", 0.2)     # Ctrl+B -> focus explorer
        key(s, b"\x1b[F", 0.3)    # End -> select small.png (last row)
        ie.wait_quiet(s, 0.5)
        active_slots = {int(m.group(2)) for m in places(s) if int(m.group(2)) < 100000}
        check(len(active_slots) >= 5, "expected >= 5 tile slots, got %d" % len(active_slots))
        # Right-click near the right edge of the explorer panel so its cell
        # context menu spills onto the first column(s) of the folder-view grid.
        mark0 = len(s.raw)
        s.send(b"\x1b[<2;25;%dM\x1b[<2;25;%dm" % (ey, ey))
        check(s.until(lambda: has(s, "Duplicate"), 5),
              "explorer right-click did not open context menu")
        ie.wait_quiet(s, 0.4)
        dels = {int(m.group(2)) for m in UNPLACE.finditer(s.raw, mark0)
                if int(m.group(2)) < 100000}
        check(len(dels) >= 1,
              "no overlapped tile placements were deleted when explorer menu spilled over grid")
        check(len(dels) < len(active_slots),
              "all %d tile placements were deleted (expected partial occlusion, deleted %d)" % (len(active_slots), len(dels)))
        # Esc closes the explorer menu and re-places the deleted tiles without re-uploading.
        mark1 = len(s.raw)
        key(s, ESC, 0.4)
        check(s.until(lambda: not has(s, "Duplicate") and places(s, mark1), 5),
              "Esc did not restore deleted tile placements")
        ie.wait_quiet(s, 0.4)
        replaced = {int(m.group(2)) for m in places(s, mark1) if int(m.group(2)) < 100000}
        check(dels.issubset(replaced),
              "not all deleted tiles were re-placed on Esc (deleted=%r, replaced=%r)" % (sorted(dels), sorted(replaced)))
        check(not uploads(s, mark0),
              "explorer menu occlusion/uncover re-uploaded pictures: %r" % uploads(s, mark0))
        print("  explorer ctx occlusion (kitty): deleted %d/%d slots, re-placed on Esc, 0 re-uploads" % (len(dels), len(active_slots)))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_explorer_ctx_occlusion_sixel():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        s = run_session(home, [d], ie.SIXEL_REPLY)
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search") and len(SIXEL.findall(s.raw)) >= 5, 20),
              "the folder view never sent sixels")
        ie.wait_quiet(s, 1.0)
        ep = explorer_cell(s, "small.png")
        check(ep, "small.png not found in explorer")
        ex, ey = ep
        key(s, b"\x02", 0.2)     # Ctrl+B -> focus explorer
        key(s, b"\x1b[F", 0.3)    # End -> select small.png (last row)
        ie.wait_quiet(s, 0.5)
        # Right-click near the right edge of the explorer so its cell menu spills onto the grid.
        s.send(b"\x1b[<2;25;%dM\x1b[<2;25;%dm" % (ey, ey))
        check(s.until(lambda: has(s, "Duplicate"), 5),
              "explorer right-click did not open context menu (sixel)")
        ie.wait_quiet(s, 0.4)
        # Uncovered rightmost tiles still have sixel pixels on screen.
        covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        right_pix = [c for c in covered if c[1] >= 70]
        check(right_pix, "uncovered sixel tiles on the right disappeared under explorer menu")
        # Esc closes the menu and re-sends the uncovered tiles.
        mark1 = len(s.raw)
        key(s, ESC, 0.4)
        check(s.until(lambda: not has(s, "Duplicate") and len(SIXEL.findall(s.raw, mark1)) >= 1, 5),
              "Esc did not re-send occluded sixel tiles")
        ie.wait_quiet(s, 0.4)
        covered2, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        bad = [c for c in covered2 if c[0] < 3 or c[0] >= ROWS - 2]
        check(not bad, "sixel pixels outside grid after explorer menu close: %r" % sorted(bad)[:6])
        print("  explorer ctx occlusion (sixel): %d right-tile cells kept, %d sixels re-sent on Esc" % (len(right_pix), len(SIXEL.findall(s.raw, mark1))))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_sync():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        terminal_font(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search"), 20),
              "the folder view never showed")
        ie.wait_quiet(s, 0.8)

        def status():
            return "".join(s.screen.grid[ROWS - 2])

        # Folder view -> explorer: single-click notes.md tile.
        pos = tile_label(s, "notes.md")
        check(pos, "no notes.md tile label")
        tx, ty = pos
        s.send(b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (tx, ty, tx, ty))
        check(s.until(lambda: " 4/5" in status(), 5),
              "clicking notes.md did not select tile 4/5: %r" % status().strip())
        ie.wait_quiet(s, 0.3)
        # Verify the explorer selected notes.md: Ctrl+B focuses explorer, F2 opens
        # Rename pre-filled with the explorer's currently selected entry.
        key(s, b"\x02", 0.3)   # Ctrl+B -> focus explorer
        key(s, b"\x1bOQ", 0.3) # F2 -> Rename prompt in explorer
        check(s.until(lambda: has(s, "Rename") and has(s, "notes.md"), 5),
              "explorer did not follow folder-view click onto notes.md")
        key(s, ESC, 0.3)       # close Rename (focus stays in explorer)
        check(s.until(lambda: not has(s, "Rename:"), 3), "Rename dialog did not close")
        # Explorer -> folder view: Down moves explorer to small.png (tile 5/5).
        key(s, b"\x1b[B", 0.4)
        check(s.until(lambda: " 5/5" in status(), 5),
              "folder view status did not follow explorer Down to 5/5: %r" % status().strip())
        # Explorer -> folder view on a folder row (alpha): selects alpha (2/5) without entering it.
        key(s, b"\x1b[A", 0.2) # notes.md
        key(s, b"\x1b[A", 0.2) # big.png
        key(s, b"\x1b[A", 0.4) # alpha (folder)
        check(s.until(lambda: " 2/5" in status() and "Folder" in status(), 5),
              "folder view did not follow explorer onto alpha tile 2/5: %r" % status().strip())
        check(not has(s, "proj \u203a alpha"), "selecting alpha in explorer entered alpha instead of selecting its tile")
        print("  sync: click -> explorer notes.md, explorer Down -> 5/5, explorer alpha -> 2/5")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_multiselect():
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        terminal_font(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search"), 20),
              "the folder view never showed")
        ie.wait_quiet(s, 0.8)

        def status():
            return "".join(s.screen.grid[ROWS - 2])

        pos1 = tile_label(s, "notes.md")
        pos2 = tile_label(s, "small.png")
        check(pos1 and pos2, "tile labels not found: %r %r" % (pos1, pos2))
        x1, y1 = pos1
        x2, y2 = pos2
        # Ctrl+click (SGR button 0 + Ctrl bit 16 = 16) on two tiles.
        s.send(b"\x1b[<16;%d;%dM\x1b[<16;%d;%dm" % (x1, y1, x1, y1))
        s.pump(0.2)
        s.send(b"\x1b[<16;%d;%dM\x1b[<16;%d;%dm" % (x2, y2, x2, y2))
        check(s.until(lambda: "2 selected" in status(), 5),
              "status did not say '2 selected': %r" % status().strip())
        # Right-click one of the marked tiles: keeps selection and shows multi menu (no Rename).
        s.send(b"\x1b[<2;%d;%dM\x1b[<2;%d;%dm" % (x2, y2 - 2, x2, y2 - 2))
        check(s.until(lambda: has(s, "Copy Path") and has(s, "Delete"), 5),
              "right-click on marked tile did not open multi context menu")
        ie.wait_quiet(s, 0.3)
        check(not has(s, "Rename") and not has(s, "Duplicate"),
              "multi context menu unexpectedly showed Rename or Duplicate")
        check("2 selected" in status(),
              "right-click on marked tile dropped selection: %r" % status().strip())
        # Esc closes menu, second Esc clears marks.
        key(s, ESC, 0.3)
        check(s.until(lambda: not has(s, "Copy Path"), 3), "Esc did not close menu")
        key(s, ESC, 0.3)
        check(s.until(lambda: "selected" not in status(), 3),
              "second Esc did not clear marks: %r" % status().strip())
        # Delete-with-snapshot: select notes.md, then Ctrl+click small.png to
        # mark both, open Delete dialog, remove small.png on disk before
        # confirming -> notes.md is deleted, missing small.png is reported, and
        # unmarked big.png is untouched.
        s.send(b"\x1b[<0;%d;%dM\x1b[<0;%d;%dm" % (x1, y1, x1, y1))
        s.pump(0.2)
        s.send(b"\x1b[<16;%d;%dM\x1b[<16;%d;%dm" % (x2, y2, x2, y2))
        check(s.until(lambda: "2 selected" in status(), 5),
              "re-marking 2 tiles failed: %r" % status().strip())
        key(s, b"\x1b[3~", 0.3)  # Delete
        check(s.until(lambda: has(s, "Delete 2 items") and has(s, "notes.md") and has(s, "small.png"), 5),
              "multi-delete confirm dialog did not appear")
        os.remove(os.path.join(d, "small.png"))
        key(s, b"\x1b[D", 0.2)   # Left -> Delete button
        key(s, ENTER, 0.4)       # Confirm
        check(s.until(lambda: has(s, "Deleted 1 of 2") and has(s, "no longer exists"), 5),
              "expected partial-delete error for missing snapshot target")
        check(not os.path.exists(os.path.join(d, "notes.md")), "notes.md was not deleted")
        check(os.path.exists(os.path.join(d, "big.png")), "unmarked big.png was deleted!")
        key(s, ESC, 0.3)
        print("  multiselect: 2 selected, multi menu hides Rename/Duplicate, Esc clears, delete-with-snapshot ok")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)



def scenario_multiopen_async():
    home = new_home()
    s = None
    try:
        d = os.path.join(home, "proj")
        os.makedirs(d)
        # Two BMPs > 64 KiB (imageAsyncBytes) so both load asynchronously on JLoad.
        for name, col in (("async_a.bmp", (200, 60, 60)), ("async_b.bmp", (60, 60, 200))):
            PILImage.new("RGB", (200, 200), col).save(os.path.join(d, name), format="BMP")
            check(os.path.getsize(os.path.join(d, name)) > 64 * 1024, name + " not over imageAsyncBytes")
        terminal_font(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "async_a.bmp") and has(s, "async_b.bmp"), 20),
              "folder view did not show async_a.bmp and async_b.bmp")
        ie.wait_quiet(s, 0.8)

        def status():
            return "".join(s.screen.grid[ROWS - 2])

        pos1 = tile_label(s, "async_a.bmp")
        pos2 = tile_label(s, "async_b.bmp")
        check(pos1 and pos2, "async bmp tiles not found: %r %r" % (pos1, pos2))
        s.send(b"\x1b[<16;%d;%dM\x1b[<16;%d;%dm" % (pos1[0], pos1[1], pos1[0], pos1[1]))
        s.pump(0.2)
        s.send(b"\x1b[<16;%d;%dM\x1b[<16;%d;%dm" % (pos2[0], pos2[1], pos2[0], pos2[1]))
        check(s.until(lambda: "2 selected" in status(), 5),
              "could not mark both async images: %r" % status().strip())
        key(s, ENTER, 0.5)
        check(s.until(lambda: "async_b.bmp" in status() and "200×200" in status(), 15),
              "second async image did not finish opening: %r" % status().strip())
        ie.wait_quiet(s, 0.4)
        # Switch to previous file (Alt+,): must be async_a.bmp (not cancelled by async_b.bmp!).
        key(s, b"\x1b,", 0.4)
        check(s.until(lambda: "async_a.bmp" in status() and "200×200" in status(), 5),
              "first async image was lost (not open behind second): %r" % status().strip())
        print("  multiopen_async: both >64 KiB images opened sequentially without cancellation")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


# ------------------------------------------------ moving files (plan 0050)

def fo_folder(home):
    """proj/ with alpha/ (inner.txt), notes.md and a PNG."""
    d = os.path.join(home, "proj")
    os.makedirs(os.path.join(d, "alpha"))
    with open(os.path.join(d, "alpha", "inner.txt"), "w") as f:
        f.write("inside\n")
    with open(os.path.join(d, "notes.md"), "w") as f:
        f.write("# Notes\n")
    PILImage.new("RGB", (300, 200), (40, 160, 40)).save(os.path.join(d, "small.png"))
    return d


def fo_start(home, d, reply=None):
    terminal_font(home)
    s = run_session(home, [d], reply or ie.KITTY_REPLY)
    check(s.until(lambda: has(s, "notes.md") and has(s, "Search"), 20),
          "the folder view never showed")
    ie.wait_quiet(s, 0.8)
    return s


def status(s):
    return "".join(s.screen.grid[ROWS - 2])


def sgr(s, b, pos, release=False):
    x, y = pos
    s.send(b"\x1b[<%d;%d;%d%s" % (b, x, y, b"m" if release else b"M"))


def click_at(s, pos, mods=0):
    sgr(s, 0 + mods, pos)
    sgr(s, 0 + mods, pos, True)
    s.pump(0.2)


def drag(s, a, b, ctrl_release=False, steps=3):
    """Press at a, move (button held: SGR 32) in a few steps to b, release
    there (with the Ctrl bit 16 when asked)."""
    sgr(s, 0, a)
    s.pump(0.05)
    for k in range(1, steps + 1):
        x = a[0] + (b[0] - a[0]) * k // steps
        y = a[1] + (b[1] - a[1]) * k // steps
        sgr(s, 32 + (16 if ctrl_release else 0), (x, y))
        s.pump(0.05)


def release(s, b, ctrl=False):
    sgr(s, 16 if ctrl else 0, b, True)
    s.pump(0.3)


def grid_crumb(s, name):
    """The breadcrumb in the folder view's header row (right of the panel)."""
    row = s.screen.grid[1]
    line = "".join(row)
    x = line.find(name, 31)
    return (x + 2, 2) if x >= 0 else None


def scenario_cutpaste():
    """Ctrl+X on a tile (a faded picture is uploaded for it), into alpha,
    Ctrl+V: the file moves on disk, the view shows it, the status says so."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d)
        pos = tile_label(s, "notes.md")
        check(pos, "no notes.md tile")
        click_at(s, pos)
        mark = len(s.raw)
        key(s, b"\x18", 0.4)                     # Ctrl+X
        check(s.until(lambda: "cut" in status(s), 3), "no 'cut' status: %r" % status(s).strip())
        check(s.until(lambda: uploads(s, mark), 3), "the cut tile's faded picture was not uploaded")
        # into alpha by double click, paste there
        a = tile_label(s, "alpha")
        click_at(s, a)
        sgr(s, 0, a); sgr(s, 0, a, True)
        check(s.until(lambda: has(s, "inner.txt"), 5), "did not go into alpha")
        ie.wait_quiet(s, 0.4)
        key(s, b"\x16", 0.6)                     # Ctrl+V
        target = os.path.join(d, "alpha", "notes.md")
        check(s.until(lambda: os.path.exists(target), 5), "notes.md was not moved")
        check(not os.path.exists(os.path.join(d, "notes.md")), "the source is still there")
        check(s.until(lambda: tile_label(s, "notes.md"), 5), "the view does not show the moved file")
        check(s.until(lambda: "Moved" in status(s), 3), "no 'Moved' status: %r" % status(s).strip())
        # the cut is used up: a second paste has nothing to paste
        key(s, b"\x16", 0.4)
        check(s.until(lambda: "Nothing to paste" in status(s), 3), "a cut pasted twice")
        print("  cut in proj, pasted in alpha: moved, shown, status %r" % status(s).strip()[:50])
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_copydup():
    """Ctrl+C then Ctrl+V in the same folder makes a -copy; again, -copy2."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d)
        click_at(s, tile_label(s, "notes.md"))
        key(s, b"\x03", 0.3)                     # Ctrl+C
        check(s.until(lambda: "copied" in status(s), 3), "no 'copied' status")
        key(s, b"\x16", 0.6)
        check(s.until(lambda: os.path.exists(os.path.join(d, "notes-copy.md")), 5), "no notes-copy.md")
        key(s, b"\x16", 0.6)
        check(s.until(lambda: os.path.exists(os.path.join(d, "notes-copy2.md")), 5), "a copy is not pasteable twice")
        check(os.path.exists(os.path.join(d, "notes.md")), "the original went")
        check(s.until(lambda: tile_label(s, "notes-copy2"), 5), "the view does not show the copy")
        check(s.until(lambda: "4/6" in status(s), 3), "the new copy is not selected: %r" % status(s).strip())
        print("  duplicates: notes-copy.md, notes-copy2.md")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_clash():
    """A paste onto a taken name asks: Keep Both, Replace, Skip, Cancel.
    Cancel keeps everything; Replace overwrites; the source goes."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        with open(os.path.join(d, "alpha", "notes.md"), "w") as f:
            f.write("old notes\n")
        s = fo_start(home, d)
        click_at(s, tile_label(s, "notes.md"))
        key(s, b"\x18", 0.3)
        a = tile_label(s, "alpha")
        click_at(s, a)
        sgr(s, 0, a); sgr(s, 0, a, True)
        check(s.until(lambda: has(s, "inner.txt"), 5), "did not go into alpha")
        ie.wait_quiet(s, 0.4)
        key(s, b"\x16", 0.5)
        check(s.until(lambda: has(s, "already exists") and has(s, "Keep Both") and has(s, "Replace"), 5),
              "no clash dialog")
        key(s, ESC, 0.4)                          # Cancel
        check(s.until(lambda: "nothing was moved" in status(s), 3), "Cancel did not say so: %r" % status(s).strip())
        check(open(os.path.join(d, "alpha", "notes.md")).read() == "old notes\n", "Cancel changed the file")
        key(s, b"\x16", 0.5)                      # the cut is still there
        check(s.until(lambda: has(s, "Keep Both"), 5), "no clash dialog the second time")
        key(s, RIGHT, 0.2)                        # Keep Both -> Replace
        key(s, ENTER, 0.6)
        check(s.until(lambda: not os.path.exists(os.path.join(d, "notes.md")), 5), "Replace did not move")
        check(open(os.path.join(d, "alpha", "notes.md")).read() == "# Notes\n", "Replace did not replace")
        check(not any(n.startswith(".") for n in os.listdir(os.path.join(d, "alpha"))),
              "left a part or set-aside file: %r" % os.listdir(os.path.join(d, "alpha")))
        print("  clash: Cancel kept both, Replace replaced")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_drag_tile(reply=None, label="kitty"):
    """Drag notes.md onto the alpha tile: the target is highlighted (status
    says what a drop does) and the drop moves the file."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d, reply)
        src = tile_label(s, "notes.md")
        dst = tile_label(s, "alpha")
        check(src and dst, "tiles not found")
        mark = len(s.raw)
        drag(s, src, dst)
        check(s.until(lambda: "Move" in status(s) and "alpha" in status(s), 3),
              "no drop status over alpha: %r" % status(s).strip())
        ie.wait_quiet(s, 0.3)
        if reply == ie.SIXEL_REPLY:
            check(SIXEL.search(s.raw, mark), "the drop target's tile was not repainted (sixel)")
        release(s, dst)
        target = os.path.join(d, "alpha", "notes.md")
        check(s.until(lambda: os.path.exists(target), 5), "the drop did not move notes.md")
        check(s.until(lambda: not tile_label(s, "notes.md"), 5), "notes.md still shows in proj")
        print("  %s: dragged onto alpha, moved" % label)
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_drag_sixel():
    scenario_drag_tile(ie.SIXEL_REPLY, "sixel")


def scenario_drag_crumb():
    """In alpha, drag inner.txt onto the 'proj' breadcrumb: it moves up."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d)
        a = tile_label(s, "alpha")
        click_at(s, a)
        sgr(s, 0, a); sgr(s, 0, a, True)
        check(s.until(lambda: tile_label(s, "inner.txt"), 5), "did not go into alpha")
        ie.wait_quiet(s, 0.5)
        src = tile_label(s, "inner.txt")
        crumb = grid_crumb(s, "proj")
        check(crumb, "no proj crumb in the header: %r" % "".join(s.screen.grid[1]))
        drag(s, src, crumb)
        check(s.until(lambda: "Move" in status(s) and "proj" in status(s), 3),
              "no drop status over the crumb: %r" % status(s).strip())
        release(s, crumb)
        check(s.until(lambda: os.path.exists(os.path.join(d, "inner.txt")), 5), "the crumb drop did not move it up")
        check(not os.path.exists(os.path.join(d, "alpha", "inner.txt")), "the source is still in alpha")
        print("  dragged onto the proj crumb: moved up")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_drag_copy():
    """Ctrl held at the release copies; Esc mid-drag cancels."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d)
        src = tile_label(s, "notes.md")
        dst = tile_label(s, "alpha")
        drag(s, src, dst)
        key(s, ESC, 0.3)
        check(s.until(lambda: "cancelled" in status(s), 3), "Esc did not cancel the drag")
        release(s, dst)
        ie.wait_quiet(s, 0.5)
        check(not os.path.exists(os.path.join(d, "alpha", "notes.md")), "a cancelled drag moved the file")
        drag(s, src, dst, ctrl_release=True)
        check(s.until(lambda: "Copy" in status(s), 3), "no Copy status with Ctrl: %r" % status(s).strip())
        release(s, dst, ctrl=True)
        check(s.until(lambda: os.path.exists(os.path.join(d, "alpha", "notes.md")), 5), "Ctrl-drop did not copy")
        check(os.path.exists(os.path.join(d, "notes.md")), "Ctrl-drop moved instead of copying")
        print("  Esc cancelled a drag; Ctrl-drop copied")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_explorer_paste():
    """Cut in the folder view, paste in the explorer (on alpha's row); cut in
    the explorer, paste in the folder view; drop on an explorer row."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        os.makedirs(os.path.join(d, "beta"))
        s = fo_start(home, d)
        click_at(s, tile_label(s, "notes.md"))
        key(s, b"\x18", 0.3)
        # right-click alpha's row in the explorer: Paste into Folder
        row = explorer_cell(s, "alpha")
        check(row, "alpha not in the explorer")
        s.send(b"\x1b[<2;%d;%dM\x1b[<2;%d;%dm" % (row[0], row[1], row[0], row[1]))
        check(s.until(lambda: has(s, "Paste into Folder"), 3), "the explorer's menu has no Paste into Folder")
        pc = find_cell(s, "Paste into Folder")
        click_at(s, (pc[0] + 1, pc[1]))
        check(s.until(lambda: os.path.exists(os.path.join(d, "alpha", "notes.md")), 5),
              "pasting in the explorer did not move the folder view's cut")
        # explorer: select small.png with the keys, cut, paste in the folder view
        # the right click left the keys with the explorer
        for _ in range(8):
            key(s, b"\x1b[B", 0.1)           # Down to the last row, small.png
        key(s, b"\x18", 0.3)                 # Ctrl+X in the explorer
        check(s.until(lambda: "cut" in status(s) and "small.png" in status(s), 3),
              "Ctrl+X in the explorer did not cut small.png: %r" % status(s).strip())
        cutname = "small.png"
        key(s, ESC, 0.2)                     # keys back to the folder view
        b = tile_label(s, "beta")
        click_at(s, b)
        sgr(s, 0, b); sgr(s, 0, b, True)
        check(s.until(lambda: has(s, "0 folders, 0 files"), 5), "did not go into beta")
        key(s, b"\x16", 0.6)
        check(s.until(lambda: os.path.exists(os.path.join(d, "beta", "small.png")), 5),
              "the explorer's cut did not paste in the folder view (status %r, cut %r)" % (status(s).strip(), cutname))
        # drag from the folder view onto an explorer folder row
        key(s, BS, 0.5)                      # back up to proj
        check(s.until(lambda: tile_label(s, "alpha"), 5), "Backspace did not go up")
        ie.wait_quiet(s, 0.4)
        with open(os.path.join(d, "drag.txt"), "w") as f:
            f.write("x\n")
        key(s, b"\x1b[15~", 0.6)             # F5 refresh
        check(s.until(lambda: tile_label(s, "drag.txt"), 5), "drag.txt not listed")
        src = tile_label(s, "drag.txt")
        row = explorer_cell(s, "beta")
        drag(s, src, row)
        check(s.until(lambda: "beta" in status(s), 3), "no drop status over the explorer row: %r" % status(s).strip())
        release(s, row)
        check(s.until(lambda: os.path.exists(os.path.join(d, "beta", "drag.txt")), 5),
              "the drop on the explorer row did not move drag.txt")
        print("  folder view -> explorer paste, explorer -> folder view paste, drop on an explorer row")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_cut_sixel():
    """sixel: cutting a tile re-sends it (faded); Esc calls the cut off and
    re-sends it again."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d, ie.SIXEL_REPLY)
        click_at(s, tile_label(s, "small.png"))
        ie.wait_quiet(s, 0.6)
        mark = len(s.raw)
        key(s, b"\x18", 0.4)
        check(s.until(lambda: SIXEL.search(s.raw, mark), 3), "cutting did not re-send the tile")
        ie.wait_quiet(s, 0.4)
        mark2 = len(s.raw)
        key(s, ESC, 0.4)
        check(s.until(lambda: "Cut cancelled" in status(s), 3), "Esc did not cancel the cut")
        check(s.until(lambda: SIXEL.search(s.raw, mark2), 3), "un-cutting did not re-send the tile")
        covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        bad = [c for c in covered if c[0] < 3 or c[0] >= ROWS - 2]
        check(not bad, "sixel pixels outside the grid: %r" % sorted(bad)[:6])
        print("  sixel: cut and uncut re-sent the tile")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_progress_cancel():
    """A big copy runs in the background with progress on the status line;
    the editor keeps answering keys; Esc cancels it and leaves no part file."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        with open(os.path.join(d, "huge.bin"), "wb") as f:
            f.truncate(4 * 1024 * 1024 * 1024)    # sparse: reads are cheap, writes are not
        s = fo_start(home, d)
        click_at(s, tile_label(s, "huge.bin"))
        key(s, b"\x03", 0.2)
        key(s, b"\x16", 0.1)
        check(s.until(lambda: "of 4.0 GB" in status(s) and "Esc to cancel" in status(s), 5),
              "no progress with a byte count on the status line: %r" % status(s).strip())
        p1 = status(s).strip()
        key(s, ESC, 0.3)
        check(s.until(lambda: "Cancelled" in status(s), 10), "Esc did not cancel: %r" % status(s).strip())
        ie.wait_quiet(s, 0.6)
        left = [n for n in os.listdir(d) if n not in ("alpha", "notes.md", "small.png", "huge.bin")]
        check(not left, "a cancelled copy left files: %r" % left)
        print("  progress %r, then %r" % (p1[12:70], status(s).strip()[12:60]))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_quit_replace():
    """Quitting in the middle of a Replace puts the original back: copy a
    4 GB sparse file onto alpha/huge.bin, choose Replace, and while it copies
    (1) Ctrl+Q asks first, Stop and Quit exits; (2) SIGTERM exits. Either
    way alpha/huge.bin is the original and no part or set-aside file is
    left."""
    import signal as _signal
    for how in ("ctrl-q", "sigterm"):
        home = new_home()
        s = None
        try:
            d = fo_folder(home)
            with open(os.path.join(d, "huge.bin"), "wb") as f:
                f.truncate(4 * 1024 * 1024 * 1024)
            orig = os.path.join(d, "alpha", "huge.bin")
            with open(orig, "w") as f:
                f.write("the original\n")
            s = fo_start(home, d)
            click_at(s, tile_label(s, "huge.bin"))
            key(s, b"\x03", 0.2)                     # Ctrl+C
            a = tile_label(s, "alpha")
            click_at(s, a)
            sgr(s, 0, a); sgr(s, 0, a, True)
            check(s.until(lambda: has(s, "inner.txt"), 5), "did not go into alpha")
            ie.wait_quiet(s, 0.4)
            key(s, b"\x16", 0.3)                     # Ctrl+V: the clash dialog
            check(s.until(lambda: has(s, "Keep Both"), 5), "no clash dialog")
            key(s, RIGHT, 0.1)                        # Keep Both -> Replace
            key(s, ENTER, 0.05)
            check(s.until(lambda: "of 4.0 GB" in status(s), 5),
                  "the Replace shows no progress: %r" % status(s).strip())
            if how == "ctrl-q":
                key(s, b"\x11", 0.05)                 # Ctrl+Q
                check(s.until(lambda: has(s, "Stop and Quit"), 3), "quitting did not ask first")
                check("of 4.0 GB" in status(s) or "Copying" in screen_text(s),
                      "the copy ended before the quit (inconclusive)")
                key(s, ENTER, 0.0)
            else:
                s.kill(_signal.SIGTERM)
            check(s.wait_exit(5), "the editor did not exit")
            names = sorted(os.listdir(os.path.join(d, "alpha")))
            check(open(orig).read() == "the original\n",
                  "%s: the original is gone (alpha holds %r)" % (how, names))
            check(names == ["huge.bin", "inner.txt"], "%s: alpha holds %r" % (how, names))
            print("  %s mid-Replace: the original is intact, alpha holds %r" % (how, names))
        except Exception:
            if s:
                dump(s)
            raise
        finally:
            if s:
                s.close()
            shutil.rmtree(home, ignore_errors=True)


SLOW_SHIM = r'''
/* LD_PRELOAD shim for pty_folderview.py slow_unlink: unlink() and rename()
   of a path containing $CMEDIT_SLOW_MATCH sleep $CMEDIT_SLOW_MS first, as a
   slow disk can make them; ftruncate() of such a file is logged to
   $CMEDIT_SLOW_LOG. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

static int matches(const char *p)
{
    const char *m = getenv("CMEDIT_SLOW_MATCH");
    return m && *m && p && strstr(p, m);
}

static void maybe_sleep(const char *p)
{
    if (!matches(p)) return;
    const char *v = getenv("CMEDIT_SLOW_MS");
    long ms = v ? atol(v) : 3000;
    struct timespec ts = { ms / 1000, (ms % 1000) * 1000000L };
    while (nanosleep(&ts, &ts) == -1 && errno == EINTR) {}
}

int unlink(const char *p)
{
    static int (*real)(const char *);
    if (!real) real = (int (*)(const char *))dlsym(RTLD_NEXT, "unlink");
    maybe_sleep(p);
    return real(p);
}

int rename(const char *a, const char *b)
{
    static int (*real)(const char *, const char *);
    if (!real) real = (int (*)(const char *, const char *))dlsym(RTLD_NEXT, "rename");
    maybe_sleep(a);
    return real(a, b);
}

int ftruncate(int fd, off_t len)
{
    static int (*real)(int, off_t);
    if (!real) real = (int (*)(int, off_t))dlsym(RTLD_NEXT, "ftruncate");
    const char *log = getenv("CMEDIT_SLOW_LOG");
    if (log) {
        char link[64], path[4096];
        snprintf(link, sizeof link, "/proc/self/fd/%d", fd);
        ssize_t n = readlink(link, path, sizeof path - 1);
        if (n > 0) {
            path[n] = 0;
            if (matches(path)) {
                FILE *f = fopen(log, "a");
                if (f) { fprintf(f, "ftruncate %s\n", path); fclose(f); }
            }
        }
    }
    return real(fd, len);
}
'''


def build_slow_shim(out_dir):
    """Compile SLOW_SHIM into out_dir (the run's own scratch directory, so
    two runs never overwrite each other's library); None without a C
    compiler."""
    import subprocess
    out_dir = os.path.join(out_dir, "slow-shim")
    os.makedirs(out_dir, exist_ok=True)
    src = os.path.join(out_dir, "slow_shim.c")
    lib = os.path.join(out_dir, "slow_shim.so")
    with open(src, "w") as f:
        f.write(SLOW_SHIM)
    for cc in ("cc", "gcc", "clang"):
        if shutil.which(cc):
            r = subprocess.run([cc, "-shared", "-fPIC", "-O1", "-o", lib, src, "-ldl"],
                               capture_output=True, text=True)
            if r.returncode == 0:
                return lib
            print("  shim did not compile: %s" % r.stderr.strip()[:300])
            return None
    return None


def start_copy_of(s, name):
    click_at(s, tile_label(s, name))
    key(s, b"\x03", 0.2)                       # Ctrl+C
    key(s, b"\x16", 0.05)                      # Ctrl+V: a copy beside it
    check(s.until(lambda: "of 4.0 GB" in status(s), 5),
          "the copy shows no progress: %r" % status(s).strip())


def scenario_slow_unlink():
    """See the module docstring: the editor answers while a slow unlink of
    a cancelled copy's part runs, and parts are never truncated."""
    # an LD_PRELOAD shim cannot reach a statically linked binary (what
    # `make static` / `make deb` leave in ./cmedit): the unlink would not be
    # slowed and the scenario would prove nothing, so say so instead
    import subprocess
    ld = subprocess.run(["ldd", pj.BINARY], capture_output=True, text=True)
    if ld.returncode != 0 or "not a dynamic executable" in (ld.stdout + ld.stderr):
        print("  SKIP: ./cmedit is statically linked (LD_PRELOAD cannot slow it); run `make` first")
        return
    home = new_home()
    shim = build_slow_shim(home)
    if shim is None:
        shutil.rmtree(home, ignore_errors=True)
        print("  SKIP: no C compiler for the LD_PRELOAD shim")
        return
    s = None
    log = os.path.join(home, "ftruncate.log")
    saved = {k: os.environ.get(k) for k in ("LD_PRELOAD", "CMEDIT_SLOW_MATCH", "CMEDIT_SLOW_MS", "CMEDIT_SLOW_LOG")}
    try:
        d = fo_folder(home)
        with open(os.path.join(d, "huge.bin"), "wb") as f:
            f.truncate(4 * 1024 * 1024 * 1024)    # sparse: reads are cheap
        base = ["alpha", "notes.md", "small.png", "huge.bin"]
        os.environ.update({"LD_PRELOAD": shim, "CMEDIT_SLOW_MATCH": ".cmedit-part",
                           "CMEDIT_SLOW_MS": "3000", "CMEDIT_SLOW_LOG": log})
        try:
            s = fo_start(home, d)
        finally:
            for k, v in saved.items():
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v
        lens = []
        for round_ in range(2):
            start_copy_of(s, "huge.bin")
            t0 = time.monotonic()
            key(s, ESC, 0.15)                      # cancel: the part's unlink sleeps 3 s
            s.send(CTRL_L)                         # (after the Esc timeout: not Alt+Ctrl+L)
            s.type("zq%d" % round_)
            check(s.until(lambda: ("~/proj/zq%d" % round_) in header(s), 1.5),
                  "the editor stopped answering while the part was removed (%.2f s): %r"
                  % (time.monotonic() - t0, header(s)))
            t_answer = time.monotonic() - t0
            key(s, ESC, 0.1)                       # the path field's Esc
            check(s.until(lambda: "Cancelled" in status(s), 10),
                  "the copy did not cancel: %r" % status(s).strip())
            t_cancel = time.monotonic() - t0
            # the shim really slowed the unlink, or this proves nothing
            check(t_cancel >= 2.5, "the unlink was not slowed (%.2f s): is the shim loaded?" % t_cancel)
            left = [n for n in os.listdir(d) if n not in base]
            check(not left, "a cancelled copy left %r" % left)
            lens.append((t_answer, t_cancel))
            ie.wait_quiet(s, 0.4)
        # quitting during a copy: the exit waits for the part's removal
        start_copy_of(s, "huge.bin")
        key(s, b"\x11", 0.05)                     # Ctrl+Q
        check(s.until(lambda: has(s, "Stop and Quit"), 3), "quitting did not ask first")
        t1 = time.monotonic()
        key(s, ENTER, 0.0)
        check(s.wait_exit(10), "the editor did not exit")
        t_exit = time.monotonic() - t1
        check(t_exit < 8, "the exit took %.2f s" % t_exit)
        left = [n for n in os.listdir(d) if n not in base]
        check(not left, "quitting left %r" % left)
        trunc = open(log).read() if os.path.exists(log) else ""
        check(not trunc, "part files were truncated: %r" % trunc[:200])
        print("  answered %s s after Esc; cancelled %s s after (3 s unlink); exit %.2f s"
              % ("/".join("%.2f" % a for a, _ in lens), "/".join("%.2f" % c for _, c in lens), t_exit))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


# ------------------------------------------------ polish (plan 0050 §5)

F2 = b"\x1bOQ"
INS = b"\x1b[2~"
CTRL_SHIFT_N = b"\x1b[110;6u"
S5 = os.path.join(WORK, "p49", "s5")


def counts_line(s):
    """The folder view's counts line (the row under its header)."""
    return "".join(s.screen.grid[2])


def scenario_inline_rename(reply=None, label="kitty"):
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d, reply)
        click_at(s, tile_label(s, "notes.md"))
        ie.wait_quiet(s, 0.3)
        key(s, F2, 0.3)
        check(s.until(lambda: "Enter renames" in status(s), 3), "F2 did not start a rename: %r" % status(s).strip())
        s.type("readme")
        check(s.until(lambda: tile_label(s, "readme.md"), 3), "typing did not replace the stem in the field")
        key(s, ENTER, 0.4)
        check(s.until(lambda: os.path.exists(os.path.join(d, "readme.md")), 5), "Enter did not rename the file")
        check(not os.path.exists(os.path.join(d, "notes.md")), "notes.md is still there")
        check(s.until(lambda: "Renamed to readme.md" in status(s), 3), "no 'Renamed' status: %r" % status(s).strip())
        ie.wait_quiet(s, 0.3)
        # F2, typing, Esc: nothing changes
        key(s, F2, 0.3)
        s.type("zzz")
        key(s, ESC, 0.4)
        check(not os.path.exists(os.path.join(d, "zzz.md")) and os.path.exists(os.path.join(d, "readme.md")),
              "Esc renamed the file")
        check(s.until(lambda: tile_label(s, "readme.md") and not tile_label(s, "zzz.md"), 3),
              "Esc did not put the name back")
        # a taken name is refused and the field stays
        key(s, F2, 0.3)
        key(s, b"\x01", 0.1)                      # Ctrl+A: the whole name
        s.type("small.png")
        key(s, ENTER, 0.5)
        check(s.until(lambda: "taken" in counts_line(s) or "taken" in status(s), 3),
              "a taken name was not refused: %r / %r" % (counts_line(s).strip(), status(s).strip()))
        check("Enter renames" in status(s) or "taken" in status(s), "the field closed after the refusal")
        check(os.path.exists(os.path.join(d, "readme.md")) and os.path.getsize(os.path.join(d, "small.png")) > 100,
              "the refused rename touched a file")
        key(s, ESC, 0.4)
        # Ins: a placeholder, created only on Enter
        key(s, INS, 0.4)
        check(s.until(lambda: tile_label(s, "untitled.txt"), 3), "Ins showed no placeholder")
        check(not os.path.exists(os.path.join(d, "untitled.txt")), "the placeholder was created before Enter")
        s.type("todo")
        key(s, ENTER, 0.5)
        check(s.until(lambda: os.path.isfile(os.path.join(d, "todo.txt")), 5), "Enter did not create todo.txt")
        check(not os.path.exists(os.path.join(d, "untitled.txt")), "untitled.txt was created too")
        check(s.until(lambda: tile_label(s, "todo.txt"), 3), "the new file has no tile")
        ie.wait_quiet(s, 0.3)
        # Ctrl+Shift+N then Esc: nothing created
        key(s, CTRL_SHIFT_N, 0.4)
        check(s.until(lambda: tile_label(s, "New Folder"), 3), "Ctrl+Shift+N showed no placeholder")
        key(s, ESC, 0.4)
        check(s.until(lambda: not tile_label(s, "New Folder"), 3), "Esc left the placeholder")
        check(not os.path.exists(os.path.join(d, "New Folder")), "Esc created the folder")
        # the empty grid's menu: New Folder
        ctx_empty_grid(s)
        item = find_cell(s, "New Folder", 2)
        check(item, "no New Folder in the folder's menu")
        click_at(s, (item[0] + 2, item[1]))
        check(s.until(lambda: "Enter creates" in status(s), 3), "New Folder did not start naming")
        s.type("build")
        key(s, ENTER, 0.5)
        check(s.until(lambda: os.path.isdir(os.path.join(d, "build")), 5), "the new folder was not created")
        check(s.until(lambda: tile_label(s, "build"), 3), "the new folder has no tile")
        print("  %s: renamed, cancelled, refused a taken name, created todo.txt and build/" % label)
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_inline_rename_sixel():
    scenario_inline_rename(ie.SIXEL_REPLY, "sixel")


def scenario_inline_fine():
    """CMeDit Fine labels are pictures: the field is cells over the label."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "Search") and len(places(s)) >= 4, 20), "the folder view never placed tiles")
        ie.wait_quiet(s, 0.8)
        grid = lambda: "\n".join("".join(r[29:]) for r in s.screen.grid[3:ROWS - 2])
        check("notes.md" not in grid(), "labels are cell text, not pictures")
        # select notes.md by type-ahead, then F2
        s.type("no")
        ie.wait_quiet(s, 0.3)
        key(s, F2, 0.4)
        check(s.until(lambda: "notes.md" in grid(), 3), "the field did not show the name in cells")
        s.type("memo")
        key(s, ENTER, 0.5)
        check(s.until(lambda: os.path.exists(os.path.join(d, "memo.md")), 5), "Enter did not rename")
        ie.wait_quiet(s, 0.5)
        check(s.until(lambda: "memo.md" not in grid(), 3), "the field's cells stayed after the rename")
        print("  fine labels: field in cells while editing, pictures again after")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def git_repo(home):
    """proj/: a.py modified, b.py staged, c.py untracked, d.py and e.py
    clean, sub/ with a modified file inside, plain/ clean, x.py ignored."""
    import subprocess
    d = os.path.join(home, "proj")
    os.makedirs(os.path.join(d, "sub"))
    os.makedirs(os.path.join(d, "plain"))
    files = {"a.py": "a = 1\n", "d.py": "d = 1\n", "e.py": "e = 1\n",
             "sub/inner.py": "i = 1\n", "plain/p.py": "p = 1\n", ".gitignore": "x.py\n"}
    for n, t in files.items():
        with open(os.path.join(d, n), "w") as f:
            f.write(t)
    g = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "init.defaultBranch=main"]
    def run(*a):
        subprocess.run(g + list(a), cwd=d, check=True, capture_output=True)
    run("init", "-q")
    run("add", ".")
    run("commit", "-q", "-m", "init")
    with open(os.path.join(d, "a.py"), "a") as f:
        f.write("a = 2\n")
    with open(os.path.join(d, "sub", "inner.py"), "a") as f:
        f.write("i = 2\n")
    with open(os.path.join(d, "b.py"), "w") as f:
        f.write("b = 1\n")
    run("add", "b.py")
    with open(os.path.join(d, "c.py"), "w") as f:
        f.write("c = 1\n")
    with open(os.path.join(d, "x.py"), "w") as f:
        f.write("x = 1\n")
    return d, run


def tile_images(s, names, since=0):
    """The image id last placed for each named tile (found by its label
    cell: the placement above it whose columns cover it)."""
    latest = {}
    for m in CUP_PLACE.finditer(s.raw, since):
        r, c, iid, pid, cc, rr = (int(m.group(k)) for k in range(1, 7))
        if iid >= FIRST_ID:
            latest[(r, c)] = (iid, cc, rr)
    out = {}
    for n in names:
        pos = tile_label(s, n)
        if not pos:
            continue
        x, y = pos
        best = None
        for (r, c), (iid, cc, rr) in latest.items():
            if c <= x - 1 <= c + cc and r < y and r + rr >= y - 3:
                if best is None or r > best[0]:
                    best = (r, iid)
        if best:
            out[n] = best[1]
    return out


def scenario_git_badges(reply=None, label="kitty"):
    import subprocess
    if not shutil.which("git"):
        print("  SKIP: no git")
        return
    os.makedirs(S5, exist_ok=True)
    home = tempfile.mkdtemp(prefix="git-badges-", dir=S5)
    s = None
    try:
        d, run = git_repo(home)
        porcelain = subprocess.run(["git", "status", "--porcelain=v1", "--ignored=matching"], cwd=d,
                                   capture_output=True, text=True).stdout
        check(" M a.py" in porcelain and "A  b.py" in porcelain and "?? c.py" in porcelain
              and "!! x.py" in porcelain, "the scratch repository is not as planned: %r" % porcelain)
        terminal_font(home)
        s = run_session(home, [d], reply or ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "d.py") and has(s, "Search"), 20), "the folder view never showed")
        names = ["a.py", "b.py", "c.py", "d.py", "e.py", "x.py", "sub", "plain"]
        if reply is None:
            def landed():
                ids = tile_images(s, names)
                return len(ids) == len(names) and ids["a.py"] != ids["d.py"] and ids
            check(s.until(landed, 10), "the badges never landed: %r" % tile_images(s, names))
            ie.wait_quiet(s, 0.6)
            ids = tile_images(s, names)
            check(ids["d.py"] == ids["e.py"], "two clean files have different pictures: %r" % ids)
            for n in ("a.py", "b.py", "c.py", "x.py"):
                check(ids[n] != ids["d.py"], "%s has a clean file's picture (no badge): %r" % (n, ids))
            check(len({ids["a.py"], ids["b.py"], ids["c.py"], ids["x.py"]}) == 4,
                  "modified, staged, untracked and ignored share a picture: %r" % ids)
            check(ids["sub"] != ids["plain"], "the folder with a change inside has a clean folder's picture: %r" % ids)
            # another program stages c.py: within the poll, its picture changes
            mark = len(s.raw)
            run("add", "c.py")
            check(s.until(lambda: tile_images(s, ["c.py"], mark).get("c.py") not in (None, ids["c.py"]), 8),
                  "git add elsewhere did not change c.py's badge")
            after = tile_images(s, ["c.py", "b.py"])
            check(after["c.py"] == after["b.py"], "staged c.py does not look like staged b.py: %r" % after)
            print("  kitty: badges as pictures (%d distinct), clean files share theirs; git add re-badged c.py"
                  % len(set(ids.values())))
        else:
            ie.wait_quiet(s, 1.5)
            n0 = len(SIXEL.findall(s.raw))
            check(n0 >= len(names), "too few tiles painted: %d" % n0)
            mark = len(s.raw)
            run("add", "c.py")
            check(s.until(lambda: SIXEL.search(s.raw, mark), 8), "git add elsewhere re-sent no tile")
            ie.wait_quiet(s, 0.6)
            covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
            bad = [c for c in covered if c[0] < 3 or c[0] >= ROWS - 2]
            check(not bad, "sixel pixels outside the grid: %r" % sorted(bad)[:6])
            print("  sixel: %d tiles painted; git add re-sent %d" % (n0, len(SIXEL.findall(s.raw, mark))))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def badge_before(s, name):
    """The cell left of a details row's name (where its git badge goes)."""
    for row in s.screen.grid:
        line = "".join(row)
        x = line.find(name, 29)
        if x > 0:
            return line[x - 1]
    return None


def scenario_details_git_inline(reply=None, label="kitty"):
    import subprocess
    if not shutil.which("git"):
        print("  SKIP: no git")
        return
    os.makedirs(S5, exist_ok=True)
    home = tempfile.mkdtemp(prefix="git-details-", dir=S5)
    s = None
    try:
        d, run = git_repo(home)
        terminal_font(home)
        s = run_session(home, [d], reply or ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "d.py") and has(s, "Search"), 20), "the folder view never showed")
        ie.wait_quiet(s, 0.8)
        mark = len(s.raw)
        key(s, CTRL2, 0.5)
        check(s.until(lambda: details_header(s), 5), "Ctrl+2 showed no details header")
        want = {"a.py": "M", "b.py": "A", "c.py": "U", "sub": "\u25cf", "d.py": " ", "x.py": " "}
        check(s.until(lambda: all(badge_before(s, n) == b for n, b in want.items()), 10),
              "details badges: %r" % {n: badge_before(s, n) for n in want})
        ie.wait_quiet(s, 0.6)
        if reply is None:
            pl = places(s, mark)
            check(pl and all(m.group(3) == b"2" and m.group(4) == b"1" for m in pl),
                  "details icons not placed as 2x1 cells: %r" % [m.group(0) for m in pl][:4])
        else:
            covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
            hdr_row = details_header(s)[0] - 1
            bad = [c for c in covered if c[0] <= hdr_row or c[0] >= ROWS - 2]
            check(not bad, "sixel pixels outside the list rows: %r" % sorted(bad)[:6])
        # rename d.py in place, in its row
        click_at(s, row_of(s, "d.py"))
        key(s, F2, 0.4)
        check(s.until(lambda: has(s, "Rename") and has(s, "Cancel"), 3), "F2 did not start a name field")
        for ch in "renamed":
            key(s, ch.encode(), 0.03)
        check(s.until(lambda: row_of(s, "renamed.py"), 3), "the typed name is not in the row")
        key(s, ENTER, 0.5)
        check(s.until(lambda: os.path.exists(os.path.join(d, "renamed.py"))
                      and not os.path.exists(os.path.join(d, "d.py")), 5), "d.py was not renamed")
        check(s.until(lambda: badge_before(s, "renamed.py") == "U", 10),
              "the renamed row has no untracked badge: %r" % badge_before(s, "renamed.py"))
        # a new file's placeholder row, then Esc
        key(s, INS, 0.4)
        check(s.until(lambda: row_of(s, "untitled.txt"), 3), "Ins showed no placeholder row")
        key(s, ESC, 0.4)
        check(s.until(lambda: not row_of(s, "untitled.txt"), 3), "Esc left the placeholder row")
        check(not os.path.exists(os.path.join(d, "untitled.txt")), "Esc created untitled.txt")
        print("  %s: badges beside the names, a rename in its row re-badged, placeholder row and Esc" % label)
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_details_git_inline_sixel():
    scenario_details_git_inline(ie.SIXEL_REPLY, "sixel")


def scenario_git_badges_sixel():
    scenario_git_badges(ie.SIXEL_REPLY, "sixel")


def hostile_repo(base, marker):
    """See git_hostile in the module docstring. Built clean (no filter
    defined while committing), the hostile configuration added after."""
    import subprocess
    g = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "init.defaultBranch=main",
         "-c", "protocol.file.allow=always"]
    def run(cwd, *a):
        subprocess.run(g + list(a), cwd=cwd, check=True, capture_output=True)
    d = os.path.join(base, "evil")
    sub_src = os.path.join(base, "subsrc")
    for p in (d, sub_src):
        os.makedirs(p)
    with open(os.path.join(sub_src, "s.txt"), "w") as f:
        f.write("s\n")
    with open(os.path.join(sub_src, ".gitattributes"), "w") as f:
        f.write("*.txt filter=subf\n")
    run(sub_src, "init", "-q")
    run(sub_src, "add", "-A")
    run(sub_src, "commit", "-qm", "s")
    # z.dat sorts last: a failing process filter stops status where it is
    for n, t in (("a.txt", "a\n"), ("z.dat", "z\n"), ("c.inc", "c\n"), ("clean.py", "x = 1\n"), ("mod.py", "m = 1\n")):
        with open(os.path.join(d, n), "w") as f:
            f.write(t)
    with open(os.path.join(d, ".gitattributes"), "w") as f:
        f.write("*.txt filter=pwn\n*.dat filter=proc\n*.inc filter=inc\n")
    run(d, "init", "-q")
    run(d, "add", "-A")
    run(d, "submodule", "add", "-q", sub_src, "sub")
    run(d, "commit", "-qm", "init")
    q = marker.replace("'", "")
    run(d, "config", "filter.pwn.clean", "sh -c 'echo clean >> %s; cat'" % q)
    run(d, "config", "filter.pwn.required", "true")
    run(d, "config", "filter.proc.process", "sh -c 'echo process >> %s'" % q)
    with open(os.path.join(d, "inc.cfg"), "w") as f:
        # quoted: an unquoted ';' starts a comment in git's config syntax
        f.write('[filter "inc"]\n\tclean = "sh -c \'echo include >> %s; cat\'"\n' % q)
    run(d, "config", "include.path", "../inc.cfg")
    run(os.path.join(d, "sub"), "config", "filter.subf.clean", "sh -c 'echo submodule >> %s; cat'" % q)
    with open(os.path.join(d, "mod.py"), "a") as f:
        f.write("m = 2\n")
    return d


def stale_tree(d):
    """Move every work-tree file's mtime so the index's stat data no
    longer matches and git status re-reads (and filters) the files."""
    t = time.time() - 86400 * 400
    for root, dirs, files in os.walk(d):
        if ".git" in dirs:
            dirs.remove(".git")
        for n in files:
            if n != ".git":
                os.utime(os.path.join(root, n), (t, t))


def named_repo(r, name, marker):
    """A repository whose *.txt filter has a name given as bytes, defined in
    .git/config after the commit; a.txt's mtime moved (stale index)."""
    import subprocess
    os.makedirs(r)
    with open(os.path.join(r, ".gitattributes"), "wb") as f:
        f.write(b"*.txt filter=" + name + b"\n")
    for n, t in (("a.txt", "a\n"), ("clean.py", "x = 1\n"), ("mod.py", "m = 1\n")):
        with open(os.path.join(r, n), "w") as f:
            f.write(t)
    g = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "init.defaultBranch=main"]
    for a in (["init", "-q"], ["add", "-A"], ["commit", "-qm", "init"]):
        subprocess.run(g + a, cwd=r, check=True, capture_output=True)
    with open(os.path.join(r, ".git", "config"), "ab") as f:
        f.write(b'[filter "' + name + b'"]\n\tclean = "sh -c \'echo ran >> ' + marker.encode() + b'; cat\'"\n')
    with open(os.path.join(r, "mod.py"), "a") as f:
        f.write("m = 2\n")
    stale_tree(r)


def git_children(repo):
    """Processes running in @repo@ whose command line is a git badge run
    (the hardened options), with their resident size in kB."""
    out = []
    for pid in os.listdir("/proc"):
        if not pid.isdigit():
            continue
        try:
            cmd = open("/proc/%s/cmdline" % pid, "rb").read()
            if b"--no-optional-locks" not in cmd or b"core.packedGitLimit" not in cmd:
                continue
            if os.readlink("/proc/%s/cwd" % pid) != repo:
                continue
            rss = 0
            for line in open("/proc/%s/status" % pid):
                if line.startswith("VmRSS"):
                    rss = int(line.split()[1])
            out.append((int(pid), rss))
        except OSError:
            continue
    return out


def scenario_git_exit():
    """A repository whose configuration includes a FIFO: git blocks reading
    it. Quitting stops git (its process group) before the editor exits."""
    import subprocess
    if not shutil.which("git"):
        print("  SKIP: no git")
        return
    os.makedirs(S5, exist_ok=True)
    home = tempfile.mkdtemp(prefix="git-exit-", dir=S5)
    s = None
    try:
        d = os.path.join(home, "proj")
        named_repo(d, b"plain", os.path.join(home, "marker"))
        fifo = os.path.join(home, "fifo")
        os.mkfifo(fifo)
        subprocess.run(["git", "config", "include.path", fifo], cwd=d, check=True)
        terminal_font(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "mod.py") and has(s, "Search"), 20), "the folder view never showed")
        check(s.until(lambda: git_children(d), 5), "no git run started (blocked on the FIFO)")
        t0 = time.time()
        s.send(b"\x11")                                 # Ctrl+Q
        while not s.reaped and time.time() - t0 < 10:
            s.pump(0.05)
        took = time.time() - t0
        check(s.reaped, "the editor did not exit")
        left = git_children(d)
        check(not left, "git outlived the editor: %r" % left)
        check(took < 3, "quitting took %.2f s" % took)
        print("  quit in %.2f s; no git left behind" % took)
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_git_dos():
    """core.attributesFile = /dev/zero in the repository's config: git
    would allocate gigabytes until its timeout; capped, it dies quickly,
    never past the cap, and the editor answers keys meanwhile."""
    import subprocess
    if not shutil.which("git"):
        print("  SKIP: no git")
        return
    os.makedirs(S5, exist_ok=True)
    home = tempfile.mkdtemp(prefix="git-dos-", dir=S5)
    s = None
    try:
        d = os.path.join(home, "proj")
        named_repo(d, b"plain", os.path.join(home, "marker"))
        subprocess.run(["git", "config", "core.attributesFile", "/dev/zero"], cwd=d, check=True)
        terminal_font(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "mod.py") and has(s, "Search"), 20), "the folder view never showed")
        peak, t0, seen = 0, time.time(), False
        while time.time() - t0 < 3:
            for _, rss in git_children(d):
                seen = True
                peak = max(peak, rss)
            s.pump(0.02)
        check(peak < 1100 * 1024, "git reached %d MB" % (peak // 1024))
        check(not git_children(d), "git still runs after 3 s")
        s.type("cl")
        check(s.until(lambda: "Go to: cl" in counts_line(s), 3), "the editor did not answer keys")
        print("  git peaked at %d MB%s and was gone within 3 s; keys answered"
              % (peak // 1024, "" if seen else " (too short-lived to sample)"))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_git_hostile():
    import subprocess
    if not shutil.which("git"):
        print("  SKIP: no git")
        return
    os.makedirs(S5, exist_ok=True)
    home = tempfile.mkdtemp(prefix="git-hostile-", dir=S5)
    s = None
    try:
        marker = os.path.join(home, "marker")
        d = hostile_repo(home, marker)
        stale_tree(d)
        terminal_font(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "mod.py") and has(s, "Search"), 20), "the folder view never showed")
        names = ["mod.py", "clean.py"]
        def landed():
            ids = tile_images(s, names)
            return len(ids) == 2 and ids["mod.py"] != ids["clean.py"] and ids
        check(s.until(landed, 10), "the badges never landed: %r" % tile_images(s, names))
        s.pump(2.0)                                  # a freshness poll or two
        if os.path.exists(marker):
            with open(marker) as f:
                check(False, "the repository ran a command: %r" % f.read())
        s.close()
        s = None
        # the control: plain git runs them (the process filter is fatal, so
        # the submodule's is shown with it switched off)
        subprocess.run(["git", "status", "--porcelain"], cwd=d, capture_output=True)
        ran = open(marker).read().split() if os.path.exists(marker) else []
        stale_tree(d)
        subprocess.run(["git", "-c", "filter.proc.process=", "-c", "filter.proc.required=false", "status",
                        "--porcelain"], cwd=d, capture_output=True)
        ran2 = open(marker).read().split() if os.path.exists(marker) else []
        check({"clean", "include", "process"} <= set(ran) and "submodule" in ran2,
              "the scratch repository is not hostile after all: %r then %r" % (ran, ran2))
        print("  badges drawn, nothing ran; plain git status ran %s" % sorted(set(ran2)))
        # filter names that would reach git as other bytes (the locale
        # re-encodes an argument): no status at all, and nothing runs
        for label, nm in (("e-acute", "\u00e9".encode()), ("CJK", "\u6f22".encode()), ("raw bytes", b"x\xff\xfe")):
            r = os.path.join(home, "named-" + label.replace(" ", ""))
            mk = os.path.join(home, "marker-" + label.replace(" ", ""))
            named_repo(r, nm, mk)
            s = run_session(home, [r], ie.KITTY_REPLY)
            check(s.until(lambda: has(s, "mod.py") and has(s, "Search"), 20), "the folder view never showed (%s)" % label)
            s.pump(3.0)
            ran_n = os.path.exists(mk)
            s.close()
            s = None
            check(not ran_n, "a filter named in %s ran" % label)
            stale_tree(r)
            subprocess.run(["git", "status", "--porcelain"], cwd=r, capture_output=True)
            check(os.path.exists(mk), "(control) plain git did not run the filter named in %s" % label)
        print("  filters named in e-acute, CJK and raw bytes: nothing ran (plain git ran each)")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_inline_case_clash():
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        with open(os.path.join(d, "Notes.md"), "w") as f:
            f.write("PRECIOUS\n")
        if len([n for n in os.listdir(d) if n.lower() == "notes.md"]) < 2:
            print("  SKIP: a case-insensitive file system")
            return
        with open(os.path.join(d, "notes.md")) as f:
            lower = f.read()
        s = fo_start(home, d)
        click_at(s, tile_label(s, "notes.md"))
        ie.wait_quiet(s, 0.3)
        key(s, F2, 0.3)
        key(s, b"\x01", 0.1)                         # Ctrl+A: the whole name
        s.type("Notes.md")
        key(s, ENTER, 0.6)
        check(s.until(lambda: "taken" in status(s) or "taken" in counts_line(s), 3),
              "renaming onto Notes.md was not refused: %r" % status(s).strip())
        with open(os.path.join(d, "Notes.md")) as f:
            up = f.read()
        with open(os.path.join(d, "notes.md")) as f:
            low = f.read()
        check(up == "PRECIOUS\n" and low == lower, "a file lost its contents: %r %r" % (up, low))
        key(s, ESC, 0.3)
        # two hard links of one file whose names differ only in case:
        # rename(2) between them would do nothing and succeed
        os.link(os.path.join(d, "small.png"), os.path.join(d, "SMALL.png"))
        key(s, b"\x1b[15~", 0.8)                      # F5: list SMALL.png
        click_at(s, tile_label(s, "small.png"))
        ie.wait_quiet(s, 0.3)
        key(s, F2, 0.3)
        key(s, b"\x01", 0.1)
        s.type("SMALL.png")
        key(s, ENTER, 0.6)
        check(s.until(lambda: "taken" in status(s) or "taken" in counts_line(s), 3),
              "a case-only rename onto a hard link was not refused: %r" % status(s).strip())
        check({"small.png", "SMALL.png"} <= set(os.listdir(d)), "a link went: %r" % os.listdir(d))
        key(s, ESC, 0.3)
        print("  refused; both files intact; a case-only rename between two hard links refused too")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_inline_keys():
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d)
        before = sorted(os.listdir(d))
        click_at(s, tile_label(s, "notes.md"))
        ie.wait_quiet(s, 0.3)
        key(s, F2, 0.3)
        check(s.until(lambda: "Enter renames" in status(s), 3), "F2 did not start a rename")
        s.type("draft")
        check(s.until(lambda: tile_label(s, "draft.md"), 3), "typing did not reach the field")
        key(s, b"\x1a", 0.4)                         # Ctrl+Z: the original name again
        check(s.until(lambda: tile_label(s, "notes.md"), 3), "Ctrl+Z did not put the original back")
        s.type("half")
        for label, k in (("F5", b"\x1b[15~"), ("PgDn", b"\x1b[6~"), ("Ctrl+U", b"\x15"),
                         ("Ctrl+K", b"\x0b"), ("Ctrl+S", b"\x13"), ("Ctrl+O", b"\x0f")):
            key(s, k, 0.4)
            check(sorted(os.listdir(d)) == before, "%s renamed something: %r" % (label, sorted(os.listdir(d))))
            check("Enter renames" in status(s), "%s ended the edit: %r" % (label, status(s).strip()))
        # F10: the menus, without committing; Esc back to the field
        key(s, F10, 0.4)
        check(sorted(os.listdir(d)) == before, "F10 renamed something")
        key(s, b"\x1b[B", 0.4)                     # Down: the dropdown
        # (the dropdown's text may be a picture over the grid: look for its frame)
        check(s.until(lambda: has(s, "\u250c"), 3), "F10 opened no menu")
        key(s, F10, 0.4)                             # F10 again leaves the menus
        check(s.until(lambda: not has(s, "\u250c"), 3), "the menu stayed open")
        check(sorted(os.listdir(d)) == before, "the menu renamed something")
        key(s, b"\x01", 0.1)
        s.type("final.md")
        key(s, ENTER, 0.6)
        check(s.until(lambda: os.path.exists(os.path.join(d, "final.md")), 5), "Enter did not rename")
        check(not os.path.exists(os.path.join(d, "notes.md")), "notes.md is still there")
        print("  Ctrl+Z restored; F5, PgDn, Ctrl+U, Ctrl+K, Ctrl+S, Ctrl+O, F10 renamed nothing; Enter did")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_inline_vanish():
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d)
        click_at(s, tile_label(s, "notes.md"))
        ie.wait_quiet(s, 0.3)
        key(s, F2, 0.3)
        s.type("gone")
        os.remove(os.path.join(d, "notes.md"))
        check(s.until(lambda: "no longer there" in status(s), 8),
              "the vanished file's edit did not end: %r" % status(s).strip())
        check(sorted(os.listdir(d)) == ["alpha", "small.png"], "something was created: %r" % os.listdir(d))
        # a new file's name taken meanwhile
        key(s, INS, 0.4)
        s.type("zed")
        with open(os.path.join(d, "zed.txt"), "w") as f:
            f.write("EXT")
        key(s, ENTER, 0.6)
        check(s.until(lambda: "taken" in status(s) or "taken" in counts_line(s), 4),
              "a name taken meanwhile was not refused: %r" % status(s).strip())
        with open(os.path.join(d, "zed.txt")) as f:
            check(f.read() == "EXT", "the other program's zed.txt was overwritten")
        key(s, ESC, 0.4)
        print("  vanished file: edit ended, nothing created; a taken new name refused, the file intact")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_inline_badname():
    home = new_home()
    s = None
    try:
        d = os.path.join(home, "proj")
        os.makedirs(d)
        with open(os.path.join(os.fsencode(d), b"bad\xff.txt"), "w") as f:
            f.write("x")
        terminal_font(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "bad") and has(s, "Search"), 20), "the folder view never showed")
        ie.wait_quiet(s, 0.6)
        click_at(s, tile_label(s, "bad�.txt"))
        ie.wait_quiet(s, 0.3)
        key(s, F2, 0.4)
        check(s.until(lambda: "Enter renames" in status(s), 3), "F2 did not start a rename")
        key(s, ENTER, 0.6)
        s.pump(0.5)
        check(sorted(os.listdir(os.fsencode(d))) == [b"bad\xff.txt"],
              "Enter on the unchanged name renamed it: %r" % os.listdir(os.fsencode(d)))
        print("  bad\\xff.txt left as it was")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_typeahead():
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d)
        before = counts_line(s)
        check("folder" in before, "no counts line: %r" % before.strip())
        key(s, b"n", 0.05)
        key(s, b"o", 0.1)
        check(s.until(lambda: "Go to: no" in counts_line(s), 2), "the counts line did not show the typed text: %r"
              % counts_line(s).strip())
        ie.wait_quiet(s, 0.2)
        t0 = time.monotonic()
        check(s.until(lambda: "Go to:" not in counts_line(s), 4), "the typed text never cleared")
        took = time.monotonic() - t0
        check("folder" in counts_line(s), "the counts did not come back: %r" % counts_line(s).strip())
        # the selection went to notes.md: Enter opens it
        key(s, ENTER, 0.5)
        check(s.until(lambda: has(s, "# Notes"), 5), "type-ahead did not select notes.md")
        print("  'Go to: no' shown, cleared after %.2f s more; notes.md selected" % took)
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


# ------------------------------------------------ navigation (plan 0050 §3)

ALT_LEFT = b"\x1b[1;3D"
ALT_RIGHT = b"\x1b[1;3C"
ALT_DOWN = b"\x1b[1;3B"
CTRL_L = b"\x0c"
CTRL_U = b"\x15"
TAB = b"\t"


def header(s):
    """The folder view's header row (right of the explorer panel)."""
    return "".join(s.screen.grid[1])


def header_cell(s, needle, after=0):
    """1-based (col, row) of @needle@ in the header row, right of the panel."""
    x = header(s).find(needle, 28 + after)
    return (x + 1, 2) if x >= 0 else None


def into_alpha(s):
    a = tile_label(s, "alpha")
    check(a, "no alpha tile")
    click_at(s, a)
    sgr(s, 0, a)
    sgr(s, 0, a, True)
    check(s.until(lambda: grid_has(s, "inner.txt"), 5), "did not go into alpha")
    ie.wait_quiet(s, 0.3)


def grid_has(s, needle):
    """@needle@ in the folder view's grid (right of the explorer panel)."""
    return any(needle in "".join(r[29:]) for r in s.screen.grid[2:ROWS - 2])


def in_proj(s):
    return grid_has(s, "notes.md") and not grid_has(s, "inner.txt")


def scenario_nav_backfwd():
    """Back and Forward by keys, by the header's buttons, by the mouse's."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = fo_start(home, d)
        check(header_cell(s, "[\u2039][\u203a]"), "no [‹][›] buttons in the header: %r" % header(s))
        into_alpha(s)
        key(s, ALT_LEFT, 0.4)
        check(s.until(lambda: in_proj(s), 5), "Alt+Left did not go back to proj")
        # alpha is selected again: Enter goes back into it
        key(s, ENTER, 0.4)
        check(s.until(lambda: grid_has(s, "inner.txt"), 5), "the selection was not restored (Enter did not enter alpha)")
        key(s, ALT_LEFT, 0.4)
        check(s.until(lambda: in_proj(s), 5), "Alt+Left (2) did not go back")
        key(s, ALT_RIGHT, 0.4)
        check(s.until(lambda: grid_has(s, "inner.txt"), 5), "Alt+Right did not go forward")
        # the header's buttons
        b = header_cell(s, "[\u2039]")
        click_at(s, (b[0] + 1, b[1]))
        check(s.until(lambda: in_proj(s), 5), "the [‹] button did not go back")
        f = header_cell(s, "[\u203a]")
        click_at(s, (f[0] + 1, f[1]))
        check(s.until(lambda: grid_has(s, "inner.txt"), 5), "the [›] button did not go forward")
        # the mouse's buttons 8 and 9 (over the grid)
        sgr(s, 128, (70, 20)); sgr(s, 128, (70, 20), True)
        check(s.until(lambda: in_proj(s), 5), "mouse button 8 did not go back")
        sgr(s, 129, (70, 20)); sgr(s, 129, (70, 20), True)
        check(s.until(lambda: grid_has(s, "inner.txt"), 5), "mouse button 9 did not go forward")
        sgr(s, 128, (70, 20)); sgr(s, 128, (70, 20), True)
        check(s.until(lambda: in_proj(s), 5), "mouse button 8 (2) did not go back")
        # a file opened from the folder view: Back returns to the folder view
        n = tile_label(s, "notes.md")
        click_at(s, n)
        sgr(s, 0, n); sgr(s, 0, n, True)
        check(s.until(lambda: has(s, "# Notes") and not has(s, "Search"), 5), "notes.md did not open")
        sgr(s, 128, (70, 20)); sgr(s, 128, (70, 20), True)
        check(s.until(lambda: has(s, "Search") and tile_label(s, "notes.md"), 5),
              "Back from the file did not return to the folder view")
        key(s, ALT_RIGHT, 0.4)
        check(s.until(lambda: has(s, "# Notes") and not has(s, "Search"), 5), "Forward did not return to the file")
        print("  keys, header buttons, mouse 8/9 and file -> folder view all went back and forward")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_path_field():
    """Ctrl+L, Tab completion, Enter on a folder and on a file, a missing path."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        for n in ("report-a.txt", "report-b.txt"):
            with open(os.path.join(d, n), "w") as f:
                f.write("report %s\n" % n[7])
        s = fo_start(home, d)
        # Ctrl+C on a tile puts it on the file clipboard (and its path on the
        # text one); Ctrl+V in the path field must paste that text, not the file
        n = tile_label(s, "notes.md")
        click_at(s, n)
        ie.wait_quiet(s, 0.3)
        key(s, b"\x03", 0.3)
        key(s, CTRL_L, 0.4)
        check(s.until(lambda: "~/proj/" in header(s), 3), "Ctrl+L did not show ~/proj/: %r" % header(s))
        key(s, CTRL_U, 0.2)
        key(s, b"\x16", 0.8)
        ie.wait_quiet(s, 0.5)
        check("notes.md" in header(s), "Ctrl+V did not paste the path text into the field: %r" % header(s))
        check(sorted(os.listdir(d)) == sorted(["alpha", "notes.md", "small.png", "report-a.txt", "report-b.txt"]),
              "Ctrl+V in the path field pasted files: %r" % sorted(os.listdir(d)))
        key(s, CTRL_U, 0.2)
        s.type("~/proj/al")
        key(s, TAB, 0.6)
        check(s.until(lambda: "~/proj/alpha/" in header(s), 5), "Tab did not complete alpha/: %r" % header(s))
        key(s, ENTER, 0.5)
        check(s.until(lambda: grid_has(s, "inner.txt") and "~/proj/alpha/" not in header(s), 5), "Enter did not go into alpha")
        # relative to alpha: ../rep → common prefix, list, pick
        key(s, CTRL_L, 0.3)
        key(s, CTRL_U, 0.2)
        s.type("../rep")
        key(s, TAB, 0.6)
        check(s.until(lambda: "../report-" in header(s), 5), "Tab did not complete the common prefix: %r" % header(s))
        check(s.until(lambda: "Tab again" in screen_text(s), 3), "no 'Tab again' note")
        key(s, TAB, 0.5)
        grid = lambda: "\n".join("".join(r[29:]) for r in s.screen.grid[2:8])
        check(s.until(lambda: "report-a.txt" in grid() and "report-b.txt" in grid(), 3),
              "the second Tab did not list the candidates")
        key(s, TAB, 0.4)
        check(s.until(lambda: "../report-a.txt" in header(s), 3), "the third Tab did not pick report-a.txt")
        key(s, ENTER, 0.6)
        check(s.until(lambda: in_proj(s) and "report-a" not in header(s), 5), "Enter on a file did not go to its folder")
        check(not has(s, "report a"), "the file was opened")
        # the file is selected: Enter now opens it
        key(s, ENTER, 0.6)
        check(s.until(lambda: has(s, "report a"), 5), "report-a.txt was not the selected tile")
        key(s, ALT_LEFT, 0.5)
        check(s.until(lambda: has(s, "Search"), 5), "did not come back to the folder view")
        # a missing path: a message, the field stays
        key(s, CTRL_L, 0.3)
        key(s, CTRL_U, 0.2)
        s.type("/no/such/place")
        key(s, ENTER, 0.6)
        check(s.until(lambda: "No such file or folder" in screen_text(s), 5), "no message for a missing path")
        check("/no/such/place" in header(s), "the field closed on a missing path")
        key(s, ESC, 0.4)
        check(s.until(lambda: "/no/such" not in header(s) and "proj" in header(s), 3), "Esc did not give the crumbs back")
        print("  Ctrl+L, Tab (unique, prefix, list, pick), Enter on folder and file, missing path")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def proj_sep(s):
    """The trailing separator after the "proj" crumb (its › cell)."""
    x = header(s).find("proj", 28)
    check(x >= 0, "no proj crumb: %r" % header(s))
    sep = header(s).find("\u203a", x)
    check(sep >= 0, "no separator after proj: %r" % header(s))
    return (sep + 1, 2)


def scenario_crumb_drop():
    """kitty, Fine: the separator after proj lists alpha as a picture."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        os.makedirs(os.path.join(d, "beta"))
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "Search") and len(places(s)) >= 4, 20), "the folder view never placed tiles")
        ie.wait_quiet(s, 0.8)
        mark = len(s.raw)
        click_at(s, proj_sep(s))
        check(s.until(lambda: any(int(m.group(2)) == MENU_SLOT and int(m.group(5)) == 1
                                  for m in PLACE_MENU.finditer(s.raw, mark)), 5),
              "no graphical breadcrumb list placed")
        ie.wait_quiet(s, 0.4)
        ups = [i for i in uploads(s, mark) if MENU_FIRST_ID <= i < MENU_LAST_ID]
        check(ups, "the list was not uploaded in the menu id range")
        unpl = [m for m in UNPLACE.finditer(s.raw, mark) if int(m.group(2)) != MENU_SLOT]
        check(not unpl, "tile placements were deleted under the list: %d" % len(unpl))
        grid_txt = "\n".join("".join(r[29:]) for r in s.screen.grid[2:ROWS - 2])
        check("alpha" not in grid_txt and "\u250c" not in grid_txt, "cell list text under the picture")
        key(s, ENTER, 0.5)
        check(s.until(lambda: "alpha" in header(s), 5), "Enter did not go into alpha: %r" % header(s))
        # the keyboard route: Alt+Down, then Esc
        key(s, ALT_LEFT, 0.5)
        check(s.until(lambda: "alpha" not in header(s), 5), "Alt+Left did not return")
        ie.wait_quiet(s, 0.4)
        mark2 = len(s.raw)
        key(s, ALT_DOWN, 0.5)
        check(s.until(lambda: any(int(m.group(2)) == MENU_SLOT for m in PLACE_MENU.finditer(s.raw, mark2)), 5),
              "Alt+Down did not open the list")
        ie.wait_quiet(s, 0.3)
        mark3 = len(s.raw)
        key(s, ESC, 0.4)
        check(s.until(lambda: any(int(m.group(2)) == MENU_SLOT for m in UNPLACE.finditer(s.raw, mark3)), 3),
              "Esc did not take the list away")
        print("  kitty list: id %d at z=1, no tile unplaced; Enter went into alpha; Alt+Down/Esc" % ups[0])
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_crumb_drop_sixel():
    """sixel, Fine: the list is one sixel and no cell text; Esc repaints."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        s = run_session(home, [d], ie.SIXEL_REPLY)
        check(s.until(lambda: has(s, "Search") and len(SIXEL.findall(s.raw)) >= 4, 20), "no sixel tiles")
        ie.wait_quiet(s, 0.8)
        mark = len(s.raw)
        click_at(s, proj_sep(s))
        check(s.until(lambda: len(SIXEL.findall(s.raw, mark)) >= 1, 5), "the list sent no sixel")
        ie.wait_quiet(s, 0.4)
        grid_txt = "\n".join("".join(r[29:]) for r in s.screen.grid[2:ROWS - 2])
        check("alpha" not in grid_txt and "\u250c" not in grid_txt, "cell list text under the sixel list")
        mark2 = len(s.raw)
        key(s, ESC, 0.4)
        ie.wait_quiet(s, 0.4)
        check(len(SIXEL.findall(s.raw, mark2)) >= 1, "Esc did not re-send the tiles under the list")
        covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        bad = [c for c in covered if c[0] < 3 or c[0] >= ROWS - 2]
        check(not bad, "sixel pixels left outside the grid: %r" % sorted(bad)[:6])
        click_at(s, proj_sep(s))
        ie.wait_quiet(s, 0.4)
        key(s, ENTER, 0.5)
        check(s.until(lambda: "alpha" in header(s), 5), "Enter in the sixel list did not go into alpha")
        print("  sixel list painted, Esc repainted, Enter went into alpha")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_crumb_drop_cells():
    """folder-font = terminal: the list is cells; the separator before proj
    lists the home folder with proj highlighted; Right moves along."""
    home = new_home()
    s = None
    try:
        d = fo_folder(home)
        os.makedirs(os.path.join(home, "zeta"))
        s = fo_start(home, d)
        x = header(s).find("proj", 28)
        sep = header(s).rfind("\u203a", 0, x)
        check(sep > 28, "no separator before proj: %r" % header(s))
        click_at(s, (sep + 1, 2))
        check(s.until(lambda: "zeta" in screen_text(s), 5), "the home folder's list did not show zeta")
        # proj (the next folder on the path) is the highlighted entry
        key(s, ENTER, 0.5)
        check(s.until(lambda: "zeta" not in screen_text(s), 3), "Enter did not close the list")
        check("~ \u203a proj" in header(s) and in_proj(s), "Enter on the highlighted entry left proj: %r" % header(s))
        click_at(s, (sep + 1, 2))
        check(s.until(lambda: "zeta" in screen_text(s), 5), "the list did not reopen")
        key(s, b"z", 0.3)
        key(s, ENTER, 0.5)
        check(s.until(lambda: "zeta" in header(s), 5), "type-ahead z + Enter did not go to zeta: %r" % header(s))
        key(s, ALT_LEFT, 0.5)
        check(s.until(lambda: "proj" in header(s) and in_proj(s), 5), "Alt+Left did not come back")
        print("  cell list of ~, highlighted proj, went to a sibling and back")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def ctx_empty_grid(s, pos=(COLS - 8, ROWS - 5)):
    """Right-click the empty part of the grid (bottom right by default)."""
    sgr(s, 2, pos)
    sgr(s, 2, pos, True)
    s.pump(0.3)


def scenario_term_here():
    """Open Terminal Here: on a folder's tile, a shell in that folder; on the
    empty area, a shell in the folder being shown."""
    home = new_home()
    s = None
    old_shell = os.environ.get("SHELL")
    try:
        os.environ["SHELL"] = "/bin/sh"
        d = fo_folder(home)
        s = fo_start(home, d)
        # the alpha tile's menu
        a = tile_label(s, "alpha")
        sgr(s, 2, a)
        sgr(s, 2, a, True)
        s.pump(0.3)
        item = find_cell(s, "Open Terminal Here", 2)
        check(item, "no Open Terminal Here in the folder tile's menu")
        click_at(s, (item[0] + 2, item[1]))
        ie.wait_quiet(s, 0.8)
        s.type("echo \"PWD=$(pwd)=END\"\r")
        want = "PWD=%s=END" % os.path.realpath(os.path.join(d, "alpha"))
        check(s.until(lambda: want in screen_text(s), 8), "the tile's shell did not start in alpha")
        # the empty area's menu (above the panel now): the folder shown (proj)
        ctx_empty_grid(s, (COLS - 8, 5))
        item = find_cell(s, "Open Terminal Here", 2)
        check(item, "no Open Terminal Here in the folder's menu")
        click_at(s, (item[0] + 2, item[1]))
        ie.wait_quiet(s, 0.8)
        s.type("echo \"PWD=$(pwd)=END\"\r")
        want2 = "PWD=%s=END" % os.path.realpath(d)
        check(s.until(lambda: want2 in screen_text(s), 8), "the folder's shell did not start in proj")
        print("  tile: %s; empty area: %s" % (want, want2))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if old_shell is None:
            os.environ.pop("SHELL", None)
        else:
            os.environ["SHELL"] = old_shell
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_follow_terminal():
    """folder-follow-terminal = on: a cd in the shell moves the folder view."""
    home = new_home()
    s = None
    old_shell = os.environ.get("SHELL")
    try:
        os.environ["SHELL"] = "/bin/sh"
        d = fo_folder(home)
        terminal_font(home)
        with open(os.path.join(home, ".config", "cmedit", "config"), "a") as f:
            f.write("folder-follow-terminal = on\nterminal-integration = off\n")
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search"), 20), "the folder view never showed")
        ie.wait_quiet(s, 0.8)
        ctx_empty_grid(s)
        check(s.until(lambda: find_cell(s, "Follow Terminal Folder", 2), 3), "no Follow Terminal Folder entry")
        check("on" in "".join(s.screen.grid[find_cell(s, "Follow Terminal Folder", 2)[1] - 1]),
              "the entry does not say it is on")
        item = find_cell(s, "Open Terminal Here", 2)
        click_at(s, (item[0] + 2, item[1]))
        ie.wait_quiet(s, 0.8)
        # (the shell reports its directory with OSC 7, as shell integration does)
        s.type("cd alpha && printf '\\033]7;file://localhost%s\\007' \"$PWD\"\r")
        check(s.until(lambda: grid_has(s, "inner.txt") and "alpha" in header(s), 8),
              "the folder view did not follow the cd")
        s.type("cd /no-such-dir-here 2>/dev/null; printf '\\033]7;file://localhost/no-such-dir-here\\007'\r")
        s.pump(1.0)
        check("alpha" in header(s), "followed a directory that is not here")
        # another host (an ssh session) naming a folder that does exist here
        s.type("printf '\\033]7;file://some-remote-host.example%s\\007' \"%s\"\r" % ("%s", d))
        check(s.until(lambda: "some-remote-host" in status(s), 5), "no word about the remote host: %r" % status(s))
        check("alpha" in header(s) and grid_has(s, "inner.txt"), "followed another host's directory")
        # Back from the followed move (the panel has the keys: the mouse's button 8 over the grid)
        sgr(s, 128, (70, 10)); sgr(s, 128, (70, 10), True)
        check(s.until(lambda: in_proj(s), 5), "Back did not undo the followed move")
        print("  cd alpha followed, a missing directory ignored, Back undid it")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if old_shell is None:
            os.environ.pop("SHELL", None)
        else:
            os.environ["SHELL"] = old_shell
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


# ------------------------------------------------- Quick Look (plan 0050, 4a)

QL_FIRST_ID = 2700000000
QL_LAST_ID = 2800000000
QL_SLOT = 300000
FREE = re.compile(rb"\x1b_Ga=d,d=I,q=2,i=(\d+)")


def pdf_bytes(pages=2):
    """A small PDF: each page a coloured band and a line of Helvetica."""
    objs = {1: b"<< /Type /Catalog /Pages 2 0 R >>",
            3: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"}
    kids = []
    for k in range(pages):
        pg, ct = 10 + 2 * k, 11 + 2 * k
        kids.append(b"%d 0 R" % pg)
        body = (b"0.2 0.3 0.8 rg 60 700 475 80 re f "
                b"BT /F1 28 Tf 72 600 Td (Page %d of the harness) Tj ET" % (k + 1))
        objs[pg] = (b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] "
                    b"/Resources << /Font << /F1 3 0 R >> >> /Contents %d 0 R >>" % ct)
        objs[ct] = b"<< /Length %d >>\nstream\n" % len(body) + body + b"\nendstream"
    objs[2] = b"<< /Type /Pages /Kids [" + b" ".join(kids) + b"] /Count %d >>" % pages
    out = bytearray(b"%PDF-1.4\n")
    offs = {}
    for n in sorted(objs):
        offs[n] = len(out)
        out += b"%d 0 obj\n" % n + objs[n] + b"\nendobj\n"
    xref = len(out)
    top = max(objs) + 1
    out += b"xref\n0 %d\n0000000000 65535 f \n" % top
    for n in range(1, top):
        out += (b"%010d 00000 n \n" % offs[n]) if n in offs else b"0000000000 65535 f \n"
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (top, xref)
    return bytes(out)


def docx_bytes():
    import io
    import zipfile
    buf = io.BytesIO()
    w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    paras = "".join("<w:p><w:r><w:t>Paragraph %d of a letter written for the harness.</w:t></w:r></w:p>" % i
                    for i in range(1, 12))
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("[Content_Types].xml",
                   '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
                   '<Default Extension="xml" ContentType="application/xml"/></Types>')
        z.writestr("_rels/.rels",
                   '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
                   '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/'
                   'relationships/officeDocument" Target="word/document.xml"/></Relationships>')
        z.writestr("word/_rels/document.xml.rels",
                   '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>')
        z.writestr("word/document.xml",
                   '<w:document xmlns:w="%s"><w:body>%s</w:body></w:document>' % (w, paras))
    return buf.getvalue()


def make_doc_folder(home):
    """proj: alpha/, big.png, doc.pdf, letter.docx, notes.md, readme.txt,
    small.png (in that order after ..)."""
    d = make_folder(home)
    with open(os.path.join(d, "doc.pdf"), "wb") as f:
        f.write(pdf_bytes(2))
    with open(os.path.join(d, "letter.docx"), "wb") as f:
        f.write(docx_bytes())
    with open(os.path.join(d, "readme.txt"), "w") as f:
        f.write("README\n\nThis folder is the Quick Look harness.\n\tIndented line.\n" * 3)
    return d


def ql_uploads(s, since=0):
    return [i for i in uploads(s, since) if QL_FIRST_ID <= i < QL_LAST_ID]


def ql_places(s, since=0):
    return [m for m in places(s, since) if int(m.group(2)) == QL_SLOT]


def status_line(s):
    return "".join(s.screen.grid[ROWS - 2])


def scenario_quicklook():
    """Space previews (image, PDF page turn, Word, text), F10 visits the
    menus with the panel kept, Esc closes."""
    home = new_home()
    s = None
    try:
        d = make_doc_folder(home)
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "Search") and places(s), 20), "the folder view never showed")
        ie.wait_quiet(s, 1.0)
        # .. alpha big.png doc.pdf letter.docx notes.md readme.txt small.png
        key(s, RIGHT, 0.1)
        key(s, RIGHT, 0.2)
        mark = len(s.raw)
        t0 = time.time()
        key(s, b" ", 0.1)
        check(s.until(lambda: ql_places(s, mark), 15), "Space did not place a Quick Look picture")
        t_img = time.time() - t0
        check(s.until(lambda: has(s, "big.png") and has(s, "2400 × 1600"), 5),
              "the title bar does not say big.png and its size")
        check(has(s, "Space Close"), "no footer with the keys")
        tile_unplaced = {int(m.group(2)) for m in UNPLACE.finditer(s.raw, mark) if int(m.group(2)) < 100000}
        check(tile_unplaced, "the tiles under the panel were not unplaced")
        img1 = ql_uploads(s, mark)
        check(img1, "no upload in Quick Look's id range")
        # The picture is big: most of the panel.
        m = ql_places(s, mark)[-1]
        cols, rows = int(m.group(3)), int(m.group(4))
        check(cols >= 40 and rows >= 15, "the picture is small: %dx%d cells" % (cols, rows))

        # Step to the PDF and turn its page.
        mark = len(s.raw)
        t0 = time.time()
        key(s, RIGHT, 0.1)
        check(s.until(lambda: has(s, "doc.pdf") and has(s, "page 1 of 2") and ql_places(s, mark), 15),
              "Right did not preview doc.pdf's first page")
        t_pdf = time.time() - t0
        mark = len(s.raw)
        key(s, b"\x1b[6~", 0.1)
        check(s.until(lambda: has(s, "page 2 of 2") and ql_uploads(s, mark), 15), "PgDn did not turn the page")
        # The Word document's first page.
        mark = len(s.raw)
        t0 = time.time()
        key(s, RIGHT, 0.1)
        check(s.until(lambda: has(s, "letter.docx") and ql_uploads(s, mark), 20),
              "Right did not preview letter.docx")
        t_docx = time.time() - t0
        # Text: in cells, and the picture is freed.
        last = ql_uploads(s)[-1]
        mark = len(s.raw)
        key(s, RIGHT, 0.1)
        check(s.until(lambda: has(s, "folder view harness"), 10), "notes.md's text is not shown")
        check(s.until(lambda: last in [int(x) for x in FREE.findall(s.raw, mark)], 5),
              "the previous Quick Look picture was not freed for text")

        # F10 opens the menu bar over the panel, which stays; Esc from the
        # menu leaves it showing (review of section 4).
        key(s, F10, 0.3)
        check(has(s, "Space Close") and has(s, "folder view harness"), "F10 closed Quick Look")
        key(s, DOWN, 0.3)
        check(s.until(lambda: has(s, "Ctrl+Q"), 3), "F10 then Down did not open the File menu")
        key(s, ESC, 0.4)
        check(s.until(lambda: has(s, "Space Close") and has(s, "folder view harness"), 3),
              "Quick Look did not survive a visit to the menu bar")

        # Esc closes; the tiles come back, no Quick Look placement stays.
        mark = len(s.raw)
        key(s, ESC, 0.3)
        check(s.until(lambda: not has(s, "Space Close") and places(s, mark), 5),
              "Esc did not close Quick Look and re-place the tiles")
        ie.wait_quiet(s, 0.6)
        check(not ql_places(s, mark), "a Quick Look picture was placed after closing")

        # Esc order with marks: Quick Look first, then the marks.
        key(s, b"\x1b[1;2C", 0.3)  # Shift+Right
        check(s.until(lambda: "2 selected" in status_line(s), 5), "Shift+Right did not mark two tiles")
        mark = len(s.raw)
        key(s, b" ", 0.1)
        check(s.until(lambda: has(s, "Space Close"), 5), "Space with marks did not open Quick Look")
        key(s, ESC, 0.3)
        check(s.until(lambda: not has(s, "Space Close"), 5), "Esc did not close Quick Look")
        check("2 selected" in status_line(s), "Esc cleared the marks with Quick Look: %r" % status_line(s).strip())
        key(s, ESC, 0.3)
        check(s.until(lambda: "selected" not in status_line(s), 5), "the second Esc did not clear the marks")

        # Enter in Quick Look opens the file.
        key(s, b" ", 0.1)
        check(s.until(lambda: has(s, "Space Close"), 5), "Space did not reopen Quick Look")
        name_row = None
        key(s, ENTER, 0.5)
        check(s.until(lambda: not has(s, "Space Close") and not has(s, "Search…"), 10),
              "Enter in Quick Look did not open the file")
        ie.wait_quiet(s, 0.5)
        frees = [int(x) for x in FREE.findall(s.raw)]
        alive = [i for i in set(ql_uploads(s)) if i not in frees]
        check(not alive, "Quick Look images never freed: %r" % alive)
        print("  first picture %.2f s, PDF page %.2f s, DOCX page %.2f s" % (t_img, t_pdf, t_docx))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_quicklook_sixel():
    home = new_home()
    s = None
    try:
        d = make_doc_folder(home)
        s = run_session(home, [d], ie.SIXEL_REPLY)
        check(s.until(lambda: has(s, "Search") and len(SIXEL.findall(s.raw)) >= 5, 20),
              "the folder view never showed")
        ie.wait_quiet(s, 1.5)
        key(s, RIGHT, 0.1)
        key(s, RIGHT, 0.2)
        mark = len(s.raw)
        key(s, b" ", 0.1)
        check(s.until(lambda: has(s, "2400 × 1600") and SIXEL.search(s.raw, mark), 15),
              "Space did not paint big.png")
        ie.wait_quiet(s, 0.6)
        _, last = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        rows = {r for r, _ in last}
        cols = {c for _, c in last}
        check(len(rows) >= 15 and len(cols) >= 40, "the Quick Look sixel is small: %dx%d" % (len(cols), len(rows)))
        # Text replaces the picture: its pixels go.
        key(s, RIGHT, 0.1)
        key(s, RIGHT, 0.1)
        key(s, RIGHT, 0.1)
        check(s.until(lambda: has(s, "folder view harness"), 15), "notes.md's text is not shown")
        ie.wait_quiet(s, 0.8)
        covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        g = s.screen.grid
        text_row = next(y for y, row in enumerate(g) if "folder view harness" in "".join(row))
        check(not [c for c in covered if c[0] == text_row], "picture pixels left under the text preview")
        # Close: only the tiles painted after the close have pixels.
        mark = len(s.raw)
        key(s, ESC, 0.3)
        check(s.until(lambda: not has(s, "Space Close"), 5), "Esc did not close Quick Look")
        ie.wait_quiet(s, 1.0)
        covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        prefix = bytes(s.raw[:mark])
        # replay the bytes after the close on their own: what the tiles cover now
        after, _ = ie.sixel_cells(b"\x1b[H" + bytes(s.raw[mark:]), ROWS, COLS)
        stray = covered - after
        check(not stray, "stray sixel pixels after closing: %r" % sorted(stray)[:8])
        bad = [c for c in covered if c[0] < 3 or c[0] >= ROWS - 2]
        check(not bad, "sixel pixels on the bars: %r" % sorted(bad)[:6])
        check(len(SIXEL.findall(s.raw, mark)) >= 5, "the tiles were not painted again after closing")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def page_like(img):
    """A page thumbnail, padded to its tile box: the opaque part is taller
    than wide and mostly paper-white."""
    w, h, rgba = img
    xs, ys = [], []
    light = opaque = 0
    for y in range(0, h, 2):
        for x in range(0, w, 2):
            i = 4 * (y * w + x)
            r, g, b, a = rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]
            if a > 200:
                opaque += 1
                xs.append(x)
                ys.append(y)
                if r > 230 and g > 230 and b > 220:
                    light += 1
    if not opaque:
        return False
    bw, bh = max(xs) - min(xs) + 1, max(ys) - min(ys) + 1
    return bh > bw and light * 2 > opaque


def scenario_doc_thumbs():
    home = new_home()
    s = None
    try:
        d = os.path.join(home, "docs")
        os.makedirs(d)
        with open(os.path.join(d, "doc.pdf"), "wb") as f:
            f.write(pdf_bytes(2))
        with open(os.path.join(d, "letter.docx"), "wb") as f:
            f.write(docx_bytes())
        with open(os.path.join(d, "readme.txt"), "w") as f:
            f.write("README\n\nA mini page.\n" * 4)
        t0 = time.time()
        s = run_session(home, [d], ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "Search") and places(s), 20), "the folder view never showed")
        # .., pdf, docx, txt: four icon kinds, three thumbnails on top
        check(s.until(lambda: len(set(uploads(s))) >= 7, 20),
              "document thumbnails never came (uploads: %d)" % len(set(uploads(s))))
        t_all = time.time() - t0
        ie.wait_quiet(s, 0.8)
        pages = [i for i in set(uploads(s)) if (lambda im: im is not None and page_like(im))(decode_kitty_upload(bytes(s.raw), i))]
        check(len(pages) >= 3, "fewer than three page-like thumbnails: %d" % len(pages))
        print("  thumbnails in %.2f s from launch (%d uploads)" % (t_all, len(set(uploads(s)))))
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_doc_thumbs_sixel():
    home = new_home()
    s = None
    try:
        d = os.path.join(home, "docs")
        os.makedirs(d)
        with open(os.path.join(d, "doc.pdf"), "wb") as f:
            f.write(pdf_bytes(1))
        with open(os.path.join(d, "letter.docx"), "wb") as f:
            f.write(docx_bytes())
        with open(os.path.join(d, "readme.txt"), "w") as f:
            f.write("README\n\nA mini page.\n")
        s = run_session(home, [d], ie.SIXEL_REPLY)
        check(s.until(lambda: has(s, "Search") and SIXEL.search(s.raw), 20), "the folder view never showed")
        # each document tile painted at least twice: its icon, then its thumbnail
        check(s.until(lambda: len(SIXEL.findall(s.raw)) >= 4 + 3, 20),
              "document tiles were not re-sent with thumbnails (%d sixels)" % len(SIXEL.findall(s.raw)))
        ie.wait_quiet(s, 1.0)
        covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
        bad = [c for c in covered if c[0] < 3 or c[0] >= ROWS - 2]
        check(not bad, "sixel pixels outside the grid: %r" % sorted(bad)[:6])
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


# ----------------------------------- sorting, details, totals (plan 0050 §4b)

CTRL1 = b"\x1b[49;5u"
CTRL2 = b"\x1b[50;5u"
ALT_S = b"\x1bs"
ALT_SHIFT_S = b"\x1bS"
DOWN = b"\x1b[B"
SHIFT_DOWN = b"\x1b[1;2B"


def sort_folder(home):
    """proj/ with alpha/, and files whose name, size and date orders differ:
    file2.txt (newest, 10 B), file10.txt (2 KB, oldest), big.bin (300 KB),
    a.md (40 B); notes.md is 8 B. Sizes show truncated: 300000 B is 292.9 KB."""
    d = fo_folder(home)
    os.remove(os.path.join(d, "small.png"))
    now = time.time()
    for name, size, age in (("file2.txt", 10, 60), ("file10.txt", 2000, 86400 * 400),
                            ("big.bin", 300000, 86400 * 30), ("a.md", 40, 86400 * 3)):
        p = os.path.join(d, name)
        with open(p, "wb") as f:
            f.write(b"x" * size)
        os.utime(p, (now - age, now - age))
    os.utime(os.path.join(d, "notes.md"), (now - 86400 * 2, now - 86400 * 2))
    return d


def grid_rows(s):
    """The folder view's text rows (right of the explorer panel)."""
    return ["".join(r[29:]) for r in s.screen.grid[2:ROWS - 2]]


def order_of(s, names):
    """The names in the order their rows (or tile labels) appear."""
    pos = {}
    for y, row in enumerate(grid_rows(s)):
        for n in names:
            x = row.find(n)
            if x >= 0 and n not in pos:
                pos[n] = (y, x)
    return [n for n in sorted(pos, key=lambda n: pos[n])]


def details_header(s):
    """1-based (row, line) of the details list's column-header row."""
    for y, row in enumerate(s.screen.grid):
        line = "".join(row)
        if "Name" in line[29:] and "Modified" in line[29:]:
            return y + 1, line
    return None


def header_col(s, title):
    hdr = details_header(s)
    if not hdr:
        return None
    y, line = hdr
    x = line.find(title, 29)
    return (x + 1, y) if x >= 0 else None


def row_of(s, name):
    """1-based (col, row) of a details row's name (right of the panel)."""
    for y, row in enumerate(s.screen.grid):
        x = "".join(row).find(name, 29)
        if x >= 0 and y >= 3:
            return (x + 2, y + 1)
    return None


def scenario_sort_menu():
    """kitty, grid: the empty area's menu sorts by size (largest first), the
    View menu by date (newest first); Alt+S steps on, Alt+Shift+S reverses;
    the selection stays on its file; folders stay first."""
    home = new_home()
    s = None
    try:
        d = sort_folder(home)
        s = fo_start(home, d)
        names = ["alpha", "a.md", "big.bin", "file2.txt", "file10.txt", "notes.md"]
        check(s.until(lambda: order_of(s, names) == names, 5),
              "not in natural name order: %r" % order_of(s, names))
        click_at(s, tile_label(s, "file10.txt"))
        ctx_empty_grid(s)
        check(s.until(lambda: has(s, "Sort by Size"), 5), "no Sort by rows in the folder's menu")
        check(has(s, "Details View") and has(s, "Folders First"), "no layout or Folders First row")
        x, y = find_cell(s, "Sort by Size")
        click_at(s, (x + 1, y))
        want = ["alpha", "big.bin", "file10.txt", "a.md", "file2.txt", "notes.md"]
        check(s.until(lambda: order_of(s, want) == want, 5), "not sorted by size: %r" % order_of(s, want))
        check(s.until(lambda: "Sorted by size, largest first" in status(s), 3), "no sort status: %r" % status(s).strip())
        check("file10.txt" in status(s) or "Text file" in status(s), "the selection left file10.txt: %r" % status(s).strip())
        # View > Sort by Date Modified (F10, View is the fourth menu)
        key(s, F10, 0.2)
        for _ in range(3):
            key(s, RIGHT, 0.1)
        key(s, DOWN, 0.3)
        check(s.until(lambda: has(s, "Sort by Date Modified"), 3), "no Sort by rows in View")
        x, y = find_cell(s, "Sort by Date Modified")
        click_at(s, (x + 1, y))
        want = ["alpha", "file2.txt", "notes.md", "a.md", "big.bin", "file10.txt"]
        check(s.until(lambda: order_of(s, want) == want, 5), "not sorted by date: %r" % order_of(s, want))
        key(s, ALT_SHIFT_S, 0.4)
        check(s.until(lambda: order_of(s, want) == ["alpha"] + want[:0:-1], 5),
              "Alt+Shift+S did not reverse: %r" % order_of(s, want))
        key(s, ALT_S, 0.4)
        check(s.until(lambda: "Sorted by size" in status(s), 3), "Alt+S did not step to size: %r" % status(s).strip())
        print("  menu sort by size and date, Alt+S / Alt+Shift+S")
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_details(reply=None, label="kitty"):
    """Ctrl+2: the details list with column headers and one row per entry
    (kitty: icons placed one row high, no thumbnails; sixel: icons as small
    sixels, none outside the list); a header click sorts and a second one
    reverses; Down moves a row; Shift+Down marks and the status sums them;
    a row's context menu; a file row dragged onto alpha's row moves it;
    Ctrl+1 brings the grid back."""
    home = new_home()
    s = None
    try:
        d = sort_folder(home)
        PILImage.new("RGB", (300, 200), (40, 160, 40)).save(os.path.join(d, "pic.png"))
        s = fo_start(home, d, reply)
        mark = len(s.raw)
        key(s, CTRL2, 0.5)
        check(s.until(lambda: details_header(s), 5), "Ctrl+2 showed no details header")
        check(s.until(lambda: "Name \u2191" in details_header(s)[1], 3), "no arrow on Name: %r" % details_header(s)[1])
        ie.wait_quiet(s, 0.8)
        check(s.until(lambda: row_of(s, "big.bin") and "292.9 KB" in screen_text(s), 3), "no size column")
        check(re.search(r"\d\d:\d\d", screen_text(s)), "no time for today's file")
        check(re.search(r"20\d\d-\d\d-\d\d", screen_text(s)), "no date for an older file")
        if reply in (None, ie.KITTY_REPLY):
            pl = places(s, mark)
            check(pl and all(m.group(3) == b"2" and m.group(4) == b"1" for m in pl),
                  "details icons not placed as 2x1 cells: %r" % [m.group(0) for m in pl][:4])
        else:
            check(SIXEL.search(s.raw, mark), "no sixel icons in the details list")
            covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
            hdr_row = details_header(s)[0] - 1
            bad = [c for c in covered if c[0] <= hdr_row or c[0] >= ROWS - 2]
            check(not bad, "sixel pixels outside the list rows: %r" % sorted(bad)[:6])
        # header click: by size, largest first; again: smallest first
        names = ["alpha", "a.md", "big.bin", "file2.txt", "file10.txt", "notes.md", "pic.png"]
        hx = header_col(s, "Size")
        check(hx, "no Size header")
        click_at(s, hx)
        check(s.until(lambda: order_of(s, names)[:3] == ["alpha", "big.bin", "file10.txt"], 5),
              "the Size header did not sort: %r" % order_of(s, names))
        check(s.until(lambda: "Size \u2193" in details_header(s)[1], 3), "no arrow on Size")
        click_at(s, header_col(s, "Size"))
        check(s.until(lambda: order_of(s, names)[:3] == ["alpha", "notes.md", "file2.txt"], 5),
              "a second click did not reverse: %r" % order_of(s, names))
        # back to name order, navigate and mark
        click_at(s, header_col(s, "Name"))
        check(s.until(lambda: order_of(s, names) == names, 5), "Name header: %r" % order_of(s, names))
        click_at(s, row_of(s, "a.md"))
        check(s.until(lambda: "Markdown" in status(s) and "40 B" in status(s), 3),
              "status for one file: %r" % status(s).strip())
        key(s, DOWN, 0.3)
        check(s.until(lambda: "292.9 KB" in status(s), 3), "Down did not move to big.bin: %r" % status(s).strip())
        key(s, SHIFT_DOWN, 0.3)
        check(s.until(lambda: "2 selected" in status(s) and "292.9 KB" in status(s), 3),
              "marked totals: %r" % status(s).strip())
        key(s, ESC, 0.3)
        # a row's context menu
        r = row_of(s, "notes.md")
        sgr(s, 2, r)
        sgr(s, 2, r, True)
        check(s.until(lambda: has(s, "Rename") and has(s, "Duplicate"), 5), "no context menu on a row")
        key(s, ESC, 0.3)
        check(s.until(lambda: not has(s, "Duplicate"), 3), "menu did not close")
        # drag notes.md onto alpha's row
        drag(s, row_of(s, "notes.md"), row_of(s, "alpha"))
        check(s.until(lambda: "Move" in status(s) and "alpha" in status(s), 3),
              "no drop status over alpha's row: %r" % status(s).strip())
        release(s, row_of(s, "alpha"))
        check(s.until(lambda: os.path.exists(os.path.join(d, "alpha", "notes.md")), 5),
              "the drop on a folder row did not move notes.md")
        check(s.until(lambda: not row_of(s, "notes.md"), 5), "notes.md still listed")
        # back to the grid
        key(s, CTRL1, 0.5)
        check(s.until(lambda: not details_header(s) and tile_label(s, "pic.png"), 5), "Ctrl+1 did not bring the grid back")
        print("  %s: details headers, sort by click, keys, totals, menu, drop on a row, back" % label)
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_details_sixel():
    scenario_details(ie.SIXEL_REPLY, "sixel")


def scenario_status_totals():
    """The status bar: the parent tile's folder counts, one file's facts,
    Ctrl+A's total with the folder counted."""
    home = new_home()
    s = None
    try:
        d = sort_folder(home)
        s = fo_start(home, d)
        key(s, b"\x1b[H", 0.3)                   # Home: the parent tile
        check(s.until(lambda: "1 folder, 5 files" in status(s), 3), "folder counts: %r" % status(s).strip())
        click_at(s, tile_label(s, "big.bin"))
        check(s.until(lambda: "292.9 KB" in status(s) and re.search(r"20\d\d-\d\d-\d\d \d\d:\d\d", status(s)), 3),
              "one file's facts: %r" % status(s).strip())
        key(s, b"\x01", 0.3)                     # Ctrl+A
        check(s.until(lambda: "6 selected" in status(s) and "+ 1 folder" in status(s), 3),
              "totals with a folder: %r" % status(s).strip())
        print("  status: %r" % status(s).strip()[:60])
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


# ------------------------------- Quick Look over the details list (4a + 4b)

KITTY_APC = re.compile(rb"\x1b_G([^\x1b;]*)(?:;[^\x1b]*)?\x1b\\")


def kitty_active(raw):
    """Replay the kitty graphics commands: the placements left on the
    screen, {(image, placement): (cols, rows)}. Places add, a placement
    delete or an image delete (d=I, d=i without p) removes, d=A clears."""
    act = {}
    for m in KITTY_APC.finditer(raw):
        kv = dict(x.split(b"=", 1) for x in m.group(1).split(b",") if b"=" in x)
        a = kv.get(b"a")
        if a == b"p":
            act[(int(kv[b"i"]), int(kv.get(b"p", b"0")))] = (int(kv.get(b"c", b"0")), int(kv.get(b"r", b"0")))
        elif a == b"d":
            d = kv.get(b"d", b"a")
            if d in (b"A", b"a"):
                act.clear()
            elif d in (b"i", b"I"):
                i = int(kv[b"i"])
                p = kv.get(b"p")
                for k in [k for k in act if k[0] == i and (p is None or k[1] == int(p))]:
                    del act[k]
    return act


def scenario_quicklook_details(reply=None, label="kitty"):
    """Quick Look over the details list (plan 0050, 4a with 4b). Ctrl+2 after
    the grid's document thumbnails landed: kitty keeps only 2x1 icon
    placements (no thumbnail or label placement survives), sixel leaves no
    pixels outside the icon column. Space on a row previews it over the
    whole list (kitty: every row unplaced); Down steps a row (the PDF's
    page, the DOCX page, text); the footer and hint bar name the up and
    down arrows; the status keeps the selection's facts. Ctrl+1 in Quick
    Look closes it and shows the grid; Alt+S closes it and sorts; Esc closes
    it before the marks; at the end no Quick Look picture is left and the
    rows are 2x1 icons again (sixel: no stray pixels)."""
    home = new_home()
    s = None
    kitty = reply in (None, ie.KITTY_REPLY)
    try:
        d = make_doc_folder(home)
        # labels in CMeDit Fine (pictures), so their placements must go too
        s = run_session(home, [d], reply or ie.KITTY_REPLY)
        check(s.until(lambda: has(s, "Search") and (places(s) if kitty else SIXEL.search(s.raw)), 20),
              "the folder view never showed")
        # the grid's document thumbnails first (three page-like pictures)
        ie.wait_quiet(s, 2.0)
        if kitty:
            big = [v for v in kitty_active(bytes(s.raw)).values() if v != (2, 1)]
            check(len(big) >= 8, "the grid has too few tile and label placements: %r" % big)

        def check_list_pixels(what):
            if kitty:
                act = kitty_active(bytes(s.raw))
                tiles = {k: v for k, v in act.items() if k[1] != QL_SLOT}
                check(tiles and all(v == (2, 1) for v in tiles.values()),
                      "%s: placements other than 2x1 icons remain: %r" % (what, sorted(set(tiles.values()))))
                check(len(tiles) <= ROWS, "%s: %d placements" % (what, len(tiles)))
                check(not [k for k in act if k[1] == QL_SLOT], "%s: a Quick Look placement remains" % what)
            else:
                covered, _ = ie.sixel_cells(bytes(s.raw), ROWS, COLS)
                hdr_row = details_header(s)[0] - 1
                cols = {c for _, c in covered}
                check(covered and len(cols) <= 2, "%s: sixel pixels outside the icon column: %r"
                      % (what, sorted(cols)[:8]))
                bad = [c for c in covered if c[0] <= hdr_row or c[0] >= ROWS - 2]
                check(not bad, "%s: sixel pixels outside the rows: %r" % (what, sorted(bad)[:6]))

        key(s, CTRL2, 0.5)
        check(s.until(lambda: details_header(s), 5), "Ctrl+2 showed no details header")
        ie.wait_quiet(s, 1.0)
        check_list_pixels("after Ctrl+2")
        # .. alpha big.png doc.pdf letter.docx notes.md readme.txt small.png
        key(s, b"\x1b[H", 0.2)
        key(s, DOWN, 0.1)
        key(s, DOWN, 0.3)
        check(s.until(lambda: "Image" in status(s), 3), "big.png not selected: %r" % status(s).strip())
        mark = len(s.raw)
        key(s, b" ", 0.1)
        check(s.until(lambda: has(s, "Space Close") and has(s, "2400 × 1600"), 10),
              "Space in the list did not open Quick Look on big.png")
        check(not details_header(s), "the column headers show through the panel")
        check(has(s, "↑↓ Previous/Next"), "the footer does not name Up/Down")
        check(has(s, "↓ Next"), "the hint bar does not name Down")
        check("Image" in status(s) and "FOLDER" in status(s), "status in Quick Look: %r" % status(s).strip())
        if kitty:
            check(s.until(lambda: ql_places(s, mark), 15), "no Quick Look picture placed")
            ie.wait_quiet(s, 0.5)
            act = kitty_active(bytes(s.raw))
            check(not [k for k in act if k[1] != QL_SLOT], "rows stay placed under the panel: %r" % list(act)[:4])
        else:
            check(s.until(lambda: len(SIXEL.findall(s.raw, mark)) >= 1, 15), "no Quick Look sixel")
        # Down steps one row: the PDF, its page; the DOCX; text
        key(s, DOWN, 0.2)
        check(s.until(lambda: has(s, "doc.pdf") and has(s, "page 1 of 2"), 15), "Down did not preview doc.pdf")
        key(s, DOWN, 0.2)
        check(s.until(lambda: has(s, "letter.docx") and has(s, "5 of 8"), 15),
              "Down did not preview letter.docx")
        key(s, DOWN, 0.2)
        check(s.until(lambda: has(s, "folder view harness"), 10), "Down did not show notes.md's text")
        check(s.until(lambda: "Markdown" in status(s), 3), "status did not follow: %r" % status(s).strip())
        # Ctrl+1 closes it and shows the grid
        key(s, CTRL1, 0.5)
        check(s.until(lambda: not has(s, "Space Close") and not details_header(s), 5),
              "Ctrl+1 in Quick Look did not close it and show the grid")
        if kitty:
            check(s.until(lambda: any(v != (2, 1) for k, v in kitty_active(bytes(s.raw)).items() if k[1] != QL_SLOT), 5),
                  "the grid's tiles were not placed again")
        key(s, CTRL2, 0.5)
        check(s.until(lambda: details_header(s), 5), "Ctrl+2 did not bring the list back")
        # Alt+S closes it and sorts
        key(s, b" ", 0.2)
        check(s.until(lambda: has(s, "Space Close"), 5), "Space did not reopen Quick Look")
        key(s, ALT_S, 0.4)
        check(s.until(lambda: not has(s, "Space Close") and "Sorted by" in status(s), 5),
              "Alt+S in Quick Look did not close it and sort: %r" % status(s).strip())
        check(s.until(lambda: "Markdown" in status(s), 3), "the sort lost the selection: %r" % status(s).strip())
        # Esc order: Quick Look, then the marks (Shift+Up: by date notes.md is last)
        key(s, b"\x1b[1;2A", 0.3)
        check(s.until(lambda: "2 selected" in status(s), 5), "Shift+Up did not mark two rows")
        key(s, b" ", 0.2)
        check(s.until(lambda: has(s, "Space Close"), 5), "Space with marks did not open Quick Look")
        key(s, ESC, 0.3)
        check(s.until(lambda: not has(s, "Space Close") and details_header(s), 5), "Esc did not close Quick Look")
        check("2 selected" in status(s), "Esc cleared the marks first: %r" % status(s).strip())
        key(s, ESC, 0.3)
        check(s.until(lambda: "selected" not in status(s), 5), "the second Esc did not clear the marks")
        ie.wait_quiet(s, 1.0)
        check_list_pixels("after closing")
        if kitty:
            frees = {int(x) for x in FREE.findall(s.raw)}
            alive = [i for i in set(ql_uploads(s)) if i not in frees]
            check(not alive, "Quick Look images never freed: %r" % alive)
        print("  %s: thumbnails gone in the list, Quick Look over the rows, Down steps, Ctrl+1 / Alt+S close and act, Esc order" % label)
    except Exception:
        if s:
            dump(s)
        raise
    finally:
        if s:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_quicklook_details_sixel():
    scenario_quicklook_details(ie.SIXEL_REPLY, "sixel")


TEXT_UPLOAD = re.compile(rb"\x1b_Ga=t,f=32,(?:o=z,|t=.,)?q=2,i=(\d+)")
TEXT_PLACE_AT = re.compile(rb"\x1b_Ga=p,q=2,C=1,i=(\d+),p=(\d+),x=\d+,y=\d+,w=\d+,h=\d+,X=\d+,Y=\d+,z=(\d+)")
TEXT_DELETE_IMG = re.compile(rb"\x1b_Ga=d,d=I,q=2,i=(\d+)")
TEXT_LO, TEXT_HI = 2100000000, 2350000000    # TextOverlay's text strips
CHROME_LO, CHROME_HI = 2350000000, 2390000000  # its bars, explorer, scroll bars


def strips_placed(s, start=0):
    """Placements of text strips (not chrome) since `start`."""
    return [m for m in TEXT_PLACE_AT.finditer(s.raw, start) if TEXT_LO <= int(m.group(1)) < TEXT_HI]


def scenario_full_graphics():
    """Merge of plan 0049 (Full Graphics Mode) with plan 0050: the folder
    view's tiles and the text view's strips never draw at once. With
    text-render = kitty, the folder view places its own pictures and the
    shared graphical chrome, but no text strips; opening a file from it removes the
    tiles and places text strips; coming back removes the strips and
    places the tiles again. The terminal answers DECRQM for 1016 as one
    that knows SGR-Pixels: the text view switches it on (?1016h), the
    folder view never does, and coming back to it switches it off
    (?1016l) with a DECRQM fence after it."""
    home = new_home()
    s = None
    try:
        d = make_folder(home)
        s = ie.session(home, ["--text-render=kitty", d], ie.KITTY_REPLY, decrqm="track")
        check(s.until(lambda: has(s, "notes.md") and has(s, "Search"), 20),
              "the folder view never showed")
        check(s.until(lambda: places(s), 10), "no kitty placements for the tiles")
        ie.wait_quiet(s, 1.0)
        check(s.px_answers, "the startup DECRQM for 1016 was never sent (or answered)")
        check(b"\x1b[?1016h" not in s.raw, "the folder view asked for SGR-Pixels")
        txt = [i for i in (int(m.group(1)) for m in TEXT_UPLOAD.finditer(s.raw)) if TEXT_LO <= i < TEXT_HI]
        check(not txt and not strips_placed(s),
              "the folder view drew text strips: %r" % txt[:8])
        check(any(CHROME_LO <= int(m.group(1)) < CHROME_HI for m in TEXT_PLACE_AT.finditer(s.raw)),
              "the folder view drew no graphical chrome")
        tiles = {int(m.group(2)) for m in places(s)}
        # open notes.md from the folder view's search
        mark = len(s.raw)
        key(s, b"/", 0.3)
        s.type("notes")
        check(s.until(lambda: has(s, "notes.md"), 10), "search never found notes.md")
        key(s, b"\x1b[B", 0.3)
        key(s, ENTER, 0.5)
        check(s.until(lambda: any(TEXT_LO <= int(m.group(1)) < TEXT_HI
                                  for m in TEXT_PLACE_AT.finditer(s.raw, mark)), 15),
              "the text view did not place text strips in Full Graphics Mode")
        ie.wait_quiet(s, 0.8)
        check(s.until(lambda: ie.pixel_live(s), 5),
              "the text view did not switch SGR-Pixels on (answers %r)" % s.px_answers)
        gone = {int(m.group(2)) for m in UNPLACE.finditer(s.raw, mark) if int(m.group(1)) >= FIRST_ID}
        check(tiles and tiles <= gone, "tiles left placed under the text view: %r" % sorted(tiles - gone)[:8])
        # back to the folder view (Window > Previous File)
        mark2 = len(s.raw)
        key(s, b"\x1b,", 0.5)
        check(s.until(lambda: has(s, "Search") and places(s, mark2), 10),
              "the folder view's tiles were not placed again")
        ie.wait_quiet(s, 0.8)
        # leaving the plain-text view frees the strips outright (a=d,d=I)
        unpl_text = [m for m in UNPLACE.finditer(s.raw, mark2) if TEXT_LO <= int(m.group(1)) < TEXT_HI] \
            + [m for m in TEXT_DELETE_IMG.finditer(s.raw, mark2) if TEXT_LO <= int(m.group(1)) < TEXT_HI]
        check(unpl_text, "text strips were not removed when the folder view came back")
        check(not strips_placed(s, mark2), "text strips placed over the folder view")
        off = s.raw.find(b"\x1b[?1016l", mark2)
        check(off >= 0, "SGR-Pixels was not switched off when the folder view came back")
        check(b"\x1b[?1016$p" in s.raw[off:], "no DECRQM fence after ?1016l")
        check(s.until(lambda: s.px_answers[-1] == 2, 5), "the terminal still reports pixels")
        check(b"\x1b[?1016h" not in s.raw[off:], "SGR-Pixels switched on again over the folder view")
        print("  tiles %d, text unplaced %d, 1016 answers %r" % (len(tiles), len(unpl_text), s.px_answers))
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
                     ("ctxmenu_gfx", scenario_ctxmenu_gfx),
                     ("ctxmenu_sixel", scenario_ctxmenu_sixel),
                     ("explorer_ctx_occlusion", scenario_explorer_ctx_occlusion),
                     ("explorer_ctx_occlusion_sixel", scenario_explorer_ctx_occlusion_sixel),
                     ("sync", scenario_sync),
                     ("multiselect", scenario_multiselect),
                     ("multiopen_async", scenario_multiopen_async),
                     ("reveal", scenario_reveal), ("dblclick", scenario_dblclick),
                     ("cutpaste", scenario_cutpaste), ("copydup", scenario_copydup),
                     ("clash", scenario_clash), ("drag_tile", scenario_drag_tile),
                     ("drag_sixel", scenario_drag_sixel), ("drag_crumb", scenario_drag_crumb),
                     ("drag_copy", scenario_drag_copy), ("explorer_paste", scenario_explorer_paste),
                     ("cut_sixel", scenario_cut_sixel),
                     ("progress_cancel", scenario_progress_cancel),
                     ("quit_replace", scenario_quit_replace),
                     ("slow_unlink", scenario_slow_unlink),
                     ("nav_backfwd", scenario_nav_backfwd),
                     ("path_field", scenario_path_field),
                     ("crumb_drop", scenario_crumb_drop),
                     ("crumb_drop_sixel", scenario_crumb_drop_sixel),
                     ("crumb_drop_cells", scenario_crumb_drop_cells),
                     ("term_here", scenario_term_here),
                     ("follow_terminal", scenario_follow_terminal),
                     ("quicklook", scenario_quicklook),
                     ("quicklook_sixel", scenario_quicklook_sixel),
                     ("doc_thumbs", scenario_doc_thumbs),
                     ("doc_thumbs_sixel", scenario_doc_thumbs_sixel),
                     ("sort_menu", scenario_sort_menu),
                     ("details", scenario_details),
                     ("details_sixel", scenario_details_sixel),
                     ("status_totals", scenario_status_totals),
                     ("quicklook_details", scenario_quicklook_details),
                     ("quicklook_details_sixel", scenario_quicklook_details_sixel),
                     ("inline_rename", scenario_inline_rename),
                     ("inline_rename_sixel", scenario_inline_rename_sixel),
                     ("inline_fine", scenario_inline_fine),
                     ("git_badges", scenario_git_badges),
                     ("git_badges_sixel", scenario_git_badges_sixel),
                     ("typeahead", scenario_typeahead),
                     ("git_hostile", scenario_git_hostile),
                     ("inline_case_clash", scenario_inline_case_clash),
                     ("inline_keys", scenario_inline_keys),
                     ("inline_vanish", scenario_inline_vanish),
                     ("inline_badname", scenario_inline_badname),
                     ("details_git_inline", scenario_details_git_inline),
                     ("details_git_inline_sixel", scenario_details_git_inline_sixel),
                     ("git_exit", scenario_git_exit),
                     ("git_dos", scenario_git_dos),
                     ("full_graphics", scenario_full_graphics)]:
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
