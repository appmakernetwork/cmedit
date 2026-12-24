"""Beyond the DOS screen: the rest of Windows-1252 (€ ‰ ‹ › ™ † ‡), the
Latin Extended-A letters Unicode does not decompose (Ĳ ĳ Ŧ ŧ), capital
sharp s (ẞ), maths (− ≠ ′ ″), the figure dash, the typographic spaces and
the symbols an editor's file browser shows (✓ ✗ ● ↵ ↖ ↗ ↘ ↙ �).

Drawn in CMeDit Mono's style, one cell each (the Sans respaces them; Fine
redraws the letters and punctuation in glyphs/fine_extra.py and shares the
spaces and symbols). Extra code points on existing glyphs (‐ ‑ on the
hyphen, ― on the em dash) are in those glyphs' registrations."""

import math

from . import glyph, variant, drawn_pen
from ..geom import line, sarc, ellipse_path, polygon, orient
from ..params import SQ_CAPS as NC, SQ_LOWER as NL, PEN, BOX_MID as MID
from .common import SW, HW, LO, RO, LS, RS, XH, CAP, ASC, DSC, CT, CB, FT, FB
from .ascii import OP_MID, DLO, DRO, _dot
from .cp437pic import ARR_PEN, ARR_HL, ARR_HW, _head_right

BAR = (96, 60)          # strokes laid across letters, as Đ Ħ Ł (special.py)


def _hx(dx, dy, pen):
    """Half horizontal span of a straight stroke (dx, dy) cut horizontally."""
    a, b = (w / 2.0 for w in drawn_pen(pen))
    return math.hypot(a, b * (dx / dy))


# --- Windows-1252 ---------------------------------------------------------------

@glyph('Euro', 0x20AC)
def euro(g):
    # C's arc, a little narrower and to the right, crossed by two bars
    ry = (CT - CB) / 2
    g.chain(sarc(326, 350, 168, ry, NC, 24, 336))
    for y in (350 + 74, 350 - 74):
        g.chain(line((30, y), (392, y)), pen=(96, 54))


@glyph('perthousand', 0x2030)
def perthousand(g):
    # % with a third ring: smaller rings, the slash kept clear of all three
    g.chain(line((60, 0), (400, CAP)), pen=(78, 56), caps=('h', 'h'))
    ring = (56, 42)
    g.chain(sarc(126, 560, 50, 88, 2.3, 0, 360), pen=ring, closed=True)
    for cx in (298, 482):
        g.chain(sarc(cx, 140, 50, 88, 2.3, 0, 360), pen=ring, closed=True)


def _guillemet(g, x0, mirror=False):
    pen, dy = (74, 56), 148.0          # as « » (ascii.py)
    for s in (line((x0, OP_MID), (x0 + 206, OP_MID + dy)),
              line((x0, OP_MID), (x0 + 206, OP_MID - dy))):
        g.chain(s.mx() if mirror else s, pen=pen, caps=('v', 'v'))


@glyph('guilsinglleft', 0x2039)
def guilsinglleft(g):
    _guillemet(g, 197.0)


@glyph('guilsinglright', 0x203A)
def guilsinglright(g):
    _guillemet(g, 197.0, mirror=True)


@glyph('trademark', 0x2122)
def trademark(g):
    # small capitals T M at the superscript height, drawn with their own
    # pen rather than scaled: a scaled cap's stems go grey in one cell
    pen, dpen = (72, 52), (62, 46)
    top, bot = CAP, 396
    hb = g.pen_size(pen)[1] / 2
    g.chain(line((24, top - hb), (262, top - hb)), pen=pen)
    g.chain(line((143, top - hb), (143, bot)), pen=pen)
    lx, rx = 316, 548
    g.chain(line((lx, bot), (lx, top)), pen=pen)
    g.chain(line((rx, bot), (rx, top)), pen=pen)
    apex = ((lx + rx) / 2, 476)
    g.chain(line((lx + 8, top), apex), pen=dpen, caps=('h', 'h'))
    g.chain(line((rx - 8, top), apex), pen=dpen, caps=('h', 'h'))


