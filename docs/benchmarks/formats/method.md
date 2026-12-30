# File format benchmark method

[Release findings](README.md) · [All measurements](measurements.md) · [Interactive results](comparison.html)

The starting point is Rust commit `b5f9d45f00e0769d8bc342dc9469f5258e8991f8`.
Both builds report CMeDit 0.18.1. The candidate includes the local changes.
Use the source and executable SHA-256 values in the results to identify it.

The main run has 56 tasks on 47 files. There are 93 external comparisons
across 53 of the tasks. Three have editor-specific outputs. Each CPU setting
also includes six tests reopening exported PNGs. That gives 217 timed
commands per round and 2,604 samples per CPU setting. The same 47 file
hashes and all 217 output hashes matched between settings. We timed 27
external command-line programs. The recorded tool inventory also includes
`cjxl`, which generates inputs. Vim and GNU nano run in a separate suite.
The [workloads and commands](../../../tools/format_bench.py),
[file generators](../../../tools/format_fixtures.py) and
[output checks](../../../tools/format_outputs.py) are in the repository.

The host ran x86-64 Linux on an Intel Core i9-10850K. The four-core runs
used logical CPUs 2, 3, 4 and 5 on separate physical cores, leaving their
SMT siblings outside the affinity set. The serial runs used CPU 2.
The CPU frequency governor was `powersave`, with clock speeds free to vary.
The timing runs excluded concurrent builds and test suites. The measurements
represent this machine with the input already in cache. Disk speed, CPU
frequency, terminal emulators and the cost of starting other tools vary.

## What each comparison does

The painting starts at 1280 × 1014. The large BMP, JPEG, PNG and Netpbm
files use a 4096 × 2560 enlargement. The large JPEG XL cases use 3071 ×
2213 pixels so the image ends partway through a tile. These enlargements
retain the source's spatial correlations and have less fine detail than a
native high-resolution photograph. The other inputs include a translucent
2229 × 1541 painting, a 1920 × 1080 simulated application window, 1024 ×
768 random RGB pixels and a 640 × 507 animation. The second artwork run
substitutes a different source for the painting and uses the same resampling.
Expand a row in the interactive comparison for the input size and timing range.

| Task | What reaches the output | Peers and checks |
| --- | --- | --- |
| Raster decode | Full-size pixels. The JPEG preview is separately labelled. | ImageMagick 7, libjpeg-turbo, Netpbm, dwebp and djxl. Compare dimensions and every channel, including alpha. |
| Animated GIF | All 24 frames composited in order | ImageMagick with `-coalesce` and FFmpeg with frame duplication disabled. Compare a digest over the full frame sequence with Pillow. |
| PNG export | BMP, PPM or WebP input through to the last PNG byte | ImageMagick and Netpbm at compression level 1, plus ImageMagick with default compression. The two ImageMagick commands force the same 8-bit RGB or RGBA and strip metadata. Check all decoded pixels against the input. File size and subsequent decode cost are separate measurements. |
| JPEG export | BMP input to quality 90, 4:4:4 JPEG | ImageMagick and cjpeg. Check sampling and dimensions. Record decoded RGB error and PSNR, since a quality setting alone does not guarantee the same image. |
| SVG, SVGZ and PDF | A rendered PNG, including its encoding time | resvg, librsvg and Poppler. The SVG and PDF charts use the same 1224 × 1584 pixel grid, with PDF at 144 dpi. Test 2,250 curved paths against resvg separately. |
| Documents | The same 4,000 paragraphs as RTF, DOCX, ODT, EPUB or 100 PDF pages | Pandoc, UnRTF, docx2txt, odt2txt, LibreOffice and pdftotext as applicable. Check all 76,000 words in order, ignoring whitespace and the UnRTF banner. This tests extraction. The separate terminal suite covers reading and page display. |
| Plain text | An 8 MiB Unicode log and a file with 3,145,728 short numeric lines, each to stdout | iconv checks the same input and produces identical bytes. CMeDit also prepares an editable text buffer. |
| Workbooks | The selected sheet as CSV | Compare every decoded cell with generated answers. Gnumeric uses `--recalc`. xlsx2csv reads saved values. The calculation case has 24,000 uncached formulas. |
| CSV | Count 432,000 logical records, normalise CRLF, or construct an editable table | Miller and csvtool count records. CMeDit visits every decoded field. dos2unix checks the line-ending conversion. The editable index is an editor-only workload. |
| ZIP | List 30,000 files or extract every member to stdout in order | Compare paths and sizes with the ZIP directory. The CMeDit listing includes a directory tree. UnZip and 7-Zip extraction must match the original member bytes exactly. |

