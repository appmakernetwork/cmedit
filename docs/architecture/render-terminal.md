# Renderer, terminal capabilities and ambient hints

**Covers:** `src/Cmedit/Render.hs`, `src/Cmedit/Caps.hs`, `src/Cmedit/Link.hs`, `src/Cmedit/Ansi.hs`, `src/Cmedit/Input.hs`, `test/RenderCacheSpec.hs`

`Cmedit.Render` builds and diffs frames, `Cmedit.Caps` folds probe replies,
`Cmedit.Link` supplies OSC 8 targets.

## Frame diff
- `renderFrame :: RenderCaps -> Maybe Screen -> Screen -> Builder` emits
  changed spans per row (small gaps bridged), SGR threaded across the frame.
  Wide glyph = head + `contChar` ('\0'); keep it so columns align.
- Hardware scroll: `ScrollHint` (band geometry + `edTop`) per `Screen`.
  `scrollPlan` builds the predicted shifted screen, emits DECSTBM + SU/SD
  only when a cell count beats the plain diff, then diffs against the
  prediction, so mispredictions self-repair and hints may be approximate.
- REP (`cellRun`/`emitRun`, printable-ASCII runs → `CSI n b`) gated on
  `rcRep`: a terminal ignoring REP drops cells.
- `App.renderNow` wraps each frame in mode 2026 sync marks.

## Render cache
- `renderEditorCached :: RenderCache -> Editor -> (Screen, RenderCache)`
  caches visible plain and wrapped rows plus line widths (h-bar); owned by
  `App` (`drvRenderCache`); `expandLineCellsInto`; pre-remapped rows for
  forced-background themes. `renderEditor` is the uncached oracle.
- `thRemap = Just f` must: pass cells with `fg` and `bg` both
  `ColorRGB`/`Color256` unchanged; be idempotent; map all text-area styles
  to exact `ColorRGB`/`Color256`. Checked by `test/RenderCacheSpec.hs`.

## Probes (`App.enterScreen`, `Cmedit.Input`, `Caps.applyReply`)
- Sent: OSC 11, OSC 4 (`0..15`, `Ansi.queryPalette`, also re-queried on
  focus-in beside OSC 11), XTWINOPS 14/16, XTVERSION, kitty query, REP probe
  (2 chars + `REP 2` + DECXCPR; cursor column tells), DECRQM `?1016$p`
  (SGR-Pixels mouse), DA1 last as fence.
- `Input` decodes OSC/DCS/APC, `?`-CSI `R`/`c`, CSI `t` into `KReply
  TermReply`; `applyBatch` eats them like `KFocus`. `applyReply` →
  `drvCaps :: TermCaps` (including `tcPalette` from bounded OSC 4 replies
  for indices `0..15`, parsed by `Caps.parseOscPalette`, with per-index
  xterm fallback when silent); background and cell px (clamped to `maxCellPx`)
  go to `setDetectedDark`/`setCellPx`.
- Rule: ignorable output (OSC hints, private modes, title stack) is
  unconditional; corruptible output (REP, SGR colon forms, pixels) needs a
  probe reply or the `supportsUndercurl` whitelist. Never regress a dumb
  terminal.
- **File transfer (OSC 5113)** is gated on XTVERSION alone (kitty 0.30+,
  `Caps.supportsFileTransfer`); its replies are the one OSC that `Input`
  reads in bulk and the reader routes past the key queue; while a session
  is live the reader's ESC wait is 250 ms (`Input.stretchWaits`)
  (`folder-view.md`, "File transfer").
- Bare `ESC ]`/`ESC P`/`ESC _` decode as Alt+]/P/_ if no payload follows
  within the ESC timeout.
- **SGR-Pixels mouse (1016)** is a corruptible upgrade: a terminal that does
  not know it keeps sending cells, which would then be read as pixels. Only
  a DECRQM reply of 1 or 2 (`CSI ?1016;Ps$y` → `TrDecrqm` →
  `tcPixelMouse`) unlocks it: the mode exists and can be switched. 0 (not
  recognised), 4 (permanently reset) and 3 (permanently set: switching off
  would fail too) count as unsupported.
- **It is on only while image edit mode's canvas takes the mouse**
  (`editCanvasLive`: focus on the picture, no dialog, menu, context menu,
  palette or loading; `App.pixelMouseUpkeep`, which also needs the cell
  size). Menus, dialogs and panels get plain cell reports from the terminal,
  and per-pixel motion never floods them. Exit sends `?1016l` too
  (`disableMouse`).
- **Every report is converted in the reader** (`Input.pixelMouseStep` over
  the shared `EditDrv.adrMouse`), so every handler (menu bar, explorer,
  status bar, bars, the toolbar, click counting) hit-tests in cells and the
  pixels ride along in `MouseEvent.mePx`.
- **The reader follows the terminal, not the driver.** A switch is an escape
  on its way; reports already in flight, or made before the terminal reads
  it, keep the old encoding. So the switch (`?1016h`, or `?1016l` +
  `?1006h`) goes out with a DECRQM for 1016 right behind it, in the same
  frame, and the reader changes how it reads reports only when that reply
  arrives (`pmLive`; the replies also reach `applyReply`). Everything before
  the reply was made before the switch took effect (the switch and the
  query travel in one write: the gap is microseconds). While a switch on is
  pending, a report off the grid cannot be cells and is read as pixels.
  Flipping the conversion when the escape is *queued* mis-scaled clicks
  around every toggle (a cell report divided by the cell size lands on the
  menu bar's corner).
- Sixel terminals without the reply draw at cell precision.
- **ESC ESC pushes the second ESC back** (`Input.decodeEsc`): a bare Esc
  (legacy keyboards) arriving just before a terminal reply must not turn
  the reply into typed keys. More replies arrive mid-session now (every
  1016 fence), so this collision is no longer theoretical.

## Ambient hints (no gate needed)
- OSC 22 pointer on hover change (`pointerShapeFor`, last in `drvPointer`);
  OSC 9 when search/Replace All/load ends unfocused (`notifyUnfocused`,
  `drvFocused`); title stack `CSI 22;0t`/`23;0t` so OSC 0 spares the
  shell's title; theme cursor colour.
- OSC 8: `cellLink` on `CellL` (`Cell c s` synonym kept). Targets:
  `Link.urlSpans` (http(s) in visible lines), `filePathUri` (explorer,
  search headers, status name; absolute only, so untitled/`cmedit://` never
  link). `EmitState` threads links like SGR. Every frame ends with the link
  closed so driver escapes cannot join it. Continuation cells must carry
  the head's link.
- Ctrl+Click / right-click URL → `EffOpenUrl` → `Clipboard.openUrl`
  (fire-and-forget, stdio swallowed, reaped), since mouse-reporting apps
  rarely see the terminal's OSC 8 clicks. Hover sets `edHoverUrl` (hand via
  `pointerShapeAt`, status hint over `edStatus`). `urlAtMouse` is the shared
  hit-test (never in CSV/image); any key clears hover in `handleEditKey`.
