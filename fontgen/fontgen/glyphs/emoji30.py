"""The rest of the 2021 Unicode top 30 emoji (23 two-cell monochrome glyphs),
drawn with the font's pens to form one family with emoji.py.

Every glyph takes two cells (advance 1200, cell y -250..800). Faces share
emoji.py's squarish superellipse ring (centre FX=600, FY=280, box x 210..990,
y -110..670), stroke weights RING=(120, 80) and FEAT=(104, 74), and a shared
vocabulary of eyes, mouths, hearts and mitten hands.

U+263A (☺) is omitted here because it is drawn as a one-cell CP437 glyph.
"""

import math

from . import glyph
from .emoji import (
    FX, FY, RING, FEAT, FACE_N,
    face_ring, laughing_eyes, laughing_mouth, teardrop,
)
from ..geom import (
    Chain, Path, line, cubic, sarc,
    rounded_rect_path, ellipse_path, fill_outline, orient, polygon,
)

# Standard feature coordinates inside the default face ring (inner cavity
# x 330..870, y -30..590).
EX = 160                       # eye horizontal offset from FX (440, 760)
EYE_Y = 415                    # standard eye centre line
RING_RX = 390 - RING[0] / 2    # 330
RING_RY = 390 - RING[1] / 2    # 350


# --------------------------------------------------------------------------
# contour helpers (nonzero fill rule: clockwise = solid, anticlockwise = hole)

def punch_chain(g, *segs):
    """Cut an anticlockwise hole bounded by Segs out of a filled shape."""
    for c in fill_outline(Chain(segs, closed=True), g.name):
        g.contours.append(orient(c, clockwise=False))


def punch(g, path):
    """Cut an anticlockwise hole from a closed Path out of a filled shape."""
    for c in fill_outline(path, g.name):
        g.contours.append(orient(c, clockwise=False))


def punch_rect(g, x0, y0, x1, y1):
    """Cut an anticlockwise rectangular hole out of a filled shape."""
    g.contours.append(polygon([(x0, y0), (x0, y1), (x1, y1), (x1, y0)], clockwise=False))


# --------------------------------------------------------------------------
# shared face rings (full, gapped, scaled)

def face_ring_arc(g, a0, a1, cx=FX, cy=FY, scale=1.0, pen=None):
    """One arc of the standard squarish face ring (use multiple calls to leave
    clean gaps where hands, hearts or props overlap the face rim)."""
    rx, ry = RING_RX * scale, RING_RY * scale
    if pen is None:
        pen = (RING[0] * scale, RING[1] * scale)
    g.chain(sarc(cx, cy, rx, ry, FACE_N, a0, a1), pen=pen)


def face_ring_scaled(g, cx=FX, cy=FY, scale=1.0, pen=None):
    """A full squarish face ring, optionally shifted and scaled."""
    rx, ry = RING_RX * scale, RING_RY * scale
    if pen is None:
        pen = (RING[0] * scale, RING[1] * scale)
    g.chain(sarc(cx, cy, rx, ry, FACE_N, 0, 360), pen=pen, closed=True)


# --------------------------------------------------------------------------
# shared heart helper (matches emoji.py's heart silhouette)

def small_heart(g, cx, cy, scale=0.45, tilt=0.0):
    """A filled heart with emoji.py's proportions, centred at (cx, cy).
    At scale=1.0 the heart is 500 u wide and 650 u tall (same as U+2764)."""
    before = len(g.contours)
    # emoji.py heart: x 50..550 (mid 300), y -30..620 (mid 295)
    ox, oy = 300.0, 295.0

    def pt(x, y):
        return (cx + (x - ox) * scale, cy + (y - oy) * scale)

    bot = pt(300, -30)
    mid_y = cy + (430 - oy) * scale
    g.fill_chain(
        cubic(bot, pt(240, 70), pt(50, 230), pt(50, 430)),
        sarc(cx + (175 - ox) * scale, mid_y, 125 * scale, 190 * scale, 2.3, 180, 0),
        sarc(cx + (425 - ox) * scale, mid_y, 125 * scale, 190 * scale, 2.3, 180, 0),
        cubic(pt(550, 430), pt(550, 230), pt(360, 70), bot),
    )
    if tilt:
        g.rotate(tilt, cx, cy, since=before)


# --------------------------------------------------------------------------
# shared eyes

