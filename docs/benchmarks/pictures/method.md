# Measuring picture performance

[Results](README.md) · [Interactive comparison](comparison.html) · [Tables](tables.md) · [Medians](medians.csv) · [Raw data](raw)

## Test conditions

These are measurements on one Linux x86-64 desktop, made on 30 December
2026 UTC. The processor was an Intel Core i9-10850K. CPU 2 ran the
single-core tests. CPUs 2–5 are separate physical cores on this machine.
Affinity sets a ceiling. A program can use fewer threads. The editor
uses at most four cores for a supported parallel image job.

We built CMeDit and the in-process Rust comparisons with rustc 1.99.0
and ordinary Cargo release profiles without processor-specific flags.
The working tree and the archived Rust revision
`b5f9d45f00e0769d8bc342dc9469f5258e8991f8` ran the same benchmark
adapters. Both identify themselves as CMeDit 0.18.1. Use the binary and
source digests in the JSON to distinguish them. Comparisons to that
commit include earlier work on file formats. The previous
[opening study](../opening/README.md) and [format report](../formats/README.md)
retain their own results and builds.

Local files were warm on tmpfs. Inputs, home directories, working files
and XDG directories were disposable. Each workload had an untimed
validation pass. A round runs every program once, rotating which starts
first by both input and round. Tests used 12 rounds unless specified
below. The memory counters run separately from the timed allocator.

* **Elapsed** measures time from the start to the endpoint of that test.
  Read the endpoints below before comparing numbers.
* **CPU** sums process time across threads. Spending four cores to reduce
  elapsed time can raise this number. For terminal tools this includes
  startup and exit, so it can include work after the first picture.
* **Peak RSS** is the process high-water mark in MiB from Linux
  `wait4`. A [small C parent](../../../tools/decoder_rss.c) keeps the
  Python fixture generator out of the measurement. It includes process
  startup, libraries, live inputs, final output and any output write.
  It excludes the harness, terminal, SSH client and server.
* **Heap** is measured in a second, untimed Rust build with a
  [counting allocator](../../../tools/codec_bench/heap.rs). It counts
  requested bytes live at the same time, above a baseline taken just
  before the operation. A resize counts the size difference. It omits
  allocator overhead, spare pages retained by the allocator, stacks,
  allocations outside Rust and preloaded input. Live heap is sampled
  with the result still held. RSS is the more useful process budget.
* **Bytes** are the result file size for command-line jobs or the terminal bytes through
  the first completed frame for display tests, before any SSH compression
  or encryption. They include headers and editor chrome on the PTY.

A clear advantage requires a median at least **10% lower** and a lower
measurement in at least **five sixths** of the paired rounds. That means
10 of 12, 5 of 6, 7 of 8 or 13 of 15. The test is symmetric, with the
larger value as denominator. Other cases are called close. These thresholds
describe practical differences. No
statistical significance test is applied. The middle 50% of elapsed
measurements uses inclusive quartiles. Group times are medians of the
individual file medians. A reported speed ratio is the median of paired
file ratios, with each file weighted equally. Several inputs are related.
Results depend on the host, compiler, files, fonts and program versions.

## Three different SVG measurements

