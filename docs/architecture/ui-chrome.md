# UI chrome: scroll bars, explorer, browser, config & settings, menus, editing features, themes

**Covers:** `src/Cmedit/Browser.hs`, `src/Cmedit/Menu.hs`, `src/Cmedit/Dialog.hs`, `src/Cmedit/About.hs`, `src/Cmedit/HelpCard.hs`, `src/Cmedit/Manual.hs`, `src/Cmedit/ConfigFile.hs`, `src/Cmedit/Syntax.hs`, `src/Cmedit/History.hs`, `src/Cmedit/TermPanel.hs`, `src/Cmedit/EditorTerm.hs`, `src/Cmedit/TermDrv.hs`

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
  Del `DKConfirmDelete`. The target is re-derived from the selection at
  confirm (no Dialog payload). `EffCreatePath`/`EffRenamePath`/
  `EffDeletePath` re-list the parent (`refreshExplorerDir`) and select the
  result; `renamePaths` prefix-rewrites docs/recents/nav stops. Focus
  returns via `backToExplorer` (Esc too, `cancelDialog`).
- Context menu (`edCtxMenu`, right-click or Shift+F10): global UI state, no
  `Focus` of its own. While it is `Just`, `dispatchKey` hands *every* key to
  `handleCtxMenuKey` first. It carries no path: a right-click selects the
  row, and `runCtxAction` acts on the selection, reusing the key prompts
  above. `ctxMenuGeom` (EditorState) is shared by `Render.drawCtxMenu` and
  the hit-test. Reload is `MARevert` after `switchToFile` (so the per-view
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
  renderer and mouse share `choiceCols`.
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
- The image view's `a` hint names the view the key goes to on a pixel
  terminal (`picViewHint`, see `images.md`).
- Check: `test/HintBarSpec.hs`; `docs/plans/bench/pty_hints.py click`,
  `dragown`.

## Terminal panel (plan 0046)

- **Model.** `Cmedit.TermPanel` (pure, cold): `TermPanel` in
  `edTerm` is global UI state like the explorer (not per document, not in
  `captureDoc`, never journalled or restored by a session): visibility,
  focus, a dragged height (`tpHeight`, else `terminal-height` of the
  rows), maximise, the `Terminal`s (at most `maxTerminals`), the gesture
  in progress (`tpDrag`). A `Terminal` holds its emulator (`VtScreen`),
  its scroll offset (lines back from the live screen), a selection in
  absolute line numbers (`vtFirstAbs`-based, so it stays on its text as
  output scrolls), its status (`TSStarting`/`TSRunning`/`TSExited`) and
  slots for H2/H3 (`tmStats`, bounded `tmBlocks`).
- **Code size (plan §8).** The panel's cold modules (`EditorTerm`,
  `EditorCouple`, `TermCouple`, `TermPanel`, `TermReport`, `TermStats`,
  `ShellInteg`) carry `-funfolding-use-threshold=20` beside the cold
  pragma, and **in the two hub modules an `Editor` is built only by a
  few never-inlined setters** (`modifyPanel`, `setFocusE`, `setHoverUrl`,
  `setClipboard`, `focusOnly`, `EditorState.setStatus`) or by one record
  update per function. `Editor` has well over a hundred strict fields:
  each inlined copy of a setter, each branch with its own `ed { .. }`,
  and each `Seq` fold unfolded while an `Editor` is open (hence
  `TermPanel.termList`/`blockList`/`mapTerms`, also `NOINLINE`) costs
  kilobytes. Writing new handlers the same way is what keeps them small:
  `EditorTerm` went from 1.92 MB of `.text` to 0.31 MB and `EditorCouple`
  from 0.94 MB to 0.20 MB with no change in behaviour.
- **Hub.** `Cmedit.EditorTerm` (between `EditorFind` and `Editor`) has the
  pure handlers; `Editor` routes to them. Effects: `EffTermSpawn`,
  `EffTermWrite`, `EffTermResize`, `EffTermSignal`, `EffTermClose`,
  `EffTermBusy` (the driver asks the ptys which run a command, then calls
  `termBusyAnswer`), `EffHostSplit`. The driver half is `Cmedit.TermDrv`:
  one reader thread per pty posting to a bounded `TBQueue` (a flood
  blocks the child, not the heap); the event loop wakes on it and folds in
  about 1 MiB per repaint (`drainTermMsgs`), writes the emulator's
  replies back, and after every key or output batch `termSyncSize`
  resizes each pty whose grid changed. `closeAllTerms` runs in `runTui`'s
  `finally`, so SIGTERM/SIGHUP close the ptys too.
