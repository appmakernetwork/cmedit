"""IBM Code Page 437 pictographs (0x01-0x1F and 0x7F, excluding ♥ U+2665
which lives in emoji.py as 'heart').

All 31 glyphs are one-cell (advance 600), drawn from first principles in
CMeDit Mono's smooth DOS style: elliptical pens, squarish superellipses,
and crisp filled shapes.
"""

import math

from . import glyph
from ..geom import (
    Chain, Pen, line, cubic, sarc, ellipse_path,
    stroke_outline, fill_outline, polygon, orient,
)
from ..params import M, PEN, SQ_DOT, BOX_MID as MID
from .common import CAP


# ---------------------------------------------------------------------------
# helpers for nonzero-rule knockouts (☻, ◘, ◙)

def _knockout_path(g, path):
    """Punch a closed geom.Path out of a clockwise filled shape."""
    for c in fill_outline(path, g.name):
        g.contours.append(orient(c, False))


def _knockout_chain(g, *segs, pen='default', caps=('butt', 'butt'), closed=False):
    """Punch a stroked Chain out of a clockwise filled shape.
    For a closed ring, flips both contours so the ring itself becomes a
    white channel and its interior stays filled."""
    wv, wh = PEN[pen] if isinstance(pen, str) else pen
    cs = stroke_outline(Chain(segs, closed), Pen(wv, wh), caps, g.name)
    if closed and len(cs) == 2:
        g.contours.append(orient(cs[0], False))   # outer edge: cut out
        g.contours.append(orient(cs[1], True))    # inner edge: refill core
    else:
        for c in cs:
            g.contours.append(orient(c, False))


# ---------------------------------------------------------------------------
# Faces: ☺ U+263A, ☻ U+263B (one-cell siblings of emoji.py faces)

FACE_CX, FACE_CY = 300, 320     # fits x 40..560, y -40..680
FACE_RX, FACE_RY = 260, 360     # outer half-axes (520 x 720)
FACE_N = 3.2


@glyph('uni263A', 0x263A)       # ☺ WHITE SMILING FACE
def smiling_face_white(g):
    ring = (84, 62)
    g.chain(sarc(FACE_CX, FACE_CY, FACE_RX - ring[0] / 2, FACE_RY - ring[1] / 2,
                 FACE_N, 0, 360), pen=ring, closed=True)
    # eyes: vertical pill superellipses matching DOS face proportions
    for cx in (216, 384):
        g.fill(ellipse_path(cx, 430, 35, 48, 3.6))
    # smile: cleanly detached from inner face ring even at 12 px
    g.chain(sarc(FACE_CX, 288, 102, 118, 2.4, 204, 336), pen=(68, 56))


@glyph('uni263B', 0x263B)       # ☻ BLACK SMILING FACE
def smiling_face_black(g):
    g.fill_chain(sarc(FACE_CX, FACE_CY, FACE_RX, FACE_RY, FACE_N, 0, 360))
    # slightly larger knocked-out features to offset reverse-polarity irradiation
    for cx in (210, 390):
        _knockout_path(g, ellipse_path(cx, 428, 42, 54, 3.6))
    _knockout_chain(g, sarc(FACE_CX, 294, 126, 120, 2.4, 196, 344), pen=(80, 68))


# ---------------------------------------------------------------------------
# Card suits: ♦ U+2666, ♣ U+2663, ♠ U+2660 (matching ♥ in emoji.py: y -30..640)

@glyph('uni2666', 0x2666)       # ♦ BLACK DIAMOND SUIT
def diamond_suit(g):
    top, right, bot, left = (300, 640), (545, 305), (300, -30), (55, 305)
    # subtly concave playing-card diamond sides
    s_tr = cubic(top, (366, 514), (448, 402), right)
    s_rb = cubic(right, (448, 208), (366, 96), bot)
    g.fill_chain(s_tr, s_rb, s_rb.mx().rev(), s_tr.mx().rev())


