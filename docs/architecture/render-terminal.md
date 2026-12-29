# Renderer, terminal capabilities and ambient hints

**Covers:** `src/Cmedit/Render.hs`, `src/Cmedit/Caps.hs`, `src/Cmedit/Link.hs`, `src/Cmedit/Ansi.hs`, `src/Cmedit/Input.hs`, `src/Cmedit/FontFineData.hs`, `src/Cmedit/FontFineStylesData.hs`, `src/Cmedit/FontMonoData.hs`, `src/Cmedit/FontMonoStylesData.hs`, `src/Cmedit/GlyphCache.hs`, `src/Cmedit/TextStrip.hs`, `src/Cmedit/ProseStrip.hs`, `src/Cmedit/ChromeGfx.hs`, `src/Cmedit/TextOverlay.hs`, `src/Cmedit/GuiSurface.hs`, `cbits/cmedit_gui.c`, `test/RenderCacheSpec.hs`, `test/TextOverlaySpec.hs`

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
  (`file-transfer.md`, "File transfer over the tty").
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
  size), or while the terminal panel's program asked for ?1016
  (`EditorTerm.termWantsPixels`; see `terminal.md`). Menus, dialogs and panels get plain cell reports from the terminal,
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

## Optional Kitty Full Graphics Mode (plan 0049 Phases 1–3)
- Opt-in via `text-render = kitty` / `graphics` (`cfgTextRender`, default
  `terminal`), `--text-render=kitty`, or live via `View -> Full Graphics Mode`
  (`MAToggleGraphicsMode`, shown only on Kitty terminals with known `edCellPx`
  and pruned elsewhere).
- Starts immediately on frame 1 using our embedded hand-rolled 4-style monospace
  family `CMeDit Mono` (Regular in `Cmedit.FontMonoData`, plus raw-DEFLATE
  lazy-unpacked Bold / Italic / Bold Italic in `Cmedit.FontMonoStylesData`,
  wired into `builtinTextFaces`, default `text-font = builtin`). `JTextFont` / `SMTextFont` asynchronously attaches up
  to `maxFallbackFaces = 4` system fallback faces (CJK/symbols) or loads a
  custom `text-font` family (`--text-font=NAME`, `system`, or family name) via
  `FontProvider`.
- `Cmedit.GlyphCache` shares bounded, single-`ppem` glyph coverage mask caches
  and direct-RGBA / `copyBytes`-accelerated opaque (`blitOpaqueSubRgba`,
  `fillRGBA`, `fillRectRGBA`) / rounded-rect / circle / alpha-clipped blitters
  between `FineFont` (4 quarter-pixel phases), `ProseStrip` (4 phases), and
  `TextStrip` (`SingleMaskCache`, 1 integer-snapped phase with optional 12°
  synthetic oblique, capped at `maxSingleCacheGlyphs = 256` per style/fallback
  face).
- `Cmedit.TextStrip` packs each covered plain-text row into a collision-free
  `RowStripKey` (64-bit FNV-1a digest + exact 16-byte/cell payload + metrics +
  face/fallback IDs + optional pixel bar/block cursor), supporting synthetic
  bold/oblique, 2-cell wide glyphs (`flagWide` + continuation skip), and
  multi-font fallback chains. Uncovered glyphs (e.g. combining marks) fall back
  per-row to terminal cells.
- `Cmedit.ChromeGfx` renders full-screen UI chrome in `CMeDit Fine` (Regular +
  real hinted `CMeDit Fine Bold` via `Cmedit.FontFineStylesData` and lazily
  initialised `fcBoldMasks` in `FineCache`) + mini
  vector file icons (`Cmedit.Icons`): menu bar, status bar (modified dot +
  zoom/Prose badge), hint bar (keycap pills), explorer sidebar, vertical/horizontal
  scrollbars (reflecting smooth `edScrollPx` and variable-height Prose View
  lines), and floating `z = 2` popups (menu-bar dropdowns, context menus,
  autocomplete cards with cached drop shadow).
- `Cmedit.TextOverlay` owns three disjoint Kitty ID ranges inside
  `2100000000..2400000000`: text strips (`2100000000..2350000000`, `z = 0`,
  LRU cap 256), UI chrome (`2350000000..2390000000`, `z = 0`/`z = 1`, LRU cap
  128), and floating popups (`2390000000..2400000000`, `z = 2`, LRU cap 16).
  Modal cards use the same popup range at `z = 6` and trim the cache to two entries.
  Zero strip RGBA is retained on the host and all host caches clear on wipe or
  leaving mode. Supports smooth sub-cell pixel scrolling (`edScrollPx` via
  `kittyPlaceAt` `(ox, oy)` + top/bottom crop), font zoom (`edTextZoom` via
  `Ctrl+=`/`Ctrl+-`/`Ctrl+0` & `Ctrl+wheel` + `renderGfxTextRows`), SGR-Pixels
  (`?1016h`, `textPixelMouseWanted`) mouse hit-testing fenced off under menus
  and dialogs, and pixel-exact horizontal clipping (`subtractIntervals`) around
  narrow cell-rendered occluders with zero re-uploads.
