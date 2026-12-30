# Measuring ordinary image opens

[Findings](README.md) · [Tables](tables.md) · [Interactive results](comparison.html) · [CSV](medians.csv)

These tests ran on 30 December 2026 on an x86-64 Linux desktop with an
Intel Core i9-10850K. Logical CPUs 2–5 are on four separate physical
cores. The one-core trials used CPU 2. Cargo used rustc 1.99.0 and its
ordinary optimised release profile, with no processor-specific build flags.
The editor changes and reference revision are those of the
[file format comparison](../formats/method.md). The two release executables
have the same SHA-256 values as the earlier measurements.

## Rust library experiment

The [comparison program](../../../tools/codec_bench/probe.rs) links the
editor library and each alternative in one executable. Every trial starts
a fresh copy. This isolates a decoder's peak resident memory and makes the
binary and toolchain common to all paths. Only the benchmark links external
crates. Its manifest and dependency resolution live in a disposable Cargo
project. The editor's build graph and lockfile remain unchanged.

| Setting | Measured operation |
| --- | --- |
| CMeDit | Read the complete file with `fs::read`, then call `cmedit::formats::image::read`. Use `jpeg_scaled` only in the separate reduced-size tests. |
| image | [`image::open`](https://docs.rs/image/0.25.10/image/fn.open.html) and `into_rgba8()` to get interleaved RGBA. |
| image native | Stop at the original `DynamicImage`. Usually RGB for these JPEGs, with a grayscale exception. This control would require an editor that can keep and use these pixel layouts. |
| zune-jpeg | Read the file and use [`JpegDecoder`](https://docs.rs/zune-jpeg/0.5.19/zune_jpeg/) with a byte cursor and RGBA output. This is the JPEG engine inside [image](https://docs.rs/image/0.25.10/src/image/codecs/jpeg/decoder.rs.html). Use the reduced IDCT option for the preview comparison. |
| jpeg-decoder | Read the file, decode with [jpeg-decoder 0.3.2](https://docs.rs/jpeg-decoder/0.3.2/jpeg_decoder/) and use the same RGB or grayscale to RGBA conversion as image. Rayon is enabled. |

The main build enables the JPEG, PNG and Rayon features of `image`.
The [default-feature check](rust-defaults.json) builds both CMeDit and
`image` in a separate copy of the comparison executable with the full
default feature set of `image`. It repeats the 55 full-size file reads
on one and four cores. It uses the same inputs, same 12 rounds and
requires the same output bytes. Small changes in binary layout, process
startup, CPU frequency and memory accounting can shift close results.

The [driver](../../../tools/codec_bench/run.py) uses one validation run
and 12 timed runs per decoder, input and configuration. It rotates decoder
order by file index and repetition. Wall time starts immediately before
decoding or reading the file and ends with the decoded pixels live in
memory. Process CPU time uses the Linux process CPU clock, including all
worker threads. A parallel job can finish sooner while using more CPU.
Reading a file uses warm data on tmpfs. Process launch, initial file
metadata checks, post-decode writes, hashes, validation and terminal
operations are outside the decoder clock.

The in-memory runs start with a borrowed slice of the complete compressed
file, using `image::load_from_memory_with_format` for the image crate.
Internal copies count as decoder work. This control helps separate file
access from decoding. It cannot predict the latency of an entire running
application or the cost of a cold disk read.

Peak RSS is the process high-water mark from the project's
[`wait4` launcher](../../../tools/decoder_rss.c), through exit. It includes
code, inputs, decoded buffers and the little post-timing output code.
The [allocation instrument](../../../tools/codec_bench/heap.rs) runs once
per configuration in a separate untimed build. It uses a system allocator
wrapper and atomic counters across all threads. Peak heap counts live
requested bytes above the pre-decode count. A reallocation changes the
live count by its size difference. Allocator bookkeeping, fragmentation,
transient copies made internally by realloc, stacks and shared libraries
are excluded. In-memory heap figures exclude the already loaded input.
Live bytes are sampled with the output still held, including any surviving
decoder or thread-pool state. This measures a different quantity from
the [document close checks](../formats/measurements.md#heap-usage-per-document).

The program emits every pixel after timing. The driver hashes each output,
including the heap build, and validates each distinct result at its intended
dimensions against Pillow 11.1.0. Native controls are expanded outside the
timing for validation. Alpha and PNG samples must match exactly. The initial
JPEG screening threshold is a mean absolute RGB error of at most five
8-bit levels. In the recorded trials CMeDit, image and direct zune-jpeg
matched the libjpeg-turbo reference exactly, including the paired reduced
outputs where applicable. The separate jpeg-decoder path differed by up to
four levels in a channel. Each command must reproduce its validated bytes
throughout the run. These results cover the tested encodings and do not
establish universal JPEG conformance.

### Input mix and scope

The [pinned source images](../../../tools/codec_bench/photos.sha256)
are identified by SHA-256. The source pictures are not redistributed here.

- All 24 [Kodak lossless test images](https://r0k.us/graphics/kodak/) at
  768 × 512 or 512 × 768. Pillow generated a baseline and a progressive
  JPEG from each at quality 90, 4:2:0. The original PNGs were tested separately.
- The [same painting and window](../formats/method.md) used for the
  ImageMagick comparison. These add 4:2:0 and 4:4:4 JPEGs, a progressive
  version, grayscale, an enlargement, and PNGs. The fourth additional PNG
  is [the workshop illustration](../../../assets/workshop.png).
- Original NASA JPEGs of the [Aegean Sea](https://images.nasa.gov/details/iss036e036451)
  and [Florida at night](https://images.nasa.gov/details/iss040e063570),
  both 4256 × 2832 with 4:4:4 sampling. Each also has a paired half-scale
  test. The 4096 × 2560 painting provides another half-scale case.
  The [North Atlantic photo](https://images.nasa.gov/details/iss059e042046)
  is 5568 × 3712 and exceeds the editor's full-image pixel limit. It is
  used only at quarter width and height in both decoders.

Each of the four main configurations has 55 full JPEG, 28 PNG and
four reduced JPEG jobs, with 4,404 timed decodes. The default-feature
control adds 2,640 timed decodes for a total of **20,256**. A speedup
or slowdown count requires a median at least 10% lower or higher
and at least 10 of 12 paired rounds in that direction. These are practical
reporting rules for this corpus. The Kodak groups
report medians of 24 file medians. The files and encodings share content.

As a sensitivity check, remove a single round index from both programs,
recompute the medians and require the same direction in at least five
sixths of the 11 remaining pairs. Repeat for each possible omitted round.
With the default image features, the four-core count stayed at 55 faster
JPEGs in all 12 checks. The one-core count ranged from 44 to 47 under the
stricter fraction of 10 out of 11, compared with 52 at 10 out of 12.
The published tables use all rounds.

## Terminal sessions

The [PTY driver](../../../tools/image_open.py) runs the optimised CMeDit
binaries before and after the format changes, Chafa 1.14.5 and timg 1.6.0.
It creates a 120 × 40 PTY with 8 × 16 pixel cells and allows the viewers
120 × 37 cells to match the editor's picture area. Each process gets
a private home and document copy. The two viewers use explicit output
modes to avoid auto-detection ambiguity. Kitty mode answers CMeDit's
graphics and cell-size probes and timg's terminal identity and status query.
In cell mode the PTY answers nothing. The viewers use 256-colour half blocks.
Measurements start before the PTY fork, including the common wait4 launcher.
They end on the first synchronized frame containing the picture in CMeDit
or at cursor restoration after output from a viewer. Validation and shutdown
follow. Peak RSS covers the process through exit.

The driver reassembles the Kitty chunks and validates the raw RGBA or
embedded PNG, dimensions, pixel digest and stable output for each tool.
In cell mode it checks that a picture was drawn, verifies the number of
half blocks and rows, and rejects an unexpected Kitty transfer. The two
editor builds must agree. The driver verifies every input copy after exit.
The viewers use different sampling, padding, transparency handling and
upscaling. The [actual output sizes](tables.md#kitty-upload-dimensions)
show where this matters. The viewer trial compares time to usable output
without requiring identical pixels between different programs. It excludes
display hardware, terminal paint time and network delays. Each program
has one validation run followed by 12 rotating trials per mode and file,
for 1,536 timed sessions.

The additional installed inputs are GJS's small example JPEG, GNOME's
`adwaita-d.jpg` and Calculator SVG, plus the reference gradient fixture.
The large JPEG trials use the editor's ordinary reduced opening scale.
The sample includes static GIF, WebP and synthetic SVG drawings. BMP was
left out of the shared session set because the installed Chafa build
could not decode it.

## SVG fidelity

The [independent comparison](../../../tools/svg_external.py) renders the
reference fixtures at their own dimensions, local icons at 256 pixels wide
and GNOME wallpapers at 960 pixels wide. A separate run uses 64-pixel-wide
icons. Duplicate file contents are rendered once per set. Each SVG is
copied into a private directory without linked resources. The driver uses
CMeDit's release `svgcheck` adapter and the host fonts, resvg 0.45.1 with
the same generic DejaVu mappings as the original tests, and rsvg-convert
2.60.0. The latter two use the dimensions chosen by resvg. Sizes and
aspect rounding can affect the comparison, especially for small artwork.

For each pixel, composite both RGBA results onto white, then separately
onto black. Count pixels whose root-mean-square RGB difference is greater
than 15% of 255. At most 1% of pixels may cross this threshold. This uses
the [icon test's floating-point metric](../../../tools/svg_icons.py).
The earlier [17-file comparison](../../parity/rendering.md) flattened via
ImageMagick and used its fuzz option. The two approaches yield slightly
different percentages. The threshold is useful for detecting visual
differences. It cannot decide which engine follows the specification.

Follow-up checks used temporary copies. Removing `sodipodi:namedview`
from four icons removed the foreign-object warning without changing any
CMeDit pixels. In the MATE status applet icon, disabling the filter
containing `feDiffuseLighting` took the discrepancy from 4.60% against
resvg and 5.46% against librsvg to zero over threshold against both.
Two MATE touchpad drawings crossed the threshold at 256 pixels wide
but passed at 246 and 287 pixels, both integer multiples of their 41-pixel
width. The two VPN animation paths that resvg could not render at 256
pixels had the same file contents. CMeDit and librsvg rendered them with
0.0031% over threshold on white. They remain excluded from three-way counts.

## Reproduce

Use a quiet Linux host, a short private temporary path on tmpfs, and
available CPU IDs on four separate cores. The comparison needs Python
3.12 or later, Pillow with JPEG and WebP, NumPy, curl, Git, a C compiler,
Rust and Cargo. The terminal tests also need Chafa, timg and the installed
fixtures listed above. The SVG sweep needs resvg, librsvg, the icon and
wallpaper directories and the read-only Haskell tree. This host used
reference commit `1e53628578340a36313523f6e1e412bd35679c7b`. The
[painting](../formats/method.md#reproduce) used throughout the tests is
outside version control. Without it both benchmark drivers default to the
bundled illustration, which produces different inputs. Check the hashes.

Run the following commands from the repository root. The two optional
Rust comparison commands use `--fetch` to populate a separate cache of
published sample images and pinned third-party crates. Subsequent runs
can omit `--fetch` with the same cache. The CMeDit build and the subsequent
comparison builds run offline. Only use the SVG script on trusted local
artwork. The cache and extracted source directory can be discarded after
checking the output.

```sh
(
set -e
bench=$(mktemp -d /tmp/cm.XXXXXXXX)
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export HOME="$bench/home" TMPDIR="$bench/tmp"
export XDG_CONFIG_HOME="$bench/conf" XDG_CACHE_HOME="$bench/cache"
export XDG_DATA_HOME="$bench/data" XDG_STATE_HOME="$bench/state"
export XDG_RUNTIME_DIR="$bench/run"
export REFERENCE="${REFERENCE:-../cmedit-haskell}"
mkdir -m 700 "$HOME" "$TMPDIR" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" \
    "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_RUNTIME_DIR" "$bench/before"
unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS CMEDIT_SOCKET
export CARGO_NET_OFFLINE=true
out=target/picture-results
mkdir -p "$out"
make
cargo build --release --offline --example svgcheck
git archive b5f9d45 | tar -x -C "$bench/before"
(cd "$bench/before" && cargo build --release --offline --bin cmedit)
taskset -c 2-5 python3 -B tools/image_open.py --runs 12 \
    --previous "$bench/before/target/release/cmedit" --output "$out/terminal.json"
python3 -B tools/codec_bench/run.py --fetch --cache "$bench/deps" \
    --output "$out" --cpus 2,3,4,5 --runs 12
python3 -B tools/codec_bench/defaults.py --fetch --cache "$bench/deps" --output "$out"
taskset -c 2-5 python3 -B tools/svg_external.py --output "$out/svg-external.tsv"
taskset -c 2-5 python3 -B tools/svg_external.py --icons-only 64 --output "$out/svg-64.tsv"
python3 -B tools/codec_bench/report.py "$out"
python3 -B tools/codec_bench/report.py --check "$out"
)
```

To validate the saved results locally without downloads or a rebuild, run
`python3 -B tools/test_picture_comparison.py` and
`python3 -B tools/codec_bench/report.py --check`. The report checks
the recorded medians, quartiles, input and output identities and generated
views. Semantic validation of decoded pixels requires running the binaries.

| Records | Scope |
| --- | --- |
| [Four cores](rust-file-4.json) · [One core](rust-file-1.json) | File read to decoded pixels |
| [Four cores](rust-bytes-4.json) · [One core](rust-bytes-1.json) | Decode from memory |
| [Full defaults](rust-defaults.json) | Independent JPEG checks with the default features of image |
| [PTY data](terminal.json) | Complete launch, CPU affinity, arguments, sizes, hashes and timings |
| [Main SVG set](svg-external.tsv) · [64-pixel icons](svg-64.tsv) | Per-file differences against two independent engines on white and black |
