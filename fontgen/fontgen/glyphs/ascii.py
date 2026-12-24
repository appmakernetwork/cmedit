"""Digits 1-9, remaining ASCII punctuation/symbols, and Latin-1 / CP437 symbols.

Follows CMeDit Mono's Option B rules: 112/64 pen, squarish superellipse bowls
(SQ_DIGIT = 3.8), sans-serif except narrow-anchor 1, operators centred on
OP_MID = BOX_MID = 275, dots matching period/colon (r=60, SQ_DOT=4.5), and
delimiters ()[] matching {} in height (-150..700) and pen ('brace').
"""

import math

from . import glyph, drawn_pen
from ..geom import line, cubic, sarc, ellipse_path
from ..params import (
    M, PEN, BOX_MID,
    SQ_LOWER as NL, SQ_CAPS as NC, SQ_DIGIT as ND, SQ_DOT,
)
from .common import SW, HW, LO, RO, LS, RS, OS, COS, XH, CAP, ASC, DSC, XT, XB, CT, CB, FT, FB, MIDY

# Digit horizontal zone: matches 0 in pilot.py (outer 78..522, width 444)
DLO, DRO = 78.0, 522.0
DLS, DRS = DLO + SW, DRO - SW          # 134, 466
OP_MID = float(BOX_MID)                # 275: aligns operators with box drawing & lowercase midline
BH = PEN['bowl'][1] / 2.0              # 29
SH = PEN['slab'][1] / 2.0              # 29
BW = PEN['brace'][0] / 2.0             # 47
BRH = PEN['brace'][1] / 2.0            # 29


def _hx(dx, dy, pen):
    """Half horizontal span of a straight stroke (dx, dy) cut horizontally."""
    wv, wh = drawn_pen(pen)
    a, b = wv / 2.0, wh / 2.0
    return math.hypot(a, b * (dx / dy))


def _dot(g, x, y, r=60.0):
    """Square-ish superellipse dot matching period and colon in lower.py."""
    g.fill(ellipse_path(x, y, r, r, SQ_DOT))


def _comma_at(g, cx, cy, r=60.0):
    """Comma body at (cx, cy) with a crisp tapered tail into the descender."""
    _dot(g, cx, cy, r=r)
    g.chain(
        cubic((cx + 22, cy + 4), (cx + 28, cy - 82), (cx - 4, cy - 148), (cx - 78, cy - 196))
        .w(0.88, 0.42, 0.15, 1.0),
        pen=(84, 58),
    )


def _tilde_wave(g, cy, x0=116.0, x1=484.0, amp=52.0, pen=(84, 58)):
    """Smooth 180-degree symmetric tilde wave centred at ((x0+x1)/2, cy)."""
    w = x1 - x0
    xa = x0 + 0.26 * w
    xb = x0 + 0.74 * w
    g.chain(
        cubic((x0, cy - 0.45 * amp), (x0 + 0.05 * w, cy + amp), (xa - 0.13 * w, cy + amp), (xa, cy + amp)),
        cubic((xa, cy + amp), (xa + 0.17 * w, cy + amp), (xb - 0.17 * w, cy - amp), (xb, cy - amp)),
        cubic((xb, cy - amp), (xb + 0.13 * w, cy - amp), (x1 - 0.05 * w, cy - amp), (x1, cy + 0.45 * amp)),
        pen=pen,
    )


# ---------------------------------------------------------------------------
# 1. Lining Digits 1-9 (0 is in pilot.py: outer 78..522, cap 700, +/-12 OS)
# ---------------------------------------------------------------------------

@glyph('uni0031', ord('1'))
def digit_1(g):
    # Narrow-form rule: angled top-left flag + bilateral baseline slab.
    # Stem shifted slightly right of 300 to balance the leftward flag.
    sx = 318.0
    g.chain(line((sx, 0), (sx, CAP)))
    g.chain(line((126, SH), (490, SH)), pen='slab')
    flag_pen = (96, 62)
    p0 = (138.0, 542.0)
    # Compute top x so the horizontal cut at y=CAP aligns flush with sx+SW
    dx_est = sx - p0[0]
    dy = CAP - p0[1]
    hx = _hx(dx_est, dy, flag_pen)
    p1 = (sx + SW - hx, CAP)
    # Recompute once with refined dx
    hx = _hx(p1[0] - p0[0], dy, flag_pen)
    p1 = (sx + SW - hx, CAP)
    g.chain(line(p0, p1), pen=flag_pen, caps=('v', 'h'))


@glyph('uni0032', ord('2'))
def digit_2(g):
    # Rounded boxy upper arch sweeping smoothly into a diagonal + flat base bar.
    # Clearly distinct from Z (which has a flat horizontal top bar).
    cy_t = 515.0
    rx = DRS - 300.0                       # 166
    ry = CT - cy_t                         # 165
    diag_pen = (110, 64)
    # Straight diagonal lower-left segment meeting baseline cleanly at DLO
    p_end = (DLO + _hx(250.0, 340.0, diag_pen), 0.0)
    p_mid = (362.0, 290.0)
    # Tangent-matched cubic from (DRS, cy_t) down to p_mid along (p_end - p_mid)
    vx, vy = p_end[0] - p_mid[0], p_end[1] - p_mid[1]
    c2 = (p_mid[0] - 0.28 * vx, p_mid[1] - 0.28 * vy)
    g.chain(
        sarc(300, cy_t, rx, ry, 3.5, 162, 0),
        cubic((DRS, cy_t), (DRS, cy_t - 95), c2, p_mid),
        line(p_mid, p_end),
        pen=diag_pen, caps=('butt', 'h'),
    )
    g.chain(line((DLO, FB), (DRO, FB)))


