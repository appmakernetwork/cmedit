# DOCX Graphical Page View Oracle (Plan 0043, Workstream H)

Offline test corpus, LibreOffice reference pipeline, structural/pixel/Word-marker
comparators, and hostile/fuzz generators for Plan 0043 (`Cmedit.Docx*` /
`Cmedit.DocLayout` / `Cmedit.DocPaint`).

All generated artifacts live outside git and outside `/tmp` (RAM on this host):

- Generated fixtures & outputs: `~/.cache/cmedit-work/p43/docx/`
- Temporary scratch (`TMPDIR`): `~/.cache/cmedit-work/p43/tmp`
- Throwaway LibreOffice profile: `~/.cache/cmedit-work/p43/lo-profile`

## Scripts

| Script | Role | Usage |
|---|---|---|
| `gen_docx.py` | Pure-stdlib pinned-font OOXML synthetic corpus generator (`compatibilityMode=15`) | `python3 gen_docx.py OUTDIR [--only NAME...] [--tier TIER...] [--list]` |
| `lo_reference.sh` | Incremental LibreOffice 25.2.3 → PDF, `pdftotext -bbox-layout`, `pdffonts`, and 96 dpi `pdftocairo` PNGs | `./lo_reference.sh [FIXTURE_DIR] [REF_DIR]` |
| `bbox_to_dump.py` | Converts `pdftotext -bbox-layout` XHTML into CMeDit's layout dump JSON (used for self-test and reference parsing) | `python3 bbox_to_dump.py [--batch] IN OUT` |
| `docxcheck_compare.py` | Structural comparator against §9.2 bars (page count, page breaks, aligned line breaks, word bbox displacement, identical-line width, baseline pitch) | `python3 docxcheck_compare.py --batch REF_BBOX_DIR CAND_DUMP_DIR [--manifest M.json] [--json OUT.json]` |
| `pixelcompare.py` | Secondary pixel comparator: AE (`max RGB diff > 38/255`, 0034's 15% fuzz, the §9.2 bar's threshold; `--ae-threshold N` counts at N/255 instead, so `--ae-threshold 2` gives the old strict figure, informationally), RMSE, and 24 dpi ink-density MAE/RMSE/cosine (PIL+NumPy with `magick` fallback) | `python3 pixelcompare.py --batch REF_PAGES_DIR CAND_PAGES_DIR [--dpi 96] [--ae-threshold N] [--tsv OUT.tsv] [--json OUT.json]` |
| `pixelfloor.py` | Pixel noise floor: renders LibreOffice's own reference PDFs through CMeDit's PDF page stack (`PdfRender` + `Raster`, via a `../PdfRenderCheck.hs` build) at the reference dpi, one PNG per reference page flattened on white. Compared with `pdftocairo`'s pages it measures what the rasteriser alone costs; CMeDit's DOCX pages compared with it isolate layout from rasterisation | `python3 pixelfloor.py PDF_RENDER_CHECK_BIN REF_DIR OUT_PAGES_DIR [--dpi 96]` |
| `word_markers.py` | Extracts Word `<Application>`, `<Pages>`, and canonical `<w:lastRenderedPageBreak/>` coordinates, and scores LO PDFs / CMeDit dumps against them | `python3 word_markers.py {extract,score,inventory} ...` |
| `gen_hostile.py` | Generates 32 adversarial §7 `.docx` fixtures (writes `.NO_SOFFICE` marker) | `python3 gen_hostile.py OUTDIR [--only NAME...] [--list]` |
| `fuzz_docx.py` | Deterministic per-part truncation/bit-flip + container-level fuzzer over the synthetic corpus (writes `.NO_SOFFICE` marker) | `python3 fuzz_docx.py FIXTURE_DIR OUTDIR [--seed 43]` |
| `docxcheck.sh` | End-to-end driver: generate → reference → self-test / CMeDit `DocLayoutCheck` compare; `--floor PATH` (a `PdfRenderCheck` build) also runs `pixelfloor.py` and reports the floor and CMeDit-vs-floor figures, informationally (no pass/fail change) | `./docxcheck.sh [--out DIR] [--self-test] [--hostile] [--bin PATH] [--floor PATH] [--dpi N] [--only NAME]` |
| `DocLayoutCheck.hs` | The CMeDit side of the oracle: reads the package as the editor's layout job does (`docxPartsToRead`, `parseDocx`, faces through `Cmedit.FontProvider`, `mkLayoutEnv`), unfolds `layoutPage`, writes the schema v1 dump and optionally the painted, rasterised pages. Timings (page 1 ready, pagination rate) go to stderr. `--heap` paints every page, keeps the scenes and reports the live heap they hold (run with `+RTS -T`); `--shift-px X` renders the pages moved X device pixels right, to measure what a sub-pixel offset alone costs the pixel comparison | `DocLayoutCheck --dump OUT.json [--pages-dir DIR --dpi 96] [--timing] [--heap] [--shift-px X] INPUT.docx` (build line in its header) |
| `../DocxKill.hs` | Kill test for the page view's file reads (`App.readDocxModel`, `App.decodePageImages`): interrupts each at N evenly spaced points and checks a killed read produces nothing or exactly the undisturbed result, never a different one; exit status is the number of wrong results | `docxkill N FILE.docx...` (build line in its header) |
| `gen_presets.py` | Pure-stdlib generator for all 130 DrawingML preset shapes (default + non-default `a:avLst`) in 4×5 Letter grids | `python3 gen_presets.py OUTDIR` |
| `PresetCheck.hs` | Renders `gen_presets.py` shapes via `Cmedit.DocxDraw` + `Cmedit.Raster` at 96 dpi and scores silhouette IoU vs LibreOffice | `PresetCheck DOCX LO_PNG_DIR [--diff-dir DIR] [--threshold 0.95] [--check-coverage]` |

