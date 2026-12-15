#!/usr/bin/env python3
"""Compare per-character boxes, rectangular copies and ordered highlights in both editors."""
import argparse
from pathlib import Path
import subprocess
import random

ROOT = Path("target/pdfselect")
FULL = (0, 0, 800, 800)
WORDS = [(103, 80, 135, 95), (135, 95, 103, 80), (72, 80, 86, 95),
         (60, 80, 200, 110), (103, 80, 200, 110), (100, 90, 100, 90),
         (300, 300, 400, 400), (70, 80, 75, 95), (75, 80, 78, 95)]


def stream(data, attrs=""):
    return f"<< {attrs} /Length {len(data)} >>\nstream\n{data}\nendstream"


def pdf(program, page=""):
    # The same built-in and Type 3 fonts as PdfSelectSpec plus a mapping
    # with a ligature, a combining mark, multiple letters, a tab and a DEL.
    cmap = """begincmap
1 begincodespacerange
<00> <ff>
endcodespacerange
6 beginbfchar
<41> <FB03>
<42> <00650301>
<43> <00780079>
<44> <0009>
<45> <007F>
<46> <FB020308>
endbfchar
endcmap"""
    objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
        "/Resources << /Font << /F1 5 0 R /T 6 0 R /L 7 0 R /C 11 0 R /U 12 0 R >> "
        "/XObject << /X 9 0 R >> >> "
        f"/Contents 4 0 R {page} >>",
        stream(program),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        "<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] "
        "/FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /A 10 0 R /B 10 0 R >> "
        "/Encoding << /Type /Encoding /Differences [65 /A /B] >> "
        "/FirstChar 65 /LastChar 66 /Widths [600 600] >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 8 0 R >>",
        stream(cmap),
        stream("BT /F1 12 Tf 0 4 Td (Form) Tj ET",
               "/Type /XObject /Subtype /Form /BBox [0 0 200 30] /Resources << /Font << /F1 5 0 R >> >>"),
        stream("600 0 0 0 600 700 d1 0 0 600 700 re f"),
        "<< /Type /Font /Subtype /Type0 /BaseFont /Indexed /Encoding /Identity-H "
        "/DescendantFonts [13 0 R] >>",
        "<< /Type /Font /Subtype /Type0 /BaseFont /Indexed /Encoding /Identity-H "
        "/DescendantFonts [13 0 R] /ToUnicode 14 0 R >>",
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Indexed /DW 600 /W [65 [700 800 900]] >>",
        stream("1 begincodespacerange <0000> <FFFF> endcodespacerange\n"
               "3 beginbfchar <0041> <03B1> <0042> <D83DDE80> <0043> <00660069> endbfchar"),
    ]
    data = "%PDF-1.7\n"
    starts = []
    for i, obj in enumerate(objects, 1):
        starts.append(len(data))
        data += f"{i} 0 obj\n{obj}\nendobj\n"
    start = len(data)
    data += f"xref\n0 {len(starts)+1}\n0000000000 65535 f \n"
    data += "".join(f"{pos:010d} 00000 n \n" for pos in starts)
    data += f"trailer\n<< /Root 1 0 R /Size {len(starts)+1} >>\nstartxref\n{start}\n%%EOF\n"
    return data.encode("ascii")


