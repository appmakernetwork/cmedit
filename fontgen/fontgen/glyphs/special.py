"""Latin letters Unicode does not decompose (Æ Ð Ø Þ ß Ł Đ Ħ Œ Ŋ ...) and
code page 437's Greek and maths letters (α Γ π Σ σ µ τ Φ Θ Ω δ φ ε).
Built from existing glyphs where the shape is the base plus a stroke."""

from . import glyph
from ..geom import line, cubic, sarc, Path, rounded_rect_path
from ..params import SQ_LOWER as NL, SQ_CAPS as NC, PEN, M
from .common import (SW, HW, LO, RO, LS, RS, XT, XB, XH, CAP, ASC, DSC, CT, CB,
                     FT, FB, MIDY, right_bowl)

BAR = (96, 60)          # strokes added across letters (Đ Ħ Ł ...)


def _comp_half(g, name, left, about_x):
    """A glyph squeezed into half the cell (Æ æ Œ œ): stems keep their
    weight by redrawing with the horizontal scale only on positions."""
    g.use(name, sx=0.56, about=(about_x, 0))


# --------------------------------------------------------------------------
# ligature-like letters

@glyph('AE', 0x00C6)
def AE(g):
    g.chain(line((78, 0), (318, CAP)), pen=(104, 64), caps=('h', 'h'))     # A's left leg
    g.chain(line((170, 230), (330, 230)), pen=(96, 60))                    # A's bar
    x = 330
    g.chain(line((x, 0), (x, CAP)), pen=(96, 64))
    g.chain(line((x - 30, FT), (RO, FT)))
    g.chain(line((x, 370), (RO - 30, 370)))
    g.chain(line((x, FB), (RO, FB)))


@glyph('OE', 0x0152)
def OE(g):
    x = 330
    # a narrow O whose right side is the E's stem: straight sides, round corners
    r = 100
    lx = LO + 48
    g.stroke(Path(x, FT).to(lx + r, FT).arc(lx, FT - r, 2.6).to(lx, FB + r)
             .arc(lx + r, FB, 2.6).to(x, FB), stem=96, hair=64)
    g.chain(line((x, 0), (x, CAP)), pen=(96, 64))
    g.chain(line((x, FT), (RO, FT)))
    g.chain(line((x, 370), (RO - 30, 370)))
    g.chain(line((x, FB), (RO, FB)))


def _small_bowl(g, cx, rx, n=NL):
    g.chain(sarc(cx, MIDY, rx, XT - MIDY, n, 0, 360), pen=(84, 60), closed=True)


@glyph('ae', 0x00E6)
def ae(g):
    # left: a compact a (hood, stem at 300, small bowl); right: a compact e
    g.chain(cubic((180, XT), (130, XT), (100, XT - 10), (82, XT - 30)).rev(),
            sarc(180, 380, 120, XT - 380, NL, 90, 0),
            line((300, 380), (300, 0)), pen=(84, 60))
    g.chain(line((300, 270), (180, 270)),
            sarc(180, (270 + XB) / 2, 180 - 98, (270 - XB) / 2, 3.0, 90, 270),
            line((180, XB), (300, XB)), pen=(84, 56))
    g.chain(sarc(420, 262, 120, XT - 262, NL, 0, 180), pen=(84, 60))
    g.chain(sarc(420, 262, 120, 262 - XB, NL, 180, 320), pen=(84, 60))
    # the bar runs to the e's outer edge (ending mid-stroke it stood
    # into the e's mouth under the bowl's end)
    g.chain(line((300, 262), (540 + g.pen_size((84, 60))[0] / 2, 262)), pen=(84, 56))


@glyph('oe', 0x0153)
def oe(g):
    g.stroke(rounded_rect_path(LO + 40, XB, 300 - 20, XT, 76, 2.6), stem=80, hair=60)
    g.chain(sarc(420, 262, 120, XT - 262, NL, 0, 180), pen=(84, 60))
    g.chain(sarc(420, 262, 120, 262 - XB, NL, 180, 320), pen=(84, 60))
    # the bar runs to the e's outer edge (ending mid-stroke it stood
    # into the e's mouth under the bowl's end)
    g.chain(line((300, 262), (540 + g.pen_size((84, 60))[0] / 2, 262)), pen=(84, 56))


