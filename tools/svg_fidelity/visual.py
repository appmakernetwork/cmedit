#!/usr/bin/env python3
"""Compare small SVG lettering and effects with three renderers on both mattes.

Use the trusted Haskell test drawings and locally generated inputs only.
Firefox runs offline in a private filesystem with a fresh profile.
"""
import argparse
import base64
import csv
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from xml.etree import ElementTree

import numpy as np
from PIL import Image

TOOLS = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(TOOLS), str(TOOLS/"picture_bench")]
from fixtures import TILE_CASES, cells, effects_case
from labels import drawings
from svg_external import FONTS, different, environment, flatten, pam, render


def document(w, h, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" '
            f'width="{w}" height="{h}">{body}</svg>').encode()


def label(guide, words, size, family, attrs=""):
    if guide:
        words = f'<textPath xlink:href="#p" startOffset="50%">{words}</textPath>'
        position = ""
    else:
        position = 'x="200" y="100"'
    return (f'<defs><path id="p" d="{guide}"/></defs><text {position} text-anchor="middle" '
            f'font-size="{size}" font-family="{family}" {attrs}>{words}</text>')


def pairs():
    for font in ["Noto Sans", "Noto Serif", "DejaVu Sans", "DejaVu Serif"]:
        for word in ["AVAVA", "ToYoTe", "TAVoTa View", "TTTi 053", "ordinary"]:
            for shape, guide in [("straight", ""), ("line", "M10 100H390"),
                                 ("bend", "M20 240 Q190 0 380 240"),
                                 ("wave", "M20 100 C140 -130 230 330 380 70")]:
                yield "pairs", f"{font}/{shape}/{word}", 400, 400, document(400, 400, label(guide, word, 42, font))


def cases(ref):
    folder = ref/"docs/plans/bench/svg"
    for name in ["textpath", "text", "colors", "filters"]:
        yield "fixture", name, 200, 200, (folder/(name+".svg")).read_bytes()
    # Comparison renderers can disagree even on these short inputs.
    # Change one declaration in a private copy and keep both outputs.
    palette = (folder/"colors.svg").read_bytes()
    plain = palette.replace(b" icc-color(acmecmyk, 0.11, 0.48, 0.83, 0.00)", b"")
    yield "control", "colors/explicit-srgb", 200, 200, plain
    simple = (plain.replace(b"rgb(10 200 100 / 50%)", b"#0ac86480")
              .replace(b"hsla(300 70% 50% / 0.6)", b"#d926d999")
              .replace(b"rebeccapurple", b"#663399"))
    yield "control", "colors/hex", 200, 200, simple
    effects = (folder/"filters.svg").read_bytes()
    yield "control", "filters/unfiltered", 200, 200, effects.replace(b' filter="url(#missing)"', b'')
    yield "control", "filters/transparent", 200, 200, effects.replace(
        b'fill="black" filter="url(#missing)"', b'fill="none"')
    # Remove unrelated rows from a controlled copy. The full unmodified
    # drawing is still measured above and by the regular parity gate.
    rows = (folder/"textpath.svg").read_text().splitlines()
    for key in ["arc", "wave", "underline", "paths"]:
        keep = "textPath" if key == "paths" else key
        drawing = "\n".join(row for row in rows if not row.startswith("<use ") and
                            (not row.startswith("<text ") or keep in row))
        yield "isolated", key, 200, 200, drawing.encode()
    yield from pairs()
    for shape, guide in [("straight", ""), ("line", "M10 100H390"), ("bend", "M10 140Q200 0 390 120")]:
        for which, text in [("repeated", "HHH"), ("word", "Heading"), ("span", "a<tspan>bc</tspan>de"),
                            ("nested", 'X<tspan textLength="100" lengthAdjust="spacingAndGlyphs">YZ</tspan>J')]:
            for mode in ["spacing", "spacingAndGlyphs"]:
                attrs = f'textLength="240" lengthAdjust="{mode}"'
                body = label(guide, text, 38, "DejaVu Sans", attrs)
                yield "length", f"{shape}/{which}/{mode}", 400, 180, document(400, 180, body)
                if which == "nested":
                    outer = body.replace(' textLength="100" lengthAdjust="spacingAndGlyphs"', '')
                    yield "control", f"{shape}/outer/{mode}", 400, 180, document(400, 180, outer)
    for shape, guide in [("line", "M20 100H420"), ("bend", "M10 170Q210 -20 430 170"),
                         ("wave", "M10 96C138 -90 276 280 430 96"), ("arc", "M10 120A210 90 0 0 1 430 120")]:
        for kind in ["none", "underline", "line-through", "overline"]:
            body = label(guide, "Underline a label", 32, "DejaVu Sans", f'fill="#356" text-decoration="{kind}"')
            yield "decoration", f"{shape}/{kind}", 440, 200, document(440, 200, body)
    for paint in ["FillPaint", "StrokePaint"]:
        for variant, attrs in [
            ("plain", 'fill="red" stroke="blue"'),
            ("opacity", 'fill="red" stroke="blue" fill-opacity=".5" stroke-opacity=".65"'),
            ("rgba", 'fill="#3264da70" stroke="currentColor" color="#00aa00"'),
            ("none", 'fill="none" stroke="blue"'), ("default", ""),
        ]:
            for op in [f'<feOffset in="{paint}"/>', f'<feComposite in="{paint}" in2="SourceAlpha" operator="in"/>']:
                body = ('<defs><filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="128" '
                        f'height="90" color-interpolation-filters="sRGB">{op}</filter></defs>'
                        f'<rect filter="url(#f)" x="30" y="20" width="64" height="50" stroke-width="10" {attrs}/>')
                yield "paint", f"{paint}/{variant}/{op.split()[0][1:]}", 128, 90, document(128, 90, body)
    for key, contents in drawings():
        root = ElementTree.fromstring(contents)
        yield "labels", key, int(root.get("width")), int(root.get("height")), contents.encode()
    for key in TILE_CASES:
        yield "tiles", key, 400, 300, effects_case(key).encode()


