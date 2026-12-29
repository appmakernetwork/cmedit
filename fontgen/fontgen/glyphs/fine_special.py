"""CMeDit Fine: the letters Unicode does not decompose (Æ Ð Ø Þ ß Ł Đ Ħ Œ
Ŋ ...) and code page 437's Greek. Most are a Fine letter plus a stroke;
a letter used first gives the composite its spacing."""

from . import glyph
from ..geom import line, cubic, sarc
from ..fine import (SQ, SQC, SW, HW, OS, COS, LS, RS, XT, XB, XH, ASC, DSC,
                    CAP, CT, CB, FT, FB, MIDY)
from .fine_lower import O_RX as o_rx, BOWL_L, arch, bowl_right
from .fine_upper import O_RX, MID, LSTEM, _bowl, _pt, _ahead

V = 'fine'
BAR = (88, 70)          # strokes laid across letters
SLASH = (78, 68)


# --- letters with a stroke -----------------------------------------------------

@glyph('Oslash', 0x00D8, variant=V)
def Oslash(g):
    g.use('O')
    g.chain(line((96, -24), (504, CAP + 24)), pen=SLASH, caps=('h', 'h'))


@glyph('oslash', 0x00F8, variant=V)
def oslash(g):
    g.use('o')
    g.chain(line((116, -30), (484, XH + 30)), pen=SLASH, caps=('h', 'h'))


@glyph('Dcroat', 0x0110, variant=V)
@glyph('Eth', 0x00D0, variant=V)
def Dcroat(g):
    g.use('D')
    g.chain(line((LSTEM - 92, 360), (LSTEM + 136, 360)), pen=BAR)


@glyph('dcroat', 0x0111, variant=V)
def dcroat(g):
    g.use('d')
    g.chain(line((RS - 120, 650), (RS + 96, 650)), pen=BAR)


@glyph('Hbar', 0x0126, variant=V)
def Hbar(g):
    g.use('H')
    g.chain(line((20, 566), (580, 566)), pen=BAR)


@glyph('hbar', 0x0127, variant=V)
def hbar(g):
    g.use('h')
    g.chain(line((LS - 96, 650), (LS + 130, 650)), pen=BAR)


@glyph('Lslash', 0x0141, variant=V)
def Lslash(g):
    g.use('L')
    # square ends, both clear of the stem: a cut end half inside it
    # left a wedge
    x = LSTEM + 14
    g.chain(line((x - 96, 270), (x + 110, 440)), pen=SLASH)


@glyph('lslash', 0x0142, variant=V)
def lslash(g):
    g.use('l')
    x = 262
    g.chain(line((x - 104, 316), (x + 104, 488)), pen=SLASH)


@glyph('Ldot', 0x013F, variant=V)
def Ldot(g):
    from .fine_lower import dot
    g.use('L')
    dot(g, 330, 360)


@glyph('ldot', 0x0140, variant=V)
def ldot(g):
    from .fine_lower import dot
    g.use('l')
    dot(g, 412, 380)


# --- ligatures ---------------------------------------------------------------------

@glyph('ae', 0x00E6, variant=V)
def ae(g):
    # a and e sharing a stroke: a's stem is e's left side
    g.use('a', dx=-200)
    g.use('e', dx=200)


@glyph('oe', 0x0153, variant=V)
def oe(g):
    g.use('o', dx=-196)
    g.use('e', dx=196)


@glyph('AE', 0x00C6, variant=V)
def AE(g):
    x = 360
    g.chain(line((0, 0), (x - 20, CAP)), pen='diag', caps=('h', 'h'))
    g.chain(line((x, 0), (x, CAP)))
    g.chain(line((x - 60, FT), (700, FT)))
    g.chain(line((x, 372), (670, 372)))
    g.chain(line((x, FB), (710, FB)))
    g.chain(line((96, 226), (x, 226)))


@glyph('OE', 0x0152, variant=V)
def OE(g):
    x = 380
    ry = (FT - FB) / 2
    g.chain(line((x, FT), (x - 20, FT)),
            sarc(x - 20, FB + ry, x - 20 - 54, ry, SQC, 90, 270),
            line((x - 20, FB), (x, FB)))
    g.chain(line((x, 0), (x, CAP)))
    g.chain(line((x, FT), (720, FT)))
    g.chain(line((x, 372), (690, 372)))
    g.chain(line((x, FB), (730, FB)))


# --- other Latin -------------------------------------------------------------------

@glyph('Thorn', 0x00DE, variant=V)
def Thorn(g):
    g.chain(line((LSTEM, 0), (LSTEM, CAP)))
    _bowl(g, 572, 170, 186, cx=290)


@glyph('thorn', 0x00FE, variant=V)
def thorn(g):
    g.chain(line((600 - RS, ASC), (600 - RS, DSC)))
    g.chain(*[s.mx() for s in bowl_right()])


