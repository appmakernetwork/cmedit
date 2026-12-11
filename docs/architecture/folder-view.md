# Folder view (icons, thumbnails, breadcrumbs, search)

**Covers:** `src/Cmedit/DirView.hs`, `src/Cmedit/DirOverlay.hs`, `src/Cmedit/Icons.hs`, `src/Cmedit/Thumb.hs`, `test/DirViewSpec.hs`, `test/IconsSpec.hs`, `test/ThumbSpec.hs`, `src/Cmedit/FileOps.hs`, `src/Cmedit/FileCopy.hs`, `test/FileOpsSpec.hs`, `src/Cmedit/DirNav.hs`, `test/DirNavSpec.hs`, `docs/plans/bench/pty_folderview.py`; Quick Look and document thumbnails: `src/Cmedit/QuickLook.hs`, `src/Cmedit/Preview.hs`, `test/QuickLookSpec.hs`, `docs/plans/bench/pty_docthumbs_bench.py`, `docs/plans/bench/ThumbDocBench.hs`; file transfer: `src/Cmedit/FileXfer.hs`, `src/Cmedit/XferEngine.hs`, `test/FileXferSpec.hs`, `docs/plans/bench/pty_transfer.py`; naming in place and git badges: `src/Cmedit/InlineEdit.hs`, `src/Cmedit/GitStatus.hs`, `test/FolderPolishSpec.hs`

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
- `dvEntries` holds the whole listing (parent tile first, then the view's
  order: see "Sorting, details list and totals"), hidden files included;
  `dvShown` filters them, or is the search's hits. Listings land via `dirLoaded`, which drops one for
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
  that goes to the deepest folder it hides. Header, left to right
  (`headerGeom`): `[‹][›]` (`hdNavCol`, 6 cells, from 24 cells wide),
  the crumbs (`hdCrumbCol`), the search field, `[-][+]`. `crumbsFor`
  budgets each crumb's width *with* a following ` › ` so the separators,
  including a trailing one after the last crumb, always fit; `crumbSeps`
  places them and `headerHit` is the one column classifier (back,
  forward, crumb k, separator k, empty bar, search, zoom) for both the
  renderer and the hub.

