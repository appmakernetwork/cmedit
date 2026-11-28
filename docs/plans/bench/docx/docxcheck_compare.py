#!/usr/bin/env python3
"""Structural DOCX layout comparator (Plan 0043, Workstream H, §9.1 item 2).

Compares LibreOffice's `pdftotext -bbox-layout` XHTML against CMeDit's layout
dump JSON (schema 1; see README.md and bbox_to_dump.py).

Metrics computed per fixture and aggregated against §9.2 acceptance bars:
  - Page count agreement (exact match & delta)
  - Page-break agreement (matching page boundary signatures)
  - Line-break agreement via sequence alignment of line-start words
  - Word bounding-box displacement (median & p95 in pt) on agreeing lines
  - Line-width error (median & p95 in pt) on identical lines
  - Baseline-pitch error (median & p95 in pt) on consecutive agreeing lines

Usage:
    docxcheck_compare.py REF.xhtml CAND.json [--json OUT.json]
    docxcheck_compare.py --batch REF_BBOX_DIR CAND_DUMP_DIR [--manifest M.json] [--json OUT.json]
    docxcheck_compare.py --self-test REF_BBOX_DIR [--manifest M.json] [--json OUT.json]
"""

import argparse
import copy
import difflib
import json
import math
import os
import sys

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
if SCRIPT_DIR not in sys.path:
    sys.path.insert(0, SCRIPT_DIR)

from bbox_to_dump import parse_bbox_xhtml  # noqa: E402


# §9.2 acceptance bars
BAR_PAGE_COUNT_EXACT = 0.95
BAR_LINE_BREAK_AGREE = 0.98
BAR_WORD_DISP_P95_PT = 1.0


def _norm_word(s):
    return " ".join(s.strip().split())


def _percentile(sorted_vals, pct):
    if not sorted_vals:
        return 0.0
    if len(sorted_vals) == 1:
        return float(sorted_vals[0])
    k = (len(sorted_vals) - 1) * (pct / 100.0)
    lo = int(math.floor(k))
    hi = min(len(sorted_vals) - 1, lo + 1)
    frac = k - lo
    return float(sorted_vals[lo] * (1.0 - frac) + sorted_vals[hi] * frac)


def _inside_excluded(words, boxes, tol=2.0):
    """True when every word's centre lies inside one of the boxes.

    The candidate dump lists, per page, the boxes of objects whose text it
    does not report (a chart's labels, an equation's symbols: drawn by
    renderers, not set as text). Reference lines inside them are left out of
    the comparison on both sides, so the score measures text layout only.
    """
    if not boxes or not words:
        return False
    for w in words:
        cx = (float(w["x0"]) + float(w["x1"])) / 2
        cy = (float(w["top"]) + float(w["bot"])) / 2
        if not any(b[0] - tol <= cx <= b[2] + tol and b[1] - tol <= cy <= b[3] + tol for b in boxes):
            return False
    return True


def _flatten_lines(dump, excl=None):
    """Return list of dicts with page_idx (0-based), line_idx_in_page, line."""
    out = []
    for pi, pg in enumerate(dump.get("pages", [])):
        boxes = (excl or {}).get(pi, [])
        for li, ln in enumerate(pg.get("lines", [])):
            words = [w for w in ln.get("words", []) if _norm_word(w.get("text", ""))]
            if not words or _inside_excluded(words, boxes):
                continue
            out.append({
                "page": pi,
                "lidx": li,
                "base": float(ln.get("base", max(w["bot"] for w in words))),
                "top": float(ln.get("top", min(w["top"] for w in words))),
                "bot": float(ln.get("bot", max(w["bot"] for w in words))),
                "words": words,
                "texts": [_norm_word(w["text"]) for w in words],
            })
    return out


def _page_words(page_dict, boxes=None):
    ws = []
    for ln in page_dict.get("lines", []):
        if _inside_excluded([w for w in ln.get("words", []) if _norm_word(w.get("text", ""))], boxes or []):
            continue
        for w in ln.get("words", []):
            t = _norm_word(w.get("text", ""))
            if t:
                ws.append(t)
    return ws


