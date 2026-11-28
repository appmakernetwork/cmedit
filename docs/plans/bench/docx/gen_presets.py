#!/usr/bin/env python3
"""Generate DrawingML preset-shape audit .docx fixtures for CMeDit vs LibreOffice.

Produces two deterministic .docx documents (plus JSON manifests) in OUTDIR:
  - presets_default.docx   Every preset in Cmedit.DocxPreset (default a:avLst)
  - presets_adjusted.docx  Every preset with adjust handles (non-default a:avLst)

Shapes are placed in a fixed 4x5 table grid per Letter page (20 shapes/page),
each 1.375 in square (99 pt = 132 px at 96 dpi) with solid blue fill (#4472C4),
1.5 pt dark navy outline (#1F3864), no text, and a grey caption paragraph below.

Pure Python stdlib; reuses DocxBuilder from gen_docx.py.

Usage:
  python3 docs/plans/bench/docx/gen_presets.py OUTDIR
"""

import json
import os
import sys

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
if SCRIPT_DIR not in sys.path:
    sys.path.insert(0, SCRIPT_DIR)

from gen_docx import DocxBuilder, NS_WPS, xml_escape  # noqa: E402

# Grid and shape geometry (all exact integer pt, twips, EMU, and 96-dpi px).
DPI = 96
COLS = 4
ROWS = 5
PER_PAGE = COLS * ROWS

PAGE_W_TWIPS = 12240   # 8.5 in = 612 pt = 816 px @ 96 dpi
PAGE_H_TWIPS = 15840   # 11.0 in = 792 pt = 1056 px @ 96 dpi
MARGIN_TWIPS = 540     # 0.375 in = 27 pt = 36 px @ 96 dpi
COL_W_TWIPS = 2790     # 1.9375 in = 139.5 pt = 186 px @ 96 dpi
ROW_H_TWIPS = 2880     # 2.0 in = 144 pt = 192 px @ 96 dpi

SHAPE_PT = 99.0        # 1.375 in = 132 px @ 96 dpi
SHAPE_EMU = 1257300    # 99 * 12700
SHAPE_TOP_TWIPS = 300  # 15 pt = 20 px @ 96 dpi
SHAPE_AFTER_TWIPS = 180  # 9 pt = 12 px @ 96 dpi

FILL_HEX = "4472C4"
STROKE_HEX = "1F3864"
STROKE_PT = 1.5
STROKE_EMU = 19050     # 1.5 * 12700
CAPTION_HEX = "808080"

# All 130 presets supported by Cmedit.DocxPreset (sorted alphabetically,
# matching Cmedit.DocxPreset.presetNames).
ALL_PRESETS = sorted([
    "arc",
    "bentArrow",
    "bentConnector2",
    "bentConnector3",
    "bentConnector4",
    "bentConnector5",
    "bentUpArrow",
    "bevel",
    "blockArc",
    "borderCallout1",
    "borderCallout2",
    "borderCallout3",
    "bracePair",
    "bracketPair",
    "callout1",
    "callout2",
    "can",
    "chevron",
    "chord",
    "cloud",
    "cloudCallout",
    "corner",
    "cube",
    "curvedConnector2",
    "curvedConnector3",
    "curvedConnector4",
    "curvedConnector5",
    "curvedDownArrow",
    "curvedLeftArrow",
    "curvedRightArrow",
    "curvedUpArrow",
    "decagon",
    "diagStripe",
    "diamond",
    "dodecagon",
    "donut",
    "doubleWave",
    "downArrow",
    "ellipse",
    "flowChartAlternateProcess",
    "flowChartCollate",
    "flowChartConnector",
    "flowChartDecision",
    "flowChartDelay",
    "flowChartDisplay",
    "flowChartDocument",
    "flowChartExtract",
    "flowChartInputOutput",
    "flowChartInternalStorage",
    "flowChartMagneticDisk",
    "flowChartManualInput",
    "flowChartManualOperation",
    "flowChartMerge",
    "flowChartMultidocument",
    "flowChartOffpageConnector",
    "flowChartOr",
    "flowChartPredefinedProcess",
    "flowChartPreparation",
    "flowChartProcess",
    "flowChartPunchedCard",
    "flowChartSort",
    "flowChartSummingJunction",
    "flowChartTerminator",
    "foldedCorner",
    "frame",
    "halfFrame",
    "heart",
    "heptagon",
    "hexagon",
    "homePlate",
    "leftArrow",
    "leftBrace",
    "leftBracket",
    "leftRightArrow",
    "lightningBolt",
    "line",
    "lineInv",
    "mathEqual",
    "mathMinus",
    "mathPlus",
    "moon",
    "noSmoking",
    "notchedRightArrow",
    "octagon",
    "parallelogram",
    "pentagon",
    "pie",
    "pieWedge",
    "plaque",
    "plus",
    "quadArrow",
    "rect",
    "ribbon",
    "ribbon2",
    "rightArrow",
    "rightBrace",
    "rightBracket",
    "round1Rect",
    "round2DiagRect",
    "round2SameRect",
    "roundRect",
    "rtTriangle",
    "smileyFace",
    "snip1Rect",
    "snip2DiagRect",
    "snip2SameRect",
    "snipRoundRect",
    "star10",
    "star12",
    "star16",
    "star24",
    "star32",
    "star4",
    "star5",
    "star6",
    "star7",
    "star8",
    "straightConnector1",
    "stripedRightArrow",
    "sun",
    "teardrop",
    "trapezoid",
    "triangle",
    "upArrow",
    "upDownArrow",
    "uturnArrow",
    "wave",
    "wedgeEllipseCallout",
    "wedgeRectCallout",
    "wedgeRoundRectCallout",
])

