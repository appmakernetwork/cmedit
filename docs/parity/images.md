# Images in CMeDit Rust

The [image readers](../../src/formats/image/mod.rs) return upright RGBA
pixels. They run without external codecs, a network connection or a desktop
session. The generators and independent comparisons below are optional test
tools. The Haskell reference was CMeDit 0.17.0 at [378ba67](reference.txt).

## What was compared

| Inputs | Comparison | Observed result |
| --- | --- | --- |
| PNG, BMP, Netpbm and GIF | Generated images against Pillow, including Adam7 and packed palettes | 86 exact RGBA matches. 28 deliberately truncated inputs rejected. |
| [PNG stress sets](png.tsv) | Haskell's `gen_png_sets.py` across 312 edge images, 33 large filter cases and 11 large colour conversions | All 356 RGBA hashes matched Haskell on the default CPU set and on a single core. |
| DEFLATE | Haskell's `inflatedyn_fuzz.sh` corpus, with and without zlib headers | All 38 complete streams matched Haskell and zlib. Rust's fast and single-symbol loops agreed on 22,161 output limits, truncations and mutations. |
| JPEG | Generated RGB photos with EXIF rotation, progressive scans and restart markers against Pillow | 88 exact RGBA matches |
| [JPEG corpus](jpeg.tsv) | Original `jpegcheck.sh` at full, half, quarter and eighth resolution plus raw component samples | All 141 nonempty files matched at all five settings. Each cell is the largest byte error. The upstream generator also produced nine empty files for sampling layouts ImageMagick could not encode. |
| JPEG strip boundaries | 17 larger images with odd edges, turns, mixed sampling and restarts at four scales | All 68 matched. Single-core and parallel output hashes agreed. |
| WebP | Lossy VP8, lossless VP8L, alpha, palettes, edge dimensions, quality and effort settings against Pillow | 330 exact RGBA matches |
| [JPEG XL](jxl.tsv) | 139 small and medium inputs against Haskell and `djxl` | 133 exact matches to Haskell and 99 exact matches to `djxl`. All 139 within one channel level of `djxl`. All lossless cases agreed with `djxl` exactly. |
| [Large JPEG XL](jxl-large.tsv) | 32 GNOME wallpapers at 4,096 × 4,096 | All byte-identical to Haskell and within one channel level of `djxl` |

In the JPEG XL tables, `max` is the largest absolute difference in an
8-bit channel and `different` counts individual differing channel bytes.
The generator tries modular predictors, all 42 reversible colour transform
settings, different encoder efforts, responsive encoding, JPEG recompression,
progressive passes, alpha, patches, noise and several upsampling ratios.
The generated images test a sample of the decoder's paths. An encoder flag
does not guarantee that its output used every requested feature.

### Why six lossless files differ

The [inverse colour transform](../../src/formats/image/jxl/modular/transform.rs)
adds the first channel to the second for type 2. The Haskell function
`inverseRct` in `src/Cmedit/JxlModular.hs` at lines 900–901 writes that sum
into the third channel. It loses the original third value. The result is
visible on transforms 2, 9, 16, 23, 30 and 37, the six permutations of
this operation. The [comparison](../../tools/jxl_parity.py) requires the
Rust pixels, the original PNG and `djxl` to agree exactly on all six.
The port preserves the source pixels. The Haskell checkout is unchanged.

## JPEG acceleration

The [entropy reader](../../src/formats/image/jpeg/entropy.rs) reads whole
words when no marker or escaped byte intervenes. Its 11-bit table can
return a code and its signed coefficient in one lookup. A progressive
block stays in scan order until reconstruction. A local 64-bit mask
identifies coefficients that require a correction bit. On x86-64 the
SSE2 path builds the mask from packed zero comparisons.

The [full-size inverse
transform](../../src/formats/image/jpeg/transform/avx2.rs) runs eight
columns at once after a positive AVX2 check. It uses 16-bit products
summed exactly in 32 bits, with the scalar path's constants and rounding
rules. A test bounds every intermediate sum. If a dequantized coefficient
falls outside −1024 through 1023, the entire block uses the original
64-bit transform. This keeps extreme inputs and 16-bit quantization
tables safe. The AVX2 colour conversion is compared with the scalar
formula for all 65,536 chroma pairs. The half and quarter-size transforms
have AVX2 versions with the same range check and fallback.