# --------------------------------------------------------------------------
# a base letter plus a stroke

@glyph('Oslash', 0x00D8)
def Oslash(g):
    g.use('O')
    g.chain(line((96, -40), (504, 740)), pen=PEN['hair'], caps=('h', 'h'))


@glyph('oslash', 0x00F8)
def oslash(g):
    g.use('o')
    g.chain(line((100, -30), (500, 550)), pen=PEN['hair'], caps=('h', 'h'))


def _d_bar(g, base):
    g.use(base)
    g.chain(line((LO - 20, CAP / 2), (LS + 140, CAP / 2)), pen=BAR)


glyph('Eth', 0x00D0)(lambda g: _d_bar(g, 'D'))
glyph('Dcroat', 0x0110)(lambda g: _d_bar(g, 'D'))


@glyph('dcroat', 0x0111)
def dcroat(g):
    g.use('d')
    g.chain(line((340, 640), (RO + 20, 640)), pen=BAR)


@glyph('Hbar', 0x0126)
def Hbar(g):
    g.use('H')
    g.chain(line((LO - 20, 560), (RO + 20, 560)), pen=BAR)


@glyph('hbar', 0x0127)
def hbar(g):
    g.use('h')
    g.chain(line((LO - 20, 630), (300, 630)), pen=BAR)


@glyph('Lslash', 0x0141)
def Lslash(g):
    g.use('L')
    g.chain(line((40, 240), (300, 440)), pen=BAR, caps=('butt', 'butt'))


@glyph('lslash', 0x0142)
def lslash(g):
    g.use('l')
    g.chain(line((170, 300), (430, 500)), pen=BAR)


@glyph('Ldot', 0x013F)
def Ldot(g):
    from .latin import _dot
    g.use('L')
    _dot(g, 420, 360)


@glyph('ldot', 0x0140)
def ldot(g):
    from .latin import _dot
    g.use('l')
    _dot(g, 480, 380)


def _apos_caron(g, base, x, top):
    """ď ť ľ Ľ: the caron is a short stroke beside the ascender."""
    g.use(base)
    g.chain(line((x + 14, top), (x - 14, top - 150)), pen=(72, 56), caps=('h', 'h'))


@glyph('dcaron', 0x010F)
def dcaron(g):
    # d sits 40 left in its cell and the caron stands a clear gap right of
    # its stem (at 575 it touched the stem, in Bold overlapped it)
    g.use('d', dx=-40)
    pen, caps, top = (72, 56), ('h', 'h'), ASC
    mk = lambda x: (line((x + 10, top), (x - 10, top - 140)),)
    x = g.fit_end(mk, RS - 40 + SW + 24, 0, top - 140, 300, 800, pen=pen, caps=caps)
    g.chain(*mk(x), pen=pen, caps=caps)
glyph('tcaron', 0x0165)(lambda g: _apos_caron(g, 't', 430, 720))
glyph('lcaron', 0x013E)(lambda g: _apos_caron(g, 'l', 440, ASC))
glyph('Lcaron', 0x013D)(lambda g: _apos_caron(g, 'L', 330, CAP))


@glyph('eng', 0x014B)
def eng(g):
    g.use('n')
    g.chain(line((RS, 0), (RS, -60)),
            sarc(RS - 120, -60, 120, -60 - (DSC + HW), NL, 360, 270),
            line((RS - 120, DSC + HW), (RS - 220, DSC + HW)))


@glyph('Eng', 0x014A)
def Eng(g):
    g.use('N')
    g.chain(line((483, 0), (483, -60)),
            sarc(483 - 120, -60, 120, -60 - (DSC + HW), NL, 360, 270),
            line((483 - 120, DSC + HW), (483 - 220, DSC + HW)), pen=(114, 64))


