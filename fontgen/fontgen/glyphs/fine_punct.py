"""CMeDit Fine: punctuation and symbols (docs/fine-brief.md).

Humanist proportional punctuation tuned for small screen sizes (10-16 px):
round dots matching fine_lower.py (DOT_R=60, SQ_DOT=2.6), soft oval curves
(SQ=2.35), tall slim delimiters (DSC+20..ASC+30), math operators centred near
the lowercase midline, and wide open counters in # @ % & £ so nothing clogs
under antialiasing.
"""

import math

from . import glyph
from ..geom import line, cubic, sarc, ellipse_path
from ..fine import (
    FM, FPEN, SQ, SQC, SQD, SQ_DOT,
    SW, HW, OS, COS, XH, CAP, ASC, DSC,
    LO, RO, LS, RS, XT, XB, CT, CB, FT, FB, MIDY,
    DOT_R,
    PUNCT_R,
)

V = 'fine'
DIAG = 'diag'
BOWL = 'bowl'
DENSE = 'dense'
HAIR = 'hair'
BRACE = 'brace'

# Optical midlines and delimiter vertical span
PD = PUNCT_R
HYPH_Y = XH / 2.0                # 270: x-height middle (hyphen, dashes, guillemets)
OP_MID = 280.0                   # math operators: just above x-height middle
DELIM_TOP = ASC - 10.0           # 790: just under the ascender line
DELIM_BOT = DSC + 30.0           # -200
DELIM_MID = (DELIM_TOP + DELIM_BOT) / 2.0   # 300

BW = FPEN[BRACE][0] / 2.0        # 42
BRH = FPEN[BRACE][1] / 2.0       # 35
BH = FPEN[BOWL][1] / 2.0         # 36
DH = FPEN[DENSE][1] / 2.0        # 36
O_RX = 182.0                     # matches fine_lower.py O_RX


def _dot(g, x, y, r=None):
    """Round dot matching period and colon in fine_lower.py (sentence
    punctuation is a little bigger than the i/j dot: review r1)."""
    r = PD if r is None else r
    g.fill(ellipse_path(x, y, r, r, SQ_DOT))


def _comma_at(g, cx, cy, r=None, tail_drop=215.0, tail_left=78.0):
    """Round head with a clear, smooth tapered tail."""
    r = PD if r is None else r
    _dot(g, cx, cy, r=r)
    pen = (84, 70)
    # Start tucked flush inside the right edge of the head (r - pen[0]/2)
    sx = cx + r - g.pen_size(pen)[0] / 2.0 - 2.0
    g.chain(
        cubic(
            (sx, cy + 4.0),
            (sx + 6.0, cy - 0.44 * tail_drop),
            (cx - 0.12 * tail_left, cy - 0.78 * tail_drop),
            (cx - tail_left, cy - tail_drop),
        ).w(0.94, 0.55, 0.12, 1.0),
        pen=pen,
    )


def _tilde_wave(g, cy, x0=88.0, x1=512.0, amp=50.0, pen=DIAG):
    """Smooth 180-degree symmetric wave centred at ((x0+x1)/2, cy)."""
    w = x1 - x0
    xa = x0 + 0.26 * w
    xb = x0 + 0.74 * w
    g.chain(
        cubic((x0, cy - 0.42 * amp), (x0 + 0.05 * w, cy + amp), (xa - 0.13 * w, cy + amp), (xa, cy + amp)),
        cubic((xa, cy + amp), (xa + 0.17 * w, cy + amp), (xb - 0.17 * w, cy - amp), (xb, cy - amp)),
        cubic((xb, cy - amp), (xb + 0.13 * w, cy - amp), (x1 - 0.05 * w, cy - amp), (x1, cy + 0.42 * amp)),
        pen=pen,
    )


# ---------------------------------------------------------------------------
# 1. Core sentence punctuation: ! ? ¡ ¿ ‼ , ; … · ∙ •
# ---------------------------------------------------------------------------

@glyph('uni0021', ord('!'), variant=V)
def exclam(g):
    # Full tapered stem (110u top -> 72u bottom) balances the 120u dot and
    # keeps generous side bearings beside letters at 11-13 px.
    _dot(g, 300, PD)
    g.chain(line((300, CAP), (300, 210)).w(1.20, 0.78, 0.25, 1.0))


