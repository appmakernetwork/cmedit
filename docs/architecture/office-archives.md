# Archives, Office/e-book reading views, CLI conversion

**Covers:** `src/Cmedit/Zip.hs`, `src/Cmedit/Docx.hs`, `src/Cmedit/Xlsx.hs`, `src/Cmedit/Epub.hs`, `src/Cmedit/Odf.hs`, `src/Cmedit/Xml.hs`, `src/Cmedit/Formula.hs`, `app/Main.hs`

ZIPs open as a read-only listing (`Cmedit.Zip`); DOCX/EPUB/ODT map onto
the RTF model and XLSX/ODS onto the CSV grid (`Docx`, `Epub`, `Xlsx`, `Odf`
over `Cmedit.Xml`; `Cmedit.Formula`); `App.convertFiles` emits text.

## Archive listings (`Cmedit.Zip`)
- `.zip`/`.jar`/`.whl`/`.docx`/`.epub`/`.apk` are sniffed by `zipMagic` in
  `classifyFileWith`, *before* the size check and binary refusal (like
  `sniffImage`).
- **Not a view mode**: `App.zipOutcome` returns a plain `OutText` with the
  listing as buffer and `lrReadOnly = True` (the `Cmedit.Manual` trick), so
  nothing downstream learns a mode and there is no serialiser to ZIP: the
  archive can never be overwritten by its own listing.
- Save As is the one hole: `saveAsDialogFlow` seeds `<name>.txt` for an
  `isArchivePath`, and the archive's own path still prompts (the one "own
  file" that does; see Save As in CLAUDE.md Gotchas).
- **Size-independent, decompresses nothing**: `findEocd` reads a 128 KiB
  tail (via the driver's `readAt`, `App`'s one seeking read), `parseCentral`
  only the directory block. `maxOpenBytes` never applies.
- No member is read, so encrypted archives list normally.
- ZIP64: the locator/end-record pair supersedes the 32-bit fields wholesale.
  Self-extracting stubs: offset corrected by subtraction (directory ends
  where the end record begins), 32-bit only; ZIP64 offsets are absolute.
  Names are CP437 unless general-purpose bit 11 selects UTF-8.
- `Cmedit.Zip` is a leaf (`Cmedit.Width` only). `Syntax`'s `Archive` lexer
  colours the *generated* listing (positional, stateless); via
  `archiveExtensions`/`langForPath` it also tints the explorer, harmlessly.
- **Single-member extraction** (`localDataOffset`/`memberBytes`/
  `maxMemberBytes`) is the one decompressing path; only named members are
  read. It costs a second seek per member because the local header's name
  and extra lengths are *its own*, not the central directory's (archivers
  differ; assuming equal lands mid-data).
- Anything it cannot do (encrypted, method other than stored/deflate, over
  cap) is a typed `Left`; every `Left` becomes the listing plus a note.
- `maxMemberBytes` is per member; `maxArchiveBytes` (charged in
  `App.readMember`) bounds one open's total, with `Epub.maxEpubBytes` and
  `Xlsx.maxWorkbookCells` under it, since a spine or sheet list may name one
  member repeatedly.

## Container reading views (mappings, not view modes)
  - DOCX and EPUB → `Cmedit.Rtf` paragraphs (`docxPars`/`htmlPars` →
    `Seq RtfPar` → `mkRtfDocFrom`): `layoutRtf`, `rdCache`,
    `Render.drawRtf`, `handleRtfKey`, scrollbars, status zone unchanged.
  - XLSX → `Cmedit.Csv` grid (`sheetGrid` → `Csv.mkCsvGrid`): navigation,
    selection, copy, column drags, both scrollbars unchanged.
- Distinguished by `Rtf.RtfOrigin` (`rtfDerived`) and `edSheets`. The file
  is binary, so there is no buffer: Alt+T only reaches the listing,
  `rtfStale` returns `False` for a container origin (nothing to re-parse),
  Save writes nothing, `isPlainDoc` is `False`.