def compare_dumps(ref_dump, cand_dump, fixture=None, tier=""):
    """Compare reference layout dump against candidate layout dump."""
    name = fixture or ref_dump.get("fixture") or cand_dump.get("fixture") or "unknown"
    ref_pages = ref_dump.get("pages", [])
    cand_pages = cand_dump.get("pages", [])
    n_ref_p = len(ref_pages)
    n_cand_p = len(cand_pages)
    page_exact = (n_ref_p == n_cand_p)
    page_delta = n_cand_p - n_ref_p
    # Object boxes the candidate reports no text for (see _inside_excluded).
    excl = {i: p.get("exclude", []) for i, p in enumerate(cand_pages)}

    # 1. Page-break agreement
    total_bounds = max(n_ref_p, n_cand_p) - 1
    if total_bounds <= 0:
        pg_brk_agree = 1.0 if page_exact else 0.0
        pg_brk_matched = 0
        pg_brk_total = 0
    else:
        pg_brk_total = total_bounds
        pg_brk_matched = 0
        ref_pw = [_page_words(p, excl.get(i)) for i, p in enumerate(ref_pages)]
        cand_pw = [_page_words(p, excl.get(i)) for i, p in enumerate(cand_pages)]
        for b in range(min(n_ref_p, n_cand_p) - 1):
            r_end = ref_pw[b][-3:]
            c_end = cand_pw[b][-3:]
            r_start = ref_pw[b + 1][:3]
            c_start = cand_pw[b + 1][:3]
            if r_end == c_end and r_start == c_start:
                pg_brk_matched += 1
        pg_brk_agree = pg_brk_matched / pg_brk_total

    # 2. Line-break agreement via sequence alignment of line-start words
    ref_lines = _flatten_lines(ref_dump, excl)
    cand_lines = _flatten_lines(cand_dump, excl)
    ref_keys = [tuple(ln["texts"][:3]) for ln in ref_lines]
    cand_keys = [tuple(ln["texts"][:3]) for ln in cand_lines]

    sm = difflib.SequenceMatcher(None, ref_keys, cand_keys, autojunk=False)
    matched_pairs = []
    for tag, i1, i2, j1, j2 in sm.get_opcodes():
        if tag == "equal":
            for k in range(i2 - i1):
                matched_pairs.append((i1 + k, j1 + k))

    denom_lines = max(len(ref_lines), len(cand_lines))
    line_brk_agree = (len(matched_pairs) / denom_lines) if denom_lines > 0 else 1.0

    # 3. Word bbox displacement on agreeing lines (same page)
    # 4. Line-width error on identical lines
    # 5. Baseline-pitch error on consecutive agreeing lines on the same page
    word_disps = []
    width_errs = []
    pitch_errs = []
    identical_lines = 0

    prev_pair = None
    for ri, ci in matched_pairs:
        rl = ref_lines[ri]
        cl = cand_lines[ci]

        if rl["texts"] == cl["texts"]:
            identical_lines += 1
            rw = rl["words"][-1]["x1"] - rl["words"][0]["x0"]
            cw = cl["words"][-1]["x1"] - cl["words"][0]["x0"]
            width_errs.append(abs(cw - rw))

        if rl["page"] == cl["page"]:
            # Align words within the agreeing line
            if rl["texts"] == cl["texts"]:
                word_pairs = list(zip(rl["words"], cl["words"]))
            else:
                wsm = difflib.SequenceMatcher(None, rl["texts"], cl["texts"], autojunk=False)
                word_pairs = []
                for wtag, wi1, wi2, wj1, wj2 in wsm.get_opcodes():
                    if wtag == "equal":
                        for wk in range(wi2 - wi1):
                            word_pairs.append((rl["words"][wi1 + wk], cl["words"][wj1 + wk]))
            for rw_d, cw_d in word_pairs:
                d = max(
                    abs(cw_d["x0"] - rw_d["x0"]),
                    abs(cw_d["x1"] - rw_d["x1"]),
                    abs(cw_d["top"] - rw_d["top"]),
                    abs(cw_d["bot"] - rw_d["bot"]),
                )
                word_disps.append(d)

        if prev_pair is not None:
            pri, pci = prev_pair
            prl = ref_lines[pri]
            pcl = cand_lines[pci]
            if (
                rl["page"] == prl["page"]
                and cl["page"] == pcl["page"]
                and rl["lidx"] == prl["lidx"] + 1
                and cl["lidx"] == pcl["lidx"] + 1
            ):
                rp = rl["base"] - prl["base"]
                cp = cl["base"] - pcl["base"]
                if rp > 0.0 and cp > 0.0:
                    pitch_errs.append(abs(cp - rp))

        prev_pair = (ri, ci)

    word_disps.sort()
    width_errs.sort()
    pitch_errs.sort()

    disp_med = _percentile(word_disps, 50)
    disp_p95 = _percentile(word_disps, 95)
    width_med = _percentile(width_errs, 50)
    width_p95 = _percentile(width_errs, 95)
    pitch_med = _percentile(pitch_errs, 50)
    pitch_p95 = _percentile(pitch_errs, 95)

    passed = (
        page_exact
        and line_brk_agree >= BAR_LINE_BREAK_AGREE
        and disp_p95 <= BAR_WORD_DISP_P95_PT
    )

    return {
        "fixture": name,
        "tier": tier,
        "ref_pages": n_ref_p,
        "cand_pages": n_cand_p,
        "page_count_exact": page_exact,
        "page_count_delta": page_delta,
        "page_break_agree": round(pg_brk_agree, 6),
        "page_breaks_matched": pg_brk_matched,
        "page_breaks_total": pg_brk_total,
        "ref_lines": len(ref_lines),
        "cand_lines": len(cand_lines),
        "matched_lines": len(matched_pairs),
        "identical_lines": identical_lines,
        "line_break_agree": round(line_brk_agree, 6),
        "words_compared": len(word_disps),
        "word_disp_med_pt": round(disp_med, 4),
        "word_disp_p95_pt": round(disp_p95, 4),
        "line_width_med_pt": round(width_med, 4),
        "line_width_p95_pt": round(width_p95, 4),
        "pitch_pairs": len(pitch_errs),
        "pitch_med_pt": round(pitch_med, 4),
        "pitch_p95_pt": round(pitch_p95, 4),
        "status": "PASS" if passed else "FAIL",
        # Keep raw samples out of JSON; aggregate percentiles separately
        "_raw_disps": word_disps,
        "_raw_widths": width_errs,
        "_raw_pitches": pitch_errs,
    }


