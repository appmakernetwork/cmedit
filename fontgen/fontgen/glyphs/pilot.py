"""The pilot glyphs.

Round 1 transcribed docs/design-brief.md section 3 (Gemini 4 Neon). Round 2
(owner: "more DOS-like, sans serif except the narrow letters") moves to the
heavier 120/68 pen and squarer bowls, drops the lowercase slabs and widens
the letters to the 60..540 zone; coordinates are now derived from params so
a later retune carries through. Stroke labels S1.. still follow the brief.
"""

from . import glyph
from ..geom import line, cubic, sarc
from ..params import SQ_LOWER as NL, SQ_CAPS as NC, SQ_DIGIT as ND, BOX_MID as MID
from ..params import M, PEN
from .common import SW, HW, LO, RO, LS, RS, OS, XT, XB, CT, CB, MIDY, right_bowl, n_arch

# Round 3 applies Neon's round-2 review (docs/review-r2.md) to a e g m n 0 Q @ { }.


@glyph('a', ord('a'))
def a(g):
    bh = PEN['bowl'][1] / 2
    # S3 (reversed) + S2 + S1: a flatter hood, shoulder, right stem
    g.chain(cubic((300, XT), (195, XT), (130, XT - 6), (92, XT - 22)).rev(),
            sarc(300, 365, RS - 300, XT - 365, NL, 90, 0),
            line((RS, 365), (RS, 0)))
    # S4 + S5 + S6: a lower roof opens the upper counter; a rounder, wider
    # bowl clears its inner corner
    roof = 264
    bot = -OS + bh
    cy = (roof + bot) / 2
    g.chain(line((RS, roof), (255, roof)),
            sarc(255, cy, 255 - LS, roof - cy, 3.2, 90, 270),
            cubic((255, bot), (365, bot), (440, bot + 22), (RS, bot + 82)).w(1.0, 0.72, 0.55, 1.0),
            pen='bowl')


@glyph('e', ord('e'))
def e(g):
    mid = 262
    g.chain(sarc(300, mid, RS - 300, XT - mid, NL, 0, 180),       # S1 upper bowl
            sarc(300, mid, RS - 300, mid - XB, NL, 180, 312))     # S2: stops earlier, wider mouth
    g.chain(line((LS, mid), (RO, mid)), pen=PEN['bowl'])          # S3 crossbar


@glyph('g', ord('g'))
def g_(g):
    dcy = -52
    dry = dcy - (M['descender'] - 8 + HW)    # hook overshoots the descender by 8
    # S1 + S5: right stem into an opener descender hook
    g.chain(line((RS, M['xheight']), (RS, dcy)),
            sarc(300, dcy, RS - 300, dry, 3.2, 360, 232))
    g.chain(*right_bowl())                   # S3 (reversed) + S2 + S4


@glyph('m', ord('m'))
def m(g):
    sw = PEN['dense'][0] / 2
    hw = PEN['dense'][1] / 2
    top = M['xheight'] + OS - hw
    l, c, r = 44 + sw, 300, 556 - sw          # m alone takes the wide zone 44..556
    g.chain(line((l, M['xheight']), (l, 0)), pen='dense')                 # S1
    for x0, x1 in ((l, c), (c, r)):                                        # S4+S5+S2, S6+S7+S3
        mid = (x0 + x1) / 2
        g.chain(cubic((x0, 410), (x0 + 16, 484), (x0 + 65, top), (mid + 8, top)).w(0.72, 1.0, 0.0, 0.45),
                sarc(mid + 8, 370, x1 - (mid + 8), top - 370, 3.2, 90, 0),
                line((x1, 370), (x1, 0)), pen='dense')


@glyph('n', ord('n'))
def n(g):
    g.chain(line((LS, M['xheight']), (LS, 0)))                             # S1
    g.chain(*n_arch())                                                     # S3+S4+S2


@glyph('zero', ord('0'))
def zero(g):
    rx = 222 - SW                                  # narrower than O: outer 78..522
    g.chain(sarc(300, 350, rx, (CT - CB) / 2, ND, 0, 360), closed=True)   # S1
    g.chain(line((152, 180), (448, 520)), pen='hair')                     # S2 slash


@glyph('O', ord('O'))
def O(g):
    g.chain(sarc(300, 350, RS - 300, (CT - CB) / 2, NC, 0, 360), closed=True)


@glyph('Q', ord('Q'))
def Q(g):
    g.chain(sarc(300, 350, RS - 300, (CT - CB) / 2, NC, 0, 360), closed=True)
    g.chain(line((310, 195), (492, -110)), pen=(86, 60), caps=("butt", "h"))   # straight DOS tail, inside the cell


@glyph('at', ord('@'))
def at(g):
    sw, hw = PEN['micro'][0] / 2, PEN['micro'][1] / 2
    ox = 264 - sw                             # outer spiral: outer edge x 36..564
    oy = (M['cap'] + 60 - 2 * hw) / 2
    ocy = M['cap'] - hw - oy
    ir = 387                                  # inner a's stem
    # S4 + S3 + S1 + S2: inner stem, U-turn, outer right stem, outer spiral
    g.chain(line((ir, 495), (ir, 240)),
            sarc((ir + 300 + ox) / 2, 240, (300 + ox - ir) / 2, 86, 2.5, 180, 360),
            line((300 + ox, 240), (300 + ox, ocy)),
            sarc(300, ocy, ox, oy, 3.4, 0, 298), pen='micro')
    # S6 (reversed) + S5 + S7: the inner bowl, thinned into the stem
    g.chain(cubic((302, 474), (348, 474), (376, 456), (ir, 418)).w(1.0, 0.78, 0.5, 1.0).rev(),
            sarc(302, 330, 85, 144, 3.0, 90, 270),
            cubic((302, 186), (348, 186), (376, 204), (ir, 240)).w(1.0, 0.78, 0.5, 1.0), pen='micro')


# braces centred on the box-drawing midline (275), tapering into the beak
BRACE_TOP = [line((460, 671), (430, 671)),                         # S1
             sarc(430, 545, 130, 126, 3.0, 90, 180),               # S2
             line((300, 545), (300, 401)),                         # S3
             sarc(170, 401, 130, 126, 3.0, 0, -90).w(1.0, 0.8, 0.5, 1.0),   # S4
             line((170, 275), (140, 275)).w(0.8, 0.8)]             # S5 to the beak
BRACE_BOTTOM = [line((140, 275), (170, 275)).w(0.8, 0.8),          # S5 back from the beak
                sarc(170, 149, 130, 126, 3.0, 90, 0).w(0.8, 1.0, 0.0, 0.5),  # S6
                line((300, 149), (300, 5)),                        # S7
                sarc(430, 5, 130, 126, 3.0, 180, 270),             # S8
                line((430, -121), (460, -121))]                    # S9


@glyph('braceleft', ord('{'))
def braceleft(g):
    g.chain(*BRACE_TOP, pen='brace')
    g.chain(*BRACE_BOTTOM, pen='brace')


@glyph('braceright', ord('}'))
def braceright(g):
    g.chain(*[s.mx() for s in BRACE_TOP], pen='brace')
    g.chain(*[s.mx() for s in BRACE_BOTTOM], pen='brace')

# box drawing moved to boxes.py (generated from the Unicode names)