The saved-value XLSX and ODS sheets each hold 18,000 rows of six cells,
including commas, quotes, ampersands and Māori text. The recalculation test
has 8,000 rows with a product, a two-cell sum and a conditional string per
row. The CSV input repeats the orders 24 times with CRLF endings. The ZIP
extraction tests cover a dozen 1 MiB stored and deflated members, then one
deflated member containing 15 MiB of seeded random data.

The six-sheet stress cases deliberately cross the workbook calculation limit.
Sheet three contains the last 2,000 of 50,000 eligible formulas. Both editor
builds must report 94,000 uncomputed formulas and preserve all the blanks.
A tool computing all 144,000 would be doing different work, so these cases
compare the two editor builds only.

## How to read the numbers

Results report medians over 12 rounds, with inclusive first and third
quartiles for elapsed time. For a repeatable improvement we require a
median at least 10% below the reference and a lower value in at least 10
of the 12 paired rounds. Apply both tests in reverse for a slowdown.
This is a practical reporting threshold. The observations share files and
a host, so the counts do not estimate performance across all documents.
The supplementary artwork run uses six rounds.

We checked sensitivity by removing the same round from every program in
turn, recomputing medians and applying the same rule to the remaining
11 pairs. All 50 four-core improvements over the baseline stayed in
the faster group. On one core the noisy PNG moved across the threshold
in one or more of those checks. With the fastest external program selected
again each time, the classifications that could change were lossless
JPEG XL of the application window and the large ZIP member on four cores,
and lossless WebP of the window on one core. The one-core ImageMagick
comparison was sensitive on the transparent painting WebP and the
smaller painting JPEG export. All published figures retain all rounds.

- Wall time covers a fresh process from fork through exit, including input, work
  and complete output to a regular file on tmpfs. No pipe consumer, display,
  fixture generation or output hashing is on the clock. The parent opens the
  output first. `dos2unix` reads from the open input on stdin. These are
  warm-cache measurements with no disk durability requirement.
- The same [small C launcher](../../../tools/decoder_rss.c) calls `wait4` for each
  command. CPU time combines user and system time across threads. Peak resident
  memory is the Linux high-water mark in KiB, converted to MiB. It includes
  program startup, libraries and output buffers. When a command launches helpers,
  the high-water mark can be lower than the total across processes running at the
  same time.
- The [adapter](../../../examples/format_io.rs) calls the actual reader, renderer
  or encoder in each Rust build. Rich text, workbook, ZIP listing and plain
  conversion use the shipped `--convert` command. The full JPEG case explicitly
  requests all samples. The preview case gives all decoders the same 2048 × 1280
  output target.
- ImageMagick and CMeDit produce four bytes per pixel on the raw comparisons. Some
  specialist tools emit RGB or grayscale, with a short PNM or PAM header. The
  verifier expands these outputs to RGBA outside the timed process. Program
  startup, differing output volumes, decoder features and internal colour
  precision all affect results.
- Decoding checks require exact alpha. For these fixtures the RGB comparison
  is exact against Pillow for JPEG, PNG, WebP, GIF, BMP and Netpbm, and
  against the original pixels for lossless JPEG XL. The lossy JPEG XL and
  rasterised chart checks allow a mean absolute RGB error of one level
  and a maximum of two per channel. Curved SVG edges allow a mean of five
  against resvg. JPEG export allows a mean of 12 against the source.
  These limits use 8-bit samples. The recorded errors and JPEG PSNR
  describe pixel differences and do not assess perceived image quality.
- Each command has one untimed run per task for validation. The order rotates on
  each repetition. Every timed output must match that tool's initial SHA-256. For
  each job the two editor outputs must agree byte for byte, except that PNG files
  are compared by their decoded pixels. The candidate reader reopens both writers'
  PNG exports in a separate paired run. The reopen clock stops after emitting
  RGBA, so smaller files can still cost more to decode.
- Each invocation gets a fresh home, configuration, cache, state, temporary and
  runtime directory. LibreOffice starts headless with a new profile for each
  conversion. These figures include that cost and do not predict performance in an
  already running office suite.
- The two-build editor sessions alternate the two executables on real Linux PTYs.
  Text, tables and readers ignore probes. The graphical page tests answer Kitty
  probes and stop the opening clock on the first complete RGBA upload. The driver
  checks the uploaded pixels and observes memory for another 500 ms. Emulator
  painting and real display latency are outside the clock.
