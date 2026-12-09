# CMeDit Mono — Type Design Brief (v2 — Round 2 Rules)

Original smooth-outline monospaced TrueType typeface inspired by the proportions and visual grammar of 1990s PC text-mode terminals, engineered from first principles for antialiased legibility at 12–24 px and crisp poise at display sizes. Working family name: **`CMeDit Mono`**. Long-term target: ~4,000 glyphs (Latin, Greek, Cyrillic, CP437 box drawing/blocks, technical symbols).

> **Originality Rule (Non-Negotiable)**: Every glyph in `CMeDit Mono` is designed from first principles as an original smooth-outline skeleton. **Never** trace, sample, convert, or reproduce IBM VGA ROM bitmaps, Px437, Perfect DOS VGA, Terminus, or any other existing font.

**Metric frame** (`UPM = 1000`, `y` up, baseline `0`, cell `x ∈ [0, 600]`):
- Advance width: `600` (all glyphs); line cell: `hhea ascent = 800`, `descent = -250` (cell aspect `600:1050 ≈ 9:16`).
- Vertical landmarks: `ascender = 740` (`b d h k l`), `cap = 700`, `x-height = 520`, `baseline = 0`, `descender = -210`.
- Horizontal draw zone: full-width glyphs target `x ∈ [60, 540]` (`480` u active width; stem centrelines derived from `LO + SW`, `RO - SW`); dense glyphs (`m`, `w`, `M`, `W`, `@`, `#`, `%`, `&`) may extend up to `x ∈ [38, 562]` to protect internal counters.

*(Owner decisions locked after Round 1: (1) push noticeably more DOS-like in contrast and boxiness; (2) **sans serif** overall, except the few narrow letters that need horizontal definition (`I`, `i`, `l`, `1`, `j`); (3) keep the working name `CMeDit Mono`; (4) `0` stays **slashed** for now. Current baseline numbers below reflect Round 2 in `fontgen/fontgen/params.py` and `fontgen/fontgen/glyphs/pilot.py`; see `docs/review-r2.md` for Round 2 critique and Round 3 tuning candidates.)*

---

## 1. Era Traits & Modern Refinements

1. **Tall, compact terminal cell (~9:16) with high x-height**
   - *Era trait*: 1990s 80×25 text-mode screens used tall rectangular cells with generous x-height (~74% of cap) and short descenders so dense code and TUI tables stayed legible with tight line spacing.
   - *Modern refinement*: Preserve the `600 × 1050` cell, `520` x-height (`74.3%` of cap), and compact `-210` descender while maintaining consistent side bearings (`~60` u/side baseline; see `review-r2.md` for tuning to `~64` u/side) so antialiased text stays crisp at 12–16 px.

2. **High upright contrast near 2:1 (heavy verticals over crisp horizontals)**
   - *Era trait*: Text-mode displays used double-width vertical stems (~2 px in a 9-px cell ≈ `133` u) over single-pixel horizontals (~1 px in a 16-px cell ≈ `66` u), creating an unmistakable vertical architectural rhythm that resisted CRT horizontal beam bloom and kept tight counters open.
   - *Modern refinement*: Round 2 moves from Round 1's cautious `1.37:1` (`96/70`, which read too much like DejaVu Sans Mono) to **`1.76:1`** (`W_v = 120`, `W_h = 68`)—immediately locking in the 1990s VGA upright cadence while keeping horizontals sturdy enough for antialiased LCD rendering.

3. **Boxy, flat-flanked superelliptical bowls**
   - *Era trait*: Coarse character grids gave round letters long vertical flanks and tight, squared-off shoulders—an architectural, machine-cut silhouette rather than a humanist oval.
   - *Modern refinement*: Replace stepped bevels with high-exponent **superellipses** (`SQ_LOWER = 3.6`, `SQ_CAPS = 3.8`, `SQ_DIGIT = 4.0`, `SQ_DOT = 4.5`). Flanks stay taut and rectangular at 12–24 px while corners remain G1-smooth at headline sizes. Narrow multi-arch or tight-radius curves (`m`, `@` U-turn) drop to lower exponents (`2.4–3.0`) or apply tapers so the inner pen offset never folds.

