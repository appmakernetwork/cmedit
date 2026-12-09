"""Accented Latin letters, generated: each is its base letter plus one or
two marks, read from Unicode's canonical decompositions (à = a + U+0300).

Covers Latin-1 (U+00C0..U+00FF), code page 437's accented letters (all in
Latin-1 or listed below), Latin Extended-A (U+0100..U+017F) and Romanian's
Ș ș Ț ț (U+0218..U+021B) wherever the decomposition uses marks drawn here. Also the marks themselves: combining
(zero advance, drawn over the previous cell) and spacing (¨ ´ ¸ ¯ ˘ ˙ ˚ ˛ ˜ ˝ ˇ);
the comma below (U+0326) is the font's own comma, scaled.

Mark zones: above lowercase y 590..730; above capitals and ascenders
y 742..842, flatter so a capital's accent stays near the cell top (800):
the line above loses at most 42 units of its descender area, as on any
terminal font with accented capitals.
"""

import unicodedata

from . import glyph, outline_of, REGISTRY, variant
from ..geom import line, cubic, sarc, ellipse_path
from ..params import SQ_DOT, M

LOW = (590.0, 140.0)          # (bottom, height) of the mark zone over lowercase
CAP = (742.0, 100.0)          # ... over capitals and ascenders
PEN_MARK = (100, 60)
DOT_R = 50.0


# CMeDit Fine has its own zones (a taller x-height), rounder dots and pens
# in its own weight; Mono and Sans share the defaults
STYLE = {
    None: dict(low=LOW, cap=CAP, dot=DOT_R, sqdot=SQ_DOT, pk=(1.0, 1.0), axis={}, ogonek={},
               comma=(0.70, 146.0)),
    'fine': dict(low=(648.0, 132.0), cap=(796.0, 104.0), tall=(878.0, 90.0), dot=54.0, sqdot=2.6, pk=(0.92, 1.25),
                 axis={'j': 340.0, 'dotlessj': 340.0, 'r': 236.0},   # r's visual centre is left of 300
                 ogonek={'a': 498, 'e': 430, 'u': 498, 'A': 530, 'E': 470, 'I': 300, 'i': 300,
                         'U': 400, 'o': 400, 'O': 420},
                 comma=(0.64, 156.0)),
}


def st():
    return STYLE.get(variant(), STYLE[None])


def P(w, h):
    """A mark pen (designed for Mono) in the current font's weight."""
    kw, kh = st()['pk']
    return (round(w * kw), round(h * kh))


def _dot(g, x, y, r=None):
    r = st()['dot'] if r is None else r
    g.fill(ellipse_path(x, y, r, r, st()['sqdot']))


# each mark: fn(g, cx, y0, h) draws into the zone [y0, y0 + h] centred on cx
def m_grave(g, cx, y0, h):
    g.chain(line((cx - 75, y0 + h), (cx + 45, y0)), pen=P(*PEN_MARK), caps=('h', 'h'))


def m_acute(g, cx, y0, h):
    g.chain(line((cx + 75, y0 + h), (cx - 45, y0)), pen=P(*PEN_MARK), caps=('h', 'h'))


def m_circumflex(g, cx, y0, h):
    g.chain(line((cx - 125, y0), (cx + 8, y0 + h)), pen=P(*PEN_MARK), caps=('h', 'h'))
    g.chain(line((cx + 125, y0), (cx - 8, y0 + h)), pen=P(*PEN_MARK), caps=('h', 'h'))


def m_caron(g, cx, y0, h):
    g.chain(line((cx - 125, y0 + h), (cx + 8, y0)), pen=P(*PEN_MARK), caps=('h', 'h'))
    g.chain(line((cx + 125, y0 + h), (cx - 8, y0)), pen=P(*PEN_MARK), caps=('h', 'h'))


def m_tilde(g, cx, y0, h):
    # a hump then a trough: two half superellipses (n > 2 flattens the
    # vertical-tangent points, where a circle would fold under the pen)
    a = min(48.0, h / 2 - 14)
    mid = y0 + h / 2
    g.chain(sarc(cx - 77.5, mid, 77.5, a, 2.5, 180, 0),
            sarc(cx + 77.5, mid, 77.5, a, 2.5, 180, 360),
            pen=(74, 54) if variant() == 'fine' else P(84, 52))


def m_macron(g, cx, y0, h):
    g.chain(line((cx - 140, y0 + h / 2), (cx + 140, y0 + h / 2)), pen=P(112, 60))


def m_breve(g, cx, y0, h):
    g.chain(sarc(cx, y0 + h, 115, h - 30, 2.6, 180, 360), pen=P(96, 56))


def m_dot(g, cx, y0, h):
    _dot(g, cx, y0 + h / 2)


def m_diaeresis(g, cx, y0, h):
    _dot(g, cx - 105, y0 + h / 2)
    _dot(g, cx + 105, y0 + h / 2)


def m_ring(g, cx, y0, h):
    ry = max(h / 2 - 12, 42)          # over capitals the zone is short: keep the ring round
    g.chain(sarc(cx, y0 + h / 2, 62, ry, 2.2, 0, 360), pen=P(64, 42), closed=True)


def m_double_acute(g, cx, y0, h):
    for dx in (-80, 80):
        g.chain(line((cx + dx + 60, y0 + h), (cx + dx - 40, y0)), pen=P(88, 56), caps=('h', 'h'))


def m_cedilla(g, cx, y0, h):
    # below the baseline: a short drop then a hook curling left
    g.chain(line((cx + 20, 30), (cx + 20, -60)),
            sarc(cx - 60, -60, 80, 90, 2.0, 0, -90),
            line((cx - 60, -150), (cx - 120, -150)), pen=P(84, 56))