### Quick start

```sh
# Generate synthetic corpus, build LibreOffice references incrementally,
# generate hostile + fuzz corpora, and verify 100% structural + pixel self-test:
docs/plans/bench/docx/docxcheck.sh --self-test --hostile

# Score CMeDit (a DocLayoutCheck build; see its header for the ghc line):
DOC_LAYOUT_CHECK_BIN=/path/to/DocLayoutCheck docs/plans/bench/docx/docxcheck.sh
# or:
docs/plans/bench/docx/docxcheck.sh --bin /path/to/DocLayoutCheck
```

**Safety guard**: `lo_reference.sh` refuses to run `soffice` on any directory
containing `.NO_SOFFICE` or matching `*hostile*`/`*fuzz*`. Hostile and fuzzed
files must NEVER be passed to LibreOffice.

## Corpus Summary

### Pinned-font synthetic corpus (`gen_docx.py`, 37 fixtures / 98 pages)

All fixtures use only the six verified installed Liberation / DejaVu faces
(`Liberation Serif`, `Liberation Sans`, `Liberation Mono`, `DejaVu Serif`,
`DejaVu Sans`, `DejaVu Sans Mono`). `gen_docx.py` is byte-for-byte deterministic
and preserves mtimes on unchanged outputs so re-runs are incremental.

