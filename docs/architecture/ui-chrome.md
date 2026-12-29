# UI chrome: scroll bars, explorer, browser, config & settings, menus, editing features, themes

**Covers:** `src/Cmedit/Browser.hs`, `src/Cmedit/Menu.hs`, `src/Cmedit/Dialog.hs`, `src/Cmedit/About.hs`, `src/Cmedit/HelpCard.hs`, `src/Cmedit/Manual.hs`, `src/Cmedit/ConfigFile.hs`, `src/Cmedit/Syntax.hs`, `src/Cmedit/History.hs`

The chrome and the small pure features around the views: scroll bars, the
Open browser and explorer (`Cmedit.Browser`), config/recents
(`Cmedit.ConfigFile`), Settings (`Cmedit.Dialog`), menus (`Cmedit.Menu`),
themes, About/help/manual, and highlighting (`Cmedit.Syntax`).

## Scroll bars
- The right column is reserved per `scrollbar-vertical` (`cfgScrollBarV`,
  default on): `computeLayout` folds it into `loVBarW` (1/0) once;
  `csvViewportFor`/`searchRegion` subtract that, never a literal 1. Reserve
  on *config*, never *content*, else wrap width oscillates with height.
- `scrollBarInfo` returns `Nothing` when off, disabling drawing and
  `scrollBarPress`/`scrollBarTo` together. `scrollBarInfo`/`scrollThumb`
  (EditorState) are shared by `Render.drawVScroll` and the hub;
  `edScrollDrag` swallows the mouse mid-drag. Under wrap the bar counts
  buffer lines, not visual rows, deliberately (O(1) on huge files).
- Horizontal (`scrollbar-horizontal`, `cfgScrollBarH`): a row above the
  status bar (`loHBarRow`) only when the view scrolls sideways (CSV, or
  unwrapped non-image text) and search isn't showing.
  `hScrollBarInfo`/`Render.drawHScroll`/`edHScrollDrag` mirror the
  vertical set. Track: `loTextLeft` (CSV: past the row gutter) to one short
  of the corner if `loVBarW` is 1. CSV drag is cell-granular
  (`Csv.csvXOff`); keys stay column-aligned.

## Browser and explorer (`Cmedit.Browser`)
- Open dialog (`FBrowser`): a lazy tree; listings round-trip
  `EffBrowse`/`EffListDir` → `startBrowser`/`browserLoaded`; nodes are
  addressed by path. `edBrowserPick` (Open Folder): Enter on a dir emits
  `EffExplorerOpen`.
- Explorer (`edExplorer`, `FExplorer`): same model
  (`mkBrowserNoParent`), separate from `edBrowser`;
  `EffExplorerOpen`/`EffExplorerList` → `explorerStart`/`explorerLoaded`.
- **Every text/CSV/image draw and mouse hit-test must offset by
  `loContentLeft`**: the panel shifts the document right (`sidebarWidth
  ed`; `loTextLeft = loContentLeft + gutter`). 0 with no folder open.
- Panel state is global (like `edBrowser`/`edMenu`): never in `Document`.
- `edSidebarDrag` (divider), `edExpCollapsed` (one-column strip; Ctrl+B
  expands and focuses from anywhere), `✕` → `DKConfirmCloseFolder`.
  `fileMarkFor` (open/active/`●`/`◆`); `Render.fileKind` type tint applies
  only to *unopened* files, state colours win.
- Self-refresh: expanding always re-lists. `App.pollFs` (2 s focused, plus
  focus-in) re-lists only expanded dirs whose hi-res mtime moved against
  `drvDirMtimes` (recorded before every listing).
- All listings land via `Browser.mergeChildren` (via
  `Editor.mergeKeepSel`), keeping expanded subtrees and re-anchoring the
  selection by path. Never call `fillChildren` directly, or a refresh
  collapses the user's subtrees.