4. **Sans serif overall, with narrow-letter serif anchoring only**
   - *Era trait*: Classic PC text-mode fonts stayed uncluttered on multi-stem letters while adding flat horizontal bars/feet to narrow single-stem glyphs so they neither floated awkwardly in a fixed-width cell nor collided in `1`/`l`/`I`/`i`/`j`.
   - *Modern refinement*: **All standard lowercase and uppercase glyphs are clean sans serif**—no baseline feet or entry slabs on `n`, `m`, `h`, `r`, `p`, `q`, `a`, `u`, `b`, `d`, `k`, `H`, `M`, `N`, `T`, `F`, `P`, `R`. Unbracketed horizontal serifs (`pen_slab`, `W_h = 60`) are applied **strictly to narrow single-stem anchors**: `I`, `i`, `l`, `1`, and `j` (exact geometry in Section 2).

5. **Unambiguous technical disambiguation (`0/O`, `1/l/I`, `5/S`, `a/o`, `g`)**
   - *Era trait*: Low-resolution consoles built strong structural cues (marked zeros, double-storey `a`, single-storey `g`, wide open apertures) to separate lookalikes at a glance.
   - *Modern refinement*: Pair structural and width cues in every confusable group: `0` is narrower (`78..522`, `444` u), squarer (`SQ_DIGIT = 4.0`), and **internally slashed** (owner decision: keep slashed for now) vs. `O` (`60..540`, `480` u, `SQ_CAPS = 3.8`); `1` uses an angled top-left flag + bilateral base slab vs. `l`'s ascender top-left slab (`740`) + base slab and `I`'s symmetric cap slabs (`700`); double-storey `a` and single-storey `g` remain defaults.

6. **Optical overshoot and junction thinning**
   - *Era trait*: Bitmap grids snapped curved bowls flush to baseline/cap rows (making round glyphs look shorter) and piled raw pixels into stem-arch crotches.
   - *Modern refinement*: Add vertical overshoot (`±12` u caps/digits, `±10` u lowercase, up to `-8` u on descender loops) and taper/lower arch entries into vertical stems (`n`, `m`, `a`, `g`) using the generator's `.w(k0, k1, ta, tb)` taper so antialiased junctions stay clean without ink clots.

7. **Bold geometric punctuation and full-height code delimiters**
   - *Era trait*: Terminal punctuation and brackets were chunky and unmissable on monochrome displays, though curly braces often looked jagged.
   - *Modern refinement*: Shape dots as crisp superelliptical squares (`SQ_DOT = 4.5`) and draw `{ }` as tall, square-shouldered superellipse S-curves (`pen_brace`) with flat central beaks for instant pair scanning in code.

8. **Full-bleed architectural box drawing**
   - *Era trait*: Seamless CP437 borders, frames, and block shades defined the DOS TUI aesthetic.
   - *Modern refinement*: Lock all box-drawing primitives mathematically to the full cell edges (`x = 0..600`, `y = -250..800`) around the exact geometric cell centre `(300, 275)` with harmonized isotropic light/heavy/double weights.

---

## 2. Global Style Rules (Round 2 Baseline)

### Pen Presets `(W_v, W_h)` — Elliptical Pen Diameters
`W_v = 2·r_x` is vertical stem width; `W_h = 2·r_y` is horizontal stroke thickness. Values below match `PEN` in `fontgen/fontgen/params.py`.

| Preset | `(W_v, W_h)` | `(r_x, r_y)` | Contrast (`W_v/W_h`) | Use |
|---|---:|---:|---:|---|
| `default` | `(120, 68)` | `(60, 34)` | 1.76 | Standard caps, lowercase, digits (VGA ~2:1 upright cadence) |
| `bowl` | `(120, 62)` | `(60, 31)` | 1.94 | Stacked-horizontal lowercase bowls (`a` lower bowl, `e` crossbar) |
| `dense` | `(100, 60)` | `(50, 30)` | 1.67 | 3-stem / crowded glyphs (`m`, `w`, `M`, `W`, `#`, `%`, `&`) |
| `micro` | `(84, 52)` | `(42, 26)` | 1.62 | Nested multi-wall glyphs (`@`, `©`, `®`) |
| `slab` | `(110, 60)` | `(55, 30)` | — | Narrow-letter horizontal serifs only (`I`, `i`, `l`, `1`, `j`) |
| `hair` | `(88, 56)` | `(44, 28)` | 1.57 | Internal disambiguators (`0` slash) and light accents |
| `brace` | `(104, 62)` | `(52, 31)` | 1.68 | Delimiters `{ } ( ) [ ]` |
| `box_light` | `(80, 80)` | `(40, 40)` | 1.00 | Single light box-drawing lines (`─`, `│`, `┼`, corners) |
| `box_heavy` | `(150, 150)` | `(75, 75)` | 1.00 | Heavy box-drawing lines (`━`, `┃`, `╋`, ~1.88× light) |
| `box_double` | `(68, 68)` | `(34, 34)` | 1.00 | Double box-drawing parallel rails (each rail `68` u) |

