# Rendering comparisons

The [SVG follow-up](../benchmarks/svg/accuracy.md) compares the updated
renderer with Haskell `1e53628` and independent programs. [All 17 original
drawings](svg-followup.tsv) were within 1% of Haskell. The largest
difference was 0.988% on text along a path. At 256 pixels 2,401
of 2,404 icon paths passed
the direct comparison. Three paths have independent checks.

* The XApp icon uses lighting absent from the Haskell renderer. Its
  unfiltered fallback still has to match Haskell. Both resvg and
  librsvg must agree with the rendered effect on light and dark.
* Two paths refer to the same high-contrast Help icon. Bitstream Vera
  Sans Mono is absent from this machine. Matching the installed
  substitute gives a 2.04% difference from Haskell. On the original
  file Rust agreed with librsvg within 0.016%. Explicitly naming
  Fontconfig's substitute, DejaVu Sans Mono, left Rust's pixels
  byte-identical. On this copy the Haskell difference was zero and
  resvg differed by at most 0.048%. The [icon comparison](../../tools/svg_icons.py)
  keeps the direct differences and requires all the separate checks.

The [previous picture study](../benchmarks/pictures/README.md) measured
the build before the font changes. The table below preserves an earlier
comparison.

These results compare Rust with CMeDit [378ba67](reference.txt) on the same
Linux machine. Haskell and Rust read the same inputs and generate their own
renderings. The comparison allows antialiasing differences. It is possible
to pass the pixel check and still misplace individual words, so the Word
tests also compare layout data.

| Input | Result against Haskell | Largest share of different pixels on any page |
| --- | --- | ---: |
| [17 SVG fixtures](svg.tsv) | All within 1% | 0.028% on text along a path |
| 2,404 SVG icons under `/usr/share/icons` | All within 1% at 256 × 256 | 0.43% |
| [13 PDF fixtures](pdf.tsv) | All within 1% | 0.135% on tiling patterns |
| [37 DOCX fixtures](docx.tsv) | All 98 pages matched in size and met the pixel threshold | 0.0051% on section page counts |

## What the numbers mean

- Rust integrates mesh coverage over pixel edges and composites adjacent
  triangles together. The mesh page had 0.081% above threshold. The two
  renderers can still choose different colours on a partially covered edge
  when no triangle contains its centre. Rust takes colour from a triangle
  covering part of that pixel. Haskell also considers neighbouring
  triangles whose padded bounding boxes overlap it.
- PDF meshes with a colour function interpolate their input parameter
  before consulting a 256-entry ramp. Extra tests exercise reversed
  intervals, curved patches, translucent shared edges and raster budgets.
- The PDF image, Type 3 font and shading fixtures have no pixels above
  threshold. Sampled paints are transparent outside the function domain.
  The rasteriser averages premultiplied samples over each output pixel
  and takes partial edge coverage into account. Tests compare cropped
  and full-page rendering, including a rotated scan.
  [Three synthetic scans](../benchmarks/pdf-raster.json) also require
  exact equality of every RGBA byte with the Haskell output.

- For SVG and PDF fixtures, ImageMagick counts different pixels with
  `-fuzz 15% -metric AE`. The icon and DOCX checks use the equivalent
  root-mean-square RGB difference threshold of 15% of full scale. The
  result is the fraction of pixels over that threshold.
- SVG filters reserve memory for their live results, the current output
  and any blur scratch. A named result remains available through its final
  use in a blend, composite or merge. This let all 15 affected status icons
  complete their long filter chains at 256 × 256 within the layer budget.
- The SVG stroke and bitmap pages have no pixels above threshold.
  Curved text uses the first subpath, including its closing segment.
  The previous fixed 16-step approximation has been replaced by
  bounded adaptive integration and tangents evaluated on the curve.
  Tests cover distance offsets, reversed paths, returns to ordinary
  text, nested baseline shifts, font fallback, fitted text lengths,
  decorated spaces and dashed joins across a closing point.
- All seven table pages, the three column pages and both footnote pages
  have zero pixels over that threshold. The table tests also check split
  rows, the precedence of shared borders, grid spans and diagonal rules.
  Wave borders use a solid stroke, matching the Haskell renderer.
- Word page sizes have a tolerance of 0.01 point. For the independent text
  check, the page number, word and four bounding coordinates rounded to
  0.1 point must all match. The comparison counts repeated words separately.
  Both editors produced the same **28,093 word boxes**. The Rust layout
  trace uses the same word grouping as `DocLayoutCheck`, including printed
  tab leaders, combined bounds for subscripts and line boxes for rotated text.
