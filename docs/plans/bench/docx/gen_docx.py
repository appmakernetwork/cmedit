#!/usr/bin/env python3
"""Pinned-font synthetic OOXML (.docx) corpus generator (Plan 0043, Workstream H).

Generates deterministic raw OOXML .docx fixtures using Python stdlib only.
All fixtures use ONLY Liberation Serif/Sans/Mono and DejaVu Serif/Sans/Sans Mono
(verified against fc-list and pdffonts) and declare compatibilityMode=15.

Usage:
    gen_docx.py OUTDIR [--only NAME...] [--tier TIER...] [--list]
"""

import argparse
import io
import json
import os
import random
import struct
import sys
import zipfile
import zlib
from xml.sax.saxutils import escape as xml_escape

# Canonical OOXML namespaces
NS_W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
NS_R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NS_WP = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
NS_A = "http://schemas.openxmlformats.org/drawingml/2006/main"
NS_PIC = "http://schemas.openxmlformats.org/drawingml/2006/picture"
NS_WPS = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
NS_WPG = "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"
NS_C = "http://schemas.openxmlformats.org/drawingml/2006/chart"
NS_M = "http://schemas.openxmlformats.org/officeDocument/2006/math"
NS_MC = "http://schemas.openxmlformats.org/markup-compatibility/2006"
NS_W14 = "http://schemas.microsoft.com/office/word/2010/wordml"
NS_REL = "http://schemas.openxmlformats.org/package/2006/relationships"
NS_CT = "http://schemas.openxmlformats.org/package/2006/content-types"

PINNED_FONTS = (
    "Liberation Serif",
    "Liberation Sans",
    "Liberation Mono",
    "DejaVu Serif",
    "DejaVu Sans",
    "DejaVu Sans Mono",
)

# Deterministic English vocabulary (clean words; NO_LIG_WORDS avoids fi/fl/ff for DejaVu tests)
WORDS_BASE = [
    "alpha", "anchor", "archive", "array", "atlas", "autumn", "balance", "banner",
    "barrel", "beacon", "bench", "border", "branch", "bridge", "bucket", "bundle",
    "cabin", "cable", "camera", "candle", "canopy", "canvas", "carbon", "carpet",
    "castle", "cedar", "center", "chain", "chalk", "chapter", "chart", "chrono",
    "cinder", "circle", "cistern", "clause", "clover", "cluster", "cobalt", "column",
    "comet", "compass", "copper", "coral", "corner", "corpus", "cotton", "counter",
    "cradle", "crater", "crest", "crimson", "crystal", "current", "cursor", "custom",
    "dagger", "datum", "delta", "desert", "detail", "device", "diagram", "direct",
    "domain", "double", "drawer", "driver", "ember", "engine", "engine", "epoch",
    "factor", "falcon", "fender", "ferry", "forest", "format", "fossil", "frame",
    "garden", "garnet", "gasket", "gather", "glacier", "global", "granite", "graph",
    "gravel", "grid", "ground", "gutter", "hammer", "harbor", "header", "helium",
    "herald", "horizon", "humble", "hybrid", "image", "indent", "index", "indigo",
    "inkwell", "inline", "input", "island", "ivory", "jacket", "jasper", "journal",
    "kernel", "kettle", "ladder", "lagoon", "lantern", "lattice", "laurel", "layout",
    "leader", "ledger", "legend", "length", "letter", "level", "linear", "linen",
    "locket", "lumber", "magnet", "manual", "maple", "marble", "margin", "marker",
    "matrix", "meadow", "measure", "median", "memory", "mercury", "method", "metric",
    "mirror", "model", "module", "moment", "mortar", "mosaic", "motion", "mountain",
    "narrow", "nectar", "needle", "nested", "neutral", "nickel", "nimbus", "normal",
    "number", "object", "octave", "offset", "olive", "opaque", "option", "oracle",
    "orange", "orchid", "order", "origin", "osprey", "output", "oxygen", "packet",
    "paddle", "page", "palace", "panel", "paper", "parcel", "parent", "parser",
    "pastel", "patent", "pattern", "pebble", "pencil", "pepper", "period", "pewter",
    "phrase", "pillar", "pillow", "pinion", "planet", "plaster", "plate", "plinth",
    "pocket", "point", "polish", "pollen", "poplar", "portal", "poster", "powder",
    "prefix", "preset", "primer", "prism", "probe", "prompt", "proper", "proton",
    "pulley", "pumice", "purple", "puzzle", "python", "quartz", "quiver", "radial",
    "radius", "rafter", "random", "raster", "ratio", "raven", "record", "region",
    "render", "repeat", "report", "result", "ribbon", "ridge", "ripple", "river",
    "rocket", "roller", "rosette", "router", "rubber", "rudder", "runner", "russet",
    "saddle", "saffron", "salmon", "sample", "sandal", "saturn", "scalar", "scale",
    "scarab", "schema", "screen", "script", "scroll", "season", "second", "sector",
    "segment", "select", "senate", "sensor", "sequel", "series", "server", "shadow",
    "shape", "shard", "sheet", "shell", "shield", "shingle", "signal", "silver",
    "simple", "sinew", "single", "sketch", "slate", "sleeve", "slider", "socket",
    "sodium", "solder", "solid", "sonnet", "source", "spacer", "sparrow", "spiral",
    "splice", "sponge", "spring", "spruce", "square", "stable", "stack", "stanza",
    "staple", "static", "stator", "steady", "steel", "stencil", "stitch", "stone",
    "strand", "stream", "street", "stride", "string", "stripe", "stroke", "studio",
    "stylus", "subset", "summer", "summit", "sundial", "supply", "survey", "switch",
    "symbol", "syntax", "system", "table", "tablet", "tackle", "tallow", "tandem",
    "tangle", "target", "tartan", "tassel", "tavern", "temple", "tender", "tensor",
    "terrace", "tether", "thatch", "theme", "thimble", "thistle", "thread", "thresh",
    "throne", "ticket", "timber", "tinder", "tinsel", "toggle", "token", "topaz",
    "torque", "tower", "tracer", "track", "trail", "trance", "travel", "treble",
    "trench", "trestle", "tripod", "trolley", "trowel", "tulip", "tundra", "tunnel",
    "turban", "turret", "turtle", "tussock", "twilight", "umber", "unison", "unit",
    "upward", "valley", "valve", "vanish", "vapor", "vector", "velvet", "vendor",
    "veneer", "verdict", "vermilion", "vertex", "vessel", "vestry", "viaduct", "violet",
    "violin", "viridian", "vision", "volume", "vortex", "walnut", "warden", "washer",
    "water", "weaver", "wedge", "weight", "whistle", "wicker", "widget", "widow",
    "willow", "window", "winter", "wire", "wizard", "wombat", "wonder", "wooden",
    "worker", "wrench", "yarrow", "yellow", "zenith", "zephyr", "zircon", "zodiac",
]

# Remove any word containing ff, fi, fl so DejaVu prose avoids ligature drift if requested
WORDS_NO_LIG = [w for w in WORDS_BASE if "ff" not in w and "fi" not in w and "fl" not in w]


def make_prose(seed, sentences=6, words_per_sentence=(10, 18), no_lig=False):
    rng = random.Random(seed)
    vocab = WORDS_NO_LIG if no_lig else WORDS_BASE
    out = []
    for _ in range(sentences):
        n = rng.randint(words_per_sentence[0], words_per_sentence[1])
        ws = [rng.choice(vocab) for _ in range(n)]
        ws[0] = ws[0].capitalize()
        if n > 8 and rng.random() < 0.5:
            ci = rng.randint(3, n - 3)
            ws[ci] = ws[ci] + ","
        out.append(" ".join(ws) + ".")
    return " ".join(out)


# ---------------------------------------------------------------------------
# Pure-stdlib tiny PNG and JPEG generators
# ---------------------------------------------------------------------------