*(Note: Round 2 visual review in `docs/review-r2.md` recommends moderating `default`, `dense`, `micro`, `hair`, and `brace` slightly in Round 3 while preserving the ~1.75:1 contrast ratio; this table records the current Round 2 implementation in `params.py`.)*

### Bowl Squareness (Superellipse Exponents `n`)
Parametric centreline for `sarc(cx, cy, rx, ry, n, a0, a1)` with `a` in degrees CCW from `+x`:
`x(a) = cx + rx · sgn(cos a) · |cos a|^(2/n)`, `y(a) = cy + ry · sgn(sin a) · |sin a|^(2/n)`.
(`a0 < a1` sweeps CCW; `a0 > a1` sweeps CW.)

- **Lowercase bowls & arches (`SQ_LOWER`)**: `n = 3.6` — flat vertical flanks and taut, boxy DOS shoulders.
- **Uppercase bowls (`SQ_CAPS`)**: `n = 3.8` — squarer architectural shoulders for headers and ALL-CAPS.
- **Digits (`SQ_DIGIT`: `0`, `6`, `8`, `9`)**: `n = 4.0` — crisp geometric stadium silhouette separating `0` from `O`.
- **Punctuation dots (`SQ_DOT`)**: `n = 4.5` — tight softened square echoing terminal 2×2 pixel dots.
- **Fold-guard exceptions**: Under thick vertical pens (`100–120` u), tight-radius curves fold on the inner offset when local curvature radius drops below pen reach (`geom.check_cusps` rejects them). Narrow arches (`m`: `M_ARCH = 3.0`), tight U-turns (`@` lower turn: `n = 2.4`), and brace turns (`n = 3.2`) step down in exponent and/or apply inner tapers to guarantee fold-free contours.

### Optical Overshoot
- **Caps & digits**: `+12` u above cap (`712`), `-12` u below baseline (`-12`).
- **Lowercase**: `+10` u above x-height (`530`), `-10` u below baseline (`-10`).
- **Descender loops (`g`, `j`, `y`)**: up to `-8` u below `-210` (`-218`, safely above `descent = -250`).
- **Apexes (`A`, `V`, `M`, `W`, `v`, `w`)**: `+8` u (flat cropped tips).

### Sans Serif Rule & Narrow-Letter Serif Exception
`CMeDit Mono` is **sans serif** by default: straight stems terminate cleanly (`butt` caps) flush on the baseline, x-height, cap, or ascender lines with **no** head- or foot-serifs on standard letters (`a`, `b`, `d`, `h`, `k`, `m`, `n`, `p`, `q`, `r`, `u`, `F`, `H`, `K`, `M`, `N`, `P`, `R`, `T`, etc.).

**Exception — Narrow single-stem anchors (`I`, `i`, `l`, `1`, `j`)**:
These five letters receive flat, unbracketed horizontal serifs drawn with `pen_slab` (`W_h = 60`, `r_y = 30`, `butt` caps) so they fill the `600` u cell with balanced typographic colour and disambiguate `1`/`l`/`I`/`i`/`j` at 12 px:
- **Vertical placement**:
  - Baseline slabs: centreline `y = 30` (outer `y = 0..60`).
  - X-height entry slabs: centreline `y = 490` (outer `y = 460..520`).
  - Cap top slabs: centreline `y = 670` (outer `y = 640..700`).
  - Ascender entry slabs: centreline `y = 710` (outer `y = 680..740`).
- **Per-glyph serif specification** (main stem centred at `x = 300`, except `j` shifted right to `x ≈ 350` to balance its leftward descender hook):
  - **`I` (U+0049)**: bilateral cap top slab (`x = 135..465`) and bilateral baseline slab (`x = 135..465`), extending `~105` u past each stem edge.
  - **`i` (U+0069)**: top-left x-height entry slab (`x = 140..300`) + bilateral baseline slab (`x = 135..465`).
  - **`l` (U+006C)**: top-left ascender entry slab (`x = 140..300`) + bilateral baseline slab (`x = 135..465`).
  - **`1` (U+0031)**: angled top-left flag (joining into stem top `y = 700` from `x ≈ 140`) + bilateral baseline slab (`x = 135..465`).
  - **`j` (U+006A)**: top-left x-height entry slab (`x = 155..350`) above its descending leftward hook (no baseline slab).