@glyph('uni00A1', 0x00A1, variant=V)
def exclamdown(g):
    _dot(g, 300, XH - PD)
    g.chain(line((300, XH - CAP), (300, XH - 210)).w(1.20, 0.78, 0.25, 1.0))


@glyph('uni203C', 0x203C, variant=V)
def double_exclamation(g):
    for cx in (192.0, 408.0):
        _dot(g, cx, PD)
        g.chain(line((cx, CAP), (cx, 210)).w(1.06, 0.76, 0.15, 1.0), pen=DENSE)


def _question_hook(g, rot180=False, ox=300.0, oy=270.0):
    cy_t = 534.0
    rx = 166.0
    ry = CT - cy_t
    segs = [
        sarc(300, cy_t, rx, ry, SQ, 160, 0),
        cubic((300 + rx, cy_t), (300 + rx, 404), (300, 408), (300, 314)),
        line((300, 314), (300, 216)),
    ]
    if rot180:
        segs = [s.rot180(ox, oy) for s in segs]
    g.chain(*segs)


@glyph('uni003F', ord('?'), variant=V)
def question(g):
    _dot(g, 300, PD)
    _question_hook(g)


@glyph('uni00BF', 0x00BF, variant=V)
def questiondown(g):
    # Rotating about (300, 270) maps dot y=60 -> 480 (XH - PD) and top 722 -> -182
    _dot(g, 300, XH - PD)
    _question_hook(g, rot180=True, ox=300.0, oy=270.0)


@glyph('uni002C', ord(','), variant=V)
def comma(g):
    _comma_at(g, 300, PD)


@glyph('uni003B', ord(';'), variant=V)
def semicolon(g):
    _dot(g, 300, XH - PD)
    _comma_at(g, 300, PD)


@glyph('ellipsis', 0x2026, variant=V)
def ellipsis(g):
    # Three matching round dots, slightly tighter than three spaced periods
    for cx in (86.0, 300.0, 514.0):
        _dot(g, cx, PD)


@glyph('uni00B7', 0x00B7, variant=V)
def periodcentered(g):
    _dot(g, 300, OP_MID)


@glyph('uni2219', 0x2219, variant=V)
def bulletoperator(g):
    _dot(g, 300, OP_MID, r=84.0)


@glyph('uni2022', 0x2022, variant=V)
def bullet(g):
    g.fill(ellipse_path(300, OP_MID, 114, 114, 2.2))


# ---------------------------------------------------------------------------
# 2. Straight & curly quotes, grave, circumflex: ' " ‘ ’ ‚ “ ” „ ` ^
# ---------------------------------------------------------------------------

@glyph('uni0027', ord("'"), variant=V)
def quotesingle(g):
    g.chain(line((300, 748), (300, 476)).w(0.98, 0.66, 0.0, 1.0))


@glyph('uni0022', ord('"'), variant=V)
def quotedbl(g):
    for cx in (206.0, 394.0):
        g.chain(line((cx, 748), (cx, 476)).w(0.94, 0.64, 0.0, 1.0))


QY = 684.0       # curly quote head centre: top sits at 744 (between CAP and ASC)
Q_DROP = 192.0   # tail drops to y ~ 492
Q_LEFT = 72.0


def _quote(g, cx, cy, turned=False):
    before = len(g.contours)
    _comma_at(g, cx, cy, r=DOT_R, tail_drop=Q_DROP, tail_left=Q_LEFT)
    if turned:
        # Rotate 180 about vertical midpoint so ‘ and ’ sit on the same rows
        mid_y = (cy + DOT_R + cy - Q_DROP) / 2.0 + 4.0
        g.rotate(180, cx, mid_y, since=before)


@glyph('quoteleft', 0x2018, variant=V)
def quoteleft(g):
    _quote(g, 300, QY, turned=True)


@glyph('quoteright', 0x2019, variant=V)
def quoteright(g):
    _quote(g, 300, QY)


@glyph('quotesinglbase', 0x201A, variant=V)
def quotesinglbase(g):
    _comma_at(g, 300, PD)


@glyph('quotedblleft', 0x201C, variant=V)
def quotedblleft(g):
    for cx in (200.0, 400.0):
        _quote(g, cx, QY, turned=True)


@glyph('quotedblright', 0x201D, variant=V)
def quotedblright(g):
    for cx in (200.0, 400.0):
        _quote(g, cx, QY)


