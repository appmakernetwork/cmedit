"""Skeletons, pen expansion and quadratic fitting.

A glyph is drawn as *strokes*: a centre line (a chain of pieces: straight
lines and cubic Béziers, joined tangent-continuously) expanded by an
elliptical pen whose horizontal and vertical diameters are the stem and
hairline weights. The pen's envelope is exact for smooth centre lines: at a
point whose unit normal is n, the edge sits at the pen's support point in
direction n,

    S(n) = (a^2 nx, b^2 ny) / sqrt(a^2 nx^2 + b^2 ny^2)

with a, b the pen's semi-axes, so a vertical stem is 2a wide and a
horizontal bar 2b tall, and curves move smoothly between the two. A per-piece
width scale k(t) narrows the pen (junction thinning).

Each side of a stroke is then fitted with TrueType quadratics by tangent
intersection, subdividing until the quadratic stays within FIT_TOL font
units of the true offset curve. The result is G1-smooth by construction.

Outlines are lists of contours; a contour is a list of (x, y, on_curve)
points in TrueType's sense. Strokes overlap freely: the font relies on the
nonzero fill rule (outer contours clockwise, counters anticlockwise, y up).
"""

import math

FIT_TOL = 0.2          # font units
MAX_SPAN_DEG = 35.0    # never let one quadratic turn more than this
CORNER_DEG = 1.5       # tangent break above this inside one stroke is an error


class GlyphError(Exception):
    pass


# --------------------------------------------------------------------------
# vectors

def add(p, q): return (p[0] + q[0], p[1] + q[1])
def sub(p, q): return (p[0] - q[0], p[1] - q[1])
def mul(p, s): return (p[0] * s, p[1] * s)
def dot(p, q): return p[0] * q[0] + p[1] * q[1]
def cross(p, q): return p[0] * q[1] - p[1] * q[0]
def norm(p): return math.hypot(p[0], p[1])


def unit(p):
    n = norm(p)
    if n < 1e-12:
        raise GlyphError("zero-length direction")
    return (p[0] / n, p[1] / n)


def angle_between(u, v):
    c = max(-1.0, min(1.0, dot(unit(u), unit(v))))
    return math.degrees(math.acos(c))


# --------------------------------------------------------------------------
# pieces of a centre line

class Line:
    def __init__(self, p0, p1):
        self.p0, self.p1 = p0, p1
        if norm(sub(p1, p0)) < 1e-9:
            raise GlyphError("degenerate line at %r" % (p0,))

    def pt(self, t):
        return add(self.p0, mul(sub(self.p1, self.p0), t))

    def d(self, t):
        return sub(self.p1, self.p0)

    def rev(self):
        return Line(self.p1, self.p0)

    def mapped(self, fx):
        return Line(fx(self.p0), fx(self.p1))

    straight = True


class Cubic:
    def __init__(self, p0, p1, p2, p3):
        self.p = (p0, p1, p2, p3)

    def pt(self, t):
        p0, p1, p2, p3 = self.p
        u = 1 - t
        a, b, c, d = u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t
        return (a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0],
                a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1])

    def d(self, t):
        p0, p1, p2, p3 = self.p
        u = 1 - t
        a, b, c = 3 * u * u, 6 * u * t, 3 * t * t
        v = (a * (p1[0] - p0[0]) + b * (p2[0] - p1[0]) + c * (p3[0] - p2[0]),
             a * (p1[1] - p0[1]) + b * (p2[1] - p1[1]) + c * (p3[1] - p2[1]))
        if norm(v) < 1e-9:  # coincident handle: use the chord direction nearby
            e = 1e-4
            v = sub(self.pt(min(1, t + e)), self.pt(max(0, t - e)))
        return v

    def rev(self):
        return Cubic(*reversed(self.p))

    def mapped(self, fx):
        return Cubic(*[fx(q) for q in self.p])

    straight = False