- *(Borderline narrow letters: `f` and `t` gain horizontal definition from their crossbars and top/bottom curves rather than slabs; `J` gets optional top-left cap bar only if testing shows it floats beside `I`/`H`; `r` relies on its top-right arm with no baseline slab.)*

### Terminals & Junction Thinning
- **Caps**: `butt` everywhere on curves (`geom.py` supports `'h'` and `'v'` trimmed caps on straight segments only—never on curved ends). Straight stems terminate flush on metric lines; open curved terminals (`a`, `c`, `e`, `g`, `s`, `@`) terminate cleanly with wide apertures (`≥ 120–150` u vertical clearance so 12 px counters never plug).
- **Junction thinning**: Where curved arches or bowls meet straight stems (`n`, `m`, `h`, `u`, `a`, `g`, `b`, `d`, `p`, `q`), lower/raise the attachment point cleanly inside the stem and taper pen width via `.w(k0, k1, ta, tb)` (typically `0.70–0.75×` at stem attachment ramping to `1.00×` by `t = 0.40–0.60`), preventing dark ink clots at joins and keeping tight inner curves away from the fold guard.

### Punctuation Dots
- **Period `.` / Colon `:`**: Filled superellipse `n = 4.5` (`SQ_DOT`), outer size `116 × 116` u (`rx = ry = 58`). Period centred at `(300, 58)` (`y = 0..116`); colon upper dot at `(300, 404)` (`y = 346..462`).
- **Tittle (`i`, `j`)**: `112 × 112` u, `n = 4.5` (`SQ_DOT`), centred above stem at `y = 678` (`y = 622..734`, aligned optically with ascender `740`).

### Box Drawing Rules
- **Cell-edge mandate**: Every stroke reaching a cell edge MUST terminate at exact `x = 0`, `x = 600`, `y = -250`, or `y = 800` with `butt` caps so adjacent cells fuse with zero seams.
- **Axes**: Vertical centre `x = 300`; horizontal centre `BOX_MID = 275` (exact midpoint of `[-250, 800]`, visually aligned with lowercase middle).
- **Weights** (isotropic):
  - Light (`box_light`): `80 × 80` u (single rail centred on `x = 300` / `y = 275`).
  - Heavy (`box_heavy`): `150 × 150` u (single rail centred on `x = 300` / `y = 275`, ~`1.88×` light).
  - Double (`box_double`): two `68 × 68` u rails offset `±74` u from centre (`x = 226, 374` and `y = 201, 349`), leaving an **`80` u clear interior gap** (`216` u total outer span) that stays open down to 12 px.

---

## 3. Pilot Glyph Skeleton Specifications (13 Glyphs — Round 1 Historical)

> **Superseded by implementation**: The Round 1 skeleton specifications below (authored for the original `96/70` pen, `n = 2.7–3.4` squareness, and lowercase slab serifs) are **superseded by `fontgen/fontgen/glyphs/pilot.py`**. They are retained intact below solely for historical reference and stroke-label (`S1`..`S10`) provenance; see `fontgen/fontgen/glyphs/pilot.py` for the active Round 2 skeletons and `fontgen/docs/review-r2.md` for Round 3 coordinate revisions.

All coordinates are **stroke centrelines**. Caps are `butt` unless closed. Stroke unions follow the nonzero winding rule.

