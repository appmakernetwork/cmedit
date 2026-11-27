#!/usr/bin/env python3
"""Extract Microsoft Word ground-truth pagination markers and score renderers.

Plan 0043, Workstream H (§9.1 item 4):
  - Extracts <Application> and <Pages> from docProps/app.xml.
  - Extracts <w:lastRenderedPageBreak/> positions from the document body using
    the canonical <w:p> ordinal (§4.3: 0-based count of body <w:p> including
    table cells, excluding txbxContent and mc:Fallback).
  - Scores a LibreOffice PDF (via pdftotext -bbox-layout) and/or a CMeDit layout
    dump JSON against Word's <Pages> and w:lastRenderedPageBreak positions.

Privacy: Pass --anonymize to replace file paths with doc1, doc2, ... and omit
any text snippets from output.

Usage:
    word_markers.py extract FILE.docx [--anonymize] [--json OUT.json]
    word_markers.py score FILE.docx [--pdf LO.pdf] [--dump CMEDIT.json] [--anonymize] [--json OUT.json]
    word_markers.py inventory [--run-lo OUTDIR] [--anonymize] [--json OUT.json] FILE.docx...
"""

import argparse
import json
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET
import zipfile

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
if SCRIPT_DIR not in sys.path:
    sys.path.insert(0, SCRIPT_DIR)

from bbox_to_dump import parse_bbox_xhtml  # noqa: E402

SKIP_SUBTREES = {"txbxContent", "Fallback", "del", "moveFrom", "instrText"}


def _local(tag):
    return tag.split("}", 1)[1] if "}" in tag else tag


def _norm_tokens(text):
    return [t for t in re.findall(r"[0-9A-Za-z]+|[^\s]", text.lower()) if t.strip()]


def _resolve_body_member(zf):
    names = set(zf.namelist())
    if "_rels/.rels" in names:
        try:
            root = ET.fromstring(zf.read("_rels/.rels"))
            for rel in root.iter():
                if _local(rel.tag) == "Relationship":
                    rtype = rel.attrib.get("Type", "")
                    if rtype.endswith("/officeDocument"):
                        tgt = rel.attrib.get("Target", "").lstrip("/")
                        if tgt in names:
                            return tgt
        except Exception:
            pass
    for cand in ("word/document.xml", "word/document2.xml"):
        if cand in names:
            return cand
    return None


def extract_word_markers(docx_path):
    """Extract app.xml metadata and canonical (par_ord, char_offset) markers."""
    info = {
        "application": None,
        "is_word_saved": False,
        "app_pages": None,
        "par_count": 0,
        "markers": [],  # list of dicts: {index, par_ord, char_offset, _after_tokens}
        "error": None,
    }
    try:
        zf = zipfile.ZipFile(docx_path, "r")
    except Exception as exc:
        info["error"] = f"zip error: {exc}"
        return info

    with zf:
        names = set(zf.namelist())
        if "docProps/app.xml" in names:
            try:
                app_root = ET.fromstring(zf.read("docProps/app.xml"))
                for el in app_root.iter():
                    loc = _local(el.tag)
                    if loc == "Application" and el.text:
                        info["application"] = el.text.strip()
                    elif loc == "Pages" and el.text:
                        try:
                            info["app_pages"] = int(el.text.strip())
                        except ValueError:
                            pass
            except Exception as exc:
                info["error"] = f"app.xml parse error: {exc}"

        app_str = (info["application"] or "").lower()
        info["is_word_saved"] = ("microsoft" in app_str and "word" in app_str)

        body_member = _resolve_body_member(zf)
        if not body_member:
            info["error"] = "no body part found"
            return info

        try:
            doc_root = ET.fromstring(zf.read(body_member))
        except Exception as exc:
            info["error"] = f"body parse error: {exc}"
            return info

        # Find w:body
        body_el = None
        for el in doc_root.iter():
            if _local(el.tag) == "body":
                body_el = el
                break
        if body_el is None:
            info["error"] = "missing w:body"
            return info

        # Walk body in document order following §4.3 canonical <w:p> ordinal rules
        par_texts = []  # parallel list of plain text per canonical <w:p>
        raw_markers = []  # (par_ord, char_offset)

        def walk_par_content(el, buf, par_ord):
            loc = _local(el.tag)
            if loc in SKIP_SUBTREES:
                return
            if loc == "lastRenderedPageBreak":
                raw_markers.append((par_ord, sum(len(s) for s in buf)))
                return
            if loc == "t" and el.text:
                buf.append(el.text)
                return
            if loc == "tab":
                buf.append("\t")
                return
            if loc == "br" and el.attrib.get("{http://schemas.openxmlformats.org/wordprocessingml/2006/main}type") != "page":
                buf.append(" ")
                return
            for child in el:
                walk_par_content(child, buf, par_ord)

        def walk_body(el):
            loc = _local(el.tag)
            if loc in SKIP_SUBTREES:
                return
            if loc == "p":
                p_ord = len(par_texts)
                buf = []
                for child in el:
                    walk_par_content(child, buf, p_ord)
                par_texts.append("".join(buf))
                return
            for child in el:
                walk_body(child)

        walk_body(body_el)
        info["par_count"] = len(par_texts)

        for idx, (p_ord, coff) in enumerate(raw_markers, start=1):
            # Gather next ~12 tokens starting at (p_ord, coff) across following paragraphs
            chunks = [par_texts[p_ord][coff:]]
            p_scan = p_ord + 1
            while len(_norm_tokens(" ".join(chunks))) < 12 and p_scan < len(par_texts):
                chunks.append(par_texts[p_scan])
                p_scan += 1
            after_toks = _norm_tokens(" ".join(chunks))[:10]
            info["markers"].append({
                "index": idx,
                "expected_page": idx + 1,
                "par_ord": p_ord,
                "char_offset": coff,
                "_after_tokens": after_toks,
            })

    return info


