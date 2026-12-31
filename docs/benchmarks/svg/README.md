# SVG loading, memory and fidelity

[Explore the measurements](comparison.html) · [Accuracy and limitations](accuracy.md) · [Method](method.md) · [Medians](medians.csv) · [Paired results](summary.csv) · [Memory after closing](memory.csv) · [Raw data](raw)

These tests compare the updated renderer with [the earlier build](../pictures/README.md),
commit `d716243`. We kept the same 35 SVG and SVGZ inputs and tested new
workloads separately. The release editor and comparison adapters build
with the Rust standard library and no external crates. Third-party
renderers are used only for testing.

## Claims supported by these runs

> In a four-core Linux test, CMeDit exported 35 SVG and SVGZ files
> with median per-file speedups of 3.0× over resvg 0.45.1 and 7.4×
> over librsvg 2.60.0. Median peak resident memory was 36% and 61%
> lower respectively.

> Across seven SVG drawings with Noto CJK text, CMeDit used about
> 79% less peak resident memory than build `d716243` on a simulated
> 10 Mbit/s, 40 ms OpenSSH link. Both builds delivered identical
> images in these uncapped comparisons.

[Check the export comparison](comparison.html#test=render-4&drawing=median) · [Inspect the two-family memory test](comparison.html#test=labels&drawing=mixed&metric=rss)

Keep the [test conditions](method.md) with the numbers. The first
claim includes PNG encoding. For an editor display claim, use the
[terminal comparison](#a-complete-terminal-picture). The second
claim covers the remote editor process and this specific set of
short labels and character grids.

## First picture with large fonts

**A four-character label using Noto Sans CJK JP and Noto Serif CJK JP
opened in 7.32 ms with 14.65 MiB peak RSS.** The previous build took
29.12 ms and peaked at 82.22 MiB for the identical picture. Median
process CPU time fell from 27.67 ms to 5.76 ms. These figures cover
uncapped local launches through the first complete Kitty graphic
on a single logical CPU.

| SVG label | Earlier ms | Current ms | Earlier peak MiB | Current peak MiB |
| --- | ---: | ---: | ---: | ---: |
| Latin control | 6.19 | 5.74 | 11.65 | 11.49 |
| Latin child span in a CJK parent | 16.32 | 5.55 | 47.90 | 11.14 |
| Noto Sans CJK | 16.17 | 6.64 | 47.78 | 12.81 |
| Noto Serif CJK | 18.75 | 6.83 | 60.35 | 12.78 |
| Both CJK families | 29.12 | 7.32 | 82.22 | 14.65 |
| Regular and bold | 26.69 | 7.20 | 70.18 | 14.67 |
| Two names for one family | 26.56 | 6.81 | 69.37 | 12.84 |
| Character references | 15.88 | 6.52 | 47.81 | 12.74 |
| 512 distinct characters | 42.61 | 33.64 | 47.80 | 15.41 |

The seven drawings that actually display CJK text were faster and used
less CPU time and peak resident memory in all 84 paired rounds.
The median per-file reductions were 63.6%, 70.6% and 78.8% respectively.
The ordinary Latin control was close on all three measures. Two of the
seven inputs deliberately repeat the same picture with different
markup. These are [targeted font tests](../../../tools/picture_bench/labels.py).

With the editor limited to **40 MiB of virtual address space**, the
earlier build matched two of the nine controls on a single attempt
each. Six produced different pixels and one returned a blank image.
The updated editor matched every uncapped full-font control in 108
local and 216 OpenSSH launches. Each label also produced a visible
half-block fallback with graphics probes ignored. Timings above exclude
the incorrect or missing pictures.

A larger [collection sweep](../../../tools/svg_fidelity/collection.py)
cycled through 20,976 characters in four Noto styles. All 164 pages
in one 40 MiB process matched the full-font adapter exactly, covering
83,904 character placements. Peak RSS was 17.5 MiB and the editor
retained 11.7 MiB after closing the last page. This checks the
selective reader against CMeDit's full reader. [Other renderers still
differ](accuracy.md#large-fonts).

### How much of that speedup reaches an SSH user?

We repeated all nine drawings with both builds uncapped, eight times
per drawing, after login on a paced OpenSSH link. Both builds had to
send the same complete image. The numbers below cover the seven
drawings containing CJK text.

| 10 Mbit/s, 40 ms round trip | Median change in display time | Median CPU time saved | Median peak RSS saved |
| --- | ---: | ---: | ---: |
| OpenSSH | 1.2% shorter | 46.5% | 78.7% |
| OpenSSH with `-C` | 1.5% longer | 46.1% | 78.8% |

The server-side editor used less peak RSS in **all 112 paired rounds**.
Only the two-family label cleared our threshold for an elapsed-time
win without SSH compression. With compression all seven cases were
close. On these small labels most of the local time saving disappears
in the delay to send a command, negotiate graphics and receive the
picture. The CPU and memory advantage remains. The [underlying
measurements](raw/label-links.json.gz) cover editor processes through
exit and exclude the SSH client, daemon and relay from CPU and RSS.

## A complete terminal picture

On one logical CPU we timed the [first complete graphic](comparison.html#test=kitty&drawing=median)
received on a 120 × 40 PTY. For CMeDit we allowed compressed Kitty uploads. The
other viewers can choose different resolutions and encodings. We
checked the editor's full frame against its fitted reference and
required both other viewers to pass a separate 128-pixel thumbnail
comparison. Fourteen of 16 drawings qualified. GNOME Calculator and
the XApp applet failed that joint check.

| Local Kitty frame, 14 SVGs | CMeDit | Chafa 1.14.5 | timg 1.6.0 |
| --- | ---: | ---: | ---: |
| Elapsed | 35.21 ms | 131.60 ms | 150.38 ms |
| Process CPU | 31.60 ms | 121.47 ms | 144.95 ms |
| Peak resident memory | 14.47 MiB | 34.21 MiB | 71.04 MiB |

CMeDit delivered the picture sooner and used less CPU time and peak
resident memory than both viewers in all 168 qualifying rounds.
The median per-file speedups were 3.90× over Chafa and 5.25× over timg.
The table gives the median value for each program across the same
drawings. Dividing two column medians can give a different ratio.
Across all 16 inputs the previous and updated CMeDit builds were
close on all three measures.

With all graphics probes ignored, 16 of 16 drawings produced visible
half-block rows. Median local time to these rows was 7.85 ms for
CMeDit, 112.74 ms for Chafa and 99.28 ms for timg. These outputs vary
in detail and colour. This fallback test checks delivery only.

### SSH delivery to the terminal

We tested seven drawings on a [paced 10 Mbit/s OpenSSH link](comparison.html#test=ssh&drawing=median)
with 40 ms round-trip delay. Six passed the thumbnail check against
both viewers. They were the chart, curves, Graphviz diagram, radial
gradient, Joy wallpaper and 40,000-box grid. Calculator was outside
the threshold against Chafa. Each row uses eight paired launches per
qualifying drawing on one CPU after authentication.

| Link | CMeDit | Chafa | timg | Speedup over Chafa | Speedup over timg |
| --- | ---: | ---: | ---: | ---: | ---: |
| OpenSSH | 351 ms | 2,220 ms | 579 ms | 5.75× | 1.46× |
| OpenSSH with `-C` | 311 ms | 509 ms | 553 ms | 1.31× | 1.61× |

CMeDit delivered the frame first and used less peak resident memory
than both viewers in **96 of 96** rounds. Median per-file peak RSS
savings were about 61% against Chafa and 81% against timg with
either setting. CMeDit used less process CPU time than both in 92
of 96 rounds. The viewer encodings differ. With SSH compression,
Chafa's median delivery time fell substantially, which narrows the
speed advantage.

All seven standard remote drawings were close to the preceding
CMeDit build in elapsed time. These measurements stop at receipt of
the terminal frame. They exclude physical screen refresh, the cost
of logging in and network behaviour outside the paced link.

One CPU result was less consistent. On the grid without SSH compression,
the updated build used more CPU time in seven of eight rounds, with
medians of 101.44 ms and 89.73 ms for the updated and previous build.
A [separate 16-round repeat](raw/grid-recheck-1.json.gz) measured 116.84 ms
and 109.32 ms respectively. Each build used less CPU in eight rounds
and the median display times differed by 0.3%. The repeat did not
meet the threshold for a clear change. Both sets of measurements are
retained separately.

### Editor memory across sessions

With a 40 MiB address-space limit, every local open of the standard
35 drawings matched the complete uncapped frame. There were 105 fresh
opens per CPU setting. Peak RSS across them reached 28.81 MiB with
one CPU and 28.57 MiB with four.

All **210 additional OpenSSH opens** with that same 40 MiB process
limit matched their uncapped local frames. Each drawing ran three
times per SSH setting on one CPU. The highest editor peak RSS was
28.72 MiB with compression off and 28.65 MiB with it on, rounded
up. Across the files, median time to the complete graphic was
338 ms and 282 ms respectively. These two [capped runs](raw/limited-ssh-1.json.gz)
cover all 35 drawings, including images outside the viewer comparison.

A separate test repeatedly opened and closed the grid, curves,
shadow and styled rules in one editor. The dedicated 100-open CJK session
used a 40 MiB limit, reached 15.99 MiB RSS and retained 11.64 MiB
after the final close.

| 100 opens and closes | Highest resident reading | Resident after last close |
| --- | ---: | ---: |
| One CPU, 48 MiB address space | 30.57 MiB | 11.06 MiB |
| Four CPUs, 48 MiB address space | 30.50 MiB | 11.25 MiB |
| One CPU, uncapped | 34.95 MiB | 15.08 MiB |
| Four CPUs, uncapped | 39.08 MiB | 15.88 MiB |

The [memory log](memory.csv) includes virtual and resident peaks.
A process address-space limit includes mappings and reservations.
Peak RSS counts resident pages. A VM also needs room for the operating
system, SSH and other services.

## Speed on the standard 35 files

**With four CPUs available, CMeDit finished ahead of both comparison
programs in all 420 paired SVG-to-PNG rounds.** Every export was within
the visual limit against both programs on white and black. All 35
decoded RGBA images matched the previous CMeDit build exactly on
both CPU settings. No file showed a clear speed or memory regression
or improvement against that build.

| CPUs | Compared with | Median speedup | Median CPU time saved | Median peak RSS saved | Clear speed wins / close / losses |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | resvg 0.45.1 | 2.11× | 52.6% | 37.8% | 32 / 3 / 0 |
| 1 | librsvg 2.60.0 | 5.32× | 81.7% | 61.8% | 35 / 0 / 0 |
| 4 | resvg 0.45.1 | 3.0× | 49.0% | 36.3% | 35 / 0 / 0 |
| 4 | librsvg 2.60.0 | 7.42× | 78.8% | 61.0% | 35 / 0 / 0 |

These are medians of per-file ratios on one Intel Core i9-10850K
running Linux. [All 15 jobs](load.csv) ran sequentially. Each file
had one warm-up and 12 fresh processes per program with the order
rotated. Times include launch, reading and
writing a complete PNG with the [export adapter](../../../examples/format_io.rs).
A clear win needs at least 10% less time in the median and less time in
at least ten of twelve rounds. On one CPU, CMeDit finished first in
417 of 420 rounds. Four CPUs reduced elapsed time, sometimes at a higher
total CPU cost. Against resvg on that setting, CMeDit used clearly less
CPU time on 31 files and more on one. On the Soft Waves wallpaper
CMeDit used 78.0 ms of CPU time against resvg's 69.5 ms.

Ten separate ImageMagick 7.1.1-43 outputs were checked. None met the
visual limit against both reference renderers. We excluded them from
SVG speed comparisons. This result is specific to the installed build.

## Exporting small text labels

[All 60 path labels](comparison.html#test=path&drawing=median) passed against both Firefox and resvg. On one CPU,
CMeDit finished ahead of resvg 0.45.1 in **720 of 720** timed rounds.
Median time to write a 400 × 400 PNG was 2.32 ms for CMeDit and 11.12 ms
for resvg. The median per-file speedup was 4.79×. Startup and font
selection matter a great deal at this size. These measurements cannot
predict the drawing speed of an already-running browser.

Of the 60 labels, 46 also passed the visual checks on the earlier
CMeDit build. On these 46 the median elapsed time fell by 7.2%.
Four met the clear-win criterion, with the other 42 close. On the
20 ordinary labels the median speedup over resvg was 4.82×.
librsvg 2.60.0 returned blank images for all the path labels, so the
[lettering test](../../../tools/svg_fidelity/lettering.py) excludes
that renderer.

## Shadow and blur costs

These extra drawings isolate filter work. The first five each contain
208 circles. On one CPU the [tinted shadow](comparison.html#test=effects-1&drawing=tinted) took **37.6% less elapsed
time** with byte-identical decoded pixels. The second shadow and the
brightness chain also improved. Black shadow and plain blur stayed
close. There was no clear peak RSS change against the earlier build
on any of the six filter drawings that both builds completed.

| Effect | Earlier, one CPU | Current, one CPU | Earlier, four CPUs | Current, four CPUs |
| --- | ---: | ---: | ---: | ---: |
| Coloured shadow | 63.61 ms | 39.72 ms | 33.94 ms | 29.80 ms |
| Two coloured shadows | 124.75 ms | 99.40 ms | 67.01 ms | 63.22 ms |
| Brightness and shadow | 84.12 ms | 62.00 ms | 54.80 ms | 50.91 ms |
| Black shadow | 37.69 ms | 38.37 ms | 26.63 ms | 28.67 ms |
| Blur | 47.62 ms | 48.51 ms | 17.86 ms | 19.06 ms |

The other six drawings exercise repeated effects on 64 small objects.
Five were incomplete in the earlier build. On one CPU the updated
renderer completed the 64 CSS shadows in 3.65 ms with 4.99 MiB peak
RSS. The matched checks took 20.50 ms in resvg and 1,314.58 ms in
librsvg. This deliberately demanding case magnifies the cost of
applying many small filters. One grid with pairs of shadows exceeded
the visual threshold against librsvg and is excluded from the timed
comparisons. All ten qualifying filter cases finished ahead of both
reference programs in all 120 rounds at each CPU setting.

## What changed in the picture

| Earlier build | Updated renderer |
| --- | --- |
| ![Short curved label with no visible swatches](raw/before.png) | ![Label fitted to the curve and four coloured swatches with shadows](raw/current.png) |

Both pictures came directly from the same [SVG](sample.svg). It specifies
a text length, four CSS colours and an RGB drop shadow. It is an
illustration, outside the timed inputs.

* **Text on paths.** Across four fonts and five strings, 80 of 80 label
  drawings passed the pixel checks against both Firefox and resvg, up
  from 62. The [geometry test](accuracy.md#where-the-letters-sit) also
  checks positions and angles before any pixels are painted.
* **Colour.** All 15,094 samples matched their expected eight-bit RGBA.
  [13,875 matched Firefox](accuracy.md#browser-comparison) exactly after
  compositing on both white and black. Rec. 2020 and linear Display P3
  account for most of the differences.
* **Filters.** Five of six grids used to reach the work limit and show
  no picture. All six now display every shape and every sampled blur or
  shadow edge. All 20 solid paint input controls passed against Firefox
  and librsvg.
* **Ordinary icons.** The count passing both external checks held at
  1,948 of 1,971 at 256 pixels and 1,945 at 64 pixels. The 14 warnings
  at each size went away. Most came from empty layers.

The [accuracy report](accuracy.md) includes losses, unscorable pictures
and disagreements between renderers. Some tests were developed while
making these changes. They measure these workloads on this machine and
cannot predict a success rate for arbitrary SVGs.

## How the editor limits memory

The editor looks up a font when a character needs it. On eligible
SVGs, the document worker gathers the decoded characters and reads only
the required character programs from large CID-keyed CFF1 system fonts.
Glyph numbers, shared subroutines, widths and font-specific transforms
are preserved. Aliases can share a face inside the document. Partially
read faces never enter the global cache.

The [reader](../../../src/vector/font/subset.rs) limits source files to
32 MiB. It tries selective loading for files of at least 8 MiB, up to
4,096 distinct characters and 200,000 text characters, with no SVG image
element that could introduce unknown text. The subset has up to 2 MiB
of font table data and 4 MiB of CFF payload per face. If these conditions
do not hold it can use the existing bounded full reader. The first face
of a collection remains the default. These limits apply to font data,
separately from the process measurements.

Filter layers now use a bounded region around the input and any visible
blur or offset. A final solid-colour shadow can blur its alpha channel
and restore the tint when compositing. The [filter implementation](../../../src/vector/filter.rs)
still limits intermediate buffers and total work.
