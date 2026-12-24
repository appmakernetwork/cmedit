"""TrueType hinting, vertical only (an autohinter for these outlines).

Modern rasterisers (FreeType's v40 interpreter, DirectWrite) honour
TrueType instructions only in y, so that is all this does:

  1. Zones. The control value table holds the font's alignment heights
     (baseline, x-height, cap height, ascender, descender, the cell top and
     bottom, the accent zones) and each one's overshoot. The prep program
     rounds every flat height to the pixel grid and places each overshoot
     at the rounded flat height plus its own rounded distance from it, so
     the 10-12 unit overshoot is zero pixels below about 42 ppem and one
     pixel above: an o is never a pixel taller than an x by accident.
     Every on-curve point on a horizontal edge at a zone height is moved
     to its zone (MIAP).
  2. Horizontal stems. Two edges facing each other with ink between them
     (the bottom of a bar under the top of the same bar) are a stem. Its
     second edge is placed from the first at the rounded original
     distance, at least one pixel (MDRP). A stem neither of whose edges is
     on a zone (H's crossbar, the box-drawing lines) has its bottom rounded
     where it falls (MDAP), so the same bar in different glyphs lands on
     the same pixel row and box drawing still joins.
  3. Everything else follows by interpolation (IUP[y]).

Each glyph's program pushes all its arguments at once (none of the
instructions used pushes anything), then runs. No function definitions,
no twilight points, no storage.
"""

import struct

# --- zones -----------------------------------------------------------------

def zones(m):
    """[(flat height, [overshoot heights])]: the alignment heights. A font's
    metrics may give its overshoots and its accent heights (mark_zones)."""
    o = m.get('overshoot', 10)
    co = m.get('cap_overshoot', 12)
    return [
        (0, [-o, -co]),                  # baseline; lowercase, caps/digits overshoot
        (m['xheight'], [m['xheight'] + o]),
        (m['cap'], [m['cap'] + co]),
        (m['ascender'], [m['ascender'] + o]),
        (m['descender'], [m['descender'] - 8, m['descender'] - o]),
        (m['descent'], []),              # cell bottom (blocks, box drawing, ◘ ◙)
        (m['ascent'], []),               # cell top
    ] + [(z, []) for z in m.get('mark_zones', (590, 730, 742, 842))]   # accents


def cvt_table(m):
    """(cvt values, {height: cvt index}, [(flat index, [overshoot indices])])."""
    vals, index, groups = [], {}, []
    for flat, ovs in zones(m):
        fi = len(vals)
        vals.append(flat)
        index[flat] = fi
        oi = []
        for o in ovs:
            index.setdefault(o, len(vals))
            oi.append(len(vals))
            vals.append(o)
        groups.append((fi, oi))
    return vals, index, groups


# --- bytecode --------------------------------------------------------------

SVTCA_Y = 0x00
SRP0 = 0x10
RCVT, WCVTP = 0x45, 0x44
ADD, SUB = 0x60, 0x61
ROUND_GRAY = 0x68
SCVTCI = 0x1D
ALIGNRP = 0x3C
MIAP = 0x3E           # no rounding: the prep already rounded the cvt
MDAP_RND = 0x2F
IUP_Y = 0x30
MDRP_STEM = 0xC0 | 0x10 | 0x08 | 0x04      # set rp0, keep min distance, round, grey


def push(values):
    """Push instructions for values, first value deepest."""
    out = bytearray()
    i = 0
    while i < len(values):
        chunk = values[i:i + 255]
        if all(0 <= v <= 255 for v in chunk):
            out += bytes([0x40, len(chunk)]) + bytes(chunk)          # NPUSHB
        else:
            out += bytes([0x41, len(chunk)]) + b''.join(struct.pack('>h', v) for v in chunk)
        i += len(chunk)
    return bytes(out)


class Program:
    """Instructions whose arguments are all pushed up front."""

    def __init__(self):
        self.ops = []            # [(args in push order, opcode)]

    def op(self, code, *args):
        self.ops.append((list(args), code))

    def assemble(self):
        stack = []
        for args, _ in reversed(self.ops):
            stack += args
        code = push(stack) + bytes(c for _, c in self.ops)
        return code, len(stack)


def prep_program(groups):
    out = bytearray()
    out += push([2000]) + bytes([SCVTCI])           # cut-in: always use the cvt
    for fi, ois in groups:
        for oi in ois:
            # cvt[o] = round(cvt[f]) + round(cvt[o] - cvt[f])
            out += push([oi, oi]) + bytes([RCVT]) + push([fi]) + bytes([RCVT, SUB, ROUND_GRAY])
            out += push([fi]) + bytes([RCVT, ROUND_GRAY, ADD, WCVTP])
    for fi, _ in groups:
        out += push([fi, fi]) + bytes([RCVT, ROUND_GRAY, WCVTP])
    return bytes(out)


# --- edges and stems -------------------------------------------------------

TOL = 2                  # a point is on a zone within this many units
STEM_MAX = 230           # thicker than this is not a horizontal stem
OVERLAP = 20             # edges must overlap horizontally by this much


