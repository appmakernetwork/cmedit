"""Spacing and kerning for the proportional variant (CMeDit Sans).

Spacing: every one-cell glyph gets its outline's width plus a side bearing
per side, chosen by the shape of that side: a straight stem (most of the
side within a few units of its extreme) gets the most room, a round side
less, a diagonal or open side least, the usual optical rule (H n | O o | V v T).
Exceptions keep their mono advance: two-cell glyphs (emoji), zero-width
marks, box drawing and blocks (they must still join), and digits, which
stay tabular so columns of figures line up (and the figure dash with them).
The typographic spaces get their own widths (BLANK: en, em, thin, hair,
figure and punctuation space), and − and ≠ take + and ='s spacing (LIKE).

Accented letters (G.base set by g.use of a plain letter) take their base
letter's spacing, widened only if a mark would otherwise stick out.

Kerning: for each pair of the kerned set, the gap between the two facing
profiles is measured row by row over the zone the pair shares, each side's
depth clamped (an open side counts as only so deep), and the pair is pulled
toward the gap of a neutral pair. The result never brings ink closer than
MIN_CLEAR, and pairs under KERN_MIN are dropped.
"""

import bisect
import unicodedata

from .params import UI_SYMBOLS, M

SB_STEM, SB_ROUND, SB_OPEN = 58, 44, 22
SPACE = 236
HANG = 140                # a descender may hang this far under a neighbour (j)
STEP = 10                 # profile row pitch (units)
DEPTH = 180               # an open side counts as at most this deep
BAND = 40                 # a row sees ink within this many units above and below
MIN_CLEAR = 46            # kerning never brings ink closer than this
KERN_MIN = 12             # smaller kerns are noise
KERN_RANGE = (-120, 0)    # opening a pair up is left to MIN_CLEAR
STRENGTH = 0.7            # how much of the interaction is corrected
POWER = 3.0               # soft-minimum exponent
GAP_CAP = 400

TABULAR = set('0123456789\u2012')               # and the figure dash: a figure wide
KEEP = lambda cp: 0x2500 <= cp <= 0x25FF or cp in UI_SYMBOLS        # box drawing, blocks, geometric shapes
# blank glyphs other than the word space: an advance as a fraction of the
# em, or the advance of another character (figure, punctuation space)
BLANK = {0x2002: 0.5, 0x2003: 1.0, 0x2007: '0', 0x2008: '.',
         0x2009: 0.2, 0x200A: 0.1, 0x202F: 0.2}
# glyphs drawn in the same frame and extent as another take its spacing, so
# operators line up with their neighbours (minus as plus, not-equal as equal)
LIKE = {0x2212: '+', 0x2260: '='}


# ---------------------------------------------------------------------------
# outlines -> edge profiles

def _flatten(contour, steps=8):
    """TrueType contour (x, y, on) -> closed polyline."""
    n = len(contour)
    pts = []
    # start at an on-curve point (or the midpoint of two off-curve points)
    start = next((i for i, p in enumerate(contour) if p[2]), None)
    if start is None:
        a, b = contour[0], contour[1]
        seq = [((a[0] + b[0]) / 2, (a[1] + b[1]) / 2, True)] + contour[1:] + contour[:1]
    else:
        seq = contour[start:] + contour[:start]
    seq = seq + seq[:1]
    cur = seq[0][:2]
    pts.append(cur)
    i = 1
    while i < len(seq):
        p = seq[i]
        if p[2]:
            cur = p[:2]
            pts.append(cur)
            i += 1
            continue
        ctrl = p[:2]
        nxt = seq[i + 1] if i + 1 < len(seq) else seq[0]
        end = nxt[:2] if nxt[2] else ((ctrl[0] + nxt[0]) / 2, (ctrl[1] + nxt[1]) / 2)
        for k in range(1, steps + 1):
            t = k / steps
            u = 1 - t
            pts.append((u * u * cur[0] + 2 * u * t * ctrl[0] + t * t * end[0],
                        u * u * cur[1] + 2 * u * t * ctrl[1] + t * t * end[1]))
        cur = end
        i += 1 if not nxt[2] else 2
    return pts


def profile(contours, y0=-300, y1=900):
    """{row y: (min x, max x)} of ink, rows every STEP units."""
    segs = []
    for c in contours:
        pl = _flatten(c)
        segs += list(zip(pl, pl[1:] + pl[:1]))
    out = {}
    for y in range(y0, y1 + 1, STEP):
        xs = []
        for (ax, ay), (bx, by) in segs:
            if (ay <= y < by) or (by <= y < ay):
                xs.append(ax + (y - ay) * (bx - ax) / (by - ay))
        if xs:
            out[y] = (min(xs), max(xs))
    return out


