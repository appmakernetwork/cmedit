"""Write the RTF, XLSX, ODT, ODS, EPUB and PDF seeds in tests/fixtures/fuzz.

Usage: python3 -B tools/fuzz_seeds.py tests/fixtures/fuzz
The PDFs need Ghostscript, which embeds CFF subsets, Type 3 fonts, images,
shadings, annotations and (in objects.pdf) object and cross-reference
streams. Without gs the existing PDFs are kept. The other fuzz seeds are
existing fixtures. The Quick Look DOCX, ODT and
EPUB fixtures carry the reference builder's invalid CRCs, so their members
never reach the parsers. See examples/format_fuzz.rs.
"""
import os
import shutil
import subprocess
import sys
import zipfile

BS = "\\"
UNICODE = BS + "u8364?"  # RTF Unicode escape for the euro sign
RTF = (
    r"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0 Times;}{\f1\fswiss Arial;}}"
    r"{\colortbl;\red255\green0\blue0;\red0\green0\blue255;}" "\n"
    r"\paperw12240\margl1440\pard\fi-360\li720\sa120\f0\fs24 Hello {\b bold} "
    r"{\i italic \ul under\ulnone} \cf1 red\cf0  " + UNICODE + r" euro \'e9t\'e9\par" "\n"
    r'{\field{\*\fldinst HYPERLINK "http://x"}{\fldrslt link}}\tab tab\line next\par' "\n"
    r"\trowd\cellx2000\cellx4000 a\cell b\cell\row" "\n"
    r"{\*\ignore me}{\pict\pngblip 89504e47}\page last\par}"
)

RELS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
MAIN = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
PACKAGE = "http://schemas.openxmlformats.org/package/2006"
XLSX = {
    "[Content_Types].xml": f'<?xml version="1.0"?><Types xmlns="{PACKAGE}/content-types">'
    '<Override PartName="/xl/workbook.xml" ContentType="application/'
    'vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>',
    "_rels/.rels": f'<?xml version="1.0"?><Relationships xmlns="{PACKAGE}/relationships">'
    f'<Relationship Id="rId1" Type="{RELS}/officeDocument" Target="xl/workbook.xml"/>'
    "</Relationships>",
    "xl/workbook.xml": f'<?xml version="1.0"?><workbook xmlns="{MAIN}" xmlns:r="{RELS}">'
    '<sheets><sheet name="One" sheetId="1" r:id="rId1"/>'
    '<sheet name="Two" sheetId="2" r:id="rId2"/></sheets></workbook>',
    "xl/_rels/workbook.xml.rels": '<?xml version="1.0"?>'
    f'<Relationships xmlns="{PACKAGE}/relationships">'
    f'<Relationship Id="rId1" Type="{RELS}/worksheet" Target="worksheets/sheet1.xml"/>'
    f'<Relationship Id="rId2" Type="{RELS}/worksheet" Target="worksheets/sheet2.xml"/>'
    f'<Relationship Id="rId3" Type="{RELS}/sharedStrings" Target="sharedStrings.xml"/>'
    "</Relationships>",
    "xl/sharedStrings.xml": f'<?xml version="1.0"?><sst xmlns="{MAIN}" count="2" '
    'uniqueCount="2"><si><t>name</t></si><si><r><t>rich</t></r><r><t> text</t></r>'
    "</si></sst>",
    "xl/worksheets/sheet1.xml": f'<?xml version="1.0"?><worksheet xmlns="{MAIN}">'
    '<dimension ref="A1:D4"/><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c>'
    '<c r="B1" t="s"><v>1</v></c><c r="C1"><v>3.5</v></c></row><row r="2">'
    '<c r="A2"><v>2</v></c><c r="B2"><f>A2*2+SUM(A1:A3)</f></c>'
    '<c r="C2"><f>IF(A2&gt;1,"y","n")</f></c><c r="D2" t="b"><v>1</v></c></row>'
    '<row r="4"><c r="D4"><f>Two!A1&amp;"x"</f><v>7</v></c>'
    '<c r="E4"><f>VLOOKUP(A2,A1:C3,2,FALSE)</f></c></row></sheetData>'
    '<mergeCells count="1"><mergeCell ref="A3:B3"/></mergeCells></worksheet>',
    "xl/worksheets/sheet2.xml": f'<?xml version="1.0"?><worksheet xmlns="{MAIN}">'
    '<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>inline</t></is></c>'
    '<c r="B1"><f>DATE(2020,1,31)+ROUND(1.25,1)</f></c></row></sheetData></worksheet>',
}

