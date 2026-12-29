# CLAUDE.md

CMeDit is a terminal text editor written **from first principles in Haskell**,
a cross between Microsoft Edit (`msedit`) and nano, that has grown reading views
for CSV, images, SVG, PDF, DOCX/XLSX/EPUB/ODF, archives and huge files.
There is deliberately **no TUI framework** (no `brick`/`vty`): raw-mode
terminal control, the input parser, the renderer, menus and dialogs are built
directly on `termios` and ANSI/VT escapes. Every decoder (PNG, JPEG, JPEG XL,
WebP, GIF, DEFLATE, fonts, PDF, SVG) is hand-rolled too. Keep it that way.

Per-module responsibilities are in `README.md`. Plans, measurements and
rejected experiments live in `docs/plans/` (`0000-INDEX.md`, `completed/`),
and bench/check harnesses in `docs/plans/bench/`.

## Subsystem notes: read before touching a subsystem

Detailed per-subsystem invariants live in `docs/architecture/`, one file per
subsystem. The index below is imported from there; keep it, and the notes,
updated in the same commit as a design change. Cross-cutting rules stay in
this file.

A note records rules and the reasons for them, not history:
- build narrative, measurements and decisions go in the plan document;
- test counts and verification records go in the commit message.

Keep each note short enough to read in one go (a few hundred lines). When
one outgrows that, move the history out or split the subsystem.

@docs/architecture/README.md

## Build / test / run

```sh
make                # optimized ./cmedit (ghc --make -O2)
make check          # typecheck editor + tests only (-fno-code): ~10 s cold, ~3 s after an edit
make test           # build (-O1) and run the test suite (./cmedit-test): ~30 s run, plus 1-3 min to rebuild after an edit
make test-full      # the same suite at -O0 (./cmedit-test-o0), ~4 min run
make run            # build and launch
make windows-check  # typecheck against the Windows platform layer (works on Linux)
make windows        # native Windows build; only on Windows
make deb / rpm      # Debian / RPM package of the static binary (packaging/)
make release        # all GitHub release assets: tarball, .deb, .rpm (packaging/RELEASING.md)
make clean
```

- **Use `make`, not `cabal`.** The environment is offline with no Hackage
  index, so `cabal build` fails ("Could not read index"). GHC is 9.6.6.
- **Dependencies: GHC boot libraries only** (base, bytestring, text,
  containers, array, process, stm, directory, filepath, mtl, time; `unix` on
  the POSIX side only). Nothing can be fetched.
- **Platform layer is `Cmedit.Term`, twice**: `platform/posix/Cmedit/Term.hs`
  (termios/signals/ioctl, `statEntry`) and `platform/windows/Cmedit/Term.hs`
  (hand-rolled kernel32 FFI), identical export lists, chosen by `-i`
  (Makefile) or `if os(windows)` (cabal). **Everything outside
  `platform/posix` stays portable**: no `unix` imports in `src/`; use
  `DiskTime` for mtimes and `Term.statEntry` for stats. Run
  `make windows-check` after touching driver-level code.
- Tests are hand-rolled programs (`test/Spec.hs` plus per-area `*Spec.hs`),
  no framework, no per-test selector; it prints `Passed N, failed M` and
  exits non-zero on failure. To run a subset, edit the spec.
- **`make test` builds the suite at `-O1`; `make test-full` builds the same
  suite at `-O0`.** Use `make check` while iterating and `make test` for each
  finished piece of work. Run `make test-full` before a release and after
  touching histories, caches, editor state or background jobs (once the
  change has settled, not every round): space behaviour must not depend on
  the optimiser, and only `-O0` shows a lazy accumulator that strictness
  analysis would have rescued, so the memory-retention guards mean the most
  there. How much to run when is in "Working on large changes" below.
- Builds compile in parallel (`JOBS`, default `nproc` capped at 8; `make
  JOBS=1` to turn it off). Plain `make` never runs the tests. When several
  agents build at once, share the cores (`JOBS` about cores / builders).