| Tier | Count | Coverage |
|---|---:|---|
| `tier1` | 21 | Alignments (`left`/`center`/`right`/`both`+`distribute`), mixed run styles (sizes, faces, underlines, strikes, highlight/shading, sup/sub, smallCaps/caps, letter spacing, `vanish`, `del`), `w:kern` gating, indents/spacing/line-spacing rules/borders/shading, tabs with leaders, all 7 numbering formats, multi-level numbering + `startOverride` restarts, `basedOn` style chains + theme fonts/colours, tables (`dxa`/`pct`/`auto`, `gridSpan`, `vMerge`, borders, shading, rotation `tbRl`/`btLr`, multi-page `tblHeader` + `cantSplit`, nested), stdlib inline PNG & JPEG images, sections (Letter portrait/landscape, A4), headers/footers (`default`/`first`/`even` + section inheritance), breaks (`page`/`column`/`nextPage`/`continuous`/`evenPage`/`oddPage`), `keepNext`/`keepLines`/`widowControl`, fields (`PAGE`/`NUMPAGES`/`SECTIONPAGES`/`TITLE`/`AUTHOR`/`DATE`/`HYPERLINK`) |
| `tier2` | 8 | Multi-column (equal + separator + column break + unequal widths), footnotes across pages + endnotes, anchored floats (`wrapSquare`, `wrapTopAndBottom`, `wrapNone` behind/front, `wrapTight`), DrawingML preset shapes (gradients, dashes, arrows, rotation), group shapes (`wpg:wgp`) & rich text boxes (`wps:txbx`/`w:txbxContent`) |
| `tier25` | 4 | Cached DrawingML charts (`bar`, `line`, `pie`), OMML equations (`m:f`, `m:rad`, `m:sSub`/`m:sSup`/`m:sSubSup`, `m:nary`, `m:d`, `m:m`, inline `m:oMath`) |
| `prose` | 3 | Multi-page pagination benchmarks: `prose_05p_serif` (5 pages), `prose_12p_sans` (11 pages), `prose_25p_mixed` (24 pages) |
| `diag` | 1 | `diag_ligatures` (all 6 pinned fonts × 10/12/18 pt, default vs `w14:ligatures="none"`) |

`pdffonts` verification on LibreOffice 25.2.3 output: **36/37** fixtures embed
strictly Liberation/DejaVu faces with zero substitution. The sole exception is
`t25_math_omml`, where LibreOffice's StarMath formula engine embeds `OpenSymbol`
for math operators (expected per §9.1 item 5).

### Hostile & fuzz corpora (`gen_hostile.py`, `fuzz_docx.py`)

- `gen_hostile.py`: **32** fixtures covering external relationships (`http`,
  `file://`, UNC `\\127.0.0.1\share`), path traversal, percent-encoded targets,
  ZIP bombs (>16 MiB single member, >256 parts, >64 MiB aggregate XML),
  `mc:AlternateContent` with both branches, style `basedOn`/`w:link` cycles,
  40-deep style chains, numbering link cycles, 20-deep nested tables, 24-deep
  DrawingML groups, 48-deep OMML, `gridSpan="1000000"`, 1,000-col `tblGrid`,
  `c:ptCount="1000000000"`, `majorUnit="1e-300"`, log axis with `<= 0` values,
  all-zero pie series, `chExt=0`, `pgSz=0` and `pgSz=1e9`, `w:line="1"` exact +
  `w:sz="1"`, oversized `cantSplit` row, `keepNext` chain > 1 page, `tblHeader`
  > 50% page height, footnote references inside footnotes & headers, 10,000-deep
  `fldChar` nesting, truncated XML member, and bit-flipped/truncated ZIP.
- `fuzz_docx.py`: **222** deterministic mutated variants derived from the 37
  synthetic fixtures (per-part truncation, per-part bit-flip, container
  truncation, container bit-flip).

## CMeDit Layout Dump Format (Schema v1)

The Haskell `DocLayoutCheck` bench binary (`docs/plans/bench/docx/DocLayoutCheck.hs`)
accepts:

```sh
DocLayoutCheck --dump OUT.json [--pages-dir OUT_PNG_DIR --dpi 96] [--timing] [--heap] [--shift-px X] INPUT.docx
```

and emits UTF-8 JSON matching this schema (all coordinates in **points**,
`1 pt = 1/72 in`, **y-down origin at top-left** `(0, 0)` of each page, matching
`pdftotext -bbox-layout`):

```json
{
  "schema": 1,
  "fixture": "t1_align_left",
  "source": "cmedit",
  "pages": [
    {
      "page": 1,
      "w": 612.0,
      "h": 792.0,
      "lines": [
        {
          "base": 83.25,
          "top": 72.0,
          "bot": 85.8,
          "words": [
            {"text": "Hello", "x0": 72.0, "x1": 96.42, "top": 72.0, "bot": 85.8},
            {"text": "world", "x0": 99.42, "x1": 124.80, "top": 72.0, "bot": 85.8}
          ]
        }
      ]
    }
  ]
}
```

