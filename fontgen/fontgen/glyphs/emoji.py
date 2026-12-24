"""The five most used emoji (Unicode Consortium emoji frequency, 2021:
😂 ❤️ 🤣 👍 😭), drawn monochrome with the font's own pens, in the spirit of
CP437's ☺ and ♥ rather than colour emoji.

Widths follow the editor's Width table (Cmedit.Width): 😂 🤣 👍 😭 have
Emoji_Presentation and take two cells (advance 1200); ❤ U+2764 is one cell
by default (two only with U+FE0F), so the heart is a one-cell glyph, shared
with CP437's ♥ U+2665.

Faces sit in the box x 210..990, y -110..670 (centre 600, 280): wide enough
to read at 12 px, with room beside them for tears.
"""

from . import glyph
from ..geom import line, cubic, sarc, rounded_rect_path, Path

FX, FY = 600, 280            # face centre
RING = (120, 80)             # face outline pen: a little heavier than text horizontals
FEAT = (104, 74)             # eyes and other features
FACE_N = 3.0                 # squarish, DOS-like face


def face_ring(g):
    rx, ry = 390 - RING[0] / 2, 390 - RING[1] / 2
    g.chain(sarc(FX, FY, rx, ry, FACE_N, 0, 360), pen=RING, closed=True)


def laughing_eyes(g, y=420):
    for cx in (FX - 160, FX + 160):            # ^ ^ : eyes squeezed shut with laughter
        g.chain(sarc(cx, y, 82, 70, 2.4, 180, 0), pen=FEAT)


def laughing_mouth(g):
    # a wide open D: flat top, deep round bottom (filled)
    g.fill_chain(line((FX - 230, 250), (FX + 230, 250)),
                 sarc(FX, 250, 230, 230, 2.6, 0, -180))


def teardrop(g, cx, cy, r, tilt=0.0):
    """A filled drop, round at the bottom with its point r*2.3 above the centre,
    optionally tilted (degrees, anticlockwise)."""
    before = len(g.contours)
    tip = (cx, cy + 2.3 * r)
    g.fill_chain(sarc(cx, cy, r, r, 2.0, 0, -180),
                 cubic((cx - r, cy), (cx - r, cy + 0.9 * r), (cx - 0.25 * r, cy + 1.6 * r), tip),
                 cubic(tip, (cx + 0.25 * r, cy + 1.6 * r), (cx + r, cy + 0.9 * r), (cx + r, cy)))
    if tilt:
        g.rotate(tilt, cx, cy, since=before)


def joy_face(g):
    face_ring(g)
    laughing_eyes(g)
    laughing_mouth(g)
    # big tears flung out from the eye corners: the point aims at the eye
    teardrop(g, 125, 215, 78, tilt=-48)
    teardrop(g, 1075, 215, 78, tilt=48)


@glyph('u1F602', 0x1F602, cells=2)            # 😂 face with tears of joy
def face_tears_of_joy(g):
    joy_face(g)


@glyph('u1F923', 0x1F923, cells=2)            # 🤣 rolling on the floor laughing
def rolling_laughing(g):
    joy_face(g)
    g.rotate(-28, FX, FY)                      # the same face, rolled over


@glyph('u1F62D', 0x1F62D, cells=2)            # 😭 loudly crying face
def loudly_crying(g):
    face_ring(g)
    for cx in (FX - 160, FX + 160):
        g.chain(sarc(cx, 470, 86, 56, 2.4, 180, 360), pen=FEAT)       # shut eyes, turned down
        # a stream of tears from each eye to below the chin (an outlined channel)
        g.stroke(rounded_rect_path(cx - 62, -230, cx + 62, 420, 50, 2.6), stem=56, hair=48)
    # the wailing mouth: wide open, a squared oval
    g.fill_chain(sarc(FX, 175, 120, 95, 2.8, 0, 360))


@glyph('u1F44D', 0x1F44D, cells=2)            # 👍 thumbs up
def thumbs_up(g):
    # the cuff
    g.fill(rounded_rect_path(130, -150, 300, 360, 30, 3.0))
    # the fist, its fingers to the right
    g.stroke(rounded_rect_path(360, -150, 1040, 360, 110, 3.0), stem=104, hair=74)
    for y in (232, 106, -20):
        g.chain(line((780, y), (1040, y)), pen=(96, 64))
    g.chain(line((780, -150), (780, 360)), pen=(96, 64), caps=('butt', 'butt'))
    # the thumb, rising from the fist's top edge
    g.chain(line((450, 360), (450, 610)),
            sarc(560, 610, 110, 130, 2.6, 180, 0),
            line((670, 610), (670, 360)), pen=(104, 74))


@glyph('heart', 0x2764, 0x2665)               # ❤ heavy black heart, ♥ CP437's heart suit
def heart(g):
    bot, dip, mid = (300, -30), (300, 440), 430
    g.fill_chain(cubic(bot, (240, 70), (50, 230), (50, mid)),
                 sarc(175, mid, 125, 190, 2.3, 180, 0),
                 sarc(425, mid, 125, 190, 2.3, 180, 0),
                 cubic((550, mid), (550, 230), (360, 70), bot))
