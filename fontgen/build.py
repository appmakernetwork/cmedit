#!/usr/bin/env python3
"""Build the fonts (Regular, Bold, Italic, Bold Italic) and specimen sheets.

    python3 fontgen/build.py [--out DIR] [--no-sheets] [--styles-only]

Writes DIR/<Family>-{Regular,Bold,Italic,BoldItalic}.ttf and specimen sheets.
DIR defaults to fontgen/out.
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

from fontgen import glyphs as G                      # noqa: E402
from fontgen.params import M, FAMILY, IS_BOLD, UI_SYMBOLS        # noqa: E402
from fontgen import ttf, specimen, spacing           # noqa: E402

SANS = 'CMeDit Sans'      # the proportional variant
FINE = 'CMeDit Fine'      # the text face for small sizes (docs/fine-brief.md)

FINE_ITALIC_DEG = 9.5
MONO_ITALIC_DEG = 10.0

SAMPLE = [
    'THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG.',
    'the quick brown fox jumps over the lazy dog.',
    'The Quick Brown Fox Jumps Over The Lazy Dog.',
    'abcdefghijklmnopqrstuvwxyz ABCDEFGHIJKLMNOPQRSTUVWXYZ',
    'minimum illicit jjj {O0Q} g@ge.am ┼──┼',
    'emoji: 😂 ❤ 🤣 👍 😭  ♥ in text: i ❤ dos',
]
COMPARE_WITH = 'DejaVu Sans Mono'


# what "complete" means for this font (plan 0048): every character a DOS
# screen could show (code page 437, which includes printable ASCII),
# Latin-1, the 30 most used emoji, and EXTRA below (the rest of
# Windows-1252, Latin Extended-A, Romanian, dashes, spaces, symbols)
TOP30_EMOJI = [0x1F602, 0x2764, 0x1F923, 0x1F44D, 0x1F62D, 0x1F64F, 0x1F618, 0x1F970,
               0x1F60D, 0x1F60A, 0x1F389, 0x1F601, 0x1F495, 0x1F97A, 0x1F605, 0x1F525,
               0x263A, 0x1F926, 0x2665, 0x1F937, 0x1F644, 0x1F606, 0x1F917, 0x1F609,
               0x1F382, 0x1F914, 0x1F44F, 0x1F642, 0x1F633, 0x1F973]


# beyond the DOS screen: what text and an editor's file browser commonly show
EXTRA = {
    'editor controls': sorted(UI_SYMBOLS),
    'Windows-1252': [0x20AC, 0x2030, 0x2039, 0x203A, 0x2122, 0x2020, 0x2021],
    'Latin Extended-A': list(range(0x0100, 0x0180)),
    'Romanian': [0x0218, 0x0219, 0x021A, 0x021B],
    'capital sharp s': [0x1E9E],
    'maths': [0x2212, 0x2260, 0x2032, 0x2033],
    'dashes': [0x2010, 0x2011, 0x2012, 0x2015],
    'spaces': [0x2002, 0x2003, 0x2007, 0x2008, 0x2009, 0x200A, 0x202F],
    'symbols': [0x2713, 0x2717, 0x25CF, 0x21B5, 0x2196, 0x2197, 0x2198, 0x2199, 0xFFFD],
}


def required_codepoints():
    req = {}
    for b in range(1, 256):
        ch = bytes([b]).decode('cp437')
        req.setdefault(ord(ch), 'CP437')
    # the DOS glyphs for the control codes, which Python's cp437 codec maps to controls
    for cp in [0x263A, 0x263B, 0x2665, 0x2666, 0x2663, 0x2660, 0x2022, 0x25D8, 0x25CB,
               0x25D9, 0x2642, 0x2640, 0x266A, 0x266B, 0x263C, 0x25BA, 0x25C4, 0x2195,
               0x203C, 0x00B6, 0x00A7, 0x25AC, 0x21A8, 0x2191, 0x2193, 0x2192, 0x2190,
               0x221F, 0x2194, 0x25B2, 0x25BC, 0x2302]:
        req.setdefault(cp, 'CP437')
    for cp in range(0x20, 0x7F):
        req[cp] = 'ASCII'
    for cp in range(0xA0, 0x100):
        req[cp] = 'Latin-1'
    for cp in TOP30_EMOJI:
        req.setdefault(cp, 'emoji')
    for kind, cps in EXTRA.items():
        for cp in cps:
            req.setdefault(cp, kind)
    # control codes are not drawn
    return {cp: k for cp, k in req.items() if cp >= 0x20 and not 0x7F <= cp < 0xA0}


def coverage(glyphs):
    have = {cp for g in glyphs for cp in g.codepoints}
    missing = {}
    for cp, kind in sorted(required_codepoints().items()):
        if cp not in have:
            missing.setdefault(kind, []).append(cp)
    return missing


def _is_upright_decor(name, cps):
    """Box drawing, blocks, geometric shapes and 2-cell emoji stay upright.
    Checks G.REGISTRY cells (never respaced advance, which exceeds 600 on wide
    proportional letters in CMeDit Fine)."""
    reg = G.REGISTRY.get(name)
    if reg is not None and reg[2] > 1:
        return True
    return any(0x2500 <= cp <= 0x25FF or cp in UI_SYMBOLS for cp in cps)


def scale_x_built(built, sx, cx=300.0):
    """Horizontally condense (or expand) non-decorative glyphs before spacing."""
    if sx == 1.0:
        return built
    out = []
    for n, cps, cs, adv, base in built:
        if _is_upright_decor(n, cps):
            out.append((n, cps, cs, adv, base))
            continue
        scs = [[(cx + (x - cx) * sx, y, on) for x, y, on in c] for c in cs]
        out.append((n, cps, scs, adv, base))
    return out


def shear_glyphs(glyphs, deg, pivot_y):
    """Apply pure horizontal italic shear AFTER spacing & kerning so parallel
    italic stems preserve exact horizontal optical gaps at every height y."""
    if deg == 0.0:
        return glyphs
    k = math.tan(math.radians(deg))
    out = []
    for g in glyphs:
        if _is_upright_decor(g.name, g.codepoints):
            out.append(g)
            continue
        scs = [[(x + (y - pivot_y) * k, y, on) for x, y, on in c] for c in g.contours]
        out.append(ttf.TTGlyph(g.name, g.codepoints, ttf.round_contours(scs), g.advance))
    return out


def style_name(bold, italic):
    if bold and italic:
        return 'Bold Italic'
    if bold:
        return 'Bold'
    if italic:
        return 'Italic'
    return 'Regular'


def kerned_set(built):
    """Names kerned in the Sans: letters (ASCII, Latin-1; the legacy kern table holds at most 10920 pairs)
    and the punctuation that sits beside them."""
    import unicodedata
    punct = set(map(ord, '.,:;\'"-()?!/&*')) | {0x2018, 0x2019, 0x201C, 0x201D, 0xAB, 0xBB, 0x2039, 0x203A, 0x2013, 0x2014}
    names, lower = [], []
    for name, cps, _, _, _ in built:
        if not cps:
            continue
        cp = cps[0]
        cat = unicodedata.category(chr(cp))
        if (cat in ('Lu', 'Ll') and cp < 0x100) or cp in punct:
            names.append(name)
            if cat == 'Ll':
                lower.append(name)
    return names, lower


def build_mono(a, italic=False):
    """CMeDit Mono (Regular, Bold, Italic, or Bold Italic)."""
    sty = style_name(IS_BOLD, italic)
    deg = MONO_ITALIC_DEG if italic else 0.0
    if italic:
        G.set_variant(('mono_italic',))
    else:
        G.set_variant(None)
    try:
        built = G.build_all(keep_going=a.keep_going)
    finally:
        G.set_variant(None)
    built.sort(key=lambda t: (t[0] != '.notdef', min(t[1]) if t[1] else -1))
    if italic:
        # Gently condense upright shapes before slanting so italic tops/descenders
        # stay balanced inside the 600-unit monospace cell.
        built = scale_x_built(built, 0.94, cx=300.0)
    glyphs = [ttf.TTGlyph(n, cps, ttf.round_contours(cs), adv) for n, cps, cs, adv, _ in built]
    if italic:
        glyphs = shear_glyphs(glyphs, deg, pivot_y=M['xheight'] / 2.0)
    data = ttf.build(glyphs, M, FAMILY, style=sty, fixed_pitch=True,
                     hinted=not a.no_hint, italic_angle=deg)
    fname = FAMILY.replace(' ', '') + '-' + sty.replace(' ', '') + '.ttf'
    path = os.path.join(a.out, fname)
    with open(path, 'wb') as f:
        f.write(data)
    print('%s: %d glyphs, %d bytes' % (path, len(glyphs), len(data)))
    return path, glyphs


def build_sans(a):
    """The proportional variant: the variant drawings, respaced and kerned."""
    G.set_variant('prop')
    try:
        built = G.build_all(keep_going=a.keep_going)
    finally:
        G.set_variant(None)
    built.sort(key=lambda t: (t[0] != '.notdef', min(t[1]) if t[1] else -1))
    built = [(n, cps, ttf.round_contours(cs), adv, base) for n, cps, cs, adv, base in built]
    built = spacing.respace(built, lambda n: G.REGISTRY[n][2])
    glyphs = [ttf.TTGlyph(n, cps, ttf.round_contours(cs), adv) for n, cps, cs, adv, _ in built]
    names, lower = kerned_set(built)
    kern = spacing.kern_pairs({g.name: (g.contours, g.advance) for g in glyphs}, names, lower)
    data = ttf.build(glyphs, M, SANS, fixed_pitch=False, kern=kern, hinted=not a.no_hint)
    path = os.path.join(a.out, SANS.replace(' ', '') + '-Regular.ttf')
    with open(path, 'wb') as f:
        f.write(data)
    print('%s: %d glyphs, %d kerning pairs, %d bytes' % (path, len(glyphs), len(kern), len(data)))
    return path


def fine_kern_policy(kern, built):
    """Limits on the model's kerns for Fine (review r1, Fable): the model
    tucks too hard into open shapes, and FreeType scales kerning away at
    text sizes, so no pair may carry the spacing."""
    import unicodedata
    cp = {n: cps[0] for n, cps, _, _, _ in built if cps}

    def cat(n):
        return unicodedata.category(chr(cp[n])) if n in cp else ''
    tall = set('bdhkl')
    out = []
    for l, r, k in kern:
        cl, cr = cat(l), cat(r)
        ch_l, ch_r = chr(cp.get(l, 0x20)), chr(cp.get(r, 0x20))
        lo = -90                                           # overall floor
        if cl == 'Ll' and cr == 'Lu':
            continue                                       # lowercase into a capital: never
        if cr.startswith('P') or cr.startswith('S'):
            lo = -60                                       # punctuation after a letter
        if ch_l in 'cC\u00c7\u00e7' and ch_r in '-\u2013\u2014':
            lo = -30                                       # the hyphen must not enter c's mouth
        if ch_r in '?!':
            lo = -30
        quotes = '\'"\u2018\u2019\u201c\u201d'
        if (ch_l in quotes and ch_r in tall) or (ch_r in quotes and ch_l in tall):
            lo = -20                                       # a quote fuses with a stem
        if ch_l == 'F' and cr == 'Ll':
            lo = max(lo, -60)
        k = max(k, lo) if k < 0 else k
        if abs(k) >= 12:
            out.append((l, r, k))
    return out


def build_fine(a, italic=False):
    """The reading face: Fine's own drawings over the shared ones, spaced
    looser than the Sans, kerned, hinted to Fine's zones."""
    from fontgen.fine import FM, SPACING
    sty = style_name(IS_BOLD, italic)
    deg = FINE_ITALIC_DEG if italic else 0.0
    stray = sorted(set(G.VARIANTS.get('fine', {})) - set(G.REGISTRY))
    if stray:
        raise SystemExit('fine drawings for glyphs nobody registered: %s' % ' '.join(stray))
    G.set_variant(('fine_italic', 'fine') if italic else 'fine')
    try:
        built = G.build_all(keep_going=a.keep_going)
    finally:
        G.set_variant(None)
    built.sort(key=lambda t: (t[0] != '.notdef', min(t[1]) if t[1] else -1))
    if italic:
        built = scale_x_built(built, 0.96, cx=300.0)
    built = [(n, cps, ttf.round_contours(cs), adv, base) for n, cps, cs, adv, base in built]
    adj = dict(SPACING['adjust'])
    if italic:
        # Descending italic f overhangs both sides naturally along the slant axis
        adj['f'] = (-14, -28)
        adj['a'] = (0, -8)
        adj['dotlessi'] = (0, -8)
    spacing.configure(FM, SPACING['sb'], SPACING['space'], SPACING['margin'],
                      spikes=True, adjust=adj)
    try:
        built = spacing.respace(built, lambda n: G.REGISTRY[n][2])
        glyphs = [ttf.TTGlyph(n, cps, ttf.round_contours(cs), adv) for n, cps, cs, adv, _ in built]
        names, lower = kerned_set(built)
        kern = spacing.kern_pairs({g.name: (g.contours, g.advance) for g in glyphs}, names, lower)
        kern = fine_kern_policy(kern, built)
    finally:
        spacing.configure()
    if italic:
        glyphs = shear_glyphs(glyphs, deg, pivot_y=FM['xheight'] / 2.0)
    data = ttf.build(glyphs, FM, FINE, style=sty, fixed_pitch=False, kern=kern,
                     hinted=not a.no_hint, italic_angle=deg)
    fname = FINE.replace(' ', '') + '-' + sty.replace(' ', '') + '.ttf'
    path = os.path.join(a.out, fname)
    with open(path, 'wb') as f:
        f.write(data)
    print('%s: %d glyphs, %d kerning pairs, %d bytes' % (path, len(glyphs), len(kern), len(data)))
    return path