Images of at least 512 × 1,024 pixels share one scan between up to four
threads. The [splitter](../../src/formats/image/jpeg/split.rs) first walks
equal parts of the entropy data by code length. It joins two parts only
where both start an MCU at the same bit, or at a restart marker. Bands of
rows then decode every block again with full checks. The
[scan reader](../../src/formats/image/jpeg/scans.rs) lets several scans of
a progressive or multi-scan image run together from 256K pixels, each at
least one MCU row behind the scans it refines. If a walk does not settle, or
if any check fails, the decoder starts again on the serial path, so a
damaged file gives the same pixels or error on any number of cores.
[Unit tests](../../src/formats/image/jpeg/tests.rs) compare one core with
two, three and four for eight sampling layouts, odd sizes, four scales, all
turns, restart intervals and separate scans. They also compare 540
truncated or altered files. An overflow-checked build read 7,200 mutations
of six photos large enough for the parallel paths and 4,650 mutations of
the small fixtures without a panic. The slowest took 37 ms.

The 705 corpus and 68 strip checks passed on the optimized release. A
separate build forced through the portable transform, colour and
progressive mask paths gave the same output hashes as the AVX2 build on
the benchmark images at all four scales and, up to 1.3 megapixels, in raw
mode. It ran on the same x86-64 host. An earlier version of the portable
build passed the full corpus. Two 4,096 × 4,096 GNOME Adwaita JPEGs also
matched Pillow exactly at all four scales and in raw mode. See the [before
and after results](../benchmarks/jpeg.md).

`make pty-jpeg` runs [a local copy](../../tools/pty_jpegview.py) of the
reference's large-photo script. The original polled the screen for the
"(1/4 scale)" note while the full decode ran. On four or more cores the
decode often finished between two polls, so that check failed even though
the editor drew the note. The copy replays the captured output one
synchronized-update frame at a time. It requires a frame with the note
before the full-resolution placement and none after it. It also waits for
the first placement's whole payload before unpacking it, which removes an
occasional unpacking error in the open scenario. All six scenarios passed
in four consecutive runs on a 20-thread x86-64 host with no CPU pinning,
and the refined crops matched Pillow exactly.

## PNG acceleration

The [PNG benchmark](../benchmarks/png.md) has per-fixture timings, peak
memory and reproduction steps for the earlier Rust, updated Rust and
Haskell decoders.

The [row filters](../../src/formats/image/png/filters.rs) use SSSE3 for
Sub and SSE4.1 for multi-byte Paeth when available on x86-64. Sub
reconstructs 16 bytes at a time, carrying the preceding channels across
a vector boundary. Paeth uses a separate lane for each component byte
and preserves the scalar tie rule. Small and partial rows use the
portable implementations.

The [checksums](../../src/formats/inflate/checksum.rs) use carry-less
multiplication for the reflected IEEE polynomial and AVX2 for Adler-32.
Tests compare running seeds and unaligned segments to the portable
implementations, including inputs either side of each vector and batch
boundary. CRC-32 also covers streamed IDATs and ZIP members.

The [DEFLATE reader](../../src/formats/inflate.rs) can decode two short
literals per lookup. A 16 KiB table is built only for blocks with short
codes that have already produced at least 128 bytes. For near-uniform
data it can check four eight-bit literals together. A CPU check enables
BMI2 variable shifts on supporting x86-64 processors. Short reads, final
bytes close to the output limit and long codes use the full code tables.
This path is shared with ZIP, office documents and PDF streams.

`make parity-inflate` extracts the original generator into a temporary
directory. It compares complete payloads with Haskell and zlib, then
checks the two Rust decoding paths on damaged input. Rust rejects truncated
streams where Haskell can return a partial result.

## Interactive behaviour and limits

- **Photos** open at a scale chosen from 1, ½, ¼ and ⅛. Zoom is measured
  in the upright source coordinates. An independent worker can refine the
  crop without moving it. The [driver](../../src/app/photo.rs) checks the
  document identity, requested scale and file stamp before applying a result.
  Reloading, closing a tab or cancelling a pending action cannot install a
  stale decode. A pipe is read once at the finest permitted resolution.
  PDF and Word can request stored samples without EXIF rotation.