@glyph('uni2660', 0x2660)       # ♠ BLACK SPADE SUIT
def spade_suit(g):
    s_top = cubic((300, 640), (360, 540), (550, 405), (550, 235))
    s_lobe = cubic((550, 235), (550, 112), (412, 76), (334, 178))
    s_stem = cubic((334, 178), (344, 84), (370, 12), (416, -30))
    g.fill_chain(
        s_top,
        s_lobe,
        s_stem,
        line((416, -30), (184, -30)),
        s_stem.mx().rev(),
        s_lobe.mx().rev(),
        s_top.mx().rev(),
    )


@glyph('uni2663', 0x2663)       # ♣ BLACK CLUB SUIT
def club_suit(g):
    # three distinct trefoil lobes with deep notches between them
    g.fill(ellipse_path(300, 514, 114, 126, 2.15))
    g.fill(ellipse_path(158, 256, 114, 118, 2.15))
    g.fill(ellipse_path(442, 256, 114, 118, 2.15))
    # solid central bridge overlapping all three lobes and the stem top
    g.fill(ellipse_path(300, 315, 58, 96, 2.4))
    # flared pedestal matching spade_suit
    s_stem = cubic((330, 290), (334, 130), (364, 20), (416, -30))
    g.fill_chain(
        line((270, 290), (330, 290)),
        s_stem,
        line((416, -30), (184, -30)),
        s_stem.mx().rev(),
    )


# ---------------------------------------------------------------------------
# Bullets, circles, and full-cell inverse tiles: • ◘ ○ ◙

@glyph('uni2022', 0x2022)       # • BULLET
def bullet(g):
    g.fill(ellipse_path(300, MID, 112, 116, 4.0))


@glyph('uni25D8', 0x25D8)       # ◘ INVERSE BULLET
def inverse_bullet(g):
    g.rect(0, M['descent'], M['advance'], M['ascent'])
    _knockout_path(g, ellipse_path(300, MID, 122, 126, 4.0))


@glyph('uni25CB', 0x25CB)       # ○ WHITE CIRCLE
def white_circle(g):
    pen = (88, 66)
    g.chain(sarc(300, MID, 212 - pen[0] / 2, 226 - pen[1] / 2, 3.2, 0, 360),
            pen=pen, closed=True)


@glyph('uni25D9', 0x25D9)       # ◙ INVERSE WHITE CIRCLE
def inverse_white_circle(g):
    g.rect(0, M['descent'], M['advance'], M['ascent'])
    pen = (92, 70)
    _knockout_chain(g, sarc(300, MID, 222 - pen[0] / 2, 236 - pen[1] / 2, 3.2, 0, 360),
                    pen=pen, closed=True)


# ---------------------------------------------------------------------------
# Gender signs: ♂ U+2642, ♀ U+2640

@glyph('uni2640', 0x2640)       # ♀ FEMALE SIGN
def female_sign(g):
    pen = (90, 64)
    # upper squarish ring: outer x 112..488, y 270..670
    wv, wh = g.pen_size(pen)              # as drawn (Bold scales the pen)
    g.chain(sarc(300, 470, 188 - wv / 2, 200 - wh / 2, 3.0, 0, 360),
            pen=pen, closed=True)
    # cross below ring
    g.chain(line((300, 295), (300, -70)), pen=pen)
    g.chain(line((136, 95), (464, 95)), pen=pen)


@glyph('uni2642', 0x2642)       # ♂ MALE SIGN
def male_sign(g):
    pen = (86, 62)
    wv, wh = g.pen_size(pen)              # as drawn (Bold scales the pen)
    # ring shifted down-left so the arrow clears cleanly at ~48 degrees
    cx, cy = 214, 174
    rx, ry = 168 - wv / 2, 174 - wh / 2
    g.chain(sarc(cx, cy, rx, ry, 3.0, 0, 360), pen=pen, closed=True)
    # top-right arrowhead corner at outer (548, 620): each arm runs to
    # the other's outer edge so the corner is square
    tx, ty = 548, 620
    g.chain(line((342, ty - wh / 2), (tx, ty - wh / 2)), pen=pen)
    # (Bold's wider arm reaches further down, so its foot clears the
    # shaft's outer edge rather than ending half on it)
    g.chain(line((tx - wv / 2, 404 - 2.0 * (wv - 86)), (tx - wv / 2, ty)), pen=pen)
    # diagonal shaft from ring's upper-right shoulder into the corner
    g.chain(line((318, 294), (tx - wv / 2 - 6, ty - wh / 2 - 6)), pen=(80, 60))


