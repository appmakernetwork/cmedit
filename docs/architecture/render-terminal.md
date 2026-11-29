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
- Sent: OSC 11, XTWINOPS 14/16, XTVERSION, kitty query, REP probe (2 chars
  + `REP 2` + DECXCPR; cursor column tells), DA1 last as fence.
- `Input` decodes OSC/DCS/APC, `?`-CSI `R`/`c`, CSI `t` into `KReply
  TermReply`; `applyBatch` eats them like `KFocus`. `applyReply` →
  `drvCaps :: TermCaps`; background and cell px go to `setDetectedDark`/
  `setCellPx`.
- Rule: ignorable output (OSC hints, private modes, title stack) is
  unconditional; corruptible output (REP, SGR colon forms, pixels) needs a
  probe reply or the `supportsUndercurl` whitelist. Never regress a dumb
  terminal.
- Bare `ESC ]`/`ESC P`/`ESC _` decode as Alt+]/P/_ if no payload follows
  within the ESC timeout.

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
