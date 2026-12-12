# Release benchmark results

Measured on 2026-12-12 UTC, with both editors on the same Linux host.
The paired text and CSV measurements used Rust `088d3fd` and Haskell `378ba67`.
Use the binary hashes in the raw data to identify the exact executables.
The [interactive chart](comparison.html) lets you switch between resident
memory, opening, typing, tail latency, saving, peak memory and picture
editing. Select **Scale each pair separately** to compare small values
when the CSV bars dominate the chart. Raw results
include every run, fixture hashes, executable hashes and revisions.

The Rust build used **70.8% to 88.7% less resident memory at open** across
these six workloads. Median Haskell startup took 3.1 to 6.6 times as long.
Rust also recorded lower medians on every measured typing, save and
peak-memory metric, including both CSV edit locations. The Haskell editor
still has features that this port lacks. These results cover the measured
paths on one host. They cannot establish a general performance advantage or
full feature equivalence.

## Results

All times are milliseconds. Each pair is **Rust / Haskell**. Lower is better.
Memory is the process resident set in MiB. Peak covers startup through save.

| Workload | Open | Memory at open | Typing p50 | Typing p95 | Save | Peak memory |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Small text, 2,640 B | 2.22 / 9.60 | 4.57 / 39.75 | 0.055 / 0.193 | 0.080 / 0.328 | 0.13 / 0.36 | 4.89 / 42.54 |
| JavaScript, 282,010 B | 2.48 / 13.44 | 4.94 / 42.00 | 0.072 / 0.216 | 0.109 / 0.333 | 0.29 / 0.68 | 5.38 / 44.06 |
| Wide JS, 240,090 B | 4.54 / 29.91 | 5.27 / 46.70 | 0.132 / 0.229 | 0.196 / 0.376 | 0.36 / 0.48 | 5.75 / 48.72 |
| 1 MiB text | 3.50 / 16.20 | 5.63 / 43.36 | 0.104 / 0.188 | 0.135 / 0.317 | 0.54 / 0.98 | 6.06 / 46.14 |
| 8 MiB log | 17.36 / 56.23 | 13.60 / 57.19 | 0.106 / 0.190 | 0.162 / 0.303 | 3.14 / 5.30 | 13.77 / 59.29 |
| 32 MiB CSV, last cell | 285.42 / 878.22 | 69.48 / 238.21 | 0.120 / 0.914 | 0.227 / 1.415 | 14.11 / 450.65 | 69.62 / 393.35 |

The first editable CSV cell took 0.192 / 2.060 ms at p50 and
0.347 / 2.788 ms at p95. The [CSV run file](table-bench.json) includes
both endpoints. The Rust implementation can stream the current rope with
unchanged field spelling. The reference serialises the table differently.
The CSV save comparison checks record equivalence, so its large time
difference should be interpreted with that distinction in mind.

## Changes since the previous Rust build

The earlier measurements in the history of this directory used Rust
`cfbca14`. The fixtures, Haskell binary, host platform and sample counts
match the current run. The Rust executable grew from 2,381,208 to
4,499,792 bytes. Open RSS for the small text file increased from 3.21 to
4.57 MiB. Its open time changed from 1.69 to 2.22 ms. The 8 MiB log showed
a different tradeoff. Open RSS rose from 11.84 to 13.60 MiB while the peak
through save fell from 19.22 to 13.77 MiB after the introduction of
streaming text input. The two runs were separate sessions, so small timing
changes may include host noise.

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
  isolated from normal background activity.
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
  states and terminal settings. The comparison makes no claim about the
  GUI, embedded terminal or rich readers.

## Picture editing memory

The two optional upstream image tests use the same 1280 × 1014 JPEG, a
120 × 40 pseudo-terminal and simulated Kitty capability replies. Values are
Linux `VmHWM` in MiB from one run per scenario and executable. These are
cumulative process peaks. The first row is a separate session from the
three rows that follow it. The image run used the same two executable
hashes as the text runs. See [the raw samples and checksums](image-memory.log).

| Stage | Rust | Haskell |
| --- | ---: | ---: |
| Straighten 3.1°, crop, undo, redo | 21.0 | 86.2 |
| Twenty healing strokes | 16.6 | 82.8 |
| Then resize to 50% | 20.5 | 84.4 |
| Then undo resize and five strokes | 20.5 | 97.7 |

The ports use different healing algorithms. These measurements establish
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
The benchmark target writes `target/compare.json`, `target/table-bench.json`
and `target/comparison.html`. It leaves these recorded results unchanged.
The last two commands require the separately built reference soak executable.

After a benchmark run, `python3 tools/check_benchmarks.py target --binaries`
recomputes medians, checks sample counts and verifies the hashes of both
executables and all six fixtures. This includes regenerating the reference
CSV and checking its logical row count.
Add `--faster` to require strictly lower Rust medians across all measured
metrics, including the individual text latency percentiles. This is optional
because timing outliers depend on the host. To inspect the checked-in samples
on another machine, run `python3 tools/check_benchmarks.py docs/benchmarks`.