def make_png(width=64, height=48, variant=0):
    """Create a deterministic RGB PNG with stdlib zlib + struct."""
    def chunk(ctype, data):
        c = ctype + data
        return struct.pack(">I", len(data)) + c + struct.pack(">I", zlib.crc32(c) & 0xFFFFFFFF)

    rows = []
    for y in range(height):
        row = bytearray([0])  # filter type 0 (None)
        for x in range(width):
            if x < 2 or y < 2 or x >= width - 2 or y >= height - 2:
                r, g, b = (30, 50, 90) if variant == 0 else (90, 30, 40)
            elif ((x // 8) + (y // 8)) % 2 == 0:
                if variant == 0:
                    r, g, b = (60 + (x * 180) // max(1, width), 130, 210)
                else:
                    r, g, b = (220, 120 + (y * 100) // max(1, height), 60)
            else:
                r, g, b = (235, 240, 248) if variant == 0 else (248, 238, 230)
            row.extend((r, g, b))
        rows.append(bytes(row))

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(b"".join(rows), 6)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", idat)
        + chunk(b"IEND", b"")
    )


def make_jpeg(width=64, height=48):
    """Create a valid baseline 4:4:4 JFIF JPEG with pure stdlib (DC-only 8x8 blocks)."""
    q_luma = [8] * 64
    q_chroma = [8] * 64
    dc_bits = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0]
    dc_vals = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
    dc_codes = {}
    code = 0
    idx = 0
    for bits_len in range(1, 17):
        for _ in range(dc_bits[bits_len - 1]):
            dc_codes[dc_vals[idx]] = (code, bits_len)
            code += 1
            idx += 1
        code <<= 1

    ac_bits = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    ac_vals = [0x00, 0x01]
    eob_code = (0, 1)

    class BitWriter:
        def __init__(self):
            self.buf = bytearray()
            self.acc = 0
            self.nbits = 0

        def write(self, val, n):
            for i in range(n - 1, -1, -1):
                self.acc = (self.acc << 1) | ((val >> i) & 1)
                self.nbits += 1
                if self.nbits == 8:
                    self.buf.append(self.acc)
                    if self.acc == 0xFF:
                        self.buf.append(0x00)
                    self.acc = 0
                    self.nbits = 0

        def flush(self):
            if self.nbits > 0:
                self.write((1 << (8 - self.nbits)) - 1, 8 - self.nbits)
            return bytes(self.buf)

    def encode_dc(bw, diff):
        if diff == 0:
            c, l = dc_codes[0]
            bw.write(c, l)
            return
        cat = abs(diff).bit_length()
        c, l = dc_codes[cat]
        bw.write(c, l)
        bits = diff if diff > 0 else ((1 << cat) - 1 + diff)
        bw.write(bits, cat)

    def make_dht(tc_th, bits, vals):
        payload = bytes([tc_th]) + bytes(bits) + bytes(vals)
        return b"\xff\xc4" + struct.pack(">H", len(payload) + 2) + payload

    def make_dqt(tq, table):
        payload = bytes([tq]) + bytes(table)
        return b"\xff\xdb" + struct.pack(">H", len(payload) + 2) + payload

    mw = (width + 7) // 8
    mh = (height + 7) // 8
    bw = BitWriter()
    prev = [0, 0, 0]
    palette = [
        (-50, 60, -40),
        (20, -40, 70),
        (60, -30, -30),
        (-80, 0, 0),
    ]
    for by in range(mh):
        for bx in range(mw):
            col = palette[(bx + by) % len(palette)]
            for comp in range(3):
                dc_val = col[comp]
                encode_dc(bw, dc_val - prev[comp])
                prev[comp] = dc_val
                bw.write(*eob_code)
    scan_data = bw.flush()

    out = bytearray()
    out += b"\xff\xd8"
    app0 = b"JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00"
    out += b"\xff\xe0" + struct.pack(">H", len(app0) + 2) + app0
    out += make_dqt(0, q_luma)
    out += make_dqt(1, q_chroma)
    sof = struct.pack(">BHHB", 8, height, width, 3) + bytes([1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1])
    out += b"\xff\xc0" + struct.pack(">H", len(sof) + 2) + sof
    out += make_dht(0x00, dc_bits, dc_vals)
    out += make_dht(0x01, dc_bits, dc_vals)
    out += make_dht(0x10, ac_bits, ac_vals)
    out += make_dht(0x11, ac_bits, ac_vals)
    sos = bytes([3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0])
    out += b"\xff\xda" + struct.pack(">H", len(sos) + 2) + sos
    out += scan_data
    out += b"\xff\xd9"
    return bytes(out)


# ---------------------------------------------------------------------------
# Reusable OOXML package builder
# ---------------------------------------------------------------------------

def default_theme_xml():
    return '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="PinnedTheme">
  <a:themeElements>
    <a:clrScheme name="PinnedColors">
      <a:dk1><a:srgbClr val="111111"/></a:dk1>
      <a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:dk2><a:srgbClr val="1F497D"/></a:dk2>
      <a:lt2><a:srgbClr val="EEECE1"/></a:lt2>
      <a:accent1><a:srgbClr val="2E6DA4"/></a:accent1>
      <a:accent2><a:srgbClr val="C0504D"/></a:accent2>
      <a:accent3><a:srgbClr val="4E9A06"/></a:accent3>
      <a:accent4><a:srgbClr val="8064A2"/></a:accent4>
      <a:accent5><a:srgbClr val="31859C"/></a:accent5>
      <a:accent6><a:srgbClr val="E46C0A"/></a:accent6>
      <a:hlink><a:srgbClr val="0055AA"/></a:hlink>
      <a:folHlink><a:srgbClr val="663399"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="PinnedFonts">
      <a:majorFont>
        <a:latin typeface="Liberation Sans"/>
        <a:ea typeface="Liberation Sans"/>
        <a:cs typeface="Liberation Sans"/>
      </a:majorFont>
      <a:minorFont>
        <a:latin typeface="Liberation Serif"/>
        <a:ea typeface="Liberation Serif"/>
        <a:cs typeface="Liberation Serif"/>
      </a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="PinnedFmt">
      <a:fillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
      </a:fillStyleLst>
      <a:lnStyleLst>
        <a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="19050"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="28575"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
      </a:lnStyleLst>
      <a:effectStyleLst>
        <a:effectStyle><a:effectLst/></a:effectStyle>
        <a:effectStyle><a:effectLst/></a:effectStyle>
        <a:effectStyle><a:effectLst/></a:effectStyle>
      </a:effectStyleLst>
      <a:bgFillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
      </a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>'''


def default_font_table_xml():
    entries = []
    for fam in PINNED_FONTS:
        pitch = "fixed" if "Mono" in fam else "variable"
        ffam = "modern" if "Mono" in fam else ("swiss" if "Sans" in fam else "roman")
        entries.append(
            f'  <w:font w:name="{fam}">\n'
            f'    <w:charset w:val="00"/>\n'
            f'    <w:family w:val="{ffam}"/>\n'
            f'    <w:pitch w:val="{pitch}"/>\n'
            f'  </w:font>'
        )
    return (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        f'<w:fonts xmlns:w="{NS_W}">\n'
        + "\n".join(entries)
        + "\n</w:fonts>"
    )


def default_settings_xml(even_and_odd=False, default_tab_stop=720, extra=""):
    eo = "<w:evenAndOddHeaders/>" if even_and_odd else ""
    return f'''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:settings xmlns:w="{NS_W}">
  {eo}
  <w:defaultTabStop w:val="{default_tab_stop}"/>
  <w:compat>
    <w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/>
  </w:compat>
  {extra}
</w:settings>'''


def default_styles_xml(default_font="Liberation Serif", default_sz_hp=22, extra_styles="", kern_default="0"):
    kern_tag = f'<w:kern w:val="{kern_default}"/>' if kern_default is not None else ""
    return f'''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="{NS_W}" xmlns:mc="{NS_MC}" xmlns:w14="{NS_W14}" mc:Ignorable="w14">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="{default_font}" w:hAnsi="{default_font}" w:cs="{default_font}"/>
        <w:sz w:val="{default_sz_hp}"/>
        <w:szCs w:val="{default_sz_hp}"/>
        {kern_tag}
      </w:rPr>
    </w:rPrDefault>
    <w:pPrDefault>
      <w:pPr>
        <w:spacing w:before="0" w:after="160" w:line="276" w:lineRule="auto"/>
      </w:pPr>
    </w:pPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
    <w:qFormat/>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:pPr>
      <w:keepNext/>
      <w:keepLines/>
      <w:spacing w:before="240" w:after="120"/>
    </w:pPr>
    <w:rPr>
      <w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/>
      <w:b/>
      <w:color w:val="1F497D" w:themeColor="dk2"/>
      <w:sz w:val="32"/>
      <w:szCs w:val="32"/>
    </w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/>
    <w:basedOn w:val="Normal"/>
    <w:next w:val="Normal"/>
    <w:pPr>
      <w:keepNext/>
      <w:keepLines/>
      <w:spacing w:before="200" w:after="80"/>
    </w:pPr>
    <w:rPr>
      <w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/>
      <w:b/>
      <w:color w:val="2E6DA4" w:themeColor="accent1"/>
      <w:sz w:val="26"/>
      <w:szCs w:val="26"/>
    </w:rPr>
  </w:style>
  <w:style w:type="character" w:styleId="StrongAccent">
    <w:name w:val="Strong Accent"/>
    <w:rPr>
      <w:b/>
      <w:color w:val="C0504D" w:themeColor="accent2"/>
    </w:rPr>
  </w:style>
  <w:style w:type="character" w:styleId="Hyperlink">
    <w:name w:val="Hyperlink"/>
    <w:rPr>
      <w:color w:val="0055AA" w:themeColor="hlink"/>
      <w:u w:val="single"/>
    </w:rPr>
  </w:style>
  <w:style w:type="table" w:styleId="TableGrid">
    <w:name w:val="Table Grid"/>
    <w:tblPr>
      <w:tblBorders>
        <w:top w:val="single" w:sz="4" w:space="0" w:color="888888"/>
        <w:left w:val="single" w:sz="4" w:space="0" w:color="888888"/>
        <w:bottom w:val="single" w:sz="4" w:space="0" w:color="888888"/>
        <w:right w:val="single" w:sz="4" w:space="0" w:color="888888"/>
        <w:insideH w:val="single" w:sz="4" w:space="0" w:color="888888"/>
        <w:insideV w:val="single" w:sz="4" w:space="0" w:color="888888"/>
      </w:tblBorders>
      <w:tblCellMar>
        <w:top w:w="60" w:type="dxa"/>
        <w:left w:w="108" w:type="dxa"/>
        <w:bottom w:w="60" w:type="dxa"/>
        <w:right w:w="108" w:type="dxa"/>
      </w:tblCellMar>
    </w:tblPr>
  </w:style>
  {extra_styles}
</w:styles>'''


def default_numbering_xml():
    # abstractNums 1..7 for each required format + 8 for 3-level outline
    formats = [
        (1, "decimal", "%1."),
        (2, "lowerLetter", "%1)"),
        (3, "upperLetter", "%1."),
        (4, "lowerRoman", "%1."),
        (5, "upperRoman", "%1."),
        (6, "bullet", "•"),
        (7, "none", ""),
    ]
    abstracts = []
    nums = []
    for aid, fmt, txt in formats:
        rpr = '<w:rPr><w:rFonts w:ascii="Liberation Sans" w:hAnsi="Liberation Sans"/></w:rPr>' if fmt == "bullet" else ""
        abstracts.append(f'''  <w:abstractNum w:abstractNumId="{aid}">
    <w:multiLevelType w:val="singleLevel"/>
    <w:lvl w:ilvl="0">
      <w:start w:val="1"/>
      <w:numFmt w:val="{fmt}"/>
      <w:lvlText w:val="{xml_escape(txt)}"/>
      <w:lvlJc w:val="left"/>
      <w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr>
      {rpr}
    </w:lvl>
  </w:abstractNum>''')
        nums.append(f'  <w:num w:numId="{aid}"><w:abstractNumId w:val="{aid}"/></w:num>')

    # Multi-level 3-tier outline (abstractNumId=8, numId=8; restart copy numId=9 with startOverride=1)
    abstracts.append('''  <w:abstractNum w:abstractNumId="8">
    <w:multiLevelType w:val="multilevel"/>
    <w:lvl w:ilvl="0">
      <w:start w:val="1"/>
      <w:numFmt w:val="decimal"/>
      <w:lvlText w:val="%1."/>
      <w:lvlJc w:val="left"/>
      <w:pPr><w:ind w:left="540" w:hanging="540"/></w:pPr>
    </w:lvl>
    <w:lvl w:ilvl="1">
      <w:start w:val="1"/>
      <w:numFmt w:val="decimal"/>
      <w:lvlText w:val="%1.%2."/>
      <w:lvlJc w:val="left"/>
      <w:pPr><w:ind w:left="1080" w:hanging="540"/></w:pPr>
    </w:lvl>
    <w:lvl w:ilvl="2">
      <w:start w:val="1"/>
      <w:numFmt w:val="lowerLetter"/>
      <w:lvlText w:val="%1.%2.%3)"/>
      <w:lvlJc w:val="left"/>
      <w:pPr><w:ind w:left="1620" w:hanging="540"/></w:pPr>
    </w:lvl>
  </w:abstractNum>''')
    nums.append('  <w:num w:numId="8"><w:abstractNumId w:val="8"/></w:num>')
    nums.append('''  <w:num w:numId="9">
    <w:abstractNumId w:val="8"/>
    <w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride>
    <w:lvlOverride w:ilvl="1"><w:startOverride w:val="1"/></w:lvlOverride>
  </w:num>''')
    nums.append('''  <w:num w:numId="10">
    <w:abstractNumId w:val="1"/>
    <w:lvlOverride w:ilvl="0"><w:startOverride w:val="5"/></w:lvlOverride>
  </w:num>''')

    return (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
        f'<w:numbering xmlns:w="{NS_W}">\n'
        + "\n".join(abstracts)
        + "\n"
        + "\n".join(nums)
        + "\n</w:numbering>"
    )


def default_core_xml(title="CMeDit DOCX Fixture", creator="CMeDit Oracle"):
    return f'''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"
                   xmlns:dc="http://purl.org/dc/elements/1.1/"
                   xmlns:dcterms="http://purl.org/dc/terms/"
                   xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <dc:title>{xml_escape(title)}</dc:title>
  <dc:creator>{xml_escape(creator)}</dc:creator>
  <dcterms:created xsi:type="dcterms:W3CDTF">2026-01-01T00:00:00Z</dcterms:created>
  <dcterms:modified xsi:type="dcterms:W3CDTF">2026-01-01T00:00:00Z</dcterms:modified>
</cp:coreProperties>'''


def default_app_xml():
    return '''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties">
  <Application>CMeDit-Oracle-GenDocx</Application>
</Properties>'''


class DocxBuilder:
    """Builds a clean OOXML .docx package with deterministic ZIP timestamps."""

    def __init__(self, title="CMeDit DOCX Fixture", default_font="Liberation Serif",
                 default_sz_hp=22, even_and_odd=False, default_tab_stop=720,
                 extra_styles="", kern_default="0"):
        self.title = title
        self.body_items = []
        self.sect_pr = (
            '<w:sectPr>'
            '<w:pgSz w:w="12240" w:h="15840"/>'
            '<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" '
            'w:header="720" w:footer="720" w:gutter="0"/>'
            '</w:sectPr>'
        )
        self.styles_xml = default_styles_xml(default_font, default_sz_hp, extra_styles, kern_default)
        self.settings_xml = default_settings_xml(even_and_odd, default_tab_stop)
        self.numbering_xml = default_numbering_xml()
        self.theme_xml = default_theme_xml()
        self.font_table_xml = default_font_table_xml()
        self.core_xml = default_core_xml(title=title)
        self.app_xml = default_app_xml()

        self.doc_rels = [
            ("rId1", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles", "styles.xml"),
            ("rId2", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings", "settings.xml"),
            ("rId3", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering", "numbering.xml"),
            ("rId4", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme", "theme/theme1.xml"),
            ("rId5", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable", "fontTable.xml"),
        ]
        self._next_rid = 6
        self.extra_parts = {}  # zip_path -> bytes | str
        self.content_type_overrides = [
            ("/word/document.xml", "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"),
            ("/word/styles.xml", "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"),
            ("/word/settings.xml", "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"),
            ("/word/numbering.xml", "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"),
            ("/word/theme/theme1.xml", "application/vnd.openxmlformats-officedocument.theme+xml"),
            ("/word/fontTable.xml", "application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml"),
            ("/docProps/core.xml", "application/vnd.openxmlformats-package.core-properties+xml"),
            ("/docProps/app.xml", "application/vnd.openxmlformats-officedocument.extended-properties+xml"),
        ]
        self.content_type_defaults = {
            "rels": "application/vnd.openxmlformats-package.relationships+xml",
            "xml": "application/xml",
        }

    def add_rel(self, rel_type, target, target_mode=None):
        rid = f"rId{self._next_rid}"
        self._next_rid += 1
        self.doc_rels.append((rid, rel_type, target, target_mode))
        return rid

    def add_part(self, zip_path, content, content_type=None, rel_type=None, rel_target=None):
        self.extra_parts[zip_path] = content
        if content_type:
            part_name = "/" + zip_path.lstrip("/")
            self.content_type_overrides.append((part_name, content_type))
        if rel_type and rel_target:
            return self.add_rel(rel_type, rel_target)
        return None

    def add_image(self, filename, data, ext="png"):
        mime = "image/png" if ext == "png" else "image/jpeg"
        self.content_type_defaults[ext] = mime
        self.extra_parts[f"word/media/{filename}"] = data
        return self.add_rel(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
            f"media/{filename}",
        )

    def add_header(self, filename, inner_xml):
        hdr_xml = (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            f'<w:hdr xmlns:w="{NS_W}" xmlns:r="{NS_R}">{inner_xml}</w:hdr>'
        )
        return self.add_part(
            f"word/{filename}",
            hdr_xml,
            content_type="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml",
            rel_type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header",
            rel_target=filename,
        )

    def add_footer(self, filename, inner_xml):
        ftr_xml = (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            f'<w:ftr xmlns:w="{NS_W}" xmlns:r="{NS_R}">{inner_xml}</w:ftr>'
        )
        return self.add_part(
            f"word/{filename}",
            ftr_xml,
            content_type="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml",
            rel_type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer",
            rel_target=filename,
        )

    def add_footnotes(self, notes_xml):
        xml = (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            f'<w:footnotes xmlns:w="{NS_W}" xmlns:r="{NS_R}">'
            '<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>'
            '<w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>'
            f'{notes_xml}</w:footnotes>'
        )
        return self.add_part(
            "word/footnotes.xml",
            xml,
            content_type="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml",
            rel_type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes",
            rel_target="footnotes.xml",
        )

    def add_endnotes(self, notes_xml):
        xml = (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            f'<w:endnotes xmlns:w="{NS_W}" xmlns:r="{NS_R}">'
            '<w:endnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:endnote>'
            '<w:endnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:endnote>'
            f'{notes_xml}</w:endnotes>'
        )
        return self.add_part(
            "word/endnotes.xml",
            xml,
            content_type="application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml",
            rel_type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes",
            rel_target="endnotes.xml",
        )

    def add_chart(self, filename, chart_xml):
        return self.add_part(
            f"word/charts/{filename}",
            chart_xml,
            content_type="application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
            rel_type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart",
            rel_target=f"charts/{filename}",
        )

    def add_raw(self, xml_str):
        self.body_items.append(xml_str)

    def add_p(self, text="", ppr="", rpr=""):
        ppr_el = f"<w:pPr>{ppr}</w:pPr>" if ppr else ""
        if text == "":
            self.body_items.append(f"<w:p>{ppr_el}</w:p>")
        else:
            rpr_el = f"<w:rPr>{rpr}</w:rPr>" if rpr else ""
            self.body_items.append(
                f'<w:p>{ppr_el}<w:r>{rpr_el}<w:t xml:space="preserve">{xml_escape(text)}</w:t></w:r></w:p>'
            )

    def add_runs_p(self, runs_xml, ppr=""):
        ppr_el = f"<w:pPr>{ppr}</w:pPr>" if ppr else ""
        self.body_items.append(f"<w:p>{ppr_el}{runs_xml}</w:p>")

    def _build_content_types(self):
        defs = "\n".join(
            f'  <Default Extension="{ext}" ContentType="{ct}"/>'
            for ext, ct in sorted(self.content_type_defaults.items())
        )
        ovs = "\n".join(
            f'  <Override PartName="{pn}" ContentType="{ct}"/>'
            for pn, ct in self.content_type_overrides
        )
        return (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            f'<Types xmlns="{NS_CT}">\n{defs}\n{ovs}\n</Types>'
        )

    def _build_root_rels(self):
        return f'''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="{NS_REL}">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/>
</Relationships>'''

    def _build_doc_rels(self):
        lines = []
        for entry in self.doc_rels:
            rid, rtype, target = entry[0], entry[1], entry[2]
            tmode = entry[3] if len(entry) > 3 else None
            tm_attr = f' TargetMode="{tmode}"' if tmode else ""
            lines.append(f'  <Relationship Id="{rid}" Type="{rtype}" Target="{xml_escape(target)}"{tm_attr}/>')
        return (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            f'<Relationships xmlns="{NS_REL}">\n'
            + "\n".join(lines)
            + "\n</Relationships>"
        )

    def _build_document_xml(self):
        return (
            '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            f'<w:document xmlns:w="{NS_W}" xmlns:r="{NS_R}" xmlns:wp="{NS_WP}" '
            f'xmlns:a="{NS_A}" xmlns:pic="{NS_PIC}" xmlns:wps="{NS_WPS}" '
            f'xmlns:wpg="{NS_WPG}" xmlns:c="{NS_C}" xmlns:m="{NS_M}" '
            f'xmlns:mc="{NS_MC}" xmlns:w14="{NS_W14}" mc:Ignorable="w14">\n'
            '  <w:body>\n'
            + "\n".join(self.body_items)
            + "\n"
            + self.sect_pr
            + "\n  </w:body>\n</w:document>"
        )

    def write(self, path):
        parts = {
            "[Content_Types].xml": self._build_content_types(),
            "_rels/.rels": self._build_root_rels(),
            "word/_rels/document.xml.rels": self._build_doc_rels(),
            "word/document.xml": self._build_document_xml(),
            "word/styles.xml": self.styles_xml,
            "word/settings.xml": self.settings_xml,
            "word/numbering.xml": self.numbering_xml,
            "word/theme/theme1.xml": self.theme_xml,
            "word/fontTable.xml": self.font_table_xml,
            "docProps/core.xml": self.core_xml,
            "docProps/app.xml": self.app_xml,
        }
        parts.update(self.extra_parts)
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
            for name in sorted(parts.keys()):
                zi = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
                zi.compress_type = zipfile.ZIP_DEFLATED
                data = parts[name]
                if isinstance(data, str):
                    data = data.encode("utf-8")
                zf.writestr(zi, data)
        raw = buf.getvalue()
        if os.path.exists(path):
            try:
                with open(path, "rb") as existing:
                    if existing.read() == raw:
                        return
            except OSError:
                pass
        with open(path, "wb") as out_fh:
            out_fh.write(raw)


# ---------------------------------------------------------------------------
# XML snippet helpers
# ---------------------------------------------------------------------------

def run(text, rpr=""):
    rpr_el = f"<w:rPr>{rpr}</w:rPr>" if rpr else ""
    return f'<w:r>{rpr_el}<w:t xml:space="preserve">{xml_escape(text)}</w:t></w:r>'


def field_simple(instr, cached="1", rpr=""):
    rpr_el = f"<w:rPr>{rpr}</w:rPr>" if rpr else ""
    return f'<w:fldSimple w:instr=" {xml_escape(instr)} "><w:r>{rpr_el}<w:t>{xml_escape(cached)}</w:t></w:r></w:fldSimple>'


def field_complex(instr, cached="1", rpr=""):
    rpr_el = f"<w:rPr>{rpr}</w:rPr>" if rpr else ""
    return (
        f'<w:r>{rpr_el}<w:fldChar w:fldCharType="begin"/></w:r>'
        f'<w:r>{rpr_el}<w:instrText xml:space="preserve"> {xml_escape(instr)} </w:instrText></w:r>'
        f'<w:r>{rpr_el}<w:fldChar w:fldCharType="separate"/></w:r>'
        f'<w:r>{rpr_el}<w:t>{xml_escape(cached)}</w:t></w:r>'
        f'<w:r>{rpr_el}<w:fldChar w:fldCharType="end"/></w:r>'
    )


def inline_image_run(rid, cx_emu, cy_emu, docpr_id=1, name="Img1"):
    return f'''<w:r><w:drawing>
  <wp:inline distT="0" distB="0" distL="0" distR="0">
    <wp:extent cx="{cx_emu}" cy="{cy_emu}"/>
    <wp:effectExtent l="0" t="0" r="0" b="0"/>
    <wp:docPr id="{docpr_id}" name="{name}"/>
    <wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr>
    <a:graphic>
      <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
        <pic:pic>
          <pic:nvPicPr>
            <pic:cNvPr id="{docpr_id}" name="{name}"/>
            <pic:cNvPicPr/>
          </pic:nvPicPr>
          <pic:blipFill>
            <a:blip r:embed="{rid}"/>
            <a:stretch><a:fillRect/></a:stretch>
          </pic:blipFill>
          <pic:spPr>
            <a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx_emu}" cy="{cy_emu}"/></a:xfrm>
            <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
          </pic:spPr>
        </pic:pic>
      </a:graphicData>
    </a:graphic>
  </wp:inline>
</w:drawing></w:r>'''


def anchor_image_run(rid, cx_emu, cy_emu, wrap_xml, pos_h_emu=0, pos_v_emu=0,
                     rel_h="column", rel_v="paragraph", behind=0, docpr_id=10, name="FloatImg"):
    return f'''<w:r><w:drawing>
  <wp:anchor distT="114300" distB="114300" distL="114300" distR="114300"
             simplePos="0" relativeHeight="251658240" behindDoc="{behind}"
             locked="0" layoutInCell="1" allowOverlap="1">
    <wp:simplePos x="0" y="0"/>
    <wp:positionH relativeFrom="{rel_h}"><wp:posOffset>{pos_h_emu}</wp:posOffset></wp:positionH>
    <wp:positionV relativeFrom="{rel_v}"><wp:posOffset>{pos_v_emu}</wp:posOffset></wp:positionV>
    <wp:extent cx="{cx_emu}" cy="{cy_emu}"/>
    <wp:effectExtent l="0" t="0" r="0" b="0"/>
    {wrap_xml}
    <wp:docPr id="{docpr_id}" name="{name}"/>
    <wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr>
    <a:graphic>
      <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
        <pic:pic>
          <pic:nvPicPr><pic:cNvPr id="{docpr_id}" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr>
          <pic:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>
          <pic:spPr>
            <a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx_emu}" cy="{cy_emu}"/></a:xfrm>
            <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
          </pic:spPr>
        </pic:pic>
      </a:graphicData>
    </a:graphic>
  </wp:anchor>
