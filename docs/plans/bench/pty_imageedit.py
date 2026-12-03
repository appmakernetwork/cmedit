#!/usr/bin/env python3
"""PTY verification of image edit mode (docs/architecture/images.md, "Editing
images"): drawing on a picture, and cropping and straightening it.

Drives the real ./cmedit binary over a pseudo-terminal (the VT emulator and
Session of pty_journal.py, the byte-keeping RawSession of pty_svg.py) and
checks:

  a. kitty: a fake kitty terminal (answers the kitty-graphics probe, the
     XTWINOPS cell size, DECRQM for SGR-Pixels mouse 1016, and DA1) opens a
     PNG; E shows the toolbar and switches 1016 on; a rectangle drag shows
     the drawing-in-progress layer (its own kitty images) and then lands in
     the picture; an arrow and a typed message follow; Ctrl+S asks before
     replacing the PNG, with the focus on Cancel (Enter keeps the file);
     two undos and Save As .png write the rectangle alone; two redos and
     Save As .jpg write all three; Ctrl+C puts a PNG of the picture on the
     clipboard (checked with xclip when DISPLAY is set); Esc leaves the mode
     and 1016 goes off; a new mark then makes Ctrl+Q ask, and Don't Save
     quits. Every written file is read back with Pillow (python3 -I) and its
     red pixels are compared with where the drags went.
  b. replace: Ctrl+S on an edited PNG, Replace (Tab from Cancel), writes
     the file in place; a second mark then saves without asking (the file is
     already the edited one); Save As onto an existing file asks first.
  c. sixel: a sixel terminal (DA1 with 4, XTWINOPS, no 1016) gets the mode
     with cell-precision drags; the drag in progress re-sends the picture
     with the shape burnt in, and the result saves.
  d. dumb: no capability replies (the portable floor): E only explains why,
     the Edit menu has no Edit Image entry, Copy is relabelled Copy Image, and
     Save As still writes a PNG copy of the picture.
  e. fence: the terminal answers DECRQM 1016 only when told to, so reports
     "in flight" around a switch can be sent: a cell report after ?1016h but
     before the reply is read as cells (a toolbar click picks its tool), a
     pixel report after ?1016l but before the reply as pixels (a click on
     the menu bar opens the menu); a menu or a dialog switches 1016 off
     while it is up and on again after.
  f. decrqm4: a terminal that answers "permanently reset" (4): 1016 is never
     switched on, and drawing works with cell reports.
  g. dragown: a drag released over the toolbar ends there (the button under
     it is not pressed); a drag that wanders into the explorer panel opens
     nothing and takes no focus.
  h. cancel: a large picture; Esc right after Replace stops the write and
     the file is never touched; the next save (Save As) is the one that
     lands, and the original stays as it was.
  i. crop: kitty. X shows the crop bar and draws the frame as the draft
     layer (never re-sending the picture); a frame is drawn, turned 3.2°
     with ] ] ] } } (the readout follows), and Enter cuts it on a job: the
     status names the new size, the picture is placed anew, and Save As
     writes a PNG of exactly that size whose red is the rectangle drawn
     before the crop, turned with it. Ctrl+Z gives back the whole picture
     with the rectangle (Save As: the source's size), Ctrl+Y the crop. An
     upright crop is a pixel-exact copy of its part of the picture (found
     by searching the source for the saved bytes). Esc drops a frame and
     stays in the mode; Ctrl+S with a frame up cuts it first, then asks.
  j. cropsix: the same on a sixel terminal: the frame is burnt into a
     re-sent picture, cell-precision drags, the cut saves at its size, and
     undo restores the source's pixels exactly. After each crop and undo no
     cell outside the newest picture still holds sixel pixels
     (sixel_ghosts: the old, larger picture and its shade must be painted
     over, since its blank cells are blank in both frames).
  k. croprot: kitty with SGR-Pixels. Hovering just outside a corner shows
     the hand (OSC 22 grab; nearer, the corner's resize arrow); a drag in
     a 5° arc about the centre turns the frame (the readout and status
     follow live, the pointer is "grabbing" throughout, the picture is
     never re-sent), and Alt+Ctrl+drag beside the frame turns it on in
     whole degrees. Applied and saved: the cut is the turned frame's
     inscribed size and the rectangle drawn before leans by the angle.
  l. cropmem: (not in the default run) VmHWM of crop + undo on the Van Gogh
     JPEG in the repository root, against the same session without them.

Scratch (throwaway HOMEs, the pictures) goes under ~/.cache/cmedit-work.
Needs Pillow; the clipboard check needs xclip and a DISPLAY (without them the
status message is checked instead).

    python3 docs/plans/bench/pty_imageedit.py [scenario...]
    PTY_IMAGEEDIT_KEEP=dir python3 docs/plans/bench/pty_imageedit.py kitty crop

Exit status is the number of failed scenarios.
"""

import io
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

from PIL import Image as PILImage

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_journal as pj  # noqa: E402
import pty_svg as ps  # noqa: E402

if os.environ.get("CMEDIT_BIN"):
    pj.BINARY = os.path.abspath(os.environ["CMEDIT_BIN"])

WORK = os.path.expanduser("~/.cache/cmedit-work")
ROWS, COLS = 40, 120
CELL = (8, 16)                       # TIOCSWINSZ / XTWINOPS pixels per cell
PIC_W, PIC_H = 480, 240

ESC = b"\x1b"
ENTER = b"\r"
TAB = b"\t"
CTRL_C = b"\x03"
CTRL_Q = b"\x11"
CTRL_S = b"\x13"
CTRL_Y = b"\x19"
CTRL_Z = b"\x1a"
CTRL_SHIFT_S = b"\x1b[115;6u"        # kitty keyboard protocol form
ALT_E = b"\x1be"

GFX_PROBE = b"\x1b_Gi=31"
# (DECRQM for 1016 is answered by the responder session() installs, at
# startup and after every switch, as a terminal that knows the mode does.)
KITTY_REPLY = (b"\x1b_Gi=31;OK\x1b\\" + b"\x1b[6;16;8t" + b"\x1b[?62;22c")
SIXEL_REPLY = b"\x1b[6;16;8t" + b"\x1b[?62;4;22c"
PIXEL_ON = b"\x1b[?1016h"
PIXEL_OFF = b"\x1b[?1016l"
PIXEL_QUERY = b"\x1b[?1016$p"
DECRQM_1016 = re.compile(rb"\x1b\[\?1016(h|l|\$p)")

PLACE = re.compile(rb"\x1b_Ga=T,f=32,i=1,q=2,s=(\d+),v=(\d+),c=(\d+),r=(\d+),m=(\d)")
MOVE = re.compile(rb"\x1b\[(\d+);(\d+)H")
DRAFT_UPLOAD = re.compile(rb"\x1b_Ga=t,f=32,q=2,i=9997\d")
SIXEL = re.compile(rb"\x1bP[0-9;]*q")

check = ps.check


# ---------------------------------------------------------------- sessions

def new_home():
    os.makedirs(WORK, exist_ok=True)
    return tempfile.mkdtemp(prefix="cmedit-imageedit-", dir=WORK)


def make_picture(path, fmt="PNG", size=(PIC_W, PIC_H)):
    """A white picture with a pale grey frame, so it is not a flat colour."""
    w, h = size
    im = PILImage.new("RGB", (w, h), (255, 255, 255))
    px = im.load()
    for x in range(w):
        for y in (0, 1, h - 2, h - 1):
            px[x, y] = (200, 200, 200)
    for y in range(h):
        for x in (0, 1, w - 2, w - 1):
            px[x, y] = (200, 200, 200)
    im.save(path, fmt)


LAST = [None]                        # the running session, for a failure's screen dump


def key(s, k, secs=0.15):
    """One key, then a pause: keys sent back to back can arrive in one read,
    which the input parser may take for a paste."""
    s.send(k)
    s.pump(secs)


def fence(s, st):
    """decrqm="manual": answer the oldest unanswered DECRQM for 1016 now."""
    check(s.px_pending > 0, "no DECRQM for 1016 to answer")
    s.px_pending -= 1
    s.px_answers.append(st)
    s.send(b"\x1b[?1016;%d$y" % st)


def answer_decrqm(s, fixed=None):
    """Make the fake terminal answer DECRQM for 1016 as one that knows the
    mode: 1 (set) after ?1016h, 2 (reset) after ?1016l. @fixed@ answers
    every query with that state instead (4: permanently reset). The editor
    reads pixel reports as pixels only once that answer is back (the fence:
    Input.pixelMouseStep), so pixel_live() says what the reports must be."""
    s.px_state = 2
    s.px_scan = 0
    s.px_answers = []
    s.px_pending = 0
    orig = s.screen.feed

    def feed(data, orig=orig):
        orig(data)
        last = s.px_scan
        for m in DECRQM_1016.finditer(s.raw, s.px_scan):
            kind = m.group(1)
            if kind == b"h" and fixed is None:
                s.px_state = 1
            elif kind == b"l" and fixed is None:
                s.px_state = 2
            elif kind == b"$p" and fixed == "manual":
                s.px_pending += 1
            elif kind == b"$p":
                st = fixed if fixed is not None else s.px_state
                s.px_answers.append(st)
                s.send(b"\x1b[?1016;%d$y" % st)
            last = m.end()
        s.px_scan = max(last, len(s.raw) - 12)
    s.screen.feed = feed