# Non-default a:avLst overrides for every preset that has adjust handles.
# Values are chosen well inside ECMA-376 valid ranges and visibly distinct
# from defaults.
ADJUSTED_PRESETS = sorted([
    ("arc", [("adj1", 13500000), ("adj2", 2700000)]),
    ("bentArrow", [("adj1", 18000), ("adj2", 32000), ("adj3", 30000), ("adj4", 30000)]),
    ("bentConnector3", [("adj1", 30000)]),
    ("bentConnector4", [("adj1", 30000), ("adj2", 70000)]),
    ("bentConnector5", [("adj1", 25000), ("adj2", 70000), ("adj3", 75000)]),
    ("bentUpArrow", [("adj1", 18000), ("adj2", 32000), ("adj3", 30000)]),
    ("bevel", [("adj", 25000)]),
    ("blockArc", [("adj1", 13500000), ("adj2", 2700000), ("adj3", 35000)]),
    ("borderCallout1", [("adj1", 35000), ("adj2", -5000), ("adj3", 95000), ("adj4", -25000)]),
    ("borderCallout2", [("adj1", 35000), ("adj2", -5000), ("adj3", 35000), ("adj4", -12000), ("adj5", 95000), ("adj6", -25000)]),
    ("borderCallout3", [("adj1", 35000), ("adj2", -5000), ("adj3", 35000), ("adj4", -12000), ("adj5", 85000), ("adj6", -12000), ("adj7", 95000), ("adj8", -25000)]),
    ("bracePair", [("adj", 16000)]),
    ("bracketPair", [("adj", 30000)]),
    ("callout1", [("adj1", 35000), ("adj2", -5000), ("adj3", 95000), ("adj4", -25000)]),
    ("callout2", [("adj1", 35000), ("adj2", -5000), ("adj3", 35000), ("adj4", -12000), ("adj5", 95000), ("adj6", -25000)]),
    ("can", [("adj", 40000)]),
    ("chevron", [("adj", 30000)]),
    ("chord", [("adj1", 5400000), ("adj2", 18900000)]),
    ("cloudCallout", [("adj1", 20000), ("adj2", 70000)]),
    ("corner", [("adj1", 30000), ("adj2", 70000)]),
    ("cube", [("adj", 40000)]),
    ("curvedConnector3", [("adj1", 30000)]),
    ("curvedConnector4", [("adj1", 30000), ("adj2", 70000)]),
    ("curvedConnector5", [("adj1", 25000), ("adj2", 70000), ("adj3", 75000)]),
    ("curvedDownArrow", [("adj1", 18000), ("adj2", 38000), ("adj3", 20000)]),
    ("curvedLeftArrow", [("adj1", 18000), ("adj2", 38000), ("adj3", 20000)]),
    ("curvedRightArrow", [("adj1", 18000), ("adj2", 38000), ("adj3", 20000)]),
    ("curvedUpArrow", [("adj1", 18000), ("adj2", 38000), ("adj3", 20000)]),
    ("diagStripe", [("adj", 30000)]),
    ("donut", [("adj", 35000)]),
    ("doubleWave", [("adj1", 10000), ("adj2", 10000)]),
    ("downArrow", [("adj1", 30000), ("adj2", 35000)]),
    ("foldedCorner", [("adj", 30000)]),
    ("frame", [("adj1", 25000)]),
    ("halfFrame", [("adj1", 20000), ("adj2", 45000)]),
    ("hexagon", [("adj", 15000)]),
    ("homePlate", [("adj", 30000)]),
    ("leftArrow", [("adj1", 30000), ("adj2", 35000)]),
    ("leftBrace", [("adj1", 15000), ("adj2", 35000)]),
    ("leftBracket", [("adj", 20000)]),
    ("leftRightArrow", [("adj1", 30000), ("adj2", 30000)]),
    ("mathEqual", [("adj1", 18000), ("adj2", 20000)]),
    ("mathMinus", [("adj1", 35000)]),
    ("mathPlus", [("adj1", 35000)]),
    ("moon", [("adj", 70000)]),
    ("noSmoking", [("adj", 28000)]),
    ("notchedRightArrow", [("adj1", 30000), ("adj2", 35000)]),
    ("octagon", [("adj", 18000)]),
    ("parallelogram", [("adj", 40000)]),
    ("pie", [("adj1", 2700000), ("adj2", 13500000)]),
    ("plaque", [("adj", 28000)]),
    ("plus", [("adj", 35000)]),
    ("quadArrow", [("adj1", 15000), ("adj2", 30000), ("adj3", 30000)]),
    ("ribbon", [("adj1", 22000), ("adj2", 35000)]),
    ("ribbon2", [("adj1", 22000), ("adj2", 35000)]),
    ("rightArrow", [("adj1", 30000), ("adj2", 35000)]),
    ("rightBrace", [("adj1", 15000), ("adj2", 65000)]),
    ("rightBracket", [("adj", 20000)]),
    ("round1Rect", [("adj", 35000)]),
    ("round2DiagRect", [("adj1", 30000), ("adj2", 15000)]),
    ("round2SameRect", [("adj1", 30000), ("adj2", 15000)]),
    ("roundRect", [("adj", 35000)]),
    ("smileyFace", [("adj", -4653)]),
    ("snip1Rect", [("adj", 35000)]),
    ("snip2DiagRect", [("adj1", 15000), ("adj2", 35000)]),
    ("snip2SameRect", [("adj1", 30000), ("adj2", 15000)]),
    ("snipRoundRect", [("adj1", 30000), ("adj2", 15000)]),
    ("star10", [("adj", 25000)]),
    ("star12", [("adj", 20000)]),
    ("star16", [("adj", 22000)]),
    ("star24", [("adj", 25000)]),
    ("star32", [("adj", 25000)]),
    ("star4", [("adj", 28000)]),
    ("star5", [("adj", 30000)]),
    ("star6", [("adj", 18000)]),
    ("star7", [("adj", 20000)]),
    ("star8", [("adj", 20000)]),
    ("stripedRightArrow", [("adj1", 30000), ("adj2", 35000)]),
    ("sun", [("adj", 35000)]),
    ("teardrop", [("adj", 40000)]),
    ("trapezoid", [("adj", 38000)]),
    ("triangle", [("adj", 25000)]),
    ("upArrow", [("adj1", 30000), ("adj2", 35000)]),
    ("upDownArrow", [("adj1", 30000), ("adj2", 30000)]),
    ("uturnArrow", [("adj1", 18000), ("adj2", 30000), ("adj3", 28000), ("adj4", 30000), ("adj5", 65000)]),
    ("wave", [("adj1", 18000), ("adj2", 10000)]),
    ("wedgeEllipseCallout", [("adj1", 20000), ("adj2", 70000)]),
    ("wedgeRectCallout", [("adj1", 20000), ("adj2", 70000)]),
    ("wedgeRoundRectCallout", [("adj1", 20000), ("adj2", 70000), ("adj3", 30000)]),
])


