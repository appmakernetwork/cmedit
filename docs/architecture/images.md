# Image view, decoders and the pixel overlay

**Covers:** `src/Cmedit/Image.hs`, `src/Cmedit/Inflate.hs`, `src/Cmedit/Deflate.hs`, `src/Cmedit/Gfx.hs`, `src/Cmedit/ImageEdit.hs`, `src/Cmedit/ImageCrop.hs`, `src/Cmedit/ImageEncode.hs`, `docs/plans/bench/pty_imageedit.py`, `docs/plans/bench/pty_hints.py`, `docs/plans/bench/imgbench.sh`, `docs/plans/bench/jpegcheck.sh`, `docs/plans/bench/jpeg_ref.py`, `docs/plans/bench/ImageFuzz.hs`, `docs/plans/bench/Png*Kill.hs`, `docs/plans/bench/pty_png.py`, `docs/plans/bench/pty_jpegview.py`, `docs/plans/bench/inflatedyn_fuzz.sh`

Read-only image view (`edImage`/`docImage`), IO-free decoders in
`Cmedit.Image` (BMP, Netpbm, GIF, PNG, JPEG, WebP VP8L/VP8+ALPH) over
`Cmedit.Inflate`, and the kitty/sixel pixel overlay in `Cmedit.Gfx`. JPEG XL
and the parallelism rules are in `jxl.md`.

## View model
- Shares no CSV machinery and bypasses the line buffer, except an SVG
  picture (geometry `imageDims`, never `idImage`; see CLAUDE.md).
- Detected by **magic bytes** in `App.openPath`, not extension; installed by
  `imageLoaded`/`imageLoadedNew`/`addImageDocument`. Recognised but
  undecodable is a `setError`, never binary shown as text.
- FEdit routes to `handleImageKey` when `edImage` is `Just`, *before* the CSV
  check; it delegates globals to `handleEditKey`, swallows edits. `'a'`
  cycles the picture's view (pixels, ASCII, colour: below).
  `computeLayout` forces gutter 0.
- `idCache` keyed by `(cols,rows,idMode,crop,cellPx)` + frame index;
  `refreshImage` (from `resize`/`restoreDoc`/mode toggle/`setCellPx`)
  rescales only on a key change, so a keystroke costs a comparison.
- `viewFit`/`renderImage` take `cellAspect ed` (from `edCellPx`; 1.0 = 2:1
  cell when unknown). `imageFitCap ed idoc`: known cell px and whole image
  shown ⇒ capped at native size; a zoom crop lifts it. `cellRectToCrop`
  shares the geometry, cap included.
- **Opening focus**: `explorerActivate` doesn't force `FEdit`; `setLoaded`
  focuses the editor, `imageLoaded*` keep focus in the panel when opened
  from it.
- **Zoom**: `idCrop` (source rect, `Nothing` = whole) is in the cache key.
  Drag records `idDrag` (cell rect, border drawn each frame, *not* cached);
  release maps via `cellRectToCrop`/`Image.viewFit`. Click/Esc clears.
  `handleImageMouse`.
- **Wheel** (`EditorDoc.wheelZoom`, `wheelZoomStep` 1.25x) keeps the pointer's
  source pixel fixed, clamped to the image. Since zoom is a crop, any crop
  lifts `imageFitCap` (first notch on a small image fills), so zooming out
  from the whole-image crop must explicitly reset `idCrop = Nothing`, else
  the view never returns to the fit. Stops at 4 source px across.

## Pixels or cells (`a`)
- Two fields per picture (`ImageDoc`, so they ride the zipper and are
  never in `captureDoc`): **`idPixels`** (show it in pixels where the
  terminal draws them; default on) and **`idMode`**, the cell style
  (`HalfBlock`/`Ascii`), which is what shows wherever cells are the
  picture: a cell terminal, a menu over the pixels, or `idPixels` off.
  `picView ed idoc` reads them as `ViewPixels` (only with `edGfxCaps`),
  `ViewColour` or `ViewAscii`. A separate flag, not a third `ImgMode`:
  the cell renderers, caches and `PageStrip.cellsFrom` only ever see a
  cell style, and pixels → colour costs no re-render.
- `a` = `EditorDoc.cyclePicView` = `nextPicView`: pixels → ASCII → colour
  → pixels on a pixel terminal, the old two-way toggle elsewhere;
  `setPicView ViewPixels` sets `HalfBlock`, so a menu over pixels shows
  colour cells as it always did. Status `Image view:`/`Page view:`
  `picViewName`; the status bar's `IMAGE/…` is `picViewWord`; the hint
  names the view `a` goes to (`picViewHint`; `ASCII/Colour` without
  pixels). Works in the plain image view, SVG, and both page layouts
  (the fit-width layout has no `activePicture`, so its view lives on
  `pvPic`).