def firefox(rows, exe):
    # Render the same SVG as an image on each background. No scripts, user
    # profile, external resources, graphical session or data access needed.
    with tempfile.TemporaryDirectory() as tmp:
        cwd = Path(tmp)
        (cwd/"home").mkdir()
        (cwd/"profile").mkdir()
        (cwd/"passwd").write_text(f"test:x:{os.getuid()}:{os.getgid()}:test:/job/home:/bin/sh\n")
        (cwd/"group").write_text(f"test:x:{os.getgid()}:\n")
        args = ["bwrap", "--unshare-net", "--unshare-pid", "--die-with-parent",
                "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin", "--symlink", "usr/lib", "/lib",
                "--symlink", "usr/lib64", "/lib64", "--ro-bind", "/etc/ld.so.cache", "/etc/ld.so.cache",
                "--ro-bind", "/etc/fonts", "/etc/fonts", "--ro-bind-try", "/etc/alternatives", "/etc/alternatives",
                "--ro-bind-try", "/etc/firefox-esr", "/etc/firefox-esr", "--ro-bind", "/etc/os-release", "/etc/os-release",
                "--ro-bind", cwd/"passwd", "/etc/passwd", "--ro-bind", cwd/"group", "/etc/group",
                "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/dev/shm", "--tmpfs", "/tmp",
                "--bind", cwd, "/job", "--clearenv", "--setenv", "HOME", "/job/home",
                "--setenv", "LC_ALL", "C.UTF-8", "--setenv", "PATH", "/usr/bin",
                "--setenv", "MOZ_CRASHREPORTER_DISABLE", "1", "--chdir", "/job",
                exe, "--new-instance", "--no-remote", "--headless", "--profile", "/job/profile",
                "--screenshot", "/job/page.png"]
        for start in range(0, len(rows), 10):
            y, w = 0, 0
            html, boxes = [], []
            for _, _, width, height, data in rows[start:start+10]:
                url = "data:image/svg+xml;base64," + base64.b64encode(data).decode()
                boxes.append((y, width, height))
                for x, matte in [(0, "white"), (width, "black")]:
                    html.append(f'<img width="{width}" height="{height}" src="{url}" '
                                f'style="position:absolute;top:{y}px;left:{x}px;background:{matte}">')
                y += height
                w = max(w, 2*width)
            (cwd/"sheet.html").write_text("<!doctype html>" + "".join(html))
            png = cwd/"page.png"
            png.unlink(missing_ok=True)
            subprocess.run([*args, "--window-size", f"{w},{y}", "file:///job/sheet.html"],
                           check=True, capture_output=True, timeout=40, stdin=subprocess.DEVNULL)
            with Image.open(png) as img:
                if img.size != (w, y):
                    raise ValueError("reference sheet dimensions")
                for top, width, height in boxes:
                    yield [img.crop((x, top, x+width, top+height)).convert("RGBA") for x in (0, width)]


