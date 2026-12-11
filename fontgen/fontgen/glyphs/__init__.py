"""Glyph registry. Each module under glyphs/ defines glyphs with @glyph."""

from ..geom import Pen, GlyphError, Chain, stroke_outline, fill_outline, polygon
from ..params import M, PEN, IS_BOLD

REGISTRY = {}
VARIANTS = {}          # variant name -> {glyph name: replacement drawing fn}
_VARIANT = [None]      # None, a variant name, or a tuple fallback chain ('fine_italic', 'fine')
VARIANT_PENS = {}      # variant name -> {preset: (stem, hair)}, over PEN
VARIANT_METRICS = {}   # variant name -> metrics, over M


def _variant_chain():
    v = _VARIANT[0]
    if v is None:
        return ()
    return v if isinstance(v, (tuple, list)) else (v,)


def variant():
    """The primary variant being built (None for the monospace font)."""
    ch = _variant_chain()
    return ch[0] if ch else None


def is_fine_variant():
    return 'fine' in _variant_chain()


def metrics():
    """The metrics of the variant being built."""
    for v in _variant_chain():
        if v in VARIANT_METRICS:
            return VARIANT_METRICS[v]
    return M


def pen_preset(name):
    """A PEN preset as the variant being built draws it."""
    for v in _variant_chain():
        vp = VARIANT_PENS.get(v)
        if vp and name in vp:
            return vp[name]
    return PEN[name]


def set_variant(v):
    """Select a variant (or fallback tuple) for the next build (clears outline cache)."""
    _VARIANT[0] = v
    _BUILT.clear()


def _is_fixed_decor(cps, cells):
    """Box drawing, blocks, geometric shapes and 2-cell emoji keep their
    exact stroke weights and upright geometry across Bold / Italic."""
    if cells > 1:
        return True
    return any(0x2500 <= cp <= 0x25FF for cp in cps)


class G:
    """Drawing context handed to a glyph function."""

    def __init__(self, name, advance=None, codepoints=(), cells=1):
        self.name = name
        self.advance = M['advance'] if advance is None else advance
        self.codepoints = codepoints
        self.cells = cells
        self.contours = []
        self.base = None       # the glyph this one starts from (accents keep its spacing)
        m = metrics()
        self.pen = Pen(m['stem'], m['hair'])

    def _scale_tuple_pen(self, wv, wh):
        """When building Bold, scale explicit tuple pens on text/punctuation
        glyphs proportionally (never box-drawing or 2-cell emoji)."""
        if not IS_BOLD or _is_fixed_decor(self.codepoints, self.cells):
            return (wv, wh)
        if is_fine_variant():
            return (wv * 1.32, wh * 1.24)
        return (wv * 1.24, wh * 1.22)

    def stroke(self, path, caps=('butt', 'butt'), stem=None, hair=None):
        m = metrics()
        pen = self.pen if stem is None and hair is None else \
            Pen(stem or m['stem'], hair or m['hair'])
        self.contours += stroke_outline(path, pen, caps, self.name)

    def chain(self, *segs, pen='default', caps=('butt', 'butt'), closed=False):
        """One stroke from Segs joined end to end (tangent-continuous).
        pen is a PEN preset name or a (stem, hair) pair."""
        if isinstance(pen, str):
            wv, wh = pen_preset(pen)
        else:
            wv, wh = self._scale_tuple_pen(pen[0], pen[1])
        # Fine cuts its arcs at their extremes so every round top and bottom
        # has an on-curve point for the hinter (Mono and Sans keep theirs)
        ch = Chain(segs, closed, split_extrema=is_fine_variant())
        try:
            self.contours += stroke_outline(ch, Pen(wv, wh), caps, self.name)
        except GlyphError:
            if not IS_BOLD:
                raise
            # Fallback for very tight micro curves in Bold: ease pen width slightly
            for scale in (0.90, 0.80, 0.72):
                try:
                    self.contours += stroke_outline(ch, Pen(wv * scale, wh * scale), caps, self.name)
                    return
                except GlyphError:
                    continue
            raise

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
            for v in _variant_chain():
                vmap = VARIANTS.get(v)
                if vmap and name in vmap:
                    fn = vmap[name]
                    break
            g = G(name, M['advance'] * cells, codepoints=cps, cells=cells)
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
