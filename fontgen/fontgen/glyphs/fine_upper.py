"""CMeDit Fine: capitals and figures (docs/fine-brief.md). Humanist
proportions: O C D G Q N U wide and round, E F L S P B narrow, so a word
in capitals keeps a varied silhouette. I carries serifs (Il1 differ), Q's
tail crosses the baseline, 0 is narrower than O and slashed."""

from . import glyph
from ..geom import line, cubic, sarc
from ..fine import SQC, SQD, SW, HW, COS, CAP, CT, CB, FT, FB

V = 'fine'
DIAG = 'diag'
MID = (CT + CB) / 2           # centre of a round capital (355)
LSTEM = 104                   # left stem of B D E F L P R (outer edge 70)


def _shift(g, dx):
    """Move what is drawn so far sideways (centring a figure in its cell)."""
    g.contours = [[(x + dx, y, on) for x, y, on in c] for c in g.contours]


def _pt(seg, t):
    return seg.piece.pt(t)


def _ahead(seg, dist, t=1.0):
    """A control point dist along the tangent at t (for a smooth join)."""
    x, y = seg.piece.pt(t)
    dx, dy = seg.piece.d(t)
    k = dist / (dx * dx + dy * dy) ** 0.5
    return (x + dx * k, y + dy * k)


# --- straight capitals -------------------------------------------------------

@glyph('H', ord('H'), variant=V)
def H(g):
    g.chain(line((66, CAP), (66, 0)))
    g.chain(line((534, CAP), (534, 0)))
    g.chain(line((66, 372), (534, 372)))


@glyph('E', ord('E'), variant=V)
def E(g):
    g.chain(line((LSTEM, 0), (LSTEM, CAP)))
    g.chain(line((LSTEM, FT), (494, FT)))
    g.chain(line((LSTEM, 372), (464, 372)))
    g.chain(line((LSTEM, FB), (504, FB)))


@glyph('F', ord('F'), variant=V)
def F(g):
    g.chain(line((LSTEM, 0), (LSTEM, CAP)))
    g.chain(line((LSTEM, FT), (490, FT)))
    g.chain(line((LSTEM, 356), (456, 356)))


@glyph('L', ord('L'), variant=V)
def L(g):
    g.chain(line((LSTEM + 14, CAP), (LSTEM + 14, 0)))
    g.chain(line((LSTEM + 14, FB), (490, FB)))


@glyph('T', ord('T'), variant=V)
def T(g):
    g.chain(line((36, FT), (564, FT)))
    g.chain(line((300, FT), (300, 0)))


@glyph('I', ord('I'), variant=V)
def I(g):
    # serifs: I is never l or 1
    sh = 35
    g.chain(line((300, 0), (300, CAP)))
    g.chain(line((196, CAP - sh), (404, CAP - sh)), pen='slab')
    g.chain(line((196, sh), (404, sh)), pen='slab')


@glyph('J', ord('J'), variant=V)
def J(g):
    g.chain(line((404, CAP), (404, 210)),
            sarc(264, 210, 140, 210 - CB, SQC, 360, 198))


# --- rounds -----------------------------------------------------------------

O_RX = 282
O_RY = CT - MID


@glyph('O', ord('O'), variant=V)
def O(g):
    g.chain(sarc(300, MID, O_RX, O_RY, SQC, 0, 360), closed=True)


@glyph('Q', ord('Q'), variant=V)
def Q(g):
    g.use('O')
    g.chain(line((350, 70), (500, -150)), pen=DIAG, caps=('butt', 'h'))


@glyph('C', ord('C'), variant=V)
def C(g):
    g.chain(sarc(312, MID, O_RX - 12, O_RY, SQC, 44, 316))


@glyph('G', ord('G'), variant=V)
def G_(g):
    # the bowl closes up to its own middle and a bar goes in: no spur to
    # kink or blot at small sizes
    arc = sarc(312, MID, O_RX - 12, O_RY, SQC, 44, 360)
    ex, ey = _pt(arc, 1.0)
    g.chain(arc)
    g.chain(line((350, ey), (ex + SW, ey)))


@glyph('D', ord('D'), variant=V)
def D(g):
    g.chain(line((LSTEM, 0), (LSTEM, CAP)))
    ry = (FT - FB) / 2
    g.chain(line((LSTEM, FT), (310, FT)),
            sarc(310, FB + ry, 236, ry, SQC, 90, -90),
            line((310, FB), (LSTEM, FB)))


