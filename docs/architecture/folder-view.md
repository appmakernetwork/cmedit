# Folder view (icons, thumbnails, breadcrumbs, search)

**Covers:** `src/Cmedit/DirView.hs`, `src/Cmedit/DirOverlay.hs`, `src/Cmedit/Icons.hs`, `src/Cmedit/Thumb.hs`, `test/DirViewSpec.hs`, `test/IconsSpec.hs`, `test/ThumbSpec.hs`, `docs/plans/bench/pty_folderview.py`

A folder shown in the text area as a document: a header bar (breadcrumbs,
search field, zoom buttons), a counts line, and a grid of tiles, each an
icon or a thumbnail over the file's name. Plan 0047. Pixel terminals only
(kitty graphics or sixel); the explorer panel is untouched and independent.

## Model (`Cmedit.DirView`, pure, cold)
- `DirView` is per document (`edDirView`/`docDirView`, through
  `captureDoc`/`restoreDoc`, cleared by `clearViews`). The document has **no
  path** (`edPath = Nothing`) and an empty read-only buffer
  (`installFolderView` over `blankReadOnly`): nothing can save it, the
  freshness poll and the journal pass it by. `isPristine` is false for it,
  so opening a file pushes it into the zipper instead of replacing it.
  Its name is `activeDocName`/`docName` (`src/`), used by the title, the
  status bar and the Window menu.
- `dvEntries` holds the whole listing (parent tile first, folders before
  files, case-folded), hidden files included; `dvShown` filters them, or
  is the search's hits. Listings land via `dirLoaded`, which drops one for
  another folder and keeps the selection by path (a refresh) or on
  `dvKeep` (the folder we came up from). At most `maxDirEntries`.
- **All geometry is here** (`gridFor`, `tileRect`, `iconRect`, `tileAt`,
  `visibleTiles`, `headerGeom`, `crumbsFor`), used by the renderer, the
  hub's mouse handling and the driver's overlay alike, so a click and a
  picture can never disagree. Only whole tile rows show; scrolling is by
  tile row (`dvTop`). Tiles stretch to share the width. The picture box is
  the zoom step's pixels (`zoomSizes`) rounded up to cells at
  `edCellPx` (8x16 assumed when unknown).
- Breadcrumbs show home as `~` and collapse the middle into a `…` crumb
  that goes to the deepest folder it hides.

## Hub
- `handleDirViewKey` is the `FEdit` handler (before the image view's).
  Arrows/PgUp/PgDn/Home/End move the selection; a click selects; Enter or
  a double click on the selected tile (`meClicks` >= 2, counted by the
  driver on the same cell) activates (a
  folder or the parent tile moves the view, `dirViewGo`; a file is
  `EffOpen`, the folder view stays behind it); Backspace/Alt+Up go up;
  letters are type-ahead; `.` hidden; `+`/`-`/Ctrl+wheel zoom; F5
  refresh; `/` or Ctrl+F the search. Only Ctrl/Alt/F-keys fall through to
  `handleEditKey`; everything else is swallowed.
- Read-only twice: `dirViewDisabledActions` is pruned from the menus and
  refused in `runActionCore`. Find and Copy are reinterpreted there
  (`dirFindCopy`): the search field, the selected path.
- Scroll bar twice: `scrollBarInfo` (tile rows scaled to the track) and
  `scrollBarTo`. `computeCursor` is the search field's caret or `Nothing`.
- Status bar: `EditorEdit.dirViewStatus` replaces Ln/Col, encoding and
  line ending (none apply) with the selected tile's kind and size, its
  position and FOLDER/SEARCH; no clickable zones.
- Labels: `Render.splitLabel` breaks a long name over two rows at a word
  boundary in the first row's second half (after a space, `-` or `_`,
  before a `.`), else at the cell limit; the second row keeps the end of
  the name behind an ellipsis so the extension shows.