def _dump_from_pdf(pdf_path):
    r = subprocess.run(["pdftotext", "-bbox-layout", pdf_path, "-"], capture_output=True, text=True, check=True)
    # Parse from string using ElementTree via temporary in-memory helper
    root = ET.fromstring(r.stdout)
    pages = []
    pnum = 0
    for el in root.iter():
        if _local(el.tag) != "page":
            continue
        pnum += 1
        lines = []
        for sub in el.iter():
            if _local(sub.tag) != "line":
                continue
            words = []
            for w in sub:
                if _local(w.tag) == "word" and (w.text or "").strip():
                    words.append({"text": w.text.strip()})
            if words:
                lines.append({"words": words})
        pages.append({"page": pnum, "lines": lines})
    return {"pages": pages}


def _find_subseq(haystack, needle):
    if not needle:
        return -1
    n = len(needle)
    for i in range(len(haystack) - n + 1):
        if haystack[i:i + n] == needle:
            return i
    return -1


def score_against_markers(marker_info, cand_dump):
    """Score a candidate layout dump (or LO PDF dump) against Word's markers."""
    cand_pages = cand_dump.get("pages", [])
    n_cand = len(cand_pages)
    app_pages = marker_info.get("app_pages")
    pages_exact = (n_cand == app_pages) if app_pages is not None else None
    pages_delta = (n_cand - app_pages) if app_pages is not None else None

    # Pre-tokenize each candidate page
    page_toks = []
    for pg in cand_pages:
        toks = []
        for ln in pg.get("lines", []):
            for w in ln.get("words", []):
                toks.extend(_norm_tokens(w.get("text", "")))
        page_toks.append(toks)

    markers = marker_info.get("markers", [])
    matched_top = 0
    matched_same_page = 0
    per_marker = []

    for m in markers:
        exp_p = m["expected_page"]  # 1-based
        needle_full = m.get("_after_tokens", [])
        # Use 5-token probe (or shorter if end of doc)
        probe = needle_full[:5] if len(needle_full) >= 3 else needle_full
        found_page = None
        found_offset = None

        if probe:
            # Prefer expected page first, then nearest pages
            order = []
            if 1 <= exp_p <= n_cand:
                order.append(exp_p)
            for dist in range(1, n_cand + 1):
                if exp_p - dist >= 1:
                    order.append(exp_p - dist)
                if exp_p + dist <= n_cand:
                    order.append(exp_p + dist)
            for p1 in order:
                pos = _find_subseq(page_toks[p1 - 1], probe)
                if pos >= 0:
                    found_page = p1
                    found_offset = pos
                    break
            # Fallback to 3-token probe if 5-token missed due to hyphenation/punctuation
            if found_page is None and len(probe) > 3:
                probe3 = probe[:3]
                for p1 in order:
                    pos = _find_subseq(page_toks[p1 - 1], probe3)
                    if pos >= 0:
                        found_page = p1
                        found_offset = pos
                        break

        same_page = (found_page == exp_p)
        # Allow up to 25 tokens at page top to tolerate running headers
        at_top = (same_page and found_offset is not None and found_offset <= 25)
        if same_page:
            matched_same_page += 1
        if at_top:
            matched_top += 1

        per_marker.append({
            "index": m["index"],
            "par_ord": m["par_ord"],
            "char_offset": m["char_offset"],
            "expected_page": exp_p,
            "actual_page": found_page,
            "page_delta": (found_page - exp_p) if found_page is not None else None,
            "token_offset_on_page": found_offset,
            "same_page": same_page,
            "top_of_page": at_top,
        })

    n_m = len(markers)
    return {
        "word_app_pages": app_pages,
        "cand_pages": n_cand,
        "pages_exact": pages_exact,
        "pages_delta": pages_delta,
        "marker_count": n_m,
        "markers_same_page": matched_same_page,
        "markers_top_of_page": matched_top,
        "same_page_rate": round(matched_same_page / n_m, 4) if n_m > 0 else None,
        "top_of_page_rate": round(matched_top / n_m, 4) if n_m > 0 else None,
        "per_marker": per_marker,
    }


