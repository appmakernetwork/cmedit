# Terminal panel: emulator, driver, coupling, process analytics

**Covers:** `src/Cmedit/TermPanel.hs`, `src/Cmedit/EditorTerm.hs`, `src/Cmedit/EditorCouple.hs`, `src/Cmedit/TermCouple.hs`, `src/Cmedit/TermDrv.hs`, `src/Cmedit/TermTypes.hs`, `src/Cmedit/Vt.hs`, `src/Cmedit/VtScreen.hs`, `src/Cmedit/VtKeys.hs`, `src/Cmedit/VtImage.hs`, `src/Cmedit/Sixel.hs`, `src/Cmedit/TermStats.hs`, `src/Cmedit/TermReport.hs`, `src/Cmedit/ShellInteg.hs`, `src/Cmedit/CtlProto.hs`, `src/Cmedit/CtlClient.hs`, `src/Cmedit/ProcStat.hs`, the pty and control-socket parts of `platform/*/Cmedit/Term.hs` and `cbits/cmedit_term.c`

A panel of terminals under the document (plan
[`0046`](../plans/completed/0046-integrated-terminal-panel.md); the frozen
interfaces between its packages are in
[`0046-contracts.md`](../plans/completed/0046-contracts.md)). The user's
shell runs on a real pty; cmedit's own emulator (`Vt` parses, `VtScreen`
keeps the grid and scrollback; both hot, full `-O2`, documented in their
module headers and checked against xterm 398) feeds a pure panel model,
and everything the child sends is folded through `update` like any other
event. Shell integration turns commands into blocks that couple to the
editor (links, errors, `$EDITOR`, Rerun on Save), and a sampler on a timer
feeds per-terminal statistics and the live Terminal Activity document.