</w:drawing></w:r>'''


def inline_shape_run(prst, cx_emu, cy_emu, fill_xml, ln_xml="", rot=0, docpr_id=20, name="Shape", txbx_xml=""):
    rot_attr = f' rot="{rot}"' if rot else ""
    tx = f"<wps:txbx><w:txbxContent>{txbx_xml}</w:txbxContent></wps:txbx>" if txbx_xml else ""
    body_pr = '<wps:bodyPr rot="0" vert="horz" wrap="square" lIns="91440" tIns="45720" rIns="91440" bIns="45720" anchor="t"/>'
    return f'''<w:r><w:drawing>
  <wp:inline distT="0" distB="0" distL="0" distR="0">
    <wp:extent cx="{cx_emu}" cy="{cy_emu}"/>
    <wp:effectExtent l="0" t="0" r="0" b="0"/>
    <wp:docPr id="{docpr_id}" name="{name}"/>
    <wp:cNvGraphicFramePr/>
    <a:graphic>
      <a:graphicData uri="{NS_WPS}">
        <wps:wsp>
          <wps:cNvSpPr/>
          <wps:spPr>
            <a:xfrm{rot_attr}><a:off x="0" y="0"/><a:ext cx="{cx_emu}" cy="{cy_emu}"/></a:xfrm>
            <a:prstGeom prst="{prst}"><a:avLst/></a:prstGeom>
            {fill_xml}
            {ln_xml}
          </wps:spPr>
          {tx}
          {body_pr}
        </wps:wsp>
      </a:graphicData>
    </a:graphic>
  </wp:inline>
</w:drawing></w:r>'''


def inline_chart_run(rid, cx_emu=4572000, cy_emu=2743200, docpr_id=50, name="Chart1"):
    return f'''<w:r><w:drawing>
  <wp:inline distT="0" distB="0" distL="0" distR="0">
    <wp:extent cx="{cx_emu}" cy="{cy_emu}"/>
    <wp:effectExtent l="0" t="0" r="0" b="0"/>
    <wp:docPr id="{docpr_id}" name="{name}"/>
    <wp:cNvGraphicFramePr/>
    <a:graphic>
      <a:graphicData uri="{NS_C}">
        <c:chart r:id="{rid}"/>
      </a:graphicData>
    </a:graphic>
  </wp:inline>
