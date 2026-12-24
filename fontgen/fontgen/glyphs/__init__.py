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


def tuple_pen(wv, wh):
    """The widths an explicit (stem, hair) pen draws with on a text glyph:
    Bold scales them. Geometry that places strokes by half a pen (corners,
    cut ends) must use these, not the nominal tuple."""
    if not IS_BOLD:
        return (wv, wh)
    if is_fine_variant():
        return (wv * 1.32, wh * 1.24)
    return (wv * 1.24, wh * 1.22)


def drawn_pen(pen):
    """A pen preset name or tuple as a text glyph draws it."""
    return pen_preset(pen) if isinstance(pen, str) else tuple_pen(*pen)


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
        if _is_fixed_decor(self.codepoints, self.cells):
            return (wv, wh)
        return tuple_pen(wv, wh)

    def pen_size(self, pen):
        """The (stem, hair) widths a pen draws with in this glyph: tuple
        pens grow in Bold, so corners placed by half a pen use these."""
        if isinstance(pen, str):
            return pen_preset(pen)
        return self._scale_tuple_pen(pen[0], pen[1])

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

    def span(self, *segs, pen='default', caps=('butt', 'butt'), y=0.0):
        """Where the stroke chain(*segs) would cross the line at height y:
        (left, right), or None. Nothing is drawn. Joins use it to put a
        stroke's edge exactly on another stroke's corner."""
        if isinstance(pen, str):
            wv, wh = pen_preset(pen)
        else:
            wv, wh = self._scale_tuple_pen(pen[0], pen[1])
        ch = Chain(segs, False, split_extrema=is_fine_variant())
        xs = []
        for c in stroke_outline(ch, Pen(wv, wh), caps, self.name):
            pts = [p[:2] for p in c]
            for (x0, y0), (x1, y1) in zip(pts, pts[1:] + pts[:1]):
                if abs(y0 - y) < 1e-6 and abs(y1 - y) < 1e-6:
                    xs += [x0, x1]          # a cut lying on the line
                elif min(y0, y1) <= y <= max(y0, y1):
                    xs.append(x0 + (y - y0) * (x1 - x0) / (y1 - y0))
        return (min(xs), max(xs)) if xs else None

    def fit_end(self, make, target, side, y, lo, hi, pen='default', caps=('butt', 'butt')):
        """Solve for the parameter v in [lo, hi] whose chain make(v) has its
        left (side=0) or right (side=1) edge at x = target on height y."""
        def edge(v):
            sp = self.span(*make(v), pen=pen, caps=caps, y=y)
            return sp[side] - target
        a, b = lo, hi
        fa = edge(a)
        for _ in range(48):
            m = (a + b) / 2
            fm = edge(m)
            if (fm < 0) == (fa < 0):
                a, fa = m, fm
            else:
                b = m
        return (a + b) / 2

    def z_diagonal(self, top, bottom, run, pen='diag'):
        """A diagonal from a top bar's right end down to a bottom bar's
        left end (Z z 7-like joins). It is cut level with the bars' outer
        edges, top[1] and bottom[1], and its outer edges end on the
        bars' outer corners top and bottom, so neither end leaves a spur
        or a notch. run is the first guess at its horizontal travel."""
        from ..geom import line
        (xt, yt), (xb, yb) = top, bottom
        caps = ('h', 'h')
        x0 = xt
        for _ in range(8):
            x0 = self.fit_end(lambda v: (line((v, yt), (v - run, yb)),), xt, 1, yt,
                              xt - 400, xt + 100, pen=pen, caps=caps)
            x1 = self.fit_end(lambda v: (line((x0, yt), (v, yb)),), xb, 0, yb,
                              xb - 100, xb + 400, pen=pen, caps=caps)
            run = x0 - x1
        seg = line((x0, yt), (x0 - run, yb))
        self.chain(seg, pen=pen, caps=caps)
        return seg

    def corner(self, a, b, pen='default', caps=('butt', 'butt'), limit=1.0, pen_b=None):
        """Two straight strokes meeting at an angle: a ends where b starts.
        Each is cut square at the meeting point and the notch this leaves
        on the outside is filled with a mitre out to where their outer
        edges cross, or a bevel when that point is more than limit pen
        widths away (a sharp angle). caps are a's start and b's end."""
        pen_b = pen if pen_b is None else pen_b
        wa, wb = self.pen_size(pen), self.pen_size(pen_b)
        wv, wh = max(wa[0], wb[0]), max(wa[1], wb[1])
        ca, cb = (caps[0], 'butt'), ('butt', caps[1])
        self.chain(a, pen=pen, caps=ca)
        self.chain(b, pen=pen_b, caps=cb)
        p = a.piece.pt(1.0)

        def unit(v):
            n = (v[0] * v[0] + v[1] * v[1]) ** 0.5
            return (v[0] / n, v[1] / n)

        def face(seg, c, w):
            ch = Chain([seg], False, split_extrema=is_fine_variant())
            pts = [q[:2] for cc in stroke_outline(ch, Pen(*w), c, self.name)
                   for q in cc if q[2]]
            pts.sort(key=lambda q: (q[0] - p[0]) ** 2 + (q[1] - p[1]) ** 2)
            return pts[:2]

        da, db = unit(a.piece.d(1.0)), unit(b.piece.d(0.0))
        dot = lambda q, d: (q[0] - p[0]) * d[0] + (q[1] - p[1]) * d[1]
        ao = min(face(a, ca, wa), key=lambda q: dot(q, db))     # away from b
        bo = max(face(b, cb, wb), key=lambda q: dot(q, da))     # ahead of a
        den = da[0] * db[1] - da[1] * db[0]
        if abs(den) < 1e-9:
            return                                          # straight on
        # ao + s * da == bo - u * db
        s_ = ((bo[0] - ao[0]) * db[1] - (bo[1] - ao[1]) * db[0]) / den
        tip = (ao[0] + s_ * da[0], ao[1] + s_ * da[1])
        reach = ((tip[0] - p[0]) ** 2 + (tip[1] - p[1]) ** 2) ** 0.5
        if reach > limit * max(wv, wh):
            self.contours.append(polygon([ao, bo, p]))
        else:
            self.contours.append(polygon([ao, tip, bo, p]))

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

    def poly(self, *points):
        """A filled polygon (a mitre where two butt ends meet at an angle)."""
        self.contours.append(polygon(points))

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
