"""CMeDit Fine: the characters glyphs/extra.py adds (€ ‰ ‹ › ™ † ‡ Ĳ ĳ Ŧ ŧ
ẞ − ≠ ′ ″ ‒) in Fine's own shapes, pens and zones. The spaces and the
symbols (✓ ✗ ● ↵ ↖ ↗ ↘ ↙ �) are shared, as the other pictographs are; �
knocks Fine's own question mark out of its diamond."""

from . import glyph
from ..geom import line, sarc
from ..fine import SQC, SQ, SW, HW, CAP, ASC, DSC, XH, CT, CB, FT, LS
from .fine_upper import O_RX, O_RY, MID, LSTEM
from .fine_punct import OP_MID, HYPH_Y, DIAG
from .fine_special import BAR, SLASH

V = 'fine'


# --- Windows-1252 ---------------------------------------------------------------

@glyph('Euro', 0x20AC, variant=V)
def euro(g):
    # Fine's C, narrower, crossed by two bars a clear pixel apart at 12 px
    g.chain(sarc(340, MID, O_RX - 52, O_RY, SQC, 44, 316))
    for y in (MID + 84, MID - 84):
        g.chain(line((24, y), (390, y)), pen=(88, 64))


@glyph('perthousand', 0x2030, variant=V)
def perthousand(g):
    # % (fine_punct.py) with a third ring beside the lower one
    g.chain(line((104, 0), (496, CAP)), pen=(82, 70), caps=('h', 'h'))
    ring = (68, 58)
    g.chain(sarc(118, 538, 100, 128, 2.2, 0, 360), pen=ring, closed=True)
    for cx in (482, 816):
        g.chain(sarc(cx, 172, 100, 128, 2.2, 0, 360), pen=ring, closed=True)


def _guillemet(g, mirror=False):
    dx, dy, x0 = 156.0, 152.0, 222.0       # one half of « » (fine_punct.py)
    for s in (line((x0, HYPH_Y), (x0 + dx, HYPH_Y + dy)),
              line((x0, HYPH_Y), (x0 + dx, HYPH_Y - dy))):
        g.chain(s.mx() if mirror else s, pen=DIAG, caps=('v', 'v'))


@glyph('guilsinglleft', 0x2039, variant=V)
def guilsinglleft(g):
    _guillemet(g)


@glyph('guilsinglright', 0x203A, variant=V)
def guilsinglright(g):
    _guillemet(g, mirror=True)


@glyph('trademark', 0x2122, variant=V)
def trademark(g):
    # small T and M on the cap height, drawn with their own pen: scaled
    # capitals (as ¹ ² ³ are) went grey at text sizes. M splays as Fine's M
    pen, dpen = (68, 58), (62, 54)
    top, bot = CAP, 334
    hb = g.pen_size(pen)[1] / 2
    g.chain(line((0, top - hb), (276, top - hb)), pen=pen)
    g.chain(line((138, top - hb), (138, bot)), pen=pen)
    l0, l1, r1, r0 = 340, 350, 626, 636
    g.chain(line((l0, bot), (l1, top)), pen=pen, caps=('butt', 'h'))
    g.chain(line((r0, bot), (r1, top)), pen=pen, caps=('butt', 'h'))
    apex = ((l0 + r0) / 2, bot + 70)
    g.chain(line((l1, top), apex), pen=dpen, caps=('h', 'h'))
    g.chain(line((r1, top), apex), pen=dpen, caps=('h', 'h'))


@glyph('dagger', 0x2020, variant=V)
def dagger(g):
    g.chain(line((300, DSC + 40), (300, ASC)))
    g.chain(line((132, 548), (468, 548)))


@glyph('daggerdbl', 0x2021, variant=V)
def daggerdbl(g):
    g.chain(line((300, DSC + 40), (300, ASC)))
    g.chain(line((132, 560), (468, 560)))
    g.chain(line((132, 60), (468, 60)))


# --- Latin Extended-A, capital sharp s -----------------------------------------

@glyph('Tbar', 0x0166, variant=V)
def Tbar(g):
    g.use('T')
    g.chain(line((166, 372), (434, 372)), pen=BAR)       # H's bar height


@glyph('tbar', 0x0167, variant=V)
def tbar(g):
    g.use('t')
    g.chain(line((126, 312), (352, 312)), pen=BAR)


@glyph('IJ', 0x0132, variant=V)
def IJ(g):
    # I keeps its serifs (Fine's I is never l); J clear of its stem
    g.use('I', dx=-150)
    g.use('J', dx=178)


@glyph('ij', 0x0133, variant=V)
def ij(g):
    g.use('i', dx=-150)
    g.use('j', dx=70)


@glyph('uni1E9E', 0x1E9E, variant=V)
def Germandbls(g):
    # flat-topped capital sharp s: stem, top bar, a diagonal into the lower bowl
    g.chain(line((LSTEM, 0), (LSTEM, CAP)))
    jy, xr = 440, 548
    x_tr = xr - 52
    g.chain(line((LSTEM, FT), (x_tr, FT)))
    # the diagonal's outer edges end on the top bar's right corner and on
    # the bowl's top bar's lower left corner (as Z's do), and that bar
    # starts on the diagonal's left edge: a centred cut left a notch under
    # the join, a bar starting at the corner a ledge over it
    diag = g.z_diagonal((x_tr, CAP), (262, jy - HW), x_tr - 300, pen=DIAG)
    bx = g.span(diag, pen=DIAG, caps=('h', 'h'), y=jy + HW)[0] + 1
    cx = 320
    g.chain(line((bx, jy), (cx, jy)),
            sarc(cx, (jy + CB) / 2, 206, (jy - CB) / 2, SQC, 90, -90),
            line((cx, CB), (240, CB)))


# --- maths, primes, dashes ----------------------------------------------------------

@glyph('minus', 0x2212, variant=V)
def minus(g):
    g.chain(line((78, OP_MID), (522, OP_MID)))           # +'s bar


@glyph('notequal', 0x2260, variant=V)
def notequal(g):
    gap = 102.0                                          # as =
    g.chain(line((78, OP_MID + gap), (522, OP_MID + gap)))
    g.chain(line((78, OP_MID - gap), (522, OP_MID - gap)))
    g.chain(line((196, OP_MID - 236), (404, OP_MID + 236)), pen=SLASH, caps=('h', 'h'))


def _prime(g, cx):
    g.chain(line((cx + 40, 748), (cx - 40, 480)).w(1.04, 0.66, 0.0, 1.0))


@glyph('prime', 0x2032, variant=V)
def prime(g):
    _prime(g, 300)


@glyph('second', 0x2033, variant=V)
def second(g):
    for cx in (204, 396):
        _prime(g, cx)


@glyph('figuredash', 0x2012, variant=V)
def figuredash(g):
    g.chain(line((66, HYPH_Y), (534, HYPH_Y)))           # the figures' width