- Multi-select: `dvMarks :: Set FilePath` and `dvAnchor :: Maybe Int`
  (range anchor, strictly clamped via `clampAnchor`). Two invariants hold
  across every update (`dirLoaded`, `dvToggleHidden`, `dvSearchFiles`,
  `dvSearchPrune`, `dvToggleMark`, `dvSelectRange`, `dvSelectAll`; opening
  or closing search and navigating to another folder clear marks):
  1. `dvMarks` is always a subset of the non-parent paths in `dvShown`
     (so marks in search mode survive top-level refreshes, hits pushed past
     the 256-result cap drop, and `dvMarkCount = S.size . dvMarks` is O(1)).
  2. Single-mark collapse: whenever an operation leaves at most one mark,
     `dvMarks` is cleared, `dvAnchor` is reset, and if one mark remained
     `dvSel` moves to it — so `dvMarks` is either empty or holds `>= 2`
     entries and never disagrees with `dvSel`.
  Gestures: Ctrl+click (`dvToggleMark`, seeding from the prior single
  selection if non-parent; Ctrl+clicking `..` while marks exist is a
  no-op), Shift+click / Shift+arrows / Shift+PgUp/PgDn / Shift+Home/End
  (`dvSelectRange`, excluding `..`), Ctrl+A (`dvSelectAll`, excluding `..`,
  intercepted in both `handleDirViewKey` and `runActionCore` → `dirFindCopy`
  so `MASelectAll` never reaches the hidden buffer), Esc clears marks first
  before closing search or clearing status, plain click clears marks and
  selects one tile. `dvTileSelected` highlights every marked tile (or
  `dvSel` when unmarked) in both `Render` (`thSelection`) and `DirOverlay`
  (`LabelSpec`). `dirViewStatus` shows `"N selected"` when `N > 1`. With
  `>= 2` marks, single-item actions (F2 Rename, Duplicate) are refused.
- Multi-open: opening `>= 2` marked items opens the marked files (skipping
  folders) up to `maxDirMultiOpen` (20); above 20 it refuses with a status
  message stating the count and limit. Within the cap it emits
  `EffOpenMany [FilePath]`, which the driver drains sequentially via
  `drvOpenQueue` (starting the next file only when the previous sync or
  async `JLoad` settles, so no file is cancelled). Pressing `Esc` while
  loading emits `EffCancelOpenQueue` to stop remaining queued opens.
- Context menu & delete: `openDirCtxMenu` sets `edOpsFromDir` (and
  `edDirCtxTile`: tile or empty grid). Right-clicking a marked tile keeps
  the marked set; right-clicking an unmarked tile clears marks and selects
  that tile. With `>= 2` tiles marked, `dirCtxEntries` offers only
  multi-entry actions: Open, Delete…, and newline-separated Copy Path /
  Copy Relative Path (Rename and Duplicate are hidden; the graphical
  `MenuSpec` derives from `dirCtxEntries`). `runCtxAction` hands such a
  menu to `runDirCtxAction`. `opsDeletePrompt` snapshots the exact target
  paths in `edDeleteTargets` (cleared on close/cancel) so `DKConfirmDelete`
  never recomputes targets on confirm; when folders are included, the
  prompt explicitly states they will be deleted with everything in them
  (e.g. `"Delete 5 items, including 2 folders and everything in them?"`).
  Both `EffDeletePath` and `EffDeletePaths` share `deleteOnePath` /
  `deletePaths`: symlinks (to files, to directories, or broken) are checked
  via `trySync . pathIsSymbolicLink` and unlinked with `removeFile` without
  following or recursing; already-missing snapshot paths are skipped and
  reported; one failure never stops the rest (`"Deleted N of M; could not
  delete X: reason"` via `setError`); unique parent directories are
  refreshed once via a `Set`; and deleted/missing paths are pruned from
  active search results (`pruneDirSearchPaths`). The file prompts are
  shared with the explorer and act on `opsSelected`/`opsDeleteTargets`/
  `explorerTargetDir`, which read `edOpsFromDir`; the explorer's own
  prompts clear it (`explorerNewPrompt` etc.). `backToExplorer` returns
  focus to the folder view when it raised them. The driver's file ops
  re-list a folder view showing the folder (`refreshExplorerDir`) and
  select the result (`selectInDirView`).
