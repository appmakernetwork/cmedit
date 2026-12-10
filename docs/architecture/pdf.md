# PDF: reading view, page view, page rendering

**Covers:** `src/Cmedit/Pdf*.hs`, `src/Cmedit/PageStrip.hs`, `src/Cmedit/PageGlyph.hs`, `src/Cmedit/Ccitt.hs`, `test/PageStripSpec.hs`, `docs/plans/bench/pty_pdf*.py`, `docs/plans/bench/pdfrendercheck.sh`

A PDF opens in a reflowed text reading view (`Cmedit.Pdf`, `edPdf`/`docPdf`)
with a page view mode (`edPageView`/`docPageView`, `PageView`) whose pages
`Cmedit.PdfRender` draws into a `Scene`.

## Loading
- Shaped like the **image** view, not RTF: binary, so no buffer, no Alt+T to
  source, nothing to Save.
- `Pdf.sniffPdf` (`%PDF-` anywhere in the first KiB) runs *before* the
  binary refusal in `classifyFileWith`, like `sniffImage`/`zipMagic`.
- `LoadOutcome` `OutPdf`; installers `pdfLoaded`/`pdfLoadedNew`/
  `addPdfDocument`. Already open: just switch (read-only).
- Background load at `imageAsyncBytes` (`asyncThresholdFor`): cost is
  content, not bytes.

## Extraction (reflow)
- **No xref table.** `scanObjects` sweeps for `N G obj`, resuming *after*
  each object so an `obj` in stream bytes is never a definition. Do not
  switch to walking `startxref`: broken/appended files are common. Later
  definition wins (= incremental update). `expandObjStms` then folds in
  `/ObjStm` contents, same rule. Trailer: keyword, else `/Type /XRef`, else
  any `/Catalog`.
- **Content stream is a small stack machine.** `runContent` implements only
  text and matrix operators; others clear operands (ignored, as in
  `Cmedit.Rtf`). Forms recurse, depth-capped. Inline images (`BI…ID…EI`)
  are skipped whole (not tokenisable).
