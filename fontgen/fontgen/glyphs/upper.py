"""Uppercase Latin capitals A–Z (excluding O and Q, which live in pilot.py).

Design rules: heavy 120/68 elliptical pen (near-2:1 contrast), squarish
superellipse bowls (NC = SQ_CAPS = 3.8), sans-serif except narrow anchors
(I gets top/bottom slabs; J gets a top-left slab). Full-width zone LO..RO
(60..540), default stems centred at LS/RS (120/480), flat apexes inside 0..CAP.
"""

import math

from . import glyph, drawn_pen
from ..geom import line, sarc
from ..params import SQ_CAPS as NC, PEN
from .common import scaled, SW, HW, LO, RO, LS, RS, CAP, CT, CB, FT, FB


def _hx(dx, dy, pen, drawn=False):
    """Half horizontal span of a straight stroke (dx, dy) cut horizontally,
    for the nominal pen: A K R V W X Z are proportioned on these widths,
    Bold's wider strokes spreading past them (placing Bold's outer edges
    exactly would close their counters). Joins that must meet an edge
    exactly pass drawn=True."""
    a, b = (w / 2.0 for w in (drawn_pen(pen) if drawn else pen))
    return math.hypot(a, b * (dx / dy))


# ---------------------------------------------------------------------------
# Round family: C, G, U  (matching O and Q in pilot.py)

@glyph('C', ord('C'))
def C(g):
    ry = (CT - CB) / 2
    g.chain(sarc(300, 350, RS - 300, ry, NC, 24, 336))


@glyph('G', ord('G'))
def G(g):
    mid = 340
    # Upper/left/bottom bowl matching O and C, rising into the crossbar level
    g.chain(sarc(300, mid, RS - 300, CT - mid, NC, 24, 180),
            sarc(300, mid, RS - 300, mid - CB, NC, 180, 360))
    # Horizontal inward crossbar flush with outer right edge RO
    g.chain(line((290, mid), (RO, mid)))


@glyph('U', ord('U'))
def U(g):
    cy = 340
    g.chain(line((LS, CAP), (LS, cy)),
            sarc(300, cy, RS - 300, cy - CB, NC, 180, 360),
            line((RS, cy), (RS, CAP)))


# ---------------------------------------------------------------------------
# Stem & bar family: H, E, F, L, T, I, J

@glyph('H', ord('H'))
def H(g):
    mid = 365
    g.chain(line((LS, 0), (LS, CAP)))
    g.chain(line((RS, 0), (RS, CAP)))
    g.chain(line((LS, mid), (RS, mid)))


@glyph('E', ord('E'))
def E(g):
    mid = 365
    g.chain(line((LS, 0), (LS, CAP)))
    g.chain(line((LS, FT), (RO - 8, FT)))
    g.chain(line((LS, mid), (RO - 52, mid)))
    g.chain(line((LS, FB), (RO, FB)))


@glyph('F', ord('F'))
def F(g):
    lx = LS + 14
    mid = 355
    g.chain(line((lx, 0), (lx, CAP)))
    g.chain(line((lx, FT), (RO, FT)))
    g.chain(line((lx, mid), (RO - 44, mid)))


@glyph('L', ord('L'))
def L(g):
    lx = LS + 18
    g.chain(line((lx, 0), (lx, CAP)))
    g.chain(line((lx, FB), (RO, FB)))


@glyph('T', ord('T'))
def T(g):
    g.chain(line((300, 0), (300, CAP)))
    g.chain(line((LO, FT), (RO, FT)))


@glyph('I', ord('I'))
def I(g):
    sh = PEN['slab'][1] / 2
    g.chain(line((300, 0), (300, CAP)))
    g.chain(line((130, CAP - sh), (470, CAP - sh)), pen='slab')
    g.chain(line((130, sh), (470, sh)), pen='slab')


@glyph('J', ord('J'))
def J(g):
    sh = PEN['slab'][1] / 2
    rx_stem = RS - 18                    # 462 -> outer right 522
    cy = 240
    cx = (LS + rx_stem) / 2              # 291 -> left outer 60
    g.chain(line((rx_stem, CAP), (rx_stem, cy)),
            sarc(cx, cy, rx_stem - cx, cy - CB, NC, 360, 194))
    # Top-left slab flush with outer right edge of stem
    g.chain(line((210, CAP - sh), (rx_stem + SW, CAP - sh)), pen='slab')


# ---------------------------------------------------------------------------
# Bowl-on-stem family: D, B, P, R

