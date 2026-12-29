# Folder view (icons, thumbnails, breadcrumbs, search)

**Covers:** `src/Cmedit/DirView.hs`, `src/Cmedit/DirOverlay.hs`, `src/Cmedit/DirNav.hs`, `src/Cmedit/Icons.hs`, `src/Cmedit/Thumb.hs`, `src/Cmedit/QuickLook.hs`, `src/Cmedit/Preview.hs`, `src/Cmedit/InlineEdit.hs`, `src/Cmedit/GitStatus.hs`, `test/DirViewSpec.hs`, `test/DirNavSpec.hs`, `test/IconsSpec.hs`, `test/ThumbSpec.hs`, `test/QuickLookSpec.hs`, `test/FolderPolishSpec.hs`, `docs/plans/bench/pty_folderview.py`, `docs/plans/bench/pty_docthumbs_bench.py`, `docs/plans/bench/ThumbDocBench.hs`

A folder shown in the text area as a document: a header bar (`[‹][›]`,
breadcrumbs, search field, `[-][+]`), a counts line, and a grid of tiles
(or a details list), each an icon or a thumbnail over the file's name.
Opened only where `folderViewAllowed` (kitty graphics or sixel, and
`folder-view` on); the `--gui` window enables graphics by default. The explorer panel
is independent of it.

Modules: `DirView` (pure, cold: the model, **all geometry**, sorting,
marks), `DirNav` (pure, cold: history stops, path-field completion, host
check), `QuickLook` (pure) and `Preview` (IO: Quick Look loaders, document
thumbnails), `InlineEdit` (pure, cold: naming in place), `GitStatus`
(cold: badges), `Icons`, `Thumb`, and `DirOverlay` (driver: every
picture). The hub's handlers are in `Editor`/`EditorDoc`; the driver's
listings and upkeep jobs in `App`. Moving and copying (`FileOps`,
`FileCopy`), the tty file transfer (`FileXfer`, `XferEngine`) and the
safe-call I/O rules are in `file-transfer.md`.

History, decisions and measurements: plans 0047 (the view), 0050 (§1
moving files, §3 navigation, §4a Quick Look, §4b sorting and details, §5
naming in place and git, plus a review-fix section after each), 0051
(transfer) and 0049 (Full Graphics Mode, `--gui`). `pty_folderview.py`
has a scenario per gesture; the ones named below guard specific traps.

## Model (`Cmedit.DirView`)
- `DirView` is per document (`edDirView`/`docDirView`, through
  `captureDoc`/`restoreDoc`). The document has **no path** and an empty
  read-only buffer (`installFolderView`): nothing can save it, and the
  poll and the journal pass it by. `isPristine` is false for it, so
  opening a file pushes it into the zipper instead of replacing it.
- `dvEntries` is the whole listing (parent tile first, hidden files
  included, at most `maxDirEntries`); `dvShown` filters it or is the
  search's hits. `dirLoaded` drops a listing for another folder and keeps
  the selection by path, or on `dvKeep` (the folder we came up from).
- **All geometry is here** (`gridFor`, `tileRect`, `iconRect`, `tileAt`,
  `visibleTiles`, `headerGeom`, `headerHit`, `crumbsFor`), used by
  `Render`, the hub's mouse handling and the overlay alike, so a click and
  a picture can never disagree. Scrolling is by whole tile rows (`dvTop`).
  `crumbsFor` budgets each crumb *with* its following ` › `, so every
  separator (a trailing one too) fits and stays clickable.
- **Marks** (`dvMarks :: Set FilePath`, `dvAnchor`) keep three invariants
  through every update: they are a subset of the non-parent paths in
  `dvShown`; there is never exactly one (an update leaving one clears the
  set and moves `dvSel` to it, so marks and `dvSel` never disagree); and
  `dvMarkTotals` is **maintained with them** (every site emptying
  `dvMarks` sets `noMarkTotals`; ranges sum the slice they cut), so the
  status reads it in O(1). The anchor follows its **path** across a
  re-sort and a re-list. Search, navigation, type-ahead and a new
  placeholder clear marks; with marks, single-item actions are refused.

