# CSV table view

**Covers:** `src/Cmedit/Csv.hs`

`.csv`/`.tsv` open as a spreadsheet (`Cmedit.Csv`, `edCsv`/`docCsv`);
`update`'s FEdit branch routes to `handleCsvKey` when `edCsv` is `Just`.

## The table is the model
- In table mode the line buffer is *stale*. `syncCsvToBuffer` re-syncs it
  on save (in `App`, before `saveFile`) and on toggling to text. The table
  has its own undo. New save paths go through `EffSaveTo` (already syncs);
  never read `edBuffer` directly for a CSV doc.
- Save All, workspace search and recovery use `currentBuffer` for
  each document. `savedBuffers` installs the exact snapshot written
  and calls `Csv.markSaved` only for successful writes. Parking a grid
  finishes its cell edit without serialising the table.
- `WorkspaceJobs.writeBatch` forces each snapshot in a single worker.
  `EditorSave.finishBatch` checks the document revision, encoding, line
  ending, final newline and table mode before installing the saved grid.
  When a newer grid exists, its cells and undo remain live. It uses
  `markUnsaved` until the next save so that an undo to an obsolete baseline
  cannot mark a different disk version clean.
- Build the grid from the buffer's *lines* (`mkCsvLines`/`csvParseLines`),
  never `mkCsvView (bufferToText …)` (clipboard/tests only): re-joining kept
  a second copy of the file alive. `csvParse` is a `T.split (== '\n')` in
  front of the same engine, so there is one parser. Lines with no quote and
  no CR take a fast path.
- Cells are `Text` slices; copy/cut detach (see CLAUDE.md).
- **A read-only table** (`edReadOnly`, not a workbook: `cmd | cmedit -`
  documents, Open Output, a read-only file) is read-only twice:
  `handleCsvKey` routes it to `handleCsvReadOnly`, which swallows every
  key that would write a cell (typing, Enter, Backspace/Delete, paste,
  F2, Ctrl+X/V/Z/Y, Alt+Up/Down, Alt+Shift+Left/Right, Alt+Backspace) with "File is read-only"
  and cancels a cell edit a double click opened; `csvReadOnlyDisabled`
  is pruned from the menus (`pruneEntries`) and refused in `runAction`.
  Its hint bar is its own set (`hintItems`: move, Tab, copy, find, Save
  As, Alt+T; none of Edit/DelRow/DelCol/Save, which would only answer
  "File is read-only"), and Ctrl+Shift+S is Save As in the table
  (`handleCsvNav`), as the read-only note and the report's CSV say.
- `cellWidth` runs on every cell at load: keep it a strict fold, no
  `T.unpack`/`T.splitOn` (`0026`).

## Rows, freeze, selection
- Cells may hold newlines; row height = tallest cell capped at
  `Csv.maxCellLines` (3). `Csv.rowHeight`/`csvRowLayout` and
  `Csv.rowAtLineOffset` (mouse) must stay in sync. `scrollTop`/`cellDisplay`
  scroll within a cell; `editLineUp`/`editLineDown` move between its lines.
- Display geometry (`rowHeight`, `csvRowLayout`, `rowAtLineOffset`,
  `scrollTop`/`ensureVisible`) measures from `csvTop`, never row 0: keep it
  O(screen).
- `edFreezeHeader` (default on: `cfgFreezeHeader`, key `freeze-header`,
  seeded in `newEditor`) pins row 0; `csvRowLayout` lays it out apart and
  `ensureVisible`/`csvMouse` take a freeze-row count.
- Selection: `csvSelAnchor` (far corner), `selRect`, `withSel`/`clearSel`.
  `copyText` (mini-CSV for a box, raw value for one cell); `pasteClip`
  picks fill / spread / shaped overwrite; delete/cut use `clearSelCells`.

## The three caches
Maintained state, never recomputed from the grid per keystroke. A `Spec.hs`
fuzz test runs every mutating operation and checks each against an
independent recomputation.

**`csvWidths`** (clamped width per column; `nCols` is its length), because
`columnWidths` runs per repaint and cursor move and must never rescan.
Every `csvRows` change flows through `withRows` or undo/redo, carried by
`syncWidths` (pointer-diff; cell edits incremental, shape changes
recompute). Setting `csvRows` anywhere else means syncing `csvWidths` too.
`Csv.sortByColumn` (Alt+S, `sortedAscBy`) follows it: snapshot →
`withRows`, numeric-aware, frozen header pinned, cursor follows its row.

**`csvDirty`** (the modified flag, read per keystroke by `Csv.isModified`
via `csvMod`), because comparing against `csvSaved` cost ms and MB per key.
- `CsvDirty` is `DirtyShape` **exactly when** the grids' shapes differ (row
  count, or any row's length), and `DirtyCells n` **exactly when** shapes
  match and `n` cells differ. Both directions are load-bearing: `withCell`
  keeps `DirtyShape` across a cell write without looking, and every
  `DirtyCells` producer relies on the converse.
