"""CMeDit Mono Italic: true coding-italic letterforms layered over Mono.

Uniform 10 deg slant (centred at y = xheight/2) is applied after assembly
so every glyph stays balanced inside the 600-unit monospace cell and all
accented characters align on the italic axis. This module supplies the
signature coding-italic skeletons:
  - single-storey cursive 'a' with subtle italic exit curve
  - descending cursive 'f' with balanced upper and lower hooks
  - flowing tail 'l' without the boxy symmetric baseline slab
"""

from . import glyph
from ..geom import line, cubic, sarc
from ..params import SQ_LOWER as NL, M, PEN
from .common import HW, LS, RS, XT, XB, XH, ASC, DSC, MIDY

V = 'mono_italic'


@glyph('a', ord('a'), variant=V)
def a(g):
    # Single-storey coding-italic 'a' kept comfortably inside the 600 u cell.
    sx = RS - 20
    g.chain(cubic((288, XT), (382, XT), (sx - 28, XT - 14), (sx, XT - 68)).w(1.0, 0.72, 0.55, 1.0).rev(),
            sarc(288, MIDY, 288 - LS, XT - MIDY, NL, 90, 270),
            cubic((288, XB), (382, XB), (sx - 28, XB + 14), (sx, XB + 68)).w(1.0, 0.72, 0.55, 1.0))
    # Right stem sweeping gently outward into a clean italic foot
    g.chain(line((sx, XH), (sx, 180)),
            cubic((sx, 180), (sx, 96), (sx + 14, 52), (sx + 46, XB)),
            caps=('butt', 'butt'))


@glyph('f', ord('f'), variant=V)
def f(g):
    # Descending coding-italic 'f': balanced upper arch and lower hook.
    x = 282
    top = ASC + M['overshoot'] - HW
    bot = DSC + HW
    g.chain(line((x + 178, top), (x + 132, top)),
            sarc(x + 132, 570, 132, top - 570, NL, 90, 180),
            line((x, 570), (x, -54)),
            sarc(x - 118, -54, 118, -54 - bot, NL, 360, 270),
            line((x - 118, bot), (x - 166, bot)))
    g.chain(line((108, XH - HW), (472, XH - HW)))


@glyph('l', ord('l'), variant=V)
def l(g):
    # Flowing italic 'l': subtle top flag + clean baseline exit curve.
    x = 256
    bend_y = 160
    g.chain(line((x, ASC), (x, bend_y)),
            sarc(x + 124, bend_y, 124, bend_y - XB, 2.4, 180, 270),
            line((x + 124, XB), (x + 180, XB)))
    g.chain(line((150, ASC - PEN['slab'][1] / 2), (x, ASC - PEN['slab'][1] / 2)), pen='slab')