def pixel_live(s):
    """The terminal has 1016 set and has said so since the last switch."""
    return getattr(s, "px_state", 2) == 1 and bool(s.px_answers) and s.px_answers[-1] == 1


def session(home, args, reply, decrqm="track"):
    s = ps.RawSession(home, args, rows=ROWS, cols=COLS)
    LAST[0] = s
    if decrqm is not None:
        answer_decrqm(s, None if decrqm == "track" else decrqm)
    if reply is not None:
        check(s.until(lambda: GFX_PROBE in s.raw, 20), "the editor never sent its probes")
        s.send(reply)
    return s


def wait_quiet(s, secs=0.5, timeout=20):
    """Pump until the editor has written nothing for @secs@."""
    end = time.monotonic() + timeout
    n = len(s.raw)
    quiet_since = time.monotonic()
    while time.monotonic() < end:
        s.pump(0.05)
        if len(s.raw) != n:
            n = len(s.raw)
            quiet_since = time.monotonic()
        elif time.monotonic() - quiet_since >= secs:
            return True
    return False


def status_row(s):
    """The status bar: the second-to-last screen row."""
    return "".join(s.screen.grid[ROWS - 2])


def toolbar_row(s):
    """The row under the menu bar, where image edit mode's toolbar goes."""
    return "".join(s.screen.grid[1])


def toolbar_up(s):
    row = toolbar_row(s)
    return "Done" in row and "Save" in row


def wait_status(s, needle, timeout=10):
    return s.until(lambda: needle in status_row(s), timeout)


# ---------------------------------------------------------------- geometry