Field notes for `DocLayoutCheck.hs`:
- `pages`: ordered 1-based list of laid-out pages (`w`, `h` in pt).
- `lines`: ordered in reading order (top-to-bottom within each column/flow,
  skipping empty lines with no visible words).
- `base`: baseline y-coordinate in pt. Note that `pdftotext -bbox-layout` does
  not expose an explicit baseline attribute, so `bbox_to_dump.py` records line
  `yMax` as `base`; `docxcheck_compare.py` compares consecutive same-page
  **pitch deltas** (`line[i].base - line[i-1].base`), which cancel the constant
  descent offset on uniform lines and isolate vertical font metrics + line
  spacing directly.
- `words`: non-empty whitespace-delimited tokens on the line with ink/metric
  bounding box `[x0, x1] × [top, bot]` in pt.
- `exclude` (optional, per page): `[x0, top, x1, bot]` boxes of objects whose
  text the candidate does not report: charts and equations, whose labels and
  symbols are drawn by object renderers rather than set as text.
  `docxcheck_compare.py` leaves out every line (reference and candidate)
  whose words all lie inside one of them. Text-box text is set by the
  layout, so `DocLayoutCheck` reports it (placed through the drawing's
  transforms) instead of excluding it.

When `--pages-dir` is given, `DocLayoutCheck` writes `page-1.png`, `page-2.png`,
… (matching `pdftocairo -png -r DPI` naming; zero-padded when `>= 10` pages,
e.g. `page-01.png` for 10–99 pages) flattened onto white at the requested DPI.

## Day-One Ligature Decision (§9.1 item 1)

### Empirical test

We generated pinned-font `.docx` fixtures containing `fi`, `fl`, `ffi`, `ffl`,
`ff`, `office`, `profile`, `waffle`, `fifty`, and isolated `f`, `i`, `l` across
all six pinned fonts at 10, 12, 18, and 24 pt, with:
1. Default OOXML (no `w14:ligatures`),
2. `<w14:ligatures w14:val="none"/>` (with `xmlns:w14` declared and `mc:Ignorable="w14"`),
3. LibreOffice's non-standard font-name feature suffix (`<Font>:-liga`) as a control.

We inspected the installed `.ttf` `GSUB`/`GPOS`/`kern` tables, decompressed the
PDF content streams and `ToUnicode` CMaps emitted by LibreOffice 25.2.3, and
measured `pdftotext -bbox-layout` word widths.

### Evidence

| Font | TTF `GSUB` `liga` tag | LO default `ToUnicode` ligatures | LO `w14:ligatures="none"` | LO `<Font>:-liga` control | 12 pt `office` width (default vs `:-liga`) |
|---|---|---|---|---|---|
| `Liberation Serif` | No | None | None | None | `27.696 pt` vs `27.696 pt` (`0.000 pt`) |
| `Liberation Sans` | No | None | None | None | `28.404 pt` vs `28.404 pt` (`0.000 pt`) |
| `Liberation Mono` | No | None | None | None | `43.200 pt` vs `43.200 pt` (`0.000 pt`) |
| `DejaVu Serif` | Yes | `fi`, `fl`, `ff`, `ffl` (`<01>-><00660069>`, `<02>-><0066006C>`, `<03>-><00660066>`, `<05>-><00660066006C>`) | **Identical (ignored by LO)** | None | `33.384 pt` vs `33.720 pt` (`-0.336 pt`) |
| `DejaVu Sans` | Yes | `fi`, `fl`, `ffi`, `ffl`, `ff` (`<01>..<05>`) | **Identical (ignored by LO)** | None | `32.856 pt` vs `33.036 pt` (`-0.180 pt`) |
| `DejaVu Sans Mono` | Yes (non-Latin) | None for Latin | None | None | `43.296 pt` vs `43.296 pt` (`0.000 pt`) |

Key findings:
1. **LibreOffice 25.2.3 applies standard Latin `liga` unconditionally via HarfBuzz**
   whenever the font's `GSUB` table defines Latin `liga` (`DejaVu Serif`,
   `DejaVu Sans`).
