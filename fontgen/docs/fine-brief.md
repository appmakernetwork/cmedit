# CMeDit Fine: design brief

**Goal:** the most readable proportional sans we can make for text on a
screen at small sizes (10–16 px per em). It is a sibling of CMeDit Mono
and CMeDit Sans, built by the same generator, and drops their DOS styling.
Every number below comes from a reason; the reasons come first.

## What the research says matters

- **x-height is the size that counts.** Legge & Bigelow (2011, *Does
  print size matter for reading?*, J. Vision 11(5)) show reading speed
  depends on the x-height's visual angle, with a critical print size below
  which reading slows sharply. For a given pixel size, a larger x-height
  gives more pixels to the letters people actually read, up to the point
  where ascenders and descenders stop shaping words.
- **Open, wide, simple forms win at small sizes.** Sheedy et al. (2005,
  *Text legibility and the letter superiority effect*, Human Factors
  47(4)) measured legibility thresholds across screen fonts. The fonts
  designed for screens, with a large x-height, wide letters and loose
  spacing, did best at small sizes. Bigelow & Holmes' notes on Lucida, and
  Carter's Verdana, give the same design reasons: low contrast, big
  counters, generous spacing, and confusable letters made distinct.
- **Humanist beats square.** Glance-legibility work at the MIT AgeLab
  (Reimer et al. 2014, Ergonomics 57(11); Dobres et al. 2016, Ergonomics
  59(10)) found a humanist sans read measurably faster than a square
  grotesque. Our Mono and Sans are square on purpose (DOS); Fine must not be.
- **Confusable letters need distinguishing features.** Beier & Larson
  (2010, *Design improvements for frequently misrecognized letters*,
  Information Design Journal 18(2)) found recognition errors concentrate in
  i j l t f and the e c o group. Making their distinctive parts bigger (a
  tail on l, a wider crossbar on t, a more open e) reduced errors. The
  Braille Institute's Atkinson Hyperlegible (2019) applies the same idea
  across a whole alphabet: I l 1, O 0 and others are each given their own
  shape.
- **Spacing fights crowding.** Pelli et al. (2007, *Crowding and
  eccentricity determine reading rate*, J. Vision 7(2)) show letters too
  close together interfere with each other's recognition, and reading
  rate is limited by that crowding. At small sizes the antialiased edges
  spread, so the effective spacing shrinks. Slightly loose spacing, evened
  by kerning, is the remedy; too loose breaks words apart.
- **Serifs are not the point.** Arditi & Cho (2005, *Serifs and font
  legibility*, Vision Research 45) found serifs make little difference
  except through the extra spacing they bring. So we spend the effort on
  spacing and letter shapes, not on serifs.

## Decisions