# ---------------------------------------------------------------------------
# Musical notes: ♪ U+266A, ♫ U+266B

# stems stand INSET inside the heads' right sides so their square feet
# (at FOOT, ♫'s at FOOT - 14 and FOOT + 48) stay inside the heads
INSET, FOOT = 8.0, 96.0


def _notehead(g, cx, cy, rx, ry, tilt=20.0):
    before = len(g.contours)
    g.fill(ellipse_path(cx, cy, rx, ry, 2.4))
    g.rotate(tilt, cx, cy, since=before)


@glyph('uni266A', 0x266A)       # ♪ EIGHTH NOTE
def eighth_note(g):
    _notehead(g, 202, 86, 114, 80, tilt=20.0)
    # the stem's right edge stays at R (on the head's right side) and
    # its foot inside the head however wide Bold draws it
    R = 317 - INSET
    wv = g.pen_size((86, 60))[0]
    stem_x = R - wv / 2
    g.chain(line((stem_x, FOOT), (stem_x, 690)), pen=(86, 60))
    # filled curved pennant flag: sturdy body down to a clean tip
    lx = stem_x - 20
    g.fill_chain(
        line((lx, 690), (R, 690)),
        cubic((R, 690), (435, 650), (554, 530), (492, 326)),
        cubic((492, 326), (484, 430), (425, 498), (stem_x + 30, 540)),
        line((stem_x + 30, 540), (lx, 540)),
        line((lx, 540), (lx, 690)),
    )


@glyph('uni266B', 0x266B)       # ♫ BEAMED EIGHTH NOTES
def beamed_eighth_notes(g):
    _notehead(g, 144, 72, 96, 68, tilt=20.0)
    _notehead(g, 434, 134, 96, 68, tilt=20.0)
    # stems keep their right edges on the heads' right sides however
    # wide Bold draws them, feet inside the heads and tops inside the beam
    sw = g.pen_size((82, 58))[0]
    x0, x1 = 243 - INSET - sw / 2, 533 - INSET - sw / 2
    g.chain(line((x0, FOOT - 14), (x0, 560)), pen=(82, 58))
    g.chain(line((x1, FOOT + 48), (x1, 640)), pen=(82, 58))
    # slanted top beam flush with outer stem edges
    bx0, bx1 = x0 - sw / 2, x1 + sw / 2
    g.contours.append(polygon([
        (bx0, 610), (bx1, 690), (bx1, 574), (bx0, 494),
    ]))


# ---------------------------------------------------------------------------
# Sun: ☼ U+263C

@glyph('uni263C', 0x263C)       # ☼ WHITE SUN WITH RAYS
def white_sun_with_rays(g):
    cx, cy = 300, MID
    ring_pen = (68, 58)
    g.chain(sarc(cx, cy, 114, 118, 2.6, 0, 360), pen=ring_pen, closed=True)
    # 8 rays: cardinal rays slightly longer than 45-degree diagonals
    for i in range(8):
        ang = math.radians(i * 45)
        ca, sa = math.cos(ang), math.sin(ang)
        cardinal = (i % 2 == 0)
        r0 = 138
        r1 = 272 if cardinal else 252
        ray_pen = (70, 62) if cardinal else (62, 58)
        g.chain(line((cx + r0 * ca, cy + r0 * sa), (cx + r1 * ca, cy + r1 * sa)),
                pen=ray_pen)


# ---------------------------------------------------------------------------
# Pointers & triangles: ► ◄ ▲ ▼ (all centered on BOX_MID = 275)

@glyph('uni25BA', 0x25BA)       # ► BLACK RIGHT-POINTING POINTER
def right_pointer(g):
    g.contours.append(polygon([(60, MID - 230), (60, MID + 230), (540, MID)]))


@glyph('uni25C4', 0x25C4)       # ◄ BLACK LEFT-POINTING POINTER
def left_pointer(g):
    g.contours.append(polygon([(540, MID - 230), (540, MID + 230), (60, MID)]))