**Measured** (the plan's figures were estimates): the emulator runs at
about 90 MB/s at `-O2` on mixed output in 64 KiB chunks and keeps 10 000
scrollback lines of 120 columns in 1.17 MiB. The shipped `make static`
binary with the panel closed: `.text` 52.5 → 54.9 MB and idle RSS
34.3 → 36.3 MB against 0.14.1 (the plan's "under 400 KiB" was not met;
see "Code size" below for what keeps it down). Panel open on an idle
shell: CPU over 60 s within the noise of the editor with no panel.
Typing latency with a 1500-process tree running in the panel: worst case
69 ms (sampling is off the event loop).

- **Model.** `Cmedit.TermPanel` (pure, cold): `TermPanel` in
  `edTerm` is global UI state like the explorer (not per document, not in
  `captureDoc`, never journalled or restored by a session): visibility,
  focus, a dragged height (`tpHeight`, else `terminal-height` of the
  rows), maximise, the `Terminal`s (at most `maxTerminals`), the gesture
  in progress (`tpDrag`). A `Terminal` holds its emulator (`VtScreen`),
  its scroll offset (lines back from the live screen), a selection in
  absolute line numbers (`vtFirstAbs`-based, so it stays on its text as
  output scrolls), its status (`TSStarting`/`TSRunning`/`TSExited`), its
  statistics (`tmStats`) and its bounded command blocks (`tmBlocks`).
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
  **The Terminal menu is off the bar until a terminal exists**
  (`Editor.menuShown`: any terminal in `tpTerms`, running, exited or behind
  a hidden panel; always where `tpAvailable` is false, since there it
  holds the host split alone). The bar's layout is `Editor.menuBarSlots`,
  read by `drawMenuBar`, `menuHitTest` and `dropdownGeom`, so a hidden
  menu takes no columns; ←/→ skip it (`stepShownMenu`), Alt+R is inert
  (`menuAccelShown`), and the command palette still lists its commands.
  File ▸ Open Terminal Panel (`MAOpenTerminal`, `termOpen`) is the way in:
  unlike the toggle it only ever shows and focuses the panel, starting a
  terminal if there is none. The Terminal menu shows a key only where it works (`relabelEntry`:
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
  - *Kitty keyboard protocol for the child*: `VtScreen` keeps the
    per-screen flag stack (`CSI > u` / `< u` / `= u`, `CSI ? u` query →
    `vmKittyFlags`), masked to `TermTypes.kittyFlagsHonoured` (29), and
    `VtKeys.encodeKey` follows the flags (`kittyKey`, `kittySeq`). The
    editor asks the outer terminal for flag 1 only, so it sees **presses
    only**: no repeats, releases or lone modifier keys. Hence flag 2
    (event types) is masked out and never claimed in the query reply (a
    child relying on releases would see keys stuck down); every report is
    a press, whose event type the protocol omits. Flag 1 (or 8, which
    implies it): Esc, every Ctrl/Alt/Ctrl+Shift key, Alt+Backspace,
    Shift+Tab and modified Enter as `CSI code;mods u`; functional keys in
    the spec's CSI forms (DECCKM ignored, F1/F2/F4 `CSI P/Q/S`, F3
    `CSI 13 ~`, F13–F35 `CSI 57376+ u`); plain and shifted text and bare
    Enter/Tab/Backspace stay legacy. Flag 8 makes those escape codes too
    (`CSI 97u`, `CSI 13u`). Flag 4 adds `:shifted` for Shift+letter only;
    flag 16 (with 8) adds the typed text for keys without Ctrl/Alt
    (`CSI 97;;97u`). A `KChar` carries no Shift: an upper-case letter
    that round-trips through `toLower`/`toUpper` is Shift+its lower case,
    anything else is its own key code with no alternates (the user's
    layout is unknown); `KModEnter` is reported as Shift+Enter. Flags 0
    are byte-identical to the legacy encoder.
  - *The host (`VtHost`, `vtSetHost`)*: what the real terminal can do,
    pushed into every emulator once per batch (`EditorTerm.termSyncHost`,
    first half of `termSyncSize`): the cell size in pixels (`edCellPx`)
    and whether it draws pixels (`termHostGraphics`: `edGfxCaps`, the
    kitty probe or sixel in DA1, and never in the `--gui` window, whose
    compositor draws no panel pictures, as the folder view's
    `dirPixelsReady`). **Pictures are offered only when both hold** (`gfxCell`): DA1
    then says `?62;4;22c` (else `?62;22c`), the kitty protocol answers,
    DECRQM 80/8452 report 2 (else 0), XTSMGRAPHICS answers (1024
    registers, the grid's pixels capped at 4096); a terminal that cannot
    show them ignores the sequences, as it would. CSI 14t / 16t answer
    whenever the cell size is known; the pty's winsize carries pixels
    too (`ptyResize` takes them; `EffTermResize` adds `cols * cw`,
    `rows * ch`), and a new cell size re-sends it. Turning graphics off
    empties the store.
  - *Strings*: `Vt` collects DCS (`OpDcs`) and APC (`OpApc`) through the
    OSC state (`POsc`'s first field: 0 OSC, 1 DCS, 2 APC); only an OSC
    ends at BEL; both are capped at `maxGfxStrBytes` (32 MiB), past which
    the string is dropped whole. SOS and PM are still swallowed. DCS
    carries sixel (`q` final) and DECRQSS (`$q`: `r`, ` q`, `"p`, `m`).
  - *Pictures (`Cmedit.VtImage`, `Cmedit.Sixel`)*: the store
    (`ImgStore`, in the emulator's `Cold`) keeps pictures (`VtImg`, RGBA)
    and placements (`VtPlace`) separately. **A kitty placement is a layer**:
    text written over it leaves it; a delete, ED 2 (on screen), ED 3 (in
    the scrollback), RIS or leaving the alternate screen removes it. **A
    sixel picture is in the cells**: text or an erase over one of its
    cells removes that cell of it (`vpErased`), and a picture whose cells
    are all gone, or that no placement shows, is freed (`gcSixel`, which
    also frees kitty pictures sent without an id). Placements on the
    primary screen are anchored to absolute lines (they scroll into the
    scrollback with their text and go with it); on the alternate screen
    to screen rows; region scrolls move both. **A region scroll moves
    every placement with a row in the region** (kitty's rule, not just
    its top row) and drops it when none is left there. **Region scrolls
    are deferred** (`ScrollPend` in the feed's `Env`): consecutive scrolls
    of one region are summed with the running total's extremes, which
    decide drops exactly, and applied when anything next reads the store
    (`getStore` flushes; `peekStore` is for the no-placements and
    no-sixels questions only) or at the end of the feed. Without it a
    flood of line feeds or SU/SD rebuilt the placement list per line
    (1024 tall placements: 19 s per MiB; now about 0.1 s, as with none).
    Kitty: `t`, `T`, `p`, `d`
    (every selector; upper case frees every picture left without a
    placement, except `I`/`N`/`R`, which free what they name, as kitty's
    `filter_refs`; id 0 and number 0 name nothing, so `d=i` without an
    id or a range from 0 never takes sixel or id-less pictures), `q`
    (`z` clamped to 32 bits, as it reaches the real terminal); formats 24, 32 and 100 (PNG through
    `Cmedit.Image`), `o=z`; ids, numbers (`I`), placement ids, source
    rectangles, cell offsets, `c`/`r`, `C`, `z`; quiet levels.
    **Transmission is direct only (`t=d`)**: a file, temporary file or
    shared-memory name would let the child make the editor read any path
    (cmedit's own `i=32` probe gets EINVAL). Animation frames and Unicode
    placeholders get EINVAL. A chunked transfer decodes each chunk's
    base64 as it arrives (kitty's rule; clients may pad every chunk),
    gathers the bytes into 1 MiB blocks (`Gather`: thousands of 3 KiB
    pinned pieces would cost a third more, and merging pairs as they
    came took a 64 MiB picture to 800 MB), and answers at the end; a bad
    chunk swallows the rest and becomes the answer. Sixel: `Sixel.decodeSixel` (VT340
    palette, HLS/RGB registers, raster attributes, P2=1 transparent,
    else the panel's background), cursor below the picture at the left
    margin (right of its last row with ?8452; nothing moves with DECSDM,
    which draws at the top left). Bounds: one picture `maxImgPixels`
    (4096²), the store `maxStoreBytes` (96 MiB) and `maxImages` (1024;
    the oldest go first, with their placements), `maxPlacements` (1024),
    a transfer `maxTransferBytes`, a box 1000×1000 cells.
  - *Showing them*: the real terminal draws them only while nothing
    covers the panel (`termGfxActive`: graphics caps, a cell size, no
    menu, dialog, context menu, search, load or completion popup); then
    `App.termGfxOverlay` puts them up. On kitty each picture is uploaded
    once (ids `termGfxFirstId`..`termGfxLastId`, 2 800 000 000 to
    3 000 000 000, between Quick Look's and the folder tiles' ranges and
    clear of the text overlay's; `VtGfxSpec` checks every range is
    disjoint) and its pieces in view are placements (`a=p`, native size or
    stretched with `c`/`r`) re-sent only when they change; a picture the
    panel's terminal has dropped is freed there. On sixel the pieces are
    cropped and scaled (`cropScale`) and repainted when anything about
    them or the cells under them changed, the old boxes repainted first
    (the damage it returns). `placePieces` clips a placement to the grid.
    Otherwise `Render.drawTermPanel` draws them as half-blocks
    (`halfBlockAt`, worked out per visible cell at most nine samples a
    half; a stretched cell takes the one pixel it falls on), never kept
    in the placement (a 1000×1000 box times 1024 placements). **Both
    draw only `drawnPlaces`**: the newest placements in view until their
    cells add up to twice the grid; without it a program's thousand
    full-screen placements cost every frame a thousand pictures.
  - *Pixels and hints*: SGR-Pixels (?1016) is taken only with a cell
    size. While the panel's program wants it (`termWantsPixels`) the
    driver switches the real terminal to pixel reports too
    (`pixelMouseUpkeep`), and `gridPx` gives the child pixels from the
    grid's corner (the cell's centre when the real terminal sent cells);
    a drag still owed to the child (`termChildDrag`) is clamped to the
    grid in pixels as in cells.
    OSC 22 (pointer shape: 1–32 of letters, digits, `-`, `_`; `vtPointerShape`)
    is set on the real terminal while the mouse is over the grid
    (`termPointerAt`, from `pointerShapeAt`). OSC 12 sets, and `?`
    queries, the cursor colour (`vtCursorColor`; OSC 112 resets); the
    driver emits it (re-formatted as `rgb:`) while the panel has the keys
    and the theme's otherwise (`drvTheme` holds the colour last sent).
    XTVERSION answers `cmedit`, which `Caps.supportsUndercurl` lists, so
    a nested cmedit draws curly underlines.
  - *Cost (measured at -O2)*: feeding is on the event loop. A 1920×1080
    RGBA picture takes about 70 ms spread over its chunks, 18 ms of it in
    the last (assembling and placing); 4096² about 600 ms, 150 ms in the
    last; a 1920×1080 PNG 140 ms (70 ms decoding at the end); a
    1920×1080 sixel string 60 ms at its end. A 4096² picture raises peak
    RSS to about 450 MB (the transfer and its GC overhead) and it settles
    at about (F+1)×live; deleting the picture gives it back at the idle
    collection (80 MB). `App.recordGfxStat` forces the mode string it
    keeps: a thunk there kept the last picture's pixels alive.
  - *Titles (`VtTitle`)*: OSC 0/2 updates `tmTitle` via `sanitizeTitle`
    (strips C0/DEL/C1 and invisible format controls, caps to
    `maxTabTitleCells` = 28 with `takeCells`); empty titles fall back to
    the shell basename. Never forwarded to the real terminal's title.
  - *Directory (`VtCwd host path`)*: OSC 7 `file://host/path`,
    percent-decoded, control characters refused; sets `tmCwd`,
    `tmCwdOsc` and `tmCwdHost`. Follow Terminal Folder only follows a
    host that is this machine (`folder-view.md`, "Terminal coupling").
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
  `cellLink`, so the frame never carries the child's links. What does
  reach it is re-made by the editor, never the child's bytes: pictures
  (decoded, then uploaded or encoded by the driver), the cursor colour
  (parsed to RGB) and the pointer shape (a checked name).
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
  `test/TermCoupleSpec.hs`, `test/VtGfxSpec.hs` (pictures, host queries,
  hints, hostile input) and `test/SixelSpec.hs` (the decoder, against an
  ImageMagick fixture); `docs/plans/bench/pty_term_gfx.py` (kitty,
  sixel and silent hosts, hints, pixel mouse); `docs/plans/bench/pty_term.py` (scenarios
  `activity`, `headermenu`, `vtwire` among them) and `pty_term_couple.py`
  (`flood`: 100 stalled 16 MiB claims; `forged`: a `cat` of forged marks).