ODF_NS = (
    'xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" '
    'xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" '
    'xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" '
    'xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" '
    'xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" '
    'xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" '
    'xmlns:xlink="http://www.w3.org/1999/xlink" '
    'xmlns:of="urn:oasis:names:tc:opendocument:xmlns:of:1.2"'
)


def manifest(kind):
    return (
        '<?xml version="1.0"?><manifest:manifest xmlns:manifest='
        '"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">'
        f'<manifest:file-entry manifest:full-path="/" manifest:media-type="{kind}"/>'
        '<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>'
        "</manifest:manifest>"
    )


ODT = {
    "mimetype": "application/vnd.oasis.opendocument.text",
    "META-INF/manifest.xml": manifest("application/vnd.oasis.opendocument.text"),
    "content.xml": f'<?xml version="1.0"?><office:document-content {ODF_NS}>'
    '<office:automatic-styles><style:style style:name="B" style:family="text">'
    '<style:text-properties fo:font-weight="bold" fo:color="#ff0000" fo:font-size="14pt"/>'
    '</style:style><style:style style:name="C" style:family="paragraph">'
    '<style:paragraph-properties fo:text-align="center" fo:margin-left="2cm"/>'
    "</style:style></office:automatic-styles><office:body><office:text>"
    '<text:h text:outline-level="1">Title</text:h>'
    '<text:p text:style-name="C">Plain <text:span text:style-name="B">bold red</text:span>'
    '<text:s text:c="3"/>gap<text:tab/>tab<text:line-break/>'
    '<text:a xlink:href="http://example.invalid">link</text:a>'
    '<text:note text:note-class="footnote"><text:note-citation>1</text:note-citation>'
    "<text:note-body><text:p>Note text</text:p></text:note-body></text:note>"
    "<office:annotation><text:p>comment</text:p></office:annotation></text:p>"
    '<text:list><text:list-item><text:p>one</text:p><text:list><text:list-item>'
    "<text:p>nested</text:p></text:list-item></text:list></text:list-item>"
    "<text:list-item><text:p>two</text:p></text:list-item></text:list>"
    '<table:table table:name="T"><table:table-column table:number-columns-repeated="2"/>'
    "<table:table-row><table:table-cell><text:p>a</text:p></table:table-cell>"
    '<table:table-cell table:number-columns-spanned="2"><text:p>b</text:p></table:table-cell>'
    '</table:table-row></table:table><draw:frame svg:width="2cm" '
    'xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0">'
    '<draw:image xlink:href="Pictures/x.png"/></draw:frame>'
    "</office:text></office:body></office:document-content>",
}

ODS = {
    "mimetype": "application/vnd.oasis.opendocument.spreadsheet",
    "META-INF/manifest.xml": manifest("application/vnd.oasis.opendocument.spreadsheet"),
    "content.xml": f'<?xml version="1.0"?><office:document-content {ODF_NS}>'
    '<office:body><office:spreadsheet><table:table table:name="One">'
    '<table:table-column table:number-columns-repeated="4"/>'
    '<table:table-row><table:table-cell office:value-type="float" office:value="2">'
    '<text:p>2</text:p></table:table-cell><table:table-cell office:value-type="string">'
    '<text:p>name</text:p></table:table-cell><table:table-cell '
    'table:formula="of:=[.A1]*3+SUM([.A1:.A3])" office:value-type="float" office:value="12">'
    "<text:p>12</text:p></table:table-cell></table:table-row>"
    '<table:table-row table:number-rows-repeated="3"><table:table-cell '
    'table:number-columns-repeated="2"/><table:table-cell office:value-type="date" '
    'office:date-value="2020-01-31"><text:p>31/01/2020</text:p></table:table-cell>'
    "</table:table-row><table:table-row><table:table-cell "
    'table:formula="of:=IF([$Two.A1]&gt;1;&quot;y&quot;;&quot;n&quot;)"/>'
    '<table:table-cell office:value-type="percentage" office:value="0.25"/>'
    "</table:table-row></table:table>"
    '<table:table table:name="Two"><table:table-row><table:table-cell '
    'office:value-type="float" office:value="5"/><table:table-cell '
    'table:formula="of:=ROUND([.A1]/3;2)"/></table:table-row></table:table>'
    "</office:spreadsheet></office:body></office:document-content>",
}

