# JPEG performance in the Rust editor

Opening a 6,000 × 4,753 JPEG took **64.87 ms** to deliver the first
complete preview, down from **91.94 ms** (29.5% less time). Decoding
all 28.5 million pixels took **47.82 ms** instead of **96.13 ms**.
The editor chooses a smaller scale for the initial view, so these
measurements answer different questions.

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

Choose CPUs available on your machine. Omit `--large` if the two Adwaita
JPEGs are absent from `/usr/share/backgrounds/gnome`. Omit `--before-editor`
and its path for decoder timings alone. Use `--check docs/benchmarks/jpeg.json`
to validate the recorded samples without building. Run `make jpeg-parity`
and then `make pty-jpeg` for the independent decoder and interactive checks.