- Own `LoadOutcome`s (`OutDoc`, `OutBook`), installed by
  `containerDocLoaded`/`workbookLoaded` over the shared `blankReadOnly`
  (also `pdfLoaded`'s). A new `Editor` field must be reset there too, else a
  view mode leaks into a document that is not it.
- Background-loaded at `imageAsyncBytes` (`asyncThresholdFor` includes
  `zipMagic`): they pay for content, not bytes.
- **The graceful floor is the listing.** `App.archiveOutcome` picks the
  format from *member names* (`docxBodyMember`, `isXlsx`, `isEpub`; no extra
  reads, more honest than the extension). Any failure returns `Left note`,
  which `listingOutcome` shows as the listing with a `⚠` line.
- View ▸ Archive Contents / Alt+T (`MAArchiveView` → `EffContainerView path
  listing`) is a *driver round trip*, not a pure toggle: neither view
  derives from the other, and re-sniffing lands a replaced file in the right
  view. `containerViewActive`/`containerListing` pick the direction; the
  latter is by extension (a listing buffer records no origin).

### Save As is an export
- In every buffer-less view `EffExportTo` writes what is shown (a
  workbook's current sheet as CSV; DOCX/EPUB/PDF as plain text;
  `exportSuggestion`). Unlike `EffSaveTo` it does *not* set `edPath` or mark
  saved, so a later Ctrl+S never aims at the export.
- Image and pager have no text and refuse (`saveAsRefusal`).
- Load-bearing because `MASaveAs` is in neither `containerDisabledActions`
  nor `pdfDisabledActions`: without the export, Save As wrote the empty
  buffer and re-pointed the doc at the file it emptied.
- Exporting over the source archive is refused twice: the typed path in the
  dialog and the canonical path in the driver's `EffSaveAs`.
- `rtfPlainText`/`pdfPlainText` export *paragraphs*, not laid-out lines
  (unlike `rtfSelText`): a file wrapped to the terminal width is a poor
  artifact.

### Read-only and Go To
- Read-only: `containerDisabledActions` (menu prune + `runAction` guard, see
  CLAUDE.md); `handleSheetKey` swallows grid-editing keys; `syncCsvToBuffer`
  refuses a workbook outright as the backstop, else a future save path
  would write one sheet as CSV over the workbook.
- `MAGoToLine` means a *chapter* (EPUB) or *sheet* (workbook) via
  `goToUnitOK`, `mkGoToUnit`, `relabelEntry`, because a laid-out row number
  moves with the window width.

### Mapper judgements
- `rpSpace` (blank line after a paragraph): DOCX/XHTML spacing lives in
  style sheets these readers do not resolve, so both mappers drop empty
  paragraphs and set `rpSpace` on every real one. RTF (which spaces with
  empty paragraphs) never sets it.
- A **table row is one paragraph**, cells as tab stops, in both mappers. A
  `<w:p>` inside `<w:tc>` must not start a paragraph, or the table's shape
  is lost.

## Formulas (`Xlsx.resolveFormulas`, `Cmedit.Formula`)
- **The file's own answer always wins.** `sheetGrid` records only formulas
  with no cached `<v>` (library-written workbooks: `openpyxl`, `xlsxwriter`,
  `pandas`), which would otherwise show blank. No path lets a computed value
  displace a supplied one; a Spec test pins it with a deliberately stale
  cached value.
- `Cmedit.Formula.evalWorkbook` runs over the whole workbook so cross-sheet
  refs (`=Summary!B2`) resolve. The status note counts computed and
  not-computed cells.
- `Cmedit.Formula` is a leaf (lexer, Excel-precedence parser, `Value`
  evaluator, ~50 functions).
- **Unknown function ⇒ whole formula unsupported up front** (`parseFormula`
  walks the tree first), so a cell is never half-computed. An unsupported
  formula leaves its cell untouched and is counted: blank is honest, a
  number is not.
- **A real Excel error is an answer**: `#DIV/0!` is shown; an unparseable
  formula is not.
- **The cycle guard is a `Set`, not the recursion stack**, because a linear
  check down a thousands-deep running-total chain is quadratic. `maxDepth` is
  a separate, much larger stack guard reported as `#NUM!`, so a long chain is
  never called circular.
- **`maxSteps` counts cell reads, not formulas** (cost lives in range scans:
  `SUM(A:A)`). One budget per workbook; when exhausted the pass stops and the
  rest stay as they were, counted as not computed.
- Built text is capped at `maxTextLen` (32 767; `#VALUE!` beyond), decided
  from lengths before the text exists.
- No `TODAY`/`NOW`/`RAND`: the module is pure, and a wrong date is worse
  than a blank.

## ODF (`Cmedit.Odf`, `.odt`/`.ods`)
- Same shape again, no new target: text body → formatted view, spreadsheet
  → grid. `odfKind` decides from the element inside `<office:body>`, not
  the extension or `mimetype` member (repackagers drop it).
- `.odp`/`.odg` (positioned shapes) are not modelled; they fall back to the
  listing.
- **Formatting is in named styles, not on the run** (`text:style-name="T1"`,
  defined in `<office:automatic-styles>`). `odfStyles` builds the table in
  the same pass (styles precede the body); `resolveFmt`/`resolvePar` walk
  `style:parent-style-name`.
- **Lengths are CSS lengths** (`0.5in`, `1.27cm`, `12pt`) →
  `lengthToTwips`; OOXML uses bare twips.
- **`.ods` padding**: rows carry `table:number-columns-repeated="1024"`,
  trailing rows `1048576`. A repeated run of *empty* cells or rows at the
  end of its line is dropped, not materialised, else every sheet is a
  million rows. Exception: a cell with a **formula and no value** looks
  empty but must survive the trim (it is what `Cmedit.Formula` fills).
- ODF cells carry their *displayed* text, so number formats `Cmedit.Xlsx`
  declines to apply are already applied.
- `odfFormula` translates uncalculated formulas to `Cmedit.Formula` syntax
  (`of:=SUM([.A1:.B9])` → `SUM(A1:B9)`, `[Sheet2.A1]` → `Sheet2!A1`).

## `Cmedit.Xml` (shared leaf)
- Non-validating pull parser, matches **local names** (producers disagree on
  prefixes), never fails, bounded on nesting depth and text-node length.
- Its event list is lazy on purpose: a consumer that stops (cell or
  character budget) stops the parser.
- Mappers must match on the element *stack*: `w:jc` in `w:pPr` is paragraph
  alignment, in `w:tblPr` table alignment; name-only matching lets one table
  centre every paragraph.

## Command-line conversion (`App.convertFiles`, `app/Main.hs`)
- `cmedit paper.pdf > paper.txt`. Trigger is `hIsTerminalDevice stdout` (in
  `base`, keeping `app/Main.hs` portable), no flag needed: the editor draws
  on stdout, so a redirected stdout cannot mean "open the editor".
  `--convert` forces it at a terminal; `--sheet N` picks one sheet (a CSV
  holds one table).
- **Content to stdout, description to stderr** (the only split a redirect
  survives). Set stderr to UTF-8 first, else its locale encoding makes the
  description's arrows throw under `LANG=C`.
- `convertPath` reuses `classifyFileWith` and matches on the `LoadOutcome`,
  so convertible = openable. Refusals: an image (no text); a file over
  `maxOpenBytes` (already text: use `cat`). Special cases: a missing path is
  an error (the editor would make a new buffer); `.rtf` arrives as markup,
  so it is re-parsed through `rtfPlainText`.