- **Input to a child never blocks the loop.** `ptyWrite` waits until the
  child takes every byte, so it runs only on each pty's **writer thread**
  (`TermDrv.writerLoop`): `EffTermWrite` (keys, pastes, emulator replies,
  Send Selection, Rerun) appends to that terminal's `OutQ` (a `TVar`:
  chunks in order, a byte count that goes down as 64 KiB slices are
  written) and returns. Waiting input is capped per terminal
  (`termInputCap`, the 32 MiB of `maxPasteBytes` plus 64 KiB); a chunk
  that would pass it is refused whole, never cut (a bracketed paste is
  never left open), and the status bar says how much the program has not
  read. Before this a paste into a child that was not reading (`sleep`,
  or `cat` whose echo the stopped loop no longer drained) froze the
  editor for good. The reader closes the queue when the child's output
  ends (what waits is dropped, the writer ends); `closeTerm` kills both
  threads, and `restartTerminal` closes the exited pty (`EffTermClose` of
  the old id) before it spawns. The pure queue (`outPush`, `outTake`,
  `outWritten`) is tested in `TermCoupleSpec`; `pty_term.py paste`
  checks a 200 KB paste into `cat` and into `sleep 3; cat` (the editor
  answers within a second, every byte arrives in order).
- **Driver threads** (reader, writer, the socket's accept loop and its
  connections, the host split, the sampler) go through
  `Jobs.forkBackground`: a background capability (never the UI's under
  `-qm`) and asynchronous exceptions unmasked, so a kill on close lands.
- **Layout.** The panel takes rows between the document area (its
  horizontal bar included) and the status bar, across the full width
  (the explorer stops above it): `loPanelTop`/`loPanelH` in
  `computeLayout`. The document keeps `minDocRows` (3); a panel needs
  `minPanelRows` (header + 2) or it takes nothing (and cannot be focused).
  Maximise gives it everything but the document's minimum. The header
  row is `headerLayout` (tabs, the info text, the key hint, `+ ▴ – ✕`);
  `Render.drawTermPanel` draws exactly `termHeaderSegs` and the mouse
  presses exactly `termHeaderHitAt`, like the hint bar. The scroll hint
  band is the document's text band, so the panel never breaks it.
