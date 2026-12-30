# Opening JPEG, PNG and SVG files in CMeDit

[Interactive comparison](comparison.html) · [All tables](tables.md) · [Medians as CSV](medians.csv) · [Method and reproduction](method.md)

This study predates the SVG renderer and PNG decoder changes. The
[new picture study](../pictures/README.md) repeats the JPEG control,
extends the PNG and SVG comparisons and tests real OpenSSH sessions.

**On four cores CMeDit decoded all 55 full-resolution JPEGs faster than
the default Rust `image` crate when both returned RGBA.** All pixels matched.
CMeDit finished sooner in all 660 paired trials. On one core, 52 of the
55 met the same speed threshold and three were mixed. Ordinary JPEG
decoding was already about this fast in Rust commit `b5f9d45`.

## A claim for the release

> On a four-core Linux test, CMeDit decoded two 12-megapixel camera JPEGs
> to the same RGBA pixels as Rust's `image` crate in 10–14 ms, compared
> with 41–53 ms. Peak process memory was about 38% lower.

The originals are NASA photographs of the
[Aegean Sea](https://images.nasa.gov/details/iss036e036451) and
[Florida at night](https://images.nasa.gov/details/iss040e063570).
They use 4:4:4 colour sampling. The comparison used warm input files and
12 launches per file and decoder. A clear win requires at least a 10%
reduction in the median and a lower value in at least 10 paired rounds.
The exact timings depend on the images and machine.

## Compared with Rust libraries

Rust's [standard library](https://doc.rust-lang.org/std/) has no JPEG decoder.
We tested [`image` 0.25.10](https://docs.rs/image/0.25.10/image/fn.open.html)
using `image::open(path)?.into_rgba8()`. This produces CMeDit's four-byte
pixel layout. The [JPEG implementation](https://docs.rs/image/0.25.10/src/image/codecs/jpeg/decoder.rs.html)
uses `zune-jpeg`. The tests built the comparison in a separate Cargo project.
The editor still has no third-party crates.

Each pair below is **CMeDit / image** with all of the crate's default
features enabled and four cores available. Time runs from reading the
file through having the complete pixel buffer in memory. CPU adds the
work across all threads. Memory is peak resident process memory.

| JPEG | Elapsed ms | CPU ms | Peak MiB |
| --- | ---: | ---: | ---: |
| 24 Kodak scenes, baseline | 1.75 / 2.34 | 1.75 / 2.34 | 5.23 / 6.87 |
| Same 24 scenes, progressive | 1.49 / 4.46 | 4.39 / 4.45 | 6.43 / 6.88 |
| 1.3 MP painting, 4:2:0 | 3.68 / 8.44 | 12.18 / 8.43 | 9.60 / 12.78 |
| 10.5 MP painting, 4:2:0 | 15.67 / 48.25 | 54.76 / 48.25 | 47.49 / 74.15 |
| 12 MP Aegean Sea | 10.00 / 40.66 | 35.60 / 40.66 | 51.95 / 84.63 |
| 12 MP Florida at night | 13.95 / 52.97 | 47.40 / 52.96 | 52.96 / 84.59 |

The Kodak values are medians of the 24 per-photo medians. Baseline and
progressive files encode the same [Kodak scenes](https://r0k.us/graphics/kodak/)
at quality 90. The larger painting is an enlargement. The 55 files include
different encodings of the same pictures.

**CPU usage varies.** Against the default crate, CMeDit clearly used less CPU
on 29 of 55 files, more on three and a similar amount on 23. Parallelism
accounts for much of the progressive JPEG speedup. On one core, those 24
progressive photos took 3.27 ms in CMeDit and 4.48 ms in `image`.

**The output layout matters.** Peak resident memory fell by at least
10% in 30 of the 55 four-core comparisons with the default crate. The
other 25 were mixed. On the 10.5 MP painting, a single RGB buffer
takes 30 MiB and RGBA takes 40 MiB. The allocation counter recorded 70 MiB
at peak for `image` converting to RGBA, 44.33 MiB for CMeDit and 43.50 MiB
for [direct `zune-jpeg` 0.5.19](https://docs.rs/zune-jpeg/0.5.19/zune_jpeg/)
writing RGBA. The benefit depends on the file. The progressive Kodak images
used 3.08 MiB of peak requested heap in CMeDit versus 2.63 MiB through `image`.

**The lower-level decoder is competitive.** With JPEG, PNG and Rayon enabled
in `image`, the 24 small baseline JPEGs took 1.78 ms in CMeDit, 2.32 ms in
`image` to RGBA, 1.69 ms in direct `zune-jpeg` and 1.58 ms when `image`
kept RGB. Against direct `zune-jpeg`, CMeDit was clearly faster on 31 full
JPEGs, mixed on 22 and slower on two. Peak RSS was mixed on 54 of 55.
The [full results](tables.md) include a second Rust decoder, `jpeg-decoder`
0.3.2, and runs starting from compressed bytes already in memory.

**Reduced JPEGs are a separate strength.** At half width and height on the
Aegean image, CMeDit took 8.17 ms and 15.90 MiB versus 35.65 ms and
33.04 MiB for direct `zune-jpeg`. Both returned the same 2128 × 1416 pixels.
The full-resolution comparison excludes all previews.

**PNG results were closer.** On the 24 original Kodak PNGs CMeDit took
3.42 ms against 4.01 ms for `image` to RGBA on four cores, with 4.62 ms
versus 4.01 ms of CPU. On one core the medians were 4.25 and 4.03 ms.
On the 10.5 MP painting the corresponding four-core elapsed times were
71.83 and 103.16 ms. The high-level editor can stream large PNGs,
whereas this decoder test reads a complete file.

## When does a picture reach the terminal?

These times in **milliseconds** include launch, loading, fitting the image
and sending the complete first picture over a local 120 × 40 Linux PTY.
The last column gives CMeDit's fallback time when the terminal ignores every
probe. [All sessions](tables.md#terminal--kitty-graphics) include the previous
build, memory figures, the two viewers in cell mode and transfer sizes.

| Input | CMeDit Kitty | Chafa Kitty | timg Kitty | CMeDit cells |
| --- | ---: | ---: | ---: | ---: |
| JPEG, 1280 × 1014 | 17.41 | 31.79 | 111.84 | 9.63 |
| Progressive JPEG, 1280 × 1014 | 19.00 | 44.63 | 122.82 | 11.56 |
| PNG, 1280 × 1014 | 22.61 | 59.90 | 168.17 | 15.17 |
| Transparent PNG, 1920 × 1080 | 17.88 | 45.15 | 138.84 | 8.03 |
| JPEG, 4096 × 2560 | 38.60 | 72.16 | 134.53 | 19.30 |
| PNG, 4096 × 2560 | 86.09 | 294.55 | 435.69 | 77.46 |
| Lossy WebP, 1280 × 1014 | 44.55 | 53.20 | 163.83 | 36.59 |
| SVG, 2,250 curved paths | 223.60 | 105.43 | 156.18 | 43.36 |

Across all nine JPEG and PNG inputs, CMeDit's first complete picture
arrived sooner than both viewers' in both modes. The 10.5 MP JPEG
initially uses a 2048 × 1280 decode. Zooming can request
more detail. Viewer startup, scaling, antialiasing and transfer formats
differ. For the transparent PNG, `timg` sent only 69 KiB against CMeDit's
2,624 KiB. A remote link could change that ranking. The clock stops
before the emulator paints the picture.

For a separate comparison with ImageMagick, the earlier
[raw-pixel tests](../formats/measurements.md#decode) used the same painting.
The 1280 × 1014 JPEG took 5.95 ms in CMeDit, 24.79 ms in ImageMagick and
8.83 ms in `djpeg`. PNG took 11.94 ms, 38.97 ms and 47.20 ms respectively
in CMeDit, ImageMagick and `pngtopnm`. Those measurements include process
startup and writing the decoded pixels to a file.

## What does this say about SVG maturity?

**Ordinary icons were a strong case. Complex curves and text remain concerns.**
The previous 2,404-icon check established agreement with the Haskell editor.
This [independent sweep](svg-external.tsv) rendered the same files with
CMeDit, resvg and librsvg. On white, a drawing passes if at most 1% of
pixels exceed the 15% RGB error threshold.

| Set | Compared | Within tolerance of resvg | Within tolerance of librsvg | Within both |
| --- | ---: | ---: | ---: | ---: |
| Installed icon paths, 256 px | 2,402 | 2,389 | 2,385 | 2,382 |
| Distinct icons, 256 px | 1,971 | 1,961 | 1,956 | 1,954 |
| [Distinct icons, 64 px](svg-64.tsv) | 1,971 | 1,954 | 1,956 | 1,952 |
| GNOME wallpapers | 10 | 10 | 10 | 10 |
| Feature fixtures | 17 | 13 | 11 | 10 |

Two paths held the same icon that resvg failed to render. They are excluded
from the three-way comparisons. On black, 1,953 of the 1,971 distinct
icons met both thresholds at 256 pixels and 1,952 at 64 pixels.
The sample is specific to this installation and font set.

- **Speed.** End-to-end SVG-to-PNG rendering of the rectangle chart took
  20.20 ms in CMeDit and 30.85 ms in resvg. For 2,250 curved paths the
  times were 341.87 and 80.39 ms. The [terminal results](terminal.json)
  also show the cost on that drawing. The two Rust builds produced
  identical pixels, despite the speed change.
- **Accuracy.** Text and text on a path exceeded the threshold against both
  engines. One installed applet icon used an unsupported lighting filter.
  Reference engines also disagreed with each other on seven of the 17
  feature tests. For the pattern fixture, 4.77% of CMeDit's pixels differed
  from resvg but none exceeded the threshold against librsvg.
- **Diagnostics.** CMeDit reported an unsupported `foreignObject` on
  1,465 of the comparable icon paths. All contained Inkscape's `sodipodi:namedview`
  metadata and none had a literal `<foreignObject>` start tag.
  The [parser](../../../src/formats/svg/dom.rs) maps foreign prefixed
  elements to that label. A warning alone cannot establish missing artwork.

For a release, describe static SVG viewing and editing with known limits.
Prioritise curved-path rendering, text placement and clearer unsupported-element
warnings. The [method](method.md) records the independent checks and limitations.