- A separate check compares **193,745 selectable glyphs** by page, text,
  direction and four coordinates at the same precision. All matched. These
  bounds come from each editor's actual page selections. A temporary
  adapter calls the original `paintPage` with completed section totals.
  It leaves the original page and word dumps unchanged.
- The copy check uses six regions per page. It compares clipboard text
  exactly, including newlines, and the ordered highlights at 0.1 point.
  **576 of 588** match the unmodified reference. The other 12 are in the
  mixed-styles and footnote fixtures. Rust intentionally keeps superscripts,
  subscripts and footnote markers on the source line. The test also runs
  the Haskell selection routine with the baseline of those smaller glyphs
  set to the surrounding line. All 588 match that comparison.
- The [DOCX comparison](../../tools/docx_parity.py) checks four equation
  rectangles against Haskell with a tolerance of 0.01 point per edge.
  Equation symbols are outside the selectable prose on these pages.
  A misplaced equation can pass a page-wide pixel comparison on its own.
- The mixed-style and inline picture pages have no pixels over the
  threshold. Double, thick, dotted, dashed and wavy underlines use the
  font's decoration metrics. A coloured underline leaves the glyph colour
  alone. The tests inspect the paths and styles separately from selection
  text and bound the segment count of a wave.
- `DocLayoutCheck` passes no section totals to the rasteriser. It draws
  an ellipsis where the completed Rust page has a count. Each of the
  three field pages has 44 pixels above tolerance in that footer. The
  original result stays in the table. A second Haskell rendering supplies
  the final section totals and agrees on all three pages with zero pixels
  above tolerance. Tests also exercise placeholders before pagination
  completes, field switches, section restarts, split instructions, legacy
  page markers and cached results when document properties are missing.
- [PDF selection](../../tools/pdf_selection.py) compares 42 synthetic
  one-page PDFs with the Haskell reader. It checks 2,561 character boxes,
  writing directions, baselines and sizes, then 474 sets of copied text
  and ordered highlights. The coordinate tolerance is 0.01 point. Cases
  include slanted text, tracking, superscripts, cropped and rotated pages,
  forms, composite fonts, ligatures and nonspacing marks. The PTY suite
  checks the OSC 52 bytes for copying `i`, `f` and `ffi` from a single
  font code with both silent and Kitty probe responses.
- All 69 decoded PDF image planes were within two channel levels of Haskell.
  A separate Poppler comparison passed 64 of 66. The outstanding inputs were
  the calibrated grayscale sample (`g_cal.pdf`, image 2) and the 16-bit RGB
  sample (`g_depths.pdf`, image 8). The PDF page fixtures include an
  unsupported-image placeholder. A match there does not imply JPEG 2000
  support.
- Both editors differed from resvg on four SVG fixtures covering colour,
  patterns, text and text paths. The upstream scripts print those external
  comparisons before the direct Rust/Haskell comparison. The two editors
  also differ from Poppler on some PDF pages. The parity targets use the
  Haskell rendering as their reference.
- [The SVG adapter](../../tools/svg_parity.py) adds the existing
  `glyphHinter` callback to a temporary copy of the Haskell comparison
  utility when its font record lacks `faceHinted`. The original utility
  otherwise fails on both text cases. The editor sources stay untouched.

## Word charts

`make docx-charts` builds both Word readers, checks the original 37
documents and runs [49 chart comparisons](docx-charts.tsv). The extra
[test driver](../../tools/docx_charts.py) changes only the cached chart
part in the three upstream chart packages. It measures a 496 × 320 region
at 96 dpi around the chart, including a narrow margin. The test also
checks all 294 copy regions, glyph and word positions, and page sizes.

The original bar, line and pie pages have zero pixels over the colour
threshold. The variants exercise smooth and broken lines, symbols, bar
grouping, legend placement, hidden entries, axis titles, two numeric axes,
logarithmic scales, bubbles, radar plots, exploded slices and two kinds
of combination chart. The latter have a column and a line series with
values two orders of magnitude apart. One shares a single scale and the
other has independent axes.

On 48 regions no pixels exceed the threshold against the unmodified
reference. Reversing the horizontal category axis in Haskell hides Q2,
Q3 and Q4. Rust checks collisions from left to right and keeps all four.
The 260 differing pixels are confined to that label band. A separate
Haskell rendering reverses the cached values and categories and keeps
the category axis in the ordinary direction. No pixels exceed the
threshold against this equivalent chart.

