#!/bin/sh
# Plan 0043 workstream H oracle driver:
#   generate synthetic corpus -> LibreOffice reference -> structural & pixel compare.
#
# Usage:
#   docs/plans/bench/docx/docxcheck.sh [OPTIONS]
#
# Options:
#   --out DIR          Cache/output root (default: ~/.cache/cmedit-work/p43/docx)
#   --bin PATH         Path to CMeDit DocLayoutCheck binary (or set DOC_LAYOUT_CHECK_BIN)
#   --self-test        Run LibreOffice-vs-LibreOffice structural & pixel self-test
#   --hostile          Also generate hostile & fuzz corpora under $OUT/{hostile,fuzz}
#   --floor PATH       Also measure the pixel noise floor: render LibreOffice's
#                      reference PDFs through CMeDit's PDF page stack (PATH is a
#                      PdfRenderCheck build) and compare with pdftocairo, and
#                      compare CMeDit's DOCX pages with that floor render
#                      (geometry only). Informational; no pass/fail change.
#   --dpi N            Reference PNG resolution in DPI (default: 96)
#   --only NAME        Filter to a specific fixture (may be repeated)
#   -h, --help         Show this help
#
# Generated artifacts live under ~/.cache/cmedit-work/p43/docx (never in git,
# never in /tmp). Hostile/fuzz corpora are NEVER fed to soffice.
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
CACHE_BASE="${CMEDIT_P43_CACHE:-$HOME/.cache/cmedit-work/p43}"
export TMPDIR="${TMPDIR:-$CACHE_BASE/tmp}"
OUT="$CACHE_BASE/docx"
BIN="${DOC_LAYOUT_CHECK_BIN:-}"
DPI="${DPI:-96}"
SELF_TEST=0
FLOOR_BIN=""
PIXEL_RC=0
DO_HOSTILE=0
ONLY_ARGS=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --out)
      OUT="$2"; shift 2 ;;
    --bin)
      BIN="$2"; shift 2 ;;
    --dpi)
      DPI="$2"; shift 2 ;;
    --self-test)
      SELF_TEST=1; shift ;;
    --hostile)
      DO_HOSTILE=1; shift ;;
    --floor)
      FLOOR_BIN="$2"; shift 2 ;;
    --only)
      ONLY_ARGS="$ONLY_ARGS $2"; shift 2 ;;
    -h|--help)
      sed -n '2,22p' "$0" | sed 's/^# \{0,1\}//'
      exit 0 ;;
    *)
      echo "error: unknown argument: $1" >&2
      exit 2 ;;
  esac
done

mkdir -p "$TMPDIR" "$OUT"
FIX_DIR="$OUT/fixtures"
REF_DIR="$OUT/ref"
OURS_DIR="$OUT/ours"

echo "=== [1/3] Generating pinned-font synthetic corpus ==="
if [ -n "$ONLY_ARGS" ]; then
  # shellcheck disable=SC2086
  python3 -I "$HERE/gen_docx.py" "$FIX_DIR" --only $ONLY_ARGS >/dev/null
else
  python3 -I "$HERE/gen_docx.py" "$FIX_DIR" >/dev/null
fi
echo "fixtures: $(ls -1 "$FIX_DIR"/*.docx 2>/dev/null | wc -l) files in $FIX_DIR"

echo "=== [2/3] Building LibreOffice reference artifacts (incremental) ==="
DPI="$DPI" "$HERE/lo_reference.sh" "$FIX_DIR" "$REF_DIR"

if [ "$DO_HOSTILE" -eq 1 ]; then
  echo "=== [extra] Generating hostile & fuzz corpora (NEVER sent to soffice) ==="
  python3 -I "$HERE/gen_hostile.py" "$OUT/hostile" >/dev/null
  python3 -I "$HERE/fuzz_docx.py" "$FIX_DIR" "$OUT/fuzz"
fi

