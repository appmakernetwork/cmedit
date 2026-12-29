# CMeDit Rust release measurements

The [interactive comparison](comparison.html) shows timings and memory for
the Rust port at `c2e011d` and the CMeDit 0.17.0 executable in the Haskell
`378ba67` checkout. The two programs ran on the same Intel Core i9-10850K
Linux host on 15 December 2026, restricted to CPUs 2–5. The raw files
record executable hashes. Rust was built with `cargo build --release`.
The [coverage map](../../parity/README.md) lists differences between the editors.

**Rust used 69.1–83.2% less resident memory at the first usable frame**
across five text files and a CSV. Haskell took 3.8–5.8 times as long to
reach that frame. Compared with the earlier Rust release, these changes
added roughly half a MiB at open for ordinary text. The largest improvement
within Rust was editing next to a very wide quoted CSV field.

## Text and tables

Each pair is **Rust / Haskell**. Times are milliseconds and memory is MiB.
RSS measures resident process memory. Peak covers startup through save.
The latency columns report the median and 95th percentile of key-to-frame
times within each run, then the median of those values across runs.

| Workload | Open | RSS at open | Key p50 | Key p95 | Save | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Small text, 2,640 B | 1.98 / 7.65 | 6.94 / 39.64 | 0.061 / 0.176 | 0.070 / 0.254 | 0.11 / 0.29 | 7.60 / 42.30 |
| JavaScript, 282,010 B | 2.44 / 11.42 | 7.32 / 41.88 | 0.092 / 0.195 | 0.131 / 0.277 | 0.27 / 0.56 | 8.18 / 44.02 |
| Wide JavaScript | 4.70 / 27.38 | 7.68 / 45.61 | 0.149 / 0.199 | 0.208 / 0.284 | 0.31 / 0.41 | 8.57 / 47.76 |
| 1 MiB text | 3.38 / 15.22 | 8.05 / 41.54 | 0.116 / 0.179 | 0.165 / 0.275 | 0.51 / 0.86 | 8.75 / 44.25 |
| 8 MiB log | 13.44 / 53.23 | 16.27 / 56.27 | 0.119 / 0.178 | 0.196 / 0.285 | 2.84 / 4.67 | 16.56 / 58.37 |
| 32 MiB CSV, last cell | 212.07 / 798.53 | 73.07 / 236.26 | 0.182 / 0.852 | 0.274 / 1.097 | 13.29 / 414.80 | 74.25 / 392.41 |

The [text runs](compare.json) used nine pairs per file with 60 separately
rendered keys. [Table runs](table-bench.json) used five pairs, typing 25
characters in each of the first and last editable cells. For the first cell
the median was 0.271 / 1.895 ms. A fresh 120 × 40 PTY and isolated home
were used for each trial. Timing stops when the editor finishes sending
the frame. Screen reconstruction, emulator painting and file validation
are outside the clock. The test checks every saved text byte and every
CSV record. Rust streams unchanged field spelling where possible. Haskell
serializes the grid. The CSV save times include that difference.

### Changes within Rust

[15 alternating pairs](previous.json) compare the same text files
against Rust `0511f54`, the build saved before this porting session.
At open, RSS increased by 0.36–0.55 MiB per file. The current median
typing latency was 0.0035 ms lower on wide JavaScript and 0.0032–0.0054 ms
higher on the other four samples. Small differences may reflect scheduling.

In [five pairs on the 32 MiB table](table-previous.json), open time fell
from 250.36 to 214.13 ms. Peak RSS rose from 71.31 to 73.09 MiB and save
time from 11.96 to 13.41 ms. Median typing in the last cell went from
0.156 to 0.182 ms. These are independent trials, so the current build's
values differ slightly from the Haskell comparison above.

The [wide-record test](wide.json) edits the first column beside an 8 MiB
quoted value containing escaped quotes, a physical newline and wide
glyphs. Movement and typing now read only the visible portion of that
neighbouring cell. The test checks all saved values with Python's CSV
parser. Cancel includes the terminal's Escape timeout.

