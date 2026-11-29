# Image view, decoders and the pixel overlay

**Covers:** `src/Cmedit/Image.hs`, `src/Cmedit/Inflate.hs`, `src/Cmedit/Deflate.hs`, `src/Cmedit/Gfx.hs`, `docs/plans/bench/imgbench.sh`, `docs/plans/bench/jpegcheck.sh`, `docs/plans/bench/jpeg_ref.py`, `docs/plans/bench/ImageFuzz.hs`, `docs/plans/bench/Png*Kill.hs`, `docs/plans/bench/pty_png.py`, `docs/plans/bench/pty_jpegview.py`, `docs/plans/bench/inflatedyn_fuzz.sh`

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
  toggles `HalfBlock`/`Ascii`. `computeLayout` forces gutter 0.
- `idCache` keyed by `(cols,rows,mode,crop,cellPx)` + frame index;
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
- Holds when pixels are advertised (`edGfxCaps`, set in `applyReplyIO`) and
  the image is unobstructed. A menu/dialog drops it (cells return as true
  fallback). Explorer focus does not.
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