class Box:
    """Where the picture is on the screen, in terminal pixels, and how many
    source pixels each one stands for (the view is fitted, never cropped,
    in these scenarios)."""

    def __init__(self, x, y, w, h):
        self.x, self.y, self.w, self.h = x, y, w, h

    def at(self, fx, fy):
        """1-based SGR-Pixels coordinates of a fraction of the picture."""
        return (int(self.x + fx * self.w) + 1, int(self.y + fy * self.h) + 1)

    def cell(self, fx, fy):
        """1-based SGR cell coordinates of a fraction of the picture."""
        px, py = self.at(fx, fy)
        return ((px - 1) // CELL[0] + 1, (py - 1) // CELL[1] + 1)


def kitty_box(raw):
    """The last kitty placement of the picture: its cell box, in pixels."""
    ms = list(PLACE.finditer(raw))
    check(ms, "no kitty placement")
    m = ms[-1]
    moves = list(MOVE.finditer(raw, 0, m.start()))
    check(moves, "no cursor move before the placement")
    row, col = int(moves[-1].group(1)), int(moves[-1].group(2))
    c, r = int(m.group(3)), int(m.group(4))
    return Box((col - 1) * CELL[0], (row - 1) * CELL[1], c * CELL[0], r * CELL[1])


def sixel_box(raw):
    """The last sixel image: the cursor move before it, and its raster size
    (the DECGRA "Pan;Pad;Ph;Pv header)."""
    ms = list(SIXEL.finditer(raw))
    check(ms, "no sixel image")
    m = ms[-1]
    moves = list(MOVE.finditer(raw, 0, m.start()))
    row, col = int(moves[-1].group(1)), int(moves[-1].group(2))
    ga = re.compile(rb'"1;1;(\d+);(\d+)').search(raw, m.end(), m.end() + 64)
    check(ga is not None, "sixel image without a raster header")
    return Box((col - 1) * CELL[0], (row - 1) * CELL[1], int(ga.group(1)), int(ga.group(2)))


SIXEL_RUN = re.compile(rb"\x1bP[0-9;]*q(.*?)\x1b\\", re.S)
STRING_SEQ = re.compile(rb"\x1b[_\]P^X].*?(?:\x07|\x1b\\)", re.S)
CSI_SEQ = re.compile(rb"\x1b\[([0-9;?<>=]*)[ -/]*([@-~])")


def sixel_cells(raw, rows=ROWS, cols=COLS):
    """Replay the editor's output for where sixel pixels are on the screen:
    the cells (row, col) covered by a sixel image and not written since. A
    sixel image covers whole cells from the cursor down and right, as many
    as its raster size needs; a character written to a cell (also by REP)
    clears that cell's pixels, as erasing does (ED 2, EL, ECH); a later
    image covers what it covers. Returns that set, and the cells the last
    image covers."""
    covered = set()
    last = set()
    cy = cx = 0
    prev_ch = None
    i, n = 0, len(raw)
    while i < n:
        c = raw[i]
        if c == 0x1B:
            m = SIXEL_RUN.match(raw, i)
            if m:
                ga = re.match(rb'"1;1;(\d+);(\d+)', m.group(1))
                if ga:
                    w, h = int(ga.group(1)), int(ga.group(2))
                    last = {(cy + r, cx + k) for r in range((h + CELL[1] - 1) // CELL[1])
                            for k in range((w + CELL[0] - 1) // CELL[0])
                            if cy + r < rows and cx + k < cols}
                    covered |= last
                i = m.end()
                continue
            m = STRING_SEQ.match(raw, i)
            if m:
                i = m.end()
                continue
            m = CSI_SEQ.match(raw, i)
            if m:
                params, final = m.group(1).decode("latin-1"), chr(m.group(2)[0])
                nums = [int(p) if p.isdigit() else None for p in params.split(";")]
                arg = lambda k, d=1: d if k >= len(nums) or nums[k] is None else nums[k]
                if params.startswith(("?", ">", "<", "=")):
                    pass
                elif final in "Hf":
                    cy, cx = arg(0) - 1, arg(1) - 1
                elif final == "b" and prev_ch is not None:
                    for _ in range(arg(0)):
                        covered.discard((cy, cx))
                        cx = min(cols - 1, cx + 1)
                elif final == "J" and arg(0, 0) == 2:
                    covered.clear()
                elif final == "K":
                    covered -= {(cy, x) for x in range(cx, cols)}
                elif final == "X":
                    covered -= {(cy, x) for x in range(cx, cx + arg(0))}
                i = m.end()
                continue
            i += 2
            continue
        if c == 0x0D:
            cx = 0
        elif c == 0x0A:
            cy = min(rows - 1, cy + 1)
        elif c >= 0x20 and c != 0x7F and not (0x80 <= c < 0xC0):
            covered.discard((cy, cx))
            prev_ch = c
            cx = min(cols - 1, cx + 1)
        i += 1
    return covered, last


def sixel_ghosts(raw):
    """Cells still holding sixel pixels outside the newest image: an older
    picture (or its crop shade) left standing beside a smaller new one."""
    covered, last = sixel_cells(raw)
    return covered - last


def mouse(btn, x, y, release=False):
    return b"\x1b[<%d;%d;%d%s" % (btn, x, y, b"m" if release else b"M")


def drag(s, a, b, steps=6):
    """Left-drag from @a@ to @b@ (SGR coordinates, pixels or cells)."""
    s.send(mouse(0, *a))
    s.pump(0.05)
    for i in range(1, steps + 1):
        x = a[0] + (b[0] - a[0]) * i // steps
        y = a[1] + (b[1] - a[1]) * i // steps
        s.send(mouse(32, x, y))
        s.pump(0.03)


def release(s, b):
    s.send(mouse(0, b[0], b[1], release=True))


def click(s, a):
    s.send(mouse(0, *a))
    s.pump(0.03)
    s.send(mouse(0, a[0], a[1], release=True))


# ---------------------------------------------------------------- reading files back

def load_rgb(path_or_bytes):
    """Decoded in a separate `python3 -I` process, as the brief asks: the
    pictures under test never touch this interpreter's import path."""
    data = path_or_bytes if isinstance(path_or_bytes, bytes) else None
    code = ("import sys,io;from PIL import Image as I;"
            "im=I.open(io.BytesIO(sys.stdin.buffer.read()));"
            "sys.stdout.write(im.format+' '+str(im.size[0])+' '+str(im.size[1])+'\\n');"
            "sys.stdout.flush();sys.stdout.buffer.write(im.convert('RGB').tobytes())")
    if data is None:
        with open(path_or_bytes, "rb") as f:
            data = f.read()
    out = subprocess.run([sys.executable, "-I", "-c", code], input=data,
                         capture_output=True, check=True).stdout
    head, _, body = out.partition(b"\n")
    fmt, w, h = head.decode().split()
    return fmt, PILImage.frombytes("RGB", (int(w), int(h)), body)


def is_red(p, jpeg=False):
    r, g, b = p
    return r > 170 and g < (110 if jpeg else 80) and b < (110 if jpeg else 80)


def red_count(im, x0, y0, x1, y1, jpeg=False):
    px = im.load()
    n = 0
    for y in range(max(0, y0), min(im.size[1], y1)):
        for x in range(max(0, x0), min(im.size[0], x1)):
            if is_red(px[x, y], jpeg):
                n += 1
    return n


def red_bbox(im, region=None, jpeg=False):
    x0, y0, x1, y1 = region or (0, 0) + im.size
    px = im.load()
    xs, ys = [], []
    for y in range(y0, y1):
        for x in range(x0, x1):
            if is_red(px[x, y], jpeg):
                xs.append(x)
                ys.append(y)
    if not xs:
        return None
    return min(xs), min(ys), max(xs), max(ys)


def keep(*paths):
    """PTY_IMAGEEDIT_KEEP=dir: copy what was written there, to look at."""
    d = os.environ.get("PTY_IMAGEEDIT_KEEP")
    if d:
        os.makedirs(d, exist_ok=True)
        for p in paths:
            shutil.copy(p, d)


def near(a, b, tol):
    return abs(a - b) <= tol


# Where the scenarios draw, as fractions of the picture.
RECT = ((0.10, 0.15), (0.40, 0.70))
ARROW = ((0.55, 0.85), (0.80, 0.55))
TEXT_AT = (0.60, 0.12)


def frac_px(f):
    return int(f[0] * PIC_W), int(f[1] * PIC_H)


def check_rect(im, jpeg=False):
    (ax, ay), (bx, by) = frac_px(RECT[0]), frac_px(RECT[1])
    bb = red_bbox(im, (0, 0, PIC_W // 2, PIC_H), jpeg)
    check(bb is not None, "the rectangle is missing")
    tol = 8
    check(near(bb[0], ax, tol) and near(bb[1], ay, tol) and near(bb[2], bx, tol)
          and near(bb[3], by, tol),
          "the rectangle is at %r, the drag went %r" % (bb, (ax, ay, bx, by)))
    # an outline: the middle stays white
    mx, my = (ax + bx) // 2, (ay + by) // 2
    check(red_count(im, mx - 10, my - 10, mx + 10, my + 10, jpeg) == 0,
          "the rectangle is filled (Fill is off by default)")


def arrow_red(im, jpeg=False):
    (ax, ay), (bx, by) = frac_px(ARROW[0]), frac_px(ARROW[1])
    return red_count(im, min(ax, bx) - 4, min(ay, by) - 12, max(ax, bx) + 12, max(ay, by) + 4, jpeg)


def text_red(im, jpeg=False):
    tx, ty = frac_px(TEXT_AT)
    return red_count(im, tx - 4, ty - 4, tx + 120, ty + 60, jpeg)


# ---------------------------------------------------------------- dialogs and menus

def save_as(s, path, seed=None):
    key(s, CTRL_SHIFT_S)
    check(s.wait_screen("Save Picture As", 5), "Save As did not open")
    if seed is not None:
        check(s.wait_screen(seed, 1), "Save As does not offer %s" % seed)
    # The seeded path is there to be edited (Save As is not a pristine
    # field): clear it, then type ours.
    for _ in range(4):
        s.send(b"\x7f" * 64)
        s.pump(0.05)
    s.type(path, chunk=32)
    s.pump(0.1)
    key(s, ENTER)


def wait_file(path, timeout=15, after=None):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        try:
            st = os.stat(path)
            if after is None or st.st_mtime_ns != after:
                return True
        except FileNotFoundError:
            pass
        time.sleep(0.05)
    return False


def menu_text(s):
    return s.screen.text()


# ---------------------------------------------------------------- scenarios

def enter_edit(s, kitty=True, names=True):
    mark = len(s.raw)
    key(s, b"e")
    check(s.until(lambda: toolbar_up(s), 5), "E did not show the toolbar")
    if names:
        check("Rect" in toolbar_row(s), "the toolbar has no tool names at 120 columns")
    check(wait_status(s, "Edit: drag to draw"), "no edit hint in the status bar")
    if kitty:
        check(s.until(lambda: PIXEL_ON in s.raw[mark:], 5), "SGR-Pixels (1016) was not switched on")
        check(s.until(lambda: PIXEL_QUERY in s.raw[s.raw.find(PIXEL_ON, mark):], 5),
              "no DECRQM fence after switching 1016 on")
        check(s.until(lambda: PLACE.search(bytes(s.raw), mark) is not None, 10),
              "the picture was not placed again under the toolbar")
    wait_quiet(s)


def wait_font(s):
    """The text font loads once, in the background; True when the Text tool
    will place a message, False when no font exists on this machine."""
    end = time.monotonic() + 20
    while time.monotonic() < end:
        st = status_row(s)
        if "Type the message" in st:
            return True
        if "No font was found" in st:
            return False
        if "still loading" in st:
            s.pump(0.5)
            click(s, s.text_at)
        s.pump(0.1)
    return False


def scenario_kitty():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        make_picture(pic)
        with open(pic, "rb") as f:
            original = f.read()
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            check("[RO]" not in status_row(s), "an imageEditable picture still says [RO]")
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            print("  picture at %d,%d, %dx%d terminal px" % (box.x, box.y, box.w, box.h))

            # Rectangle: the drag in progress is a layer of its own.
            key(s, b"r")
            s.pump(0.1)
            mark = len(s.raw)
            a, b = box.at(*RECT[0]), box.at(*RECT[1])
            drag(s, a, b)
            check(s.until(lambda: DRAFT_UPLOAD.search(bytes(s.raw), mark) is not None, 5),
                  "no drawing-in-progress layer during the drag")
            n_place = len(PLACE.findall(bytes(s.raw[mark:])))
            check(n_place == 0, "the picture was re-sent %d times during the drag" % n_place)
            mark = len(s.raw)
            release(s, b)
            check(s.until(lambda: PLACE.search(bytes(s.raw), mark) is not None, 10),
                  "the rectangle never reached the picture")
            wait_quiet(s)
            check("\u25cf" in status_row(s), "no modified mark after a drawing")

            # Arrow (the default tool's neighbour; picked by its letter).
            key(s, b"a")
            s.pump(0.1)
            a, b = box.at(*ARROW[0]), box.at(*ARROW[1])
            drag(s, a, b)
            release(s, b)
            wait_quiet(s)

            # Text.
            key(s, b"t")
            s.pump(0.1)
            s.text_at = box.at(*TEXT_AT)
            click(s, s.text_at)
            have_font = wait_font(s)
            if have_font:
                s.type("Hi there")
                s.pump(0.2)
                check("Place" in s.screen.text(), "the hint bar does not describe the message being typed")
                key(s, ENTER)
                wait_quiet(s)
            else:
                print("  (no font on this machine: the Text tool says so; text checks skipped)")

            # Ctrl+S on a PNG asks, focus on Cancel: Enter keeps the file.
            key(s, CTRL_S)
            check(s.wait_screen("Replace Picture", 5), "Ctrl+S did not ask before replacing the PNG")
            check(s.wait_screen("cannot be restored", 1), "the prompt does not say what replacing means")
            key(s, ENTER)
            s.pump(0.5)
            check(not s.screen.has("Replace Picture"), "the prompt stayed up")
            with open(pic, "rb") as f:
                check(f.read() == original, "Cancel (the focused button) still wrote the file")

            # Two undos: the message and the arrow go. Save As .png.
            key(s, CTRL_Z)
            s.pump(0.1)
            if have_font:
                key(s, CTRL_Z)
                s.pump(0.1)
            wait_quiet(s)
            undo_png = os.path.join(home, "undo.png")
            save_as(s, undo_png, seed="pic-edited.png")
            check(wait_file(undo_png), "Save As .png wrote nothing")
            check(wait_status(s, "Saved undo.png (PNG"), "no Saved status: %r" % status_row(s))
            fmt, im = load_rgb(undo_png)
            check(fmt == "PNG" and im.size == (PIC_W, PIC_H), "undo.png is %s %r" % (fmt, im.size))
            check_rect(im)
            check(arrow_red(im) == 0, "the undone arrow is in undo.png")
            check(text_red(im) == 0, "the undone message is in undo.png")
            with open(pic, "rb") as f:
                check(f.read() == original, "Save As touched the source picture")
            print("  undo.png: rectangle only")

            # Two redos: both come back. Save As .jpg.
            key(s, CTRL_Y)
            s.pump(0.1)
            if have_font:
                key(s, CTRL_Y)
                s.pump(0.1)
            wait_quiet(s)
            all_jpg = os.path.join(home, "all.jpg")
            save_as(s, all_jpg)
            check(wait_file(all_jpg), "Save As .jpg wrote nothing")
            check(wait_status(s, "Saved all.jpg (JPEG"), "no Saved status: %r" % status_row(s))
            fmt, im = load_rgb(all_jpg)
            check(fmt == "JPEG" and im.size == (PIC_W, PIC_H), "all.jpg is %s %r" % (fmt, im.size))
            check_rect(im, jpeg=True)
            check(arrow_red(im, jpeg=True) > 40, "the redone arrow is missing from all.jpg")
            if have_font:
                check(text_red(im, jpeg=True) > 40, "the redone message is missing from all.jpg")
            print("  all.jpg: rectangle, arrow%s" % (", message" if have_font else ""))
            keep(undo_png, all_jpg)

            # Ctrl+C: a PNG of the picture on the clipboard.
            key(s, CTRL_C)
            if os.environ.get("DISPLAY") and shutil.which("xclip"):
                check(wait_status(s, "Picture copied to the clipboard"),
                      "Ctrl+C did not copy: %r" % status_row(s))
                clip = subprocess.run(["xclip", "-selection", "clipboard", "-t", "image/png", "-o"],
                                      capture_output=True, timeout=10).stdout
                fmt, im = load_rgb(clip)
                check(fmt == "PNG" and im.size == (PIC_W, PIC_H), "the clipboard holds %s %r" % (fmt, im.size))
                check_rect(im)
                print("  clipboard: %d-byte PNG with the annotations" % len(clip))
            else:
                check(s.until(lambda: "clipboard" in status_row(s) or "xclip" in status_row(s), 10),
                      "Ctrl+C said nothing: %r" % status_row(s))
                print("  clipboard: %s" % status_row(s).strip())

            # Esc leaves: the toolbar goes, 1016 goes off.
            mark = len(s.raw)
            key(s, ESC)
            check(s.until(lambda: PIXEL_OFF in s.raw[mark:], 5), "leaving did not switch 1016 off")
            check(s.until(lambda: not toolbar_up(s), 5), "the toolbar stayed")

            # A new mark, then Ctrl+Q asks; Don't Save quits.
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            key(s, b"n")                       # counter: a click is a mark
            click(s, box.at(0.9, 0.9))
            wait_quiet(s)
            mark = len(s.raw)
            key(s, CTRL_Q)
            check(s.wait_screen("Don't Save", 5) or s.wait_screen("Don’t Save", 1),
                  "quitting with an unsaved mark did not ask")
            key(s, TAB)
            key(s, ENTER)
            check(s.wait_exit(10), "Don't Save did not quit")
            check(b"\x1b_Ga=d,d=A" in bytes(s.raw[mark:]), "quitting did not delete the placements")
            check(PIXEL_OFF in bytes(s.raw[mark:]), "quitting left SGR-Pixels on")
            fmt, im = load_rgb(all_jpg)
            check(red_count(im, int(0.85 * PIC_W), int(0.85 * PIC_H), PIC_W, PIC_H, jpeg=True) == 0,
                  "Don't Save wrote the counter")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_replace():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        other = os.path.join(home, "other.png")
        make_picture(pic)
        make_picture(other)
        with open(other, "rb") as f:
            other_bytes = f.read()
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            key(s, b"r")
            a, b = box.at(*RECT[0]), box.at(*RECT[1])
            drag(s, a, b)
            release(s, b)
            wait_quiet(s)
            m0 = os.stat(pic).st_mtime_ns
            key(s, CTRL_S)
            check(s.wait_screen("Replace Picture", 5), "Ctrl+S did not ask")
            key(s, TAB)                        # Cancel -> Replace
            key(s, ENTER)
            check(wait_file(pic, after=m0), "Replace did not write the file")
            check(wait_status(s, "Saved pic.png (PNG"), "no Saved status: %r" % status_row(s))
            fmt, im = load_rgb(pic)
            check(fmt == "PNG" and im.size == (PIC_W, PIC_H), "pic.png is now %s %r" % (fmt, im.size))
            check_rect(im)

            # Saved: Ctrl+S has nothing to do; a new mark saves without asking.
            key(s, CTRL_S)
            check(wait_status(s, "No unsaved changes"), "a clean picture saved again: %r" % status_row(s))
            key(s, b"n")
            click(s, box.at(0.9, 0.9))
            wait_quiet(s)
            m1 = os.stat(pic).st_mtime_ns
            key(s, CTRL_S)
            check(wait_file(pic, after=m1), "the second Ctrl+S did not write")
            check(not s.screen.has("Replace Picture"), "the second Ctrl+S asked again")
            _, im = load_rgb(pic)
            check(red_count(im, int(0.85 * PIC_W), int(0.85 * PIC_H), PIC_W, PIC_H) > 20,
                  "the counter is not in the file")
            check_rect(im)

            # Save As onto an existing file asks first; Cancel keeps it.
            key(s, b"n")
            click(s, box.at(0.95, 0.5))
            wait_quiet(s)
            save_as(s, other)
            check(s.wait_screen("already exists", 5), "Save As over an existing file did not ask")
            key(s, ENTER)                      # focus is on Cancel
            s.pump(0.5)
            with open(other, "rb") as f:
                check(f.read() == other_bytes, "Cancel still replaced the file")
            print("  Replace wrote in place; Save As over a file asked")
            key(s, ESC)
            s.pump(0.2)
            key(s, CTRL_Q)
            if s.wait_screen("Don't Save", 3) or s.wait_screen("Don’t Save", 1):
                key(s, TAB)
                key(s, ENTER)
            check(s.wait_exit(10), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_sixel():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.jpg")
        make_picture(pic, "JPEG")
        s = session(home, [pic], SIXEL_REPLY, decrqm=None)
        try:
            check(s.until(lambda: SIXEL.search(bytes(s.raw)) is not None, 15), "no sixel image")
            wait_quiet(s)
            mark = len(s.raw)
            enter_edit(s, kitty=False)
            check(PIXEL_ON not in s.raw[mark:], "1016 switched on without a DECRQM reply")
            box = sixel_box(bytes(s.raw))
            key(s, b"r")
            s.pump(0.1)
            a, b = box.cell(*RECT[0]), box.cell(*RECT[1])
            mark = len(s.raw)
            drag(s, a, b, steps=3)
            check(s.until(lambda: SIXEL.search(bytes(s.raw), mark) is not None, 10),
                  "the drag in progress did not re-send the picture")
            release(s, b)
            wait_quiet(s)
            # A JPEG asks too (and warns about quality).
            key(s, CTRL_S)
            check(s.wait_screen("Replace Picture", 5), "Ctrl+S on a JPEG did not ask")
            check(s.wait_screen("loses a little quality", 1), "no JPEG quality note")
            key(s, ESC)
            s.pump(0.2)
            out = os.path.join(home, "out.png")
            save_as(s, out)
            check(wait_file(out), "Save As wrote nothing")
            _, im = load_rgb(out)
            # cell-precision drag: a cell is a few source pixels here
            bb = red_bbox(im, (0, 0, PIC_W // 2, PIC_H), jpeg=True)
            check(bb is not None, "the rectangle is missing")
            print("  sixel rectangle at %r" % (bb,))
            key(s, ESC)
            key(s, CTRL_Q)
            check(s.wait_exit(10), "a saved picture did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_dumb():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        make_picture(pic)
        s = ps.RawSession(home, [pic], rows=ROWS, cols=COLS)
        LAST[0] = s
        try:
            check(s.until(lambda: ps.picture_cells(s.screen) > 50, 15), "no half-block picture")
            wait_quiet(s, 1.0)
            key(s, b"e")
            check(wait_status(s, "needs a terminal that shows pictures in pixels"),
                  "E on a dumb terminal said: %r" % status_row(s))
            check(not toolbar_up(s), "a toolbar appeared")
            check(PIXEL_ON not in s.raw, "1016 was switched on")
            key(s, ALT_E)
            check(s.wait_screen("Copy Image", 5), "the Edit menu has no Copy Image")
            check(not s.screen.has("Edit Image"), "the Edit menu offers Edit Image on a dumb terminal")
            check(not s.screen.has("Select All"), "the Edit menu offers Select All on a picture")
            key(s, ESC)
            s.pump(0.2)
            out = os.path.join(home, "copy.png")
            save_as(s, out, seed="pic-copy.png")
            check(wait_file(out), "Save As on a dumb terminal wrote nothing")
            _, im = load_rgb(out)
            _, ref = load_rgb(pic)
            check(im.tobytes() == ref.tobytes(), "the copy differs from the picture")
            print("  Save As wrote an identical PNG")
            key(s, CTRL_Q)
            check(s.wait_exit(10), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def cell_click(s, col, row):
    """A click in cell coordinates (1-based), as a terminal without 1016
    (or before it has switched) reports it."""
    click(s, (col, row))


def col_of(s, row, text):
    """1-based column where @text@ starts on screen row @row@ (0-based)."""
    i = "".join(s.screen.grid[row]).find(text)
    check(i >= 0, "%r is not on row %d" % (text, row))
    return i + 1


def scenario_fence():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        make_picture(pic)
        s = session(home, [pic], KITTY_REPLY, decrqm="manual")
        try:
            check(s.until(lambda: s.px_pending > 0, 10), "no startup DECRQM for 1016")
            fence(s, 2)                        # known, reset
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            # E: ?1016h and its query go out; the terminal has not answered.
            mark = len(s.raw)
            key(s, b"e")
            check(s.until(lambda: toolbar_up(s), 5), "E did not show the toolbar")
            check(s.until(lambda: PIXEL_ON in s.raw[mark:] and s.px_pending > 0, 5),
                  "1016 went on without a DECRQM fence")
            wait_quiet(s)
            # A report made before the terminal switched: cells. A click on
            # the toolbar's Pen picks it (read as pixels it would land on the
            # menu bar's corner).
            cell_click(s, col_of(s, 1, "Pen") + 1, 2)
            check(wait_status(s, "Pen \u2014"), "a cell report before the fence was misread: %r" % status_row(s))
            check("File" not in s.screen.text().split("\n")[2], "a menu opened")
            fence(s, 1)                        # now set
            s.pump(0.2)
            box = kitty_box(bytes(s.raw))
            key(s, b"r")
            mark = len(s.raw)
            a, b = box.at(*RECT[0]), box.at(*RECT[1])
            drag(s, a, b)
            release(s, b)
            check(s.until(lambda: PLACE.search(bytes(s.raw), mark) is not None, 10),
                  "a pixel drag after the fence did not draw")
            wait_quiet(s)
            check("\u25cf" in status_row(s), "no modified mark after the drawing")
            # A menu takes the mouse: 1016 goes off while it is up, on after.
            mark = len(s.raw)
            key(s, ALT_E)
            check(s.wait_screen("Copy Image", 5), "Alt+E did not open the Edit menu")
            check(s.until(lambda: PIXEL_OFF in s.raw[mark:] and s.px_pending > 0, 5),
                  "1016 stayed on under an open menu")
            fence(s, 2)
            mark = len(s.raw)
            key(s, ESC)
            check(s.until(lambda: PIXEL_ON in s.raw[mark:] and s.px_pending > 0, 5),
                  "1016 did not come back when the menu closed")
            fence(s, 1)
            # So does a dialog (the Replace prompt).
            mark = len(s.raw)
            key(s, CTRL_S)
            check(s.wait_screen("Replace Picture", 5), "Ctrl+S did not ask")
            check(s.until(lambda: PIXEL_OFF in s.raw[mark:] and s.px_pending > 0, 5),
                  "1016 stayed on under a dialog")
            fence(s, 2)
            mark = len(s.raw)
            key(s, ESC)
            check(s.until(lambda: PIXEL_ON in s.raw[mark:] and s.px_pending > 0, 5),
                  "1016 did not come back when the dialog closed")
            fence(s, 1)
            # Leaving: ?1016l and its query go out, unanswered; a report made
            # before the terminal switched is pixels. A click on "Edit" in
            # pixels (in the grid's range as cells too) opens the menu.
            mark = len(s.raw)
            key(s, ESC)
            check(s.until(lambda: PIXEL_OFF in s.raw[mark:] and s.px_pending > 0, 5),
                  "leaving did not switch 1016 off with a fence")
            check(s.until(lambda: not toolbar_up(s), 5), "the toolbar stayed")
            ec = col_of(s, 0, "Edit")
            click(s, ((ec - 1) * CELL[0] + 4 + 1, 8 + 1))
            check(s.wait_screen("Copy Image", 5), "a pixel report before the fence was misread")
            fence(s, 2)
            key(s, ESC)
            print("  in-flight reports read in the encoding they were made in")
            key(s, CTRL_Q)
            if s.wait_screen("Don't Save", 3) or s.wait_screen("Don\u2019t Save", 1):
                key(s, TAB)
                key(s, ENTER)
            check(s.wait_exit(10), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_decrqm4():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        make_picture(pic)
        s = session(home, [pic], KITTY_REPLY, decrqm=4)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            check(s.px_answers[:1] == [4], "the startup DECRQM was not answered 4")
            wait_quiet(s)
            enter_edit(s, kitty=False)
            check(PIXEL_ON not in s.raw, "1016 switched on although the terminal said 4 (permanently reset)")
            box = kitty_box(bytes(s.raw))
            key(s, b"r")
            mark = len(s.raw)
            a, b = box.cell(*RECT[0]), box.cell(*RECT[1])
            drag(s, a, b, steps=3)
            release(s, b)
            check(s.until(lambda: PLACE.search(bytes(s.raw), mark) is not None, 10),
                  "a cell drag did not draw")
            wait_quiet(s)
            check("\u25cf" in status_row(s), "no modified mark after a cell drag")
            print("  no 1016; drawing at cell precision")
            key(s, CTRL_Q)
            if s.wait_screen("Don't Save", 3) or s.wait_screen("Don\u2019t Save", 1):
                key(s, TAB)
                key(s, ENTER)
            check(s.wait_exit(10), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_dragown():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        make_picture(pic)
        other = os.path.join(home, "zzz.txt")
        with open(other, "w") as f:
            f.write("not to be opened\n")
        s = session(home, [home, pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            check(s.wait_screen("zzz.txt", 5), "the explorer panel is not showing")
            wait_quiet(s)
            enter_edit(s, names=False)     # (the panel leaves room for letters only)
            check(s.until(lambda: pixel_live(s), 5), "1016 is not live")
            box = kitty_box(bytes(s.raw))
            check(box.x > 8 * CELL[0], "the picture is not beside the explorer")
            # Released over the toolbar (on the Pen button): the box lands,
            # the tool stays.
            key(s, b"r")
            s.pump(0.1)
            pen = col_of(s, 1, "P  M")
            check(pen > 30, "the toolbar does not start beside the panel")
            top = ((pen - 1) * CELL[0] + 4 + 1, CELL[1] + 8 + 1)          # pixels, on the P button
            a = box.at(0.2, 0.6)
            mark = len(s.raw)
            drag(s, a, top)
            release(s, top)
            check(s.until(lambda: PLACE.search(bytes(s.raw), mark) is not None, 10),
                  "a drag released over the toolbar never landed")
            wait_quiet(s)
            check("Pen \u2014" not in status_row(s), "the release pressed the Pen button")
            check("\u25cf" in status_row(s), "no modified mark")
            # Into the explorer panel, over zzz.txt, and released there.
            zr = next(r for r in range(ROWS) if "zzz.txt" in "".join(s.screen.grid[r]))
            over = (2 * CELL[0] + 1, zr * CELL[1] + 8 + 1)
            mark = len(s.raw)
            drag(s, box.at(0.5, 0.5), over)
            release(s, over)
            check(s.until(lambda: PLACE.search(bytes(s.raw), mark) is not None, 10),
                  "a drag released over the explorer never landed")
            wait_quiet(s)
            check("pic.png" in status_row(s), "the drag opened another file: %r" % status_row(s))
            check(toolbar_up(s), "the explorer took the focus mid-drag (image edit mode left)")
            print("  a drag owns the mouse until its release")
            key(s, CTRL_Q)
            if s.wait_screen("Don't Save", 3) or s.wait_screen("Don\u2019t Save", 1):
                key(s, TAB)
                key(s, ENTER)
            check(s.wait_exit(10), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_cancel():
    home = new_home()
    try:
        pic = os.path.join(home, "big.png")
        make_picture(pic, size=(4000, 3000))
        with open(pic, "rb") as f:
            original = f.read()
        m0 = os.stat(pic).st_mtime_ns
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 30), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            key(s, b"r")
            a, b = box.at(*RECT[0]), box.at(*RECT[1])
            drag(s, a, b)
            release(s, b)
            wait_quiet(s)
            key(s, CTRL_S)
            check(s.wait_screen("Replace Picture", 5), "Ctrl+S did not ask")
            key(s, TAB, 0.05)                  # Cancel -> Replace
            s.send(ENTER)
            s.pump(0.03)
            s.send(ESC)                        # while it encodes
            check(s.until(lambda: "Cancelled" in status_row(s) or "too late" in status_row(s)
                          or "Saved" in status_row(s), 20), "Esc said nothing: %r" % status_row(s))
            check("Cancelled" in status_row(s), "the write was not stopped in time: %r" % status_row(s))
            s.pump(3.0)                        # a stray write would land by now
            check(os.stat(pic).st_mtime_ns == m0, "a cancelled save touched the file")
            check(not any(n.endswith(".cmedit-tmp") for n in os.listdir(home)), "a temp file was left behind")
            # The next save is the one that lands.
            out = os.path.join(home, "out.png")
            save_as(s, out)
            check(wait_file(out, timeout=60), "Save As after a cancel wrote nothing")
            check(wait_status(s, "Saved out.png", 60), "no Saved status: %r" % status_row(s))
            with open(pic, "rb") as f:
                check(f.read() == original, "the cancelled write reached the original")
            fmt, im = load_rgb(out)
            check(fmt == "PNG" and im.size == (4000, 3000), "out.png is %s %r" % (fmt, im.size))
            print("  cancelled: original untouched; the next save landed")
            key(s, ESC)
            key(s, CTRL_Q)
            check(s.wait_exit(10), "a saved picture did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


# ---------------------------------------------------------------- crop

CROPPED = re.compile("Cropped to (\\d+)×(\\d+)(?: and straightened ([−\\d.]+)°)?")


def crop_bar_up(s):
    row = toolbar_row(s)
    return "Apply" in row and "Cancel" in row and "Rotate" in row


def wait_cropped(s, timeout=60):
    """The status after a crop lands: (width, height, angle text or None)."""
    check(s.until(lambda: CROPPED.search(status_row(s)) is not None, timeout),
          "the crop never landed: %r" % status_row(s))
    m = CROPPED.search(status_row(s))
    return int(m.group(1)), int(m.group(2)), m.group(3)


def make_pattern(path, size=(PIC_W, PIC_H)):
    """A picture no two places of which look alike, so a cut can be found in
    it by its bytes alone."""
    w, h = size
    im = PILImage.new("RGB", (w, h))
    im.putdata([((x * 5 + y * 3) & 255, (x * y + 7 * x) & 255, (x ^ (y * 7)) & 255)
                for y in range(h) for x in range(w)])
    im.save(path, "PNG")


def find_cut(src, cut):
    """Where @cut@ sits in @src@ as an exact copy of its pixels, or None."""
    sw, sh = src.size
    cw, ch = cut.size
    sb, cb = src.tobytes(), cut.tobytes()
    first = cb[:cw * 3]
    for oy in range(sh - ch + 1):
        row = sb[oy * sw * 3:(oy + 1) * sw * 3]
        i = row.find(first)
        while i >= 0:
            if i % 3 == 0:
                ox = i // 3
                if ox + cw <= sw and all(
                        sb[(oy + j) * sw * 3 + ox * 3:(oy + j) * sw * 3 + (ox + cw) * 3] == cb[j * cw * 3:(j + 1) * cw * 3]
                        for j in range(ch)):
                    return ox, oy
            i = row.find(first, i + 1)
    return None


def to_output(p, c, half, deg):
    """A source point in a cut of the frame centred on @c@, turned @deg@
    clockwise, with half-size @half@: where it lands in the cut."""
    t = math.radians(deg)
    dx, dy = p[0] - c[0], p[1] - c[1]
    u = dx * math.cos(t) + dy * math.sin(t)
    v = -dx * math.sin(t) + dy * math.cos(t)
    return u + half[0], v + half[1]


def min_red_x(im, y):
    px = im.load()
    xs = [x for x in range(im.size[0]) if is_red(px[x, y])]
    return min(xs) if xs else None


def quit_unsaved(s):
    key(s, CTRL_Q)
    if s.wait_screen("Don't Save", 3) or s.wait_screen("Don’t Save", 1):
        key(s, TAB)
        key(s, ENTER)
    check(s.wait_exit(10), "did not quit")


def scenario_crop():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        make_picture(pic)
        with open(pic, "rb") as f:
            original = f.read()
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            check("Crop" in toolbar_row(s), "the toolbar has no Crop at 120 columns")
            box = kitty_box(bytes(s.raw))
            key(s, b"r")
            a, b = box.at(*RECT[0]), box.at(*RECT[1])
            drag(s, a, b)
            release(s, b)
            wait_quiet(s)

            # X: the crop bar, the frame as the draft layer; Esc drops it.
            mark = len(s.raw)
            key(s, b"x")
            check(s.until(lambda: crop_bar_up(s), 5), "X did not show the crop bar: %r" % toolbar_row(s))
            check(wait_status(s, "Crop: drag"), "no crop hint: %r" % status_row(s))
            check(s.until(lambda: DRAFT_UPLOAD.search(bytes(s.raw), mark) is not None, 5),
                  "the frame is not drawn as the draft layer")
            key(s, ESC)
            check(wait_status(s, "Crop cancelled"), "Esc did not cancel the crop: %r" % status_row(s))
            check(s.until(lambda: toolbar_up(s), 5), "Esc on a crop left the mode")
            wait_quiet(s)

            # A frame drawn, then turned 3.2 degrees: the picture is never re-sent.
            key(s, b"x")
            check(s.until(lambda: crop_bar_up(s), 5), "X did not show the crop bar")
            wait_quiet(s)
            mark = len(s.raw)
            fa, fb = (0.05, 0.10), (0.70, 0.90)
            drag(s, box.at(*fa), box.at(*fb))
            release(s, box.at(*fb))
            wait_quiet(s)
            for k in (b"]", b"]", b"]", b"}", b"}"):
                key(s, k)
            wait_quiet(s)
            check("3.2°" in toolbar_row(s), "the readout does not say 3.2°: %r" % toolbar_row(s))
            check("Rotate 3.2°" in status_row(s), "the status does not say the angle: %r" % status_row(s))
            check(DRAFT_UPLOAD.search(bytes(s.raw), mark) is not None, "the turned frame was never drawn")
            n_place = len(PLACE.findall(bytes(s.raw[mark:])))
            check(n_place == 0, "the picture was re-sent %d times while setting the frame" % n_place)
            check("●" in status_row(s), "no modified mark")

            # Enter cuts it.
            mark = len(s.raw)
            key(s, ENTER)
            cw, ch, ang = wait_cropped(s)
            check(ang == "3.2", "the status says straightened %r" % ang)
            check(s.until(lambda: PLACE.search(bytes(s.raw), mark) is not None, 10),
                  "the cut picture was never placed")
            check(s.until(lambda: toolbar_up(s), 5), "the main toolbar did not come back")
            wait_quiet(s)
            print("  cut %d×%d, straightened %s°" % (cw, ch, ang))
            # the frame drawn: about (24,24)-(336,216), centre (180,120), 312x192
            check(300 <= cw <= 320 and 184 <= ch <= 200, "a %dx%d cut from a 312x192 frame" % (cw, ch))

            crop_png = os.path.join(home, "crop.png")
            save_as(s, crop_png, seed="pic-edited.png")
            check(wait_file(crop_png), "Save As wrote nothing")
            check(wait_status(s, "Saved crop.png (PNG"), "no Saved status: %r" % status_row(s))
            fmt, im = load_rgb(crop_png)
            check(fmt == "PNG" and im.size == (cw, ch), "crop.png is %s %r, the status said %dx%d" % (fmt, im.size, cw, ch))
            px = im.load()
            for (x, y) in ((1, 1), (cw - 2, 1), (1, ch - 2), (cw - 2, ch - 2)):
                check(min(px[x, y]) > 235, "corner (%d,%d) of the cut is %r, not the picture's white" % (x, y, px[x, y]))
            # the rectangle drawn before the crop, turned with the picture
            c, half = (180, 120), (cw / 2, ch / 2)
            (ax, ay), (bx, by) = frac_px(RECT[0]), frac_px(RECT[1])
            corners = [to_output(p, c, half, 3.2) for p in ((ax, ay), (bx, ay), (bx, by), (ax, by))]
            want = (min(x for x, _ in corners), min(y for _, y in corners),
                    max(x for x, _ in corners), max(y for _, y in corners))
            bb = red_bbox(im)
            check(bb is not None, "the rectangle is not in the cut")
            check(all(near(g, w, 10) for g, w in zip(bb, want)),
                  "the rectangle is at %r in the cut, expected about %r" % (bb, tuple(int(v) for v in want)))
            top, bot = bb[1] + (bb[3] - bb[1]) // 4, bb[1] + 3 * (bb[3] - bb[1]) // 4
            lean = min_red_x(im, bot) - min_red_x(im, top)
            check(3 <= lean <= 10, "the rectangle's left edge leans %d px over its middle half (turned 3.2°: ~4)" % lean)
            print("  crop.png: %dx%d, rectangle at %r, leaning %d px" % (cw, ch, bb, lean))

            # Undo: the whole picture with its rectangle; redo: the cut again.
            mark = len(s.raw)
            key(s, CTRL_Z)
            check(wait_status(s, "Crop undone"), "Ctrl+Z said %r" % status_row(s))
            check(s.until(lambda: PLACE.search(bytes(s.raw), mark) is not None, 10), "the picture was not placed again")
            wait_quiet(s)
            undo_png = os.path.join(home, "undo.png")
            save_as(s, undo_png)
            check(wait_file(undo_png), "Save As after undo wrote nothing")
            fmt, im = load_rgb(undo_png)
            check(im.size == (PIC_W, PIC_H), "after undo the picture is %r" % (im.size,))
            check_rect(im)
            print("  undo.png: %dx%d with the rectangle" % im.size)
            key(s, CTRL_Y)
            check(wait_status(s, "Crop redone"), "Ctrl+Y said %r" % status_row(s))
            wait_quiet(s)
            redo_png = os.path.join(home, "redo.png")
            save_as(s, redo_png)
            check(wait_file(redo_png), "Save As after redo wrote nothing")
            _, im_redo = load_rgb(redo_png)
            _, im_crop = load_rgb(crop_png)
            check(im_redo.tobytes() == im_crop.tobytes(), "the redone crop differs from the crop")

            # An upright crop of the cut is an exact copy of its pixels.
            box = kitty_box(bytes(s.raw))
            key(s, b"x")
            check(s.until(lambda: crop_bar_up(s), 5), "X did not show the crop bar")
            drag(s, box.at(0.25, 0.25), box.at(0.75, 0.70))
            release(s, box.at(0.75, 0.70))
            wait_quiet(s)
            key(s, ENTER)
            w2, h2, ang2 = wait_cropped(s)
            check(ang2 is None, "an upright crop says straightened %r" % ang2)
            wait_quiet(s)
            exact_png = os.path.join(home, "exact.png")
            save_as(s, exact_png)
            check(wait_file(exact_png), "Save As wrote nothing")
            _, im_exact = load_rgb(exact_png)
            check(im_exact.size == (w2, h2), "exact.png is %r, the status said %dx%d" % (im_exact.size, w2, h2))
            at = find_cut(im_redo, im_exact)
            check(at is not None, "the upright cut is not an exact copy of any part of the picture")
            print("  exact.png: %dx%d, an exact copy of the cut at %r" % (w2, h2, at))
            keep(crop_png, undo_png, redo_png, exact_png)

            # Ctrl+S with a frame up cuts it first, then saves (exact.png is
            # already the edited picture, so it does not ask).
            box = kitty_box(bytes(s.raw))
            key(s, b"x")
            drag(s, box.at(0.20, 0.25), box.at(0.70, 0.75))
            release(s, box.at(0.70, 0.75))
            key(s, b"]")
            wait_quiet(s)
            m0 = os.stat(exact_png).st_mtime_ns
            key(s, CTRL_S)
            check(wait_file(exact_png, after=m0), "Ctrl+S with a frame up wrote nothing")
            check(wait_status(s, "Saved exact.png"), "no Saved status: %r" % status_row(s))
            _, im = load_rgb(exact_png)
            check(im.size[0] < w2 and im.size[1] < h2, "Ctrl+S saved %r, not the frame's cut of %dx%d" % (im.size, w2, h2))
            with open(pic, "rb") as f:
                check(f.read() == original, "the source picture was written")
            key(s, CTRL_Z)
            check(wait_status(s, "Crop undone"), "the frame's cut is not an undo step: %r" % status_row(s))
            print("  Ctrl+S cut the frame (%dx%d), then saved" % im.size)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_cropsix():
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        make_pattern(pic)
        _, src = load_rgb(pic)
        s = session(home, [pic], SIXEL_REPLY, decrqm=None)
        try:
            check(s.until(lambda: SIXEL.search(bytes(s.raw)) is not None, 15), "no sixel image")
            wait_quiet(s)
            enter_edit(s, kitty=False)
            box = sixel_box(bytes(s.raw))
            mark = len(s.raw)
            key(s, b"x")
            check(s.until(lambda: crop_bar_up(s), 5), "X did not show the crop bar")
            check(s.until(lambda: SIXEL.search(bytes(s.raw), mark) is not None, 10),
                  "the frame was not burnt into the picture")
            wait_quiet(s)
            a, b = box.cell(0.15, 0.20), box.cell(0.80, 0.85)
            mark = len(s.raw)
            drag(s, a, b, steps=3)
            release(s, b)
            check(s.until(lambda: SIXEL.search(bytes(s.raw), mark) is not None, 10),
                  "the frame being drawn was not shown")
            wait_quiet(s)
            mark = len(s.raw)
            key(s, b"]")
            check(s.until(lambda: SIXEL.search(bytes(s.raw), mark) is not None, 10),
                  "the turned frame was not shown")
            check("1.0°" in toolbar_row(s), "the readout: %r" % toolbar_row(s))
            wait_quiet(s)
            mark = len(s.raw)
            key(s, ENTER)
            cw, ch, ang = wait_cropped(s)
            check(ang == "1.0", "straightened %r" % ang)
            check(s.until(lambda: SIXEL.search(bytes(s.raw), mark) is not None, 10), "the cut was not shown")
            wait_quiet(s)
            nb = sixel_box(bytes(s.raw))
            check(abs(nb.w / nb.h - cw / ch) < 0.05, "the shown picture is %dx%d px for a %dx%d cut" % (nb.w, nb.h, cw, ch))
            check(nb.w < box.w and nb.h < box.h, "the cut is shown no smaller (%dx%d px)" % (nb.w, nb.h))
            ghosts = sixel_ghosts(bytes(s.raw))
            check(not ghosts, "%d cells outside the cut still hold the old picture's pixels, e.g. %r"
                  % (len(ghosts), sorted(ghosts)[:4]))
            print("  cut %d×%d, shown at %dx%d px; the old picture is painted over" % (cw, ch, nb.w, nb.h))
            crop_png = os.path.join(home, "crop.png")
            save_as(s, crop_png, seed="pic-edited.png")
            check(wait_file(crop_png), "Save As wrote nothing")
            fmt, im = load_rgb(crop_png)
            check(fmt == "PNG" and im.size == (cw, ch), "crop.png is %s %r" % (fmt, im.size))
            # Undo: the source's pixels exactly.
            key(s, CTRL_Z)
            check(wait_status(s, "Crop undone"), "Ctrl+Z said %r" % status_row(s))
            wait_quiet(s)
            check(not sixel_ghosts(bytes(s.raw)), "after undo, cells outside the picture hold sixel pixels")
            undo_png = os.path.join(home, "undo.png")
            save_as(s, undo_png)
            check(wait_file(undo_png), "Save As after undo wrote nothing")
            _, im = load_rgb(undo_png)
            check(im.tobytes() == src.tobytes(), "after undo the picture is not the source")
            print("  undo: the source's pixels")
            # An upright crop at cell precision: an exact copy.
            box = sixel_box(bytes(s.raw))
            key(s, b"x")
            check(s.until(lambda: crop_bar_up(s), 5), "X did not show the crop bar")
            a, b = box.cell(0.20, 0.30), box.cell(0.70, 0.80)
            drag(s, a, b, steps=3)
            release(s, b)
            wait_quiet(s)
            key(s, ENTER)
            w2, h2, ang2 = wait_cropped(s)
            check(ang2 is None, "straightened %r" % ang2)
            wait_quiet(s)
            ghosts = sixel_ghosts(bytes(s.raw))
            check(not ghosts, "after the upright cut %d cells outside it hold old pixels" % len(ghosts))
            exact_png = os.path.join(home, "exact.png")
            save_as(s, exact_png)
            check(wait_file(exact_png), "Save As wrote nothing")
            _, im = load_rgb(exact_png)
            at = find_cut(src, im)
            check(im.size == (w2, h2) and at is not None, "the upright cut (%r) is not a copy of the source" % (im.size,))
            print("  exact.png: %dx%d, the source's pixels at %r" % (w2, h2, at))
            keep(crop_png, exact_png)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


POINTER = re.compile(rb"\x1b\]22;([a-z-]+)(?:\x07|\x1b\\\\)")


def pointer_shapes(raw, start=0):
    """The OSC 22 pointer shapes the editor asked for, in order."""
    return [m.group(1).decode() for m in POINTER.finditer(raw, start)]


def sgr_mouse(code, x, y, release=False):
    """An SGR mouse report: @code@ the button plus modifiers (Alt 8, Ctrl
    16) and motion (32)."""
    return b"\x1b[<%d;%d;%d%s" % (code, x, y, b"m" if release else b"M")


def turn_deci(c, a, b, d0=0, whole=False):
    """What the editor's turnDeci gives for a sweep from @a@ to @b@ about
    @c@ (points in the same pixels; clockwise on screen is positive)."""
    sweep = math.atan2(b[1] - c[1], b[0] - c[0]) - math.atan2(a[1] - c[1], a[0] - c[0])
    if sweep > math.pi:
        sweep -= 2 * math.pi
    elif sweep <= -math.pi:
        sweep += 2 * math.pi
    tenths = d0 + sweep * 1800 / math.pi
    q = 10 * math.floor(tenths / 10 + 0.5) if whole else math.floor(tenths + 0.5)
    return max(-450, min(450, q))


def deci_text(d):
    return "%s%d.%d°" % ("−" if d < 0 else "", abs(d) // 10, abs(d) % 10)


def fit_size(w, h, deci):
    """The cut a whole-picture frame turned @deci@ makes (fitFrame)."""
    t = math.radians(deci / 10)
    c, s_ = abs(math.cos(t)), abs(math.sin(t))
    ex, ey = (w * c + h * s_) / 2, (w * s_ + h * c) / 2
    k = min(1, (w / 2) / ex, (h / 2) / ey)
    return int(w * k + 1e-6), int(h * k + 1e-6)


def scenario_croprot():
    """Turning the crop frame by hand: hover just outside a corner (a hand),
    drag in an arc about the centre (the angle follows, the readout live,
    the picture never re-sent), then Alt+Ctrl+drag anywhere on the picture
    (the fallback, in whole degrees); apply, save, and read the cut back:
    its size is the turned frame's inscribed size and the rectangle drawn
    before leans by the angle."""
    home = new_home()
    try:
        pic = os.path.join(home, "pic.png")
        make_picture(pic)
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            check(s.until(lambda: pixel_live(s), 5), "1016 is not live")
            box = kitty_box(bytes(s.raw))
            check(box.w == PIC_W and box.h == PIC_H, "the picture is not shown 1:1 (%dx%d px)" % (box.w, box.h))
            key(s, b"r")
            a, b = box.at(*RECT[0]), box.at(*RECT[1])
            drag(s, a, b)
            release(s, b)
            wait_quiet(s)
            key(s, b"x")
            check(s.until(lambda: crop_bar_up(s), 5), "X did not show the crop bar")
            check(wait_status(s, "outside a corner"), "the crop hint does not say how to turn: %r" % status_row(s))
            wait_quiet(s)

            # 1-based SGR pixels. The picture's centre is the pivot; the
            # report for pixel p stands for p + 0.5 (the editor's pointer).
            cx, cy = box.x + PIC_W / 2, box.y + PIC_H / 2
            src = lambda q: (q[0] - 1 + 0.5, q[1] - 1 + 0.5)
            p0 = (box.x - 20 + 1, box.y - 20 + 1)          # 19.5 px out past the top-left corner both ways
            near_corner = (box.x - 3 + 1, box.y - 3 + 1)    # within the corner's resize reach

            # Hover: the corner resizes, just beyond it the hand.
            mark = len(s.raw)
            s.send(sgr_mouse(35, *near_corner))
            s.pump(0.15)
            s.send(sgr_mouse(35, *p0))
            s.pump(0.15)
            shapes = pointer_shapes(bytes(s.raw), mark)
            check(shapes[-2:] == ["nwse-resize", "grab"],
                  "hovering the corner then outside it showed %r, not nwse-resize then grab" % shapes)

            # Drag in an arc: 5 degrees clockwise about the centre.
            mark = len(s.raw)
            s.send(sgr_mouse(0, *p0))
            s.pump(0.05)
            r = math.hypot(src(p0)[0] - cx, src(p0)[1] - cy)
            a0 = math.atan2(src(p0)[1] - cy, src(p0)[0] - cx)
            pts = []
            for i in range(1, 9):
                t = a0 + math.radians(5.0) * i / 8
                q = (int(round(cx + r * math.cos(t) - 0.5)) + 1, int(round(cy + r * math.sin(t) - 0.5)) + 1)
                pts.append(q)
                s.send(sgr_mouse(32, *q))
                s.pump(0.04)
            mid_want = turn_deci((cx, cy), src(p0), src(pts[-1]))
            check(s.until(lambda: deci_text(mid_want) in toolbar_row(s), 5),
                  "mid-drag the readout does not say %s: %r" % (deci_text(mid_want), toolbar_row(s)))
            check("Rotate " + deci_text(mid_want) in status_row(s), "mid-drag the status: %r" % status_row(s))
            # the pointer, with the hand closed, wherever the arc goes
            s.send(sgr_mouse(32, int(cx) + 1, int(cy) + 1))
            s.pump(0.1)
            s.send(sgr_mouse(32, *pts[-1]))
            s.pump(0.1)
            release(s, pts[-1])
            wait_quiet(s)
            want = turn_deci((cx, cy), src(p0), src(pts[-1]))
            check(45 <= want <= 55, "the arc sweeps %d tenths, not about 50" % want)
            check(deci_text(want) in toolbar_row(s), "the readout does not say %s: %r" % (deci_text(want), toolbar_row(s)))
            shapes = pointer_shapes(bytes(s.raw), mark)
            check(shapes and shapes[0] == "grabbing" and "move" not in shapes,
                  "while turning the pointer was %r (want grabbing throughout)" % shapes)
            check(DRAFT_UPLOAD.search(bytes(s.raw), mark) is not None, "the turning frame was never drawn")
            n_place = len(PLACE.findall(bytes(s.raw[mark:])))
            check(n_place == 0, "the picture was re-sent %d times while turning the frame" % n_place)
            check("●" in status_row(s), "a turned frame is no pending change")
            print("  hand outside the corner; an arc of 5° turned the frame %s" % deci_text(want))

            # Alt+Ctrl+drag from the picture's right edge, beside the shrunk
            # frame: the fallback, in whole degrees.
            q0 = (box.x + PIC_W - 10 + 1, int(cy) + 1)
            ra = src(q0)[0] - cx
            q1 = (int(round(cx + ra * math.cos(math.radians(1.26)) - 0.5)) + 1,
                  int(round(cy + ra * math.sin(math.radians(1.26)) - 0.5)) + 1)
            mark = len(s.raw)
            s.send(sgr_mouse(8 + 16, *q0))
            s.pump(0.05)
            for i in range(1, 4):
                q = (q0[0] + (q1[0] - q0[0]) * i // 3, q0[1] + (q1[1] - q0[1]) * i // 3)
                s.send(sgr_mouse(32 + 8 + 16, *q))
                s.pump(0.04)
            s.send(sgr_mouse(16, q1[0], q1[1], release=True))
            wait_quiet(s)
            want2 = turn_deci((cx, cy), src(q0), src(q1), d0=want, whole=True)
            check(want2 % 10 == 0 and want2 > want, "the Ctrl sweep gives %d tenths" % want2)
            check(deci_text(want2) in toolbar_row(s), "after Alt+Ctrl+drag the readout does not say %s: %r"
                  % (deci_text(want2), toolbar_row(s)))
            shapes = pointer_shapes(bytes(s.raw), mark)
            check(shapes and shapes[0] == "grabbing", "Alt+drag's pointer was %r" % shapes)
            print("  Alt+Ctrl+drag beside the frame: %s (whole degrees)" % deci_text(want2))

            # Apply, save, read back.
            key(s, ENTER)
            cw, ch, ang = wait_cropped(s)
            check(ang == deci_text(want2)[:-1], "the status says straightened %r, not %s" % (ang, deci_text(want2)))
            ew, eh = fit_size(PIC_W, PIC_H, want2)
            check(near(cw, ew, 2) and near(ch, eh, 2), "a %dx%d cut; a %s turn of the whole picture fits %dx%d"
                  % (cw, ch, deci_text(want2), ew, eh))
            wait_quiet(s)
            out = os.path.join(home, "turned.png")
            save_as(s, out, seed="pic-edited.png")
            check(wait_file(out), "Save As wrote nothing")
            check(wait_status(s, "Saved turned.png (PNG"), "no Saved status: %r" % status_row(s))
            fmt, im = load_rgb(out)
            check(fmt == "PNG" and im.size == (cw, ch), "turned.png is %s %r, the status said %dx%d" % (fmt, im.size, cw, ch))
            # the inscribed frame touches the picture's edges, where its
            # pale grey border is: no corner may be empty (black)
            pxs = im.load()
            for (x, y) in ((0, 0), (cw - 1, 0), (0, ch - 1), (cw - 1, ch - 1)):
                check(min(pxs[x, y]) >= 190, "corner (%d,%d) of the cut is %r, not the picture" % (x, y, pxs[x, y]))
            bb = red_bbox(im)
            check(bb is not None, "the rectangle is not in the cut")
            top, bot = bb[1] + (bb[3] - bb[1]) // 4, bb[1] + 3 * (bb[3] - bb[1]) // 4
            lean = min_red_x(im, bot) - min_red_x(im, top)
            expect = math.tan(math.radians(want2 / 10)) * (bot - top)
            check(near(lean, expect, 3), "the rectangle's left edge leans %d px over %d rows; turned %s: ~%.1f"
                  % (lean, bot - top, deci_text(want2), expect))
            print("  turned.png: %dx%d (fits %dx%d), the rectangle leaning %d px over %d rows (~%.1f)"
                  % (cw, ch, ew, eh, lean, bot - top, expect))
            keep(out)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def vm(pid):
    out = {}
    with open("/proc/%d/status" % pid) as f:
        for line in f:
            if line.startswith(("VmHWM", "VmRSS")):
                k, v = line.split(":")
                out[k] = int(v.split()[0]) / 1024.0
    return out


def scenario_cropmem():
    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
    src = os.path.join(root, "Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg")
    check(os.path.exists(src), "no %s" % src)
    home = new_home()
    try:
        pic = os.path.join(home, "starry.jpg")
        shutil.copy(src, pic)
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 30), "no kitty placement")
            wait_quiet(s, 1.0)
            enter_edit(s)
            key(s, b"x")
            check(s.until(lambda: crop_bar_up(s), 5), "X did not show the crop bar")
            wait_quiet(s, 1.0)
            before = vm(s.pid)
            print("  open + edit mode + frame: VmHWM %.1f MiB, VmRSS %.1f MiB" % (before["VmHWM"], before["VmRSS"]))
            for k in (b"]", b"]", b"]", b"}"):
                key(s, k)
            key(s, ENTER)
            cw, ch, ang = wait_cropped(s)
            wait_quiet(s, 1.0)
            m1 = vm(s.pid)
            print("  crop %dx%d %s°: VmHWM %.1f MiB, VmRSS %.1f MiB" % (cw, ch, ang, m1["VmHWM"], m1["VmRSS"]))
            key(s, CTRL_Z)
            check(wait_status(s, "Crop undone"), "Ctrl+Z said %r" % status_row(s))
            wait_quiet(s, 1.0)
            m2 = vm(s.pid)
            print("  undo: VmHWM %.1f MiB, VmRSS %.1f MiB" % (m2["VmHWM"], m2["VmRSS"]))
            key(s, CTRL_Y)
            check(wait_status(s, "Crop redone"), "Ctrl+Y said %r" % status_row(s))
            wait_quiet(s, 1.0)
            m3 = vm(s.pid)
            print("  redo: VmHWM %.1f MiB, VmRSS %.1f MiB" % (m3["VmHWM"], m3["VmRSS"]))
            print("  crop + undo + redo raised the peak by %.1f MiB" % (m3["VmHWM"] - before["VmHWM"]))
            s.pump(35.0)                       # past App.idleGcDelayUs: the idle collection
            m4 = vm(s.pid)
            print("  after the idle collection: VmRSS %.1f MiB" % m4["VmRSS"])
            out = os.path.join(home, "starry-crop.png")
            save_as(s, out)
            check(wait_file(out, 60), "Save As wrote nothing")
            check(wait_status(s, "Saved starry-crop.png", 60), "no Saved status: %r" % status_row(s))
            fmt, im = load_rgb(out)
            check(im.size == (cw, ch), "starry-crop.png is %r, the status said %dx%d" % (im.size, cw, ch))
            keep(out)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


SCENARIOS = [("kitty", "kitty: draw, type, undo/redo, save PNG and JPEG, copy", scenario_kitty),
             ("replace", "Ctrl+S Replace in place; Save As over a file asks", scenario_replace),
             ("sixel", "sixel: cell-precision drags, burnt-in draft", scenario_sixel),
             ("dumb", "dumb terminal: no image edit mode, no menu entry", scenario_dumb),
             ("fence", "1016 switches fenced by DECRQM; off under menus and dialogs", scenario_fence),
             ("decrqm4", "DECRQM 4 (permanently reset): no 1016, cell drags", scenario_decrqm4),
             ("dragown", "a drag owns the mouse: toolbar release, explorer", scenario_dragown),
             ("cancel", "Esc stops a write before it touches the file", scenario_cancel),
             ("crop", "kitty: crop and straighten, save, undo/redo, exact upright cut", scenario_crop),
             ("cropsix", "sixel: crop and straighten, save, undo to the source", scenario_cropsix),
             ("croprot", "kitty: turn the frame by dragging outside a corner, Alt+Ctrl+drag; save", scenario_croprot),
             ("cropmem", "VmHWM of crop + undo on the Van Gogh JPEG", scenario_cropmem)]

# Measurements, run only when named.
OPTIONAL = {"cropmem"}


def main():
    if not os.path.exists(pj.BINARY):
        print("build ./cmedit first (make)")
        return 1
    want = sys.argv[1:] or [k for k, _, _ in SCENARIOS if k not in OPTIONAL]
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