class SuperArc:
    """Part of a superellipse |x/rx|^n + |y/ry|^n = 1 around (cx, cy), swept
    from angle a0 to a1 (degrees, anticlockwise from +x; a1 < a0 sweeps
    clockwise), in the parametrisation
        x = cx + rx sgn(cos a) |cos a|^(2/n),  y = cy + ry sgn(sin a) |sin a|^(2/n)."""

    def __init__(self, cx, cy, rx, ry, n, a0, a1):
        self.c = (float(cx), float(cy))
        self.rx, self.ry, self.n = float(rx), float(ry), float(n)
        self.a0, self.a1 = float(a0), float(a1)
        if self.a0 == self.a1:
            raise GlyphError("empty superellipse arc")

    def _ang(self, t):
        return math.radians(self.a0 + (self.a1 - self.a0) * t)

    def pt(self, t):
        a = self._ang(t)
        p = 2.0 / self.n
        c, s_ = math.cos(a), math.sin(a)
        return (self.c[0] + self.rx * math.copysign(abs(c) ** p, c),
                self.c[1] + self.ry * math.copysign(abs(s_) ** p, s_))

    def d(self, t):
        a = self._ang(t)
        p = 2.0 / self.n
        c, s_ = math.cos(a), math.sin(a)
        ac, as_ = max(abs(c), 1e-12), max(abs(s_), 1e-12)
        sweep = math.radians(self.a1 - self.a0)
        return (self.rx * p * ac ** (p - 1) * -s_ * sweep,
                self.ry * p * as_ ** (p - 1) * c * sweep)

    def rev(self):
        return SuperArc(self.c[0], self.c[1], self.rx, self.ry, self.n, self.a1, self.a0)

    def mirrored_x(self, axis):
        # x -> 2 axis - x maps angle a to 180 - a
        return SuperArc(2 * axis - self.c[0], self.c[1], self.rx, self.ry, self.n,
                        180 - self.a0, 180 - self.a1)

    straight = False


# --------------------------------------------------------------------------
# stroke pieces with width tapers: (piece, taper) where taper is
# (k0, k1, ta, tb): scale k0 before ta, k1 after tb, smooth between.

NO_TAPER = (1.0, 1.0, 0.0, 1.0)


def taper_at(tp, t):
    k0, k1, ta, tb = tp
    if tb <= ta:
        return k1 if t >= tb else k0
    u = min(1.0, max(0.0, (t - ta) / (tb - ta)))
    return k0 + (k1 - k0) * u * u * (3 - 2 * u)


def rev_taper(tp):
    k0, k1, ta, tb = tp
    return (k1, k0, 1.0 - tb, 1.0 - ta)


class Seg:
    """One piece of a stroke with an optional taper; .rev() and .mx()
    (mirror across x = axis) keep the taper attached."""

    def __init__(self, piece, taper=NO_TAPER):
        self.piece, self.taper = piece, taper

    def rev(self):
        return Seg(self.piece.rev(), rev_taper(self.taper))

    def mx(self, axis=300.0):
        pc = self.piece
        if isinstance(pc, SuperArc):
            q = pc.mirrored_x(axis)
        else:
            q = pc.mapped(lambda p: (2 * axis - p[0], p[1]))
        return Seg(q, self.taper)

    def w(self, k0, k1, ta=0.0, tb=1.0):
        return Seg(self.piece, (k0, k1, ta, tb))

    def rot180(self, ox, oy):
        """Turn half a revolution about (ox, oy) (n -> u)."""
        pc = self.piece
        if isinstance(pc, SuperArc):
            q = SuperArc(2 * ox - pc.c[0], 2 * oy - pc.c[1], pc.rx, pc.ry, pc.n,
                         pc.a0 + 180, pc.a1 + 180)
        else:
            q = pc.mapped(lambda p: (2 * ox - p[0], 2 * oy - p[1]))
        return Seg(q, self.taper)


def line(p0, p1):
    return Seg(Line(tuple(map(float, p0)), tuple(map(float, p1))))


def cubic(p0, p1, p2, p3):
    return Seg(Cubic(*[tuple(map(float, q)) for q in (p0, p1, p2, p3)]))