@glyph('dagger', 0x2020)
def dagger(g):
    g.chain(line((300, -150), (300, ASC)), pen=(104, 64))
    g.chain(line((126, 500), (474, 500)))


@glyph('daggerdbl', 0x2021)
def daggerdbl(g):
    g.chain(line((300, -150), (300, ASC)), pen=(104, 64))
    g.chain(line((126, 520), (474, 520)))
    g.chain(line((126, 70), (474, 70)))


# --- Latin Extended-A, capital sharp s -----------------------------------------

@glyph('Tbar', 0x0166)
def Tbar(g):
    g.use('T')
    g.chain(line((160, 360), (440, 360)), pen=BAR)


@glyph('tbar', 0x0167)
def tbar(g):
    g.use('t')
    g.chain(line((110, 320), (370, 320)), pen=BAR)


@glyph('IJ', 0x0132)
def IJ(g):
    # one cell: a plain I, and a J whose hook stops short of it
    g.chain(line((132, 0), (132, CAP)))
    x, cy, rx = 470, 230, 126
    g.chain(line((x, CAP), (x, cy)),
            sarc(x - rx, cy, rx, cy - CB, NC, 360, 236))


@glyph('ij', 0x0133)
def ij(g):
    # one cell: i, and j's hook tucked under it
    xi, xj = 150, 440
    g.chain(line((xi, XH), (xi, 0)))
    _dot(g, xi, 660)
    g.chain(line((xj, XH), (xj, -60)),
            sarc(xj - 150, -60, 150, -60 - (DSC + HW), NL, 360, 270),
            line((xj - 150, DSC + HW), (xj - 230, DSC + HW)))
    _dot(g, xj, 660)


@glyph('uni1E9E', 0x1E9E)
def Germandbls(g):
    # capital sharp s, flat-topped: a stem, a top bar, a diagonal down to a
    # lower bowl that ends short of the stem
    g.chain(line((LS, 0), (LS, CAP)))
    pen = PEN['default']
    jy = 420
    hx = _hx(RO - 300, CAP - jy, pen)
    x_tr = RO - hx
    g.chain(line((LS, FT), (x_tr, FT)))
    # the diagonal's outer edges end on the top bar's right corner and on
    # the bowl bar's lower left corner, and that bar starts on the
    # diagonal's left edge (as Fine's ẞ: cut mid-bar they left steps)
    diag = g.z_diagonal((x_tr, CAP), (250, jy - HW), x_tr - 300, pen='default')
    bx = g.span(diag, caps=('h', 'h'), y=jy + HW)[0] + 1
    cx = 318
    g.chain(line((bx, jy), (cx, jy)),
            sarc(cx, (jy + CB) / 2, RS - cx, (jy - CB) / 2, NC, 90, -90),
            line((cx, CB), (250, CB)))


# --- maths, primes, dashes ----------------------------------------------------------

@glyph('minus', 0x2212)
def minus(g):
    # +'s bar: same length, weight and height (spaced as +: spacing.LIKE)
    g.chain(line((80, OP_MID), (520, OP_MID)), pen=(98, 64))


@glyph('notequal', 0x2260)
def notequal(g):
    gap = 92.0                           # as = (ascii.py)
    g.chain(line((80, OP_MID + gap), (520, OP_MID + gap)))
    g.chain(line((80, OP_MID - gap), (520, OP_MID - gap)))
    g.chain(line((200, OP_MID - 214), (400, OP_MID + 214)), pen=(86, 58), caps=('h', 'h'))


def _prime(g, cx):
    # a straight quote leaning right: thick at the top, tapering
    g.chain(line((cx + 44, 718), (cx - 40, 468)).w(1.0, 0.66, 0.0, 1.0))