## Verifying interactive (TUI) behaviour

The editor needs a real tty. Drive it through a **PTY harness**
(`docs/plans/bench/pty_*.py` are working examples): `os.openpty`, set
`TIOCSWINSZ`, exec `./cmedit` on the slave, write raw key bytes to the master
(arrows `ESC[A`, Ctrl-A `\x01`, SGR mouse `ESC[<b;x;yM`), and rebuild the
screen with a small VT emulator: `CSI row;colH`, printable UTF-8, `CSI 2J`,
DECSTBM `CSI t;b r` + `CSI n S`/`T`, REP `CSI n b`, skipping OSC/DCS/APC to
BEL/ST. A harness that answers none of the startup queries exercises the
portable fallback; one that replies (OSC 11 colour, `CSI ?62;4c` sixel,
`DCS >|name ST`, `CSI ?1;5R` REP probe, `APC Gi=31;OK ST` kitty) exercises the
upgrades. Pure `update`/buffer/parser logic is covered by `make test`.

## Working on large changes

Big asks are normal here: new subsystems, multi-section plans built by
several agents, optimisation campaigns, and "release level" work. How much
to ask for, and the standard, is the user's call. These notes don't lower
that bar. They keep a big job from stalling. What stretches big jobs is
mostly usage limits, not compile time: every limit hit idles the whole
session for hours and kills the agents that were running. Measured over
two weeks, an average agent turn re-read about 200k tokens of context, and
much of that came from avoidable reading, re-verification and review loops.

**Scale verification to the stage of the work; the standard is met at the
gates.**
- **While iterating:** run `make check`.
- **Each finished piece of work or fix round:** run `make test`, plus the
  PTY scenarios that exercise what changed.
- **At a gate** (a merge, the end of a plan section, a release candidate),
  run the full set once:
  - `make test`;
  - `make test-full` when the rule above calls for it, and always before a
    release;
  - `make windows-check` after driver-level or platform changes;
  - every PTY suite of the subsystems touched.

Don't re-run a suite on an unchanged tree for reassurance. Note the commit
it passed on; a reviewer checking the same commit need not repeat it unless
something looks wrong. A test that fails intermittently is a bug: fix it
when it first shows up instead of re-running until green. Don't run
timing-sensitive PTY suites while another agent is compiling.

**Keep context lean.** Every turn re-reads the whole context, so its size,
not the number of tool calls, is what spends the limit.
- Grep and read the relevant range, not whole large modules (`App.hs` and
  `Editor.hs` run to thousands of lines). Read a long doc by its headings
  (`grep -n '^#'`) and then the sections you need.
- Batch independent reads and searches into one command.
- Trim command output to what answers the question: `| tail`,
  `grep -E 'error|FAIL|Passed'`.
- Wait for background work by its completion notification, not by `sleep`
  or polling loops.
- Screenshots are costly; look at the ones that decide something.

**Delegating to agents.**
- **Brief like a peer.** Give the goal, the worktree, the scope, what has
  already been ruled out, which verification stage the agent owns, and how
  to report. `docs/plans/agent-brief-template.md` is a starting point.
- **Fresh agent or resume?** Between rounds of work with the same agent,
  consider whether handing the branch, the review findings and a short state
  note to a fresh agent makes more sense than resuming one whose context is
  already above about 250k tokens. Resuming keeps hard-won understanding;
  a fresh start is cheap (agents re-orient in minutes) and every turn after
  it costs a fraction.
- **Parallel lanes** suit features in different subsystems. Features that
  all edit the hub (`Editor*.hs`), `App.hs`, `Manual.hs` or one shared PTY
  harness merge painfully. Order those one after another, or merge `main`
  into each lane often. More lanes also spend the usage limit faster.
