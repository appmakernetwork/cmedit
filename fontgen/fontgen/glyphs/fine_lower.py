"""CMeDit Fine: lowercase (docs/fine-brief.md). Humanist skeletons: open
apertures, rounded-oval bowls, junctions thinned where arches leave stems.
Families share skeletons: h m r from n's arch, u is n turned round, b p
mirror d q, i j l t f keep their own distinguishing parts."""

from . import glyph
from ..geom import line, cubic, sarc, ellipse_path
from ..fine import (SQ, SQ_DOT, SW, HW, OS, LO, RO, LS, RS, XT, XB, XH, ASC, DSC,
                    MIDY, DOT_R, DOT_Y, PUNCT_R, FPEN)

V = 'fine'
DIAG = 'diag'
BOWL_L = 98          # a bowl's left centre line (outer edge 72: rounds sit wider)


def dot(g, x, y, r=DOT_R):
    g.fill(ellipse_path(x, y, r, r, SQ_DOT))


def arch(x0=LS, x1=RS, top=XT, spring=412, shoulder=336):
    """n's arch from the stem at x0 to a leg at x1: a thinned rise out of
    the stem, a round shoulder, and the leg down to the baseline."""
    mid = (x0 + x1) / 2
    return [cubic((x0, spring), (x0 + 16, spring + 72), (x0 + 0.38 * (x1 - x0), top), (mid, top))
            .w(0.66, 1.0, 0.0, 0.55),
            sarc(mid, shoulder, x1 - mid, top - shoulder, SQ, 90, 0),
            line((x1, shoulder), (x1, 0))]


def bowl_right(top=XT, bot=XB, stem=RS, left=BOWL_L, join=74):
    """A bowl round on the left meeting a stem on the right (d q g a's
    lower storey uses its own). Joins are thinned so the crotches stay open."""
    mid = (top + bot) / 2
    cx = 300
    return [cubic((cx, top), (cx + 92, top), (stem - 34, top - 14), (stem, top - join)).w(1.0, 0.7, 0.5, 1.0).rev(),
            sarc(cx, mid, cx - left, top - mid, SQ, 90, 270),
            cubic((cx, bot), (cx + 92, bot), (stem - 34, bot + 14), (stem, bot + join)).w(1.0, 0.7, 0.5, 1.0)]


# --- n family --------------------------------------------------------------

@glyph('n', ord('n'), variant=V)
def n(g):
    g.chain(line((LS, XH), (LS, 0)))
    g.chain(*arch())


@glyph('h', ord('h'), variant=V)
def h(g):
    g.chain(line((LS, ASC), (LS, 0)))
    g.chain(*arch())


@glyph('m', ord('m'), variant=V)
def m(g):
    # three stems 306 apart on a slightly lighter pen: each counter is
    # 0.84 of n's (220 against 262), so m is wider than a cell, as it
    # should be, and its counters don't fill in at 11 px
    pen = 'dense'
    sw, hw = FPEN[pen][0] / 2, FPEN[pen][1] / 2
    top = XH + OS - hw
    xs = (-20, 300, 620)
    g.chain(line((xs[0], XH), (xs[0], 0)), pen=pen)
    for x0, x1 in ((xs[0], xs[1]), (xs[1], xs[2])):
        g.chain(*arch(x0, x1, top=top, spring=422, shoulder=344), pen=pen)


@glyph('u', ord('u'), variant=V)
def u(g):
    g.chain(*[s.rot180(301, XH / 2) for s in [line((LS, XH), (LS, 0))]])
    g.chain(*[s.rot180(301, XH / 2) for s in arch()])


@glyph('r', ord('r'), variant=V)
def r(g):
    # a short arm, ending in a slight droop: rn stays two letters
    g.chain(line((LS, XH), (LS, 0)))
    g.chain(cubic((LS, 412), (LS + 16, 484), (172, XT), (238, XT)).w(0.66, 1.0, 0.0, 0.55),
            cubic((238, XT), (288, XT), (326, XT - 12), (346, XT - 60)))


# --- rounds ----------------------------------------------------------------

O_RX = 300 - BOWL_L        # 182


@glyph('o', ord('o'), variant=V)
def o(g):
    g.chain(sarc(300, MIDY, O_RX, XT - MIDY, SQ, 0, 360), closed=True)


@glyph('c', ord('c'), variant=V)
def c(g):
    g.chain(sarc(306, MIDY, O_RX - 6, XT - MIDY, SQ, 44, 316))


@glyph('e', ord('e'), variant=V)
def e(g):
    bar = 268                       # low enough that the closed eye holds 2 px at 11 px (r1)
    g.chain(sarc(300, bar, O_RX, XT - bar, SQ, 0, 180),
            sarc(300, bar, O_RX, bar - XB, SQ, 180, 322))
    g.chain(line((BOWL_L, bar), (300 + O_RX + SW, bar)), pen='bowl')


@glyph('a', ord('a'), variant=V)
def a(g):
    # hood: an open terminal, a round shoulder, the stem
    g.chain(cubic((300, XT), (204, XT), (148, XT - 8), (114, XT - 36)).rev(),
            sarc(300, 360, RS - 300, XT - 360, SQ, 90, 0),
            line((RS, 360), (RS, 0)))
    # a big lower bowl, its top a little over half the x-height
    roof = 298
    bot = XB
    cy = (roof + bot) / 2
    g.chain(line((RS, roof), (262, roof)),
            sarc(262, cy, 262 - 104, roof - cy, 2.5, 90, 270),
            cubic((262, bot), (360, bot), (430, bot + 20), (RS, bot + 84)).w(1.0, 0.7, 0.55, 1.0),
            pen='bowl')