### `a` (U+0061)
*Rationale*: Double-storey `a` anchors the 1990s VGA coding identity and prevents `a`/`o`/`α` confusion; the lower bowl uses `pen_bowl (96, 64)` uniformly so all three horizontal strokes leave wide vertical counters (`142` u upper, `200` u lower) with zero join steps.
- **S1 (right stem)**: `line((456, 365) -> (456, 0))` — `pen_default (96, 70)`
- **S2 (top-right shoulder)**: `superellipse(cx=295, cy=365, rx=161, ry=130, n=2.7, 90°..0°)` — `pen_default (96, 70)` *(C1 into S1 at `(456, 365)`)*
- **S3 (top-left hood)**: `cubic((295, 495), (185, 495), (125, 470), (104, 434))` — `pen_default (96, 70)` *(C1 into S2 at `(295, 495)`; outer left ≈ `60`, aperture above bowl ≈ `102` u)*
- **S4 (bowl roof)**: `line((456, 286) -> (230, 286))` — `pen_bowl (96, 64)` *(outer top `318`, inner `254`)*
- **S5 (bowl left D-curve)**: `superellipse(cx=230, cy=154, rx=114, ry=132, n=2.7, 90°..270°)` — `pen_bowl (96, 64)` *(outer left `68`, outer bottom `-10`)*
- **S6 (bowl bottom join)**: `cubic((230, 22), (345, 22), (412, 52), (456, 122))` — `pen_bowl (96, 64)` *(taper `1.00× -> 0.78×` over `t = 0.6..1.0`)*
- **S7 (baseline right spur)**: `line((456, 30) -> (536, 30))` — `pen_slab (96, 60)` *(sits on `y = 0..60`, extends `32` u right of stem)*
- *Bounds*: `x ≈ 60..536`, `y = -10..530`; bowl counter `244 × 200` u.

### `e` (U+0065)
*Rationale*: Squarish-round `n = 2.7` bowl with a slightly elevated, lighter crossbar (`y = 268`, `W_h = 62`) keeping both the upper eye (`161` u) and lower counter (`177` u) bright, and a `120` u open right aperture so `e` never reads as `o`.
- **S1 (upper bowl)**: `superellipse(cx=300, cy=268, rx=188, ry=227, n=2.7, 0°..180°)` — `pen_default (96, 70)` *(outer top `530`, outer `x = 64..536`)*
- **S2 (lower bowl)**: `superellipse(cx=300, cy=268, rx=188, ry=243, n=2.7, 180°..324°)` — `pen_default (96, 70)` *(C1 at `(112, 268)`, outer bottom `-10`, terminal at `(461, 104)`)*
- **S3 (crossbar)**: `line((112, 268) -> (536, 268))` — `(96, 62)` *(left buried in left wall; right `butt` flush with S1 outer edge `536` for a clean 90° eye corner at `(536, 237)`)*
- *Bounds*: `x = 64..536`, `y = -10..530`; eye height `161` u, aperture gap `120` u.

### `g` (U+0067)
*Rationale*: Single-storey `g` follows classic 1990s VGA terminal practice and avoids the 4-horizontal congestion of double-storey `g` at 12–16 px; the baseline-seated bowl pairs with a taut `n = 2.8` descender hook clearing the bowl by `109` u.
- **S1 (right stem)**: `line((460, 520) -> (460, -45))` — `pen_default (96, 70)` *(outer `x = 412..508`, flush top `520`)*
- **S2 (bowl left curve)**: `superellipse(cx=275, cy=260, rx=159, ry=235, n=2.7, 90°..270°)` — `pen_default (96, 70)` *(outer left `68`, `y = -10..530`)*
- **S3 (bowl top join)**: `cubic((275, 495), (365, 495), (420, 465), (460, 400))` — `pen_default (96, 70)` *(taper `1.00× -> 0.78×` over `t = 0.6..1.0`)*
- **S4 (bowl bottom join)**: `cubic((275, 25), (365, 25), (420, 55), (460, 120))` — `pen_default (96, 70)` *(taper `1.00× -> 0.78×` over `t = 0.6..1.0`)*
- **S5 (descender hook)**: `superellipse(cx=270, cy=-45, rx=190, ry=135, n=2.8, 360°..218°)` *(CW)* — `pen_default (96, 70)` *(C1 into S1 at `(460, -45)`, outer bottom `-215`, terminal at `(110, -140)`, outer left `71`)*
- *Bounds*: `x = 68..508`, `y = -215..530`; bowl counter `248 × 400` u; descender clearance `109` u.

