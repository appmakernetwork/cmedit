#!/usr/bin/env python3
"""Find strokes that do not join cleanly.

Every glyph is a union of overlapping pen strokes. Where a stroke ends in
another one, its flat end (a butt, square, or horizontal or vertical cut)
should be either wholly inside the other stroke or wholly outside. One
that is partly covered leaves a corner poking out of the join, or a notch
beside it. Both are visible at large sizes and blur the join at small ones.

For each flat end, sample just beyond its face and measure how much of
it is exposed beside a covered part. Report every end whose longest
exposed run is more than TOLERANCE units, unless ALLOWED lists it with
the reason it is drawn that way. A glyph that cannot be drawn is an
error too.

    python3 fontgen/check_joins.py                # every variant, Regular
    CMEDIT_FONT_WEIGHT=bold python3 fontgen/check_joins.py
    python3 fontgen/check_joins.py --all          # both weights
    python3 fontgen/check_joins.py --sheet out/joins.png

Exits with status 1 when any join is reported.
"""
import argparse
import importlib
import math
import os
import pkgutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

from fontgen import glyphs as G          # noqa: E402
from fontgen import geom                 # noqa: E402
from fontgen.params import IS_BOLD       # noqa: E402

TOLERANCE = 4.0      # font units exposed beside a covered part
SAMPLES = 64

# Ends that are partly covered by design: (weight, variant label, glyph)
# -> (why, how many such ends). None matches any weight or variant. A glyph
# with more partly covered ends than listed is reported in full.
_OVERSHOOT = ('a round overshoots the flat end of the stem it springs '
              'from, as in every n or b: the step is the overshoot')
ALLOWED = {}
for _name in ('b', 'd', 'g', 'm', 'n', 'p', 'q', 'r', 'u', 'uni207F'):
    for _label in ('Mono', 'Mono Italic', 'Sans'):
        ALLOWED[('Bold', _label, _name)] = (_OVERSHOOT, 1)
ALLOWED[('Bold', 'Fine', 'r')] = (_OVERSHOOT, 1)
ALLOWED[('Bold', 'Fine Italic', 'r')] = (_OVERSHOOT, 1)
for _label in ('Mono', 'Mono Italic', 'Sans'):
    ALLOWED[('Regular', _label, 'ae')] = (_OVERSHOOT + " (æ's e under its a's stem)", 2)
ALLOWED[(None, None, 'uni1E9E')] = (
    "ẞ's diagonal is cut level with the bowl bar's lower edge and lies "
    "flush along it: nothing stands out, the face only coincides with an edge", 1)


def allowed(weight, label, name):
    for key in ((weight, label, name), (weight, None, name), (None, label, name),
                (None, None, name)):
        if key in ALLOWED:
            return ALLOWED[key]
    return None
VARIANTS = [
    ('Mono', None),
    ('Mono Italic', ('mono_italic',)),
    ('Sans', 'prop'),
    ('Fine', 'fine'),
    ('Fine Italic', ('fine_italic', 'fine')),
]
FLAT = ('butt', 'square', 'h', 'v')


def flatten(contour, steps=8):
    """TrueType quadratic contour -> polygon (implied on-curve midpoints)."""
    pts = contour
    n = len(pts)
    if n == 0:
        return []
    start = next((i for i, p in enumerate(pts) if p[2]), None)
    if start is None:
        # all off-curve: start at an implied midpoint
        a, b = pts[0], pts[1 % n]
        pts = [((a[0] + b[0]) / 2, (a[1] + b[1]) / 2, True)] + pts[1:] + [pts[0]]
        start, n = 0, len(pts)
    seq = pts[start:] + pts[:start]
    out = [seq[0][:2]]
    prev = seq[0][:2]
    i = 1
    while i <= len(seq):
        p = seq[i % len(seq)]
        if p[2]:
            out.append(p[:2])
            prev = p[:2]
            i += 1
            continue
        q = seq[(i + 1) % len(seq)]
        end = q[:2] if q[2] else ((p[0] + q[0]) / 2, (p[1] + q[1]) / 2)
        for k in range(1, steps + 1):
            t = k / steps
            u = 1 - t
            out.append((u * u * prev[0] + 2 * u * t * p[0] + t * t * end[0],
                        u * u * prev[1] + 2 * u * t * p[1] + t * t * end[1]))
        prev = end
        i += 2 if q[2] else 1
    return out[:-1] if out[0] == out[-1] else out