@glyph('uni0033', ord('3'))
def digit_3(g):
    # Wide open left apertures + sculpted waist indent: clearly distinct from 8.
    ct = CAP + COS - BH                    # 683
    cb = -COS + BH                         # 17
    mid = 368.0
    rx_t = DRS - 300.0 - 14.0              # 152 (upper bowl slightly narrower)
    rx_b = DRS - 300.0                     # 166
    cy_t = (ct + mid) / 2.0                # 525.5
    cy_b = (mid + cb) / 2.0                # 192.5
    n_waist = 2.4
    # Upper arc + middle shelf
    g.chain(
        sarc(300, cy_t, rx_t, ct - cy_t, ND, 152, 0),
        sarc(290, cy_t, (300 + rx_t) - 290, cy_t - mid, n_waist, 0, -90),
        line((290, mid), (222, mid)),
        pen='bowl',
    )
    # Middle shelf + lower arc
    g.chain(
        line((222, mid), (298, mid)),
        sarc(298, cy_b, DRS - 298, mid - cy_b, n_waist, 90, 0),
        sarc(300, cy_b, rx_b, cy_b - cb, ND, 0, -156),
        pen='bowl',
    )


@glyph('uni0034', ord('4'))
def digit_4(g):
    # Closed DOS 4: crisp right stem, generous upper triangle, horizontal crossbar.
    sx = 414.0
    y_bar = 224.0
    diag_pen = (106, 64)
    g.chain(line((sx, 0), (sx, CAP)))
    g.chain(line((DLO, y_bar), (DRO, y_bar)))
    # Diagonal from stem top-right down-left to left edge of crossbar
    y_bot = y_bar - HW                     # 192: flush with bottom of crossbar
    dy = CAP - y_bot
    dx = 260.0
    hx = _hx(dx, dy, diag_pen)
    p_top = (sx + SW - hx - 4, CAP)
    p_bot = (DLO + hx, y_bot)
    # Refine hx with actual dx
    hx = _hx(p_top[0] - p_bot[0], dy, diag_pen)
    p_top = (sx + SW - hx - 4, CAP)
    p_bot = (DLO + hx, y_bot)
    g.chain(line(p_top, p_bot), pen=diag_pen, caps=('h', 'h'))


@glyph('uni0035', ord('5'))
def digit_5(g):
    # Flat cap bar + straight vertical left stem + spacious lower bowl:
    # unmistakable from curved S.
    cb = -COS + BH                         # 17
    lx = DLS + 10.0                        # 144 -> outer left 88
    y_shelf = 422.0
    cy_b = (y_shelf + cb) / 2.0            # 219.5
    g.chain(line((lx - SW, FT), (DRO - 14, FT)))
    g.chain(line((lx, CAP), (lx, y_shelf - 34)))
    g.chain(
        line((lx - SW, y_shelf), (296, y_shelf)),
        sarc(296, cy_b, DRS - 296, y_shelf - cy_b, ND, 90, 0),
        sarc(300, cy_b, DRS - 300, cy_b - cb, ND, 0, -152),
        pen='bowl',
    )


@glyph('uni0036', ord('6'))
def digit_6(g):
    # Open upper hook + straight left flank + roomy lower bowl (junction-thinned).
    ct = CAP + COS - BH                    # 683
    cb = -COS + BH                         # 17
    rx = DRS - 300.0                       # 166
    cy_t = 492.0
    cy_b = 224.0
    top_b = 430.0
    g.chain(
        sarc(300, cy_t, rx, ct - cy_t, 3.4, 34, 180),
        line((DLS, cy_t), (DLS, cy_b)),
        sarc(300, cy_b, rx, cy_b - cb, ND, 180, 360),
        sarc(300, cy_b, rx, top_b - cy_b, ND, 0, 90),
        cubic((300, top_b), (212, top_b), (160, top_b - 18), (DLS, top_b - 78))
        .w(1.0, 0.70, 0.50, 1.0),
        pen='bowl',
    )


@glyph('uni0037', ord('7'))
def digit_7(g):
    # Clean sans-serif DOS 7: flat top bar + crisp diagonal down to baseline.
    diag_pen = (112, 66)
    p_bot = (224.0, 0.0)
    hx = _hx(DRO - p_bot[0], CAP, diag_pen)
    p_top = (DRO - hx, CAP)
    hx = _hx(p_top[0] - p_bot[0], CAP, diag_pen)
    p_top = (DRO - hx, CAP)
    g.chain(line((DLO, FT), (DRO, FT)))
    g.chain(line(p_top, p_bot), pen=diag_pen, caps=('h', 'h'))