- **The overlay predicates read it**: `imageOverlayWanted` needs
  `picPixels` (`idPixels`, or image edit mode on a bitmap: the mode only
  exists over pixels), and `stripOverlayActive` needs it of `pvPic`.
  Everything keyed on them follows with no further case: `wantGfx`
  (kitty delete-all; sixel `drvSixelBox` repaint), the highlight and draft
  layers, the vector overlay raster (`vecGfxTarget`) and the next page's
  prefetch, `vecCellWant` (now asks for the cell raster),
  `imageKittyAnim`/`imageTickUs` (a native kitty animation stops with the
  delete and the editor steps the cells; back in pixels it is re-uploaded).
- The fit-width layout keeps its **device-pixel geometry**
  (`stripPixel = edGfxCaps`) in a cell view: its cells are sampled from
  the bands exactly as under a menu, and kitty bands only lose their
  placements, so going back re-places them without re-sending a pixel.
  The sixel composite's cells are `soSixBox` (below).
- `imageNeedDen` keeps sizing the decode for the overlay on a pixel
  terminal in a cell view too, so switching back never starts a decode.
- Page turns, the fit toggles and a DOCX re-layout carry the view to the
  new page's picture (`inheritPicView`). Not in sessions or the journal;
  a re-open or Revert starts in pixels.
- **E needs pixels**: `toggleImageEdit` switches a picture in a cell view
  to `ViewPixels` as it enters (it stays there after). `imageEditable`
  does not look at the view, so Edit Image stays in the menu.
- Check: `test/HintBarSpec.hs` (view tests), `PdfViewSpec` `picViewTests`,
  `SvgViewSpec`; `pty_hints.py` `kitty`, `sixel`, `stripsix` (every cell
  under the composite repainted, the gaps between pages too),
  `stripkitty`.

## Pixel overlay (`Cmedit.Gfx`)
- On kitty (probe reply) or sixel (DA1 attr 4), `App.renderNow` →
  `gfxOverlay`, keyed on (path, crop, geometry, cell-px, kind) in `drvGfx`;
  re-emits only on key change or full redraw.
- `Image.scaleRGBA` to `gfxFit`'s size (capped `maxGfxPixels`), then
  `kittyPlace` (base64 chunks, delete-all first) or `sixelPlace` (6x7x6
  palette, P2=1 transparency, RLE).
- kitty base64 is written in place by `base64Strict`: a per-char `Builder`
  was two heap objects per byte (20+ MB per placement).
- `gfxFit` centres and never enlarges past native unless zoomed or cell px
  unknown; it must track `EditorState.imageFitCap` so overlay and cell
  fallback agree on the box. Cursor is re-asserted after graphics.
- **A sixel placement that moves or shrinks leaves its old pixels** unless
  the cells over them are written: they are blank cells in both frames, so
  the diff skips them, and sixel has no delete. `drvSixelBox` holds the
  cells the single-picture placement covers (`sixelFootprint`: whole cells
  at the known cell size, the text area when unknown); when the next
  placement covers other cells, or none, `renderNow` diffs against
  `Render.damageRect old prev`, which repaints them blank before the new
  placement goes out in the same frame (a crop, its undo, a zoom out).
  Every route that places or removes a `gfxOverlay` picture keeps it
  current. The fit-width layout's sixel composite (the whole text area,
  desk grey between the pages) does the same through `StripOut.soSixBox`,
  set when a composite goes out and cleared by every other branch of
  `stripOverlay`: a menu or a cell view over it, or the single-page
  layout, would otherwise leave the grey in the gaps, whose cells are
  blank in both frames. Check: `pty_imageedit.py cropsix`
  (`sixel_ghosts` replays the output for cells still holding pixels),
  `pty_hints.py stripsix`.
- **Upgrades**: `i=32` reply (after `i=31;OK`) ⇒ `t=s` POSIX shm / `t=t`
  Windows temp file (`Cmedit.Term.writeKittyLocal`); `i=33` ⇒ `o=z` via
  `Cmedit.Deflate`, pre-compressed on vector workers, 64 KiB
  incompressibility bailout.
- **`Cmedit.Deflate` must send a dynamic block** (BTYPE=10, precomputed
  header) though its code is constant, never fixed Huffman: Ghostty 1.3.1
  segfaults on sizeable fixed streams. A Spec test pins it.

## Overlay-active predicate and drags
- Half-block cells are drawn **only when no placement covers them**.
  `EditorState.imageOverlayActive` (mirrors driver `wantGfx`) gates both the
  placement and `Render.drawImage`, which paints blank cells when it holds so
  the fallback/checkerboard can't show through transparent pixels.
- Holds when pixels are advertised (`edGfxCaps`, set in `applyReplyIO`),
  the picture is in pixels (`picPixels`, above) and the image is
  unobstructed. A menu/dialog drops it (cells return as true fallback).
  Explorer focus does not.
- **A drag does not drop it**: zoom drags and the PDF select box are drawn
  over pixels by the driver's `hlOverlay` (kitty: three swatches uploaded
  once, cut as source rects; sixel: burned into the payload, `GfxKey.gkHl`
  forces re-send). The cell border is drawn only when cells are the picture,
  because reversed blank cells punch holes in sixel.