SANS_SAMPLE = SAMPLE[:4] + [
    'AVATAR Tower LTA Wave Yacht P.J. Fly, \u201cquoted\u201d \u2018yo\u2019 rr ff Ty To Te',
    'Readable text is set in a proportional face; minimum illicit filling.',
    'Il1 O0 rn m w MW \u00e0\u00e9\u00ee\u00f5\u00fc \u00c5ngstr\u00f6m Za\u017c\u00f3\u0142\u0107 g\u0119\u015bl\u0105 ja\u017a\u0144',
]


def sans_sheets(out, path):
    sizes = [12, 14, 16, 20, 24, 32, 48]
    specimen.render(specimen.text_svg(SANS, SANS_SAMPLE, sizes, '#c0c0c0', '#000000'),
                    os.path.join(out, 'sans-dark.png'), path)
    specimen.render(specimen.text_svg(SANS, SANS_SAMPLE, sizes, '#1a1a1a', '#fbfbf8'),
                    os.path.join(out, 'sans-light.png'), path)


FINE_SAMPLE = [
    'Reading speed depends on the x-height, open counters and even spacing.',
    'Il1| O0o rn m cl d vv w ecoasg 5S 2Z 8B 6b 9g \u00e0\u00e9\u00ee\u00f5\u00fc \u00c5ngstr\u00f6m \u0141\u00f3d\u017a',
    'The quick brown fox jumps over the lazy dog; \u201cquoted\u201d (text), 1,234.56!',
    'AVATAR Tower LTA Wave Yacht P.J. Fly, Ty To Te Vo Ya \u2014 kerning\u2026',
    'ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789',
    '!?#$%&@*+=<>[]{}()/\\|~^_`\u00a9\u00ae\u00b0\u00b1\u00a7\u00b6\u00bd \u03b1\u03c0\u03a3\u03a9 \u00df\u00e6\u0153\u00f8',
]


