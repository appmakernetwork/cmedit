# Workspace search/replace, document search, Go to Definition, Quick Open

**Covers:** `src/Cmedit/Search.hs`, `src/Cmedit/DocText.hs`, `src/Cmedit/Definition.hs`, `src/Cmedit/QuickOpen.hs`, `src/Cmedit/Regex.hs`, `src/Cmedit/EditorFind.hs`

Pure data and matching live in `Cmedit.Search`, `DocText`, `Definition`,
`QuickOpen` and `Regex`; the pooled walkers are in `App`.

## Search view (`edSearch`/`FSearch`)
- Keys: F4 find, F6 replace. `Ctrl+Shift+F/H` only via Kitty protocol
  (`Input.otherKey` → `KCtrlShiftChar`); Find menu is the fallback.
- Drawn whenever `edSearchMode` is set, **not** from focus, so menus and
  dialogs render over it and return to `FSearch`; keys gated on
  `edFocus == FSearch`. Offset by `loContentLeft`.
- `edSearch :: Maybe SearchState` is **global**, not per-document, and
  survives hide/show. F7 restores the selected row. F11 and Shift+F11
  walk visible matches, skipping collapsed groups and wrapping once.
- `ssSnapshot` captures the root, query, include/exclude fields and flags
  that produced the rows. The replacement field is independent. All replace
  paths, including confirmation, reject running or mismatched searches.
  Open-document search and Save All both use `currentBuffer` for parked
  CSV tables. Only successful writes establish a new saved grid.
- `Cmedit.Search` = fields, options, result tree (`FileResult`/`Match`, one
  `Match` per line), globs (`pathIncluded`/`dirPruned`, also the walker's
  pruning), row layout (`headerLines`/`resultRows`/`focusItems`) shared by
  `drawSearch` and hit-testing.
- `matchGlob` must stay memoised O(pattern × path): backtracking is
  exponential in stars (`*a*a*a*a*b` hangs the walker).
- Regex (`Cmedit.Regex`): Thompson-NFA/Pike-VM, compiled once
  (`Search.compileMatcher`), linear in the line, so `(a+)+b` cannot hang
  and no match is dropped to a budget. Matchers run per line: keep cheap.

## Search IO
- `runSearch` emits `EffStartSearch` with a monotonic generation.
  One supervised worker forces the open-buffer matches with
  `WorkspaceJobs.streamOpen`, then walks disk with `App.runWalker`.
  Both phases send `SMFile`, `SMProgress` and `SMDone` over `searchQ` into
  `searchFileFound`/`searchProgress`/`searchDone`. A `TVar Int` gen
  supersedes; stale updates are dropped by gen.
- Skips: dot-dirs, default-exclude dirs, symlinks, over
  `maxFileBytesToSearch`, binary by extension unopened
  (`Search.binaryExtension`), else NUL-sniff 8 KiB *before* the bulk read.
  Caps `maxMatchesPerFile`/`maxTotalMatches`.
- Bounded `TBQueue` → ≤ 4 grep workers (`runTui` sets `min 4 (cores-1)`
  capabilities so it cannot monopolise the machine).
- O(1) append per file (`Seq` + running `ssTotal`, no re-sort); the loop
  coalesces the `searchQ` backlog into one repaint so results cannot flood
  the terminal. Spinner ticks only while visible.
- Opening a result uses `edPendingJump` (survives an async load).

## Replace
- **Staged**: open buffers edited in place (undoably); closed files open as
  unsaved docs (`EffStageReplace` → `addStagedDoc`), never written until
  saved. `stageReplaceDone` reveals them (`App.revealInExplorer` via
  `Browser.nodeAt`/`expandAt`/`selectPath`).
- Over `maxStageReplaceFiles`: on-disk fallback (`EffReplaceOnDisk` →
  `TextBuffer.replaceInFile`, BOM/EOL kept, then re-run).
- All paths share `replaceSubst`. `runReplaceAll` confirms
  (`DKConfirmReplaceAll`) above `replaceConfirmThreshold`;
  `runReplaceFile` (Ctrl+Enter) does one. Save All: `MASaveAll` →
  `EffSaveAll` → `modifiedDocsToSave`/`savedAll`.
- Dialogs: single-button info dialogs and `DKHelp` dismiss on an off-box
  click; multi-button confirms stay modal.