The [reader](../../src/formats/docx/chart.rs) accepts only embedded
literal and cached points. It caps a chart at 16 plots, 64 series, 4,096
values per series and 32,768 point slots in total. There are at most
200 major and 200 minor ticks per numeric axis, 512 text items and
16,384 glyphs. The parser charges paths and text to the document budget.
The tests include oversized cache indices, an excessive combined point
count and tiny tick intervals. Date formats, elaborate number patterns,
gradients, dense plots and uncommon combinations may still differ.
Mixing pie or radar plots with other types gives a placeholder.

## Editor artwork and graphical menus

The [asset notes](../../assets/README.md) describe how to refresh the
original CMeDit files. `make check-artwork` checks the bundle against the
sibling checkout. The comparison covers 433 file names and 231 rasters,
including the parent-directory arrow, file-type lettering and Git marks.
The Rust tests also compare the 18 tool-button images against the original
Workshop atlas at four panel sizes.

`make terminal-artwork` exercises the optimized editor in private Kitty
and Ghostty windows. It checks actual screen pixels as well as terminal
traffic. This catches a page hidden under an opaque text row, a stale
folder placement after a full-screen erase, a palette covering a menu,
and old mouse-report bytes appearing after leaving picture editing.
The native X11 and Wayland tests use the same PDF and DOCX fixtures.
For the two terminal themes, the compositor reads the host's palette and
background. The test checks actual pixels against those replies in the
text area, menu bar, dropdown, Settings switches, Git tooltips and scrollbars.
It clicks Word wrap and a named theme in Settings and verifies both
values in an isolated configuration file. The mixed-script case includes
CJK, combining marks, joiners and a private-use code point. It verifies
continuous pixel coverage after scrolling by a fraction of a row, clicks
on a row containing the unsupported symbol and checks the saved bytes.
Kitty also runs this case at 160% editor zoom. The terminal cursor is
hidden when the graphical row paints the caret.

The folder tests open a cell menu part-way across a selected folder.
They compare the exposed strip to the original, allowing at most one
channel level of GPU rounding on Kitty and Ghostty, and require an exact
match across the whole grid after Escape. A partly covered Kitty tile
keeps its upload and uses up to four cropped placements.

`make terminal-sixel` runs the same test with exact pixel comparisons
in XTerm, configured for VT340 and 256 registers. Sixels share the cell
surface. Repainting a selection background can erase the icon, so both
the folder and the embedded terminal check for changes beneath each
image. The test moves focus to the explorer and back, cuts and restores
the item, toggles Details, and scrolls to the end and back. Plain
background pixels in the antialiased name are transparent, preserving
the terminal's original colour even when the palette lacks that RGB.

`make terminal-sizes` repeats the dropdown check at 9, 10, 11, 12 and
13 points. It passed at all 15 combinations of terminal and font size.
The XTerm test locates the selected icon using cursor addresses and the
dimensions in the Sixel headers. All ten Kitty and Ghostty mixed-text
cases also passed. Each clicked the intended source line after a partial
scroll and verified the whole saved file.

`make parity-sixel` compares 36 byte streams to `Cmedit.Gfx`, including
partial bands, transparency at alpha 127 and 128, and all 252 registers
in the 6 × 7 × 6 cube. The [encoder](../../src/render/graphics/sixel.rs)
samples each pixel once and retains six rows of indices and sparse
colour masks while generating the output.

These checks cover selected interactions and sizes. Font availability
and antialiasing vary by host. Joined emoji may still appear as separate
glyphs. The four-face, 20 MiB fallback limit is unchanged.

## Fonts and input limits

The local outline scan read 483 faces from 458 files, checked 2,975,869
glyphs, and found no invalid outlines. It skipped a bitmap-only emoji
face. One Quicksand bounding box was outside tolerance. Two of 2,349,926
CFF advances disagreed with the fonts' own metric tables. The AFM
comparison matched all 87,651 widths tested.

FontTools independently reproduced these three differences on the installed
files. Quicksand Light glyph 666 (`second`) declares horizontal bounds of
46–321 units. Both readers computed 44–325 from its component outlines.
The two width differences are the `.notdef` glyphs in StandardSymbolsPS
and D050000L. Both charstrings declare 1,000 units while the horizontal
metrics tables specify 250 and 278 respectively.

The TrueType check compared vertical coordinates at 8, 12, 14, 17 and
22 pixels. All 1,670 font and size combinations agreed. Both readers found
no hint program in 486 of those combinations. All 2,723,887 glyph results
in the remaining combinations matched exactly. The installed fonts affect
the sample count. The full sweep excluded the bitmap-only emoji font.