- The PTY and conversion suites serve different purposes. PTY inputs include
  an ASCII log of about 8 MiB, the short numeric lines with an extra marker,
  a 32 MiB CSV with twelve columns and a separate CSV containing one 8 MiB
  quoted field. The reader sessions use 6,000 paragraphs and 30 Page Down
  keys per file. Comparing the two builds on the same input avoids
  treating a conversion time as the time to an editable screen.
- The first 12 pairs showed variable last-cell typing times in the 32 MiB
  CSV and a small increase on the short numeric lines. We repeated the
  two CSV sessions and all six text sessions in a separate [follow-up](key-latency.json).
  It used 24 pairs per file on CPUs 2–5, then 24 on CPU 2 alone, with
  identical executable and input digests. The follow-up records 768
  additional sessions. Its timing table lists the median of the individual
  session medians and counts how often the candidate took longer.
- A [first-edit comparison](../../../tools/format_editors.py) adds GNU nano and
  Vim. A 120 × 40 PTY ignores all probes. As soon as the first line contains
  `BENCHMARK`, the driver sends a λ, first entering insert mode in Vim. It stops
  the clock when the UTF-8 bytes for λ first reach the terminal. It then saves,
  exits and verifies that the file is exactly λ followed by the original contents.
  These timings include the first edit. The other PTY opening times stop at the
  first usable frame. PTY memory readings come from the editor's own Linux process
  status. Vim starts with `-N -n -u NONE -i NONE --noplugin` and nano with
  `--ignorercfiles`.
- A separate [allocation probe](../../../examples/format_memory.rs) uses the
  existing Rust test counter on one CPU. It opens each input through
  `file::open_view`, preparing an editable CSV table or the first worksheet where
  applicable. It warms process-wide tables once, then opens and drops a document
  three times. The counter measures requested heap bytes, excluding stacks,
  allocator overhead, shared libraries and later rendering. Requested totals count
  each new allocation or reallocation in full. Retained bytes measure the live
  difference while the document is open. The final counter must return to its
  initial value after each close. The instrumented binary stays out of the timed
  runs.

## Implementation and limits

- Large supported BMP and binary Netpbm files are read in row batches. GIF expands
  LZW codes directly into batches of palette indexes. Lossy WebP keeps four
  macroblock rows and reuses the destination for alpha. Independent JPEG XL groups
  can write a final eight-bit canvas without holding full colour planes. More
  involved frames keep the layered path.
- PNG filters and compresses reusable scanline batches. Photographic residuals can
  share a literal Huffman tree within a band. Dictionary blocks still use 32 KiB
  windows. JPEG computes several transform outputs at once, preserving summation
  order, and writes the entropy stream in image order. Both writers use at most
  four cores with bounded buffers.
- The text buffer indexes UTF-8 in 32-byte blocks. A leaf holds at most 4 KiB.
  With more than 256 newlines it stores 128 cumulative counts and resolves a line
  within one block. Other leaves keep direct byte offsets. CSV walks rope chunks
  once to find field boundaries, stores up to seven field offsets inline and
  allocates the extra line index only for multiline records. When the row array
  would double past the physical line count plus 32 rows, the table caps that
  allocation. This leaves room for edits within the one-million-row limit.
- Office readers group attribute scans and styled runs. Pending formula text
  shares storage and obeys the workbook-wide attempt limit. Large deflated ZIP
  members use a 64 KiB input window.
- PDF text extraction reuses a bounded glyph cache and sorts references to
  positioned glyphs. Opaque rectangles avoid repeated coverage work. A clipped
  scan can now use the last available layer by recalculating horizontal weights.
  The old build could return a white page on two scan fixtures. Those blank
  outputs are excluded from speedup claims.
- In Word page view a long opening message could replace the real page count with
  the text reader's line status. A regression test checks the graphical count and
  zoom after reflow. The 12 MP PNG cancellation test now sends Escape once the
  neighbouring file contains data. It verifies the original timestamp and bytes,
  cleanup of the actual Rust temporary file, and a successful subsequent save. The
  old fixed delay could exceed the entire export.

## Independent checks and limitations

The [rendering suite](../../parity/rendering.md) uses Haskell and
independent renderers. Its tolerances are separate from the exact pixel
checks between the two Rust builds.

The final `make verify parity-extended` and `make verify-rendering` runs
passed. During earlier runs the Haskell retouch oracle exited once with
SIGSEGV, and a folder drag replay missed a status update once. The drag
check passed three immediate reruns and the full suite. The terminal signal
test needed a shorter private directory for its control socket. The Word
page status and PNG cancellation fixes are described above.