def _side_class(prof, side):
    """'stem' | 'round' | 'open' for the left (0) or right (1) side."""
    rows = [v[side] for y, v in prof.items() if -10 <= y <= M['cap'] + 20]
    if len(rows) < 3:
        rows = [v[side] for v in prof.values()]
    if not rows:
        return 'open'
    ext = min(rows) if side == 0 else max(rows)
    near = sum(1 for x in rows if abs(x - ext) <= 5) / len(rows)
    if near >= 0.7:
        return 'stem'
    if SPIKES[0] and sum(1 for x in rows if abs(x - ext) <= 40) < 0.25 * len(rows):
        return 'open'           # a bar or a hook stands out (t f): no round side
    if near >= 0.12 or _bulges(rows, ext):
        return 'round'
    return 'open'


def _bulges(rows, ext):
    """A round side: the extreme is in the middle and the side falls away
    gradually on both ends (o c e), rather than one end only (v / T)."""
    k = min(range(len(rows)), key=lambda i: abs(rows[i] - ext))
    return 0.25 * len(rows) <= k <= 0.75 * len(rows)


SB = {'stem': SB_STEM, 'round': SB_ROUND, 'open': SB_OPEN}


MARGIN = [12]
SPIKES = [False]
ASYM = [False]            # marks widen only the side they stick out of (Fine)          # a thin extreme (t's bar) makes a side open (Fine)
ADJUST = {}               # name -> (left, right) added to a glyph's bearings            # least side bearing of a mark or stroke that sticks out of its base


def configure(metrics=None, sb=None, space=None, margin=None, spikes=False, adjust=None):
    """Per-font spacing parameters (CMeDit Fine is looser than the Sans);
    call with no arguments to restore the Sans defaults."""
    global M, SPACE
    from .params import M as mono
    M = metrics or mono
    SB.update(zip(('stem', 'round', 'open'), sb or (SB_STEM, SB_ROUND, SB_OPEN)))
    SPACE = space or 236
    MARGIN[0] = margin or 12
    SPIKES[0] = spikes
    ASYM[0] = spikes
    ADJUST.clear()
    ADJUST.update(adjust or {})


def _shift(contours, dx):
    return [[(x + dx, y, on) for x, y, on in c] for c in contours]


def _bbox_x(contours):
    xs = [p[0] for c in contours for p in c]
    return (min(xs), max(xs)) if xs else None


# ---------------------------------------------------------------------------
# spacing

def _upper_extent(cs, bb):
    """x extent of the ink at or above the baseline."""
    up = [v for y, v in profile(cs).items() if y >= 0]
    if not up:
        return bb
    return min(v[0] for v in up), max(v[1] for v in up)


def respace(built, cells_of):
    """built: [(name, cps, contours, advance, base)] in mono cell coordinates.
    Returns the same list respaced, plus {name: profile} of the respaced
    glyphs for kerning."""
    layout = {}                 # name -> (dx, advance)
    out = []
    by_name = {b[0]: b for b in built}
    by_cp = {cp: b[0] for b in built for cp in b[1]}

    def plain(name):
        if name in layout:
            return layout[name]
        _, cps, cs, adv, base = by_name[name]
        cells = cells_of(name)
        bb = _bbox_x(cs)
        blank = next((BLANK[cp] for cp in cps if cp in BLANK), None)
        like = next((LIKE[cp] for cp in cps if cp in LIKE), None)
        if blank is not None and not bb:
            if isinstance(blank, str):
                layout[name] = (0, plain(by_cp[ord(blank)])[1])
            else:
                layout[name] = (0, int(round(blank * M['upm'])))
        elif like is not None and ord(like) in by_cp:
            layout[name] = plain(by_cp[ord(like)])
        elif (cells != 1 or not bb or name == '.notdef'
                or any(KEEP(cp) for cp in cps)
                or any(chr(cp) in TABULAR for cp in cps)):
            layout[name] = (0, adv)
        elif base and base in by_name and base != name:
            dx, badv = plain(base)
            lo, hi = bb[0] + dx, bb[1] + dx
            if ASYM[0]:
                # only ink beyond the base letter's own, above the baseline
                # (j's hook, an ogonek hang as the letters do), widens a
                # side, and only that side
                lo, hi = _upper_extent(cs, bb)
                blo, bhi = _upper_extent(by_name[base][2], _bbox_x(by_name[base][2]))
                gl = max(0, MARGIN[0] - (lo + dx)) if lo < blo - 1 else 0
                gr = max(0, (hi + dx) - (badv - MARGIN[0])) if hi > bhi + 1 else 0
                layout[name] = (dx + gl, int(round(badv + gl + gr)))
            else:
                # a mark wider than the letter widens the advance, centred
                grow = max(0, MARGIN[0] - lo, hi - (badv - MARGIN[0]))
                layout[name] = (dx + grow, int(round(badv + 2 * grow)))
        else:
            prof = profile(cs)
            l, r = SB[_side_class(prof, 0)], SB[_side_class(prof, 1)]
            al, ar = ADJUST.get(name, (0, 0))
            l, r = l + al, r + ar
            # measure from the ink above the baseline: a descender's hook
            # (j) may hang under the letter beside it, up to HANG
            up = [v for y, v in prof.items() if y >= 0]
            x0, x1 = bb
            if SPIKES[0] and not any(unicodedata.category(chr(c)).startswith('L') for c in cps):
                up = []          # Fine: only letters hang (¿ / \\ do not)
            if up:
                x0 = min(max(min(v[0] for v in up), bb[0]), bb[0] + HANG)
                x1 = max(min(max(v[1] for v in up), bb[1]), bb[1] - HANG)
            layout[name] = (l - x0, round(x1 - x0 + l + r))
        return layout[name]

    for name, cps, cs, adv, base in built:
        if 0x20 in cps:
            layout[name] = (0, SPACE)
        dx, nadv = plain(name)
        out.append((name, cps, _shift(cs, dx), nadv, base))
    return out