class Edge:
    def __init__(self, y, d, pts, x0, x1):
        self.y, self.d, self.pts, self.x0, self.x1 = y, d, pts, x0, x1


def edges(contours):
    """Horizontal edges: runs of on-curve points at one y whose neighbours
    on that side run horizontally. d = +1: ink below (a top edge, since
    outer contours run clockwise); d = -1: ink above (a bottom edge)."""
    found = []
    base = 0
    for c in contours:
        n = len(c)
        for i, (x, y, on) in enumerate(c):
            if not on:
                continue
            p, q = c[i - 1], c[(i + 1) % n]
            if q[1] == y and q[0] != x:
                d = 1 if q[0] > x else -1
            elif p[1] == y and p[0] != x:
                d = 1 if x > p[0] else -1
            else:
                continue
            xs = [x] + [t[0] for t in (p, q) if t[1] == y]
            found.append((y, d, base + i, min(xs), max(xs)))
        base += n
    # merge points of one edge: same y and direction, touching x spans
    found.sort()
    out = []
    for y, d, pi, x0, x1 in found:
        for e in out:
            if e.y == y and e.d == d and x0 <= e.x1 + 1 and x1 >= e.x0 - 1:
                e.pts.append(pi)
                e.x0, e.x1 = min(e.x0, x0), max(e.x1, x1)
                break
        else:
            out.append(Edge(y, d, [pi], x0, x1))
    return out


def _winding(polys, x, y):
    w = 0
    for pl in polys:
        for (ax, ay), (bx, by) in zip(pl, pl[1:] + pl[:1]):
            if (ay <= y < by) or (by <= y < ay):
                if ax + (y - ay) * (bx - ax) / (by - ay) > x:
                    w += 1 if by > ay else -1
    return w


def visible(es, contours):
    """Edges with ink on one side only somewhere along them. Strokes
    overlap rather than merge, so a stroke's end can lie inside another
    (┼'s vertical halves meet inside its bar): such an edge is no edge of
    the glyph and must not be paired into a stem."""
    from .spacing import _flatten
    polys = [_flatten(c) for c in contours]
    out = []
    for e in es:
        n = 7
        xs = [e.x0 + 2 + (e.x1 - e.x0 - 4) * k / (n - 1) for k in range(n)] if e.x1 - e.x0 > 4 \
            else [(e.x0 + e.x1) / 2]
        if any(_winding(polys, x, e.y + 3 * e.d) == 0 for x in xs):
            out.append(e)
    return out


def stems(es):
    """(bottom edge, top edge) pairs: a bottom-of-ink edge and the nearest
    top-of-ink edge above it that it overlaps horizontally (by three
    quarters of the narrower edge, or all of it when that is shorter than
    OVERLAP)."""
    out = []
    for b in es:
        if b.d != -1:
            continue
        best = None
        for t in es:
            if t.d != 1 or not 0 < t.y - b.y <= STEM_MAX:
                continue
            # most of the narrower edge must lie over the other: a bar's
            # end that only grazes a vertical stroke's end is no stem
            narrow = min(b.x1 - b.x0, t.x1 - t.x0)
            need = min(OVERLAP, narrow) if narrow < OVERLAP else max(OVERLAP, 0.75 * narrow)
            if min(b.x1, t.x1) - max(b.x0, t.x0) < need:
                continue
            if best is None or t.y < best.y:
                best = t
        if best is not None:
            out.append((b, best))
    return out


def glyph_program(contours, cvt_index):
    """Instructions for one glyph (b'' for an empty or edgeless glyph)."""
    if not contours:
        return b'', 0
    es = visible(edges(contours), contours)
    if not es:
        return b'', 0
    P = Program()
    P.op(SVTCA_Y)
    touched = set()          # edge ids placed

    def on_zone(y):
        h = min(cvt_index, key=lambda h: abs(y - h))
        return cvt_index[h] if abs(y - h) <= TOL else None

    for e in es:
        ci = on_zone(e.y)
        if ci is None:
            continue
        for p in e.pts:
            P.op(MIAP, p, ci)
        touched.add(id(e))

    def align_rest(e):
        for p in e.pts[1:]:
            P.op(ALIGNRP, p)

    for b, t in sorted(stems(es), key=lambda s: s[0].y):
        tb, tt = id(b) in touched, id(t) in touched
        if tb and tt:
            continue
        if tb or tt:
            ref, mov = (b, t) if tb else (t, b)
            P.op(SRP0, ref.pts[0])
            P.op(MDRP_STEM, mov.pts[0])
            align_rest(mov)
            touched.add(id(mov))
            continue
        # a floating stem: its bottom rounds where it falls, the same in
        # every glyph (interpolating between zones would differ by glyph
        # and break box drawing's joins)
        P.op(MDAP_RND, b.pts[0])
        align_rest(b)
        P.op(MDRP_STEM, t.pts[0])
        align_rest(t)
        touched.add(id(b))
        touched.add(id(t))

    P.op(IUP_Y)
    return P.assemble()


GASP = struct.pack('>HHHH', 1, 1, 0xFFFF, 0x000F)     # grid-fit + smooth, symmetric, every size