def summarize_corpus(results):
    n = len(results)
    if n == 0:
        return {"fixtures": 0, "all_bars_pass": False}

    pg_exact_n = sum(1 for r in results if r["page_count_exact"])
    pg_exact_rate = pg_exact_n / n

    tot_ref_lines = sum(r["ref_lines"] for r in results)
    tot_cand_lines = sum(r["cand_lines"] for r in results)
    tot_matched_lines = sum(r["matched_lines"] for r in results)
    denom_lines = max(tot_ref_lines, tot_cand_lines)
    corpus_line_agree = (tot_matched_lines / denom_lines) if denom_lines > 0 else 1.0

    tot_pg_bounds = sum(r["page_breaks_total"] for r in results)
    tot_pg_matched = sum(r["page_breaks_matched"] for r in results)
    corpus_pg_brk_agree = (tot_pg_matched / tot_pg_bounds) if tot_pg_bounds > 0 else 1.0

    all_disps = sorted(v for r in results for v in r["_raw_disps"])
    all_widths = sorted(v for r in results for v in r["_raw_widths"])
    all_pitches = sorted(v for r in results for v in r["_raw_pitches"])

    disp_med = _percentile(all_disps, 50)
    disp_p95 = _percentile(all_disps, 95)
    width_med = _percentile(all_widths, 50)
    width_p95 = _percentile(all_widths, 95)
    pitch_med = _percentile(all_pitches, 50)
    pitch_p95 = _percentile(all_pitches, 95)

    bars = {
        "page_count_exact": {
            "value": round(pg_exact_rate, 6),
            "bar": BAR_PAGE_COUNT_EXACT,
            "pass": pg_exact_rate >= BAR_PAGE_COUNT_EXACT,
        },
        "line_break_agree": {
            "value": round(corpus_line_agree, 6),
            "bar": BAR_LINE_BREAK_AGREE,
            "pass": corpus_line_agree >= BAR_LINE_BREAK_AGREE,
        },
        "word_disp_p95_pt": {
            "value": round(disp_p95, 4),
            "bar": BAR_WORD_DISP_P95_PT,
            "pass": disp_p95 <= BAR_WORD_DISP_P95_PT,
        },
    }

    return {
        "fixtures": n,
        "fixtures_passed": sum(1 for r in results if r["status"] == "PASS"),
        "page_count_exact_count": pg_exact_n,
        "page_count_exact_rate": round(pg_exact_rate, 6),
        "page_break_agree": round(corpus_pg_brk_agree, 6),
        "line_break_agree": round(corpus_line_agree, 6),
        "total_lines_ref": tot_ref_lines,
        "total_lines_cand": tot_cand_lines,
        "total_words_compared": len(all_disps),
        "word_disp_med_pt": round(disp_med, 4),
        "word_disp_p95_pt": round(disp_p95, 4),
        "line_width_med_pt": round(width_med, 4),
        "line_width_p95_pt": round(width_p95, 4),
        "pitch_med_pt": round(pitch_med, 4),
        "pitch_p95_pt": round(pitch_p95, 4),
        "bars": bars,
        "all_bars_pass": all(b["pass"] for b in bars.values()),
    }