- **Leave work recoverable and visible.** Before a session or an agent
  stops, either commit it on a named branch (where commits are authorised)
  or say exactly which worktree holds uncommitted changes, and what is still
  unmerged into `main`.
- **Spanning several limit windows.** When a big ask will likely take more
  than one usage-limit window, say so early. Order the work so each window
  ends at a reviewable, recoverable point.
- **After a limit hit or restart,** first list which agents died and what
  each left (worktree status, last commit). Then continue from that state
  instead of redoing it.

**Reviews.** Independent reviews earn their cost: every recent plan's
review found real bugs (security, data loss, freezes, leaks). To keep the
rounds bounded:
- Sort findings into blocker, should-fix and nit.
- Fix blockers and should-fixes each round. Collect nits for one pass at
  the end, or record them as follow-ups.
- A re-review checks the fixes and what they touch; it does not re-review
  the whole feature. The loop ends when a round finds nothing above a nit.
- Findings about code that predates the change are follow-ups unless they
  are blockers.

**Measure a numeric target against its own reference first**, such as a
pixel difference from LibreOffice or a timing bar. That shows the noise
floor and whether the bar can be met, before anyone works toward it.

## Architecture

**Pure core, thin IO shell.** `Cmedit.Editor.update :: Key -> Editor ->
(Editor, [Effect])` does all editing, navigation, menus and dialogs. Anything
touching the world (clipboard, files, quit, title, bell, background jobs) is
an `Effect`; `Cmedit.App.perform` runs it and may hand results back to pure
callbacks (`setLoaded`, `onSaved`, `applyPaste`, `setError`, ...). **New side
effects are new `Effect` constructors, never inline IO.** Background work
(loads, parses, searches, journal) runs as driver jobs that post results to a
queue the event loop folds in, keyed so stale results are dropped.

**Layered pure model** (each imports only the earlier ones):
`EditorState` (records, `Effect`, layout, queries) → `EditorEdit` (movement,
undo, editing primitives, line ops, file properties) → `EditorDoc` (document
lifecycle/zipper, view plumbing, recents, nav history, save/quit flows) →
`EditorFind` (find/replace, match feedback, input history) → `Editor` (the
hub: `update`/`dispatchKey`, every key/mouse handler, menus/`runAction`,
dialogs, panels). The hub **re-exports the whole public API**; `App`,
`Render` and tests import `Cmedit.Editor` only. Put code in the lowest layer
whose imports suffice; handlers that call back into `runAction`/
`handleEditKey` stay in the hub.

**No import cycles.** `Cmedit.Menu` and `Cmedit.Dialog` are Editor-independent
data (`MenuAction`, `DialogKind`, pure field helpers); the hub interprets
them; `Render` depends on Editor/Menu/Dialog. Leaf modules stay leaves
(`History`, `ConfigFile`, `About`, `HelpCard`, `Zip`, `Formula`, `Xml`, ...).

**Multiple files via a zipper.** The active document lives directly in the
`Editor` fields; inactive ones are `Document` snapshots in `edBefore`/
`edAfter`. **Per-document state goes in both `Editor` and `Document` and
through `captureDoc`/`restoreDoc`.** Global UI state (explorer, browser,
menus, search panel) does not.

**Two coordinate systems.** Buffer `Pos` counts characters; the screen counts
display cells. Convert with `Cmedit.Width` (`colToDisplay`/`displayToCol`,
`wcwidth`, tabs). Never assume 1 char = 1 column.

**Word wrap is a guarded parallel path** (`lineSegs`, `segIndexOf`,
`visualOffset`, `moveVisual`, `ensureVisibleWrap`; `drawTextAreaWrapped`).
Keep both wrap and horizontal-scroll paths working. `ensureVisibleWrap`
walks *backward* from the cursor, O(screen); never recompute `visualOffset`
per candidate top (O(distance²)).