@glyph('D', ord('D'))
def D(g):
    cx = 255
    g.chain(line((LS, 0), (LS, CAP)))
    g.chain(line((LS, FT), (cx, FT)),
            sarc(cx, CAP / 2, RS - cx, FT - CAP / 2, NC, 90, -90),
            line((cx, FB), (LS, FB)))


@glyph('B', ord('B'))
def B(g):
    bh = PEN['bowl'][1] / 2
    ft = CAP - bh
    fb = bh
    mid = 370
    n_waist = max(2.4, NC - 1.2)         # sculpted waist indent at 12-16 px
    g.chain(line((LS, 0), (LS, CAP)))
    # Upper bowl: NC outer shoulder, softer pinch into the waist
    rx_t = RS - 22
    cy_t = (ft + mid) / 2
    g.chain(line((LS, ft), (285, ft)),
            sarc(285, cy_t, rx_t - 285, ft - cy_t, NC, 90, 0),
            sarc(255, cy_t, rx_t - 255, cy_t - mid, n_waist, 0, -90),
            line((255, mid), (LS, mid)),
            pen='bowl')
    # Lower bowl: sculpted waist opening into an NC lower-right heel
    rx_b = RS
    cy_b = (mid + fb) / 2
    g.chain(line((LS, mid), (265, mid)),
            sarc(265, cy_b, rx_b - 265, mid - cy_b, n_waist, 90, 0),
            sarc(295, cy_b, rx_b - 295, cy_b - fb, NC, 0, -90),
            line((295, fb), (LS, fb)),
            pen='bowl')


@glyph('P', ord('P'))
def P(g):
    lx = LS + 8
    mid = 325
    rx = RS - 4
    cx = 300
    cy = (FT + mid) / 2
    g.chain(line((lx, 0), (lx, CAP)))
    g.chain(line((lx, FT), (cx, FT)),
            sarc(cx, cy, rx - cx, FT - cy, NC, 90, -90),
            line((cx, mid), (lx, mid)))


@glyph('R', ord('R'))
def R(g):
    mid = 335
    rx = RS - 8
    cx = 295
    cy = (FT + mid) / 2
    g.chain(line((LS, 0), (LS, CAP)))
    g.chain(line((LS, FT), (cx, FT)),
            sarc(cx, cy, rx - cx, FT - cy, NC, 90, -90),
            line((cx, mid), (LS, mid)))
    # Straight diagonal leg branching cleanly from bowl bottom bar
    leg_pen = scaled(116, 68)
    hx = _hx(128, -mid, leg_pen)
    g.chain(line((350, mid), (RO - hx, 0)), pen=leg_pen, caps=('h', 'h'))


# ---------------------------------------------------------------------------
# Spine: S  (two stacked NC superellipse bowls matching O/C/G and s)

@glyph('S', ord('S'))
def S(g):
    spine = 364
    rx_t = RS - 300 - 12                # 168 -> upper outer 72..528
    rx_b = RS - 300                     # 180 -> lower outer 60..540
    g.chain(
        sarc(300, (CT + spine) / 2, rx_t, (CT - spine) / 2, NC, 24, 270),
        sarc(300, (spine + CB) / 2, rx_b, (spine - CB) / 2, NC, 90, -156),
    )


# ---------------------------------------------------------------------------
# Diagonal family: A, V, W, M, N, X, Y, Z, K

@glyph('A', ord('A'))
def A(g):
    pen = scaled(114, 68)
    dx = 172
    hx = _hx(dx, CAP, pen)
    x_bot = LO + hx
    x_top = 292
    leg = line((x_bot, 0), (x_top, CAP))
    g.chain(leg, pen=pen, caps=('h', 'h'))
    g.chain(leg.mx(), pen=pen, caps=('h', 'h'))
    y_bar = 220
    x_bar = x_bot + (x_top - x_bot) * (y_bar / CAP)
    g.chain(line((x_bar, y_bar), (600 - x_bar, y_bar)), pen='bowl')


@glyph('V', ord('V'))
def V(g):
    pen = scaled(114, 68)
    dx = 172
    hx = _hx(dx, CAP, pen)
    x_top = LO + hx
    x_bot = 292
    leg = line((x_top, CAP), (x_bot, 0))
    g.chain(leg, pen=pen, caps=('h', 'h'))
    g.chain(leg.mx(), pen=pen, caps=('h', 'h'))


