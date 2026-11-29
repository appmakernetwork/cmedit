# DOCX page view and typesetting (plan 0043)

**Covers:** `src/Cmedit/DocModel.hs`, `src/Cmedit/DocLayout*.hs`, `src/Cmedit/DocPaint.hs`, `src/Cmedit/DocObject.hs`, `src/Cmedit/DocxParse.hs`, `src/Cmedit/DocxStyle.hs`, `src/Cmedit/DocxNum.hs`, `src/Cmedit/DocxDraw.hs`, `src/Cmedit/DocxPreset.hs`, `src/Cmedit/DocxVml.hs`, `src/Cmedit/Opc.hs`, `src/Cmedit/XmlNs.hs`, `src/Cmedit/TextShape.hs`, `src/Cmedit/Chart.hs`, `src/Cmedit/MathLayout.hs`, `test/DocxViewSpec.hs`, `docs/plans/bench/docx/**`, `docs/plans/bench/pty_docx.py`

The PDF page view's machinery, but the pages are *made*, not read: a pure
stack (`Opc`/`XmlNs` → `DocxParse` → `DocModel` → `TextShape` →
`DocLayout` → `DocPaint`) typesets the XML under background jobs in `App`.

## The view (editor and driver)
- A mode of the DOCX reading view, as with PDF. The doc stays `edRtf`
  (reflow from `Cmedit.Docx`: fast open, `DocText`, CLI converter);
  `edDocx`/`docDocx` (`DocxState`) is the *page source* (resolved
  `DocModel` + checkpoints); `edPageView` is the PDF `PageView`.
- Invariant: `edPageView` is `Just` iff there is a graphical page source
  (`edPdf` or `edDocx`), so `pageViewOn` = `pvOn`. All page-view paths
  (fit, crops, prefetch, scene cache, `PageStrip`, select tool, overlay)
  reach the format only via `pageSrc` (`pageSrcSize`, `pageSrcReady`,
  `pageSrcLabel`).
- Check the page view *before* the reflow view wherever both could answer
  (`dispatchKey`, `renderEditorCore`, `computeCursor`, `scrollBarTo`).
  `goToUnitOK` lets Go To through `rtfDisabledActions` (it means a page).

**Pagination** (`JDocLayout`, `App.startDocLayout`, one in flight, keyed by
`DocWant` = (path, `pvEpoch`)):
- Checks mtime vs `dxMtime` before and after reading. Reads the members
  `DocxParse.docxPartsToRead` names, in order, under `Zip.maxMemberBytes`
  each and `maxDocXmlBytes`/`maxDocParts` total; **the driver enforces both
  package caps** (the parser only sees a `Package` lookup).
- `.odttf` faces: `Opc.deobfuscateFont` (ECMA-376 §17.8.1, pure, tested).
  `buildDocEnv` builds the `FaceTable` (each `docFaceNeeds` key's face, then
  a fallback per `CharNeeds` bit; one `FaceId` from `allocFaceKey` per
  (program, synthetic bold, synthetic italic, symbol font); caps count
  programs) and the `LayoutEnv`.
- Unfolds `layoutPage`: page 1's checkpoint at once, then every
  `docxBatchPages`, each forced before crossing (`ps == ps`).
- Reducer `docxPaged` takes a batch only if its start is exactly
  `Seq.length dxPages`, each checkpoint only if `pageStartAdvances` holds;
  else pagination ends with a note instead of looping.
- `pvPages` = paginated prefix, `pvPagesKnown` = it is the total
  (`Page 3/37…`). `pvGoal` (`GoalPar`/`GoalPage`) holds a jump past the
  prefix (Ctrl+G, End, reflow → page); `resolveGoal` runs as batches land
  and from `refreshPdf`. **Any view move drops it** (`pdfTurnTo`,
  `stripSet` → `dropGoal`).
- Runs only while the page view shows; a doc switch changes
  `docxLayoutWant` (cancels); return resumes from the last checkpoint.

**`LayoutEnv` is driver-side** (faces are closures, the editor derives
`Show`, lazy memos hold the model):
- `VecDrv.vdrDocEnv` keyed by (path, epoch); `docxUpkeep` drops entries
  `docxLiveEnvs` (docs with `dxModel` in memory) no longer names.
- On `SMDocParsed` store the env *before* the model reaches the editor, so
  no page job sees a model without its env.
- Parking: `captureDoc` → `dropPageScenes`; `trimDocxModels` (in
  `restoreDoc`, `VecView.keepScenes` vs `dmEstBytes`) keeps
  `docxKeepModels` models within `docxKeepBytes`. Checkpoints always stay;
  a parked doc re-parses on return (mtime checked).