## Hub
- `handleDirViewKey` is the `FEdit` handler (before the image view's);
  `inlineKey` and `quickLookKey` are its first guards. Only Ctrl/Alt/F-keys
  fall through to `handleEditKey`; everything else is swallowed. A double
  click is `meClicks >= 2`, counted by the driver on the same cell.
- Read-only twice: `dirViewDisabledActions` pruned from the menus and
  refused in `runActionCore`, which reinterprets the rest through
  `dirFindCopy`: Find opens the search, Go to Line the path field,
  Cut/Copy/Paste are the file clipboard, Select All marks every tile; while
  a name is edited in place, all four act on its text. Ctrl+A is caught in
  both places so `MASelectAll` never reaches the hidden buffer. Scroll bar
  twice (`scrollBarInfo`, `scrollBarTo`, both in grid rows).
- Ctrl+1, Ctrl+2 and Ctrl+Shift+N arrive only under the kitty keyboard
  protocol, so hints and menu labels show them only when `edKittyKeys`
  (`layoutKeyFor`); without it the hint bar has a mouse layout button.
- `openDirCtxMenu` sets `edOpsFromDir`; the file prompts shared with the
  explorer (`opsSelected`, `opsDeleteTargets`, `explorerTargetDir`) read
  it, the explorer's prompts clear it, and `backToExplorer` returns focus
  to whichever raised them. Multi-open (`EffOpenMany`, ≤
  `maxDirMultiOpen`) loads one file at a time (`drvOpenQueue`).
- Delete: `opsDeletePrompt` snapshots the targets in `edDeleteTargets`, so
  confirming never recomputes them. `deletePaths` unlinks a symlink
  without following it, skips and reports missing paths, never stops at
  one failure, re-lists each parent once and prunes search hits. It runs
  in `perform`: a huge unlink holds the event loop (only that thread: the
  calls are safe).
- Search is the **Ctrl+P walk** (`EffQuickOpen`, same matcher and caps)
  rooted at the folder; results route by `edQuickGen` to the picker or
  the folder view.
- The search and path fields **own the clipboard keys**: Ctrl+V is
  `EffPaste` into the text, Ctrl+C/X copy the text, never files (a
  fall-through once moved a cut clipboard's files). F-keys keep their
  grid meanings in both (`dirFnKey`).

## Sorting, details list and status (plan 0050 §4b)
- Every folder-view listing is `App.listItemsE`: one `Term.listStat` per
  entry (a link to a folder is a folder) and each entry's own UTC offset.
- **Order** is per view (`dvSortBy`, `dvSortDesc`, `dvDirsFirst`).
  `sortEntries` ends with `natCompare` on the case-folded name, then the
  exact name, so the order is total. A truncated folder keeps its first
  `maxDirEntries` **by name**, then sorts, so a re-sort never changes what
  is listed. `dvResort old new` takes the view *before* the change (a
  placeholder moves with the order). Search hits keep relevance order.
- **Alt+Shift+S** (reverse) is the one Alt+Shift+letter with a meaning of
  its own: `Input.otherKey` maps kitty's Alt+Shift+letter to the capital,
  and `handleAlt`/`handleSearchKey` fold every other capital to its letter.
- **The details list is a `Grid`** (`grDetails`: one column of one-row
  tiles, icon box 2×1), so hit-testing, movement, the scroll bar, drop
  targets, auto-scroll, explorer sync, history and the overlay need no
  separate path; keep it that way. `detailCols` gives no columns under 6
  cells and every column ends inside the row; `iconFits` false keeps a
  tile in cells. The list has no thumbnails (`dirThumbWants`), Fine
  labels, zoom or badge pictures. A folder's size is blank (counting would
  read every subfolder); dates are locale-neutral.
- **Status.** `dirViewStatusFor` drops the date rather than cut the
  message on the left (`drawStatus` cuts messages, never the right zone),
  except the view's own "Folder <path>" note, which is cut instead.

## Navigation (plan 0050 §3; `Cmedit.DirNav`)
- **History.** A folder move is a `NavStop` with `nsDir = Just NavDir`
  (view's doc id, folder, selected path, `dvTop`). Every folder view has
  its own doc id (`freshDocId`), so Back returns to the very view it left,
  else another view of the folder, else a new one (`gotoDirStop`).
  `pushNavHere` is the one push, and a stop for the same spot (`sameSpot`)
  replaces the newest: refreshes, F5 and selection moves add no steps.
  Pushes happen in `dirViewGo` (every user move) and `openFolderView`.
  **Explorer-sync moves never push** (they use `dvGo`), or arrowing the
  tree would flood the trail. Search state is not part of a stop.
- `[‹][›]` light only when a stop is reachable (`navBack`'s own
  `navStopLive`). A stop whose folder has gone is skipped
  (`skipDeadStop`), said, and recorded on neither trail.
- **Path field** (`dvPathField`, via `MAGoToLine`). Tab's listing is
  `pfList` or `EffDirPeek` (`JDirPeek`, latest wins by `edDirPeekGen`);
  a failed listing is never cached; any edit cancels Enter's pending
  check. After a case-insensitive Tab the next is too (`pfFold`), or
  `Ab`→`abc` would narrow to lower-case names. Enter on a file goes to
  its folder and selects it, never opens it.
- **Crumb lists** (a separator click, Alt+Down) are a `CtxMenu` with
  `cxDrop`, so they draw and occlude exactly like a context menu.
- **Terminal coupling.** Follow Terminal Folder (`folder-follow-terminal`;
  the menus' toggle is session-only `edFollowOn`, never saved) moves the
  view only on an OSC 7 change in the same, active terminal whose host
  `DN.isLocalHost` accepts (none, `localhost`, `edHostName`): an ssh
  session's path is not followed even if it exists here. **A follow never
  lands under the user**: while `followHeld` (menus, dialogs, Quick Open,
  a drag or mouse selection, the fields, marks, an inline edit) it waits
  in `edFollowPending` and lands after the key that ends the hold. A
  follow from where the last landed (`edFollowAt`) replaces that step, so
  a chatty OSC 7 cannot evict the user's trail. **One way only**: the view
  never types `cd` into the shell (it may be running an editor or a
  half-typed command).

## Moving files (plan 0050 §1)
The run (flow, clash dialog, `FileCopy`, quitting) is in
`file-transfer.md`, "Moving and copying"; this is the folder view's side.
- **Clipboard.** `edFileClip` is global UI state (not in `Document`),
  filled from `dvSelectionPaths` or `explorerSelPaths`. `renamePaths`
  rewrites it (`clipRename`) and every folder view (`dvRetarget`, active
  and snapshots).
- **Drag** (`edFileDrag`). A press on a tile is `beginTileDrag`; its
  deferred click names the tile by **path** (gone after a re-list:
  nothing), and a release on the pressed tile is a click even if the
  press jittered. `fileDragMouse` owns every mouse event while a press is
  pending. `dropAllowed` refuses a dragged item, anything under one and
  their own folder. Ctrl at release copies. Esc cancels; any other key, a
  fresh press or buttonless motion ends the drag first, so it never
  reaches text selection. The wheel over the explorer scrolls its top only (moving its
  selection would move the view). The explorer is never a drag source.
- **Looks.** `dirTileLook` → `TileLook {tlSel, tlDrop, tlCut}` is the one
  answer for `Render` and `DirOverlay`; it is in the sixel tile key and
  `LabelSpec`, and a dimmed picture is its own `PicDim` key, so a look
  change re-sends exactly the affected tiles and the undimmed upload stays
  cached. Git-ignored tiles dim through `tlCut` too.

## Opening and the explorer
- `cmedit DIR` parks the folder in `edDirPending` until the DA1 reply
  (`applyReplyIO`, the fence), since the capability replies are not in
  before; `dirPendingResolved` then opens or drops it (`--gui` calls it
  before its first frame). Other opens are immediate when
  `folderViewAllowed`; a folder already showing is switched to.
- Listings are async (`JDirList` → `SMDirListed`), keyed by a per-path
  generation (`drvDirListGen`, also bumped by `refreshExplorerDir` and
  `pollFs`); `trySync` keeps a killed job from posting an empty listing;
  a cancelled one is asked again when the view returns to the front
  (`ensureDirViewLoaded`). `pollFs` watches folder views' mtimes in
  `drvDirViewMtimes`, apart from the explorer's map.
- **Explorer sync both ways, no ping-pong, no focus steal.** View →
  explorer (`syncExplorerToDir`) is pure when the ancestors are loaded,
  else a bounded `EffExplorerReveal`; the reveal after a listing runs only
  if the view still shows that folder and the explorer's selection has not
  moved meanwhile. Explorer → view (`syncDirToExplorer`) drives only the
  **active** document's folder view; folder rows select their tile in the
  parent, never enter. Containment is `Browser.isUnderDir`.

## Pixels (`Cmedit.DirOverlay`)
- `dirOverlayActive` (= `dirPixelsReady`): pixels, no whole-grid modal
  (dialog, browser, picker, search panel, loading), on sixel a known cell
  size, and in `--gui` Full Graphics Mode enabled. For graphical dialogs,
  `modalFrame` gives the renderer a copy with the dialog removed.
- **One occlusion predicate**, `dirTilePixels` (overlay active and no
  `dirOccluders` rect over the tile), for both `Render` and `DirOverlay`.
  Occluders: cell context menus (`ctxMenuGeom`), dropdowns
  (`dropdownGeom`), the path field's candidates, Quick Look's panel. An
  occluded tile is drawn in cells and left out of the overlay (kitty
  deletes its placements, keeps the upload; sixel returns its rect as
  damage and re-sends on uncover). A context menu drawn as a picture is
  not an occluder.
- **kitty.** Each distinct picture (icon per kind and box, thumbnail per
  file and box, label, dim/badge wrapper) is uploaded once and placed per
  tile (`kittyPlaceCells`, scaled to the cell box, so an unknown cell size
  still fits); scrolling only moves placements. At most
  `maxKittyResident` uploads, least recently placed freed; a wipe forgets
  all. Id ranges, disjoint from every other overlay so a stray delete
  cannot hit another's pictures: menus `2500000000..2600000000`, Quick
  Look `2700000000..2800000000`, tiles and labels `3000000000..4000000000`
  (`dirFirstId`; a label's placement id is its slot plus `labelSlot0`).
- **sixel.** A tile is re-sent when its picture, slot or look changes (a
  highlight repaints its cells, erasing the pixels), and its old and new
  boxes are returned as **damage** so `renderNow` blanks them first. sixel
  has no delete-all: whatever goes returns its box as damage.
- **Thumbnails** are lazy: the icon at once, the thumbnail when its job
  lands. `dirUpkeep` (from `renderNow`) runs up to `stripSlots`
  `JDirThumb` jobs for the visible tiles then the next screenful and
  cancels those scrolled away. WebP, JPEG XL, GIF (no reduced decode) and
  PDF/DOCX pages are heavy (`heavyThumb`): one at a time. `ddThumbs` is
  bounded by bytes *and* `maxThumbCacheEntries` (failures weigh nothing).
  Keyed by path, size and box: a file rewritten at the same size keeps its
  old thumbnail for the session (accepted).
- **Labels in CMeDit Fine** (`folder-font = fine`, `Render.dirPixelLabel`
  when Fine covers the name): split by the cell labels' rules, measured in
  the face that draws them (folders in Fine Bold). Labels and menus are
  rasterised only on a kitty upload miss or sixel resend, from the bounded
  `ddFontCache`; deliberately no host-side bitmap cache. sixel pictures
  are opaque on `ddTermBg`/`tcPalette` (OSC 11/4), else `termRGB`.
- **Graphical context menu** (`dirPixelCtxGeom`): only for menus opened
  from the folder view, with Fine covering every label and the box within
  `maxMenuPixels`; else the cell menu draws. It covers the exact
  `ctxMenuGeom` rectangle, so hit-testing and keys stay the cell menu's.
  kitty: `menuZ` (1), deleted on close without touching tiles; sixel:
  re-painted when a tile or cell under it changed (`Render.rectChanged`).

## Beside Full Graphics Mode and `--gui` (plan 0049)
The folder view owns its tiles, labels, Quick Look and graphical context
menu. Full Graphics Mode adds shared bars, explorer, scrollbars and
dropdowns. `dirPixelCtxMenu` prevents a second context menu from covering
the folder menu. Text row strips and zoom stay off, and mouse coordinates
remain in cells. In `--gui`, `nativeFolder` uses the same visible pictures
as the terminal. `GuiSurface` caches the visible rasters, invalidates rows
covered by changed or removed pictures and composites the affected strips
below popups. Turning off Full Graphics Mode in the window restores cell
tiles and disables thumbnail jobs. Kitty file transfer remains terminal-only.

## Icons, thumbnails and document thumbnails
- Icons are our own SVGs (no `<text>`: lettering is paths), rasterised by
  `rasterVec`. `Thumb` decodes at the smallest scale the format allows
  (its header has the paths) and never upscales; `maxThumbBox` is 4096.
- **Document thumbnails** (`Preview.docThumbnail`; same slots and cache):
  PDF and DOCX page 1, EPUB cover, ODF/OOXML embedded previews, prose as a
  mini page (code keeps its icon). Every loader opens regular files only
  (`onRegular`: a FIFO is never read), stays inside the readers' caps and
  returns `Left` for anything else, so the tile keeps its icon.
- **PDF budgets** (`Preview.PdfLimits`): thumbnails and Quick Look have
  their own file, decoded, token and **page-command** caps
  (`PR.reMaxCmds`), below the PDF view's. A page cut short
  (`PR.pageCutShort`) is `Left`, never half a picture. The command cap is
  the one that matters: images charge pixels/16 tokens, so no token cap
  tells a scan from a page of 400 000 strokes.
- **A thumbnail job must not stall the UI.** A loop that allocates nothing
  holds every thread at the next GC: `RasterPrescale` reaches a safe point
  per source row (`rowSafePoint`, a tiny allocation) and `PdfImage` is
  built with `-fno-omit-yields`. **Never an explicit `yield` per row**:
  jobs are pinned (`-qm`), so beside a busy thread the loop advanced one
  row per competitor timeslice (0.65 s → 244 s). Measure new decode paths
  with `ThumbDocBench --phases` and `--contended N` (about N+1 times, not
  more) and `pty_docthumbs_bench.py`.

## Quick Look (plan 0050 §4a)
- **State.** `edQuickLook` is global UI state tied to the view it opened
  in (`qlDoc`, `qlDir`; `activeQuickLook`). `qlGen` numbers the session
  (each Space), so reopening re-reads; stepping keeps it. **Any change of
  the active document closes it** (`restoreDoc`, `pushActive`,
  `freshDocId`): `edDocId` alone cannot tell, since a file loaded after
  `pushActive` keeps the slot's id.
- **Keys** (`quickLookKey`): arrows, Home/End and type-ahead run the
  grid's handler and restore the panel; F10 and Alt+menu letters keep it
  under the menu (`keepForMenu`). **Any other key it does not own closes
  it and does what it does in the grid** (Ctrl+1/2, Alt+S, F5, Delete,
  Shift+F10); add no special cases. `quickLookStep` runs after every key
  and when a listing lands: the preview is tied to the selected **path**,
  and closes when the view leaves the front, the folder changes, a field
  has the keys or the focus leaves (a menu or dialog over it is fine).
- **Geometry** (`QL.qlGeom`, for Render, clicks and overlay): every row
  under the header (the details list's column headers too), full width.
  The panel is in `dirOccluders`, so tiles under it drop out the usual way.
- **Loading is keyed by request.** The hub only states `quickLookWant`
  (path, kind, page, body size, session); `quickLookUpkeep` serves it from
  `ddQLCache` (≤ 8 answers, ≤ 64 MB) or starts one `JQuickLook` job,
  cancelling any other, and lands an answer only for the current want. No
  `Effect`, so a stale answer cannot land. `qlSession` empties the cache
  and drops the kept PDF when no panel shows, and runs again right after
  a cancelled job is killed, so a job cannot leave a document behind a
  closed panel.
- A page turn reuses the parsed PDF in `ddQLPdf` (`pePdfKeep`, keyed by
  path, size and session). **Only Quick Look's jobs get `pePdfKeep`**;
  thumbnail jobs use `previewEnvFor` and neither use nor clear it.
- `quickLookLoad` forces the whole answer inside its `trySync`; failures
  are `QBError`s worded by `friendlyIOError`, never an exception or path.
- **Pixels.** kitty: z = 0, unplaced under a cell menu
  (`quickLookPixels`), freed (`a=d,d=I`) on a text answer or close, even
  with the view gone. sixel: its rect returned as damage when it goes.

## Naming in place (plan 0050 §5; `Cmedit.InlineEdit`)
F2, Ins and Ctrl+Shift+N (and their menu rows) turn a tile's label into a
field. `edInline` is global, tied to a document id and folder
(`activeInline`). Starting one closes Quick Look, so they never share Esc.
- **A new item is a placeholder** (`dvPhantom`) in `dvShown`, so render,
  hit-testing and the overlay agree; never counted. Its place uses
  `sortEntries`' own `sortKey`/`keyCompare` (as the newest, empty entry),
  by binary search (`phantomAt`), never stored; `indexOfPath` checks the
  selection before scanning (a scan doubled a keystroke at 20 000
  entries). **Nothing is created until commit**, so Esc leaves nothing.
- `EditorState.inlineFieldRect` is the one rectangle (first label row; the
  Name column in the details list) for Render, `inlineMouse` and the
  caret; `dirPixelLabel` is false for that tile.
- **Keys.** Only Enter, Tab/Shift+Tab and a press outside commit; Esc
  cancels. Every other key the field does not use is **swallowed** (F5,
  PgDn, Alt+S, Ctrl+1/2, Ctrl+S/O/Q…), so no shortcut renames a file as a
  side effect. F10 opens the menus without committing, and Edit ▸ Cut/
  Copy/Paste/Select All act on the field, so the hint's F10 stays.
- **Focus elsewhere suspends, never commits** (`inlineStep`): the menu
  bar, a dialog (async ones too), the explorer or a panel pause the edit.
  The view moving on cancels it with a status; so does the file vanishing
  (`inlineVanished` on a listing, `inlineGone` on the driver's answer).
  `followHeld` includes `edInline`.
- **Commit.** An unchanged field (`ieUnchanged`, against the field's own
  initial text, not the path) just closes, so a non-UTF-8 name is never
  renamed to its U+FFFD form; the commit carries the listed `iePath`.
  `validateName` holds the POSIX and Windows name rules.
- **A rename never replaces.** The driver compares identities
  (`Term.pathIdentity`: device and inode by `lstat`; volume serial and
  file index on Windows). `InlineEdit.renameCheck` allows a free name
  (`renameNoReplaceSafe`) or a case-only change of the **same file**
  (`renamePathSafe`). Anything else is "that name is taken": a distinct
  `Notes.md` beside `notes.md`, a hard link under another name, and a
  case-only rename between two hard links of one file (the listing has the
  new spelling as its own entry), where rename(2) would succeed and do
  nothing. New items use `createDirectory` or `rawCreateNew` (`O_EXCL`).
  PTY `inline_case_clash`, `inline_badname`, `inline_keys`,
  `inline_vanish`.

## Git status badges (plan 0050 §5; `Cmedit.GitStatus`)
`folder-git` (default on). `gitUpkeep` asks for the folder in front when
its key `(folder, listing generation, gdBump)` changes: a re-list moves
the generation; a save bumps `gdBump`, as does the poll when git's `index`
mtime moves (`gmIndex`, from `rev-parse`, so worktrees and submodules
refresh too). One `JGit` job, latest wins (a superseded git is stopped);
an `SMGitStatus` for any other key is dropped, and `dvSetGit` keeps it
only on a view of that folder.

The job: `findRepoRoot` walks up for `.git` (no process outside a work
tree or inside `.git`), then `git rev-parse --show-toplevel
--absolute-git-dir` (the prefix is computed against git's canonical
root), `git config -z --show-scope --includes --get-regexp '^filter\.'`
and `git status --porcelain=v1 -z --ignored=matching
--untracked-files=normal --ignore-submodules=all --no-renames -- .`. Each
run: stdin closed, stderr drained, `gitTimeoutUs` (5 s), stdout up to
`maxGitOutput` (16 MiB, then stopped, what came kept). A timed-out status
is retried once, only when git runs capped through `sh` (an uncapped
retry doubles a runaway) and only on a repository root's first real
timeout of the session (`gdRoots`; a superseding kill does not count).

### Trust model
**Opening a folder must never run code the folder supplies.** `git status`
can run the repository's clean/smudge and `process` filters,
`core.fsmonitor`, hooks (`post-index-change`) and submodules' config.
System, global and command-line config is the user's and trusted
(including a repository's `.gitattributes` routing to a filter the user
configured globally, such as `lfs`); local and worktree scope and what they
include is not. Every vector is switched off on the command line, which
outranks the repository:
- `-c filter.<name>.clean= -c …smudge= -c …process= -c …required=false`
  for every configured filter name (`untrustedFilters`; git runs a filter
  only when its command is non-empty). A name is passed only if every byte
  is an ASCII letter, digit or one of `._+@/-`: arguments are re-encoded on
  the way to git (locale on POSIX, CreateProcess quoting on Windows), and
  `é` arrived as another filter's name while the real one ran. Any other
  byte, or more than 64 names: **no status** (fail closed).
- `core.fsmonitor=` (empty, not `false`: before git 2.36 the value was a
  hook path); `--no-optional-locks` and `GIT_OPTIONAL_LOCKS=0` (no index
  write, no index hook); `core.hooksPath=/dev/null` on POSIX;
  `--ignore-submodules=all`, `submodule.recurse=false`,
  `status.submoduleSummary=false` (no submodule is entered or badged);
  `--no-renames` (no diff machinery, no textconv);
  `safe.bareRepository=explicit`; `--no-pager`.
- Environment: `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`,
  `GIT_COMMON_DIR`, the object-directory variables, `GIT_PAGER`, `PAGER`
  removed; prompts, transports (`GIT_ALLOW_PROTOCOL=cmedit-none`) and
  lazy fetches off.
- `findGit` searches only the absolute directories of `PATH` (Windows
  would search the current, untrusted folder first). git's own
  `safe.directory` refuses another user's repository.
- Accepted: someone writing `.git/config` between the filter read and the
  status could add an unknown filter; that writer is the user anyway.
- Guards: `FolderPolishSpec`'s hostile repository and PTY `git_hostile`,
  each checking that plain git *does* run the planted commands.

### Bounded resources
- A repository can make git read an endless file (`core.attributesFile =
  /dev/zero`, a FIFO include). On POSIX git runs under `sh -c 'ulimit -v
  N; exec "$0" "$@"'` (`capScript`; `sh` found like git) with
  `gitAddressSpaceKiB` (1 GiB), `MALLOC_ARENA_MAX=2` (glibc's per-thread
  arenas otherwise fail big repositories under the cap) and small pack
  windows. `-c core.attributesFile=` is **not** used: it would drop the
  user's own global attributes. Windows has only the timeout and output
  cap.
- A timeout, the cap or a superseding request stops git's process group
  (`Term.killProcessTree`: TERM, KILL after 0.3 s; Windows kills git only).
- Output is never decoded whole: `parsePorcelainZ` yields `ByteString`s,
  `gitMarksFor` filters by prefix as bytes, folds strictly to one entry per
  tile (`BS.copy`'d) and decodes only tile names.
- **At exit** `gitShutdown` (chained with `finally` after
  `signalFileOpStop` and `xferShutdown`, so a failing step cannot skip it)
  kills a running `JGit` from its own thread and waits at most
  `gitKillWaitUs` (0.6 s), and not at all with no job running (one killed
  before it began never fills `gdDone`). PTY `git_exit`, `git_dos`.

### Drawing
The badge is **part of the tile picture** (`PicBadge` in the key: one
placement per tile, no z order), else a cell letter; in the details list
always a letter beside the icon. Ignored tiles dim instead. Colours from
`resolvedTheme` (`Render.gitBadgeColor`).

## Type-ahead
Each letter bumps `edTypeAheadGen`; the event loop keeps one timer per
generation (`typeAheadUs`, 1 s, kept across wake-ups like the animation
timers) and `typeAheadExpire gen` clears only if no newer letter came.
While one runs, `.`, `+`, `=`, `-` and Space are part of the name (also
over Quick Look); Esc only ends it.

## Esc and quit with background work (plans 0050 and 0051)
A move or copy (`edFileOp`) and a transfer (`edXfer`) are independent
jobs and may run at once. **One Esc does one thing, the closest first.**
In the grid: cancel an inline edit → end a type-ahead → close Quick Look →
clear marks → close the search → stop the move or copy
(`fileOpStoppable`) → stop the transfer (`xferEscCancels`, false while a
stoppable run exists) → call off a cut → clear the status. The path field,
a breadcrumb list or context menu, a dialog and a tile drag take Esc
first. In the explorer: the run → the transfer → leave the panel. Nowhere
else does Esc touch a run.

Whether Esc reaches the work is one predicate,
`EditorState.workEscContext`; `fileOpEscStops`/`xferEscCancels` build on
it. The hint bar shows at most one stop button, the one the next Esc
presses (`Esc Stop`, `Esc StopTransfer`, `Esc StopAfterFile` during an
upload), first in the row, and a click on it goes through `dispatchKey`.
Context menus put **Cancel Move or Copy** and **Cancel Transfer** at the
top (`workCancelItems`), naming `Esc` only when the same predicates, asked
with the menu closed, hold. A held follow can land after an Esc that ends
the hold; the next Esc continues the order in the new folder.

Quit asks once (`workQuitGate`); the teardown is in `file-transfer.md`,
"Quitting and teardown".

## File transfer over the tty
The protocol and engine are in `file-transfer.md`, "File transfer over the
tty (OSC 5113)". The folder view's side: the menu rows (`xferGroup` in
`dirCtxEntries`) exist only when `xuOK` (kitty ≥ 0.30 by XTVERSION).
**Drop to upload**: a bracketed paste reaching the *grid* that is nothing
but absolute paths, none existing here (`EffXferDropCheck`), offers
"Upload N items here?". The path and search fields take a paste as text
first, a tile drag owns every key, and Ctrl+V is never a `KPaste`, so a
path typed or pasted into a field never raises the offer.