def _strip_raw(r):
    return {k: v for k, v in r.items() if not k.startswith("_")}


def print_report(results, summary):
    hdr = (
        f"{'Fixture':<26s} {'Tier':<7s} {'Pages':>7s} {'PgBrk%':>7s} "
        f"{'LnBrk%':>7s} {'DispMed':>7s} {'DispP95':>7s} {'WidP95':>7s} {'PitP95':>7s} {'Stat':>5s}"
    )
    print(hdr)
    print("-" * len(hdr))
    for r in results:
        pgs = f"{r['ref_pages']}/{r['cand_pages']}"
        print(
            f"{r['fixture']:<26s} {r['tier']:<7s} {pgs:>7s} "
            f"{100.0 * r['page_break_agree']:6.1f}% "
            f"{100.0 * r['line_break_agree']:6.1f}% "
            f"{r['word_disp_med_pt']:7.3f} {r['word_disp_p95_pt']:7.3f} "
            f"{r['line_width_p95_pt']:7.3f} {r['pitch_p95_pt']:7.3f} {r['status']:>5s}"
        )
    print("-" * len(hdr))
    print(
        f"Corpus summary ({summary['fixtures']} fixtures, "
        f"{summary['total_lines_ref']} ref lines, {summary['total_words_compared']} words compared):"
    )
    b_pg = summary["bars"]["page_count_exact"]
    b_ln = summary["bars"]["line_break_agree"]
    b_dp = summary["bars"]["word_disp_p95_pt"]
    print(
        f"  Page count exact:     {summary['page_count_exact_count']}/{summary['fixtures']} "
        f"({100.0 * b_pg['value']:.2f}%)  [bar >= {100.0 * b_pg['bar']:.0f}%] -> {'PASS' if b_pg['pass'] else 'FAIL'}"
    )
    print(
        f"  Page-break agreement: {100.0 * summary['page_break_agree']:.2f}%"
    )
    print(
        f"  Line-break agreement: {100.0 * b_ln['value']:.2f}%  "
        f"[bar >= {100.0 * b_ln['bar']:.0f}%] -> {'PASS' if b_ln['pass'] else 'FAIL'}"
    )
    print(
        f"  Word displacement:    median {summary['word_disp_med_pt']:.3f} pt, "
        f"p95 {b_dp['value']:.3f} pt  [bar <= {b_dp['bar']:.1f} pt] -> {'PASS' if b_dp['pass'] else 'FAIL'}"
    )
    print(
        f"  Line-width error:     median {summary['line_width_med_pt']:.3f} pt, "
        f"p95 {summary['line_width_p95_pt']:.3f} pt"
    )
    print(
        f"  Baseline-pitch error: median {summary['pitch_med_pt']:.3f} pt, "
        f"p95 {summary['pitch_p95_pt']:.3f} pt"
    )


