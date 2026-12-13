# Release benchmark results

Measured on 2026-12-13 UTC, with both editors on the same Linux host.
All paired measurements used Rust `7cf1e54` and Haskell `378ba67`.
Use the binary hashes in the raw data to identify the exact executables.
The [interactive chart](comparison.html) lets you switch between resident
memory, opening, typing, tail latency, saving, peak memory, picture
editing and first-page rendering. Select **Scale each pair separately**
to compare small values when the CSV bars dominate the chart. Raw results
include every run, fixture hashes, executable hashes and revisions.

The Rust build used **70.5% to 86.3% less resident memory at open** on the
six text and CSV workloads. Haskell took 3.2 to 6.3 times as long to open
them. Typing, saving and peak memory also had lower medians in Rust.
The new page checks measure three graphical documents separately.
These workloads cover specific paths on one machine. The editors still
differ in functionality and rendering. See the [coverage map](../parity/README.md).

## Results

All times are milliseconds. Each pair is **Rust / Haskell**. Lower is better.
Memory is the process resident set in MiB. Peak covers startup through save.

| Workload | Open | Memory at open | Typing p50 | Typing p95 | Save | Peak memory |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Small text, 2,640 B | 2.01 / 7.92 | 5.64 / 39.80 | 0.053 / 0.178 | 0.075 / 0.296 | 0.12 / 0.30 | 6.04 / 42.61 |
| JavaScript, 282,010 B | 2.34 / 11.77 | 6.01 / 42.00 | 0.076 / 0.201 | 0.090 / 0.292 | 0.25 / 0.59 | 6.62 / 44.11 |
| Wide JS, 240,090 B | 4.38 / 27.74 | 6.39 / 46.66 | 0.134 / 0.202 | 0.182 / 0.314 | 0.31 / 0.43 | 7.00 / 48.75 |
| 1 MiB text | 3.26 / 15.33 | 6.69 / 43.38 | 0.107 / 0.184 | 0.153 / 0.291 | 0.48 / 0.89 | 7.26 / 46.20 |
| 8 MiB log | 13.02 / 53.74 | 14.75 / 57.23 | 0.109 / 0.186 | 0.176 / 0.298 | 2.93 / 4.90 | 14.93 / 59.33 |
| 32 MiB CSV, last cell | 249.61 / 811.22 | 70.32 / 238.28 | 0.188 / 0.886 | 0.515 / 1.087 | 12.61 / 425.74 | 70.57 / 393.39 |

The first editable CSV cell took 0.201 / 1.895 ms at p50 and
0.346 / 2.449 ms at p95. The [CSV run file](table-bench.json) includes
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
| `gradients.svg` | 592 × 592 | 24.03 / 48.18 | 10.76 / 57.62 | 10.76 / 56.86 | 10.76 / 58.75 |
| `text.pdf` | 592 × 592 | 23.67 / 565.40 | 12.69 / 63.93 | 12.69 / 63.93 | 12.69 / 63.93 |
| `prose_05p_serif.docx` | 456 × 592 | 25.44 / 77.02 | 14.97 / 71.64 | 14.02 / 75.98 | 16.90 / 75.98 |

The [page samples](page-bench.json) cover five pairs per document. Each
process receives the same simulated Kitty probe replies for a 120 × 40 PTY
with 8 × 16 pixel cells. The clock starts before creating the PTY and ends
on the last byte of the first complete RGBA image. Each upload is decoded
after timing, checked for a non-uniform image and compared in dimensions
across both editors. The harness verifies clean exit and unchanged file
bytes. The results exclude terminal painting, later page navigation and
time to paginate the entire file. [Visual comparisons](../parity/rendering.md)
measure accuracy separately.

## Changes since the previous Rust build

The previous measurements used Rust `088d3fd`. The text and CSV fixtures,
Haskell binary and host platform match. Adding the native window, document
readers, vector graphics and folder features increased the release binary
from 4,499,792 to 7,601,752 bytes. The Haskell executable is
74,098,888 bytes. Small-text opening RSS changed from 4.57 to
5.64 MiB and opening time from 2.22 to 2.01 ms.
On the 8 MiB log the Rust peak through save changed from 13.77 to
14.93 MiB. In the last CSV cell the Rust median of within-run p95 latencies
increased from 0.227 to 0.515 ms. The Haskell result on the same
workload was 1.087 ms. These runs were separate sessions.
The measurements do not isolate the cause of the change.

## Measurement design

- Tested on an Intel Core i9-10850K, x86-64 Linux 6.12, with Python 3.13.5.
  The Rust executable was built with `cargo build --release` under Rust
  1.99.0. The supplied optimized Haskell executable reports CMeDit 0.17.0.
  The benchmarks record both executable SHA-256 values, as the checkout
  revision alone cannot establish how a prebuilt binary was compiled.
- Each run gets a new process, a 120 × 40 pseudo-terminal, a fresh file,
  an isolated HOME, config and cache, and no desktop display connection.
  The harness alternates which editor runs first. Inputs are freshly written,
  so file data is typically warm in the OS cache. The machine was not
  isolated from normal background activity. The final image editing PTY
  checks overlapped the start of the text benchmark.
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
| Straighten 3.1°, crop, undo, redo | 21.9 | 86.3 |
| Twenty healing strokes | 21.6 | 82.0 |
| Then resize to 50% | 23.9 | 83.6 |
| Then undo resize and five strokes | 23.9 | 96.3 |

The two editors use different healing algorithms. These measurements establish
memory use for the scripted interactions. They do not establish visual
equivalence. The ordinary image PTY suite separately checks exported files,
selected pixel regions, undo and cancellation.

## Long-session checks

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
make benchmarks
make soak
make soak-long
../cmedit/cmedit-soak 60000
../cmedit/cmedit-soak 600000
```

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
Add `--faster` to require strictly lower Rust medians across all measured
metrics, including the individual text latency percentiles. This is optional
because timing outliers depend on the host. To inspect the checked-in samples
on another machine, run `python3 tools/check_benchmarks.py docs/benchmarks`.
