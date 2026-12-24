"""Box drawing (U+2500..U+257F) and block elements (U+2580..U+259F),
generated rather than drawn.

Box drawing glyphs are built from their Unicode names: "BOX DRAWINGS DOWN
SINGLE AND HORIZONTAL DOUBLE" names each arm (up, down, left, right) and its
weight (light, heavy, double). Arms are rectangles reaching the cell edges
(x 0..600, y -250..800), so neighbouring cells join without seams; where arms
meet, one rule decides how far each reaches back into the centre so that
corners are square and double lines interlace properly (each rail of a
double line stops at the near rail of a crossing double line, and runs
through a crossing single line). Dashed lines, arcs and diagonals are drawn
separately below.

Shades tile across cells on a 150-unit grid (600 = 4 x 150 wide,
1050 = 7 x 150 tall), so ░▒▓ make an even texture over any area.
"""

import unicodedata

from . import glyph
from ..geom import line, sarc
from ..params import M, PEN, BOX_MID

CX, CY = 300.0, float(BOX_MID)
X0, X1 = 0.0, float(M['advance'])
Y0, Y1 = float(M['descent']), float(M['ascent'])
LIGHT = PEN['box_light'][0]
HEAVY = PEN['box_heavy'][0]
RAIL = PEN['box_double'][0]
D = 70.0                     # centre line to each rail of a double line

DIRS = ('up', 'down', 'left', 'right')
OPP = {'up': 'down', 'down': 'up', 'left': 'right', 'right': 'left'}
PERP = {'left': ('up', 'down'), 'right': ('up', 'down'),
        'up': ('right', 'left'), 'down': ('right', 'left')}
WIDTH = {'l': LIGHT, 'h': HEAVY}


def parse_box_name(name):
    """'BOX DRAWINGS UP HEAVY AND DOWN HORIZONTAL LIGHT' -> {'up': 'h', ...}.
    Returns None for names this generator does not handle."""
    words = name.split()
    if words[:2] != ['BOX', 'DRAWINGS']:
        return None
    words = words[2:]
    if any(w in ('DASH', 'ARC', 'DIAGONAL', 'QUADRUPLE', 'TRIPLE', 'DOUBLE-DASH') for w in words):
        return None
    weights = {'LIGHT': 'l', 'SINGLE': 'l', 'HEAVY': 'h', 'DOUBLE': 'd'}
    dirmap = {'UP': ['up'], 'DOWN': ['down'], 'LEFT': ['left'], 'RIGHT': ['right'],
              'VERTICAL': ['up', 'down'], 'HORIZONTAL': ['left', 'right']}
    arms, pending, lead = {}, [], None
    for w in words:
        if w in weights:
            if pending:
                for d_ in pending:
                    arms[d_] = weights[w]
                pending = []
            else:
                lead = weights[w]
        elif w in dirmap:
            pending += dirmap[w]
        elif w == 'AND':
            continue
        else:
            return None
    for d_ in pending:
        if lead is None:
            return None
        arms[d_] = lead
    return arms or None


def _rect_along(g, direction, start, half, offset=0.0):
    """A bar along `direction` from `start` (distance from the centre, may
    be negative) to the cell edge, `half` its half-thickness, shifted
    sideways by `offset` (rails of double lines)."""
    if direction == 'right':
        g.rect(CX + start, CY + offset - half, X1, CY + offset + half)
    elif direction == 'left':
        g.rect(X0, CY + offset - half, CX - start, CY + offset + half)
    elif direction == 'up':
        g.rect(CX + offset - half, CY + start, CX + offset + half, Y1)
    else:
        g.rect(CX + offset - half, Y0, CX + offset + half, CY - start)


def _extent(style):
    """How far a perpendicular arm of this style reaches out from the centre line."""
    return D + RAIL / 2 if style == 'd' else WIDTH[style] / 2