@glyph('s', ord('s'), variant=V)
def s(g):
    spine = 288
    g.chain(sarc(302, (XT + spine) / 2, 162, (XT - spine) / 2, SQ, 36, 270),
            sarc(302, (spine + XB) / 2, 178, (spine - XB) / 2, SQ, 90, -148))


@glyph('d', ord('d'), variant=V)
def d(g):
    g.chain(line((RS, ASC), (RS, 0)))
    g.chain(*bowl_right())


@glyph('q', ord('q'), variant=V)
def q(g):
    g.chain(line((RS, XH), (RS, DSC)))
    g.chain(*bowl_right())


@glyph('b', ord('b'), variant=V)
def b(g):
    g.chain(line((600 - RS, ASC), (600 - RS, 0)))
    g.chain(*[s.mx() for s in bowl_right()])


@glyph('p', ord('p'), variant=V)
def p(g):
    g.chain(line((600 - RS, XH), (600 - RS, DSC)))
    g.chain(*[s.mx() for s in bowl_right()])


@glyph('g', ord('g'), variant=V)
def g_(g):
    hook_y = -46
    bottom = DSC - OS + HW                  # -187: the hook's centre line
    g.chain(line((RS, XH), (RS, hook_y)),
            sarc(296, hook_y, RS - 296, hook_y - bottom, SQ, 360, 212))
    g.chain(*bowl_right(bot=XB + 10))


# --- narrow letters with their own marks of identity ------------------------

@glyph('dotlessi', 0x0131, variant=V)
def dotlessi(g):
    g.chain(line((300, XH), (300, 0)))


@glyph('i', ord('i'), variant=V)
def i(g):
    g.use('dotlessi')
    dot(g, 300, DOT_Y)


J_X = 340


@glyph('dotlessj', 0x0237, variant=V)
def dotlessj(g):
    bottom = DSC - OS + HW
    g.chain(line((J_X, XH), (J_X, -40)),
            sarc(J_X - 150, -40, 150, -40 - bottom, SQ, 360, 270),
            line((J_X - 150, bottom), (J_X - 196, bottom)))


@glyph('j', ord('j'), variant=V)
def j(g):
    g.use('dotlessj')
    dot(g, J_X, DOT_Y)


@glyph('l', ord('l'), variant=V)
def l(g):
    # a tail: l never reads as I or 1
    x = 262
    g.chain(line((x, ASC), (x, 150)),
            sarc(x + 106, 150, 106, 150 - XB, SQ, 180, 270),
            line((x + 106, XB), (x + 162, XB)))


@glyph('t', ord('t'), variant=V)
def t(g):
    x = 236
    g.chain(line((x, 664), (x, 150)),
            sarc(x + 112, 150, 112, 150 - XB, SQ, 180, 270),
            line((x + 112, XB), (x + 196, XB)))
    g.chain(line((86, XH - HW), (450, XH - HW)))         # long both ways


@glyph('f', ord('f'), variant=V)
def f(g):
    x = 232
    top = ASC + OS - HW
    g.chain(line((x, 0), (x, 580)),
            sarc(x + 148, 580, 148, top - 580, SQ, 180, 90),
            line((x + 148, top), (x + 194, top)))
    g.chain(line((96, XH - HW), (430, XH - HW)))


# --- diagonals --------------------------------------------------------------

@glyph('k', ord('k'), variant=V)
def k(g):
    g.chain(line((LS - 4, ASC), (LS - 4, 0)))
    a0, a1 = (LS + 10, 168), (500, XH)
    g.chain(line(a0, a1), pen=DIAG, caps=('butt', 'h'))
    lx = 268
    ly = a0[1] + (a1[1] - a0[1]) * (lx - a0[0]) / (a1[0] - a0[0])
    g.chain(line((lx, ly), (516, 0)), pen=DIAG, caps=('butt', 'h'))


@glyph('v', ord('v'), variant=V)
def v(g):
    g.chain(line((78, XH), (300, 0)), pen=DIAG, caps=('h', 'h'))
    g.chain(line((522, XH), (300, 0)), pen=DIAG, caps=('h', 'h'))


@glyph('w', ord('w'), variant=V)
def w(g):
    out = line((-14, XH), (150, 0))
    inn = line((150, 0), (300, 480))
    for sg in (out, inn, inn.mx(), out.mx()):
        g.chain(sg, pen='dense', caps=('h', 'h'))


@glyph('x', ord('x'), variant=V)
def x(g):
    g.chain(line((86, XH), (514, 0)), pen=DIAG, caps=('h', 'h'))
    g.chain(line((514, XH), (86, 0)), pen=DIAG, caps=('h', 'h'))


@glyph('y', ord('y'), variant=V)
def y(g):
    top, bot = (522, XH), (196, DSC)
    g.chain(line(top, bot), pen=DIAG, caps=('h', 'h'))
    xb = top[0] + (bot[0] - top[0]) * top[1] / (top[1] - bot[1])
    g.chain(line((78, XH), (xb, 0)), pen=DIAG, caps=('h', 'h'))


@glyph('z', ord('z'), variant=V)
def z(g):
    g.chain(line((92, XH - HW), (504, XH - HW)))
    g.chain(line((88, HW), (514, HW)))
    g.chain(line((444, XH - HW), (158, HW)), pen=DIAG, caps=('h', 'h'))


@glyph('period', ord('.'), variant=V)
def period(g):
    dot(g, 300, PUNCT_R, PUNCT_R)


@glyph('colon', ord(':'), variant=V)
def colon(g):
    dot(g, 300, PUNCT_R, PUNCT_R)
    dot(g, 300, XH - PUNCT_R, PUNCT_R)