| | Value | Why |
|---|---|---|
| x-height | 550 / 1000 | large (Legge & Bigelow), and it rounds *up* where it matters: 6 px at 10–11, 7 at 12–13, 8 at 14–15, 9 at 16 (540 gave 6 px at 12) |
| cap height | 710 | |
| ascender | 800 | a whole pixel above the caps from 10 px (772 shared the caps' row at 11–12 px), so b d h k l stand out in a word; the i/j dot stays at 772 |
| descender | -230 | 3 px at 11–12 px (−215 gave 2): g j p q y keep their shape |
| overshoot | 11 (lowercase), 12 (caps, digits) | hinted away below the size where it would add a pixel |
| line (ascent / descent) | 980 / -250 | 1.23 em: room for a mark over an ascender (ĥ ĺ) |
| stems | 92 vertical, 78 horizontal | low contrast (0.85): horizontals survive antialiasing at 1 px |
| bowls | superellipse n = 2.35 (lowercase), 2.25 (caps) | humanist ovals, a little squarer than a circle so extremes sit on the pixel grid; not DOS squares (3.6+) |
| n body | 488 wide (56..544 about a 300 axis) | Verdana-wide letters, big counters; capitals in proportion (H/n ink 1.2, O/o 1.3) |
| side bearings | 84 stem, 56 round, 28 open | as loose as DejaVu Sans and Noto Sans (crowding), then kerned; per-glyph corrections for r f l h u, hyphen 56 |
| word space | 300 | 0.46 of n: a clear word boundary at 11–14 px |
| figures | tabular, lining | columns of numbers line up |

Letter shapes:

- **Open apertures:** c, e, s, a, g, 3, 5, 6, 9 stay open wide enough not
  to close when antialiased at 12 px.
- **e** has a high bar (more eye) and a long, open lower terminal; it must
  not read as c or o.
- **a** is two-storey with a large bowl. **g** is single-storey with an
  open tail (simpler at 1 px strokes).
- **i j** have large, square-ish dots, set high (dot gap ≥ stem width).
- **l** has a tail; **I** has serifs; **1** has a flag and a base.
- **0** is narrower than O and has a long, light slash (white on both
  sides of it at 12 px), so O and 0 differ in two ways.
- **t** is tall with a long crossbar on both sides. **f** is narrow, with
  a short hook so it kerns into its neighbours. **r** has a short, drooping
  arm whose end leaves the x-height row, so rn never reads as m.
- **Junctions are thinned** where arches leave stems (n m h u) and where
  diagonals meet (k v w x y), so joins don't blot at small sizes.
- **Diagonals are a little lighter** than stems, for even colour.
- **Punctuation is generous:** sentence dots are 140 units (2 px tall from
  11 px), commas have a full-pixel tail, quotes are clear 66/99 shapes.
- **Kerning never carries the spacing:** FreeType scales kerning away at
  text sizes, so the spacing works unkerned; kerns are floored at −90, −60
  before punctuation, −30 for c/C before a dash and any letter before ?!,
  −20 between quotes and ascenders, and none from lowercase into a capital.

What Fine shares with Mono and Sans: the generator (pen-stroked
skeletons), vertical hinting, the accent generator (marks retuned to Fine's
zones and weights), box drawing, blocks, the CP437 pictographs and the
emoji. Those keep their cell widths and are respaced like the Sans.

## Review

Round 1 (Fable): the spacing pass, not the drawing, held the face back.
- j and accented letters were mis-spaced. Marks now widen only the side
  they stick out of.
- The ascender shared the caps' pixel row at 11–12 px.
- Kerns tucked into open shapes.
- The capitals were still in mono proportions.
- The zero's slash clogged.

All of these were fixed. Its measurements of colour (paragraph ink 0.207
against DejaVu and Noto at 0.206), width and hinted x-height were kept as
they were.

Round 1 (Neon) agreed on j, the ascender, r, the accented letters and the
capitals, and added these fixes:
- e's bar comes down from 296 to 268. A high bar makes a *small* closed
  eye, which clogged at 10–11 px.
- Marks sit a pixel clear of their letters at 12 px: lowercase from 648,
  capitals from 796, ascenders from 878. The hint zones sit exactly on the
  marks' bottoms and tops.
- į keeps its dot; this was a shared accent-generator bug.
- Only letters hang below the baseline (¿, / and \ no longer do).
- 4, 5 and 7 are centred in their cells, and the 4's stem rises to 640.
- Bars (- – — =) have round bearings; I, E, F and L get more air.
- W is lighter and Z wider; a's aperture is opened and s narrowed.

Not taken:
- Cap height 700: the ascender at 800 already gives the pixel.
- GPOS kerning: the TrueType writer has only the legacy table so far.
- Characters beyond the shared set (€ − Ĳ Ŧ ...): every face keeps the
  same coverage; add them to all three together. (Since added to all
  three: Windows-1252, Ĳ ĳ Ŧ ŧ, Ș ș Ț ț, ẞ, − ≠ ′ ″, dashes, spaces and
  file-browser symbols; Fine's own drawings are glyphs/fine_extra.py.)