def draw_box(g, arms):
    for a, style in arms.items():
        opp = arms.get(OPP[a])
        p_pos, p_neg = (arms.get(p) for p in PERP[a])   # sides +offset and -offset
        perps = [s for s in (p_pos, p_neg) if s]
        if style in ('l', 'h'):
            half = WIDTH[style] / 2
            if opp:
                start = 0.0
                if perps:          # cover a crossing line fully
                    start = -max(_extent(s) for s in perps) if opp != style else 0.0
                if 'd' in (p_pos, p_neg) and p_pos == p_neg:
                    start = 0.0    # through a double crossing: rails stay on top
            elif p_pos == 'd' and p_neg == 'd':
                start = D          # tee onto a continuous double line: meet its near rail
            elif perps:
                start = -max(_extent(s) for s in perps)
            else:
                start = 0.0        # a half line
            _rect_along(g, a, start, half)
        else:                      # double: two rails
            for side, p_this, p_other in ((+1, p_pos, p_neg), (-1, p_neg, p_pos)):
                if p_this == 'd':
                    start = D                   # stop at the crossing double's near rail
                elif opp:
                    start = 0.0                 # run through to the opposite arm
                elif p_this in ('l', 'h'):
                    start = -WIDTH[p_this] / 2  # rails end on a single line
                elif p_other == 'd':
                    start = -(D + RAIL / 2)     # the outer rail of a double corner
                elif p_other in ('l', 'h'):
                    start = -WIDTH[p_other] / 2
                else:
                    start = 0.0
                _rect_along(g, a, start, RAIL / 2, side * D)


def _register_boxes():
    for cp in range(0x2500, 0x2580):
        name = unicodedata.name(chr(cp), '')
        arms = parse_box_name(name)
        if not arms:
            continue

        def fn(g, arms=arms):
            draw_box(g, arms)
        glyph('uni%04X' % cp, cp)(fn)


_register_boxes()


# dashed lines: 2, 3 or 4 dashes per cell, light and heavy
def _dashes(g, horizontal, n, w):
    span = (X1 - X0) if horizontal else (Y1 - Y0)
    pitch = span / n
    gap = min(90.0, pitch * 0.4)
    for i in range(n):
        a = i * pitch + gap / 2
        b = (i + 1) * pitch - gap / 2
        if horizontal:
            g.rect(X0 + a, CY - w / 2, X0 + b, CY + w / 2)
        else:
            g.rect(CX - w / 2, Y0 + a, CX + w / 2, Y0 + b)


for cp, (hor, n, w) in {
        0x2504: (True, 3, LIGHT), 0x2505: (True, 3, HEAVY),
        0x2506: (False, 3, LIGHT), 0x2507: (False, 3, HEAVY),
        0x2508: (True, 4, LIGHT), 0x2509: (True, 4, HEAVY),
        0x250A: (False, 4, LIGHT), 0x250B: (False, 4, HEAVY),
        0x254C: (True, 2, LIGHT), 0x254D: (True, 2, HEAVY),
        0x254E: (False, 2, LIGHT), 0x254F: (False, 2, HEAVY)}.items():
    glyph('uni%04X' % cp, cp)(lambda g, hor=hor, n=n, w=w: _dashes(g, hor, n, w))


# rounded corners: a quarter arc of radius R joining two arms
R = 150.0


def _arc_corner(g, hdir, vdir):
    sx = 1 if hdir == 'right' else -1
    sy = 1 if vdir == 'up' else -1
    pen = PEN['box_light']
    # horizontal arm from the cell edge to the arc, the arc, then the vertical arm
    hx_edge = X1 if sx > 0 else X0
    vy_edge = Y1 if sy > 0 else Y0
    cx_, cy_ = CX + sx * R, CY + sy * R
    a0 = 270 if sy > 0 else 90          # angle of the arc's horizontal end, seen from its centre
    a1 = 180 if sx > 0 else 0
    g.chain(line((hx_edge, CY), (cx_, CY)),
            sarc(cx_, cy_, R, R, 2.0, a0, _toward(a0, a1)),
            line((CX, cy_), (CX, vy_edge)), pen=pen)


def _toward(a0, a1):
    """The end angle reached from a0 by a quarter turn towards a1."""
    for cand in (a1, a1 + 360, a1 - 360):
        if abs(cand - a0) == 90:
            return cand
    raise ValueError((a0, a1))


for cp, (h, v) in {0x256D: ('right', 'down'), 0x256E: ('left', 'down'),
                   0x256F: ('left', 'up'), 0x2570: ('right', 'up')}.items():
    glyph('uni%04X' % cp, cp)(lambda g, h=h, v=v: _arc_corner(g, h, v))