- **JPEG** admits sequential frames up to 160 million input pixels, with
  up to 40,000 pixels per side. Progressive input stops at 40 million.
  Display and export use at most 40 million pixels and 20,000 per side.
  Additional limits cover coefficient memory and scan work. At the size
  ceiling the best available raster may still be scaled. Exports flatten
  the current picture and discard metadata. On the display path, a
  bounded recovery pass accepts some short, single-symbol entropy
  streams. It checks scan markers and a block-visit budget before
  allocating planes. At most four components take part in a scan.
  Raw samples, document images and ordinary decodes remain strict.
- **PNG** supports the ordinary 16,777,216 pixel bound with up to 65,536
  per side, plus the permitted JPEG display sizes. Disk input is capped
  at 192 MiB. The [file reader](../../src/file/png.rs) feeds files of
  8 MiB or more into the [DEFLATE decoder](../../src/formats/inflate.rs)
  in blocks up to 64 KiB. It retains a 32 KiB history and reconstructs
  scanlines by pass. Ordinary decoding checks every CRC, the zlib
  trailer, decoded size and end marker. When every CRC is zero, the
  editor can display a complete raster with an integrity warning. Only
  this path also permits a zero Adler value. An incorrect supplied
  checksum or truncated row still fails. A late indexed palette makes
  the stream reader rewind for a bounded whole-file retry. For compatibility,
  unknown row filters in a PNG leave the row unfiltered. Unused palette
  slots default to black with any separately supplied transparency. A
  missing palette is still an error for an indexed PNG. A pipe has a
  separate 64 MiB limit.
- **Recovered images** can only be saved to another path. A warning
  travels with the document, even after switching tabs. The output
  worker checks the target before encoding and before publication.
- **GIF** handles interlaced frames, transparent pixels, delays, local
  palettes and disposal including restoring the previous canvas. The
  retained timeline stops at 4,096 frames or 256 MiB of frame pixels,
  whichever comes first. Complete frames survive a truncated tail.
  A bounded second LZW pass handles a clear code at the previous bit
  width. Undefined prefixes stop expansion and use palette index zero
  for the remaining pixels. The frame still needs a complete chain of
  sub-blocks. Damaged GIFs can look different from the Haskell viewer,
  which can treat bytes following the palette as additional colours.
  The transport fixture with a clear every third pixel recovers its
  two solid colours in Rust.
  Cancellation discards the whole result. Native Kitty playback requires
  positive identification. Other Kitty implementations can swap preloaded
  placements. Sixel, cells and native windows use timed updates. Some
  views slow or pause playback to bound redraw work. Editing pins a frame,
  and the picture export contains one still image.
- **WebP and JPEG XL** return the first displayed frame. The ordinary
  64 MiB encoded and 16,777,216 pixel limits apply. JPEG XL also bounds
  frame count, cumulative frame area, references, entropy tables, channel
  storage and drawing work. Arbitrary ICC colour transforms and modular
  YCbCr are unsupported. Decoder comparisons cover the files listed above.

The six original large-photo PTY tests exercise Kitty refinement, changing
the file during a job, EXIF, the silent terminal fallback and a piped photo
across tab changes. Three [additional cases](../../tools/photo_test.py)
exercise cancellation, saving all 6,000 × 4,753 pixels to PNG, reopening
the 74,378,178-byte export, changed-source refusal and restoring zoom.
The test compares every exported pixel to Pillow and checks that the JPEG
did not change. Linux peak RSS on reopen must stay under 170 MiB, including
the 108.8 MiB raster. The measured peak was 115.7 MiB.

The [format PTY suite](../../tools/format_test.py) also checks animation,
protocol selection and exports. The [desktop harness](../../tools/gui_test.py)
uses isolated X11 and Wayland displays to verify GIF playback, pausing while
editing, resuming after leaving the editor and opening WebP.

## Reproduce

Use Linux, a built sibling checkout with its reference photograph, GHC,
Python with NumPy and Pillow, ImageMagick with `magick`, and the `cjxl` and
`djxl` utilities. `taskset` enables the one-core checks. The large sweep
reads `/usr/share/backgrounds/gnome/*.jxl`. To use other local files, run
`python3 -B tools/jxl_large.py file1.jxl file2.jxl` after building the two
decoder examples with `make image-reference` and
`cargo build --release --example image_decode`.