- **Reading order lives in `assemblePage` only.** Columns from a vertical
  band in x-occupancy (runs >60% of page width excluded and placed by
  centre, else a title fills the gutter). Lines: y-clustering ±0.5 em.
  Spaces: run gap in ems. Paragraph join needs **both** ordinary leading
  **and** reaching the right margin (each covers the other's blind spot).
  Leading = **mode** of baseline steps, never median (headings drag it).
  Right margin = **high percentile** of line ends, never max (page numbers).
- **Fonts decide quality.** `/ToUnicode`, else encoding (WinAnsi/MacRoman +
  `/Differences`, Latin glyph names). Widths decide word breaks: built-in
  standard-14 metrics when no `/Widths`; Type3 `/FontMatrix` applied
  (`fiWScale`), else advances are 1000x off and spaces vanish.
  `expandLigatures` spells out U+FB01 etc. (no terminal font has them).
- Encrypted files are reported, not guessed at.
- Bounds (hostile input only): `maxPdfPages`, `maxPdfChars`,
  `maxStreamBytes`, `maxOpsPerPage`, `maxFormDepth` per stream/page;
  `maxPdfDecoded`, `maxPdfTokens` document-wide (`Fuel`, threaded through
  every page). Font, CMap and text-free-form caches stop repetition
  spending fuel.
- **Bar: `pdftotext` word-count parity on the corpus.** Hold it when
  retuning.

## Reflow view
- `layoutPdf` → `PdfLine`s cached by width in `pdCache`; `Render.drawPdf`
  → `expandLineCellsFrom`. No cursor, text-area mouse swallowed except
  wheel, `pdfDisabledActions` pruned + guarded, scrollbar in both
  `scrollBarInfo`/`scrollBarTo` (see CLAUDE.md).
- `refreshPdf` rides the `update` wrapper beside `refreshRtf`: the layout
  width has more sources than `relayout` sites (Settings scrollbar toggle).
- **Pages**: `pdCache` holds each page's first line; `[`/`]` turn.
  `MAGoToLine` means page (`gotoLine`, `openGoTo` → `mkGoToPage`,
  `relabelEntry`), since a laid-out row moves with width.
- **Selection**: `pdCaret`/`pdAnchor`, the RTF view's model (`rtf-pager.md`)
  over laid-out (line, char): press/drag/release, double/triple click,
  Shift+move, Ctrl+A, Ctrl+C → `pdfSelText`. Plain arrows scroll and keep
  the selection (Esc clears); a plain click leaves nothing; caret drawn only
  with an anchor (`computeCursor` stays `Nothing`); re-wrap drops it
  (`pdfRelayout`: indices address the old layout).
- **Find**: `pdfFindWith`, `pdfAllMatches` (`EditorFind`) search laid-out
  lines (a term broken across lines is not found). Hit becomes the
  selection, so Find then Ctrl+C composes. Next from the caret; Previous
  from the selection *start*, else Shift+F3 re-finds the current hit. Live
  highlight/count are the text view's (`liveMatchSpans`, `findCountMsg`).

## Page view (plan 0034 F2)
- **A mode of the PDF view, not an image document.** Document stays `edPdf`
  (pages, Go To, disabled lists, zipper place). Adds `pvPic`, a vector
  `ImageDoc` of the current page (`vdSeq` = its page).
- Picture paths (fit, crops, drag-zoom, cell raster, overlay,
  `gfxFitVector`) ask `activePicture`/`modPicture`/`activePicVec`, never
  `edImage`. `activeVec` stays SVG-only (callers guard an editable buffer).
- **Alt+T** (`MATogglePageView`) keeps the place. Into pages: the **first**
  page starting at the reflow top (`reflowPageAt`; `pdfCurrentPage` would
  skip a textless cover). Into reflow: that page's first line, within
  `pdfClamp`. **`pvPage` is authoritative**: leaving records `pvLeftAt`;
  re-entering with the window unmoved returns to `pvPage` (short docs cannot
  scroll late pages to the top).
- `pdf-view = auto|page|reflow`. Auto = pages only if the terminal draws
  pixels. Replies arrive after frame 1, so `pvAutoPending` remembers;
  `pdfCapsArrived` (driver, after every `setGfxCaps`) switches each such PDF
  (active or zipped) once, never after a manual choice (`pvManual`). Dumb
  terminal: half-block thumbnail, status points at Alt+T.
- Opening reads only `pdfSourcePages` and one crop box.
- Keys (`handlePdfPageKey`): PgDn/PgUp/Space/`[`/`]`/Home/End/Ctrl+G turn;
  at fit arrows/wheel turn; Ctrl+wheel, `+`/`-` zoom; drag zooms; zoomed,
  wheel zooms at pointer, arrows pan 1/10; `0`/Esc/click = fit. Find/Next/
  Prev switch to reflow on the same page. Copy/Select All = select tool.
  Workspace hits land via `applyPendingDoc`.
- Scrollbar measures pages (a track's rows per page). Status `Page 3/12 ·
  100%`. Wheel turns ≤1 page per 120 ms (`App.wheelTurnsPage`; driver has
  the clock).

## Scenes, jobs, prefetch, cache
- Jobs keyed (path, epoch, page). `pdfPageWant` names the current page when
  `pvPic` holds another. `App.pdfPageUpkeep` (in `vectorUpkeep`, every
  frame) runs `JPageRender`: `PdfRender.pageFontNeeds`, `fontFor` per need,
  `renderPage` under `RenderEnv`, scene forced on the job. `SMPageParsed` →
  `pdfPageParsed` installs only for the asking opening+page; a neighbour is
  cached, else dropped.
- **Prefetch** (`pdfPrefetchWant`, `JPagePrefetch`) once the current page
  is settled (scene, cells, no job, overlay): next, then previous; plus the
  next page's overlay at exactly the turn's key (`pdfNextPageFit` from the
  cached scene, no simulated turn; `JVecGfxPrefetch`; `vdrGfx` holds 3). A
  prefetch turned to is promoted, not restarted. **Cancelled whenever the
  current page has pending work**; few capabilities (`min 4 (cores-1)`).
- `pdfTurnTo` swaps pages in/out of `pvScenes`. `trimPageCache` keeps
  current ±1 **by memory (`szBytes`), never drawing cost (`szCost`)**: photo
  pages are cheap to draw, huge to hold. `pageKeepBytes` (160 MB) for
  neighbours, current always kept, next before previous; no partial keep.
- **Prefetch must agree with the cache or it loops**: `pvNoFit` (could not
  keep; cleared on a turn) and `pvFailed` (whole opening; shown as the
  page's error in the page area) are skipped by `pdfPrefetchWant`.
- `captureDoc` drops page scenes (`dropPageScenes`).
- Vector jobs run under `App.guardJob` (overflow posts a failure, not a
  stuck marker); a marker is written only once its job starts.
- Previous placement stays up only while the next render is genuinely
  pending (`VecView.keepPreviousPlacement`).
- `rsNotes` reach the status via `VecView.rasterNoteList` ("truncated"
  said once).

## Fit width (`pvFit`, W, `pdf-fit`; `Cmedit.PageStrip`)
- Pages column-wide, one-row gaps, pixel scroll. `activePicture` is
  `Nothing`, so single-picture paths (`vecGfxTarget`, `wantGfx`, …) are off
  and `pvPic` idles; scenes in `pvScenes` (`stripTrimScenes`: on-screen
  always, neighbours within `pageKeepBytes`).
- **Position is an anchor** (`pvAnchor`, `pvOff` in page-width units):
  walk one screen from it, O(screen) at any page count; resize/zoom keep
  the place. `pvPage` derived (most visible) by `stripSync`, run by
  `refreshPdf` after every key.
- **One geometry** (`stripGeomOf`: device pixels or half-block sub-pixels)
  shared by cells and overlay.
- **Pages drawn once in 256-px bands** (`TileKey`: scene, scale, h-tile,
  band; `pvTiles`), since re-rasterising per scroll step costs 80–600 ms.
  Wide columns use fixed 1024-px tiles. `pdfTileWants` orders on-screen,
  below, above; ≤3 `JStripTile` slots; bands leaving the window cancelled;
  a band is kept exactly while the view would ask for its key.
- Kitty + known cell size: each band uploaded once (ids from 100000), then
  only placed (`stripOverlay`, `StripOut` diffs; menus only remove
  placements). Else one composite (`composeView`) on identity change; sixel
  gaps are opaque desk colour (transparent sixel keeps the old frame).
  Pending bands show paper. Scrollbar: pages equal, meets the bottom at
  `maxAnchor`.

## Select tool, pointer, pan
- Select tool (`pvDrag`, S, `pdf-drag`) works in both layouts.
  `Pdf.pdfPageGlyphs` (`Cmedit.PageGlyph` boxes) on its own job
  (`JPdfGlyphs`, `pdfGlyphWant`, after the parse, so turns never wait);
  `pvGlyphs` holds ±4 pages, dropped with scenes. `pdfBoxPages`
  (`rectToPages` / inverse `viewFit`) → `boxSelection` (per-page boxes,
  highlights, text; re-selects when glyphs arrive). Ctrl+C/Ctrl+A =
  `pdfCopyBox`/`pdfSelectPage`.
- `pointerShapeFor`: crosshair = zoom, `text` = select tool.
- If `picturePannable` (zoomed or fit width), Ctrl+drag or middle drag
  pans (`panStarts`/`edPanDrag`, swallows the mouse; a buttonless motion
  ends a missed release); `grab`/`grabbing` via `pointerShapeAt`. Never
  Shift (terminals own Shift+drag).
- Driver re-asks the shape after every event at `drvPointer`, so S
  re-shapes in place.

## Page rendering (`Cmedit.PdfRender`)
- Over `PdfRenderFont`/`PdfRenderShade`, `PdfObj`, `PdfImage`, `PdfFunc`,
  `Ccitt`. `renderPage :: RenderEnv -> PdfFile -> Fuel -> Dict -> (Scene,
  Fuel)`, pure. **Bar: `pdftoppm`** (`docs/plans/bench/pdfrendercheck.sh`).
- **Fonts are a pre-pass**: `pageFontNeeds` lists non-embedded/unparseable
  fonts as `FontRequest`s (descriptor flags); driver answers via
  `FontProvider.fontFor`; `reFonts` is the pure lookup.
- **Positioning is PDF's arithmetic exactly**, widths from the font dict,
  never the program; substitutes are stretched to them (clamp ¼–4×). Codes
  reach a substitute by glyph name, then Unicode (AGL, `ToUnicode`,
  Latin-1).
- **First command is the paper** (opaque white, crop box, `/Rotate`,
  `Rect 0 0 w h`). **Blend against what the page drew, not the paper**
  (poppler/Ghostscript/cairo agree): one isolated group over the paper,
  none if blends equal their white result (`noteBlend`).
- **Sub-streams built once, shared via `CTransform`**: forms per object +
  inherited state, Type 3 procs per font/code/state, tiling cells,
  soft-mask groups. Clips are a chain of ids so neighbours share one
  `CClip`; per-object alpha is a one-leaf `CGroup` (no layer).
- Shadings: functions sampled to stops (linear runs simplified);
  function-of-two shadings → sampled image; meshes → (ramp-)Gouraud
  triangles sized in shading space.
- Annotations from appearance streams fitted to `/Rect` (§12.5.5);
  `generatedAppearance` for kinds poppler draws without one (link border,
  square/circle, markup, line, ink). Default-off optional content skipped.
- **Say what is not decoded**: JPEG 2000/JBIG2 → labelled grey
  placeholders in `scNotes`; unbundlable CJK CMap → UCS-2 or two-byte
  Identity (noted).
- **Fuel is per page in the page view**: `App.startPageParse` gives each
  parse (pre-pass + render) a fresh `PdfObj.fuelDefault` (256 MB, 64M
  tokens), because paging and prefetch would drain a shared budget and a
  killed job cannot return fuel. `Pdf.parsePdf` is the one document-wide
  spend.
- Also `maxPageCmds`/`maxPageGlyphs`, `maxNest` + cycle guard (forms,
  patterns, Type 3, masks), `maxGsDepth`. Early stop keeps what was drawn
  and says why.
- Images: `Cmedit.PdfImage` (CCITT in `Cmedit.Ccitt`, CMYK JPEG via
  `Image.decodeJPEG`), built with `-fno-omit-yields`: its per-pixel loops
  allocate nothing, and a 12 MP scan otherwise held every thread at the
  next GC for 100+ ms (keys behind a folder-view thumbnail, plan 0049
  §4a); `Raster.prescaleRGBA`/`prescaleMask` (the page-cap reduction,
  in `Cmedit.RasterPrescale`) reach a safe point (an allocation, not a
  `yield`) once per source row for the same reason; folder-view.md says
  why never a `yield`. The folder view's
  thumbnails and Quick Look render page k through `Cmedit.Preview`
  (`pdfPageScene`: the same `PdfObj`/`PdfRender` path and font provider).
  Functions: `Cmedit.PdfFunc` (types 0/2/3, bounded
  PostScript).

## Checks
- `docs/plans/bench/pty_pdf.py`: placements, paging, zoom, modes; a
  non-embedded Helvetica page has text pixels, a blank page none.
- `docs/plans/bench/pty_pdfbench.py`: real-file timings.
- `test/PageStripSpec.hs`, `docs/plans/bench/pty_pdfstrip.py`: fit width.