@glyph('uni25B2', 0x25B2)       # ▲ BLACK UP-POINTING TRIANGLE
def up_triangle(g):
    g.contours.append(polygon([(44, MID - 240), (300, MID + 240), (556, MID - 240)]))


@glyph('uni25BC', 0x25BC)       # ▼ BLACK DOWN-POINTING TRIANGLE
def down_triangle(g):
    g.contours.append(polygon([(44, MID + 240), (300, MID - 240), (556, MID + 240)]))


# ---------------------------------------------------------------------------
# Arrows: ↑ ↓ → ← ↔ ↕ ↨ (shared shaft weight and head shape)

ARR_PEN = (88, 68)
ARR_HL = 172                    # head length along shaft axis
ARR_HW = 162                    # head half-width perpendicular to shaft
ARR_X0, ARR_X1 = 40, 560        # horizontal arrow span
ARR_Y0, ARR_Y1 = -150, 750      # vertical arrow span


def _head_right(g, tip_x, cy):
    g.contours.append(polygon([
        (tip_x - ARR_HL, cy - ARR_HW),
        (tip_x - ARR_HL, cy + ARR_HW),
        (tip_x, cy),
    ]))


def _head_left(g, tip_x, cy):
    g.contours.append(polygon([
        (tip_x + ARR_HL, cy - ARR_HW),
        (tip_x + ARR_HL, cy + ARR_HW),
        (tip_x, cy),
    ]))


def _head_up(g, cx, tip_y):
    g.contours.append(polygon([
        (cx - ARR_HW, tip_y - ARR_HL),
        (cx, tip_y),
        (cx + ARR_HW, tip_y - ARR_HL),
    ]))


def _head_down(g, cx, tip_y):
    g.contours.append(polygon([
        (cx - ARR_HW, tip_y + ARR_HL),
        (cx, tip_y),
        (cx + ARR_HW, tip_y + ARR_HL),
    ]))


@glyph('uni2192', 0x2192)       # → RIGHTWARDS ARROW
def right_arrow(g):
    g.chain(line((ARR_X0, MID), (ARR_X1 - ARR_HL + 24, MID)), pen=ARR_PEN)
    _head_right(g, ARR_X1, MID)


@glyph('uni2190', 0x2190)       # ← LEFTWARDS ARROW
def left_arrow(g):
    g.chain(line((ARR_X0 + ARR_HL - 24, MID), (ARR_X1, MID)), pen=ARR_PEN)
    _head_left(g, ARR_X0, MID)


@glyph('uni2194', 0x2194)       # ↔ LEFT RIGHT ARROW
def left_right_arrow(g):
    g.chain(line((ARR_X0 + ARR_HL - 24, MID), (ARR_X1 - ARR_HL + 24, MID)), pen=ARR_PEN)
    _head_left(g, ARR_X0, MID)
    _head_right(g, ARR_X1, MID)


@glyph('uni2191', 0x2191)       # ↑ UPWARDS ARROW
def up_arrow(g):
    g.chain(line((300, ARR_Y0), (300, ARR_Y1 - ARR_HL + 24)), pen=ARR_PEN)
    _head_up(g, 300, ARR_Y1)


@glyph('uni2193', 0x2193)       # ↓ DOWNWARDS ARROW
def down_arrow(g):
    g.chain(line((300, ARR_Y0 + ARR_HL - 24), (300, ARR_Y1)), pen=ARR_PEN)
    _head_down(g, 300, ARR_Y0)


@glyph('uni2195', 0x2195)       # ↕ UP DOWN ARROW
def up_down_arrow(g):
    g.chain(line((300, ARR_Y0 + ARR_HL - 24), (300, ARR_Y1 - ARR_HL + 24)), pen=ARR_PEN)
    _head_up(g, 300, ARR_Y1)
    _head_down(g, 300, ARR_Y0)


