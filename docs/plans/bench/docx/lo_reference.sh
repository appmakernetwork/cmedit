#!/bin/sh
# Convert synthetic .docx fixtures into LibreOffice reference artifacts:
#   PDF, pdftotext -bbox-layout XHTML, pdffonts listing, and 96 dpi pdftocairo PNGs.
#
# Usage:
#   lo_reference.sh [FIXTURE_DIR] [REF_DIR]
#
# Idempotent and incremental: skips outputs that are already newer than inputs.
# Always uses a throwaway LibreOffice profile under ~/.cache/cmedit-work/p43/lo-profile.
# NEVER run on hostile or fuzzed fixtures (enforced by .NO_SOFFICE / path guard).
set -eu

CACHE_BASE="${CMEDIT_P43_CACHE:-$HOME/.cache/cmedit-work/p43}"
export TMPDIR="${TMPDIR:-$CACHE_BASE/tmp}"
LO_PROFILE="${LO_PROFILE:-$CACHE_BASE/lo-profile}"
DPI="${DPI:-96}"
BATCH_SIZE="${LO_BATCH_SIZE:-20}"

FIX_DIR="${1:-$CACHE_BASE/docx/fixtures}"
REF_DIR="${2:-$CACHE_BASE/docx/ref}"

if [ ! -d "$FIX_DIR" ]; then
  echo "error: fixture directory not found: $FIX_DIR" >&2
  exit 2
fi

# Strict safety guard: never feed hostile or fuzz fixtures to soffice.
if [ -f "$FIX_DIR/.NO_SOFFICE" ]; then
  echo "error: refusing to run soffice on $FIX_DIR (.NO_SOFFICE marker present)" >&2
  exit 3
fi
case "$FIX_DIR" in
  *hostile*|*fuzz*)
    echo "error: refusing to run soffice on hostile/fuzz path: $FIX_DIR" >&2
    exit 3
    ;;
esac

mkdir -p "$TMPDIR" "$LO_PROFILE" "$REF_DIR/pdf" "$REF_DIR/bbox" "$REF_DIR/fonts" "$REF_DIR/pages"

# Collect .docx files that need PDF regeneration
stale_list="$TMPDIR/lo_stale_$$.txt"
all_list="$TMPDIR/lo_all_$$.txt"
trap 'rm -f "$stale_list" "$all_list"' EXIT
: > "$stale_list"
: > "$all_list"

total=0
stale=0
for f in "$FIX_DIR"/*.docx; do
  [ -e "$f" ] || continue
  total=$((total + 1))
  base=$(basename "$f" .docx)
  printf '%s\n' "$f" >> "$all_list"
  pdf="$REF_DIR/pdf/$base.pdf"
  if [ ! -s "$pdf" ] || [ "$f" -nt "$pdf" ]; then
    printf '%s\n' "$f" >> "$stale_list"
    stale=$((stale + 1))
  fi
done

if [ "$total" -eq 0 ]; then
  echo "warning: no .docx files found in $FIX_DIR" >&2
  exit 0
fi

echo "lo_reference: $total fixtures ($stale stale PDFs to convert via soffice)"

# Convert stale fixtures sequentially in batches (single soffice process per batch avoids profile lock contention)
if [ "$stale" -gt 0 ]; then
  batch_idx=0
  set --
  while IFS= read -r f; do
    set -- "$@" "$f"
    if [ "$#" -ge "$BATCH_SIZE" ]; then
      batch_idx=$((batch_idx + 1))
      echo "  soffice batch $batch_idx ($# files)..."
      soffice "-env:UserInstallation=file://$LO_PROFILE" --headless --convert-to pdf --outdir "$REF_DIR/pdf" "$@" >/dev/null 2>&1
      set --
    fi
  done < "$stale_list"
  if [ "$#" -gt 0 ]; then
    batch_idx=$((batch_idx + 1))
    echo "  soffice batch $batch_idx ($# files)..."
    soffice "-env:UserInstallation=file://$LO_PROFILE" --headless --convert-to pdf --outdir "$REF_DIR/pdf" "$@" >/dev/null 2>&1
  fi
fi

# Produce bbox-layout XHTML, pdffonts, and 96 dpi PNGs incrementally
summary="$REF_DIR/summary.tsv"
printf 'fixture\tpages\tfonts_ok\tfonts\n' > "$summary"

bbox_built=0
png_built=0
unpinned_warn=0

while IFS= read -r f; do
  base=$(basename "$f" .docx)
  pdf="$REF_DIR/pdf/$base.pdf"
  bbox="$REF_DIR/bbox/$base.xhtml"
  fnt="$REF_DIR/fonts/$base.txt"
  pdir="$REF_DIR/pages/$base"
  stamp="$pdir/.done"

  if [ ! -s "$pdf" ]; then
    echo "error: missing PDF for $base ($pdf)" >&2
    printf '%s\t0\tmissing-pdf\t\n' "$base" >> "$summary"
    continue
  fi

  if [ ! -s "$bbox" ] || [ "$pdf" -nt "$bbox" ]; then
    pdftotext -bbox-layout "$pdf" "$bbox"
    bbox_built=$((bbox_built + 1))
  fi

  if [ ! -s "$fnt" ] || [ "$pdf" -nt "$fnt" ]; then
    pdffonts "$pdf" > "$fnt"
  fi

  if [ ! -f "$stamp" ] || [ "$pdf" -nt "$stamp" ]; then
    rm -rf "$pdir"
    mkdir -p "$pdir"
    pdftocairo -png -r "$DPI" "$pdf" "$pdir/page"
    touch "$stamp"
    png_built=$((png_built + 1))
  fi

  np=$(pdfinfo "$pdf" 2>/dev/null | awk '/^Pages:/{print $2}')
  np="${np:-0}"

  # Verify embedded fonts are strictly Liberation / DejaVu (or OpenSymbol for LO StarMath if any)
  fonts_list=$(awk 'NR>2 && NF>0 {sub(/^[A-Z]{6}\+/, "", $1); printf "%s%s", (sep?",":""), $1; sep=1}' "$fnt")
  bad_fonts=$(awk 'NR>2 && NF>0 {sub(/^[A-Z]{6}\+/, "", $1); if ($1 !~ /^(Liberation|DejaVu)/) print $1}' "$fnt")
  if [ -z "$bad_fonts" ]; then
    fok="ok"
  else
    fok="unpinned:$(echo "$bad_fonts" | tr '\n' ',' | sed 's/,$//')"
    unpinned_warn=$((unpinned_warn + 1))
  fi
  printf '%s\t%s\t%s\t%s\n' "$base" "$np" "$fok" "$fonts_list" >> "$summary"
done < "$all_list"

echo "lo_reference: done (bbox updated=$bbox_built, png sets updated=$png_built, unpinned-font warnings=$unpinned_warn)"
echo "lo_reference: summary written to $summary"