| Action | Rust `0511f54` | Rust `c2e011d` |
| --- | ---: | ---: |
| Open (ms) | 67.49 | 40.10 |
| Move p50 (ms) | 10.699 | 0.054 |
| Type p50 (ms) | 53.686 | 0.059 |
| Cancel (ms) | 93.08 | 25.65 |
| Undo (ms) | 41.76 | 0.63 |
| Redo (ms) | 41.84 | 0.64 |
| Save (ms) | 12.12 | 6.38 |
| Peak RSS (MiB) | 60.24 | 27.37 |

In a [separate five-pair comparison with Haskell](wide-haskell.json),
typing next to this field took 0.0549 / 565.6392 ms and peak memory was
27.17 / 487.41 MiB. This is a stress test for one exceptionally wide
record. The 32 MiB table above is a better guide to ordinary CSV work.

## Folder grid

[Folder samples](folder-bench.json) use nine passes per mode with three
executables, 100 directories, six warm-up keys and 60 measured moves.
Both modes have graphical icons. The PTY acknowledges Kitty graphics and
inline compression. Each pair is **Rust / Haskell**.

| Interface | First grid (ms) | Move p50 (ms) | Move p95 (ms) | Peak RSS (MiB) | Median bytes per move |
| --- | ---: | ---: | ---: | ---: | ---: |
| Cell UI | 5.87 / 18.66 | 0.089 / 0.597 | 0.804 / 2.216 | 10.02 / 49.75 | 737 / 710.5 |
| Full graphics | 19.38 / 41.00 | 0.104 / 0.780 | 0.795 / 2.096 | 11.21 / 51.32 | 847 / 814.5 |

