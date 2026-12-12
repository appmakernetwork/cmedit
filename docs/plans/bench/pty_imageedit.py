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
HOVER_BRUSH_T = re.compile(rb"\x1b_Ga=t,f=32,q=2,i=99993")
HOVER_BRUSH_P = re.compile(rb"\x1b_Ga=p,q=2,C=1,i=99993")
HOVER_BRUSH_D = re.compile(rb"\x1b_Ga=d,d=i,q=2,i=99993")
HOVER_BRUSH_I_DEL = re.compile(rb"\x1b_Ga=d,d=I,q=2,i=99993")
HOVER_BRUSH_PLACE_FULL = re.compile(
    rb"\x1b\[(\d+);(\d+)H\x1b_Ga=p,q=2,C=1,i=99993,p=\d+,x=(\d+),y=(\d+),w=(\d+),h=(\d+),X=(\d+),Y=(\d+),z=\d+\x1b\\"
)
HOVER_CROSS_P = re.compile(rb"\x1b_Ga=p,q=2,C=1,i=99994")
SYNC_END = b"\x1b[?2026l"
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


def sixel_lit_pixels(raw, rows=ROWS, cols=COLS):
    """Replay the editor's output with true P2=1 sixel transparency semantics:
    a sixel pixel with bit=1 lights that screen pixel; a transparent pixel
    (bit=0) leaves the existing screen pixel untouched; writing a character to
    cell (r, c) (or REP/ED/EL/ECH) clears all pixels in that cell.
    Returns (buf, pw, ph) where buf[y * pw + x] is 1 iff pixel (x, y) is lit."""
    cw, ch = CELL
    pw, ph = cols * cw, rows * ch
    buf = bytearray(pw * ph)
    zero_row = bytes(cw)

    def clear_cell(r, c):
        if 0 <= r < rows and 0 <= c < cols:
            x0 = c * cw
            y0 = r * ch
            for dy in range(ch):
                off = (y0 + dy) * pw + x0
                buf[off:off + cw] = zero_row

    def draw_sixel(r, c, body):
        # Skip optional DECGRA raster header "Pan;Pad;Ph;Pv
        j, m = 0, len(body)
        if j < m and body[j] == ord('"'):
            j += 1
            while j < m and (48 <= body[j] <= 57 or body[j] == ord(';')):
                j += 1
        x0 = c * cw
        sx, sy = x0, r * ch
        while j < m:
            b = body[j]
            if b == ord('#'):
                j += 1
                while j < m and (48 <= body[j] <= 57 or body[j] == ord(';')):
                    j += 1
            elif b == ord('!'):
                j += 1
                cnt = 0
                while j < m and 48 <= body[j] <= 57:
                    cnt = cnt * 10 + (body[j] - 48)
                    j += 1
                if j < m:
                    bits = body[j] - 63
                    j += 1
                    if cnt > 0 and bits > 0:
                        ex = min(pw, sx + cnt)
                        if sx < ex:
                            span = b"\x01" * (ex - sx)
                            for bit in range(6):
                                if bits & (1 << bit):
                                    py = sy + bit
                                    if 0 <= py < ph:
                                        off = py * pw + sx
                                        buf[off:off + (ex - sx)] = span
                    sx += cnt
            elif b == ord('$'):
                sx = x0
                j += 1
            elif b == ord('-'):
                sx = x0
                sy += 6
                j += 1
            elif 63 <= b <= 126:
                bits = b - 63
                if bits > 0 and 0 <= sx < pw:
                    for bit in range(6):
                        if bits & (1 << bit):
                            py = sy + bit
                            if 0 <= py < ph:
                                buf[py * pw + sx] = 1
                sx += 1
                j += 1
            else:
                j += 1

    cy = cx = 0
    prev_ch = None
    i, n = 0, len(raw)
    while i < n:
        c = raw[i]
        if c == 0x1B:
            m = SIXEL_RUN.match(raw, i)
            if m:
                draw_sixel(cy, cx, m.group(1))
                i = m.end()
                continue
            m = STRING_SEQ.match(raw, i)
            if m:
                i = m.end()
                continue
            m = CSI_SEQ.match(raw, i)
            if m:
                params, final = m.group(1).decode("latin-1"), chr(m.group(2)[0])
                nums = [int(x) if x.isdigit() else None for x in params.split(";")]
                arg = lambda k, d=1: d if k >= len(nums) or nums[k] is None else nums[k]
                if params.startswith(("?", ">", "<", "=")):
                    pass
                elif final in "Hf":
                    cy, cx = arg(0) - 1, arg(1) - 1
                elif final == "b" and prev_ch is not None:
                    for _ in range(arg(0)):
                        clear_cell(cy, cx)
                        cx = min(cols - 1, cx + 1)
                elif final == "J" and arg(0, 0) == 2:
                    buf[:] = bytes(pw * ph)
                elif final == "K":
                    for x in range(cx, cols):
                        clear_cell(cy, x)
                elif final == "X":
                    for x in range(cx, min(cols, cx + arg(0))):
                        clear_cell(cy, x)
                i = m.end()
                continue
            i += 2
            continue
        if c == 0x0D:
            cx = 0
        elif c == 0x0A:
            cy = min(rows - 1, cy + 1)
        elif c >= 0x20 and c != 0x7F and not (0x80 <= c < 0xC0):
            clear_cell(cy, cx)
            prev_ch = c
            cx = min(cols - 1, cx + 1)
        i += 1
    return buf, pw, ph


def count_lit_rect(buf, pw, ph, x0, y0, x1, y1):
    x0, x1 = max(0, x0), min(pw, x1)
    y0, y1 = max(0, y0), min(ph, y1)
    total = 0
    for y in range(y0, y1):
        row_off = y * pw
        total += sum(buf[row_off + x0:row_off + x1])
    return total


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

def use_text_toolbar(s):
    # Most scenarios exercise specific toolbar clicks. The choice persists
    # when leaving and re-entering image edit mode in the same session.
    if not toolbar_up(s):
        key(s, TAB)
    check(s.until(lambda: toolbar_up(s), 5), "no text toolbar after Tab")


def enter_edit(s, kitty=True, names=True):
    mark = len(s.raw)
    key(s, b"e")
    use_text_toolbar(s)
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


def scenario_caret():
    """The text caret blinks independently of its draft and the picture."""
    for kitty in (True, False):
        home = new_home()
        try:
            pic = os.path.join(home, "caret.png")
            make_picture(pic)
            s = session(home, [pic], KITTY_REPLY if kitty else SIXEL_REPLY,
                        decrqm="track" if kitty else None)
            try:
                probe = PLACE if kitty else SIXEL
                check(s.until(lambda: probe.search(bytes(s.raw)) is not None, 15), "no picture")
                wait_quiet(s)
                enter_edit(s, kitty=kitty)
                box = (kitty_box if kitty else sixel_box)(bytes(s.raw))
                key(s, b"t")
                s.text_at = (box.at if kitty else box.cell)(0.3, 0.4)
                click(s, s.text_at)
                check(wait_font(s), "no annotation font")

                def idle():
                    mark = len(s.raw)
                    s.pump(1.42)
                    return bytes(s.raw[mark:])

                def changes(raw):
                    return (b"i=9997" in raw if kitty else SIXEL.search(raw) is not None)

                def check_blinks(index):
                    raw = idle()
                    if kitty:
                        check(b"Ga=d,d=i,q=2,i=%d" % index in raw and
                              b"Ga=p,q=2,C=1,i=%d," % index in raw, "missing caret hide/show")
                        check(not PLACE.search(raw) and not DRAFT_UPLOAD.search(raw),
                              "blink re-uploaded pixels")
                        if index == 99971:
                            check(b"i=99970" not in raw, "blink disturbed the letters")
                    else:
                        patches = list(SIXEL_RUN.finditer(raw))
                        check(len(patches) >= 2, "no sixel blink cycle")
                        check(patches[0].group(1) != patches[1].group(1), "identical sixel phases")
                        for patch in patches:
                            area = sixel_box(raw[:patch.end()])
                            check(area.w <= 3*CELL[0] and area.h <= 4*CELL[1],
                                  "blink repainted more than the caret patch")

                check_blinks(99970)  # empty message
                key(s, b"I")
                check_blinks(99971)  # one text tile followed by one caret tile
                key(s, b"\x1b[O")
                check(not changes(idle()), "caret continued on focus loss")
                mark = len(s.raw)
                key(s, b"\x1b[I")
                check(changes(bytes(s.raw[mark:])), "focus did not restore the caret")
                key(s, ENTER)
                wait_quiet(s, 0.2)
                check(not changes(idle()), "caret survived Enter")
                click(s, s.text_at)
                s.pump(0.15)
                key(s, ESC)
                wait_quiet(s, 0.2)
                check(not changes(idle()), "caret survived Esc")
            finally:
                s.close()
        finally:
            shutil.rmtree(home, ignore_errors=True)


def scenario_retype():
    """Compare an edited label with a fresh one, including after undo."""
    for kitty in (True, False):
        home = new_home()
        try:
            pic = os.path.join(home, "retype.png")
            make_picture(pic)
            s = session(home, [pic], KITTY_REPLY if kitty else SIXEL_REPLY,
                        decrqm="track" if kitty else None)
            try:
                probe = PLACE if kitty else SIXEL
                check(s.until(lambda: probe.search(bytes(s.raw)) is not None, 15), "no picture")
                wait_quiet(s)
                box = (kitty_box if kitty else sixel_box)(bytes(s.raw))
                key(s, b"e")
                key(s, b"t")
                point = box.at if kitty else box.cell
                s.text_at = point(.4, .4)

                def place(text):
                    click(s, s.text_at)
                    check(wait_font(s), "no annotation font")
                    s.type(text)
                    key(s, ENTER)
                    wait_quiet(s, .2)

                def export(name):
                    path = os.path.join(home, name + ".png")
                    save_as(s, path)
                    check(wait_file(path), "no " + name + " export")
                    wait_quiet(s, .2)
                    return load_rgb(path)[1].tobytes()

                place("ABA")
                expected = export("expected")
                key(s, CTRL_Z)
                place("AWWA")
                original = export("original")
                check(expected != original, "test labels did not differ")
                for cancel in (True, False):
                    where = point(.425, .44)
                    key(s, mouse(16, *where) + mouse(16, *where, release=True))
                    check(wait_status(s, "Edit text"), "Ctrl-click did not reopen text")
                    # From the end of AWWA, remove the two Ws and insert B.
                    for k in (b"\x1b[F", b"\x1b[D", b"\x7f", b"\x1b[D", b"\x1b[3~", b"B"):
                        key(s, k, .08)
                    key(s, ESC if cancel else ENTER)
                    if cancel:
                        check(export("cancelled") == original, "Esc changed the label")
                check(export("edited") == expected, "text correction left different pixels")
                key(s, CTRL_Z)
                check(export("undo") == original, "one undo did not restore the original")
            finally:
                s.close()
        finally:
            shutil.rmtree(home, ignore_errors=True)