## Searching inside documents (`Cmedit.DocText`, `ssDocs`/`sqDocs`/`scDocs`)
- Opt-in (Alt+D, `[Doc]` chip) because extraction is ~100 ms per document.
- **Text comes from `classifyFileWith`**: `App.extractDocFile` → `grepDoc`
  builds the same `LoadOutcome` opening would, then flattens it
  (`extractPdf`/`extractRtf`/`extractBook`). A lighter extractor would drift
  from the view, and a hit the reader cannot show is worse than none.
- `documentExtension` admits; `maxDocBytesToSearch` (64 MB, larger than
  `maxFileBytesToSearch` on purpose) sizes. Document extensions stay in
  `binaryExtensions` so they are excluded with the option off; the walker
  consults one list or the other.
- **A hit is addressed by a unit, never a line** (views lay out by width,
  `rdCache`/`pdCache`). `docMatches` stamps `DocUnit` (`duIndex`,
  `duLabel`) on `Match.mUnit`, per match because a workbook's unit is a
  cell.
- Landing: `applyPendingDoc` (`edPendingDoc`, separate from
  `edPendingJump`: it addresses a view): relayout, go to the unit, seed the
  caret at the unit's first line (`rtfSectionLine`/`rtfParLineRange`/
  `pdfPageLine`, **not** `rdTop`, which `rtfClamp`/`pdfClamp` pull back),
  then resolve `edPendingOrdinal` within that unit using the workspace
  matcher. If rewrapping split a hit across lines, stay on its unit
  instead of selecting a match in another chapter or page.
- **Replace can never reach a document.** `Search.replaceablePaths` is the
  single funnel; `runReplaceFile` guards separately. `docResultCount` feeds
  the skip note in the confirm prompt and in `stageReplaceDone` (no dialog
  below the threshold; a silently untouched PDF reads as a bug). No
  serialiser exists for these formats, nor will one.
- `DocText` is pure, imports only format readers (runs on a grep worker).
  `DocKind` lives in `Search` so that module needs no reader imports.

## Go to Definition (`Cmedit.Definition`, `edDefPick`/`FDefPick`)
- F12 / Ctrl+Click on `wordRangeAt` → modal `DefPick`; opens via
  `openMatch`/`edPendingJump`.
- Pure, ctags-level: word-bounded hits (`Search.lineMatches`) filtered by
  per-language shapes (`defLineCols`; SQL `CREATE [OR REPLACE]
  FUNCTION|PROCEDURE [schema.]` case-insensitive). Only `langOf` extensions
  are scanned via `defExtensionGlobs`, across languages.
- `runScan` (App) is the generic pooled walk; `runWalker`/`runDefWalker`
  wrap it. `goToDefinition` seeds from open buffers (paths → `dfSkip`),
  then `EffFindDefs` streams `SMDefFile`/`SMDefDone` into
  `defFound`/`defDone` under its own gen `drvDefGen`.
- `defPickGeom` shared by `drawDefPick` and hit-testing; an off-box
  click dismisses.

## Quick Open (`Cmedit.QuickOpen`, `edQuickOpen`/`FQuickOpen`)
- Ctrl+P over `guessRoot`. `fuzzyMatch`: case-insensitive subsequence,
  from path start AND anchored at basename; boundary/run/basename bonuses.
- For ASCII paths up to 256 bytes, `prepare` encodes the lowercase
  character and its boundary flag in one byte. Longer paths and Unicode
  use the character matcher. Highlight positions always come from the
  character matcher. The extra payload is bounded by the 50,000-file cap.
- `qoFiles` caches each path's length and basename offset. Nonempty
  queries retain 256 ranking keys and defer highlighting until display.
  A prefix extension can reuse the complete set of matching candidates
  when there are at most 4096. A streamed batch invalidates that subset.
  Batch merging follows the selected path after deliberate movement.
- Ctrl+Tab and the command palette start without a walk. The former
  lists open documents from `edWindowTrail`, a bounded history of
  identities. Removing the command prefix starts file discovery.
  Only the active picker or folder consumes the single walker.
  `reconcileWalk` cancels unused jobs and restarts a displaced folder
  query with a fresh generation when the user returns.
- `EffQuickOpen` → `App.runQuickWalker` (search's pruning, no reads,
  ~400-path batches over `searchQ`, gen `drvQuickGen`) → `quickOpenSeed`
  (canonical root, recents first, active file excluded) /
  `quickFilesFound` / `finishQuick` (including the file cap).
- `quickOpenGeom` shared by `Render.drawQuickOpen` and hit-testing. Enter
  goes via `EffOpen` (open files switch; recents cursor-restore applies).
- Activating a document (`setLoaded`/`restoreDoc`/`doNew`/`imageLoaded`)
  clears `edSearchMode`, `edDefPick` and `edQuickOpen`.
