# Editor measurements after the syntax and search changes

The [interactive comparison](comparison.html) covers CMeDit Rust `551034a`
and the optimized Haskell executable from the CMeDit `378ba67` checkout.
**Earlier Rust** switches the text metrics to a separate paired run against
`1ad9de1`, the release saved before this porting session. All measurements
used the same x86-64 Linux host on 2026-12-13 UTC. Lower values are better.

For the five text files and one CSV, Rust used **69.9% to 84.3% less
resident memory** at the first usable frame. Haskell took **3.2 to
6.0 times as long** to reach that frame. The added features also
have a cost. Against the earlier Rust build the five text cases used an
additional 0.61–0.88 MiB each at that point, and median key latency rose
by 0.0013–0.0205 ms. The biggest typing change was on wide JavaScript
lines.

## Editing in a terminal

Each pair is **current Rust / Haskell**. Times are milliseconds, memory is
MiB. The [text run](compare.json) used 9 pairs per file, each
with 60 separately rendered keys. The [CSV run](table-bench.json) used
5 pairs and typed 25 characters in both the first and last editable
cells. The table reports typing in the last one. Median latency in the first
editable cell was 0.235 ms for Rust and 1.879 ms for Haskell.

| Workload | Open | RSS at open | Key p50 | Key p95 | Save | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Small text, 2,640 B | 2.00 / 8.02 | 6.46 / 39.80 | 0.053 / 0.178 | 0.070 / 0.286 | 0.10 / 0.31 | 7.20 / 42.50 |
| JavaScript, 282,010 B | 2.46 / 11.77 | 6.96 / 41.99 | 0.086 / 0.196 | 0.117 / 0.297 | 0.27 / 0.57 | 7.83 / 44.09 |
| Wide JS, 240,090 B | 4.59 / 27.51 | 7.33 / 46.59 | 0.153 / 0.206 | 0.208 / 0.316 | 0.35 / 0.42 | 8.36 / 48.56 |
| 1 MiB text | 3.35 / 15.21 | 7.68 / 43.42 | 0.108 / 0.183 | 0.149 / 0.292 | 0.47 / 0.87 | 8.32 / 46.24 |
| 8 MiB log | 15.48 / 53.84 | 15.87 / 57.21 | 0.111 / 0.179 | 0.167 / 0.295 | 2.90 / 4.87 | 16.15 / 59.32 |
| 32 MiB CSV, last cell | 252.40 / 817.15 | 71.60 / 238.24 | 0.143 / 0.862 | 0.268 / 1.019 | 12.38 / 415.73 | 71.87 / 393.42 |

Each process ran on a fresh 120 × 40 PTY with private state. The harness
timed the frame-end marker before reconstructing the screen. It checked
the saved text byte for byte. For CSV it read every record and checked
the one intended cell change. Rust preserves unchanged CSV field spelling
and can stream the current text. Haskell serializes the table. The save
timings include that difference. Terminal painting is outside the clock.

## Changes within Rust

The following pairs are **current / earlier Rust** from [15 alternating
pairs](previous.json) per text file. Each comparison times its own runs.
Individual percentiles are medians of the within-run percentiles. Check
both sustained typing and the higher percentiles. Very short operations
show host scheduling noise.