```sh
make formats images
make png-parity
make jpeg-parity
make pty-jpeg
make jxl-parity
make jxl-large
make image-fuzz
```

The [mutation harness](../../examples/image_fuzz.rs) ran the reference
mutation sequence with release overflow checks, 150 mutations per seed
file. Of 26,400 mutations, the strict decoder refused 26,094. The image
viewer retried the 4,021 refusals with a JPEG or PNG signature. It recovered
two images, both marked with an integrity warning. No panic or ten-second
timeout occurred. The harness checks dimensions and pixel count on success
and requires a warning on recovery. It does not validate the visual content
of mutated images.

See [release measurements](../benchmarks/README.md) for decoder time, peak
memory and the hashes of the timed inputs and executables.

## Peak memory during picture edits

The original `cropmem` and `retouchmem` scenarios replayed in a 120 × 40
Linux PTY with simulated Kitty replies. Both editors opened their own copy
of the same 1280 × 1014 JPEG. Each value is the median process peak
(`VmHWM`) from three runs of the release executables, CMeDit Rust
`23024f7` and CMeDit 0.17.0. See the [samples and hashes](picture-memory.log).

| Checkpoint | Rust | Haskell | Reduction |
| --- | ---: | ---: | ---: |
| Straighten by 3.1°, crop, undo and redo | 27.5 MiB | 86.3 MiB | 68.1% |
| Apply 20 healing strokes | 21.4 MiB | 82.2 MiB | 74.0% |
| Then resize to 50% | 25.4 MiB | 83.7 MiB | 69.7% |
| Then undo the resize and five strokes | 30.3 MiB | 96.4 MiB | 68.6% |

The crop test runs in its own process. The next three rows are cumulative
peaks in one retouch session. These figures cover those workflows on this
image. The [pixel and undo comparisons](README.md#retouch-replays) check
the editing results separately.

With both release executables built, run the following from the Rust
repository. Each invocation runs Rust and then Haskell.

```sh
make
for run in 1 2 3; do
    python3 -B tools/picture_memory.py --output "target/picture-memory-$run.log"
done
```

## Retouching pictures with drawings

The [worker](../../src/picture/retouch/layers.rs) samples the visible
picture in the destination and source windows. A drawing stays editable
when it is only sampled. The worker merges drawings that paint in the
destination rectangle and the lower drawings that share painted pixels
with them. The local undo record swaps a rectangle or changed 64-pixel
blocks with the picture. A small stroke over a drawing uses none of the
three slots reserved for full-image transformations.

To compare the change, run the same [example](../../examples/retouch_bench.rs)
in two optimized builds. It creates a 4000×3000 image in memory, applies
twelve 36 px Clone strokes and checks the final base hash and count of
remaining drawings across processes. Time includes queue, worker and undo
bookkeeping. It excludes image setup, hashing, rendering and terminal I/O.
Memory is peak RSS for the entire process on Linux. The medians here are
from five alternating runs per build, starting from `516cc00`, the Rust
revision with the new brush algorithms and full-image copies for layers.

| Scene | Time before | Time after | Peak before | Peak after | Undo entries before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| No drawings | 0.400 ms | 0.361 ms | 48.07 MiB | 48.05 MiB | 12 → 12 |
| Twelve dots, each touched once | 192.701 ms | 1.293 ms | 277.00 MiB | 48.95 MiB | 3 → 24 |
| Inside eight large outlines | 1975.644 ms | 1.085 ms | 93.97 MiB | 48.09 MiB | 20 → 20 |

All three pairs gave the same base hash. The dots are fully covered by
each stroke. The outlines are untouched and remain vector objects. Tests
in [picture.rs](../../tests/picture.rs) separately check the full composite,
overlapping translucent drawings and the layer order after undo and redo.
The speedup depends on the area and ink coverage of the drawings.

```sh
prior=$(mktemp -d)
git archive 516cc00 | tar -x -C "$prior"
cp examples/retouch_bench.rs "$prior/examples/"
cargo build --offline --manifest-path "$prior/Cargo.toml" --release --example retouch_bench
cargo build --offline --release --example retouch_bench
python3 -B tools/retouch_bench.py "$prior/target/release/examples/retouch_bench" \
  --json target/retouch-comparison.json
```