</w:drawing></w:r>'''


# ---------------------------------------------------------------------------
# Fixture definitions
# ---------------------------------------------------------------------------

def f_t1_align(jc_val, seed, title):
    b = DocxBuilder(title=title)
    b.add_p(title, ppr='<w:pStyle w:val="Heading1"/>')
    for i in range(4):
        b.add_p(make_prose(seed + i, sentences=5), ppr=f'<w:jc w:val="{jc_val}"/>')
    if jc_val == "both":
        b.add_p("Short final line exemption test.", ppr='<w:jc w:val="both"/>')
        b.add_p("Distributed alignment test line", ppr='<w:jc w:val="distribute"/>')
    return b


def f_t1_run_styles():
    b = DocxBuilder(title="Mixed Run Styles")
    b.add_p("Tier 1: Mixed Run Styles", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_runs_p(
        run("Normal text, ")
        + run("Bold text, ", "<w:b/>")
        + run("Italic text, ", "<w:i/>")
        + run("Bold Italic, ", "<w:b/><w:i/>")
        + run("Single underline, ", '<w:u w:val="single"/>')
        + run("Double underline, ", '<w:u w:val="double"/>')
        + run("Dotted underline, ", '<w:u w:val="dotted"/>')
        + run("Wave underline, ", '<w:u w:val="wave"/>')
        + run("Single strike, ", "<w:strike/>")
        + run("Double strike, ", "<w:dstrike/>")
        + run("ALL CAPS, ", "<w:caps/>")
        + run("Small Caps, ", "<w:smallCaps/>")
        + run("Expanded spacing, ", '<w:spacing w:val="40"/>')
        + run("Condensed spacing.", '<w:spacing w:val="-15"/>')
    )
    b.add_runs_p(
        run("Colors & highlights: ")
        + run("Crimson ink ", '<w:color w:val="B02020"/>')
        + run("Yellow highlight ", '<w:highlight w:val="yellow"/>')
        + run("Cyan shading ", '<w:shd w:val="clear" w:color="auto" w:fill="D0F0FF"/>')
        + run("X")
        + run("2", '<w:vertAlign w:val="superscript"/>')
        + run(" + H")
        + run("2", '<w:vertAlign w:val="subscript"/>')
        + run("O. ")
        + run("HIDDEN_VANISH_TEXT", "<w:vanish/>")
        + run("After vanish.")
    )
    for sz in (8, 10, 12, 14, 18, 24):
        b.add_p(f"Font size {sz}pt in Liberation Serif: " + make_prose(100 + sz, sentences=1, words_per_sentence=(8, 12)),
                rpr=f'<w:sz w:val="{sz * 2}"/><w:szCs w:val="{sz * 2}"/>')
    for fam in PINNED_FONTS:
        b.add_p(f"Pinned face ({fam}): " + make_prose(200, sentences=1, words_per_sentence=(8, 10), no_lig=True),
                rpr=f'<w:rFonts w:ascii="{fam}" w:hAnsi="{fam}" w:cs="{fam}"/>')
    # Last and short, so LibreOffice showing the deletion (it does; Word and
    # CMeDit hide it) can neither move nor rewrap any other line: the
    # probe stays one line either way.
    b.add_runs_p(
        run("Tracked deletion probe: ")
        + '<w:del w:id="1" w:author="Oracle" w:date="2026-01-01T00:00:00Z">'
          '<w:r><w:delText>DELETED_TRACKED_TEXT</w:delText></w:r></w:del>'
        + run(" end.")
    )
    return b


def f_t1_kerning():
    b = DocxBuilder(title="Kerning Test")
    b.add_p("Tier 1: w:kern Gating", ppr='<w:pStyle w:val="Heading1"/>')
    sample = "AVATAR WAVE To Yo Ty LT VA AW Ya Te Wo Pa"
    for fam in ("Liberation Serif", "Liberation Sans"):
        for label, kval in (("kern=0 (off)", "0"), ("kern=2 (on >= 1pt)", "2")):
            b.add_p(f"{fam} {label}:", ppr='<w:spacing w:before="120" w:after="40"/>')
            b.add_p(sample, rpr=f'<w:rFonts w:ascii="{fam}" w:hAnsi="{fam}"/><w:sz w:val="36"/><w:kern w:val="{kval}"/>')
    return b


def f_t1_indents_spacing():
    b = DocxBuilder(title="Indents, Spacing and Line Rules")
    b.add_p("Tier 1: Indents, Spacing & Line Rules", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_p("Left indent 0.5in, right indent 0.5in: " + make_prose(301, sentences=3),
            ppr='<w:ind w:left="720" w:right="720"/>')
    b.add_p("First-line indent 0.5in: " + make_prose(302, sentences=3),
            ppr='<w:ind w:firstLine="720"/>')
    b.add_p("Hanging indent 0.5in (left=720, hanging=720): " + make_prose(303, sentences=3),
            ppr='<w:ind w:left="720" w:hanging="720"/>')
    for label, sp in (
        ("Single auto (240)", 'w:line="240" w:lineRule="auto"'),
        ("1.5x auto (360)", 'w:line="360" w:lineRule="auto"'),
        ("Double auto (480)", 'w:line="480" w:lineRule="auto"'),
        ("Exact 14pt (280)", 'w:line="280" w:lineRule="exact"'),
        ("AtLeast 20pt (400)", 'w:line="400" w:lineRule="atLeast"'),
    ):
        b.add_p(f"{label}: " + make_prose(310, sentences=2), ppr=f'<w:spacing w:before="120" w:after="120" {sp}/>')
    b.add_p("Contextual spacing item 1 (same Normal style).", ppr='<w:contextualSpacing/><w:spacing w:before="200" w:after="200"/>')
    b.add_p("Contextual spacing item 2 (collapsed gap).", ppr='<w:contextualSpacing/><w:spacing w:before="200" w:after="200"/>')
    b.add_p("Paragraph with box border and shading: " + make_prose(320, sentences=2),
            ppr='<w:pBdr>'
                '<w:top w:val="single" w:sz="8" w:space="4" w:color="2E6DA4"/>'
                '<w:bottom w:val="single" w:sz="8" w:space="4" w:color="2E6DA4"/>'
                '<w:left w:val="single" w:sz="12" w:space="6" w:color="2E6DA4"/>'
                '<w:right w:val="single" w:sz="4" w:space="4" w:color="2E6DA4"/>'
                '</w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="EEF5FC"/>')
    return b


def f_t1_tabs_leaders():
    b = DocxBuilder(title="Tab Stops and Leaders")
    b.add_p("Tier 1: Tab Stops & Leaders", ppr='<w:pStyle w:val="Heading1"/>')
    tabs_ppr = (
        '<w:tabs>'
        '<w:tab w:val="left" w:pos="1440"/>'
        '<w:tab w:val="center" w:pos="4320" w:leader="dot"/>'
        '<w:tab w:val="right" w:pos="7200" w:leader="hyphen"/>'
        '<w:tab w:val="decimal" w:pos="8640" w:leader="underscore"/>'
        '</w:tabs>'
    )
    rows = [
        ("Item", "Alpha", "Chapter 1", "12.50"),
        ("Row2", "Beacon", "Chapter 2", "104.75"),
        ("Row3", "Cinder", "Appendix", "3.1415"),
        ("Row4", "Delta", "Summary", "9999.00"),
    ]
    for a, c, r, d in rows:
        b.add_runs_p(
            run(a) + "<w:r><w:tab/></w:r>"
            + run(c) + "<w:r><w:tab/></w:r>"
            + run(r) + "<w:r><w:tab/></w:r>"
            + run(d),
            ppr=tabs_ppr,
        )
    b.add_runs_p(run("Default tabs:") + "<w:r><w:tab/></w:r>" + run("ColA") + "<w:r><w:tab/></w:r>" + run("ColB"))
    return b


def f_t1_numbering_formats():
    b = DocxBuilder(title="Numbering Formats")
    b.add_p("Tier 1: Numbering Formats", ppr='<w:pStyle w:val="Heading1"/>')
    labels = [
        (1, "Decimal"),
        (2, "Lower Letter"),
        (3, "Upper Letter"),
        (4, "Lower Roman"),
        (5, "Upper Roman"),
        (6, "Bullet"),
        (7, "None"),
    ]
    for nid, name in labels:
        b.add_p(f"Format: {name}", ppr='<w:pStyle w:val="Heading2"/>')
        for i in range(1, 5):
            b.add_p(f"{name} item {i}: " + make_prose(400 + nid * 10 + i, sentences=1, words_per_sentence=(6, 9)),
                    ppr=f'<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{nid}"/></w:numPr>')
    return b


def f_t1_numbering_multilevel():
    b = DocxBuilder(title="Multi-level Numbering and Restart")
    b.add_p("Tier 1: Multi-level Numbering & Restart", ppr='<w:pStyle w:val="Heading1"/>')
    outline = [
        (8, 0, "Top level section one"),
        (8, 1, "Subsection one point one"),
        (8, 2, "Detail item a"),
        (8, 2, "Detail item b"),
        (8, 1, "Subsection one point two"),
        (8, 0, "Top level section two"),
        (8, 1, "Subsection two point one"),
    ]
    for nid, ilvl, txt in outline:
        b.add_p(txt, ppr=f'<w:numPr><w:ilvl w:val="{ilvl}"/><w:numId w:val="{nid}"/></w:numPr>')
    b.add_p("Interrupting body paragraph between lists. " + make_prose(450, sentences=2))
    b.add_p("Continuing previous list (should be 3.):", ppr='<w:numPr><w:ilvl w:val="0"/><w:numId w:val="8"/></w:numPr>')
    b.add_p("Restarted outline via lvlOverride (should be 1.):", ppr='<w:numPr><w:ilvl w:val="0"/><w:numId w:val="9"/></w:numPr>')
    b.add_p("Restarted sub-item (should be 1.1.):", ppr='<w:numPr><w:ilvl w:val="1"/><w:numId w:val="9"/></w:numPr>')
    b.add_p("Custom startOverride=5 item A", ppr='<w:numPr><w:ilvl w:val="0"/><w:numId w:val="10"/></w:numPr>')
    b.add_p("Custom startOverride=5 item B (6.)", ppr='<w:numPr><w:ilvl w:val="0"/><w:numId w:val="10"/></w:numPr>')
    return b


def f_t1_styles_theme():
    extra = '''
  <w:style w:type="paragraph" w:styleId="BaseBody">
    <w:name w:val="Base Body"/>
    <w:basedOn w:val="Normal"/>
    <w:pPr><w:ind w:left="360"/><w:spacing w:after="140"/></w:pPr>
    <w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi"/><w:sz w:val="22"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="QuotedBody">
    <w:name w:val="Quoted Body"/>
    <w:basedOn w:val="BaseBody"/>
    <w:pPr><w:ind w:left="720" w:right="720"/></w:pPr>
    <w:rPr><w:i/><w:color w:val="2E6DA4" w:themeColor="accent1" w:themeShade="BF"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="HighlightQuote">
    <w:name w:val="Highlight Quote"/>
    <w:basedOn w:val="QuotedBody"/>
    <w:pPr><w:shd w:val="clear" w:color="auto" w:fill="E8F1F8" w:themeFill="accent1" w:themeFillTint="26"/></w:pPr>
    <w:rPr><w:b/></w:rPr>
  </w:style>'''
    b = DocxBuilder(title="Styles and Theme Cascade", extra_styles=extra)
    b.add_p("Tier 1: Style basedOn Chain & Theme Cascade", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_p("Level 1 (Normal): " + make_prose(501, sentences=2))
    b.add_p("Level 2 (BaseBody): " + make_prose(502, sentences=2), ppr='<w:pStyle w:val="BaseBody"/>')
    b.add_p("Level 3 (QuotedBody, inherits BaseBody + italic + shaded accent1): " + make_prose(503, sentences=2),
            ppr='<w:pStyle w:val="QuotedBody"/>')
    b.add_runs_p(
        run("Level 4 (HighlightQuote, inherits QuotedBody + bold + tinted fill): ")
        + run("Character style StrongAccent override. ", '<w:rStyle w:val="StrongAccent"/>')
        + run("Direct theme color accent3. ", '<w:color w:val="4E9A06" w:themeColor="accent3"/>')
        + run("Major theme font run.", '<w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/>'),
        ppr='<w:pStyle w:val="HighlightQuote"/>',
    )
    return b


def f_t1_table_widths():
    b = DocxBuilder(title="Table Widths and Cell Alignment")
    b.add_p("Tier 1: Table Widths (dxa / pct / auto), Cell Margins & Vertical Align", ppr='<w:pStyle w:val="Heading1"/>')
    # Fixed dxa table
    b.add_p("Fixed DXA table (9360 dxa = 6.5 in):")
    b.add_raw('''<w:tbl>
  <w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="9360" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>
  <w:tblGrid><w:gridCol w:w="2160"/><w:gridCol w:w="3600"/><w:gridCol w:w="3600"/></w:tblGrid>
  <w:tr><w:trPr><w:trHeight w:val="720" w:hRule="atLeast"/></w:trPr>
    <w:tc><w:tcPr><w:tcW w:w="2160" w:type="dxa"/><w:vAlign w:val="top"/></w:tcPr><w:p><w:r><w:t>Top aligned</w:t></w:r></w:p></w:tc>
    <w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/><w:vAlign w:val="center"/></w:tcPr><w:p><w:r><w:t>Center aligned</w:t></w:r></w:p></w:tc>
    <w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/><w:vAlign w:val="bottom"/></w:tcPr><w:p><w:r><w:t>Bottom aligned</w:t></w:r></w:p></w:tc>
  </w:tr>