2. **LibreOffice 25.2.3 ignores `<w14:ligatures w14:val="none"/>`**: output
   glyphs, CMaps, and word widths are byte-for-byte identical to the default.
3. **All three `Liberation` faces (and `DejaVu Sans Mono`) lack Latin `liga` in
   their installed TTFs**, so LibreOffice emits separate `f`+`i`/`f`+`l` glyphs
   with zero ligature substitution.

### Recommendation

**Adopt Option 1 from §9.1 item 1: keep `Cmedit.TextShape` ligature-free (matching
Microsoft Word's default) and avoid GSUB lookup type 4 in Plan 0043.**

- Microsoft Word disables standard ligatures by default when `w14:ligatures` is
  absent, so omitting `liga` matches Word natively on real-world documents.
- Using `Liberation Serif` / `Liberation Sans` / `Liberation Mono` for strict
  line-break and pagination parity fixtures guarantees exact glyph-for-glyph
  agreement with LibreOffice without non-standard font-name hacks.
- Strict DejaVu Serif/Sans runs in `gen_docx.py` (`t1_run_styles`) use the
  ligature-free vocabulary (`WORDS_NO_LIG`); `diag_ligatures` isolates the
  DejaVu ligature deltas cleanly.

## Notes for Haskell Workstreams (LibreOffice Quirks Observed)

1. **`w:kern` default divergence (Workstreams A & B)**: When `<w:kern>` is
   *absent*, LibreOffice 25.2.3 enables pair kerning (e.g., `AV` kerned by
   `-130/1000 em` in Liberation Serif), whereas Word disables kerning when
   `w:kern` is absent. Furthermore, LibreOffice treats any non-zero `w:kern` as
   boolean-on (ignoring the half-point threshold, e.g. `w:kern w:val="40"` still
   kerns 12 pt text), and only disables kerning when `<w:kern w:val="0"/>` is
   present. `gen_docx.py` therefore puts `<w:kern w:val="0"/>` in `docDefaults`
   (matching both Word and LO = off), and `t1_kerning` explicitly tests
   `w:kern="0"` vs `w:kern="2"` (where both Word/CMeDit and LO agree).
2. **Tracked deletions `<w:del>` (Workstreams A & C)**: LibreOffice Writer
   exports `<w:del><w:r><w:delText>...</w:delText></w:r></w:del>` visibly with
   strikethrough in headless PDF conversion, whereas Plan 0043 §3.1/§7 specifies
   hiding `w:del`/`w:moveFrom`/`w:vanish`. (`w:vanish` is hidden by both.)
   `t1_run_styles` places its `w:del` probe in the document's last paragraph
   (it used to sit mid-document, where LibreOffice's extra wrapped line moved
   every line after it by one line pitch), so it cannot disturb word
   coordinates on any other line.
3. **OMML (`t25_math_omml`, Workstream F)**: LibreOffice re-typesets OMML
   through StarMath using `OpenSymbol`, so validate `Cmedit.MathLayout` via
   `DocxMathSpec` box invariants rather than strict bbox parity against LO.
4. **Charts (`t25_chart_*`, Workstream E)**: LibreOffice applies its own axis
   tick rounding and legend padding; validate `Cmedit.Chart` via `DocxChartSpec`
   geometric/data invariants plus visual inspection.

## Real-World Word Corpus Inventory (§9.1 item 4)

Scanned local filesystem (`find ~ -name '*.docx' -size -20M`, excluding
`~/.cache` and worktrees) using `word_markers.py inventory --anonymize --run-lo`.
No personal filenames, paths, or document text are stored in git.

| Metric | Count / Result |
|---|---:|
| Total `.docx` files discovered | 6 |
| Word-saved (`Microsoft Office Word` / `Microsoft Macintosh Word`) | 2 |
| LibreOffice-saved (`LibreOffice/25.2.3.2` × 2, `LibreOffice/4.3.3.2` × 1) | 3 |
| Other / template (no `<Application>`) | 1 |
| Word-saved files with `w:lastRenderedPageBreak` markers | 1 (1 marker, 2-page doc) |
| LibreOffice `<Pages>` exact agreement vs Word | 2 / 2 (100.0%) |
| LibreOffice `w:lastRenderedPageBreak` agreement vs Word (top-of-page & same-page) | 1 / 1 (100.0%) |

## Current LibreOffice Self-Test Results

Verified via `docs/plans/bench/docx/docxcheck.sh --self-test --hostile`:

- **Structural (`docxcheck_compare.py --self-test`)**:
  - Fixtures: **37 / 37 PASS** (`2,719` lines, `28,225` words)
  - Page count exact: **37 / 37 (100.00%)** (bar ≥ 95%)
  - Page-break agreement: **100.00%**
  - Line-break agreement: **100.00%** (bar ≥ 98%)
  - Word bbox displacement: median **0.000 pt**, p95 **0.000 pt** (bar ≤ 1.0 pt)
  - Identical-line width error: median **0.000 pt**, p95 **0.000 pt**
  - Baseline-pitch error: median **0.000 pt**, p95 **0.000 pt**
  - Perturbation sensitivity check: **PASS** (detects +2.50 pt displacement, +0.50 pt width error, +1.50 pt pitch error, and resynchronizes after inserted line)
- **Pixel (`pixelcompare.py --self-test`, `pil+numpy`, 96 dpi)**:
  - Pages: **98 / 98 ok**
  - AE (`max channel diff > 38/255`, the §9.2 threshold): median **0.000%**, p90 **0.000%**, max **0.000%** (bar median ≤ 4%; identical pages, so the strict `--ae-threshold 2` figure is 0.000% too)
  - 24 dpi ink-density MAE: median **0.0000**, p90 **0.0000**, max **0.0000**

## CMeDit Results

CMeDit's page view against the §9.2 bars (`docxcheck.sh --bin DocLayoutCheck`,
with `--floor` for the floor figures):