**Page job** = the pagination's own code path:
- `startDocxPage` (via `startPageParse`, as `JPageRender`/`JPagePrefetch`)
  runs `layoutPage` from checkpoint N and checks it reaches N+1 (§5.1: not
  for the last known page while paginating; the last page must give
  `Nothing`). Mismatch → `SMDocStale` → `docxStale` re-paginates under a new
  epoch at most once per opening and font set (`dxStaleRetries`).
- Decodes only `pageImages`' pictures, each member once at its largest box:
  JPEG at the coarsest `decodeJPEGScaled` scale covering it at
  `docxImageDpi`; `maxImagePixels` per picture, `maxPageImagePixels` per
  page; whole members (crop/opacity are the painter's); SVG with external
  refs disabled.
- Then `paintPage`, `measureScene` on the job; `PageGlyph`s go to the select
  tool with the scene (the glyph job only re-paints, picture-less, a page
  whose glyphs were dropped).
- Doc-level re-paints: fonts arriving after a fontless pagination
  re-paginate (`docxFontsReady`); pages painted before the total was known
  are invalidated at the end if the model has `NUMPAGES`/`SECTIONPAGES`
  (`dxTotals`, from `docUsesTotals`).

**Alt+T keeps the place by ordinals**: `Docx.docxParsIndexed` → `dxParMap`
(reflow paragraph → `<w:p>` ordinal); checkpoints carry `psParOrd`.
- Page → reflow: last paragraph at or before the page top (`parForOrd`).
  Reflow → page: the page the top paragraph *begins* on (`pageForOrd`; a
  mid-paragraph checkpoint means it began earlier). `pvLeftAt` as PDF.
- View ▸ Archive Contents stays, its Alt+T accelerator stripped
  (`relabelEntry`). Ctrl+F finds in reflow. Revert re-reads the document
  view (`EffContainerView`).

**`docx-view = auto|page|reflow`** (`cfgDocxView`, Settings row 18; default
`auto`: pages when the terminal draws pixels, via `pvAutoPending`/
`pdfCapsArrived` like `pdf-view`):
- **B3 rule**: `auto` never picks pages for RTL or complex-shaping text
  (`complexScript` on the load thread, `dxScript`); it opens text at once
  and says why. `page`/Alt+T still show pages, with a note.
- An auto-chosen page view that fails (`docxLayoutFailed`) or finds no body
  where reflow has text falls back to text (`autoFallback`); a requested one
  stays.

Tests: `test/DocxViewSpec.hs` (reducers, goals, place keeping on hand-built
models); `docs/plans/bench/pty_docx.py` (real binary).

## The typesetting stack (pure)
Each stage is a module boundary.
- **`Cmedit.Opc`**: part names, content types, relationships. Resolution is
  a central-directory *lookup*, never an access: escaping/missing targets
  are `RelMissing`; `TargetMode="External"` is `RelExternal`, never fetched,
  opened or resolved (no SSRF, no NTLM leak). `officeDocumentTarget` is the
  one body resolver, shared with `Cmedit.Docx`, so reflow and pages cannot
  show different documents.
- **`Cmedit.XmlNs`**: elements by namespace *URI* (Transitional and Strict),
  since OOXML prefixes are not fixed or unique (`w:p`/`a:p`). Lazy
  `nsEvents`; `takeElement` builds a strict node-budgeted subtree and keeps
  only the `mc:AlternateContent` branch `selectAlternate` picks, so a shape
  and its fallback never both draw.
- **`DocxParse`** streams one paragraph/table at a time over **`DocxStyle`**
  (partial `Maybe` records merged right-biased; theme colours resolved as
  read) and **`DocxNum`** (counters in document order, so labels are final
  text and pagination keeps no counters).
- **`DocModel`** is the *resolved* IR: no style id, theme ref, `vMerge` or
  numbering definition survives. Lengths are `Twip64` (`Int64`, 1/64 twip):
  integer so checkpoints compare with exact `==` and no `NaN` hits a loop
  guard; `emuToTwip64` rounds within 1/2560 pt; helpers clamp at
  `maxTwip64`; scale by a ratio only with `mulDivT` (products reach 2^80).
- **`TextShape`** is the *single quantisation boundary* (`quantEm` per
  advance and kerning adjustment): `Double` before, integers after, so two
  layouts of a page are bit-identical. Owns `FaceTable`, `docFaceNeeds`,
  the `w:kern` gate (`kernApplies`), UAX #14 + CJK kinsoku `lineBreaks`
  (callable on a suffix, so resumes are not re-analysed).
- **`DocLayout`** (+ `DocLayoutTable`, `DocLayoutFloat`; types in
  `DocLayoutTypes` so editor and oracle build against a stable module):
  `layoutPage :: LayoutEnv -> DocModel -> PageStart -> (PageLayout, Maybe
  PageStart)`.
- **`DocPaint`**: `PageLayout` → `Scene` + `PageGlyph`s; decides no layout.
  Glyph keys from `faceGlyphKey` (over `PdfRenderFont.glyphKey`) so embedded
  and system faces never share a key.

**Checkpoints**: `PageStart` is small and strict (block, resume cursor, flow
mode, footnote queue; no `Text`). The unfold (`pageStarts`/
`pageStartsFrom`) keeps only these, and a page job uses *the same function*
from checkpoint N, so pagination and painting cannot drift.
**Termination is an invariant**: `pageStartKey` → `ProgressKey` (derived
lexicographic `Ord`: block, position, flow mode, notes done, note
continuation); `pageStartAdvances` = next page number and strictly greater
key. Guaranteed structurally (first line/row slice in an empty column is
always placed; every line takes ≥ 1 cluster); unfold and reducer both stop
with a note at the first violation.

**Objects never paginate**: `DocxDraw` (+ `DocxPreset` guides, `DocxVml`),
`Chart`, `MathLayout` take IR, a box and a `DocObject.TextKit` (no renderer
sees a `Font`) and return an `ObjResult` in local points, placed with one
`CTransform`. Equations self-measure (layout calls `layoutMath`, discards
the commands). Text boxes lay out via `DrawEnv`'s `deLayout` callback, so
`DocxDraw` never imports the layout.

**Ownership**: `DocModel`, `XmlNs`, `DocObject`, `DocLayoutTypes` are frozen
contracts (coordinator only). `Drawing`, `ChartIR`, `MathIR` belong to their
renderers, which may extend them if `foldBlocks`, `objectImages`,
`forceDocModel` and `docFaceNeeds` stay complete. Boundary guide:
`docs/plans/completed/0043-contracts.md`; Haddock is the field authority.

## Rules
- **Pure, total, bounded; notes, not exceptions.** No IO, no throws. Every
  recursion and declared count is capped by the §5.4 constants in `DocModel`
  (`maxDocBlocks`, `maxDocPages`, `maxLinesPerPage`, `maxStyleDepth`,
  `maxTableNestDepth`, `maxShapeNestDepth`, `maxMathDepth`,
  `maxFieldNestDepth`, `maxChartTicks`, `maxChartPoints`, ...). Loop over
  elements present, never a declared count (`gridSpan="1000000"`,
  `c:ptCount`). Cut or unrepresentable → `ObjPlaceholder` + `dmNotes`/
  `orNotes`.
- **Parse each object part once, against a document-wide budget**
  (`evChart`, `psSmart`, `chargeObject` vs `maxDocChartPoints`,
  `maxDocShapes`, `maxDocChartXmlBytes`, `maxObjectPartBytes`); per-reference
  parsing took a 1.7 MB file to 10 GB. Points/shapes charged per
  *reference* (each copy is painted), XML per distinct part. Never memoise a
  part's *tree* (`evTree`): it costs many times its XML.
- **Anything held for the document's lifetime is strict and retains no
  shaping units.** `LayoutEnv` memos (`leHdrFtr`, `leTables`) are lazy by
  design but each value must be forced to its numbers when computed and
  reference nothing that made it (a lazy auto-fit measure held 6.5 GB for a
  73 KB file). Checkpoints too: `BCTable` uses `Data.IntMap.Strict`, each is
  forced before posting. The parser interns equal property records and runs
  `forceDocModel`, since one lazy element can pin a decoded part.
- **Outlines are shared per (font program, GID)**: `mkLayoutEnv`
  (`shareOutlines`/`memoFont`) puts `fnGlyph` behind a lazy 17-level GID
  trie, one decode per document (scene heap -90%, pixels identical).
- **A per-character fallback must never resolve to the run's own family**
  (that face lacks the characters, so they vanish: CJK did). Choose by class
  (`fontForClass` over `CharNeeds`), excluding the run's family.
- **Cap text inside objects** (no page width bounds it): `maxMathChars`,
  `maxMathGlyphs`, `maxChartTextChars`, `maxChartGlyphBudget`,
  `maxWordArtChars` (DrawingML and VML), `maxNoWrapUnits` per line and
  `maxBoxChars` per unwrapped text box.

## Oracle and bars (plan §9.2; any layout retune must hold them)
- LibreOffice, structure first: `docs/plans/bench/docx/docxcheck.sh` over
  the `DocLayoutCheck` harness, pinned Liberation/DejaVu corpus (faces shown
  shared by both renderers). Results: `docs/plans/bench/docx/README.md`.
- Page count exact on ≥ 95% of docs; ≥ 98% line-break agreement
  (sequence-aligned); word displacement p95 ≤ 1.0 pt; pixel AE median ≤ 4%
  at channel difference > 38/255 (`0034`'s 15% fuzz).
- Not 2/255: unreachable even with identical geometry (LibreOffice truncates
  widths to 1/1000 em; a 0.1 px shift costs 5%), so it measures sub-pixel
  phase, which displacement already covers. Still reported, informationally:
  `pixelcompare.py --ae-threshold 2`, `docxcheck.sh --floor`.