- File ops: Ins/Ctrl+N `DKNewPath` (trailing `/` = folder), F2 `DKRename`,
  Del `DKConfirmDelete`. Delete snapshots its exact target path(s) in
  `edDeleteTargets` when the dialog opens (cleared on close/cancel) so
  confirm deletes only what the dialog listed; Create/Rename derive from
  the selection at confirm. `EffDeletePath`/`EffDeletePaths` share
  `deleteOnePath`/`deletePaths` (unlinking symlinks without following or
  recursing into target directories, skipping and reporting missing paths,
  continuing past errors with `"Deleted N of M; could not delete X: reason"`,
  and pruning deleted paths from folder-view search results).
  `EffCreatePath`/`EffRenamePath`/`EffDeletePath*` re-list affected parents
  (`refreshExplorerDir`) and select the result; `renamePaths` prefix-rewrites
  docs/recents/nav stops. Focus returns via `backToExplorer` (Esc too,
  `cancelDialog`).
- Cut/Copy/Paste (plan 0050; the machinery is in `file-transfer.md`,
  "Moving and copying"): Ctrl+X/C/V with `FExplorer` focus (`explorerClipKey`)
  and the context menu's Cut, Copy, Paste / "Paste into Folder" (and
  "Cancel Move or Copy" while a run is active) share the global
  `edFileClip` with the folder view. Paste targets `explorerTargetDir`.
  Esc in the explorer stops a running move or copy (not one already
  stopping), then a running transfer (plan 0051), before it leaves the
  panel.
  Cut rows are drawn dim; a folder row under a folder-view drag is the drop
  target (`explorerDropRow`, find-match colour). The explorer is a drop
  target, not a drag source. `renamePaths` also retargets folder views and
  the file clipboard. `deleteOnePath` now lives in `Cmedit.FileCopy`.
- Context menu (`edCtxMenu`, right-click or Shift+F10): global UI state, no
  `Focus` of its own. While it is `Just`, `dispatchKey` hands *every* key to
  `handleCtxMenuKey` first. It carries no path: a right-click selects the
  row, and `runCtxAction` acts on the selection, reusing the key prompts
  above. `ctxMenuGeom` (EditorState) is shared by `Render.drawCtxMenu`, the
  hit-test, and the folder view's graphical context menu
  (`dirPixelCtxGeom` / `dirPixelCtxMenu` / `DirOverlay.ctxMenuSpec`). Only
  context menus opened from the folder view itself (`edOpsFromDir`) are
  graphical (suppressing `drawCtxMenu` and painting a CMeDit Fine picture
  over the exact same cell box on pixel terminals when `folder-font = fine`;
  see `folder-view.md`); the explorer's, terminal panel's, text, and image
  context menus stay cell menus and partially occlude only the folder-view
  tiles they overlap (`dirOccluders` / `dirTilePixels`; see
  `folder-view.md`). Selection syncs bidirectionally with the active folder
  view (`syncDirToExplorer` / `syncExplorerToDir`, `EffExplorerReveal`),
  without stealing focus or ping-ponging (folder rows select their tile in
  the parent rather than entering). Reload is `MARevert` after `switchToFile` (so the per-view
  guards and the unsaved-edits prompt apply); it is offered only for an open
  file. `EffDuplicatePath` copies a regular file to the first free
  `duplicateName`.
- The text area reuses the same menu (`openTextCtxMenu`): a right-press on
  the text selection (`onTextSelection`, end exclusive; it wins over the
  URL right-click and does not touch the selection), or Shift+F10 with a
  selection (anchored at the caret via `posScreenCell`; without one
  Shift+F10 stays the menu bar). Only in `plainTextShowing`: the other views
  fall through to `handleEditKey` with a hidden buffer. `CxCut`/`CxCopy`/
  `CxPaste` run `MACut`/`MACopy`/`MAPaste` through `runAction`, so the view
  guards apply (Paste replaces the selection, as Ctrl+V); Cut and Paste are
  left off a read-only buffer.
- With no selection, a right-press on the caret cell (`onTextCaret`; the
  first right-press is an ordinary click that put it there) emits
  `EffPasteMenu`: the driver reads the clipboard as `EffPaste` does and
  replies via `pasteMenuReady`, which opens a one-row Paste menu only for a
  non-empty clipboard and only if the caret context still holds. Choosing
  it is `MAPaste` (a second read). The pure core cannot see the system
  clipboard, hence the round trip.