def scenario_text_controls():
    """Toggle the text card during entry, restyle a placed label and save."""
    for kitty in (True, False):
        home = new_home()
        try:
            pic = os.path.join(home, "text.png")
            make_picture(pic)
            s = session(home, [pic], KITTY_REPLY if kitty else SIXEL_REPLY,
                        decrqm="track" if kitty else None)
            try:
                probe = PLACE if kitty else SIXEL
                check(s.until(lambda: probe.search(bytes(s.raw)) is not None, 15), "no picture")
                wait_quiet(s)
                box = (kitty_box if kitty else sixel_box)(bytes(s.raw))
                key(s, b"e")
                check(wait_status(s, "Edit: drag to draw"), "no edit hint")

                def button(col, row, width=None):
                    mark = len(s.raw)
                    pt = ((1+col)*8+4, (2+row)*16+8) if kitty else (col+2, row+3)
                    click(s, pt)
                    wait_quiet(s, 0.15)
                    if width:
                        out = bytes(s.raw[mark:])
                        # A small caret patch can follow the panel in the same frame.
                        check((b"i=99998" in out and (b"s=%d,v=352" % width) in out
                               if kitty else any(m.group(1).startswith(b'"1;1;%d;352' % width)
                                                 for m in SIXEL_RUN.finditer(out))),
                              "text panel width should be %d" % width)

                button(2, 7, 80)
                button(2, 7, 304)
                s.text_at = (box.at if kitty else box.cell)(0.77, 0.5)
                click(s, s.text_at)
                check(wait_font(s), "no annotation font")
                s.type("AV")
                wait_quiet(s, 0.15)
                button(2, 7, 80)
                button(2, 7, 304)
                button(29, 5)   # Mono
                button(29, 7)   # Italic
                button(27, 11)  # Right align
                button(14, 14)  # No outline
                button(35, 18)  # Increase spacing
                button(36, 0, 80)
                check("Place" in s.screen.text(), "text card committed the draft early")
                s.type("t")
                key(s, ENTER)
                wait_quiet(s)
                out = os.path.join(home, "label.png")
                save_as(s, out)
                check(wait_file(out), "no exported text")
                wait_quiet(s)
                _, im = load_rgb(out)
                x, y = int(.77*PIC_W), int(.5*PIC_H)
                check(red_count(im, x-70, y-10, x+6, y+45) > 45, "missing right-aligned label")
                check(red_count(im, x+9, 0, PIC_W, PIC_H) == 0, "label extended past its anchor")
                if kitty:
                    ink = [(i, j) for j in range(y, y+35) for i in range(x-65, x) if is_red(im.getpixel((i,j)))]
                    key(s, b"v")
                    click(s, box.at(ink[0][0]/PIC_W, ink[0][1]/PIC_H))
                    check(wait_status(s, "Drag to move"), "could not select placed label")
                    button(2, 7, 304)
                    button(15, 3)  # Change to sans
                    button(21, 11)  # Centre
                    key(s, CTRL_Z)
                    key(s, CTRL_Z)
                    restored = os.path.join(home, "restored.png")
                    save_as(s, restored)
                    check(wait_file(restored) and load_rgb(restored)[1].tobytes() == im.tobytes(),
                          "undo did not restore the original text style")
            finally:
                s.close()
        finally:
            shutil.rmtree(home, ignore_errors=True)


def scenario_palette():
    """A title drag crosses the photo, with no stroke or full-size re-upload."""
    for kitty in (True, False):
        home = new_home()
        try:
            pic = os.path.join(home, "pic.png")
            make_picture(pic)
            s = session(home, [pic], KITTY_REPLY if kitty else SIXEL_REPLY,
                        decrqm="track" if kitty else None)
            try:
                probe = PLACE if kitty else SIXEL
                check(s.until(lambda: probe.search(bytes(s.raw)) is not None, 15), "no picture")
                wait_quiet(s)
                mark = len(s.raw)
                key(s, b"e")
                check(wait_status(s, "Edit: drag to draw"), "no edit hint")
                wait_quiet(s)
                check(not toolbar_up(s) and "Rect" not in toolbar_row(s),
                      "text toolbar appeared alongside default palette")
                check((b"i=99998" in s.raw[mark:] if kitty else sixel_box(bytes(s.raw[mark:])).w == 80),
                      "E did not open the palette")
                use_text_toolbar(s)
                wait_quiet(s)
                before = sixel_cells(bytes(s.raw))[0] if not kitty else None

                def send(data):
                    mark = len(s.raw)
                    key(s, data)
                    wait_quiet(s, 0.15)
                    return bytes(s.raw[mark:])

                def mouse(code, col, row, release=False):
                    if kitty:
                        col, row = col * CELL[0] + 4, row * CELL[1] + 8
                    else:
                        col, row = col + 1, row + 1
                    return sgr_mouse(code, col, row, release)

                upload = b"Ga=t,f=32,q=2,i=99998"
                place = b"Ga=p,q=2,C=1,i=99998"
                opened = send(TAB)
                check(not toolbar_up(s), "Tab left both toolbars visible")
                if kitty:
                    check(upload in opened and place in opened, "no kitty tools layer")
                else:
                    box = sixel_box(opened)
                    check((box.w, box.h) == (80, 352), "wrong sixel palette size")
                moved = send(mouse(0, 5, 2) + mouse(32, 44, 14) + mouse(0, 44, 14, True))
                if kitty:
                    check(place in moved and upload not in moved and not PLACE.search(moved),
                          "moving the palette should only move its placement")
                else:
                    box = sixel_box(moved)
                    check((box.x, box.y) == (40*8, 14*16), "wrong sixel drag offset")
                picked = send(mouse(0, 42, 15) + mouse(0, 42, 15, True))
                check((upload in picked if kitty else SIXEL.search(picked)), "tool did not repaint")
                expanded = send(mouse(0, 45, 30) + mouse(0, 45, 30, True))
                check((b"s=304,v=352" in expanded if kitty else sixel_box(expanded).w == 304),
                      "secondary colour did not expand the palette")
                # Drag in the saturation/value field and the hue strip.
                # The picker must retain capture even outside its bounds.
                for row in (18, 22):
                    send(mouse(0, 57, row))
                    preview = send(mouse(32, 66, row))
                    check((upload in preview if kitty else SIXEL.search(preview)),
                          "colour drag did not preview")
                    send(mouse(0, 80, row, True))
                send(mouse(0, 57, 33) + mouse(0, 57, 33, True))
                swapped = send(b"w")
                check((upload in swapped if kitty else SIXEL.search(swapped)), "swap did not repaint")
                send(mouse(0, 48, 30) + mouse(0, 48, 30, True))
                folded = send(mouse(0, 76, 14) + mouse(0, 76, 14, True))
                check((b"s=80,v=352" in folded if kitty else sixel_box(folded).w == 80),
                      "picker close button should only fold the colour card")
                closed = send(mouse(0, 48, 14) + mouse(0, 48, 14, True))
                check(toolbar_up(s), "closing the palette did not restore the text toolbar")
                if kitty:
                    # Restoring the toolbar can reposition the whole image,
                    # which removes all Kitty layers in one command.
                    check((b"Ga=d,d=I,q=2,i=99998" in closed or b"Ga=d,d=A" in closed)
                          and place not in closed, "palette did not close")
                else:
                    check(SIXEL.search(closed) and sixel_cells(bytes(s.raw))[0] == before,
                          "old sixel panel was not restored")
                key(s, b"e")
                key(s, CTRL_Q)
                check(s.wait_exit(5), "palette left an unintended edit")
            finally:
                s.close()
        finally:
            shutil.rmtree(home, ignore_errors=True)


def scenario_workshop():
    """Move and erase a shape, then check two filters in the exported PNG."""
    home = new_home()
    try:
        pic = os.path.join(home, "pattern.png")
        make_pattern(pic)
        original = load_rgb(pic)[1]
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no picture")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))

            def gesture(tool, start, end):
                key(s, tool)
                a, b = box.at(*start), box.at(*end)
                drag(s, a, b, steps=3)
                release(s, b)
                wait_quiet(s, 0.3)

            key(s, b"f")
            gesture(b"r", (.1, .1), (.2, .3))
            gesture(b"v", (.15, .2), (.35, .2))
            check("Duplicate" in s.screen.text(), "move did not retain the selected annotation")
            key(s, b"d")
            click(s, box.at(.35, .2))
            check(wait_status(s, "erased"), "eraser missed the moved annotation")
            key(s, CTRL_Z)
            key(s, CTRL_Y)
            gesture(b"b", (.5, .2), (.65, .6))
            check(wait_status(s, "Blur applied"), "blur job failed: " + status_row(s))
            gesture(b"i", (.7, .2), (.9, .6))
            check(wait_status(s, "Pixelate applied"), "pixelate job failed: " + status_row(s))
            key(s, b"\t")
            out = os.path.join(home, "workshop.png")
            save_as(s, out)
            check(wait_file(out), "no exported PNG")
            wait_quiet(s)
            result = load_rgb(out)[1]
            check(result.crop((0, 0, 225, 240)).tobytes() == original.crop((0, 0, 225, 240)).tobytes(),
                  "erased drawing, selection or palette leaked into the export")
            for rect in [(250, 70, 290, 120), (350, 70, 410, 120)]:
                check(result.crop(rect).tobytes() != original.crop(rect).tobytes(), "filter missing in export")
            check(result.getpixel((337, 49)) == result.getpixel((338, 50)), "pixel block is not uniform")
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
            use_text_toolbar(s)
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
            pen = col_of(s, 1, "P M")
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




# ---------------------------------------------------------------- retouch, transforms, context menu

DOWN = b"\x1b[B"
UP = b"\x1b[A"


def right_click(s, pt):
    """Right-press + release at SGR coordinates @pt@ (pixels or cells)."""
    s.send(sgr_mouse(2, *pt))
    s.pump(0.03)
    s.send(sgr_mouse(2, pt[0], pt[1], release=True))


def alt_click(s, pt):
    """Alt+left-click at SGR coordinates @pt@."""
    s.send(sgr_mouse(8, *pt))
    s.pump(0.03)
    s.send(sgr_mouse(8, pt[0], pt[1], release=True))


def pick_ctx_item(s, label):
    """Navigate an open context menu to the row containing @label@ and press Enter."""
    check(s.wait_screen(label, 5), "context menu does not show %r" % label)

    def locate():
        # The label can show before the rest of the frame has arrived (the
        # emulator does not hold output for synchronized updates), so the
        # box is read only once both borders and the label's row are there.
        lines = ["".join(s.screen.grid[r]) for r in range(ROWS)]
        top_r = next((r for r, ln in enumerate(lines) if "\u250c" in ln and "\u2510" in ln), None)
        bot_r = next((r for r in range(ROWS - 1, -1, -1) if "\u2514" in lines[r] and "\u2518" in lines[r]), None)
        if top_r is None or bot_r is None or top_r >= bot_r:
            return None
        item_rows = [r for r in range(top_r + 1, bot_r)
                     if "\u2502" in lines[r] and "\u251c" not in lines[r]]
        target = next((i for i, r in enumerate(item_rows) if label in lines[r]), None)
        return None if target is None else target

    found = []
    check(s.until(lambda: found.append(locate()) or found[-1] is not None, 5),
          "could not locate %r in a complete context menu" % label)
    target = found[-1]
    for _ in range(target):
        key(s, DOWN, 0.04)
    key(s, ENTER, 0.1)