The malformed Word suite finished all 34 hostile inputs and all 222 mutated
documents within the per-case deadline. Rust declined three hostile inputs
(a corrupt ZIP, a truncated member and an oversized body) and 128 mutations.
The tests check that processing stays bounded. They cannot establish visual
accuracy for the remaining malformed files.
The two large, valid auto-fit table fixtures must render through the final
page within the 96 MiB display list budget. Pages can share identical runs
of glyphs at different positions. The lookup retains up to 256 candidates
and is discarded before publishing each page.

## Word layout measurements

Five alternating runs on Linux compared commit `ec42902` with the selection
and layout changes. Both releases used the same layout-only timing around
`Book::open`. Peak resident memory covers the entire child process. Neither
measurement includes painting. The [raw samples](docx-layout.json) and
[benchmark](../../tools/docx_layout_bench.py) cover these specific fixtures.

| Auto-fit tables | Pages | Earlier median | New median | Earlier peak RSS, median | New peak RSS, median |
| --- | ---: | ---: | ---: | ---: | ---: |
| 230 large tables | 2,770 | 1,131 ms | 1,008 ms | 176.9 MiB | 86.4 MiB |
| 1,440 smaller tables with prose | 1,289 | 487 ms | 410 ms | 77.0 MiB | 42.2 MiB |

Build `cargo build --release --example docxcheck` and run
`python3 -B tools/docx_layout_bench.py --runs 5`. For paired results,
pass `--previous` and the path of a saved `docxcheck` binary with
`DOCX_LAYOUT_ONLY` support. The earlier build in this comparison had
only the layout-only print and return added to the existing example.

## Scanned PDF measurements

`make pdf-raster-bench` runs the [scan benchmark](../../tools/pdf_raster_bench.py).
It generates fine lines, bars and gradients, then renders at 144 dpi through
the same page adapters used by the fixture comparisons. Each run must
produce the same RGBA bytes in Haskell and Rust. Page preparation plus
raster time excludes writing the file. Linux `wait4` measures the peak RSS
of the whole process.

The [recorded medians](../benchmarks/pdf-raster.json) are from five runs
per input on the same Intel i9-10850K, CPUs 2–5, using Cargo release and
GHC `-O2 -threaded`. The order rotates with each run. These measurements
are specific to the generated pages.

| Scanned image | Rust | Haskell | Rust peak RSS | Haskell peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Grayscale, 3,072 × 4,096 | 176 ms | 402 ms | 47.0 MiB | 372.1 MiB |
| RGB inset, 3,072 × 4,096 | 27 ms | 266 ms | 40.9 MiB | 173.1 MiB |
| RGB landscape, 2,400 × 1,800 | 49 ms | 136 ms | 33.5 MiB | 203.1 MiB |

The same run includes a release adapter from before the image changes
(`--previous`). Its pixels exceeded the 15% threshold on 15–24% of the
page. Its median peak RSS on the landscape page was slightly lower at
32.8 MiB. The port now stores at most 8 million pixels per image using
600 dpi of the placed size. An existing decode budget also counts the
unreduced source and masks. Repeated uses at larger sizes can exhaust
that budget, in which case an available lower-resolution copy is reused.

## PDF selection measurements

`make pdf-selection` builds the release adapter. On Linux, run
`python3 -B tools/pdf_selection_bench.py` to measure a dense text layer
with 168,000 characters. Pass `--previous` and the path to an earlier
`pdfselect` build to alternate the two. The timer includes process start,
loading fonts and preparing the selection data. It stops before the
character dump. The check requires identical glyph output in every run.
Peak memory comes from `VmHWM`. This workload omits painting and measures
the selectable text layer independently of rendering speed.

## Reproduce

The Rust build has no online dependency. The optional comparisons also need
the reference sources, GHC, Python with NumPy and Pillow, ImageMagick
including `magick` and `compare`, resvg, librsvg tools, Fontconfig's
`fc-match`, Ghostscript and Poppler utilities. The icon and font sweeps read the system collections.
The PDF image corpus generator needs a test environment where ImageMagick
can write PDF. No system configuration is changed by the targets.

```sh
make verify-rendering
```

The individual commands are `make svg-parity`, `make svg-icons`,
`make pdf-parity`, `make pdf-selection`, `make pdf-images`, `make docx-parity`,
`make docx-charts`, `make docx-hostile`, `make fontcheck` and `make hintcheck`. The last one
checks the bundled and selected system faces. To extend that run to the
installed TrueType set, run `python3 -B tools/hint_parity.py --reuse --all`.

Compare the generated `target/svgcheck/parity.tsv`,
`target/pdfcheck/parity.tsv` and `target/docx/parity.tsv` with the tables
linked above. The generated images stay under `target`. The interactive
checks, including scrolling, keyboard navigation, clipping and restoring
the terminal, are covered separately by [the PTY and window tests](README.md).