**Rendering is pure and diffed.** `Render.renderEditor :: Editor -> Screen`
builds a grid of styled `Cell`s; `renderFrame` diffs against the previous
`Screen` and emits only changed spans, threading SGR (and OSC 8 link) state
across the frame. Wide glyphs are a cell plus a `contChar` ('\0')
continuation; continuation cells carry the head's link. `renderEditorCached`
with a pure `RenderCache` (owned by `App`) is the fast path; `renderEditor`
stays the uncached oracle. Frames are wrapped in synchronized output (2026).
Details: `render-terminal.md`.

**Terminal capabilities: probe, reply, fold (`Cmedit.Caps`).** Startup fires
queries (OSC 11, XTWINOPS, XTVERSION, kitty graphics, an empirical REP probe,
DA1 last as a fence); replies arrive as `KReply` events folded into
`drvCaps`. **The rule for new features:** anything a silent terminal would
*ignore* (OSC hints, private modes, title stack) may be emitted
unconditionally; anything it would *corrupt on* (REP, SGR colon forms like
curly underline, pixel graphics) must be gated on a probe reply or the
`supportsUndercurl` whitelist. No reply means the portable stream; never
regress a dumb terminal.

**Input loop.** Raw mode, a reader thread parses bytes (`Input.nextKey`) onto
a `TQueue`; SIGWINCH pushes `KResize`. The loop **coalesces**: block for one
key, drain the queue, apply the batch through `update` (effects per key),
repaint once. ESC vs sequence is disambiguated by a short timeout. Kitty
keyboard protocol (`enableKittyKeys`, "disambiguate") is enabled so e.g.
Ctrl/Shift+Enter arrive (`KModEnter`); `Input.otherKey` must map
Ctrl/Alt combos back to the keys their legacy bytes produce, or shortcuts
regress. Focus reporting (`enableFocusEvents`) gives `KFocus` (focus-in triggers a freshness
poll). **`KUnknown []` is the EOF sentinel: no parse path may return it.**

**File opening.** Every open route funnels through `App.classifyFileWith`:
size and binary guards (`maxOpenBytes`; `looksBinary`, a NUL in the first
8 KiB), magic-byte sniffing (images, PDF, ZIP containers, `.svgz`) *before*
the binary refusal, then text decoding; a missing path is a new buffer.
Each format arrives as its own `LoadOutcome` with its own installer.
Interactive opens above `asyncThresholdFor` (content-cost aware: images,
PDFs, containers cross earlier) load on a background thread posting to `loadQ`, with a spinner
(`beginLoading`/`endLoading`; `edLoading` swallows input). Re-opening an open file switches to it
(`findOpenIndex`; the driver canonicalises paths).

**View modes.** Besides plain text: CSV table (`edCsv`), image/SVG
(`edImage`), pager (`edPager`), RTF/DOCX/EPUB reflow (`edRtf`), PDF
(`edPdf`, with page view `edPageView`), DOCX pages (`edDocx`), workbook
(`edSheets`). Conventions every read-only view follows, so check all of them
when adding or changing one:
- Read-only is enforced **twice**: the `*DisabledActions` list is pruned
  from the menus (`entriesFor`) *and* guarded in `runAction`, so shortcuts
  are inert; the view's key handler swallows editing keys.
- The vertical scrollbar is taught **twice**: `scrollBarInfo` (measure/draw)
  and the hub's `scrollBarTo` (act). A mode added only to the first gets a
  bar that tracks and does nothing when dragged.
- A view with no caret makes `computeCursor` return `Nothing`; mouse events
  in its text area are swallowed (except the wheel) so they never reach
  `handleEditKey` and the invisible buffer. A handler that sets
  `edMouseSelecting` must clear it on every release path.
- Views over binary files have no buffer: Save is refused, Save As is an
  *export* (`EffExportTo`, never retargets `edPath`), `isPlainDoc` is false.
  Views *derived* from a live buffer (RTF, SVG) never write back to it.