## Animation
- `Image.decodeFrames`: composed full-canvas frames + delays
  (`composeGifFrames`; < 20 ms clamps to 100 ms; `maxAnimBytes` truncates).
  `decodeGIF`/`decodeImage` stay the cheap first-frame path. Frames are
  `idFrames`/`idFrame`.
- **The kitty probe is not enough for playback** (Ghostty/WezTerm/Konsole drop
  animation actions): native animation is gated on the XTVERSION whitelist
  `Caps.supportsKittyAnim`, mirrored to `edGfxKittyAnim` by `setGfxCaps`.
  - Whitelisted: `Gfx.kittyPlaceAnim` uploads once (`a=f`, `a=a s=3,v=1`);
    the terminal loops, the editor never ticks.
  - Static kitty: `Gfx.kittyClientAnim` uploads each frame as an id; ticks
    swap via `Gfx.kittySwapFrame` (`gfxOverlay` sees a `gkFrame` change,
    `placeGfxIO` gets the previous frame). Both capped by
    `maxAnimGfxPixels`.
  - Otherwise `ImgTick` from pure `imageTickUs` (frame delay; floor 50 ms,
    sixel >= 100 ms scaled by area since it re-emits whole) → `tickImage`,
    which re-checks `imageTickUs` so ownership changes mid-timer are safe.
- Stills and background animations arm no timer. Zoomed on kitty shows a
  frozen still (cropped re-upload per tick is a full transmission); cells
  and sixel keep animating.

## Decoders: general rules
- `Cmedit.Inflate` (leaf): `inflate`, `inflateInto` (into a buffer at an
  offset), `inflateIntoSegs`, `inflateDyn` (growing; PDF streams, ZIP,
  `.svgz`). `inflateDyn` runs resumable `inflateStep`, pausing 258 bytes short
  and doubling; it must match the original decoder's exact `Either` on all
  inputs incl. corrupt (`docs/plans/bench/inflatedyn_fuzz.sh`). `Huff`/
  `buildHuff` are shared with VP8L.
- Decoders must keep **byte-identical output**. GHC speed rules:
  `docs/plans/completed/0032-image-decoders-round-2.md` (an `Int` returned
  from a non-inlined `ST` function is boxed; a local closure over many
  variables allocates per call unless a join point; two monadic exits
  duplicate an inlined continuation).
- Check with `docs/plans/bench/imgbench.sh` (hash column vs old build) and
  `ImageFuzz.hs` (corrupt-input outcomes). `imgbench.sh build-threaded` =
  editor runtime (`-N4`); it reports wall-clock since CPU time misleads once
  parallel.
- **`Inflate.hs` and `Image.hs` use `-fproc-alignment=64`** (pragma): loops
  varied 12% with linker placement; compare only aligned builds.
- Editor memory effects need `docs/plans/bench/pty_png.py BIN RUNS FILE...`
  (first-picture time, `VmHWM`); the decoder bench can't see them.

## PNG (plan 0036)
- **No copy**: `pngChunks` returns IDAT slices of the file (only the 2 zlib
  header bytes joined); `inflateIntoSegs` reads segments, fast loop while 8
  bytes remain, `refillSeg` matching contiguous-input bit semantics and
  zero padding.
- **In place**: raw rows inflate into the RGBA buffer's *tail*, unfilter there,
  convert forwards; row y writes strictly below raw row y+1, so either size
  ordering is safe. Nothing outside the inflated region is zeroed.
- **Parallel** (non-interlaced, raw >= 1 MB). >= 192 KiB compressed:
  `inflateStep` on the *calling* thread in 128 KiB bands, releasing rows
  >= 32 832 bytes behind; `pngWavePipeJob` unfilters as a wavefront, one
  worker converts in order. Smaller: one-shot inflate, then `pngParJobs` or
  `pngWaveJob`. Inflate stays on the caller, else its window lands in another
  nursery (+1-2 MB peak).
- In-place unfiltering can't resume after a kill: the thunk answers
  `pngParRetry` and `decodePNG` redoes it sequentially.
- **Streamed**: `App.streamPng`, regular PNG >= 8 MiB, 128 KiB reads lazily
  fed to a windowed inflate, decode forced while the handle is open. Any
  doubt (chunk order, read error, file changed, `pngParRetry`) falls back to
  a whole-file read. Its `try` is `trySync` so a killed load dies, not
  restarts.

## JPEG: correctness
- **Bit-exact with libjpeg-turbo 2.1's default decode** (Pillow's): accurate
  int IDCT, fancy triangle upsampling, its colour tables, for every complete
  8-bit baseline/progressive Huffman file libjpeg accepts. This, not the old
  hash, is the bar.
- Must match: 3 components are YCbCr if JFIF, else RGB if Adobe transform 0,
  else RGB if ids `R`,`G`,`B`; 4 with non-zero transform are YCCK; last APP14
  wins; quant tables latch at a component's first scan; a scan selector
  names the first not-yet-named component with that id.