def m_ogonek(g, cx, y0, h):
    # hangs from the base's foot at cx: a curl down and back to the right
    g.chain(line((cx, 40), (cx, -60)),
            sarc(cx + 80, -60, 80, 90, 2.0, 180, 270),
            line((cx + 80, -150), (cx + 130, -150)), pen=P(84, 56))


def m_commabelow(g, cx, y0, h):
    # the font's own comma, smaller, hung under the baseline (Romanian
    # Ș ș Ț ț): a comma, not a cedilla's hook
    k, top = st()['comma']
    g.use('uni002C', dx=cx - 300.0, dy=-top, scale=k, about=(300.0, 0.0))


MARKS = {
    0x0300: m_grave, 0x0301: m_acute, 0x0302: m_circumflex, 0x0303: m_tilde,
    0x0304: m_macron, 0x0306: m_breve, 0x0307: m_dot, 0x0308: m_diaeresis,
    0x030A: m_ring, 0x030B: m_double_acute, 0x030C: m_caron,
    0x0326: m_commabelow, 0x0327: m_cedilla, 0x0328: m_ogonek,
}
BELOW = (0x0326, 0x0327, 0x0328)

# spacing forms, drawn in the lowercase zone (cedilla/ogonek at the baseline)
SPACING = {0x00A8: 0x0308, 0x00B4: 0x0301, 0x00B8: 0x0327, 0x00AF: 0x0304,
           0x02D8: 0x0306, 0x02D9: 0x0307, 0x02DA: 0x030A, 0x02DB: 0x0328,
           0x02DC: 0x0303, 0x02DD: 0x030B, 0x02C7: 0x030C, 0x02C6: 0x0302}

for mark_cp, fn in MARKS.items():
    # combining: zero advance, drawn one cell to the left (over the base)
    def comb(g, fn=fn, mark_cp=mark_cp):
        before = len(g.contours)
        fn(g, 300.0, *st()['low'])
        g.contours[before:] = [[(x - M['advance'], y, on) for x, y, on in c]
                               for c in g.contours[before:]]
    glyph('uni%04X' % mark_cp, mark_cp, cells=0)(comb)

for sp, mk in SPACING.items():
    glyph('uni%04X' % sp, sp)(lambda g, mk=mk: MARKS[mk](g, 300.0, *st()['low']))


# --------------------------------------------------------------------------
# composites

TALL_LOWER = set('bdfhklt')
BASE_NAME = {'i': 'dotlessi', 'j': 'dotlessj'}
# letters whose visual axis is not the cell centre
AXIS = {'j': 380.0, 'dotlessj': 380.0}
# where an ogonek hangs (the right foot of the letter)
OGONEK_X = {'a': 470, 'e': 420, 'i': 330, 'u': 470, 'A': 500, 'E': 470, 'I': 330, 'U': 380, 'o': 400, 'O': 400}
# below-marks that must avoid a centred stem
CEDILLA_X = {}
COMMA_X = {}
# letters whose caron is drawn as an apostrophe-like stroke at the right: left out
SKIP = {0x010F, 0x0165, 0x013E, 0x013D}


def _glyph_name_for(ch):
    if ch in BASE_NAME:
        return BASE_NAME[ch]
    for name, (cps, _, _) in REGISTRY.items():
        if ord(ch) in cps:
            return name
    return None


def _decompose(cp):
    """Full canonical decomposition into (base char, [mark codepoints])."""
    d = unicodedata.decomposition(chr(cp))
    if not d or d.startswith('<'):
        return None
    parts = [int(x, 16) for x in d.split()]
    base, marks = parts[0], parts[1:]
    inner = _decompose(base)
    if inner:
        return inner[0], inner[1] + marks
    return chr(base), marks


def _register_composite(cp):
    dec = _decompose(cp)
    if not dec or cp in SKIP:
        return False
    base, marks = dec
    if not marks or any(mk not in MARKS for mk in marks):
        return False
    upper = base.isupper()
    tall = upper or base in TALL_LOWER

    def fn(g, base=base, marks=marks, tall=tall, upper=upper):
        zone = (st()['cap'] if upper else st().get('tall', st()['cap'])) if tall else st()['low']
        above = [mk for mk in marks if mk not in BELOW]
        # i and j lose their dot only under a mark above (į keeps it)
        bname = base if (base in BASE_NAME and not above) else _glyph_name_for(base)
        if bname is None:
            raise KeyError('base %r not drawn yet' % base)
        g.use(bname)
        cx = st()['axis'].get(base, AXIS.get(base, 300.0))
        y0, h = zone
        for k, mk in enumerate(above):
            # a second mark above (e.g. a macron over a diaeresis) stacks higher
            MARKS[mk](g, cx, y0 + k * (h + 30), h)
        for mk in marks:
            if mk == 0x0328:
                MARKS[mk](g, st()['ogonek'].get(base, OGONEK_X.get(base, 300)), 0, 0)
            elif mk == 0x0327:
                MARKS[mk](g, CEDILLA_X.get(base, 300), 0, 0)
            elif mk == 0x0326:
                MARKS[mk](g, COMMA_X.get(base, 300), 0, 0)
    glyph('uni%04X' % cp, cp)(fn)
    return True


COMPOSITES = [cp for cp in list(range(0x00C0, 0x0100)) + list(range(0x0100, 0x0180))
              + list(range(0x0218, 0x021C))          # Romanian Ș ș Ț ț (comma below)
              if _register_composite(cp)]