def fixtures():
    scripts = {
        "hello": "(Hello world) Tj 0 -14 Td (Second line) Tj",
        "rise": "(H) Tj -5 Ts /F1 8 Tf (2) Tj 0 Ts /F1 12 Tf (O) Tj",
        "sideways": "(Body text) Tj ET BT /F1 12 Tf 0 1 -1 0 40 400 Tm (Label) Tj",
        "word_gap": "(Hello) Tj 33 0 Td (world) Tj",
        "kern": "[(Hel) -20 (lo)] TJ",
        "word_adjust": "[(Hello) -300 (world)] TJ",
        "all_space": "(Hello) Tj ( ) Tj (world) Tj",
        "superscript": "(x) Tj 3 3 Td /F1 7 Tf (2) Tj",
        "shadow": "(Bold) Tj 0.3 0 Td (Bold) Tj",
        "reversed": "0 -100 Td (lower) Tj 0 100 Td (upper) Tj",
        "spacing": "1.5 Tc 4 Tw 77 Tz (one two) Tj",
        "slant": "1 0 0.35 1 72 700 Tm [(synthetic) -300 (italic)] TJ",
        "ligature": "/L 12 Tf (A) Tj",
        "unicode": "/L 12 Tf (ABCDEF) Tj",
        "unmapped": r"(A\001B) Tj",
        "composite": "/U 12 Tf <0041004200430044> Tj",
        "missing_map": "(a) Tj /C 12 Tf <004100420043> Tj /F1 12 Tf (z) Tj",
        "empty": "ET 0 0 m 10 10 l S BT",
        "matrix": "0.9 0.25 -0.25 0.9 72 700 Tm (angle) Tj",
        "form": "ET q 1 0 0 1 72 696 cm /X Do Q q 0 1 -1 0 300 300 cm /X Do Q BT",
        "form_slant": "ET q 1 0 0.35 1 72 696 cm /X Do Q BT",
    }
    for name, command in scripts.items():
        yield name, pdf(f"BT /F1 12 Tf 72 700 Td {command} ET"), WORDS
    for rotate in [0, 90, 180, 270]:
        for crop in [False, True]:
            attrs = f"/Rotate {rotate}" + (" /CropBox [10 30 500 700]" if crop else "")
            content = "BT /T 10 Tf 20 50 Td (ABAB) Tj 0 -20 Td [(AB) -400 (BA)] TJ ET"
            yield f"rotate{rotate}_{int(crop)}", pdf(content, attrs), [
                (0, 0, 40, 800), (0, 0, 800, 42), (0, 600, 32, 800)]
    columns = "\n".join(f"BT /F1 12 Tf {x} {700 - i * 16} Td ({label} line {i}) Tj ET"
                        for i in range(1, 9) for x, label in [(72, "Left"), (326, "Right")])
    yield "columns", pdf(columns), [(60, 0, 200, 792), (290, 5, 504, 300), (0, 90, 396, 162)]
    # Uneven widths and fractional positioning catch coordinate rounding
    # and word boundaries which do not show up in whole-page extraction.
    rng = random.Random(0xC0FFEE)
    for i in range(12):
        gs = []
        for j in range(10):
            size = rng.choice([8, 9.5, 11, 12, 15])
            y = 710 - j * 20
            slant = rng.choice([0, 0.2, -0.25])
            scale = rng.choice([80, 100, 115])
            rise = rng.choice([0, 0, -3, 5])
            word = "".join(rng.choices("abcdefnloBCDFxyz IWM", k=18))
            gs.append(f"BT /F1 {size} Tf {scale} Tz {rise} Ts 1 0 {slant} 1 72 {y} Tm ({word}) Tj ET")
        areas = [tuple(rng.uniform(lo, hi) for lo, hi in [(70, 130), (70, 145), (142, 218), (150, 300)])
                 for _ in range(18)]
        yield f"fractional_{i:02}", pdf("\n".join(gs)), areas


def records(cmd, jobs):
    output = subprocess.run(cmd, input=jobs, text=True, stdout=subprocess.PIPE, check=True).stdout
    result = {}
    for line in output.splitlines():
        tag, *fields = line.split("\t")
        if tag == "P":
            name = Path(fields[0]).stem
            result[name] = {"G": [], "S": []}
        else:
            result[name][tag].append((fields[:-1], list(map(float, fields[-1].split()))))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", default="release")
    args = parser.parse_args()
    ROOT.mkdir(parents=True, exist_ok=True)
    cases = {}
    jobs = ""
    for name, data, areas in fixtures():
        path = ROOT / f"{name}.pdf"
        path.write_bytes(data)
        cases[name] = [FULL, *areas]
        jobs += f"{path} " + " ".join(str(x) for rect in cases[name] for x in rect) + "\n"
    hs = records(["target/hs-oracle", "pdf-select"], jobs)
    rs = records([f"target/{args.profile}/examples/pdfselect"], jobs)
    if set(hs) != set(cases) or set(rs) != set(cases):
        raise SystemExit("Missing PDF fixture result")
    issues = 0
    totals = {"G": 0, "S": 0}
    for name in cases:
        if len(hs[name]["S"]) != len(cases[name]):
            raise SystemExit(f"{name} omitted selection query")
        for key in totals:
            expected, got = hs[name][key], rs[name][key]
            totals[key] += len(expected)
            if len(expected) != len(got):
                print(f"{name} {key} expected {len(expected)}, got {len(got)}")
                issues += 1
                continue
            for i, ((a, x), (b, y)) in enumerate(zip(expected, got)):
                if a != b or len(x) != len(y) or not all(abs(p-q) <= .01 for p, q in zip(x, y)):
                    print(f"{name} {key}{i}: {str((a, x))[:145]} vs {str((b, y))[:145]}")
                    issues += 1
                    break
    print(f"{len(cases)} PDF pages, {totals['G']} selectable glyphs, "
          f"{totals['S']} copies and highlight lists, {issues} failing groups")
    if issues:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