@glyph('W', ord('W'))
def W(g):
    pen = scaled(90, 58)
    y_peak = 495
    x_out_top = LO + _hx(90, CAP, pen)  # outer left sits right on LO=60
    x_bot = 194                         # shared crisp bottom vertex (matching w)
    outer = line((x_out_top, CAP), (x_bot, 0))
    inner = line((x_bot, 0), (300, y_peak))
    g.chain(outer, pen=pen, caps=('h', 'h'))
    g.chain(inner, pen=pen, caps=('h', 'h'))
    g.chain(inner.mx(), pen=pen, caps=('h', 'h'))
    g.chain(outer.mx(), pen=pen, caps=('h', 'h'))


@glyph('M', ord('M'))
def M(g):
    stem_pen = scaled(98, 60)
    sw = stem_pen[0] / 2                # 49
    diag_pen = scaled(86, 56)
    y_apex = 180
    lx = LO + sw                        # 109 -> outer 60..158
    g.chain(line((lx, 0), (lx, CAP)), pen=stem_pen)
    g.chain(line((600 - lx, 0), (600 - lx, CAP)), pen=stem_pen)
    diag = line((lx + 10, CAP), (294, y_apex))
    g.chain(diag, pen=diag_pen, caps=('h', 'h'))
    g.chain(diag.mx(), pen=diag_pen, caps=('h', 'h'))


@glyph('N', ord('N'))
def N(g):
    stem_pen = scaled(114, 68)
    sw = stem_pen[0] / 2                # 57
    diag_pen = scaled(106, 68)
    lx = LO + sw                        # 117 -> outer 60..174
    rx = RO - sw                        # 483 -> outer 426..540
    g.chain(line((lx, 0), (lx, CAP)), pen=stem_pen)
    g.chain(line((rx, 0), (rx, CAP)), pen=stem_pen)
    g.chain(line((lx + 14, CAP), (rx - 14, 0)), pen=diag_pen, caps=('h', 'h'))


@glyph('X', ord('X'))
def X(g):
    pen = scaled(110, 66)
    hx = _hx(354, CAP, pen)
    x_bot = LO + hx
    x_top = LO + 12 + hx
    s1 = line((x_top, CAP), (600 - x_bot, 0))
    g.chain(s1, pen=pen, caps=('h', 'h'))
    g.chain(s1.mx(), pen=pen, caps=('h', 'h'))


@glyph('Y', ord('Y'))
def Y(g):
    arm_pen = scaled(112, 68)
    y_fork = 290
    hx = _hx(176, CAP - y_fork, arm_pen, drawn=True)
    x_top = LO + hx
    # Meet stem outer edges (300 +/- SW) flush at y_fork
    x_join = 300 - SW + hx
    g.chain(line((300, 0), (300, y_fork)))
    # each arm is cut upright on the centre line, where the two meet: cut
    # level at the fork, an arm wider than the stem (Bold) left a ledge
    # out past the stem's other side
    x_end = 300.0
    y_end = y_fork - (x_end - x_join) * (CAP - y_fork) / (x_join - x_top)
    arm = line((x_top, CAP), (x_end, y_end))
    g.chain(arm, pen=arm_pen, caps=('h', 'v'))
    g.chain(arm.mx(), pen=arm_pen, caps=('h', 'v'))


@glyph('Z', ord('Z'))
def Z(g):
    diag_pen = PEN['default']           # (120, 68) -> ~110 u perpendicular diagonal
    hx = _hx(352, CAP, diag_pen)
    x_tr = RO - hx
    x_bl = LO + hx
    g.chain(line((LO, FT), (x_tr, FT)))
    g.chain(line((x_bl, FB), (RO, FB)))
    g.chain(line((x_tr, CAP), (x_bl, 0)), pen=diag_pen, caps=('h', 'h'))


@glyph('K', ord('K'))
def K(g):
    arm_pen = scaled(112, 68)
    g.chain(line((LS, 0), (LS, CAP)))
    # Upper diagonal from top-right into the left stem (vertical cut buried in stem)
    hx_u = _hx(324, 450, arm_pen)
    x_u_top = RO - 6 - hx_u
    p_u_top = (x_u_top, CAP)
    p_u_bot = (LS + 24, 250)
    g.chain(line(p_u_top, p_u_bot), pen=arm_pen, caps=('h', 'v'))
    # Lower leg branching cleanly off upper arm to baseline
    t = 0.68
    jx = p_u_top[0] + (p_u_bot[0] - p_u_top[0]) * t
    jy = p_u_top[1] + (p_u_bot[1] - p_u_top[1]) * t
    hx_l = _hx(RO - 60 - jx, jy, arm_pen)
    g.chain(line((jx + 8, jy + 10), (RO - hx_l, 0)),
            pen=arm_pen, caps=('butt', 'h'))