@glyph('uni0038', ord('8'))
def digit_8(g):
    # Two stacked closed superellipse bowls with sculpted hourglass waist.
    ct = CAP + COS - BH                    # 683
    cb = -COS + BH                         # 17
    mid = 368.0
    rx_t = DRS - 300.0 - 16.0              # 150 (outer 94..506)
    rx_b = DRS - 300.0                     # 166 (outer 78..522)
    cy_t = (ct + mid) / 2.0                # 525.5
    cy_b = (mid + cb) / 2.0                # 192.5
    n_waist = 2.4
    g.chain(
        sarc(300, cy_t, rx_t, ct - cy_t, ND, 0, 180),
        sarc(300, cy_t, rx_t, cy_t - mid, n_waist, 180, 360),
        pen='bowl', closed=True,
    )
    g.chain(
        sarc(300, cy_b, rx_b, mid - cy_b, n_waist, 0, 180),
        sarc(300, cy_b, rx_b, cy_b - cb, ND, 180, 360),
        pen='bowl', closed=True,
    )


@glyph('uni0039', ord('9'))
def digit_9(g):
    # Upper bowl + sweeping lower tail (partner of 6, slightly higher bowl).
    ct = CAP + COS - BH                    # 683
    cb = -COS + BH                         # 17
    rx = DRS - 300.0                       # 166
    cy_t = 478.0
    bot_t = 274.0
    cy_b = 208.0
    g.chain(
        sarc(300, cy_b, rx, cy_b - cb, 3.4, 214, 360),
        line((DRS, cy_b), (DRS, cy_t)),
        sarc(300, cy_t, rx, ct - cy_t, ND, 0, 180),
        sarc(300, cy_t, rx, cy_t - bot_t, ND, 180, 270),
        cubic((300, bot_t), (388, bot_t), (440, bot_t + 18), (DRS, bot_t + 78))
        .w(1.0, 0.70, 0.50, 1.0),
        pen='bowl',
    )


# ---------------------------------------------------------------------------
# 2. ASCII Punctuation & Symbols (not in pilot.py / lower.py)
# ---------------------------------------------------------------------------

@glyph('uni0021', ord('!'))
def exclam(g):
    _dot(g, 300, 60)
    g.chain(line((300, CAP), (300, 215)).w(1.04, 0.80, 0.0, 1.0))


@glyph('uni0022', ord('"'))
def quotedbl(g):
    for cx in (202.0, 398.0):
        g.chain(line((cx, 718), (cx, 468)).w(0.92, 0.72, 0.0, 1.0))


@glyph('uni0023', ord('#'))
def numbersign(g):
    # Slightly slanted verticals distinguish # cleanly from box-drawing cross.
    pen = 'dense'
    slant = 30.0
    g.chain(line((204 - slant, 20), (204 + slant, 680)), pen=pen, caps=('h', 'h'))
    g.chain(line((396 - slant, 20), (396 + slant, 680)), pen=pen, caps=('h', 'h'))
    g.chain(line((60, 465), (540, 465)), pen=pen)
    g.chain(line((60, 235), (540, 235)), pen=pen)


@glyph('uni0024', ord('$'))
def dollar(g):
    # Compact S-body (y 58..642) pierced by a crisp central vertical bar.
    top = 642.0 - BH
    bot = 58.0 + BH
    spine = 356.0
    rx_t = 156.0
    rx_b = 166.0
    g.chain(
        sarc(300, (top + spine) / 2.0, rx_t, (top - spine) / 2.0, ND, 26, 270),
        sarc(300, (spine + bot) / 2.0, rx_b, (spine - bot) / 2.0, ND, 90, -154),
        pen=(104, 58),
    )
    g.chain(line((300, -56), (300, 748)), pen='hair')


@glyph('uni0025', ord('%'))
def percent(g):
    # Two open superellipse rings + crisp full-height diagonal slash.
    slash_pen = (82, 58)
    g.chain(line((126, 0), (474, CAP)), pen=slash_pen, caps=('h', 'h'))
    ring_pen = (68, 48)
    g.chain(sarc(166, 548, 76, 102, 3.0, 0, 360), pen=ring_pen, closed=True)
    g.chain(sarc(434, 152, 76, 102, 3.0, 0, 360), pen=ring_pen, closed=True)


@glyph('uni0026', ord('&'))
def ampersand(g):
    # Classic open-tail calligraphic ampersand in one continuous G1-smooth ribbon.
    pen = 'dense'
    dh = PEN['dense'][1] / 2.0             # 28
    ct = CAP + COS - dh                    # 684
    cb = -COS + dh                         # 16
    p_foot = (502.0, 0.0)
    p_cross = (312.0, 260.0)
    vx, vy = p_cross[0] - p_foot[0], p_cross[1] - p_foot[1]
    c1_up = (p_cross[0] + 0.34 * vx, p_cross[1] + 0.34 * vy)
    g.chain(
        line(p_foot, p_cross),
        cubic(p_cross, c1_up, (136, 428), (136, 526)),
        sarc(254, 526, 118, ct - 526, 2.8, 180, 0),
        cubic((372, 526), (372, 412), (96, 336), (96, 200)),
        sarc(234, 200, 138, 200 - cb, 3.0, 180, 270),
        cubic((234, cb), (354, cb), (436, 116), (506, 312)),
        pen=pen, caps=('h', 'butt'),
    )