def make_blemish_picture(path, size=(PIC_W, PIC_H)):
    """A smooth warm sky gradient with a stark dark-red synthetic blemish at its centre."""
    w, h = size
    im = PILImage.new("RGB", (w, h))
    px = im.load()
    for y in range(h):
        for x in range(w):
            r = 140 + (x * 60) // w
            g = 170 + (y * 45) // h
            b = 205 - (y * 30) // h
            px[x, y] = (r, g, b)
    # Dark blemish circle of radius 10 at the centre
    cx, cy = w // 2, h // 2
    for y in range(cy - 10, cy + 11):
        for x in range(cx - 10, cx + 11):
            if (x - cx) ** 2 + (y - cy) ** 2 <= 100:
                px[x, y] = (20, 15, 25)
    im.save(path, "PNG")


def make_clone_picture(path, size=(PIC_W, PIC_H)):
    """Left half soft cream with a bright blue-and-yellow bullseye badge; right half plain cream."""
    w, h = size
    im = PILImage.new("RGB", (w, h), (235, 232, 220))
    px = im.load()
    cx, cy = w // 4, h // 2
    for y in range(cy - 22, cy + 23):
        for x in range(cx - 22, cx + 23):
            d2 = (x - cx) ** 2 + (y - cy) ** 2
            if d2 <= 100:
                px[x, y] = (240, 200, 30)
            elif d2 <= 484:
                px[x, y] = (30, 110, 220)
    im.save(path, "PNG")


def mean_rgb(im, x0, y0, x1, y1):
    px = im.load()
    sr = sg = sb = n = 0
    for y in range(max(0, y0), min(im.size[1], y1)):
        for x in range(max(0, x0), min(im.size[0], x1)):
            r, g, b = px[x, y]
            sr += r; sg += g; sb += b; n += 1
    return (sr / max(1, n), sg / max(1, n), sb / max(1, n))