def evaluate(case, refs, checkers):
    group, name, w, h, data = case
    row = dict(group=group, name=name, sha256=hashlib.sha256(data).hexdigest())
    with tempfile.TemporaryDirectory() as tmp:
        cwd = Path(tmp)
        env = environment(cwd)
        (cwd/"case.svg").write_bytes(data)
        png = render(["resvg", *FONTS, "-w", str(w), "case.svg", "-c"], cwd, env)
        rsvg = render(["rsvg-convert", "-w", str(w), "-h", str(h), "case.svg"], cwd, env)
        if png.size != (w, h) or rsvg.size != (w, h):
            raise ValueError(f"wrong reference dimensions on {name}")
        for tag, image in [("resvg", png), ("librsvg", rsvg)]:
            row[tag+"_ink"] = int(image.getbbox() is not None)
            row[tag+"_rgba"] = hashlib.sha256(image.tobytes()).hexdigest()
        row["firefox_ink"] = int(any(np.any(flatten(pic, bg) != bg) for pic, bg in zip(refs, [255, 0])))
        row["firefox_composited"] = hashlib.sha256(b"".join(pic.tobytes() for pic in refs)).hexdigest()
        for tag, exe in checkers.items():
            dest = tag+".pam"
            result = subprocess.run([exe], input=f"case.svg {w} {h} {dest}\n", text=True, timeout=30,
                                    cwd=cwd, env=env, capture_output=True, check=True)
            if not result.stdout.startswith("OK "):
                raise ValueError(f"{tag} {name} {result.stdout}")
            row[tag+"_notes"] = result.stdout.strip().split(maxsplit=4)[4]
            img = pam((cwd/dest).read_bytes())
            if img.size != (w, h):
                raise ValueError(f"wrong dimensions on {name}")
            row[tag+"_ink"] = int(img.getbbox() is not None)
            row[tag+"_rgba"] = hashlib.sha256(img.tobytes()).hexdigest()
            for bg, fx in zip([255, 0], refs, strict=True):
                rgb = flatten(img, bg)
                for key, ref in (("firefox", fx), ("resvg", png), ("librsvg", rsvg)):
                    row[f"{tag}_{key}_{bg}"] = different(rgb, flatten(ref, bg))
            if group == "tiles":
                for label, offset, threshold in [("centres", 10, 128), ("halos", 20, 0)]:
                    count = sum(img.getpixel((x+offset, y+8))[3] > threshold for x, y in cells())
                    row[tag+"_"+label] = count
                    if tag == "current" and count != 64:
                        raise ValueError(f"missing {label} in {name}")
        if row["current_notes"] != "-":
            raise ValueError(f"{name} {row['current_notes']}")
        return row


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("before", type=Path)
    cli.add_argument("current", type=Path)
    cli.add_argument("--reference", type=Path, default=Path(os.getenv("REFERENCE", "../cmedit-haskell")))
    cli.add_argument("--firefox", type=Path, default=Path("/usr/lib/firefox-esr/firefox-esr"))
    args = cli.parse_args()
    docs = list(cases(args.reference))
    targets = dict(before=args.before.resolve(), current=args.current.resolve())
    if not args.firefox.resolve().is_relative_to("/usr"):
        cli.error("the offline reference binary must be under /usr")
    images = firefox(docs, args.firefox.resolve())
    output = [evaluate(case, pair, targets) for case, pair in zip(docs, images, strict=True)]
    writer = csv.DictWriter(sys.stdout, fieldnames=list(output[-1]), delimiter="\t", lineterminator="\n")
    writer.writeheader()
    writer.writerows(output)


if __name__ == "__main__":
    main()