@glyph('prime', 0x2032)
def prime(g):
    _prime(g, 300)


@glyph('second', 0x2033)
def second(g):
    for cx in (196, 404):
        _prime(g, cx)


@glyph('figuredash', 0x2012)
def figuredash(g):
    # a figure wide (spacing keeps it tabular), at the hyphen's height
    g.chain(line((DLO, OP_MID), (DRO, OP_MID)))


# --- spaces -----------------------------------------------------------------------
# blank; one cell in Mono (fixed pitch), spacing.BLANK widths in the Sans and Fine

for _cp in (0x2002, 0x2003, 0x2007, 0x2008, 0x2009, 0x200A, 0x202F):
    glyph('uni%04X' % _cp, _cp)(lambda g: None)


# --- symbols ------------------------------------------------------------------------

@glyph('uni2713', 0x2713)       # ✓ CHECK MARK
def check(g):
    pen = (100, 72)
    v = (232, 40)
    g.chain(line((70, 330), v), pen=pen, caps=('butt', 'h'))
    g.chain(line(v, (548, 650)), pen=pen, caps=('h', 'butt'))


@glyph('uni2717', 0x2717)       # ✗ BALLOT X
def ballot_x(g):
    pen = (100, 72)
    g.chain(line((96, 40), (504, 620)), pen=pen, caps=('h', 'h'))
    g.chain(line((96, 620), (504, 40)), pen=pen, caps=('h', 'h'))


@glyph('uni25CF', 0x25CF)       # ● BLACK CIRCLE (as ○, cp437pic.py)
def black_circle(g):
    g.fill(ellipse_path(300, MID, 212, 226, 3.2))


@glyph('uni21B5', 0x21B5)       # ↵ DOWNWARDS ARROW WITH CORNER LEFTWARDS
def return_arrow(g):
    from .cp437pic import _head_left, ARR_X0
    wv, wh = g.pen_size(ARR_PEN)          # as drawn (Bold scales the pen)
    sw, sh = wv / 2, wh / 2
    x = 496
    g.chain(line((x, 700), (x, MID - sh)), pen=ARR_PEN)
    g.chain(line((ARR_X0 + ARR_HL - 24, MID), (x + sw, MID)), pen=ARR_PEN)
    _head_left(g, ARR_X0, MID)


# the diagonal arrows: → drawn shorter about the centre and turned, so the
# shaft and head match ↑ ↓ ← → (a 45-degree arrow fits a cell's width)
DIAG_HALF = 356


def _diag_arrow(g, deg):
    cx, cy = 300, MID
    before = len(g.contours)
    tip = cx + DIAG_HALF
    g.chain(line((cx - DIAG_HALF, cy), (tip - ARR_HL + 24, cy)), pen=ARR_PEN)
    _head_right(g, tip, cy)
    g.rotate(deg, cx, cy, since=before)


glyph('uni2196', 0x2196)(lambda g: _diag_arrow(g, 135))     # ↖
glyph('uni2197', 0x2197)(lambda g: _diag_arrow(g, 45))      # ↗
glyph('uni2198', 0x2198)(lambda g: _diag_arrow(g, -45))     # ↘
glyph('uni2199', 0x2199)(lambda g: _diag_arrow(g, -135))    # ↙


@glyph('uniFFFD', 0xFFFD)       # � REPLACEMENT CHARACTER
def replacement(g):
    # a black diamond (♦'s height, straight sides so the mark has room)
    # with the font's own question mark knocked out of it, white
    top, bot = 720, -110
    cy = (top + bot) / 2
    g.contours.append(polygon([(300, top), (590, cy), (300, bot), (10, cy)]))
    before = len(g.contours)
    k = 0.56
    g.use('uni003F', scale=k, about=(300.0, 0.0), dy=cy - k * 380)
    g.contours[before:] = [orient(c, False) for c in g.contours[before:]]
