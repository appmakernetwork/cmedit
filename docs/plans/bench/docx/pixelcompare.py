#!/usr/bin/env python3
"""Secondary pixel comparator for DOCX page views (Plan 0043, Workstream H, §9.1 item 3).

Mirrors docs/plans/bench/pdfrendercompare.py in style and adds:
  - Direct AE percentage: % of pixels whose max RGB channel diff > 38 (out of 255,
    0034's pdfrendercheck 15% fuzz), evaluated against the §9.2 bar (median
    AE <= 4%). The bar was median <= 1.5% at > 2/255 until the noise floor was
    measured: our own PDF path drawing LibreOffice's PDFs scores 2.27% at 2/255,
    and a uniform 0.1 px glyph shift costs 5%, so that threshold measured
    sub-pixel phase, not layout (positions are the structural metric's job).
    `--ae-threshold 2` still reports the strict figure, informationally.
  - Normalized RMSE [0, 1].
  - 24 dpi ink-density comparison (MAE, RMSE, cosine similarity) for pages with
    line/page break drift.

Uses Pillow + NumPy when installed; degrades gracefully to ImageMagick (`magick`)
when PIL/numpy are unavailable.

Usage:
    pixelcompare.py REF.png CAND.png [--dpi 96] [--json OUT.json]
    pixelcompare.py --batch REF_PAGES_DIR CAND_PAGES_DIR [--dpi 96] [--tsv OUT.tsv] [--json OUT.json]
    pixelcompare.py --self-test REF_PAGES_DIR [--dpi 96] [--json OUT.json]
"""

import argparse
import json
import math
import os
import subprocess
import sys

try:
    import numpy as np
    from PIL import Image
    HAS_PIL_NUMPY = True
except ImportError:
    HAS_PIL_NUMPY = False

BAR_MEDIAN_AE_PCT = 4.0
AE_CHANNEL_THRESH = 38  # > 38 out of 255: 0034's 15% fuzz
INK_TARGET_DPI = 24.0


def _load_rgb_numpy(path):
    with Image.open(path) as im:
        if im.mode in ("RGBA", "LA") or (im.mode == "P" and "transparency" in im.info):
            rgba = im.convert("RGBA")
            bg = Image.new("RGBA", rgba.size, (255, 255, 255, 255))
            rgb = Image.alpha_composite(bg, rgba).convert("RGB")
        else:
            rgb = im.convert("RGB")
        return np.asarray(rgb, dtype=np.uint8)


def _downsample_ink_24dpi(arr_rgb, src_dpi):
    """Downsample RGB uint8 array to 24 dpi grayscale ink density in [0, 1]."""
    h, w, _ = arr_rgb.shape
    scale = max(1.0, float(src_dpi) / INK_TARGET_DPI)
    nh = max(1, int(round(h / scale)))
    nw = max(1, int(round(w / scale)))
    # BT.601 luminance -> ink density = 1 - lum/255
    im_gray = Image.fromarray(arr_rgb, mode="RGB").convert("L")
    im_small = im_gray.resize((nw, nh), resample=Image.Resampling.BOX)
    ink = 1.0 - (np.asarray(im_small, dtype=np.float64) / 255.0)
    return ink


def _compare_pil_numpy(ref_path, cand_path, src_dpi):
    a = _load_rgb_numpy(ref_path)
    b = _load_rgb_numpy(cand_path)
    ha, wa = a.shape[:2]
    hb, wb = b.shape[:2]
    h = min(ha, hb)
    w = min(wa, wb)
    size_mismatch = (abs(wa - wb) > 1 or abs(ha - hb) > 1)

    ca = a[:h, :w, :].astype(np.int16)
    cb = b[:h, :w, :].astype(np.int16)
    diff = np.abs(ca - cb)
    max_ch = diff.max(axis=2)
    ae_pixels = int(np.count_nonzero(max_ch > AE_CHANNEL_THRESH))
    total_pixels = int(h * w)
    ae_pct = (100.0 * ae_pixels / total_pixels) if total_pixels > 0 else 0.0
    rmse = float(np.sqrt(np.mean((diff.astype(np.float64) / 255.0) ** 2))) if total_pixels > 0 else 0.0

    ink_a = _downsample_ink_24dpi(a[:h, :w, :], src_dpi)
    ink_b = _downsample_ink_24dpi(b[:h, :w, :], src_dpi)
    ink_diff = ink_a - ink_b
    ink_mae = float(np.mean(np.abs(ink_diff)))
    ink_rmse = float(np.sqrt(np.mean(ink_diff ** 2)))
    na = float(np.linalg.norm(ink_a))
    nb = float(np.linalg.norm(ink_b))
    if na == 0.0 and nb == 0.0:
        ink_cos = 1.0
    elif na == 0.0 or nb == 0.0:
        ink_cos = 0.0
    else:
        ink_cos = float(np.sum(ink_a * ink_b) / (na * nb))

    return {
        "backend": "pil+numpy",
        "ref_size": [wa, ha],
        "cand_size": [wb, hb],
        "compared_size": [w, h],
        "size_mismatch": size_mismatch,
        "ae_pct": round(ae_pct, 4),
        "rmse": round(rmse, 6),
        "ink24_mae": round(ink_mae, 6),
        "ink24_rmse": round(ink_rmse, 6),
        "ink24_cosine": round(ink_cos, 6),
        "status": "size" if size_mismatch else ("ok" if ae_pct <= BAR_MEDIAN_AE_PCT else "diff"),
    }