- Image edit mode reuses the same menu (`openImageCtxMenu`, right-click on
  the canvas or `Shift+F10`): offers pruned Undo/Redo with step labels
  (e.g. `Undo Heal`), point actions (`Set Source Here`, `Pick Colour Here`)
  when right-clicked on the picture, `Clear Source` when a source is set,
  Crop / Rotate / Flip / Resize, Copy / Save / Save As, and Done Editing; in
  crop mode it offers Apply / Reset / Cancel Crop and Done Editing. Every
  entry routes through `runAction` (via `CxAction`) or the same model
  helpers so all guards apply. `imageOverlayWanted` checks
  `isNothing (edCtxMenu ed)` so the pixel overlay drops to the cell fallback
  while the context menu is open and never occludes it.

## Config & recents (`Cmedit.ConfigFile`)
- Leaf module (no Cmedit imports) so `Editor` imports it cycle-free. Owns
  `Config`/`defaultConfig` and pure parsers for `~/.config/cmedit/config`
  (`key = value`; bad lines become one-time warnings) and
  `~/.config/cmedit/recent` (`line:col:path`, newest first, capped).
- `main` loads config *before* CLI flags, so flags win.
- `edRecent` is global: `touchRecent`/`recordRecent`; `doClose` records the
  cursor, `setLoaded` restores it (`restoreRecentPos`); `MARecentFile`
  spliced above Exit by `entriesFor`. Persist only when *path order*
  changes (not cursor moves), plus on exit via `recentsForPersist` in a
  `finally` (SIGTERM counts).
- **Adding a config key** = extend `Config`/`applyKey`/`configFields`/
  `configKeysHelp`, one `settingsSpec` row, one `applySettingRow` case.

## Settings dialog (`DKSettings`, Ctrl+,)
- Generic choice rows (`Dialog.Choice`: label, values, index, section
  header, hint). Focus: fields → options → choices → buttons. Enter does
  *not* confirm on a choice. Every change goes through `choiceChanged`;
  renderer and mouse share `choiceCols` and its narrow graphical variant
  `choiceControlCols`. In Full Graphics Mode on/off choices are switches.
  Clicking a multi-value label's value or pressing Alt+Down opens a list.
  `edChoiceDrop` stores only the highlighted index. `choiceDropdown` supplies
  the visible range and hit box. Esc discards the highlight, while Enter
  or a click applies the selected value through `choiceChanged`.
- `EditorEdit.settingsSpec` is the **single source of truth** for row k;
  `Editor.applySettingRow` interprets the same indices, updating config AND
  live mirrors (wrap, line numbers, whitespace, CSV freeze).
- `openSettings` reconciles session toggles *into* `edConfig` (rows show
  effective values) and stashes it in `edSettingsStash`; Cancel/Esc
  re-applies it through `applySettingRow`: one path for apply and revert.
