"""Glyph registry. Each module under glyphs/ defines glyphs with @glyph."""

from ..geom import Pen, GlyphError, Chain, stroke_outline, fill_outline, polygon
from ..params import M, PEN

REGISTRY = {}
VARIANTS = {}          # variant name -> {glyph name: replacement drawing fn}
_VARIANT = [None]      # the variant being built (None: the monospace font)
VARIANT_PENS = {}      # variant name -> {preset: (stem, hair)}, over PEN
VARIANT_METRICS = {}   # variant name -> metrics, over M


def variant():
    """The variant being built (None for the monospace font)."""
    return _VARIANT[0]


def metrics():
    """The metrics of the variant being built."""
    return VARIANT_METRICS.get(_VARIANT[0], M)


def pen_preset(name):
    """A PEN preset as the variant being built draws it."""
    v = VARIANT_PENS.get(_VARIANT[0], {})
    return v[name] if name in v else PEN[name]


def set_variant(v):
    """Select a variant for the next build (clears the outline cache)."""
    _VARIANT[0] = v
    _BUILT.clear()


class G:
    """Drawing context handed to a glyph function."""

    def __init__(self, name, advance=None):
        self.name = name
        self.advance = M['advance'] if advance is None else advance
        self.contours = []
        self.base = None       # the glyph this one starts from (accents keep its spacing)
        m = metrics()
        self.pen = Pen(m['stem'], m['hair'])

    def stroke(self, path, caps=('butt', 'butt'), stem=None, hair=None):
        m = metrics()
        pen = self.pen if stem is None and hair is None else \
            Pen(stem or m['stem'], hair or m['hair'])
        self.contours += stroke_outline(path, pen, caps, self.name)

    def chain(self, *segs, pen='default', caps=('butt', 'butt'), closed=False):
        """One stroke from Segs joined end to end (tangent-continuous).
        pen is a PEN preset name or a (stem, hair) pair."""
        wv, wh = pen_preset(pen) if isinstance(pen, str) else pen
        # Fine cuts its arcs at their extremes so every round top and bottom
        # has an on-curve point for the hinter (Mono and Sans keep theirs)
        ch = Chain(segs, closed, split_extrema=_VARIANT[0] == 'fine')
        self.contours += stroke_outline(ch, Pen(wv, wh), caps, self.name)

    def fill_chain(self, *segs):
        """A filled shape bounded by Segs (corners allowed: it is not stroked)."""
        self.fill(Chain(segs, closed=True))

    def use(self, name, dx=0.0, dy=0.0, scale=1.0, sx=None, sy=None, about=(300.0, 0.0)):
        """Copy another glyph's outline into this one (accented letters,
        superscripts). Scaling is about `about`, then the copy is shifted
        by (dx, dy). Scaled copies have scaled stems: keep scales near 1 or
        accept lighter strokes (superscripts)."""
        sx = scale if sx is None else sx
        sy = scale if sy is None else sy
        if self.base is None and not self.contours and (dx, dy, sx, sy) == (0, 0, 1, 1):
            self.base = name
        ax, ay = about
        for c in outline_of(name):
            self.contours.append([(ax + (x - ax) * sx + dx, ay + (y - ay) * sy + dy, on)
                                  for x, y, on in c])

    def rotate(self, deg, cx, cy, since=0):
        """Rotate the contours drawn from index `since` on about (cx, cy).
        Exact for quadratic outlines (rotation is affine)."""
        import math
        c, s_ = math.cos(math.radians(deg)), math.sin(math.radians(deg))
        for i in range(since, len(self.contours)):
            self.contours[i] = [(cx + (x - cx) * c - (y - cy) * s_,
                                 cy + (x - cx) * s_ + (y - cy) * c, on)
                                for x, y, on in self.contours[i]]

    def fill(self, path):
        self.contours += fill_outline(path, self.name)

    def rect(self, x0, y0, x1, y1):
        self.contours.append(polygon([(x0, y0), (x0, y1), (x1, y1), (x1, y0)]))

    # common strokes
    def vstem(self, x, y0, y1, caps=('butt', 'butt'), w=None):
        from ..geom import Path
        self.stroke(Path(x, y0).to(x, y1), caps, stem=w)

    def hbar(self, y, x0, x1, caps=('butt', 'butt'), w=None):
        from ..geom import Path
        self.stroke(Path(x0, y).to(x1, y), caps, hair=w)


def glyph(name, *codepoints, cells=1, variant=None):
    """Register a glyph. cells=2 for characters the editor's Width table
    makes two columns wide (most emoji): their advance is two cells.
    variant='prop' registers a replacement drawing of an existing glyph
    for that variant only (same name and codepoints)."""
    def reg(fn):
        if variant is not None:
            VARIANTS.setdefault(variant, {})[name] = fn
            return fn
        if name in REGISTRY:
            raise GlyphError("duplicate glyph %s" % name)
        REGISTRY[name] = (codepoints, fn, cells)
        return fn
    return reg


_BUILT = {}
_BUILDING = set()


def outline_of(name):
    """The contours of a registered glyph, built once (for G.use)."""
    if name not in _BUILT:
        if name not in REGISTRY:
            raise GlyphError("use(): no glyph named %r" % name)
        if name in _BUILDING:
            raise GlyphError("use(): %r uses itself" % name)
        _BUILDING.add(name)
        try:
            cps, fn, cells = REGISTRY[name]
            fn = VARIANTS.get(_VARIANT[0], {}).get(name, fn)
            g = G(name, M['advance'] * cells)
            fn(g)
            _BUILT[name] = (g.contours, g.advance, g.base)
        finally:
            _BUILDING.discard(name)
    return _BUILT[name][0]


def build_all(only=None, keep_going=False, report=print):
    """Build every registered glyph. With keep_going, a glyph that fails is
    reported and left out (parallel work); otherwise the first error stops
    the build. Two glyphs claiming one codepoint is always an error."""
    out = []
    owner = {}
    for name, (cps, fn, cells) in REGISTRY.items():
        if only and name not in only:
            continue
        for cp in cps:
            if cp in owner:
                raise GlyphError("U+%04X is claimed by both %s and %s" % (cp, owner[cp], name))
            owner[cp] = name
        try:
            outline_of(name)
        except Exception as e:
            if not keep_going:
                raise
            report('  SKIPPED %s: %s: %s' % (name, type(e).__name__, e))
            continue
        out.append((name, cps, _BUILT[name][0], _BUILT[name][1], _BUILT[name][2]))
    return out
