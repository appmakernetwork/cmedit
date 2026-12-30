# File formats in the CMeDit release candidate

[Interactive results](comparison.html) · [Full tables](measurements.md) · [CSV](measurements.csv) · [Method, validation and reproduction](method.md)

**Lead with faster picture exports and lower memory use on large files.**
On four Linux cores, converting a 10.5 MP bitmap to PNG fell from 328 ms
to 44 ms. The file shrank by 27% and every pixel matched. A 6.8 MP
lossless JPEG XL decoded to RGBA in 328 ms, down from 1.36 seconds.
Building an editable 432,000-row table took 74 ms and 39 MiB at peak,
down from 244 ms and 63 MiB.

For everyday JPEG and PNG opens, see the [follow-up study](../opening/README.md).
It compares full-resolution output with Rust image libraries, measures
time to the first complete picture against terminal viewers and checks
SVG accuracy against independent engines at multiple sizes.
The [subsequent picture study](../pictures/README.md) covers the revised
SVG renderer, PNG decoder and terminal transfers. Use it for current
picture comparisons.

## What changed

The comparison uses optimised builds of Rust commit `b5f9d45` and the
working tree on 30 December 2026. The main results are medians of 12
fresh processes with warm files on the same Linux host. For a clear
change we required at least a 10% difference in the median and the
same direction in at least 10 paired rounds.

**The same 50 of 56 tasks got faster on one and four cores.** On four
cores all 50 finished earlier in every paired round. The six mixed
results were four JPEG decodes and two PNG decodes. Peak memory fell
on 27 tasks on four cores and 28 on one. No main task met the slowdown
or higher memory threshold. Smaller changes still matter. The
transparent window PNG used about 0.5 MiB more peak memory.
The Linux executable grew from 12.25 MB to 12.43 MB.

| Comparison | Faster | Mixed | Slower | Lower peak | Mixed | Higher peak |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fastest external tool, four cores | 38 | 7 | 8 | 30 | 5 | 18 |
| Fastest external tool, one core | 35 | 8 | 10 | 29 | 4 | 20 |
| ImageMagick, four cores | 29 | 0 | 0 | 29 | 0 | 0 |
| ImageMagick, one core | 25 | 1 | 3 | 29 | 0 | 0 |

The first two rows compare CMeDit with the program that finished
fastest on each task, using that same program for memory. CMeDit was
faster on 34 of the 53 tasks at both CPU settings. ImageMagick
7.1.1-43 Q16 covered 20 image decodes and nine exports. The four-core
result held with both ImageMagick PNG compression settings. Several
tasks share a source image.

**JPEG export changes rank on one core.** The 10.5 MP PNG export
still fell from 329 to 85 ms. Large JPEG export fell from 516 to
272 ms, which put CMeDit behind ImageMagick at 166 ms and cjpeg at
66 ms. The 6.8 MP lossless JPEG XL took 1.16 seconds in CMeDit and
1.20 seconds in djxl. Much of CMeDit's improvement on four cores
comes from decoding independent tiles in parallel.

## Where the difference is visible

Each pair is **elapsed milliseconds / peak MiB** on four cores. These
examples include cases where dedicated tools led in time or memory.