@glyph('quotedblbase', 0x201E, variant=V)
def quotedblbase(g):
    for cx in (200.0, 400.0):
        _comma_at(g, cx, PD)


@glyph('uni0060', ord('`'), variant=V)
def grave(g):
    g.chain(line((204, 728), (368, 546)).w(1.04, 0.72, 0.0, 1.0), pen=DIAG)


@glyph('uni005E', ord('^'), variant=V)
def asciicircum(g):
    leg = line((112, 446), (300, 720))
    g.chain(leg, pen=DIAG, caps=('h', 'h'))
    g.chain(leg.mx(), pen=DIAG, caps=('h', 'h'))


# ---------------------------------------------------------------------------
# 3. Dashes, underscore & slashes: - – — _ / \ | ¦
# ---------------------------------------------------------------------------

@glyph('uni002D', ord('-'), 0x00AD, variant=V)
def hyphen(g):
    g.chain(line((174, HYPH_Y), (426, HYPH_Y)))


@glyph('endash', 0x2013, variant=V)
def endash(g):
    # Width of n (446 units)
    g.chain(line((77, HYPH_Y), (523, HYPH_Y)))


@glyph('emdash', 0x2014, variant=V)
def emdash(g):
    # ~880 ink width -> ~1008 advance (1 em)
    g.chain(line((-140, HYPH_Y), (740, HYPH_Y)))


@glyph('uni005F', ord('_'), variant=V)
def underscore(g):
    g.chain(line((50, FM['underline_pos']), (550, FM['underline_pos'])), pen='slab')


SLASH_SEG = line((128, -140), (472, ASC))


@glyph('uni002F', ord('/'), variant=V)
def slash(g):
    g.chain(SLASH_SEG, pen=DIAG, caps=('h', 'h'))


@glyph('uni005C', ord('\\'), variant=V)
def backslash(g):
    g.chain(SLASH_SEG.mx(), pen=DIAG, caps=('h', 'h'))


@glyph('uni007C', ord('|'), variant=V)
def bar(g):
    g.chain(line((300, DELIM_BOT), (300, DELIM_TOP)), pen=BRACE)


@glyph('uni00A6', 0x00A6, variant=V)
def brokenbar(g):
    g.chain(line((300, DELIM_MID + 82), (300, DELIM_TOP)), pen=BRACE)
    g.chain(line((300, DELIM_BOT), (300, DELIM_MID - 82)), pen=BRACE)


# ---------------------------------------------------------------------------
# 4. Tall delimiters & guillemets: ( ) [ ] { } « »
# ---------------------------------------------------------------------------

PAREN_SEGS = [
    cubic((394, DELIM_TOP - 14), (274, DELIM_TOP - 110), (222, DELIM_MID + 178), (222, DELIM_MID))
    .w(0.92, 1.0, 0.0, 0.35),
    cubic((222, DELIM_MID), (222, DELIM_MID - 178), (274, DELIM_BOT + 110), (394, DELIM_BOT + 14))
    .w(1.0, 0.92, 0.65, 1.0),
]


@glyph('uni0028', ord('('), variant=V)
def parenleft(g):
    g.chain(*PAREN_SEGS, pen=BRACE)


@glyph('uni0029', ord(')'), variant=V)
def parenright(g):
    g.chain(*[s.mx() for s in PAREN_SEGS], pen=BRACE)


BRACKET_SEGS = [
    line((224, DELIM_BOT), (224, DELIM_TOP)),
    line((224 - BW, DELIM_TOP - BRH), (390, DELIM_TOP - BRH)),
    line((224 - BW, DELIM_BOT + BRH), (390, DELIM_BOT + BRH)),
]


@glyph('uni005B', ord('['), variant=V)
def bracketleft(g):
    for seg in BRACKET_SEGS:
        g.chain(seg, pen=BRACE)


@glyph('uni005D', ord(']'), variant=V)
def bracketright(g):
    for seg in BRACKET_SEGS:
        g.chain(seg.mx(), pen=BRACE)