- Check: `docs/plans/bench/jpegcheck.sh run BIN [--raw] FILE...` vs Pillow
  (`--raw` = `decodeJPEGSamples`; exit 1 on diff); `jpegcheck.sh corpus`
  (141 files); `jpeg_ref.py` is the executable spec.
- Outside the bar: fractional sampling (we replicate), corrupt streams,
  non-Adobe CMYK (inverted only under a marker libjpeg accepts). 12-bit is
  refused. Written from T.81/Loeffler/JFIF, not libjpeg source (`README.md`
  has the IJG acknowledgement).
- `jScanRows`: state in loop args, 64-bit refills, 10-bit lookahead `JFast`.
  Must reproduce the bit-serial reader on corrupt input (fuzz lists pin it).
  No restart after a scan's last unit, else the search skips the next scan.

## JPEG: EXIF orientation
- **Display decodes are upright**: `decodeJPEG`/`decodeJPEGScaled` (so
  `decodeImage`, the image view, SVG `<image>`) apply
  `jpegOrientation` (tag 0x0112 from the first `Exif\0\0` APP1 before the
  first scan, Chromium's rule; malformed or absent = 1, every read bounded
  by the segment), and **`jpegDims` is the upright size**, swapped for 5-8.
  Everything sized from it (`idFull`, `jpegOpenDen`, the refine's
  same-size check) is in upright terms, so nothing downstream knows
  a picture was turned; a picture saved from the view is upright with no tag.
  `decodeJPEGSamples` (PDF `DCTDecode`) stays as stored: PDF ignores EXIF.
  So do Word pictures (`App.planDecode`: `jpegStoredDims`,
  `decodeJPEGStored`): Word draws the stored pixels and a program that
  inserts a phone photo writes the turn into the drawing's `a:xfrm`
  (python-docx does; `wp:extent` is the upright box), so EXIF on top would
  turn it twice.
- **The turn is in the row loop, not a pass after it**: `runRange` converts
  a turned picture's row into a per-state scratch row, then places it with
  `jTurn`'s stride (bands write disjoint pixels, so the output is the same
  at any capability count). A whole-picture pass held two full buffers:
  +114 MB peak on a 28 MP photo; in the loop the peak is unchanged
  (161 MB) and the decode ~30 ms slower.
- Byte-identical to Pillow's `ImageOps.exif_transpose` of its decode for all
  eight, both byte orders, at 1/1 and the scaled decodes. Check: `Spec.hs`
  "jpeg exif orientation"; `pty_jpegview.py orient` (opens and refines
  upright). Only JPEG: PNG `eXIf` and WebP EXIF are not read.