def _magick(*args):
    r = subprocess.run(["magick"] + list(args), capture_output=True, text=True, timeout=120)
    return r.returncode, r.stdout + r.stderr


def _compare_magick_fallback(ref_path, cand_path, src_dpi):
    def size_of(p):
        _, out = _magick("identify", "-format", "%w %h", p)
        parts = out.split()
        return (int(parts[0]), int(parts[1])) if len(parts) >= 2 else None

    sr, sc = size_of(ref_path), size_of(cand_path)
    if not sr or not sc:
        return {"backend": "magick", "status": "noimage", "ae_pct": -1.0, "rmse": -1.0,
                "ink24_mae": -1.0, "ink24_rmse": -1.0, "ink24_cosine": 0.0}
    w, h = min(sr[0], sc[0]), min(sr[1], sc[1])
    size_mismatch = (abs(sr[0] - sc[0]) > 1 or abs(sr[1] - sc[1]) > 1)
    crop = f"{w}x{h}+0+0"
    a = ["(", ref_path, "-background", "white", "-alpha", "remove", "-alpha", "off", "-crop", crop, "+repage", ")"]
    b = ["(", cand_path, "-background", "white", "-alpha", "remove", "-alpha", "off", "-crop", crop, "+repage", ")"]
    _, rm = _magick("compare", "-metric", "RMSE", *a, *b, "null:")
    # N/255 as an ImageMagick fuzz percentage approximates max channel diff > N/255
    _, ae = _magick("compare", "-metric", "AE", "-fuzz", f"{100.0 * AE_CHANNEL_THRESH / 255:.3f}%", *a, *b, "null:")
    try:
        rmse = float(rm.split("(")[1].split(")")[0])
    except (IndexError, ValueError):
        rmse = -1.0
    try:
        ae_pct = 100.0 * float(ae.split()[0]) / max(1, w * h)
    except (IndexError, ValueError):
        ae_pct = -1.0

    # 24 dpi ink density RMSE via resized grayscale compare
    pct = max(1.0, 100.0 * INK_TARGET_DPI / float(src_dpi))
    a24 = ["(", ref_path, "-background", "white", "-alpha", "remove", "-alpha", "off",
           "-crop", crop, "+repage", "-colorspace", "Gray", "-filter", "Box", "-resize", f"{pct:.2f}%", ")"]
    b24 = ["(", cand_path, "-background", "white", "-alpha", "remove", "-alpha", "off",
           "-crop", crop, "+repage", "-colorspace", "Gray", "-filter", "Box", "-resize", f"{pct:.2f}%", ")"]
    _, rm24 = _magick("compare", "-metric", "RMSE", *a24, *b24, "null:")
    _, mae24 = _magick("compare", "-metric", "MAE", *a24, *b24, "null:")
    try:
        ink_rmse = float(rm24.split("(")[1].split(")")[0])
    except (IndexError, ValueError):
        ink_rmse = -1.0
    try:
        ink_mae = float(mae24.split("(")[1].split(")")[0])
    except (IndexError, ValueError):
        ink_mae = -1.0

    return {
        "backend": "magick",
        "ref_size": list(sr),
        "cand_size": list(sc),
        "compared_size": [w, h],
        "size_mismatch": size_mismatch,
        "ae_pct": round(ae_pct, 4),
        "rmse": round(rmse, 6),
        "ink24_mae": round(ink_mae, 6),
        "ink24_rmse": round(ink_rmse, 6),
        "ink24_cosine": -1.0,
        "status": "size" if size_mismatch else ("ok" if 0 <= ae_pct <= BAR_MEDIAN_AE_PCT else "diff"),
    }


