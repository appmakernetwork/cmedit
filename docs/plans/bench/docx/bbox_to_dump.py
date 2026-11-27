#!/usr/bin/env python3
"""Convert Poppler `pdftotext -bbox-layout` XHTML into CMeDit's layout dump JSON.

Used both by `docxcheck_compare.py` (to load the LibreOffice reference) and for
the LibreOffice-vs-LibreOffice self-test (comparing a converted dump against its
own source XHTML must score 100% / 0.000 pt error on every metric).

Dump JSON schema (version 1, all lengths in pt, y-down origin at top-left):
{
  "schema": 1,
  "fixture": "t1_align_left",
  "source": "lo-bbox",          # or "cmedit"
  "pages": [
    {
      "page": 1,                # 1-based page ordinal
      "w": 612.0,               # page width in pt
      "h": 792.0,               # page height in pt
      "lines": [
        {
          "base": 85.80,        # baseline y in pt (for pdftotext, line yMax)
          "top": 72.00,         # line top y in pt
          "bot": 85.80,         # line bottom y in pt
          "words": [
            {"text": "Hello", "x0": 72.0, "x1": 96.42, "top": 72.0, "bot": 85.8}
          ]
        }
      ]
    }
  ]
}

Usage:
    bbox_to_dump.py INPUT.xhtml [OUTPUT.json]
    bbox_to_dump.py --batch IN_DIR OUT_DIR
"""

import argparse
import json
import os
import sys
import xml.etree.ElementTree as ET


def _local(tag):
    if "}" in tag:
        return tag.split("}", 1)[1]
    return tag


def parse_bbox_xhtml(path, fixture_name=None):
    """Parse `pdftotext -bbox-layout` XHTML into the canonical layout dump dict."""
    tree = ET.parse(path)
    root = tree.getroot()

    if fixture_name is None:
        fixture_name = os.path.splitext(os.path.basename(path))[0]

    pages = []
    page_num = 0
    for el in root.iter():
        if _local(el.tag) != "page":
            continue
        page_num += 1
        pw = float(el.attrib.get("width", "0"))
        ph = float(el.attrib.get("height", "0"))
        lines = []
        for sub in el.iter():
            if _local(sub.tag) != "line":
                continue
            words = []
            for w_el in sub:
                if _local(w_el.tag) != "word":
                    continue
                txt = (w_el.text or "").strip()
                if not txt:
                    continue
                x0 = float(w_el.attrib["xMin"])
                x1 = float(w_el.attrib["xMax"])
                top = float(w_el.attrib["yMin"])
                bot = float(w_el.attrib["yMax"])
                words.append({
                    "text": txt,
                    "x0": round(x0, 4),
                    "x1": round(x1, 4),
                    "top": round(top, 4),
                    "bot": round(bot, 4),
                })
            if not words:
                continue
            ltop = float(sub.attrib.get("yMin", min(w["top"] for w in words)))
            lbot = float(sub.attrib.get("yMax", max(w["bot"] for w in words)))
            # pdftotext -bbox-layout does not emit a separate baseline attribute;
            # yMax tracks baseline + descent consistently across uniform lines,
            # so delta(base) between consecutive lines gives the exact baseline pitch.
            lines.append({
                "base": round(lbot, 4),
                "top": round(ltop, 4),
                "bot": round(lbot, 4),
                "words": words,
            })
        pages.append({
            "page": page_num,
            "w": round(pw, 4),
            "h": round(ph, 4),
            "lines": lines,
        })

    return {
        "schema": 1,
        "fixture": fixture_name,
        "source": "lo-bbox",
        "pages": pages,
    }


def main(argv=None):
    ap = argparse.ArgumentParser(description="Convert pdftotext -bbox-layout XHTML to CMeDit layout dump JSON")
    ap.add_argument("--batch", action="store_true", help="Convert all *.xhtml in INPUT dir to OUTPUT dir")
    ap.add_argument("input", help="Input .xhtml file (or directory with --batch)")
    ap.add_argument("output", nargs="?", help="Output .json file (or directory with --batch); stdout if omitted")
    args = ap.parse_args(argv)

    if args.batch:
        if not args.output:
            ap.error("--batch requires OUTPUT directory")
        os.makedirs(args.output, exist_ok=True)
        count = 0
        for fn in sorted(os.listdir(args.input)):
            if not fn.endswith(".xhtml"):
                continue
            name = fn[:-6]
            in_p = os.path.join(args.input, fn)
            out_p = os.path.join(args.output, name + ".json")
            dump = parse_bbox_xhtml(in_p, fixture_name=name)
            with open(out_p, "w", encoding="utf-8") as fh:
                json.dump(dump, fh, ensure_ascii=False, separators=(",", ":"))
            count += 1
        print(f"bbox_to_dump: converted {count} files -> {args.output}")
        return 0

    dump = parse_bbox_xhtml(args.input)
    text = json.dumps(dump, ensure_ascii=False, indent=2)
    if args.output:
        os.makedirs(os.path.dirname(os.path.abspath(args.output)), exist_ok=True)
        with open(args.output, "w", encoding="utf-8") as fh:
            fh.write(text + "\n")
    else:
        sys.stdout.write(text + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