@glyph('uni0027', ord("'"))
def quotesingle(g):
    g.chain(line((300, 718), (300, 468)).w(0.96, 0.72, 0.0, 1.0))


PAREN_SEGS = [
    cubic((412, 678), (262, 602), (194, 442), (194, OP_MID)),
    cubic((194, OP_MID), (194, 108), (262, -52), (412, -128)),
]


@glyph('uni0028', ord('('))
def parenleft(g):
    # Matches { } in pilot.py: pen='brace', centred on BOX_MID=275, span ~-150..700.
    g.chain(*PAREN_SEGS, pen='brace')


@glyph('uni0029', ord(')'))
def parenright(g):
    g.chain(*[s.mx() for s in PAREN_SEGS], pen='brace')


@glyph('uni002A', ord('*'))
def asterisk(g):
    # Crisp 6-spoke asterisk in upper zone, clearly distinct from + and x.
    cy = 480.0
    r = 186.0
    pen = (76, 60)
    for deg in (0.0, 60.0, 120.0):
        rad = math.radians(deg)
        dx = r * math.sin(rad)
        dy = r * math.cos(rad)
        g.chain(line((300 - dx, cy - dy), (300 + dx, cy + dy)), pen=pen)


@glyph('uni002B', ord('+'))
def plus(g):
    g.chain(line((80, OP_MID), (520, OP_MID)), pen=(98, 64))
    g.chain(line((300, OP_MID - 205), (300, OP_MID + 205)), pen=(98, 64))


@glyph('uni002C', ord(','))
def comma(g):
    _comma_at(g, 300, 60)


@glyph('uni002D', ord('-'), 0x00AD, 0x2010, 0x2011)
def hyphen(g):
    # Hyphen-minus, soft hyphen, hyphen and non-breaking hyphen (the code
    # points hold for every font). Width 80..520 aligns with =, ~, +.
    g.chain(line((80, OP_MID), (520, OP_MID)))


SLASH_SEG = line((126, -110), (474, CAP))


@glyph('uni002F', ord('/'))
def slash(g):
    g.chain(SLASH_SEG, pen=(94, 62), caps=('h', 'h'))


@glyph('uni003B', ord(';'))
def semicolon(g):
    _dot(g, 300, 400)
    _comma_at(g, 300, 60)


LESS_TOP = line((100, OP_MID), (500, OP_MID + 190))
LESS_BOT = line((100, OP_MID), (500, OP_MID - 190))


@glyph('uni003C', ord('<'))
def less(g):
    # Vertical cuts at both ends meet cleanly at x=100 with zero V-notch.
    pen = (88, 62)
    g.chain(LESS_TOP, pen=pen, caps=('v', 'v'))
    g.chain(LESS_BOT, pen=pen, caps=('v', 'v'))


@glyph('uni003D', ord('='))
def equal(g):
    gap = 92.0
    g.chain(line((80, OP_MID + gap), (520, OP_MID + gap)))
    g.chain(line((80, OP_MID - gap), (520, OP_MID - gap)))


@glyph('uni003E', ord('>'))
def greater(g):
    pen = (88, 62)
    g.chain(LESS_TOP.mx(), pen=pen, caps=('v', 'v'))
    g.chain(LESS_BOT.mx(), pen=pen, caps=('v', 'v'))


def _question_hook(g, rot180=False, ox=300.0, oy=260.0):
    cy_t = 532.0
    rx = DRS - 300.0 - 8.0                 # 158
    ry = CT - cy_t                         # 148
    segs = [
        sarc(300, cy_t, rx, ry, 3.2, 164, 0),
        cubic((300 + rx, cy_t), (300 + rx, 408), (300, 412), (300, 316)),
        line((300, 316), (300, 215)),
    ]
    if rot180:
        segs = [s.rot180(ox, oy) for s in segs]
    g.chain(*segs)


@glyph('uni003F', ord('?'))
def question(g):
    _dot(g, 300, 60)
    _question_hook(g)


BRACKET_SEGS = [
    line((202, -150), (202, CAP)),
    line((202 - BW, CAP - BRH), (442, CAP - BRH)),
    line((202 - BW, -150 + BRH), (442, -150 + BRH)),
]


@glyph('uni005B', ord('['))
def bracketleft(g):
    # Matches { } in pilot.py: pen='brace', outer y = -150..700.
    for seg in BRACKET_SEGS:
        g.chain(seg, pen='brace')


@glyph('uni005C', ord('\\'))
def backslash(g):
    g.chain(SLASH_SEG.mx(), pen=(94, 62), caps=('h', 'h'))


@glyph('uni005D', ord(']'))
def bracketright(g):
    for seg in BRACKET_SEGS:
        g.chain(seg.mx(), pen='brace')


@glyph('uni005E', ord('^'))
def asciicircum(g):
    pen = (92, 62)
    leg = line((122, 444), (300, 718))
    g.chain(leg, pen=pen, caps=('h', 'h'))
    g.chain(leg.mx(), pen=pen, caps=('h', 'h'))