- Search: `dirSearchOpen` starts the **Ctrl+P walk** (`EffQuickOpen`) at the
  folder with the next `edQuickGen`; `quickOpenSeed`/`quickFilesFound`/
  `quickDone` route results by generation to the picker or the active
  folder view. The hits are `QuickOpen`'s ranked matches (same matcher,
  same caps), drawn as tiles with the relative folder as the second label
  line. Esc closes; Down/Tab move the keys to the hits.

## Opening
- `cmedit DIR`: the explorer opens as before; with `folder-view` on, the
  folder waits in `edDirPending` because the capability replies are not in.
  At the DA1 reply (`applyReplyIO`, the fence) `dirPendingResolved` opens it
  (as the active document with no files; as the first document behind the
  files otherwise) or drops it.
- File ▸ Open Folder (`EffExplorerOpen`) opens it straight away when
  `folderViewAllowed`. The explorer's context menu offers Open in Folder
  View on a folder; View ▸ Folder View opens the workspace folder or the
  active file's folder. A folder already showing is switched to.
- Moving the view with the explorer open asks for `EffDirViewList p True`:
  the driver bumps a per-path generation counter (`drvDirListGen`, also
  bumped by `refreshExplorerDir` and `pollFs`), snapshots the explorer's
  current selection, and lists asynchronously (`JDirList` → `SMDirListed`,
  using `trySync` in `dirMtimeHiRes`/`listEntries` so a killed job never
  posts an empty listing). Stale generations are dropped, and the reveal
  (`revealInExplorerPath True`) runs only if the folder view still shows
  that folder and the explorer's selection has not moved since the request.
  Switching back to a folder-view document whose listing was cancelled
  (`dvLoaded == False`) re-emits `EffDirViewList` via `ensureDirViewLoaded`.
- Bidirectional explorer sync (no ping-pong, no focus steal):
  - **Folder view → explorer** (`syncExplorerToDir`): moving selection by
    click, arrows/Shift+arrows/PgUp/PgDn/Home/End, type-ahead, or stepping
    into search results updates the explorer to the focused tile (or hit's
    real path in search results). Containment and ancestor walks use the
    cross-platform `Browser.isUnderDir` (`addTrailingPathSeparator`) and
    `Browser.ancestorDirs`. When all ancestor dirs under the explorer root
    are already loaded, it expands and selects purely; otherwise it emits
    `EffExplorerReveal` (`revealInExplorerPath False`, reusing `revealPath`
    without expanding the target itself; synchronous, bounded by listing
    only missing ancestors with each listing capped by `maxDirEntries`).
    Multi-select uses the focused tile only.
  - **Explorer → folder view** (`syncDirToExplorer`): moving selection in
    the explorer (arrows, PgUp/PgDn, Home/End, type-ahead, Left-to-parent,
    wheel, click, right-click) drives the **active** document's folder view
    only (no-op if no folder view is visible). Same-folder entries (and
    folder rows in their parent; folder rows are selected, never entered)
    update `dvSel` and scroll into view purely. Entries in another folder
    call `dvGo parent (Just p)` and emit `EffDirViewList parent False`;
    rapid moves within an already-loading folder update `dvKeep` without
    emitting another listing effect, and `JDirList` cancels any superseded
    listing.

