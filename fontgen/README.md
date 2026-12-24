# fontgen: the CMeDit Mono, Sans and Fine font generator

A sub-project that builds an original monospaced TrueType font, a
proportional, kerned variant of it, and CMeDit Fine, a humanist text face
drawn for reading at small sizes on a screen (plan 0048 in the Haskell
CMeDit project, where this generator started; this copy is the one the
Rust editor's fonts are built from). It is not part of the editor's
build. It needs Python 3 (standard library only) and, for the sheets,
`resvg`. `check_joins.py` also needs NumPy and Pillow for its sheets.

```sh
python3 fontgen/build.py            # font + sheets into fontgen/out/
python3 fontgen/build.py --no-sheets
python3 fontgen/build.py --no-hint     # leave out the TrueType hinting
python3 fontgen/build.py --fine-only   # CMeDit Fine alone (and its sheets)
```

Output in `fontgen/out/` (not tracked):

| File | What |
|---|---|
| `CMeDitMono-Regular.ttf` | the monospace font: ASCII, code page 437, Latin-1 and the rest of Windows-1252 (€ ‰ ‹ › ™ † ‡), Latin Extended-A, Romanian Ș ș Ț ț, ẞ, − ≠ ′ ″, the Unicode dashes (‐ ‑ ‒ ―) and spaces (en, em, figure, punctuation, thin, hair, narrow no-break), ✓ ✗ ● ↵ ↖ ↗ ↘ ↙ �, box drawing and blocks, the 30 most used emoji (two cells). `build.py` checks this list (`required_codepoints`) and reports anything missing |
| `CMeDitSans-Regular.ttf` | the proportional variant: the same outlines respaced, with a legacy `kern` table |
| `proof.png` | every glyph large: metric lines, on-curve (filled) and off-curve (hollow) points |
| `text-dark.png`, `text-light.png` | waterfalls 12–96 px, rendered by resvg with only this font loaded |
| `CMeDitFine-Regular.ttf` | the reading face: its own letters, figures and punctuation; shares the marks, box drawing, blocks, pictographs and emoji |
| `sans-dark.png`, `sans-light.png` | the same for CMeDit Sans, with kerning test lines |
| `fine-dark.png`, `fine-light.png` | CMeDit Fine at 11–48 px: text, confusable letters, kerning, symbols |

CMeDit Fine, Mono and Sans are embedded in the editor. Both families share
the editor symbols `⇅ ∕ ⊞ ⌕ □ ▦ ▪ ▰ ▴ ▸ ▾ ◆ ◩ ☰ ⚠ ⚡ ✕ ✦ ❏` and the ten
spinner frames `⠋ ⠙ ⠹ ⠸ ⠼ ⠴ ⠦ ⠧ ⠇ ⠏`. The controls stay upright in italic
styles. Each spinner frame has the same advance and dot positions.

After changing a glyph, check the joins and rebuild and embed all nine
faces from the repository root:

```sh
make check-joins     # python3 fontgen/check_joins.py --all
make fonts           # check-joins, then rebuild into target/fontgen and
                     # replace the faces in assets/ (tools/fonts.py --write)
make check-fonts     # check-joins, then rebuild and compare with assets/
```

The build is byte-reproducible: `tools/fonts.py` fixes `SOURCE_DATE_EPOCH`
(bump its `EPOCH` when the glyphs change). The Regular faces are embedded
as TrueType files and the six Bold, Italic and BoldItalic faces of Fine
and Mono as raw Deflate streams. `embed_hs.py` writes the Haskell project's
byte-string modules and is kept for it.

## Layout

| Path | Role |
|---|---|
| `fontgen/params.py` | metrics and style numbers shared by every glyph |
| `fontgen/geom.py` | skeleton paths, elliptical-pen expansion, quadratic fitting |
| `fontgen/ttf.py` | the TrueType writer |
| `fontgen/specimen.py` | proof and text sheets |
| `fontgen/hint.py` | TrueType hinting, vertical only: zones, horizontal stems, overshoot |
| `fontgen/spacing.py` | the Sans: side bearings by side shape, kerning by profile interaction |
| `fontgen/glyphs/widgets.py` | Editor controls, status symbols and progress spinner |
| `fontgen/glyphs/prop.py` | the Sans' own drawings (`variant='prop'`): slabless i j l I J, wider m w M W |
| `fontgen/glyphs/*.py` | glyph definitions, registered with `@glyph(name, codepoint...)` |
| `fontgen/fine.py` | CMeDit Fine's metrics, pens, spacing and shared numbers |
| `fontgen/glyphs/extra.py` | beyond the DOS screen: € ‰ ‹ › ™ † ‡ Ĳ ĳ Ŧ ŧ ẞ − ≠ ′ ″ ‒, the typographic spaces, ✓ ✗ ● ↵ ↖ ↗ ↘ ↙ � |
| `fontgen/glyphs/fine_*.py` | Fine's drawings (`variant='fine'`): lowercase, capitals and figures, special letters and Greek, punctuation, and `fine_extra.py`'s versions of extra.py's letters and punctuation |
| `docs/design-brief.md` | the style rules the glyphs follow |
| `docs/fine-brief.md` | CMeDit Fine: the research it rests on and the decisions taken from it |

## Drawing a glyph

```python
@glyph('n', ord('n'))
def n(g):
    g.vstem(L, 0, XH)                                  # a straight stem
    g.stroke(Path(L, 250).to(L, 292)                   # a centre line...
             .arc(300, 484, SQ_LOWER, w=(0.55, 1))     # ...quarter turns, thinning
             .arc(R, 292, SQ_LOWER).to(R, 0))          #    out of the junction
```

Coordinates are font units, y up, baseline 0, cell 0..600. They describe the
stroke's **centre line**; the pen adds half a stem (48) either side of
vertical strokes and half a hairline (36) above and below horizontal ones.
A tangent break inside one stroke is an error: draw a corner as two strokes.
So is a curve too tight for the pen, whose inner side would fold back.
(In Bold, `G.chain` then retries with a pen up to 28% thinner, so the
stroke comes out lighter than its neighbours: give the curve more room.)

## Joins

A glyph is a union of overlapping strokes, so wherever one stroke ends in
another its flat end (butt, square, or an `h` or `v` cut) must lie wholly
inside the other stroke, or wholly outside it with its corners on the
other's edges. An end that is partly covered leaves a spur poking out of
the join or a notch beside it: visible large, and a blurred join small.
`check_joins.py` samples just beyond every flat end of every glyph in every
variant and reports those with more than 4 units exposed beside a covered
part, with the drawing function's source line. Its `ALLOWED` table lists
the few that are deliberate, each with its reason and how many ends: the
overshoot step where a round springs from a stem (n, b, Bold r) and ẞ's
diagonal lying flush along its bowl's bar. A glyph that cannot be drawn
is reported as an error.

```sh
python3 fontgen/check_joins.py --all                    # both weights, every variant
CMEDIT_FONT_WEIGHT=bold python3 fontgen/check_joins.py --variant Fine \
    --only Z z uni0032 --sheet /tmp/joins.png            # draw named glyphs, ends marked
```

Helpers on `G` for exact joins (all measure the strokes as drawn):
- `span(*segs, pen, caps, y)`: where a would-be stroke crosses height y.
- `fit_end(make, target, side, y, lo, hi)`: solve for the parameter that
  puts a stroke's left or right edge on `target` at height y.
- `z_diagonal(top, bottom, run)`: Z, z and ẞ's diagonal, cut level with
  the bars' outer edges, its outer edges ending on the bars' corners.
- `corner(a, b)`: two straight strokes meeting at an angle (√'s tick),
  mitred, or bevelled when the angle is sharp.
- `poly(*points)`: a filled mitre (Σ's apex).
- `pen_size(pen)`, and `glyphs.drawn_pen` / `tuple_pen` outside a glyph:
  the widths a pen draws with. Bold scales tuple pens on text glyphs
  (×1.24 and ×1.22, Fine ×1.32 and ×1.24), so a corner placed by half the
  nominal tuple lands short of the edge it should meet.

## The proportional variant (CMeDit Sans)

`build.py` builds both fonts in one run. The Sans reuses every outline and
replaces only the drawings in `glyphs/prop.py`. `spacing.py` then respaces
the glyphs. Each side's bearing comes from its shape: a straight stem gets
58, a round side 44, a diagonal or open side 22. Accented letters take
their base letter's spacing.

These keep their cell width:
- digits and the figure dash, so figures stay tabular
- emoji
- box drawing and block elements
- combining marks

The typographic spaces take their widths from `spacing.BLANK` (en half
an em, em a full em, thin and narrow no-break a fifth, hair a tenth, the
figure and punctuation spaces as wide as 0 and .); in Mono every one is a
single cell. − and ≠ take the spacing of + and = (`spacing.LIKE`).
Code points shared by one drawing (‐ ‑ on the hyphen, ― on the em dash)
are listed once, in the shared registration; a variant's redraw inherits
them.

Kerning measures each pair's row-by-row gap as a soft minimum. It corrects
only the interaction: the difference from what the pair's two sides give
beside an H. Kerning covers ASCII and Latin-1 letters and the punctuation
beside them; the legacy `kern` table holds at most 10,920 pairs.

## The reading face (CMeDit Fine)

Fine drops the DOS style and takes its numbers from the legibility
research summarised in `docs/fine-brief.md`:
- a large x-height (550), chosen so it rounds up at 12 px;
- humanist ovals (superellipse n 2.35);
- low contrast (stems 92, horizontals 78);
- open apertures;
- distinct forms for the letters most often confused (I l 1 | O 0 rn m);
- straight sides 84 units clear and round sides 56, kerned.

It is a variant like the Sans. `glyphs/fine_*.py` register their drawings
with `variant='fine'`, and `fine.py` registers Fine's metrics and pen
presets (`glyphs.metrics()`, `pen_preset()`), so shared code draws in
Fine's weight: the accent generator (`latin.STYLE`), and the hint zones
(`mark_zones`, overshoots from the metrics). Everything Fine does not
redraw (box drawing, blocks, pictographs, emoji) is shared.

Fine-only behaviour:
- **Arcs are cut at every 90 degrees** (`Chain(split_extrema=True)`), so
  c, s, S and the terminals of 2, 3, 5 have an on-curve point at their
  extremes. Without those points the hinter cannot snap them with o and O.
- **The spacing takes per-font parameters** (`spacing.configure`). A side
  whose extreme is a thin bar or hook is open, not round (`spikes`).
  `adjust` pulls in r and f, whose white under the arm reads as a gap.
  A stroke that sticks out of its base letter (đ Ħ Ł) keeps 30 units clear.

## Hinting

Both fonts carry TrueType bytecode, written by `fontgen/hint.py`. It hints
in y only, since FreeType's v40 interpreter and DirectWrite ignore hinting
in x.

- **Zones:** the control value table holds the font's alignment heights.
  The `prep` program rounds each of them to the pixel grid. It places each
  overshoot at the rounded height plus its own rounded distance from it,
  so round letters stay exactly as tall as flat ones until the overshoot
  reaches half a pixel: about 42 ppem for capitals and 50 for lowercase.
  Edges at a zone height are moved onto it.
- **Stems:** horizontal stems are rounded to whole pixels, at least one.
  A stem with no edge on a zone has its bottom rounded where it falls, so
  the same bar lands on the same pixel row in every glyph. This is what
  keeps box drawing joined.
- **Hidden edges:** strokes overlap rather than merge, so a stroke can end
  inside another one. Edges with ink on both sides are ignored.
- **Everything else** follows by interpolation (`IUP`).

Checked with FreeType 2.13 (through Pillow):
- no interpreter errors on any glyph at 7–100 px;
- horizontal box-drawing lines join at every size from 10 to 48 px;
- o/x, O/H, s/z and 0/1 share their top and bottom pixel rows up to 41 px.

Without bytecode, FreeType falls back to its autohinter. That misjoins box
drawing at every size and loses i's dot at 13 px in the Sans.

The Haskell editor's TrueType reader (`Cmedit.FontTT`) skips the
instructions and draws the outlines unhinted. The Rust editor runs them
with its own bounded interpreter (`src/vector/font/hint/`).