@glyph('uni005F', ord('_'))
def underscore(g):
    # Aligns with M['underline_pos'] = -120; wide enough to read cleanly in foo_bar.
    g.chain(line((54, M['underline_pos']), (546, M['underline_pos'])))


@glyph('uni0060', ord('`'))
def grave(g):
    g.chain(line((212, 704), (362, 540)).w(1.04, 0.70, 0.0, 1.0), pen=(96, 62))


@glyph('uni007C', ord('|'))
def bar(g):
    g.chain(line((300, -180), (300, 740)), pen='brace')


@glyph('uni007E', ord('~'))
def asciitilde(g):
    _tilde_wave(g, OP_MID, x0=114.0, x1=486.0, amp=46.0, pen=(80, 58))


# ---------------------------------------------------------------------------
# 3. Latin-1 & CP437 Symbols
# ---------------------------------------------------------------------------

@glyph('uni00A1', 0x00A1)
def exclamdown(g):
    # 180-degree partner of ! aligned to x-height (520) down into descender (-180).
    _dot(g, 300, 460)
    g.chain(line((300, -180), (300, 305)).w(1.04, 0.80, 0.0, 1.0))


@glyph('uni00A2', 0x00A2)
def cent(g):
    # Matches lowercase c with a vertical slash piercing top and bottom.
    g.chain(sarc(300, MIDY, RS - 300, XT - MIDY, NL, 36, 324))
    g.chain(line((300, -108), (300, 636)), pen='hair')


@glyph('uni00A3', 0x00A3)
def sterling(g):
    # Sans DOS pound sign: hooked cap arch, vertical stem, flat base bar, crossbar.
    sx = 208.0
    cy_t = 540.0
    g.chain(
        line((sx, 0), (sx, cy_t)),
        sarc(346, cy_t, 346 - sx, CT - cy_t, 3.4, 180, 36),
    )
    g.chain(line((78, FB), (518, FB)))
    g.chain(line((88, 356), (446, 356)), pen='bowl')


@glyph('uni00A4', 0x00A4)
def currency(g):
    cy = 315.0
    r = 122.0
    pen = (78, 56)
    g.chain(sarc(300, cy, r, r, 2.0, 0, 360), pen=pen, closed=True)
    for deg in (45.0, 135.0, 225.0, 315.0):
        rad = math.radians(deg)
        c, s_ = math.cos(rad), math.sin(rad)
        g.chain(line((300 + 114 * c, cy + 114 * s_), (300 + 252 * c, cy + 252 * s_)), pen=pen)


@glyph('uni00A5', 0x00A5)
def yen(g):
    arm_pen = (104, 64)
    y_fork = 376.0
    hx = _hx(172, CAP - y_fork, arm_pen)
    x_top = LO + hx
    x_join = 300 - SW + hx
    g.chain(line((300, 0), (300, y_fork)))
    arm = line((x_top, CAP), (x_join, y_fork))
    g.chain(arm, pen=arm_pen, caps=('h', 'h'))
    g.chain(arm.mx(), pen=arm_pen, caps=('h', 'h'))
    bar_pen = (90, 56)
    g.chain(line((106, 316), (494, 316)), pen=bar_pen)
    g.chain(line((106, 174), (494, 174)), pen=bar_pen)


@glyph('uni00A6', 0x00A6)
def brokenbar(g):
    g.chain(line((300, 345), (300, 740)), pen='brace')
    g.chain(line((300, -180), (300, 205)), pen='brace')


def _circled_ring(g, cy=350.0):
    g.chain(sarc(300, cy, 226, 242, 3.2, 0, 360), pen='micro', closed=True)


@glyph('uni00A9', 0x00A9)
def copyright_sign(g):
    cy = 350.0
    _circled_ring(g, cy)
    g.chain(sarc(312, cy, 102, 120, 3.0, 38, 322), pen=(62, 46))


@glyph('uni00AE', 0x00AE)
def registered(g):
    cy = 350.0
    _circled_ring(g, cy)
    pen = (58, 42)
    lx, rx = 224.0, 386.0
    top, bot, mid = cy + 132.0, cy - 132.0, cy + 4.0
    g.chain(line((lx, bot), (lx, top)), pen=pen)
    hh = g.pen_size(pen)[1] / 2            # the bowl's top flush with the stem's
    bcy = (top - hh + mid) / 2.0
    g.chain(
        line((lx, top - hh), (300, top - hh)),
        sarc(300, bcy, rx - 300, (top - hh) - bcy, 3.0, 90, -90),
        line((300, mid), (lx, mid)),
        pen=pen,
    )
    g.chain(line((316, mid), (394, bot)), pen=pen, caps=('butt', 'h'))


@glyph('uni00B0', 0x00B0)
def degree(g):
    g.chain(sarc(300, 575, 110, 110, 3.0, 0, 360), pen=(74, 56), closed=True)


@glyph('uni00B1', 0x00B1)
def plusminus(g):
    pen = (94, 60)
    y_plus = 344.0
    g.chain(line((80, y_plus), (520, y_plus)), pen=pen)
    g.chain(line((300, y_plus - 172), (300, y_plus + 172)), pen=pen)
    g.chain(line((80, 64), (520, 64)), pen=pen)