def dot_eye(g, cx, cy=EYE_Y, rx=58, ry=72):
    """A bold squarish-oval filled eye."""
    g.fill_chain(sarc(cx, cy, rx, ry, 2.6, 0, 360))


def dot_eyes(g, cy=EYE_Y, dx=EX, rx=58, ry=72, cx=FX):
    for s in (-1, 1):
        dot_eye(g, cx + s * dx, cy, rx, ry)


def wink_eye(g, cx, cy=EYE_Y, w=76, h=52, pen=FEAT):
    """A crisp left-pointing '<' wink on the right eye (reads clearly at 16 px)."""
    # Drawn as two overlapping strokes to avoid a corner in one chain.
    g.chain(line((cx + w, cy + h), (cx - w * 0.75, cy)), pen=pen)
    g.chain(line((cx - w * 0.75, cy), (cx + w, cy - h)), pen=pen)


def squint_eyes(g, cy=425, dx=EX, w=78, h=58, pen=(96, 68)):
    """Tightly shut '> <' eyes for squinting laughter."""
    # Left eye '>'
    lx = FX - dx
    g.chain(line((lx - w, cy + h), (lx + w * 0.8, cy)), pen=pen)
    g.chain(line((lx + w * 0.8, cy), (lx - w, cy - h)), pen=pen)
    # Right eye '<'
    rx = FX + dx
    g.chain(line((rx + w, cy + h), (rx - w * 0.8, cy)), pen=pen)
    g.chain(line((rx - w * 0.8, cy), (rx + w, cy - h)), pen=pen)


def wide_eye(g, cx, cy=405, rx=100, ry=105, px=0, py=0, pr=42, ring_pen=(68, 56)):
    """An outlined wide round eye with a filled pupil offset by (px, py)."""
    g.chain(sarc(cx, cy, rx, ry, 2.2, 0, 360), pen=ring_pen, closed=True)
    g.fill_chain(sarc(cx + px, cy + py, pr, pr, 2.0, 0, 360))


def pleading_eye(g, cx, cy=365, rx=104, ry=116):
    """A big filled glossy eye with a punched-out anticlockwise glint."""
    g.fill_chain(sarc(cx, cy, rx, ry, 2.3, 0, 360))
    punch_chain(g, sarc(cx - 34, cy + 40, 42, 42, 2.0, 0, 360))


# --------------------------------------------------------------------------
# shared mouths

def gentle_smile(g, cx=FX, cy=240, rx=175, ry=115, a0=200, a1=340, pen=(96, 68)):
    """An upward-curving smile arc."""
    g.chain(sarc(cx, cy, rx, ry, 2.1, a0, a1), pen=pen)


def flat_mouth(g, cx=FX, cy=145, hw=110, pen=(96, 70)):
    """A simple flat horizontal mouth."""
    g.chain(line((cx - hw, cy), (cx + hw, cy)), pen=pen)


def small_frown(g, cx=FX, cy=105, rx=95, ry=55, pen=(88, 66)):
    """A small downturned frown arc."""
    g.chain(sarc(cx, cy, rx, ry, 2.0, 155, 25), pen=pen)


def kiss_mouth(g, cx=FX + 35, cy=160, pen=(78, 58)):
    """A bold '3'-shaped puckered kiss mouth pointing right."""
    # Two stacked D-loops meeting at the centre pinch (drawn as two separate
    # chains so the central cusp is not a corner inside one stroke).
    g.chain(sarc(cx, cy + 50, 74, 48, 2.0, 115, -90), pen=pen)
    g.chain(sarc(cx, cy - 50, 74, 48, 2.0, 90, -115), pen=pen)


def cheek_blush(g, y=230, dx=215, rx=52, ry=32):
    """Small filled oval cheek blush marks."""
    for s in (-1, 1):
        g.fill_chain(sarc(FX + s * dx, y, rx, ry, 2.2, 0, 360))


# --------------------------------------------------------------------------
# shared mitten hands (same bold outlined/filled style as thumbs_up)

