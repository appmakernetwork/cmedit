# ZIP container and archive listings

On 24 December 2026, optimizing the ZIP container layer (`src/formats/zip.rs`,
`src/formats/zip/listing.rs`) and its package/preview callers cut central-directory
open time by **58.8%** and peak RSS by **47.1%** on a 50,508-entry archive, and cut
plain-ZIP listing time by **74.9%** (4.0× faster) and peak RSS by **43.8%**. Member
extraction across a 34 MiB mix of stored and deflated entries ran **13.6% faster**
with **22.4% less peak RSS**.

## Paired results

All rows compare release builds of [zip_bench](../../examples/zip_bench.rs) built at
baseline `9b9e37a` (on top of `e472537`) against `de42107`, alternating which
binary runs first across 9 runs per workload in fresh processes wrapped with
[decoder_rss.c](../../tools/decoder_rss.c) (`wait4` `ru_maxrss`). Every workload
produced identical FNV-1a output hashes between baseline and optimized builds.
Measurements ran under exclusive machine coordination on x86-64 Linux.

| Workload | Before ms | After ms | Time | Before MiB | After MiB | Peak RSS | Output hash |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Central directory open + 1k lookups (50,508 entries) | 13.10 | 5.39 | -58.8% | 16.31 | 8.63 | -47.1% | `f5ae4d081c7751bc` |
| Plain ZIP listing (`office::open`, 50,508 entries) | 73.71 | 18.53 | -74.9% | 27.29 | 15.35 | -43.8% | `dd0da7506f4f190f` |
| Member extraction (4×4 MiB stored, 4×4 MiB deflated, 500×4 KiB) | 57.48 | 49.66 | -13.6% | 16.69 | 12.95 | -22.4% | `0cef41c04a79842b` |
| DOCX corpus reflow (`packages.zip`, 34 files × 10) | 156.80 | 153.30 | -2.2% | 17.71 | 18.27 | +3.2% | `50067d196318ad61` |
| DOCX corpus full layout (`Book::open`, 34 files) | 38.56 | 39.59 | +2.7% | 20.71 | 20.71 | +0.0% | `a250405c49d520cc` |
| Synthetic XLSX (4 sheets, 24k rows, 10k shared strings) | 43.62 | 40.81 | -6.4% | 8.17 | 8.20 | +0.3% | `db4b00111ba193cf` |
| Synthetic ODS (3 tabs, 15k rows) | 34.01 | 32.96 | -3.1% | 8.30 | 8.28 | -0.3% | `fd25527d4fcdc842` |
| Large-media DOCX reflow (20 MiB stored media + 632 KiB XML) | 6.60 | 6.46 | -2.1% | 4.91 | 5.15 | +4.8% | `1120a4d1879e65d8` |
| Large-media DOCX layout (`Book::open`, 20 MiB stored media) | 66.69 | 65.21 | -2.2% | 9.58 | 9.52 | -0.6% | `389494636b04ac7a` |

In addition to the public-API workloads above, `src/app/preview.rs` now streams
Quick Look and thumbnail previews for ZIP/office packages directly from the open
`File` (`Read + Seek`) instead of buffering up to 32–64 MiB of the entire archive
into a `Vec<u8>`, while preserving the existing file-size limits and cancellation
checks.

## What changed

- **Central directory & index (`src/formats/zip.rs`)**: fast 4 KiB stack tail probe
  before falling back to 128 KiB; stack-buffered central directory parse for small
  archives (<= 8 KiB) and 64 KiB streaming `BufReader` parse for large archives
  (eliminating the up-to-64 MiB central-directory `Vec`); pre-allocation bounded by
  `size / 46` and `MAX_ENTRIES`; compact open-addressed `NameIndex` (`Vec<u32>` with
  `RandomState` SipHash-1-3 against HashDoS) eliminating per-entry `String` clones;
  linear lookup for tiny archives (<= 16 entries) and `scan_has` for format probing
  so plain ZIP listings never build the hash index.
- **Member reading (`src/formats/zip.rs`)**: early method and stored-size validation
  before I/O; stack `[u8; 30]` local header; single-read fast path for small deflated
  members with a reusable scratch buffer capped at 32 KiB.
- **Archive listing (`src/formats/zip/listing.rs`)**: intrusive child links (`u32`
  indices) removing per-folder `Vec<usize>` allocations; compact open-addressed
  `NodeIndex` with single-hash `get_or_insert`; directory-prefix cache; sparse
  control-character sanitization; zero-allocation ASCII child sorting; direct integer,
  date and row formatting without `core::fmt::write!`.
- **Callers (`src/formats/docx/package.rs`, `src/formats/office.rs`, `src/formats/office/cover.rs`, `src/app/preview.rs`)**:
  single-pass `main_part` fallback scan; reuse `_rels/.rels` instead of decompressing
  it twice in `Package::read`; store XML parts as `String` without copying to
  `Arc<[u8]>` or re-validating UTF-8; drop `Archive`, `sharedStrings` and ODS
  `content.xml` before building rope buffers; stream ZIP/office previews from `File`.

## Reproduce

Build a baseline `zip_bench` binary from `9b9e37a` and an optimized binary from the
current commit, compile `tools/decoder_rss.c`, generate the fixtures (34 packages
extracted from `tests/data/docx/packages.zip`, a 50,508-entry synthetic archive with
34 MiB of bench members, plus synthetic XLSX/ODS/DOCX files), and run alternating
paired invocations under `decoder_rss`:

```sh
cc -O2 tools/decoder_rss.c -o /tmp/decoder_rss
cargo build --release --offline --example zip_bench
/tmp/decoder_rss target/release/examples/zip_bench listing /path/to/large_50k.zip
```