| Workload | Open (ms) | RSS at open (MiB) | Key p50 (ms) | Key p95 (ms) | Save (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small text, 2,640 B | 1.55 / 1.53 | 6.42 / 5.80 | 0.0546 / 0.0533 | 0.0625 / 0.0829 | 0.1045 / 0.1116 |
| JavaScript, 282,010 B | 2.06 / 2.01 | 7.00 / 6.34 | 0.0861 / 0.0746 | 0.1044 / 0.1052 | 0.2738 / 0.2561 |
| Wide JS, 240,090 B | 4.29 / 4.20 | 7.32 / 6.61 | 0.1557 / 0.1352 | 0.2149 / 0.1864 | 0.3316 / 0.3224 |
| 1 MiB text | 3.13 / 3.09 | 7.64 / 7.03 | 0.1080 / 0.1047 | 0.1552 / 0.1414 | 0.4728 / 0.4794 |
| 8 MiB log | 13.76 / 13.41 | 15.98 / 15.10 | 0.1099 / 0.1056 | 0.1606 / 0.1752 | 2.8081 / 2.9484 |

An intermediate build reprocessed every visible line after each edit
near the top. A separate [nine-pair comparison](syntax-cache.json)
isolated the fix from `c167fd4` to `551034a`. On the wide JavaScript file,
typing p50 fell from 2.2753 to 0.1529 ms per key. The highlighter can
reuse a row when its text and incoming state match. An invalidated start state
still cannot seed a jump. The regression test checks the number of scans
and the effect of changing a multiline comment delimiter.

## Workbook conversion

The [conversion samples](workbook-bench.json) cover a 10,000-row XLSX with
40,000 uncached formulas. The full command took **69.462 ms in Rust**
and **414.280 ms in Haskell**. Peak resident memory was 28.32 MiB and
101.61 MiB respectively. Five pairs followed one warm-up per binary.
Both outputs matched the independent 345,096-byte CSV exactly. The
timings include startup, archive reading, formula evaluation and output. See the
[calculation limits](../../parity/README.md#workbook-calculation).

## Pictures and document pages

The [page test](page-bench.json) measured launch through the first complete
Kitty RGBA upload over a PTY. Five pairs used 8 × 16 pixel cells. The
harness checked image dimensions and input file bytes on every run.
Each pair below is **Rust / Haskell**. The clock stops before terminal
painting and any subsequent pagination.

| File | Raster | First image (ms) | RSS at image (MiB) | Peak through 500 ms (MiB) |
| --- | --- | ---: | ---: | ---: |
| `gradients.svg` | 592 × 592 | 23.66 / 33.55 | 12.24 / 57.66 | 12.24 / 59.25 |
| `text.pdf` | 592 × 592 | 23.45 / 548.29 | 13.98 / 63.91 | 13.98 / 63.91 |
| `prose_05p_serif.docx` | 456 × 592 | 26.68 / 74.57 | 16.29 / 70.46 | 18.26 / 75.75 |

The [picture memory test](image-memory.log) used a 1,280 × 1,014 JPEG.
Each editor ran one crop session and a separate session for the final
three observations. The values are cumulative high-water marks within
each process. These are single runs.

| Stage | Rust peak (MiB) | Haskell peak (MiB) |
| --- | ---: | ---: |
| Crop + redo | 22.9 | 86.3 |
| 20 heals | 20.8 | 82.4 |
| Resize | 23.0 | 84.1 |
| Undo | 23.0 | 96.3 |

## Reproduction

Run on Linux with the sibling Haskell checkout and both release
executables built. The earlier Rust run is optional. Supply a copy of
that executable taken before rebuilding. Its SHA-256 identifies it in
the report. The archived binary's current directory cannot identify its
original commit, so the metadata leaves that field empty.

```sh
make
out=target/editor-comparison
mkdir -p "$out"
python3 -B tools/compare.py --previous /path/to/earlier-cmedit-rs --runs 15 --keys 60 --output "$out/previous.json"
make BENCH_DIR="$out" picture-memory bench-workbook benchmarks
python3 -B tools/check_benchmarks.py "$out" --binaries
```

The cache comparison uses the same `--previous` command with the binary
from `c167fd4`, nine pairs and `syntax-cache.json` as the output.
To validate the archived samples without rebuilding, run
`python3 -B tools/check_benchmarks.py docs/benchmarks/editor-551034a`.
Other tests ran on this host during portions of this session. These
measurements describe specific fixtures and builds. See the
[coverage notes](../../parity/README.md) for differences in behaviour.
