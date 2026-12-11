# Plan 0049: Optional Kitty-Based Graphical Text Editing

## Motivation

CMeDit already ships its own TrueType/CFF/Type1 parser (`Cmedit.Font`), FreeType v40 greyscale bytecode hinter (`Cmedit.FontHint`), analytic coverage rasteriser (`Cmedit.Raster`), system font discovery (`Cmedit.FontProvider`), embedded hand-rolled fonts (`CMeDit Fine`, `CMeDit Mono`), and bounded Kitty graphics drivers (`Cmedit.DirOverlay`, `Cmedit.PageStrip`).

Terminal cell grids work everywhere and remain the default, but Kitty-capable terminals (Kitty, Ghostty, WezTerm, Konsole) can display pixel-exact RGBA placements at native resolution with shared-memory / zlib transport (`Cmedit.Gfx`). Rendering the editor's text viewport as **content-addressed, per-visual-row RGBA strips** laid down via `kittyTransmit` + `kittyPlaceAt` — together with full-screen graphical UI chrome in `CMeDit Fine` + vector icons — decouples text typography, decorations (true anti-aliased undercurls, crisp thin bar cursor, sub-pixel/hinted glyphs), font zoom, and smooth pixel scrolling from terminal cell limitations, while keeping typing O(1 line) and scrolling zero-upload.

## Architecture & Phases

### Phase 1 — Groundwork (implemented)

Cell-aligned monospace graphical text strips, opt-in via `text-render = kitty` (config) or `--text-render=kitty` (CLI); default remains `terminal`.

1. **Shared glyph-mask engine (`Cmedit.GlyphCache`)**
   - Extracts the bounded, single-`ppem` glyph coverage mask rasteriser and direct-RGBA blitters from `Cmedit.FineFont` into a reusable module.
   - Provides both 4-phase quarter-pixel masks (`GlyphPhases`, used by `FineFont` and proportional prose) and 1-phase integer-snapped masks (`SingleMaskCache`, capped at 256 glyphs, ~17 KiB per ASCII monospace face, with optional 12° synthetic oblique).
2. **Per-visual-row strip rasteriser (`Cmedit.TextStrip`)**
   - Pure / `ST` rasteriser taking a loaded monospace `TextFaceSet`, `TextMetrics`, and a row cell slice.
   - Packs each covered row into a collision-free, content-addressed `RowStripKey` (64-bit FNV-1a digest compared first + exact 16-byte-per-cell payload + metrics + face IDs + optional pixel cursor).
   - Renders opaque RGBA strips with coalesced background fills, hinted 1-phase glyph blitting (with synthetic 1 px bold & 12° oblique when dedicated Bold/Italic faces are absent), dim/reverse resolution, pixel-crisp underline / anti-aliased sine-wave undercurl / strikethrough, and pixel bar/block cursor (`edOverwrite` aware).
3. **Kitty per-row overlay driver (`Cmedit.TextOverlay` + `Cmedit.App`)**
   - Owns Kitty image IDs `2100000000..2400000000` (disjoint from single-picture, image-edit, PDF strip, folder-view menu, and folder-view tile ranges).
   - Resident LRU cache capped at `maxTextKittyResident = 256` strips on the terminal; 0 bytes of strip RGBA cached on the host; all host caches cleared on wipe or leaving plain-text view.
   - Places strips at native 1:1 pixels (`kittyPlaceAt` on `z = 0`) so identical lines share one upload, typing edits 1 row, and scrolling moves placements with zero re-uploads.

### Phase 2 — Full-Screen Graphical Chrome & Independent Metrics (implemented)