def winding(poly, x, y):
    w = 0
    n = len(poly)
    for i in range(n):
        x0, y0 = poly[i]
        x1, y1 = poly[(i + 1) % n]
        if y0 <= y < y1 or y1 <= y < y0:
            xi = x0 + (y - y0) * (x1 - x0) / (y1 - y0)
            if xi > x:
                w += 1 if y1 > y0 else -1
    return w


def inside(polys, x, y):
    return sum(winding(p, x, y) for p in polys) != 0


class Recorder:
    """Wrap G.chain and G.stroke to note each open stroke's flat ends as
    (contour index, point a, point b, outward direction)."""

    def __init__(self):
        self.ends = {}
        orig = geom.stroke_outline
        rec = self

        def stroke_outline(path, pen, caps=('butt', 'butt'), where='?'):
            contours = orig(path, pen, caps, where)
            rec.last = (path, caps, contours, pen)
            return contours
        G.stroke_outline = stroke_outline
        orig_chain, orig_stroke = G.G.chain, G.G.stroke

        def wrap(method):
            def run(g, *args, **kw):
                rec.last = None
                before = len(g.contours)
                method(g, *args, **kw)
                if rec.last and len(g.contours) == before + 1 and not rec.last[0].closed:
                    rec.note(g, before)
            return run
        G.G.chain = wrap(orig_chain)
        G.G.stroke = wrap(orig_stroke)

    def note(self, g, index):
        path, caps, (contour,), pen = self.last
        # a face's corners are within a pen's reach of the centre line's
        # end (cuts and tapers aside): on a curving stroke the points
        # furthest along `out` can be elsewhere on the outline
        near = 2.0 * max(pen.a, pen.b) + 4.0
        pieces = path.pieces
        ends = []
        for at_end, cap in ((False, caps[0]), (True, caps[1])):
            if cap not in FLAT:
                continue
            piece = pieces[-1][0] if at_end else pieces[0][0]
            t = 1.0 if at_end else 0.0
            centre = piece.pt(t)
            d = geom.unit(piece.d(t))
            out = d if at_end else geom.mul(d, -1)
            if cap == 'h':
                out = (0.0, 1.0 if out[1] > 0 else -1.0)
            elif cap == 'v':
                out = (1.0 if out[0] > 0 else -1.0, 0.0)
            # the two outline points on the face: furthest along `out`
            # among the points nearest the centre line's end
            pts = sorted(range(len(contour)),
                         key=lambda i: -geom.dot(geom.sub(contour[i][:2], centre), out)
                         + 0.001 * geom.norm(geom.sub(contour[i][:2], centre)))
            face = []
            for i in pts:
                p = contour[i]
                if not p[2] or geom.norm(geom.sub(p[:2], centre)) > near:
                    continue
                along = geom.dot(geom.sub(p[:2], centre), out)
                if face and abs(along - face[0][1]) > 1.0:
                    break
                face.append((i, along))
                if len(face) == 2:
                    break
            if len(face) == 2:
                ends.append((index, face[0][0], face[1][0], out))
        g._ends = getattr(g, '_ends', []) + ends


def glyph_ends(name, fn, cps, cells):
    g = G.G(name, G.M['advance'] * cells, codepoints=cps, cells=cells)
    fn(g)
    return g


def resolve(name, fn):
    for v in G._variant_chain():
        vmap = G.VARIANTS.get(v)
        if vmap and name in vmap:
            return vmap[name]
    return fn