| Task | Previous Rust | Candidate | Other programs |
| --- | ---: | ---: | --- |
| 10.5 MP BMP to PNG | 327.83 / 74.76 | 43.84 / 43.89 | ImageMagick level 1 668.57 / 129.60 · default 2,669.01 / 129.52 |
| 10.5 MP BMP to JPEG | 508.94 / 74.80 | 89.64 / 43.59 | ImageMagick 162.28 / 128.62 · cjpeg 64.86 / 32.04 |
| 24-frame GIF | 91.28 / 39.67 | 64.74 / 39.80 | ImageMagick 338.00 / 115.87 · FFmpeg 116.61 / 64.92 |
| Transparent WebP painting | 125.09 / 30.37 | 64.07 / 18.48 | ImageMagick 89.65 / 49.29 · dwebp 51.15 / 32.89 |
| 6.8 MP lossless JPEG XL | 1,362.74 / 90.21 | 327.61 / 39.46 | djxl 353.08 / 60.18 |
| 6.8 MP lossy JPEG XL | 273.31 / 90.78 | 218.31 / 90.48 | djxl 61.28 / 67.68 |
| SVG chart | 65.29 / 24.11 | 20.20 / 24.13 | resvg 30.85 / 24.02 |
| SVG with 2,250 curved paths | 449.65 / 19.25 | 341.87 / 19.47 | resvg 80.39 / 19.52 |
| DOCX to text | 10.43 / 6.92 | 6.48 / 6.86 | docx2txt 28.03 / 8.50 |
| 100-page PDF to text | 61.44 / 8.66 | 36.65 / 8.27 | pdftotext 52.47 / 17.97 |
| ODS, 108,000 cells | 105.35 / 13.52 | 35.06 / 13.46 | Gnumeric 211.92 / 39.16 |
| XLSX, 24,000 formulas | 42.01 / 17.88 | 26.52 / 14.91 | Gnumeric 185.10 / 39.66 |
| CSV, count 432,000 records | 240.88 / 19.23 | 53.28 / 19.29 | csvtool 113.51 / 6.25 · Miller 338.12 / 329.36 |
| Same CSV, editable grid | 244.21 / 63.19 | 73.63 / 39.04 | Editor builds only |
| Extract a 15 MiB ZIP member | 13.56 / 32.87 | 9.68 / 18.00 | 7-Zip 10.82 / 6.64 · UnZip 54.11 / 2.66 |

## What to say about exports

**A faster save can still produce a larger file than a dedicated compressor.**
For the 10.5 MP painting, CMeDit wrote 20.27 MB, down from 27.61 MB.
ImageMagick wrote 17.96 MB at compression level 1 and 17.41 MB at its
default level. The new file also reopened faster with the same CMeDit
decoder, 66.61 ms versus 136.35 ms. At 1280 × 1014 pixels the trade-off
reversed. The new PNG took 10.97 ms to reopen versus 9.33 ms, although
it was smaller and saved 41 ms on export.

The JPEG encoder kept the previous bytes at quality 90 with 4:4:4 sampling.
For the large painting the decoded RGB PSNR was 44.63 dB in CMeDit,
44.53 dB in cjpeg and 44.23 dB in ImageMagick. On four cores CMeDit
used 291 ms of CPU time to finish in 90 ms, against 193 ms of CPU
time in ImageMagick and 65 ms in cjpeg.

The [bundled illustration](../../../assets/workshop.png) was a tougher
compression test. Enlarged to 10.5 MP, its PNG took 59 ms to write in
CMeDit versus 1,073 ms with ImageMagick's default compression. ImageMagick
wrote 3.03 MB and CMeDit wrote 8.54 MB. These are medians of six runs
on four cores. Both Rust builds produced the same size on that illustration.

## What stays in memory

A peak includes the work needed to load the document. A separate
allocation counter measured the Rust heap still occupied after opening
each file. The six-column orders CSV fell from **56.34 to 35.56 MiB**.
The 3.1 million short lines fell from 21.95 to 15.74 MiB. The XLSX and
ODS sheets of saved values each fell from 2.85 to 1.49 MiB.

None of the 47 files held more heap after loading. All 282 measured
closes across both builds returned to the warmed starting count. In a
separate run with nine documents open together, the live heap fell from
about 114 to 86.4 MiB. It returned to the idle count after every cycle,
including successful exports and interrupted writes.

## From launch to the first edit

A Linux PTY ignored every probe. The clock stopped when the inserted
λ first reached the terminal. All four programs then saved, and every
byte matched. These are **milliseconds / peak MiB** to that first edit.
They include starting the editor, loading the file and handling input.
They exclude the terminal emulator's paint time.

| File | Previous Rust | Candidate | Vim | GNU nano |
| --- | ---: | ---: | ---: | ---: |
| 2.6 KiB text | 3.48 / 7.80 | 2.23 / 8.02 | 2.73 / 6.44 | 9.28 / 3.19 |
| 8 MiB log | 14.09 / 17.13 | 9.66 / 17.15 | 18.76 / 15.53 | 46.86 / 16.20 |
| 3.1 million short lines | 27.61 / 30.70 | 14.80 / 24.47 | 101.91 / 34.10 | 273.73 / 291.20 |

