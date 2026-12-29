"""Lowercase beyond the pilot set (Claude, round 2 rules: sans serif, with
slabs only on the narrow letters i j l). Families share skeletons:
d q from g's bowl, b p as their mirrors, h from n, u as n turned round."""

from . import glyph
from ..geom import line, cubic, sarc, ellipse_path
from ..params import SQ_LOWER as NL, SQ_DOT, M, PEN
from .common import scaled, SW, HW, LS, RS, XT, XB, XH, ASC, DSC, right_bowl, n_arch

SLAB = 'slab'
SH = PEN['slab'][1] / 2      # half a slab as drawn (29 Regular, 39 Bold): flush slabs
from .common import MIDY


def dot(g, x, y, r=60):
    g.fill(ellipse_path(x, y, r, r, SQ_DOT))


@glyph('period', ord('.'))
def period(g):
    dot(g, 300, 60)


@glyph('colon', ord(':'))
def colon(g):
    dot(g, 300, 60)
    dot(g, 300, 400)


@glyph('o', ord('o'))
def o(g):
    g.chain(sarc(300, MIDY, RS - 300, XT - MIDY, NL, 0, 360), closed=True)


@glyph('c', ord('c'))
def c(g):
    g.chain(sarc(300, MIDY, RS - 300, XT - MIDY, NL, 36, 324))


@glyph('d', ord('d'))
def d(g):
    g.chain(line((RS, ASC), (RS, 0)))
    g.chain(*right_bowl())


@glyph('q', ord('q'))
def q(g):
    g.chain(line((RS, XH), (RS, DSC)))
    g.chain(*right_bowl())


@glyph('b', ord('b'))
def b(g):
    g.chain(line((LS, ASC), (LS, 0)))
    g.chain(*[s.mx() for s in right_bowl()])


@glyph('p', ord('p'))
def p(g):
    g.chain(line((LS, XH), (LS, DSC)))
    g.chain(*[s.mx() for s in right_bowl()])


@glyph('h', ord('h'))
def h(g):
    g.chain(line((LS, ASC), (LS, 0)))
    g.chain(*n_arch())


@glyph('u', ord('u'))
def u(g):
    g.chain(*[s.rot180(300, XH / 2) for s in [line((LS, XH), (LS, 0))]])
    g.chain(*[s.rot180(300, XH / 2) for s in n_arch()])


@glyph('r', ord('r'))
def r(g):
    g.chain(line((LS, XH), (LS, 0)))
    g.chain(n_arch()[0],
            sarc(300, 360, RS - 300 + 20, XT - 360, NL, 90, 42))


@glyph('dotlessi', 0x0131)
def dotlessi(g):
    g.chain(line((300, XH), (300, 0)))
    g.chain(line((150, XH - SH), (300, XH - SH)), pen=SLAB)
    g.chain(line((130, SH), (470, SH)), pen=SLAB)


@glyph('i', ord('i'))
def i(g):
    g.use('dotlessi')
    dot(g, 300, 660)


J_X = 380        # j's stem: accents centre on it


@glyph('dotlessj', 0x0237)
def dotlessj(g):
    x = J_X
    g.chain(line((x, XH), (x, -60)),
            sarc(250, -60, x - 250, -60 - (DSC + HW), NL, 360, 270),
            line((250, DSC + HW), (110, DSC + HW)))
    g.chain(line((200, XH - SH), (x, XH - SH)), pen=SLAB)


@glyph('j', ord('j'))
def j(g):
    g.use('dotlessj')
    dot(g, J_X, 660)


@glyph('l', ord('l'))
def l(g):
    g.chain(line((300, ASC), (300, 0)))
    g.chain(line((150, ASC - SH), (300, ASC - SH)), pen=SLAB)
    g.chain(line((130, SH), (470, SH)), pen=SLAB)


@glyph('f', ord('f'))
def f(g):
    x = 240
    top = ASC + M['overshoot'] - HW
    g.chain(line((x, 0), (x, 560)),
            sarc(390, 560, 390 - x, top - 560, NL, 180, 90),
            line((390, top), (510, top)))
    g.chain(line((90, XH - HW), (480, XH - HW)))


@glyph('t', ord('t'))
def t(g):
    x = 240
    g.chain(line((x, 660), (x, 160)),
            sarc(390, 160, 390 - x, 160 - XB, NL, 180, 270),
            line((390, XB), (500, XB)))
    g.chain(line((90, XH - HW), (480, XH - HW)))


DIAG = scaled(112, 68)      # diagonals: a little lighter than a stem, to even colour


@glyph('k', ord('k'))
def k(g):
    g.chain(line((LS, ASC), (LS, 0)))
    a0, a1 = (150, 190), (490, XH)
    g.chain(line(a0, a1), pen=DIAG, caps=('butt', 'h'))
    # the leg springs from the arm's centre line, so no corner pokes out behind it
    lx = 290
    ly = a0[1] + (a1[1] - a0[1]) * (lx - a0[0]) / (a1[0] - a0[0])
    g.chain(line((lx, ly), (500, 0)), pen=DIAG, caps=('butt', 'h'))


@glyph('v', ord('v'))
def v(g):
    g.chain(line((118, XH), (300, 0)), pen=DIAG, caps=('h', 'h'))
    g.chain(line((482, XH), (300, 0)), pen=DIAG, caps=('h', 'h'))


@glyph('w', ord('w'))
def w(g):
    pen = scaled(96, 60)
    g.chain(line((95, XH), (195, 0)), pen=pen, caps=('h', 'h'))
    g.chain(line((300, 390), (195, 0)), pen=pen, caps=('h', 'h'))
    g.chain(line((300, 390), (405, 0)), pen=pen, caps=('h', 'h'))
    g.chain(line((505, XH), (405, 0)), pen=pen, caps=('h', 'h'))


@glyph('x', ord('x'))
def x(g):
    g.chain(line((115, XH), (485, 0)), pen=DIAG, caps=('h', 'h'))
    g.chain(line((485, XH), (115, 0)), pen=DIAG, caps=('h', 'h'))


@glyph('y', ord('y'))
def y(g):
    top, bot = (488, XH), (200, DSC)
    g.chain(line(top, bot), pen=DIAG, caps=('h', 'h'))
    # where the long stroke crosses the baseline: the short arm lands there
    xb = top[0] + (bot[0] - top[0]) * (top[1] - 0) / (top[1] - bot[1])
    g.chain(line((112, XH), (xb, 0)), pen=DIAG, caps=('h', 'h'))


@glyph('z', ord('z'))
def z(g):
    g.chain(line((95, XH - HW), (505, XH - HW)))
    g.chain(line((95, HW), (510, HW)))
    # the diagonal's outer edges end on the bars' outer corners, as Z's
    # (cut inside the bars its corners stood out of their ends in Bold)
    g.z_diagonal((505, XH), (95, 0), 280, pen=DIAG)


@glyph('s', ord('s'))
def s(g):
    rx = 172
    spine = 264
    g.chain(sarc(300, (XT + spine) / 2, rx, (XT - spine) / 2, NL, 28, 270),
            sarc(300, (spine + XB) / 2, rx, (spine - XB) / 2, NL, 90, -152))