def fine_sheets(out, path):
    sizes = [11, 12, 13, 14, 16, 20, 24, 32, 48]
    specimen.render(specimen.text_svg(FINE, FINE_SAMPLE, sizes, '#c0c0c0', '#000000'),
                    os.path.join(out, 'fine-dark.png'), path)
    specimen.render(specimen.text_svg(FINE, FINE_SAMPLE, sizes, '#1a1a1a', '#fbfbf8'),
                    os.path.join(out, 'fine-light.png'), path)


def styles_sheet(out, family, paths, prefix, fg, bg):
    """Render Regular, Bold, Italic, and Bold Italic side-by-side at 12..32 px."""
    from xml.sax.saxutils import escape
    styles = [
        ('Regular',     'normal', 'normal'),
        ('Bold',        'bold',   'normal'),
        ('Italic',      'normal', 'italic'),
        ('Bold Italic', 'bold',   'italic'),
    ]
    sizes = [12, 14, 16, 20, 28]
    line1 = 'The quick brown fox jumps over a lazy dog — file, affair, café, 0123456789'
    line2 = 'minimum illicit Il1| O0o aefgvwy @#%&=+->{a}  AVATAR To We fi fl'
    y = 24
    elems = []
    for sz in sizes:
        for label, fw, fs in styles:
            y += sz * 1.32
            txt = '%2dpx %-11s  %s' % (sz, label, line1 if sz <= 20 else line2)
            elems.append(
                '<text x="16" y="%.1f" font-family="%s" font-size="%d" font-weight="%s" '
                'font-style="%s" fill="%s" xml:space="preserve">%s</text>'
                % (y, family, sz, fw, fs, fg, escape(txt))
            )
        y += 10
    svg = ('<svg xmlns="http://www.w3.org/2000/svg" width="1500" height="%d">'
           '<rect width="100%%" height="100%%" fill="%s"/>%s</svg>'
           % (int(y + 24), bg, '\n'.join(elems)))
    png = os.path.join(out, prefix + '.png')
    tmp = png[:-4] + '.svg'
    with open(tmp, 'w', encoding='utf-8') as f:
        f.write(svg)
    cmd = ['resvg', '--skip-system-fonts']
    for p in paths:
        cmd += ['--use-font-file', p]
    cmd += [tmp, png]
    subprocess.run(cmd, check=True)
    return png


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--out', default=os.path.join(HERE, 'out'))
    ap.add_argument('--no-sheets', action='store_true')
    ap.add_argument('--no-hint', action='store_true', help='leave out the TrueType hinting')
    ap.add_argument('--keep-going', action='store_true',
                    help='report and leave out glyphs or modules that fail (parallel work)')
    ap.add_argument('--fine-only', action='store_true', help='build CMeDit Fine alone (iteration)')
    ap.add_argument('--styles-only', action='store_true',
                    help='build Regular/Bold/Italic/BoldItalic for Fine and Mono and style sheets')
    ap.add_argument('--weight-worker', action='store_true', help=argparse.SUPPRESS)
    ap.add_argument('--skip', action='append', default=[], metavar='MODULE',
                    help='leave out a glyph module (e.g. one being drawn elsewhere)')
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)

    importlib.import_module('fontgen.glyphs.notdef')
    for mod in sorted(m.name for m in pkgutil.iter_modules(G.__path__)):
        if mod not in ('notdef', 'common') and mod not in a.skip:
            try:
                importlib.import_module('fontgen.glyphs.' + mod)
            except Exception as e:
                if not a.keep_going:
                    raise
                print('  SKIPPED module %s: %s: %s' % (mod, type(e).__name__, e))

    if a.weight_worker:
        # Invoked in a clean Python process with CMEDIT_FONT_WEIGHT=bold so all
        # module-level SW/HW/LS/RS/XT/XB constants reflect the Bold pens.
        if not a.fine_only:
            build_mono(a, italic=False)
            build_mono(a, italic=True)
        build_fine(a, italic=False)
        build_fine(a, italic=True)
        return

    if a.fine_only:
        fine_reg = build_fine(a, italic=False)
        fine_it = build_fine(a, italic=True)
        env = dict(os.environ, CMEDIT_FONT_WEIGHT='bold')
        wcmd = [sys.executable, os.path.abspath(__file__), '--out', a.out, '--fine-only', '--weight-worker']
        if a.no_hint:
            wcmd.append('--no-hint')
        if a.keep_going:
            wcmd.append('--keep-going')
        subprocess.run(wcmd, env=env, check=True)
        if not a.no_sheets:
            fine_sheets(a.out, fine_reg)
            fine_paths = [
                fine_reg,
                os.path.join(a.out, 'CMeDitFine-Bold.ttf'),
                fine_it,
                os.path.join(a.out, 'CMeDitFine-BoldItalic.ttf'),
            ]
            styles_sheet(a.out, FINE, fine_paths, 'fine-styles-dark', '#d4d4d4', '#16181e')
            styles_sheet(a.out, FINE, fine_paths, 'fine-styles-light', '#1a1a1a', '#fbfbf8')
        return

    mono_reg, glyphs = build_mono(a, italic=False)
    mono_it, _ = build_mono(a, italic=True)
    if not a.styles_only:
        sans_path = build_sans(a)
    fine_reg = build_fine(a, italic=False)
    fine_it = build_fine(a, italic=True)

    # Build Bold & Bold Italic in a clean process with Bold pen/zone constants
    env = dict(os.environ, CMEDIT_FONT_WEIGHT='bold')
    wcmd = [sys.executable, os.path.abspath(__file__), '--out', a.out, '--weight-worker']
    if a.no_hint:
        wcmd.append('--no-hint')
    if a.keep_going:
        wcmd.append('--keep-going')
    for sk in a.skip:
        wcmd += ['--skip', sk]
    subprocess.run(wcmd, env=env, check=True)

    missing = coverage(glyphs)
    if missing:
        for kind, cps in missing.items():
            print('  missing %s (%d): %s' % (kind, len(cps), ' '.join(chr(c) for c in cps)))
    else:
        print('  coverage complete: ASCII, code page 437, Latin-1, Windows-1252, Latin Extended-A, '
              'Romanian, top-30 emoji, dashes, spaces, symbols')
    if a.no_sheets:
        return

    fine_paths = [
        fine_reg,
        os.path.join(a.out, 'CMeDitFine-Bold.ttf'),
        fine_it,
        os.path.join(a.out, 'CMeDitFine-BoldItalic.ttf'),
    ]
    mono_paths = [
        mono_reg,
        os.path.join(a.out, 'CMeDitMono-Bold.ttf'),
        mono_it,
        os.path.join(a.out, 'CMeDitMono-BoldItalic.ttf'),
    ]
    styles_sheet(a.out, FINE, fine_paths, 'fine-styles-dark', '#d4d4d4', '#16181e')
    styles_sheet(a.out, FINE, fine_paths, 'fine-styles-light', '#1a1a1a', '#fbfbf8')
    styles_sheet(a.out, FAMILY, mono_paths, 'mono-styles-dark', '#d4d4d4', '#16181e')
    styles_sheet(a.out, FAMILY, mono_paths, 'mono-styles-light', '#1a1a1a', '#fbfbf8')
    if a.styles_only:
        print('style sheets in', a.out)
        return

    sans_sheets(a.out, sans_path)
    fine_sheets(a.out, fine_reg)
    specimen.render(specimen.proof_svg(glyphs, M), os.path.join(a.out, 'proof.png'), mono_reg, system_fonts=True)
    sizes = [12, 14, 16, 20, 24, 32, 48, 96]
    specimen.render(specimen.text_svg(FAMILY, SAMPLE, sizes, '#c0c0c0', '#000000'),
                    os.path.join(a.out, 'text-dark.png'), mono_reg)
    specimen.render(specimen.text_svg(FAMILY, SAMPLE, sizes, '#1a1a1a', '#fbfbf8'),
                    os.path.join(a.out, 'text-light.png'), mono_reg)
    # the same text in a familiar terminal font, for scale and colour
    cmp = specimen.text_svg(COMPARE_WITH, SAMPLE, [16, 24, 48], '#c0c0c0', '#000000')
    ours = specimen.text_svg(FAMILY, SAMPLE, [16, 24, 48], '#c0c0c0', '#000000')
    specimen.render(cmp, os.path.join(a.out, 'compare-ref.png'), mono_reg, system_fonts=True)
    specimen.render(ours, os.path.join(a.out, 'compare-ours.png'), mono_reg)
    subprocess.run(['convert', os.path.join(a.out, 'compare-ours.png'),
                    os.path.join(a.out, 'compare-ref.png'), '-append',
                    os.path.join(a.out, 'compare.png')], check=True)
    print('sheets in', a.out)


if __name__ == '__main__':
    main()