## JPEG: hostile-file bounds
- `jpegScanWork` (from `jpegFrame`) refuses up front: `jpegScanComps` <= 4
  components per scan, each once (libjpeg `get_sos`; `jScanRows` doesn't
  allocate, so a kill can't land inside one huge scan); <= `maxJpegScans`
  (1000); visits <= `jpegVisitsPerBlock` (64) per block + 1M over every
  `FF DA` pair.
- `App.asyncThresholdFor` backgrounds a JPEG of any size if its frame >
  `jpegAsyncPixels` (4 MP) or it has > 1 scan (`Image.jpegCostHint` over the
  first `imageAsyncBytes`): a 657-byte file can declare 6300x6300.
- **`jpegScanComps` is `INLINE`, as must be anything new called from
  `decodeJpegST`**: an out-of-line call taking `bs` boxes the ByteString in
  the worker (-10-15%). Verify with `-ddump-stg-final`.

## JPEG: streaming and parallel (output-invisible)
- Caller entropy-decodes; <= 4 `parOrdered` workers reconstruct bands of 4-8
  MCU rows (`mkConv`/`runRange`, `CoefSrc`). Only vertically-filtering
  components (`juHalo`) get a halo MCU row, recomputed bit-identically.
  Needs `nw > 1`, >= 16 MCU rows, >= 2^18 px.
- **Streamed baseline** (single interleaved scan): decoded per MCU row into
  slot buffers (`look = nw + 2` slots of K+2 rows), never all coefficients.
  `jpegStreamable` is conservative: a second reachable SOS or progressive
  ⇒ whole-coefficient path; with restarts, no `FF DA` pair may follow the
  first RST pair past the scan data (restart search can jump markers).
- `parOrderedResumable` at JPEG sites: an unforced decoded image may sit in a
  shared scene, so a kill must not poison the thunk; resume restarts
  sequentially.
- `decodeJPEGScaled den` (1/2, 1/4, 1/8) is bit-exact with libjpeg-turbo's
  scaled decode. `decodeImage` opens over-limit JPEGs at the first fitting
  scale. Source bound: 4 x maxPixels streaming, maxPixels otherwise.

## JPEG: reduced open and refine (plan 0035)
- `classifyBytes`/`decodeForView` decode at `jpegOpenDen` (coarsest scale
  still >= `maxGfxPixels`), from the file alone since caps arrive after the
  first frame. Streams decode at `jpegFitScale`, are `idStream`, and
  `imageRefineWant` never names them (can't re-read).
- `ImageDoc`: `idFull`/`idDen`/`idEpoch`, `idBaseDen` (opening scale from
  `dcDen`, never recomputed). `mkImageDoc` takes the epoch; Revert/re-open
  draws a new one.
- **All geometry is full-resolution**: `imageDims` = `idFull`, so crop/fit/
  zoom/`gfxFit` code is unchanged.
- **`pictureSample` is the only way into decoded pixels** (`renderPicture`,
  `placeGfxIO`); never sample `idImage` with a crop. It maps edges by scale
  (`[i*den, (i+1)*den)`), not by size ratio, which drifts.
- `imageNeedDen` (overlay payload on a pixel terminal even under a menu, else
  the cell box; within 1/16) ⇒ `imageRefineWant` ⇒ `App.imageUpkeep` runs
  `JImgDecode`: refuse if mtime != `iwMtime` (before and after the read; a
  same-size rewrite is otherwise invisible) or frame size changed.
- `imageRedecoded` installs only same path/epoch/full size at a finer scale,
  never into a fixed base (`annoBaseFixed`) and never while `edImageBusy`
  (a write or crop reports and was cut at the scale it began at;
  `imageRefineWant` names nothing meanwhile, so the driver cancels the job
  and asks again afterwards; a result already queued is dropped),
  replacing `idFrames`. Failure ⇒ `idDenStuck` + note, never retried. Never
  coarsens; <= `maxImageRefines` (2) per visit.
- **Parking**: `parkDoc` at every zipper push and `rebuildZipper` (journal
  recovery, session snapshots) `reduceImage` back to `idBaseDen`. Never park
  to a *recomputed* scale: a piped photo would park coarser and then try to
  re-read a pipe.
- `gkDen` in `GfxKey` re-places on decode change; coarse placement stays up
  meanwhile. Status shows `(1/4 scale)` only while under-resolved. `dcMtime`
  gives pictures the changed-on-disk marker and Revert.
- Check: `docs/plans/bench/pty_jpegview.py`. PDF JPEG XObjects still decode
  at full size (phase 2b).

## Editing images (`Cmedit.ImageEdit`, `Cmedit.ImageCrop`)
- **Gate**: `imageEditable` = a bitmap (`idVec` is `Nothing`: no SVG, no PDF
  page) on a pixel terminal (`edGfxCaps`, kitty or sixel) **whose cell size
  in pixels is known** (`edCellPx`: XTWINOPS or `ws_xpixel`). Cells are far
  too coarse to draw on, and without the cell size neither sixel's 1:1
  picture box nor kitty's draft layer (placed at pixel offsets) can be
  located, so elsewhere the mode does not exist: the Edit menu entry is
  pruned (`dropEditImage`), `e` explains why. **Copy Image (Ctrl+C) and Save
  As work on every terminal.** A picture shown in cells by `a` is put
  back in pixels by `e` ("Pixels or cells" above).
- **Model**: `idAnno :: AnnoDoc` lives in the `ImageDoc`, so it rides the
  zipper with the picture (no `captureDoc` field). Annotations are vector
  objects in **full-resolution source pixels** (`Pt`), only appended
  (commit) or popped (undo); the redo stack is a `Seq` through `pushHist`.
  Each has a session-unique id, and so does each crop's base (`adBaseId`,
  0 for the decoded file): `adSaved` (`savedKey` = base id and annotation
  ids at the last write) is the saved point (`annoDirty` drives
  `edModified`, and also counts a pending crop frame), `annoItemsKey` is the
  overlay's key, `adGen` bumps on every visible change (draft included).
  `maxAnnotations` / `maxTextChars` / `maxCropSnaps` bound it.
- **Pinning** (`annoPinned`: mode on, items, redo or crop snapshots, or
  `annoBaseFixed`): the decoded base must stay exactly as is. `parkImage` skips it,
  `imageAnim` is `Nothing` (a GIF is edited on its current frame and stands
  still; kitty's native/client animation is off), and `imageRefineWant` asks
  for `jpegFitScale` (the finest decode memory allows), not the view's need.
  **Once the base is fixed (`annoBaseFixed`: written this session, or
  cropped, sticky) the file is never re-read or refined** into it: the file
  no longer holds those pixels, or the base is no longer the file's.
- **Drawing goes through `Cmedit.Raster`** (`annoCmds`/`draftCmds` →
  `renderLayers`, banded, only over the annotations' device bounds) and
  `compositeBS` ("over", straight alpha). The same commands serve the
  overlay payload (display size, `cropView`), the cell picture
  (`renderPicture`) and a save (`flattenOnto`, full size). **`flattenOnto`
  is a `Left` when the rasteriser dropped anything**: an export is refused,
  never silently truncated.
- **Text and number badges** need a face (`annoNeedsFont`: a badge's digits
  are glyphs): `annoFontUpkeep` runs `JAnnoFont` once, the first time the
  mode shows (bold sans-serif via the SVG font provider, 10 s budget), into
  `edAnnoFont` (`FontUnknown`/`FontReady`/`FontMissing`). Both tools say so
  while it loads or when none exists, and place nothing; a write of such
  annotations without a face is refused.
- **Drafts are settled in one place** (`editSettle`: a message being typed
  is placed, a drag dropped) wherever the picture could be saved, closed or
  left: at the top of `runAction` (every menu, palette, shortcut and toolbar
  action, except Undo, which drops the message) and in `parkDoc` (every
  switch and open). So Save, Close, Exit and Save As's seed see the message,
  and no route loses it silently.
- **A drag owns the mouse** (`editDragging`, checked first in the hub's
  `dispatchKey`, then first in `handleImageEditMouse`): every report goes to it
  until the release, wherever the pointer is (toolbar row, explorer panel,
  bars), so a release over the toolbar ends the stroke without pressing the
  button under it and nothing opens or takes the focus mid-stroke. A left
  press while one is in progress means the release was lost: the stroke is
  committed where it was and the press is dispatched as usual; the wheel and
  other buttons wait. No `edMouseSelecting` is involved.
- **Pointer**: `pointerSrc` maps a report through `pictureBox` (which must
  track `gfxFit`: kitty stretches over whole cells, sixel is 1:1). With
  SGR-Pixels (`mePx`, see `render-terminal.md`; on only while the canvas
  takes the mouse, `editCanvasLive`) it is pixel-exact, otherwise the cell
  centre. New strokes are sized in *screen* pixels at the current
  zoom (`strokeScreenPx`), stored in source pixels. Wheel zooms, middle drag
  pans; **Ctrl (or Shift) constrains** a drag (`constrainEnd`), so Ctrl+drag
  does not pan in this mode (`panStarts`). The driver does not coalesce drags
  while editing, so a pen stroke keeps every point.
- **Overlay**: `GfxKey.gkAnno` re-places the picture when the committed
  annotations change (they are composited into the payload, which is then not
  shrunk to the decode size). **The drawing in progress never re-sends the
  picture on kitty**: `editDraftOverlay` uploads it as its own images
  (`draftImgId` 99970+, z=2, `kittyPlaceAt` at pixel offsets, clipped to the
  picture box), redrawn when `adGen` moves, deleted with the draft or by a
  delete-all. Sixel cannot layer: `gkDraft` re-sends with the draft burnt in,
  over a cached base (`adrBase`: picture + committed annotations, kept only
  while the mode shows; `editBaseUpkeep` lets it go as soon as it does not).
- **Toolbar**: `loToolRow` (one row under the menu bar, only while
  editing with room) pushes `loTextTop` down; `toolbarLayout`/`toolbarHit`
  are one pure layout for drawing and clicks (measured in cells), degrading
  from spelt-out names (fits 120 columns) to letters to fewer actions. It is
  painted across the whole row, like the menu bar (over the explorer panel,
  which starts at `loTextTop`, and the scroll-bar column); its items start at
  `loTextLeft`.
- **Writes are async, numbered, and hold input**: `imageOut` takes the next
  request number (`edImageReq`, carried as `imoReq`), sets `edImageBusy`
  (`ImageBusy`: the number and the status note; `update` swallows keys) and
  emits `EffImageOut`. `JImgExport` flattens + encodes (`ImageEncode`),
  **then writes, on the job** (`TextBuffer.saveBytes`: temp + rename,
  read-only refusal; or `Clipboard.copyImageToClipboard`), and posts
  `SMImageOut` with an `ImageWritten`. **Only the request input waits for is
  applied** (`imageOutCurrent`, checked by `imageOutDone`/`imageCopied`/
  `imageOutResult` themselves): the result of a cancelled request, already
  queued, can neither be reported nor end the wait of the next one.
- **Esc and the write meet at a gate** (`EditDrv.adrOut`, a `TVar` of the
  request and its `OutPhase`): Esc emits `EffImageOutCancel n` and input
  stays held; the job commits `OutEncoding → OutWriting` and the cancel
  `OutEncoding → OutCancelled` in one transaction each. A cancel that wins
  kills the job and answers `imageOutCancelled` (busy cleared, a waiting
  quit or close given up): **nothing was written**. One that loses answers
  `imageOutCancelLate` (the note says it is too late) and the write
  finishes and is reported as usual. Never report "Cancelled" for a file
  that was written, nor write one that was cancelled.
- **Save rules** (`imageSave`): the format is the *name's* (`saveFmtForPath`:
  PNG, JPEG). Ctrl+S on a PNG/JPEG source decoded at full scale asks first
  (`DKConfirmImageSave`, focus on Cancel, JPEG re-encode note); once written
  (`adWritten`) Ctrl+S just writes. Any other format, or a JPEG only decoded
  reduced, goes to Save As (`imageSaveAsFlow`, seeded
  `name-edited.ext`/`name-copy.ext`/`name.png`), whose target passes
  `pictureTarget` and the usual overwrite confirm; Save As retargets the
  document (`imoTarget` `ToFile _ _ True`). **Save All leaves pictures
  out** in its count, prompt and menu entry alike (`saveAllDocs`; it would
  otherwise promise files the driver skips); the quit and close prompts save
  them through `imageSave`.
- **A waiting quit or close never outlives its save**: they ride on
  `edQuitting`/`edPendingClose` like a text save, so every way `imageSave`
  ends without a write under way or a dialog that carries the save on gives
  them up (`abandonPending`: nothing to save, the full-size picture still
  being read, a refused name, a picture changed under the write); a failed
  write does through `setError`, a cancelled one through
  `imageOutCancelled`, an abandoned Replace/Save As/overwrite prompt through
  `cancelDialog`. Otherwise a later, unrelated save would quit or close.
- **Not journaled, not in sessions**: a crash loses unsaved edits; the
  quit/close prompts are the only guard.
- Check: `test/ImageEditSpec.hs`, `docs/plans/bench/pty_imageedit.py` (kitty,
  sixel and dumb harnesses; files read back with Pillow; `croprot` turns a
  frame by hand with SGR-Pixels and checks the cut's size and lean;
  `cropmem`, run by name, measures crop + undo on the Van Gogh JPEG).

### Crop and straighten
- **Session** (`adCrop :: Maybe CropDraft`, in the `AnnoDoc`, so it rides the
  zipper): `x` (`cropKey`, Paint's "cut out"; `c`, `r`, `o`, `p` are taken)
  starts a frame on the whole picture, **fresh**: a drag inside a fresh frame
  draws a new one (phone-editor style: `x`, `]`, Enter straightens). Once
  set, `hitHandle` picks a corner or edge (within `cropHandleTol` terminal
  pixels, the nearer edge for a frame thinner than that) or the inside
  (move); just outside a corner it turns the frame (below); a press
  outside on the picture draws a new frame; off the picture with no edge
  or corner in reach it does nothing. **"The picture" is the part on
  screen** (`cropPress` gets the zoom's crop, `imageCrop`): the margin
  beside a zoomed picture maps to source pixels off screen, so a press
  there takes only an edge (or a corner's turning band) within reach of
  the border shown, never the frame and never a new one. Arrows move it
  (Shift: 10).
  While a crop is set the key handler takes only crop keys; drawing keys
  say how to finish, Ctrl/Alt/F-keys go on as usual. **One pure decision,
  `cropGrab`, says what a press takes** (resize, turn, move, new frame or
  nothing); the press (`cropPressWith`) and the hover pointer
  (`pointerShapeAt`) both ask it, so the pointer never promises what the
  press will not do.
- **Turning by hand** (as in Photoshop and Lightroom): `hitTurn` is a band
  round the outside of each corner's resize handle, from `cropHandleTol`
  out to `cropTurnReach` (3.5 tolerances: 35 terminal pixels at 8×16, at
  least a cell and a half deep, so with cell reports some cell centre is
  in it), measured along the frame's turned axes and in terminal pixels
  through the scale like every tolerance. It is an L round the handle and
  does not run along the edges: beside an edge, off the frame, a press
  still draws a new frame. **The resize handles win**: the band starts
  where their reach ends, so the two never overlap. A corner's band
  counts only while the corner is within reach of the picture shown.
  A press there makes a `HTurn` drag: `turnDeci` sets the angle to the
  press's angle plus the sweep of `atan2` about **the effective frame's
  centre at the press** (`cgStart`, held for the whole drag, so the
  shrink-to-fit cannot make the pivot wobble), the short way across the
  ±180° seam, to the nearest 0.1°, clamped to ±45°; **Ctrl or Shift**
  (the mode's constrain modifiers) round it to whole degrees. Like the
  keys, it sets the angle of the frame the user set (`cgPrev`) and keeps
  `cdFresh`, so turning back grows the frame back; the fine grid shows
  (`cdRotating`), the crop bar and the status read the angle live, and the
  picture is never resampled until Apply (the frame is the draft layer).
  Within `cropTurnDead` (12 terminal pixels) of the pivot no angle is
  read; a turn pressed there counts from where the pointer leaves it. A
  turn is no edit (no undo step); Esc cancels the crop, mid-drag or after,
  as for any frame drag.
- **Alt turns from anywhere a press takes hold** (`cropGrab`'s @turnMod@):
  the fallback when no room shows outside the corners (a fresh frame on a
  picture that fills the view, or zoomed in past its corners). Alt already
  turned the frame with the wheel and did nothing else to a press here
  (Ctrl/Shift constrain, Ctrl does not pan in this mode), so Alt+drag was
  free; a window manager that takes Alt+drag (XFCE, Openbox) still leaves
  the band, the keys and the crop bar. Only the press needs Alt.
- **Pointer** (OSC 22): resize arrows by handle, `move` inside a set
  frame, `crosshair` for a new frame; the turning band (or anything with
  Alt) is `grab`, and the drag `grabbing`. CSS has no rotate cursor; the
  open hand ("take hold here and drag") is what Excalidraw's rotate handle
  uses, and Fabric/Konva's `crosshair` is taken here by "new frame". **A
  crop drag keeps its own shape until the release**, wherever the
  pointer goes (a turn sweeps over edges and the inside).
- **Geometry is pure and in source pixels** (`Cmedit.ImageCrop`, a hot
  module: the resampler is a per-pixel loop). A `Frame` is a centre, a size
  and an angle in **tenths of a degree** (`frDeci`, an `Int`: 0° is exact,
  ±`maxCropDeci` = 45°; positive turns clockwise on screen). The frame the
  user set (`cdFrame`) is kept; what is shown and cut is `cropEffective` =
  `fitFrame`, **shrunk about its centre** until its turned corners are
  inside the picture, so turning back restores it. Any mouse change takes
  the effective frame as the new one. Moving (`moveFrame`) clamps the
  centre by the turned extents; resizing (`resizeFrame`) moves edges along
  the frame's own axes, keeps a least size (8 terminal pixels, per axis
  and **never more than the frame already is**, so a drag that has not
  moved builds the frame it began from: a frame thinner than the least, on
  a 4000×20 strip or set zoomed in and dragged zoomed out, neither jumps
  nor locks), and bisects the step
  (`fitDelta`) so the frame stays inside; `newFrame` spans the drag along
  the turned axes. At 0° `snapFrame` puts the edges on whole pixels.
- **Drawn as the draft layer, never by resampling the picture**:
  `cropCmds` (shade outside as one even-odd fill, a thirds grid, or one
  every ~36 screen pixels while turning, the outline, L corners and edge
  bars) joins `draftCmds` in `draftLayerCmds`, so kitty shows it in the
  draft images (`hasDraftLayer` keeps them up) and sixel burns it into the
  re-sent payload over `adrBase`. Turning re-sends only that layer.
- **Apply is a keyed job** (`cropApply` → `EffCropImage CropReq` →
  `JImgCrop`): input waits (`edImageBusy`, numbered like a write), Esc
  cancels through the same `adrOut` gate (`EffImageOutCancel`). The job
  `flattenOnto`s the annotations (no copy when there are none) and
  `rotateCrop`s the frame out of the decoded base (both total: a `Left`
  for pixels that are not exactly `w × h × 4` from 0, non-finite geometry,
  or an output past `maxPixels`, since the loops read with `unsafeAt`).
  **0° with whole-pixel
  edges is a row copy (exact)**; otherwise premultiplied bilinear with
  clamped edges, in `parOrdered` row bands (≥ 256 K pixels). `cropDone`
  drops a result that is not the request waited for, or whose `idEpoch`
  moved, then installs the cut (`setImageBase`: dimensions, frames, zoom
  back to fit, caches dropped, a fresh epoch, which is in `GfxKey`
  (`gkEpoch`) so kitty and the sixel base cache re-place).
  **A reduced JPEG** is cut at decode scale (the job gets the frame / `den`;
  `idFull` becomes the frame's size, `den` stays), and only once nothing
  finer is coming (`refineComing`); otherwise Apply is refused with a note.
- **One history**: a crop pushes a `CropSnap` (the previous `BaseImg` —
  image, frames, decode scale — with the annotations it absorbed and its
  base id) and clears the annotations and redo. `editUndo` pops an
  annotation first, else a crop (its redo is `RCrop`, the cut picture).
  **At most `maxCropSnaps` = 3 pictures are held besides the one showing**
  (undo and redo crops together: undo and redo move a picture between the
  two stacks, a new crop clears the redo; each is a whole decoded picture,
  5 MB for the 1280×1014 Van Gogh); older crops drop off and Undo says so. The cut's base id is new,
  so the saved point sees a crop and its undo.
- **A pending frame is a change, applied before anything leaves**: Save,
  Save As, Copy and Done/E go through `cropFirst`, which applies a frame
  that would change the picture and carries the action on afterwards
  (`crThen` → hub `cropResult` → `runAction`); a no-op frame is dropped
  silently. Close/Exit ask through `edModified`. `editSettle` only ends a
  frame *drag*: a frame survives switching windows. Esc or Ctrl+Z with a
  frame up cancels it, staying in the mode; Ctrl+Y redoes nothing (a
  redone crop would change the picture under it), saying to finish the
  crop first when there is something to redo.
- **Toolbar**: Crop is the last tool; with a frame up `toolbarLayout` takes
  a `CropBar` (angle, cut size) and lays out the crop bar instead (label,
  ‹ angle ›, Reset, size; Apply and Cancel at the right; the label and
  Apply, the default, in the active style). The angle is
  padded to a fixed width so turning never shifts the bar. The spelt-out
  main bar is 119 cells with Crop (Size is " - 3 + ", Fill sits with the
  swatches).
- Measured (`cropmem`, dynamic `make` build, 120×40 kitty): the Van Gogh
  JPEG with the frame up peaks at ~75 MiB; a 3.1° crop (1199×950) then
  undo and redo raise the peak by 12-16 MiB (the cut, the old base kept for
  undo, the overlay payload); RSS stays there after the idle collection.