XHTML = '<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{0}</title>'
EPUB = {
    "mimetype": "application/epub+zip",
    "META-INF/container.xml": '<?xml version="1.0"?><container version="1.0" '
    'xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles>'
    '<rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>'
    "</rootfiles></container>",
    "OEBPS/content.opf": '<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" '
    'version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
    '<dc:title>Seed</dc:title><dc:identifier id="id">x</dc:identifier>'
    '<meta name="cover" content="cover"/></metadata><manifest>'
    '<item id="c1" href="text/one.xhtml" media-type="application/xhtml+xml"/>'
    '<item id="c2" href="text/two.xhtml" media-type="application/xhtml+xml"/>'
    '<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>'
    '<item id="cover" href="images/cover.png" media-type="image/png" properties="cover-image"/>'
    '</manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>',
    "OEBPS/nav.xhtml": XHTML.format("Contents") + '</head><body><nav><ol>'
    '<li><a href="text/one.xhtml">One</a></li><li><a href="text/two.xhtml#b">Two</a></li>'
    "</ol></nav></body></html>",
    "OEBPS/text/one.xhtml": XHTML.format("One") + "<style>p { color: red }</style></head><body>"
    "<h1>Chapter one</h1><p>Text with <em>emphasis</em>, <strong>strong</strong>, "
    "<ruby>漢<rt>kan</rt></ruby> and a<br/>break.</p><ul><li>first<ol><li>inner</li>"
    "</ol></li><li>second</li></ul><blockquote><p>Quote</p></blockquote>"
    "<pre>  code\n    indented</pre><table><caption>Cap</caption><tr><th>h</th>"
    '<td colspan="2">d</td></tr></table><img src="../images/cover.png" alt="cover"/>'
    "<dl><dt>term</dt><dd>definition</dd></dl><script>ignored()</script></body></html>",
    "OEBPS/text/two.xhtml": XHTML.format("Two") + '</head><body><section id="b"><h2>Two</h2>'
    "<p>&amp; entities &#169; &#x263A; <del>gone</del> <u>under</u></p>"
    "<details><summary>More</summary><p>hidden</p></details><hr/></section></body></html>",
}


def png():
    import struct
    import zlib

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    rows = b"".join(b"\0" + bytes([x * 60, y * 60, 128]) * 4 for x in range(1) for y in range(4))
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", 4, 4, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


def package(path, members):
    with zipfile.ZipFile(path, "w") as z:
        for name, data in members.items():
            info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            stored = name == "mimetype"
            z.writestr(info, data, zipfile.ZIP_STORED if stored else zipfile.ZIP_DEFLATED)