def scenario_healauto():
    """1. Auto spot heal over a synthetic blemish on a smooth gradient (kitty + sixel check)."""
    home = new_home()
    try:
        pic = os.path.join(home, "blemish.png")
        make_blemish_picture(pic)
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            key(s, b"h")
            check(wait_status(s, "Heal: auto"), "H did not enter Heal: auto: %r" % status_row(s))
            # Size up to 40 px diameter (20 px radius) to cover the 10 px radius blemish cleanly.
            for _ in range(16):
                key(s, b"]", 0.03)
            mark = len(s.raw)
            a, b = box.at(0.47, 0.50), box.at(0.53, 0.50)
            drag(s, a, b)
            check(s.until(lambda: DRAFT_UPLOAD.search(bytes(s.raw), mark) is not None, 5),
                  "spot heal drag did not upload translucent mask draft layer")
            check(len(PLACE.findall(bytes(s.raw[mark:]))) == 0, "base picture re-sent during spot heal drag")
            release(s, b)
            check(wait_status(s, "Heal applied", 15), "spot heal did not land: %r" % status_row(s))
            wait_quiet(s)
            out = os.path.join(home, "healed_auto.png")
            save_as(s, out)
            check(wait_file(out), "Save As wrote nothing")
            _, im = load_rgb(out)
            # Surroundings around (240, 120) are ~(170, 192, 190); blemish was (20, 15, 25).
            bg = mean_rgb(im, PIC_W // 2 + 30, PIC_H // 2 - 10, PIC_W // 2 + 50, PIC_H // 2 + 10)
            healed = mean_rgb(im, PIC_W // 2 - 6, PIC_H // 2 - 6, PIC_W // 2 + 6, PIC_H // 2 + 6)
            diff = max(abs(healed[i] - bg[i]) for i in range(3))
            check(diff < 22, "healed centre %r differs too much from surroundings %r (diff=%.1f)" % (healed, bg, diff))
            print("  healed_auto.png: centre=%r bg=%r max_diff=%.1f" % (tuple(round(v, 1) for v in healed), tuple(round(v, 1) for v in bg), diff))
            keep(pic, out)
            quit_unsaved(s)
        finally:
            s.close()

        # Quick sixel spot-heal sanity check
        s2 = session(home, [pic], SIXEL_REPLY, decrqm=None)
        try:
            check(s2.until(lambda: SIXEL.search(bytes(s2.raw)) is not None, 15), "no sixel image")
            wait_quiet(s2)
            enter_edit(s2, kitty=False)
            sbox = sixel_box(bytes(s2.raw))
            key(s2, b"h")
            for _ in range(16):
                key(s2, b"]", 0.03)
            mark = len(s2.raw)
            a, b = sbox.cell(0.47, 0.50), sbox.cell(0.53, 0.50)
            drag(s2, a, b, steps=3)
            check(s2.until(lambda: SIXEL.search(bytes(s2.raw), mark) is not None, 10),
                  "sixel spot heal drag was not burnt into preview")
            release(s2, b)
            check(wait_status(s2, "Heal applied", 15), "sixel spot heal did not land: %r" % status_row(s2))
            print("  sixel spot heal preview + commit OK")
            quit_unsaved(s2)
        finally:
            s2.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_clone():
    """2. Clone with Alt+click source, live preview draft layer, drag, save and verify copied pixels."""
    home = new_home()
    try:
        pic = os.path.join(home, "clone_src.png")
        make_clone_picture(pic)
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            key(s, b"s")
            check(wait_status(s, "Clone"), "S did not pick Clone: %r" % status_row(s))
            for _ in range(18):
                key(s, b"]", 0.03)
            # Alt+click on the bullseye badge at (0.25, 0.50)
            alt_click(s, box.at(0.25, 0.50))
            check(wait_status(s, "Source set", 5), "Alt+click did not set source: %r" % status_row(s))
            wait_quiet(s)
            # Drag on the plain right half around (0.75, 0.50)
            mark = len(s.raw)
            a, b = box.at(0.75, 0.50), box.at(0.77, 0.50)
            drag(s, a, b)
            check(s.until(lambda: DRAFT_UPLOAD.search(bytes(s.raw), mark) is not None, 5),
                  "clone drag did not upload live preview draft layer")
            check(len(PLACE.findall(bytes(s.raw[mark:]))) == 0, "base picture re-sent during clone drag")
            release(s, b)
            check(wait_status(s, "Clone applied", 15), "clone stroke did not land: %r" % status_row(s))
            wait_quiet(s)
            out = os.path.join(home, "cloned.png")
            save_as(s, out)
            check(wait_file(out), "Save As wrote nothing")
            _, im = load_rgb(out)
            # The yellow/blue bullseye should now appear near (0.75 * PIC_W, 0.50 * PIC_H).
            px = im.load()
            dx, dy = int(0.75 * PIC_W), int(0.50 * PIC_H)
            yellow = sum(1 for y in range(dy - 15, dy + 16) for x in range(dx - 15, dx + 16)
                         if px[x, y][0] > 200 and px[x, y][1] > 160 and px[x, y][2] < 100)
            blue = sum(1 for y in range(dy - 25, dy + 26) for x in range(dx - 25, dx + 26)
                       if px[x, y][2] > 170 and px[x, y][0] < 100)
            check(yellow > 80 and blue > 120,
                  "cloned bullseye missing at (%d,%d): yellow=%d blue=%d" % (dx, dy, yellow, blue))
            print("  cloned.png: yellow=%d blue=%d pixels copied to right half" % (yellow, blue))
            keep(pic, out)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_ctxheal():
    """3. Set source via right-click context menu and heal from source."""
    home = new_home()
    try:
        pic = os.path.join(home, "blemish2.png")
        make_blemish_picture(pic)
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            key(s, b"h")
            for _ in range(16):
                key(s, b"]", 0.03)
            # Right-click clean sky at (0.70, 0.50) -> Set Source Here
            right_click(s, box.at(0.70, 0.50))
            pick_ctx_item(s, "Set Source Here")
            check(wait_status(s, "Source set", 5), "Set Source Here failed: %r" % status_row(s))
            check("Heal: from source" in status_row(s), "status does not say Heal: from source: %r" % status_row(s))
            wait_quiet(s)
            # Drag across the blemish at centre
            a, b = box.at(0.47, 0.50), box.at(0.53, 0.50)
            drag(s, a, b)
            release(s, b)
            check(wait_status(s, "Heal applied", 15), "heal from source did not land: %r" % status_row(s))
            wait_quiet(s)
            out = os.path.join(home, "healed_src.png")
            save_as(s, out)
            check(wait_file(out), "Save As wrote nothing")
            _, im = load_rgb(out)
            bg = mean_rgb(im, PIC_W // 2 + 30, PIC_H // 2 - 10, PIC_W // 2 + 50, PIC_H // 2 + 10)
            healed = mean_rgb(im, PIC_W // 2 - 6, PIC_H // 2 - 6, PIC_W // 2 + 6, PIC_H // 2 + 6)
            diff = max(abs(healed[i] - bg[i]) for i in range(3))
            check(diff < 22, "source-healed centre %r differs from bg %r (diff=%.1f)" % (healed, bg, diff))
            print("  healed_src.png: centre=%r bg=%r max_diff=%.1f" % (tuple(round(v, 1) for v in healed), tuple(round(v, 1) for v in bg), diff))
            keep(out)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_rotate():
    """4. Right-click -> Rotate Right 90 -> save (check swapped dims + exact pixels) -> Undo -> exact restore."""
    home = new_home()
    try:
        pic = os.path.join(home, "pat.png")
        make_pattern(pic, size=(320, 200))
        _, orig_im = load_rgb(pic)
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            right_click(s, box.at(0.50, 0.50))
            pick_ctx_item(s, "Rotate Right 90\u00b0")
            check(wait_status(s, "Rotate Right 90\u00b0", 15), "Rotate Right did not finish: %r" % status_row(s))
            wait_quiet(s)
            rot_png = os.path.join(home, "rotated.png")
            save_as(s, rot_png)
            check(wait_file(rot_png), "Save As wrote nothing")
            _, rot_im = load_rgb(rot_png)
            check(rot_im.size == (200, 320), "rotated dims %r, want (200, 320)" % (rot_im.size,))
            expected_rot = orig_im.transpose(PILImage.ROTATE_270)
            check(rot_im.tobytes() == expected_rot.tobytes(), "rotated pixels do not match exact 90 CW rotation")
            # Undo: restores exact original pixels!
            key(s, CTRL_Z)
            check(wait_status(s, "Rotate Right 90\u00b0 undone", 10), "Ctrl+Z did not undo rotation: %r" % status_row(s))
            wait_quiet(s)
            undo_png = os.path.join(home, "rot_undo.png")
            save_as(s, undo_png)
            check(wait_file(undo_png), "Save As after undo wrote nothing")
            _, undo_im = load_rgb(undo_png)
            check(undo_im.size == (320, 200) and undo_im.tobytes() == orig_im.tobytes(),
                  "undo after rotation did not restore exact original pixels")
            print("  rotated.png: 200x320 exact CW rotation; Ctrl+Z restored 320x200 bit-exactly")
            keep(pic, rot_png)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_resize():
    """5. Resize... through the dialog to 50%, save, and verify exact halved dimensions."""
    home = new_home()
    try:
        pic = os.path.join(home, "res.png")
        make_picture(pic, size=(400, 240))
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            right_click(s, box.at(0.50, 0.50))
            pick_ctx_item(s, "Resize\u2026")
            check(s.wait_screen("Resize Image", 5), "Resize dialog did not open")
            # Tab twice from Width -> Height -> Percent, clear "100", type "50"
            key(s, TAB, 0.05)
            key(s, TAB, 0.05)
            for _ in range(4):
                key(s, b"\x7f", 0.03)
            key(s, b"5", 0.05)
            key(s, b"0", 0.05)
            check(s.wait_screen("200\u00d7120", 3), "Resize dialog did not live-sync 200x120")
            key(s, ENTER, 0.1)
            check(wait_status(s, "Resized to 200\u00d7120", 15), "Resize did not land: %r" % status_row(s))
            wait_quiet(s)
            out = os.path.join(home, "resized.png")
            save_as(s, out)
            check(wait_file(out), "Save As wrote nothing")
            _, im = load_rgb(out)
            check(im.size == (200, 120), "resized.png is %r, expected (200, 120)" % (im.size,))
            print("  resized.png: 200x120 (50%)")
            keep(out)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_eyedropper():
    """6. Eyedropper picks colour under click into toolbar's current colour and draws with it."""
    home = new_home()
    try:
        pic = os.path.join(home, "drop.png")
        im0 = PILImage.new("RGB", (PIC_W, PIC_H), (255, 255, 255))
        px0 = im0.load()
        # Paint a vivid teal (#10c0b0) patch on the left third
        for y in range(PIC_H):
            for x in range(PIC_W // 3):
                px0[x, y] = (16, 192, 176)
        im0.save(pic, "PNG")
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            right_click(s, box.at(0.15, 0.50))
            pick_ctx_item(s, "Pick Colour Here")
            check(wait_status(s, "#10c0b0", 5), "eyedropper status did not report #10c0b0: %r" % status_row(s))
            # Check toolbar's custom swatch cell (#) is now active (marked with ‹›) or painted with #10c0b0
            check(s.until(lambda: "\u2039" in toolbar_row(s) and "#" in toolbar_row(s), 3),
                  "toolbar does not show custom swatch")
            # Draw a filled box on the white right half with the picked colour and verify its pixels!
            key(s, b"r")
            key(s, b"f")
            a, b = box.at(0.60, 0.30), box.at(0.85, 0.70)
            drag(s, a, b)
            release(s, b)
            wait_quiet(s)
            out = os.path.join(home, "eyedrop.png")
            save_as(s, out)
            check(wait_file(out), "Save As wrote nothing")
            _, im = load_rgb(out)
            got = im.load()[int(0.72 * PIC_W), int(0.50 * PIC_H)]
            check(got == (16, 192, 176), "filled box pixel is %r, expected (16, 192, 176)" % (got,))
            print("  eyedrop.png: picked #10c0b0 and drew filled box with exact colour %r" % (got,))
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_mixedundo():
    """7. Undo across a mixed history: rect -> spot heal -> rotate CW -> resize 50% -> undo x4 -> original."""
    home = new_home()
    try:
        pic = os.path.join(home, "mix.png")
        make_blemish_picture(pic, size=(320, 200))
        _, orig_im = load_rgb(pic)
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            # 1. Draw a box in the far top-left (outside Spot Heal's search window,
            # so step 2 leaves it as a vector and step 3 Rotate flattens it).
            key(s, b"r")
            drag(s, box.at(0.01, 0.01), box.at(0.07, 0.08))
            release(s, box.at(0.07, 0.08))
            wait_quiet(s)
            # 2. Spot heal at centre
            key(s, b"h")
            drag(s, box.at(0.48, 0.50), box.at(0.52, 0.50))
            release(s, box.at(0.52, 0.50))
            check(wait_status(s, "Heal applied", 15), "heal failed: %r" % status_row(s))
            wait_quiet(s)
            # 3. Rotate Right 90 (with annotation -> flattens + StepBase)
            right_click(s, box.at(0.50, 0.50))
            pick_ctx_item(s, "Rotate Right 90\u00b0")
            check(wait_status(s, "Rotate Right 90\u00b0", 15), "rotate failed: %r" % status_row(s))
            wait_quiet(s)
            # 4. Resize to 50% (100x160)
            box2 = kitty_box(bytes(s.raw))
            right_click(s, box2.at(0.50, 0.50))
            pick_ctx_item(s, "Resize\u2026")
            check(s.wait_screen("Resize Image", 5), "Resize dialog did not open")
            key(s, TAB, 0.05)
            key(s, TAB, 0.05)
            for _ in range(4):
                key(s, b"\x7f", 0.03)
            key(s, b"5", 0.05)
            key(s, b"0", 0.05)
            key(s, ENTER, 0.1)
            check(wait_status(s, "Resized to 100\u00d7160", 15), "resize failed: %r" % status_row(s))
            wait_quiet(s)
            # Undo all 4 steps!
            key(s, CTRL_Z)
            check(wait_status(s, "Resize undone", 10), "undo 1 (resize): %r" % status_row(s))
            key(s, CTRL_Z)
            check(wait_status(s, "Rotate Right 90\u00b0 undone", 10), "undo 2 (rotate): %r" % status_row(s))
            key(s, CTRL_Z)
            check(wait_status(s, "Heal undone", 10), "undo 3 (heal): %r" % status_row(s))
            key(s, CTRL_Z)
            wait_quiet(s)
            check("\u25cf" not in status_row(s), "after undoing all 4 steps picture is still dirty: %r" % status_row(s))
            out = os.path.join(home, "mix_restored.png")
            save_as(s, out)
            check(wait_file(out), "Save As wrote nothing")
            _, im = load_rgb(out)
            check(im.size == (320, 200) and im.tobytes() == orig_im.tobytes(),
                  "after undoing mixed history, pixels do not match original bit-exactly")
            print("  mixed history (rect -> heal -> rotate -> resize -> undo x4) restored bit-exact original")
            key(s, CTRL_Q)
            check(s.wait_exit(10), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_retouchmem():
    """Optional benchmark: VmHWM for 20 heals + 50% resize + undo on the Van Gogh JPEG."""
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
            key(s, b"h")
            check(wait_status(s, "Heal: auto"), "H did not enter Heal: auto")
            wait_quiet(s, 0.5)
            before = vm(s.pid)
            print("  open + edit mode: VmHWM %.1f MiB, VmRSS %.1f MiB" % (before["VmHWM"], before["VmRSS"]))
            box = kitty_box(bytes(s.raw))
            for i in range(20):
                fx = 0.15 + 0.035 * (i % 10)
                fy = 0.25 + 0.40 * (i // 10)
                a, b = box.at(fx, fy), box.at(fx + 0.02, fy + 0.01)
                drag(s, a, b, steps=3)
                release(s, b)
                check(wait_status(s, "Heal applied", 20), "heal %d failed: %r" % (i + 1, status_row(s)))
                s.pump(0.05)
            wait_quiet(s, 0.5)
            m_heals = vm(s.pid)
            print("  after 20 heals: VmHWM %.1f MiB, VmRSS %.1f MiB" % (m_heals["VmHWM"], m_heals["VmRSS"]))
            # Resize to 50%
            right_click(s, box.at(0.50, 0.50))
            pick_ctx_item(s, "Resize\u2026")
            check(s.wait_screen("Resize Image", 5), "Resize dialog did not open")
            key(s, TAB, 0.05)
            key(s, TAB, 0.05)
            for _ in range(4):
                key(s, b"\x7f", 0.03)
            key(s, b"5", 0.05)
            key(s, b"0", 0.05)
            key(s, ENTER, 0.1)
            check(wait_status(s, "Resized to", 30), "resize failed: %r" % status_row(s))
            wait_quiet(s, 0.5)
            m_resize = vm(s.pid)
            print("  after 50%% resize: VmHWM %.1f MiB, VmRSS %.1f MiB" % (m_resize["VmHWM"], m_resize["VmRSS"]))
            # Undo resize + 5 heals
            key(s, CTRL_Z)
            check(wait_status(s, "Resize undone", 15), "undo resize failed: %r" % status_row(s))
            for _ in range(5):
                key(s, CTRL_Z, 0.1)
            wait_quiet(s, 0.5)
            m_undo = vm(s.pid)
            print("  after undo (resize + 5 heals): VmHWM %.1f MiB, VmRSS %.1f MiB" % (m_undo["VmHWM"], m_undo["VmRSS"]))
            print("  delta VmHWM: +%.1f MiB" % (m_undo["VmHWM"] - before["VmHWM"]))
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def make_big_blemish_picture(path, size, blemishes):
    """A smooth gradient (built by scaling, not per pixel: these pictures are
    megapixels) with dark round blemishes at @blemishes@ ((x, y, r) in pixels)."""
    from PIL import ImageDraw
    w, h = size
    gx = PILImage.linear_gradient("L").rotate(90).resize((w, h))
    gy = PILImage.linear_gradient("L").resize((w, h))
    r = gx.point(lambda v: 140 + v * 60 // 255)
    g = gy.point(lambda v: 170 + v * 45 // 255)
    b = gy.point(lambda v: 205 - v * 30 // 255)
    im = PILImage.merge("RGB", (r, g, b))
    d = ImageDraw.Draw(im)
    for (cx, cy, rad) in blemishes:
        d.ellipse((cx - rad, cy - rad, cx + rad, cy + rad), fill=(20, 15, 25))
    im.save(path, "PNG")


def blemish_left(im, cx, cy, rad):
    """How many pixels inside a blemish's circle are still dark."""
    px = im.load()
    n = 0
    for y in range(cy - rad, cy + rad + 1, 2):
        for x in range(cx - rad, cx + rad + 1, 2):
            if (x - cx) ** 2 + (y - cy) ** 2 <= rad * rad and sum(px[x, y]) < 200:
                n += 1
    return n


def scenario_bigheal():
    """Heal at the largest brush (250 px diameter = 125 px radius) on a big
    picture shown small: a single click clears a 35 px blemish cleanly with
    no ring, and a long diagonal drag stops growing at the heal area cap with
    a plain-language warning, keeping the stroke so far, which then lands."""
    home = new_home()
    try:
        W, H = 4000, 2000
        pic = os.path.join(home, "bigheal.png")
        make_big_blemish_picture(pic, (W, H), [(1000, 1000, 35)])
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 30), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            key(s, b"h")
            check(wait_status(s, "Heal: auto"), "H did not pick Heal: auto: %r" % status_row(s))
            # Step beyond the last rung to verify clamping at the current maximum.
            for _ in range(32):
                key(s, b"]", 0.03)
            check(wait_status(s, "Size 250 px"), "did not reach Size 250 px: %r" % status_row(s))
            # One click on the blemish with the 250 px (125 px radius) brush.
            click(s, box.at(1000 / W, 1000 / H))
            check(wait_status(s, "Heal applied", 30), "a big-brush click did not heal: %r" % status_row(s))
            check("Could not" not in status_row(s), "the heal failed: %r" % status_row(s))
            wait_quiet(s)
            # A long diagonal drag across the picture: capped, warned, kept.
            a, b = box.at(0.50, 0.20), box.at(0.90, 0.70)
            drag(s, a, b, steps=12)
            check(wait_status(s, "Heal strokes are limited", 5),
                  "no warning at the heal cap: %r" % status_row(s))
            release(s, b)
            check(wait_status(s, "Heal applied", 30), "the capped stroke was lost: %r" % status_row(s))
            wait_quiet(s)
            out = os.path.join(home, "bigheal_out.png")
            save_as(s, out)
            check(wait_file(out, 30), "Save As wrote nothing")
            _, im = load_rgb(out)
            check(im.size == (W, H), "saved size %r" % (im.size,))
            left = blemish_left(im, 1000, 1000, 35)
            check(left == 0, "%d dark pixels of the blemish are left" % left)
            # No ring either: within and just past the blemish the result must
            # match the clean gradient.
            clean = os.path.join(home, "bigheal_clean.png")
            make_big_blemish_picture(clean, (W, H), [])
            _, cim = load_rgb(clean)
            px, cpx = im.load(), cim.load()
            worst = max(max(abs(px[x, y][i] - cpx[x, y][i]) for i in range(3))
                        for y in range(950, 1051, 2) for x in range(950, 1051, 2)
                        if (x - 1000) ** 2 + (y - 1000) ** 2 <= 45 ** 2)
            check(worst <= 8, "the heal left a ring: %d levels off the clean picture" % worst)
            print("  one click with the 250 px heal brush cleared a 35 px blemish; a long drag was capped and kept")
            keep(out)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_rapiddabs():
    """Five Heal dabs arriving in one read (as a fast hand on a slow machine
    sends them): the first starts a job, the other four queue behind it (the
    status bar counts them), every one lands as its own undo step, and the
    saved picture has all five blemishes healed."""
    home = new_home()
    try:
        spots = [(60, 60), (180, 60), (300, 60), (420, 60), (240, 170)]
        pic = os.path.join(home, "dabs.png")
        make_big_blemish_picture(pic, (PIC_W, PIC_H), [(x, y, 10) for (x, y) in spots])
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            key(s, b"h")
            check(wait_status(s, "Heal: auto"), "H did not pick Heal: auto: %r" % status_row(s))
            for _ in range(16):
                key(s, b"]", 0.03)
            wait_quiet(s)
            mark = len(s.raw)
            burst = b""
            for (x, y) in spots:
                p = box.at(x / PIC_W, y / PIC_H)
                burst += mouse(0, *p) + mouse(0, p[0], p[1], release=True)
            s.send(burst)
            check(s.until(lambda: b"queued" in bytes(s.raw[mark:]), 5),
                  "the dabs never queued (the status never counted them)")
            most = max(int(m.group(1)) for m in re.finditer(rb"\((\d+) queued\)", bytes(s.raw[mark:])))
            check(s.until(lambda: "Heal applied" in status_row(s), 60),
                  "the queue never drained: %r" % status_row(s))
            wait_quiet(s)
            check("Healing" not in status_row(s), "still busy: %r" % status_row(s))
            # Five steps to undo, each its own: count them back.
            undone = 0
            for _ in range(6):
                before = status_row(s)
                key(s, CTRL_Z, 0.3)
                wait_quiet(s, 0.3)
                if "Heal undone" in status_row(s):
                    undone += 1
                else:
                    break
            check(undone == 5, "%d heal steps to undo, want 5 (%r)" % (undone, status_row(s)))
            for _ in range(5):
                key(s, CTRL_Y, 0.3)
            wait_quiet(s)
            out = os.path.join(home, "dabs_out.png")
            save_as(s, out)
            check(wait_file(out), "Save As wrote nothing")
            _, im = load_rgb(out)
            left = [blemish_left(im, x, y, 8) for (x, y) in spots]
            check(all(n == 0 for n in left), "blemishes left unhealed: %r" % (left,))
            print("  5 dabs in one read: up to %d queued, 5 undo steps, all 5 blemishes healed" % most)
            keep(out)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_undoturn():
    """Ctrl+Z on a turn, then Ctrl+C, then Esc, all in one read: the batch
    that used to leave a killed, half-built picture for the next repaint.
    Small picture: the undo runs inline, the copy starts and Esc cancels it.
    Large picture (2600x2000, over the inline cost): the undo runs on a job,
    Ctrl+C waits its turn and Esc cancels the undo. Either way the editor
    keeps running and redrawing, and the picture saved afterwards is exact."""
    home = new_home()
    try:
        for (size, label) in (((320, 200), "small"), ((2600, 2000), "large")):
            pic = os.path.join(home, "turn_%s.png" % label)
            make_pattern(pic, size=size)
            _, orig = load_rgb(pic)
            s = session(home, [pic], KITTY_REPLY)
            try:
                check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 30), "no kitty placement")
                wait_quiet(s)
                enter_edit(s)
                box = kitty_box(bytes(s.raw))
                right_click(s, box.at(0.50, 0.50))
                pick_ctx_item(s, "Rotate Right 90°")
                check(wait_status(s, "Rotate Right 90° — Ctrl+Z undoes", 30),
                      "the turn did not land: %r" % status_row(s))
                wait_quiet(s)
                # ESC then a focus-in report: the report settles the ESC at
                # once (ESC ESC pushes the second back), so all three keys
                # land within a millisecond, well inside the undo job.
                s.send(CTRL_Z + CTRL_C + ESC + b"\x1b[I")
                s.pump(1.0)
                wait_quiet(s, 0.5)
                check(not s.reap(), "the editor died after Ctrl+Z, Ctrl+C, Esc (%s)" % label)
                after = status_row(s)
                check("Cancelled" in after or "too late to cancel" in after,
                      "Esc did not cancel the job in flight (%s): %r" % (label, after))
                # It still answers, still in edit mode: H picks the heal tool.
                key(s, b"h", 0.3)
                check(wait_status(s, "Heal: auto", 5),
                      "the editor stopped answering (%s): %r" % (label, status_row(s)))
                check(not s.reap(), "the editor died after the batch (%s)" % label)
                if label == "large":
                    # The undo itself was cancelled: the turn is still there.
                    key(s, CTRL_Z)
                    check(wait_status(s, "Rotate Right 90\u00b0 undone", 60),
                          "the turn was not undone afterwards: %r" % status_row(s))
                wait_quiet(s)
                out = os.path.join(home, "undone_%s.png" % label)
                save_as(s, out)
                check(wait_file(out, 60), "Save As wrote nothing")
                _, im = load_rgb(out)
                check(im.size == orig.size and im.tobytes() == orig.tobytes(),
                      "the %s picture after the undo is not the original" % label)
                print("  %s %dx%d: Ctrl+Z Ctrl+C Esc in one read (status %r), editor alive, undo exact"
                      % (label, size[0], size[1], after.strip()[:48]))
                quit_unsaved(s)
            finally:
                s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_shortmenu():
    """The image-edit context menu on a 16-row terminal, where it has more
    rows than fit: it is cut to the screen with a scroll marker, Up (which
    wraps to the last row) scrolls Done Editing into view, the wheel scrolls
    it away, End brings it back, and Enter there runs it."""
    home = new_home()
    rows = 16
    try:
        pic = os.path.join(home, "short.png")
        make_picture(pic)
        s = ps.RawSession(home, [pic], rows=rows, cols=COLS)
        LAST[0] = s
        answer_decrqm(s)
        check(s.until(lambda: GFX_PROBE in s.raw, 20), "the editor never sent its probes")
        s.send(KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            key(s, b"e")
            use_text_toolbar(s)
            wait_quiet(s)
            box = kitty_box(bytes(s.raw))
            right_click(s, box.at(0.5, 0.5))
            check(s.wait_screen("Rotate Left", 5), "the context menu did not open")
            wait_quiet(s, 0.3)

            def lines():
                return ["".join(s.screen.grid[r]) for r in range(rows)]

            ls = lines()
            top = next((r for r, ln in enumerate(ls) if "┌" in ln and "┐" in ln), None)
            bot = next((r for r in range(rows - 1, -1, -1) if "└" in ls[r] and "┘" in ls[r]), None)
            check(top is not None and bot is not None and 0 <= top < bot < rows,
                  "the menu box does not fit the screen (top %r, bottom %r)" % (top, bot))
            check("▼" in ls[bot], "no scroll-down marker on a cut menu: %r" % ls[bot])
            check(not s.screen.has("Done Editing"), "the last row shows before scrolling")
            key(s, UP, 0.2)
            check(s.wait_screen("Done Editing", 3), "Up (wrapping to the last row) did not scroll it into view")
            check(any("▲" in ln for ln in lines()), "no scroll-up marker once scrolled")
            mid = box.cell(0.5, 0.5)
            for _ in range(6):
                s.send(sgr_mouse(64, *mid))
                s.pump(0.05)
            check(s.until(lambda: not s.screen.has("Done Editing"), 3), "the wheel did not scroll the menu")
            key(s, b"\x1b[F", 0.2)                     # End
            check(s.wait_screen("Done Editing", 3), "End did not bring Done Editing back")
            key(s, ENTER, 0.3)
            check(s.until(lambda: "Done" not in "".join(s.screen.grid[1]), 5),
                  "Enter on the scrolled-to row did not leave edit mode")
            print("  16-row terminal: menu cut to the screen, scrolled by Up, wheel and End; its last row runs")
            key(s, CTRL_Q)
            check(s.wait_exit(10), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_retouchanno():
    """Retouch works on the presented picture: heal over a drawn box removes
    it while a distant box stays a vector; clone samples from the distant
    vector box and copies its red pixels without merging it (only drawings
    that paint where a stroke writes are merged); undo restores both boxes as
    vectors."""
    home = new_home()
    try:
        pic = os.path.join(home, "retouch_anno.png")
        make_picture(pic)
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            # Draw two filled red boxes: Box A on the left, Box B far bottom-right.
            key(s, b"r")
            key(s, b"f")
            drag(s, box.at(0.24, 0.46), box.at(0.28, 0.54))
            release(s, box.at(0.28, 0.54))
            wait_quiet(s)
            drag(s, box.at(0.86, 0.80), box.at(0.94, 0.92))
            release(s, box.at(0.94, 0.92))
            wait_quiet(s)

            # 1. Heal from clean white sky over Box A: merges Box A (only) and removes it.
            key(s, b"h")
            for _ in range(16):
                key(s, b"]", 0.03)
            alt_click(s, box.at(0.26, 0.18))
            check(wait_status(s, "Source set", 5), "Alt+click did not set Heal source: %r" % status_row(s))
            wait_quiet(s)
            drag(s, box.at(0.23, 0.50), box.at(0.29, 0.50))
            release(s, box.at(0.29, 0.50))
            check(wait_status(s, "Heal merged 1 drawing", 15),
                  "heal over Box A did not report merge: %r" % status_row(s))
            wait_quiet(s)

            out1 = os.path.join(home, "healed_anno.png")
            save_as(s, out1)
            check(wait_file(out1), "Save As (healed_anno) wrote nothing")
            _, im1 = load_rgb(out1)
            px1 = im1.load()
            ax, ay = int(0.26 * PIC_W), int(0.50 * PIC_H)
            bx, by = int(0.90 * PIC_W), int(0.86 * PIC_H)
            a_healed = px1[ax, ay]
            b_kept = px1[bx, by]
            check(a_healed[0] > 235 and a_healed[1] > 235 and a_healed[2] > 235,
                  "Box A was not healed away at (%d,%d): %r" % (ax, ay, a_healed))
            check(b_kept[0] > 180 and b_kept[1] < 80 and b_kept[2] < 80,
                  "distant Box B vanished at (%d,%d): %r" % (bx, by, b_kept))

            # 2. Clone from Box B (still a vector!) to clean white at (0.55, 0.50):
            #    the copy reads the presented picture, so Box B is not merged.
            key(s, b"s")
            alt_click(s, box.at(0.90, 0.86))
            check(wait_status(s, "Source set", 5), "Alt+click did not set Clone source: %r" % status_row(s))
            wait_quiet(s)
            drag(s, box.at(0.55, 0.50), box.at(0.56, 0.50))
            release(s, box.at(0.56, 0.50))
            check(wait_status(s, "Clone applied", 15),
                  "clone from Box B did not apply: %r" % status_row(s))
            check("merged" not in status_row(s),
                  "clone from Box B merged a drawing it only read: %r" % status_row(s))
            wait_quiet(s)

            out2 = os.path.join(home, "cloned_anno.png")
            save_as(s, out2)
            check(wait_file(out2), "Save As (cloned_anno) wrote nothing")
            _, im2 = load_rgb(out2)
            cx, cy = int(0.55 * PIC_W), int(0.50 * PIC_H)
            c_pix = im2.load()[cx, cy]
            check(c_pix[0] > 180 and c_pix[1] < 80 and c_pix[2] < 80,
                  "Clone did not copy Box B red pixels to (%d,%d): %r" % (cx, cy, c_pix))

            # 3. Undo Clone + Undo Heal: restores Box A and Box B as vectors, clears cloned spot.
            key(s, CTRL_Z)
            check(wait_status(s, "Clone undone", 10), "undo Clone failed: %r" % status_row(s))
            key(s, CTRL_Z)
            check(wait_status(s, "Heal undone", 10), "undo Heal failed: %r" % status_row(s))
            wait_quiet(s)

            out3 = os.path.join(home, "undone_anno.png")
            save_as(s, out3)
            check(wait_file(out3), "Save As (undone_anno) wrote nothing")
            _, im3 = load_rgb(out3)
            px3 = im3.load()
            check(px3[ax, ay][0] > 180 and px3[ax, ay][1] < 80 and px3[ax, ay][2] < 80,
                  "undo did not restore Box A: %r" % (px3[ax, ay],))
            check(px3[bx, by][0] > 180 and px3[bx, by][1] < 80 and px3[bx, by][2] < 80,
                  "undo lost Box B: %r" % (px3[bx, by],))
            check(px3[cx, cy][0] > 235 and px3[cx, cy][1] > 235 and px3[cx, cy][2] > 235,
                  "undo left cloned pixels at (%d,%d): %r" % (cx, cy, px3[cx, cy]))

            # 4. One more Ctrl+Z removes Box B alone (confirming Box B is a vector undo step).
            key(s, CTRL_Z)
            wait_quiet(s)
            out4 = os.path.join(home, "undone_b.png")
            save_as(s, out4)
            check(wait_file(out4), "Save As (undone_b) wrote nothing")
            _, im4 = load_rgb(out4)
            px4 = im4.load()
            check(px4[ax, ay][0] > 180 and px4[ax, ay][1] < 80 and px4[ax, ay][2] < 80,
                  "undoing Box B unexpectedly removed Box A: %r" % (px4[ax, ay],))
            check(px4[bx, by][0] > 235 and px4[bx, by][1] > 235 and px4[bx, by][2] > 235,
                  "undoing Box B did not remove Box B: %r" % (px4[bx, by],))

            print("  retouchanno: Heal removed Box A (%r), Clone copied Box B (%r), Ctrl+Z restored both vectors" % (a_healed, c_pix))
            keep(out1, out2, out3)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_hover():
    """Kitty: hovering with Heal/Clone previews the brush footprint (and aligned
    source crosshair) on its own sprite layer without re-sending the picture,
    updates cheaply per motion, and removes the preview when leaving the picture."""
    home = new_home()
    try:
        pic = os.path.join(home, "hover.png")
        make_picture(pic)
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15),
                  "no kitty placement")
            wait_quiet(s)
            key(s, b"e")
            use_text_toolbar(s)
            wait_quiet(s)
            box = kitty_box(bytes(s.raw))

            # Select Heal (auto)
            key(s, b"h")
            check(wait_status(s, "Heal: auto", 5), "h did not select Heal: auto")
            wait_quiet(s, 0.25)

            # First hover move over the picture: uploads brush sprite once and places it
            mark = len(s.raw)
            s.send(mouse(35, *box.at(0.30, 0.50)))
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "first hover produced no frame")
            chunk0 = bytes(s.raw[mark:])
            check(HOVER_BRUSH_T.search(chunk0) is not None, "first hover did not upload brush sprite")
            check(HOVER_BRUSH_P.search(chunk0) is not None, "first hover did not place brush sprite")
            check(PLACE.search(chunk0) is None, "first hover re-sent the base picture")

            # Steady-state hover moves: re-place only, never re-upload or re-send picture
            move_bytes = []
            for i in range(1, 11):
                mark = len(s.raw)
                s.send(mouse(35, *box.at(0.30 + i * 0.03, 0.50)))
                check(s.until(lambda: SYNC_END in s.raw[mark:], 5),
                      "hover move %d produced no frame" % i)
                chunk = bytes(s.raw[mark:])
                check(HOVER_BRUSH_P.search(chunk) is not None,
                      "hover move %d did not update brush placement" % i)
                check(HOVER_BRUSH_T.search(chunk) is None,
                      "hover move %d re-uploaded brush sprite pixels" % i)
                check(PLACE.search(chunk) is None,
                      "hover move %d re-sent the base picture" % i)
                move_bytes.append(len(chunk))

            avg_b = sum(move_bytes) / len(move_bytes)
            max_b = max(move_bytes)
            check(max_b <= 512,
                  "hover move exceeded 512 B budget: avg=%.0f B, max=%d B" % (avg_b, max_b))

            # Size change ']' while hovering refreshes the brush sprite without re-sending picture
            mark = len(s.raw)
            s.send(b"]")
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "size change produced no frame")
            chunk_sz = bytes(s.raw[mark:])
            check(HOVER_BRUSH_T.search(chunk_sz) is not None and HOVER_BRUSH_P.search(chunk_sz) is not None,
                  "size change while hovering did not refresh the brush sprite")
            check(PLACE.search(chunk_sz) is None, "size change re-sent the base picture")

            # Moving off the picture (to the toolbar row) deletes the hover placement
            mark = len(s.raw)
            s.send(mouse(35, 16, CELL[1] + 4))
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "move off picture produced no frame")
            chunk_off = bytes(s.raw[mark:])
            check(HOVER_BRUSH_D.search(chunk_off) is not None,
                  "moving off the picture did not remove the brush placement")

            # Aligned Clone: set source, commit a tiny stroke, then hover -> both brush & crosshair
            key(s, b"s")
            check(wait_status(s, "Clone", 5), "s did not select Clone")
            wait_quiet(s, 0.2)
            src_pt = box.at(0.25, 0.35)
            s.send(mouse(8, *src_pt))
            s.pump(0.05)
            s.send(mouse(8, *src_pt, release=True))
            check(wait_status(s, "Source set", 5), "Alt+click did not set source")
            wait_quiet(s, 0.2)
            d0 = box.at(0.55, 0.55)
            d1 = box.at(0.58, 0.55)
            drag(s, d0, d1, steps=2)
            release(s, d1)
            check(wait_status(s, "Clone applied", 10), "Clone stroke did not land")
            wait_quiet(s, 0.2)
            mark = len(s.raw)
            s.send(mouse(35, *box.at(0.60, 0.50)))
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "aligned clone hover produced no frame")
            chunk_cl = bytes(s.raw[mark:])
            check(HOVER_BRUSH_P.search(chunk_cl) is not None and HOVER_CROSS_P.search(chunk_cl) is not None,
                  "aligned clone hover did not place both brush and offset crosshair")
            check(PLACE.search(chunk_cl) is None, "aligned clone hover re-sent the base picture")

            # Finding 2: 6 consecutive 1-pixel hover moves track the pointer pixel
            # by exactly +1 px per step (no round-half-even 2 px jitter).
            key(s, b"h")
            check(wait_status(s, "Heal", 5), "h did not re-select Heal")
            wait_quiet(s, 0.2)
            base_px, base_py = box.at(0.45, 0.50)
            xs_placed = []
            for dx in range(6):
                mark = len(s.raw)
                s.send(mouse(35, base_px + dx, base_py))
                check(s.until(lambda: SYNC_END in s.raw[mark:], 5),
                      "1px hover step %d produced no frame" % dx)
                chunk_px = bytes(s.raw[mark:])
                pm = HOVER_BRUSH_PLACE_FULL.findall(chunk_px)
                check(pm, "1px hover step %d did not move the brush placement (rounding jitter)" % dx)
                row_s, col_s, sx_s, _sy_s, _w_s, _h_s, ox_s, _oy_s = [int(v) for v in pm[-1]]
                # Sprite left-edge screen X (ax - srcX) shifts by +1 per 1 px move
                xs_placed.append((col_s - 1) * CELL[0] + ox_s - sx_s)
            deltas = [xs_placed[i + 1] - xs_placed[i] for i in range(len(xs_placed) - 1)]
            check(deltas == [1, 1, 1, 1, 1],
                  "1px hover moves jittered: placed_x=%r deltas=%r" % (xs_placed, deltas))

            # Finding 4: focus-out (ESC [ O) clears the hover brush outline
            mark = len(s.raw)
            s.send(b"\x1b[O")
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "focus-out produced no frame")
            chunk_fo = bytes(s.raw[mark:])
            check(HOVER_BRUSH_D.search(chunk_fo) is not None,
                  "focus-out did not remove hover brush placement")
            s.send(b"\x1b[I")
            wait_quiet(s, 0.2)

            # Non-brush tool (Line): hover emits no brush placement
            key(s, b"l")
            wait_quiet(s, 0.2)
            mark = len(s.raw)
            s.send(mouse(35, *box.at(0.45, 0.45)))
            s.pump(0.2)
            chunk_line = bytes(s.raw[mark:])
            check(HOVER_BRUSH_P.search(chunk_line) is None,
                  "non-brush tool (Line) emitted a hover brush placement")

            print("  hover: Heal avg %.0f B/move (max %d B), 1px step %r, focus-out, size update, aligned Clone crosshair OK"
                  % (avg_b, max_b, deltas))
            key(s, CTRL_Q)
            check(s.wait_screen("Don't Save", 5) or s.wait_screen("Don\u2019t Save", 1), "quit prompt did not appear")
            key(s, TAB)
            key(s, ENTER)
            check(s.wait_exit(10), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def scenario_hoverzoom():
    """Kitty: extreme-zoom brush fallback (display radius > 250 px) caches its
    upload across unchanged redraws and frees image 99993 when leaving."""
    home = new_home()
    try:
        # Wheel zoom stops at 4 source pixels across the picture box; on a
        # 140-column terminal (139 * 8 = 1112 px wide) that is ~278 display px
        # per source px, so even the 1 px radius floor draws a > 250 px circle.
        pic = os.path.join(home, "wide.png")
        make_picture(pic, size=(160, 40))
        s = ps.RawSession(home, [pic], rows=ROWS, cols=140)
        LAST[0] = s
        answer_decrqm(s, None)
        check(s.until(lambda: GFX_PROBE in s.raw, 20), "the editor never sent its probes")
        s.send(KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15),
                  "no kitty placement")
            wait_quiet(s)
            key(s, b"e")
            use_text_toolbar(s)
            wait_quiet(s)
            box = kitty_box(bytes(s.raw))
            key(s, b"h")
            check(wait_status(s, "Heal: auto", 5), "h did not select Heal: auto")
            wait_quiet(s, 0.2)
            # Step down to size 2 (radius 1.0 px = floor) so a subsequent '['
            # to size 1 keeps the radius at its 1 px floor.
            key(s, b"[")
            # Ctrl+wheel-zoom all the way in to 4 source px across (~1112 display px => scale ~278 > 250)
            ctr = box.at(0.50, 0.50)
            for _ in range(25):
                s.send(mouse(80, *ctr))
                s.pump(0.03)
            wait_quiet(s, 0.3)
            # Hover: enters extreme-zoom fallback (> 250 px display radius) and uploads image 99993
            mark = len(s.raw)
            s.send(mouse(35, *ctr))
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "fallback hover produced no frame")
            chunk1 = bytes(s.raw[mark:])
            check(HOVER_BRUSH_T.search(chunk1) is not None and HOVER_BRUSH_P.search(chunk1) is not None,
                  "extreme-zoom fallback did not upload and place brush")
            # A redraw that leaves the circle as it is ('[' steps size 2 -> 1,
            # repainting the toolbar, while the radius stays at its 1 px floor)
            # must not re-rasterise or re-upload the fallback.
            mark = len(s.raw)
            key(s, b"[")
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "size step produced no frame")
            wait_quiet(s, 0.2)
            chunk_noop = bytes(s.raw[mark:])
            check(HOVER_BRUSH_T.search(chunk_noop) is None and HOVER_BRUSH_I_DEL.search(chunk_noop) is None,
                  "extreme-zoom fallback re-uploaded on an unchanged redraw")
            # Moving off picture to toolbar frees image 99993 (d=I, not leaked)
            mark = len(s.raw)
            s.send(mouse(35, 16, CELL[1] + 4))
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "off-picture move produced no frame")
            chunk_off = bytes(s.raw[mark:])
            check(HOVER_BRUSH_I_DEL.search(chunk_off) is not None,
                  "extreme-zoom fallback leaked image 99993 on hover-off")
            # Hover again then exit edit mode ('e'): must also free image 99993 (d=I)
            mark = len(s.raw)
            s.send(mouse(35, *ctr))
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "second fallback hover produced no frame")
            check(HOVER_BRUSH_T.search(bytes(s.raw[mark:])) is not None,
                  "second fallback hover did not upload")
            mark = len(s.raw)
            key(s, b"e")
            check(s.until(lambda: not toolbar_up(s), 5), "E did not leave edit mode")
            wait_quiet(s, 0.25)
            chunk_exit = bytes(s.raw[mark:])
            check(HOVER_BRUSH_I_DEL.search(chunk_exit) is not None,
                  "extreme-zoom fallback leaked image 99993 on exiting edit mode")
            print("  hoverzoom: fallback cached on unchanged redraw, freed (d=I) on hover-off and exit OK")
            key(s, CTRL_Q)
            check(s.wait_exit(10), "did not quit")
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