- Save: `EffSaveConfig` → `ConfigFile.updateConfigText`: in place, every
  duplicate rewritten (the parser's last line wins), `#` comments and
  unknown lines kept, absent keys appended only when non-default.

## Menus
- Always use `Editor.entriesFor ed mi`, never `Menu.entriesOf`, or the
  dynamic menus break. `entriesFor`/`pruneEntries`: Window from open files;
  Table View only for `.csv`/`.tsv`; Delete only with a selection; Revert
  only when `revertAvailable`; Save All only with >1 file and unsaved
  edits it would write (`saveAllDocs`: never an edited picture); the
  image view drops `imageDisabledFind`. A bitmap picture drops
  Cut/Paste/Select All (`dropPictureText`) and keeps **Edit Image** only
  when `imageEditable` (`dropEditImage`); `relabelEntry` turns Copy into
  **Copy Image** and Edit Image into **Done Editing** while the mode shows. While editing, the Edit menu also exposes Crop, Rotate Left/Right/180°, Flip Horizontal/Vertical and Resize… (`dropImageEditActions` prunes them otherwise).
- `runAction` guards the same actions so shortcuts (Ctrl+F/R/G, F3) are
  inert too. It first settles a picture's drawing in progress
  (`editSettle`; not for Undo). On a bitmap, `pictureAction` intercepts
  Undo/Redo (the edits': annotations and crops), Copy (Copy Image), Save
  and Save As (picture writes, a pending crop applied first) before
  anything else, and turns the text-only ones into
  a note.
- **Image edit toolbar** (`Render.drawEditToolbar`): a row in `thMenuBar`
  under the menu bar (`loToolRow`), painted across the whole row (over the
  explorer panel and the scroll-bar column too), laid out from `loTextLeft`
  by `ImageEdit.toolbarLayout`, which clicks and the pointer shape share
  (`toolbarHit`: a hand over a button). The active tool and the fill toggle
  draw in `thMenuActive`; swatches are true-colour cells, the selected one
  marked `‹›`; the `#` well holds the custom colour (painted in it once
  there is one: a click picks it, or edits it when it is already current),
  so picking a colour never changes the bar's width; the tool letters (the
  shortcuts) are underlined. The status
  bar describes the tool in use; the hint bar lists the mode's keys (a
  message being typed has its own, and so does a crop frame: `A+drag`
  Turn, the fallback for turning it when no room shows outside its
  corners, see `images.md`), and outside the mode a picture's hint
  bar offers `E Edit` only when `imageEditable`. While a crop frame is
  up the row is the crop bar instead (see `images.md`, "Crop and
  straighten"): its "Crop" label and Apply (the default, Enter) in
  `thMenuActive`, Cancel plain, the angle readout at a fixed width. `[RO]` is not shown on an
  imageEditable picture. Custom colour: `DKAnnoColor` (`mkAnnoColor`, a hex
  field; a bad value keeps the dialog open).
- **The View menu's two families.** The folder view's rows (Follow
  Terminal Folder, Details/Icons View, the four Sort by rows, Reverse
  Order, Folders First: `folderViewActions`, plan 0050) show only with a
  folder view in front (`dropFollow`); plan 0049's Full Graphics Mode
  (`MAToggleGraphicsMode`, `&G`) shows on kitty with a known cell size
  (`dropGraphicsMode`) and Prose View (`&V`) only for plain-text documents
  (`dropProseMode`). So in the folder view Prose View is pruned and
  Re&verse Order keeps its `v`; Full Graphics Mode stays (a global toggle:
  it changes text documents, not the folder view, which keeps its own
  pictures and cell chrome). Neither family adds a Settings row or hint;
  `nEditingSettings` is unchanged by plan 0049 (its keys are config-file
  and command-line only).
- Mnemonics: `&` in titles and items (`F&ind`). `parseMnemonic`,
  `menuTitleDisp`, `menuAccelFor` via `mnemonicChar`. Bar geometry uses the
  display title, never raw `menuTitle`.
- Menu and Dialog are Editor-independent data: never import `Editor`.

## Hint bar (bottom row)
- **One list, one layout.** `EditorState.hintItems ed :: [Hint]` (key
  text, label, `hintPress :: Maybe Key`) is the bar for the focus and the
  view; `hintLayout width` places it (from column 1: key, a space, the
  label, two spaces; measured with `strCells`, so `↵`/arrows are one
  cell and a wide glyph two; an entry the row cuts keeps only the cells
  that show, one starting past the edge is dropped). `Render.drawHints`
  draws exactly that and `hintHit` presses exactly that (only over drawn
  cells, and only when the whole key text is drawn: a cut `F1` of `F10`
  presses nothing), like `toolbarLayout`/`toolbarHit`.
- **A click is the key.** The hub's `dispatchKey` checks `hintPressAt`
  after the drags that own the mouse (image edit stroke, panel width,
  pan, scroll bars, CSV column/row) and re-dispatches the hint's key, so
  it meets every guard the key does (`update`'s loading and busy holds
  come first, then the completion popup, read-only views, the crop
  frame's own keys). Left press only, as on the status and menu bars;
  releases and motion go on as before, so a zoom box or a text
  selection released over the bar ends there without pressing anything.
- **`hintsTakeMouse`**: the bar shows, the focus is `FEdit`, `FSearch` or
  `FExplorer` (the views whose keys it lists), no context menu, no load
  or picture write, and no drag in progress (`edMouseSelecting`, panel,
  scroll bars, pan, CSV drags, `editDragging`, an image zoom box `idDrag`,
  a page box `pvBox`). With a menu, dialog or the Open browser up the
  press goes to their handler: a click elsewhere, which closes the menu.
  `pointerShapeFor` shows the hand over a pressable hint on the same
  predicate. There is no hover highlight: no chrome has one.
- **Adding a hint**: give it the `Key` the input parser produces (Ctrl+x
  `KCtrlChar 'x'`, Alt `KAltChar`, Alt+Bksp `KAltChar '\DEL'`, F-keys
  `KFn n noMods`, Ctrl+PgUp `KPageUp` with `modCtrl`, Ctrl/Shift+Enter
  `KModEnter`); gestures (`drag Draw`) and key groups (`[ ] Page`, `+-`,
  `PMLAROTN`) are `Nothing`. A clickable hint whose key does nothing in
  its view is a lie the click exposes: fix the handler (the image view
  ignored Ctrl+PgUp/PgDn although the SVG bar offered `^PgUp`).
- Explorer and folder view list `^X Cut`, `^C Copy` and, only while the
  file clipboard holds something, `^V Paste`; while a move/copy runs and
  Esc would stop it (`fileOpStoppable`; in the folder view only with no
  marks and no search open, as those take Esc first) they lead with
  `Esc Stop`.
- The folder view's grid lists `A+← Back` only while there is somewhere
  to go back to, and `^L Path`; with the path field open the bar is the
  field's (`Tab Complete`, `↵ Go`, `↓ List` until a list shows, `Esc`
  Cancel or Close list). It also lists `A+S Sort` (not over search
  results, which keep their relevance order) and the layout it would
  switch to (`^2 Details` in the grid, `^1 Grid` in the details list)
  under the kitty keyboard protocol (`edKittyKeys`). A legacy terminal
  sends `1` for Ctrl+1 and NUL for Ctrl+2, so there the key text would
  name a key the user cannot type: the entry stays, as a button for the
  mouse, with a picture for its key text (`☰ Details`, `⊞ Grid`; both
  one cell, East Asian width neutral) and the same `KCtrlChar` press,
  which the grid's handler acts on however it arrives (the menus'
  "Ctrl+1"/"Ctrl+2" labels are still dropped, as New Terminal's is);
  `+ Bigger`/`- Smaller` only in the grid, as zoom does nothing in the
  list.
- The image view's `a` hint names the view the key goes to on a pixel
  terminal (`picViewHint`, see `images.md`).
- While a file transfer runs, the explorer and the folder view show `Esc
  StopTransfer` exactly when Esc would cancel it (`xferEscCancels`: not
  with marks, a search or the path field to close first, not while a move
  or copy that Esc stops first runs, not once cancelling); the Esc clause
  is in `dispatchKey`, so the hint is a working button. During an upload
  it reads `Esc StopAfterFile` (`xferStopLabel`): kitty queues the file's
  data ahead of the key, so the stop lands after that file. At most one stop
  button shows, first in the row: `Esc Stop` (the run) or `Esc
  StopTransfer`. The context menus drop their transfer rows for **Cancel
  Transfer** at the top, under **Cancel Move or Copy** when both run
  (`folder-view.md`, "Esc and quit with background work").
- Check: `test/HintBarSpec.hs`; `docs/plans/bench/pty_hints.py click`,
  `dragown`.

## Terminal panel

The panel of terminals under the document has its own note:
[`terminal.md`](terminal.md). It uses this note's pieces as a client:
its menu (`Te&rminal`, pruned by `entriesFor`), its config keys
(`terminal-*`, with Settings rows), its hint-bar entries and its
scroll bar follow the rules above.

## Stale files & Revert
- Docs record disk mtime (`edDiskMtime`/`docDiskMtime`). Opening a menu
  emits `EffStatFile` → `noteDiskMtime` → `edDiskChanged`. `App.pollFs`
  (`fsPollDelayUs`, plus focus-in) stats every open doc → `noteDiskMtimes`.
- `MARevert` → `EffRevert` → `revertLoaded` (confirms if dirty).
- **Auto-reload** (`auto-reload`, `cfgAutoReload`, default on, Settings row
  19). `autoReloadWant` (pure): active doc clean, flagged, not loading, in a
  view over a live buffer (text, CSV table between cell edits, buffer RTF,
  SVG source); bufferless views keep Revert. The driver's
  `maybeAutoReload` runs after `pollFs` (`FsTick`, passing `True`) and
  after every key batch (focus-in, a switch to a doc flagged while
  inactive). `drvReload` (`ReloadState`) holds the progress: the file must
  be quiet (mtime ≥ `reloadQuietS` old, or same mtime+size as the last
  look, re-polled after `reloadRecheckUs`), then a `JReload` job reads it
  and posts `SMReloaded`; a read whose mtime moved is dropped and retried.
  `RGaveUp` (now binary, over `maxOpenBytes`) is re-tried only from the
  poll once the mtime moves, so keystrokes never re-stat or re-read.
- `autoReloaded` re-checks `autoReloadWant` on arrival (typing meanwhile
  wins). Identical bytes only move the baseline. Otherwise the old buffer
  becomes one undo step with **`usReload`** set; `undo`/`redo` carry the
  marker across. **History before the previous `usReload` step is cut**
  (`Seq.takeWhileL`): a reloaded buffer shares nothing with its
  predecessor, so each such step is a whole copy of the file. CSV uses
  `Csv.reloadView` (one undo grid, older table history dropped for the same
  reason). Caret clamped; on the last line of a file that grew it follows
  the end. `noteDiskMtimes` skips its Revert hint when a reload will follow.
- Re-opening an open file switches to it (`setLoadedNew`/`imageLoadedNew`
  consult `findOpenIndex`); the driver canonicalises paths so CLI and
  browser paths compare equal.

## Editing features (pure `Editor` logic)
- Line ops (duplicate, Alt+↑↓, delete, Alt+J) use `selLineSpan` (a
  selection ending at col 0 excludes that line), guarded by
  `lineOpBlocked`, pruned in CSV/image. `EKMoveLine` coalesces into one
  undo.
- Ctrl+/ comment via `Syntax.langComment`; `Input.otherKey` maps Kitty
  Ctrl+punctuation back to `KCtrlChar`. Brackets: `TextBuffer.matchBracket`
  (`maxBracketScan`), `bracketPair`, Ctrl+].