echo "=== [3/3] Comparing layout & pixels ==="
if [ "$SELF_TEST" -eq 1 ]; then
  echo "--- Structural self-test (LibreOffice bbox -> dump JSON -> compare) ---"
  python3 -I "$HERE/bbox_to_dump.py" --batch "$REF_DIR/bbox" "$OUT/selftest_dumps"
  python3 -I "$HERE/docxcheck_compare.py" \
    --self-test "$REF_DIR/bbox" \
    --manifest "$FIX_DIR/manifest.json" \
    --json "$OUT/selftest_structural.json"
  echo "--- Pixel self-test (LibreOffice 96 dpi PNG vs self) ---"
  python3 -I "$HERE/pixelcompare.py" \
    --self-test "$REF_DIR/pages" \
    --dpi "$DPI" \
    --json "$OUT/selftest_pixel.json"
fi

# ---------------------------------------------------------------------------
# CMeDit DocLayoutCheck hook (future Haskell bench binary, Plan 0043 §8/§9)
#
# Expected invocation contract for DocLayoutCheck:
#   "$BIN" --dump OUT_JSON [--pages-dir OUT_PNG_DIR --dpi DPI] INPUT.docx
# ---------------------------------------------------------------------------
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  if [ -z "$BIN" ]; then
    echo "cmedit: DocLayoutCheck binary not configured (set DOC_LAYOUT_CHECK_BIN or pass --bin PATH); skipping CMeDit comparison."
  else
    echo "cmedit: DocLayoutCheck binary not executable at '$BIN'; skipping CMeDit comparison."
  fi
  exit 0
fi

echo "--- Running CMeDit DocLayoutCheck: $BIN ---"
mkdir -p "$OURS_DIR/dumps" "$OURS_DIR/pages"
for f in "$FIX_DIR"/*.docx; do
  [ -e "$f" ] || continue
  base=$(basename "$f" .docx)
  mkdir -p "$OURS_DIR/pages/$base"
  "$BIN" --dump "$OURS_DIR/dumps/$base.json" --pages-dir "$OURS_DIR/pages/$base" --dpi "$DPI" "$f"
done

echo "--- Structural comparison (CMeDit vs LibreOffice) ---"
python3 -I "$HERE/docxcheck_compare.py" \
  --batch "$REF_DIR/bbox" "$OURS_DIR/dumps" \
  --manifest "$FIX_DIR/manifest.json" \
  --json "$OUT/results_structural.json"

if ls "$OURS_DIR"/pages/*/*.png >/dev/null 2>&1; then
  echo "--- Pixel comparison (CMeDit vs LibreOffice pdftocairo) ---"
  python3 -I "$HERE/pixelcompare.py" \
    --batch "$REF_DIR/pages" "$OURS_DIR/pages" \
    --dpi "$DPI" \
    --tsv "$OUT/results_pixel.tsv" \
    --json "$OUT/results_pixel.json" || PIXEL_RC=$?
else
  echo "pixelcompare: no CMeDit page PNGs produced under $OURS_DIR/pages; skipping pixel comparison."
fi

if [ -n "$FLOOR_BIN" ]; then
  echo "--- Pixel noise floor (LibreOffice's PDFs through CMeDit's PDF path vs pdftocairo) ---"
  python3 -I "$HERE/pixelfloor.py" "$FLOOR_BIN" "$REF_DIR" "$OUT/floor_pages" --dpi "$DPI"
  python3 -I "$HERE/pixelcompare.py" --batch "$REF_DIR/pages" "$OUT/floor_pages" --dpi "$DPI" \
    --json "$OUT/results_pixel_floor.json" || true
  echo "--- CMeDit DOCX pages vs the floor render (geometry only) ---"
  python3 -I "$HERE/pixelcompare.py" --batch "$OUT/floor_pages" "$OURS_DIR/pages" --dpi "$DPI" \
    --json "$OUT/results_pixel_vs_floor.json" || true
fi

exit "$PIXEL_RC"