@glyph('uni00B7', 0x00B7)
def periodcentered(g):
    _dot(g, 300, OP_MID, r=58.0)


@glyph('uni00AB', 0x00AB)
def guillemotleft(g):
    pen = (74, 56)
    dy = 148.0
    for x0 in (95.0, 299.0):
        g.chain(line((x0, OP_MID), (x0 + 206, OP_MID + dy)), pen=pen, caps=('v', 'v'))
        g.chain(line((x0, OP_MID), (x0 + 206, OP_MID - dy)), pen=pen, caps=('v', 'v'))


@glyph('uni00BB', 0x00BB)
def guillemotright(g):
    pen = (74, 56)
    dy = 148.0
    for x0 in (95.0, 299.0):
        g.chain(line((x0, OP_MID), (x0 + 206, OP_MID + dy)).mx(), pen=pen, caps=('v', 'v'))
        g.chain(line((x0, OP_MID), (x0 + 206, OP_MID - dy)).mx(), pen=pen, caps=('v', 'v'))


def _not_strokes(g, pen):
    # the drop is flush with the bar's end and top as drawn (Bold widens
    # the pen: placed by the nominal half pen it stood out of the corner)
    wv, wh = g.pen_size(pen)
    top = line((80, OP_MID + 58), (520, OP_MID + 58))
    drop = line((520 - wv / 2, OP_MID + 58 + wh / 2), (520 - wv / 2, OP_MID - 134))
    return top, drop


@glyph('uni00AC', 0x00AC)
def logicalnot(g):
    pen = (96, 64)
    for s in _not_strokes(g, pen):
        g.chain(s, pen=pen)


@glyph('uni2310', 0x2310)
def revlogicalnot(g):
    pen = (96, 64)
    for s in _not_strokes(g, pen):
        g.chain(s.mx(), pen=pen)


@glyph('uni00BF', 0x00BF)
def questiondown(g):
    _dot(g, 300, 460)
    _question_hook(g, rot180=True, ox=300.0, oy=260.0)


@glyph('uni00D7', 0x00D7)
def multiply(g):
    pen = (84, 66)
    d = 176.0
    s = line((300 - d, OP_MID - d), (300 + d, OP_MID + d))
    g.chain(s, pen=pen)
    g.chain(s.mx(), pen=pen)


@glyph('uni00F7', 0x00F7)
def divide(g):
    g.chain(line((80, OP_MID), (520, OP_MID)))
    _dot(g, 300, OP_MID + 154, r=54.0)
    _dot(g, 300, OP_MID - 154, r=54.0)


# ---------------------------------------------------------------------------
# Superscripts & Fractions: dedicated thick mini-digits so small sizes stay crisp
# ---------------------------------------------------------------------------

def _mini_1(g, x0, y0, x1, y1, pen):
    sw, hw = (w / 2.0 for w in drawn_pen(pen))
    cx = (x0 + x1) / 2.0 + 10.0
    g.chain(line((cx, y0), (cx, y1)), pen=pen)
    g.chain(line((x0 + 6, y0 + hw), (x1 - 6, y0 + hw)), pen=pen)
    p0 = (x0 + 18, y1 - 0.28 * (y1 - y0))
    hx = _hx(cx - p0[0], y1 - p0[1], pen)
    g.chain(line(p0, (cx + sw - hx, y1)), pen=pen, caps=('v', 'h'))


def _mini_2(g, x0, y0, x1, y1, pen):
    sw, hw = (w / 2.0 for w in drawn_pen(pen))
    cx = (x0 + x1) / 2.0
    rx = (x1 - x0) / 2.0 - sw
    h = y1 - y0
    ct = y1 + 6 - hw
    cy_t = y1 - 0.28 * h
    p_end = (x0 + _hx(0.55 * (x1 - x0), 0.50 * h, pen), y0)
    p_mid = (cx + 0.16 * (x1 - x0), y0 + 0.42 * h)
    vx, vy = p_end[0] - p_mid[0], p_end[1] - p_mid[1]
    c2 = (p_mid[0] - 0.28 * vx, p_mid[1] - 0.28 * vy)
    g.chain(
        sarc(cx, cy_t, rx, ct - cy_t, 2.8, 160, 0),
        cubic((cx + rx, cy_t), (cx + rx, cy_t - 0.14 * h), c2, p_mid),
        line(p_mid, p_end),
        pen=pen, caps=('butt', 'h'),
    )
    g.chain(line((x0, y0 + hw), (x1, y0 + hw)), pen=pen)


