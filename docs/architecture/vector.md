# Vector pictures: SVG view, scene contract, rasteriser, fonts

**Covers:** `src/Cmedit/Svg*.hs`, `src/Cmedit/VecView.hs`, `src/Cmedit/Geom.hs`, `src/Cmedit/Scene.hs`, `src/Cmedit/Raster*.hs`, `src/Cmedit/Font*.hs`, `src/Cmedit/Jobs.hs`, `docs/plans/bench/pty_svg.py`, `docs/plans/bench/rastercheck.sh`

An SVG shows in the image view as a picture derived from its text buffer
(`Cmedit.VecView`, `idVec`), via the `Geom`/`Scene` display list, drawn by
`Cmedit.Raster`, fonts from `Cmedit.Font*`/`FontProvider`.

## SVG view
- Picture only if `Svg.sniffSvgText` finds `<svg` first; the extension only
  makes a candidate. A broken `.svg` opens as source with a note.
- **Buffer stays the document** (RTF's one-way model). Save/Revert/journal/
  session/recents/undo see only the buffer. "No buffer" checks ask
  `bufferlessImage`, never `isJust edImage` (`isPlainDoc`, `journalableDoc`,
  `snapshotableDoc`, save fixups, `saveAsRefusal`, workspace replace).
- Picture view swallows edits via the hidden cursor (`svgPictureDisabled`,
  `handleImageKey`) but keeps Undo/Redo, which re-derives the picture.
- Alt+T (`MAToggleSvg`) shows source; model waits in `edSvgStash`/
  `docSvgStash`, reused if unedited. `.svgz` → read-only buffer
  (`classifyBytes`) so nothing writes text over the gzip.
- **Staleness = counter + epoch**: `vdSeq` (from `edDocSeq`, never `ptrEq`)
  and `vdEpoch` (from `edVecClock`, fresh per model: open, Revert, fonts).
  Epoch is mandatory: the counter restarts at 0 on load, so a pre-Revert
  parse would land on the reverted file.
- **Parsing is the driver's** (`parseSvg` pure, IO needed for fonts/images).
  `svgParseWant` names an `SvgWant` (path, epoch, seq) for the *showing*
  picture only. `vectorUpkeep`, at the top of every `renderNow`, starts
  `JSvgParse` unless in flight and cancels parse/cell/overlay jobs whose
  target no longer shows. Job: pre-pass (`svgFontQueries`,
  `svgExternalRefs`), load, parse with `SvgEnv`, force and `measureScene` on
  the job (else glyphs decode on the UI thread), post `SMSvgParsed` with a
  unique scene id. `svgParsed` installs only if path, epoch, seq match.
- `providerFiles` = `Nothing` (discovery unfinished, not `Just []`) marks
  `vdFontless`; `SMFontsReady` → `fontsReady` re-epochs those.
- Failure → source view with reason (Alt+T stays there if unchanged). A
  search-match open shows source (`jumpingHere`, `applyPendingJump`).
- **Virtual grid**: `imageDims` = `vecDims`, longer side 2^24, so `idCrop`,
  `viewFit`, `wheelZoom`, `cellRectToCrop`, `gfxFit` work unchanged in
  integers; `vecView` maps crop → `Affine`. `idImage`/`idFrames` are a 1×1
  placeholder nothing may sample (`drawImage`, `refreshImage`, `gfxOverlay`
  branch on `idVec` first). `imageFitCap` = `Nothing`; zoom cap
  `vecMaxZoom` (256× of fit).

## Rasters (exact size shown, off the UI thread)
- `rasterVec` draws only the visible crop, capped `maxVecRasterPixels`.
  `VecKey` = (scene id, crop, w, h).
- Cell picture (`vecCellKey`, `Image.renderImagePlaced`): scenes under
  `vecSyncCostMax` rasterise synchronously in `refreshVec` under
  `vecSyncBudget`; cost misses dash/tiling fan-out, so an overrun shows
  `vdCellsPartial` and the job redoes it. Else `vecCellWant` → `JVecCells` →
  `SMVecCells` → `vecCellsRendered`; failures kept in `vdCellsFailed` so
  they are not re-asked per frame.
- Overlay: `Gfx.gfxFitVector`, not `gfxFit`; payload is display size, never
  capped at the crop's (that upscaled at deep zoom). Kitty ≤ `maxGfxPixels`;
  sixel full box up to `maxSixelVectorPixels`. `vecGfxTarget` → `JVecGfx` →
  `vdrGfx` (last two; a late result for a hidden scene is dropped, not
  evicting) → `vecPlacement`.
- Cells stay painted until the placement exists: `imageOverlayActive` adds
  `edVecGfxReady` (mirrored by `vectorUpkeep`) to `imageOverlayWanted`, so a
  slow or refused raster never leaves a blank view.
- Pending raster keeps the old placement only for the same doc, geometry
  and cell size; else delete at once. Truncation: `vecTruncatedNote`.

## Scenes and jobs
- `VecView.keepScenes` (generic over last-used, cost; PDF reuses it);
  `trimVecScenes` in `restoreDoc` keeps `vecKeepScenes` within
  `vecKeepCost`; others drop scene/raster/grid and re-parse.
- Measure once, on the job, by identity: `measureScene` → `SceneSize` →
  `vdCost`/`vdBytes`/`psSize`; nothing on the UI thread walks a scene,
  because `CTransform` sharing makes a tiny heap an astronomical tree (a
  plain walk never finished and couldn't be killed). One visit per heap
  object (`StableName`), cost memoised per reference (`szCost` = expanded,
  saturating at `sceneCostCap`), images counted once in `szBytes`, fuelled,
  `VecView` built with `-fno-omit-yields` so kills land. `sceneSize` is the
  sharing-blind walk for tests. Pinned by `pty_pdf.py` hostile scenario
  (`docs/plans/bench/pdf/hostile/`).
- `startJob`: one per kind, newest kills previous; in-flight marker cleared
  only by the same key's result. `trySync` re-throws async, so a killed job
  posts nothing and `fontFor` never blacklists a font for it.
- `Cmedit.Jobs` forks with `forkIOWithUnmask`: the table update is under
  `mask_`, and plain `forkIO` inherits it, making `killThread` wait for the
  job to finish. All job kinds stay cancellable (walker pool bracketed,
  journal never supersedes itself, replace still posts completion).

## Font discovery (`FontSys`, `FontProvider`)
- `startFontDiscovery`: bounded walk of `FontSys.fontDirectories`, symlinked
  dirs once by canonical path, budget charged before stat; posts
  `SMFontsReady`. Not at startup (a fresh capability's nursery stays
  resident; the UI one loses the first frame): claimed by the first
  `providerFiles` or a thread 500 ms in, `forkOn` its own capability under
  `mask_` so a killed claimer cannot lose it. Callers wait only on the list.
- Faces load on demand, in jobs only, bounded LRU (12 faces, 96 MB;
  failures remembered).
- API: `fontFor :: FontProvider -> [FilePath] -> FontRequest -> IO (Maybe
  (Int, Font))` (key unique per face, for glyph caches) and `providerFiles`
  (timeout; no fonts ⇒ omit text with a note). SVG: `facesForQueries` +
  `fontFace` (ascent/descent ems → glyph units).
- SVG `<image>`: local files under the SVG's dir only, never network,
  capped (`loadSvgRefs`). Config `svg-view = picture|source`. Any `.svg`
  over `imageAsyncBytes` loads async (`asyncThresholdFor`).
- Checks: `docs/plans/bench/pty_svg.py`; timings `SvgViewBench.hs`.

## Scene contract (`Cmedit.Geom`, `Cmedit.Scene`)
- Parse once into a `Scene`; the rasteriser draws it at any size/crop (a
  crop is just another scene → device `Affine`), hence sharp zoom.
- `Affine` = PDF `[a b c d e f]`, `composeA outer inner`. Scene space
  y-down, one unit per CSS px / PDF pt, origin top-left. Every `Cmd` has its
  own user → parent matrix. Colours straight-alpha sRGB doubles.
- `CClip`/`CGroup`/`CTransform` contain children (unbalanced is
  unrepresentable); sub-scenes are built once, shared via `CTransform`.
- `Glyph`/`SoftMask`/`PTiling` cache keys: equal ⇒ equal content; negative
  = never cache.
- No pixels or devices in either module or in anything front-ends build.
  Contract changes are coordinated, never local (four modules depend).

## Rasteriser (`Cmedit.Raster`, `RasterCore`/`RasterGeom`/`RasterFilter`)
- `renderScene :: RenderOpts -> Scene -> (Image, RenderStats)`, pure. Always
  `defaultRenderOpts` + record update, never positional.
- Exact-area signed coverage, sparse, band-high buffer (no full-res mask per
  path); rows where the integral fails (winding ±2, sign change in a pixel)
  are flagged and resolved on 4 then 16 sub-scanlines.
- Premultiplied `Float` in sRGB (no gamma, per PDF/SVG), 16 blend modes,
  knockout, non-isolated groups. Layers only when needed: `defaultGroup`
  draws into its parent; a one-leaf group folds opacity into coverage.
- User-space strokes; sub-pixel strokes → hairlines. Glyphs filled one by
  one under non-zero (TT and CFF wind oppositely), per-render glyph cache.
- Bounds: `rasterMaxPixels`, group/container depth, `roBudget` (per edge and
  covered pixel, checked in every loop; exhaustion → `rsExhausted`),
  `roMaxLayerBytes` (default ~3 canvases, 16–512 MB; over it a group draws
  without a layer, `rsSkipped`; editor never sets it). Non-finite coords
  skip their command; nothing throws.
- `RasterFilter` allocates `SourceAlpha` lazily, blurs `FeDropShadow` in a
  single alpha channel with fused offset/tint/composite, and hoists blur
  kernels/box radii per axis with scratch-row ping-pong.
- Bar: `docs/plans/bench/rastercheck.sh` vs resvg.

## Font parsing (`Cmedit.Font`, `FontCore`/`FontTT`/`FontCFF`/`FontT1`)
- `parseFont`: TrueType, OTF-CFF, collections, bare CFF (incl. PDF
  `Type1C`/`CIDFontType0C`), Type 1 (PFA/PFB/`FontFile`).
- `Font` is a record of closures: opening reads offsets only; `glyphPath`
  decodes on demand, callers memoise per (font, GID).
- Readers are total (past-end reads 0: bound loops, don't check offsets);
  interpreters fuelled (Type 2 depth/ops/hintmask bytes; Type 1 eexec by
  keyword since PDF `Length1` lies, OtherSubrs native; TT composite depth +
  point budget).
- Readers expose cmaps/names/encodings/CID maps; front-ends choose.
- Substitution by well-known file names (`FontSys.substituteFor`), never by
  opening fonts to read name tables.
- Plan 0043: metrics (`fontLineGap`, Win/Typo, `fontUseTypoMetrics`,
  underline/strikeout as stroke centres, descents negative);
  `fontGposKerning` (`FontTT.gposKerning`, held to HarfBuzz) kept separate
  from `fontKerning`, which must stay legacy-`kern`-only so PDF/SVG render
  byte-identically; `ClsMath`/`ClsWingdings`/`ClsCJKSans`/`ClsCJKSerif` +
  `substituteForClass`; `puaToUnicode`/`SymbolFont`;
  `FontProvider.allocFaceKeys` (same counter as system faces, packed with
  `PdfRenderFont.glyphKey _ True`).

## Hinting (`Cmedit.FontHint`, plan 0048)
- A TrueType bytecode interpreter with **FreeType v40 (grey) semantics,
  y only**: x moves are ignored, as FreeType's default does. Checked against
  FreeType itself (`docs/plans/bench/HintCheck.hs` against a small C helper):
  314 of 330 system TTFs identical at 8/12/14/17/22 px; the rest differ by
  1-2/64 px on a few diagonal glyphs (FreeFont, Symbola).
- Arithmetic is FreeType's: 16.16 `mulFix`/`divFix` scaling (integer ppem
  when head flag 3 says so), IUP through unscaled font units, `normLen` for
  vector instructions, GETINFO answering as v40. SHC touches what it moves;
  phantom points pp3/pp4 come from vmtx, else OS/2 typo, else hhea.
- Bounded: `maxInstructions` per program, `maxHintPpem` (96); a program
  that fails or runs out yields `Nothing` and the glyph is drawn unhinted.
- `Font.fnHinted sx sy` gives a per-size hinter (fpgm/prep run once);
  `glyphHinter` wraps it. Only TrueType outlines hint; CFF/Type 1 do not.
- In a `Scene`, `GlyphH m gid path (HintBy faceKey hinter gid)` asks for
  hinting; the pattern synonym `Glyph` is the unhinted form. `Raster`
  hints a glyph only when its matrix is **upright** (no rotation or skew,
  equal-sign scales) and at most `maxHintPpem`; it then snaps the baseline
  to a whole pixel, keys the glyph cache with a fixed y phase, and allows
  2 px of bounds slack. Hinters are memoised per render (`cxHint`, at most
  64). Every front end (DocLayout, PDF, SVG, ImageEdit) passes hints.
