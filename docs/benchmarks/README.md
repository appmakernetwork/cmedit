# Release benchmark results

Measured on 2026-12-12 UTC, with both editors on the same Linux host.
The [interactive chart](comparison.html) lets you switch between resident
memory, opening, typing, tail latency, saving and peak memory. Raw results
include every run, fixture hashes, executable hashes and revisions.

The Rust build used **72% to 92% less resident memory at open** across
these six workloads. It also opened, edited and saved faster on the median
of each recorded workload. The Haskell program has substantial features
that this port does not yet implement. These results describe the exercised
paths on one host. They cannot establish a general performance advantage or
full feature equivalence.

## Results

All times are milliseconds. Each pair is **Rust / Haskell**. Lower is better.
Memory is the process resident set in MiB. Peak covers startup through save.

| Workload | Open | Memory at open | Typing p50 | Typing p95 | Save | Peak memory |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Small text, 2,640 B | 1.69 / 8.00 | 3.21 / 39.80 | 0.043 / 0.176 | 0.064 / 0.281 | 0.09 / 0.31 | 3.37 / 42.44 |
| JavaScript, 282,010 B | 2.32 / 11.78 | 3.52 / 41.99 | 0.062 / 0.198 | 0.076 / 0.286 | 0.19 / 0.58 | 3.77 / 44.08 |
| Wide JS, 240,090 B | 4.21 / 27.45 | 3.88 / 46.64 | 0.104 / 0.203 | 0.151 / 0.296 | 0.23 / 0.42 | 4.10 / 48.70 |
| 1 MiB text | 3.84 / 15.01 | 4.30 / 43.42 | 0.084 / 0.182 | 0.094 / 0.302 | 0.42 / 0.86 | 4.70 / 46.20 |
| 8 MiB log | 17.44 / 52.98 | 11.84 / 57.21 | 0.085 / 0.179 | 0.148 / 0.292 | 2.86 / 4.86 | 19.22 / 59.32 |
| 32 MiB CSV, last cell | 271.13 / 791.88 | 67.40 / 238.23 | 0.178 / 0.874 | 0.455 / 1.068 | 12.10 / 415.39 | 69.23 / 393.40 |

The first editable CSV cell took 0.212 / 1.851 ms at p50 and
0.335 / 2.283 ms at p95. The [CSV run file](table-bench.json) includes
both endpoints. The Rust implementation can stream the current rope with
unchanged field spelling. The reference serialises the table differently.
The CSV save comparison checks record equivalence, so its large time
difference should be interpreted with that distinction in mind.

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
  GUI, embedded terminal, readers or image processing.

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
| [Rust 60,000](soak.log) | 0.72 → 1.13 | 2.23 → 2.04 | Passed all three guards |
| [Rust 600,000](soak-long.log) | 1.15 → 1.48 | 21.29 → 21.42 | Passed all three guards |
| [Haskell 60,000](haskell-soak.log) | 0.6 → 0.9 | 11.5 → 12.9 | Passed all three guards |
| [Haskell 600,000](haskell-soak-long.log) | 0.9 → 1.0 | 136.6 → 284.4 | Allocation growth guard failed |

The first Rust long run also failed. Row insertion, deletion and their
undo paths were rebuilding the entire CSV field index. The implementation
now reuses unaffected rows, maintains width histograms and limits the
number of newline offsets copied into a small edited rope leaf. The guard
thresholds were kept unchanged. The longer samples contain ten times as
many operations as the shorter samples.

## Reproduce

With `../cmedit` present and its optimized executable built, from this
repository run the following commands on Linux.

```sh
make benchmarks
make soak
make soak-long
../cmedit/cmedit-soak 60000
../cmedit/cmedit-soak 600000
```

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