# ---------------------------------------------------------------------------
# kerning

def _lowerish(prof):
    return max(prof) <= M['xheight'] + 40 if prof else True


def _dilate(prof, side):
    """For each row, the outermost ink within BAND rows: ink just above or
    below a row is felt as near (T's bar over an o)."""
    ys = sorted(prof)
    out = {}
    for y in ys:
        lo = bisect.bisect_left(ys, y - BAND)
        hi = bisect.bisect_right(ys, y + BAND)
        vals = [prof[yy][side] for yy in ys[lo:hi]]
        out[y] = min(vals) if side == 0 else max(vals)
    return out


class Kerner:
    """The perceived gap of a pair is a soft minimum (power mean, exponent
    -POWER) of the row gaps where both glyphs have ink (rows dilated by
    BAND): the closest approach dominates, as it does for the eye. The kern
    is the pair's *interaction*: how far its perceived gap is from what its
    two sides give beside a plain stem (H), so side shapes the side bearings
    already account for (o, v, r) are not kerned again."""

    def __init__(self, glyphs, ref='H'):
        self.adv, self.right, self.left, self.rawr, self.rawl = {}, {}, {}, {}, {}
        for n, (cs, adv) in glyphs.items():
            p = profile(cs)
            self.adv[n] = adv
            r, l = _dilate(p, 1), _dilate(p, 0)
            self.right[n] = {y: adv - x for y, x in r.items()}
            self.left[n] = {y: x for y, x in l.items()}
            self.rawr[n] = {y: adv - v[1] for y, v in p.items()}
            self.rawl[n] = {y: v[0] for y, v in p.items()}
        self.ref = ref
        self._side = {}

    def perceived(self, a, b):
        ra, lb = self.right[a], self.left[b]
        rows = [min(ra[y] + lb[y], GAP_CAP) for y in ra if y in lb]
        if not rows:
            return None
        rows = [max(g, 1.0) for g in rows]
        return (sum(g ** -POWER for g in rows) / len(rows)) ** (-1.0 / POWER)

    def clearance(self, a, b):
        ra, lb = self.rawr[a], self.rawl[b]
        best = None
        for y, ga in ra.items():
            for dy in range(-BAND // 2, BAND // 2 + 1, STEP):
                gb = lb.get(y + dy)
                if gb is not None:
                    v = ga + gb
                    best = v if best is None or v < best else best
        return best

    def kern(self, a, b):
        h = self.ref
        g = self.perceived(a, b)
        ga, gb, gh = self.perceived(a, h), self.perceived(h, b), self.perceived(h, h)
        if None in (g, ga, gb, gh):
            return 0
        k = STRENGTH * ((ga + gb - gh) - g)
        k = max(KERN_RANGE[0], min(KERN_RANGE[1], k))
        c = self.clearance(a, b)
        if c is not None and c + k < MIN_CLEAR:
            k = MIN_CLEAR - c          # never closer than MIN_CLEAR (opens a colliding pair)
        k = int(round(k / 2.0) * 2)
        return k if abs(k) >= KERN_MIN else 0


def kern_pairs(glyphs, names, lower=(), ref='H'):
    """Pairs (left, right, value) over names."""
    K = Kerner({n: glyphs[n] for n in set(names) | {ref} if n in glyphs}, ref)
    names = [n for n in names if n in K.adv]
    out = []
    for a in names:
        for b in names:
            k = K.kern(a, b)
            if k:
                out.append((a, b, k))
    return out