# diagonals: corner to corner of the cell (they join diagonally into neighbours)
def _diag(g, rising):
    w = LIGHT
    if rising:
        g.chain(line((X0, Y0), (X1, Y1)), pen=(w * 1.1, w * 1.1), caps=('square', 'square'))
    else:
        g.chain(line((X0, Y1), (X1, Y0)), pen=(w * 1.1, w * 1.1), caps=('square', 'square'))


glyph('uni2571', 0x2571)(lambda g: _diag(g, True))
glyph('uni2572', 0x2572)(lambda g: _diag(g, False))
glyph('uni2573', 0x2573)(lambda g: (_diag(g, True), _diag(g, False)))


# --------------------------------------------------------------------------
# block elements U+2580..U+259F

H = Y1 - Y0
W = X1 - X0


def _frac_block(g, x0, y0, x1, y1):
    g.rect(X0 + x0 * W, Y0 + y0 * H, X0 + x1 * W, Y0 + y1 * H)


BLOCKS = {
    0x2580: [(0, .5, 1, 1)],                   # ▀ upper half
    0x2588: [(0, 0, 1, 1)],                    # █ full
    0x258C: [(0, 0, .5, 1)],                   # ▌ left half
    0x2590: [(.5, 0, 1, 1)],                   # ▐ right half
    0x2594: [(0, 7 / 8, 1, 1)],                # ▔ upper eighth
    0x2595: [(7 / 8, 0, 1, 1)],                # ▕ right eighth
    0x2596: [(0, 0, .5, .5)],                  # ▖ quadrants
    0x2597: [(.5, 0, 1, .5)],
    0x2598: [(0, .5, .5, 1)],
    0x2599: [(0, .5, .5, 1), (0, 0, 1, .5)],
    0x259A: [(0, .5, .5, 1), (.5, 0, 1, .5)],
    0x259B: [(0, .5, 1, 1), (0, 0, .5, .5)],
    0x259C: [(0, .5, 1, 1), (.5, 0, 1, .5)],
    0x259D: [(.5, .5, 1, 1)],
    0x259E: [(.5, .5, 1, 1), (0, 0, .5, .5)],
    0x259F: [(.5, .5, 1, 1), (0, 0, 1, .5)],
}
for k in range(1, 8):                          # ▁..▇ lower eighths, ▉..▏ left eighths
    BLOCKS[0x2580 + k] = [(0, 0, 1, k / 8)]
    BLOCKS[0x2588 + k] = [(0, 0, (8 - k) / 8, 1)]

for cp, rects in BLOCKS.items():
    glyph('uni%04X' % cp, cp)(lambda g, rects=rects: [_frac_block(g, *r) for r in rects])


TILE = 150.0          # 600 = 4 tiles, 1050 = 7 tiles: shades tile across cells
DOT = 75.0


def _shade(g, level):
    """░ (1) a quarter, ▒ (2) a half (checkerboard), ▓ (3) three quarters."""
    from ..geom import polygon
    nx, ny = int(W // TILE), int(round(H / TILE))
    if level == 3:
        g.rect(X0, Y0, X1, Y1)                         # full, then punch holes
    for i in range(nx):
        for j in range(ny):
            x, y = X0 + i * TILE, Y0 + j * TILE
            squares = []
            if level in (1, 3):
                squares = [(x, y)]
            elif level == 2:
                squares = [(x, y), (x + DOT, y + DOT)]
            for (sx, sy) in squares:
                pts = [(sx, sy), (sx, sy + DOT), (sx + DOT, sy + DOT), (sx + DOT, sy)]
                g.contours.append(polygon(pts, clockwise=(level != 3)))


glyph('uni2591', 0x2591)(lambda g: _shade(g, 1))
glyph('uni2592', 0x2592)(lambda g: _shade(g, 2))
glyph('uni2593', 0x2593)(lambda g: _shade(g, 3))


# CP437's ■ U+25A0: a square on the lowercase midline, as wide as a stem-bounded letter
@glyph('uni25A0', 0x25A0)
def black_square(g):
    g.rect(150, 270 - 150, 450, 270 + 150)