### `m` (U+006D)
*Rationale*: Uses `pen_dense (84, 64)` across three evenly spaced stems (`110` u counters each) with outward-only outer baseline feet and an unfooted middle stem so the baseline never clots and gray density matches `n`.
- **S1 (left stem)**: `line((106, 520) -> (106, 0))` — `pen_dense (84, 64)` *(edges `64..148`)*
- **S2 (middle stem)**: `line((300, 385) -> (300, 0))` — `pen_dense (84, 64)` *(edges `258..342`)*
- **S3 (right stem)**: `line((494, 385) -> (494, 0))` — `pen_dense (84, 64)` *(edges `452..536`)*
- **S4 (first arch rise)**: `cubic((106, 390), (140, 480), (180, 498), (222, 498))` — `pen_dense (84, 64)` *(taper `0.78× -> 1.00×` over `t = 0..0.4`)*
- **S5 (first arch shoulder)**: `superellipse(cx=222, cy=385, rx=78, ry=113, n=2.7, 90°..0°)` — `pen_dense (84, 64)` *(C1 into S2 at `(300, 385)`)*
- **S6 (second arch rise)**: `cubic((300, 390), (334, 480), (374, 498), (416, 498))` — `pen_dense (84, 64)` *(taper `0.78× -> 1.00×` over `t = 0..0.4`)*
- **S7 (second arch shoulder)**: `superellipse(cx=416, cy=385, rx=78, ry=113, n=2.7, 90°..0°)` — `pen_dense (84, 64)` *(C1 into S3 at `(494, 385)`)*
- **S8 (top-left entry slab)**: `line((42, 492) -> (106, 492))` — `(84, 56)` *(`y = 464..520`)*
- **S9 (bottom-left outward foot)**: `line((42, 28) -> (148, 28))` — `(84, 56)` *(`y = 0..56`, stops flush at inner edge `148`)*
- **S10 (bottom-right outward foot)**: `line((452, 28) -> (558, 28))` — `(84, 56)` *(`y = 0..56`, stops flush at inner edge `452`)*
- *Bounds*: `x = 42..558`, `y = 0..530`; twin counters `110` u wide each.

### `n` (U+006E)
*Rationale*: Benchmark lowercase stem-and-arch glyph establishing the `208` u counter, lowered-crotch `n = 2.7` arch, top-left entry slab, and bilateral baseline feet (`144` u inter-foot gap) shared by `h`, `r`, `u`.
- **S1 (left stem)**: `line((148, 520) -> (148, 0))` — `pen_default (96, 70)` *(edges `100..196`)*
- **S2 (right stem)**: `line((452, 360) -> (452, 0))` — `pen_default (96, 70)` *(edges `404..500`)*
- **S3 (arch rise)**: `cubic((148, 385), (190, 480), (250, 495), (325, 495))` — `pen_default (96, 70)` *(taper `0.78× -> 1.00×` over `t = 0..0.4`)*
- **S4 (arch shoulder)**: `superellipse(cx=325, cy=360, rx=127, ry=135, n=2.7, 90°..0°)` — `pen_default (96, 70)` *(C1 into S2 at `(452, 360)`, outer top `530`)*
- **S5 (top-left entry slab)**: `line((64, 490) -> (148, 490))` — `pen_slab (96, 60)` *(`y = 460..520`)*
- **S6 (left baseline foot)**: `line((60, 30) -> (228, 30))` — `pen_slab (96, 60)` *(`y = 0..60`)*
- **S7 (right baseline foot)**: `line((372, 30) -> (540, 30))` — `pen_slab (96, 60)` *(`y = 0..60`)*
- *Bounds*: `x = 60..540`, `y = 0..530`; counter `208` u wide, inter-foot gap `144` u.

### `0` (U+0030)
*Rationale*: Narrower (`444` u) and squarer (`n = 3.4`) than `O` (`480` u, `n = 3.1`) plus a `53°` internal `pen_hair` slash welded strictly inside the ring wall (no protrusion), ensuring effortless `0`/`O` distinction even at 11 px.
- **S1 (outer ring)**: `superellipse(cx=300, cy=350, rx=174, ry=327, n=3.4, 0°..360°)` — `pen_default (96, 70)`, closed *(outer `x = 78..522`, `y = -12..712`)*
- **S2 (internal slash)**: `line((146, 145) -> (454, 555))` — `pen_hair (72, 56)` *(endpoints fully enclosed between inner wall and outer contour of S1)*
- *Bounds*: `x = 78..522`, `y = -12..712`; inner counter `252 × 584` u bisected into two open triangles.

### `O` (U+004F)
*Rationale*: Broad, authoritative `n = 3.1` squircle filling the full `60..540` draw zone with `±12` u overshoot, serving as the geometric anchor for all round caps (`C`, `G`, `Q`, `D`, `U`).
- **S1 (outer ring)**: `superellipse(cx=300, cy=350, rx=192, ry=327, n=3.1, 0°..360°)` — `pen_default (96, 70)`, closed
- *Bounds*: `x = 60..540`, `y = -12..712`; inner counter `288 × 584` u.

