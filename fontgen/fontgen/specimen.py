"""Specimen and proof sheets as SVG, rendered to PNG by resvg with only our
font loaded (an independent TrueType reader and rasteriser)."""

import os
import re
import subprocess
from xml.sax.saxutils import escape


def _contour_d(c):
    """TrueType quadratic contour -> SVG path data (implied on-points)."""
    n = len(c)
    start = next((i for i, p in enumerate(c) if p[2]), None)
    if start is None:  # all off-curve: start at an implied midpoint
        p, q = c[0], c[1]
        c = [((p[0] + q[0]) / 2, (p[1] + q[1]) / 2, True)] + c[1:] + [c[0]]
        start, n = 0, len(c)
    pts = c[start:] + c[:start]
    d = ['M%g %g' % (pts[0][0], -pts[0][1])]
    i = 1
    pend = None
    for p in pts[1:] + [pts[0]]:
        if p[2]:
            d.append(('Q%g %g %g %g' % (pend[0], -pend[1], p[0], -p[1])) if pend else ('L%g %g' % (p[0], -p[1])))
            pend = None
        else:
            if pend:
                mx, my = (pend[0] + p[0]) / 2, (pend[1] + p[1]) / 2
                d.append('Q%g %g %g %g' % (pend[0], -pend[1], mx, -my))
            pend = p
    return ' '.join(d) + ' Z'


def glyph_d(contours):
    return ' '.join(_contour_d(c) for c in contours)


def proof_svg(glyphs, m, cols=5, scale=0.42):
    """Big outlines with metric lines and points: one cell per glyph."""
    cw, ch = m['advance'], m['ascent'] - m['descent']
    pad = 40
    gl = [g for g in glyphs if g.name not in ('.notdef', 'space')]
    cw = max(g.advance for g in gl)          # wide glyphs get a wide slot
    rows = (len(gl) + cols - 1) // cols
    W = int(cols * (cw + pad) * scale + pad * scale)
    H = int(rows * (ch + pad + 60) * scale + pad * scale)
    out = ['<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d">' % (W, H),
           '<rect width="100%" height="100%" fill="#fff"/>']
    for i, g in enumerate(gl):
        x0 = pad + (i % cols) * (cw + pad)
        y0 = pad + (i // cols) * (ch + pad + 60) + m['ascent']
        out.append('<g transform="scale(%g) translate(%g %g)">' % (scale, x0, y0))
        out.append('<rect x="0" y="%d" width="%d" height="%d" fill="#f4f4f4" stroke="#ccc"/>'
                   % (-m['ascent'], g.advance, ch))
        for y, col in ((0, '#d55'), (m['xheight'], '#5a5'), (m['cap'], '#55d'),
                       (m['ascender'], '#aaa'), (m['descender'], '#aaa')):
            out.append('<line x1="0" x2="%d" y1="%d" y2="%d" stroke="%s" stroke-width="2"/>'
                       % (g.advance, -y, -y, col))
        out.append('<path d="%s" fill="#222" fill-opacity="0.82" fill-rule="nonzero"/>' % glyph_d(g.contours))
        out.append('<path d="%s" fill="none" stroke="#e40" stroke-width="1.5"/>' % glyph_d(g.contours))
        for c in g.contours:
            for x, y, on in c:
                if on:
                    out.append('<circle cx="%d" cy="%d" r="4" fill="#06c"/>' % (x, -y))
                else:
                    out.append('<circle cx="%d" cy="%d" r="3.5" fill="none" stroke="#c0c" stroke-width="1.5"/>' % (x, -y))
        npts = sum(len(c) for c in g.contours)
        out.append('<text x="0" y="%d" font-family="monospace" font-size="34" fill="#444">%s  %s  %dpt</text>'
                   % (-m['descent'] + 45, escape(g.name), ' '.join('U+%04X' % c for c in g.codepoints), npts))
        out.append('</g>')
    out.append('</svg>')
    return '\n'.join(out)


def text_svg(family, lines, sizes, fg, bg, width=1400, leading=1.25):
    """leading 1.05 (the cell height in ems) sets lines solid, as a
    terminal grid does: box drawing must then join vertically."""
    y = 20
    out = []
    for s in sizes:
        for ln in lines:
            y += s * leading
            out.append('<text x="16" y="%.2f" font-family="%s" font-size="%d" fill="%s" xml:space="preserve">%s</text>'
                       % (y, family, s, fg, escape(ln)))
        y += 8
    head = ('<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d">'
            '<rect width="100%%" height="100%%" fill="%s"/>' % (width, y + 20, bg))
    return head + '\n'.join(out) + '</svg>'


def render(svg, png, font, system_fonts=False):
    """Render with resvg. Text sheets load only our font (a missing glyph
    shows as missing, never as a fallback); proofs may use system fonts for
    their labels."""
    tmp = png[:-4] + '.svg'
    with open(tmp, 'w', encoding='utf-8') as f:
        f.write(svg)
    cmd = ['resvg', '--use-font-file', font, tmp, png]
    if not system_fonts:
        cmd.insert(1, '--skip-system-fonts')
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode:
        raise RuntimeError(r.stderr)
    missing = sorted(set(re.findall(r'with a (.)/U\+', r.stderr)))
    if missing:
        print('  %s: not in font: %s' % (os.path.basename(png), ' '.join(missing)))
    return png