def _mini_3(g, x0, y0, x1, y1, pen):
    sw, hw = (w / 2.0 for w in drawn_pen(pen))
    cx = (x0 + x1) / 2.0
    rx_b = (x1 - x0) / 2.0 - sw
    rx_t = rx_b - 8.0
    ct = y1 + 6 - hw
    cb = y0 - 6 + hw
    mid = y0 + 0.52 * (y1 - y0)
    cy_t = (ct + mid) / 2.0
    cy_b = (mid + cb) / 2.0
    g.chain(
        sarc(cx, cy_t, rx_t, ct - cy_t, 2.8, 152, 0),
        sarc(cx - 4, cy_t, rx_t + 4, cy_t - mid, 2.2, 0, -90),
        line((cx - 4, mid), (cx - 0.18 * (x1 - x0), mid)),
        pen=pen,
    )
    g.chain(
        line((cx - 0.18 * (x1 - x0), mid), (cx, mid)),
        sarc(cx, cy_b, rx_b, mid - cy_b, 2.2, 90, 0),
        sarc(cx, cy_b, rx_b, cy_b - cb, 2.8, 0, -154),
        pen=pen,
    )


def _mini_4(g, x0, y0, x1, y1, pen):
    sw, hw = (w / 2.0 for w in drawn_pen(pen))
    sx = x1 - 0.25 * (x1 - x0)
    y_bar = y0 + 0.34 * (y1 - y0)
    g.chain(line((sx, y0), (sx, y1)), pen=pen)
    g.chain(line((x0, y_bar), (x1, y_bar)), pen=pen)
    y_bot = y_bar - hw
    hx = _hx(sx - x0, y1 - y_bot, pen)
    p_top = (sx + sw - hx - 2, y1)
    p_bot = (x0 + hx, y_bot)
    hx = _hx(p_top[0] - p_bot[0], y1 - y_bot, pen)
    g.chain(line((sx + sw - hx - 2, y1), (x0 + hx, y_bot)), pen=pen, caps=('h', 'h'))


SUP_PEN = (76, 52)


@glyph('uni00B9', 0x00B9)
def onesuperior(g):
    _mini_1(g, 144, 336, 456, 706, SUP_PEN)


@glyph('uni00B2', 0x00B2)
def twosuperior(g):
    _mini_2(g, 134, 336, 466, 706, SUP_PEN)


@glyph('uni00B3', 0x00B3)
def threesuperior(g):
    _mini_3(g, 134, 336, 466, 706, SUP_PEN)


@glyph('uni207F', 0x207F)
def nsuperior(g):
    # Dedicated mini-n with SUP_PEN so weight matches 1/2/3 superiors cleanly.
    sw, hw = (w / 2.0 for w in drawn_pen(SUP_PEN))
    lx, rx = 144 + sw, 456 - sw
    top = 696 - hw
    bot = 356.0
    g.chain(line((lx, 690), (lx, bot)), pen=SUP_PEN)
    g.chain(
        cubic((lx, 616), (lx + 18, 668), (242, top), (300, top)).w(0.74, 1.0, 0.0, 0.45),
        sarc(300, 580, rx - 300, top - 580, 3.0, 90, 0),
        line((rx, 580), (rx, bot)),
        pen=SUP_PEN,
    )


@glyph('uni00AA', 0x00AA)
def ordfeminine(g):
    # Scaled a via g.use (sx=0.66 -> ~74u stems) + crisp ordinal underline.
    g.use('a', dx=0, dy=396, sx=0.66, sy=0.60, about=(300, 0))
    g.chain(line((150, 310), (450, 310)), pen=(74, 48))


@glyph('uni00BA', 0x00BA)
def ordmasculine(g):
    # Scaled o via g.use + underline (clearly distinct from degree sign).
    g.use('o', dx=0, dy=396, sx=0.66, sy=0.60, about=(300, 0))
    g.chain(line((150, 310), (450, 310)), pen=(74, 48))


FRAC_PEN = (60, 42)


def _fraction(g, num_fn, den_fn):
    g.chain(line((142, 16), (458, 684)), pen=(58, 42), caps=('h', 'h'))
    num_fn(g, 42, 384, 266, 700, FRAC_PEN)
    den_fn(g, 334, 0, 558, 316, FRAC_PEN)


@glyph('uni00BC', 0x00BC)
def onequarter(g):
    _fraction(g, _mini_1, _mini_4)


@glyph('uni00BD', 0x00BD)
def onehalf(g):
    _fraction(g, _mini_1, _mini_2)


@glyph('uni00BE', 0x00BE)
def threequarters(g):
    _fraction(g, _mini_3, _mini_4)


# ---------------------------------------------------------------------------
# CP437 Symbols
# ---------------------------------------------------------------------------

@glyph('uni20A7', 0x20A7)
def peseta(g):
    # CP437 Pt ligature in one cell.
    pen = (72, 50)
    sw, hw = (w / 2.0 for w in drawn_pen(pen))
    # Left: compact P (outer x = 44..310, y = 0..CAP)
    plx, prx = 44 + sw, 310 - sw
    pmid = 336.0
    pft = CAP - hw
    pcy = (pft + pmid) / 2.0
    g.chain(line((plx, 0), (plx, CAP)), pen=pen)
    g.chain(
        line((plx, pft), (176, pft)),
        sarc(176, pcy, prx - 176, pft - pcy, 3.0, 90, -90),
        line((176, pmid), (plx, pmid)),
        pen=pen,
    )
    # Right: compact t (outer x = 336..556, y = 0..640)
    tx = 414.0
    tbot = -8 + hw
    g.chain(
        line((tx, 640), (tx, 140)),
        sarc(496, 140, 496 - tx, 140 - tbot, 2.8, 180, 270),
        line((496, tbot), (554, tbot)),
        pen=pen,
    )
    g.chain(line((326, 480), (554, 480)), pen=pen)