@glyph('U', ord('U'), variant=V)
def U(g):
    g.chain(line((70, CAP), (70, 250)),
            sarc(300, 250, 230, 250 - CB, SQC, 180, 360),
            line((530, 250), (530, CAP)))


@glyph('S', ord('S'), variant=V)
def S(g):
    spine = 384
    g.chain(sarc(300, (CT + spine) / 2, 200, (CT - spine) / 2, SQC, 38, 270),
            sarc(300, (spine + CB) / 2, 214, (spine - CB) / 2, SQC, 90, -146))


# --- bowls on stems -----------------------------------------------------------

def _bowl(g, top, bot, rx, x0=LSTEM, cx=None):
    cx = cx if cx is not None else 300 - (232 - rx)
    ry = (top - bot) / 2
    g.chain(line((x0, top), (cx, top)),
            sarc(cx, bot + ry, rx, ry, SQC, 90, -90),
            line((cx, bot), (x0, bot)))


@glyph('P', ord('P'), variant=V)
def P(g):
    g.chain(line((LSTEM, 0), (LSTEM, CAP)))
    _bowl(g, FT, 330, 206, cx=290)


@glyph('B', ord('B'), variant=V)
def B(g):
    g.chain(line((LSTEM, 0), (LSTEM, CAP)))
    _bowl(g, FT, 390, 172, cx=290)
    _bowl(g, 390, FB, 206, cx=300)


@glyph('R', ord('R'), variant=V)
def R(g):
    g.chain(line((LSTEM, 0), (LSTEM, CAP)))
    _bowl(g, FT, 350, 202, cx=290)
    g.chain(line((310, 350), (528, 0)), pen=DIAG, caps=('butt', 'h'))


# --- diagonals -----------------------------------------------------------------

@glyph('A', ord('A'), variant=V)
def A(g):
    g.chain(line((44, 0), (300, CAP)), pen=DIAG, caps=('h', 'h'))
    g.chain(line((556, 0), (300, CAP)), pen=DIAG, caps=('h', 'h'))
    y = 226
    k = y / CAP
    g.chain(line((44 + 256 * k, y), (556 - 256 * k, y)))


@glyph('V', ord('V'), variant=V)
def V_(g):
    g.chain(line((44, CAP), (300, 0)), pen=DIAG, caps=('h', 'h'))
    g.chain(line((556, CAP), (300, 0)), pen=DIAG, caps=('h', 'h'))


@glyph('W', ord('W'), variant=V)
def W(g):
    out = line((-96, CAP), (112, 0))
    inn = line((112, 0), (300, 620))
    for sg in (out, inn, inn.mx(), out.mx()):
        g.chain(sg, pen=(80, 68), caps=('h', 'h'))      # lighter: no dark knot at 12 px


@glyph('X', ord('X'), variant=V)
def X(g):
    g.chain(line((62, CAP), (538, 0)), pen=DIAG, caps=('h', 'h'))
    g.chain(line((538, CAP), (62, 0)), pen=DIAG, caps=('h', 'h'))


@glyph('Y', ord('Y'), variant=V)
def Y(g):
    g.chain(line((48, CAP), (300, 330)), pen=DIAG, caps=('h', 'butt'))
    g.chain(line((552, CAP), (300, 330)), pen=DIAG, caps=('h', 'butt'))
    g.chain(line((300, 350), (300, 0)))


@glyph('Z', ord('Z'), variant=V)
def Z(g):
    g.chain(line((54, FT), (546, FT)))
    g.chain(line((46, FB), (558, FB)))
    g.chain(line((484, FT), (118, FB)), pen=DIAG, caps=('h', 'h'))


@glyph('K', ord('K'), variant=V)
def K(g):
    g.chain(line((LSTEM - 4, CAP), (LSTEM - 4, 0)))
    a0, a1 = (LSTEM + 10, 236), (524, CAP)
    g.chain(line(a0, a1), pen=DIAG, caps=('butt', 'h'))
    lx = 270
    ly = a0[1] + (a1[1] - a0[1]) * (lx - a0[0]) / (a1[0] - a0[0])
    g.chain(line((lx, ly), (548, 0)), pen=DIAG, caps=('butt', 'h'))