- **Focus and keys.** `FTerm` is a focus; `tpFocused` follows it
  (`syncTermFocus`, after every update), so a menu or dialog opened from
  the panel returns there (`termWantsFocus` in `leaveMenu`/`closeDialog`).
  The toggle is `terminal-key` (default Ctrl+`, as in VS Code). Without
  the kitty keyboard protocol (probed at startup with `CSI ? u`;
  `edKittyKeys`) Ctrl+` arrives as NUL, the same byte as Ctrl+Space: NUL
  toggles while the panel shows and stays word completion while it is
  hidden (the manual says so, and how to open the first terminal there).
  Ctrl+Shift+` opens another terminal. **The keys a focused panel keeps**
  (everything else goes to the child through `VtKeys.encodeKey`; the
  manual's table lists exactly these, so change both together):
  the toggle; Ctrl+Shift+`; Shift+F9 (the report); Shift+F10 (the
  header's menu); F10 (the menu bar) *unless a live terminal shows its
  alternate screen* (`termF10Child`: mc and htop quit with F10; the hint
  bar drops its F10 button there); Shift+PgUp/PgDn/Home/End
  (scrollback); Ctrl+PgUp/PgDn *with more than one terminal*;
  Ctrl+Shift+↑/↓ *with command blocks and off the alternate screen*;
  Ctrl+C while text is selected (copy). Typing returns the view to the
  live screen. A dead terminal: Enter restarts, Ctrl+D/Ctrl+W close. A
  menu action that is not the panel's moves the keys to the document.
  The Terminal menu shows a key only where it works (`relabelEntry`:
  the tab and command keys and Shift+F9 while `tpFocused`, Ctrl+Shift+`
  with `edKittyKeys`), and every entry keeps a letter of its own in every
  relabelled state (`TermPanelSpec` walks the menus).
- **Under a held document.** `update` swallows input while a load
  (`edLoading`) or a picture write (`edImageBusy`) runs; the panel is
  exempt (`Editor.termHeldKey`, tried first when `docHeld`): its toggle
  (in and out, so Esc can still reach a picture write), every key
  `handleTermKey` takes while it has the keys, focus reports, the mouse
  over its grid and its gestures. Not the header's buttons, the report,
  F10 or a link's Ctrl+Click: nothing may open a document, a menu or a
  dialog under the hold.
- **Mouse.** A press on the header grabs the top edge (bottom fixed,
  clamped to both minimums; the drag owns the mouse until release); a
  double click there maximises. In the grid: focus, drag-select, double
  (word) / triple (line) click, right click copies, the wheel scrolls
  back. When the child turns mouse reporting on, events go to it
  (`encodeMouse`) unless Shift is held; a press sent to the child is
  recorded (`tpChildPress`) and until its release the mouse is the
  child's wherever the pointer goes (`termChildDrag`, before every other
  mouse route: drags and the release are sent clamped to the grid, so a
  drag that ends over the document still ends for vim). A click on the
  completion popup, which is drawn over the panel when the text area is
  too short for it, is the popup's (`overCompletePopup`).
- **Selection is of what shows.** A selection's lines are `viewLine`s. On
  the alternate screen those number the primary rows hidden behind it,
  so `selText` and the word/line widening in `selBounds` read the
  displayed cells there (`selRowCells`, `altTextRange` over
  `vtViewCells`), never `vtTextRange`/`vtLineText`; Open Selection as
  Document and Errors from Output go through `selText` too. Word
  boundaries are found on cells (`selRowCells`: a combining mark rides
  on its glyph's cell, a wide glyph's second cell is `'\0'`), not on
  the characters of the line's text.
- **Quit / close.** With live terminals Exit asks the driver
  (`EffTermBusy AskQuit`); a terminal whose foreground process group is
  not the shell's gets a confirmation. Closing a running terminal asks
  the same way.
- **Host split.** Terminal ▸ Open Terminal Here splits the multiplexer or
  terminal cmedit runs in (`TermDrv.hostSplitFor`: tmux, zellij, WezTerm,
  kitty, Windows Terminal, innermost first by their environment
  variables) at the workspace folder or the file's directory, off the main
  thread; the outcome is a status note.
- **Process statistics (phase H3).** Each `Terminal` has a `TermStats`
  (`tmStats`, strict, bounded), fed only by `EditorTerm.termSample` (a
  `ProcSnapshot`) and `termMarks` (shell marks; `termOutput` hands them to
  the driver as `EffTermMarks` because the pure side has no clock).
  `tpClock` is the pure side's "now": the driver's clock as of the last
  sample or report. A closed terminal's history moves to `tpClosed` (at
  most `maxClosedTerms`); a restarted tab keeps its own.
- **Sampling rules** (`TermDrv.termSchedule` / `termTick`). One timer for
  all terminals, one more branch of the event loop's wait (`StatTick`),
  kept across iterations by its due time; **never on the output path**,
  and a tick does not re-arm the idle collection. With marks: sample
  while `statsBusy` only, at the start mark, then `sampleRamp` (+50,
  +150, +350, +750 ms), then every `busySampleS` (half while the report
  is the active document), plus one sample before an end mark is folded
  (once per command, `requestFinalSample`). Without marks the foreground
  group is the boundary detector: a bare `ptyForeground` every
  `idleSampleS` while idle and every `busyPollS` while busy, and a tree
  read at once when the group changes hands; an idle shell's own figures
  refresh every `idleRefreshS` (1 s while the report is the active document).
  **Trees are read off the main thread**: `termTick` reads only the
  foreground group (an ioctl) and asks the sampler (`sqRequest`; a routine
  request for a terminal with one outstanding is skipped); one worker at a
  time (`sqRunning`) reads them oldest first and posts `TMSample` (key,
  terminal, shell pid, final), which `GotTerm` folds unless the shell has
  gone or been replaced (`sampleLanded` compares the pid) or exited; these
  batches do not re-arm the idle collection and repaint only while a
  command runs (idle CPU over 60 s with the panel on an idle shell, sum of
  the tasks' `schedstat`, three runs: 135-156 ms before, 123-152 ms
  after). Marks wait for samples
  (`queueMarks`/`App.pumpMarks`): a batch that ends a running command asks
  the worker for its last sample and folds when that lands; any batch
  waits while a sample of its terminal asked earlier has not landed, so
  samples and marks fold in the order they were taken (an exit folds the
  waiting batches without one). `ProcStat` bounds a read: at most
  `maxTaskThreads` (256) `children` files per process and
  `maxCmdlineBytes` (4 KiB) of `cmdline`. Measured before this, a
  500-process tree cost 30 ms of the loop per sample, 3000 processes
  185 ms, a 15000-thread process 112 ms. The
  schedule's arithmetic is pure (`sampAdjust`, `sampDue`, `sampGap`;
  `TermActivitySpec` walks the ramp). Measured over 60 s (sum of the
  tasks' `schedstat`, three runs): editor idle with no panel 104-123 ms
  of CPU; panel open on an idle shell 112-136 ms with the sampler and
  105-156 ms with it compiled out, so its cost is inside the noise
  (about 2 extra wake-ups a second on top of the editor's 100); with the
  report as the active document 160-228 ms (it regenerates and repaints
  every second).
  `tmSigAt` records a signal the editor sent, so a command without marks
  that ends within `sigGraceSecs` gets that signal's status.
- **Header.** `liveInfo` builds the `HInfo` text for the cells it gets
  (`headerLayoutW`): command, elapsed, CPU, memory, sparkline, dropping
  the sparkline, CPU, memory and command in that order as it narrows. An
  idle shell shows its directory. `HActivity` (`≡`) opens the report. A
  right press on the header and Shift+F10 in the panel open
  `openTermCtxMenu` (the ordinary `CtxMenu`, rows are `CxAction`s).
- **Signals.** Terminate, Kill and Pause are offered in the Terminal
  menu and the header's context menu only while a command runs
  (`termRunningCmd`: `statsBusy`, or without marks a foreground process
  group different from the shell's), and Resume only while the editor has
  a paused process group recorded (`tmPaused`); Interrupt stays
  available whenever the shell is alive. `runAction` (`signalActive`)
  enforces the same guards. As a backstop against races, the driver
  (`TermDrv.signalTerm`) refuses destructive signals (`PSTerm`, `PSKill`,
  `PSStop`) when `tcgetpgrp` is the shell's own group (`ptyPid`, a
  session leader) and signals the target group directly via
  `ptySignalGroup` without falling back to the shell pid. On Pause, the
  driver records the stopped process group per terminal (`tdPaused`,
  mirrored to `tmPaused` via `termPaused`) so Resume signals that group
  even after a job-control shell reclaims the foreground; if the shell
  now holds the foreground, the status bar notes that the job resumed in
  the background; `prunePaused` clears the record once `ptyGroupAlive`
  reports the group is gone. In Terminal Activity, `K`
  (`DKConfirmKillTerm`) binds `tpPendingKill` to `(tid, crId)` and
  refuses to signal if that command has already ended.
- **Long commands.** `finishedNote` after each fold: a command that ran
  `terminal-notify-after` seconds or more (`longRunNote`) sets the status
  bar when its terminal was not in sight (`termInSight`) and always emits
  `EffTermNotify`; the driver adds the window-focus condition and the
  OSC 9 route (`notifyUnfocused`).
- **Emulator wiring.**
  - *Theme colours*: `TermPanel.themeTermColors` maps the **resolved**
    theme (`resolvedTheme`, never `cfgTheme`) to the panel's default
    fg/bg RGB (matching `Render.themeFor`'s `thText`: white-on-black for
    dark/auto, black-on-white for light) and calls `VtScreen.vtSetColors`
    (`setTermColors` on create/restart; `EditorState.syncTermTheme` on
    `applyTheme`, `setDetectedDark`, Settings row 3 live preview, and
    `DKTheme` preview/cancel), cached in `tpTheme` so unchanged updates
    are O(1).
  - *Synchronised output (`?2026`)*: `feedTermAt` keeps the pre-hold
    persistent `VtScreen` and monotonic start time in `tmSyncHold ::
    Maybe SyncHold` when `vtSyncHeld` rises, clearing it on release or
    after `syncHoldTimeoutS` (150 ms) without re-freezing while `?2026`
    stays set. `Render.drawTermPanel`, `computeCursor`, `App.renderNow`
    (cursor shape) and `termScrollBar` read `displayScreen`/`displayScroll`.
    `TermDrv.syncSchedule` keeps one timer across loop iterations
    (`tdSyncTimer`, `SyncTick`, keyed on `termSyncDue`) so the panel
    repaints on expiry even without further output.
  - *Focus reporting (`?1004`)*: `EditorTerm.syncTermFocusReport`
    (idempotent via `tpFocusSent`) emits `VtKeys.encodeFocus` through
    `EffTermWrite` when focus enters/leaves `FTerm` or switches tabs while
    focused (old tab out, new tab in); `termWindowFocus` forwards `KFocus`
    in/out while `FTerm` holds focus (`App` routes both `KFocus True` and
    `KFocus False` through `update` and `performEffects`).
  - *Titles (`VtTitle`)*: OSC 0/2 updates `tmTitle` via `sanitizeTitle`
    (strips C0/DEL/C1 and invisible format controls, caps to
    `maxTabTitleCells` = 28 with `takeCells`); empty titles fall back to
    the shell basename. Never forwarded to the real terminal's title.
  - *Notifications (`VtNotify`)*: OSC 9 / OSC 777 pass through
    `sanitizeNotify` (controls stripped, 200-char cap) and a per-terminal
    rate limit (`notifyCooldownS` = 1 s, `tmLastNotify`), then follow
    `finishedNote`'s route (status bar when not `termInSight`, repainting
    hidden-panel output in `App` when `edStatus` changes, and
    `EffTermNotify` → `notifyUnfocused` when the window is unfocused).
  - *Clipboard (`VtClipboard`)*: OSC 52 is dropped in `EditorTerm.termOutputEv`
    (no `EffCopy`, no clipboard change, nothing forwarded).
- **The Terminal Activity document.** An ordinary read-only Markdown
  document at `TermReport.reportPath`, opened by `openActivity` (F9;
  Shift+F9 in the panel, where plain F9 is the child's). Contract:
  - Only the driver regenerates it (`reportRefresh` with a `TermClock`;
    `reportWanted`): while it is the active document, every
    `reportInterval` (1 s, 0.5 s while a command runs), on becoming
    active, and on `EffTermReport`. An inactive report is not touched.
  - `installReport` is not an edit: no undo step, never modified, no
    navigation stop; only `edDocSeq` moves (the highlight cache's key),
    not `edEditSeq`, so lint and the journal are not armed. The cursor
    follows its command (`relocate`: `reportLocate` before and after,
    else the same line number), the view scrolls by as much as that line
    moved, a selection is kept while its lines exist.
  - It is a pseudo-path document (`isPseudoPath`, with the manual, the
    CSV export `reportCsvPath`, and H2's text documents): opened via the
    shared `installPseudoDoc` (which runs `clearViews` so no prior
    pager or view mode is inherited), not journalled, snapshotted, in a
    session or the recents, linted, reverted, or saved in place (Save,
    Close/Quit confirmation, and Save All treat writable pseudo-paths
    like untitled buffers). Save As is an export of the text
    (`exportSuggestion`), so the report stays the report.
  - `reportActive` requires `plainTextShowing` (any view mode hides it).
  - `reportKey` runs before `handleEditKey` only when `reportActive`:
    Enter, `r`, `c`, `k`, `K`, `e`. They resolve the cursor's line with
    `reportLocate` and `tpReport` (the terminals as last rendered) and do
    nothing on a line that is no command's. `r` runs only a command line
    the shell reported *and* authenticated (`crExact && crTrusted`, see the
    nonce below) at an empty prompt (`termPromptEmpty`; otherwise "Rerun
    skipped: the prompt has input"); an estimate or an unverified line is
    typed without Enter, through `typeable`.
- **Shell integration (H2).** `Cmedit.ShellInteg` writes the bash/zsh/fish
  snippets into the driver's private directory and says how to start each
  shell so it reads them (bash `--rcfile`, zsh `ZDOTDIR`, fish a
  `vendor_conf.d` file via `XDG_DATA_DIRS`); the user's own startup files
  run first. `terminal-integration = off` (or another shell) spawns plainly.
  **The private directory** (`TermDrv.privateDir`): `$XDG_RUNTIME_DIR` only
  when it is absolute and `baseDirOk` (by `lstat`: a real directory, ours,
  not group/world-writable), else the XDG cache dir, made 0700 if missing
  and checked the same way; inside it `cmedit-<16 hex>` is made with
  `mkdir(0700)` (`Term.mkdirPrivate`, atomic: an existing path fails) and
  re-checked by `privateDirOk` (real directory, ours, mode exactly 0700).
  Every file goes through `writePrivateFiles`: no `..`, subdirectories
  made and checked like the directory, an old file unlinked, then
  `O_CREAT|O_EXCL|O_NOFOLLOW` 0600 (`Term.writeNewPrivate`), so a planted
  symlink is replaced, never followed. The cache fallback (`cacheBase`):
  a cache directory that is ours and only too permissive (the journal
  made it first under umask 002, so 0775: `baseFixable`) is narrowed to
  0700, then checked like any base. Any failure means no private
  directory: no socket, the shell spawned plainly, and `TermStart`'s
  `startNote` on the status bar (`privateNote`: why first, the home
  directory as `~` and a long path cut in its middle by cells, then what
  is off). The Windows `Term` has the same exports
  as stubs (no directory, so no socket).
  **The nonce.** Each spawn gets `randomHex 16` as `CMEDIT_NONCE` (an
  inherited one is dropped); the snippets copy it into a shell variable,
  `unset` it (children never see it) and append it as a third field of
  `633;E;<cmd>;<nonce>`. `termStarted` hands it to the emulator
  (`vtSetNonce`; RIS keeps it); `VtScreen` marks the next `MarkExec ok`
  only when the field matches, so `cat`ting a file that prints 633;E (or
  any program's output) yields an untrusted command line (`cbTrusted`,
  `crTrusted` False): shown, with "(unverified)", never auto-typed.
  `tmInteg` is set at spawn (`termStarted`: a nonce means the integration),
  and the 1-column mark gutter (`loTermGutter`, left of the grid) is
  reserved only while some terminal has it, so `/bin/sh` keeps its full
  width. `termGridOf` subtracts the gutter, so the pty is told the real
  width; the cursor column and every hit test add it back.
- **Command blocks.** OSC 133 A/B/C/D and 633 E arrive as `VtMark`s and
  fold through `TermCouple.blockMark` into `CmdBlock`s (absolute lines for
  prompt, input, output and end; command line; exit; driver-clock times)
  in `tmBlocks`, newest first, at most `maxBlocks` via `pushHist`. A mark
  that changes nothing is not reported. The gutter draws ✓/✗ on a finished
  command's prompt row (`termGutterMarks`); failures are red ticks on the
  panel's scroll bar (`termFailMarks`); hovering a mark shows the command,
  exit and duration, clicking it selects the output. Ctrl+Shift+↑/↓
  (`termJumpCmd`) scroll to the previous/next prompt. While the
  alternate screen is up the rows are a full-screen program's, not the
  blocks': `termGutterMarks`, `blockOnRow` and `termFailMarks` give
  nothing. `MarkInput col` records where typing starts (`cbInputCol`),
  which `promptEmpty` compares with the cursor. Without marks there
  are no blocks: Open Output falls back to the terminal's selection or
  the whole scrollback, Errors from Output to the selection or the end
  of the text; Rerun on Save, the gutter
  and the jumps need marks.
- **Hub half: `Cmedit.EditorCouple`** (between `EditorTerm` and `Editor`;
  pure, cold). `termOutputAt` folds output and calls `blockFinished` for
  every newly finished block; `coupleSync` (`ctlSweep`, then one queued
  control request, then `syncTermDiags`) runs after every batch in the
  driver's `syncTermSize` and after a load. The driver's `GotTerm`
  repaints when a cheap signature (`visibleSig`: doc id/seqs, diag count,
  file count, focus, dialog, loading, status) moved, and arms lint and
  journal after a `TMCtl`/`TMFilter` message (they change documents). `coupleActions` route to
  `coupleAction` *before* `termActions` (otherwise `termAction` swallows
  them); `coupleRelabel` relabels the toggles in `entriesFor`. State lives
  in `tpCouple :: PanelCouple` (global like the panel: hover, errors,
  waits, rerun, the filter's target and history).
- **Control socket (`$EDITOR`, `cmd | cmedit -`).** The driver listens on
  `<private dir>/ctl`, the directory `cmedit-<16 hex from /dev/urandom>`
  under `$XDG_RUNTIME_DIR` (else the XDG cache dir), mode 0700, the socket 0600
  (`Term.setPrivateFileMode`); it is removed by `closeAllTerms`. No
  private directory, no socket. Spawned
  shells get `CMEDIT_SOCKET` and `EDITOR`/`VISUAL` = `cmedit --wait`
  (`editorCommand` of the running binary). `app/Main.hs`: with
  `CMEDIT_SOCKET` set and arguments `parseClientArgs` accepts (files,
  `+N`, `path:line[:col]`, `-`, `--wait`/`-w`; any other option means
  `Nothing`), `CtlClient.runClient` sends one request per item instead
  of nesting an editor; `--nested`, or an editor that is gone, runs the
  editor as usual. Wire format: `Cmedit.CtlProto` (one 6-byte header and
  frame each way, total decoder, frames capped at `maxCtlFrame`, text at
  `maxCtlText` 16 MiB, paths at `maxCtlPath`). Server: `acceptLoop` takes
  a slot (`tdSlots`, at most `maxCtlConns` = 64, counting connections
  being read *and* waiting clients) before it reads a byte or forks, and
  closes the connection when none is free; the slot goes back when the
  connection closes (`serveConn`, `ctlReply`, `closeAllTerms`).
  `CtlClient.readCtlFrame` refuses a header over `maxCtlFrame`, then reads
  the body in chunks of at most 64 KiB (`ctlChunk`), so a peer that claims
  16 MiB and stalls holds a chunk, not the claim; it catches only
  `IOException`, so the 10 s timeout around it lands. A relative path or
  a directory is refused, the path is canonicalised, then `TMCtl` posts
  to the event loop → `ctlRequest` (`ctlDismiss` first: dialogs as Esc,
  Settings cancelled, menus, popups, the browser closed) opens it through the
  usual open (`openMatch`/`switchToFile`/`EffOpen`, so `classifyFileWith`
  decides the view) or shows the text read-only at `cmedit://<title>`
  (`pipeTitle`: what precedes the last `| cmedit`; `docTitle` adds
  `.csv`/`.tsv` when `sniffDelim` finds a delimiter, and those open the
  table view). Without wait the reply is `CtlOk`
  at once; with it the connection is a `CtlWait` and `ctlSweep` answers
  `CtlClosed` when the tab closes (focus returns to the panel when the
  last wait ends) or `CtlErr` if the open never happened. **One open at a
  time:** a request arriving while a load runs (`edLoading`), a picture
  is being written (`edImageBusy`: the document it encodes must stay the
  active one; together `docHeld`) or others
  wait goes to `pcCtlQueue` (at most `maxCtlQueue` requests holding at
  most `maxCtlQueueBytes`, 64 MiB, by `ctlReqBytes`, else `CtlErr`: an
  acknowledged request gives its slot back, so the count alone let
  128 x 16 MiB wait) and is
  acknowledged at once; `coupleSync` takes the next once nothing holds
  the document (`ctlTakeQueued`; the driver also runs it when a picture
  write settles), and the driver repeats it while `ctlQueued` says an
  open settled at once, so `cmedit a.pdf b.pdf` shows both (a second
  `EffOpen` would cancel the first's background load).
- **Security limits (plan §9).** The socket can **only open a path or show
  text**; no request runs anything, and nothing may be added that could
  (a request naming a command is a protocol change, not a feature).
  Anyone able to connect is already the user (0700 directory, 0600
  socket, unguessable name). The child's OSC 52, title and OSC 8 targets
  are **never forwarded** to the real terminal: `drawTermPanel` strips
  `cellLink`, so the frame never carries the child's links.
- **Links in output.** `termLinkAt`: an OSC 8 `cellLink` first (a
  `file:` target is percent-decoded as bytes, then lenient UTF-8, and
  refused if it decodes to a control character), else text candidates
  (`linkCandidates`: URLs via `Cmedit.Link`, path-like words with
  `:line[:col]`) in the line's text, which on the alternate screen is the
  displayed cells, not the primary line behind them. `cellToChar`/
  `charToCell` count cells with `Width.glyphCells` (a combining mark has
  none). Hover (`MBNone` motion) emits `EffTermLink
  LinkHover`; the driver resolves the path off the main thread
  (`resolveLinkJob`, a `tdLookups` job, the answer a `TMLink`; a dead
  network mount must not stall the keys) (`resolveTermPath`: against the
  terminal's cwd from OSC 7, `~/`, alternatives such as `a/` `b/` diff
  prefixes; it must exist) and `termLinkResolved` underlines it
  (`termHoverSpan`) with the target in the status hint. Ctrl+Click
  (`LinkOpen`) opens a URL with `EffOpenUrl` and a file through
  `openLinkedFile` (the normal open, at the line).
- **Errors → problems.** `blockFinished` parses a finished command's output
  (`parseErrors`: gcc/clang, GHC, rustc, tsc, Python tracebacks, pytest,
  eslint; at most `maxErrScanLines` lines, `maxTermErrs` errors) when it
  failed or a message says error/warning/exception; `EffTermErrors` →
  the driver looks up the distinct paths, at most `maxErrPaths` (100,
  `termErrPaths`), off the main thread (`resolveErrorsJob`, one per
  terminal, the answer a `TMErrors`), keeps the files that exist →
  `termErrorsFound` →
  `termErrorsResolved` replaces `pcErrors`. `EffTermErrors`'s Bool says
  manual: only Errors from Output says "name no file that exists"; an
  automatic scan that found none leaves the status bar alone. They are `Diag`s with source `LTerminal` (see `lint.md`),
  merged into each document's `edDiags` by `syncTermDiags` per batch, so
  they underline, count on the status bar ("terminal: 1E") and walk with
  F8/Shift+F8 (`problemJump`: within the file, then the next file in
  error order, opening it). The same command finishing clean clears them.
  Terminal ▸ Errors from Output does the same on demand.
- **Text in and out.** Send Selection types the selection (or the current
  line, moving down) into the active terminal as a bracketed paste plus
  Enter, starting one if needed. Text typed into a pty never carries
  controls: `typeable` drops C0 (but what the caller keeps), DEL and C1.
  Edit ▸ Filter Selection Through Command
  (`DKFilterCmd`, history in `pcFilterHist`) runs `sh -c` off the main
  thread as a `Cmedit.Jobs` job (`runFilter` → `filterCommand`: binary
  pipes, 60 s, 64 MiB cap, first stderr line on failure). The command is
  its own process group (`create_group`); a waiter thread reaps it; on a
  timeout, the cap or an exception the group gets SIGTERM, 300 ms, then
  SIGKILL (`ptySignalGroup`), and every handle is closed and the process
  waited for on every path (a background child holding the pipe dies with
  the group). `closeAllTerms` cancels a running filter job and waits (in
  the ptys' 1.5 s grace) for that cleanup (`tdFilterDone`), so quitting
  or SIGTERM/SIGHUP during a filter does not leave its group running.
  `filterDone` replaces the range as one undo step only if the
  document, its `edEditSeq` and its `edDocSeq` are unchanged, the buffer is
  what shows (`bufferShowing`; a table view entered meanwhile drops it
  with a note) and the range still holds the text the command was given
  (`FilterAt`'s `textPrint`, a length and a hash: a table round trip
  rebuilds the buffer without moving `edEditSeq`). Open Output
  / Open Scrollback as Document open read-only `cmedit://` documents
  (`openTextDoc`, numbered on collision; they rely on the pseudo-path
  exclusions for save, recents and session).
- **Rerun on Save.** Toggles the active terminal's last command
  (`pcRerun`), only a trusted one (`cbTrusted`), the status showing the
  whole line cut by cells with an ellipsis (`cutCells`); after a save
  (`onSaved`/`savedAll`) `rerunOnSave` retypes it only while that
  terminal sits at an empty prompt (`blockAtPrompt` and
  `termPromptEmpty`: the cursor on the B mark's row and column, nothing
  after it, not the alternate screen; otherwise "Rerun skipped: the
  prompt has input"), and the block's end reports "✓ cmd passed (1.2s)" /
  "✗ cmd failed, exit n". A right prompt (zsh `RPROMPT`, fish
  `fish_right_prompt`) fills the line after the cursor, so there the rerun
  is skipped: the safe direction.
- Check: `test/TermPanelSpec.hs`, `test/TermActivitySpec.hs`,
  `test/TermCoupleSpec.hs`; `docs/plans/bench/pty_term.py` (scenarios
  `activity`, `headermenu`, `vtwire` among them) and `pty_term_couple.py`
  (`flood`: 100 stalled 16 MiB claims; `forged`: a `cat` of forged marks).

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
  self-corrupt.
- `edFindHist`/`edReplHist` persist in `~/.config/cmedit/history`,
  show-escaped so multi-line terms survive; `histRecall` (draft stashed);
  bounded by `pushHist` (`Cmedit.History`, see CLAUDE.md). `dlgPristine`: first
  key replaces a seeded term; renames deliberately not pristine.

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
