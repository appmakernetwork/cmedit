# Paged view and RTF view

**Covers:** `src/Cmedit/Rtf.hs`, `src/Cmedit/Pager.hs`

Two read-only views: the pager for files over `maxOpenBytes`
(`Cmedit.Pager`, `edPager`/`docPager`) and the formatted RTF view
(`Cmedit.Rtf`, `edRtf`/`docRtf`), a one-way projection of an `.rtf` buffer.

## Reader positions and bookmarks

The reader controls are described in `Commands` and enabled by
`EditorState.readerCommands`. `EditorReader.readerAction` checks availability
again when invoked. The normal document zipper still owns rendered content.
`Reading.Place` stores only scalar coordinates. Paragraphs and PDF text use
a source unit and line offset. The page strip uses a page and fractions
of page width. Picture crops apply only to matching source dimensions.
`resumeReading` consumes a stored position once. Explicit search jumps
clear it for that path. History and bookmarks share `seekReading`.

`ReadingFile` loads a bounded file beside the config and replaces it
through a temporary file on clean exit. It is independent of journal and
session files. Neither document contents nor rendered selections are stored.

## Pager (huge files)
- Memory must stay independent of file size (~30–44 MB for 281 MB).
- **Sparse index**: a byte offset per `pagerStride` (1000) lines, one
  streaming pass (`buildPagerIndex`, also sniffs BOM and EOL). `pgEol` is
  the split byte for index and reader, so CR-only files page.
- **Window** of decoded lines (`readPagerWindow`), refilled via
  `EffPagerFill` → `pagerFilled`, or `fillPagerNow` driver-side for paths
  that skip the key handler (startup, background load landing, resize).
- Every read bounded three ways: a stride of skipped lines, `count` lines,
  `maxPagerLine` (64 KiB) per line. Never drop the last cap: a file with no
  separators otherwise concatenates the whole file (51 GB resident).
- Read-only by construction (no buffer): editing keys swallowed,
  Save/Revert refused, Find/definition entries pruned as for images,
  except **Go To Line**, which is the point.
- Highlighting lexes each visible line from `initialState` (the true state
  would mean reading from the top).
- Selection is a line anchor plus the cursor. A copy uses only the
  decoded window and refuses an incomplete range or more than 128 lines.
- Config `paged-view = off` disables it.

## RTF view: derived, never serialised
- Wired like CSV: per-doc field, **Alt+T** (`handleAlt` picks `MAToggleRtf`
  over `MAToggleCsv` by extension; `dropViewModes` prunes the other View
  group).
- **One-way: no serialiser.** The buffer stays the document; Save writes
  it; leaving discards the projection. The model (bold/italic/underline/
  strike/colour/alignment/indent) cannot represent style sheets, tables,
  pictures, revisions, so writing back would lose them. Edit `.rtf` as
  markup (Alt+T; `Syntax` `RTF` lexer).
- Read-only: `handleRtfKey` swallows edits; `rtfDisabledActions` pruned +
  guarded (see CLAUDE.md).
- No cursor (`computeCursor` = `Nothing`): the buffer cursor is a point in
  the *markup*.
- `refreshRtf` in the `update` wrapper re-derives when the buffer moves, so
  Undo/Redo and staged replaces need no per-site hooks.
- An RTF doc stays `isPlainDoc`: its buffer is live and authoritative.

## Staleness: a counter, not `ptrEq`
- `rtfStale` compares `edEditSeq` (an `Int`), never the line `Seq`. Under
  `-O2` `ptrEq` reported a mismatch on an untouched buffer, and a whole
  document has no cheap `==` fallback, so every key re-parsed (169 ms/key on
  1.6 MB). Rule: `ptrEq` is only a fast path in front of a real comparison;
  without one, use a counter. A Spec *timing* test pins this.

## Selection (the model the PDF view shares)
- `rdCaret`/`rdAnchor`: a caret and optional anchor over laid-out (line,
  character) coordinates. `handleRtfMouse`: press/drag/release,
  double-click word, triple-click line; Shift+movement; Ctrl+A; Ctrl+C
  copies `rtfSelText` (detached).
- **Plain arrows scroll the window and leave the selection alone**; Esc
  clears it.
- **A plain click leaves nothing behind**: with no selection the view shows
  no cursor, so a stray click must not conjure one.
- **Caret drawn only while an anchor is set**, so `computeCursor` is still
  `Nothing` for an untouched document.
- **Re-wrap drops the selection** (`rtfRelayout`): indices address the old
  layout.
- The mouse handler sets `edMouseSelecting` (gates chrome mouse guards), so
  its release branch must **always** clear it, or the scroll bars jam.
- Mouse: the view owns only the wheel plus its selection; every other
  text-area event is swallowed. Falling through to `handleEditKey` would
  drag a selection through the invisible markup and set
  `edMouseSelecting`.
- Scrollbar: both `scrollBarInfo` and the hub's `scrollBarTo` (see CLAUDE.md),
  else the bar tracks but does nothing when dragged.

## Parsing and rendering
- Group-scoped state, a colour table; `{\*\...}` and `skipDestinations`
  skipped wholesale, so unmodelled constructs are ignored, not mis-rendered.
- `layoutRtf` → `RtfLine`s keyed on width in `rdCache` (recomputed on
  resize, never on scroll). `Render.drawRtf` feeds runs to
  `expandLineCellsFrom` as `baseAt`, so tabs and wide glyphs match the text
  view.
- Document colours only when `legibleOn` the theme (most RTFs say *black*
  text). `\fs`-large runs render bold (one terminal font size).
- `\strike` → `attrStrike` (SGR 9), ungated: unknown *numeric* SGR is
  ignored (unlike colon forms or REP).