def open_mitten(g, cx, cy, sx=1.0, sy=1.0, tilt=0.0, pen=(76, 60)):
    """A simple bold outlined mitten hand: rounded palm rising into fingers,
    with a thumb sticking out to the right (mirror with sx=-1).
    Local coords: palm x -95..95, y -110..115; thumb reaches x +155, y +15."""
    before = len(g.contours)
    # Palm + fingers outline as a clean rounded rectangle
    w, h = 95 * abs(sx), 115 * abs(sy)
    g.stroke(rounded_rect_path(cx - w, cy - h, cx + w, cy + h, 56 * min(abs(sx), abs(sy)), 2.4),
             stem=pen[0], hair=pen[1])
    # Two short finger-dividing ticks near the top
    for fx in (-32, 32):
        x = cx + fx * sx
        g.chain(line((x, cy + h * 0.25), (x, cy + h)), pen=(pen[0] * 0.72, pen[1] * 0.72))
    # Thumb sticking out to the side (+sx)
    tx0 = cx + w * (1 if sx > 0 else -1)
    tx1 = cx + 165 * sx
    ty0 = cy - 35 * sy
    ty1 = cy + 48 * sy
    g.chain(line((tx0, ty0), (tx1, ty1)), pen=(pen[0] * 0.92, pen[1] * 0.85))
    if tilt:
        g.rotate(tilt, cx, cy, since=before)


# --------------------------------------------------------------------------
# 1. Pure expressive faces

@glyph('u1F642', 0x1F642, cells=2)            # 🙂 slightly smiling face
def slightly_smiling(g):
    face_ring(g)
    dot_eyes(g, cy=405, dx=155, rx=58, ry=72)
    gentle_smile(g, cy=250, rx=160, ry=85, a0=210, a1=330, pen=(92, 68))


@glyph('u1F60A', 0x1F60A, cells=2)            # 😊 smiling face with smiling eyes
def smiling_eyes(g):
    face_ring(g)
    laughing_eyes(g, y=410)
    gentle_smile(g, cy=245, rx=180, ry=115, a0=198, a1=342, pen=(96, 70))
    cheek_blush(g, y=275, dx=220, rx=44, ry=28)


@glyph('u1F609', 0x1F609, cells=2)            # 😉 winking face
def winking_face(g):
    face_ring(g)
    dot_eye(g, FX - EX, 415, rx=60, ry=74)
    wink_eye(g, FX + EX, 415, w=76, h=52, pen=(96, 70))
    gentle_smile(g, cy=245, rx=180, ry=115, a0=198, a1=342, pen=(96, 70))


@glyph('u1F601', 0x1F601, cells=2)            # 😁 beaming face with smiling eyes
def beaming_face(g):
    face_ring(g)
    laughing_eyes(g, y=435)
    # Wide open grin showing teeth: bold filled D with two clean anticlockwise
    # tooth-row cutouts separated by a crisp horizontal tooth line.
    top_y, bot_y, hw = 265, 20, 232
    g.fill_chain(line((FX - hw, top_y), (FX + hw, top_y)),
                 sarc(FX, top_y, hw, top_y - bot_y, 2.6, 0, -180))
    # Upper teeth strip (anticlockwise hole)
    punch_rect(g, FX - 182, 166, FX + 182, 224)
    # Lower teeth strip (anticlockwise rounded hole following the D bottom)
    punch_chain(g,
                line((FX - 168, 126), (FX + 168, 126)),
                sarc(FX, 126, 168, 66, 2.4, 0, -180))


@glyph('u1F606', 0x1F606, cells=2)            # 😆 grinning squinting face
def squinting_laughing(g):
    face_ring(g)
    squint_eyes(g, cy=425, dx=EX, w=78, h=58)
    laughing_mouth(g)


@glyph('u1F605', 0x1F605, cells=2)            # 😅 grinning face with sweat
def grinning_sweat(g):
    # Leave a clean gap at the upper-right temple for the sweat drop
    face_ring_arc(g, 52, 376)
    laughing_eyes(g, y=420)
    laughing_mouth(g)
    # Big sweat drop at top-right (reusing teardrop from emoji.py)
    teardrop(g, 1020, 475, 84, tilt=-12)


@glyph('u1F644', 0x1F644, cells=2)            # 🙄 face with rolling eyes
def rolling_eyes(g):
    face_ring(g)
    for s in (-1, 1):
        wide_eye(g, FX + s * 158, 415, rx=98, ry=104, px=0, py=44, pr=42)
    flat_mouth(g, cy=140, hw=108)