def inline_preset_run(prst, avs, docpr_id):
    if avs:
        gd_xml = "".join(
            f'<a:gd name="{xml_escape(k)}" fmla="val {int(v)}"/>'
            for k, v in avs
        )
        av_xml = f"<a:avLst>{gd_xml}</a:avLst>"
    else:
        av_xml = "<a:avLst/>"
    fill_xml = f'<a:solidFill><a:srgbClr val="{FILL_HEX}"/></a:solidFill>'
    ln_xml = (
        f'<a:ln w="{STROKE_EMU}">'
        f'<a:solidFill><a:srgbClr val="{STROKE_HEX}"/></a:solidFill>'
        f'</a:ln>'
    )
    body_pr = (
        '<wps:bodyPr rot="0" vert="horz" wrap="square" '
        'lIns="91440" tIns="45720" rIns="91440" bIns="45720" anchor="t"/>'
    )
    return (
        "<w:r><w:drawing>"
        '<wp:inline distT="0" distB="0" distL="0" distR="0">'
        f'<wp:extent cx="{SHAPE_EMU}" cy="{SHAPE_EMU}"/>'
        '<wp:effectExtent l="0" t="0" r="0" b="0"/>'
        f'<wp:docPr id="{docpr_id}" name="{xml_escape(prst)}"/>'
        "<wp:cNvGraphicFramePr/>"
        "<a:graphic>"
        f'<a:graphicData uri="{NS_WPS}">'
        "<wps:wsp>"
        "<wps:cNvSpPr/>"
        "<wps:spPr>"
        f'<a:xfrm><a:off x="0" y="0"/><a:ext cx="{SHAPE_EMU}" cy="{SHAPE_EMU}"/></a:xfrm>'
        f'<a:prstGeom prst="{xml_escape(prst)}">{av_xml}</a:prstGeom>'
        f"{fill_xml}{ln_xml}"
        "</wps:spPr>"
        f"{body_pr}"
        "</wps:wsp>"
        "</a:graphicData>"
        "</a:graphic>"
        "</wp:inline>"
        "</w:drawing></w:r>"
    )