## Pixels (`Cmedit.DirOverlay`, driver state)
- `dirOverlayActive` (EditorState, equal to `dirPixelsReady`) mirrors the
  driver: pixels, no whole-grid modal overlay (dialogs, Open browser, Quick
  Open, definition picker, workspace search, or loading modal), and on
  sixel a known cell size. Cell-mode menus over the grid — the explorer's,
  terminal panel's, and text context menus, a cell-fallback folder-view
  context menu, and open menu-bar dropdowns (`FMenu && msOpen`) — keep
  `dirOverlayActive` on and use **per-tile partial occlusion**:
  `dirOccluders` computes the clipped cell rects of any active cell-mode
  context menu (`ctxMenuGeom`) and open dropdown (`dropdownGeom`), and the
  single shared predicate `dirTilePixels` (`dirOverlayActive ed && not (any
  (rectsOverlap tileBox) (dirOccluders ed))`) is used by both `Render` and
  `DirOverlay`. Unoccluded tiles stay pixel pictures (blank icon boxes and
  pixel labels when `dirPixelLabel` holds); intersecting tiles fall back to
  cell glyphs plus terminal text labels in `Render` and are omitted by
  `DirOverlay` (kitty deletes only those tiles' icon/label placements while
  keeping uploads; sixel omits them, returning their old rects as damage,
  and re-sends them when uncovered). When a context menu opened from the
  folder view itself (`edOpsFromDir`) is open and `dirPixelCtxMenu` holds
  (pixels ready, `edFocus /= FMenu`, `folder-font = fine`, Fine covers
  every label/hint, and the clipped pixel box fits within `maxMenuPixels`),
  it is not an occluder: tiles and labels stay pictures and the context
  menu itself is drawn as a picture at `z = 1` (or after sixel tiles).
- kitty: each distinct picture (an icon per kind and box size, a thumbnail
  per file and box) is uploaded once under an id in `dirFirstId..`, then
  placed per tile with `kittyPlaceCells` (placement id = slot, scaled to
  the cell box with `c`/`r`, so an unknown cell size still fits). Scrolling
  and selection only move placements. Covered: placements are deleted,
  uploads kept. At most `maxKittyResident` uploads; least recently placed
  freed. A wipe (delete-all from the single-picture overlay, a full redraw)
  forgets everything.
- sixel: a tile is re-sent when its picture, slot position or highlight
  changes (the highlight repaints its cells, which erases sixel pixels), and
  its old and new boxes are returned as **damage** so `renderNow` repaints
  them blank first. Covered: forgotten, so uncovering re-sends all.
- Thumbnails are lazy: a tile shows its kind's icon at once and swaps to
  the thumbnail when that one job lands (each `SMDirThumb` repaints).
  `dirUpkeep` (from `renderNow`) runs up to `stripSlots` jobs
  (`JDirThumb slot`) for the visible tiles then the next screenful, cancels
  those scrolled away, and posts `SMDirThumb (path, size, boxW, boxH)`
  (padded to the box by `padCentre`, or `Nothing` for "keep the icon").
  WebP, JPEG XL and GIF (no reduced decode, ~1 s and a full picture's
  memory when large) take one slot at a time (`App.heavyThumb`).
  `ddThumbs` holds results, failures included, within `maxThumbCacheBytes`.
  A file whose size changed gets a new key; one rewritten at the same size
  keeps its old thumbnail until the session ends (accepted).
- Labels in CMeDit Fine (`folder-font = fine`, the default): while
  `dirOverlayActive` holds and Fine covers every character of a name (and
  of its folder in search results; `Render.dirPixelLabel`), the cell label
  is left blank and the driver places a picture of the label set in hinted
  Fine (`FineFont.renderLabelCached`; type size `labelPpem` from the cell
  height, 1 cell row tall for single-line names and 2 rows when wrapped).
  Lines are split and ellipsised by the same rules as the cell labels
  (`DirView.labelLines`/`splitLabelBy`, measured in pixels by `labelWidth`,
  layout cached in `ddLayout`); folders are bold (a synthetic second pass).
  kitty gets a transparent picture over the tile's cells; sixel an opaque
  one on the terminal's background (`ddTermBg` from the OSC 11 reply and
  `tcPalette` from OSC 4 replies for ANSI 0..15, else the xterm palette
  fallback in `termRGB`). Labels are rendered on demand (kitty upload misses
  and sixel resends only, retaining no host-side label RGBA cache) from a
  bounded single-ppem glyph-mask cache (`ddFontCache :: IORef (Maybe
  FineCache)`, capped at `maxFineCacheGlyphs`, replaced on font-size change
  and cleared on wipe or leaving folder view; intermediate hinted `Path`
  lists are discarded immediately after rasterising the 4 quarter-pixel
  8-bit coverage masks). Placement ids are the slot plus `labelSlot0`.
  Names Fine cannot set stay terminal text.