### `Q` (U+0051)
*Rationale*: Reuses `O`'s exact `n = 3.1` body for cap uniformity, crossed by a confident S-inflected tail starting inside the lower-right counter and finishing horizontally at `y = -100` inside `x ≤ 535` so it never collides with the next cell.
- **S1 (outer ring)**: `superellipse(cx=300, cy=350, rx=192, ry=327, n=3.1, 0°..360°)` — `pen_default (96, 70)`, closed
- **S2 (tail)**: `cubic((340, 165), (415, 85), (450, -95), (535, -100))` — `(84, 68)` *(vertical exit butt cap at `x = 535`, outer bottom `-134`)*
- *Bounds*: `x = 60..540`, `y = -134..712`.

### `@` (U+0040)
*Rationale*: Steps down to `pen_micro (64, 52)` so all four vertical strokes and three horizontal channels maintain ≥ `70` u breathing room across `x = 38..562`, pairing a clean squarish inner `a` with an open `n = 3.0` spiral.
- **S1 (outer right stem)**: `line((530, 250) -> (530, 320))` — `pen_micro (64, 52)`
- **S2 (outer spiral)**: `superellipse(cx=300, cy=320, rx=230, ry=354, n=3.0, 0°..305°)` — `pen_micro (64, 52)` *(C1 from S1 at `(530, 320)`; open tail ends at `(459, 10)`, `109` u clear below S3)*
- **S3 (bottom-right U-turn)**: `superellipse(cx=460, cy=250, rx=70, ry=88, n=2.4, 180°..360°)` — `pen_micro (64, 52)` *(C1 into S4 at `(390, 250)` and S1 at `(530, 250)`; outer bottom `136`)*
- **S4 (inner `a` right stem)**: `line((390, 505) -> (390, 250))` — `pen_micro (64, 52)`
- **S5 (inner `a` left bowl)**: `superellipse(cx=297, cy=336, rx=93, ry=150, n=2.6, 90°..270°)` — `pen_micro (64, 52)`
- **S6 (inner `a` top join)**: `cubic((297, 486), (345, 486), (376, 464), (390, 422))` — `pen_micro (64, 52)`
- **S7 (inner `a` bottom join)**: `cubic((297, 186), (345, 186), (376, 208), (390, 250))` — `pen_micro (64, 52)`
- *Bounds*: `x = 38..562`, `y = -60..700`; left moat `70` u, inner counter `122 × 248` u, right moat `76` u, top/bottom moats `136`/`168` u.

### `{` (U+007B)
*Rationale*: Full-height (`-130..730`, centered at `y = 300`) symmetric delimiter using `pen_brace (84, 64)` with straight vertical trunks (`x = 300`) and matched `128` u left-beak and right-arm excursions so brace pairs snap into focus in code.
- **S1 (top arm tip)**: `line((470, 698) -> (440, 698))` — `pen_brace (84, 64)` *(outer top `730`, right `470`)*
- **S2 (top curve)**: `superellipse(cx=440, cy=570, rx=140, ry=128, n=2.6, 90°..180°)` — `pen_brace (84, 64)`
- **S3 (upper trunk)**: `line((300, 570) -> (300, 428))` — `pen_brace (84, 64)`
- **S4 (upper beak curve)**: `superellipse(cx=160, cy=428, rx=140, ry=128, n=2.6, 0°..-90°)` *(CW)* — `pen_brace (84, 64)`
- **S5 (beak point)**: `line((160, 300) -> (130, 300))` — `pen_brace (84, 64)` *(merges S4 & S6 into a crisp flat beak at `x = 130`)*
- **S6 (lower beak curve)**: `superellipse(cx=160, cy=172, rx=140, ry=128, n=2.6, 90°..0°)` *(CW)* — `pen_brace (84, 64)`
- **S7 (lower trunk)**: `line((300, 172) -> (300, 30))` — `pen_brace (84, 64)`
- **S8 (bottom curve)**: `superellipse(cx=440, cy=30, rx=140, ry=128, n=2.6, 180°..270°)` — `pen_brace (84, 64)`
- **S9 (bottom arm tip)**: `line((440, -98) -> (470, -98))` — `pen_brace (84, 64)` *(outer bottom `-130`)*
- *Bounds*: `x = 130..470`, `y = -130..730`.