_BT = DELIM_TOP - BRH      # 760
_BB = DELIM_BOT + BRH      # -160
_BRX = 104.0
_BRY = 114.0
_BMX = 310.0
BRACE_TOP = [
    line((436, _BT), (_BMX + _BRX, _BT)),
    sarc(_BMX + _BRX, _BT - _BRY, _BRX, _BRY, 2.2, 90, 180),
    line((_BMX, _BT - _BRY), (_BMX, DELIM_MID + _BRY)),
    sarc(_BMX - _BRX, DELIM_MID + _BRY, _BRX, _BRY, 2.2, 0, -90).w(1.0, 0.82, 0.5, 1.0),
    line((_BMX - _BRX, DELIM_MID), (182, DELIM_MID)).w(0.82, 0.82),
]
BRACE_BOT = [
    line((182, DELIM_MID), (_BMX - _BRX, DELIM_MID)).w(0.82, 0.82),
    sarc(_BMX - _BRX, DELIM_MID - _BRY, _BRX, _BRY, 2.2, 90, 0).w(0.82, 1.0, 0.0, 0.5),
    line((_BMX, DELIM_MID - _BRY), (_BMX, _BB + _BRY)),
    sarc(_BMX + _BRX, _BB + _BRY, _BRX, _BRY, 2.2, 180, 270),
    line((_BMX + _BRX, _BB), (436, _BB)),
]


@glyph('braceleft', ord('{'), variant=V)
def braceleft(g):
    g.chain(*BRACE_TOP, pen=BRACE)
    g.chain(*BRACE_BOT, pen=BRACE)


@glyph('braceright', ord('}'), variant=V)
def braceright(g):
    g.chain(*[s.mx() for s in BRACE_TOP], pen=BRACE)
    g.chain(*[s.mx() for s in BRACE_BOT], pen=BRACE)


@glyph('uni00AB', 0x00AB, variant=V)
def guillemotleft(g):
    dy = 152.0
    dx = 156.0
    for x0 in (100.0, 340.0):
        g.chain(line((x0, HYPH_Y), (x0 + dx, HYPH_Y + dy)), pen=DIAG, caps=('v', 'v'))
        g.chain(line((x0, HYPH_Y), (x0 + dx, HYPH_Y - dy)), pen=DIAG, caps=('v', 'v'))


@glyph('uni00BB', 0x00BB, variant=V)
def guillemotright(g):
    dy = 152.0
    dx = 156.0
    for x0 in (100.0, 340.0):
        g.chain(line((x0, HYPH_Y), (x0 + dx, HYPH_Y + dy)).mx(), pen=DIAG, caps=('v', 'v'))
        g.chain(line((x0, HYPH_Y), (x0 + dx, HYPH_Y - dy)).mx(), pen=DIAG, caps=('v', 'v'))


# ---------------------------------------------------------------------------
# 5. Maths & logic operators: + = < > ~ ± × ÷ ¬ ⌐ ≡ ≤ ≥ ≈ ∞ ∩ √ ⌠ ⌡
# ---------------------------------------------------------------------------

@glyph('uni002B', ord('+'), variant=V)
def plus(g):
    g.chain(line((78, OP_MID), (522, OP_MID)))
    g.chain(line((300, OP_MID - 222), (300, OP_MID + 222)))


@glyph('uni003D', ord('='), variant=V)
def equal(g):
    gap = 102.0
    g.chain(line((78, OP_MID + gap), (522, OP_MID + gap)))
    g.chain(line((78, OP_MID - gap), (522, OP_MID - gap)))


LESS_TOP = line((88, OP_MID), (512, OP_MID + 198))
LESS_BOT = line((88, OP_MID), (512, OP_MID - 198))


@glyph('uni003C', ord('<'), variant=V)
def less(g):
    g.chain(LESS_TOP, pen=DIAG, caps=('v', 'v'))
    g.chain(LESS_BOT, pen=DIAG, caps=('v', 'v'))


@glyph('uni003E', ord('>'), variant=V)
def greater(g):
    g.chain(LESS_TOP.mx(), pen=DIAG, caps=('v', 'v'))
    g.chain(LESS_BOT.mx(), pen=DIAG, caps=('v', 'v'))


@glyph('uni007E', ord('~'), variant=V)
def asciitilde(g):
    _tilde_wave(g, OP_MID, x0=88.0, x1=512.0, amp=52.0, pen='default')


@glyph('uni00B1', 0x00B1, variant=V)
def plusminus(g):
    yp = 382.0
    g.chain(line((82, yp), (518, yp)))
    g.chain(line((300, yp - 178), (300, yp + 178)))
    g.chain(line((82, 58), (518, 58)))


