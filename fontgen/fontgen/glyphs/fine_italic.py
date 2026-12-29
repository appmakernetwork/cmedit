"""CMeDit Fine Italic: true humanist italic letterforms layered over 'fine'.

The uniform italic slant (9.5 deg) and gentle optical condensation (0.96x)
are applied after glyph assembly so every accented letter keeps its mark
centred on the italic axis. This module supplies the signature cursive
skeletons that distinguish a real italic from a mechanical oblique:
  - single-storey cursive 'a' with gentle italic foot flare
  - descending cursive 'f' balancing upper and lower hooks
  - gentle italic exit curl on 'dotlessi' (and therefore 'i', accented i)
  - flowing curved right strokes on 'v', 'w', 'y'
"""

from . import glyph
from ..geom import line, cubic, sarc
from ..fine import (SQ, SW, HW, OS, LS, RS, XT, XB, XH, ASC, DSC, MIDY)
from .fine_lower import bowl_right, BOWL_L, DIAG

V = 'fine_italic'


def _smooth_cubic(p0, c1, c2, p3, stub=0.08):
    """A cubic with tiny collinear straight tips at both ends so caps=('h','h')
    always trims cleanly on straight segments with 0.0 deg tangent break."""
    a = (p0[0] + (c1[0] - p0[0]) * stub, p0[1] + (c1[1] - p0[1]) * stub)
    b = (p3[0] + (c2[0] - p3[0]) * stub, p3[1] + (c2[1] - p3[1]) * stub)
    return [line(p0, a), cubic(a, c1, c2, b), line(b, p3)]


@glyph('a', ord('a'), variant=V)
def a(g):
    # True single-storey humanist italic 'a': generous oval bowl on the left
    # meeting a right stem that sweeps gently outward at the baseline.
    g.chain(*bowl_right(top=XT, bot=XB, stem=RS, left=BOWL_L, join=76))
    g.chain(line((RS, XH), (RS, 220)),
            cubic((RS, 220), (RS, 110), (RS + 16, 62), (RS + 46, XB)),
            caps=('butt', 'butt'))


@glyph('f', ord('f'), variant=V)
def f(g):
    # True descending italic 'f': balanced upper arch and descending lower
    # hook below the baseline so italic prose flows unmistakably.
    x = 264
    top = ASC + OS - HW
    bot = DSC - OS + HW
    g.chain(line((x + 178, top), (x + 132, top)),
            sarc(x + 132, 592, 132, top - 592, SQ, 90, 180),
            line((x, 592), (x, -36)),
            sarc(x - 122, -36, 122, -36 - bot, SQ, 360, 270),
            line((x - 122, bot), (x - 166, bot)))
    g.chain(line((96, XH - HW), (446, XH - HW)))


@glyph('dotlessi', 0x0131, variant=V)
def dotlessi(g):
    # Stem centred at x = 300 (matches i's dot and accented i marks)
    # with a light cursive exit sweep at the baseline.
    x = 300
    g.chain(line((x, XH), (x, 220)),
            cubic((x, 220), (x, 110), (x + 18, 62), (x + 50, XB)),
            caps=('butt', 'butt'))


@glyph('v', ord('v'), variant=V)
def v(g):
    # Straight left entry stroke meeting a subtly curved italic right stroke.
    g.chain(line((82, XH), (288, 0)), pen=DIAG, caps=('h', 'h'))
    g.chain(*_smooth_cubic((288, 0), (398, 178), (476, 356), (514, XH)),
            pen=DIAG, caps=('h', 'h'))


@glyph('w', ord('w'), variant=V)
def w(g):
    # Flowing italic 'w' with gently curved rising strokes.
    g.chain(line((0, XH), (154, 0)), pen='dense', caps=('h', 'h'))
    g.chain(*_smooth_cubic((154, 0), (220, 156), (272, 316), (304, 480)),
            pen='dense', caps=('h', 'h'))
    g.chain(line((304, 480), (434, 0)), pen='dense', caps=('h', 'h'))
    g.chain(*_smooth_cubic((434, 0), (508, 174), (566, 356), (602, XH)),
            pen='dense', caps=('h', 'h'))


@glyph('y', ord('y'), variant=V)
def y(g):
    # Flowing italic 'y': left stroke into a gently sweeping descender curve.
    p0, c1, c2, mid = (516, XH), (448, 326), (336, 98), (242, -96)
    a = (p0[0] + (c1[0] - p0[0]) * 0.08, p0[1] + (c1[1] - p0[1]) * 0.08)
    # the left stroke ends on the right one's centre line at the baseline
    # (as upright y's does): ending short of it left a ledge on the left
    curve = cubic(a, c1, c2, mid).piece
    lo, hi = 0.0, 1.0
    for _ in range(40):
        t = (lo + hi) / 2
        lo, hi = (t, hi) if curve.pt(t)[1] > 0 else (lo, t)
    g.chain(line((84, XH), (curve.pt(lo)[0], 0)), pen=DIAG, caps=('h', 'h'))
    # Tangent at mid from (c2 -> mid) is (-94, -194); keep second handle collinear
    c3 = (mid[0] - 34.0, mid[1] - 70.2)
    g.chain(line(p0, a),
            cubic(a, c1, c2, mid),
            cubic(mid, c3, (168, DSC + HW), (118, DSC + HW)),
            pen=DIAG, caps=('h', 'butt'))