def sarc(cx, cy, rx, ry, n, a0, a1):
    return Seg(SuperArc(cx, cy, rx, ry, n, a0, a1))


def _split_quadrants(arc):
    """An arc cut at every multiple of 90 degrees it crosses, so its outline
    has an on-curve point at each extreme (where the hinter finds edges)."""
    lo, hi = sorted((arc.a0, arc.a1))
    cuts = [k * 90.0 for k in range(int(math.floor(lo / 90.0)) + 1, int(math.ceil(hi / 90.0)))
            if lo + 1e-6 < k * 90.0 < hi - 1e-6]
    if arc.a1 < arc.a0:
        cuts.reverse()
    angs = [arc.a0] + cuts + [arc.a1]
    return [SuperArc(arc.c[0], arc.c[1], arc.rx, arc.ry, arc.n, a, b) for a, b in zip(angs, angs[1:])]


class Chain:
    """A stroke as an explicit list of Segs (the brief's notation)."""

    def __init__(self, segs, closed=False, split_extrema=False):
        self.closed = closed
        self.pieces = []
        for sg in segs:
            if split_extrema and isinstance(sg.piece, SuperArc) and sg.taper == NO_TAPER:
                self.pieces += [(q, NO_TAPER) for q in _split_quadrants(sg.piece)]
            else:
                self.pieces.append((sg.piece, sg.taper))
        for (a, _), (b, _) in zip(self.pieces, self.pieces[1:]):
            if norm(sub(a.pt(1.0), b.pt(0.0))) > 0.5:
                raise GlyphError("chain gap: %r then %r" % (a.pt(1.0), b.pt(0.0)))


def superness_k(n):
    """Cubic handle fraction for a quarter whose 45-degree point matches a
    superellipse |x|^n + |y|^n = 1 (n = 2 is a circle, k = 0.5523)."""
    return (8 * 2 ** (-1.0 / n) - 4) / 3


# --------------------------------------------------------------------------
# path builder

class Path:
    """A centre line built turtle-style.

        Path(100, 0).to(100, 500).arc(300, 700, n=3).to(500, 700)

    `arc` is a quarter turn from the current point to (x, y): it leaves along
    the current (axis-aligned) direction and arrives perpendicular to it,
    with the squareness of a superellipse of exponent n.
    """

    def __init__(self, x, y, heading=None):
        self.start = (float(x), float(y))
        self.cur = self.start
        self.heading = heading     # 'up' 'down' 'left' 'right' or a vector
        self.pieces = []           # (piece, taper)
        self.closed = False

    def _dir(self):
        h = self.heading
        if h is None:
            raise GlyphError("arc needs a heading: start with a line or pass heading=")
        if isinstance(h, str):
            return {'up': (0, 1), 'down': (0, -1), 'left': (-1, 0), 'right': (1, 0)}[h]
        return unit(h)

    def to(self, x, y, w=(1.0, 1.0)):
        p = (float(x), float(y))
        self.pieces.append((Line(self.cur, p), (w[0], w[1], 0.0, 1.0)))
        self.heading = sub(p, self.cur)
        self.cur = p
        return self

    def rel(self, dx, dy, w=(1.0, 1.0)):
        return self.to(self.cur[0] + dx, self.cur[1] + dy, w)

    def arc(self, x, y, n=2.0, w=(1.0, 1.0), k=None):
        p0, p3 = self.cur, (float(x), float(y))
        t0 = self._dir()
        if abs(t0[0]) > 0.999:      # leaving horizontally, arriving vertically
            dx, dy = p3[0] - p0[0], p3[1] - p0[1]
            kk = superness_k(n) if k is None else k
            p1 = (p0[0] + kk * dx, p0[1])
            p2 = (p3[0], p3[1] - kk * dy)
            end = (0, 1 if dy > 0 else -1)
        elif abs(t0[1]) > 0.999:
            dx, dy = p3[0] - p0[0], p3[1] - p0[1]
            kk = superness_k(n) if k is None else k
            p1 = (p0[0], p0[1] + kk * dy)
            p2 = (p3[0] - kk * dx, p3[1])
            end = (1 if dx > 0 else -1, 0)
        else:
            raise GlyphError("arc from a non-axis heading")
        if dot(sub(p1, p0), t0) <= 0:
            raise GlyphError("arc to %r goes backwards from %r" % (p3, p0))
        self.pieces.append((Cubic(p0, p1, p2, p3), (w[0], w[1], 0.0, 1.0)))
        self.heading = end
        self.cur = p3
        return self

    def curve(self, c1, c2, p, w=(1.0, 1.0)):
        c1 = tuple(map(float, c1)); c2 = tuple(map(float, c2)); p = tuple(map(float, p))
        self.pieces.append((Cubic(self.cur, c1, c2, p), (w[0], w[1], 0.0, 1.0)))
        self.heading = sub(p, c2) if norm(sub(p, c2)) > 1e-9 else sub(p, c1)
        self.cur = p
        return self

    def close(self):
        if norm(sub(self.cur, self.start)) > 1e-6:
            self.to(*self.start)
        self.closed = True
        return self