@glyph('uni00D7', 0x00D7, variant=V)
def multiply(g):
    d = 184.0
    s = line((300 - d, OP_MID - d), (300 + d, OP_MID + d))
    g.chain(s, pen=DIAG)
    g.chain(s.mx(), pen=DIAG)


@glyph('uni00F7', 0x00F7, variant=V)
def divide(g):
    g.chain(line((78, OP_MID), (522, OP_MID)))
    _dot(g, 300, OP_MID + 178)
    _dot(g, 300, OP_MID - 178)


NOT_TOP = line((78, OP_MID + 66), (522, OP_MID + 66))
NOT_DROP = line((522 - SW, OP_MID + 66 + HW), (522 - SW, OP_MID - 134))


@glyph('uni00AC', 0x00AC, variant=V)
def logicalnot(g):
    g.chain(NOT_TOP)
    g.chain(NOT_DROP)


@glyph('uni2310', 0x2310, variant=V)
def revlogicalnot(g):
    g.chain(NOT_TOP.mx())
    g.chain(NOT_DROP.mx())


@glyph('uni2261', 0x2261, variant=V)
def equivalence(g):
    gap = 160.0
    for y in (OP_MID + gap, OP_MID, OP_MID - gap):
        g.chain(line((78, y), (522, y)), pen=DENSE)


LE_TOP = line((92, 376), (508, 540))
LE_BOT = line((92, 376), (508, 212))


@glyph('uni2264', 0x2264, variant=V)
def lessequal(g):
    g.chain(LE_TOP, pen=DIAG, caps=('v', 'v'))
    g.chain(LE_BOT, pen=DIAG, caps=('v', 'v'))
    g.chain(line((88, 58), (512, 58)), pen=DENSE)


@glyph('uni2265', 0x2265, variant=V)
def greaterequal(g):
    g.chain(LE_TOP.mx(), pen=DIAG, caps=('v', 'v'))
    g.chain(LE_BOT.mx(), pen=DIAG, caps=('v', 'v'))
    g.chain(line((88, 58), (512, 58)), pen=DENSE)


@glyph('uni2248', 0x2248, variant=V)
def approxequal(g):
    gap = 104.0
    _tilde_wave(g, OP_MID + gap, x0=84.0, x1=516.0, amp=44.0, pen=DENSE)
    _tilde_wave(g, OP_MID - gap, x0=84.0, x1=516.0, amp=44.0, pen=DENSE)


@glyph('uni221E', 0x221E, variant=V)
def infinity(g):
    # Spacious humanist lemniscate: wide open loops at 11-12 px
    pen = (76, 64)
    ry = 156.0
    lx = 16.0
    cx = 152.0
    left_loop = [
        cubic((300, OP_MID), (260, OP_MID + 90), (222, OP_MID + ry), (cx, OP_MID + ry)),
        sarc(cx, OP_MID, cx - lx, ry, 2.0, 90, 270),
        cubic((cx, OP_MID - ry), (222, OP_MID - ry), (260, OP_MID - 90), (300, OP_MID)),
    ]
    g.chain(*left_loop, pen=pen)
    g.chain(*[s.mx() for s in left_loop], pen=pen)


@glyph('uni2229', 0x2229, variant=V)
def intersection(g):
    top = 522.0 - HW
    bot = 24.0
    cy = 304.0
    g.chain(
        line((LS, bot), (LS, cy)),
        sarc(300, cy, RS - 300, top - cy, 2.1, 180, 0),
        line((RS, cy), (RS, bot)),
    )


@glyph('uni221A', 0x221A, variant=V)
def radical(g):
    # the tick turns into the long stroke at one mitred corner (a vertical
    # cut meeting a level one left a flag there)
    g.corner(line((22, 236), (108, 336)), line((108, 336), (226, 0)), pen=DIAG,
             caps=('v', 'h'))
    g.chain(line((226, 0), (422, CAP)), pen=DIAG, caps=('h', 'h'))
    g.chain(line((390, FT), (588, FT)), pen=DIAG)


# Integral halves: midpoint of Fine's ascent (960) and descent (-250) is 355
_INT_MID = (FM['ascent'] + FM['descent']) / 2.0
_INT_TOP = [
    sarc(406, 570, 106, (756 - HW) - 570, 2.1, 34, 180),
    line((300, 570), (300, FM['descent'])),
]


@glyph('uni2320', 0x2320, variant=V)
def integraltp(g):
    g.chain(*_INT_TOP)