def build_grid_docx(items, title, docx_path, manifest_path):
    """Build a paginated 4x5 preset grid .docx and companion JSON manifest."""
    doc = DocxBuilder(
        title=title,
        default_font="Liberation Sans",
        default_sz_hp=16,
    )
    doc.sect_pr = (
        "<w:sectPr>"
        f'<w:pgSz w:w="{PAGE_W_TWIPS}" w:h="{PAGE_H_TWIPS}"/>'
        f'<w:pgMar w:top="{MARGIN_TWIPS}" w:right="{MARGIN_TWIPS}" '
        f'w:bottom="{MARGIN_TWIPS}" w:left="{MARGIN_TWIPS}" '
        'w:header="0" w:footer="0" w:gutter="0"/>'
        "</w:sectPr>"
    )

    tbl_borders = (
        "<w:tblBorders>"
        '<w:top w:val="none" w:sz="0" w:space="0" w:color="auto"/>'
        '<w:left w:val="none" w:sz="0" w:space="0" w:color="auto"/>'
        '<w:bottom w:val="none" w:sz="0" w:space="0" w:color="auto"/>'
        '<w:right w:val="none" w:sz="0" w:space="0" w:color="auto"/>'
        '<w:insideH w:val="none" w:sz="0" w:space="0" w:color="auto"/>'
        '<w:insideV w:val="none" w:sz="0" w:space="0" w:color="auto"/>'
        "</w:tblBorders>"
    )
    tbl_cell_mar = (
        "<w:tblCellMar>"
        f'<w:top w:w="{SHAPE_TOP_TWIPS}" w:type="dxa"/>'
        '<w:left w:w="0" w:type="dxa"/>'
        '<w:bottom w:w="0" w:type="dxa"/>'
        '<w:right w:w="0" w:type="dxa"/>'
        "</w:tblCellMar>"
    )
    tbl_grid = "<w:tblGrid>" + "".join(
        f'<w:gridCol w:w="{COL_W_TWIPS}"/>' for _ in range(COLS)
    ) + "</w:tblGrid>"
    tbl_w = COLS * COL_W_TWIPS

    manifest_items = []
    docpr_id = 1
    num_pages = (len(items) + PER_PAGE - 1) // PER_PAGE

    for page_idx in range(num_pages):
        if page_idx > 0:
            doc.add_raw(
                '<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/></w:pPr>'
                '<w:r><w:br w:type="page"/></w:r></w:p>'
            )
        page_slice = items[page_idx * PER_PAGE : (page_idx + 1) * PER_PAGE]
        rows_xml = []
        for r in range(ROWS):
            row_slice = page_slice[r * COLS : (r + 1) * COLS]
            if not row_slice:
                break
            cells_xml = []
            for c in range(COLS):
                if c < len(row_slice):
                    name, avs = row_slice[c]
                    shape_run = inline_preset_run(name, avs, docpr_id)
                    caption = name
                    if avs:
                        vals = ",".join(str(v) for _, v in avs)
                        if len(vals) > 22:
                            vals = vals[:21] + "…"
                        caption = f"{name} ({vals})"
                    cell_inner = (
                        '<w:p><w:pPr><w:jc w:val="center"/>'
                        f'<w:spacing w:before="0" w:after="{SHAPE_AFTER_TWIPS}" '
                        'w:line="240" w:lineRule="auto"/></w:pPr>'
                        f"{shape_run}</w:p>"
                        '<w:p><w:pPr><w:jc w:val="center"/>'
                        '<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>'
                        f'<w:r><w:rPr><w:rFonts w:ascii="Liberation Sans" w:hAnsi="Liberation Sans"/>'
                        f'<w:sz w:val="14"/><w:color w:val="{CAPTION_HEX}"/></w:rPr>'
                        f'<w:t>{xml_escape(caption)}</w:t></w:r></w:p>'
                    )
                    manifest_items.append({
                        "index": docpr_id - 1,
                        "page": page_idx + 1,
                        "row": r,
                        "col": c,
                        "preset": name,
                        "avLst": [[k, int(v)] for k, v in avs],
                    })
                    docpr_id += 1
                else:
                    cell_inner = "<w:p/>"
                cells_xml.append(
                    f'<w:tc><w:tcPr><w:tcW w:w="{COL_W_TWIPS}" w:type="dxa"/></w:tcPr>'
                    f"{cell_inner}</w:tc>"
                )
            rows_xml.append(
                f'<w:tr><w:trPr><w:trHeight w:val="{ROW_H_TWIPS}" w:hRule="exact"/></w:trPr>'
                + "".join(cells_xml)
                + "</w:tr>"
            )
        tbl_xml = (
            "<w:tbl><w:tblPr>"
            f'<w:tblW w:w="{tbl_w}" w:type="dxa"/>'
            '<w:tblLayout w:type="fixed"/>'
            f"{tbl_borders}{tbl_cell_mar}"
            "</w:tblPr>"
            f"{tbl_grid}"
            + "".join(rows_xml)
            + "</w:tbl>"
        )
        doc.add_raw(tbl_xml)

    doc.write(docx_path)

    manifest = {
        "schema": 1,
        "title": title,
        "dpi": DPI,
        "cols": COLS,
        "rows": ROWS,
        "pages": num_pages,
        "page_w_pt": PAGE_W_TWIPS / 20.0,
        "page_h_pt": PAGE_H_TWIPS / 20.0,
        "margin_pt": MARGIN_TWIPS / 20.0,
        "col_w_pt": COL_W_TWIPS / 20.0,
        "row_h_pt": ROW_H_TWIPS / 20.0,
        "shape_pt": SHAPE_PT,
        "shape_top_pt": SHAPE_TOP_TWIPS / 20.0,
        "fill_hex": FILL_HEX,
        "stroke_hex": STROKE_HEX,
        "stroke_pt": STROKE_PT,
        "items": manifest_items,
    }
    with open(manifest_path, "w", encoding="utf-8") as fh:
        json.dump(manifest, fh, indent=2)
        fh.write("\n")


def main(argv=None):
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 1 or args[0] in ("-h", "--help"):
        sys.stderr.write("usage: gen_presets.py OUTDIR\n")
        return 2
    outdir = args[0]
    os.makedirs(outdir, exist_ok=True)

    default_items = [(name, []) for name in ALL_PRESETS]
    build_grid_docx(
        default_items,
        "CMeDit DrawingML Presets (Default Adjust Values)",
        os.path.join(outdir, "presets_default.docx"),
        os.path.join(outdir, "presets_default.json"),
    )
    build_grid_docx(
        ADJUSTED_PRESETS,
        "CMeDit DrawingML Presets (Non-Default Adjust Values)",
        os.path.join(outdir, "presets_adjusted.docx"),
        os.path.join(outdir, "presets_adjusted.json"),
    )
    print(
        f"gen_presets: wrote presets_default.docx ({len(default_items)} presets) "
        f"and presets_adjusted.docx ({len(ADJUSTED_PRESETS)} presets) to {outdir}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
