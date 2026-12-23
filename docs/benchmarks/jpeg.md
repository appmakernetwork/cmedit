# JPEG performance in the Rust editor

The newest decoder reads one scan on several cores. On four cores, all
28.5 million pixels of a 6,000 × 4,753 JPEG now take **32.81 ms** instead
of **52.67 ms**. A progressive version takes **78.00 ms** instead of
**181.74 ms** and peaks at 129 MiB instead of 158 MiB.

## Parallel scans and 16-bit transforms

[Four-core results](jpeg-parallel.json) and [single-core
results](jpeg-parallel-single.json) compare Rust `e472537` with `18a4f18`
on Linux x86-64, Intel Core i9-10850K. Each row is the median of eight runs
per build, on CPUs 2–5 or on CPU 2 alone. Every pair of outputs matched.

| Input | 4 cores ms before / after | Speedup | Peak MiB | 1 core ms before / after | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Small photo | 0.48 / 0.43 | 1.13× | 2.94 / 3.11 | 0.57 / 0.47 | 2.89 / 3.12 |
| Photo 4:2:0 | 5.25 / 3.47 | 1.51× | 9.73 / 8.76 | 7.19 / 7.17 | 8.31 / 8.45 |
| Photo 4:4:4 | 6.57 / 3.80 | 1.73× | 9.64 / 8.87 | 9.77 / 9.06 | 8.37 / 8.65 |
| Progressive | 13.19 / 5.59 | 2.36× | 10.03 / 10.57 | 15.05 / 14.21 | 9.95 / 10.33 |
| Rotated progressive | 16.96 / 6.67 | 2.54× | 9.99 / 10.64 | 16.28 / 15.55 | 10.01 / 10.44 |
| Grayscale | 6.71 / 3.26 | 2.06× | 8.13 / 8.47 | 6.30 / 6.43 | 8.11 / 8.29 |
| Noise 4:4:4 | 10.60 / 5.54 | 1.91× | 8.22 / 7.82 | 12.87 / 11.94 | 7.47 / 7.62 |
| Document samples | 15.19 / 10.51 | 1.44× | 11.77 / 12.42 | 15.37 / 13.92 | 11.84 / 12.12 |
| 28 MP full | 52.67 / 32.81 | 1.61× | 120.93 / 118.86 | 103.42 / 89.50 | 117.18 / 117.36 |
| 28 MP half | 49.93 / 26.31 | 1.90× | 38.75 / 36.45 | 94.29 / 71.00 | 35.46 / 35.58 |
| 28 MP quarter | 48.64 / 25.93 | 1.88× | 17.72 / 15.23 | 82.01 / 68.41 | 14.89 / 15.07 |
| 28 MP eighth | 56.02 / 19.88 | 2.82× | 9.72 / 10.07 | 58.75 / 45.60 | 9.62 / 9.89 |
| 28 MP 4:4:4 | 75.76 / 46.91 | 1.62× | 121.89 / 119.93 | 147.77 / 127.86 | 118.29 / 118.41 |
| 28 MP progressive | 181.74 / 78.00 | 2.33× | 157.56 / 129.25 | 215.72 / 194.44 | 157.36 / 123.58 |
| 28 MP progressive quarter | 169.67 / 65.35 | 2.60× | 93.22 / 90.86 | 186.84 / 169.48 | 91.06 / 90.39 |
| 28 MP turned progressive | 260.52 / 96.22 | 2.71× | 157.30 / 160.53 | 262.39 / 237.03 | 157.27 / 158.36 |
| 28 MP grayscale | 92.07 / 30.43 | 3.03× | 116.15 / 117.00 | 93.19 / 87.59 | 116.13 / 116.42 |
| 28 MP restarts | 50.73 / 26.18 | 1.94× | 120.97 / 118.71 | 104.01 / 90.17 | 117.18 / 117.38 |
| 28 MP restarts eighth | 23.46 / 12.48 | 1.88× | 11.29 / 9.86 | 58.89 / 44.99 | 9.70 / 9.89 |
| Adwaita light | 94.08 / 55.46 | 1.70× | 80.99 / 79.68 | — | — |
| Adwaita dark | 96.84 / 53.02 | 1.83× | 80.72 / 79.15 | — | — |

Restarts are one marker per MCU row. The first complete 744 × 592 preview
of the 28 MP photo in the editor went from 81.41 to 61.61 ms on four cores,
and its peak from 25.70 to 23.10 MiB. All previews matched.

- Small and medium images can use up to 0.7 MiB more, for working rows
  on each thread. A turned 28 MP progressive image uses 3 MiB more.
- On one core the small photographs change little. The 1.3 MP grayscale
  photo was 1–2% slower in repeated runs.
- A file whose components all share the same Huffman tables, as some RGB
  JPEGs do, gets no parallel scan unless it has restart markers. A 28 MP
  example took the same time as before.

The rest of this page records the previous round, in which the same full
decode went from 96.13 to 47.82 ms.

## Paired release builds

[Raw results](jpeg.json) compare Rust `1bed7de` and `460e92d` with
rustc 1.99.0 on Linux x86-64, Intel Core i9-10850K, CPUs 2–5. Each row
uses the median of 12 runs per build. The two executables alternate
which goes first in each pair. Each run starts a fresh process.
Speedup divides the original median by the new one before rounding.

