#!/usr/bin/env python3
"""Compare fully rendered SVG swatches to known straight RGBA values."""
import argparse
import colorsys
import csv
import math
from pathlib import Path
import random
import subprocess
import sys
import tempfile

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from svg_external import environment, pam

# Evaluate these as declarations, not just colour strings. Invalid declarations
# must preserve the cascade winner and inherited properties must still resolve.
SYNTAX = [
    ("fill='hsl(120 100 50)'", (0, 255, 0, 255)),
    ("fill='hsl(.5turn 60% 50 / 20%)'", (51, 204, 204, 51)),
    ("style='fill:red;fill:hsl(0,20% 30%)'", (255, 0, 0, 255)),
    ("fill='rgb(100%, 50%, 0%)'", (255, 128, 0, 255)),
    ("style='fill:red;fill:rgb(0,100%,30)'", (255, 0, 0, 255)),
    ("style='fill:red;fill:rgb(0,185,,0)'", (255, 0, 0, 255)),
    ("style='fill:red;fill:rgb(0,185,0/0.5)'", (255, 0, 0, 255)),
    ("style='fill:red;fill:rgb(0 185 0 0.5)'", (255, 0, 0, 255)),
    ("fill='rgb(none 50% 20 / 40%)'", (0, 128, 20, 102)),
    ("fill='hwb(150 20% 10%)'", (51, 230, 140, 255)),
    ("fill='color(srgb 0 0.5 0.2)'", (0, 128, 51, 255)),
    ("fill='#0f0 icc-color(foo,0.1)'", (0, 255, 0, 255)),
    ("style='fill:red;fill:#+1+2+3'", (255, 0, 0, 255)),
    ("fill='currentColor' color='blue'", (0, 0, 255, 255)),
    ("fill='initial'", (0, 0, 0, 255)),
    ("fill='unset'", (255, 0, 255, 255)),
    ("fill='NONE'", (0, 0, 0, 0)),
    ("fill='currentColor' color='initial'", (0, 0, 0, 255)),
    ("style='fill:red;fill-opacity:20%;fill-opacity:bogus'", (255, 0, 0, 51)),
    ("style='fill:currentColor;color:blue;color:none'", (0, 0, 255, 255)),
]


def rgba(rgb, alpha=1.):
    # Exact half-integers round up. Allow for arithmetic noise in colorsys.
    pixel = tuple(min(255, max(0, math.floor(c*255+.500000000001))) for c in (*rgb, alpha))
    return pixel if pixel[3] else (0, 0, 0, 0)


def numeric():
    rng = random.Random(8360)
    for h in range(-720, 721):
        for s, light in [(100, 50), (rng.randint(0, 100), rng.randint(0, 100))]:
            yield f'hsl({h} {s} {light})', rgba(colorsys.hls_to_rgb((h % 360)/360, light/100, s/100))
    for _ in range(1000):
        x, y, z = [rng.randint(-100, 400) for _ in range(3)]
        a = rng.randint(-20, 110)
        yield f'rgb({x} {y}% {z} / {a}%)', rgba((x/255, y/100, z/255), a/100)
        h, w, b = rng.randint(-720, 720), rng.randint(0, 120), rng.randint(0, 120)
        base = colorsys.hsv_to_rgb((h % 360)/360, 1., 1.)
        rgb = [w/(w+b)]*3 if w+b >= 100 else [w/100 + c*(100-w-b)/100 for c in base]
        yield f'hwb({h} {w}% {b}% / {a}%)', rgba(rgb, a/100)
        v = [x/100, y/100, z/100]
        raw = ' '.join(map(str, v))
        yield f'color(srgb {raw} / {a}%)', rgba(v, a/100)
        converted = [c*12.92 if c <= .0031308 else 1.055*c**(1/2.4)-.055 for c in v]
        yield f'color(srgb-linear {raw} / {a}%)', rgba(converted, a/100)


# Work in the opposite direction from CMeDit. Start with sRGB bytes, derive
# the matrices from the primary chromaticities and encode each input space.
# CSS Color 4 sections 9 and 10, https://www.w3.org/TR/css-color-4/
def xyz(x, y):
    return np.array([x/y, 1, (1-x-y)/y])


D65, D50 = xyz(.3127, .3290), xyz(.3457, .3585)
BRADFORD = np.array([[.8951, .2664, -.1614], [-.7502, 1.7135, .0367], [.0389, -.0685, 1.0296]])
ADAPT = np.linalg.solve(BRADFORD, np.diag((BRADFORD @ D50) / (BRADFORD @ D65)) @ BRADFORD)


def gamut(r, g, b, white=D65):
    columns = np.stack([xyz(*c) for c in (r, g, b)], axis=1)
    return columns @ np.diag(np.linalg.solve(columns, white))


SRGB = gamut((.64, .33), (.30, .60), (.15, .06))
P3 = gamut((.68, .32), (.265, .69), (.15, .06))
REC = gamut((.708, .292), (.17, .797), (.131, .046))
ADOBE = gamut((.64, .33), (.21, .71), (.15, .06))
PRO = gamut((.734699, .265301), (.159597, .840403), (.036598, .000105), D50)
LMS = np.array([[.8190224379967, .3619062600529, -.1288737815210],
                [.0329836539324, .9292868615863, .0361446663506],
                [.0481771893596, .2642395317527, .6335478284694]])
OKLAB = np.array([[.2104542683093, .7936177747023, -.0040720430116],
                  [1.9779985324312, -2.4285922420486, .4505937096174],
                  [.0259040424655, .7827717124575, -.8086757549231]])


