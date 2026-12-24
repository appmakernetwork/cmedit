# CMeDit Mono — Round 2 Visual & Structural Review

Visual inspection of the Round 2 renders (`out/proof.png`, `out/compare.png`, `out/text-dark.png`, `out/text-light.png`) against `fontgen/params.py` and `fontgen/glyphs/pilot.py`.

---

## 1. Executive Summary & Comparison with DejaVu (`compare.png`)

**The direction shift worked.** Round 2 completely broke free from the generic modern-mono feel of Round 1. Side-by-side in `compare.png` (16, 24, 48 px):

- **What reads unmistakably as DOS/VGA**:
  - The high vertical-to-horizontal contrast (`120:68` = `1.76:1`) immediately gives `O`, `n`, `e`, `0`, and `{ }` the bold upright cadence of 1990s text-mode consoles—DejaVu below looks round, soft, and nearly monoline by comparison.
  - The flat-flanked superellipses (`SQ_LOWER = 3.6`, `SQ_CAPS = 3.8`, `SQ_DIGIT = 4.0`) produce an architectural, CRT-inspired silhouette while staying completely smooth at 48–96 px.
  - `O` vs `0` separates effortlessly at every size from 12 to 96 px.
  - `─` and `┼` fuse horizontally with zero seams at every size (`text-dark.png`, `text-light.png`).