def make_transparent_picture(path, size=(160, 80)):
    """An RGBA PNG with an opaque 4 px blue frame and a completely transparent interior."""
    w, h = size
    im = PILImage.new("RGBA", (w, h), (0, 0, 0, 0))
    px = im.load()
    for x in range(w):
        for y in range(4):
            px[x, y] = (40, 120, 220, 255)
            px[x, h - 1 - y] = (40, 120, 220, 255)
    for y in range(h):
        for x in range(4):
            px[x, y] = (40, 120, 220, 255)
            px[w - 1 - x, y] = (40, 120, 220, 255)
    im.save(path, "PNG")


def scenario_hoversix():
    """Sixel: incremental hover sub-patches on opaque and transparent PNGs;
    verifies with a P2=1 sixel pixel replayer that transparent areas never retain
    ghost brush pixels after hover motion, x crop, g pick-source, drag cancel,
    wheel zoom, or leaving edit mode with an unchanged picture row."""
    home = new_home()
    try:
        # Part A: transparent 160x80 PNG (5 cells high -> same top row 17 with or without toolbar)
        tpic = os.path.join(home, "trans.png")
        make_transparent_picture(tpic, size=(160, 80))
        s = session(home, [tpic], SIXEL_REPLY, decrqm=None)
        try:
            check(s.until(lambda: SIXEL.search(bytes(s.raw)) is not None, 15), "no sixel image")
            wait_quiet(s)
            enter_edit(s, kitty=False)
            box = sixel_box(bytes(s.raw))
            key(s, b"h")
            check(wait_status(s, "Heal: auto", 5), "h did not select Heal: auto")
            wait_quiet(s, 0.25)

            # Central transparent square (strictly inside the crop thirds grid and 4 px border)
            cx0, cy0 = box.x + int(box.w * 0.37), box.y + int(box.h * 0.38)
            cx1, cy1 = box.x + int(box.w * 0.63), box.y + int(box.h * 0.62)
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) == 0,
                  "transparent centre was not initially clear")

            # Hover in transparent centre -> emits sub-rect sixel patch (< full picture)
            mark = len(s.raw)
            s.send(mouse(35, *box.cell(0.50, 0.50)))
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "sixel hover produced no frame")
            chunk_h1 = bytes(s.raw[mark:])
            pbox = sixel_box(chunk_h1)
            check(pbox.w * pbox.h < box.w * box.h,
                  "sixel hover re-sent full picture (%dx%d vs %dx%d)" % (pbox.w, pbox.h, box.w, box.h))
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) > 0,
                  "sixel hover drew no brush pixels in transparent centre")

            # Move hover to left side -> centre must be clean (0 ghost pixels)
            mark = len(s.raw)
            s.send(mouse(35, *box.cell(0.20, 0.50)))
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "second sixel hover produced no frame")
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) == 0,
                  "moving sixel hover left ghost pixels on transparent area")

            # Finding 1a: x crop (wiped full re-place, same cell box) -> centre hover erased
            s.send(mouse(35, *box.cell(0.50, 0.50)))
            wait_quiet(s, 0.2)
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) > 0, "hover before x did not draw")
            key(s, b"x")
            wait_quiet(s, 0.25)
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) == 0,
                  "sixel ghost pixels remained in transparent centre after x crop")
            key(s, ESC)
            wait_quiet(s, 0.25)

            # Finding 1b: g (pick source) -> 0 ghost pixels in centre
            s.send(mouse(35, *box.cell(0.50, 0.50)))
            wait_quiet(s, 0.2)
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) > 0, "hover before g did not draw")
            key(s, b"g")
            wait_quiet(s, 0.25)
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) == 0,
                  "sixel ghost pixels remained after g (pick source) on transparent PNG")
            key(s, ESC)
            wait_quiet(s, 0.2)

            # Finding 1c: Alt+click at left (wiped full re-place with source pin) -> centre hover erased
            s.send(mouse(35, *box.cell(0.50, 0.50)))
            wait_quiet(s, 0.2)
            s.send(mouse(8, *box.cell(0.20, 0.50)))
            s.pump(0.05)
            s.send(mouse(8, *box.cell(0.20, 0.50), release=True))
            wait_quiet(s, 0.25)
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) == 0,
                  "sixel ghost pixels remained in centre after Alt+click on transparent PNG")
            key(s, b"\x7f")  # Backspace clears source
            wait_quiet(s, 0.2)

            # Finding 1d + 3: press at left (starts drag, wiped full re-place) + Esc -> centre hover erased
            s.send(mouse(35, *box.cell(0.50, 0.50)))
            wait_quiet(s, 0.2)
            s.send(mouse(0, *box.cell(0.20, 0.50)))
            wait_quiet(s, 0.25)
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) == 0,
                  "sixel ghost pixels remained in centre after press on transparent PNG")
            key(s, ESC)
            wait_quiet(s, 0.25)

            # Finding 1e: leaving edit mode ('e') with unchanged picture row -> 0 ghost pixels
            s.send(mouse(35, *box.cell(0.50, 0.50)))
            wait_quiet(s, 0.2)
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) > 0, "hover before exit did not draw")
            key(s, b"e")
            check(s.until(lambda: not toolbar_up(s), 5), "E did not leave edit mode")
            wait_quiet(s, 0.25)
            buf, pw, ph = sixel_lit_pixels(bytes(s.raw))
            check(count_lit_rect(buf, pw, ph, cx0, cy0, cx1, cy1) == 0,
                  "sixel ghost pixels remained on transparent PNG after leaving edit mode")
            check(not sixel_ghosts(bytes(s.raw)), "sixel_ghosts non-empty after leaving edit mode")

            key(s, CTRL_Q)
            check(s.wait_exit(10), "did not quit transparent sixel session")
        finally:
            s.close()

        # Part B: opaque PNG sixel hover (sub-patch updates + focus-out cleanup)
        opic = os.path.join(home, "opaque.png")
        make_picture(opic)
        s2 = session(home, [opic], SIXEL_REPLY, decrqm=None)
        try:
            check(s2.until(lambda: SIXEL.search(bytes(s2.raw)) is not None, 15), "no opaque sixel")
            wait_quiet(s2)
            enter_edit(s2, kitty=False)
            obox = sixel_box(bytes(s2.raw))
            key(s2, b"h")
            check(wait_status(s2, "Heal: auto", 5), "h did not select Heal: auto (opaque)")
            wait_quiet(s2, 0.2)
            mark = len(s2.raw)
            s2.send(mouse(35, *obox.cell(0.35, 0.50)))
            check(s2.until(lambda: SYNC_END in s2.raw[mark:], 5), "opaque sixel hover 1 no frame")
            pb1 = sixel_box(bytes(s2.raw[mark:]))
            check(pb1.w * pb1.h < obox.w * obox.h, "opaque sixel hover 1 re-sent full picture")
            mark = len(s2.raw)
            s2.send(mouse(35, *obox.cell(0.65, 0.50)))
            check(s2.until(lambda: SYNC_END in s2.raw[mark:], 5), "opaque sixel hover 2 no frame")
            pb2 = sixel_box(bytes(s2.raw[mark:]))
            check(pb2.w * pb2.h < obox.w * obox.h, "opaque sixel hover 2 re-sent full picture")
            # Focus-out restores the pre-hover patch
            mark = len(s2.raw)
            s2.send(b"\x1b[O")
            check(s2.until(lambda: SYNC_END in s2.raw[mark:], 5), "opaque sixel focus-out no frame")
            check(SIXEL.search(bytes(s2.raw[mark:])) is not None,
                  "sixel focus-out did not emit restoration patch")
            print("  hoversix: transparent PNG (0 ghosts across move/crop/g/cancel/exit) + opaque sub-patches OK")
            key(s2, CTRL_Q)
            check(s2.wait_exit(10), "did not quit opaque sixel session")
        finally:
            s2.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)



