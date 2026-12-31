# SVG rendering accuracy

[Study overview](README.md) · [Before and after](comparison.html) · [All visual scores](raw/visual.tsv) · [Group totals](visual.csv) · [Method](method.md)

The comparisons use CMeDit `d716243` as the starting point. The 173
drawings include 154 original or generated controls, nine more for
font memory and ten copies that change selected declarations. The
originals stay in the results. A visual pass allows at most 1% of
pixels above the [difference threshold](method.md#accuracy) on each
of two backgrounds. It can miss a small detail. For that reason we
also measured positions, sampled colours and checked for shadows
outside their source shapes.

## Text on paths

In the four-font test we set five short labels in each face. Each
label appeared as ordinary text, on a straight path, on a bend and on
a wave. **62 of 80** previously passed against both Firefox ESR 140.10.0
and resvg 0.45.1. **All 80** now pass. The largest current differences
are 0.325% against Firefox and 0.171% against resvg, rounded up.
librsvg 2.60.0 drew the 20 ordinary labels but left the 60 path
labels blank. The raw file records that as well as the pixel scores.

| Test | Reference | Before | Updated |
| --- | --- | ---: | ---: |
| Four fonts, ordinary and path labels | Firefox | 62/80 | 80/80 |
| Same labels | resvg | 63/80 | 80/80 |
| One requested text length | Firefox | 0/18 | 18/18 |
| One requested text length | resvg | 12/18 | 2/18 |
| Competing parent and child lengths | Firefox | 0/6 | 0/6 |
| Decoration on four path shapes | Firefox | 10/16 | 16/16 |
| Same decoration | resvg | 10/16 | 12/16 |

The original 200 × 200 `textpath.svg` includes an arc, a wave and an
underlined label with bold text. On white the difference fell from
1.050% to 0.145% against Firefox and from 1.895% to 1.723% against
resvg. On the arc alone it fell from 0.360% to 0.015% against Firefox
and grew from 0.488% to 0.568% against resvg. We kept both scores.

### Where the letters sit

CMeDit now measures the first subpath, estimates distance by integrating
the speed along each curve and evaluates a tangent at each letter's
midpoint. Placement takes account of kerning, author-supplied
[`pathLength`](https://www.w3.org/TR/SVG2/paths.html#PathLengthAttribute),
offsets, reversed paths and a closing segment. Underlines, overlines
and strike-throughs can follow the baseline. The [path reader](../../../src/formats/svg/text/track.rs)
bounds subdivision and decoration work independently of zoom.

The table shows 95th percentile absolute errors against an independent
double-precision calculation. The comparisons inspect glyph transforms
before drawing. This separates path geometry from font choice and
antialiasing.

| Probe set | Position before | Position now | Angle before | Angle now |
| --- | ---: | ---: | ---: | ---: |
| [1,339 positions on 13 curves](raw/normal.tsv) | 0.444615 | 0.003125 | 5.376794° | 0.001737° |
| [12,448 positions on 400 seeded curves](raw/stress.tsv) | 0.580116 | 0.004327 | 5.945318° | 0.001963° |

Position is in SVG user units. The hardest cases include cusps and
two reversals close together. A tangent error reached 180° in the
earlier stress run. The largest error in the new run was 0.076°,
rounded up.

For nested lengths, CMeDit fits the child before adjusting the parent,
following the [SVG text layout procedure](https://www.w3.org/TR/SVG2/text.html#TextLayoutAlgorithm).
Removing just the child's length and adjustment left Firefox's images
byte-identical in all six cases. CMeDit's output changed and passed
against Firefox on all six simplified drawings. Authors needing
consistent results across these viewers can specify one length on
the outer text. Bidirectional layout, complex shaping, ligatures,
variation selectors and regional face selection in collections remain
limited.

## Colour

The [swatch tests](raw/colours.tsv) compare actual rendered pixels with
eight-bit straight RGBA values, including opacity. They allow no channel
error. The generated distributions are designed to exercise the new
syntax. They do not estimate how often these colours occur in practice.

| Sample | Exact before | Exact now |
| --- | ---: | ---: |
| CSS declarations, inheritance and invalid values | 4/20 | 20/20 |
| Generated RGB, HSL, HWB and sRGB values | 1,039/6,882 | 6,882/6,882 |
| 512 in-gamut colours written 16 ways | 0/8,192 | 8,192/8,192 |

The renderer understands additional [CSS Color 4](https://www.w3.org/TR/css-color-4/)
syntax including Lab, LCH, OKLab, OKLCH, Display P3 and linear sRGB.
Invalid declarations can now leave an earlier valid paint in force.
Output uses eight-bit sRGB with channel clipping. Embedded ICC transforms,
perceptual gamut mapping and arbitrary CSS expressions are outside this
test.

### Browser comparison

Firefox ESR 140.10.0 and CMeDit agreed exactly on both backgrounds for
**13,875 of 15,094 swatches**. All 2,882 HSL, 1,000 RGB, 2,000 sRGB and
linear sRGB, 512 Display P3 and 4,096 Lab, LCH, OKLab and OKLCH cases
agreed. See the [per-space totals](firefox-colours.csv) and
[all RGBA and browser samples](raw/swatches.tsv.gz). This is a stricter
test than the full-picture threshold.

* Firefox returned the inherited magenta for all 512 linear Display P3
  values and for the ICC fallback declaration in the syntax group.
  CMeDit converts [linear Display P3](https://www.w3.org/TR/css-color-4/#predefined-display-p3-linear).
* Only two of 512 Rec. 2020 values agreed. The largest channel difference
  was 92 levels out of 255. CMeDit uses the 2.4 power function from the
  [CSS Color 4 conversion code](https://www.w3.org/TR/css-color-4/#color-conversion-code).
* 196 of 1,000 HWB results differed by up to 11 levels. Of these, 195
  had a white or black component above 100%. CMeDit uses the original
  proportions for [achromatic HWB](https://www.w3.org/TR/css-color-4/#the-hwb-notation).
  The remaining case differed by one level after compositing.

The original `colors.svg` still differs on 4% of pixels against Firefox
and librsvg. One 40 × 40 swatch supplies green followed by a reference
to an unavailable profile. CMeDit uses the [SVG 1.1 fallback colour](https://www.w3.org/TR/SVG11/color.html).
Removing just that reference left CMeDit's output byte-identical and
brought both differences to zero. Against resvg the original scored
16.005%. Spelling the fallback and three other paints as hex left
CMeDit's pixels unchanged and reduced that difference to 0.005%.

## Filters

* All 20 solid `FillPaint` and `StrokePaint` cases now passed against
  Firefox and librsvg, up from four. Four have intentionally transparent
  results. Only two of the 20 now pass against resvg.
* The six grids place separate filters on 64 objects each. Five grids
  were blank before. All six now show every centre and every sampled
  halo. No pixels exceeded the threshold against Firefox or resvg.
  librsvg differed by 4.693% on the paired-shadow grid.
* The renderer recognises an exporter-defined result called
  `BackgroundImageFix` as an ordinary intermediate image. Real
  `BackgroundImage` and `BackgroundAlpha` inputs, non-solid filter
  paint sources and turbulence remain unsupported. Empty shapes with
  [object bounding box units](https://www.w3.org/TR/SVG2/coords.html#ObjectBoundingBox)
  can bypass the filter without allocating an image.

The original `filters.svg` differs from Firefox on 1.5% of pixels.
One black rectangle points to a missing filter. The
[existing CMeDit behaviour](../../../tests/original/svg_filters.rs)
hides this shape, as does resvg. Firefox and librsvg paint it
unfiltered, consistent with the [Filter Effects URL rule](https://www.w3.org/TR/filter-effects-1/#FilterProperty).
Removing the bad reference from a copy left Firefox's pixels unchanged
and reduced the difference against Firefox to zero. The difference
against librsvg fell from 2.48% to 0.98%. Avoid dangling filter links.

## Large fonts

The nine font memory drawings deliberately keep the same rendered
content between builds. Both uncapped adapters produced identical RGBA
at the original drawing size. No pixels exceeded the visual threshold
against librsvg. Eight drawings passed against resvg. The alias example
was outside the limit. One passed against Firefox and the dense grid
differed on 11.259% of pixels on white. Those external differences are
unchanged. The memory tests require exact agreement between CMeDit's
full-font and selective paths at the terminal viewport size.

## Installed artwork

We compared every SVG path in `/usr/share/icons` with the
[earlier study](../pictures/README.md#where-svg-still-differs).
The 2,404 paths represent 1,972 distinct files. resvg failed on one
duplicated drawing, leaving 1,971 scorable files. Both runs used the
same input digests and reference scores.

| Width | Passed both before | Passed both now | Warnings before | Warnings now |
| --- | ---: | ---: | ---: | ---: |
| [256 pixels](raw/legacy-256.tsv.gz) | 1,948 | 1,948 | 14 | 0 |
| [64 pixels](raw/legacy-64.tsv.gz) | 1,945 | 1,945 | 14 | 0 |

The 13 Nemo drawings with empty filtered layers already passed. On the
Thunderbird icon, differences at 256 pixels fell from 0.406% and 0.372%
on white to zero. The high-contrast Help icon now agrees with librsvg
on white and differs more from resvg. The number outside **both**
limits at 256 pixels fell from seven to six. No file moved in or out
of the group passing both limits.

An additional diagnostic fits both axes to the rounded output rectangle.
It gives 1,952 passes at [256 pixels](raw/pixels-256.tsv.gz) and 1,949
at [64 pixels](raw/pixels-64.tsv.gz). Those four extra passes at each size
come from how the comparison scales the image. The table keeps the
historical scaling. Only 10 of the 17 original project drawings pass both
external checks under either scaling method. The separate
[Haskell comparison](../../parity/rendering.md) measures compatibility
with CMeDit's older renderer.