1. **Live View menu toggle & embedded hand-rolled `CMeDit Mono` default**
   - `View → Full Graphics Mode: on/off` (`MAToggleGraphicsMode`, mnemonic `&G`) is shown in Kitty terminals with known cell pixel size (`edGfxKitty && isJust edCellPx`) and pruned elsewhere. Toggles `cfgTextRender` live and resets `edTextZoom` / `edScrollPx` when turning off.
   - Embeds our hand-rolled 4-style `CMeDit Mono` family (`Regular` in `Cmedit.FontMonoData`, plus DEFLATE-compressed `Bold` / `Italic` / `Bold Italic` unpacked lazily via `Cmedit.Inflate.inflateDyn` in `Cmedit.FontMonoStylesData`; `builtinTextFaces` populates all 4 style slots with real hinted outlines and cursive coding italics for `a`/`f`/`l`). `newTextDrv` seeds `tdFaces` immediately on startup so Full Graphics Mode renders on frame 1 with zero disk scan; `text-font = builtin` (default, accepts `"builtin"` / `"cmedit-mono"`, `"system"`, or a custom family name, plus `--text-font=NAME`) keeps `CMeDit Mono` as the primary face.
2. **Full-screen graphical UI chrome (`Cmedit.ChromeGfx`)**
   - Renders menu bar, status bar (with modified indicator dot & zoom badge), hint bar (with rounded keycap pills), explorer sidebar (header, tree rows, disclosure triangles, mini vector file-type icons from `Cmedit.Icons`, badges, collapsed strip), and vertical/horizontal scrollbars (reflecting smooth `edScrollPx`) in `CMeDit Fine` under Kitty IDs `2350000000..2390000000` (`z = 0` sidebar/scrollbars, `z = 1` bars, LRU cap 128).
   - Renders floating popups — menu-bar dropdowns, text/explorer context menus, and autocomplete popups — as alpha-blended `CMeDit Fine` cards with cached drop shadows at `z = 2` (`2390000000..2400000000`, LRU cap 16), sharing `tdFineCache` and `tdMenuBackdrop`.
3. **Horizontal source-rect clipping (`subtractIntervals`)**
   - Any narrow popup that falls back to cell rendering (e.g. an autocomplete or menu item outside `CMeDit Fine` coverage) slices intersecting text rows into left/right `kittyPlaceAt (x, y, w, h)` placements around the cell-rendered rectangle — routing through `renderGfxTextRows` so underlying cached strips are reused with **zero re-uploads**.
4. **Smooth sub-cell pixel scrolling (`edScrollPx`)**
   - Mouse wheel scrolling advances `edScrollPx` smoothly in `0 .. gCh - 1` (1.5-line step) and rolls over `edTop` across row boundaries; `TextOverlay` emits `kittyPlaceAt` sub-cell `(ox, oy)` offsets and top/bottom `(y, h)` source crops with zero strip re-uploads.
5. **Independent font zoom + SGR-Pixels (`?1016h`) mouse hit-testing**
   - `Ctrl+=` / `Ctrl+-` / `Ctrl+0` and `Ctrl+wheel` adjust `edTextZoom` (`-4..10`, `60%..360%`), scaling graphical glyph cells `(tggCw, tggCh)` independently of terminal cell size; `renderGfxTextRows` computes zoomed row slices cleanly, and `statusRightInfo` shows the zoom percentage when zoomed.
   - `pixelMouseUpkeep` enables SGR-Pixels (`?1016h`) while editing in Full Graphics Mode (`textPixelMouseWanted`), and `mouseBufPos` / `inTextArea` map exact terminal pixel coordinates `mePx` through `textGfxGeom` + `edScrollPx` (fenced off under menus and dialogs).
6. **Multi-font fallback chains & 2-cell wide glyphs**
   - `TextFaceSet.tfsFallbacks` holds up to 4 system fallback faces (CJK, symbols, sans/mono) loaded asynchronously via `FontProvider`; primary `CMeDit Mono` (or configured `text-font`) is always checked first, and fallback faces resolve missing codepoints on the fly with bounded per-fallback `SingleMaskCache`s.
   - `TextStrip` handles 2-cell wide glyphs (`flagWide`, skipping the `'\0'` continuation cell) across both `CMeDit Mono`'s built-in 2-cell emoji and CJK/symbol fallback faces.

### Phase 3 — Rich Proportional Editing & 60+ FPS Optional Native GUI Backend (implemented)

