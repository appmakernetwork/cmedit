# DEFLATE and zlib

These Linux measurements compare Rust `e472537` and `972fdb8` on 24 December
2026. Each row shows medians from nine pairs of fresh processes pinned to
CPU 3 of an Intel Core i9-10850K. The starting binary alternated. MB/s counts
decoded bytes (decimal). Peak RSS covers the process, compressed inputs
and all outputs. Capacity is the sum of output vector capacities per batch.
Each pair is **before / after**.

| Input | MB/s | Peak RSS (MiB) | Capacity (KiB) |
| --- | ---: | ---: | ---: |
| 163 DOCX members | 841.0 / 1,483.6 | 3.73 / 3.78 | 2,230.7 / 1,761.8 |
| Oversized DOCX member | 3,207.9 / 5,496.2 | 17.97 / 19.31 | 32,768.0 / 16,384.5 |
| 6 font assets | 455.9 / 520.5 | 3.26 / 3.12 | 1,536.0 / 1,152.0 |
| 16 PNG IDAT streams | 82.4 / 293.8 | 1.92 / 1.89 | 3.2 / 3.2 |
| 111 PDF streams | 310.8 / 1,116.0 | 3.18 / 2.14 | 7,296.0 / 327.2 |
| 250,000 log lines | 1,097.5 / 1,179.6 | 17.89 / 16.43 | 16,384.0 / 11,128.1 |
| 20 MiB repeated byte | 3,884.9 / 10,919.3 | 23.27 / 22.36 | 32,768.0 / 20,480.0 |
| 2 MiB random 4-bit values | 315.0 / 309.5 | 5.15 / 5.14 | 2,048.0 / 2,048.0 |
| Same values, Huffman only | 467.1 / 642.0 | 4.98 / 5.02 | 2,048.0 / 2,048.0 |
| 2 MiB random bytes | 17,132.1 / 17,192.2 | 5.98 / 5.95 | 2,048.0 / 2,048.0 |

Throughput rose on nine cases. Random four-bit values with matches ran
1.7% slower. The largest median peak fell from 23.27 to 22.36 MiB. PDF
capacity fell by 95.5%. The oversized member retained half the capacity
but its peak rose by 1.34 MiB. Allocator settings affected that result.
Repeating the three large cases with `MALLOC_MMAP_THRESHOLD_=131072`
and `--runs 7 --ms 100` reduced that member's peak difference to 100 KiB
and changed its speed from 3,343 to 3,173 MB/s (before / after).
The table uses default allocator settings.

The DOCX case uses the DEFLATE members inside the stored packages in
`tests/data/docx/packages.zip`, including CRC-32 validation. The oversized
member is a separate stress case above the editor's 16 MiB ZIP limit.
Fonts use raw DEFLATE with a 256 KiB cap. PNG inputs concatenate IDATs
within each valid fixture, excluding `rgb.png` with missing checksums.
The render PDFs have uncompressed streams, so the PDF batch uses zlib on
their 80 payloads plus 31 original FlateDecode streams from the two PDF
fuzz fixtures. It sets a 64 MiB output cap per stream. The remaining cases
use generated zlib streams. These whole-buffer measurements exclude
file reads, raster filtering, layout and rendering. A separate regression
test checks that streamed PNG output stays within a 65,794-byte buffer
across stored blocks and still supports a 32 KiB back-reference.

## Reproduce

Use Linux, Rust 1.99.0, Python 3.13.5 and zlib 1.3.1. Run from the checkout
containing the benchmark. The local coordination wrapper takes a shared
build lock and an exclusive measurement lock. Omit the wrapper and its
first argument on an otherwise idle machine without the wrapper.

```sh
work=$(mktemp -d)
run=/home/ben/work/.cmedit-coord/run
mkdir "$work/before"
git archive e472537 | tar -xf - -C "$work/before"
cp examples/inflate_bench.rs "$work/before/examples/"
(cd "$work/before" && "$run" build cargo build --release --offline --example inflate_bench)
"$run" build cargo build --release --offline --example inflate_bench
"$run" bench taskset -c 3 python3 -B examples/inflate_bench.py --runs 9 --ms 150 \
    "$work/before/target/release/examples/inflate_bench" target/release/examples/inflate_bench
```

The [driver](../../examples/inflate_bench.py) sets a disposable directory
for inputs, home and XDG state. Before timing, the
[Rust example](../../examples/inflate_bench.rs) checks every length and
CRC against Python zlib. Each timed batch retains the outputs together,
then drops them. Batches repeat for at least 150 ms.
Peak RSS takes the larger of Linux `VmHWM` and a `smaps_rollup` reading with
every verification output live, since Linux batches its RSS counters.