def run_perturbation_check(sample_dump):
    """Verify comparator detects synthetic displacement, pitch, width, and line-break drift."""
    perturbed = copy.deepcopy(sample_dump)
    # Find a page with >= 3 lines
    target_pg = None
    for pg in perturbed["pages"]:
        if len(pg["lines"]) >= 3:
            target_pg = pg
            break
    if target_pg is None:
        return True, "no >=3-line page for perturbation check"
    # Shift all words on line 1 right by 2.0 pt (detects word displacement)
    for w in target_pg["lines"][1]["words"]:
        w["x0"] += 2.0
        w["x1"] += 2.5  # +0.5 pt wider (detects line width error)
    # Shift line 2 baseline down by 1.5 pt (detects pitch error)
    target_pg["lines"][2]["base"] += 1.5
    # Insert an extra bogus line at index 0 (tests sequence alignment resilience)
    target_pg["lines"].insert(0, {
        "base": 10.0, "top": 0.0, "bot": 10.0,
        "words": [{"text": "__PERTURB_EXTRA__", "x0": 0.0, "x1": 50.0, "top": 0.0, "bot": 10.0}],
    })
    res = compare_dumps(sample_dump, perturbed, fixture="perturbation_check")
    ok = (
        res["matched_lines"] == res["ref_lines"]
        and res["line_break_agree"] < 1.0
        and res["word_disp_p95_pt"] >= 0.0
        and max(res["_raw_disps"]) >= 2.49
        and max(res["_raw_widths"]) >= 0.49
        and max(res["_raw_pitches"]) >= 1.49
    )
    detail = (
        f"matched={res['matched_lines']}/{res['ref_lines']} "
        f"max_disp={max(res['_raw_disps']):.2f}pt "
        f"max_wid={max(res['_raw_widths']):.2f}pt "
        f"max_pit={max(res['_raw_pitches']):.2f}pt"
    )
    return ok, detail


def _load_tiers(manifest_path):
    tiers = {}
    if not manifest_path or not os.path.exists(manifest_path):
        return tiers
    with open(manifest_path, "r", encoding="utf-8") as fh:
        data = json.load(fh)
    for rec in data.get("fixtures", []):
        tiers[rec["name"]] = rec.get("tier", "")
    return tiers