## Hub
- `handleDirViewKey` is the `FEdit` handler (before the image view's).
  Arrows/PgUp/PgDn/Home/End move the selection; a click selects (a press
  on a tile is a pending drag, see "Moving files"); Enter or
  a double click on the selected tile (`meClicks` >= 2, counted by the
  driver on the same cell) activates (a
  folder or the parent tile moves the view, `dirViewGo`; a file is
  `EffOpen`, the folder view stays behind it); Backspace/Alt+Up go up;
  letters are type-ahead (shown in the counts line, see "Naming in place,
  git badges, type-ahead"); `.` hidden (unless a type-ahead is running,
  when `.`, `+`, `=`, `-` and Space are part of the name); `+`/`-`/Ctrl+wheel
  zoom; F5 refresh; F2 rename in place, Ins a new file, Ctrl+Shift+N a
  new folder (distinct from Ctrl+N only with the kitty keyboard protocol,
  so the context menu shows the shortcut only when `edKittyKeys`); `/` or Ctrl+F the search. Only Ctrl/Alt/F-keys fall through
  to `handleEditKey`; everything else is swallowed.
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
  3. `dvMarkTotals` (`MarkTotals`: count, folders, bytes, sized files) is
     the marks' sum, **maintained with them** (`withTotals` in
     `collapseMarks`/`normalizeMarks`; `dvSelectRange` and `dvSelectAll`
     sum the range they already cut out, `collapseMarksWith`; every
     `dvMarks = S.empty` site sets `noMarkTotals`), so the status bar reads
     it in O(1) per frame. A re-list recomputes it (sizes may have changed).
     `dirTotalsStatus` falls back to `withTotals` if the count disagrees
     (tests that set `dvMarks` directly).
  The range anchor is an index, but it follows its **path** across a
  re-sort (`dvResort`) and a re-list (`dirLoadedItems` looks the old
  anchor's path up in the new listing; gone → `Nothing`).
  Gestures: Ctrl+click (`dvToggleMark`, seeding from the prior single
  selection if non-parent; Ctrl+clicking `..` while marks exist is a
  no-op), Shift+click / Shift+arrows / Shift+PgUp/PgDn / Shift+Home/End
  (`dvSelectRange`, excluding `..`), Ctrl+A (`dvSelectAll`, excluding `..`,
  intercepted in both `handleDirViewKey` and `runActionCore` → `dirFindCopy`
  so `MASelectAll` never reaches the hidden buffer), Esc (after closing Quick Look) clears marks first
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
  via `trySync . pathIsSymbolicLink` and unlinked with `removeFileSafe`
  without following or recursing (folders go through `removeTreeSafe`;
  both are safe calls, see "No unsafe call that can block" below; the
  delete itself still runs in `perform`, so a huge file holds the event
  loop, though no other thread, until the kernel is done); already-missing snapshot paths are skipped and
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


## Sorting, details list and totals (plan 0050 §4b)
- **Listing data.** The driver lists a folder view with `App.listItemsE`:
  the same names, order and cap as `listEntriesE`, but one
  `Term.listStat` per entry (a `stat` following links on POSIX: folder,
  size, mtime; directory-package calls on Windows) and the entry's local
  UTC offset at its mtime (`getTimeZone`, so dates are right across
  daylight saving). `DV.ListItem` carries them; `dirLoadedItems` /
  `dirViewListed` take them with the local date the listing was read on
  (`dvToday`). `dirLoaded`/`dirViewLoaded` (triples, no dates) remain for
  tests and the explorer-shaped callers. `SMDirListed`, the freshness poll
  and `refreshExplorerDir` all use `listItemsE`; the poll also calls
  `dirViewsToday` so rows from before midnight turn from times into dates
  without a re-list. Search hits have no size or date (the walk keeps
  none).
- **Order.** Per view: `dvSortBy` (`FolderSort`: name, date, size, type),
  `dvSortDesc`, `dvDirsFirst`; new views take `folder-sort`,
  `folder-sort-descending`, `folder-folders-first` (`newDirViewFor`).
  `sortEntries`: folders-first split (kept in both directions), then the
  key (Type is the kind's label from `Icons.iconLabel`, case-folded, then
  the extension, so the column reads in groups: "Build file", "Image",
  "Log file"; an extension alone would scatter a kind), then `natCompare` on the case-folded name (ASCII digit runs by
  value, any length), then the exact name, so the order is total;
  descending flips all but the split. `..` always first. A truncated
  folder keeps its first `maxDirEntries` **by name** and only then sorts,
  so a re-sort never changes what is listed. `dvResort` (given the view
before the change, as the placeholder of a new item moves with the order)
keeps `dvSel`,
  the marks (paths) and the range anchor on their entries. Picking an
  order (`dvSortBy'`: menus, headers) starts it in its natural direction
  (`sortNaturalDesc`: dates and sizes descending), picking it again
  reverses; Alt+S (`MASortColumn` reinterpreted in `runActionCore`)
  cycles (`dvCycleSort`), Alt+Shift+S (`handleAlt 'S'` →
  `MAFolderSortReverse`) reverses. `Input.otherKey` maps kitty's
  Alt+Shift+letter to the capital, as legacy ESC S arrives; `handleAlt`
  and the search panel's `handleSearchKey` fold every other capital to
  its letter (Alt+Shift+Z is Alt+Z, Alt+Shift+F opens File, Alt+Shift+C
  toggles case), so only the folder view's Alt+Shift+S means something of
  its own. Search hits keep relevance order; the status says so and the
  hint bar drops `A+S Sort`.
- **Details list.** `dvLayout` (`FolderLayout`; `folder-layout`; Ctrl+1
  / Ctrl+2 in the grid and the search field, `MAFolderLayout` in View and
  the empty area's menu). **It is a `Grid`** (`gridFor`, `grDetails`):
  one column of one-row tiles as wide as the area, from the row under a
  column-header row (`detailsHeaderRow`), icon box 2×1 cells
  (`iconRect`, clamped inside a row narrower than three cells, where
  `iconFits` is false and `dirTilePixels` leaves the tile in cells). So `tileAt`, `visibleTiles`, `dvScrollInto`, `dvMove`
  (Up/Down by row, PgUp/PgDn by `grRows`), the scroll bar (both
  `scrollBarInfo` and `scrollBarTo` measure grid rows), drop targets,
  auto-scroll, explorer sync, nav-history `dvTop` and the overlay need no
  separate path. `dirSetLayout` keeps the first visible entry at the top
  (`dvTop × cols` re-divided). Columns: `detailCols`/`detailColsFor`
  (name flexible from cell 4, Size 9, Modified 10, Type 17, two cells
  apart; narrow rows drop Type, Modified, Size keeping the name ≥ 14;
  rows narrower than 6 cells have none; every column ends by
  `left + w - 1`; search: Name and Folder share the room, then Type), `detailColAt` (a
  column owns the gap cell either side: the header click), `colSort`,
  `detailCell` (the strings; a folder's size is blank: counting would
  read every subfolder), `fmtModified` (`HH:MM` for today, else
  `YYYY-MM-DD`; locale-neutral), `ellipsizeCells` (linear, cell-safe).
  `Render.drawDirDetails` draws header and rows (names bold for folders,
  other columns dim; selection, drop target and cut looks from
  `dirTileLook`), the icon cell glyph only where `dirTilePixels` is false.
  `DirOverlay` places the kind's icon at the 2×1 box; no thumbnails
  (`dirThumbWants` returns none, `PicThumb` is not used) and no Fine
  labels (`dirPixelLabel` is false in details). Zoom is the grid's:
  `dvZoomBy` does nothing in details, the `[-][+]` buttons draw dim and
  the hint bar drops `+`/`-`. Shift+F10 anchors on the row's name.
  The hint row puts `A+S Sort` and `^2 Details`/`^1 Grid` (and zoom) after
  `^A All`, before the clipboard keys, so a 120-cell row shows them beside
  `Space QuickLook`. **Ctrl+1 / Ctrl+2 only arrive under the kitty
  keyboard protocol** (legacy Ctrl+1 is `1`, Ctrl+2 NUL), so the `^1`/`^2`
  hints and the menus' "Ctrl+1"/"Ctrl+2" labels (`layoutKeyFor`) show only
  when `edKittyKeys` is set; View and the context menu switch anywhere. Quick Look over the list: see "Quick Look".
- **Status.** `dirViewStatus`: one entry → kind · size · `YYYY-MM-DD
  HH:MM`; marks → `dirTotalsStatus` ("N selected · bytes + K folders",
  folders counted not walked; "K folders selected"; hits: the count);
  `..` or nothing → `dirCountsStatus` (folders, files, the files' bytes;
  matches in search). The marked totals are kept (`dvMarkTotals`, above);
  the counts line walks `dvShown` per frame as before; no image dimensions
  or page counts (not cheaply known).
  The status bar uses `dirViewStatusFor`: the date is dropped when the
  message on the left (a copy's progress and "Esc to cancel", a finished
  download's new name, an error) would otherwise be cut, because
  `drawStatus` cuts the message, never the right-hand zone. The view's own
  "Folder <path>" note is the exception: it only repeats the breadcrumbs,
  so it is cut and the date stays.

## Navigation (plan 0050 §3; `Cmedit.DirNav`, pure, cold)
- **History.** A folder move is a `NavStop` with `nsDir = Just NavDir`
  (`ndDoc` the view's `docDocId`, the folder, the selected tile's path,
  `dvTop`). Every folder view gets its own doc id (`freshDocId`;
  `addFolderViewFirst` bumps `edNextDocId` too), so Back returns to the
  very view it left; if that view was closed, to another view of the
  folder; else a new one (`gotoDirStop`, `dirStopDoc`). A loaded view at
  the folder is restored in place; otherwise `dvGoRestore` re-lists it
  and `dirLoaded` applies the selection (`dvKeep`) and `dvKeepTop`.
  `pushNavHere` is the one push: a stop for the *same spot* (`sameSpot`:
  same doc, same folder) replaces the newest entry, so refreshes, F5,
  and moving the selection never add steps; `pushNavIfFar` always pushes
  from a folder view (no line-distance test applies). Pushes happen in
  `dirViewGo` (every user move: folder tiles, `..`, crumbs, Backspace,
  the path field, crumb lists, Follow Terminal) and in
  `openFolderView` (unless the document is pristine). **Explorer-sync
  moves do not push**: they mirror a selection (arrowing through the
  explorer would flood the trail) and go through `dvGo` directly. Opening
  a file from the view pushes the folder stop like any open, so Back from
  the file comes back. Search state is not part of a stop.
  `renamePaths` rewrites `ndFolder`/`ndSel` like file stops. The `[‹][›]`
  buttons and the `A+← Back` hint light only when a stop on the trail is
  reachable (`navCanBack`/`navCanFwd`, the same `navStopLive` test
  `navBack` skips by). Back/Forward that restore a view in place sync the
  explorer (`navSync` → `syncExplorerToDir`); a re-list reveals itself.
  **A folder gone meanwhile**: the driver's listing (`listEntriesE`)
  reports why (`SMDirListFailed`: "Folder no longer exists: …" or the
  read error) and `dirViewListFailed` shows it in the status bar; when
  Back/Forward just went there (`edNavVisit`, set by `markVisit`) the
  stop is skipped (`skipDeadStop`: on along the trail, or at its end
  back where the move started) and the dead folder is recorded on
  neither trail. Picking the folder showing in a crumb list, or opening
  the folder view already in front, moves nothing and records nothing.
- **Mouse buttons 8/9.** `Input.parseMouse` maps SGR 128/129 to
  `MBBack`/`MBForward` (a wheel or drag bit set means neither);
  `VtKeys` re-encodes them for a mouse-tracking child. In `dispatchKey`,
  after the hint bar: over the terminal panel they go to the panel; a
  release or drag does nothing; under a dialog, menu or picker they do
  nothing; otherwise press = `MANavBack`/`MANavFwd`, so they work in text
  as well as in the folder view.
- **Path field.** `dvPathField :: Maybe PathField` (an `SField` plus the
  completion state; cleared by `dvGo`). Opened by `MAGoToLine` (Ctrl+L
  or Ctrl+G; relabelled "Go to Folder…") or a click on `HitCrumbBar`;
  prefilled with `abbrevHome` (home as `~`, trailing separator).
  `pathFieldKey` takes every key first. **The clipboard keys belong to
  the field's text, never the folder's files** (the grid's Ctrl+X/C/V are
  file operations): Ctrl+V is `EffPaste`, which `applyPaste` puts into
  the field (one line, newlines dropped), Ctrl+C/X copy/cut the text,
  Ctrl+A does nothing; the search field (`dirSearchKey`) does the same
  with its query. F-keys keep their folder-view meanings in both fields
  (`dirFnKey`: F5, F2, Shift+F10; the path field closes first); other
  Ctrl/Alt keys close the path field and fall through. Tab (`pathFieldTab`) splits the text at the
  last separator (`splitTyped`), expands the folder part (`expandTyped`:
  `~`, `~/x`, absolute, relative to `dvPath`) and needs that folder's
  listing: cached in `pfList`/`pfListDir`, else `EffDirPeek` (job
  `JDirPeek`, latest wins, `edDirPeekGen`; `SMDirPeek` lands in
  `dirPeekLanded`, dropped unless the generation and folder match;
  `pfWant` remembers the Tab that was waiting and replays it; Enter's
  check, `WantGo`, is never overtaken by a listing, but any edit cancels
  it, so an answer for text no longer there is dropped). A listing that
  failed is never kept (the next Tab asks again and says why). The
  driver reads one name past `maxDirEntries` so a cut listing is said
  (Tab's note, a last inert row in a crumb list).
  `completeFold` (`completeIn`): exact-case prefix matches, else
  case-insensitive ones; when a Tab's matches were case-insensitive
  `pfFold` makes the next Tab match so too (completing `Ab` to `abc` must
  not narrow the list to the lower-case names); `..` completes to `../`;
  dot-names only when the fragment starts with `.` or hidden files show;
  a unique match completes (a folder gets `/`), several complete the
  common prefix (`commonPrefixCI`) and set `pfAmbig`; the next Tab
  (or Down) lists `pfCands` (at most `maxPathCands`, `pathCandRows`
  visible, `pathCandGeom`/`pathCandBox` shared by renderer and clicks).
  Editing closes the list. Enter (`pathFieldSubmit`) sends
  `EffDirResolve ForPathField` (job `JDirPeek`): the driver's
  `resolveTyped` canonicalises, then a readable, searchable folder goes
  there; a file goes to its folder and selects it (in place when it is
  the folder shown; hidden files turn on for a dot-file), never opens;
  a missing path or a permission error is `pfNote` + status and the
  field stays. Listings are capped at `maxDirEntries` and forced in the
  job. The candidate box is cell-drawn and an occluder (`dirOccluders`).
- **Crumb lists.** A separator click (`HitSep k`) or Alt+Down (the last
  crumb's) is `openCrumbDrop`: a `CtxMenu` with `cxDrop = Just
  CrumbDrop` anchored under the separator, a "Reading…" row and
  `EffDirPeek` for the crumb's folder; `fillCrumbDrop` puts in its
  subfolders (`CxGoFolder`; hidden ones per `dvShowHidden`, but the one
  on the path always), labels cut to 48 cells, the next folder on the
  path (`cdNext`, `childToward`) selected; errors and empty folders are
  an inert row. Being a context menu, it is drawn graphically by
  `FineFont.renderMenu` where pixels and Fine allow and occludes tiles
  through the same `dirOccluders` path; `ctxMenuGeom` caps it at
  `crumbDropRows` rows and it scrolls. Left/Right move to the
  neighbouring separator; letters are type-ahead (in every context
  menu now).
- **Terminal coupling.** Open Terminal Here (`CxTermHere`) on a folder
  tile starts a terminal in it, on the empty area in `dvPath`
  (`newTerminalIn`). Follow Terminal Folder (`MAFollowTerminal`, View
  menu, the empty area's menu, `folder-follow-terminal`, Settings row):
  `followTermOn` is the menus' session toggle `edFollowOn` if set, else
  the config. The toggle never touches `edConfig`, so a Settings save
  does not write it; applying the Settings row clears it.
  `termOutputAt` compares the active terminal's `(tmId, tmCwdHost,
  tmCwd, tmCwdOsc)` before and after the output; only a change of
  directory reported by OSC 7 in the same, active terminal calls
  `followTermCwd` (switching tabs does not move the view). **The host
  counts**: `VtCwd` carries OSC 7's host, and `DN.isLocalHost` accepts
  none, `localhost` or this machine's name (`edHostName`, from
  `Term.hostName`: uname's nodename, `COMPUTERNAME` on Windows; a short
  name matches its qualified form); an ssh session's directory is not
  followed even when the same path exists here, and the status says so.
  The path then goes through `EffDirResolve ForFollow` (job
  `JDirFollow`, generation `edFollowGen`) so one that has gone is
  ignored. **A followed move never lands under the user**: while
  `followHeld` (a context or bar menu, a dialog, Quick Open, a file drag
  or mouse selection, the path field, the search, marked tiles, a name
  being edited in place) it is
  kept in `edFollowPending` (newest wins; a later report of this folder,
  another host or a missing path clears it) and `update` lands it after
  the first key that ends the hold (`followPendingStep`); turning Follow
  off or leaving the folder view drops it. `followMove` pushes history
  like a move, except that **a follow from where the last follow landed
  (`edFollowAt`) replaces that step**, so a shell or any program
  printing OSC 7 over and over cannot evict the user's own Back trail.
  **One way only**: the view never
  drives the shell. Typing `cd` into a shell that may be running an
  editor, a pager or a half-typed command would corrupt whatever it is
  doing, and nothing in the protocol says the prompt is idle; with no
  move back there is also no ping-pong to break.

## Moving files (plan 0050: `Cmedit.FileOps` pure, `Cmedit.FileCopy` IO)
- **Clipboard.** `edFileClip :: Maybe FileClip` is global UI state (not in
  `Document`): paths plus `ClipCut`/`ClipCopy`. `setFileClip` (Ctrl+X/C,
  context menus, Edit > Cut/Copy relabelled "Cut Files"/"Copy Files" via
  `runActionCore` → `dirFindCopy`) also emits `EffCopy` with the paths one
  per line. Sources: `dvSelectionPaths` (marked set, else the selected
  non-parent tile) or `explorerSelPaths`. Ctrl+V / Paste / Edit > Paste
  Files: `pasteFileClip dest`. "Paste into Folder" on a folder tile, the
  `..` tile or an explorer folder row. Esc in the folder view runs a chain:
  close Quick Look, clear marks, close the search (the path field and a breadcrumb list
  take their own Esc first), stop a running move or copy
  (`fileOpStoppable`: running and not already stopping), stop a running
  transfer (plan 0051, `xferEscCancels`), call a cut off (`cancelCut`),
  clear the status. In the explorer Esc stops a run, then a transfer, then
  leaves the panel. See "Esc and quit with background work" below. Nowhere
  else does Esc touch a run (a document, a terminal, image edit keep their
  Esc); the hint bar shows `Esc Stop` only where Esc would stop it.
  `renamePaths` rewrites the
  clipboard (`clipRename`) and folder views (`dvRetarget`, both `edDirView`
  and `docDirView` snapshots) along with documents.
- **Flow.** `startFileOp mode paths dest fromClip` (hub: refuses while a run
  is active, `pruneNested`, `pasteRefusal`, `alreadyThere`) →
  `EffPlanFileOp` → driver `planFileOp` (canonical paths, refusal checked
  again, destination listed, sources stat'ed; synchronous, no file is
  touched) → `fileOpPlanned`: with `pendingClashes` the `DKFileClash`
  dialog asks one clash at a time (`clashChoices`, `clashMessage`,
  `resolveClash` with "do the same for the other N"); `edFilePlan` holds the
  plan meanwhile; Cancel touches nothing. `clContainsSource` is computed
  against every source of the batch, so Replace is never offered for an
  item in the way that holds anything else being moved or copied. When the
  item in the way is open in the editor (or holds open files) the hub adds
  `openDocsNote` to the message, saying whether it has unsaved changes. Then `fileOpBegin` →
  `EffRunFileOp gen plan` (a cut clipboard is cleared here, so a second
  Ctrl+V cannot repeat it). `finalSteps` turns resolutions into steps; own
  folder copies are `RKeepBoth` without a clash; batch duplicates get
  distinct `freeName`s and a Replace never targets a batch-assigned name.
- **Run.** `App.runFileOp` = one `JFileOp` job (`Cmedit.Jobs`); its cancel
  flag is `drvFileOpCancel` (gen, `IORef Bool`), set by `EffCancelFileOp`
  (the Esc chain above, the "Cancel Move or Copy" menu entry, the `Esc
  Stop` hint), with the job's end signal (`MVar ()`, filled in a `finally`).
  It posts
  `SMFileOpProgress gen` (first after `fileOpFirstSecs`, then every
  `fileOpProgressSecs`) and always `SMFileOpDone gen plan report`; stale
  generations are dropped. `fileOpSettled`: `renamePaths` for moved items,
  `pruneDirSearchPaths`, `refreshExplorerDir` for the destination, the
  source parents and folder views under moved folders,
  `selectPathsInDirView` (`dvSelectPaths`: one selected, several marked),
  the explorer selection when it has the keys or no folder view is open,
  then `fileOpFinished` (`opReportText`: success to the status; a failure
  is a `DKFileOpReport` box only while the folder view or the explorer has
  the keys and no dialog or menu is up, else the status line; closing the
  box returns via `backToExplorer`, `edOpsFromDir` recording which).
- **Replaced files' documents.** Before `renamePaths`, `replacedDocIds`
  records the documents at or under each destination a Replace deleted;
  after it, `settleReplacedDocs`: one with unsaved edits loses its path
  (an untitled document keeping the edits, so it cannot later write over
  the new file; the report says so); an unmodified one whose path a moved
  document now holds is closed (no two documents share a path); any other
  is left to the disk poll, which auto-reloads it like any file changed on
  disk.
- **Quitting.** `MAExit` goes through `workQuitGate` first: while a run
  is set it asks (`DKConfirmQuitFileOp`, Stop and Quit / Cancel; the one
  question also covers a running transfer, see "Esc and quit with
  background work"), then the terminals' gate and the unsaved-documents
  prompts as usual. The run is not stopped by the answer but by the exit:
  when the event loop ends (also on SIGTERM/SIGHUP) `signalFileOpStop`
  raises the cancel flag, and the driver's outer `finally` calls
  `App.stopFileOp`, which waits for the job's end signal, at most
  `fileOpStopWaitUs` (10 s). A Replace in flight thus puts the original
  back before the process ends; only a delete already under way (the aside
  after a finished Replace, a source after a cross-device move) can outlast
  the wait.
- **`FileCopy` invariants.** Never writes under a final name until the item
  is complete: files and whole folders are built under
  `.name.cmedit-part` and renamed into place with `renameNoReplace`
  (`Term.renameNoReplaceSafe`: Linux `renameat2(RENAME_NOREPLACE)`, macOS
  `renamex_np(RENAME_EXCL)`, Windows `MoveFileExW` without
  `MOVEFILE_REPLACE_EXISTING`, all atomic; where the file system lacks the
  flag (`EINVAL`/`ENOSYS`/`ENOTSUP`) an `lstat` then `rename`, which another
  program creating the name in between could still lose to). Working names come from
  `tempName`; one that would pass `maxTempNameBytes` (255, NAME_MAX) is a
  short `.cmedit-part-N` / `.cmedit-old-N` (`isPartName` knows both).
  - **Replace** (`withAside`) renames the existing item to
    `.name.cmedit-old` and deletes it only after the new one landed; any
    failure, cancel or kill puts it back. The rename aside and the `try` run
    under `mask`, the put-back under `uninterruptibleMask_`, so a kill in
    between cannot strand the original. If something is at the name when
    putting back (a kill right after the rename into place), the original
    stays aside and is reported.
  - **Strict copies.** `copyItem env prog report strict`: a Replace copy
    and a cross-device move are strict, so a folder copy with any failure
    inside is discarded before its rename into place (and a Replace's aside
    is put back; a move's source stays). A plain copy is not strict: the
    folder lands with what could be copied and the report names what could
    not.
  - **Modes.** A file's part gets `copyPermissions` from the source as soon
    as it is opened, before any byte (Windows: after, as its read-only
    attribute could refuse the writes); folders take theirs after their
    contents (a read-only one would refuse its own entries); mtimes after
    the contents. `copyPermissions` keeps group and other bits.
  - **Nothing left silently.** `onFail` removes a part (handler masked,
    uninterruptible); a part or aside that cannot be removed or put back
    goes to `envLeftover`, which `runSteps` collects into
    `OpReport.orLeftovers`; `opReportText` names each, turning even a
    success into an error message.
  - `copyDirContents` compares every subfolder's canonical, case-folded
    path with the part root (`caseKey`) and refuses to descend into the
    copy being made (a case-insensitive filesystem could otherwise defeat
    `pasteRefusal`'s comparison).
  - **No unsafe call that can block** (plan 0050, "the freeze"). GHC's
    Handles open regular files `O_NONBLOCK` and so read, write and close
    them with *unsafe* foreign calls, and `unix` (under `removeFile`,
    `removeDirectoryRecursive`, `renamePath`) unlinks, removes and renames
    with unsafe calls. An unsafe call keeps its capability, so the next GC
    sync waits for it with every other thread: a cancelled 4 GB copy froze
    the whole editor for 20-25 s while the kernel finished the part's
    unlink. `FileCopy` therefore does all of its I/O through
    `Cmedit.Term`'s safe calls: `RawFile` (`rawOpenRead`, `rawCreateNew`,
    `rawRead`, `rawWrite`, `rawClose`), `removeFileSafe`, `removeDirSafe`
    (`removeTreeSafe` walks a folder with them; an entry whose `lstat`
    fails for any reason but "gone" stops it with that error, not a later
    "not empty") and `renameNoReplaceSafe` (`defaultEnv`'s `envRename`; a
    Replace's set-aside and put-back too, so neither can replace what
    another program put at the name).
    Listings, `lstat`, `chmod` and `utimes` stay on `System.Directory`:
    they cost the same for any file size. `cbits/cmedit_term.c` is built
    with `_FILE_OFFSET_BITS=64`, so a 32-bit build opens files past 2 GB.
    On Windows the same calls take a path normalised by `GetFullPathNameW`
    before the `\\?\` long-path prefix is added (a prefixed path is
    literal: no relative parts, `/` or `..`); `\\.\` device paths are left
    alone, and `ERROR_INVALID_NAME`/`ERROR_DIRECTORY` map to
    `InvalidArgument`/`InappropriateType`.
  - **A part is never truncated.** `rawCreateNew` is `O_CREAT|O_EXCL` (a
    part is ours by construction: a name taken between `freePart` and the
    create is `PartTaken`, reported and left alone, never removed;
    `leafCopy` removes a part only once its `created` flag is set, masked
    with the create, so a failure before it, such as an unreadable source,
    removes nothing). GHC's
    WriteMode `ftruncate`s even a brand-new file, and ext4 marks a
    truncated file to be flushed on close (`auto_da_alloc`): the close then
    queued all of a part's dirty pages for writing and the unlink of a
    cancelled part had to wait for every one. That, not the unsafe call
    alone, was the length of the freeze. `rawOpenRead` opens
    `O_NONBLOCK|O_NOFOLLOW` and refuses anything but a regular file (a
    path swapped for a FIFO cannot block the open). A close error after a
    successful write fails the item (`withRaw`: a late write error).
  - Checks: `FileOpsSpec` `safeCallTests`; `pty_folderview.py slow_unlink`
    runs the editor under an `LD_PRELOAD` shim that makes unlink and rename
    of part files sleep 3 s and logs any `ftruncate` of one: the editor
    must answer keys at once, report "Cancelled" after the removal, exit
    once it is done, and never truncate a part. Reverting either fix fails
    it.
  A move is `envRename`; `isCrossDevice` (EXDEV / Windows "different disk
  drive") falls back to the strict copy then deletes the source. Symlinks
  are copied as links, non-regular files refused. Each item's failure is an
  `ItemOutcome`, never an exception (`trySync`); cancellation is a
  cooperative flag read between 1 MiB chunks. Portable: `System.Directory`
  plus `Term.statEntry`. `deleteOnePath` lives here too (App re-exports).
- **Drag.** `edFileDrag :: Maybe FileDrag`. A left press on a non-parent
  tile is `beginTileDrag` with the paths it would drag (the marked set if
  the tile is marked, else the tile) and the deferred click part
  (`PressSelect` on a marked tile, `PressToggle` for Ctrl+click; plain
  clicks select at the press). Deferred clicks name their tile by path
  (`dragEnd` looks it up in `dvShown`; gone after a re-list, the click does
  nothing), and `fdPress` is the pressed tile: a release on it is a click
  even if the press jittered a cell. `fileDragMouse` owns every mouse event while
  a press is pending: motion of ≥ 1 cell makes it active; `dropTargetAt`
  finds explorer folder rows, header crumbs (incl. `…`) and folder/parent
  tiles; `dragMotion` keeps a target only when `dropAllowed` (not a dragged
  item, not under one, not the folder they are in). The release runs
  `dragRelease` → `EndClick` (deferred click), `EndDrop` (→ `startFileOp`)
  or `EndCancel` (status says where drops work). Ctrl in the release (or
  latest motion) copies. Esc cancels; any other key, a fresh press, or
  buttonless motion (button released outside the terminal) ends the drag
  first, so it never reaches text selection. The wheel scrolls what is
  under the pointer during a drag: the explorer (`explorerScrollDrag`, its
  top only: moving its selection would move the folder view) or the grid. Auto-scroll: `dragScrolling` while the pointer is in the
  top band or on the grid's last row; the driver arms the kept animation
  timer (`dragScrollUs`) and `Tick` runs `dragTick`.
- **Looks.** `dirTileLook` → `TileLook {tlSel, tlDrop, tlCut}`: one answer
  for `Render` (drop target in `thFindMatch`, cut tiles' glyph block in the
  theme's gutter colour and a dim label; cut explorer rows dim, the target row highlighted) and
  `DirOverlay`. It is part of the sixel tile key and of `LabelSpec`, and a
  cut picture is its own `PicDim` key (kitty alpha × 0.4; sixel blended 60%
  toward `termRGB` background), so look changes re-place or re-send exactly
  the affected tiles and the undimmed upload stays cached.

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
  `ddThumbs` holds results, failures included, within `maxThumbCacheBytes`
  and `maxThumbCacheEntries` (4096; a failure weighs no bytes, so the
  count is what bounds a big folder of files without thumbnails).
  A file whose size changed gets a new key; one rewritten at the same size
  keeps its old thumbnail until the session ends (accepted).
- Labels in CMeDit Fine (`folder-font = fine`, the default): while
  `dirOverlayActive` holds and Fine covers every character of a name (and
  of its folder in search results; `Render.dirPixelLabel`), the cell label
  is left blank and the driver places a picture of the label set in hinted
  Fine (`FineFont.renderLabelCached`; type size `labelPpem` from the cell
  height, 1 cell row tall for single-line names and 2 rows when wrapped).
  Lines are split and ellipsised by the same rules as the cell labels
  (`DirView.labelLines`/`splitLabelBy`, measured in pixels by `labelWidthW`,
  layout cached in `ddLayout` by name, folder, search mode and weight);
  folders are set in the real CMeDit Fine Bold (`fineBoldFont`, masks in
  the same `FineCache`) and measured in it, so a folder's name breaks and
  ellipsises by the face that draws it (the synthetic second pass is only a
  fallback should the Bold face fail to parse).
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

## Beside Full Graphics Mode and `--gui` (plan 0049)
Plan 0049 (main's kitty Full Graphics Mode, Prose View and the native
`--gui` window) and the folder view never draw at once; this is by design,
not by accident, so keep it:
- **Exclusive overlays.** `textOverlayActive` (and so `textGfxGeom`,
  `textPixelMouseWanted`, the chrome and z = 2 popups of
  `Cmedit.TextOverlay`) requires `edDirView` to be `Nothing`;
  `dirOverlayActive` requires it to be `Just`. In a frame where the active
  document changes, one overlay's output unplaces and the other's places;
  their kitty id ranges are disjoint (text `2100000000..2350000000`,
  chrome `2350000000..2390000000`, popups `2390000000..2400000000`; folder
  menu `2500000000..`, Quick Look `2700000000..`, tiles and labels
  `3000000000..4000000000`), so a stray delete can never hit the other's
  pictures. With a folder view in front the menu bar, status bar, hint bar,
  explorer and scroll bars are therefore **cells** even with Full Graphics
  Mode on, and menu-bar dropdowns and the explorer's context menu are cell
  menus that occlude tiles (`dirOccluders`), exactly as without plan 0049.
  The folder view's own z order is unchanged: tiles, labels, git badges
  (baked into the tile picture), the details list's icons and Quick Look's
  picture at z = 0, its graphical context menu and breadcrumb list (a
  `CtxMenu` with `cxDrop`, opened with `edOpsFromDir`) at `menuZ = 1`; the
  drop-target highlight is part of the tile's look (`TileLook`), not a
  layer. Nothing of the folder view uses z = 2, which is the text view's
  popup layer.
- **Mouse.** SGR-Pixels (`?1016h`) is asked for only by image edit mode and
  `textPixelMouseWanted` (false in the folder view); the reader converts
  pixel reports to cells either way, so the folder view's hit-testing
  (drag and drop, double click, the header and breadcrumbs) stays in cells
  and needs no `mePx`.
- **The graphical explorer** (`ChromeGfx.buildExplorerSpecs`, text view in
  Full Graphics Mode and `--gui`) fades cut names toward the ground, as
  `Render.drawExplorerPanel` does in cells: a cut made in the folder view
  is still on the clipboard when a text file comes to the front. It also
  has a drop-target pill (`explorerDropRow`, the find-match colours), but
  that is unreachable today: a file drag starts only on a folder-view tile
  (`beginTileDrag`), and while the folder view is in front the explorer is
  drawn in cells. It is kept because it costs one comparison when no drag
  is active and keeps the two explorers from diverging if a drag ever
  starts elsewhere (unit test only).
- **`--gui`.** The window has no terminal-graphics overlay (`dirOverlay`
  runs only in `renderTuiFrame`), so `edGuiWindow` (set by `App.runGui`)
  makes `dirPixelsReady` false: the folder view is the cell folder view
  there (icon glyphs and terminal-text labels, every key, menu and mouse
  gesture working), `dirThumbWants` asks for no thumbnails, and Quick Look
  says what a file is instead of showing its picture. A folder named at
  startup (`cmedit --gui DIR`, `edDirPending`) is resolved by `runGui`
  before the first frame with the same `dirPendingResolved` the terminal
  runs at its DA1 fence (the window's capabilities are known up front:
  `setGfxCaps True`), so it starts on the folder view. File transfer is off
  (no XTVERSION reply, so `xferAvailable` is false). Pictures in the window
  would need `GuiSurface` to composite `DirOverlay`'s pictures; not done.
- **Shared Fine machinery.** Labels and the context menu use main's bounded
  `FineCache` (`ddFontCache`) and the hover-invariant menu backdrop
  (`ddMenuBackdrop`); our additions ride on it: `PicDim` (cut or ignored)
  and `PicBadge` (git) wrap a tile's picture and are rendered only on a
  kitty upload miss or a sixel resend (`picAvailable` answers without
  rasterising), a label being renamed in place is not drawn
  (`dirPixelLabel`), and a one-row label leaves the second label row to the
  cells (the inline name field sits on the first, `inlineFieldRect`).

## Icons (`Cmedit.Icons`) and thumbnails (`Cmedit.Thumb`)
- Icons are our own SVGs (64x64 viewBox, no `<text>`: lettering is paths),
  parsed once per kind and rasterised by `rasterVec` at the box size.
  `iconKindFor` classifies by name, then extension, case-insensitively.
- `Cmedit.Thumb` decodes at the smallest scale the format allows (see its
  header for per-format paths and measurements) and never upscales.
  `maxThumbBox` is 4096 per side (Quick Look asks for its panel's size);
  an SVG is rasterised within `maxVecRasterPixels`.
- **Document thumbnails** (plan 0050 §4a, `Cmedit.Preview.docThumbnail`):
  `dirThumbWants` admits `docThumbable` names, and `App.dirUpkeep` calls
  `docThumbnail (previewEnv drv)` for them instead of `thumbnailFile`, in
  the same slots, cache and LRU. A PDF's page 1 (`PdfObj` + `PdfRender`
  with the provider's substitute fonts) and a DOCX's page 1 (the page
  view's pipeline, `App.docxFirstPage`: layout, pictures, paint) are
  rasterised to fit the box (`sceneFitRGBA`, 25 M work units), put on white
  with a 1 px grey edge; both are `heavyDocThumb`, so `heavyThumb` runs them
  one at a time like WebP/JXL/GIF. An EPUB shows its cover (EPUB 3
  `cover-image`, EPUB 2 `meta name=cover`, an image item named cover;
  else the first chapter's first local picture: `Epub.epubCoverHref`,
  `firstImageHref`), ODF/OOXML packages their own preview
  (`Thumbnails/thumbnail.png`, `docProps/thumbnail.*`), prose text files
  (text, Markdown, licence, log; code keeps its language icon) a mini page:
  the first 4 KiB, `miniPageRows` lines, drawn by `FineFont.renderMiniPage`
  (A4 card through `renderScene`, then the lines blitted from hinted Fine
  glyph masks, `placeRunWithWidth`/`blitPlaced`, clipped inside the page's
  border; a `FineCache` local to the call, so the job keeps nothing). Every loader opens only regular files
  (`onRegular`: a FIFO is never read), stays inside the readers' own caps
  (`maxPdfBytes`, the 64 MB archive budget, 2 MB first chapter), and
  returns `Left` for anything else, so the tile keeps its icon.
- **PDF budgets** (`Preview.PdfLimits`, `pdfPageScene`). A thumbnail is
  not the PDF view: `thumbPdfLimits` reads at most 32 MiB of file, 128 MiB
  decoded, 3 M tokens and **40 000 page commands** (`PR.reMaxCmds`, under
  the document's own `maxPageCmds`); Quick Look's `qlPdfLimits` 64 MiB,
  192 MiB, 4 M tokens, 150 000 commands. A page cut short by either cap
  (`PR.pageCutShort`: `tooComplex` or `budgetSpent` in `scNotes`) is
  `Left`: the icon, or the panel's "This page is too complex for a
  preview. Enter opens the file." — never half a picture. Images charge
  pixels/16 tokens, so the token cap alone cannot tell a scan from a
  page of 400 000 strokes; the command cap can (that file took 3.6 s and
  491 MB as a thumbnail, now 81 ms and 70 MB).
- A thumbnail job must not hold the UI up: a loop that allocates nothing
  stalls every thread at the next GC. Two were found by
  `pty_docthumbs_bench.py` (200 copies of a scanned PDF: keys took 165 ms):
  `prescaleRGBA`/`prescaleMask` (now `Cmedit.RasterPrescale`) reach a safe
  point once per source row (`rowSafePoint`: a tiny allocation, so a heap
  check), and `PdfImage` is built with `-fno-omit-yields`. **Never an
  explicit `yield` per row**: it hands the whole timeslice over, and with
  another busy thread on the same capability (jobs are pinned, `-qm`) the
  loop advances one row per competitor timeslice (a scanned page in the
  PDF view went from 0.65 s to 244 s beside one competitor). New decode
  paths reachable from a thumbnail need the same care: measure with
  `ThumbDocBench --phases` (the longest GC stall per phase, the ticker on
  another capability) and `--contended N` (the same work beside N busy
  threads on its capability, which should cost about N+1 times, not
  more).

## Quick Look (plan 0050 §4a; `Cmedit.QuickLook` pure, `Cmedit.Preview` IO)

- **State.** `edQuickLook :: Maybe QuickLook` is global UI state tied to
  the folder view it was opened in (`qlDoc` = that document's id, `qlDir`
  its folder; `activeQuickLook` checks both). `qlGen` numbers the session
  (`edQuickLookGen`, bumped by every Space), so reopening reads the file
  again; stepping keeps the session and resets the page (`qlRetarget`).
  **Any change of the active document closes it** (`restoreDoc`,
  `pushActive`, `freshDocId`), so driver-side installs (an async load,
  the control socket) cannot leave a panel to come back with its view:
  `edDocId` alone cannot tell, as a file loaded after `pushActive` keeps
  the slot's id.
- **Keys** (`quickLookKey`, the first guard of `handleDirViewKey`): Space
  and Esc close (Esc before marks, search and stopping work; the hint bar
  and `xferEscCancels` agree); arrows, Home/End and type-ahead go through
  the grid's own handler with Quick Look closed and then restored, so the
  preview follows the selection; PgUp/PgDn turn pages once an answer has
  reported `qrPages`; Enter opens (`dirActivate`) and closes; a key that
  opens the menu bar (F10, an Alt+letter menu key) keeps the panel under
  the menu, as a click on the bar does (`keepForMenu`: the grid's handler
  ran and the focus became `FMenu`); any other key closes and does what it
  does in the grid (Shift+F10's context menu included). Mouse (`quickLookMouse`):
  wheel steps, a press outside the panel, on `[×]` or a right click
  closes, a double click opens. `quickLookStep` runs after every key in
  `update`: retarget to the selection, close when the view is not in
  front, the folder changed, the path field or search has the keys, the
  focus left (a menu or dialog over it leaves it open) or nothing is
  selected. Entry points: Space, the tile context menu's **Quick Look**
  (`CxQuickLook`), the hint bar's `Space QuickLook` button.
- **Geometry** (`QL.qlGeom`, one function for Render, the hub's clicks and
  the overlay): every grid row under the header, full text-area width; a
  title bar (name, then size · modified · facts, `[×]` at `qlCloseCol`),
  the body with a one-cell margin, a footer (`i of n`, keys, `page p of
  N`). The panel is in `dirOccluders`, so every tile under it is unplaced
  (kitty) or damaged and re-sent on close (sixel) by the existing
  occlusion machinery.
- **Loading.** The request is `quickLookWant` (`QLWant`: path, kind, page,
  body in pixels clamped to `maxQLBoxSide`/`maxQLBoxPixels`, cells, cell
  size, session). The driver's `quickLookUpkeep` (from `renderNow`, after
  `dirUpkeep`) first calls `qlSession` (the session's state goes with it:
  no panel → `ddQLCache` emptied and the kept PDF dropped; a new session →
  the earlier ones' entries go), then serves it from `ddQLCache` (≤ 8
  answers, ≤ 64 MB, keyed by `qlCacheKey`) or starts the `JQuickLook` job (`quickLookLoad`), cancelling
  one for another request; the answer comes back as `SMQuickLook` and lands
  through `quickLookLanded` only if it is for the current request
  (`qlLanded`); `qlShown` shows it only for the same file, page and session
  and while its picture fits. Kinds (`qlKindFor`, by name; text-ish and
  unknown names sniff the first 1 KiB for an image, PDF or SVG): pictures
  via `thumbnailFile` at the body size (GIF/WebP first frame); PDF page k
  (`qlPdfLimits`; the parsed document is kept in `ddQLPdf` through
  `pePdfKeep`, keyed by path, size and session, so a page turn does not
  read and parse the file again; one document, dropped on close or a new
  session; `qlSession` runs again right after a cancelled job is killed,
  so a job that kept its document between the first check and the kill
  cannot leave it behind a closed panel. Only Quick Look's jobs get
  `pePdfKeep`: thumbnail jobs run with `previewEnvFor` (no keep), so they
  neither use Quick Look's document nor clear it from their thread);
  DOCX page 1 (else its text); EPUB cover (else text); ODT/RTF text and
  XLSX/ODS first sheet through `classifyFileWith`'s reading views
  (`App.docPreviewText`); ODP/ODG/PPTX the package preview; text and code
  the first `maxQLTextBytes` (64 KiB), highlighted by `Syntax.lexLineRuns`
  when the language is known, else hard-wrapped; folders a card with the
  counts and size of what is directly inside (`maxDirEntries` cap); the
  rest a card with the kind's large icon. Every failure is a `QBError` the
  panel shows; nothing throws: `quickLookLoad` forces the whole answer
  inside its `trySync`, and errors read as `friendlyIOError` ("Cannot
  preview this file: the file is no longer there"), never a raw exception
  or a path.
- **Pixels** (`DirOverlay`): kitty uploads the picture once per
  (answer, cell rect) under ids `qlFirstId`.. (2700000000..2800000000) and
  places it at slot `qlSlot` (300000), z = 0; a cell menu over it unplaces
  it (`quickLookPixels` is false while a `menuOccluders` rect overlaps,
  and Render then names it in cells); a text answer or close frees the
  image (`a=d,d=I`), also when the view is gone (Enter opened the file).
  Sixel paints it after the tiles and before a menu picture, re-sends it on
  damage, and returns its rect as damage when it goes. A wipe forgets all
  of it like the tiles. Without pixels the body says `[picture W × H]`.
- **With sorting and the details list** (4a and 4b merged). The panel's
  geometry does not depend on the layout: over the details list it starts
  at the column-header row, so the headers are covered (a click there is
  inside the panel and sorts nothing) and every one-row icon is occluded
  through `dirOccluders` like a grid tile. The arrows step through the
  grid's handler, so in the list Up/Down move one row (one entry); the
  footer (`qlFooter` takes the layout) and the hint bar name `↑↓` over the
  list and `←→` over the grid. **Keys that change the view close the
  panel and act** (`quickLookKey`'s catch-all, the same rule as F5,
  Ctrl+A or Delete): Ctrl+1 / Ctrl+2, Alt+S / Alt+Shift+S. F10 and the
  menu bar keep it. The View
  menu's and the empty area's sort and layout entries act *under* an
  open panel (a menu over it leaves it be). Either way the preview is
  tied to the selected **path**: a re-sort keeps the selection by path,
  `quickLookStep` compares paths, and it also runs when a listing lands
  (`dirViewListed`, the freshness poll and file-op re-lists), so a re-list
  keeps the preview on its file, or moves it to the new selection when the
  file has gone. The status bar stays the view's own while the panel
  shows (`dirViewStatusFor`: the selection's kind, size and date, or the
  marked totals, which Quick Look keeps). The panel's title shows the
  listing's date (`fmtModifiedFull`, the status bar's format) until the
  loader's fresh one lands; the loader reads size and date with one
  `Term.listStat` and its folder card counts with `listStat` too, so a
  link to a folder counts as a folder there as in the listing.
  Thumbnails stay the grid's: `dirThumbWants` asks for none in the list
  (documents included) and `DirOverlay` never places `PicThumb` there, so
  switching layouts replaces every grid placement (kitty: a slot showing
  another image is unplaced first, label slots go) and returns every grid
  box as damage (sixel).

## Naming in place, git badges, type-ahead (plan 0050 §5)

**Naming in place** (`Cmedit.InlineEdit` pure and cold: the field, the name
rules, the suggested names). F2 or Rename… (folder-view context menu), Ins
or New File, Ctrl+Shift+N or New Folder (the file tile's and the empty
grid's menus; a folder tile's menu keeps the "New File or Folder…" dialog,
which creates inside that folder) turn the tile's label into a one-line
field. The state is `edInline :: Maybe InlineEdit`, global like Quick Look,
tied to a document id and folder (`activeInline`): another document or
folder in front shows no field. A rename selects a file's stem
(`stemEnd`: before the last dot, unless the dot starts or ends the name), a
folder's whole name; a new item is a **placeholder tile**
(`dvPhantom`, inserted into `dvShown` at its sorted place, so render,
hit-testing and the overlay agree on it; the place is the view's order,
`DirView.sortKey`/`keyCompare`, the same comparison `sortEntries` uses:
by name, date, size or type, either way round, folders first or not, the
placeholder counting as the newest entry and, for a file, an empty one,
so it sits where `untitled.txt` would land) with `untitled.txt` / `New Folder`
(numbered when taken, ignoring case) and the stem selected. Nothing is
created until the name is committed, so Esc leaves nothing to remove and
puts the selection back (`ieRestore`). The placeholder keeps its place
while the name is typed (a tile moving under the caret would be worse);
the item it becomes lands, selected and scrolled to, where its real name
sorts. Its place is a binary search over the listing, which is always in
the view's order (`phantomAt`; O(log n) sort keys per `dvShown`, nothing
stored to keep right across re-listings, a new order or hidden files
shown), and `indexOfPath` looks at the selection before scanning, so the
field's rectangle is found at once (with the placeholder last in a 20 000
entry folder the scan of whole paths had doubled a keystroke: 120 → 62 ms,
the same as a rename). The placeholder is not counted: the counts line and
the status's "n/m" count real tiles only, and the placeholder itself shows
no position.

- Geometry: `EditorState.inlineFieldRect` (the first label row, inside the
  tile's margins; in the details list the row's Name column, the icon,
  badge and other columns left showing) is the one rectangle: Render draws the field there
  (`Width.inputWindow` keeps the caret in view, cells not characters, the
  selection in the menu-selection style) and skips the tile's cell label;
  `dirPixelLabel` is false for the edited tile, so the picture label is not
  placed under it; `inlineMouse` places the caret by the same window; the
  caret is `computeCursor`'s.
- Keys (`inlineKey`, the first guard of `handleDirViewKey`): typing replaces
  the selection; arrows, Home/End, Ctrl+Left/Right (Shift extends), Up/Down
  as Home/End; Backspace, Delete, Ctrl+W/Ctrl+H; Ctrl+A or F2 selects all;
  Ctrl+V asks the clipboard for text (`EffPaste`; `applyPaste` drops
  control characters), Ctrl+C/X copy the field's text, never files; Ctrl+U
  and Ctrl+K delete to the start and the end; Ctrl+Z puts the original
  name back (`ieRestoreOriginal`, still editing); Space is a space and `/`
  a character (no Quick Look, no search, no type-ahead). **Only Enter,
  Tab/Shift+Tab and a press outside the field commit** (a double click in
  it selects the name); Esc cancels (the field takes Esc before everything
  in "Esc and quit"). Every other key is swallowed: F5, PgUp/PgDn, Ctrl
  and Alt chords (Ctrl+S, Ctrl+O, Ctrl+Q, …) do nothing while a name is
  typed, so no shortcut can rename a file as a side effect. F10 is the one
  exception: it opens the menu bar **without committing**, and Edit ▸
  Cut/Copy/Paste/Select All act on the field (`dirFindCopy`'s first
  guard), so the field's hint bar can offer it.
- Focus elsewhere **suspends**, never commits (`inlineStep`, run after
  every key in `update`): while the menu bar, a dialog (an asynchronous
  one included), the explorer or a panel has the keys, the edit waits with
  its text and comes back when the keys do; if the folder view moves on
  (another folder, another document in front) the edit is cancelled with
  "Not renamed: the folder view moved on" / "Nothing was created: …".
  `followHeld` includes `edInline`, so folder-follow-terminal does not move
  the view from under an edit.
- The file going away (`EditorDoc.inlineVanished`, run when a listing of
  the edited folder lands): a rename whose `iePath` is no longer listed
  ends with "<name> is no longer there; nothing was renamed"; the driver's
  does-not-exist answer to a commit (the file or the folder went between
  the listing and the Enter) ends it the same way (`inlineGone`).
- Commit (`inlineCommitWith`): an **unchanged field** (`ieUnchanged`: the
  text compared with the field's own initial text `ieOrig`, not with the
  path) just closes, before any validation, so a name that is not valid
  UTF-8 (shown and edited with U+FFFD) is never renamed to its lossy form
  by F2 and Enter; the commit carries the listed path `iePath` as the old
  name. `validateName` refuses empty names, `.`/`..`, control characters,
  `/`, and more than 255 bytes (UTF-8 on POSIX, UTF-16 units on Windows);
  on Windows also blank names, `\:*?"<>|`, a trailing dot or space and
  reserved device names (CON, PRN, AUX, NUL, CONIN$, CONOUT$, COM1-9,
  LPT1-9 and the superscript ¹²³ forms, with any extension). POSIX keeps
  leading and trailing spaces legal. A refused name keeps the field open
  with the reason in the counts line. Otherwise the edit goes busy
  (`ieBusy`: no second commit) and `EffInlineCommit (ICRename old new |
  ICCreate path isDir)` goes to the driver. A rename compares identities
  (`Term.pathIdentity`: device and inode, `lstat` so a dangling link
  counts; Windows the volume serial and file index): `InlineEdit.renameCheck`
  allows it when the new name is free (then `renameNoReplaceSafe`, atomic
  where the system can) or names the **same file** differing only in case
  (a case-insensitive file system; then `renamePathSafe`); anything else at
  the new name, a distinct `Notes.md` beside `notes.md` or a hard link to
  the same file under another name, is "that name is taken". So is a
  case-only rename between **two hard links** of one file (a
  case-sensitive file system: the folder's listing has the new spelling as
  an entry of its own, `renameCheck`'s last argument), where rename(2)
  would succeed and change nothing. A folder is
  `createDirectory`, a file `rawCreateNew` (`O_EXCL`); success is
  `inlineCommitted` then the usual
  re-list, select and explorer sync, open documents retargeted
  (`renamePaths`), "Renamed to …"/"Created …"; failure is `inlineRefused`
  with words for the reason ("that name is taken", "permission denied",
  …), the field kept when it is still the one being typed in. A new file is
  selected, not opened (Enter opens it).
- Not here: the explorer's rename and new-item prompts stay dialogs; a
  search hit (in another folder) is renamed with the dialog; several
  marked tiles cannot be renamed.

**Git badges** (`Cmedit.GitStatus`, cold; config `folder-git`, default on,
Settings row "Folder view git status"). The driver keeps `drvGit`
(`GitDrv`): whether git is installed (looked for once), the last request
key and the work tree's index. `gitUpkeep` (each frame, and after the
freshness poll) asks for the folder in front (`gitWant`: listed, setting
on) when the key `(folder, its listing generation, gdBump)` changed: a
refresh, a file operation or the poll re-listing it moves the generation; a
save bumps `gdBump`, and so does the poll when the index's mtime moved (a
commit or `git add` elsewhere); the key is forgotten while no listed
folder view is in front or the setting is off, so coming back or turning
it on asks again. The run is one `JGit` job (latest wins: a
superseded git is stopped): `findRepoRoot` walks up for `.git` (a folder
or, for a worktree or submodule, a file; no process at all outside a work
tree or inside `.git`), then three git runs in the folder, each bounded
(stdin closed, stderr drained, `gitTimeoutUs` 5 s; a run that times out is
stopped with the 0.3 s TERM-to-KILL grace below), and at most one retry of
the third:

1. `git rev-parse --show-toplevel --absolute-git-dir`: git's own work-tree
   root (the folder's prefix is computed against it, canonicalised, so a
   symlinked path or a nested repository cannot misplace the badges) and
   its git directory, whose `index` the freshness poll watches
   (`gmIndex`; a linked worktree's or submodule's `.git` file is resolved
   by git, so their badges refresh too).
2. `git config -z --show-scope --includes --get-regexp '^filter\.'`: the
   names of every filter driver configured anywhere (`untrustedFilters`).
3. `git status --porcelain=v1 -z --ignored=matching
   --untracked-files=normal --ignore-submodules=all --no-renames -- .`
   with `gitSafety` and `filterOverrides` before it (below). stdout is read
   up to `maxGitOutput` (16 MiB; past it git is stopped and what came is
   kept, `gmTrunc`).
4. A status that timed out is run once more (`gitStatusWith`), because a
   cold disk cache can make a big repository's first status outlast 5 s
   and the second run is warm; but only when git runs capped through `sh`
   (POSIX; on Windows, or with no `sh`, git is uncapped and a second run
   would double how long a runaway may take; "capped" means `sh` was
   found, so a shell whose `ulimit` fails still gets the retry, bounded by
   the timeout), and only once per repository root per session
   (`GitDrv.gdRoots`, answered by `firstGitStatus`, at most 256 roots
   remembered). The root's retry is claimed only when a run has actually
   timed out, so a run killed by a newer request never spends it, and a
   repository whose warm status always outlasts the timeout pays one
   timeout per trigger after its first.

So one request takes at most about 20 s of git (four runs of 5 s, each
stopped within 0.3 s more) the first time a repository is asked about on
POSIX, and about 15 s (three runs) every other time and on Windows; the
folder view stays usable meanwhile, since the job runs off the event loop
and a newer request stops it.

**Trust model.** Opening a folder must never run code the folder
supplies: a downloaded archive or a cloned repository is untrusted. `git
status` can run commands from the repository's own configuration (its
`.git/config`, files it includes, a submodule's config): clean/smudge
filters and long-running `process` filters (run when the index's stat data
is stale and git re-reads a file through `.gitattributes`), `core.fsmonitor`,
hooks (`post-index-change` when status refreshes the index), and a
submodule's own status run with its own config. Configuration from the
system, global and command-line scopes is the user's own and trusted; local
and worktree scope (and anything included from them) is not (so a
repository's `.gitattributes` can still route files through a filter the
user configured globally, such as `lfs`: that is the user's own command,
accepted). Every vector
is switched off on the command line, which outranks the repository:
`-c filter.<name>.clean= -c …smudge= -c …process= -c …required=false` for
every filter name the repository configures (git runs a filter only when
the command is non-empty). A name is passed only when every byte is an
ASCII letter, digit or one of `._+@/-`: an argument is re-encoded on its
way to git (the locale encoding on POSIX, UTF-16 and CreateProcess quoting
on Windows), so `é` arrived as
`C3 83 C2 A9` and the override named another filter while the real one
ran (the final review reproduced it with `é`, `漢` and `x\xff\xfe`). Any
other byte, or more than 64 names, means **no status at all**: fail
closed. `core.fsmonitor=` (empty, not `false`: before git 2.36 the value
was a hook path, which `false` would name; empty means none in every
version; checked on 2.47 against an fsmonitor hook set through an
include); `--no-optional-locks` (and `GIT_OPTIONAL_LOCKS=0`),
so status never writes the index and no index hook fires; on POSIX also
`core.hooksPath=/dev/null`; `--ignore-submodules=all`,
`submodule.recurse=false` and `status.submoduleSummary=false`, so no
submodule is entered (a submodule's tile gets no badge); `--no-renames`
(no diff machinery, so no textconv or external diff);
`safe.bareRepository=explicit`; `--no-pager`; and in the environment
`GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_COMMON_DIR`,
`GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_PAGER` and
`PAGER` removed, `GIT_TERMINAL_PROMPT=0`, `GIT_ALLOW_PROTOCOL=cmedit-none`
and `GIT_NO_LAZY_FETCH=1` (a partial clone never fetches). Reading the
filter names (`git config --get-regexp`, `rev-parse`) runs nothing, which
`GIT_TRACE` confirms; a repository owned by another user is refused by
git's own `safe.directory` check (a `GitFailed`, no badges). The PTY
scenario `git_hostile` and the unit test in `FolderPolishSpec` build a
repository with all of these (a required clean filter, a process filter,
a filter defined in an included file inside the repository, a submodule
with its own filter) and check that nothing ran while the badges still
appear, and that plain `git status` there does run them; and repositories
whose filter is named `é`, `漢` or the raw bytes `x\xff\xfe` (no badges,
nothing ran; plain git runs each).

**Accepted limitation: the read-then-run race.** The filter names are read
by one git run and switched off in the next. Someone who can write to the
repository's `.git/config` between the two could add a filter the second
run does not know about. That needs write access to the repository while
it is open; git's `safe.directory` already refuses a repository owned by
another user, so the writer would be the user (or a program running as
the user), which can run code anyway. Not defended.

**Bounded resources.** A repository can make git read an endless file as
configuration, attributes or a ref (`core.attributesFile = /dev/zero`, a
`.git/info/attributes` or `commondir` symlinked to it, an include of a
FIFO); git then allocated about 3 GB a second (4.5 GB in 1.5 s) until the
timeout, or blocked. On POSIX git runs through `sh -c 'ulimit -v N; exec
"$0" "$@"'` (`capScript`; `sh` from the absolute PATH entries like git; a
shell whose `ulimit` fails runs git uncapped) with `gitAddressSpaceKiB`
(1 GiB) of address space, `MALLOC_ARENA_MAX=2` (glibc's per-thread arenas
reserve 64 MiB each, and git's preload uses up to 20 threads: uncapped
arenas made a 15 000-file repository fail under the cap, with two it runs
at 125 MB resident) and small pack windows (`core.packedGitWindowSize=32m`,
`core.packedGitLimit=256m`). The `/dev/zero` attributes file now dies in
0.1 s at about 0.4 GB (PTY `git_dos`). `-c core.attributesFile=` would
also stop that one vector (git accepts the empty value), but it would
drop the user's own global attributes file, which may define line-ending
or filter attributes the status depends on, so it is not used: the cap
covers every vector of this kind. Windows has no `ulimit`: there git is
bounded by the 5 s timeout and the output cap only (a Job Object memory
limit would be the equivalent; not done).

**At exit** (`gitShutdown`, chained with `finally` after
`signalFileOpStop` and `xferShutdown` in the event loop's `finally`, so one
step failing cannot skip the git kill): when no `JGit` job is running
(`runningJob`: none started, the last one finished, or one killed before it
began and so never filling `gdDone`) the exit does not wait at all; a run
still going (git blocked on a FIFO include) is killed (`cancelJob JGit`
from a thread of its own; the job's handler stops git's process group) and
the exit waits for the job's end at most `gitKillWaitUs` (0.6 s, past the
TERM-to-KILL grace), so git costs a quit at most 0.6 s however many of the
runs above were left. `gdDone` is the latest run's "ended" signal. PTY `git_exit` quits while git is blocked and
finds no git left.

The git executable is looked up once (`findGit`) in the absolute
directories of `PATH` only (on Windows `findExecutable` would search the
current directory first, which may be the untrusted folder). A timeout,
the output cap or a superseding request stops git and everything it
started (`Term.killProcessTree`: git runs in its own process group,
`SIGTERM` to the group, `SIGKILL` after `killGraceUs`, 0.3 s; Windows has
no process groups, so only git itself is terminated there and a helper it
started may outlive it). Output is never decoded whole:
`parsePorcelainZ` yields `ByteString` paths, `gitMarksFor` keeps only the
records under the folder's prefix (compared as bytes), folds them strictly
into one entry per tile (the next path component, `BS.copy`'d), and only
the tile names are decoded (file-system encoding; UTF-8 on Windows, which
is what git writes there). Mapping: a tile's own record, else the highest
kind inside a folder tile (ignored files inside do not count), else, for a
folder inside an untracked or ignored one, every tile (`gmAll`). A
repository with 110 000 deleted files (4.7 MB of porcelain) peaks at 81 MB
RSS with badges on against 65 MB with them off (before: 212 MB measured
here, 402 MB in the review, the whole output decoded into `String`s). `SMGitStatus` carries the
request key; an answer for anything but the latest request is dropped, and
`dvSetGit` keeps it only on a view of that folder (cleared on navigation,
`dvGoRestore`). Kinds, in priority order: conflict, modified, added
(staged), untracked, ignored. Drawn: a disc with a white rim and a letter
(a smaller dot for changes inside a folder) composited into the tile
picture's bottom-right (`Icons.badgeImage`, `PicBadge` in the picture key,
so kitty uploads one picture per icon and badge and sixel re-sends a tile
whose badge changed); with no picture, a coloured letter or `●` in the
label row's right margin (`Render`). In the details list the 2×1 icon is
too small for a disc: the badge is the coloured letter in the blank cell
between the icon and the name (`drawDirDetails`), on every terminal, and
`DirOverlay` leaves `PicBadge` out of the list's pictures. Ignored tiles are dimmed instead
(`dirTileLook`'s `tlCut`), no badge. Colours follow `resolvedTheme`
(`Render.gitBadgeColor`: diagnostics error/warning/info, the string colour,
the gutter).

**Type-ahead.** Letters typed in quick succession go to the first name
starting with them (`dvTypeAheadText`: case-insensitive, from the
selection; one letter steps to the next match, the same letter repeated
cycles). The text is `edTypeAhead` and shows in the counts line ("Go to:
rep", "(no name starts with that)" when nothing matches). Each letter bumps
`edTypeAheadGen`; the event loop keeps one timer per generation
(`typeAheadDue`, `typeAheadUs` = 1 s, kept across wake-ups like the
animation timers) and `typeAheadExpire gen` clears it only if no newer
letter came. Esc only ends it (one Esc does one thing; Quick Look stays
open under a type-ahead). Any other key ends it first, except Space: while a
type-ahead runs a space is part of the name ("my f" reaches "my file.txt");
on its own Space is still Quick Look. Over Quick Look the same holds
(`quickLookKey`): letters step the preview by type-ahead, a Space while one
runs continues it, and a Space on its own closes the panel.

**With sorting, the details list and Quick Look** (sections 4 and 5
together). Starting an edit closes Quick Look (`closeForInline`), so the
two never show at once; the field takes Esc, Space and every key before
Quick Look would. Keys that change the view (Alt+S, Alt+Shift+S, Ctrl+1,
Ctrl+2) are swallowed while a name is typed, like every key the field has
no use for; the View menu's sort and layout rows act under the suspended
edit, and the field follows its tile (by path) to the new place, row or
layout. A re-sort reads the selection and anchor from the view as it was
(`dvResort old new`), because the placeholder moves with the order. A
re-list keeps the placeholder and the edit; a rename lands as a re-list,
so the marked totals and the thumbnail and Quick Look caches (keyed by
path) follow it without anything extra. Type-ahead and a new placeholder
clear the marks and their totals (`dvClearMarks`, `dvAddPhantom`).

## Esc and quit with background work (plans 0050 and 0051)

A move or copy (`edFileOp`) and a transfer over the tty (`edXfer`) are
independent jobs and may run at once. One Esc does one thing, the closest
first. In the folder view's grid: cancel a name being edited in place →
end a type-ahead → close Quick Look → clear marks → close the search → stop the
move or copy (`fileOpStoppable`) → stop the transfer (`xferEscCancels`,
false while a stoppable run exists) → call off a cut → clear the status. The
path field, a breadcrumb list or context menu, a dialog and a tile drag
take Esc before any of these. An Esc that clears the marks or closes the
search or path field can end a follow hold: a held Follow Terminal Folder
move (`edFollowPending`) lands right after that key (`followPendingStep`),
and the next Esc continues down the same order in the new folder (a run or
transfer is not tied to the folder shown). In the explorer: the run → the
transfer → leave the panel. Whether Esc reaches the run or the transfer is
one predicate, `EditorState.workEscContext` (no dialog, context menu,
breadcrumb list, completion or file drag; in the folder view, the grid has
the keys with no marks, search, path field, Quick Look or name edit; or the
explorer), and `fileOpEscStops` / `xferEscCancels` build on it. The hint
bar shows at most one stop button, the one the next Esc presses (`Esc
Stop` for the run, `Esc StopTransfer` for the transfer, `Esc StopAfterFile`
during an upload, first in the row),
on exactly those predicates, in the grid's row and the explorer's alike,
and a click on it goes through `dispatchKey` like the key. Context menus
list **Cancel Move or Copy** and **Cancel Transfer** at the top
(`workCancelItems`); each row names `Esc` only when Esc would reach it once
the menu has closed (the same predicates, asked of the editor without the
menu), so never while already stopping or while marks or a search would
take it first.

Quit (`MAExit` → `workQuitGate`): a run, a transfer (not already
cancelling) or both ask one question (`DKConfirmQuitFileOp` "Move or Copy
Running" naming both when both run; `DKXferQuit` for a transfer alone).
Confirming (`quitStoppingWork`) sends the transfer's cancel at once, then
continues with the terminal panel's gate and the unsaved-documents flow; a
move or copy is stopped by the exit itself, so a quit cancelled by a later
prompt leaves it running. Teardown (also SIGTERM/SIGHUP): when the event
loop ends, `signalFileOpStop` raises the run's flag and `xferShutdown`
cancels the transfer and drains its output for at most
`xferShutdownSecs` (2 s), so both wind down together; the transfer job's
kill is sent from a thread of its own and waited for at most
`xferKillWaitUs` (0.5 s), since `killThread` blocks while the job is inside
a safe foreign call (a write the kernel is holding) and the exit must not;
then `stopFileOp` waits for the run (at most `fileOpStopWaitUs`, 10 s).
When that 0.5 s runs out in the middle of a receive (a write the kernel
holds for longer), the process ends with the job's cleanup not run: the
file being received is left as its hidden `.name.cmedit-part` beside the
target (never under the final name). The next file operation in that
folder does not touch it; it is the one thing a quit can leave behind, and
the folder view's `.` (hidden files) shows it.

## File transfer over the tty (`Cmedit.FileXfer`, `Cmedit.XferEngine`; plan 0051)

kitty's file transfer protocol (OSC 5113, what `kitten transfer` speaks)
moves files between this machine and the one the terminal runs on, over the
tty alone (useful over ssh). Protocol terms are the client's: `ac=send` is
our **Download to This Computer…**, `ac=receive` our **Upload Here…** /
**Upload into Folder…**.

- **Gating ("probe, reply, fold").** Only an XTVERSION reply of kitty 0.30 or
  later (`Caps.supportsFileTransfer` on `tcVersion`) turns it on (0.24-0.29
  have the protocol but reject unpadded base64 and mangle names, so every
  transfer would fail);
  `applyReplyIO` mirrors it into `edXfer.xuOK` (`setXferCaps`), and
  `startXfer` checks it again in the driver. Without it the menu rows and
  the drop offer do not exist and no OSC 5113 byte is ever written (a silent
  terminal would print it). tmux passthrough is not attempted (tmux answers
  XTVERSION as itself, so the rows simply do not appear).
- **Hub.** `xferGroup` adds the rows to the folder view's context menu
  (`dirCtxEntries`: tiles and multi-selection download, a folder tile also
  uploads into itself, the empty grid uploads here) and the explorer's
  (`ctxEntriesFor`), as their own group after Delete and before Copy Path
  (and the terminal rows). While a session runs they are gone and
  **Cancel Transfer** is at the top of the menu with **Cancel Move or Copy**
  (`workCancelItems`). Dialogs:
  `DKXferDownload` (destination there, seeded from `xuDest`, remembered for
  the session, default `~/Downloads/`, normalised by `remoteDest`),
  `DKXferUpload` (paths there, `parsePathList`: shell quoting, `~`,
  `file://`), `DKXferDrop` (the drop offer). Targets are snapshotted in
  `xuTargets` / `xuInto` / `xuDrop` when the dialog opens.
  `EditorState.xferEscCancels` gives Esc to a running session only in the
  folder view (the active document, grid holding the keys: no marks, no
  search, no path field) or the explorer, with no dialog, menu, breadcrumb
  list, completion or drag up, no move or copy that Esc would stop first,
  and not once cancelling (`xuCancelling`); the hint bar shows `Esc
  StopTransfer` on exactly that predicate (`Esc StopAfterFile` during an
  upload, `xferStopLabel` on `xuUpload`: see "Stopping an upload" below). The Esc clause sits in
  `dispatchKey` after the context-menu and file-drag clauses, so a click on
  the hint (`hintPressAt` re-dispatches `KEsc`) cancels too; elsewhere Esc
  is that place's own. Exit with a session running asks first
  (`workQuitGate`, below) and sends the cancel while the screen is live.
  New effects:
  `EffXferDownload`, `EffXferUpload`, `EffXferCancel`, `EffXferDropCheck`;
  callbacks `xferStarted` / `xferStatus` / `xferDone` / `xferDropOffer`.
- **Drop to upload.** A bracketed paste in the folder view that is nothing
  but absolute paths (`parsePastePaths`: several lines are first one raw
  path each, as kitty pastes drops; else quoted, backslash-escaped,
  `file://` URIs percent-decoded; at most `maxDropPaths`) asks
  the driver (`EffXferDropCheck`) whether they exist here; only if none
  does is "Upload N items here?" offered. Paths that exist here are the
  user's own paste and are left alone. Only the grid's own keys see it:
  the path field (`pathFieldKey`) and a focused search field
  (`dirSearchKey`) take a paste as text before `handleDirViewKey`'s grid
  cases, a tile drag owns every key, and Ctrl+V is never a `KPaste`: in
  the grid it is the file clipboard's paste (`dirClipKey`), in the two
  fields `EffPaste`, which `applyPaste` inserts as text. Typing or pasting
  a path into the path field never raises the offer.
- **Replies** are cut out in `Input.parseStringSeq` on the exact prefix
  `ESC ] 5113 ;` and read in bulk (`parseXferReply`: chunked, BEL or ST,
  a stall of `xferByteDelayMs` or a payload past `xferReplyMax` becomes a
  non-empty `KUnknown`, never the EOF sentinel), as `KReply
  (TrFileTransfer payload)`. While a session is live the reader's source
  is wrapped in `Input.stretchWaits` (`xferEscWaitMs`, 250 ms): a reply's
  ESC followed by a stall (ssh) would otherwise read as the Esc key, which
  cancels, followed by the base64 as typing. The reader thread routes them straight to the
  session (`routeXferReply` into a bounded `TBQueue`, back-pressure on the
  reader; dropped when no session is live) instead of the key queue.
- **Engine** (`XferEngine`, a `JXfer` job): one session at a time, keyed by
  a fresh id. It never touches the tty: commands go out as `XmOut` on
  `xdOut`, which the event loop writes between frames (`xferPump`, at most
  `xferWriteBudget` per pass, so typing stays live); progress as `XmStatus`
  (4 Hz, "Downloading i/n name · done of total · rate · Esc cancels";
  an upload's ends "Esc stops after this file"); the
  end as `XmDone`, which re-lists and selects. Status and end carry the
  session's generation (`xdGen`): a stale end, folded in after a new
  session started, only re-lists. Esc sets `xdCancel`; the session sends
  `ac=cancel` and waits (bounded) for CANCELED. A session-level error
  sends `cancel` without waiting (kitty would hold the session until its
  own timeout). On exit a live session is cancelled and its output drained
  for at most `xferShutdownSecs` (2 s).
- **Download**: scan (top-level links followed; inner links sent as links;
  specials and non-UTF-8 names skipped and counted; `maxXferEntries`), wait
  for permission, probe each top-level name there with data-less `file`
  commands (kitty answers STARTED with the size or -1, EISDIR on a folder,
  and creates nothing) through the `duplicateName` series (the status says
  so), then stream; a file is opened before its `file` command goes out, so
  an unreadable one makes nothing there:
  folders, links (`path:target`), files in 4096-byte chunks, zlib-streamed
  (`zFeed`: sync-flushed pieces from `Deflate.deflateSyncPiece`, stored
  when that is smaller) above 4096 bytes. At most `sendWindow` (512 KiB)
  of uncompressed data is unacknowledged (kitty's PROGRESS); a file is read
  a piece at a time (`rawOpenRead`/`rawRead`, safe calls: a read stalled
  in the kernel holds only the job), never whole, and no more once kitty
  reports an error for it. A read error part way ends the file there (the protocol cannot
  drop one file of a session) and says a partial copy may be left.
- **Upload**: `receive` with the specs, permission, the listing (ids,
  parents, types, sizes; `maxXferEntries`), then `planUpload`: top-level
  names avoid local ones (`freeLocal`, never overwrite), everything below
  goes by the parent chain with `safeEntryName` (one component, no `..`,
  separators or controls); what does not place is skipped and counted.
  Each file arrives in a temporary beside its target, created exclusively
  (`createPart`: `rawCreateNew`, `O_EXCL`, mode 0666 less the umask, on the
  first free `FileCopy.tempName` (`.name.cmedit-part`, `…part1`, …), never
  truncated), written with `rawWrite` (safe calls, like the download's
  reads) and closed exactly once (a failed close fails the file); the
  create and the cleanup it is handed are masked together, so a kill
  cannot leave the descriptor open or the part behind; the part is
  removed with `removeFileSafe` on failure, cancel, exception or kill, and
  is renamed into place (`renameNoReplaceSafe`: a name another program
  took meanwhile fails the file instead of being replaced) (mtime
  and the owner-exec bit applied); a dangling symlink counts as a taken
  name (`pathTaken`). Uncompressed data is checked against the listed
  size: more than listed cancels the session at once (nothing past the
  promise reaches the disk), less fails the file. zlib is asked for only
  up to `maxZipUpload` (the compressed body is buffered, inflated with
  `inflateDyn` and checked against the size and Adler-32). Listings are
  capped: `maxXferEntries`, names over 4096 bytes skipped,
  `maxListingBytes` in all. Any error kitty
  reports on a file ends its session, so the engine stops there and says
  how many arrived.
- **Stopping an upload.** The protocol has no flow control for a receive
  session: kitty answers a `file` request by writing the whole file's data
  into its write buffer for the pty (`child-monitor.c`, up to
  `write_buf_limit`, 100 MB), as fast as it can read the file, and a key or
  click the user makes afterwards is queued behind that data. So the Esc
  (or the StopAfterFile click) reaches the editor only once the data ahead
  of it has been read, which in practice is the rest of the file arriving
  now (measured with kitty 0.51.1: an Esc pressed 20 MB into a 200 MB
  upload arrived after its last byte, locally and over ssh). Nothing in
  the protocol lets it in sooner: a receive-side `file` request has no
  offset or length (only `fid`, `n`, `zip`, `tt`), and rsync mode (`tt`)
  sends deltas against a signature of the whole file, so a large file
  cannot be fetched as several requests a cancel could fall between. Once
  read, the stop is immediate: the cancel goes out at once (the editor's
  output is not queued behind anything) and kitty drops the session, a
  next file already asked for included. The editor makes
  the wait as short as it can by reading fast (below) and says so: the
  hint is `Esc StopAfterFile` and the progress line "Esc stops after
  this file" while an upload runs (`xuUpload`, set by
  `xferStartedAs`). Downloads are unaffected: there the editor is the one
  sending, so its keys are not queued behind anything.
- **Speed.** The upload's hot loop is the base64 decoding of each data
  reply (`FileXfer.b64Decode`: four characters to three bytes through a
  256-byte table); the bit-at-a-time version held a session to about
  57 MB/s of payload and the editor to about 30 MB/s end to end. Measured
  with `docs/plans/bench/xfer_rate.py` (100 MB, a terminal that writes as
  fast as the pty takes it): 31 MB/s before, 158 MB/s after on a direct
  pty; 25 MB/s before, 42 MB/s after through ssh to 127.0.0.1 (ssh's own
  ceiling). With kitty 0.51.1 locally a 200 MB upload went from 12.2 to
  about 100 MB/s, so an Esc waits about 2 s instead of 17. Over ssh kitty
  itself is the limit, about 3 MB/s before and after: with ssh as its
  child it fills its 100 MB write buffer and then spends 65-80% of a core
  (the editor 6%, ssh 6%) moving it, so a stop during a big upload over
  ssh can take a minute (plan 0051, "Speed and stopping an upload").
- **Known limits.** kitty writes downloads in place, so a cancelled download
  can leave a partial file on that machine. Upload skips symbolic links,
  copies hard links, does not restore folder mtimes. rsync (delta) mode and
  tmux passthrough are not implemented. Verified with real kitty 0.51.1,
  locally and over ssh (plan 0051, "Verified against what"), against our
  emulation of kitty (`pty_transfer.py`, `FileXferSpec`), and, outside the
  repository, against kitty's own `file_transmission.py` (master and
  0.30.0) driven through the same scenarios.