- Graphical context menu (`dirPixelCtxGeom`, `dirPixelCtxMenu`,
  `DirOverlay.ctxMenuSpec`, `FineFont.renderMenu`): applies only to context
  menus opened from the folder view (`edOpsFromDir`, while `edFocus /=
  FMenu`); the explorer's, terminal panel's, and text context menus remain
  cell menus (partially occluding only the tiles they overlap via
  `dirOccluders`/`dirTilePixels`). Follows `folder-font`
  (`cfgFolderFont`, default `fine`); with `folder-font = terminal`, on
  non-pixel terminals, if Fine lacks a glyph, or if the clipped pixel box is
  empty or exceeds `maxMenuPixels`, `dirPixelCtxGeom` returns `Nothing`
  (shared by `dirPixelCtxMenu` and `ctxMenuSpec`) and the cell menu draws as
  before. Covers the exact `ctxMenuGeom` cell rectangle so hit-testing,
  keyboard navigation and `CtxMenu` stay unchanged (`Render` suppresses
  `drawCtxMenu` while `dirPixelCtxMenu` holds). Rendered in hinted Fine (`labelPpem`) on the `resolvedTheme` palette
  (resolved with the terminal's OSC 4 ANSI palette in `tcPalette` and OSC 11
  background in `ddTermBg`) with rounded corners, a subtle 1px border, soft
  shadow (`FeDropShadow`), rounded selection accent bar, right-aligned dimmer
  hints and hairline separators: `FineFont.renderMenuBackdrop` draws the
  hover-invariant card, shadow, separators, scroll arrows and border once via
  `renderScene` (cached by `MenuBackdropKey` in `ddMenuBackdrop`, cleared on
  close), and `FineFont.renderMenuOverCached` copies it and composites the
  active selection pill and glyph masks from `ddFontCache` (no redundant
  host-side menu bitmap LRU is kept alongside `ddMenuKitty`); `MenuSpec` is
  the pure
  `Eq`/`Ord` cache key.
  kitty uploads under `menuFirstId..menuLastId` (`2500000000..2600000000`,
  `maxMenuResident` LRU) and places with `kittyPlaceCellsZ` at `menuSlot`
  (`200000`) on layer `menuZ = 1` above tiles and text, deleting the
  placement on close without touching tile placements; sixel renders
  opaquely onto the panel ground (`ddTermBg`/`termRGB`), paints after tiles,
  re-paints whenever an underlying tile updates or any cell inside its box
  changed in the diff (`Render.rectChanged`), and returns previous tile and
  menu boxes as damage on close, move, or wipe (sixel has no delete-all).
- Freshness: `pollFs` re-lists every open folder view's folder whose mtime
  moved (`drvDirViewMtimes`, apart from the explorer's map).

## Icons (`Cmedit.Icons`) and thumbnails (`Cmedit.Thumb`)
- Icons are our own SVGs (64x64 viewBox, no `<text>`: lettering is paths),
  parsed once per kind and rasterised by `rasterVec` at the box size.
  `iconKindFor` classifies by name, then extension, case-insensitively.
- `Cmedit.Thumb` decodes at the smallest scale the format allows (see its
  header for per-format paths and measurements) and never upscales.