@glyph('uni2321', 0x2321, variant=V)
def integralbt(g):
    g.chain(*[s.rot180(300.0, _INT_MID) for s in _INT_TOP])


# ---------------------------------------------------------------------------
# 6. Complex & commercial symbols: # $ % & @ * ¢ £ ¤ ¥ © ® ° § ¶ ₧ ƒ
# ---------------------------------------------------------------------------

@glyph('uni0023', ord('#'), variant=V)
def numbersign(g):
    # Wide open centre counter so it survives 11-13 px antialiasing
    slant = 34.0
    g.chain(line((184 - slant, 0), (184 + slant, CAP)), pen=DENSE, caps=('h', 'h'))
    g.chain(line((416 - slant, 0), (416 + slant, CAP)), pen=DENSE, caps=('h', 'h'))
    g.chain(line((30, 480), (570, 480)), pen=DENSE)
    g.chain(line((30, 230), (570, 230)), pen=DENSE)


@glyph('uni0024', ord('$'), variant=V)
def dollar(g):
    top = 656.0 - BH
    bot = 54.0 + BH
    spine = 362.0
    g.chain(
        sarc(300, (top + spine) / 2.0, 178, (top - spine) / 2.0, SQ, 34, 270),
        sarc(300, (spine + bot) / 2.0, 192, (spine - bot) / 2.0, SQ, 90, -146),
        pen=BOWL,
    )
    g.chain(line((300, -72), (300, 782)), pen=(66, 56))


@glyph('uni0025', ord('%'), variant=V)
def percent(g):
    # Proportional width gives big open rings and generous clearance from slash
    g.chain(line((104, 0), (496, CAP)), pen=(82, 70), caps=('h', 'h'))
    ring_pen = (68, 58)
    g.chain(sarc(118, 538, 100, 128, 2.2, 0, 360), pen=ring_pen, closed=True)
    g.chain(sarc(482, 172, 100, 128, 2.2, 0, 360), pen=ring_pen, closed=True)


@glyph('uni0026', ord('&'), variant=V)
def ampersand(g):
    # Open humanist ampersand: generous upper and lower counters
    ct = CAP + COS - DH
    cb = -COS + DH
    p_foot = (536.0, 0.0)
    p_cross = (318.0, 258.0)
    vx, vy = p_cross[0] - p_foot[0], p_cross[1] - p_foot[1]
    c1_up = (p_cross[0] + 0.36 * vx, p_cross[1] + 0.36 * vy)
    g.chain(
        line(p_foot, p_cross),
        cubic(p_cross, c1_up, (124, 434), (124, 536)),
        sarc(248, 536, 124, ct - 536, 2.2, 180, 0),
        cubic((372, 536), (372, 412), (76, 338), (76, 200)),
        sarc(232, 200, 156, 200 - cb, SQ, 180, 270),
        cubic((232, cb), (366, cb), (456, 118), (532, 316)),
        pen=DENSE, caps=('h', 'butt'),
    )


@glyph('at', ord('@'), variant=V)
def at(g):
    # Proportional @ (~745 wide) so both the inner 'a' and spiral channel stay open at 11 px
    pen = (74, 62)
    ox = 330.0
    oy = 382.0
    ocy = 296.0
    ir = 436.0
    g.chain(
        line((ir, 502), (ir, 224)),
        sarc((ir + 300 + ox) / 2.0, 224, (300 + ox - ir) / 2.0, 96, 2.2, 180, 360),
        line((300 + ox, 224), (300 + ox, ocy)),
        sarc(300, ocy, ox, oy, 2.2, 0, 304),
        pen=pen,
    )
    g.chain(
        cubic((310, 488), (376, 488), (414, 466), (ir, 420)).w(1.0, 0.76, 0.5, 1.0).rev(),
        sarc(310, 326, 134, 162, SQ, 90, 270),
        cubic((310, 164), (376, 164), (414, 186), (ir, 232)).w(1.0, 0.76, 0.5, 1.0),
        pen=pen,
    )


@glyph('uni002A', ord('*'), variant=V)
def asterisk(g):
    # 5-spoke humanist asterisk: 72-degree gaps stay crisp at small sizes
    cy = 532.0
    r = 198.0
    pen = (84, 72)
    for k in range(5):
        rad = math.radians(k * 72.0)
        dx = r * math.sin(rad)
        dy = r * math.cos(rad)
        g.chain(line((300, cy), (300 + dx, cy + dy)).w(0.64, 1.0, 0.0, 0.72), pen=pen)