@glyph('longs', 0x017F)
def longs(g):
    x = 240
    top = ASC + M['overshoot'] - HW
    g.chain(line((x, 0), (x, 560)),
            sarc(390, 560, 390 - x, top - 560, NL, 180, 90),
            line((390, top), (510, top)))


@glyph('kgreenlandic', 0x0138)
def kra(g):
    g.chain(line((LS, XH), (LS, 0)))
    g.chain(line((150, 160), (490, XH)), pen=(104, 64), caps=('butt', 'h'))
    g.chain(line((290, 290), (500, 0)), pen=(104, 64), caps=('butt', 'h'))


@glyph('napostrophe', 0x0149)
def napos(g):
    g.use('n', sx=0.86, about=(600, 0))
    g.chain(line((110, CAP), (80, 560)), pen=(80, 56), caps=('h', 'h'))


@glyph('Thorn', 0x00DE)
def Thorn(g):
    lx = LS + 8
    g.chain(line((lx, 0), (lx, CAP)))
    top, bot = 560, 160
    cy = (top + bot) / 2
    g.chain(line((lx, top), (300, top)),
            sarc(300, cy, RS - 4 - 300, top - cy, NC, 90, -90),
            line((300, bot), (lx, bot)))


@glyph('thorn', 0x00FE)
def thorn(g):
    g.use('p')
    g.chain(line((LS, ASC), (LS, XH - 10)))


@glyph('eth', 0x00F0)
def eth(g):
    # a round bowl with a stroke rising from its right shoulder to the ascender
    g.chain(sarc(300, 230, RS - 300, 230 - XB, NL, 0, 360), closed=True)
    g.chain(cubic((RS, 260), (RS, 470), (420, 640), (210, ASC - 10)), caps=('butt', 'butt'))
    g.chain(line((220, 560), (460, 680)), pen=BAR)


@glyph('germandbls', 0x00DF)
def germandbls(g):
    top = ASC + M['overshoot'] - HW
    rx = 295 - LS
    r_x = 295 + rx
    g.chain(line((LS, 0), (LS, 560)),
            sarc(295, 560, rx, top - 560, NL, 180, 0),
            cubic((r_x, 560), (r_x, 470), (420, 430), (320, 430)))
    # (the lower bowl springs from 310: from 320 its corner was too tight
    # for the Bold pen, which drew it thinner than the stroke into it)
    g.chain(line((290, 430), (310, 430)),
            sarc(310, (430 + XB) / 2, RS - 310, (430 - XB) / 2, NL, 90, -90),
            line((310, XB), (220, XB)))


# --------------------------------------------------------------------------
# code page 437's Greek and maths letters

@glyph('alpha', 0x03B1)
def alpha(g):
    # a single-storey a whose stem is cut short, with flicks out at the top and foot
    g.chain(*right_bowl())
    g.chain(line((RS, XT - 50), (RS, XB + 50)))
    g.chain(line((RS - 20, XT - 90), (RO + 20, XH)), pen=(96, 60), caps=('butt', 'h'))
    g.chain(line((RS - 20, XB + 90), (RO + 20, 0)), pen=(96, 60), caps=('butt', 'h'))


@glyph('Gamma', 0x0393)
def Gamma(g):
    lx = LS + 14
    g.chain(line((lx, 0), (lx, CAP)))
    g.chain(line((lx, FT), (RO, FT)))


@glyph('pi', 0x03C0)
def pi(g):
    y = XH - HW
    g.chain(line((LO, y), (RO, y)))
    g.chain(line((190, y), (190, 0)))
    g.chain(line((410, y), (410, 0)))


@glyph('Sigma', 0x03A3)
def Sigma(g):
    g.chain(line((LO, FT), (RO, FT)))
    g.chain(line((LO, FB), (RO, FB)))
    # the arms are cut level with the bars' outer edges, their outer edges
    # on the bars' left ends (cut mid-bar they stood out past the ends)
    pen, caps = (104, 64), ('h', 'v')
    for y in (CAP, 0):
        x = g.fit_end(lambda v: (line((v, y), (330, CAP / 2)),), LO, 0, y,
                      LO - 100, LO + 200, pen=pen, caps=caps)
        g.chain(line((x, y), (330, CAP / 2)), pen=pen, caps=caps)