@glyph('M', ord('M'), variant=V)
def M_(g):
    # wide (r1): four strokes need 9 px at 12 px, not 6
    g.chain(line((12, 0), (30, CAP)), pen='dense', caps=('butt', 'h'))
    g.chain(line((588, 0), (570, CAP)), pen='dense', caps=('butt', 'h'))
    g.chain(line((30, CAP), (300, 160)), pen='dense', caps=('h', 'h'))
    g.chain(line((570, CAP), (300, 160)), pen='dense', caps=('h', 'h'))


@glyph('N', ord('N'), variant=V)
def N(g):
    g.chain(line((70, 0), (70, CAP)))
    g.chain(line((530, 0), (530, CAP)))
    g.chain(line((70, CAP), (530, 0)), pen=DIAG, caps=('h', 'h'))


# --- figures: tabular, lining, cap height -----------------------------------

@glyph('zero', ord('0'), variant=V)
def zero(g):
    # narrower than O, with a slash inside: two differences. The slash is
    # long and light so it reads as a line with white on both sides, not a
    # waist (r1: a heavy short slash made 0 an 8 at 12 px)
    g.chain(sarc(300, MID, 192, O_RY, SQD, 0, 360), closed=True)
    g.chain(line((226, 196), (374, 514)), pen=(54, 46), caps=('round', 'round'))


@glyph('uni0031', ord('1'), variant=V)
def one(g):
    x = 324
    g.chain(line((x, 0), (x, CAP)), caps=('butt', 'h'))
    g.chain(line((x, CAP), (150, 556)), pen=DIAG, caps=('h', 'round'))
    g.chain(line((160, FB), (486, FB)))


@glyph('uni0032', ord('2'), variant=V)
def two(g):
    arc = sarc(296, 512, 188, CT - 512, SQD, 158, -18)
    px, py = _pt(arc, 1.0)
    g.chain(arc, cubic((px, py), _ahead(arc, 140), (230, 160), (122, FB + 4)))
    g.chain(line((112, FB), (498, FB)))


@glyph('uni0033', ord('3'), variant=V)
def three(g):
    mid = 384
    g.chain(sarc(286, (CT + mid) / 2, 178, (CT - mid) / 2, SQD, 150, -90))
    g.chain(sarc(286, (mid + CB) / 2, 196, (mid - CB) / 2, SQD, 90, -150))
    g.chain(line((236, mid), (290, mid)))


@glyph('uni0034', ord('4'), variant=V)
def four(g):
    # open: the diagonal stops short of the stem's top
    g.chain(line((396, 640), (396, 0)))
    g.chain(line((330, CAP), (82, 216)), pen=DIAG, caps=('h', 'butt'))
    g.chain(line((82, 216), (526, 216)), caps=('round', 'butt'))
    _shift(g, 19)                     # centred in the tabular cell (r1)


@glyph('uni0035', ord('5'), variant=V)
def five(g):
    g.chain(line((486, FT), (178, FT)))
    g.chain(line((178, CAP), (160, 388)), caps=('butt', 'butt'))
    g.chain(cubic((164, 394), (206, 428), (250, 446), (300, 446)),
            sarc(300, 236, 200, 446 - 236, SQD, 90, -142))
    _shift(g, -21)


@glyph('uni0036', ord('6'), variant=V)
def six(g):
    by = 232
    g.chain(sarc(300, by, 200, by - CB, SQD, 0, 360), closed=True)
    g.chain(cubic((100, by + 10), (96, 520), (200, CT), (334, CT)),
            cubic((334, CT), (388, CT), (430, CT - 10), (462, CT - 40)))


@glyph('uni0039', ord('9'), variant=V)
def nine(g):
    by = 232
    oy = MID
    g.chain(sarc(300, by, 200, by - CB, SQD, 0, 360).rot180(300, oy), closed=True)
    g.chain(cubic((100, by + 10), (96, 520), (200, CT), (334, CT)).rot180(300, oy),
            cubic((334, CT), (388, CT), (430, CT - 10), (462, CT - 40)).rot180(300, oy))


@glyph('uni0037', ord('7'), variant=V)
def seven(g):
    g.chain(line((96, FT), (504, FT)))
    g.chain(cubic((498, FT), (380, 500), (250, 300), (246, 0)), pen=DIAG)
    _shift(g, -15)


@glyph('uni0038', ord('8'), variant=V)
def eight(g):
    mid = 392
    g.chain(sarc(300, (CT + mid) / 2, 172, (CT - mid) / 2, SQD, 0, 360), closed=True)
    g.chain(sarc(300, (mid + CB) / 2, 194, (mid - CB) / 2, SQD, 0, 360), closed=True)
