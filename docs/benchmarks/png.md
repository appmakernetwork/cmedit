# PNG decoding

On 15 December 2026, the new decoder used **12.3% to 50.5% less time**
on seven PNGs than the earlier Rust release. Median peak memory increased
by 0.13–0.27 MiB. Against Haskell it used less peak memory on all seven
and decoded five faster. The 16-bit grey and indexed photographs were
6.4% and 7.4% slower than Haskell.

The [raw samples](png-bench.json) compare Rust `1666c48`, Rust `e8703fe`
and Haskell `378ba67`. All paths produced the same RGBA hash for each
input. The table uses medians of 15 runs per executable. Times exclude
file reads and output hashing. Peak RSS includes the whole process and
its input. Each process ran on CPUs 2–5 of an Intel Core i9-10850K on
x86-64 Linux. The starting executable rotates across runs and fixtures.

| Input | Earlier Rust ms | Rust ms | Haskell ms | Earlier Rust MiB | Rust MiB | Haskell MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| RGB photo | 12.55 | 10.56 | 10.69 | 10.79 | 10.95 | 19.21 |
| 16-bit grey | 12.63 | 6.34 | 5.96 | 9.02 | 9.21 | 17.32 |
| Interlaced | 13.80 | 12.11 | 16.21 | 11.13 | 11.27 | 23.43 |
| Screen | 4.19 | 2.87 | 4.16 | 10.83 | 11.07 | 18.91 |
| Noise | 6.84 | 3.38 | 5.79 | 8.02 | 8.22 | 17.79 |
| 8-bit grey | 5.57 | 4.11 | 4.24 | 8.71 | 8.95 | 17.05 |
| Indexed | 5.35 | 4.45 | 4.15 | 8.69 | 8.96 | 17.21 |

The [implementation notes](../parity/images.md#png-acceleration) cover
DEFLATE, CPU detection, checksums and filters. The 356-image comparison
against Haskell passed on the default CPU set and one core. Repeating
it in a temporary build with the new vector paths disabled gave the
same results. The streaming inflate check also covers 38 original
streams and 22,161 comparisons on boundaries, truncations and mutations.
The timings above measure the ordinary runtime-selected paths. They do
not predict the speed on a different processor.

## Reproduce

Check the saved medians, sample counts, frame counts and hashes with
`python3 -B tools/check_codecs.py docs/benchmarks --png-only`.
To repeat the comparison, build `cargo build --release --offline --example
image_decode` from a separate archive of `1666c48`, then set `BEFORE` to
that executable's absolute path. The commands below assume a Linux host
with CPUs 2–5 available and the original image fixture in the reference
checkout.

```sh
make png-parity parity-inflate
taskset -c 2-5 make image-bench IMAGE_BENCH_FLAGS="--png-only --runs 15 --previous $BEFORE"
python3 -B tools/check_codecs.py target --png-only --binaries --previous "$BEFORE"
```

Omit `--previous` and its argument from both commands to compare only
the current decoder and Haskell. The main release measurements use a
different binary and run set.