- Find live highlight: `liveMatchSpans` → `expandLineCells`; capped count
  via `refreshFindCount` (FDialog wrapper); `matchOrdinalMsg`.
- Ctrl+Space completion (`edComplete`, drawn only when `edFocus == FEdit`):
  all open buffers, active one outward from the cursor; an unhandled key
  dismisses and passes through.
- `edSavedEol`/`edSavedEnc` baseline EOL/BOM; every modified-flag
  computation must compose `metaModified` (afterEdit, undo/redo, csvMod).
- `statusRightInfo` builds the status text AND its `StatusZone`s in one
  place; `statusClick` dispatches. `relabelEntry` rewrites EOL/BOM/theme
  labels per doc.
- Save fixups (`applySaveFixups`/`…All`; trim-trailing-whitespace,
  final-newline) run in the driver's `EffSaveTo`/`EffSaveAll` as undoable
  edits; CSV/image exempt.
- Nav history (`edNavBack`/`edNavFwd`): `pushNavIfFar` before each
  *user-initiated* jump (go to line, find, bracket, Ctrl+Home/End,
  `openMatch`, quick open, recents, explorer/browser opens, MASwitchFile;
  Alt+digits go through the action); same-file under `navFarLines` skip.
  `navBack`/`navFwd` must use `openMatchRaw` (push-free), or the stacks
  self-corrupt. A stop is a file position (`nsPath`/`nsPos`) or a folder
  view's place (`nsDir = Just NavDir`: view id, folder, selected tile,
  top row; `gotoDirStop`, see `folder-view.md` "Navigation");
  `pushNavHere` replaces a newest entry for the same spot (`sameSpot`)
  instead of stacking it. Mouse buttons 8/9 (SGR 128/129 →
  `MBBack`/`MBForward`) are Back/Forward wherever the hint bar would take
  the mouse's focus (`FEdit`, `FExplorer`, `FSearch`, `FTerm`); over the
  terminal panel they go to the panel, under a dialog or menu nowhere.
  `navCanBack`/`navCanFwd` (any stop `navStopLive` would not skip)
  decide whether the folder view's `[‹][›]` and the Back hint light.