def exposed(g):
    """[(exposed length, contour, (x, y)), ...] for partly covered flat ends."""
    polys = [flatten(c) for c in g.contours]
    found = []
    for index, ia, ib, out in getattr(g, '_ends', []):
        c = g.contours[index]
        a, b = c[ia][:2], c[ib][:2]
        others = polys[:index] + polys[index + 1:]
        cover = []
        for k in range(SAMPLES):
            t = (k + 0.5) / SAMPLES
            x = a[0] + (b[0] - a[0]) * t + out[0] * 2.0
            y = a[1] + (b[1] - a[1]) * t + out[1] * 2.0
            cover.append(inside(others, x, y))
        if all(cover) or not any(cover):
            continue
        step = geom.norm(geom.sub(b, a)) / SAMPLES
        # exposed runs that touch a covered part
        runs, run = [], 0
        for k, cov in enumerate(cover):
            if not cov:
                run += 1
            if cov or k == SAMPLES - 1:
                if run:
                    runs.append(run)
                run = 0
        # a run at one end of the face that reaches the face's corner is
        # the protrusion; report the longest exposed run
        length = max(runs) * step
        if length > TOLERANCE:
            mid = ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2)
            found.append((length, index, mid, (a, b)))
    return found


def raster(polys, scale, box):
    """Nonzero fill of polygons in font units -> numpy coverage, y down."""
    import numpy as np
    x0, y0, x1, y1 = box
    w, h = int((x1 - x0) * scale), int((y1 - y0) * scale)
    img = np.zeros((h, w), dtype=np.float32)
    edges = []
    for poly in polys:
        n = len(poly)
        for i in range(n):
            a, b = poly[i], poly[(i + 1) % n]
            edges.append(((a[0] - x0) * scale, (y1 - a[1]) * scale,
                          (b[0] - x0) * scale, (y1 - b[1]) * scale))
    e = np.array(edges, dtype=np.float64)
    xs = np.arange(w) + 0.5
    for sub in range(4):
        for row in range(h):
            y = row + (sub + 0.5) / 4
            hit = ((e[:, 1] <= y) & (e[:, 3] > y)) | ((e[:, 3] <= y) & (e[:, 1] > y))
            if not hit.any():
                continue
            ee = e[hit]
            xi = ee[:, 0] + (y - ee[:, 1]) * (ee[:, 2] - ee[:, 0]) / (ee[:, 3] - ee[:, 1])
            d = np.where(ee[:, 3] > ee[:, 1], 1, -1)
            order = np.argsort(xi)
            xi, d = xi[order], d[order]
            wind = np.cumsum(d)
            for k in range(len(xi) - 1):
                if wind[k] != 0:
                    img[row] += ((xs > xi[k]) & (xs <= xi[k + 1])) * 0.25
    return img