@glyph('uni0192', 0x0192)
def florin(g):
    # CP437 florin / Latin small f with hook: sweeping S-curve from descender to ascender.
    pen = (102, 62)
    hw = drawn_pen(pen)[1] / 2.0
    top = ASC + 8 - hw                     # 717
    bot = DSC - 8 + hw                     # -187
    g.chain(
        sarc(410, 594, 96, top - 594, 2.8, 38, 180),
        cubic((314, 594), (314, 410), (286, 120), (286, -64)),
        sarc(190, -64, 96, -64 - bot, 2.8, 0, -142),
        pen=pen,
    )
    g.chain(line((120, 484), (474, 484)), pen='bowl')


@glyph('uni2219', 0x2219)
def bulletoperator(g):
    # Bolder than U+00B7 middle dot (r=86 vs r=58) so the two read clearly distinct.
    _dot(g, 300, OP_MID, r=86.0)


@glyph('uni221A', 0x221A)
def radical(g):
    # Square root radical with short top bar on the right.
    pen = (90, 62)
    # Small left hook up-right, sharp drop down to baseline, tall rise to cap
    # (the hook turns into the drop at one mitred corner: a vertical cut
    # meeting a level one left a flag there)
    g.corner(line((50, 286), (120, 344)), line((120, 344), (222, 0)), pen=(82, 58),
             pen_b=pen, caps=('v', 'h'))
    g.chain(line((222, 0), (394, CAP)), pen=pen, caps=('h', 'h'))
    hh = g.pen_size(pen)[1] / 2            # the bar's top on the cap line
    g.chain(line((364, CAP - hh), (558, CAP - hh)), pen=pen)


@glyph('uni221E', 0x221E)
def infinity(g):
    # Two mirrored open loops meeting smoothly at (300, OP_MID): avoids closed self-crossing.
    pen = (74, 52)
    ry = 132.0
    lx = 86.0
    cx = 176.0
    left_loop = [
        cubic((300, OP_MID), (264, OP_MID + 76), (232, OP_MID + ry), (cx, OP_MID + ry)),
        sarc(cx, OP_MID, cx - lx, ry, 2.2, 90, 270),
        cubic((cx, OP_MID - ry), (232, OP_MID - ry), (264, OP_MID - 76), (300, OP_MID)),
    ]
    g.chain(*left_loop, pen=pen)
    g.chain(*[s.mx() for s in left_loop], pen=pen)


@glyph('uni2229', 0x2229)
def intersection(g):
    # Bold inverted U arch centred vertically around OP_MID (y = 32..518).
    top = 518.0 - HW
    bot = 32.0
    cy = 310.0
    g.chain(
        line((LS, bot), (LS, cy)),
        sarc(300, cy, RS - 300, top - cy, NC, 180, 0),
        line((RS, cy), (RS, bot)),
    )


@glyph('uni2261', 0x2261)
def equivalence(g):
    pen = (92, 58)
    gap = 138.0
    for y in (OP_MID + gap, OP_MID, OP_MID - gap):
        g.chain(line((80, y), (520, y)), pen=pen)


LE_TOP = line((100, 340), (500, 500))
LE_BOT = line((100, 340), (500, 180))


@glyph('uni2264', 0x2264)
def lessequal(g):
    pen = (84, 58)
    g.chain(LE_TOP, pen=pen, caps=('v', 'v'))
    g.chain(LE_BOT, pen=pen, caps=('v', 'v'))
    g.chain(line((96, 52), (504, 52)), pen=pen)


@glyph('uni2265', 0x2265)
def greaterequal(g):
    pen = (84, 58)
    g.chain(LE_TOP.mx(), pen=pen, caps=('v', 'v'))
    g.chain(LE_BOT.mx(), pen=pen, caps=('v', 'v'))
    g.chain(line((96, 52), (504, 52)), pen=pen)


INTEGRAL_TOP = [
    sarc(398, 564, 98, (740 - 32) - 564, 2.6, 36, 180),
    line((300, 564), (300, M['descent'])),
]


@glyph('uni2320', 0x2320)
def integraltp(g):
    # Vertical stem at x=300 reaches exact cell bottom (y=-250) with butt cap
    # to fuse seamlessly with U+2321 directly below.
    g.chain(*INTEGRAL_TOP, pen=(104, 64))


@glyph('uni2321', 0x2321)
def integralbt(g):
    # Exact 180-degree rotation about (300, BOX_MID=275) maps y=-250 to y=800.
    g.chain(*[s.rot180(300.0, OP_MID) for s in INTEGRAL_TOP], pen=(104, 64))


@glyph('uni2248', 0x2248)
def approxequal(g):
    gap = 92.0
    _tilde_wave(g, OP_MID + gap, x0=116.0, x1=484.0, amp=48.0, pen=(80, 56))
    _tilde_wave(g, OP_MID - gap, x0=116.0, x1=484.0, amp=48.0, pen=(80, 56))