@glyph('u1F633', 0x1F633, cells=2)            # 😳 flushed face
def flushed_face(g):
    face_ring(g)
    # High surprised eyebrows
    for s in (-1, 1):
        g.chain(sarc(FX + s * 158, 495, 76, 44, 2.0, 160, 20), pen=(66, 52))
    # Wide staring eyes with small centred pupils
    for s in (-1, 1):
        wide_eye(g, FX + s * 158, 385, rx=96, ry=96, px=0, py=0, pr=38)
    # Prominent cheek blushes + small tight flat mouth
    cheek_blush(g, y=215, dx=200, rx=56, ry=36)
    flat_mouth(g, cy=130, hw=82, pen=(88, 66))


@glyph('u1F97A', 0x1F97A, cells=2)            # 🥺 pleading face
def pleading_face(g):
    face_ring(g)
    # Worried eyebrows angled up toward the centre
    g.chain(line((FX - 240, 495), (FX - 95, 545)), pen=(74, 58))
    g.chain(line((FX + 240, 495), (FX + 95, 545)), pen=(74, 58))
    # Big glossy filled eyes with punched-out white glints
    for s in (-1, 1):
        pleading_eye(g, FX + s * 155, 360)
    small_frown(g, cy=105, rx=92, ry=52)


# --------------------------------------------------------------------------
# 2. Heart faces & two hearts

@glyph('u1F60D', 0x1F60D, cells=2)            # 😍 smiling face with heart-eyes
def heart_eyes(g):
    face_ring(g)
    for s in (-1, 1):
        small_heart(g, FX + s * 158, 430, scale=0.40)
    laughing_mouth(g)


@glyph('u1F618', 0x1F618, cells=2)            # 😘 face blowing a kiss
def blowing_kiss(g):
    # Break the lower-right rim where the kiss heart floats out
    face_ring_arc(g, 355, 676)
    dot_eye(g, FX - EX, 420, rx=58, ry=72)
    wink_eye(g, FX + EX, 420, w=76, h=52, pen=(96, 70))
    kiss_mouth(g, cx=FX + 30, cy=165)
    small_heart(g, 995, 115, scale=0.52, tilt=-16)


@glyph('u1F970', 0x1F970, cells=2)            # 🥰 smiling face with hearts
def smiling_hearts(g):
    # Leave clean gaps around the three hearts at top-left, top-right, bottom-left
    face_ring_arc(g, 62, 118)     # top
    face_ring_arc(g, 166, 198)    # mid-left
    face_ring_arc(g, 248, 378)    # bottom and right
    laughing_eyes(g, y=410)
    gentle_smile(g, cy=240, rx=172, ry=108, a0=198, a1=342, pen=(96, 70))
    small_heart(g, 215, 575, scale=0.44, tilt=16)
    small_heart(g, 985, 560, scale=0.44, tilt=-16)
    small_heart(g, 215, 15, scale=0.44, tilt=14)


@glyph('u1F495', 0x1F495, cells=2)            # 💕 two hearts
def two_hearts(g):
    small_heart(g, 395, 195, scale=1.08, tilt=10)
    small_heart(g, 875, 480, scale=0.72, tilt=-12)


# --------------------------------------------------------------------------
# 3. Faces with hands or props

@glyph('u1F914', 0x1F914, cells=2)            # 🤔 thinking face
def thinking_face(g):
    # Break the bottom-left rim where the chin hand sits
    face_ring_arc(g, 286, 562)
    # Asymmetric eyebrows: left low/flat, right raised high
    g.chain(line((FX - 245, 505), (FX - 85, 495)), pen=(74, 58))
    g.chain(sarc(FX + 160, 490, 86, 58, 2.0, 165, 15), pen=(74, 58))
    # Eyes looking slightly up-left
    dot_eye(g, FX - 165, 405, rx=56, ry=68)
    dot_eye(g, FX + 150, 415, rx=56, ry=68)
    # Small sceptical slanted mouth
    g.chain(line((FX - 60, 175), (FX + 125, 200)), pen=(88, 66))
    # Thinking hand on chin: thumb pointing right along chin, index/fingers curled below
    g.stroke(rounded_rect_path(250, -195, 470, 55, 65, 2.6), stem=86, hair=66)
    # Index finger resting horizontally under chin (extending right)
    g.chain(line((455, 40), (655, 40)), pen=(86, 68))
    # Thumb angled up on left cheek
    g.chain(line((255, 40), (200, 175)), pen=(86, 66))