def compare_pngs(ref_path, cand_path, src_dpi=96.0):
    if HAS_PIL_NUMPY:
        return _compare_pil_numpy(ref_path, cand_path, src_dpi)
    return _compare_magick_fallback(ref_path, cand_path, src_dpi)


def _percentile(sorted_vals, pct):
    if not sorted_vals:
        return 0.0
    k = (len(sorted_vals) - 1) * (pct / 100.0)
    lo = int(math.floor(k))
    hi = min(len(sorted_vals) - 1, lo + 1)
    return sorted_vals[lo] * (1.0 - (k - lo)) + sorted_vals[hi] * (k - lo)


def _discover_pages(pages_root):
    """Find (fixture, page_name, png_path) tuples under pages_root/<fixture>/page-*.png."""
    found = []
    for fix in sorted(os.listdir(pages_root)):
        fdir = os.path.join(pages_root, fix)
        if not os.path.isdir(fdir):
            continue
        for fn in sorted(os.listdir(fdir)):
            if fn.endswith(".png"):
                found.append((fix, fn, os.path.join(fdir, fn)))
    return found


def print_summary(rows, backend):
    aes = sorted(r["ae_pct"] for r in rows if r.get("ae_pct", -1) >= 0)
    inks = sorted(r["ink24_mae"] for r in rows if r.get("ink24_mae", -1) >= 0)
    n = len(aes)
    print(f"pixelcompare ({backend}): {n} pages compared (of {len(rows)} rows)")
    for lim in (0.5, 1.0, 1.5, 2.0, 3.0, 5.0, 10.0):
        cnt = sum(1 for x in aes if x <= lim)
        print(f"  AE <= {lim:4.1f}%: {cnt:4d} ({100.0 * cnt / max(1, n):5.1f}%)")
    med_ae = _percentile(aes, 50) if n else 0.0
    p90_ae = _percentile(aes, 90) if n else 0.0
    max_ae = aes[-1] if n else 0.0
    bar_ok = (n > 0 and med_ae <= BAR_MEDIAN_AE_PCT)
    print(
        f"  AE%: median {med_ae:.3f}%, p90 {p90_ae:.3f}%, max {max_ae:.3f}%  "
        f"[bar median <= {BAR_MEDIAN_AE_PCT:.1f}%] -> {'PASS' if bar_ok else 'FAIL'}"
    )
    if inks:
        print(
            f"  24dpi ink MAE: median {_percentile(inks, 50):.4f}, "
            f"p90 {_percentile(inks, 90):.4f}, max {inks[-1]:.4f}"
        )
    st = {}
    for r in rows:
        st[r["status"]] = st.get(r["status"], 0) + 1
    print("  status: " + ", ".join(f"{k}={v}" for k, v in sorted(st.items())))
    worst = sorted((r for r in rows if r.get("ae_pct", -1) >= 0), key=lambda r: -r["ae_pct"])[:10]
    if worst and worst[0]["ae_pct"] > 0:
        print("  worst pages:")
        for r in worst[:10]:
            print(f"    {r['fixture']}/{r['page']}: ae={r['ae_pct']:.3f}% rmse={r['rmse']:.4f} ink24_mae={r['ink24_mae']:.4f}")
    return {
        "backend": backend,
        "pages_compared": n,
        "pages_total": len(rows),
        "ae_median_pct": round(med_ae, 4),
        "ae_p90_pct": round(p90_ae, 4),
        "ae_max_pct": round(max_ae, 4),
        "ink24_mae_median": round(_percentile(inks, 50), 6) if inks else 0.0,
        "bar_median_ae_pct": BAR_MEDIAN_AE_PCT,
        "bar_pass": bar_ok,
    }