</w:tbl>''')
    # Pct width table (5000 = 100%)
    b.add_p("Percentage table (80% width, 25% / 50% / 25% cells):", ppr='<w:spacing w:before="200" w:after="80"/>')
    b.add_raw('''<w:tbl>
  <w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="4000" w:type="pct"/></w:tblPr>
  <w:tblGrid><w:gridCol w:w="1872"/><w:gridCol w:w="3744"/><w:gridCol w:w="1872"/></w:tblGrid>
  <w:tr>
    <w:tc><w:tcPr><w:tcW w:w="1250" w:type="pct"/></w:tcPr><w:p><w:r><w:t>25 pct</w:t></w:r></w:p></w:tc>
    <w:tc><w:tcPr><w:tcW w:w="2500" w:type="pct"/><w:tcMar><w:top w:w="160" w:type="dxa"/><w:left w:w="240" w:type="dxa"/><w:bottom w:w="160" w:type="dxa"/><w:right w:w="240" w:type="dxa"/></w:tcMar></w:tcPr><w:p><w:r><w:t>50 pct with custom cell margins</w:t></w:r></w:p></w:tc>
    <w:tc><w:tcPr><w:tcW w:w="1250" w:type="pct"/></w:tcPr><w:p><w:r><w:t>25 pct</w:t></w:r></w:p></w:tc>
  </w:tr>
</w:tbl>''')
    # Auto width table
    b.add_p("Auto-fit table:", ppr='<w:spacing w:before="200" w:after="80"/>')
    b.add_raw('''<w:tbl>
  <w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="0" w:type="auto"/><w:tblLayout w:type="autofit"/></w:tblPr>
  <w:tblGrid><w:gridCol w:w="1500"/><w:gridCol w:w="4500"/><w:gridCol w:w="1500"/></w:tblGrid>
  <w:tr>
    <w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/></w:tcPr><w:p><w:r><w:t>ID</w:t></w:r></w:p></w:tc>
    <w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/></w:tcPr><w:p><w:r><w:t>Longer description column fitted automatically to content</w:t></w:r></w:p></w:tc>
    <w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/></w:tcPr><w:p><w:r><w:t>42.0</w:t></w:r></w:p></w:tc>
  </w:tr>
</w:tbl>''')
    return b


def f_t1_table_spans_borders():
    b = DocxBuilder(title="Table Spans, Borders, Shading and Rotation")
    b.add_p("Tier 1: gridSpan, vMerge, Borders, Shading & Text Rotation", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_raw('''<w:tbl>
  <w:tblPr>
    <w:tblW w:w="9360" w:type="dxa"/>
    <w:tblBorders>
      <w:top w:val="double" w:sz="12" w:space="0" w:color="1F497D"/>
      <w:bottom w:val="double" w:sz="12" w:space="0" w:color="1F497D"/>
      <w:left w:val="single" w:sz="8" w:space="0" w:color="1F497D"/>
      <w:right w:val="single" w:sz="8" w:space="0" w:color="1F497D"/>
      <w:insideH w:val="single" w:sz="4" w:space="0" w:color="888888"/>
      <w:insideV w:val="dashed" w:sz="6" w:space="0" w:color="888888"/>
    </w:tblBorders>
    <w:tblCellMar><w:top w:w="80" w:type="dxa"/><w:left w:w="100" w:type="dxa"/><w:bottom w:w="80" w:type="dxa"/><w:right w:w="100" w:type="dxa"/></w:tblCellMar>
  </w:tblPr>
  <w:tblGrid><w:gridCol w:w="2340"/><w:gridCol w:w="2340"/><w:gridCol w:w="2340"/><w:gridCol w:w="2340"/></w:tblGrid>
  <w:tr>
    <w:tc><w:tcPr><w:gridSpan w:val="4"/><w:shd w:val="clear" w:color="auto" w:fill="1F497D"/></w:tcPr>
      <w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val="FFFFFF"/></w:rPr><w:t>Full-Width Header (gridSpan=4)</w:t></w:r></w:p>
    </w:tc>
  </w:tr>
  <w:tr>
    <w:tc><w:tcPr><w:vMerge w:val="restart"/><w:shd w:val="clear" w:color="auto" w:fill="DCE6F1"/></w:tcPr>
      <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Merged 2 rows (vMerge)</w:t></w:r></w:p>
    </w:tc>
    <w:tc><w:tcPr><w:gridSpan w:val="2"/><w:shd w:val="clear" w:color="auto" w:fill="F2F2F2"/></w:tcPr>
      <w:p><w:r><w:t>Spanned 2 cols (gridSpan=2)</w:t></w:r></w:p>
    </w:tc>
    <w:tc><w:tcPr><w:textDirection w:val="btLr"/><w:vMerge w:val="restart"/></w:tcPr>
      <w:p><w:r><w:t>btLr rotated</w:t></w:r></w:p>
    </w:tc>
  </w:tr>
  <w:tr>
    <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
    <w:tc><w:tcPr><w:tcBorders><w:bottom w:val="single" w:sz="18" w:space="0" w:color="C0504D"/></w:tcBorders></w:tcPr>
      <w:p><w:r><w:t>Thick red bottom border override</w:t></w:r></w:p>
    </w:tc>
    <w:tc><w:tcPr><w:textDirection w:val="tbRl"/></w:tcPr>
      <w:p><w:r><w:t>tbRl</w:t></w:r></w:p>
    </w:tc>
    <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
  </w:tr>
</w:tbl>''')
    return b


def f_t1_table_multipage():
    b = DocxBuilder(title="Multi-page Table with Header Repeat and cantSplit")
    b.add_p("Tier 1: Multi-page Table (tblHeader & cantSplit)", ppr='<w:pStyle w:val="Heading1"/>')
    rows_xml = [
        '''  <w:tr>
    <w:trPr><w:tblHeader/><w:cantSplit/></w:trPr>
    <w:tc><w:tcPr><w:tcW w:w="1440" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="2E6DA4"/></w:tcPr>
      <w:p><w:r><w:rPr><w:b/><w:color w:val="FFFFFF"/></w:rPr><w:t>Row #</w:t></w:r></w:p></w:tc>
    <w:tc><w:tcPr><w:tcW w:w="7920" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="2E6DA4"/></w:tcPr>
      <w:p><w:r><w:rPr><w:b/><w:color w:val="FFFFFF"/></w:rPr><w:t>Repeating Header Description</w:t></w:r></w:p></w:tc>
  </w:tr>'''
    ]
    for i in range(1, 36):
        cs = "<w:cantSplit/>" if i % 3 == 0 else ""
        tag = " (cantSplit)" if cs else ""
        fill = "F7F9FC" if i % 2 == 0 else "FFFFFF"
        txt = make_prose(600 + i, sentences=2 if i % 3 != 0 else 4)
        rows_xml.append(f'''  <w:tr>
    <w:trPr>{cs}</w:trPr>
    <w:tc><w:tcPr><w:tcW w:w="1440" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{fill}"/></w:tcPr>
      <w:p><w:r><w:t>Item {i:02d}{tag}</w:t></w:r></w:p></w:tc>
    <w:tc><w:tcPr><w:tcW w:w="7920" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{fill}"/></w:tcPr>
      <w:p><w:r><w:t>{xml_escape(txt)}</w:t></w:r></w:p></w:tc>
  </w:tr>''')
    b.add_raw(
        '<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="9360" w:type="dxa"/></w:tblPr>'
        '<w:tblGrid><w:gridCol w:w="1440"/><w:gridCol w:w="7920"/></w:tblGrid>\n'
        + "\n".join(rows_xml)
        + "\n</w:tbl>"
    )
    return b


def f_t1_table_nested():
    b = DocxBuilder(title="Nested Table")
    b.add_p("Tier 1: Nested Tables", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_raw('''<w:tbl>
  <w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="9360" w:type="dxa"/></w:tblPr>
  <w:tblGrid><w:gridCol w:w="3120"/><w:gridCol w:w="6240"/></w:tblGrid>
  <w:tr>
    <w:tc><w:tcPr><w:tcW w:w="3120" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="EFEFEF"/></w:tcPr>
      <w:p><w:r><w:t>Outer left cell</w:t></w:r></w:p>
    </w:tc>
    <w:tc><w:tcPr><w:tcW w:w="6240" w:type="dxa"/></w:tcPr>
      <w:p><w:r><w:t>Outer right cell containing inner table:</w:t></w:r></w:p>
      <w:tbl>
        <w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="5600" w:type="dxa"/></w:tblPr>
        <w:tblGrid><w:gridCol w:w="2800"/><w:gridCol w:w="2800"/></w:tblGrid>
        <w:tr>
          <w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="DCE6F1"/></w:tcPr><w:p><w:r><w:t>Inner A1</w:t></w:r></w:p></w:tc>
          <w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>Inner B1</w:t></w:r></w:p></w:tc>
        </w:tr>
        <w:tr>
          <w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>Inner A2</w:t></w:r></w:p></w:tc>
          <w:tc><w:tcPr><w:tcW w:w="2800" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="FDE9D9"/></w:tcPr><w:p><w:r><w:t>Inner B2</w:t></w:r></w:p></w:tc>
        </w:tr>
      </w:tbl>
      <w:p><w:r><w:t>Paragraph after inner table.</w:t></w:r></w:p>
    </w:tc>
  </w:tr>
