"""Deterministic format workloads for format_bench.py. No office suite required."""
import csv
import gzip
import io
import random
import zlib
from html import escape
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile, ZipInfo

XML = '<?xml version="1.0" encoding="UTF-8"?>'
OFFICE = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PACKAGE = "http://schemas.openxmlformats.org/package/2006"
SHEET = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
ODF = "urn:oasis:names:tc:opendocument:xmlns"
MIME = "application/vnd.openxmlformats-officedocument"


def member(z, name, data, compression=ZIP_DEFLATED):
    # ZipInfo avoids recording the time of the benchmark in each member.
    z.writestr(ZipInfo(name, (2020, 1, 2, 3, 4, 6)), data, compress_type=compression)


def relationships(*parts):
    return (XML + f'<Relationships xmlns="{PACKAGE}/relationships">' +
            "".join(f'<Relationship Id="rId{i}" Type="{OFFICE}/{kind}" Target="{name}"/>'
                    for i, (kind, name) in enumerate(parts, 1)) + "</Relationships>")


def ooxml(path, parts, files):
    types = (XML + f'<Types xmlns="{PACKAGE}/content-types">'
             '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
             '<Default Extension="xml" ContentType="application/xml"/>' +
             "".join(f'<Override PartName="/{name}" ContentType="{MIME}.{kind}+xml"/>'
                     for name, kind in parts) + "</Types>")
    with ZipFile(path, "w") as z:
        member(z, "[Content_Types].xml", types)
        member(z, "_rels/.rels", relationships(("officeDocument", parts[0][0])))
        for name, data in files.items():
            member(z, name, data)


def odf(path, kind, content):
    mime = "application/vnd.oasis.opendocument." + kind
    with ZipFile(path, "w") as z:
        member(z, "mimetype", mime, ZIP_STORED)
        member(z, "META-INF/manifest.xml", XML +
               f'<manifest:manifest xmlns:manifest="{ODF}:manifest:1.0" manifest:version="1.2">'
               f'<manifest:file-entry manifest:full-path="/" manifest:media-type="{mime}"/>'
               '<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>'
               '<manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/>'
               '</manifest:manifest>')
        member(z, "styles.xml", XML +
               f'<office:document-styles xmlns:office="{ODF}:office:1.0" office:version="1.2">'
               '<office:styles/></office:document-styles>')
        member(z, "content.xml", XML +
               f'<office:document-content xmlns:office="{ODF}:office:1.0" '
               f'xmlns:text="{ODF}:text:1.0" xmlns:table="{ODF}:table:1.0" '
               f'xmlns:style="{ODF}:style:1.0" xmlns:fo="{ODF}:xsl-fo-compatible:1.0" '
               'office:version="1.2"><office:automatic-styles>'
               '<style:style style:name="Strong" style:family="text">'
               '<style:text-properties fo:font-weight="bold"/></style:style>'
               '</office:automatic-styles>'
               f'<office:body><office:{kind}>{content}</office:{kind}></office:body>'
               '</office:document-content>')


def epub(path, pairs):
    chapters = list(range(0, len(pairs), 200))
    with ZipFile(path, "w") as z:
        member(z, "mimetype", "application/epub+zip", ZIP_STORED)
        member(z, "META-INF/container.xml", XML +
               '<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">'
               '<rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/>'
               '</rootfiles></container>')
        manifest = "".join(f'<item id="s{i}" href="s{i}.xhtml" media-type="application/xhtml+xml"/>'
                           for i in chapters)
        spine = "".join(f'<itemref idref="s{i}"/>' for i in chapters)
        member(z, "book.opf", XML +
               '<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="book">'
               '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
               '<dc:identifier id="book">urn:cmedit:ports</dc:identifier><dc:title>Port records</dc:title>'
               '<dc:language>en</dc:language></metadata><manifest>'
               '<item id="toc" href="nav.ncx" media-type="application/x-dtbncx+xml"/>'
               f'{manifest}</manifest><spine toc="toc">{spine}</spine></package>')
        nav = []
        for order, i in enumerate(chapters, 1):
            body = "".join(f"<p><strong>{a}</strong> {escape(b)}</p>" for a, b in pairs[i:i+200])
            member(z, f"s{i}.xhtml", XML + '<html xmlns="http://www.w3.org/1999/xhtml">'
                   f'<head><title>Log {order}</title></head><body>{body}</body></html>')
            nav.append(f'<navPoint id="s{i}" playOrder="{order}"><navLabel><text>Log {order}</text>'
                       f'</navLabel><content src="s{i}.xhtml"/></navPoint>')
        member(z, "nav.ncx", XML +
               '<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">'
               '<head><meta name="dtb:uid" content="urn:cmedit:ports"/></head>'
               '<docTitle><text>Port records</text></docTitle><navMap>' + "".join(nav) + '</navMap></ncx>')


