"""Deterministic SVG workloads. Installed illustrations stay on the test host."""
import gzip
import math
from pathlib import Path
import random
import re
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(ROOT/"tools"))
from format_fixtures import curves, vector_pages

COLORS = ("#497da2", "#c57731", "#944345", "#259691", "#a0639a", "#d89a18")
DESKTOP = {
    **{name: f"desktop-base/{name}-theme/wallpaper/contents/images/1280x720.svg"
       for name in ("joy-inksplat", "joy", "moonlight", "softwaves", "spacefun")},
    "dominican": "icons/mate/scalable/animations/do.svg",
    "serbian": "icons/mate/scalable/animations/rs.svg",
    "address": "icons/mate/scalable/actions/address-book-new-symbolic.svg",
    "calculator": "icons/hicolor/scalable/apps/org.gnome.Calculator.svg",
    "printer": "icons/hicolor/scalable/apps/csd-printer.svg",
    "disks": "icons/hicolor/scalable/apps/org.gnome.DiskUtility.svg",
    "applet": "icons/hicolor/scalable/apps/xapp-mate-status-applet.svg",
}
LABELS = {
    "chart": "Rectangle chart", "curves": "2,250 curved paths", "svgz": "Compressed chart",
    "vary": "2,250 distinct curves", "line": "Distinct strokes", "fill": "Distinct fills",
    "round": "Rounded boxes", "scatter": "12,000 points", "use": "2,250 symbol uses",
    "dashes": "Dashed lines", "waves": "115,260 polyline points", "linear": "Linear gradient",
    "radial": "Radial gradient", "blur": "Gaussian blur", "shadow": "Named shadow layers",
    "transparent": "Nested transparency", "title": "40 text lines", "grid": "40,000 boxes",
    "rules": "28,000 styled boxes", "inline": "28,000 inline styles", "unused": "52,000 definitions",
    "shadows": "48 separate shadows", "graph": "Graphviz diagram",
    "joy-inksplat": "Joy Inksplat", "joy": "Joy", "moonlight": "Moonlight",
    "softwaves": "Soft Waves", "spacefun": "Space Fun", "dominican": "Dominican flag",
    "serbian": "Serbian flag", "address": "MATE address book", "calculator": "GNOME Calculator",
    "printer": "Cinnamon printer", "disks": "GNOME Disks", "applet": "XApp MATE applet",
}

# Supplemental cases are opt-in. Keep the published 35-picture set fixed.
SHADOW = "drop-shadow(4px 8px 6px #346dcd99)"
SHADOW_CASES = {
    "tinted": ("Coloured shadow", SHADOW),
    "two-shadows": ("Two coloured shadows", f"drop-shadow(-5px -3px 3px #f5535066) {SHADOW}"),
    "dark-shadow": ("Black shadow control", "drop-shadow(4px 8px 6px #0009)"),
    "soft-circles": ("Blur control", "blur(6px)"),
    "dim-shadow": ("Brightness and shadow", f"brightness(50%) {SHADOW}"),
}
TILE_CASES = {
    "css-blur": ("64 CSS blurs", "blur(2px)"),
    "xml-blur": ("64 SVG blurs", "url(#f)"),
    "css-shadow": ("64 CSS shadows", "drop-shadow(2px 3px 1.5px #13489090)"),
    "contrast-shadow": ("64 contrasts and shadows", "contrast(120%) drop-shadow(2px 3px 1.5px #13489090)"),
    "blur-shadow": ("64 blurs and shadows", "blur(1px) drop-shadow(2px 3px 1.5px #13489090)"),
    "paired-shadow": ("64 pairs of shadows", "drop-shadow(-1px 2px 1px red) drop-shadow(2px 2px 1px blue)"),
}
SUPPLEMENT = {k: v[0] for k, v in (SHADOW_CASES | TILE_CASES).items()}


def cells():
    for x in range(8):
        for y in range(8):
            yield x*50 + 12, y*37 + 8


def effects_case(key):
    if key in TILE_CASES:
        effect = TILE_CASES[key][1]
        shapes = "".join(f"<rect x='{x}' y='{y}' width='20' height='16' fill='#186abf' filter='{effect}'/>"
                         for x, y in cells())
        return ("<svg width='400' height='300' xmlns='http://www.w3.org/2000/svg'>"
                "<defs><filter id='f' filterUnits='userSpaceOnUse'>"
                "<feGaussianBlur stdDeviation='2'/></filter></defs>" + shapes + "</svg>")
    effect = SHADOW_CASES[key][1]
    dots = "".join(f'<circle cx="{60+x*66}" cy="{51+y*53}" r="22" fill="#2b539da1"/>'
                   for y in range(13) for x in range(16))
    return ('<svg width="1120" height="780" xmlns="http://www.w3.org/2000/svg">'
            f'<g filter="{effect}">{dots}</g></svg>')