- `edFindHist`/`edReplHist` persist in `~/.config/cmedit/history`,
  show-escaped so multi-line terms survive; `histRecall` (draft stashed);
  bounded by `pushHist` (`Cmedit.History`, see CLAUDE.md). `dlgPristine`: first
  key replaces a seeded term; renames deliberately not pristine. Only a key
  the user pressed ends that window: the dispatch wrapper ignores
  `passiveEvent`s (mouse releases and plain motion, the wheel, focus,
  resize, terminal replies), so the release of the click that chose the
  menu item opening the dialog does not.

## Themes
- `Render.themeFor (resolvedTheme ed)` per frame. **Paint with
  `resolvedTheme`, never `cfgTheme`**, or `auto` breaks. `thTokens` gives
  each theme its syntax palette.
- `theme = auto|dark-terminal|light-terminal|cherry-blossom|flashbang|`
  `midnight|graphite` (old `dark`/`light` parse). `auto` uses
  `edDetectedDark` (OSC 11, re-queried on focus-in), dark if no answer.
- Picker `DKTheme`/`mkTheme` (one button per `themeChoices`); its eight
  buttons are why rows wrap (`EditorState.buttonRows`, `buttonRowMaxW`,
  shared by renderer, mouse, `dialogGeom`). `resolvedTheme` reads the
  focused button, so preview is live and Esc restores by writing nothing;
  Enter commits via `applyTheme`.