The final checked build also completed 105,600 file mutations starting
at seed 1,200, 40,000 text cases and 400 editor sessions of 500 steps
each. The editor exercised 387 raster jobs. The separate 600,000-step
soak passed its live memory and allocation checks. These tests check
resource limits and robustness. They do not establish support for every
variant of each format.

- The 38 image decode, export and render jobs gave the same output bytes with one,
  two, three and four available cores. Preventing helper-thread creation in 18
  separate jobs also preserved the output. Sixteen early pipe closures returned
  write errors without hanging.
- A separate stress run kept nine documents open together, exported a PNG and a
  JPEG, exercised two short writes and dropped the documents. Both Rust builds
  returned to the same live heap count after each of 12 cycles following warm-up.
  The [heap table](measurements.md#heap-usage-per-document) lists the nine files
  and adds up their independently measured retained bytes.
- Additional checks outside the timed suite covered 200 RGB and RGBA PNG exports,
  including 65,536-pixel rows, all three DEFLATE block types and images with
  repeated rows. Single-core and parallel writers agreed byte for byte. Pillow,
  zlib and the editor decoded the results. Both Rust builds agreed on output and
  exit status for 180 valid and 720 mutated ZIP files.
- The extended table replay compared 134,714 states in 10,032 sessions. It stopped
  252 sessions at the [known short-row difference](../../parity/README.md). Undo
  and cancellation preserve the original number of fields in the Rust editor.
- The 17 SVG fixtures and 2,404 installed icons stayed within the Haskell
  threshold. Both renderers differed from resvg on the four colour, pattern, text
  and text-on-path fixtures. A separate comparison of the two Rust builds found
  identical RGBA output and diagnostics on all 2,404 icons, the 17 fixtures and
  1,024 generated drawings.
- All 69 PDF image planes matched Haskell within two levels. Against Poppler 64 of
  66 met that threshold. Calibrated grayscale and 16-bit RGB remain exceptions.
  All 474 PDF selection checks matched across 42 pages.
- Page counts and sizes matched on all 37 Word documents. All 28,093 word
  positions and 193,745 selectable glyphs matched. Copy text and highlights
  matched directly in 576 of 588 tests. The remaining 12 matched when the
  comparison kept superscripts, subscripts and footnote markers on the source
  line, as CMeDit does.
- Font checks found no invalid glyphs. One Quicksand box and two CFF advances
  differed, and the scan skipped one font. All 2,724,032 hinted glyphs in the full
  comparison matched.
- The tests used Linux PTYs and software graphics replies. They do not measure
  display latency on real terminals, slow remote links or cold disk loads. Windows
  was cross-checked for compilation. There was no native Windows or macOS run.

The [DEFLATE microbenchmark](inflate.tsv) separately compares the raw
and zlib decoders in both Rust builds. CPU 3 ran seven alternating trials
per build and input family, each for at least 100 ms. The existing
[driver](../../../examples/inflate_bench.py) checks the bytes using zlib.
Throughput is decoded decimal MB/s. For DOCX this includes CRC checks on
each iteration. Peak KiB is the median process high-water mark checked
against a resident page walk. Output capacity is in bytes. This test
holds all outputs live together. It excludes the editor's surrounding
document and PNG readers.

## Reproduce

Run from the repository root on Linux. Cargo builds stay offline. The editor
gains no new dependencies. The benchmark needs Git, a C compiler, Python
3.12 or later, Pillow with JPEG and WebP support, and the programs for the
selected cases. The paired CLI run builds a disposable Git archive of the
baseline with the same adapters as the working tree. It leaves the checkout
on its current branch.

The painting is the same local 1280 × 1014 `Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg`
used by the project's image tests. Its SHA-256 is
`a2759458dbc9cf1150ddc8b5d16453aba4790ed6fe826c29f4cf59471d07e629`.
It is outside version control. Pass `--photo PATH` to use another file.
Without the painting the generator enlarges [the bundled workshop artwork](../../../assets/workshop.png).
This changes the raster inputs. Compare runs only when the fixture hashes match.

Install the desired tools or put their executables on PATH. This run used
ImageMagick 7 Q16, libjpeg-turbo, Netpbm, libwebp, libjxl (including cjxl
for generating the corpus), FFmpeg, resvg, librsvg, Poppler, Pandoc,
UnRTF, docx2txt, odt2txt, LibreOffice, iconv, Gnumeric, xlsx2csv, Miller,
csvtool, dos2unix, UnZip, 7-Zip, GNU nano and Vim. Exact commands, executable hashes,
reported versions, toolchain and fixture digests are in the JSON. Some
Debian tools were run from packages extracted under a disposable prefix.

Choose available CPU IDs on different physical cores and a temporary
filesystem with enough room. Use a quiet machine. Remove `--strict` to skip
unavailable command-line peers and omit `--editors` to skip Vim and nano.
`--only webp png-large-out ods member` selects a small subset for a single
command-line run. The optional PTY run uses the original DOCX, PDF and SVG
fixtures from the read-only Haskell reference tree via `REFERENCE`. This run
used a separate copy of `1e53628578340a36313523f6e1e412bd35679c7b` with
the built reference executable. Use a short private `TMPDIR` on tmpfs so
each editor can bind its Unix socket. A deeply nested temporary path can
disable shell integration. The benchmark driver isolates the editor home,
documents and XDG directories. The PTY drivers also leave the real clipboard
and shell startup files alone.

```sh
(
set -e
out=target/my-formats
export TMPDIR="$(mktemp -d /tmp/cm.XXXXXXXX)"
export REFERENCE="${REFERENCE:-../cmedit-haskell}"
python3 -B tools/test_format_bench.py
make format-bench FORMAT_BENCH_FLAGS="--strict --cpus 2,3,4,5 --preflight"
make format-bench FORMAT_BENCH_FLAGS="--strict --cpus 2,3,4,5 --runs 12 --output $out/four-cores.json"
make format-bench FORMAT_BENCH_FLAGS="--strict --cpus 2 --runs 12 --retention --output $out/one-core.json"
make format-bench FORMAT_BENCH_FLAGS="--cpus 2,3,4,5 --runs 12 --editors --pty-dir $out"
make format-bench FORMAT_BENCH_FLAGS="--strict --cpus 2,3,4,5 --runs 6 --photo assets/workshop.png --only jpeg png png-large webp webp-ll jxl jxl-ll jxl-tiles png-photo-out png-large-out jpeg-large-out --output $out/artwork.json"
python3 -B tools/format_report.py "$out"
rmdir "$TMPDIR"
)
```

The [synthetic PDF scans](pdf-scans.json) use the existing PDF driver,
NumPy and the optimised Haskell adapter. Build `pdfcheck` in release mode
and run `taskset -c 2-5 python3 -B tools/pdf_raster_bench.py --runs 5`.
The driver times scene creation and rendering, and requires identical
image hashes. Its internal times exclude output encoding and process
startup. They are separate from the Poppler command-line measurements.

To repeat the typing follow-up, use the same short temporary directory
and reference setup as above. Keep the additional results in separate
directories. The two commands below include the readers and page tests
as well. Only the table, wide-field and text results contribute to the
follow-up. Compare the `last_p50_ms`, `move_p50_ms` and `type_p50_ms`
fields in `pty-table.json`, `pty-wide.json` and `pty-text.json` respectively.

```sh
make format-bench FORMAT_BENCH_FLAGS="--cpus 2,3,4,5 --runs 24 --pty-dir target/extra-four"
make format-bench FORMAT_BENCH_FLAGS="--cpus 2 --runs 24 --pty-dir target/extra-one"
```

To repeat the DEFLATE measurements, build the example with
`cargo build --offline --release --example inflate_bench` in each source
tree. Then run the following from the candidate checkout. Both paths
name the corresponding optimised `inflate_bench` executable.

```sh
taskset -c 3 python3 -B examples/inflate_bench.py "$before" "$current" --runs 7 --ms 100
```

The SHA-256 digests of these two binaries were
`609e8b53c22f2d22b7deb4577483d90fa6e37728d1e7f5718767d92a33aed137`
and `5592b4dd55a96324544c9a69dda148e093ba2e605e895b0fab61a165674b1762` respectively.

To check the recorded files without running the editors or other programs,
use the following commands. They recompute medians and quartiles, check
the paired hashes and verify that the generated views and
[spreadsheet](measurements.csv) match the records. In the CSV, filter by
`suite` and `operation` first. Each row describes one program and task.
Blank entries are unmeasured. Encoded size applies to exports and renders.
The heap columns use bytes and belong to the allocation probe alone.
Reproducing the semantic output checks requires running the tools again.

```sh
python3 -B tools/format_bench.py --check docs/benchmarks/formats/four-cores.json
python3 -B tools/format_bench.py --check docs/benchmarks/formats/one-core.json
python3 -B tools/format_bench.py --check docs/benchmarks/formats/artwork.json
python3 -B tools/format_report.py --check
```