- Three producers, no others: `dirtyCell` (O(log rows), ±1 from old/new/
  saved text, so editing back to saved clears it by construction),
  `syncDirty` (`withRows`/undo/redo, pointer-diff; a shape *restored* pays
  one recompute since indices can't be trusted across it), `dirtyFrom`
  (from scratch, for `rebaseHistory`).
- Set `csvDirty` only where `csvWidths` is set, plus
  `markSaved`/`markUnsaved`/`mkCsvGrid`.
- Must stay **exact** at any size (no cutoff, no approximation): it drives
  the title bar, quit confirmation, Save All, `edDocSeq` and the journal
  sweep.
- `ptrEq` is no shortcut: under `-O2` `ptrEq (csvRows v) (csvSaved v)` is
  `False` even for a fresh view (0028).

**`csvNl`** (sparse map: row → embedded newlines it adds to the serialised
CSV; absent = 0), so `cellTextPos` need not re-serialise every row above
(recents, session, journal and nav history all ask).
- Set it in exactly the places `csvWidths` is set: `mkCsvGrid`, `withCell`,
  `withRows`, `undo`, `redo`, and nowhere else (`rebaseHistory` keeps
  `new`'s grid, whose map is already right).
- Via `computeNl` (scratch), `syncNl` (pointer-diff twin of
  `syncWidths`/`syncDirty`), and a ±delta in `withCell` that reads only the
  row.
- `linesBefore` prefix-sums it. Both mappings read it: `cellTextPos`
  (forward) and `textPosCell` (binary search over the strictly increasing
  `i + linesBefore i`). The fuzz oracle uses only `csvToText`.

## Saved baseline for recovered docs
- A table carries its own baseline, so a doc dirty for a reason the buffer
  knows must say so twice. `mkCsvGrid` adopts its grid as `csvSaved`: right
  off disk, wrong from a crash journal, where `docSavedBuffer` is
  `emptyBuffer` and the table needs `Csv.markUnsaved`. Else `csvMod` calls
  it clean and the journal sweep deletes the only copy.
- Likewise `plainToCsv`'s *no-stash* branch is gated on `bufModified`: a
  staged workspace replace opens a `.csv` with no table and no stash, and
  Alt+T would parse its dirtiness away. (The stash branch is safe:
  `rebaseHistory` keeps the old saved point.)
- `markUnsaved` sets `csvSaved` to the *empty* grid: an exact baseline, not
  a sentinel. `mkCsvGrid` guarantees ≥1 row, so it is `DirtyShape` by the
  biconditional and no cell write can restore a zero-row shape.

## Never ask a table doc for its cursor on the per-batch path
- `EditorDoc.sessionShape` runs after every key batch. It derives
  folder/paths/active index from `sessionDocs` without touching a
  `Document`'s cursor. Never route it through `sessionForPersist`:
  `RecentEntry`'s strict fields force `docCursorPos`, which cost 390 ms per
  keystroke deep in a 223k-row CSV (0029).
- A `Spec.hs` test pins this with a grid whose rows are `error` (`Seq` is
  element-lazy, so nothing structural can see it).

## In-file find
- Searches cells, not the stale buffer (`csvFindWith`, `csvSearchOrder` in
  `EditorFind`); the hit becomes the cell cursor.
- `csvMatchingCells` feeds the live count and `csvOrdinalMsg` ("Match 2 of 3
  in B4"). `liveCellMatch` (grid twin of `liveMatchSpans`) lights matches in
  `drawCsvTable`, below the cursor, above the selection.
- Counting is bounded by `liveCountMaxCells` (twin of `liveCountMaxChars`)
  since it runs per dialog keystroke. Finding is never bounded (it stops at
  the first match).
- `liveFindTerm` no longer opts out of CSV: new consumers must cope with the
  table view being live.

## User column widths and row heights
- Header-row border drag: `edCsvColDrag` swallows the mouse until release;
  double-click re-fits. Sparse `csvUserW`, folded over the cache by
  `columnWidths`/`scrollLeft`, shifted by `insertColAt`/`deleteCol`.
- `csvBorderColAt`/`csvColStartX` (EditorState, beside
  `csvGutterWidthFor`) are the shared geometry for hit-test, drag and the
  `col-resize` pointer.
- Rows over `maxCellLines` show `+`/`−` on the last gutter line; drag
  (`edCsvRowDrag`) sets sparse `csvUserH`, double-click toggles open/auto.
- `rowHeight` clamps the override *at use* to [auto height, line count], so
  it only expands and needs no upkeep across edits. It follows its row via
  `remapUserH`; undo drops any past the last row (`dropStaleUserW`).
- `csvRowLayout` lives in EditorState so `csvRowMarkerAt` (pointer + press)
  and `Render.drawCsvTable` share one geometry.