def svg(path, items, w=1440, h=1120, white=True):
    with path.open("w", encoding="utf-8", newline="") as f:
        f.write('<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" '
                f'width="{w}" height="{h}" viewBox="0 0 {w} {h}">')
        if white:
            f.write('<rect width="100%" height="100%" fill="#ffffff"/>')
        f.writelines(items)
        f.write('</svg>')


def plot(count, dashed):
    dash = 'stroke-dasharray="10 3 4 3" stroke-linecap="round"' if dashed else ""
    for i in range(count):
        samples = (560+math.sin(j*.017+i*2.39)*math.cos(i*.58)*475+math.cos(j*.033)*52 for j in range(1921))
        points = " ".join(f"{j*.75:.2f},{y:.2f}" for j, y in enumerate(samples))
        yield (f'<polyline points="{points}" fill="none" stroke="{COLORS[i%6]}" stroke-width="2" '
               f'{dash}/>')


def outlines(folder):
    rng = random.Random(71240)
    xy = [(18+28*(i%50), 18+24*(i//50)) for i in range(2250)]
    paths = [f'M{x+rng.random():.2f} {y+rng.random():.2f}c{-7+6*rng.random():.2f} '
             f'{-18+5*rng.random():.2f} {20+5*rng.random():.2f} {10+7*rng.random():.2f} '
             f'21 -7l-6 21q-4 {rng.uniform(-1,5):.2f} -18 1Z' for x, y in xy]
    for key, fill, stroke in [("vary", True, True), ("fill", True, False), ("line", False, True)]:
        ink = "#18446e" if stroke else "none"
        svg(folder/f"{key}.svg", (f'<path d="{d}" fill="{COLORS[i%6] if fill else "none"}" '
                                  f'stroke="{ink}" stroke-width="1.5"/>' for i, d in enumerate(paths)))
    svg(folder/"round.svg",
        (f'<rect x="{x-6}" y="{y-6}" rx="5" ry="6" width="25" height="22" '
         f'fill="{COLORS[i%6]}" stroke="#18446e" stroke-width=".9"/>' for i, (x, y) in enumerate(xy)))
    svg(folder/"scatter.svg",
        (f'<circle cx="{rng.uniform(0,1440):.2f}" cy="{rng.uniform(0,1120):.2f}" '
         f'r="{rng.uniform(.8,6):.2f}" fill="{COLORS[i%6]}" fill-opacity=".7"/>' for i in range(12000)))
    svg(folder/"use.svg", ['<defs><path id="dot" d="M0 0c-4 -16 24 16 21 -7l-6 21q-4 3 -18 1Z" '
                            'stroke="#18446e" stroke-width="1.5"/></defs>',
                            *(f'<use x="{x}" y="{y}" xlink:href="#dot" fill="{COLORS[i%6]}"/>'
                              for i, (x, y) in enumerate(xy))])
    svg(folder/"dashes.svg", plot(15, True))
    svg(folder/"waves.svg", plot(60, False))
    svg(folder/"transparent.svg", ['<g opacity=".7"><g opacity=".6"><g opacity=".8">',
                                    *(f'<rect x="{x-5}" y="{y-5}" width="20" height="20" '
                                      f'fill="{COLORS[i%6]}"/>' for i, (x, y) in enumerate(xy)),
                                    '</g></g></g>'])
    svg(folder/"title.svg", (f'<text x="50" y="{45+26*i}" font-size="19" font-family="DejaVu Serif" '
                             f'fill="{COLORS[i%6]}">CMeDit benchmark 0123456789 '
                             f'The quick brown fox. Sparkling light shines! {i}</text>' for i in range(40)))
    return xy


def effects(folder, xy):
    svg(folder/"linear.svg", ['<defs><linearGradient id="a" x1="4%" y1="13%" x2="100%" y2="93%">'
                              '<stop stop-color="#63805e"/><stop offset=".47" stop-color="#050799"/>'
                              '<stop offset="1" stop-color="#50bcde"/></linearGradient></defs>'
                              '<rect fill="url(#a)" width="100%" height="100%"/>'], white=False)
    svg(folder/"radial.svg", ['<defs><radialGradient id="a" fx=".62" fy=".44">'
                              '<stop stop-color="#3a50fa"/><stop offset=".65" stop-opacity=".6" '
                              'stop-color="#87f4bf"/><stop offset="1" stop-color="#ebd3ed"/>'
                              '</radialGradient></defs><rect fill="url(#a)" width="100%" height="100%"/>'])
    for key, ops in [("blur", '<feGaussianBlur stdDeviation="6"/>'),
                     ("shadow", '<feGaussianBlur in="SourceAlpha" stdDeviation="5"/>'
                                '<feOffset dx="5" dy="6" result="offset"/>'
                                '<feMerge><feMergeNode in="offset"/><feMergeNode in="SourceGraphic"/></feMerge>')]:
        svg(folder/f"{key}.svg", ['<defs><filter id="f" color-interpolation-filters="sRGB">',
                                  ops, '</filter></defs><g filter="url(#f)">',
                                  *(f'<circle cx="{x}" cy="{y}" r="{3+i%10}" fill="{COLORS[i%6]}"/>'
                                    for i, (x, y) in enumerate(xy) if i%3 == 0), '</g>'])
    svg(folder/"shadows.svg", [
        '<defs><filter id="f" x="-25%" width="150%" y="-25%" height="150%" color-interpolation-filters="sRGB">'
        '<feGaussianBlur in="SourceAlpha" stdDeviation="2"/><feOffset dx="4" dy="5"/>'
        '<feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs>'
        '<rect width="100%" height="100%" fill="#eee"/>',
        *(f'<rect x="{70+i%8*192}" y="{64+i//8*168}" rx="4" width="90" height="69" fill="#265E84" '
          'filter="url(#f)"/>' for i in range(48))], 1536, 1024, white=False)


def grids(folder):
    palette = ("#506699", "#753c62", "#f89d23", "#778345", "#20698a", "#053d66")

    def boxes(count, syntax):
        for i in range(count):
            yield (f'<rect x="{i%200*5}" y="{(i//200)%200*4}" width="4" height="3" '
                   f'{syntax(i, palette[i%6])}/>')

    def write(key, content):
        svg(folder/f"{key}.svg", content, 1000, 800, white=False)

    write("grid", boxes(40000, lambda _, c: f'fill="{c}"'))
    write("inline", boxes(28000, lambda _, c: f'style="fill:{c};fill-opacity:0.85;"'))
    write("rules", ['<style>', *(f'.b{i}{{fill:{c};fill-opacity:0.85;}}' for i, c in enumerate(palette)),
                    '</style>', *boxes(28000, lambda i, _: f'class="b{i%6}"')])
    write("unused", ['<defs>', *boxes(52000, lambda i, c: f'id="i{i}" fill="{c}"'),
                     '</defs><rect width="100%" height="100%" fill="#efdfef"/>',
                     '<circle cx="50%" cy="50%" r="100" fill="#76325e"/>'])


def diagram(path):
    lines = ['digraph G {rankdir=LR; node [fontname="DejaVu Sans" shape=box style="rounded,filled" '
             'fillcolor="#cff0ed"]; edge [color="#445086"];']
    for i in range(5):
        for j in range(6):
            lines.append(f'"Item {i}-{j}"->"Item {i+1}-{j}";')
            if j == 3:
                lines.append(f'"Item {i}-{j}"->"Item {i+1}-{j+1}";')
    content = subprocess.check_output(["dot", "-Tsvg"], input="\n".join(lines+["}"]), text=True, timeout=20)
    # Give every tool the same pixel viewport without relying on its default print DPI.
    def px(m):
        return f'{m[1]}="{round(float(m[2])*96/72)}"'
    content, count = re.subn(r'(width|height)="([0-9.]+)pt"', px, content, count=2)
    if count != 2:
        raise ValueError("expected a Graphviz viewport in points")
    path.write_text(content, encoding="utf-8")


def generate(folder, keys=None, share=Path("/usr/share")):
    keys = list(LABELS) if keys is None else list(keys)
    if len(set(keys)) != len(keys) or set(keys)-LABELS.keys()-SUPPLEMENT.keys():
        raise ValueError("unknown or duplicate SVG workload")
    vector_pages(folder)
    curves(folder)
    (folder/"svgz.svgz").write_bytes(gzip.compress((folder/"chart.svg").read_bytes(), mtime=0))
    effects(folder, outlines(folder))
    grids(folder)
    if "graph" in keys:
        diagram(folder/"graph.svg")
    files = {}
    for key in keys:
        dest = folder/(key+".svgz" if key == "svgz" else key+".svg")
        if key in DESKTOP:
            shutil.copyfile(share/DESKTOP[key], dest)
        if key in SUPPLEMENT:
            dest.write_text(effects_case(key), encoding="utf-8")
        files[key] = dest
    return files