@glyph('u1F917', 0x1F917, cells=2)            # 🤗 hugging face
def hugging_face(g):
    # Face slightly raised so the two hugging hands sit cleanly at the bottom
    cy = 315
    # Leave gaps at bottom-left and bottom-right for the two hands
    face_ring_arc(g, 336, 564, cy=cy)          # top and upper sides
    face_ring_arc(g, 255, 285, cy=cy)          # chin between hands
    laughing_eyes(g, y=cy + 135)
    gentle_smile(g, cy=cy - 35, rx=165, ry=105, a0=200, a1=340, pen=(92, 68))
    # Two symmetrical open mitten hands in front, thumbs pointing inward
    open_mitten(g, 275, -15, sx=1.0, sy=0.95, tilt=-14, pen=(74, 58))
    open_mitten(g, 925, -15, sx=-1.0, sy=0.95, tilt=14, pen=(74, 58))


@glyph('u1F926', 0x1F926, cells=2)            # 🤦 person facepalming
def face_palm(g):
    # Standard face ring, broken cleanly on the right/bottom-right where the
    # hand and forearm sweep up across the forehead and right eye.
    face_ring_arc(g, 68, 295)
    # Visible left eye (squeezed shut / wincing) and lower-left grimace
    g.chain(line((FX - 230, 445), (FX - 110, 410)), pen=(84, 62))
    g.chain(line((FX - 230, 365), (FX - 110, 410)), pen=(84, 62))
    small_frown(g, cx=FX - 55, cy=115, rx=105, ry=52, pen=(88, 66))
    # Hand slapped diagonally across the upper-right face (outlined mitten)
    before = len(g.contours)
    # Forearm / wrist cuff entering from bottom-right (solid cuff like thumbs_up)
    g.fill(rounded_rect_path(815, -205, 975, 110, 28, 3.0))
    # Outlined palm + fingers reaching up across forehead/right eye
    g.stroke(rounded_rect_path(525, 165, 915, 575, 95, 2.6), stem=86, hair=66)
    # Bold finger dividers along the top of the hand
    for x in (650, 780):
        g.chain(line((x, 385), (x, 575)), pen=(74, 58))
    g.rotate(24, 780, 240, since=before)


@glyph('u1F937', 0x1F937, cells=2)            # 🤷 person shrugging
def shrugging(g):
    # Compact expressive face in the upper centre so both shrugged arms &
    # upturned hands fit boldly on either side: ¯\_(ツ)_/¯
    cy = 425
    face_ring_scaled(g, cx=FX, cy=cy, scale=0.66, pen=(94, 68))
    dot_eyes(g, cy=cy + 75, dx=95, rx=40, ry=50)
    # Wry tilted shrug mouth
    g.chain(line((FX - 78, cy - 82), (FX + 82, cy - 52)), pen=(78, 60))
    # Shoulders + raised bent arms + upturned flat mitten hands
    for s in (-1, 1):
        # Shoulder down-out to elbow
        g.chain(line((FX + s * 170, 155), (FX + s * 320, 45)), pen=(92, 72))
        # Forearm rising out to wrist
        g.chain(line((FX + s * 320, 45), (FX + s * 435, 245)), pen=(92, 72))
        # Flat upturned palm (bold horizontal hand + outward thumb flick)
        g.chain(line((FX + s * 340, 255), (FX + s * 540, 295)), pen=(92, 72))
        g.chain(line((FX + s * 375, 255), (FX + s * 325, 345)), pen=(76, 60))
    # Simple torso bridge under the chin
    g.chain(line((FX - 170, 155), (FX + 170, 155)), pen=(92, 72))
    # Small chest base
    g.chain(line((FX - 180, -140), (FX - 170, 155)), pen=(92, 72))
    g.chain(line((FX + 180, -140), (FX + 170, 155)), pen=(92, 72))