For the 8 MiB log CMeDit used slightly more memory than either editor.
Once the log was open, median typing latency was about 0.14 ms in both
Rust builds. In the formatted reader, 6,000 DOCX paragraphs reached a
usable screen in 12.7 ms, down from 18.3 ms. A separate graphical Word
page reached the terminal in 32.8 ms, down from 37.1 ms.

**Opening and typing have different costs.** In the 32 MiB, twelve-column
CSV the first editable frame fell from 218 to 141 ms. Median typing in
the last cell rose from 0.219 to 0.366 ms. The [follow-up](measurements.md#typing-follow-up)
found no consistent change there. CMeDit opened this table sooner in
all 48 additional pairs. Last-cell typing was slower in 10 of 24 pairs
on four cores and nine of 24 on one.

The dense line index has a measurable cost after opening. On the file
with 3.1 million short lines, median typing rose from 61 to 72 µs on
four cores and from 63 to 75 µs on one. That increase appeared in 43
of 48 additional pairs. The index saved 6.2 MiB while the file was open.

## Priorities after release

1. **Lossy JPEG XL and curved SVGs.** On four cores the large lossy
   image took 3.6 times as long as djxl. The path drawing took 4.3 times
   as long as resvg. The two Rust builds rendered identical pixels.
   Antialiasing differed from resvg by a mean of 1.23 levels per RGB channel.
2. **Optional smaller PNGs.** Keep the quick export for interactive work.
   Evaluate a slower compression option on screenshots and illustrations.
   Include both encoded size and the cost of opening the file again.
3. **Streaming where no editing is needed.** The large ZIP extraction
   dropped from 32.87 to 18.00 MiB, but 7-Zip used 6.64 MiB and UnZip
   used 2.66 MiB. CMeDit still holds the entire decompressed member.
   Similarly, counting CSV rows uses more memory than csvtool because the
   editor prepares a text buffer first.

## Release checks

Both optimised builds produced the same bytes for direct conversions,
decoded images and JPEG exports, and the same decoded pixels for PNG
exports and page renders. The candidate also fixes a clipped PDF scan
that could appear blank and a Word page count that could revert to a
line number after reflow. Blank pages are excluded from the speedups.

The full project verification, extended parity and rendering suites passed
their acceptance criteria. Four SVG comparisons with resvg and two PDF
image planes with Poppler still exceed the project's comparison tolerances.
These measurements use Linux. The Windows targets passed a cross-build
check. Native Windows and macOS performance remains unmeasured.

## How to check the results

The [method](method.md) describes input generation, exact commands, output
checks, resource limits, previous test failures and remaining coverage gaps.
Timings include process startup and writing the complete output to a memory
filesystem. A specialist can write fewer channels or perform less decoding
work. A program with higher internal colour precision can do more. The office
comparisons include starting each command with a fresh profile and check
extracted text, cells or formulas. They say little about a running GUI.

The [full tables](measurements.md) cover the remaining cases, including
the [bundled artwork](measurements.md#bundled-artwork) and
[retained heap](measurements.md#heap-usage-per-document).
Use the [interactive comparison](comparison.html) to switch CPU budgets,
compare CPU time with wall time, examine memory and output sizes, and
expand individual rows for the middle half of the observed timings.

| Raw data | Contents |
| --- | --- |
| [Four cores](four-cores.json) · [One core](one-core.json) | Tool versions, commands, build and input hashes, validation details and every sample. The one-core file also records allocations and closes. |
| [Second image source](artwork.json) | Six rounds using the repository's workshop artwork in place of the painting |
| [First edit](pty-editors.json) · [Text](pty-text.json) | Vim and nano comparison, text opening, typing and saving |
| [CSV](pty-table.json) · [Wide CSV](pty-wide.json) | Editing at opposite ends of a table and beside a large quoted cell |
| [Typing follow-up](key-latency.json) | Another 24 pairs per CPU setting on all six text files and both CSVs |
| [Readers](pty-readers.json) · [Page views](pty-pages.json) | Formatted text, graphical pages and uploaded pixel hashes |
| [Scanned PDFs](pdf-scans.json) · [DEFLATE](inflate.tsv) | Separate checks of the internal rasteriser and inflater |