</w:tbl>''')
    return b


def f_t1_inline_images():
    b = DocxBuilder(title="Inline PNG and JPEG Images")
    rid_png = b.add_image("sample.png", make_png(64, 48, variant=0), ext="png")
    rid_jpg = b.add_image("sample.jpeg", make_jpeg(64, 48), ext="jpeg")
    b.add_p("Tier 1: Inline PNG & JPEG Images", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_p(make_prose(701, sentences=2))
    b.add_runs_p(
        run("Inline PNG (2in x 1.5in): ")
        + inline_image_run(rid_png, 1828800, 1371600, docpr_id=1, name="InlinePNG")
        + run(" trailing text on same line.")
    )
    b.add_p(make_prose(702, sentences=2))
    b.add_runs_p(
        run("Inline JPEG (2in x 1.5in): ")
        + inline_image_run(rid_jpg, 1828800, 1371600, docpr_id=2, name="InlineJPEG")
    )
    return b


def f_t1_sections_pages():
    b = DocxBuilder(title="Sections: Page Sizes, Orientation and Margins")
    b.add_p("Section 1: US Letter Portrait (1in margins)", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_p(make_prose(801, sentences=6))
    b.add_p(
        "End of Section 1.",
        ppr='<w:sectPr>'
            '<w:pgSz w:w="12240" w:h="15840"/>'
            '<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>'
            '</w:sectPr>',
    )
    b.add_p("Section 2: US Letter Landscape (0.75in margins)", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_p(make_prose(802, sentences=6))
    b.add_p(
        "End of Section 2.",
        ppr='<w:sectPr>'
            '<w:type w:val="nextPage"/>'
            '<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>'
            '<w:pgMar w:top="1080" w:right="1080" w:bottom="1080" w:left="1080" w:header="540" w:footer="540" w:gutter="0"/>'
            '</w:sectPr>',
    )
    b.add_p("Section 3: A4 Portrait (wide 1.5in left/right margins)", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_p(make_prose(803, sentences=6))
    b.sect_pr = (
        '<w:sectPr>'
        '<w:type w:val="nextPage"/>'
        '<w:pgSz w:w="11906" w:h="16838"/>'
        '<w:pgMar w:top="1440" w:right="2160" w:bottom="1440" w:left="2160" w:header="720" w:footer="720" w:gutter="0"/>'
        '<w:pgNumType w:start="1"/>'
        '</w:sectPr>'
    )
    return b


def f_t1_headers_footers():
    b = DocxBuilder(title="Headers and Footers", even_and_odd=True)
    h_def = b.add_header("header1.xml", '<w:p><w:r><w:t>ODD / DEFAULT HEADER</w:t></w:r></w:p>')
    h_first = b.add_header("header2.xml", '<w:p><w:r><w:t>FIRST PAGE HEADER</w:t></w:r></w:p>')
    h_even = b.add_header("header3.xml", '<w:p><w:r><w:t>EVEN PAGE HEADER</w:t></w:r></w:p>')
    f_def = b.add_footer("footer1.xml", '<w:p><w:r><w:t xml:space="preserve">Odd Footer — Page </w:t></w:r>' + field_simple("PAGE", "3") + '</w:p>')
    f_first = b.add_footer("footer2.xml", '<w:p><w:r><w:t>First Page Footer — Page 1</w:t></w:r></w:p>')
    f_even = b.add_footer("footer3.xml", '<w:p><w:r><w:t xml:space="preserve">Even Footer — Page </w:t></w:r>' + field_simple("PAGE", "2") + '</w:p>')

    for pg in range(1, 5):
        b.add_p(f"Page {pg} Content (Section 1)", ppr='<w:pStyle w:val="Heading1"/>')
        b.add_p(make_prose(900 + pg, sentences=6))
        if pg < 4:
            b.add_runs_p('<w:r><w:br w:type="page"/></w:r>')
    # End section 1 with explicit default/first/even headers & footers
    b.add_p(
        "End of Section 1.",
        ppr=(
            f'<w:sectPr>'
            f'<w:headerReference w:type="default" r:id="{h_def}"/>'
            f'<w:headerReference w:type="first" r:id="{h_first}"/>'
            f'<w:headerReference w:type="even" r:id="{h_even}"/>'
            f'<w:footerReference w:type="default" r:id="{f_def}"/>'
            f'<w:footerReference w:type="first" r:id="{f_first}"/>'
            f'<w:footerReference w:type="even" r:id="{f_even}"/>'
            f'<w:titlePg/>'
            f'<w:pgSz w:w="12240" w:h="15840"/>'
            f'<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>'
            f'</w:sectPr>'
        ),
    )
    # Section 2 omits headerReference/footerReference -> inherits from Section 1
    b.add_p("Page 5 Content (Section 2, inherited H/F)", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_p(make_prose(905, sentences=6))
    b.sect_pr = (
        '<w:sectPr><w:type w:val="nextPage"/>'
        '<w:pgSz w:w="12240" w:h="15840"/>'
        '<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>'
        '</w:sectPr>'
    )
    return b


def f_t1_breaks():
    b = DocxBuilder(title="Page, Column and Section Breaks")
    b.add_p("Section 1, Page 1 (before explicit page break)", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_p(make_prose(1001, sentences=3))
    b.add_runs_p('<w:r><w:br w:type="page"/></w:r>')
    b.add_p("Page 2 after explicit page break. Next is continuous section break into 2 columns.")
    b.add_p("", ppr='<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>')

    b.add_p("Continuous section col 1: " + make_prose(1002, sentences=3))
    b.add_runs_p('<w:r><w:br w:type="column"/></w:r>')
    b.add_p("Continuous section col 2 after explicit column break: " + make_prose(1003, sentences=3))
    b.add_p(
        "",
        ppr='<w:sectPr><w:type w:val="continuous"/><w:cols w:num="2" w:space="720"/>'
            '<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>',
    )

    b.add_p("Next-page section (page 3).", ppr='<w:pStyle w:val="Heading2"/>')
    b.add_p(make_prose(1004, sentences=2))
    b.add_p(
        "",
        ppr='<w:sectPr><w:type w:val="nextPage"/>'
            '<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>',
    )

    b.add_p("Even-page section (should land on an even page).", ppr='<w:pStyle w:val="Heading2"/>')
    b.add_p(make_prose(1005, sentences=2))
    b.add_p(
        "",
        ppr='<w:sectPr><w:type w:val="evenPage"/>'
            '<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>',
    )

    b.add_p("Odd-page section (should land on an odd page).", ppr='<w:pStyle w:val="Heading2"/>')
    b.add_p(make_prose(1006, sentences=2))
    b.sect_pr = (
        '<w:sectPr><w:type w:val="oddPage"/>'
        '<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>'
    )
    return b


def f_t1_keep_widow():
    b = DocxBuilder(title="keepNext, keepLines and widowControl")
    b.add_p("Tier 1: keepNext, keepLines & widowControl", ppr='<w:pStyle w:val="Heading1"/>')
    # Fill ~80% of page 1 so a keepNext heading + paragraph sits right at the bottom edge
    for i in range(9):
        b.add_p(f"Filler paragraph {i+1}: " + make_prose(1100 + i, sentences=4))
    b.add_p("Heading glued with keepNext (must move to page 2 with body)", ppr='<w:pStyle w:val="Heading2"/><w:keepNext/>')
    b.add_p("Body following keepNext heading: " + make_prose(1120, sentences=4))
    for i in range(8):
        b.add_p(f"Page 2 filler {i+1}: " + make_prose(1130 + i, sentences=4))
    b.add_p("Indivisible keepLines paragraph (must not split across pages): " + make_prose(1150, sentences=8),
            ppr='<w:keepLines/>')
    for i in range(7):
        b.add_p(f"Page 3 filler {i+1}: " + make_prose(1160 + i, sentences=4))
    b.add_p("Widow/orphan control disabled paragraph: " + make_prose(1180, sentences=6),
            ppr='<w:widowControl w:val="0"/>')
    return b


def f_t1_fields_page():
    b = DocxBuilder(title="Fields: PAGE, NUMPAGES and Core Props")
    f_def = b.add_footer(
        "footer1.xml",
        '<w:p><w:pPr><w:jc w:val="center"/></w:pPr>'
        + run("Page ")
        + field_complex("PAGE", "1")
        + run(" of ")
        + field_complex("NUMPAGES", "3")
        + run(" (Section pages: ")
        + field_simple("SECTIONPAGES", "3")
        + run(")")
        + '</w:p>',
    )
    b.add_p("Tier 1: Fields (PAGE, NUMPAGES, TITLE, AUTHOR, DATE, HYPERLINK)", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_runs_p(run("Title field: ") + field_simple("TITLE", "Fields: PAGE, NUMPAGES and Core Props"))
    b.add_runs_p(run("Author field: ") + field_simple("AUTHOR", "CMeDit Oracle"))
    b.add_runs_p(run("Cached DATE field: ") + field_complex('DATE \\@ "yyyy-MM-dd"', "2026-01-01"))
    b.add_runs_p(run("Hyperlink styled field: ") + field_complex('HYPERLINK "https://example.invalid"', "Example Link", '<w:rStyle w:val="Hyperlink"/>'))
    for pg in range(1, 4):
        b.add_p(f"Body section on page {pg}: " + make_prose(1200 + pg, sentences=4))
        if pg < 3:
            b.add_runs_p('<w:r><w:br w:type="page"/></w:r>')
    b.sect_pr = (
        f'<w:sectPr><w:footerReference w:type="default" r:id="{f_def}"/>'
        f'<w:pgSz w:w="12240" w:h="15840"/>'
        f'<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>'
        f'</w:sectPr>'
    )
    return b


# --- Tier 2 ---

def f_t2_columns():
    b = DocxBuilder(title="Multi-column Sections")
    b.add_p("Tier 2: Multi-column Layout (Equal + Separator + Unequal)", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_p("Single-column intro before continuous 2-column break.",
            ppr='<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>')
    for i in range(5):
        b.add_p(f"Two-column paragraph {i+1}: " + make_prose(2000 + i, sentences=4))
    b.add_runs_p('<w:r><w:br w:type="column"/></w:r>')
    for i in range(4):
        b.add_p(f"Column 2 after break {i+1}: " + make_prose(2010 + i, sentences=3))
    b.add_p(
        "",
        ppr='<w:sectPr><w:type w:val="continuous"/><w:cols w:num="2" w:space="720" w:sep="1"/>'
            '<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>',
    )
    b.add_p("Unequal 3-column section (nextPage):", ppr='<w:pStyle w:val="Heading2"/>')
    for i in range(6):
        b.add_p(f"Unequal col para {i+1}: " + make_prose(2020 + i, sentences=3))
    b.sect_pr = (
        '<w:sectPr><w:type w:val="nextPage"/>'
        '<w:cols w:num="3" w:equalWidth="0" w:sep="1">'
        '<w:col w:w="2160" w:space="360"/><w:col w:w="4320" w:space="360"/><w:col w:w="2160"/>'
        '</w:cols>'
        '<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>'
    )
    return b


def f_t2_footnotes_endnotes():
    b = DocxBuilder(title="Footnotes and Endnotes")
    fn_xml = (
        '<w:footnote w:id="1"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>'
        '<w:r><w:t xml:space="preserve"> First footnote on page 1 explaining typography metrics.</w:t></w:r></w:p></w:footnote>'
        '<w:footnote w:id="2"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>'
        f'<w:r><w:t xml:space="preserve"> Long second footnote: {xml_escape(make_prose(2100, sentences=6))}</w:t></w:r></w:p></w:footnote>'
        '<w:footnote w:id="3"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>'
        '<w:r><w:t xml:space="preserve"> Footnote on page 2 verifying continuous numbering.</w:t></w:r></w:p></w:footnote>'
    )
    en_xml = (
        '<w:endnote w:id="1"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:endnoteRef/></w:r>'
        '<w:r><w:t xml:space="preserve"> First endnote collected at document end.</w:t></w:r></w:p></w:endnote>'
        '<w:endnote w:id="2"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:endnoteRef/></w:r>'
        '<w:r><w:t xml:space="preserve"> Second endnote at document end.</w:t></w:r></w:p></w:endnote>'
    )
    b.add_footnotes(fn_xml)
    b.add_endnotes(en_xml)
    b.add_p("Tier 2: Footnotes & Endnotes", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_runs_p(
        run("This sentence carries the first footnote reference")
        + '<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r>'
        + run(" and continues with a second longer footnote")
        + '<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="2"/></w:r>'
        + run(" plus an endnote reference")
        + '<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:endnoteReference w:id="1"/></w:r>'
        + run(".")
    )
    for i in range(4):
        b.add_p(make_prose(2110 + i, sentences=4))
    b.add_runs_p('<w:r><w:br w:type="page"/></w:r>')
    b.add_runs_p(
        run("Page 2 carries a third footnote")
        + '<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="3"/></w:r>'
        + run(" and a second endnote")
        + '<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:endnoteReference w:id="2"/></w:r>'
        + run(". ")
        + run(make_prose(2120, sentences=3))
    )
    return b


def f_t2_float(mode):
    b = DocxBuilder(title=f"Floating Image: {mode}")
    rid = b.add_image("float.png", make_png(64, 48, variant=1), ext="png")
    b.add_p(f"Tier 2: Floating Anchor ({mode})", ppr='<w:pStyle w:val="Heading1"/>')
    cx, cy = 1828800, 1371600  # 2in x 1.5in
    if mode == "square":
        wrap = '<wp:wrapSquare wrapText="bothSides"/>'
        b.add_runs_p(
            anchor_image_run(rid, cx, cy, wrap, pos_h_emu=1828800, pos_v_emu=0, behind=0, docpr_id=10)
            + run(make_prose(2201, sentences=8))
        )
        b.add_p(make_prose(2202, sentences=6))
    elif mode == "topbottom":
        wrap = '<wp:wrapTopAndBottom/>'
        b.add_runs_p(
            anchor_image_run(rid, cx, cy, wrap, pos_h_emu=1828800, pos_v_emu=228600, behind=0, docpr_id=11)
            + run(make_prose(2211, sentences=8))
        )
        b.add_p(make_prose(2212, sentences=6))
    elif mode == "none":
        wrap = '<wp:wrapNone/>'
        b.add_runs_p(
            anchor_image_run(rid, cx, cy, wrap, pos_h_emu=914400, pos_v_emu=0, behind=1, docpr_id=12, name="Behind")
            + run("Text flowing OVER behindDoc=1 float: " + make_prose(2221, sentences=6))
        )
        b.add_runs_p(
            anchor_image_run(rid, cx, cy, wrap, pos_h_emu=2743200, pos_v_emu=0, behind=0, docpr_id=13, name="InFront")
            + run("Text flowing UNDER behindDoc=0 float: " + make_prose(2222, sentences=6))
        )
    elif mode == "tight":
        wrap = (
            '<wp:wrapTight wrapText="bothSides">'
            '<wp:wrapPolygon edited="0">'
            '<wp:start x="0" y="0"/><wp:lineTo x="21600" y="0"/>'
            '<wp:lineTo x="21600" y="21600"/><wp:lineTo x="0" y="21600"/><wp:lineTo x="0" y="0"/>'
            '</wp:wrapPolygon></wp:wrapTight>'
        )
        b.add_runs_p(
            anchor_image_run(rid, cx, cy, wrap, pos_h_emu=0, pos_v_emu=0, behind=0, docpr_id=14)
            + run(make_prose(2231, sentences=8))
        )
        b.add_p(make_prose(2232, sentences=6))
    return b


def f_t2_shapes_presets():
    b = DocxBuilder(title="DrawingML Preset Shapes")
    b.add_p("Tier 2: DrawingML Preset Shapes", ppr='<w:pStyle w:val="Heading1"/>')
    grad = (
        '<a:gradFill><a:gsLst>'
        '<a:gs pos="0"><a:srgbClr val="2E6DA4"/></a:gs>'
        '<a:gs pos="100000"><a:srgbClr val="DCE6F1"/></a:gs>'
        '</a:gsLst><a:lin ang="5400000" scaled="1"/></a:gradFill>'
    )
    ln_dash = '<a:ln w="25400"><a:solidFill><a:srgbClr val="1F497D"/></a:solidFill><a:prstDash val="dash"/></a:ln>'
    ln_arrow = '<a:ln w="25400"><a:solidFill><a:srgbClr val="C0504D"/></a:solidFill><a:tailEnd type="triangle" w="med" len="med"/></a:ln>'
    shapes = [
        ("rect", '<a:solidFill><a:srgbClr val="2E6DA4"/></a:solidFill>', ln_dash, 0),
        ("roundRect", grad, '<a:ln w="12700"><a:solidFill><a:srgbClr val="111111"/></a:solidFill></a:ln>', 0),
        ("ellipse", '<a:solidFill><a:srgbClr val="4E9A06"/></a:solidFill>', "", 0),
        ("rightArrow", '<a:solidFill><a:srgbClr val="E46C0A"/></a:solidFill>', "", 0),
        ("star5", '<a:solidFill><a:srgbClr val="F0C020"/></a:solidFill>', '<a:ln w="12700"><a:solidFill><a:srgbClr val="805000"/></a:solidFill></a:ln>', 0),
        ("diamond", '<a:solidFill><a:srgbClr val="8064A2"/></a:solidFill>', "", 900000),
        ("line", "<a:noFill/>", ln_arrow, 0),
    ]
    for idx, (prst, fill, ln, rot) in enumerate(shapes, start=1):
        b.add_runs_p(
            run(f"Preset {prst}: ")
            + inline_shape_run(prst, 1371600, 685800, fill, ln, rot=rot, docpr_id=20 + idx, name=prst)
        )
    return b


def f_t2_shapes_group_textbox():
    b = DocxBuilder(title="DrawingML Group Shape and Text Box")
    b.add_p("Tier 2: Group Shape & Rich Text Box", ppr='<w:pStyle w:val="Heading1"/>')
    # Group shape with two children
    grp_run = f'''<w:r><w:drawing>
  <wp:inline distT="0" distB="0" distL="0" distR="0">
    <wp:extent cx="3657600" cy="1371600"/>
    <wp:effectExtent l="0" t="0" r="0" b="0"/>
    <wp:docPr id="30" name="Group1"/>
    <wp:cNvGraphicFramePr/>
    <a:graphic>
      <a:graphicData uri="{NS_WPG}">
        <wpg:wgp>
          <wpg:cNvGrpSpPr/>
          <wpg:grpSpPr>
            <a:xfrm>
              <a:off x="0" y="0"/><a:ext cx="3657600" cy="1371600"/>
              <a:chOff x="0" y="0"/><a:chExt cx="3657600" cy="1371600"/>
            </a:xfrm>
          </wpg:grpSpPr>
          <wps:wsp>
            <wps:cNvSpPr/>
            <wps:spPr>
              <a:xfrm><a:off x="0" y="0"/><a:ext cx="1600000" cy="1200000"/></a:xfrm>
              <a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom>
              <a:solidFill><a:srgbClr val="DCE6F1"/></a:solidFill>
              <a:ln w="12700"><a:solidFill><a:srgbClr val="2E6DA4"/></a:solidFill></a:ln>
            </wps:spPr>
            <wps:txbx><w:txbxContent><w:p><w:r><w:t>Group Child A</w:t></w:r></w:p></w:txbxContent></wps:txbx>
            <wps:bodyPr lIns="91440" tIns="45720" rIns="91440" bIns="45720" anchor="ctr"/>
          </wps:wsp>
          <wps:wsp>
            <wps:cNvSpPr/>
            <wps:spPr>
              <a:xfrm><a:off x="1900000" y="100000"/><a:ext cx="1600000" cy="1100000"/></a:xfrm>
              <a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom>
              <a:solidFill><a:srgbClr val="FDE9D9"/></a:solidFill>
              <a:ln w="12700"><a:solidFill><a:srgbClr val="E46C0A"/></a:solidFill></a:ln>
            </wps:spPr>
            <wps:txbx><w:txbxContent><w:p><w:r><w:t>Group Child B</w:t></w:r></w:p></w:txbxContent></wps:txbx>
            <wps:bodyPr lIns="91440" tIns="45720" rIns="91440" bIns="45720" anchor="ctr"/>
          </wps:wsp>
        </wpg:wgp>
      </a:graphicData>
    </a:graphic>
  </wp:inline>