@glyph('u1F973', 0x1F973, cells=2)            # 🥳 partying face
def partying_face(g):
    # Slightly smaller face shifted down-left for the party hat and noisemaker
    cx, cy, sc = 535, 215, 0.84
    # Break top-left rim for party hat and right rim for noisemaker
    face_ring_arc(g, 165, 338, cx=cx, cy=cy, scale=sc)
    face_ring_arc(g, 10, 92, cx=cx, cy=cy, scale=sc)
    # Happy smiling eyes
    for s in (-1, 1):
        g.chain(sarc(cx + s * 130, cy + 105, 68, 56, 2.4, 180, 0), pen=(88, 64))
    # Party hat on upper-left of head (tilted anticlockwise)
    before = len(g.contours)
    hat_l, hat_r, hat_top = (225, 480), (570, 480), (398, 760)
    g.fill_chain(line(hat_l, hat_top), line(hat_top, hat_r), line(hat_r, hat_l))
    # Crisp stripe punched out of the hat so it reads festive, not a plain cone
    punch_chain(g,
                line((290, 565), (505, 565)),
                line((505, 565), (475, 625)),
                line((475, 625), (320, 625)),
                line((320, 625), (290, 565)))
    # Pom-pom on top of hat
    g.fill_chain(sarc(398, 770, 48, 48, 2.0, 0, 360))
    g.rotate(26, 415, 495, since=before)
    # Noisemaker / party horn extending right from the mouth
    mx, my = cx + 55, cy - 110
    g.fill_chain(sarc(mx, my, 46, 46, 2.2, 0, 360))
    g.fill_chain(
        line((mx + 20, my + 24), (1055, my + 95)),
        sarc(1055, my + 20, 55, 75, 2.2, 90, -90),
        line((1055, my - 55), (mx + 20, my - 24)),
        line((mx + 20, my - 24), (mx + 20, my + 24)),
    )
    # Punch a crisp band inside the horn
    punch_chain(g,
                line((795, my - 20), (865, my - 26)),
                line((865, my - 26), (865, my + 58)),
                line((865, my + 58), (795, my + 50)),
                line((795, my + 50), (795, my - 20)))
    # Two confetti dots around the horn/top-right
    g.fill_chain(sarc(960, 540, 44, 44, 3.0, 0, 360))
    g.fill_chain(sarc(1060, 385, 38, 38, 3.0, 0, 360))


# --------------------------------------------------------------------------
# 4. Hands (matching thumbs_up's solid-cuff + bold-outlined-hand language)

@glyph('u1F64F', 0x1F64F, cells=2)            # 🙏 folded hands
def folded_hands(g):
    # Two solid cuffs angled outward at the bottom (echoing thumbs_up's cuff)
    for s in (-1, 1):
        before = len(g.contours)
        x0 = FX + s * 225 - 75
        x1 = FX + s * 225 + 75
        g.fill(rounded_rect_path(x0, -210, x1, 45, 28, 3.0))
        g.rotate(s * 24, FX + s * 225, -80, since=before)
    # Two tall symmetrical outlined hands meeting at the vertical centre seam
    pen = (96, 72)
    # Central vertical seam shared by both pressed palms
    g.chain(line((FX, -25), (FX, 690)), pen=pen)
    # Left & right outer backs of the hands curving smoothly up to the steeple tip
    for s in (-1, 1):
        g.chain(
            cubic((FX + s * 240, 20), (FX + s * 205, 255),
                  (FX + s * 145, 530), (FX + s * 74, 650)),
            pen=pen,
        )
        # Bottom palm base joining wrist to centre seam
        g.chain(line((FX + s * 240, 20), (FX, -25)), pen=pen)
    # Generous rounded apex joining both fingertips (wide enough not to fold)
    g.chain(sarc(FX, 635, 78, 68, 2.0, 165, 15), pen=(86, 68))


@glyph('u1F44F', 0x1F44F, cells=2)            # 👏 clapping hands
def clapping_hands(g):
    # Two overlapping angled hands clapping together + 3 bold clap rays at top-left
    before = len(g.contours)
    # Back hand offset slightly up-left
    g.stroke(rounded_rect_path(345, 5, 735, 495, 95, 2.6), stem=86, hair=66)
    # Front hand slightly forward down-right
    g.stroke(rounded_rect_path(475, -135, 865, 365, 95, 2.6), stem=96, hair=70)
    # Finger divisions on front hand
    for y in (195, 75):
        g.chain(line((675, y), (865, y)), pen=(82, 62))
    # Front thumb sticking up from top edge of front hand
    g.chain(line((545, 365), (545, 535)),
            sarc(615, 535, 70, 75, 2.4, 180, 0),
            line((685, 535), (685, 365)), pen=(88, 66))
    # Back thumb peeking behind
    g.chain(line((415, 495), (415, 625)),
            sarc(475, 625, 60, 60, 2.2, 180, 0), pen=(78, 60))
    g.rotate(-32, 600, 240, since=before)
    # Three bold radial clap rays at top-left (the instant cue for clapping)
    g.chain(line((150, 565), (275, 520)), pen=(82, 64))
    g.chain(line((215, 725), (320, 615)), pen=(82, 64))
    g.chain(line((375, 755), (400, 635)), pen=(82, 64))