POSTSCRIPT = r"""%!PS-Adobe-3.0
/F { findfont exch scalefont setfont } bind def
[ /Title (Fuzz seed) /Author (cmedit) /DOCINFO pdfmark
[ /Title (Start) /Page 1 /View [/XYZ 0 792 0] /OUT pdfmark
[ /Title (Second) /Page 2 /OUT pdfmark
<< /PageSize [612 792] >> setpagedevice
% Page 1: base 14 text with kerning, widths, colour spaces and clipping.
72 700 moveto 24 /Times-Roman F (Hello, PDF fuzzing \(1\)) show
72 670 moveto 14 /Helvetica-Bold F 0 0 1 setrgbcolor 2 0 (spaced words) ashow
72 650 moveto 12 /Courier F 0.2 setgray 3 0 32 (wide spaces here) widthshow
72 630 moveto 12 /Symbol F (abgdp) show
72 610 moveto 10 /Times-Italic F 0 1 1 0 setcmykcolor (CMYK italic) show
gsave 300 600 translate 30 rotate 18 /Helvetica F 1 0 0 setrgbcolor
  0 0 moveto (rotated) true charpath stroke grestore
gsave newpath 72 400 moveto 200 400 lineto 136 520 lineto closepath clip
  [6 3] 0 setdash 3 setlinewidth 1 setlinejoin 0.5 0.2 0.8 setrgbcolor
  72 400 200 120 rectstroke 72 400 moveto 272 520 300 380 400 500 curveto stroke
grestore
/Pattern setcolorspace
<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10
   /PaintProc { pop 1 0 0 setrgbcolor 0 0 5 5 rectfill } >> matrix makepattern setcolor
320 400 100 80 rectfill
showpage
% Page 2: smooth shading, an inline-sized image, a Type 3 font and a link.
<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [72 600 300 600]
   /Function << /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >>
   /Extend [true true] >> shfill
gsave 300 500 translate
<< /ShadingType 3 /ColorSpace /DeviceGray /Coords [0 0 0 0 0 60]
   /Function << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 2 >> >> shfill grestore
gsave 72 300 translate 120 90 scale
  8 6 8 [8 0 0 -6 0 6] {<00204060 80a0c0e0 ffe0c0a0 80604020 00112233 44556677
  8899aabb ccddeeff 0f1e2d3c 4b5a6978 8796a5b4 c3d2e1f0>} image grestore
gsave 260 300 translate 80 60 scale /DeviceRGB setcolorspace
  << /ImageType 1 /Width 4 /Height 3 /BitsPerComponent 8 /Decode [0 1 0 1 0 1]
     /ImageMatrix [4 0 0 -3 0 3]
     /DataSource <ff000000ff000000ffffff00ff00ff00ffff102030405060708090a0b0c0d0e0f0>
  >> image grestore
8 dict begin /FontType 3 def /FontMatrix [0.001 0 0 0.001 0 0] def
/FontBBox [0 0 1000 1000] def /Encoding 256 array def
0 1 255 { Encoding exch /.notdef put } for Encoding 65 /box put Encoding 66 /tri put
/BuildChar { 1000 0 0 0 1000 1000 setcachedevice exch begin Encoding exch get
  dup /box eq { 100 100 800 800 rectfill } if
  /tri eq { 0 0 moveto 1000 0 lineto 500 1000 lineto fill } if end } def
currentdict end /Shapes exch definefont pop
72 200 moveto 36 /Shapes F (ABBA) show
[ /Rect [72 150 300 180] /Border [0 0 1] /Action << /Subtype /URI /URI (http://x.test/) >>
  /Subtype /Link /ANN pdfmark
[ /Rect [320 150 500 180] /Contents (A note) /Open true /Subtype /Text /ANN pdfmark
72 160 moveto 12 /Helvetica F (link to x.test) show
showpage
% Page 3: rotated landscape page with many small text runs.
<< /PageSize [792 612] >> setpagedevice
10 /Times-Roman F
0 1 40 { dup 14 mul 40 add 20 exch moveto (Line ) show 20 string cvs show
  ( of repeated text with digits 0123456789) show } for
showpage
"""


def pdfs(out):
    gs = shutil.which("gs")
    if gs is None:
        print("gs not found, keeping the existing PDF seeds", file=sys.stderr)
        return
    source = os.path.join(out, ".seed.ps")
    with open(source, "w", encoding="ascii") as f:
        f.write(POSTSCRIPT)
    common = [gs, "-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-sDEVICE=pdfwrite",
              "-dOmitID", "-dOmitInfoDate", "-dOmitXMP", "-dCompressFonts=true"]
    try:
        for name, extra in [
            ("vectors.pdf", ["-dCompatibilityLevel=1.4"]),
            ("objects.pdf", ["-dCompatibilityLevel=1.7", "-dWriteObjStms=true",
                             "-dWriteXRefStm=true"]),
        ]:
            subprocess.run(common + extra + [f"-sOutputFile={os.path.join(out, name)}",
                                             source], check=True)
    finally:
        os.remove(source)


def main(out):
    with open(os.path.join(out, "styled.rtf"), "w", encoding="ascii", newline="\n") as f:
        f.write(RTF)
    package(os.path.join(out, "formulas.xlsx"), XLSX)
    package(os.path.join(out, "styled.odt"), ODT)
    package(os.path.join(out, "formulas.ods"), ODS)
    package(os.path.join(out, "chapters.epub"), {**EPUB, "OEBPS/images/cover.png": png()})
    pdfs(out)


if __name__ == "__main__":
    main(sys.argv[1])