</w:drawing></w:r>'''
    b.add_runs_p(grp_run)

    # Rich text box containing styled paragraph + mini table
    txbx_inner = (
        '<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Rich Text Box Title</w:t></w:r></w:p>'
        '<w:p><w:r><w:t>Body text inside a DrawingML text box with a mini table:</w:t></w:r></w:p>'
        '<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="3200" w:type="dxa"/></w:tblPr>'
        '<w:tblGrid><w:gridCol w:w="1600"/><w:gridCol w:w="1600"/></w:tblGrid>'
        '<w:tr><w:tc><w:p><w:r><w:t>Key</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Value</w:t></w:r></w:p></w:tc></w:tr>'
        '<w:tr><w:tc><w:p><w:r><w:t>Alpha</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>100</w:t></w:r></w:p></w:tc></w:tr>'
        '</w:tbl>'
    )
    b.add_runs_p(
        inline_shape_run(
            "rect", 3657600, 1828800,
            '<a:solidFill><a:srgbClr val="F8FAFC"/></a:solidFill>',
            '<a:ln w="12700"><a:solidFill><a:srgbClr val="334155"/></a:solidFill></a:ln>',
            docpr_id=35, name="RichTextBox", txbx_xml=txbx_inner,
        )
    )
    return b


# --- Tier 2.5 ---

def _chart_xml(kind):
    cats = (
        '<c:cat><c:strRef><c:f>Sheet1!$A$2:$A$5</c:f><c:strCache>'
        '<c:ptCount val="4"/>'
        '<c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt>'
        '<c:pt idx="2"><c:v>Q3</c:v></c:pt><c:pt idx="3"><c:v>Q4</c:v></c:pt>'
        '</c:strCache></c:strRef></c:cat>'
    )
    s1_vals = (
        '<c:val><c:numRef><c:f>Sheet1!$B$2:$B$5</c:f><c:numCache>'
        '<c:formatCode>General</c:formatCode><c:ptCount val="4"/>'
        '<c:pt idx="0"><c:v>24</c:v></c:pt><c:pt idx="1"><c:v>42</c:v></c:pt>'
        '<c:pt idx="2"><c:v>35</c:v></c:pt><c:pt idx="3"><c:v>58</c:v></c:pt>'
        '</c:numCache></c:numRef></c:val>'
    )
    s2_vals = (
        '<c:val><c:numRef><c:f>Sheet1!$C$2:$C$5</c:f><c:numCache>'
        '<c:formatCode>General</c:formatCode><c:ptCount val="4"/>'
        '<c:pt idx="0"><c:v>18</c:v></c:pt><c:pt idx="1"><c:v>30</c:v></c:pt>'
        '<c:pt idx="2"><c:v>46</c:v></c:pt><c:pt idx="3"><c:v>51</c:v></c:pt>'
        '</c:numCache></c:numRef></c:val>'
    )
    axes = '''
      <c:catAx>
        <c:axId val="1001"/><c:scaling><c:orientation val="minMax"/></c:scaling>
        <c:delete val="0"/><c:axPos val="b"/><c:crossAx val="1002"/><c:crosses val="autoZero"/>
      </c:catAx>
      <c:valAx>
        <c:axId val="1002"/><c:scaling><c:orientation val="minMax"/></c:scaling>
        <c:delete val="0"/><c:axPos val="l"/><c:majorGridlines/>
        <c:numFmt formatCode="General" sourceLinked="1"/>
        <c:crossAx val="1001"/><c:crosses val="autoZero"/>
      </c:valAx>'''

    if kind == "bar":
        title = "Quarterly Bar Chart"
        plot = f'''
      <c:barChart>
        <c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/>
        <c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>North</c:v></c:tx>
          <c:spPr><a:solidFill><a:srgbClr val="2E6DA4"/></a:solidFill></c:spPr>{cats}{s1_vals}</c:ser>
        <c:ser><c:idx val="1"/><c:order val="1"/><c:tx><c:v>South</c:v></c:tx>
          <c:spPr><a:solidFill><a:srgbClr val="C0504D"/></a:solidFill></c:spPr>{cats}{s2_vals}</c:ser>
        <c:axId val="1001"/><c:axId val="1002"/>
      </c:barChart>{axes}'''
    elif kind == "line":
        title = "Quarterly Line Chart"
        plot = f'''
      <c:lineChart>
        <c:grouping val="standard"/><c:varyColors val="0"/>
        <c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>North</c:v></c:tx>
          <c:spPr><a:ln w="28575"><a:solidFill><a:srgbClr val="2E6DA4"/></a:solidFill></a:ln></c:spPr>
          <c:marker><c:symbol val="circle"/><c:size val="6"/></c:marker>{cats}{s1_vals}</c:ser>
        <c:ser><c:idx val="1"/><c:order val="1"/><c:tx><c:v>South</c:v></c:tx>
          <c:spPr><a:ln w="28575"><a:solidFill><a:srgbClr val="4E9A06"/></a:solidFill></a:ln></c:spPr>
          <c:marker><c:symbol val="square"/><c:size val="6"/></c:marker>{cats}{s2_vals}</c:ser>
        <c:axId val="1001"/><c:axId val="1002"/>
      </c:lineChart>{axes}'''
    else:
        title = "Quarterly Pie Chart"
        plot = f'''
      <c:pieChart>
        <c:varyColors val="1"/>
        <c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>Share</c:v></c:tx>
          <c:dLbls><c:showVal val="1"/><c:showCatName val="1"/></c:dLbls>{cats}{s1_vals}</c:ser>
      </c:pieChart>'''

    return f'''<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<c:chartSpace xmlns:c="{NS_C}" xmlns:a="{NS_A}" xmlns:r="{NS_R}">
  <c:txPr>
    <a:bodyPr/><a:lstStyle/>
    <a:p><a:pPr><a:defRPr sz="1000"><a:latin typeface="Liberation Sans"/></a:defRPr></a:pPr><a:endParaRPr lang="en-US"/></a:p>
  </c:txPr>
  <c:chart>
    <c:title>
      <c:tx><c:rich><a:bodyPr/><a:lstStyle/>
        <a:p><a:r><a:rPr sz="1400" b="1"><a:latin typeface="Liberation Sans"/></a:rPr><a:t>{title}</a:t></a:r></a:p>
      </c:rich></c:tx>
      <c:overlay val="0"/>
    </c:title>
    <c:plotArea>
      <c:layout/>{plot}
    </c:plotArea>
    <c:legend><c:legendPos val="b"/><c:overlay val="0"/></c:legend>
    <c:plotVisOnly val="1"/>
  </c:chart>