def ellipse_path(cx, cy, rx, ry, n=2.0):
    """A closed superellipse centre line, starting at the bottom, clockwise
    in y-up (left side first)... direction is normalised later anyway."""
    return (Path(cx, cy - ry, heading='left')
            .arc(cx - rx, cy, n).arc(cx, cy + ry, n)
            .arc(cx + rx, cy, n).arc(cx, cy - ry, n).close())


def rounded_rect_path(x0, y0, x1, y1, r, n=2.0):
    """Closed centre line of a rectangle with quarter-turn corners of radius r."""
    p = Path((x0 + x1) / 2, y0, heading='left')
    if (x1 - x0) / 2 > r:
        p.to(x0 + r, y0)
    p.arc(x0, y0 + r, n)
    if y1 - y0 > 2 * r: p.to(x0, y1 - r)
    p.arc(x0 + r, y1, n)
    if x1 - x0 > 2 * r: p.to(x1 - r, y1)
    p.arc(x1, y1 - r, n)
    if y1 - y0 > 2 * r: p.to(x1, y0 + r)
    p.arc(x1 - r, y0, n)
    return p.close()


# --------------------------------------------------------------------------
# pen expansion

class Pen:
    def __init__(self, stem, hair):
        self.a = stem / 2.0   # horizontal semi-axis: half a vertical stem
        self.b = hair / 2.0   # vertical semi-axis: half a horizontal bar

    def support(self, n):
        a2, b2 = self.a * self.a, self.b * self.b
        s = math.sqrt(a2 * n[0] * n[0] + b2 * n[1] * n[1])
        return (a2 * n[0] / s, b2 * n[1] / s)

    def reach(self, t):
        """Half-extent of the pen along unit direction t."""
        return math.sqrt(self.a ** 2 * t[0] ** 2 + self.b ** 2 * t[1] ** 2)


def smooth(k0, k1, t):
    s = t * t * (3 - 2 * t)
    return k0 + (k1 - k0) * s


def _offset_fn(piece, tp, pen, side):
    def f(t):
        c = piece.pt(t)
        d = unit(piece.d(t))
        n = (-d[1], d[0])
        if side < 0:
            n = (-n[0], -n[1])
        s = pen.support(n)
        k = taper_at(tp, t)
        return (c[0] + k * s[0], c[1] + k * s[1])
    return f


def _deriv(f, t):
    h = 1e-5
    a, b = max(0.0, t - h), min(1.0, t + h)
    return sub(f(b), f(a))


def _intersect(p0, d0, p1, d1):
    den = cross(d0, d1)
    if abs(den) < 1e-12:
        return None
    s = cross(sub(p1, p0), d1) / den
    return add(p0, mul(d0, s))


def _dist_seg(p, a, b):
    ab = sub(b, a)
    L = dot(ab, ab)
    if L < 1e-12:
        return norm(sub(p, a))
    t = max(0.0, min(1.0, dot(sub(p, a), ab) / L))
    return norm(sub(p, add(a, mul(ab, t))))


