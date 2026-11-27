#!/usr/bin/env python3
"""Deterministic per-part truncation and bit-flip fuzzer for .docx corpora.

Plan 0043, Workstream H (§7 / §9.2):
Derives mutated .docx files from a clean synthetic corpus:
  - Per-part truncation: cuts individual XML/media members (document.xml,
    styles.xml, numbering.xml, settings.xml, theme1.xml, charts, media, etc.)
    at deterministic cut fractions.
  - Per-part bit-flip: flips deterministic bits inside individual members
    (re-packed as valid ZIP so XML/image parsers see corrupted payloads).
  - Container truncation / bit-flip: truncates or bit-flips raw ZIP bytes.

WARNING: NEVER feed generated fuzz fixtures to LibreOffice (`soffice`).
A `.NO_SOFFICE` marker file is always written into OUTDIR.

Usage:
    fuzz_docx.py FIXTURE_DIR OUTDIR [--seed 43] [--max-variants N]
"""

import argparse
import json
import os
import random
import sys
import zipfile


KEY_PARTS_PRIORITY = (
    "word/document.xml",
    "word/styles.xml",
    "word/numbering.xml",
    "word/settings.xml",
    "word/theme/theme1.xml",
    "word/footnotes.xml",
    "word/endnotes.xml",
    "word/charts/chart1.xml",
    "[Content_Types].xml",
    "_rels/.rels",
    "word/_rels/document.xml.rels",
)


def _repack_zip(out_path, items):
    with zipfile.ZipFile(out_path, "w", compression=zipfile.ZIP_DEFLATED) as zout:
        for name in sorted(items.keys()):
            zi = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            zi.compress_type = zipfile.ZIP_DEFLATED
            zout.writestr(zi, items[name])


def _mutate_bitflip(data, rng, flips=3):
    if not data:
        return data
    buf = bytearray(data)
    for _ in range(flips):
        pos = rng.randrange(len(buf))
        bit = 1 << rng.randrange(8)
        buf[pos] ^= bit
    return bytes(buf)


def _mutate_truncate(data, rng):
    if len(data) <= 2:
        return b""
    frac = rng.choice((0.15, 0.35, 0.50, 0.75, 0.90))
    cut = max(1, min(len(data) - 1, int(len(data) * frac)))
    return data[:cut]


def _pick_parts(names, rng, max_parts=3):
    chosen = []
    # Always include word/document.xml if present, plus up to 2 interesting parts
    if "word/document.xml" in names:
        chosen.append("word/document.xml")
    extras = [p for p in names if p != "word/document.xml" and (p in KEY_PARTS_PRIORITY or p.startswith("word/media/") or p.startswith("word/header") or p.startswith("word/footer"))]
    rng.shuffle(extras)
    for p in extras:
        if len(chosen) >= max_parts:
            break
        chosen.append(p)
    return chosen


def main(argv=None):
    ap = argparse.ArgumentParser(description="Derive deterministic truncation and bit-flip fuzz .docx variants")
    ap.add_argument("fixture_dir", help="Input directory containing clean .docx fixtures")
    ap.add_argument("outdir", help="Output directory for fuzzed .docx files")
    ap.add_argument("--seed", type=int, default=43, help="Deterministic PRNG seed (default 43)")
    ap.add_argument("--parts-per-fixture", type=int, default=2, help="Distinct parts to mutate per fixture (default 2)")
    ap.add_argument("--max-variants", type=int, default=0, help="Optional cap on total generated files (0 = unlimited)")
    args = ap.parse_args(argv)

    if not os.path.isdir(args.fixture_dir):
        sys.stderr.write(f"error: fixture directory not found: {args.fixture_dir}\n")
        return 2

    os.makedirs(args.outdir, exist_ok=True)
    with open(os.path.join(args.outdir, ".NO_SOFFICE"), "w", encoding="utf-8") as fh:
        fh.write("Fuzzed DOCX corpus: NEVER pass files in this directory to LibreOffice (soffice).\n")

    rng = random.Random(args.seed)
    sources = sorted(f for f in os.listdir(args.fixture_dir) if f.endswith(".docx"))
    manifest = []

    def stop_reached():
        return args.max_variants > 0 and len(manifest) >= args.max_variants

    for fn in sources:
        if stop_reached():
            break
        base = fn[:-5]
        src_path = os.path.join(args.fixture_dir, fn)
        raw_zip = open(src_path, "rb").read()
        with zipfile.ZipFile(src_path, "r") as zin:
            items = {n: zin.read(n) for n in zin.namelist()}

        parts = _pick_parts(list(items.keys()), rng, max_parts=args.parts_per_fixture)

        for part in parts:
            pslug = part.replace("/", "_").replace(".", "_").replace("[", "").replace("]", "")
            # 1. Per-part truncation
            if stop_reached():
                break
            mod = dict(items)
            mod[part] = _mutate_truncate(items[part], rng)
            out_name = f"fuzz_{base}__{pslug}__trunc.docx"
            out_p = os.path.join(args.outdir, out_name)
            _repack_zip(out_p, mod)
            manifest.append({
                "name": out_name[:-5], "source": base, "target_part": part,
                "mutation": "part_truncate", "bytes": os.path.getsize(out_p), "path": os.path.abspath(out_p),
            })

            # 2. Per-part bit-flip
            if stop_reached():
                break
            mod2 = dict(items)
            mod2[part] = _mutate_bitflip(items[part], rng, flips=3)
            out_name2 = f"fuzz_{base}__{pslug}__bitflip.docx"
            out_p2 = os.path.join(args.outdir, out_name2)
            _repack_zip(out_p2, mod2)
            manifest.append({
                "name": out_name2[:-5], "source": base, "target_part": part,
                "mutation": "part_bitflip", "bytes": os.path.getsize(out_p2), "path": os.path.abspath(out_p2),
            })

        # 3. Container-level truncation (1 per source)
        if not stop_reached():
            out_name = f"fuzz_{base}__zip__trunc.docx"
            out_p = os.path.join(args.outdir, out_name)
            with open(out_p, "wb") as fh:
                fh.write(_mutate_truncate(raw_zip, rng))
            manifest.append({
                "name": out_name[:-5], "source": base, "target_part": "<container>",
                "mutation": "zip_truncate", "bytes": os.path.getsize(out_p), "path": os.path.abspath(out_p),
            })

        # 4. Container-level bit-flip (1 per source)
        if not stop_reached():
            out_name = f"fuzz_{base}__zip__bitflip.docx"
            out_p = os.path.join(args.outdir, out_name)
            with open(out_p, "wb") as fh:
                fh.write(_mutate_bitflip(raw_zip, rng, flips=4))
            manifest.append({
                "name": out_name[:-5], "source": base, "target_part": "<container>",
                "mutation": "zip_bitflip", "bytes": os.path.getsize(out_p), "path": os.path.abspath(out_p),
            })

    with open(os.path.join(args.outdir, "manifest.json"), "w", encoding="utf-8") as fh:
        json.dump({"schema": 1, "hostile": True, "seed": args.seed, "count": len(manifest), "variants": manifest}, fh, indent=2)
    print(f"fuzz_docx: generated {len(manifest)} variants from {len(sources)} fixtures -> {args.outdir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