1. **Mixed-size proportional Prose & Markdown editing (`Cmedit.ProseStrip`, terminal-first in Kitty + `--gui`)**
   - Opt-in via `prose-mode = on|off` (config, default `off`), `--prose` / `--no-prose` (CLI), or live toggle `View → Prose View: on/off` (`MAToggleProseMode`, mnemonic `&V`; auto-enables `cfgTextRender` when turned on, adds a `"Prose"` badge to the status bar, pruned outside Kitty/GUI plain-text mode).
   - Reuses `Cmedit.TextShape` (`shapeRun` with GPOS + legacy kerning over all 8 embedded styles of `CMeDit Fine` and `CMeDit Mono` — `Regular`, `Bold`, true humanist/coding `Italic`, and `Bold Italic` via `Cmedit.FontFineStylesData` / `Cmedit.FontMonoStylesData` — plus up to `maxProseFallbacks = 4` system fallback faces from `tfsFallbacks` via `proseFaceTableWith`) and `Cmedit.GlyphCache` (`GlyphPhases` 4-phase quarter-pixel coverage masks, reserving synthetic 12° oblique / 1 px bold strictly for system fallback faces).
   - Supports mixed-height headings (`H1`–`H6` with H1 bottom divider on the final visual row), inline Markdown spans (`***bold italic***`, `**bold**`, `*italic*`, `` `inline code` `` rounded pills, `~~strike~~`, `[label](url)`), `> blockquote` continuous accent bars, bullet/ordered lists, horizontal rules, and fenced code blocks (`inFenceAt` bounded 256-line scan) switching to `CMeDit Mono`.
   - **Proportional word-wrap & horizontal pan**: `wrapProseLayout` splits long proportional paragraphs at word boundaries into `ProseVisualRow` slices (`ProseVisItem` in `proseViewportItems`), supporting Up/Down `visualStep`, wrapped selection slicing (`proseRowSelection`), and exact `proseHitTest`. When word-wrap is off, `edLeft` drives `pskScrollX` horizontal pan cleanly.
   - **Variable-height smooth scrolling & visibility**: `scrollTextPx` rolls over exact per-line/wrapped pixel heights; `ensureVisibleProse` scans a bounded screenful around the cursor; `buildVScrollSpec` sums actual variable prose heights (bounded scan with O(1) fallback for huge files).
   - **Live-preview syntax hiding (`prose-live-preview = on|off`, default `on`)**: `parseProseSpans` stays 100% lossless with `psSyntax :: !Bool`; non-cursor lines collapse `# `, `> `, `**`/`__`, `*`/`_`, `` ` ``, `~~`, `[`, `](url)` to zero advance while preserving sub-pixel click-to-column accuracy, and the cursor line immediately reveals raw delimiters for effortless editing.
   - Bounded `ProseGlyphCache` (`maxProseCacheSlots = 16`, `maxProseCacheGlyphs = 256`) and content-addressed `ProseStripKey` integrated into `Cmedit.TextOverlay` with variable-height `kittyPlaceAt` placement, smooth `edScrollPx` top/bottom crop, horizontal clipping, zero-upload scrollback, and full cache teardown.
2. **60+ FPS optional native GUI window backend (`--gui`)**
   - **Incremental dirty-rect RGBA compositor (`Cmedit.GuiSurface.renderGuiSurfaceIO`)**: keeps a persistent mutable `winW × winH × 4` RGBA backbuffer (`gsBackbuf`, capped at `maxGuiSurfacePixels = 4096 * 2160`), diffs text/prose/chrome/popup keys & placements against the previous frame, caches bounded strip/chrome RGBA (`maxGuiTextStripCache = 96`, `maxGuiChromeCache = 96`), blits all opaque text and chrome strips via C `memcpy` (`blitOpaqueSubRgba`) and fast row-doubling `fillRGBA`/`fillRectRGBA`, restores underlying strips before alpha-blending active `z = 2` popups (eliminating drop-shadow double-blending), and emits a tight dirty rect `Maybe (dx, dy, dw, dh)` (`Nothing` skips present).
   - **Zero-dependency POSIX wire-protocol present (`cbits/cmedit_gui.c`, `guiPresentRect`)**:
     - **Wayland**: double-buffered `wl_shm` (`g_wl_buf_id[2]`, `wl_buffer.release` tracking, per-buffer missed-damage accumulation, partial `wl_surface.damage_buffer`) + `xdg_wm_base` + `wl_seat`.
     - **X11**: raw-wire **MIT-SHM** (`QueryExtension "MIT-SHM"` → `ShmQueryVersion` → `ShmAttach` verified via `GetInputFocus` sync + `IPC_RMID` → `ShmPutImage` over the dirty rect, with queued X11 event buffering) and automatic fallback to partial-rect chunked ZPixmap `PutImage` for remote/SSH X11 — zero `-lX11`, `-lXext`, or `-lwayland-client` link dependencies, preserving `make static`.
   - Cross-platform `Cmedit.GuiPlatform` split across `platform/posix/Cmedit/GuiPlatform.hs` and `platform/windows/Cmedit/GuiPlatform.hs` (cleanly passes `make windows-check`), with full `Screen` cell-grid fallback so every dialog and non-text view works inside the native window.
   - Wired into `Cmedit.App.runGui` (`Drv.drvGui`), reusing 100% of the event loop, multi-click timing (`annotateClicks`), effects, background jobs, linters, sessions, and crash-recovery journals without emitting terminal escape sequences to stdout.
   - **Measured `1080×720` (`-O2`) performance**:
     - Cold full raster: `8.6–9.0 ms` (~111–116 FPS)
     - 1-char typing: `0.35–0.48 ms` (~2,100–2,880 FPS)
     - Smooth scroll (4 px/frame): `0.49 ms` (~2,046 FPS)
     - Dropdown menu hover: `1.50 ms` (~665 FPS)
     - Steady-state unchanged: `0.085 ms` (`Nothing` → 0 present cost)
     - Live X11 MIT-SHM present: `0.77 ms` full frame, `0.026 ms` dirty 1-line strip (`0.049 ms` partial `PutImage` fallback).

## Invariants & Bounds

- Default `text-render = terminal`, `text-font = builtin`, `prose-mode = off`, `prose-live-preview = on`: zero runtime, memory, or visual impact when off.
- Never activates on non-Kitty terminals or when `edCellPx` is unknown; `View → Full Graphics Mode` and `View → Prose View` are pruned everywhere else.
- Every structure is structurally bounded: `maxSingleCacheGlyphs = 256` per style/fallback face, `maxFallbackFaces = 4`, `maxProseFallbacks = 4`, `maxProseCacheSlots = 16`, `maxProseCacheGlyphs = 256`, `maxRowStripPixels = 8192 * 256`, `maxProseStripPixels = 8192 * 256`, `maxChromePixels = 1024 * 1024`, `maxGuiSurfacePixels = 4096 * 2160`, `maxGuiTextStripCache = 96`, `maxGuiChromeCache = 96`, `maxTextKittyResident = 256`, `maxChromeKittyResident = 128`, `maxPopupKittyResident = 16`, and all host caches (`tdFontCache`, `tdProseCache`, `tdFineCache`, `tdMenuBackdrop`, `tdIcons`) clear to empty on wipe or leaving text mode.
- Zero `unix` imports outside `platform/posix`; zero external X11/Wayland link libraries; passes `make windows-check`.
- The graphical folder view (plans 0047 and 0050) keeps its own pictures:
  `textOverlayActive` is false while a folder view is the active document,
  so its chrome stays cells and its menus are cell menus or its own z = 1
  pictures. Under `--gui` the folder view draws as cells (`edGuiWindow`
  turns `dirPixelsReady` off), since the window composites no
  terminal-graphics overlay. The graphical explorer mirrors the cell
  explorer's cut dimming (its drop-target pill is unreachable: a file drag
  starts only in the folder view, whose explorer is cells).