### `}` (U+007D)
*Rationale*: Exact horizontal mirror of `{` across `x = 300` (`x' = 600 - x`), guaranteeing optical symmetry for `{}` pairs.
- **S1 (top arm tip)**: `line((130, 698) -> (160, 698))` — `pen_brace (84, 64)`
- **S2 (top curve)**: `superellipse(cx=160, cy=570, rx=140, ry=128, n=2.6, 90°..0°)` *(CW)* — `pen_brace (84, 64)`
- **S3 (upper trunk)**: `line((300, 570) -> (300, 428))` — `pen_brace (84, 64)`
- **S4 (upper beak curve)**: `superellipse(cx=440, cy=428, rx=140, ry=128, n=2.6, 180°..270°)` — `pen_brace (84, 64)`
- **S5 (beak point)**: `line((440, 300) -> (470, 300))` — `pen_brace (84, 64)`
- **S6 (lower beak curve)**: `superellipse(cx=440, cy=172, rx=140, ry=128, n=2.6, 90°..180°)` — `pen_brace (84, 64)`
- **S7 (lower trunk)**: `line((300, 172) -> (300, 30))` — `pen_brace (84, 64)`
- **S8 (bottom curve)**: `superellipse(cx=160, cy=30, rx=140, ry=128, n=2.6, 0°..-90°)` *(CW)* — `pen_brace (84, 64)`
- **S9 (bottom arm tip)**: `line((160, -98) -> (130, -98))` — `pen_brace (84, 64)`
- *Bounds*: `x = 130..470`, `y = -130..730`.

### `─` (U+2500 BOX DRAWINGS LIGHT HORIZONTAL)
*Rationale*: Full-bleed edge-to-edge horizontal rule centered on cell vertical midpoint `y = 275` with isotropic `74` u light weight so adjacent box cells join with zero seams.
- **S1 (horizontal bar)**: `line((0, 275) -> (600, 275))` — `pen_box_light (74, 74)`
- *Bounds*: `x = 0..600`, `y = 238..312`.

### `┼` (U+253C BOX DRAWINGS LIGHT VERTICAL AND HORIZONTAL)
*Rationale*: Full-bleed symmetric intersection at `(300, 275)` spanning exact horizontal (`0..600`) and vertical (`-250..800`) cell edges with isotropic `74` u strokes so corners and tees align cleanly across rows and columns.
- **S1 (horizontal bar)**: `line((0, 275) -> (600, 275))` — `pen_box_light (74, 74)`
- **S2 (vertical bar)**: `line((300, -250) -> (300, 800))` — `pen_box_light (74, 74)`
- *Bounds*: `x = 0..600` (`y = 238..312`), `y = -250..800` (`x = 263..337`).

---

## 4. Decisions & Remaining Open Questions

### Settled After Round 1
- **Working name**: `CMeDit Mono`.
- **Aesthetic direction**: Unmistakably DOS/VGA-inspired (high vertical/horizontal contrast near 2:1, boxy superelliptical bowls) while remaining a 100% original smooth-outline design.
- **Serif policy**: **Sans serif**, with unbracketed horizontal serifs restricted to narrow single-stem anchors (`I`, `i`, `l`, `1`, `j`).
- **Zero (`0`)**: Stays **internally slashed** for now.

### Still Open
1. **Regular weight vs. contrast calibration**: Round 2's `(120, 68)` hits the DOS silhouette but reads slightly heavy (Medium/500) next to DejaVu Regular; confirm whether Round 3 should trim to `(112, 64)` (same `1.75:1` DOS contrast, true Regular 400 colour) or keep `120` u stems.
2. **Box-drawing weight & contrast**: Keep box lines isotropic (`74–80` u light / `150` u heavy) or match light horizontal thickness (`64–68` u) to letter horizontals.
3. **Lowercase `g` stylistic alternate**: Confirm single-storey `g` as default and whether a double-storey `g` (`ss02`) is desired later.
4. **Multi-script diacritic headroom & Bold growth**: With `cap = 700` and `ascent = 800` (`100` u headroom), decide whether stacked diacritics (Vietnamese, polytonic Greek, Cyrillic `Й`/`Ё`) compress cap/accent height or extend into OS/2 `usWinAscent`; and whether a future Bold grows primarily outward or inward.