def _public_marker_info(info, label):
    return {
        "label": label,
        "application": info["application"],
        "is_word_saved": info["is_word_saved"],
        "app_pages": info["app_pages"],
        "par_count": info["par_count"],
        "last_rendered_page_breaks": len(info["markers"]),
        "markers": [
            {"index": m["index"], "par_ord": m["par_ord"], "char_offset": m["char_offset"]}
            for m in info["markers"]
        ],
        "error": info["error"],
    }


def main(argv=None):
    ap = argparse.ArgumentParser(description="Extract and score Word ground-truth pagination markers")
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_ext = sub.add_parser("extract", help="Extract markers from a single .docx")
    p_ext.add_argument("docx")
    p_ext.add_argument("--anonymize", action="store_true")
    p_ext.add_argument("--json", dest="json_out")

    p_sc = sub.add_parser("score", help="Score a LibreOffice PDF and/or CMeDit dump against Word markers")
    p_sc.add_argument("docx")
    p_sc.add_argument("--pdf", help="LibreOffice-rendered PDF path")
    p_sc.add_argument("--dump", help="CMeDit layout dump JSON path")
    p_sc.add_argument("--anonymize", action="store_true")
    p_sc.add_argument("--json", dest="json_out")

    p_inv = sub.add_parser("inventory", help="Inspect multiple .docx files and optionally score with LibreOffice")
    p_inv.add_argument("files", nargs="+")
    p_inv.add_argument("--run-lo", dest="lo_out", help="Convert Word-saved files via soffice into OUTDIR and score")
    p_inv.add_argument("--anonymize", action="store_true")
    p_inv.add_argument("--json", dest="json_out")

    args = ap.parse_args(argv)

    if args.cmd == "extract":
        label = "doc1" if args.anonymize else args.docx
        info = extract_word_markers(args.docx)
        pub = _public_marker_info(info, label)
        print(
            f"{label}: app={pub['application']!r} word={pub['is_word_saved']} "
            f"app_pages={pub['app_pages']} pars={pub['par_count']} "
            f"lastRenderedPageBreaks={pub['last_rendered_page_breaks']}"
        )
        if args.json_out:
            with open(args.json_out, "w", encoding="utf-8") as fh:
                json.dump(pub, fh, indent=2)
        return 0

    if args.cmd == "score":
        label = "doc1" if args.anonymize else args.docx
        info = extract_word_markers(args.docx)
        out = {"doc": _public_marker_info(info, label)}
        if args.pdf:
            lo_dump = _dump_from_pdf(args.pdf)
            out["libreoffice"] = score_against_markers(info, lo_dump)
            lo = out["libreoffice"]
            print(
                f"{label} [LO]: pages={lo['cand_pages']}/{lo['word_app_pages']} (exact={lo['pages_exact']}) "
                f"markers={lo['markers_top_of_page']}/{lo['marker_count']} top, "
                f"{lo['markers_same_page']}/{lo['marker_count']} same-page"
            )
        if args.dump:
            with open(args.dump, "r", encoding="utf-8") as fh:
                cm_dump = json.load(fh)
            out["cmedit"] = score_against_markers(info, cm_dump)
            cm = out["cmedit"]
            print(
                f"{label} [CMeDit]: pages={cm['cand_pages']}/{cm['word_app_pages']} (exact={cm['pages_exact']}) "
                f"markers={cm['markers_top_of_page']}/{cm['marker_count']} top, "
                f"{cm['markers_same_page']}/{cm['marker_count']} same-page"
            )
        if args.json_out:
            with open(args.json_out, "w", encoding="utf-8") as fh:
                json.dump(out, fh, indent=2)
        return 0

    if args.cmd == "inventory":
        cache_base = os.environ.get("CMEDIT_P43_CACHE", os.path.expanduser("~/.cache/cmedit-work/p43"))
        lo_profile = os.environ.get("LO_PROFILE", os.path.join(cache_base, "lo-profile"))
        tmp_dir = os.environ.get("TMPDIR", os.path.join(cache_base, "tmp"))
        os.makedirs(tmp_dir, exist_ok=True)
        env = os.environ.copy()
        env["TMPDIR"] = tmp_dir

        records = []
        lo_queue = []
        for idx, fp in enumerate(args.files, start=1):
            label = f"doc{idx}" if args.anonymize else fp
            info = extract_word_markers(fp)
            rec = {"doc": _public_marker_info(info, label), "_path": fp, "_info": info}
            records.append(rec)
            if args.lo_out and info["is_word_saved"] and info["error"] is None:
                lo_queue.append((idx, fp, rec))

        if args.lo_out and lo_queue:
            os.makedirs(args.lo_out, exist_ok=True)
            os.makedirs(lo_profile, exist_ok=True)
            # Copy/convert using anonymized staging names if --anonymize? No, convert directly to PDFs in cache dir.
            for idx, fp, rec in lo_queue:
                out_sub = os.path.join(args.lo_out, f"doc{idx}")
                os.makedirs(out_sub, exist_ok=True)
                subprocess.run(
                    [
                        "soffice", f"-env:UserInstallation=file://{lo_profile}",
                        "--headless", "--convert-to", "pdf", "--outdir", out_sub, fp,
                    ],
                    env=env,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    check=False,
                )
                pdfs = [os.path.join(out_sub, f) for f in os.listdir(out_sub) if f.endswith(".pdf")]
                if pdfs:
                    lo_dump = _dump_from_pdf(pdfs[0])
                    rec["libreoffice"] = score_against_markers(rec["_info"], lo_dump)

        print(f"{'Label':<10s} {'Word?':<6s} {'Application':<28s} {'AppPg':>5s} {'LRPB':>5s} {'LO_Pg':>5s} {'PgEq':>5s} {'BrkTop':>8s} {'BrkPg':>8s}")
        print("-" * 92)
        word_count = 0
        with_lrpb = 0
        lo_pg_exact = 0
        lo_pg_total = 0
        lo_brk_top = 0
        lo_brk_same = 0
        lo_brk_total = 0
        for rec in records:
            d = rec["doc"]
            if d["is_word_saved"]:
                word_count += 1
            if d["last_rendered_page_breaks"] > 0:
                with_lrpb += 1
            lo = rec.get("libreoffice")
            lo_pg = str(lo["cand_pages"]) if lo else "-"
            pg_eq = ("YES" if lo["pages_exact"] else "NO") if (lo and lo["pages_exact"] is not None) else "-"
            btop = f"{lo['markers_top_of_page']}/{lo['marker_count']}" if lo else "-"
            bsame = f"{lo['markers_same_page']}/{lo['marker_count']}" if lo else "-"
            if lo:
                if lo["pages_exact"] is not None:
                    lo_pg_total += 1
                    if lo["pages_exact"]:
                        lo_pg_exact += 1
                lo_brk_total += lo["marker_count"]
                lo_brk_top += lo["markers_top_of_page"]
                lo_brk_same += lo["markers_same_page"]
            app_s = (d["application"] or "(none)")[:28]
            apg = str(d["app_pages"]) if d["app_pages"] is not None else "-"
            print(
                f"{d['label']:<10s} {'yes' if d['is_word_saved'] else 'no':<6s} {app_s:<28s} "
                f"{apg:>5s} {d['last_rendered_page_breaks']:>5d} {lo_pg:>5s} {pg_eq:>5s} {btop:>8s} {bsame:>8s}"
            )
        print("-" * 92)
        print(
            f"Summary: total={len(records)}, word_saved={word_count}, with_lastRenderedPageBreak={with_lrpb}"
            + (
                f", LO_pages_exact={lo_pg_exact}/{lo_pg_total}, "
                f"LO_breaks_top={lo_brk_top}/{lo_brk_total}, LO_breaks_same_page={lo_brk_same}/{lo_brk_total}"
                if args.lo_out else ""
            )
        )
        if args.json_out:
            os.makedirs(os.path.dirname(os.path.abspath(args.json_out)), exist_ok=True)
            pub_recs = []
            for rec in records:
                item = {"doc": rec["doc"]}
                if "libreoffice" in rec:
                    item["libreoffice"] = rec["libreoffice"]
                pub_recs.append(item)
            with open(args.json_out, "w", encoding="utf-8") as fh:
                json.dump(
                    {
                        "schema": 1,
                        "total_files": len(records),
                        "word_saved_count": word_count,
                        "with_last_rendered_page_break": with_lrpb,
                        "lo_pages_exact": lo_pg_exact,
                        "lo_pages_compared": lo_pg_total,
                        "lo_breaks_top": lo_brk_top,
                        "lo_breaks_same_page": lo_brk_same,
                        "lo_breaks_total": lo_brk_total,
                        "records": pub_recs,
                    },
                    fh,
                    indent=2,
                )
        return 0
    return 0


if __name__ == "__main__":
    sys.exit(main())