Rust sent a little more data per move. Neither executable had to replace
folder icons while alternating between the two selected tiles. The
[real terminal checks](../../parity/rendering.md#editor-artwork-and-graphical-menus)
measure clipping, placement and mouse behaviour separately.

## Formatted reading

[Reader samples](reader-bench.json) use 6,000 matching paragraphs and
five pairs per format. Each run opens the document with a silent terminal,
moves down 30 pages, visits the end and beginning, then resizes from 120
to 80 columns. The driver separately verifies the unwrapped export and
checks the visible paragraph or line count before continuing. Each pair
is **Rust / Haskell**.

| Input | Open (ms) | Page Down p95 (ms) | Resize (ms) | Peak RSS (MiB) |
| --- | ---: | ---: | ---: | ---: |
| RTF | 10.95 / 77.13 | 0.217 / 0.869 | 3.34 / 18.43 | 11.21 / 77.49 |
| DOCX | 15.98 / 77.92 | 0.251 / 4.731 | 3.29 / 19.00 | 12.19 / 62.98 |
| ODT | 12.77 / 59.80 | 0.279 / 4.610 | 3.32 / 18.76 | 11.83 / 61.46 |
| EPUB | 12.99 / 56.18 | 0.273 / 4.810 | 3.51 / 19.63 | 12.09 / 62.64 |

A [separate comparison](reader-resize.json) used an intermediate Rust
build from `b4b2174`, before the POSIX resize wake-up. Across the four
inputs resize latency fell from 101.7–106.3 ms to 3.27–3.57 ms. The
earlier delay came from waiting for the driver's next periodic check.

## Graphical pages, workbooks and pictures

- [First image](page-bench.json) measures time through a complete RGBA
  upload in a 120 × 40 PTY with 8 × 16 pixel cells. In five pairs, SVG
  took 23.60 / 31.76 ms, PDF 23.61 / 548.73 ms and DOCX 26.14 / 70.84 ms.
  The check requires a nonempty image, stable output per executable and
  matching dimensions. See [rendering comparisons](../../parity/rendering.md)
  for pixel, layout and selection results.
- [Workbook conversion](workbook-bench.json) evaluated 40,000 uncached
  formulas for 10,000 orders. The complete CSV matched. Median times were
  67.34 / 412.49 ms and peak memory 29.57 / 101.70 MiB.
- [Image editing](image-memory.log) uses the original crop and retouch
  scenarios on the same 1,280 × 1,014 JPEG, one run per editor. Crop,
  undo and redo peaked at 24.4 / 91.9 MiB. Twenty heals, a resize and
  undo in a separate session peaked at 24.7 / 97.2 MiB.
- [Image decoding](codec-bench.json) used five pairs on 22 inputs across
  JPEG, PNG, GIF, WebP and JPEG XL. Every RGBA hash matched. Rust used less
  peak memory on all 22 and decoded 21 faster. The 16-bit grey PNG took
  6.36 / 6.05 ms. An additional [seven-PNG run](png-bench.json) also
  found the indexed photo slower. See [PNG acceleration](../png.md) for
  the earlier three-build comparison.
- The [60,000-operation](soak.log) and [600,000-operation](soak-long.log)
  checks passed their live-allocation, allocation-rate and timing bounds.
  The longer run's first and last quarters averaged 1.28 and 1.59 MiB of
  live requested memory. This measures allocations through the test
  allocator, independently of process RSS.

Two other [layout](docx-layout.json) and [PDF selection](pdf-selection.json)
runs compare optimized Rust adapters with earlier versions of those
adapters. On the 2,770-page auto-fit table test, peak memory went from
177.11 to 87.45 MiB. On the 168,000-character PDF text layer, median time
went from 31.55 to 27.77 ms with the same glyph hash. See the
[adapter notes](../../parity/rendering.md#word-layout-measurements)
for what the timers include.

## Reproduce

Start at the Rust repository root with the reference executable and
fixtures available. See the [host requirements](../../parity/README.md#what-the-tests-establish)
and [decoder tools](../../parity/images.md#reproduce). The affinity below
selects four physical cores on this host. Adjust it for a different CPU.

To validate this directory without repeating the measurements, run the
following commands. Add `--binaries` only when the same executables and
fixtures are present.

```sh
d=docs/benchmarks/editor-c2e011d
python3 -B tools/check_benchmarks.py "$d"
python3 -B tools/check_codecs.py "$d"
python3 -B tools/check_codecs.py "$d" --png-only
python3 -B tools/report.py "$d" --check
```

To take new measurements in an empty directory, first build the Rust
executable and the Haskell decoder adapter. The full decoder set includes
two local 4,096-pixel JPEG XL backgrounds. Omit `--large` if they are
unavailable. The individual measurements run serially.

```sh
d=target/current-results
mkdir -p "$d"
make all image-reference
cargo build --release --offline --example image_decode
cc -O2 -Wall -Wextra tools/decoder_rss.c -o target/images/decoder-rss
taskset -c 2-5 python3 -B tools/image_compare.py --runs 5 --large --output "$d/codec-bench.json"
taskset -c 2-5 make picture-memory bench-workbook bench-wide benchmarks BENCH_DIR="$d"
python3 -B tools/check_codecs.py "$d" --binaries
python3 -B tools/check_benchmarks.py "$d" --binaries
```

To include comparisons with a saved Rust executable, set `BEFORE` to the
absolute path of the earlier `cmedit-rs`. The folder run below replaces
the five-pair default with the nine three-executable passes used here.
The reader resize and PNG experiments used different intermediate builds.
Substitute a `b4b2174` editor in `RESIZE_BEFORE` and a `1666c48`
`image_decode` in `PNG_BEFORE` to repeat those two runs.

```sh
taskset -c 2-5 python3 -B tools/compare.py --runs 15 --keys 60 --previous "$BEFORE" --output "$d/previous.json"
taskset -c 2-5 python3 -B tools/table_bench.py --runs 5 --previous "$BEFORE" --output "$d/table-previous.json"
taskset -c 2-5 python3 -B tools/table_bench.py --runs 5 --wide --previous "$BEFORE" --output "$d/wide.json"
taskset -c 2-5 python3 -B tools/folder_bench.py --runs 9 --baseline "$BEFORE" --report "$d/folder-bench.json"
taskset -c 2-5 python3 -B tools/reader_bench.py --runs 5 --previous "$RESIZE_BEFORE" --output "$d/reader-resize.json"
taskset -c 2-5 python3 -B tools/image_compare.py --runs 9 --png-only --previous "$PNG_BEFORE" --output "$d/png-bench.json"
python3 -B tools/check_codecs.py "$d" --binaries --png-only --previous "$PNG_BEFORE"
python3 -B tools/check_benchmarks.py "$d" --binaries
python3 -B tools/report.py "$d"
```

Open `comparison.html` from the result directory. **Compare with** is
available for editing, folders, reading and wide CSVs when matching
earlier runs are present. Reading uses the intermediate build from the
resize experiment. Each bar pair has its own scale initially.
Clear **Scale each pair separately** to compare absolute values across
all rows of a metric. An extremely short bar keeps a one-pixel minimum.