@glyph('sigma', 0x03C3)
def sigma(g):
    g.chain(sarc(280, MIDY, 280 - LS, XT - MIDY, NL, 0, 360), closed=True)
    # the bar's top on the bowl's top as drawn (in Bold the stroked bowl
    # comes out a few units under XT + HW and the bar stood above it)
    y = max(p[1] for p in g.contours[-1]) - HW
    g.chain(line((280, y), (RO, y)))


@glyph('mu', 0x00B5, 0x03BC)
def mu(g):
    g.use('u')
    # the tail starts up the stem, above u's rounded corner (starting at
    # the baseline left a notch between the corner and the tail)
    g.chain(line((LS, 200), (LS, DSC)))


@glyph('tau', 0x03C4)
def tau(g):
    y = XH - HW
    g.chain(line((LO, y), (RO, y)))
    g.chain(line((290, y), (290, 150)),
            sarc(400, 150, 110, 150 - XB, NL, 180, 270),
            line((400, XB), (480, XB)))


@glyph('Phi', 0x03A6)
def Phi(g):
    g.chain(line((300, 0), (300, CAP)))
    g.chain(sarc(300, CAP / 2, RS - 300, 200, NC, 0, 360), closed=True)


@glyph('Theta', 0x0398)
def Theta(g):
    g.use('O')
    g.chain(line((LS + 30, CAP / 2), (RS - 30, CAP / 2)), pen=(96, 64))


@glyph('Omega', 0x03A9)
def Omega(g):
    cy, ry = 410, CT - 410
    arc = sarc(300, cy, RS - 300, ry, NC, 226, -46)
    x0, y0 = arc.piece.pt(0.0)
    x1, y1 = arc.piece.pt(1.0)
    # one stroke: each leg turns smoothly out of the bowl (separate legs
    # left spikes inside where the bowl's cut ends met them), cut along
    # the baseline, each foot ending on its leg's inner edge
    lt, rt = (170, 110), (430, 110)
    lf, rf = (172, 0), (428, 0)
    k = 0.5 * (y0 - lt[1])

    def ahead(t, dist):
        dx, dy = arc.piece.d(t)
        n = dist / (dx * dx + dy * dy) ** 0.5
        x, y = arc.piece.pt(t)
        return (x + dx * n, y + dy * n)

    def up(a, b):
        return (b[0] + (b[0] - a[0]) * k / (b[1] - a[1]), b[1] + k)

    left, right = line(lf, lt), line(rt, rf)
    g.chain(left, cubic(lt, up(lf, lt), ahead(0.0, -k), (x0, y0)), arc,
            cubic((x1, y1), ahead(1.0, k), up(rf, rt), rt), right, caps=('h', 'h'))
    g.chain(line((LO, FB), (g.span(left, caps=('h', 'butt'), y=0)[1], FB)))
    g.chain(line((g.span(right, caps=('butt', 'h'), y=0)[0], FB), (RO, FB)))


@glyph('delta', 0x03B4)
def delta(g):
    g.chain(sarc(300, 220, RS - 300, 220 - XB, NL, 0, 360), closed=True)
    g.chain(cubic((260, 410), (140, 500), (170, 700), (470, ASC - HW)), caps=('butt', 'butt'))


@glyph('phi', 0x03C6)
def phi(g):
    g.chain(line((300, DSC), (300, XH + 160)))
    g.chain(sarc(300, MIDY, RS - 300, XT - MIDY, NL, 0, 360), closed=True)


@glyph('epsilon', 0x03B5)
def epsilon(g):
    # both arcs and the bar meet at one height with one hair, so the
    # upper arc's end does not stand above the bar
    yj = 2 * 390 - XT
    g.chain(sarc(320, 390, 160, XT - 390, NL, 20, 270))
    g.chain(sarc(320, (yj + XB) / 2, 180, (yj - XB) / 2, NL, 90, 340))
    g.chain(line((300, yj), (420, yj)))
