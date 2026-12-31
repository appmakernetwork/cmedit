# Release benchmark results

The [session memory study](session/README.md) follows the editor through
repeated opens, closes and edits. The [interactive comparison](session/comparison.html)
shows memory after closing, peak RSS, first opens, reopens and CPU time
for 41 cases. The [method](session/method.md) explains how to repeat the
tests in an isolated terminal or over a local OpenSSH link.

The [PDF display study](pdf/README.md) covers first-page opening, zoom,
large substitute fonts and scans on local PTYs and a shaped OpenSSH
connection. The [comparison](pdf/comparison.html) separates time to the
first terminal frame from rendering a page at 144 dpi with Poppler.
The [tab-close follow-up](pdf/README.md#memory-after-closing) compares
resident memory and reopening costs before and after glibc tuning.

Start with the [picture performance study](pictures/README.md) for current
SVG, PNG and JPEG comparisons. The [interactive results](pictures/comparison.html)
separate in-memory rendering, file export, terminal display and OpenSSH.
The [tables](pictures/tables.md) include elapsed time, CPU and peak memory,
plus repeated tab closes under a Linux address-space limit.
See the [suggested website copy](pictures/release.md) and
[method and checks](pictures/method.md) before publishing a result.

The [image opening study](opening/README.md) compares CMeDit with the
Rust image crate, direct zune-jpeg, jpeg-decoder, Chafa and timg.
Its [tables](opening/tables.md) and [interactive results](opening/comparison.html)
separate launch time, decoding, CPU and memory use. The independent
SVG checks compare icons and drawings with both resvg and librsvg.

The [file format report](formats/README.md) compares the changes since
Rust `b5f9d45` with ImageMagick, dedicated image codecs, document converters,
spreadsheet readers and archive tools. Its [interactive comparison](formats/comparison.html)
includes the paired terminal runs and separate one-core and four-core measurements.
The [complete tables](formats/measurements.md) show file sizes, output quality,
typing latency and the memory held by open documents. The
[CSV of medians](formats/measurements.csv) has one row per program and task.
See the [benchmark method](formats/method.md) for the commands and checks.

The [DEFLATE comparison](inflate.md) measures throughput, peak RSS and
retained output capacity for raw and zlib streams.

See the [15 December measurements](editor-c2e011d/README.md) and
[interactive report](editor-c2e011d/comparison.html) for Rust `c2e011d`.
They include text and table editing, the folder grid, formatted readers,
graphical pages, workbook conversion, image editing and 22 decoder
workloads. The [previous editor measurements](editor-551034a/README.md)
cover `551034a`. The rest of this page keeps the older measurements
with their original executables, fixtures and decoder data.

Measured on 2026-12-13 UTC, with both editors on the same Linux host.
All paired measurements used Rust `a382a56` and Haskell `378ba67`.
Use the binary hashes in the raw data to identify the exact executables.
The [interactive chart](comparison.html) lets you switch between resident
memory, opening, typing, tail latency, saving, peak memory, picture
editing, first-page rendering and five image formats. Select **Scale each pair separately**
to compare small values when the CSV bars dominate the chart. Raw results
include every run, fixture hashes, executable hashes and revisions.

The Rust build used **70.2% to 85.6% less resident memory at open**
on the six text and CSV workloads. Haskell took 4.0 to 12.7 times as long to
open them. The Rust medians were lower for typing, saving and all three
first-page tests. Rust decoded 19 of 22 image workloads faster and
used less peak resident memory on all 22.
These workloads cover specific paths on one machine. The editors still
differ in functionality and rendering. See the [coverage map](../parity/README.md).

## Results

All times are milliseconds. Each pair is **Rust / Haskell**. Lower is better.
Memory is the process resident set in MiB. Peak covers startup through save.

| Workload | Open | Memory at open | Typing p50 | Typing p95 | Save | Peak memory |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Small text, 2,640 B | 4.35 / 17.89 | 5.91 / 39.75 | 0.087 / 0.370 | 0.139 / 0.588 | 0.32 / 0.65 | 6.29 / 42.39 |
| JavaScript, 282,010 B | 4.81 / 32.47 | 6.41 / 41.98 | 0.149 / 0.429 | 0.203 / 0.682 | 0.82 / 1.76 | 7.05 / 44.05 |
| Wide JS, 240,090 B | 7.34 / 93.44 | 6.73 / 46.68 | 0.190 / 0.449 | 0.321 / 0.730 | 0.75 / 0.97 | 7.40 / 48.80 |
| 1 MiB text | 6.29 / 32.43 | 7.17 / 43.36 | 0.138 / 0.346 | 0.177 / 0.517 | 1.16 / 2.22 | 7.66 / 46.18 |
| 8 MiB log | 20.23 / 90.65 | 15.21 / 57.21 | 0.136 / 0.261 | 0.196 / 0.424 | 6.86 / 14.20 | 15.40 / 59.34 |
| 32 MiB CSV, last cell | 296.90 / 1197.66 | 71.07 / 238.27 | 0.170 / 1.415 | 0.322 / 2.347 | 24.89 / 558.24 | 71.35 / 393.39 |

The first editable CSV cell took 0.335 / 2.795 ms at p50 and
0.488 / 3.446 ms at p95. The [CSV run file](table-bench.json) includes
both endpoints. The Rust implementation can stream the current rope with
unchanged field spelling. The reference serialises the table differently.
The CSV save comparison checks record equivalence, so its large time
difference should be interpreted with that distinction in mind.

## First graphical page

All pairs are **Rust / Haskell**. Time is in milliseconds and memory in MiB.
The last two columns sample the process 500 ms after the first full image
to include background work such as pagination.

| Document | Pixels | First image | RSS at first image | RSS after 500 ms | Peak through 500 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| `gradients.svg` | 592 × 592 | 29.18 / 49.80 | 11.07 / 57.66 | 11.07 / 56.72 | 11.07 / 59.11 |
| `text.pdf` | 592 × 592 | 27.32 / 567.96 | 13.12 / 63.92 | 13.12 / 63.92 | 13.12 / 63.92 |
| `prose_05p_serif.docx` | 456 × 592 | 30.72 / 108.38 | 15.76 / 74.46 | 14.62 / 76.51 | 17.58 / 76.51 |

The [page samples](page-bench.json) cover five pairs per document. Each
process receives the same simulated Kitty probe replies for a 120 × 40 PTY
with 8 × 16 pixel cells. The clock starts before creating the PTY and ends
on the last byte of the first complete RGBA image. Each upload is decoded
after timing, checked for a non-uniform image and compared in dimensions
across both editors. The harness verifies clean exit and unchanged file
bytes. The results exclude terminal painting, later page navigation and
time to paginate the entire file. [Visual comparisons](../parity/rendering.md)
measure accuracy separately.

## Image decoding

For later Rust optimizations, see the [JPEG comparison](jpeg.md),
[PNG comparison](png.md) and [ZIP container benchmarks](zip.md).
The results below use the earlier binaries named at the top of this page.

The [paired decoder runs](codec-bench.json) cover five pairs per input,
each in a fresh process. Both implementations produced matching FNV-1a
hashes of all RGBA bytes in every measured frame. The animated GIF uses
all 24 frames. The JPEG at quarter scale samples the same file as the
full-resolution row. The last two JPEG XL files are 4,096 × 4,096.

Haskell decoded the RGB photo, 16-bit grayscale photo and noise image
faster in the PNG tests. The Rust timings include chunk CRC checks and
Adler-32 validation. The Haskell PNG path skips those checks.

Each pair is **Rust / Haskell**. The first column of measurements times
decoding after reading the file and before hashing. The second comes
from Linux `wait4` and includes the file, decoder and output. These
in-memory tests exclude rendering and the editor's streaming PNG reader.

| Format | Input | Decode ms | Peak MiB |
| --- | --- | ---: | ---: |
| JPEG | Photo 4:2:0 | 13.71 / 25.48 | 9.96 / 21.02 |
| JPEG | Photo 4:4:4 | 20.25 / 26.44 | 10.16 / 21.41 |
| JPEG | Progressive | 39.85 / 48.66 | 9.77 / 20.98 |
| JPEG | 28 MP at ¼ | 116.72 / 242.20 | 17.26 / 41.30 |
| JPEG | 28 MP full | 195.18 / 286.03 | 121.75 / 146.42 |
| PNG | RGB photo | 14.45 / 11.96 | 10.77 / 19.04 |
| PNG | 16-bit grey | 11.53 / 8.69 | 9.07 / 17.23 |
| PNG | Interlaced | 15.78 / 19.23 | 11.21 / 23.27 |
| PNG | Screen | 5.08 / 6.07 | 10.89 / 18.81 |
| PNG | Noise | 7.64 / 6.80 | 8.18 / 17.64 |
| GIF | Still | 15.54 / 22.62 | 8.46 / 24.85 |
| GIF | 24 frames | 94.90 / 99.92 | 39.44 / 67.57 |
| WebP | Lossless | 42.19 / 95.15 | 9.81 / 23.60 |
| WebP | Lossy | 65.23 / 126.58 | 9.93 / 23.99 |
| WebP | UI lossless | 4.27 / 14.60 | 10.46 / 19.56 |
| WebP | UI + alpha | 38.21 / 86.62 | 18.61 / 38.34 |
| JPEG XL | Photo modular | 102.47 / 163.43 | 22.77 / 49.43 |
| JPEG XL | Photo VarDCT | 73.67 / 181.29 | 20.58 / 33.11 |
| JPEG XL | UI modular | 60.41 / 121.49 | 43.50 / 59.51 |
| JPEG XL | UI VarDCT | 192.56 / 321.81 | 44.22 / 55.37 |
| JPEG XL | Rings 4096² | 1513.03 / 2129.57 | 206.50 / 243.34 |
| JPEG XL | Pills 4096² | 1462.56 / 2950.12 | 210.59 / 247.54 |

The [decoder harness](../../tools/image_compare.py) alternates which
implementation runs first. The Haskell helper uses `-O2 -threaded` with
four capabilities. Rust limits its image worker groups to four threads.
The harness records SHA-256 for inputs and both decoder executables. See
[image checks](../parity/images.md) for validation against independent
decoders and the larger correctness corpus.

## Changes since the previous Rust build

The editor grew from 7,601,752 bytes at `7cf1e54` to
8,484,384 bytes at `a382a56`. The Haskell editor was
74,098,888 bytes. On the small text file, Rust's opening RSS changed from
5.64 to 5.91 MiB. On the 8 MiB log its peak through save changed from
14.93 to 15.40 MiB. The runs used the same fixtures on separate occasions,
so small differences can reflect system load and memory layout.

## Measurement design

- Tested on an Intel Core i9-10850K, x86-64 Linux 6.12, with Python 3.13.5.
  The Rust executable was built with `cargo build --release` under Rust
  1.99.0. The supplied optimized Haskell executable reports CMeDit 0.17.0.
  The benchmarks record both executable SHA-256 values, as the checkout
  revision alone cannot establish how a prebuilt binary was compiled.
- Each run gets a new process, a 120 × 40 pseudo-terminal, a fresh file,
  an isolated HOME, config and cache, and no desktop display connection.
  The harness alternates which editor runs first. Inputs are freshly written,
  so file data is typically warm in the OS cache. Builds and editor regression
  tests overlapped these measurements, so system load affected timings.
- Open includes process launch until the first matching screen. Per-key
  latency runs from writing the key to receiving the synchronized frame-end
  marker. The harness reconstructs the UI after timestamping and verifies
  cursor or content. These figures exclude a graphical terminal's display
  time. Save runs to the confirmation frame. Results are medians of
  individual runs, including the median of the within-run percentiles.
- [Text workloads](compare.json) use nine pairs per fixture and 60 single
  key events per run. Each file opens on a short first line. Wide JS places
  long source lines in the viewport below that line. The harness verifies the
  entire output against the expected bytes and checks clean exit.
- [Table workloads](table-bench.json) use five pairs and the original
  `gen_csv.py` fixture of 33,554,579 bytes and 223,209 records. The harness
  enters 25 characters in A2, cancels, jumps to the final cell, enters 25
  characters and saves. Python's CSV reader checks all rows and the one
  intended final-field change.
- Memory comes from `VmRSS` and `VmHWM` in `/proc/PID/status`. The samples
  include code and shared pages. They are distinct from live allocations in
  the soak tests. Raw measurements can vary across machines, OS cache
  states and terminal settings. The comparison excludes the native GUI and embedded
  terminal. The graphical reader sample covers only the three files above.

## Picture editing memory

The two optional upstream image tests use the same 1280 × 1014 JPEG, a
120 × 40 pseudo-terminal and simulated Kitty capability replies. Values are
Linux `VmHWM` in MiB from one run per scenario and executable. These are
cumulative process peaks. The first row is a separate session from the
three rows that follow it. The image run used the same two executable
hashes as the text runs. See [the raw samples and checksums](image-memory.log).

| Stage | Rust | Haskell |
| --- | ---: | ---: |
| Straighten 3.1°, crop, undo, redo | 24.4 | 86.2 |
| Twenty healing strokes | 19.4 | 82.1 |
| Then resize to 50% | 23.3 | 83.6 |
| Then undo resize and five strokes | 23.3 | 96.4 |

At the revision measured here, the two editors used different healing
algorithms. The later [retouch comparisons](../parity/README.md#retouch-replays)
check the new solver. These earlier measurements establish
memory use for the scripted interactions. They do not establish visual
equivalence. The ordinary image PTY suite separately checks exported files,
selected pixel regions, undo and cancellation.

## Long-session checks

The linked soak logs are archived from earlier sessions. Both Rust lengths
also passed on this build.

[The Rust soak](../../examples/soak.rs) follows the seed, operation mix,
sample intervals and quarter-to-quarter thresholds of `soak/Soak.hs`.
It exercises three documents and a separate CSV model. It skips actual IO
and terminal rendering. A test-only allocator counts requested live bytes
and cumulative allocations. GHC uses its own RTS counters and major
collections. These metrics are useful within each implementation and are
not interchangeable measures of process memory.

| Run | Average live MiB, first → last quarter | Allocated MiB per sample, first → last | Outcome |
| --- | ---: | ---: | --- |
| [Rust 60,000](soak.log) | 0.72 → 1.13 | 2.49 → 2.28 | Passed all three guards |
| [Rust 600,000](soak-long.log) | 1.15 → 1.48 | 23.82 → 23.93 | Passed all three guards |
| [Haskell 60,000](haskell-soak.log) | 0.6 → 0.9 | 11.5 → 12.9 | Passed all three guards |
| [Haskell 600,000](haskell-soak-long.log) | 0.9 → 1.0 | 136.6 → 284.4 | Allocation growth guard failed |

An early Rust long run failed the allocation guard. Row insertion, deletion and their
undo paths were rebuilding the entire CSV field index. The implementation
now reuses unaffected rows, maintains width histograms and limits the
number of newline offsets copied into a small edited rope leaf. The guard
thresholds were kept unchanged. The longer samples contain ten times as
many operations as the shorter samples.

## Reproduce

With `../cmedit` present and its optimized executable built, from this
repository run the following commands on Linux.

```sh
make picture-memory
make image-bench IMAGE_BENCH_FLAGS=--large
make benchmarks
python3 -B tools/check_codecs.py target --binaries
make soak
make soak-long
../cmedit/cmedit-soak 60000
../cmedit/cmedit-soak 600000
```

The decoder target needs the tools listed under [image checks](../parity/images.md).
Omit `IMAGE_BENCH_FLAGS=--large` for the 20 regular inputs without the
two GNOME wallpapers. It writes `target/codec-bench.json`. The chart
includes the measurements when both revisions and the host platform
match the editor runs. `python3 -B tools/check_codecs.py docs/benchmarks`
checks stored frame hashes, counts and medians without the source images.

The optional picture target writes `target/image-memory.log`. The chart
includes its observations when both executable hashes match.
The benchmark target writes `target/compare.json`, `target/table-bench.json`,
`target/page-bench.json` and `target/comparison.html`. Run `make page-bench`
to repeat just the three page measurements. The commands leave these
recorded results unchanged.
The last two commands require the separately built reference soak executable.

After a benchmark run, `python3 tools/check_benchmarks.py target --binaries`
recomputes medians, checks sample counts and verifies the hashes of both
executables and all nine fixtures. This includes regenerating the reference
CSV and checking its logical row count. It also regenerates the Word
package in a temporary directory and checks that each editor rendered
consistent pixels across repeated launches.
Add `--faster` to require strictly lower Rust medians across the text, table and page
metrics, including the individual text latency percentiles. This is optional
because timing outliers depend on the host. To inspect the checked-in samples
on another machine, run `python3 tools/check_benchmarks.py docs/benchmarks`.