@glyph('uni21A8', 0x21A8)       # ↨ UP DOWN ARROW WITH BASE
def up_down_arrow_base(g):
    wh = g.pen_size(ARR_PEN)[1]          # as drawn (Bold scales the pen)
    base_y = ARR_Y0 + wh / 2
    g.chain(line((116, base_y), (484, base_y)), pen=ARR_PEN)
    bot_tip = ARR_Y0 + wh + 54           # crisp 54 u gap above base bar
    g.chain(line((300, bot_tip + ARR_HL - 24), (300, ARR_Y1 - ARR_HL + 24)), pen=ARR_PEN)
    _head_up(g, 300, ARR_Y1)
    _head_down(g, 300, bot_tip)


# ---------------------------------------------------------------------------
# Typographic & geometric pictographs: ‼ ¶ § ▬ ∟ ⌂

@glyph('uni203C', 0x203C)       # ‼ DOUBLE EXCLAMATION MARK
def double_exclamation(g):
    # two private narrow exclamation marks side by side
    for cx in (176, 424):
        g.chain(line((cx, CAP), (cx, 206)).w(1.0, 0.78, 0.0, 1.0), pen=(104, 60))
        g.fill(ellipse_path(cx, 56, 52, 56, SQ_DOT))


@glyph('uni00B6', 0x00B6)       # ¶ PILCROW SIGN
def pilcrow(g):
    pen = (84, 58)
    # two right-hand vertical stems with 112 u channel (stays open at 12 px)
    x_l, x_r = 296, 492
    g.chain(line((x_l, 0), (x_l, CAP)), pen=pen)
    g.chain(line((x_r, 0), (x_r, CAP)), pen=pen)
    # top horizontal tie across both stems
    wv, wh = g.pen_size(pen)              # as drawn (Bold scales the pen)
    g.chain(line((x_l, CAP - wh / 2), (x_r + wv / 2, CAP - wh / 2)), pen=pen)
    # solid filled squarish D-bowl on the left (matching P's upper bowl height)
    by0, by1 = 320, CAP
    bcy = (by0 + by1) / 2
    g.fill_chain(
        line((x_l, by1), (202, by1)),
        sarc(202, bcy, 146, (by1 - by0) / 2, 3.4, 90, 270),
        line((202, by0), (x_l, by0)),
        line((x_l, by0), (x_l, by1)),
    )


@glyph('uni00A7', 0x00A7)       # § SECTION SIGN
def section_sign(g):
    pen = (84, 54)
    cy = 330.0
    # Upper strand: open top-right hook -> upper-left -> diagonal across eye top ->
    # curves down-left on eye's right flank and tucks into lower strand.
    # Lower strand is its exact 180-degree rotation about (300, 330).
    top_strand = [
        sarc(300, 566, 178, 112, 3.2, 20, 180),
        cubic((122, 566), (122, 468), (478, 428), (478, 330)),
        cubic((478, 330), (478, 248), (434, 204), (360, 192)).w(1.0, 0.74, 0.4, 1.0),
    ]
    g.chain(*top_strand, pen=pen)
    g.chain(*[s.rot180(300, cy) for s in top_strand], pen=pen)


@glyph('uni25AC', 0x25AC)       # ▬ BLACK RECTANGLE
def black_rectangle(g):
    g.rect(44, MID - 120, 556, MID + 120)


@glyph('uni221F', 0x221F)       # ∟ RIGHT ANGLE
def right_angle(g):
    # crisp geometric 440x440 right angle centered on BOX_MID (distinct from 'L')
    pen = (88, 72)
    wv, wh = g.pen_size(pen)              # as drawn (Bold scales the pen)
    sw, hw = wv / 2, wh / 2
    x0, x1 = 80, 520
    y0, y1 = MID - 220, MID + 220
    g.chain(line((x0 + sw, y0), (x0 + sw, y1)), pen=pen)
    g.chain(line((x0, y0 + hw), (x1, y0 + hw)), pen=pen)


@glyph('uni2302', 0x2302)       # ⌂ HOUSE
def house(g):
    # clean mitered hollow pentagon: 84 u walls, 64 u floor, ~80 u pitched roof
    g.contours.append(polygon([
        (80, 0), (80, 355), (300, 645), (520, 355), (520, 0),
    ], clockwise=True))
    g.contours.append(polygon([
        (164, 64), (164, 330), (300, 515), (436, 330), (436, 64),
    ], clockwise=False))