def _quad_dist(p, p0, c, p1):
    # distance from p to the quadratic, by dense sampling (spans are short)
    best = 1e18
    prev = p0
    for i in range(1, 17):
        t = i / 16.0
        u = 1 - t
        q = (u * u * p0[0] + 2 * u * t * c[0] + t * t * p1[0],
             u * u * p0[1] + 2 * u * t * c[1] + t * t * p1[1])
        best = min(best, _dist_seg(p, prev, q))
        prev = q
    return best


def fit(f, t0, t1, out, depth=0):
    """Append points fitting f over [t0, t1] (excluding f(t0)) to out."""
    p0, p1 = f(t0), f(t1)
    d0, d1 = _deriv(f, t0), _deriv(f, t1)
    probes = [f(t0 + (t1 - t0) * s) for s in (0.25, 0.5, 0.75)]
    chord = sub(p1, p0)
    if depth > 18:
        raise GlyphError("fit did not converge near %r" % (p0,))
    if norm(chord) < 1e-6:
        if all(norm(sub(q, p0)) < 1e-6 for q in probes):
            return                      # genuinely degenerate span
        tm = (t0 + t1) / 2              # a closed curve: split it open
        fit(f, t0, tm, out, depth + 1)
        fit(f, tm, t1, out, depth + 1)
        return
    # straight?
    if all(_dist_seg(q, p0, p1) < FIT_TOL * 0.5 for q in probes):
        out.append((p1[0], p1[1], True))
        return
    turn = angle_between(d0, d1) if norm(d0) > 1e-12 and norm(d1) > 1e-12 else 180
    c = _intersect(p0, d0, p1, d1)
    if (c is not None and turn <= MAX_SPAN_DEG
            and dot(sub(c, p0), d0) > 0 and dot(sub(p1, c), d1) > 0
            and all(_quad_dist(q, p0, c, p1) < FIT_TOL for q in probes)):
        out.append((c[0], c[1], False))
        out.append((p1[0], p1[1], True))
        return
    tm = (t0 + t1) / 2
    fit(f, t0, tm, out, depth + 1)
    fit(f, tm, t1, out, depth + 1)


def check_cusps(piece, tp, pen, side, where):
    """The inner side of a curve folds back when its radius is under the pen
    reach; refuse such strokes instead of emitting a looped contour."""
    if piece.straight:
        return
    f = _offset_fn(piece, tp, pen, side)
    for i in range(1, 64):
        t = i / 64.0
        if dot(_deriv(f, t), piece.d(t)) <= 0:
            raise GlyphError("%s: curve too tight for the pen (inner side folds) near %r"
                             % (where, piece.pt(t)))


def _side(pieces, pen, side, where):
    pts = []
    first = None
    for piece, tp in pieces:
        check_cusps(piece, tp, pen, side, where)
        f = _offset_fn(piece, tp, pen, side)
        p = f(0.0)
        if first is None:
            first = p
            pts.append((p[0], p[1], True))
        elif norm(sub(p, pts[-1][:2])) > 0.01:
            pts.append((p[0], p[1], True))   # width jump between pieces
        fit(f, 0.0, 1.0, pts)
    return pts


def _check_smooth(pieces, closed, where):
    seq = list(pieces) + ([pieces[0]] if closed else [])
    for (a, _), (b, _) in zip(seq, seq[1:]):
        if angle_between(a.d(1.0), b.d(0.0)) > CORNER_DEG:
            raise GlyphError("%s: corner at %r inside one stroke; draw it as two strokes"
                             % (where, a.pt(1.0)))


def signed_area(contour):
    s = 0.0
    n = len(contour)
    for i in range(n):
        x0, y0 = contour[i][:2]
        x1, y1 = contour[(i + 1) % n][:2]
        s += x0 * y1 - x1 * y0
    return s / 2.0


def orient(contour, clockwise):
    a = signed_area(contour)
    if (a < 0) != clockwise:
        contour = list(reversed(contour))
    return contour