def scenario_wheelbrush():
    """Plain wheel changes brush size (status 'Size N px', hover outline grows);
    Ctrl+wheel zooms without changing size; a stroke drawn at fit zoom and at
    zoomed-in view with the same size setting has the same width in the saved
    picture."""
    home = new_home()
    try:
        pic = os.path.join(home, "wheelbrush.png")
        make_picture(pic)
        s = session(home, [pic], KITTY_REPLY)
        try:
            check(s.until(lambda: PLACE.search(bytes(s.raw)) is not None, 15), "no kitty placement")
            wait_quiet(s)
            enter_edit(s)
            box = kitty_box(bytes(s.raw))
            key(s, b"p")
            check(wait_status(s, "Pen", 5), "p did not pick Pen: %r" % status_row(s))
            wait_quiet(s, 0.2)

            # Hover at centre -> initial hover brush sprite at default size 3
            ctr = box.at(0.50, 0.50)
            mark = len(s.raw)
            s.send(mouse(35, *ctr))
            check(s.until(lambda: SYNC_END in s.raw[mark:], 5), "initial hover produced no frame")
            pm0 = HOVER_BRUSH_PLACE_FULL.findall(bytes(s.raw[mark:]))
            check(pm0, "initial hover did not place brush sprite")
            w0 = int(pm0[-1][4])

            # Plain wheel up (SGR 64) grows size to 4 px, does not zoom, refreshes hover sprite
            mark = len(s.raw)
            s.send(mouse(64, *ctr))
            check(wait_status(s, "Size 4 px", 5), "plain wheel up did not show Size 4 px: %r" % status_row(s))
            wait_quiet(s, 0.2)
            chunk_w1 = bytes(s.raw[mark:])
            check(PLACE.search(chunk_w1) is None, "plain wheel zoomed instead of resizing brush")
            check(HOVER_BRUSH_T.search(chunk_w1) is not None and HOVER_BRUSH_P.search(chunk_w1) is not None,
                  "plain wheel up did not refresh hover brush sprite")

            # Scroll up 7 more times: 4->5->6->7->8->9->10->12 (checks accelerating ladder)
            mark = len(s.raw)
            for _ in range(7):
                s.send(mouse(64, *ctr))
                s.pump(0.04)
            check(wait_status(s, "Size 12 px", 5), "wheel ladder did not reach Size 12 px: %r" % status_row(s))
            wait_quiet(s, 0.2)
            chunk_w12 = bytes(s.raw[mark:])
            check(PLACE.search(chunk_w12) is None, "plain wheel zoomed during ladder climb")
            pm12 = HOVER_BRUSH_PLACE_FULL.findall(chunk_w12)
            check(pm12, "no hover brush sprite after reaching Size 12 px")
            w12 = int(pm12[-1][4])
            check(w12 > w0, "hover brush did not grow at Size 12 px (%d <= %d)" % (w12, w0))

            # Ctrl+wheel up (SGR 80 = 64 + 16) zooms without changing size, and grows on-screen hover outline
            mark = len(s.raw)
            for _ in range(4):
                s.send(mouse(80, *ctr))
                s.pump(0.05)
            check(wait_status(s, "Zoom ", 5), "Ctrl+wheel did not zoom: %r" % status_row(s))
            wait_quiet(s, 0.3)
            chunk_z = bytes(s.raw[mark:])
            check(PLACE.search(chunk_z) is not None, "Ctrl+wheel did not re-place zoomed picture")
            check("-12+" in toolbar_row(s), "Ctrl+wheel changed brush size in toolbar: %r" % toolbar_row(s))
            pm_z = HOVER_BRUSH_PLACE_FULL.findall(chunk_z)
            check(pm_z and int(pm_z[-1][4]) > w12,
                  "Ctrl+wheel zoom did not enlarge hover brush sprite on screen: w12=%d pm_z=%r" % (w12, pm_z))

            # Reset zoom ('0'), switch to Line ('l'), draw a horizontal stroke at fit zoom (y = 25%)
            key(s, b"0")
            wait_quiet(s, 0.25)
            key(s, b"l")
            check(wait_status(s, "Line", 5), "l did not pick Line: %r" % status_row(s))
            wait_quiet(s, 0.2)
            a1, b1 = box.at(0.15, 0.25), box.at(0.45, 0.25)
            drag(s, a1, b1)
            release(s, b1)
            wait_quiet(s, 0.25)

            # Zoom in with Ctrl+wheel anchored in the lower half (y = 75%), then draw a second
            # horizontal stroke at the exact same size setting (12 px).
            anchor = box.at(0.50, 0.75)
            for _ in range(6):
                s.send(mouse(80, *anchor))
                s.pump(0.05)
            check(wait_status(s, "Zoom ", 5), "second Ctrl+wheel zoom failed: %r" % status_row(s))
            wait_quiet(s, 0.3)
            a2, b2 = box.at(0.25, 0.55), box.at(0.75, 0.55)
            drag(s, a2, b2)
            release(s, b2)
            wait_quiet(s, 0.25)

            out = os.path.join(home, "wheelbrush_out.png")
            save_as(s, out)
            check(wait_file(out), "Save As wrote nothing")
            _, im = load_rgb(out)

            # Measure vertical thickness of each stroke in picture pixels.
            bb_top = red_bbox(im, (0, 2, PIC_W, PIC_H // 2))
            bb_bot = red_bbox(im, (0, PIC_H // 2, PIC_W, PIC_H - 2))
            check(bb_top is not None, "fit-zoom stroke missing in upper half")
            check(bb_bot is not None, "zoomed-in stroke missing in lower half")
            h_top = bb_top[3] - bb_top[1] + 1
            h_bot = bb_bot[3] - bb_bot[1] + 1
            check(near(h_top, 12, 2) and near(h_bot, 12, 2) and near(h_top, h_bot, 1),
                  "stroke thickness varied with zoom: fit=%d px (bb=%r), zoomed=%d px (bb=%r)"
                  % (h_top, bb_top, h_bot, bb_bot))
            print("  wheelbrush: wheel resized (w=%d->%d->%d), Ctrl+wheel zoomed, strokes fit=%d px vs zoomed=%d px OK"
                  % (w0, w12, int(pm_z[-1][4]), h_top, h_bot))
            keep(out)
            quit_unsaved(s)
        finally:
            s.close()
    finally:
        shutil.rmtree(home, ignore_errors=True)


SCENARIOS = [("kitty", "kitty: draw, type, undo/redo, save PNG and JPEG, copy", scenario_kitty),
             ("workshop", "kitty: move, erase and export blur and pixelate", scenario_workshop),
             ("caret", "kitty and sixel: blink only the live image text caret", scenario_caret),
             ("retype", "kitty and sixel: Ctrl-click to correct text in place", scenario_retype),
             ("textcard", "kitty and sixel: type, format, restyle, undo and export text", scenario_text_controls),
             ("palette", "kitty and sixel: move, pick and dismiss the floating tools", scenario_palette),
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
             ("healauto", "kitty+sixel: spot heal (auto) over synthetic blemish", scenario_healauto),
             ("clone", "kitty: Alt+click source + Clone drag + live preview + save", scenario_clone),
             ("ctxheal", "kitty: right-click Set Source Here + Heal from source", scenario_ctxheal),
             ("rotate", "kitty: right-click Rotate Right 90 + exact save + exact undo", scenario_rotate),
             ("resize", "kitty: Resize dialog to 50% + save", scenario_resize),
             ("eyedropper", "kitty: right-click Pick Colour Here + draw with picked colour", scenario_eyedropper),
             ("mixedundo", "kitty: undo across mixed history (rect, heal, rotate, resize)", scenario_mixedundo),
             ("bigheal", "kitty: biggest heal brush on a big picture: a click heals, a long drag is capped", scenario_bigheal),
             ("rapiddabs", "kitty: heal dabs sent back to back queue and all land", scenario_rapiddabs),
             ("undoturn", "kitty: Ctrl+Z on a turn, Ctrl+C, Esc in one batch (inline and job undo)", scenario_undoturn),
             ("shortmenu", "kitty: context menu on a 16-row terminal scrolls", scenario_shortmenu),
             ("retouchanno", "kitty: heal over drawing removes it, clone copies distant vector, undo restores", scenario_retouchanno),
             ("hover", "kitty: brush footprint hover preview, aligned crosshair, budget", scenario_hover),
             ("hoverzoom", "kitty: extreme-zoom brush fallback cache and cleanup", scenario_hoverzoom),
             ("hoversix", "sixel: incremental hover sub-patches and transparent PNG ghost check", scenario_hoversix),
             ("wheelbrush", "kitty: plain wheel resizes brush, Ctrl+wheel zooms, stroke width is zoom-invariant", scenario_wheelbrush),
             ("cropmem", "VmHWM of crop + undo on the Van Gogh JPEG", scenario_cropmem),
             ("retouchmem", "VmHWM of 20 heals + resize + undo on the Van Gogh JPEG", scenario_retouchmem)]

# Measurements, run only when named.
OPTIONAL = {"cropmem", "retouchmem"}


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