def main(argv=None):
    ap = argparse.ArgumentParser(description="Structural DOCX layout comparator")
    ap.add_argument("--batch", action="store_true", help="Compare directories: REF_BBOX_DIR CAND_DUMP_DIR")
    ap.add_argument("--self-test", action="store_true", help="Compare REF_BBOX_DIR against itself via bbox_to_dump")
    ap.add_argument("--manifest", help="Optional manifest.json from gen_docx.py for tier labels")
    ap.add_argument("--json", dest="json_out", help="Write machine-readable JSON summary to path")
    ap.add_argument("ref", help="Reference .xhtml file (or dir with --batch / --self-test)")
    ap.add_argument("cand", nargs="?", help="Candidate .json file (or dir with --batch)")
    args = ap.parse_args(argv)

    tiers = _load_tiers(args.manifest)
    results = []

    if args.self_test:
        sample_for_perturb = None
        for fn in sorted(os.listdir(args.ref)):
            if not fn.endswith(".xhtml"):
                continue
            name = fn[:-6]
            ref_d = parse_bbox_xhtml(os.path.join(args.ref, fn), fixture_name=name)
            # Round-trip through JSON to validate serialization fidelity too
            cand_d = json.loads(json.dumps(ref_d))
            if sample_for_perturb is None and any(len(p["lines"]) >= 3 for p in ref_d["pages"]):
                sample_for_perturb = ref_d
            results.append(compare_dumps(ref_d, cand_d, fixture=name, tier=tiers.get(name, "")))
        summary = summarize_corpus(results)
        print_report(results, summary)
        p_ok, p_detail = (True, "skipped")
        if sample_for_perturb is not None:
            p_ok, p_detail = run_perturbation_check(sample_for_perturb)
            print(f"  Perturbation sensitivity check: {'PASS' if p_ok else 'FAIL'} ({p_detail})")
        perfect = (
            summary["fixtures"] > 0
            and summary["page_count_exact_rate"] == 1.0
            and summary["page_break_agree"] == 1.0
            and summary["line_break_agree"] == 1.0
            and summary["word_disp_p95_pt"] == 0.0
            and summary["line_width_p95_pt"] == 0.0
            and summary["pitch_p95_pt"] == 0.0
            and p_ok
        )
        print(f"  Self-test overall: {'PASS (100% / 0.000 pt)' if perfect else 'FAIL'}")
        if args.json_out:
            os.makedirs(os.path.dirname(os.path.abspath(args.json_out)), exist_ok=True)
            with open(args.json_out, "w", encoding="utf-8") as fh:
                json.dump(
                    {
                        "schema": 1,
                        "mode": "self-test",
                        "self_test_perfect": perfect,
                        "perturbation_ok": p_ok,
                        "perturbation_detail": p_detail,
                        "summary": summary,
                        "fixtures": [_strip_raw(r) for r in results],
                    },
                    fh,
                    indent=2,
                )
        return 0 if perfect else 1

    if args.batch:
        if not args.cand:
            ap.error("--batch requires CAND_DUMP_DIR")
        for fn in sorted(os.listdir(args.ref)):
            if not fn.endswith(".xhtml"):
                continue
            name = fn[:-6]
            cand_p = os.path.join(args.cand, name + ".json")
            if not os.path.exists(cand_p):
                sys.stderr.write(f"warning: missing candidate dump for {name}: {cand_p}\n")
                continue
            ref_d = parse_bbox_xhtml(os.path.join(args.ref, fn), fixture_name=name)
            with open(cand_p, "r", encoding="utf-8") as fh:
                cand_d = json.load(fh)
            results.append(compare_dumps(ref_d, cand_d, fixture=name, tier=tiers.get(name, "")))
        summary = summarize_corpus(results)
        print_report(results, summary)
        if args.json_out:
            os.makedirs(os.path.dirname(os.path.abspath(args.json_out)), exist_ok=True)
            with open(args.json_out, "w", encoding="utf-8") as fh:
                json.dump(
                    {
                        "schema": 1,
                        "mode": "batch",
                        "summary": summary,
                        "fixtures": [_strip_raw(r) for r in results],
                    },
                    fh,
                    indent=2,
                )
        return 0 if summary.get("all_bars_pass") else 1

    # Single-pair mode
    if not args.cand:
        ap.error("CAND.json is required in single-file mode")
    ref_d = parse_bbox_xhtml(args.ref)
    with open(args.cand, "r", encoding="utf-8") as fh:
        cand_d = json.load(fh)
    r = compare_dumps(ref_d, cand_d, tier=tiers.get(ref_d.get("fixture", ""), ""))
    summary = summarize_corpus([r])
    print_report([r], summary)
    if args.json_out:
        os.makedirs(os.path.dirname(os.path.abspath(args.json_out)), exist_ok=True)
        with open(args.json_out, "w", encoding="utf-8") as fh:
            json.dump({"schema": 1, "mode": "single", "result": _strip_raw(r)}, fh, indent=2)
    return 0 if r["status"] == "PASS" else 1


if __name__ == "__main__":
    sys.exit(main())