@glyph('eth', 0x00F0, variant=V)
def eth(g):
    top = 452                                    # a bowl a little under x-height
    cy = (top + XB) / 2
    g.chain(sarc(300, cy, o_rx, top - cy, SQ, 0, 360), closed=True)
    g.chain(cubic((300 + o_rx, cy + 20), (300 + o_rx, 520), (420, 650), (220, ASC)),
            caps=('butt', 'butt'))
    # the bar clears the stroke on both sides (it barely showed on the right)
    g.chain(line((222, 594), (482, 714)), pen=BAR)


@glyph('germandbls', 0x00DF, variant=V)
def germandbls(g):
    top = ASC + OS - HW
    x = LS
    rx = 150
    g.chain(line((x, 0), (x, 560)),
            sarc(x + rx, 560, rx, top - 560, SQ, 180, -40))
    cy = (430 + XB) / 2
    g.chain(sarc(268, cy, 210, 430 - cy, SQ, 76, -144))


@glyph('longs', 0x017F, variant=V)
def longs(g):
    x = 232
    top = ASC + OS - HW
    g.chain(line((x, 0), (x, 580)),
            sarc(x + 148, 580, 148, top - 580, SQ, 180, 90),
            line((x + 148, top), (x + 212, top)))


@glyph('kgreenlandic', 0x0138, variant=V)
def kgreen(g):
    g.chain(line((LS, XH), (LS, 0)))
    a0, a1 = (LS + 10, 150), (500, XH)
    g.chain(line(a0, a1), pen='diag', caps=('butt', 'h'))
    lx = 262
    ly = a0[1] + (a1[1] - a0[1]) * (lx - a0[0]) / (a1[0] - a0[0])
    g.chain(line((lx, ly), (516, 0)), pen='diag', caps=('butt', 'h'))


@glyph('eng', 0x014B, variant=V)
def eng(g):
    g.chain(line((LS, XH), (LS, 0)))
    rise, shoulder, leg = arch()
    bottom = DSC - OS + HW
    g.chain(rise, shoulder, line((RS, 336), (RS, -40)),
            sarc(RS - 150, -40, 150, -40 - bottom, SQ, 360, 270))


@glyph('Eng', 0x014A, variant=V)
def Eng(g):
    g.chain(line((90, CAP), (90, 0)))
    x0, x1 = 90, 510
    rise, shoulder, _ = arch(x0, x1, top=CT, spring=CAP - 130, shoulder=CAP - 220)
    g.chain(rise, shoulder, line((x1, CAP - 220), (x1, 0)),
            sarc(x1 - 140, 0, 140, 160, SQC, 360, 270))


def _apos_caron(g, base, stem_right, top, dx=0.0, gap=None):
    """ď ť ľ Ľ: the caron is a short, slim stroke beside the ascender, its
    lower (left) edge a small clear gap right of the stem (Mono's placement
    put it on Fine's wider-set d stem). Fine is spaced by shape, so the
    gap and the caron's width set how far the next letter sits."""
    g.use(base, dx=dx)
    pen, caps = (56, 46), ('h', 'h')
    gap = 0.5 * SW if gap is None else gap
    mk = lambda x: (line((x + 10, top), (x - 10, top - 130)),)
    x = g.fit_end(mk, stem_right + dx + gap, 0, top - 130, 0, 800, pen=pen, caps=caps)
    g.chain(*mk(x), pen=pen, caps=caps)


glyph('dcaron', 0x010F, variant=V)(lambda g: _apos_caron(g, 'd', RS + SW, ASC))
glyph('tcaron', 0x0165, variant=V)(lambda g: _apos_caron(g, 't', 236 + SW, 724))
glyph('lcaron', 0x013E, variant=V)(lambda g: _apos_caron(g, 'l', 262 + SW, ASC))
glyph('Lcaron', 0x013D, variant=V)(lambda g: _apos_caron(g, 'L', LSTEM + SW, CAP, gap=130))


@glyph('napostrophe', 0x0149, variant=V)
def napos(g):
    g.use('n', dx=170)
    g.use('quoteright', dx=-170, dy=30)


# --- Greek (code page 437) -------------------------------------------------------

@glyph('alpha', 0x03B1, variant=V)
def alpha(g):
    g.chain(*bowl_right())
    g.chain(line((RS, XH), (RS, 140)),
            sarc(RS + 86, 140, 86, 140 - XB, SQ, 180, 270))


@glyph('Gamma', 0x0393, variant=V)
def Gamma(g):
    g.chain(line((LSTEM, 0), (LSTEM, CAP)))
    g.chain(line((LSTEM, FT), (474, FT)))


@glyph('pi', 0x03C0, variant=V)
def pi(g):
    y = XH - HW
    g.chain(line((40, y), (566, y)))
    g.chain(line((176, y), (156, 0)), caps=('butt', 'butt'))
    g.chain(line((420, y), (420, 140)),
            sarc(420 + 90, 140, 90, 140 - XB, SQ, 180, 270))