- **What does NOT work yet (global issues)**:
  1. **Too heavy for Regular (400) and tight horizontally**: Next to DejaVu Regular in `compare.png`, CMeDit Mono reads closer to Medium/Semibold (`~500`). Worse, widening full-width letters to `LO, RO = 60, 540` with `120` u stems leaves an inter-letter gap of `120` u—equal to a single stem width (`1.0×`), while `n`'s internal counter is `240` u (`2.0×`). In `mnmn` and `O0OQ` at 16–24 px, adjacent cells feel slightly crowded.
  2. **Severely uneven typographic colour**: `@` and `m` (and to a lesser extent `0` and `Q`'s lower-right crossing) read **much darker** than `O`, `n`, and `e`. At 12–14 px on dark backgrounds (`text-dark.png`), white-stroke irradiation causes `@` and `m` to plug almost solid.
  3. **Inconsistent curve grammar and awkward terminals**: `a`'s top-left hood, `g`'s right bowl joins and descender claw, `e`'s steep 326° lower-right stub, and `Q`'s limp S-tail all feel either unfinished or un-DOS-like at 24–96 px.
  4. **Stale parameters in `params.py`**: `M['left'] = 108, M['right'] = 492` are leftover Round 1 values (`60 + 48`, `540 - 48`). `pilot.py` ignores them and computes `LS, RS = 120, 480`, but any future glyph module reading `M['left']`/`M['right']` would land on the wrong outer bounds (`48..552`).

---

## 2. Glyph-by-Glyph Review & Concrete Fixes

*(All proposed curves and parameter sets below have been verified against `geom.py`'s tangent-smoothness and inner-offset fold guard (`check_cusps`). Note: `geom.py` only permits `'h'`/`'v'` cap trims on straight segments, never curved ends.)*

### `@` (U+0040) — **CRITICAL (P0)**
- **At 12–16 px (`text-dark.png`, `text-light.png`)**: **Fails.** The left and right moats collapse into solid grey mud, turning `@` into a dark blob.
- **At proof / 48–96 px**: Bumping `PEN['micro']` to `(84, 52)` (`sw = 42`) without re-spacing the four vertical walls leaves `4 × 84 = 336` u of ink across `536` u (`32..568`):
  - Left moat = `158 - 116 = 42` u (`0.50` px at 12 px!).
  - Right moat (inside U-turn `S3`) = `484 - 432 = 52` u (`0.62` px at 12 px!).
  - `S6` and `S7` enter the inner right stem at `x = 390` with **no taper**, causing dark clots; the outer spiral's `305°` terminal juts upward slightly toward the U-turn.
- **Concrete fix**:
  - `params.py`: `PEN['micro'] = (66, 46)` *(from `(84, 52)` — still `1.43:1` upright contrast, frees `72` u across the four vertical walls)*.
  - `pilot.py` (`at`): set outer edges to `36..564` (`ox = 264 - sw`), inner stem `ir = 387`, inner bowl `sarc(302, 330, 85, 144, 3.0, 90, 270)`. This raises the **left moat from `42` u to `82` u** and the **right moat from `52` u to `78` u** (with a `104` u inner counter).
  - Add tapers on inner joins and trim spiral tail to `298°`:
    ```python
    g.chain(line((387, 495), (387, 240)),
            sarc((387 + 300 + ox) / 2, 240, (300 + ox - 387) / 2, 86, 2.5, 180, 360),
            line((300 + ox, 240), (300 + ox, ocy)),
            sarc(300, ocy, ox, oy, 3.4, 0, 298), pen='micro')
    g.chain(cubic((302, 474), (348, 474), (376, 456), (387, 418)).w(1.0, 0.78, 0.5, 1.0).rev(),
            sarc(302, 330, 85, 144, 3.0, 90, 270),
            cubic((302, 186), (348, 186), (376, 204), (387, 240)).w(1.0, 0.78, 0.5, 1.0),
            pen='micro')
    ```
  - *Fold guard*: With `sw = 33`, the U-turn (`rx = 72`, `n = 2.5`) and inner bowl (`rx = 85`, `n = 3.0`) stay comfortably fold-free.

### `m` (U+006D) — **CRITICAL (P0)**
- **At 12–16 px (`text-dark.png`, `compare.png`)**: **Nearly plugs on dark backgrounds.** Confining `m` to `LO, RO = 60, 540` with `PEN['dense'] = (100, 60)` leaves twin internal counters of only **`90` u** (narrower than the `100` u stems!), so `m` reads as a heavy dark blotch next to `n` in `mnmn` and `megan`.
- **At proof / 48–96 px**: Because both halves of each arch use symmetric `sarc(..., M_ARCH=3.0)`, `m`'s domes look rounder and puffier than `n`'s boxy shoulder; the rising `sarc` leaves an awkward flat ledge at the top-right of the left stem (`x = 160, y = 520`) and a deep pinched valley above the middle stem (`x = 300`).
- **Concrete fix**:
  - `params.py`: `PEN['dense'] = (92, 56)` *(from `(100, 60)` — keeps `1.64:1` DOS contrast)*.
  - `pilot.py` (`m`): use the dense horizontal draw zone `44..556` (`l, c, r = 44 + sw, 300, 556 - sw` → `90, 300, 510`). Each internal counter jumps from **`90` u to `118` u (+31%)**, matching `n`'s visual colour and staying wide open at 12 px.
  - Unify arch grammar with `n` using a tapered cubic rise into a squarer `3.2` right shoulder (with `sw = 46` and wider `210` u stem pitch, `n = 3.2` passes the fold guard cleanly; `n = 3.4` also passes on pure `sarc`, while `3.6` risks inner folding on `rx ≈ 97`):
    ```python
    for x0, x1 in ((l, c), (c, r)):
        mid = (x0 + x1) / 2
        g.chain(cubic((x0, 410), (x0 + 16, 484), (x0 + 65, top), (mid + 8, top)).w(0.72, 1.0, 0.0, 0.45),
                sarc(mid + 8, 370, x1 - (mid + 8), top - 370, 3.2, 90, 0),
                line((x1, 370), (x1, 0)), pen='dense')
    ```
  - *(Simpler fallback if preferring dual `sarc`: lower arch base `385 -> 370` and bump `M_ARCH` `3.0 -> 3.2` with `.w(0.72, 1.0, 0.0, 0.55)` on the rising quarter.)*

### `g` (U+0067) — **HIGH (P1)**
- **What reads as DOS**: Single-storey construction, clean vertical right stem, boxy left flank (`NL = 3.6`).
- **Defects at proof / 48–96 px**:
  1. **Deep V-notches & lopsided bowl**: `S3`/`S4` attach too far inward (`XT - 96 = 400`, `XB + 96 = 120`) with soft cubic handles `(380, XT) -> (430, XT - 30)`, making the right side of the bowl sag sharply into a deep triangular notch next to the stem while the left side is a rigid `3.6` box. In `compare.png` (`eage`, `megan`), the top-right stem protrudes like a sharp spike.
  2. **Tight descender claw & near-cusp inner corner**: `S5` (`n = 3.6`, `a1 = 214°`, `dry = 128`) curves too far up on the left (ending at `(140, -144)` with a steep `128°` diagonal butt cap), narrowing the mouth below the bowl to `~120` u at 12 px and squeezing the inner bottom-right corner near the fold threshold (note dense point clustering in `proof.png`). Also lacks descender overshoot (sits flush at `-210`).
- **Concrete fix (`pilot.py`, `g_`)**:
  - Raise/lower bowl-to-stem joins and square up right bowl shoulders:
    ```python
    g.chain(cubic((300, XT), (400, XT), (452, XT - 14), (RS, XT - 68)).w(1.0, 0.72, 0.55, 1.0).rev(),
            sarc(300, cy, 300 - LS, XT - cy, NL, 90, 270),
            cubic((300, XB), (400, XB), (452, XB + 14), (RS, XB + 68)).w(1.0, 0.72, 0.55, 1.0))
    ```
  - Open descender hook, add `-8` u descender overshoot (`-218`), and step exponent down from `NL = 3.6` to `3.2` to relieve the inner bottom-right corner:
    ```python
    dcy = -52
    dry = dcy - (M['descender'] - 8 + HW)   # outer bottom at -218
    g.chain(line((RS, M['xheight']), (RS, dcy)),
            sarc(300, dcy, RS - 300, dry, 3.2, 360, 232))
    ```
  - *Fold guard*: Verified clean with both `(120, 68)` and `(112, 64)`; the `0.72` taper on `S3`/`S4` is required to avoid inner pinching near `RS`.

### `a` (U+0061) — **HIGH (P1)**
- **What reads as DOS**: Double-storey sans-serif structure, heavy right vertical stem, boxy right shoulder.
- **Defects**:
  1. **Stubby, awkwardly slanted top-left hood**: `S3` (`cubic((300, XT), (200, XT), (140, XT - 22), (LS - 8, XT - 60))`) slopes down steeply right from `x = 300` (clashing with the flat-topped `NL = 3.6` right shoulder) and terminates with a thick oblique wedge cut.
  2. **High-waisted belly / tight upper neck at 12–14 px**: `roof = 290` puts the crossbar top at `321` (`62%` of x-height!), leaving a swollen lower bowl (`207` u) and a pinched upper cavity (`141` u) that squeezes at 12 px (`text-dark.png`).
  3. **Pinched inner left corners on lower bowl**: `sarc(240, cy, 240 - LS, ...)` has `rx = 120` with `SW = 60` (`50%` of `rx`!) at `NL = 3.6`—visible as a sharp, point-dense inner corner in `proof.png`, right at the edge of folding.
- **Concrete fix (`pilot.py`, `a`)**:
  - Replace `S3` with a flatter, architectural hood matching the boxy right shoulder:
    - *Primary (slight organic droop, clean `~23°` cap)*: `cubic((300, XT), (195, XT), (130, XT - 6), (92, XT - 22)).rev()`
    - *Even more DOS/VGA (exact vertical 90° terminal cut)*: `line((92, XT), (300, XT))` *(note: `caps=('v', 'butt')` cannot be used on curved `S3` because `geom.py` refuses trimming into curves; a straight horizontal `line` produces an exact vertical butt cap naturally)*.
  - Lower bowl roof `roof = 290 -> 264` (outer top `~293`, ~`56%` of x-height, opening the upper cavity by `+26` u at 12 px).
  - Widen lower bowl arc (`240 -> 255`, raising `rx` from `120` to `135`), drop lower-bowl exponent from `NL` (`3.6`) to **`3.2`** to eliminate the inner near-cusp, and smooth the bottom-right stem entry:
    ```python
    roof = 264
    bot = -OS + bh
    cy = (roof + bot) / 2
    g.chain(line((RS, roof), (255, roof)),
            sarc(255, cy, 255 - LS, roof - cy, 3.2, 90, 270),
            cubic((255, bot), (365, bot), (440, bot + 22), (RS, bot + 82)).w(1.0, 0.72, 0.55, 1.0),
            pen='bowl')
    ```

### `Q` (U+0051) — **HIGH (P1)**
- **What reads as DOS**: The `O` body (`NC = 3.8`) is rock-solid.
- **Defects**:
  1. **Limp, un-DOS tail protruding past `x = 540`**: Softening the S-cubic to dodge the fold guard produced a droopy tail (`(430, -70) -> (540, -105)`) whose oblique butt cap sticks out to `x ≈ 548` (past `RO = 540`!).
  2. **Muddy lower-right clot at 12–16 px**: `pen = (104, 68)` is nearly as heavy as the outer ring and enters too low (`(330, 170)`). At 12–16 px (`compare.png`, `text-dark.png`) the inner stub barely reads inside the counter while the crossing blobs up.
- **Concrete fix (`pilot.py`, `Q`)**:
  - *Recommended (most DOS-like, zero fold risk, razor-clean at 12 px)*: Replace the S-cubic with a crisp, lighter straight diagonal bar with a flat horizontal bottom cut (`caps=('butt', 'h')` is valid on a straight `line`):
    ```python
    g.chain(line((320, 195), (520, -110)), pen=(86, 60), caps=('butt', 'h'))
    ```
  - *Curved alternative (if retaining slight organic inflection)*:
    ```python
    g.chain(cubic((320, 195), (390, 110), (450, -30), (525, -108)).w(0.82, 1.0, 0.0, 0.45),
            pen=(86, 62))
    ```
  - Both start higher inside the counter (`(320, 195)`), slim the tail to `86` u so the crossing never clots, stay inside `x ≤ 536`, and clear the fold guard easily.

### `0` (U+0030) — **MEDIUM (P2)**
- **What reads as DOS**: Squarer stadium silhouette and narrower `78..522` width separate `0` from `O` cleanly at all sizes.
- **Defects**:
  1. **Slash too heavy / steep, darkening the centre at 12–16 px**: `PEN['hair'] = (88, 56)` produces a `~78` u diagonal stroke (thicker than `0`'s own `68` u top/bottom bars!), making `0` visibly darker than `O` in `compare.png` (`O0OQ` at 16 px) and creating acute ink lumps where the `56°` slash meets the vertical walls.
  2. **Pinched inner corners at display scale**: `SQ_DIGIT = 4.0` with `a/rx = 60/162 = 0.37` yields very sharp inner corners (`proof.png`, 96 px).
- **Concrete fix**:
  - `params.py`: `PEN['hair'] = (68, 50)` *(from `(88, 56)`)*; ease `SQ_DIGIT` `4.0 -> 3.8` *(still distinctly narrower than `O` at `78..522`, plus the slash)*.
  - `pilot.py` (`zero`): ease slash angle slightly from `line((166, 150), (434, 550))` to `line((152, 180), (448, 520))` *(endpoints stay buried inside the ring walls; both halves of the counter open up cleanly at 12 px)*.

### `e` (U+0065) — **MEDIUM (P2)**
- **What reads as DOS**: Crisp boxy top-right 90° eye corner (`x = 540`), strong stem-vs-bar contrast.
- **Defects**:
  1. **Pinched right aperture at 12–16 px**: Ending `S2` at `326°` carries the stroke up to `(462, 90)` with a steep `67°` tangent, leaving a chunky oblique upward stub that nearly reaches the right edge (`x ≈ 521`) and squeezes the mouth at 12 px (`text-dark.png` zoomed).
  2. **Upper eye slightly tighter than lower counter**: At 12 px on dark backgrounds, the enclosed upper eye (`163` u) starts to dim before the open lower counter (`179` u).
- **Concrete fix (`pilot.py`, `e`)**:
  - Drop crossbar slightly `mid = 268 -> 262` (with `PEN['bowl']` `(112, 58)` under the global pen retune, giving `~173` u eye height) and stop `S2` earlier at **`310°–312°`** (opens vertical mouth by `+25` u to `~160` u and drops terminal angle from `67°` to `46°`):
    ```python
    mid = 262
    g.chain(sarc(300, mid, RS - 300, XT - mid, NL, 0, 180),
            sarc(300, mid, RS - 300, mid - XB, NL, 180, 312))
    g.chain(line((LS, mid), (RO, mid)), pen='bowl')
    ```
  - *(Even more architectural DOS option: replace `S2` with `sarc(300, mid, RS - 300, mid - XB, NL, 180, 270)` + `line((300, XB), (495, XB))` for a flat horizontal bottom bar and exact vertical cut with `~175` u mouth.)*

### `n` (U+006E) — **MEDIUM (P2)**
- **What reads as DOS**: Strongest lowercase glyph in Round 2—clean upright stems, wide bright counter, unmistakable DOS silhouette at 16–48 px.
- **Defect (subtle, visible at 48–96 px and `proof.png`)**: `S3` (`cubic((LS, 400), (LS + 30, 470), (240, XT), (300, XT))`) slopes gradually downward from `x = 300` to the left stem while `S4` (`NL = 3.6`) stays flat across the right shoulder, giving the roof a subtle leftward tilt.
- **Concrete fix (`pilot.py`, `n`)**:
  - Start arch higher (`y = 400 -> 420`) and pull top-left cubic handles closer to the corner to match the `3.6` shoulder:
    ```python
    g.chain(cubic((LS, 420), (LS + 22, 492), (215, XT), (300, XT)).w(0.72, 1.0, 0.0, 0.45),
            sarc(300, 360, RS - 300, XT - 360, NL, 90, 0),
            line((RS, 360), (RS, 0)))
    ```
  - *Fold guard*: Verified clean with both `(120, 68)` and `(112, 64)`; keeping the `0.72` taper is essential so the tight top-left bend doesn't fold on the inner side.

### `{` and `}` (U+007B, U+007D) — **MEDIUM (P2)**
- **What reads as DOS**: Tall, square-shouldered S-curves scan immediately in `{eage}` (`compare.png`).
- **Defects**:
  1. **Rides 25 u too high**: Beak sits at `y = 300` while `BOX_MID = 275` and lowercase midpoint is `260`. Next to `─┼` (`text-dark.png` row 1: `{} ─┼`), the `25` u vertical step is immediately visible.
  2. **Slightly heavy & wide, clunky beak**: `PEN['brace'] = (104, 62)` (`87%` of a letter stem) across `120..480` (`360` u) looks heavy next to `{eage}`, and the untapered overlapping horizontal beak (`62` u thick) reads slightly blunt at 12–16 px.
- **Concrete fix**:
  - `params.py`: `PEN['brace'] = (94, 58)` *(from `(104, 62)`)*.
  - `pilot.py` (`BRACE_TOP`, `BRACE_BOTTOM`): centre vertically on `BOX_MID = 275` (outer `-150..700`, `850` u tall), narrow span to `140..460` (`rx = 130`, `ry = 126`), ease turn exponent `3.2 -> 3.0` *(keeps inner corners fold-safe at narrower `rx = 130`)*, and taper into the beak:
    ```python
    BRACE_TOP = [line((460, 671), (430, 671)),
                 sarc(430, 545, 130, 126, 3.0, 90, 180),
                 line((300, 545), (300, 401)),
                 sarc(170, 401, 130, 126, 3.0, 0, -90).w(1.0, 0.80, 0.5, 1.0),
                 line((170, 275), (140, 275)).w(0.80, 0.80)]
    ```
    *(Mirror vertically around `y = 275` for `BRACE_BOTTOM`, mirroring `.w(0.80, 1.0, 0.0, 0.5)` on `S6`.)*

### `O` (U+004F) — **LOW (P3)**
- **Assessment**: Arguably the best glyph in Round 2—clean, authoritative, unmistakably DOS (`compare.png`).
- **Minor fix**: Carries automatically with the global Regular weight and sidebearing retune (`PEN['default'] (120, 68) -> (112, 64)`, `LO, RO 60, 540 -> 64, 536`), which opens the inter-letter gap on `OO`/`OQ` from `120` u to `128` u (`1.14×` stem width) and softens the inner `NC = 3.8` corners slightly (`a/rx` drops `0.333 -> 0.311`).

### `─` and `┼` (U+2500, U+253C) — **LOW (P3)**
- **Assessment**: Exact full-bleed geometry, 4-point contours, seamless horizontal joins across every rendered size.
- **Minor notes**:
  - At `box_light = (80, 80)`, the horizontal box rule is noticeably thicker than letter horizontals (`68` u, or `64` u after retune). If `PEN['default']` drops to `(112, 64)`, trimming `PEN['box_light']` `(80, 80) -> (74, 74)` keeps 1-px clarity at 12 px while harmonizing better with body text.
  - Add a multi-line box test (`┌─┬─┐` / `├─┼─┤` or stacked `┼`) in `specimen.py` once `│` exists to verify zero vertical seams across rows.

---

## 3. Ranked Fix List (By Importance)

| Rank | Priority | Target | Concrete Change (`params.py` / `pilot.py`) | Fold-Guard / Note |
|---:|:---:|---|---|---|
| 1 | **P0** | `@` | `PEN['micro']` `(84, 52) -> (66, 46)`; `ox = 264 - sw`, `ir = 387`, inner `sarc(302, 330, 85, 144, 3.0, 90, 270)`, add `.w(1.0, 0.78, 0.5, 1.0)` on `S6`/`S7`, spiral `a1 = 305 -> 298` | Safe (`sw=33`, `rx=72/85`); doubles left moat `42 -> 82` u |
| 2 | **P0** | `m` | `PEN['dense']` `(100, 60) -> (92, 56)`; widen `m` to dense zone `44..556`; arch base `385 -> 370`, cubic rise + `3.2` `sarc` shoulder (or `M_ARCH` `3.0 -> 3.2`) | Safe at `3.2` with `sw=46, rx=97`; counters jump `90 -> 118` u |
| 3 | **P1** | Global weight & spacing | `PEN['default']` `(120, 68) -> (112, 64)` (same `1.75:1` DOS contrast), `PEN['bowl']` `(120, 62) -> (112, 58)`, `PEN['slab']` `(110, 60) -> (112, 58)`; `LO, RO` `60, 540 -> 64, 536` (`LS, RS` stay `120, 480`); fix stale `M['left']=108, M['right']=492 -> 120, 480` and `M['stem']=112, M['hair']=64` | Moves Regular from Semibold to true 400; inter-letter gap `120 -> 128` u (`1.14×` stem) |
| 4 | **P1** | `g` | `S3`/`S4` attach at `XT - 68` / `XB + 68` with handles `(400, XT), (452, XT - 14)` and `.w(1.0, 0.72, 0.55, 1.0)`; hook `dcy = -52`, overshoot `-218`, exponent `NL -> 3.2`, `a1 = 214 -> 232` | Needs `0.72` taper on `S3`/`S4` and `n = 3.2` on hook |
| 5 | **P1** | `a` | Hood `S3` -> flatter `cubic((300, XT), (195, XT), (130, XT - 6), (92, XT - 22)).rev()` (or flat `line((92, XT), (300, XT))`); `roof` `290 -> 264`; bowl `x = 240 -> 255`, exponent `NL -> 3.2`; bottom join `cubic((255, bot), (365, bot), (440, bot + 22), (RS, bot + 82)).w(1.0, 0.72, 0.55, 1.0)` | Needs `3.2` exponent + `rx=135` to clear inner corner near-cusp; do NOT use `'v'` cap on curved `S3` |
| 6 | **P1** | `Q` | Replace S-cubic with `line((320, 195), (520, -110))`, `pen=(86, 60)`, `caps=('butt', 'h')` (or tapered `cubic((320, 195), (390, 110), (450, -30), (525, -108)).w(0.82, 1.0, 0.0, 0.45)`, `pen=(86, 62)`) | Zero fold risk; stays inside `x <= 536` |
| 7 | **P2** | `0` | `PEN['hair']` `(88, 56) -> (68, 50)`; `SQ_DIGIT` `4.0 -> 3.8`; slash `line((152, 180), (448, 520))` | Relieves inner corner pinch and matches `O`'s lightness |
| 8 | **P2** | `e` | `mid` `268 -> 262`; `S2` end angle `326 -> 312` (or flat bottom `sarc(..., 180, 270)` + `line((300, XB), (495, XB))`) | Opens aperture `+25` u; brightens enclosed eye at 12 px |
| 9 | **P2** | `n` | `S3` -> `cubic((LS, 420), (LS + 22, 492), (215, XT), (300, XT)).w(0.72, 1.0, 0.0, 0.45)` | Needs `0.72` taper to prevent inner bend fold |
| 10 | **P2** | `{` / `}` | `PEN['brace']` `(104, 62) -> (94, 58)`; centre on `BOX_MID = 275` (`-150..700`), span `140..460` (`rx=130, ry=126`), `n = 3.2 -> 3.0`, beak taper `0.80` | `n = 3.0` keeps narrower `rx=130` turns fold-safe |
| 11 | **P3** | `─` / `┼` | Optionally trim `PEN['box_light']` `(80, 80) -> (74, 74)` alongside `default=(112, 64)` | Harmonizes box lines with letter horizontals |

---

## 4. Recommendation: Ready to Extend to All of ASCII?

**Not yet—run one focused Round 3 pilot pass first, then extend to all of ASCII.**

The hard creative question is **solved**: Round 2 proves this skeleton/elliptical-pen system produces a genuinely original, smooth, unmistakable 1990s DOS/VGA aesthetic that stands miles apart from DejaVu Sans Mono. However, multiplying 95 ASCII glyphs before settling four foundational rules would force expensive rework across dozens of files:

1. **Lock global Regular weight and sidebearings** (`(112, 64)` on `64..536` vs keeping `(120, 68)` on `60..540`, and fix stale `M['left']/M['right']`). Every ASCII glyph derives its stem positions and fold-guard headroom from these two numbers.
2. **Verify `m` and `@` pass at 12–14 px dark-mode** with the revised `dense (92, 56)` and `micro (66, 46)` pens—those exact pens will govern `w`, `M`, `W`, `#`, `%`, `&`, `©`, `®`.
3. **Add a 4-glyph narrow-letter serif probe (`I`, `i`, `l`, `1`) to the Round 3 pilot.** Round 2 stripped all slabs from the existing 13 glyphs, meaning the owner's narrow-letter serif rule (`PEN['slab']`) has **zero rendered glyphs tested yet**. Seeing `I i l 1` next to sans-serif `n m e O 0` at 12, 16, 24, and 48 px will immediately validate slab thickness, serif width, and `1`/`l`/`I` disambiguation before committing to the full alphabet.
4. **Confirm the cleaned-up `a`, `g`, `e`, `Q`, `0`, `n`, `{ }` shapes** in one final pilot sheet.

Once Round 3 clears those four items, the style rules and pen budgets will be locked and ready for a clean full-ASCII buildout.