def variants(values):
    v = np.array(values)/255
    coords = SRGB @ np.where(v > .04045, ((v+.055)/1.055)**2.4, v/12.92)
    d = ADAPT @ coords
    p = np.linalg.solve(P3, coords)
    pro = np.linalg.solve(PRO, d)
    targets = {
        "xyz": coords, "xyz-d65": coords, "xyz-d50": d, "display-p3-linear": p,
        "display-p3": np.where(p > .0031308, np.maximum(p, 0)**(1/2.4)*1.055-.055, p*12.92),
        "prophoto-rgb": np.where(pro > 1/512, np.maximum(pro, 0)**(1/1.8), pro*16),
        "a98-rgb": np.maximum(np.linalg.solve(ADOBE, coords), 0)**(256/563),
        "rec2020": np.maximum(np.linalg.solve(REC, coords), 0)**(1/2.4),
    }
    for name, (x, y, z) in targets.items():
        yield f"color({name} {x:.9g} {y*100:.9g}% {z:.9g})"
    value = d/D50
    x, y, z = np.where(value > (6/29)**3, np.cbrt(value), (value*(29/3)**3+16)/116)
    for key, (light, a, b) in [("ok", OKLAB @ np.cbrt(LMS @ coords)), ("", (116*y-16, 500*(x-y), 200*(y-z)))]:
        scale, ab, chroma = (100, .4, .4) if key else (1, 125, 150)
        h, c = np.arctan2(b, a), np.hypot(a, b)
        yield f"{key}lab({light:.10g} {a:.10g} {b:.10g})"
        yield f"{key}lab({light*scale:.10g}% {a*100/ab:.10g}% {b*100/ab:.10g}%)"
        yield f"{key}lch({light*scale:.10g}% {c:.10g} {h:.10g}rad)"
        yield f"{key}lch({light:.10g} {c*100/chroma:.10g}% {np.degrees(h):.10g})"


def roundtrip():
    colours = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [0, 0, 0], [255]*3,
               [102, 51, 153], [135, 18, 98], [10, 13, 8]]
    colours += np.random.default_rng(23).integers(0, 256, (504, 3)).tolist()
    for colour in colours:
        for css in variants(colour):
            yield css, (*colour, 255)


def drawings():
    for group, entries in [('syntax', SYNTAX), ('numeric', numeric()), ('roundtrip', roundtrip())]:
        cases = []
        for s, expected in entries:
            if group == 'syntax':
                name, attr = group, s
            else:
                name = s.split('(')[0] if not s.startswith("color(") else s.split('(')[1].split()[0]
                attr = f'fill="{s}"'
            cases.append((name, attr, expected))
        for start in range(0, len(cases), 4096):
            chunk = cases[start:start+4096]
            cells = ''.join(f'<rect x="{2*(i%64)}" y="{2*(i//64)}" width="2" height="2" {s}/>'
                            for i, (_, s, _) in enumerate(chunk))
            data = (f'<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" '
                    f'fill="magenta" color="olive">{cells}</svg>')
            yield group, chunk, data.encode()


def sample(checker, data):
    with tempfile.TemporaryDirectory() as tmp:
        cwd = Path(tmp)
        (cwd/'case.svg').write_bytes(data)
        result = subprocess.run([checker], cwd=cwd, env=environment(cwd),
                                input='case.svg 128 128 out.pam\n', text=True,
                                timeout=30, check=True, capture_output=True)
        if not result.stdout.startswith('OK ') or not result.stdout.strip().endswith(' -'):
            raise ValueError(result.stdout)
        return pam((cwd/'out.pam').read_bytes())


def compare(before, current, table, browser):
    docs = list(drawings())
    if table is not None:
        from visual import firefox
        refs = firefox([(g, '', 128, 128, data) for g, _, data in docs], browser)
        output = csv.writer(table, delimiter="\t", lineterminator="\n")
        output.writerow(["group", "space", "attribute", "expected_rgba", "before_rgba",
                         "current_rgba", "firefox_white_rgb", "firefox_black_rgb"])
    else:
        refs = [None]*len(docs)
    totals = {}
    for (group, chunk, data), mattes in zip(docs, refs, strict=True):
        a, b = sample(before, data), sample(current, data)
        total = totals.setdefault(group, [0, 0, 0])
        for i, (space, attr, expected) in enumerate(chunk):
            pt = (2*(i%64), 2*(i//64))
            old, new = a.getpixel(pt), b.getpixel(pt)
            total[0] += 1
            total[1] += old == expected
            total[2] += new == expected
            if new != expected:
                raise ValueError(f"incorrect RGBA for {attr}, got {new}, expected {expected}")
            if mattes is not None:
                colors = [expected, old, new, *(pic.getpixel(pt)[:3] for pic in mattes)]
                output.writerow([group, space, attr, *(bytes(c).hex() for c in colors)])
    print("group\ttotal\tbefore_exact\tcurrent_exact")
    for group, stats in totals.items():
        print(group, *stats, sep="\t")


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('before', type=Path)
    cli.add_argument('current', type=Path)
    cli.add_argument('--firefox-table', type=Path, help="save per-swatch results and compare offline Firefox")
    cli.add_argument('--firefox', type=Path, default=Path("/usr/lib/firefox-esr/firefox-esr"))
    args = cli.parse_args()
    if args.firefox_table:
        if not args.firefox.resolve().is_relative_to("/usr"):
            cli.error("the offline reference binary must be under /usr")
        with args.firefox_table.open("w", encoding="utf-8", newline="") as f:
            compare(args.before.resolve(), args.current.resolve(), f, args.firefox.resolve())
    else:
        compare(args.before.resolve(), args.current.resolve(), None, None)