**In-memory SVG to pixels.** A [standalone Rust program](../../../tools/picture_bench/native.rs)
compiles CMeDit together with stock [resvg 0.45.1](https://docs.rs/resvg/0.45.1/resvg/fn.render.html)
and [resvg 0.51.0](https://docs.rs/resvg/0.51.0/resvg/fn.render.html).
It reads the file before timing. Parsing includes SVGZ inflation, XML,
styles, font discovery when needed and building the reusable scene.
The second phase includes allocating and painting the native surface.
The clock stops with both scene and pixels live. There is no PNG
encoding, pixel conversion, output write or process startup in elapsed
time. Separate medians for parsing and painting need not add to the
median total.

Every trial starts a new process. The older library initializes the
font catalog for drawings with text. The newer one uses a lazy
[font resolver](https://docs.rs/usvg/0.51.0/usvg/struct.Resolvers.html).
The harness supplies system fonts to both. In particular, a text-heavy
first render can cost much more than repainting a cached scene.
CMeDit produces straight RGBA while resvg produces premultiplied RGBA.
The [driver](../../../tools/picture_bench/native.py) compares the visible
colours on black and white in floating point after timing, without
dividing by tiny alpha values. Each CMeDit raster must also match the
losslessly decoded CMeDit PNG from the next test byte for byte.

**File to complete PNG.** The [command-line comparison](../../../tools/picture_bench/render.py)
runs the following commands at the SVG's intrinsic size, capturing
standard output to a fresh file. Wall time includes launch, file read,
parse, render, compression, output and exit.

```sh
target/release/examples/format_io svg drawing.svg
resvg drawing.svg -c
rsvg-convert drawing.svg
```

The adapter links the editor's renderer and PNG writer. It fails on a
warning, an exhausted work budget or a skipped layer. Such a failure
on the older revision records an exclusion. Each timed PNG must repeat
its preflight digest. No common compression level is implied. Faster
export can produce a larger PNG. ImageMagick 7.1.1-43 Q16 was checked
separately on ten cases with `magick drawing.svg png:-`. That installation
listed XML support and no built-in librsvg delegate. We record its
output comparisons, without ranking a different picture by speed.

**Terminal display.** The [PTY runner](../../../tools/picture_bench/terminal.py)
opens files in the actual editor. The command-line export adapter does
not participate. A Linux PTY provides 120 columns, 40 rows and 8 × 16
pixel cells. The chart compares 16 SVGs and six JPEGs and PNGs, selected
to exercise icons, a diagram, paths, filters, gradients, large element
counts, wallpapers, photography and a transparent interface. We used
Chafa 1.14.5 and timg 1.6.0 with one image frame, the same CPU allowance
and up to 120 × 37 cells for the picture. The editor has 119 × 37 cells.
The viewers are dedicated display tools. CMeDit also opens an editable
document.

Timing begins immediately before creating the PTY session and ends
when the reader receives the end marker of the first complete picture.
The [reader](../../../tools/image_open.py) checks the frame after timing,
then checks clean exit, input hashes, image dimensions, chunk ordering,
Base64, zlib extent and pixel counts as applicable. For example, the
four-core controls used these arguments.

```sh
chafa --size=120x37 --animate=off --threads=4 --scale=1 -f kitty FILE
timg -g120x37 --frames=1 --threads=4 -pk -bnone -U FILE
chafa --size=120x37 --animate=off --threads=4 --scale=1 -f symbols --symbols=vhalf --colors=256 FILE
timg -g120x37 --frames=1 --threads=4 -ph --color8 -bblack -U FILE
```

* With Kitty graphics the harness answers capability and cell-size
  queries. It offers [inline zlib](https://sw.kovidgoyal.net/kitty/graphics-protocol/#compression)
  in one editor run and withholds that reply in another. Shared memory
  and local files are unavailable. The editor may decline compression.
  Both runs must upload the same pixels. The editor's SVG upload must
  match a complete, warning-free render at the fitted viewport. Earlier
  editor warnings are recorded separately. The earlier and current
  photo uploads must agree.
* A cell preview may precede the graphical frame. We record it only when
  a frame with half blocks ends before the first graphics upload. Preview
  medians include only runs with that preview. The primary display metric
  always waits for the complete requested frame.
* For a silent terminal the harness ignores all editor probes. It checks
  for visible half-block rows, an editor status line and no Kitty upload.
  This is a usable fallback check. It does not require identical symbols,
  colours, transparency treatment or resampling from other programs.
  We also exclude the earlier editor's cell result if it warned or
  skipped work when rendering the same file at the graphics viewport.
* Viewer choices of sampling, size, transparency and encoding differ.
  The record includes actual pixel sizes, hashes and a diagnostic thumbnail
  comparison after removing at most a cell of transparent packing. The
  diagnostic uses a box filter to fit CMeDit's aspect ratio at 128 pixels
  on the long side. For the release tables we applied the same 1% limit
  to those thumbnails. A larger difference leaves the time visible
  and takes the pair out of the speed, CPU and RSS counts. The
  [diagnostics](tables.md#terminal-image-sizes-and-differences) show
  which comparisons this affects. These tests measure each product's
  own first output. They give no guarantee
  of equal fidelity or physical screen paint time.

## The SSH experiment

The [link harness](../../../tools/picture_bench/ssh_link.py) runs a real
OpenSSH 10.0p2 client and an unprivileged `sshd -i` connected by pipes.
The server runs in a separate network and PID namespace with bubblewrap
0.11.0, a synthetic login, disposable keys and a temporary document
directory. It has no TCP listener. The test does not use the operator's
SSH configuration, agent, authorized keys, shell startup files or known
hosts. The client checks the generated host key.

The clock starts when the client submits the waiting command over
an authenticated session. The server then launches the program on its
PTY. A relay paces the encrypted stream independently in each direction
at **10 Mbit/s**, adding **20 ms each way**. It uses up to 64 queued
chunks of 4 KiB per direction. Terminal replies also cross this link.
We repeat seven SVGs on one and four cores, adding three JPEG and
PNG cases on four cores. Each configuration runs eight paired rounds
with SSH stream compression disabled and another eight with it enabled.
Each session verifies the negotiated cipher and compression setting
before timing. Kitty zlib negotiation is available in both tests.

The server, relay, viewers and client share the same CPU allocation.
The experiment includes real encryption, SSH flow control and terminal
probe delays. It excludes login, DNS, TCP behaviour, packet loss, network
jitter and terminal painting. It models one link on a single host.
It cannot predict a particular VM, cloud provider or network.

## Memory on small machines

The [budget test](../../../tools/picture_bench/budget.py) uses
[Linux RLIMIT_AS](https://man7.org/linux/man-pages/man2/getrlimit.2.html)
via `prlimit`. This limits virtual address space, including stacks and
reserved mappings. It differs from a container RSS cap, a machine's
installed RAM and the amount a complete SSH session needs.

Each of 35 drawings opens three times in fresh editors per core setting.
The test verifies the complete graphics upload against a reference
viewport produced without the limit. It also runs one uncapped process
and one process with a 48 MiB limit for each core setting. Each opens a
memo, then opens and closes the 40,000-box grid, the repeated curves,
a shadow and the styled boxes five times in sequence. It reads
`VmSize`, `VmPeak`, `VmRSS` and `VmHWM` from the editor process after
each open and 50 ms after the memo returns. Each upload and final input
hash is checked. For continuous sessions we use the largest resident
reading across all snapshots. In the uncapped tests, a few early
`VmHWM` readings were slightly higher than the final one. Treat this
live process accounting as approximate.

A longer run repeats the same sequence 25 times in fresh sessions.
It uses the same two limits for the continuous processes and rechecks
each individual input once before starting. Its 100-close trace is
reported separately from the first 20-close experiment.

The [combined SSH and memory check](../../../tools/picture_bench/limited_ssh.py)
uses one shared CPU and the same 10 Mbit/s, 40 ms link as the viewer
comparison. A [small launcher](../../../tools/picture_bench/limited.c)
sets and reads back both soft and hard address-space limits of 40 MiB
before forking the editor. OpenSSH and the relay remain outside that
limit. The script uses the measured editor binary, all 35 SVG inputs
and the uncapped viewport hashes from the local pressure test. It
performs one preflight and three further fresh launches per file and
per SSH setting. The order of the two settings alternates by input.
This checks whether complete graphics still arrive under all three
constraints. We do not use these three samples to rank programs.

On Linux with glibc, startup checks for an address-space limit of at
most 256 MiB. Without explicit arena tuning the editor asks for a single
[allocation arena](https://sourceware.org/glibc/manual/latest/html_node/Malloc-Tunable-Parameters.html).
It also avoids a rising threshold for large mapped allocations when
that threshold has not been set explicitly. Closing a large picture can
request that glibc [release unused heap pages](https://man7.org/linux/man-pages/man3/malloc_trim.3.html).
This is a best-effort hint. Other allocators and operating systems can
behave differently. A later [PDF session study](../pdf/README.md#memory-after-closing)
also applies the fixed mapping threshold to unrestricted interactive
sessions. The picture measurements here predate that change.

## Visual checks and selection

The [fixture generator](../../../tools/picture_bench/fixtures.py) creates
23 controlled SVG and SVGZ cases. These include related variants of a
drawing to separate strokes, fills, repeated symbols and style costs. The
Graphviz diagram uses `dot` 2.42.4 and explicit pixel dimensions. The
other 12 are installed Debian wallpapers and application or status icons.
These examples were used during development. They are neither random
nor an estimate of all SVGs on the web.

At the requested dimensions, compare each pixel after compositing over
white and over black. The test counts a pixel if the root mean square
of the three RGB channel differences exceeds 15% of full scale. A
drawing passes one reference if at most 1% of pixels count on **each**
background. The two references are also checked against each other.
This tolerance permits antialiasing differences and can miss small
features. A matching comparison does not prove conformance to SVG or
that a particular text label is correct. The [independent audit](../../../tools/svg_external.py)
uses explicit DejaVu generic families with resvg, and forces the same
width and height on librsvg. It examines installed icons twice, at 64
and 256 pixels wide, GNOME backgrounds at 960 pixels and 17 examples
from the Haskell checkout at intrinsic size.

The [single-core icon survey](../../../tools/picture_bench/icon_render.py)
starts with **every** `.svg` below `/usr/share/icons` on the test machine,
deduplicated by SHA-256. It takes only the unique 256-pixel drawings
which both independent tools render successfully, which fall inside the
two visual limits and which CMeDit renders without warnings. The six
rotating rounds per file include startup and PNG output. Before timing,
the three exports have to reproduce the independently computed mismatch
scores. The [survey record](raw/icons-1.json.gz) contains all timings
and the exact reason for each exclusion. The file names, hashes, errors
and warnings are in [the 256-pixel audit](raw/icons-256.tsv) and
[the 64-pixel audit](raw/icons-64.tsv).

The Haskell suite is separate. Its renderer skips filter primitives it
does not implement. For a difference involving the newly supported
[morphology](https://www.w3.org/TR/filter-effects-1/#feMorphologyElement)
and [distant diffuse lighting](https://www.w3.org/TR/filter-effects-1/#feDiffuseLightingElement),
[the check](../../../tools/svg_icons.py) still tests the fallback against
Haskell. It then checks the actual filtered icon against both independent
renderers on both backgrounds. The original discrepancy stays in the log.
The [text rendering hint](https://www.w3.org/TR/SVG2/painting.html#TextRendering)
can affect small type. Font substitution, hinting, unsupported effects
and text placement are reasons to inspect the actual drawing.

## Rust photo decoders

The [photo driver](../../../tools/codec_bench/png_compare.py) uses
[one executable](../../../tools/codec_bench/probe.rs) per build type.
The default Rust library comparison is the widely used
[`image` crate 0.25.10](https://docs.rs/image/0.25.10/image/fn.open.html)
with its default features. The [PNG implementation](https://docs.rs/image/0.25.10/src/image/codecs/png.rs.html)
uses `png`. The [JPEG implementation](https://docs.rs/image/0.25.10/src/image/codecs/jpeg/decoder.rs.html)
uses `zune-jpeg`. These are third-party libraries, all confined to a
disposable comparison project. The editor still builds offline with
no third-party Cargo dependencies.

| Path | Clocked work |
| --- | --- |
| CMeDit open | `file::open_view` through the editor's actual PNG signature, stream, validation and document path. The image is returned without copying it. |
| CMeDit read-all | `fs::read` and `formats::image::read` for a full raster. This includes the complete compressed input. Used for full JPEGs too. |
| CMeDit from memory | `formats::image::read` on bytes read before the clock. |
| image → RGBA | `image::open` or `load_from_memory_with_format`, then `into_rgba8`. |
| png → RGBA | Direct buffered or in-memory [png 0.18.1](https://docs.rs/png/0.18.1/png/struct.Transformations.html) with `normalize_to_color8` and `ALPHA`. The [probe](../../../tools/codec_bench/png_probe.rs) expands grayscale with alpha backwards in place. |
| Native | Each library retains its normalised channel layout. RGB, grayscale and grayscale with alpha can use less space than RGBA. The CSV reports the channel count. |

File reads include the cost of obtaining the compressed data. Fixture
metadata checks and dispatch setup precede the timer. The in-memory runs
do 15 paired rounds with five paths. File runs use 12 rounds, six PNG
paths and three JPEG paths. The direct PNG reader also checks the end of
the stream. No timed interval includes writing the raster, image hashes,
process startup or display.

**PNG.** The 24 [Kodak originals](https://r0k.us/graphics/kodak/) are
8-bit RGB photos at 768 × 512 or 512 × 768. The 12 further cases include
a 6 × 4 photo contact sheet, an illustration, a transparent interface,
a painting, a 4096 × 2560 enlargement, noise, grayscale, grayscale
with alpha, 1-bit monochrome, a transparent 4-bit palette, a generated
Adam7 interlaced image and a translucent RGBA image. A PNG comparison
must have zero colour or alpha differences from Pillow after conversion
to RGBA. Native formats are converted only for this check. The
speed claim covers the tested 1–8 bit inputs. It excludes 16-bit rounding
differences, animated PNG, colour management and unrelated file variants.

**JPEG.** The control repeats 55 full-size file decodes in the very
same executable as the PNG study. There are two quality-90 4:2:0
encodings of each Kodak image, baseline and progressive. The other
seven include different encodings of the painting and two original
4256 × 2832 4:4:4 photographs from NASA, the
[Aegean Sea](https://images.nasa.gov/details/iss036e036451) and
[Florida at night](https://images.nasa.gov/details/iss040e063570).
The comparison requires the same reconstructed RGBA pixels across
the tested paths. Independent JPEG implementations can round differently,
so the additional Pillow check uses a mean absolute RGB error limit
of five levels. There is no downscaled preview in these decoder numbers.
The [earlier JPEG study](../opening/method.md) covers reduced decodes,
other Rust JPEG libraries and more detail on the corpus.

## ImageMagick and raw pixel output

The [file format driver](../../../tools/format_bench.py) repeats seven
JPEG and PNG tasks from the earlier study. Both CMeDit versions and
ImageMagick write uncompressed RGBA to a file on tmpfs. The specialist
programs write RGB with a Netpbm header and therefore have fewer bytes
to write. We omit the RGB control on the transparent PNG. The CMeDit
adapter uses `rgba` for ordinary opens and `full` on the large JPEG to
avoid substituting a preview. These clocks include launch, reading,
decoding, writing and exit. Every program must reproduce the reference
pixels after conversion to RGBA. The raw editor bytes must also match
the separate Rust decoder experiment. No terminal graphics are involved.

```sh
target/release/examples/format_io rgba FILE
magick FILE -alpha on -depth 8 rgba:-
djpeg -pnm JPEG
pngtopnm PNG
```

## Reproduction

Use a quiet 64-bit Linux host with Python 3.12 or newer, Pillow, NumPy,
a C compiler, Rust, Cargo, Git, `taskset`, `prlimit`, Graphviz, resvg,
rsvg-convert, ImageMagick 7, djpeg, pngtopnm, Chafa and timg. The isolated SSH control also
requires OpenSSH client and server, bubblewrap and working unprivileged
user namespaces. It expects a Debian-style merged `/usr` and
`/usr/sbin/sshd`. The reference system ran Python 3.13.5, Pillow 11.1.0,
NumPy 2.2.4 and zlib 1.3.1. Tool versions and executable and input
hashes accompany the raw data. Keep third-party binaries and any
temporary library search paths separate from the editor build.

The original desktop artwork is read from the local installation.
[The paths](../../../tools/picture_bench/fixtures.py) cover Debian
desktop-base, MATE, GNOME, Cinnamon and XApp artwork. The audit also
uses `/usr/share/backgrounds/gnome` and the reference's SVG samples.
Different artwork, font packages or Graphviz versions can change results.
The local painting is `Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg`,
1280 × 1014, SHA-256
`a2759458dbc9cf1150ddc8b5d16453aba4790ed6fe826c29f4cf59471d07e629`.
It is outside version control. Use `--photo PATH` for another local
source and keep the changed inputs identified. [Published digests](../../../tools/codec_bench/photos.sha256)
pin the public photos. These documents do not redistribute the corpus.

To inspect the recorded results offline, run `make check-picture-bench`.
It checks the measurement rules, raw data hashes, generated tables,
CSV and chart. It needs Python with Pillow and NumPy, without compiling
or downloading anything. The equivalent Python commands and a separate
file hash check are below.

```sh
python3 -B tools/picture_bench/test_results.py
python3 -B tools/picture_bench/report.py --check
(cd docs/benchmarks/pictures && sha256sum -c inputs.sha256)
```

The chart is a self-contained HTML file. To link to an experiment,
append `#test/cores/measure/input` using the identifiers in the CSV.
The last three parts can be omitted. For example, open
[one-core SVG parsing](comparison.html#native/1/parse_ms/curves),
[the peak for a large PNG](comparison.html#file/4/peak_mib/large.png)
or [the 100-close trace](comparison.html#limits/4/long).

To recheck CMeDit's actual output on this host without the other
renderers, use the release adapter and the original artwork, fonts,
Graphviz and CPU set. The following check recreates the SVG inputs
and requires every PNG file and decoded raster to match the recorded
SHA-256 digests on one, two, three and four cores.

```sh
cargo build --offline --locked --release --example format_io
python3 -B tools/picture_bench/report.py --check --live \
    --replay target/release/examples/format_io
```

To repeat the measurements, choose four available physical cores and
a disposable directory on a sufficiently large temporary filesystem.
Run as an ordinary user from the checkout root. The example leaves the
raw results and generated files in a separate directory for inspection.

```sh
work=$(mktemp -d)
mkdir -p "$work/reference" "$work/output/raw"
git archive 1e53628578340a36313523f6e1e412bd35679c7b docs/plans/bench/svg |
    tar -x -C "$work/reference"
python3 -B tools/picture_bench/suite.py \
    --reference "$work/reference" --cpus 2,3,4,5 \
    --cache "$work/comparisons" --fetch --output "$work/output/raw"
python3 -B tools/picture_bench/limited_ssh.py --output "$work/output/raw"
python3 -B tools/picture_bench/report.py --directory "$work/output" --live
python3 -B tools/picture_bench/report.py --directory "$work/output" --check --live
```

The [suite](../../../tools/picture_bench/suite.py) builds both editor
versions offline with the same adapters. It accepts `--before` and
`--current` for two already built release directories. Only the
comparison projects can fetch dependencies when `--fetch` is supplied.
Omit the flag once the isolated cache has the locked crates and verified
photos. The cache must be outside this checkout.

For shorter experiments use `--only svg`, `--only native`,
`--only terminal`, `--only ssh ssh-c` for four cores,
`--only ssh-one ssh-c-one` for one core, `--only pressure retention`,
`--only png` (also repeats the JPEG controls), `--only raster` or
`--only audit icons`.
The icon timing stage requires the 256-pixel audit in the same directory.
The extra capped SSH check reuses the one-core pressure and SSH
records. If you supplied `--current`, pass that directory's `cmedit`
to this check using `--editor`.
The full report checks all stages, host and executable identity, corpus
membership, sample counts, eligible comparisons, pixel consistency and
recomputed medians. `--live` additionally compares the recorded source
and helper digests to the current tree. A later editor revision can still
verify the historical results without `--live`.

## Where the work changed

* The [SVG reader](../../../src/formats/svg/dom.rs) borrows plain XML
  attributes from the source. Short tags keep their spans inline.
  Repeated styles and shapes can share data without expanding every
  instance or dropping the work charged to the document.
* The [scan converter](../../../src/vector/raster/scan.rs) keeps active
  edges in order across samples. On suitable rows it integrates the
  area between straight edges. Crossings and complex rows keep the
  bounded sampler. Small repeated shapes can reuse
  [coverage](../../../src/vector/raster/stamp.rs) after checking their
  actual edges. Each cache allows up to 48 masks and 256 KiB of edge
  and coverage storage and dies with the render.
* [Independent row bands](../../../src/vector/raster/bands.rs) share
  suitable work on up to four cores. They preserve drawing order
  and device coordinates. A tight budget or unsupported composition
  can send work back to the serial path. Filter chains reuse temporary
  surfaces after their final consumer and limit work to the affected area.
* [PNG file reads](../../../src/file/png.rs) can stream inputs from
  128 KiB upwards through a reusable 64 KiB block. The decoder checks
  chunk CRCs and the end of the stream. The [DEFLATE reader](../../../src/formats/inflate/prefix.rs)
  can decode two symbols from one short prefix while retaining a
  general path for long, split or invalid codes. PNG export also
  processes opaque colour differences in groups and packs matching
  length and distance codes together.
* The [terminal writer](../../../src/render/transport.rs) sends inline
  graphics in bounded batches. A [negotiated compressor](../../../src/formats/deflate/graphics.rs)
  can reuse earlier scanlines, encode varied opaque photographs with
  a frequency table, or decline a noisy transfer. Equal pixels must
  arrive with or without compression. If every probe is ignored the
  editor retains its terminal-cell fallback.

The CPU-specific paths check features at runtime. The data here describes
the tested x86-64 host. Differences in instruction availability, thread
limits and memory allocators are reasons to repeat the measurements on
the target environment.