</c:chartSpace>'''


def f_t25_chart(kind):
    b = DocxBuilder(title=f"Chart ({kind})")
    rid = b.add_chart("chart1.xml", _chart_xml(kind))
    b.add_p(f"Tier 2.5: Cached DrawingML Chart ({kind})", ppr='<w:pStyle w:val="Heading1"/>')
    b.add_p("Chart rendered from cached c:strCache and c:numCache values:")
    b.add_runs_p(inline_chart_run(rid, 4572000, 2900000, docpr_id=50, name=f"Chart_{kind}"))
    b.add_p("Caption paragraph below chart.")
    return b


def f_t25_math_omml():
    b = DocxBuilder(title="OMML Math Equations")
    b.add_p("Tier 2.5: OMML Equations", ppr='<w:pStyle w:val="Heading1"/>')
    mr = lambda t: f'<m:r><w:rPr><w:rFonts w:ascii="DejaVu Serif" w:hAnsi="DejaVu Serif"/></w:rPr><m:t>{xml_escape(t)}</m:t></m:r>'

    # 1. Quadratic formula: fraction + radical + superscript
    b.add_p("1. Fraction, radical, and superscript (quadratic formula):")
    b.add_raw(f'''<w:p><m:oMathPara><m:oMath>
      {mr("x=")}
      <m:f>
        <m:num>{mr("-b±")}<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e>
          <m:sSup><m:e>{mr("b")}</m:e><m:sup>{mr("2")}</m:sup></m:sSup>{mr("-4ac")}
        </m:e></m:rad></m:num>
        <m:den>{mr("2a")}</m:den>
      </m:f>
    </m:oMath></m:oMathPara></w:p>''')

    # 2. N-ary sum & integral with limits
    b.add_p("2. N-ary summation, integral, and sub/sup:")
    b.add_raw(f'''<w:p><m:oMathPara><m:oMath>
      <m:nary><m:naryPr><m:chr m:val="∑"/><m:limLoc m:val="undOvr"/></m:naryPr>
        <m:sub>{mr("k=1")}</m:sub><m:sup>{mr("n")}</m:sup>
        <m:e><m:sSubSup><m:e>{mr("a")}</m:e><m:sub>{mr("k")}</m:sub><m:sup>{mr("2")}</m:sup></m:sSubSup></m:e>
      </m:nary>
      {mr(" = ")}
      <m:nary><m:naryPr><m:chr m:val="∫"/><m:limLoc m:val="subSup"/></m:naryPr>
        <m:sub>{mr("0")}</m:sub><m:sup>{mr("1")}</m:sup>
        <m:e>{mr("f(x)dx")}</m:e>
      </m:nary>
    </m:oMath></m:oMathPara></w:p>''')

    # 3. Auto-stretching delimiters + 2x2 matrix + nth root
    b.add_p("3. Stretched delimiters, 2x2 matrix, and nth root:")
    b.add_raw(f'''<w:p><m:oMathPara><m:oMath>
      {mr("A = ")}
      <m:d><m:dPr><m:begChr m:val="["/><m:endChr m:val="]"/></m:dPr><m:e>
        <m:m>
          <m:mr><m:e>{mr("a")}</m:e><m:e>{mr("b")}</m:e></m:mr>
          <m:mr><m:e>{mr("c")}</m:e><m:e>{mr("d")}</m:e></m:mr>
        </m:m>
      </m:e></m:d>
      {mr(" , ")}
      <m:rad><m:deg>{mr("3")}</m:deg><m:e>{mr("x+1")}</m:e></m:rad>
    </m:oMath></m:oMathPara></w:p>''')

    # 4. Inline math inside prose
    b.add_raw(
        '<w:p>' + run("Inline equation inside text: ")
        + f'<m:oMath><m:sSup><m:e>{mr("e")}</m:e><m:sup>{mr("iπ")}</m:sup></m:sSup>{mr("+1=0")}</m:oMath>'
        + run(" followed by normal prose.") + '</w:p>'
    )
    return b


# --- Multi-page prose documents (5–30 pages) ---

def f_prose_multipage(name, font, sz_hp, sections, paras_per_sec, seed, with_tables=False, with_hf=False):
    b = DocxBuilder(title=name, default_font=font, default_sz_hp=sz_hp)
    if with_hf:
        h_def = b.add_header("header1.xml", f'<w:p><w:r><w:rPr><w:sz w:val="18"/></w:rPr><w:t>{xml_escape(name)}</w:t></w:r></w:p>')
        f_def = b.add_footer(
            "footer1.xml",
            '<w:p><w:pPr><w:jc w:val="right"/></w:pPr>'
            + run("Page ", '<w:sz w:val="18"/>')
            + field_simple("PAGE", "1", '<w:sz w:val="18"/>')
            + run(" of ", '<w:sz w:val="18"/>')
            + field_simple("NUMPAGES", "20", '<w:sz w:val="18"/>')
            + '</w:p>',
        )
        b.sect_pr = (
            f'<w:sectPr><w:headerReference w:type="default" r:id="{h_def}"/>'
            f'<w:footerReference w:type="default" r:id="{f_def}"/>'
            '<w:pgSz w:w="12240" w:h="15840"/>'
            '<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>'
            '</w:sectPr>'
        )

    for s in range(1, sections + 1):
        if s > 1 and with_hf and s % 3 == 1:
            b.add_runs_p('<w:r><w:br w:type="page"/></w:r>')
        b.add_p(f"Chapter {s}: Automated Pagination Benchmark", ppr='<w:pStyle w:val="Heading1"/>')
        for p in range(1, paras_per_sec + 1):
            if p % 5 == 1 and p > 1:
                b.add_p(f"Section {s}.{p // 5}: Detailed Notes", ppr='<w:pStyle w:val="Heading2"/>')
            jc = '<w:jc w:val="both"/>' if (with_hf and p % 2 == 0) else ""
            ind = '<w:ind w:left="540" w:right="540"/>' if (with_hf and p % 7 == 0) else ""
            b.add_p(make_prose(seed + s * 100 + p, sentences=6, words_per_sentence=(11, 18)), ppr=jc + ind)
            if with_tables and p == paras_per_sec // 2:
                rows = []
                for r in range(1, 5):
                    rows.append(
                        f'<w:tr><w:tc><w:tcPr><w:tcW w:w="2160" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>Metric {s}.{r}</w:t></w:r></w:p></w:tc>'
                        f'<w:tc><w:tcPr><w:tcW w:w="5040" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{xml_escape(make_prose(seed + s * 30 + r, sentences=1, words_per_sentence=(6, 9)))}</w:t></w:r></w:p></w:tc>'
                        f'<w:tc><w:tcPr><w:tcW w:w="2160" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{(s * 17 + r * 3) % 97}.{(r * 7) % 10}</w:t></w:r></w:p></w:tc></w:tr>'
                    )
                b.add_raw(
                    '<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="9360" w:type="dxa"/></w:tblPr>'
                    '<w:tblGrid><w:gridCol w:w="2160"/><w:gridCol w:w="5040"/><w:gridCol w:w="2160"/></w:tblGrid>'
                    + "".join(rows) + '</w:tbl>'
                )
    return b


# --- Diagnostic ligature fixture ---

def f_diag_ligatures():
    b = DocxBuilder(title="Day-One Ligature Diagnostic")
    b.add_p("Diagnostic: Ligatures across Pinned Fonts (default vs w14:ligatures=none)", ppr='<w:pStyle w:val="Heading1"/>')
    words = "fi fl ffi ffl ff office official profile waffle fifty f i l"
    for fam in PINNED_FONTS:
        for sz in (10, 12, 18):
            hps = sz * 2
            b.add_p(
                f"{fam} {sz}pt default: {words}",
                rpr=f'<w:rFonts w:ascii="{fam}" w:hAnsi="{fam}" w:cs="{fam}"/><w:sz w:val="{hps}"/><w:szCs w:val="{hps}"/>',
            )
            b.add_p(
                f"{fam} {sz}pt w14=none: {words}",
                rpr=f'<w:rFonts w:ascii="{fam}" w:hAnsi="{fam}" w:cs="{fam}"/><w:sz w:val="{hps}"/><w:szCs w:val="{hps}"/><w14:ligatures w14:val="none"/>',
            )
    return b


# ---------------------------------------------------------------------------
# Fixture registry
# ---------------------------------------------------------------------------

FIXTURES = [
    # Tier 1
    ("t1_align_left", "tier1", "Plain prose, left alignment", lambda: f_t1_align("left", 10, "Left Alignment")),
    ("t1_align_center", "tier1", "Plain prose, center alignment", lambda: f_t1_align("center", 20, "Center Alignment")),
    ("t1_align_right", "tier1", "Plain prose, right alignment", lambda: f_t1_align("right", 30, "Right Alignment")),
    ("t1_align_justify", "tier1", "Plain prose, justified + distribute", lambda: f_t1_align("both", 40, "Justified Alignment")),
    ("t1_run_styles", "tier1", "Mixed run styles, sizes, pinned faces, vanish, del", f_t1_run_styles),
    ("t1_kerning", "tier1", "Kerning gated by w:kern=0 vs w:kern=2", f_t1_kerning),
    ("t1_indents_spacing", "tier1", "Indents, spacing, line rules, borders, shading", f_t1_indents_spacing),
    ("t1_tabs_leaders", "tier1", "Tab stops (left/center/right/decimal) with leaders", f_t1_tabs_leaders),
    ("t1_numbering_formats", "tier1", "Numbering in all 7 listed numFmt formats", f_t1_numbering_formats),
    ("t1_numbering_multilevel", "tier1", "Multi-level outline numbering and startOverride restarts", f_t1_numbering_multilevel),
    ("t1_styles_theme", "tier1", "Style basedOn chains, char styles, theme fonts/colours", f_t1_styles_theme),
    ("t1_table_widths", "tier1", "Tables: dxa/pct/auto widths, cell margins, vAlign", f_t1_table_widths),
    ("t1_table_spans_borders", "tier1", "Tables: gridSpan, vMerge, borders, shading, rotation", f_t1_table_spans_borders),
    ("t1_table_multipage", "tier1", "Multi-page table with tblHeader repeat and cantSplit", f_t1_table_multipage),
    ("t1_table_nested", "tier1", "Nested tables (2 levels)", f_t1_table_nested),
    ("t1_inline_images", "tier1", "Inline stdlib-generated PNG and JPEG images", f_t1_inline_images),
    ("t1_sections_pages", "tier1", "Sections with Letter/Landscape/A4 page sizes & margins", f_t1_sections_pages),
    ("t1_headers_footers", "tier1", "Default, first-page, and even-page headers/footers", f_t1_headers_footers),
    ("t1_breaks", "tier1", "Page, column, nextPage, continuous, evenPage, oddPage breaks", f_t1_breaks),
    ("t1_keep_widow", "tier1", "keepNext, keepLines, and widowControl", f_t1_keep_widow),
    ("t1_fields_page", "tier1", "PAGE, NUMPAGES, SECTIONPAGES, TITLE, AUTHOR, DATE, HYPERLINK", f_t1_fields_page),
    # Tier 2
    ("t2_columns", "tier2", "Multi-column equal (with separator) & unequal widths", f_t2_columns),
    ("t2_footnotes_endnotes", "tier2", "Footnotes across pages + document endnotes", f_t2_footnotes_endnotes),
    ("t2_float_square", "tier2", "Floating anchor with wrapSquare", lambda: f_t2_float("square")),
    ("t2_float_topbottom", "tier2", "Floating anchor with wrapTopAndBottom", lambda: f_t2_float("topbottom")),
    ("t2_float_none", "tier2", "Floating anchor with wrapNone (behind & in front)", lambda: f_t2_float("none")),
    ("t2_float_tight", "tier2", "Floating anchor with wrapTight polygon", lambda: f_t2_float("tight")),
    ("t2_shapes_presets", "tier2", "DrawingML preset shapes, gradients, dashes, arrows", f_t2_shapes_presets),
    ("t2_shapes_group_textbox", "tier2", "DrawingML group shape (wpg:wgp) and rich text box", f_t2_shapes_group_textbox),
    # Tier 2.5
    ("t25_chart_bar", "tier25", "Cached DrawingML clustered column/bar chart", lambda: f_t25_chart("bar")),
    ("t25_chart_line", "tier25", "Cached DrawingML line chart with markers", lambda: f_t25_chart("line")),
    ("t25_chart_pie", "tier25", "Cached DrawingML pie chart with data labels", lambda: f_t25_chart("pie")),
    ("t25_math_omml", "tier25", "OMML equations: frac, rad, sub/sup, nary, delim, matrix", f_t25_math_omml),
    # Multi-page prose (5-30 pages)
    ("prose_05p_serif", "prose", "Multi-page (~5-6p) Liberation Serif prose report",
     lambda: f_prose_multipage("Prose 5p Serif", "Liberation Serif", 22, 3, 9, 5000)),
    ("prose_12p_sans", "prose", "Multi-page (~12p) Liberation Sans spec with tables",
     lambda: f_prose_multipage("Prose 12p Sans", "Liberation Sans", 21, 5, 11, 6000, with_tables=True)),
    ("prose_25p_mixed", "prose", "Multi-page (~24-28p) Liberation Serif book with H/F & tables",
     lambda: f_prose_multipage("Prose 25p Mixed", "Liberation Serif", 22, 9, 13, 7000, with_tables=True, with_hf=True)),
    # Diagnostic
    ("diag_ligatures", "diag", "Ligature check across pinned fonts (default vs w14=none)", f_diag_ligatures),
]


def main(argv=None):
    ap = argparse.ArgumentParser(description="Generate pinned-font synthetic .docx corpus")
    ap.add_argument("outdir", nargs="?", help="Output directory for generated .docx fixtures")
    ap.add_argument("--only", nargs="+", default=None, help="Generate only the named fixture(s)")
    ap.add_argument("--tier", nargs="+", default=None, help="Filter by tier (tier1, tier2, tier25, prose, diag)")
    ap.add_argument("--list", action="store_true", help="List fixtures and exit")
    args = ap.parse_args(argv)

    selected = FIXTURES
    if args.tier:
        ts = set(args.tier)
        selected = [f for f in selected if f[1] in ts]
    if args.only:
        only_set = set(args.only)
        selected = [f for f in selected if f[0] in only_set]
        missing = only_set - {f[0] for f in selected}
        if missing:
            sys.stderr.write(f"error: unknown fixture(s): {', '.join(sorted(missing))}\n")
            return 2

    if args.list:
        for name, tier, desc, _ in selected:
            print(f"{name}\t{tier}\t{desc}")
        return 0

    if not args.outdir:
        ap.error("outdir is required unless --list is passed")

    os.makedirs(args.outdir, exist_ok=True)
    manifest = []
    for name, tier, desc, builder_fn in selected:
        out_path = os.path.join(args.outdir, f"{name}.docx")
        doc = builder_fn()
        doc.write(out_path)
        sz = os.path.getsize(out_path)
        rec = {"name": name, "tier": tier, "path": os.path.abspath(out_path), "bytes": sz, "description": desc}
        manifest.append(rec)
        print(f"{name}\t{tier}\t{sz}\t{out_path}\t{desc}")

    # Write manifest files in outdir
    with open(os.path.join(args.outdir, "manifest.tsv"), "w", encoding="utf-8") as fh:
        fh.write("name\ttier\tbytes\tpath\tdescription\n")
        for r in manifest:
            fh.write(f"{r['name']}\t{r['tier']}\t{r['bytes']}\t{r['path']}\t{r['description']}\n")
    with open(os.path.join(args.outdir, "manifest.json"), "w", encoding="utf-8") as fh:
        json.dump({"schema": 1, "count": len(manifest), "fixtures": manifest}, fh, indent=2)
    return 0


if __name__ == "__main__":
    sys.exit(main())
