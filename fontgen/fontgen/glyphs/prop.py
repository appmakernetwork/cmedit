"""CMeDit Sans: the proportional variant's own drawings (variant='prop').

Everything else is the monospace outline, respaced by fontgen/spacing.py.
Here are only the letters a monospace cell distorts:
  - the narrow letters lose the slabs that filled their cell (i j l I J);
    l keeps a short tail so it stays apart from I and 1;
  - the wide letters get the room the cell denied them (m w M W), back
    on the default pen instead of the lighter "dense" one.
Coordinates are in the mono cell's frame; the spacing pass moves them.
"""

from . import glyph
from ..geom import line, cubic, sarc
from ..params import SQ_LOWER as NL, M
from .common import scaled, HW, LO, LS, XT, XB, XH, ASC, CAP, DSC
from .upper import _hx

P = 'prop'


@glyph('dotlessi', 0x0131, variant=P)
def dotlessi(g):
    g.chain(line((300, XH), (300, 0)))


@glyph('l', ord('l'), variant=P)
def l(g):
    # a stem with a short tail: l, I and 1 stay distinct in sans
    g.chain(line((260, ASC), (260, 150)),
            sarc(370, 150, 110, 150 - XB, NL, 180, 270),
            line((370, XB), (420, XB)))


@glyph('dotlessj', 0x0237, variant=P)
def dotlessj(g):
    x = 380
    g.chain(line((x, XH), (x, -60)),
            sarc(250, -60, x - 250, -60 - (DSC + HW), NL, 360, 270),
            line((250, DSC + HW), (150, DSC + HW)))


@glyph('I', ord('I'), variant=P)
def I(g):
    g.chain(line((300, 0), (300, CAP)))


@glyph('J', ord('J'), variant=P)
def J(g):
    from ..params import SQ_CAPS as NC
    from .common import CB
    x = 430
    cy = 230
    cx = 270
    g.chain(line((x, CAP), (x, cy)),
            sarc(cx, cy, x - cx, cy - CB, NC, 360, 194))


@glyph('m', ord('m'), variant=P)
def m(g):
    # n's arch twice over, stems 300 apart (n's are 360), on the default pen
    top = XT
    l_, c, r = LS, LS + 300, LS + 600
    g.chain(line((l_, XH), (l_, 0)))
    for x0, x1 in ((l_, c), (c, r)):
        mid = (x0 + x1) / 2
        g.chain(cubic((x0, 415), (x0 + 18, 488), (x0 + 72, top), (mid + 6, top)).w(0.72, 1.0, 0.0, 0.45),
                sarc(mid + 6, 365, x1 - (mid + 6), top - 365, NL, 90, 0),
                line((x1, 365), (x1, 0)))


DIAG = scaled(112, 68)


@glyph('w', ord('w'), variant=P)
def w(g):
    c = 400
    out = line((LO + 50, XH), (c - 145, 0))
    inn = line((c - 145, 0), (c, 420))
    for s in (out, inn, inn.mx(c), out.mx(c)):
        g.chain(s, pen=DIAG, caps=('h', 'h'))


@glyph('W', ord('W'), variant=P)
def W(g):
    c = 450
    pen = scaled(108, 66)
    x_out = LO + _hx(110, CAP, pen)
    out = line((x_out, CAP), (x_out + 155, 0))
    inn = line((x_out + 155, 0), (c, 540))
    for s in (out, inn, inn.mx(c), out.mx(c)):
        g.chain(s, pen=pen, caps=('h', 'h'))


@glyph('M', ord('M'), variant=P)
def M_(g):
    lx, rx = LS, LS + 560
    c = (lx + rx) / 2
    g.chain(line((lx, 0), (lx, CAP)))
    g.chain(line((rx, 0), (rx, CAP)))
    diag = line((lx + 12, CAP), (c - 4, 150))
    pen = scaled(104, 64)
    g.chain(diag, pen=pen, caps=('h', 'h'))
    g.chain(diag.mx(c), pen=pen, caps=('h', 'h'))