- `Cmedit.ProseStrip` provides mixed-size proportional prose & Markdown editing
  (plan 0049 Phase 3, `prose-mode = on|off`, `--prose`, `View -> Prose View`),
  reusing `Cmedit.TextShape` (GPOS/kern shaping over all 8 embedded styles of
  `CMeDit Fine` and `CMeDit Mono` — Regular, Bold, Italic, Bold Italic — plus up
  to `maxProseFallbacks = 4` system fallback faces via `proseFaceTableWith`,
  falling back to synthetic bold/oblique only on system fallbacks) and
  `Cmedit.GlyphCache` (`GlyphPhases` 4-phase quarter-pixel masks, bounded to
  `maxProseCacheSlots = 16` × `maxProseCacheGlyphs = 256`).
  - `layoutProseLineWith` + `wrapProseLayout` are the single source of truth for
    proportional word-wrap (`ProseVisualRow`, `ProseVisItem`, Up/Down
    `visualStep`, wrapped selection slicing via `proseRowSelection`), unwrapped
    horizontal pan (`edLeft` → `pskScrollX`), and `proseHitTest` across H1–H6
    headings, inline code pills, blockquotes, and fenced code blocks.
  - Variable-height smooth scrolling (`scrollTextPx`), bounded `ensureVisibleProse`,
    and `buildVScrollSpec` track true per-line pixel heights across tall headings
    and wrapped paragraphs.
  - Optional live-preview syntax hiding (`prose-live-preview = on|off`,
    `cfgProseLivePreview`, default `on`) collapses Markdown delimiters (`# `,
    `> `, `***`/`___`, `**`/`__`, `*`/`_`, `` ` ``, `~~`, `[`, `](url)`) to zero advance on
    non-cursor lines while revealing raw syntax immediately on the cursor line
    and preserving exact click-to-column mapping.
  - `Cmedit.TextOverlay` caches variable-height `ProseStripKey` strips in
    `tdProseKitty` with zero-upload scrollback. Kitty and the native window
    share `proseDiagnostics`, which groups visible diagnostics, applies the
    cell renderer’s severity and gutter rules, and clips each span to its
    visual row. Strip keys include colour changes indexed by source column.
    The renderer uses shaped glyph advances for squiggles, so the same span
    follows proportional text, ligatures and horizontal scrolling.
- `Cmedit.GuiSurface`, `platform/{posix,windows}/Cmedit/GuiPlatform.hs`, and
  `cbits/cmedit_gui.c` implement the optional 60+ FPS native GUI window backend
  (`--gui`, `Cmedit.App.runGui`).
  - `renderGuiSurfaceIO` maintains a persistent mutable `winW × winH × 4` RGBA
    backbuffer (`gsBackbuf`, capped at `4096 × 2160`) with content-addressed
    strip/chrome/popup placement diffing, bounded strip/chrome RGBA LRU caches
    (`maxGuiTextStripCache = 96`, `maxGuiChromeCache = 96`), `copyBytes`
    (`memcpy`) opaque blitting (`blitOpaqueSubRgba`), underlying-region restore
    before alpha-blended popups (zero shadow double-blend), and tight dirty
    rectangles `Maybe (dx, dy, dw, dh)` (`Nothing` skips present).
  - `cbits/cmedit_gui.c` speaks raw wire protocols directly over Unix sockets
    with zero external link dependencies (`-lX11`/`-lXext`/`-lwayland-client`
    not needed): **Wayland** double-buffered `wl_shm` (`wl_buffer.release`
    tracking, per-buffer missed-damage accumulation, partial `damage_buffer`)
    and **X11** MIT-SHM (`QueryExtension` → `ShmQueryVersion` → `ShmAttach`
    verified via `GetInputFocus` sync + `IPC_RMID` → `ShmPutImage`), with
    automatic fallback to partial-rect chunked ZPixmap `PutImage` on remote X11.
  - Full `Screen` cell-grid fallback ensures modal dialogs and non-text views
    work cleanly inside the native window.
  - The window composites bitmaps and editable annotations at the canvas
    size. SVG and page views reuse the background vector and page jobs.
    `gsPicture` caches one opaque viewport raster, bounded by
    `maxGuiSurfacePixels`. Dirty rows restore the corresponding pixels
    before drawing transient edits and the floating palette. The native
    folder view reuses the terminal's tile, label and Quick Look rasters
    through `DirOverlay.nativeFolder` (see `folder-view.md`).
    Kitty file transfer never starts (no XTVERSION reply). Teardown stops a
    running move or copy and the git badge job, as in `runTui`.
- **Graphical dialogs**. In Full Graphics Mode, `ChromeGfx.modalFrame`
  uses the original cell layout for dialog controls, the file browser,
  Quick Open and definition choices. It renders the background without
  the modal and places the dialog above it in Kitty and the native window.
  Loading uses a small animated card. Input still uses the original editor
  state. Unsupported layouts and oversized cards retain the cell screen.
  A missing Fine glyph in a card label uses the active text face and its
  fallback chain. Font identities participate in the cache key.
- **Workspace search and path completion**. `buildPanelSpecs` builds
  per-row chrome keys for the visible search region and folder path list.
  The original screen provides field clipping, cursor positions and styled
  result matches. Opening a confirmation keeps search as the background
  and suppresses its caret. Search never enables document text strips.
- **Shared graphical controls**. `chromeOverlayActive` gates bars,
  explorer, scrollbars and graphical popups across document types.
  `textOverlayActive` additionally requires a plain-text document, keeping
  row strips, prose, zoom and text mouse handling out of specialist views.
  `withPixelMenu` marks only the transient rendering copy of the editor
  when a graphical menu can cover a picture. Unsupported menus keep the
  cell fallback. Folder tiles, Quick Look and the folder context menu
  keep their own Kitty IDs. `dirPixelCtxMenu` prevents a duplicate popup.