| Measure | Result | Bar |
|---|---|---|
| Page count, pinned corpus | **37 / 37** documents exact | ≥ 95% |
| Page-break agreement | **100%** | – |
| Line-break agreement (aligned) | **99.25%** | ≥ 98% |
| Word displacement (agreeing lines) | median **0.152 pt**, p95 **0.581 pt** | p95 ≤ 1.0 pt |
| Pixel AE, `max channel diff > 38/255` | median **3.38%** | median ≤ 4% |
| Pixel AE, `> 2/255` (informational) | median **6.5%**, against a PDF-path floor of **2.27%** | – |
| Page 1 ready (parse + faces + first `layoutPage`) | **15–21 ms** | ≤ 250 ms |
| Pagination rate | **190–300 pages/s** | ≥ 50 pages/s |
| Hostile corpus (`gen_hostile.py`) | **0** exceptions, at most **0.31 s** per file | 0 exceptions, ≤ 1 s per file |
| Truncation & bit-flip fuzz (`fuzz_docx.py`) | **0** exceptions | 0 exceptions, bounded time |
| Bounds-checked raster (`-DRASTER_SAFE`) | **516** files, clean (`DocLayoutCheck` built `-O1 -DRASTER_SAFE`, every page at 72 dpi; pinned, hostile, fuzz and the Review #3 adversarial fixtures; 90 s per file, so two files over 3 000 pages were only partly covered) | 0 out-of-range accesses |
| Word markers (`word_markers.py score`) | 59 Word-saved files: `<Pages>` exact **50/59** (LibreOffice 45/59); marker at page top **31/140** (LO 33/140); on the right page **47/140** (LO 46/140) | within 5 points of LibreOffice's score |

Notes on reading the table:

- **The pixel threshold is 38/255, not 2/255.** The original bar (median
  ≤ 1.5% at > 2/255) could not be met even with geometry identical to
  LibreOffice's. CMeDit's own PDF path drawing LibreOffice's reference PDFs
  (`pixelfloor.py`) scores 2.27% at 2/255 against `pdftocairo`, the floor at
  38/255 is 0.03%, and a uniform 0.1 px shift of CMeDit's own render
  costs 5% by itself (`DocLayoutCheck --shift-px` measures this). 98–100% of the
  differing pixels are glyph edges, from a 0.05–0.5 px horizontal drift
  (LibreOffice's PDF export truncates glyph widths to 1/1000 em). At 2/255 the
  metric measures sub-pixel phase; positions are the structural metric's job,
  and there the displacement p95 is 0.581 pt. See the note under plan §9.2.
- **The Word-marker corpus is the user's own documents.** There are 59 Word-saved
  files, 514 pages, and 46 of them carry `lastRenderedPageBreak`. They were
  copied under anonymous names to `~/.cache/cmedit-work/p43/realworld/` and are
  never committed. Both renderers score low on the markers, most likely because
  the Calibri and Cambria these documents use are not installed, so each
  renderer substitutes fonts and its line breaks drift. CMeDit stays within 1.5
  points of LibreOffice on every measure and beats it on page counts. (The
  inventory above was the first, two-file scan.)

## DrawingML Preset Fidelity Audit (Workstream D)

`gen_presets.py` and `PresetCheck.hs` audit every DrawingML preset supported by
`Cmedit.DocxPreset` against LibreOffice at 96 dpi using per-shape silhouette IoU
(intersection over union of non-white ink masks aligned on each cell's shape
extent box):

```sh
SCRATCH="$HOME/.cache/cmedit-work/p43/ws-d"
export TMPDIR="$SCRATCH/tmp"
mkdir -p "$TMPDIR" "$SCRATCH/presets" "$SCRATCH/build-presetcheck"

# 1. Generate presets_default.docx (130 shapes) and presets_adjusted.docx (89 shapes)
python3 docs/plans/bench/docx/gen_presets.py "$SCRATCH/presets"

# 2. Convert with LibreOffice (throwaway profile) and rasterise at 96 dpi
for kind in default adjusted; do
  soffice --headless --nologo --nodefault --norestore --nolockcheck \
    "-env:UserInstallation=file://$HOME/.cache/cmedit-work/p43/lo-profile" \
    --convert-to pdf --outdir "$SCRATCH/presets" \
    "$SCRATCH/presets/presets_${kind}.docx"
  mkdir -p "$SCRATCH/presets/lo_png_${kind}"
  pdftocairo -png -r 96 "$SCRATCH/presets/presets_${kind}.pdf" \
    "$SCRATCH/presets/lo_png_${kind}/page"
done

# 3. Build PresetCheck with the Makefile's GHC flags and a scratch -outputdir
ghc --make -O2 -Wall -Wno-unused-imports -Wno-name-shadowing \
  -Wno-unused-do-bind -Wno-type-defaults \
  -XLambdaCase -XOverloadedStrings -XBangPatterns -XTupleSections \
  -XScopedTypeVariables -XMultiWayIf -XRecordWildCards -XNamedFieldPuns \
  -isrc -iplatform/posix \
  -package base -package bytestring -package text -package containers \
  -package array -package process -package stm -package directory \
  -package filepath -package mtl -package time -package unix \
  -outputdir "$SCRATCH/build-presetcheck" \
  -o "$SCRATCH/build-presetcheck/PresetCheck" \
  docs/plans/bench/docx/PresetCheck.hs

# 4. Score default and adjusted presets (writes side-by-side PPMs for < threshold)
"$SCRATCH/build-presetcheck/PresetCheck" \
  "$SCRATCH/presets/presets_default.docx" "$SCRATCH/presets/lo_png_default" \
  --check-coverage --diff-dir "$SCRATCH/presets/diffs_default" --threshold 0.95
"$SCRATCH/build-presetcheck/PresetCheck" \
  "$SCRATCH/presets/presets_adjusted.docx" "$SCRATCH/presets/lo_png_adjusted" \
  --diff-dir "$SCRATCH/presets/diffs_adjusted" --threshold 0.95
```

Note on callout bleed: in the default grid, `borderCallout1` and `callout1` have
negative `adj4 = -38333`, so their callout lines extend left into the adjacent
cell (`blockArc` / `bracketPair`). `PresetCheck` restricts the LibreOffice mask
of non-callout presets to the shape's extent box plus a 6 px stroke/AA margin
while still counting CMeDit ink anywhere in the cell.
