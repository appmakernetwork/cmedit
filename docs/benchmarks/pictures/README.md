# CMeDit picture performance

[Website copy](release.md) · [Explore the results](comparison.html) · [All tables](tables.md) · [CSV](medians.csv) · [How we measured](method.md) · [Raw samples](raw)

**CMeDit finished ahead of resvg 0.45.1 and librsvg 2.60.0 on all
35 SVG-to-PNG cases with four cores available.** Each file was tested
12 times per program. CMeDit finished first in all 420 paired rounds.
Every CMeDit output was within the visual threshold against both
renderers on white and black.

The set combines 23 generated cases and 12 installed illustrations.
It includes related drawings used to guide the optimisations. The
independent icon survey below checks how well the result carries over
to ordinary artwork. All tests ran on one Intel Core i9-10850K with
warm inputs, pinned to one or four physical cores.

For editing over SSH, start with [terminal delivery](#time-to-the-first-terminal-picture),
[OpenSSH](#pictures-over-ssh) and [memory limits](#a-small-server-process-budget).
For library comparisons, see [SVG](#svg-bytes-to-pixels-without-png-export),
[PNG](#png-against-rust-libraries) and [JPEG](#jpeg-control-on-this-build).
For command-line tools, see [ImageMagick, djpeg and pngtopnm](#imagemagick-and-command-line-decoders).
The [one-core icon survey](#a-wider-test-on-everyday-icons) covers
1,934 files. The [accuracy audit](#where-svg-still-differs) explains
the exclusions.

## Suggested website copy

> On a four-core Linux test, CMeDit’s renderer and PNG writer converted
> 35 SVG and SVGZ files with a median speedup of 2.9× over resvg 0.45.1
> and 7.3× over librsvg 2.60.0. Across the files, median peak resident
> memory savings were 35% and 60% respectively.

Keep the versions, endpoint and [measurement conditions](method.md)
next to this claim. These figures include file reading and PNG compression.
We launched the editor's [command-line benchmark adapter](../../../examples/format_io.rs)
for each file. It uses the same rendering and encoding code as the editor.
For a terminal claim, use the first-frame results below. The programs
make different tradeoffs between encoding time and file size.

Throughout this study, a **clear win** requires at least a 10% reduction
in the median and a lower value in at least five sixths of paired rounds.
The [tables](tables.md) also count individual faster trials, including
small differences. Group medians give each file equal weight.

## Opening SVG and writing a PNG

The values below are **elapsed milliseconds / peak resident MiB**,
including process startup and output, with four cores available.

| Drawing | Starting commit | CMeDit | resvg 0.45.1 | librsvg 2.60.0 |
| --- | ---: | ---: | ---: | ---: |
| Rectangle chart | 65.17 / 24.05 | **8.36 / 12.88** | 30.89 / 24.06 | 88.01 / 32.36 |
| 2,250 repeated curves | 445.75 / 19.21 | **16.70 / 13.62** | 78.75 / 19.53 | 130.97 / 26.16 |
| 115,260 polyline points | 652.41 / 21.20 | **61.76 / 14.76** | 182.55 / 24.69 | 382.07 / 25.99 |
| 40,000 boxes | 104.43 / 60.67 | **38.38 / 21.36** | 109.39 / 50.95 | 323.25 / 97.78 |
| 28,000 styled boxes | 96.30 / 51.28 | **47.08 / 16.55** | 94.25 / 39.71 | 256.91 / 81.10 |
| 52,000 unused definitions | 95.97 / 58.49 | **25.42 / 16.14** | 61.02 / 51.36 | 353.74 / 126.74 |

The earlier editor at `b5f9d45` completed 21 visually comparable
cases. CMeDit was faster in all 21. Twelve other inputs produced warnings
or missed work in the earlier renderer. Two more, the small text and
Graphviz examples, fell outside the visual limits. None of those 14
counts towards the before-and-after speedup.

The previous release investigation [flagged the 2,250 curves](../formats/README.md)
as a weak point. On exactly that input the interim build had taken
341.87 ms to write the PNG and [223.60 ms to send an uncompressed
terminal graphic](../opening/README.md#when-does-a-picture-reach-the-terminal).
The new figures are 16.70 and 37.71 ms respectively. Those earlier
measurements are useful context. They were collected separately and
are excluded from the paired results.

* **CPU.** CMeDit used clearly less total CPU than resvg on 31 drawings
  and more on one, Soft Waves. Three were close. It used clearly less
  than librsvg on all 35.
* **Memory.** Peak RSS was clearly lower than resvg on 32 drawings
  and close on three. It was clearly lower than librsvg on all 35.
  The 40,000-box grid used about 39 MiB less than the starting commit.
* **Output size.** CMeDit produced a larger PNG than resvg on 27 files
  and a larger PNG than librsvg on 34. The median size ratios were
  1.23× and 1.68×. For the repeated curves, output was 276 KiB in
  CMeDit, 245 KiB in resvg and 171 KiB in librsvg.
* **ImageMagick.** All ten SVG outputs audited with this ImageMagick
  7.1.1-43 installation missed the visual limit. They are listed in
  [the output audit](tables.md#visual-checks) and excluded from SVG
  speed claims. ImageMagick is included in the photo comparison.

**One core.** CMeDit had the lower median on all 35 files against
both programs. It beat resvg in 416 of 420 rounds. There were 32 clear
wins and three close results against resvg, for distinct stroked curves,
strokes without fills and dashed lines. The median speed ratio was
2.15× against resvg and 5.40× against librsvg. The corresponding
median reductions in peak RSS were 37.7% and 60.8%. The repeated
curves took 30.59 ms and peaked at 12.74 MiB in CMeDit.

### A wider test on everyday icons

> On one Linux core, exporting 1,934 distinct desktop SVG icons to
> 256-pixel-wide PNGs took a median 1.34 ms per icon with CMeDit,
> 2.08 ms with resvg 0.45.1 and 8.43 ms with librsvg 2.60.0.

All 1,934 passed both visual checks and rendered without warnings.
We included every qualifying file in the [installed icon survey](#where-svg-still-differs).
The [one-core chart](comparison.html#icons/1) shows medians. The
[record](raw/icons-1.json.gz) also lists the 38 exclusions.
Each program ran six times per icon, including process launch.

* Against resvg, CMeDit had 1,754 clear wins, 91 close results and
  89 losses. It was faster in 10,800 of 11,604 paired rounds. The
  median per-file speed ratio was 1.53×. A high-contrast night weather
  icon went the other way, taking 9.82 ms against resvg's 2.62 ms.
* Against librsvg, CMeDit had 1,923 clear wins, eight close results
  and three losses. It was faster in 11,570 of 11,604 rounds. The
  median per-file speed ratio was 6.25×. The three losses were
  MATE VPN connection icons.
* Peak RSS was similar to resvg on 1,909 icons. The median peaks
  were 5.19 MiB in CMeDit, 5.03 MiB in resvg and 16.27 MiB in librsvg.
  CMeDit's PNGs were larger by a median 33% and 60% respectively.

## SVG bytes to pixels, without PNG export

Would CMeDit still win if both renderers were called from Rust and
neither wrote a file? On four cores, **yes on 28 of 34 comparable
inputs** against resvg 0.51.0. The median speed ratio was 2.21×.
The same executable also tested resvg 0.45.1, with 32 wins for
CMeDit, one close result and two wins for resvg.

The [in-memory test](comparison.html#native) starts with the file bytes
in memory. It stops with a reusable scene and a full-size raster.
Both resvg versions return premultiplied
RGBA. CMeDit returns straight RGBA. The benchmark compares their visible
colours on white and black. One lighting effect fell outside the visual
limit against 0.51.0 and was excluded for that version.

Each entry is **elapsed ms / total CPU ms / peak resident MiB** on
four cores. These data are separate from the command-line comparison.

| Drawing | CMeDit | resvg 0.51.0 | resvg 0.45.1 |
| --- | ---: | ---: | ---: |
| 2,250 repeated curves | 13.29 / 34.95 / 13.62 | 57.24 / 57.21 / 11.63 | 64.53 / 64.46 / 11.99 |
| 2,250 distinct curves | 28.16 / 93.34 / 13.67 | 69.18 / 69.09 / 11.72 | 76.43 / 76.40 / 12.15 |
| 40,000 boxes | 35.08 / 35.03 / 21.48 | 81.70 / 81.68 / 30.79 | 90.45 / 90.39 / 51.52 |
| 28,000 styled boxes | 43.93 / 43.92 / 16.43 | 69.77 / 69.74 / 25.72 | 76.04 / 76.03 / 39.38 |
| 52,000 unused definitions | 23.49 / 23.44 / 16.22 | 47.05 / 47.00 / 51.40 | 54.64 / 54.54 / 51.70 |
| Gaussian blur | 31.47 / 78.21 / 23.34 | 22.81 / 22.73 / 31.00 | 213.30 / 213.22 / 34.66 |
| 48 separate shadows | 29.51 / 29.49 / 10.81 | 9.84 / 9.84 / 11.21 | 65.16 / 65.02 / 11.30 |

**The most reliable memory advantage is on element-heavy drawings.**
Against 0.51.0, CMeDit used clearly less peak RSS on 12 files, more on
four and similar amounts on 18. It used less total CPU on 14, more on
15 and similar amounts on five. Parallel painting often reduced the wait
while increasing total CPU. The newer resvg was faster on the three
blur and shadow cases and three small icons. The separate phase
measurements in the [CSV](medians.csv) distinguish time spent parsing
from time spent painting.

On one core, CMeDit was clearly faster than resvg 0.51.0 on 21 files,
close on four and slower on nine. The median paired speed ratio fell
to 1.20×. The repeated curves still took 26.29 ms against 58.04 ms,
but the distinct stroked curves took 86.86 ms against 69.41 ms.

## A small server process budget

> With one CPU core shared by OpenSSH and the applications, CMeDit
> displayed all 35 SVG and SVGZ files under a 40 MiB process
> address-space limit. Across 210 fresh launches the editor's highest
> recorded peak RSS was 28.98 MiB.

In this [combined server test](comparison.html#limited), three fresh
editors opened each file with SSH compression off and three more with
it on. The link was paced at 10 Mbit/s with a 40 ms round trip. Every
upload matched the uncapped render. With compression off, the cell
preview arrived in a median 95 ms and the complete picture in 345 ms.
With compression on, those figures were 69 and 284 ms. The 40,000-box
grid recorded the highest peak in both configurations.

This was an authenticated OpenSSH session on a single Linux host.
The limit covered the editor. The SSH processes and OS need additional
memory. [See the full setup](method.md#memory-on-small-machines).

**Separately, 210 of 210 local opens produced a verified graphic under a 40 MiB
address-space limit.** Each of the 35 drawings opened three times per
core setting in the real editor on a 120 × 40 terminal. Each upload
matched the warning-free, uncapped viewport pixel for pixel. The highest
peak resident memory was 29.19 MiB on one core and 28.75 MiB on four,
both for the 40,000-box grid.

In a separate test the same editor opened and closed four drawings
five times, returning to a text document after every close.

| CPU cores | Address-space cap | Initial RSS | Highest resident reading | RSS after close 20 |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 48 MiB | 7.96 MiB | 30.61 MiB | 11.02 MiB |
| 4 | 48 MiB | 8.05 MiB | 30.34 MiB | 11.15 MiB |
| 1 | Uncapped | 7.98 MiB | 35.59 MiB | 15.04 MiB |
| 4 | Uncapped | 8.04 MiB | 39.27 MiB | 15.95 MiB |

**After 100 opens and closes.** Four new editor processes repeated
the same sequence 25 times each. All 400 uploads matched. With the
48 MiB cap, the highest resident readings were 30.53 MiB on one
core and 30.70 MiB on four. After the hundredth close, they were
10.93 and 11.41 MiB respectively. The uncapped sessions finished
at 15.36 and 16.05 MiB. Some memory stayed resident after closing.
The [individual traces](comparison.html#limits/4/long) show
the variation from one drawing to the next.

Use the 40 MiB result for **fresh opens only**. During development,
repeating the largest files at that limit was unreliable, and some
fresh opens failed at 36 MiB. The 48 MiB test includes repeated use.
The limit applies to the editor's virtual address space. A VM also
needs room for its operating system, SSH, other processes and different
documents. The [test details](method.md#memory-on-small-machines)
explain how allocator settings affect these numbers.

## Time to the first terminal picture

> On a four-core Linux desktop, CMeDit delivered the first complete
> terminal graphic in a median 23.9 ms across 20 comparable SVG, JPEG
> and PNG files. Chafa took 71.3 ms and timg took 137.0 ms. CMeDit
> also used less peak resident memory on each of those files.

These [local **120 × 40 PTY** measurements](comparison.html#kitty)
run from process launch through delivery of the complete graphics
frame. They exclude terminal painting.
We offered Kitty zlib compression to the editor. Chafa 1.14.5 sent raw
pixels and timg 1.6.0 sent inline PNG. Each program chose its own fit.
The programs were allowed the same four cores.

| Input | CMeDit ms / MiB | Chafa ms / MiB | timg ms / MiB |
| --- | ---: | ---: | ---: |
| Graphviz diagram | 13.58 / 13.06 | 40.11 / 29.82 | 101.75 / 68.94 |
| Rectangle chart | 15.99 / 12.39 | 55.60 / 36.66 | 119.58 / 73.96 |
| 2,250 repeated curves | 35.07 / 14.69 | 103.59 / 32.86 | 156.89 / 68.83 |
| 40,000 boxes | 71.53 / 31.68 | 307.77 / 104.03 | 384.71 / 148.25 |
| JPEG 4:2:0 | 19.82 / 19.83 | 32.73 / 23.44 | 111.92 / 64.94 |
| Progressive JPEG | 21.07 / 19.58 | 44.97 / 26.00 | 122.78 / 67.77 |
| Painting PNG | 23.76 / 18.84 | 59.99 / 26.68 | 167.74 / 73.11 |
| Interface PNG | 10.63 / 19.04 | 44.76 / 30.12 | 137.90 / 81.59 |

We ran 22 files. The [shared comparison](tables.md#same-set-of-viewer-comparisons)
includes 14 SVGs, three JPEGs and three PNGs. Two icons differed in
the [thumbnail check](tables.md#terminal-image-sizes-and-differences).
CMeDit also finished sooner on those two, and their timings are
available in the tables. The main comparison uses only the 20 files
inside the thumbnail limit against both other viewers. A similar
thumbnail does not establish full-resolution pixel equality.

Across those 20, the median paired speed ratios were 3.01× against
Chafa and 5.60× against timg. Median reductions in peak RSS were
55.8% and 78.6% respectively. Total CPU was lower on every file.

**What changed for an editor user?** On the nine SVGs with comparable
graphics and no warnings in the earlier editor, all nine opened faster
and used less CPU. For the repeated curves the first graphic arrived
in 35.07 ms, down from 266.01 ms. The 40,000-box grid went from
133.53 to 71.53 ms and from 69.46 to 31.68 MiB peak RSS. Both versions
could negotiate zlib. The six raster inputs showed smaller changes,
with two clear speed wins and four close results.

**One core.** The 20 shared files again used less elapsed time,
total CPU and peak resident memory in CMeDit. Median times to the
first graphic were 33.75 ms for CMeDit, 112.97 ms for Chafa and
143.48 ms for timg. Across the 14 comparable SVGs the median peak
RSS was 14.71 MiB, 34.13 MiB and 71.03 MiB respectively.

**No graphics replies.** All 22 inputs produced a usable half-block
picture. The median of the 22 four-core file medians was 11.08 ms
for CMeDit, 58.56 ms for Chafa and 99.52 ms for timg. The viewers
make different choices about colour and symbols.

## Pictures over SSH

> In an authenticated OpenSSH session paced at 10 Mbit/s and 40 ms
> round-trip delay, CMeDit delivered six comparable SVGs in a median
> 343 ms. Chafa took 2,184 ms and timg took 536 ms. SSH stream
> compression was off. Median application peak RSS was 12.7 MiB,
> 32.8 MiB and 69.8 MiB respectively.

The [SSH clock](comparison.html#ssh) ran from submitting the command
to receiving the complete graphic. For the first comparison the
client and server shared four cores on one host. The
[link test](method.md#the-ssh-experiment) uses real OpenSSH with
controlled local pipes. It excludes login, connection setup, network
jitter and physical screen painting. Memory and CPU cover the viewer
or editor process alone.

We sent seven SVGs, a JPEG and two PNGs eight times per program.
The Calculator icon fell outside the thumbnail limit against Chafa.
The other nine are shown below. The first timing is a readable
cell preview in CMeDit. The remaining columns are the complete
terminal graphics. All values are **milliseconds**.

| Input | Preview | CMeDit | Chafa | timg |
| --- | ---: | ---: | ---: | ---: |
| Rectangle chart | 85.23 | 246.78 | 1,287.76 | 401.24 |
| 2,250 repeated curves | 112.21 | 400.74 | 2,113.86 | 1,100.99 |
| Graphviz diagram | 87.32 | 231.81 | 2,688.01 | 914.48 |
| Radial gradient | 59.70 | 346.40 | 2,058.62 | 449.32 |
| Joy | 57.65 | 339.42 | 2,341.74 | 443.76 |
| 40,000 boxes | 140.22 | 576.82 | 2,254.41 | 623.63 |
| JPEG 4:2:0 | 90.84 | 1,664.63 | 1,998.40 | 1,414.41 |
| Painting PNG | 95.79 | 1,660.24 | 2,035.75 | 1,554.71 |
| Interface PNG | 76.24 | 159.36 | 2,350.21 | 311.58 |

CMeDit delivered the complete graphic first on all 48 paired SVG
rounds. The 40,000-box case was close against timg. On the five
shared SVGs also comparable to the earlier editor, all five met
the clear speed criterion. For the repeated curves, CMeDit improved
from 630.82 to 400.74 ms.

**The JPEG changed the ranking.** The 91 ms preview was useful,
but timg finished the graphic about 250 ms sooner. It sent 1,484 KiB
of terminal output compared with CMeDit's 1,939 KiB. On the painting
PNG, timg also finished sooner, by less than 10%. CMeDit had clearly
lower peak RSS than either viewer on all nine files.

**[With SSH compression](comparison.html#ssh-c) (`-C`).** On the same six SVGs, median delivery
times dropped to 280.89 ms for CMeDit, 466.00 ms for Chafa and 500.37 ms
for timg. All 48 paired rounds again finished first in CMeDit. Joy
was close against Chafa. Chafa benefited particularly from SSH
compression because it sends raw graphics. The median application
peaks were 12.65, 32.51 and 69.98 MiB respectively. The JPEG still
favoured timg at 1,122 ms versus CMeDit at 1,280 ms.

For the six comparable SVGs, the cell preview arrived in a median
86 ms without SSH compression and 51 ms with compression. Every
preview preceded a verified graphic. A preview can help with navigation,
but use the complete-frame times for a viewer comparison.

**[One core over SSH](comparison.html#ssh/1).** We pinned the server,
client, relay and applications to one shared CPU core and repeated
the seven SVGs. The same six qualified for the joint comparison.
With SSH compression disabled, CMeDit took 373 ms, Chafa 2,206 ms
and timg 585 ms at the median. Application peak RSS was 12.80,
32.55 and 70.05 MiB respectively. CMeDit used clearly less elapsed
time, total CPU and peak memory on each of the six.

With [one core and `-C`](comparison.html#ssh-c/1), the median times
were 304, 510 and 550 ms respectively. Peak RSS was 12.75, 32.45
and 70.06 MiB. Joy was close against Chafa. The other five were
clear wins against both programs.

Across the two core settings and two compression settings, CMeDit
delivered the first complete graphic sooner than both viewers in
**[191 of 192 paired rounds](tables.md#common-svgs-over-ssh)** on
those six SVGs. The exception was a
single Joy round at 310 ms for CMeDit and 306 ms for Chafa. Peak
application RSS was lower than both viewers in all 192 rounds.

## PNG against Rust libraries

> CMeDit opened 35 of 36 PNGs clearly faster than both Rust
> `image` 0.25.10 and direct `png` 0.18.1 when all three produced RGBA.
> On the 24 Kodak photographs, median times were 2.87 ms, 4.01 ms
> and 3.92 ms respectively.

This [four-core comparison](comparison.html#file) used warm files. It includes CMeDit's
document-opening path with streaming where applicable. It ends when
the pixels are available in memory, before any terminal output. The
[default-feature `image` path](https://docs.rs/image/0.25.10/image/fn.open.html)
and the [direct PNG path](https://docs.rs/png/0.18.1/png/struct.Transformations.html)
ran in the same executable as CMeDit. The editor itself still has no
third-party Rust crates.

All 36 RGBA results matched exactly. CMeDit recorded the lower median
on every file, including the tiny workshop image where all three
were within 0.02 ms. It finished sooner in 429 of 432 rounds against
`image` and 424 of 432 against `png`. Each cell below gives
**elapsed ms / total CPU ms / peak resident MiB**.

| PNG | CMeDit open | image → RGBA | png → RGBA |
| --- | ---: | ---: | ---: |
| 24 Kodak photographs | 2.87 / 3.81 / 6.32 | 4.01 / 4.01 / 6.34 | 3.92 / 3.91 / 5.18 |
| Painting, 1.3 MP | 8.74 / 11.89 / 9.74 | 12.95 / 12.95 / 12.34 | 12.92 / 12.92 / 8.72 |
| Painting, 10.5 MP | 60.86 / 88.96 / 44.80 | 102.87 / 102.83 / 73.72 | 105.09 / 105.05 / 43.69 |
| Contact sheet, 9.4 MP | 58.24 / 83.38 / 40.81 | 88.57 / 88.57 / 66.71 | 90.67 / 90.68 / 39.67 |
| Transparent interface | 2.93 / 4.57 / 12.69 | 3.94 / 3.94 / 11.83 | 3.89 / 3.89 / 11.61 |
| Adam7 interlaced | 11.12 / 12.75 / 9.62 | 15.33 / 15.30 / 12.44 | 15.27 / 15.27 / 8.66 |

**Memory depends on the alternative and the measurement.** Compared
with `image`, CMeDit reduced the median paired peak of requested Rust
heap by 35% on the Kodak set, yet the resident peaks were nearly
identical. For the 10.5 MP painting, CMeDit requested 40.28 MiB at
peak, including the 40 MiB raster. Reading the whole compressed input
first in CMeDit raised this to 56.86 MiB. The `image` path needed
70.00 MiB and direct `png` needed 40.28 MiB. Direct `png` also had
clearly lower peak RSS on 31 of 36 files. Do not advertise a blanket
memory advantage.

**CPU also varies.** CMeDit clearly used less CPU than `image` on
18 cases, more on two and a similar amount on 16. Both losses were
RGBA inputs. Letting the libraries keep native RGB or grayscale
can save work and memory if an application needs fewer channels.
The [full tables](tables.md) include those controls.

**One core.** Against `image`, there were 22 clear speed wins and
14 close cases. Against direct `png`, there were 20 wins and 16 close
cases. The median Kodak file opened in 3.50 ms in CMeDit, 4.08 ms
in `image` and 4.01 ms in `png`. On the translucent RGBA input
CMeDit took 13.21 ms, slightly longer than both controls.

**[PNG bytes already in memory](comparison.html#bytes).** Removing file reads preserved the
four-core result of 35 wins and one close case against each RGBA
control. The median Kodak decode took 2.75 ms for CMeDit, 3.89 ms
for `image` and 3.80 ms for `png`. This isolates decoding from the cost
of opening a document.

**Change since the [earlier study](../opening/README.md).** All 28
overlapping PNG inputs and their RGBA results matched by digest. Using
the same read-all path as before on the 24 Kodak photos, four-core
elapsed time fell from 3.42 to 2.95 ms and CPU from 4.62 to 3.90 ms.
On one core the elapsed time went from 4.25 to 3.58 ms. The 10.5 MP
painting went from 71.83 to 61.86 ms on four cores. These are
separate runs. The comparison executable also changed, so use the
same-build controls above for memory claims.

## JPEG control on this build

> CMeDit decoded 55 full-resolution JPEGs to the same RGBA pixels
> as the Rust `image` crate. It finished sooner in all 660 four-core
> trials. On two 12-megapixel camera photos it took 10–14 ms and
> used 37–38% less peak resident memory.

The [55 inputs](comparison.html#jpeg) and all final RGBA hashes matched the
[earlier study](../opening/README.md). The same Rust executable
measured both the PNG and JPEG results above. The JPEG clock includes
the file read, with no reduced preview. `image` used all default features,
including its [zune-jpeg decoder](https://docs.rs/image/0.25.10/src/image/codecs/jpeg/decoder.rs.html).
Each cell gives **elapsed ms / CPU ms / peak resident MiB** on four cores.

| JPEG | CMeDit RGBA | image → RGBA | image native |
| --- | ---: | ---: | ---: |
| 24 Kodak baseline | 1.77 / 1.77 / 5.54 | 2.32 / 2.32 / 7.00 | 1.57 / 1.57 / 5.48 |
| 24 Kodak progressive | 1.49 / 4.31 / 7.18 | 4.47 / 4.47 / 7.01 | 3.79 / 3.79 / 6.68 |
| Painting, 4:2:0 | 3.61 / 11.89 / 10.18 | 8.43 / 8.43 / 12.98 | 6.46 / 6.46 / 8.64 |
| Painting, progressive | 5.61 / 15.72 / 12.19 | 18.95 / 18.94 / 13.05 | 16.97 / 16.98 / 12.69 |
| 10.5 MP enlargement | 15.62 / 54.39 / 48.16 | 48.03 / 48.03 / 74.25 | 33.94 / 33.93 / 37.61 |
| 12 MP Aegean Sea | 10.03 / 35.55 / 52.35 | 41.02 / 41.02 / 84.76 | 24.73 / 24.73 / 39.74 |
| 12 MP Florida at night | 14.21 / 47.56 / 53.64 | 53.08 / 53.08 / 84.86 | 36.73 / 36.71 / 41.00 |

All 55 met the four-core speed criterion against `image` returning RGBA.
CMeDit clearly used less CPU on 29 files, more on three and a similar
amount on 23. On one core, 53 files were clear speed wins and two were
close. The two camera photos took 33.10 and 44.38 ms against 40.95 and
53.26 ms.

Keep **RGBA** in the claim. When `image` retained its native channel
layout instead, CMeDit was clearly faster on 31 files and slower on 16,
with eight close results on four cores. The native library used less
memory than CMeDit on both 12 MP photographs.

## ImageMagick and command-line decoders

> On seven JPEG and PNG files, CMeDit and ImageMagick 7.1.1-43
> produced byte-for-byte identical raw RGBA. With four cores available,
> CMeDit had a median 4.28× speedup and 64% lower peak resident memory.

This is an [export benchmark](comparison.html#raster). Each program launched, read the file,
decoded it, wrote the entire raster to a memory-backed filesystem
and exited. CMeDit used the [benchmark adapter](../../../examples/format_io.rs).
All 84 four-core rounds were faster than ImageMagick Q16. CMeDit
also spent less total CPU time on all seven cases. With one core,
the median speedup was 3.19× and the median peak reduction was 66%.

Each entry is **elapsed ms / peak resident MiB** on four cores.
The specialist tools emit three channels with a Netpbm header. We
excluded the transparent PNG from the RGB comparison.

| Input | CMeDit | ImageMagick | djpeg | pngtopnm |
| --- | ---: | ---: | ---: | ---: |
| JPEG 4:2:0 | 6.02 / 10.05 | 25.16 / 25.83 | 8.82 / 1.94 | — |
| Progressive JPEG | 7.69 / 11.85 | 37.17 / 25.87 | 20.64 / 5.63 | — |
| Painting PNG | 10.96 / 9.28 | 38.74 / 25.66 | — | 46.29 / 6.04 |
| PNG, 10.5 MP | 74.41 / 44.32 | 267.24 / 148.23 | — | 355.10 / 32.48 |
| Interface PNG | 6.74 / 12.21 | 35.85 / 36.09 | — | — |
| Noise PNG | 4.91 / 7.37 | 21.05 / 18.84 | — | 24.76 / 4.67 |
| JPEG, 10.5 MP | 29.76 / 47.74 | 144.35 / 148.45 | 44.64 / 1.95 | — |

CMeDit finished sooner than both specialist tools on their applicable
four-core cases. Both specialists used **less peak RSS on every case**
they handled. On one core, `djpeg` from libjpeg-turbo 2.1.5 beat
CMeDit on the large JPEG, 44.97 to 50.27 ms. The smaller baseline
was close and CMeDit was faster on the progressive JPEG. The three
opaque PNGs were faster in CMeDit than in Netpbm 11.10.2 on both
core settings.

## Where SVG still differs

Our visual check allows up to 1% of pixels to differ visibly on
**each** of two backgrounds. The [method](method.md#visual-checks-and-selection)
defines a visible difference. A missing small detail can pass this test.
The [scores](tables.md#visual-checks) include disagreements between the
reference programs themselves.

Of the 35 SVG-to-PNG cases, the worst CMeDit result was 0.558% of pixels
on the rounded boxes. The small type example improved from 2.37%
to 0.0015% and the Graphviz diagram from 1.91% to 0.26%. These are
the larger differences over both backgrounds and both command-line
references.

The XApp status icon shows why the version matters. CMeDit now applies
morphology and distant lighting skipped by the Haskell reference.
At 256 pixels, it was within 0.17% of the two reference commands.
The newer resvg 0.51.0 library and CMeDit disagreed on 8.41% of that
icon. The in-memory comparison excludes the pair. The original
[Haskell comparison](../../parity/rendering.md) remains useful for
detecting regressions in features both editors support.

We also rendered all 2,404 installed icon paths, representing 1,972
distinct files by digest. One duplicated VPN drawing could not be
scored because resvg exited with an error. At 256 pixels, 1,948 of
the remaining 1,971 drawings were within both references. Seven
missed both, including the XTerm and MATE touchpad icons. The two
references themselves disagreed beyond the threshold on 19.

Compared with the [earlier audit](../opening/svg-external.tsv) on
those same files, one icon moved inside both limits and none moved
out. Warnings fell from 1,177 to 14. Most of that change came from
recognising Inkscape viewport metadata that had been mistaken for
visible `foreignObject` content. It would be misleading to count those
as new rendering successes. The remaining warnings concern filter
inputs `BackgroundImage` and `BackgroundAlpha`.

At 64 pixels, the same 1,945 of 1,971 icons as before passed both
checks. The reference tools disagreed on 25. At this size the XApp
icon differed on 5.27% of pixels against resvg and 0.59% against
librsvg on white. The two reference renderings differed by 4.83%.

All ten wallpaper rasters were within both limits. Two contained
scripts, which the editor skipped. Only ten of 17 feature examples
were within both limits, unchanged from the prior study. The two
examples outside both were colour syntax and text on a path. The
other five split the references. Check fonts, small labels, complex
filters and colour handling on the actual artwork before relying on
the result. These measurements support a speed claim for the stated
inputs, with no general claim of SVG conformance.
