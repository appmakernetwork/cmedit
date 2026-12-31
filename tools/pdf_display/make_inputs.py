from pathlib import Path
import sys
import os
import shutil
import runpy
import json

R = Path.cwd()
S = Path(os.environ["S"])
D = S / "docs"
sys.path.insert(0, str(R / "tools"))
from pdf_raster_bench import fixtures
from format_bench import digest

ref = Path(os.environ["REFERENCE"]) / "docs/plans/bench"
gen = runpy.run_path(str(ref / "gen_pdfrender.py"))
single = gen["page_doc"]
docs = {}


def add(key, category, src):
    file = D / (key + ".pdf")
    if isinstance(src, Path):
        if src != file:
            shutil.copyfile(src, file)
    else:
        src.write(file)
    docs[key] = dict(
        category=category, input_sha256=digest(file), bytes=file.stat().st_size
    )


for key in [
    "forms",
    "images",
    "meshes",
    "paths",
    "patterns",
    "rotate90",
    "shadings",
    "text",
    "transparency",
    "type3",
]:
    add(key, "fixture", ref / f"pdf/{key}.pdf")
for name, path in [
    ("mime-spec", "/usr/share/doc/shared-mime-info/shared-mime-info-spec.pdf"),
    ("print-test", "/usr/share/cups/data/default-testpage.pdf"),
    ("cups-en", "/usr/share/cups/data/form_english.pdf"),
    ("cups-ru", "/usr/share/cups/data/form_russian.pdf"),
]:
    if Path(path).is_file():
        add(name, "installed", Path(path))
for file in fixtures(D):
    add(file.stem, "scan", file)
sentences = "".join(
    f"BT /F 10 Tf 31 {752 - 13 * n} Td (Section {n:02} - transaction / ordinary text: The quick brown fox jumps over the lazy dog. 0123456) Tj ET\n"
    for n in range(55)
)
ttf = Path("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").read_bytes()
for embed in [True, False]:
    key = "embedded-text" if embed else "substitute-text"
    descriptor = " /FontFile2 7 0 R" if embed else ""
    objs = [
        (
            5,
            "<< /Type /Font /Subtype /TrueType /BaseFont /DejaVuSans /FirstChar 32 /LastChar 126 /Widths ["
            + "560 " * 95
            + "] /Encoding /WinAnsiEncoding /FontDescriptor 6 0 R >>",
        ),
        (
            6,
            "<< /Type /FontDescriptor /FontName /DejaVuSans /Flags 32 /FontBBox [-1021 -463 1793 1232] /ItalicAngle 0 /Ascent 928 /Descent -236 /CapHeight 730 /StemV 82"
            + descriptor
            + " >>",
        ),
    ]
    if embed:
        objs.append((7, (f"/Length1 {len(ttf)}", ttf)))
    add(
        key,
        "text",
        single(
            sentences, "/Font << /F 5 0 R >>", media="[0 0 612 792]", extra_objs=objs
        ),
    )
body = "".join(
    f"{i} 0.4 0.7 rg {20 + 8 * (j % 67)} {20 + 8 * (j // 67)} 7 7 re f\n"
    for j, i in enumerate(((j % 11) / 10 for j in range(6300)))
)
add("rectangles", "vector", single(body, media="[0 0 580 800]"))
for key, families in [
    ("noto-sans", ["NotoSansCJKjp-Regular"]),
    ("noto-serif", ["NotoSerifCJKjp-Regular"]),
    ("noto-both", ["NotoSansCJKjp-Regular", "NotoSerifCJKjp-Regular"]),
    ("noto-alias", ["NotoSansCJKjp-Regular", "NotoSansJP"]),
]:
    words = "東京日本語中文漢字京都"
    mapping = "\n".join(f"<{i:04X}> <{ord(c):04X}>" for i, c in enumerate(words, 1))
    codes = "".join(f"{i:04X}" for i in range(1, len(words) + 1))
    res, objs, streams = [], [], []
    for index, family in enumerate(families):
        f = 5 + index * 4
        res.append(f"/F{index} {f} 0 R")
        objs += [
            (
                f,
                f"<< /Type /Font /Subtype /Type0 /BaseFont /{family} /Encoding /Identity-H /DescendantFonts [{f + 1} 0 R] /ToUnicode {f + 3} 0 R >>",
            ),
            (
                f + 1,
                f"<< /Type /Font /Subtype /CIDFontType0 /BaseFont /{family} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {f + 2} 0 R /DW 1000 >>",
            ),
            (
                f + 2,
                f"<< /Type /FontDescriptor /FontName /{family} /Flags 4 /FontBBox [0 -250 1000 1000] /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 733 /StemV 80 >>",
            ),
            (
                f + 3,
                (
                    "",
                    f"/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n{len(words)} beginbfchar\n{mapping}\nendbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend end",
                ),
            ),
        ]
        streams.append(f"BT /F{index} 26 Tf 24 {172 - index * 64} Td <{codes}> Tj ET")
    add(
        key,
        "large-system-font",
        single(
            "\n".join(streams),
            "/Font << " + " ".join(res) + " >>",
            media="[0 0 360 240]",
            extra_objs=objs,
        ),
    )
(S / "inputs.json").write_text(json.dumps(docs, indent=2))
print("Prepared", len(docs), "PDFs")