@glyph('Sigma', 0x03A3, variant=V)
def Sigma(g):
    g.chain(line((72, FT), (514, FT)))
    g.chain(line((72, FB), (528, FB)))
    # the arms are cut level with the bars' outer edges, their outer
    # edges on the bars' ends (a square end left a spur past them)
    top = g.fit_end(lambda v: (line((v, CAP), (330, MID)),), 72, 0, CAP, 0, 200,
                    pen='diag', caps=('h', 'butt'))
    low = g.fit_end(lambda v: (line((330, MID), (v, 0)),), 72, 0, 0, 0, 200,
                    pen='diag', caps=('butt', 'h'))
    upper = line((top, CAP), (330, MID))
    lower = line((330, MID), (low, 0))
    g.chain(upper, pen='diag', caps=('h', 'butt'))
    g.chain(lower, pen='diag', caps=('butt', 'h'))
    # the butt ends meet at the apex with a notch on its outer side:
    # fill it with a mitre out to where the arms' outer edges cross
    def edge(seg, caps, y):
        return (g.span(seg, pen='diag', caps=caps, y=y)[1], y)
    a, b = edge(upper, ('h', 'butt'), MID + 120), edge(upper, ('h', 'butt'), MID + 60)
    c, d = edge(lower, ('butt', 'h'), MID - 60), edge(lower, ('butt', 'h'), MID - 120)
    t = ((c[0] - a[0]) * (d[1] - c[1]) - (c[1] - a[1]) * (d[0] - c[0])) / \
        ((b[0] - a[0]) * (d[1] - c[1]) - (b[1] - a[1]) * (d[0] - c[0]))
    tip = (a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]))
    g.poly(b, tip, c, (330, MID))


@glyph('sigma', 0x03C3, variant=V)
def sigma(g):
    g.use('o', dx=-30)
    g.chain(line((270, XT), (580, XT)))


@glyph('mu', 0x00B5, 0x03BC, variant=V)
def mu(g):
    g.use('u')
    g.chain(line((2 * 301 - RS, XH), (2 * 301 - RS, DSC)))


@glyph('tau', 0x03C4, variant=V)
def tau(g):
    y = XH - HW
    g.chain(line((60, y), (540, y)))
    x = 290
    g.chain(line((x, y), (x, 150)),
            sarc(x + 110, 150, 110, 150 - XB, SQ, 180, 270))


@glyph('Phi', 0x03A6, variant=V)
def Phi(g):
    g.chain(line((300, 0), (300, CAP)))
    g.chain(sarc(300, MID, 256, 214, SQC, 0, 360), closed=True)


@glyph('Theta', 0x0398, variant=V)
def Theta(g):
    g.use('O')
    g.chain(line((196, MID), (404, MID)))


@glyph('Omega', 0x03A9, variant=V)
def Omega(g):
    cy = 420
    arc = sarc(300, cy, 248, CT - cy, SQC, 226, -46)
    x0, y0 = _pt(arc, 0.0)
    x1, y1 = _pt(arc, 1.0)
    # one stroke: each leg turns smoothly out of the bowl (separate legs
    # left a notch inside where their ends met the bowl's), cut along
    # the baseline, each foot ending at its leg's inner edge
    lt, rt = (184, 120), (416, 120)
    lf, rf = (190, 0), (410, 0)
    k = 0.5 * (y0 - lt[1])
    up = lambda a, b: (b[0] + (b[0] - a[0]) * k / (b[1] - a[1]),
                       b[1] + k)
    left = line(lf, lt)
    right = line(rt, rf)
    g.chain(left, cubic(lt, up(lf, lt), _ahead(arc, -k, 0.0), (x0, y0)), arc,
            cubic((x1, y1), _ahead(arc, k, 1.0), up(rf, rt), rt), right,
            caps=('h', 'h'))
    feet = g.span(left, caps=('h', 'butt'), y=0), g.span(right, caps=('butt', 'h'), y=0)
    g.chain(line((40, FB), (feet[0][1], FB)))
    g.chain(line((feet[1][0], FB), (560, FB)))


@glyph('delta', 0x03B4, variant=V)
def delta(g):
    top = 470
    cy = (top + XB) / 2
    g.chain(sarc(300, cy, o_rx, top - cy, SQ, 0, 360), closed=True)
    g.chain(cubic((270, top + 10), (150, 560), (170, ASC - 50), (330, ASC - 40)),
            cubic((330, ASC - 40), (390, ASC - 36), (430, ASC - 50), (462, ASC - 70)))


@glyph('phi', 0x03C6, variant=V)
def phi(g):
    g.chain(line((300, ASC), (300, DSC)))
    g.chain(sarc(300, MIDY, 230, XT - MIDY, SQ, 0, 360), closed=True)


@glyph('epsilon', 0x03B5, variant=V)
def epsilon(g):
    mid = 300
    g.chain(sarc(316, (XT + mid) / 2, 170, (XT - mid) / 2, SQ, 40, 270))
    g.chain(sarc(316, (mid + XB) / 2, 186, (mid - XB) / 2, SQ, 90, 318))
    g.chain(line((280, mid), (360, mid)))