def _cap(side_pts, centre, tangent, cap, pen, at_end):
    """Adjust one end of a side to the requested cap."""
    if cap == 'butt':
        return
    idx = -1 if at_end else 0
    t = tangent if at_end else mul(tangent, -1)
    x, y, _ = side_pts[idx]
    if cap == 'round':
        # a quarter of the pen's ellipse from this side round to the tip;
        # only one side carries the tip itself, so the joined outline has
        # no doubled point
        rel = (x - centre[0], y - centre[1])
        ns = unit((rel[0] / pen.a ** 2, rel[1] / pen.b ** 2))
        tip = cross(t, ns) > 0
        steps = 6
        pts = []
        for k in range(1, steps + (1 if tip else 0)):
            th = math.pi / 2 * k / steps
            n = (ns[0] * math.cos(th) + t[0] * math.sin(th), ns[1] * math.cos(th) + t[1] * math.sin(th))
            q = pen.support(unit(n))
            pts.append((centre[0] + q[0], centre[1] + q[1], False))
        if at_end:
            side_pts.extend(pts)
        else:
            side_pts[0:0] = list(reversed(pts))
        return
    if cap == 'square':
        e = pen.reach(t)
        p = (x + t[0] * e, y + t[1] * e, True)
    elif cap in ('h', 'v'):
        # cut along a horizontal (y = centre y) or vertical (x = centre x) line
        if cap == 'h':
            if abs(t[1]) < 1e-6:
                raise GlyphError("horizontal cut on a horizontal stroke")
            s = (centre[1] - y) / t[1]
        else:
            if abs(t[0]) < 1e-6:
                raise GlyphError("vertical cut on a vertical stroke")
            s = (centre[0] - x) / t[0]
        p = (x + t[0] * s, y + t[1] * s, True)
        if s < 0:
            # trimming: allowed only over a straight end
            neighbour = side_pts[idx - 1] if at_end else side_pts[idx + 1]
            if not neighbour[2]:
                raise GlyphError("cap cut would trim into a curve")
            side_pts[idx] = p
            return
    else:
        raise GlyphError("unknown cap %r" % cap)
    if at_end:
        side_pts.append(p)
    else:
        side_pts.insert(0, p)


def stroke_outline(path, pen, caps=('butt', 'butt'), where='?'):
    pieces = path.pieces
    if not pieces:
        raise GlyphError("%s: empty path" % where)
    _check_smooth(pieces, path.closed, where)
    left = _side(pieces, pen, +1, where)
    right = _side(pieces, pen, -1, where)
    if path.closed:
        for s in (left, right):
            if norm(sub(s[0][:2], s[-1][:2])) < 0.01:
                s.pop()
        if abs(signed_area(left)) > abs(signed_area(right)):
            outer, inner = left, right
        else:
            outer, inner = right, left
        return [orient(outer, True), orient(inner, False)]
    p_first, _ = pieces[0]
    p_last, _ = pieces[-1]
    t0 = unit(p_first.d(0.0))
    t1 = unit(p_last.d(1.0))
    for s in (left, right):
        _cap(s, p_first.pt(0.0), t0, caps[0], pen, at_end=False)
        _cap(s, p_last.pt(1.0), t1, caps[1], pen, at_end=True)
    contour = left + list(reversed(right))
    return [orient(contour, True)]


def fill_outline(path, where='?'):
    """The closed centre line itself as a filled shape (dots, solid blocks)."""
    if not path.closed:
        raise GlyphError("%s: fill needs a closed path" % where)
    pts = []
    for piece, _ in path.pieces:
        f = piece.pt
        if not pts:
            p = f(0.0)
            pts.append((p[0], p[1], True))
        fit(f, 0.0, 1.0, pts)
    if norm(sub(pts[0][:2], pts[-1][:2])) < 0.01:
        pts.pop()
    return [orient(pts, True)]


def polygon(points, clockwise=True):
    return orient([(float(x), float(y), True) for x, y in points], clockwise)