@glyph('uni00A2', 0x00A2, variant=V)
def cent(g):
    g.chain(sarc(306, MIDY, O_RX - 6, XT - MIDY, SQ, 44, 316))
    g.chain(line((300, -112), (300, 652)), pen=HAIR)


@glyph('uni00A3', 0x00A3, variant=V)
def sterling(g):
    # Simple open humanist pound sign with fuller upper arch
    sx = 196.0
    cy_t = 524.0
    g.chain(
        line((sx, 0), (sx, cy_t)),
        sarc(360, cy_t, 360 - sx, CT - cy_t, SQC, 180, 22),
    )
    g.chain(line((74, FB), (530, FB)))
    g.chain(line((88, 354), (456, 354)), pen=BOWL)


@glyph('uni00A4', 0x00A4, variant=V)
def currency(g):
    cy = 326.0
    r = 126.0
    pen = (78, 66)
    g.chain(sarc(300, cy, r, r, 2.0, 0, 360), pen=pen, closed=True)
    for deg in (45.0, 135.0, 225.0, 315.0):
        rad = math.radians(deg)
        c, s_ = math.cos(rad), math.sin(rad)
        g.chain(line((300 + 124 * c, cy + 124 * s_), (300 + 296 * c, cy + 296 * s_)), pen=pen)


@glyph('uni00A5', 0x00A5, variant=V)
def yen(g):
    y_fork = 358.0
    g.chain(line((300, 0), (300, y_fork)))
    arm = line((82, CAP), (300, y_fork))
    g.chain(arm, pen=DIAG, caps=('h', 'h'))
    g.chain(arm.mx(), pen=DIAG, caps=('h', 'h'))
    bar_pen = (84, 68)
    g.chain(line((102, 312), (498, 312)), pen=bar_pen)
    g.chain(line((102, 158), (498, 158)), pen=bar_pen)


def _circled_ring(g, cy=355.0):
    g.chain(sarc(300, cy, 294, 300, 2.1, 0, 360), pen=(68, 58), closed=True)


@glyph('uni00A9', 0x00A9, variant=V)
def copyright_sign(g):
    cy = 355.0
    _circled_ring(g, cy)
    g.chain(sarc(312, cy, 126, 148, SQ, 44, 316), pen=(68, 58))


@glyph('uni00AE', 0x00AE, variant=V)
def registered(g):
    cy = 355.0
    _circled_ring(g, cy)
    pen = (56, 46)
    lx, rx = 200.0, 414.0
    top, bot, mid = cy + 162.0, cy - 154.0, cy - 12.0
    g.chain(line((lx, bot), (lx, top)), pen=pen)
    btop = top - g.pen_size(pen)[1] / 2.0
    bcy = (btop + mid) / 2.0
    g.chain(
        line((lx, btop), (312, btop)),
        sarc(312, bcy, rx - 312, btop - bcy, 2.2, 90, -90),
        line((312, mid), (lx, mid)),
        pen=pen,
    )
    g.chain(line((326, mid), (416, bot)), pen=pen, caps=('butt', 'h'))


@glyph('uni00B0', 0x00B0, variant=V)
def degree(g):
    g.chain(sarc(300, 588, 108, 108, 2.1, 0, 360), pen=(72, 62), closed=True)


@glyph('uni00A7', 0x00A7, variant=V)
def section_sign(g):
    pen = (82, 68)
    cy = 324.0
    top_strand = [
        sarc(300, 566, 178, 124, 2.2, 26, 180),
        cubic((122, 566), (122, 466), (480, 424), (480, 324)),
        cubic((480, 324), (480, 236), (434, 188), (356, 176)).w(1.0, 0.76, 0.4, 1.0),
    ]
    g.chain(*top_strand, pen=pen)
    g.chain(*[s.rot180(300, cy) for s in top_strand], pen=pen)