# --------------------------------------------------------------------------
# 5. Objects (🎉, 🔥, 🎂)

@glyph('u1F389', 0x1F389, cells=2)            # 🎉 party popper
def party_popper(g):
    # Diagonal cone from bottom-left (145, -155) to open mouth around (610, 310)
    tip = (145, -155)
    top_rim = (425, 415)
    bot_rim = (715, 125)
    g.fill_chain(
        line(tip, top_rim),
        cubic(top_rim, (540, 340), (640, 240), bot_rim),
        line(bot_rim, tip),
    )
    # Two bold anticlockwise festive stripes punched across the cone
    punch_chain(g,
                line((265, 80), (495, -15)),
                line((495, -15), (445, -55)),
                line((445, -55), (240, 30)),
                line((240, 30), (265, 80)))
    punch_chain(g,
                line((355, 265), (620, 125)),
                line((620, 125), (575, 75)),
                line((575, 75), (330, 210)),
                line((330, 210), (355, 265)))
    # Bursting curved streamers radiating up-right
    g.chain(cubic((580, 375), (645, 535), (780, 615), (865, 735)), pen=(78, 62))
    g.chain(cubic((680, 325), (835, 385), (915, 510), (1055, 555)), pen=(78, 62))
    g.chain(cubic((745, 235), (890, 250), (960, 175), (1075, 195)), pen=(74, 58))
    # Bold confetti squares/dots in the burst
    g.fill_chain(sarc(640, 675, 52, 52, 3.2, 0, 360))
    g.fill_chain(sarc(1015, 710, 54, 54, 3.2, 0, 360))
    g.fill_chain(sarc(1045, 365, 48, 48, 3.2, 0, 360))


@glyph('u1F525', 0x1F525, cells=2)            # 🔥 fire
def fire(g):
    # Bold sculptural filled flame with a hollow inner teardrop flame punched out
    bot = (600, -160)
    g.fill_chain(
        # Left base curving up to a secondary left flame lick
        cubic(bot, (310, -160), (215, 30), (235, 250)),
        cubic((235, 250), (250, 365), (300, 445), (345, 500)),
        # Dip inward from left lick, then sweep up to the main tall flame tip
        cubic((345, 500), (355, 420), (400, 375), (435, 405)),
        cubic((435, 405), (455, 545), (520, 665), (615, 755)),
        # Down right side of main flame with a lively right-hand lick
        cubic((615, 755), (675, 615), (710, 505), (745, 420)),
        cubic((745, 420), (795, 465), (840, 515), (860, 555)),
        cubic((860, 555), (950, 425), (975, 260), (955, 115)),
        cubic((955, 115), (930, -90), (805, -160), bot),
    )
    # Hollow inner flame punched out (anticlockwise teardrop)
    itip = (595, 365)
    ibot = (600, -40)
    punch_chain(
        g,
        cubic(ibot, (465, -40), (445, 90), (470, 185)),
        cubic((470, 185), (495, 270), (555, 325), itip),
        cubic(itip, (645, 315), (715, 255), (735, 165)),
        cubic((735, 165), (755, 65), (725, -40), ibot),
    )


@glyph('u1F382', 0x1F382, cells=2)            # 🎂 birthday cake
def birthday_cake(g):
    # Platter base line
    g.chain(line((125, -145), (1075, -145)), pen=(88, 72))
    # Cake body: bold outlined box sitting on the platter (r=72 avoids inner fold)
    g.stroke(rounded_rect_path(200, -110, 1000, 315, 72, 2.4), stem=96, hair=70)
    # Wavy frosting drip line across the upper body (three separate scallop arcs
    # so the meeting cusps are not corners inside one chain)
    for cx in (334, 600, 866):
        g.chain(sarc(cx, 215, 133, 74, 2.0, 185, 355), pen=(74, 58))
    # Three upright candles with teardrop flames
    for cx in (380, 600, 820):
        g.chain(line((cx, 330), (cx, 515)), pen=(82, 64))
        teardrop(g, cx, 605, 48)