- `MAGoToLine` is reinterpreted per view (page, chapter, sheet) via
  `goToUnitOK`/`relabelEntry`, because laid-out rows move with the width.
- Its hint-bar entries (`EditorState.hintItems`) are buttons: each carries
  the `Key` a click presses (`Nothing` for gestures and key groups), so a
  hint whose key the view ignores is a dead button. See `ui-chrome.md`,
  "Hint bar".

## Memory and performance invariants

These came from real regressions; `docs/plans/completed/` has the numbers.

- **Bounded histories are `Seq`s pushed through `Cmedit.History.pushHist`**,
  never lists capped with `take` (`take n (x:xs)` retains what it promises
  to drop). Anything that accumulates with session length needs the same.
- **A `Text` that outlives its buffer must be `detach`ed** (`T.copy`): a
  slice pins the whole decoded file. Clipboard, find terms, history,
  completion candidates, snippets all copy.
- **Buffer writes are explicitly strict** (`Seq.adjust'`, banged lines):
  `Seq` elements are lazy and undo snapshots would chain thunks. Space
  behaviour must not depend on `-O2`.
- **`ptrEq` is only a fast path in front of a real comparison.** Under `-O2`
  it reported mismatches on untouched values; where no cheap `==` exists,
  use a counter (`edEditSeq`, `edDocSeq`, epochs).
- **Maintained state over recomputation** for anything read per keystroke or
  per batch (CSV widths/dirty/newline caches, `sessionShape`). Nothing on the
  per-batch driver path may walk a whole document.
- **The event loop collects when idle** (`App.idleGcDelayUs`, 30 s), paired
  with `--disable-delayed-os-memory-return` in the Makefile's `RTSOPTS`;
  together they return freed memory to the OS.
- **Parallel work goes through `JxlPar.parOrdered`** (or
  `parOrderedResumable`): output byte-identical at any capability count,
  cancellation-safe, at most four workers, placed with `forkOn`; the editor
  runs with `-qm`. Never a bare `forkIO` in a decoder. Background jobs go
  through `Cmedit.Jobs` (forked unmasked so kills land). Rules: `jxl.md`.
- **Hostile input is bounded before work starts** and malformed input is a
  `Left`, never an exception. Every format module has named caps
  (`max*`); new loops iterate what is present, never a declared count.
- Judge memory changes by peak RSS (`VmHWM`), not allocation counts.
- **Code size is resident memory.** A major GC reads the info table of every
  static closure in the program, and info tables live in `.text`, so most of
  the executable is paged in whatever the user is doing. Two things keep
  that down (plan `0045`); do not undo either casually:
  - **Cold modules carry `{-# OPTIONS_GHC -fno-spec-constr
    -fno-liberate-case #-}`** as their first line (those two `-O2` passes
    were a third of the binary). **A new module gets the pragma unless it is
    a hot loop**: decoders, rasterisers, fonts, `Render`, `TextBuffer`,
    `Width`, `Search`, `Regex`, `Syntax`, `Csv`, `Zip` stay at full `-O2`
    (without the passes JPEG XL and JPEG decode take twice as long).
  - **`make static` links twice** and orders sections with
    `packaging/link-order.py` (GC-read and startup code packed together).
    It degrades to the default order by itself; the binary is the same
    program either way.

## Cross-cutting UI rules

- **The rightmost column is the vertical scrollbar**, reserved by config
  (`scrollbar-vertical` → `loVBarW`), never by content (content-dependent
  reservation makes the wrap width oscillate). Use `loVBarW`, not a literal 1.
- **The explorer shifts the document area**: every text/CSV/image draw and
  mouse hit-test offsets by `loContentLeft` (0 with no folder open).
- **Menus: always `Editor.entriesFor ed mi`**, never `Menu.entriesOf`
  (entries are pruned and relabelled per context). Use display titles
  (`menuTitleDisp`) for bar geometry.