| Input | Before ms | After ms | Speedup | Peak MiB before / after |
| --- | ---: | ---: | ---: | ---: |
| Small photo | 1.10 | 0.44 | 2.48× | 2.83 / 2.98 |
| Photo 4:2:0 | 9.53 | 5.15 | 1.85× | 10.00 / 9.57 |
| Photo 4:4:4 | 10.90 | 6.16 | 1.77× | 10.09 / 9.78 |
| Progressive | 27.26 | 12.80 | 2.13× | 9.92 / 9.91 |
| Rotated progressive | 45.44 | 15.38 | 2.95× | 9.73 / 9.95 |
| Grayscale | 16.55 | 6.11 | 2.71× | 7.91 / 8.09 |
| Noise 4:4:4 | 18.07 | 10.30 | 1.75× | 8.35 / 8.33 |
| Document samples | 33.83 | 14.74 | 2.29× | 11.58 / 11.75 |
| 28 MP full | 96.13 | 47.82 | 2.01× | 122.03 / 121.05 |
| 28 MP half | 73.37 | 46.24 | 1.59× | 38.70 / 38.53 |
| 28 MP quarter | 71.13 | 44.27 | 1.61× | 17.10 / 17.41 |
| 28 MP eighth | 82.44 | 54.55 | 1.51× | 9.59 / 9.67 |
| Adwaita light | 173.48 | 89.26 | 1.94× | 81.57 / 80.95 |
| Adwaita dark | 168.08 | 85.98 | 1.95× | 81.59 / 80.64 |

The decoder timer excludes reading the file and hashing the output.
Every before/after pair matched on the FNV-1a hash of all output bytes.
Peak RSS from `wait4` includes input, output and process overhead. Memory
use was similar overall, with small increases on some images.

The photo variants use the reference checkout's 1,280 × 1,014 image of
*The Starry Night*. The 28 MP file is a 4:2:0 enlargement. The two
4,096 × 4,096 Adwaita files are separate, more detailed images.
Document samples exercise raw JPEG component output and the test
harness's RGBA packing. Noise uses a fixed seed.

The editor test starts the clock before launch on a 120 × 40 Linux PTY
with Kitty graphics enabled and 8 × 16 pixel cells. It stops on receipt
of the last packet of the first 744 × 592 preview. All 24 uploads matched
in dimensions and SHA-256 of the RGBA pixels. This includes terminal
transport and excludes emulator painting. Median peak RSS through the
next 500 ms went from 23.43 to 23.71 MiB. Host load affects absolute
timings. In an earlier run overlapping the regression suite the same
preview took 102.14 and 73.05 ms.

## Where the gains came from

- In [six pairs on one core](jpeg-single.json), the full 28 MP image
  went from 314.31 to 98.03 ms. The speedup also holds with no extra
  cores available.
- In [eight pairs on four cores](jpeg-simd.json), both builds used
  the new entropy reader. The first forced the portable code paths.
  The second allowed AVX2 transforms and colour conversion and the SSE2
  progressive mask. Full decode fell from 99.86 to 49.18 ms. Quarter
  scale barely moved, from 45.39 to 45.01 ms. The full 8 × 8 transform
  is skipped at reduced scales, where the faster Huffman reader helps.
- The portable control used a scratch copy of `460e92d` with the AVX2
  detection expressions set to `false` in `transform.rs` and the SSE2
  configuration predicate replaced with `any()` in `entropy.rs`.
  The compiler could still auto-vectorize. Both binaries ran on the
  same CPU. See [JPEG correctness checks](../parity/images.md#jpeg-acceleration)
  for the independent Pillow comparisons.

## Reproduce

Use Linux, a C compiler, Python 3.11+ with Pillow and NumPy, the Rust
toolchain and the reference image in `../cmedit`. From the Rust root,
build the previous release separately and compare it with this checkout.

```sh
mkdir -p target/previous-jpeg
git archive 1bed7de | tar -x -C target/previous-jpeg
(cd target/previous-jpeg && cargo build --release --offline --example image_decode --bin cmedit-rs)
taskset -c 2-5 make jpeg-bench \
  JPEG_BEFORE=target/previous-jpeg/target/release/examples/image_decode \
  JPEG_BENCH_FLAGS="--runs 12 --large --before-editor target/previous-jpeg/target/release/cmedit-rs"
python3 -B tools/jpeg_bench.py --check target/jpeg-bench.json
```

For the newest comparison use `e472537` as the previous release and
`JPEG_BENCH_FLAGS="--runs 8 --scans --large"`. `--scans` adds seven more
28 MP layouts and scan orders. Repeat with `taskset -c 2` for one core.

Choose CPUs available on your machine. Omit `--large` if the two Adwaita
JPEGs are absent from `/usr/share/backgrounds/gnome`. Omit `--before-editor`
and its path for decoder timings alone. Use `--check docs/benchmarks/jpeg.json`
to validate the recorded samples without building. Run `make jpeg-parity`
and then `make pty-jpeg` for the independent decoder and interactive checks.