def sheet(items, path, scale=0.3):
    """items: (title, glyph, [(face a, face b)])"""
    from PIL import Image, ImageDraw
    import numpy as np
    box = (-150, -320, 750, 1020)
    cw, ch = int(900 * scale), int(1340 * scale) + 18
    cols = 6
    rows = (len(items) + cols - 1) // cols
    out = Image.new('RGB', (cols * cw, max(rows, 1) * ch), (255, 255, 255))
    d = ImageDraw.Draw(out)
    for n, (title, g, faces) in enumerate(items):
        ox, oy = (n % cols) * cw, (n // cols) * ch
        cov = raster([flatten(c) for c in g.contours], scale, box)
        tile = Image.fromarray((255 - np.clip(cov, 0, 1) * 255).astype('uint8')).convert('RGB')
        out.paste(tile, (ox, oy + 18))
        for a, b in faces:
            pa = (ox + (a[0] - box[0]) * scale, oy + 18 + (box[3] - a[1]) * scale)
            pb = (ox + (b[0] - box[0]) * scale, oy + 18 + (box[3] - b[1]) * scale)
            d.line([pa, pb], fill=(230, 30, 30), width=2)
        d.text((ox + 4, oy + 2), title, fill=(0, 0, 0))
    out.save(path)


def load_modules():
    importlib.import_module('fontgen.glyphs.notdef')
    for mod in sorted(m.name for m in pkgutil.iter_modules(G.__path__)):
        if mod not in ('notdef', 'common'):
            importlib.import_module('fontgen.glyphs.' + mod)


ERRORS = []


def check(only=None, variant_label=None, every=False):
    rec = Recorder()
    load_modules()
    import fontgen.fine  # noqa: F401  (registers Fine metrics and pens)
    report = []
    for label, variant in VARIANTS:
        if variant_label and label != variant_label:
            continue
        G.set_variant(variant)
        for name, (cps, fn, cells) in G.REGISTRY.items():
            if only and name not in only:
                continue
            fn = resolve(name, fn)
            if any(0x2500 <= cp <= 0x259F for cp in cps) or cells > 1:
                continue      # box drawing, blocks and emoji tile by design
            try:
                g = glyph_ends(name, fn, cps, cells)
            except Exception as e:
                # a glyph that cannot be drawn fails the build too: say so
                # here rather than passing it as clean
                if not every:
                    ERRORS.append((label, name, '%s: %s' % (type(e).__name__, e)))
                continue
            if every:
                report.append((label, name, g))
                continue
            found = exposed(g)
            ok = allowed('Bold' if IS_BOLD else 'Regular', label, name)
            if ok and len(found) <= ok[1]:
                continue
            for length, index, mid, face in found:
                chars = ''.join(chr(c) for c in cps[:1])
                src = '%s:%d' % (fn.__module__.split('.')[-1], fn.__code__.co_firstlineno)
                report.append((label, name, chars, length, index, mid, face, g, src))
        G.set_variant(None)
    del rec
    return report


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--all', action='store_true', help='check Regular and Bold')
    ap.add_argument('--only', nargs='*', help='glyph names')
    ap.add_argument('--sheet', help='write a PNG of the reported glyphs')
    ap.add_argument('--variant', help='check one variant label, such as Fine')
    a = ap.parse_args()
    if a.all:
        status = 0
        for weight in ('regular', 'bold'):
            env = dict(os.environ, CMEDIT_FONT_WEIGHT=weight)
            cmd = [sys.executable, os.path.abspath(__file__)] + (['--only'] + a.only if a.only else [])
            if a.variant:
                cmd += ['--variant', a.variant]
            if a.sheet:
                root, ext = os.path.splitext(a.sheet)
                cmd += ['--sheet', root + '-' + weight + ext]
            status |= subprocess.run(cmd, env=env).returncode
        sys.exit(status)
    weight = 'Bold' if IS_BOLD else 'Regular'
    report = check(set(a.only) if a.only else None, a.variant)
    report.sort(key=lambda r: (r[0], r[1]))
    if a.sheet and a.only:
        # draw the named glyphs whether or not they are reported
        shown = check(set(a.only), a.variant, every=True)
        faces = {}
        for label, name, chars, length, index, mid, face, g, src in report:
            faces.setdefault((label, name), []).append(face)
        sheet([('%s %s' % (label, name), g, faces.get((label, name), []))
               for label, name, g in shown], a.sheet)
    elif a.sheet:
        tiles = {}
        for label, name, chars, length, index, mid, face, g, src in report:
            tiles.setdefault((label, name), (g, []))[1].append(face)
        sheet([('%s %s' % k, g, faces) for k, (g, faces) in tiles.items()], a.sheet)
    for label, name, chars, length, index, mid, face, g, src in report:
        print('%-7s %-12s %-14s %-3s exposed %5.1f at (%.0f, %.0f) stroke %d  %s'
              % (weight, label, name, chars, length, mid[0], mid[1], index, src))
    for label, name, err in ERRORS:
        print('%-7s %-12s %-14s     cannot be drawn: %s' % (weight, label, name, err))
    print('%s: %d partly covered stroke ends, %d glyph errors'
          % (weight, len(report), len(ERRORS)))
    sys.exit(1 if report or ERRORS else 0)


if __name__ == '__main__':
    main()