- **Adding a config key:** extend `Config`/`applyKey`/`configFields`/
  `configKeysHelp` (ConfigFile), add one `settingsSpec` row and one
  `applySettingRow` case. `updateConfigText` preserves comments and unknown
  lines.
- **Paint with `resolvedTheme`, never `cfgTheme`**, or `auto` and the
  picker's live preview break.
- **`HlCache` is self-validating**: never add invalidation calls.

## Gotchas

- **Raw mode must call `setRawMode`.** `NoBuffering` alone leaves
  IXON/ICRNL/ISIG on (Ctrl-S/Q eaten, Ctrl-C kills). ISIG is off on purpose:
  Ctrl-C is copy. Teardown runs via `bracket` in `runTui`; SIGTERM/SIGHUP
  throw to the main thread so cleanup still runs.
- **`Render.sanitizeGrid` is the last pass over every frame**: no control
  characters in any cell (a file could otherwise carry an OSC 52 clipboard
  write), no half of a wide glyph, invisible format controls shown as
  `U+FFFD`. New draw code may rely on it; `drawStr*` are width-aware anyway.
- **Chrome strings are measured and cut in cells** (`Width.strCells`/
  `takeCells`/`fitCells`/`dropCellsEnd`/`inputWindow`), never `take`/
  `length`. Per-character-styled rows use `Render.drawStyledW`. Hit-testing
  geometry (`dialogGeom`, `dropdownGeom`, status zones, `clickField`) uses
  the same functions.
- **A combining mark has no cell; it rides on its glyph (`cellComb`).**
  `Width.glyphCells` is the one rule for cursor maths and cell expansion;
  zero cells except at display column 0. Joiners and variation selectors are
  not `isCombining`. Marked cells never join a REP run; `displayToCol` skips
  marks.
- **Save As asks before replacing a file, and only the driver can know**
  (`EffSaveAs` → `askOverwrite`/`DKConfirmOverwrite`, target in
  `edSaveAsTarget`, or `saveAsTo`). Nothing
  is retitled until the save settles. Explorer rename refuses a taken name
  (`rename(2)` replaces silently).
- **The search case fold is length-preserving (`Search.normCase`, the only
  one).** `T.toLower` turns U+0130 into two code points and breaks offset
  mapping in Replace; never fold with it where offsets come back out.
- **Animation timers are kept across loop iterations** (`keepTimer` in
  `eventLoop`); a timer re-created per wake-up never fires under a stream of
  mouse-motion events.
- **File I/O that can block on big files goes through `Term`'s safe calls**
  (`RawFile`, `removeFileSafe`, `removeDirSafe`, `renamePathSafe`;
  `FileCopy.removeTreeSafe`). GHC's `unix`/`directory` unlink, rename and
  close and every Handle read/write/close are `unsafe` FFI calls: while one
  sleeps in the kernel the next GC waits and every thread freezes. Never
  create a temporary with a `WriteMode` Handle (it truncates, so `close`
  queues the whole file for writeback and a later unlink waits for it).
- **A path that exists is not necessarily a file.** Pipes and devices get one
  capped read (`isRegularFile`, `classifyBytes`); sniffing would consume the
  stream and `/dev/zero` would read forever.
- Clipboard prefers external helpers (`xclip`/`wl-copy`/`xsel`/`pbcopy`) and
  falls back to OSC 52 (`CopyOutcome` tells the driver).

## Marketing & documentation website

A separate repo at `~/work/appmakernetwork` (served at
https://appmakernetwork.com, where the in-app Help links point). Its
`cmedit/` directory holds `index.html`, `manual.html` (keep in sync with
`Cmedit.Manual`) and `whitepaper.html`. For website work, read
`~/work/appmakernetwork/CLAUDE.md` first and work there directly (plain static
HTML, no build step, Cloudflare Pages deploys on push to `main`, pretty-URL
rules, pages not to be restyled as a side effect); this repo stays the source
of truth for what the editor does.