@glyph('uni00B6', 0x00B6, variant=V)
def pilcrow(g):
    x_l, x_r = 302.0, 508.0
    g.chain(line((x_l, -40), (x_l, CAP)), pen=DENSE)
    g.chain(line((x_r, -40), (x_r, CAP)), pen=DENSE)
    g.chain(line((x_l, CAP - DH), (x_r + FPEN[DENSE][0] / 2.0, CAP - DH)), pen=DENSE)
    by0, by1 = 328.0, CAP
    bcy = (by0 + by1) / 2.0
    g.fill_chain(
        line((x_l, by1), (214, by1)),
        sarc(214, bcy, 152, (by1 - by0) / 2.0, 2.2, 90, 270),
        line((214, by0), (x_l, by0)),
        line((x_l, by0), (x_l, by1)),
    )


@glyph('uni0192', 0x0192, variant=V)
def florin(g):
    top = ASC + OS - HW
    bot = DSC - OS + HW
    g.chain(
        sarc(402, 616, 88, top - 616, SQ, 38, 180),
        cubic((314, 616), (314, 412), (286, 124), (286, -68)),
        sarc(198, -68, 88, -68 - bot, SQ, 0, -142),
    )
    g.chain(line((120, XH - HW), (474, XH - HW)), pen=BOWL)


@glyph('uni20A7', 0x20A7, variant=V)
def peseta(g):
    # Proportional Pt ligature: clean P on left + Fine-style t on right with clear gap
    pen = DENSE
    sw, hw = FPEN[pen][0] / 2.0, FPEN[pen][1] / 2.0
    plx, prx = 12.0 + sw, 320.0 - sw
    pmid = 330.0
    pft = CAP - hw
    pcy = (pft + pmid) / 2.0
    g.chain(line((plx, 0), (plx, CAP)), pen=pen)
    g.chain(
        line((plx, pft), (172, pft)),
        sarc(172, pcy, prx - 172, pft - pcy, SQC, 90, -90),
        line((172, pmid), (plx, pmid)),
        pen=pen,
    )
    tx = 490.0
    tbot = -OS + hw
    g.chain(
        line((tx, 650), (tx, 146)),
        sarc(584, 146, 584 - tx, 146 - tbot, SQ, 180, 270),
        line((584, tbot), (646, tbot)),
        pen=pen,
    )
    g.chain(line((398, XH - hw), (646, XH - hw)), pen=pen)


# ---------------------------------------------------------------------------
# 7. Superiors, ordinals & fractions: ¹ ² ³ ⁿ ª º ¼ ½ ¾
# ---------------------------------------------------------------------------

def _sup_digit(g, name):
    # ~0.6 scale lining figure, top near CAP+20
    g.use(name, dx=0, dy=304, sx=0.64, sy=0.60, about=(300.0, 0.0))


@glyph('uni00B9', 0x00B9, variant=V)
def onesuperior(g):
    _sup_digit(g, 'uni0031')


@glyph('uni00B2', 0x00B2, variant=V)
def twosuperior(g):
    _sup_digit(g, 'uni0032')


@glyph('uni00B3', 0x00B3, variant=V)
def threesuperior(g):
    _sup_digit(g, 'uni0033')


@glyph('uni207F', 0x207F, variant=V)
def nsuperior(g):
    g.use('n', dx=0, dy=344, sx=0.66, sy=0.66, about=(300.0, 0.0))


def _ordinal(g, name):
    # Clear 116u gap between letter bottom (392) and underline top (276)
    g.use(name, dx=0, dy=392, sx=0.65, sy=0.62, about=(300.0, 0.0))
    g.chain(line((160, 248), (440, 248)), pen=(68, 56))


@glyph('uni00AA', 0x00AA, variant=V)
def ordfeminine(g):
    _ordinal(g, 'a')


@glyph('uni00BA', 0x00BA, variant=V)
def ordmasculine(g):
    _ordinal(g, 'o')


def _fraction(g, num_name, den_name):
    g.chain(line((96, -8), (504, 718)), pen=(72, 60), caps=('h', 'h'))
    g.use(num_name, dx=-228, dy=312, sx=0.60, sy=0.57, about=(300.0, 0.0))
    g.use(den_name, dx=228, dy=0, sx=0.60, sy=0.57, about=(300.0, 0.0))


@glyph('uni00BC', 0x00BC, variant=V)
def onequarter(g):
    _fraction(g, 'uni0031', 'uni0034')


@glyph('uni00BD', 0x00BD, variant=V)
def onehalf(g):
    _fraction(g, 'uni0031', 'uni0032')


@glyph('uni00BE', 0x00BE, variant=V)
def threequarters(g):
    _fraction(g, 'uni0033', 'uni0034')