def pdf(path, streams):
    """One Flate stream per US Letter page and a shared Type 1 font."""
    count = len(streams)
    kids = " ".join(f"{4+2*i} 0 R" for i in range(count))
    objects = [b"<</Type /Catalog /Pages 2 0 R>>",
               f"<</Type /Pages /Kids [{kids}] /Count {count}>>".encode(),
               b"<</Type /Font /Subtype /Type1 /BaseFont /Courier>>"]
    for data in streams:
        stream = zlib.compress(data.encode("ascii"))
        objects += [(f"<</Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
                     f"/Resources << /Font << /F1 3 0 R >> >> /Contents {len(objects)+2} 0 R>>").encode(),
                    f"<</Length {len(stream)} /Filter /FlateDecode>>\nstream\n".encode() +
                    stream + b"\nendstream"]
    with path.open("wb") as f:
        f.write(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
        offsets = []
        for i, obj in enumerate(objects, 1):
            offsets.append(f.tell())
            f.write(f"{i} 0 obj\n".encode() + obj + b"\nendobj\n")
        start, n = f.tell(), len(objects) + 1
        f.write(f"xref\n0 {n}\n0000000000 65535 f \n".encode())
        for at in offsets:
            f.write(f"{at:010} 00000 n \n".encode())
        f.write(f"trailer\n<</Size {n} /Root 1 0 R>>\nstartxref\n{start}\n%%EOF\n".encode())


def prose(folder, count=4000):
    """The same paragraphs in five containers. Compare all words in order."""
    pairs = [(f"Log {i:05d}", f"Berth {i%37+1} received {i*613%1001} crates of cargo. "
              f"The return vessel leaves at high tide on day {i%28+1}.") for i in range(count)]
    lines = [a + " " + b for a, b in pairs]
    (folder/"log.rtf").write_text(r"{\rtf1\ansi\deff0{\fonttbl{\f0 Courier;}}\f0\fs20 " +
                                  "".join(r"{\b " + a + "} " + b + r"\par " for a, b in pairs) + "}",
                                  encoding="ascii")
    body = "".join(f'<w:p w:rsidR="0011AABB"><w:r><w:rPr><w:b/></w:rPr><w:t>{a}</w:t></w:r>'
                   f'<w:r><w:t xml:space="preserve"> {escape(b)}</w:t></w:r></w:p>' for a, b in pairs)
    word = XML + '<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">' + \
        f'<w:body>{body}<w:sectPr/></w:body></w:document>'
    ooxml(folder/"log.docx", [("word/document.xml", "wordprocessingml.document.main")],
          {"word/document.xml": word})
    odf(folder/"log.odt", "text", "".join(
        f'<text:p><text:span text:style-name="Strong">{a}</text:span> {escape(b)}</text:p>'
        for a, b in pairs))
    epub(folder/"log.epub", pairs)
    pdf(folder/"log.pdf", ["BT /F1 9 Tf 16 TL 42 744 Td\n" +
                           "".join(f"({line}) Tj T*\n" for line in lines[i:i+40]) + "ET\n"
                           for i in range(0, count, 40)])
    return " ".join(lines).encode()


def xlsx(path, cells, strings, count=1):
    ids = range(1, count + 1)
    parts = [("xl/workbook.xml", "spreadsheetml.sheet.main")]
    parts.extend((f"xl/worksheets/sheet{i}.xml", "spreadsheetml.worksheet") for i in ids)
    links = [("worksheet", f"worksheets/sheet{i}.xml") for i in ids]
    names = "".join(f'<sheet name="Orders{i if count > 1 else ""}" sheetId="{i}" r:id="rId{i}"/>'
                    for i in ids)
    files = {"xl/workbook.xml": XML + f'<workbook xmlns="{SHEET}" xmlns:r="{OFFICE}">'
             f'<sheets>{names}</sheets></workbook>'}
    body = XML + f'<worksheet xmlns="{SHEET}"><sheetData>{cells}</sheetData></worksheet>'
    for i in ids:
        files[f"xl/worksheets/sheet{i}.xml"] = body
    if strings:
        links.append(("sharedStrings", "sharedStrings.xml"))
        parts.append(("xl/sharedStrings.xml", "spreadsheetml.sharedStrings"))
        files["xl/sharedStrings.xml"] = XML + f'<sst xmlns="{SHEET}">' + \
            "".join(f"<si><t>{escape(s)}</t></si>" for s in strings) + '</sst>'
    files["xl/_rels/workbook.xml.rels"] = relationships(*links)
    ooxml(path, parts, files)


def sheets(folder, rows=18000, formulas=8000):
    names = ['East, pier 2', 'North & South', 'West "A"', 'Tāmaki', 'South', 'West']
    xml, ods = [], []
    records = io.StringIO()
    writer = csv.writer(records, lineterminator="\n")
    for i in range(1, rows+1):
        k, qty, price = i % len(names), (i * 17) % 53 + 1, 100 + (i * 613) % 9103
        values = [i, k, qty, price, qty*price, 1000 + i % 987]
        writer.writerow([i, names[k], *values[2:]])
        fields, office = [], []
        for letter, v in zip("ABCDEF", values):
            kind = ' t="s"' if letter == "B" else ""
            fields.append(f'<c r="{letter}{i}"{kind}><v>{v}</v></c>')
            if letter == "B":
                office.append('<table:table-cell office:value-type="string">'
                              f'<text:p>{escape(names[k])}</text:p></table:table-cell>')
            else:
                office.append(f'<table:table-cell office:value-type="float" office:value="{v}"/>')
        xml.append(f'<row r="{i}">{"".join(fields)}</row>')
        ods.append('<table:table-row>' + "".join(office) + '</table:table-row>')
    xlsx(folder/"orders.xlsx", "".join(xml), names)
    odf(folder/"orders.ods", "spreadsheet",
        '<table:table table:name="Orders"><table:table-column table:number-columns-repeated="6"/>' +
        "".join(ods) + '</table:table>')
    plain = records.getvalue().encode()
    (folder/"orders.csv").write_bytes(plain.replace(b"\n", b"\r\n") * 24)
    totals = io.StringIO()
    writer = csv.writer(totals, lineterminator="\n")
    xml = []
    for i in range(1, formulas+1):
        n, price = i % 57 + 1, (i * 199) % 2000 + 1
        amount = n*price
        writer.writerow([i, n, price, amount, price+n, "large" if amount >= 9000 else "small"])
        xml.append(f'<row r="{i}"><c r="A{i}"><v>{i}</v></c><c r="B{i}"><v>{n}</v></c>'
                   f'<c r="C{i}"><v>{price}</v></c><c r="D{i}"><f>B{i}*C{i}</f></c>'
                   f'<c r="E{i}"><f>SUM(B{i}:C{i})</f></c>'
                   f'<c r="F{i}" t="str"><f>IF(D{i}&gt;=9000,"large","small")</f></c></row>')
    xlsx(folder/"totals.xlsx", "".join(xml), [])
    return plain, totals.getvalue().encode()


def oversized_workbooks(folder):
    """Sheet three straddles CMeDit's workbook-wide limit of 50,000 uncached formulas."""
    rows = range(1, 12001)
    xlsx(folder/"multi.xlsx", "".join(
        f'<row r="{i}"><c r="A{i}"><v>{i}</v></c><c r="B{i}"><f>SUM(A{i},1)</f></c>'
        f'<c r="C{i}"><f>B{i}*2</f></c></row>' for i in rows), [], count=6)
    cells = "".join(
        f'<table:table-row><table:table-cell office:value-type="float" office:value="{i}"/>'
        f'<table:table-cell table:formula="of:=SUM([.A{i}];1)"/>'
        f'<table:table-cell table:formula="of:=[.B{i}]*2"/></table:table-row>' for i in rows)
    odf(folder/"multi.ods", "spreadsheet", "".join(
        f'<table:table table:name="Orders{i}">{cells}</table:table>' for i in range(1, 7)))
    (folder/"multi.expected").write_text("".join(
        f"{i},{i+1},{2*(i+1)}\n" if i <= 1000 else f"{i},,\n" for i in rows), encoding="ascii")


def archives(folder, count=30000):
    with ZipFile(folder/"tree.zip", "w") as z:
        for i in range(count):
            member(z, f"year-{i%10}/area-{i%101:03d}/entry-{i:06d}.txt", f"{i:06d}\n", ZIP_STORED)
    data = bytearray()
    rng = random.Random(9973)
    with ZipFile(folder/"payload.zip", "w") as z:
        for i in range(12):
            block = rng.randbytes(1024*1024) if i % 3 == 0 else rng.randbytes(8192) * 128
            member(z, f"member-{i:02d}.bin", block, ZIP_STORED if i % 4 == 0 else ZIP_DEFLATED)
            data.extend(block)
    return data


def vector_pages(folder):
    """The same 1224×1584 chart with pixel-aligned edges in SVG and PDF."""
    from PIL import Image, ImageDraw

    target = Image.new("RGB", (1224, 1584))
    paint = ImageDraw.Draw(target)
    svg = ['<svg xmlns="http://www.w3.org/2000/svg" width="1224" height="1584" '
           'viewBox="0 0 612 792">']
    operators = []
    colors = ["edf2f4", "d4e8e9", "b4dada", "79c7c7", "309699", "147984",
              "155769", "12394f", "ec8e49", "f6bc5d"]

    def rect(x, y, w, h, color):
        rgb = bytes.fromhex(color)
        paint.rectangle((x*2, y*2, (x+w)*2-1, (y+h)*2-1), tuple(rgb))
        svg.append(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="#{color}"/>')
        fill = " ".join(f"{channel/255:.7f}" for channel in rgb)
        operators.append(f"{fill} rg {x} {792-y-h} {w} {h} re f\n")

    rect(0, 0, 612, 792, "ffffff")
    rect(19, 19, 574, 14, colors[7])
    for col in range(48):
        rect(19+12*col, 44, 10, 4, colors[4+col % 4])
    for row in range(100):
        for col in range(48):
            index = (row*23 + col*17 + row*col % 31) % 73
            rect(19+12*col, 51+7*row, 10, 6, colors[index % 8 if index > 1 else 8+index])
    for i, color in enumerate(colors):
        rect(19+25*i, 765, 24, 8, color)
    (folder/"chart.svg").write_text("".join(svg) + "</svg>", encoding="ascii")
    pdf(folder/"chart.pdf", ["".join(operators)])
    return target


def curves(folder):
    """Exercise curved edges, overlapping fills, joins and fractional strokes."""
    paths = ['<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="1120">',
             '<rect width="100%" height="100%" fill="#ffffff"/>']
    colors = ['#497da2', '#c57731', '#944345', '#259691', '#a0639a', '#d89a18']
    for i in range(2250):
        x, y = 18 + 28*(i % 50), 18 + 24*(i // 50)
        paths.append(f'<path d="M{x} {y}c-4 -16 24 16 21 -7l-6 21q-4 3 -18 1Z" '
                     f'fill="{colors[i % 6]}" stroke="#18446e" stroke-width="1.5"/>')
    (folder/"curves.svg").write_text("".join(paths) + "</svg>", encoding="ascii")


def rasters(folder, source, jxl):
    """Generate inputs from a shared RGB source, flat UI, noise and motion."""
    import subprocess
    from PIL import Image, ImageDraw

    with Image.open(source) as image:
        photo = image.convert("RGB").resize((1280, 1014), Image.Resampling.LANCZOS)
    photo.info.clear()
    photo.save(folder/"photo.png")
    photo.save(folder/"photo-420.jpg", quality=90, subsampling=2)
    photo.save(folder/"photo-prog.jpg", quality=90, progressive=True, subsampling=2)
    photo.save(folder/"photo-lossy.webp", quality=85)
    photo.save(folder/"photo-lossless.webp", lossless=True)
    indexed = photo.convert("P", palette=Image.Palette.ADAPTIVE)
    indexed.save(folder/"photo.gif")
    indexed.resize((4096, 2560), Image.Resampling.NEAREST).save(folder/"indexed.bmp")
    photo.save(folder/"photo.bmp")
    translucent = photo.resize((2229, 1541), Image.Resampling.BICUBIC)
    alpha = Image.new("L", translucent.size)
    pen = ImageDraw.Draw(alpha)
    for y in range(0, translucent.height, 7):
        pen.rectangle((0, y, translucent.width, y+6), fill=1+y % 254)
    translucent.putalpha(alpha)
    translucent.save(folder/"alpha.webp", quality=85)

    small = photo.resize((640, 507))
    frames = []
    for i in range(24):
        frame = small.copy()
        ImageDraw.Draw(frame).ellipse((i*20, 100, i*20+120, 220), fill=(255, 60, 60))
        frames.append(frame.convert("P", palette=Image.Palette.ADAPTIVE))
    frames[0].save(folder/"anim.gif", save_all=True, append_images=frames[1:],
                   duration=60, loop=0, optimize=False)

    screen = Image.new("RGBA", (1920, 1080), (24, 27, 32, 255))
    draw = ImageDraw.Draw(screen)
    for y in range(40, screen.height, 24):
        draw.rectangle((32, y, 240, y+16), fill=(42, 47, 58, 255))
        draw.text((260, y), "Berth log   042   Return vessel expected at high tide",
                  fill=(190, 210, 230, 255))
    for x in range(0, screen.width, 32):
        draw.rectangle((x, 0, x+31, 23), fill=(x % 256, 95, 150, 128+x % 128))
    screen.save(folder/"screen.png")
    screen.save(folder/"screen-lossless.webp", lossless=True)
    screen.save(folder/"screen-alpha.webp", quality=85)
    screen.convert("RGB").save(folder/"screen.bmp")

    noise = Image.frombytes("RGB", (1024, 768), random.Random(42).randbytes(1024*768*3))
    noise.save(folder/"noise.png")
    noise.save(folder/"noise.ppm")
    large = photo.resize((4096, 2560), Image.Resampling.LANCZOS)
    large.save(folder/"large.png")
    large.save(folder/"large.bmp")
    large.save(folder/"large.jpg", quality=90, subsampling=2)
    large.save(folder/"large.ppm")
    large.convert("L").save(folder/"large.pgm")
    large.convert("1").save(folder/"large.pbm")
    if jxl:
        large.resize((3071, 2213), Image.Resampling.BICUBIC).save(folder/"tiles.png")
        for stem, distance in [("photo", 0), ("photo", 1), ("screen", 0), ("tiles", 0), ("tiles", 1)]:
            subprocess.run(["cjxl", f"{stem}.png", f"{stem}-{distance}.jxl", "-d", str(distance),
                            "-e", "7", "--num_threads=3", "--quiet"], cwd=folder, check=True)


def short_lines():
    # One 12-bit instrument reading per line, with varied digit counts.
    readings = "".join(f"{i*7919 % 4096}\n" for i in range(4096)).encode("ascii")
    return readings * 768


def documents(folder):
    line = "Sailing report · Tāmaki Makaurau → 東京 ⛵".encode()
    (folder/"log.txt").write_bytes((line.ljust(127, b" ") + b"\n") * 65536)
    (folder/"readings.txt").write_bytes(short_lines())
    (folder/"prose.expected").write_bytes(prose(folder))
    orders, totals = sheets(folder)
    (folder/"orders.expected").write_bytes(orders)
    (folder/"totals.expected").write_bytes(totals)
    oversized_workbooks(folder)
    (folder/"payload.expected").write_bytes(archives(folder))
    with ZipFile(folder/"large-member.zip", "w") as z:
        data = random.Random(424242).randbytes(15*1024*1024)
        member(z, "bench/0", data)
    (folder/"large-member.expected").write_bytes(data)
    vector_pages(folder).save(folder/"chart.expected.png")
    (folder/"chart.svgz").write_bytes(gzip.compress((folder/"chart.svg").read_bytes(), mtime=0))
    curves(folder)