- Terminal themes keep the terminal background; the forced four repaint via
  `thRemap` (remap contract: see CLAUDE.md). Graphite's chrome sits *below* the
  page (`gpBar` darker than `gpBase`), so its remap maps hardcoded `White`
  panel grounds just above the page.
- `EditorEdit.themeLabel` is config word and UI label: keep it parseable by
  `applyKey`. Cursor colour (OSC 12) follows `resolvedTheme`.

## About box, help card, manual
- `Cmedit.About`: pure `aboutFrameCells width frame`, overlaid by
  `Render.drawDialog` on `aboutCanvasH` blank lines (`aboutCanvasMinW`).
  Ticks at `aboutTickUs` only while `aboutAnimating`; `tickAbout` no-ops at
  the end so a settled box costs nothing; `openAbout` resets.
- `Cmedit.HelpCard` (F1, `DKHelp`) is the same mechanism
  (`helpFrameCells`, `helpCanvasMinW`). Both must import `Cmedit.Types`
  only (Editor and Render import them) and emit single-width glyphs (Spec
  checks `charWidth == 1`). Keep the card curated; the manual is the
  exhaustive reference.
- `openManual` (EditorDoc; `DKHelp` btn 0, `MAManual`): read-only doc at
  `manualPath` (`cmedit://Manual.md`: can't collide with canonical paths,
  `.md` picks the lexer). `doClose`/`saveAsDialogFlow` special-case it
  (never in recents; Save As seeds a plain name). `Cmedit.Help` is the
  unrelated CLI `--help`.

## Syntax highlighting (`Cmedit.Syntax`)
- Lexers return one `Tok` per char plus a trailing `HlState` threaded
  across lines. Only the visible window is lexed; line-start states come
  from `HlCache` (`edHlCache`/`docHlCache`).
- `HlCache` is **self-validating** (keeps its source line `Seq`, finds edits
  pointer-equality-first). Never add invalidation calls.
  `Render.refreshHighlight` persists it (from `App.renderNow`); old states
  are re-adopted once a recomputed state converges.
- Only `langForPath` extensions are lit. Keep lexers cheap (per visible
  line). Lines over `maxHlLine` render unstyled, state passing through.