def main(argv=None):
    ap = argparse.ArgumentParser(description="Pixel comparator (AE > 38/255 + 24dpi ink density)")
    ap.add_argument("--batch", action="store_true", help="Compare REF_PAGES_DIR CAND_PAGES_DIR")
    ap.add_argument("--self-test", action="store_true", help="Compare REF_PAGES_DIR PNGs against themselves")
    ap.add_argument("--dpi", type=float, default=96.0, help="Source PNG DPI (default 96)")
    ap.add_argument("--ae-threshold", type=int, default=None,
                    help="Count a pixel in AE when its max channel diff exceeds N/255 "
                         "(default 38, 0034's pdfrendercheck 15%% fuzz, the §9.2 bar's threshold; "
                         "2 is the old strict figure). The pass bar stays median <= 4%%, "
                         "so other thresholds are informational.")
    ap.add_argument("--tsv", dest="tsv_out", help="Write per-page TSV results")
    ap.add_argument("--json", dest="json_out", help="Write machine-readable JSON summary")
    ap.add_argument("ref", help="Reference PNG (or pages directory with --batch / --self-test)")
    ap.add_argument("cand", nargs="?", help="Candidate PNG (or pages directory with --batch)")
    args = ap.parse_args(argv)
    if args.ae_threshold is not None:
        global AE_CHANNEL_THRESH
        AE_CHANNEL_THRESH = args.ae_threshold

    backend = "pil+numpy" if HAS_PIL_NUMPY else "magick"

    if args.self_test or args.batch:
        if args.batch and not args.cand:
            ap.error("--batch requires CAND_PAGES_DIR")
        cand_root = args.ref if args.self_test else args.cand
        rows = []
        for fix, page_fn, ref_p in _discover_pages(args.ref):
            cand_p = os.path.join(cand_root, fix, page_fn)
            if not os.path.exists(cand_p):
                rows.append({
                    "fixture": fix, "page": page_fn, "status": "missing",
                    "ae_pct": -1.0, "rmse": -1.0, "ink24_mae": -1.0, "ink24_rmse": -1.0, "ink24_cosine": 0.0,
                })
                continue
            res = compare_pngs(ref_p, cand_p, src_dpi=args.dpi)
            res["fixture"] = fix
            res["page"] = page_fn
            rows.append(res)
        if args.tsv_out:
            os.makedirs(os.path.dirname(os.path.abspath(args.tsv_out)), exist_ok=True)
            with open(args.tsv_out, "w", encoding="utf-8") as fh:
                fh.write("fixture\tpage\tstatus\tae_pct\trmse\tink24_mae\tink24_rmse\tink24_cosine\n")
                for r in rows:
                    fh.write(
                        f"{r['fixture']}\t{r['page']}\t{r['status']}\t{r['ae_pct']:.4f}\t"
                        f"{r['rmse']:.6f}\t{r['ink24_mae']:.6f}\t{r['ink24_rmse']:.6f}\t{r['ink24_cosine']:.6f}\n"
                    )
        summary = print_summary(rows, backend)
        if args.self_test:
            perfect = (
                summary["pages_compared"] > 0
                and summary["ae_max_pct"] == 0.0
                and summary["ink24_mae_median"] == 0.0
            )
            summary["self_test_perfect"] = perfect
            print(f"  Pixel self-test: {'PASS (0.000% AE, 0.0000 ink MAE)' if perfect else 'FAIL'}")
        if args.json_out:
            os.makedirs(os.path.dirname(os.path.abspath(args.json_out)), exist_ok=True)
            with open(args.json_out, "w", encoding="utf-8") as fh:
                json.dump({"schema": 1, "summary": summary, "pages": rows}, fh, indent=2)
        if args.self_test:
            return 0 if summary.get("self_test_perfect") else 1
        return 0 if summary.get("bar_pass") else 1

    # Single pair
    if not args.cand:
        ap.error("CAND.png is required in single-pair mode")
    res = compare_pngs(args.ref, args.cand, src_dpi=args.dpi)
    print(
        f"AE={res['ae_pct']:.4f}% (thresh>{AE_CHANNEL_THRESH}/255)  "
        f"RMSE={res['rmse']:.6f}  "
        f"ink24_MAE={res['ink24_mae']:.6f}  ink24_RMSE={res['ink24_rmse']:.6f}  "
        f"ink24_cos={res['ink24_cosine']:.6f}  status={res['status']}"
    )
    if args.json_out:
        os.makedirs(os.path.dirname(os.path.abspath(args.json_out)), exist_ok=True)
        with open(args.json_out, "w", encoding="utf-8") as fh:
            json.dump({"schema": 1, "result": res}, fh, indent=2)
    return 0 if res["status"] == "ok" else 1


if __name__ == "__main__":
    sys.exit(main())
