# 0043 contracts: guide for the workstreams

This is the companion to [`0043-docx-graphical-page-view.md`](0043-docx-graphical-page-view.md) §4.1. It covers the modules frozen in M0, who may edit what, the decisions made where the plan left a choice, what each producer guarantees, and the questions still open for review #1.

The Haddock in each module is the authority on a field. This guide covers what crosses module boundaries.

## 1. Module map

```text
Cmedit.Geom, Cmedit.Scene            (existing, unchanged)
        │
Cmedit.DocModel        ★ frozen      resolved IR, Twip64 units, bounds, walkers
        │
        ├── Cmedit.TextShape   ★ frozen signatures, WS B bodies
        │        │                    faces, quantised shaping, line breaks
        ├── Cmedit.DocObject   ★ frozen      ObjResult, TextKit
        │        ├── Cmedit.Chart       ★ signature, WS E body
        │        ├── Cmedit.MathLayout  ★ signature, WS F body
        │        └── Cmedit.DocxDraw    ★ DrawEnv + signature, WS D body
        │
Cmedit.DocLayoutTypes  ★ frozen      PageStart, progress key, LayoutEnv,
        │                             PageLayout, PaintEnv
Cmedit.DocLayout       ★ frozen signatures, WS C bodies
                                      mkLayoutEnv, initialPageStart, layoutPage, pageStarts
```

Nothing in this graph imports the editor, the driver or a PDF module. `DocxDraw` does not import `DocLayout` and `DocLayout` does not import `DocxDraw`, `Chart` or `MathLayout` except that C calls `layoutMath` to measure an equation (see §4.6).

Modules still to be created by their owners, not part of the freeze: `XmlNs`, `Opc`, `DocxStyle`, `DocxNum`, `DocxParse` (A); `DocLayoutTable`, `DocLayoutFloat`, `DocPaint` (C); `DocxPreset`, `DocxVml` (D).

## 2. Ownership

| Module | Types and signatures | Bodies |
|---|---|---|
| `DocModel`, `DocObject`, `DocLayoutTypes` | frozen | frozen (they are real, not placeholders) |
| `TextShape` | frozen | WS B replaces everything marked `PLACEHOLDER (WS B)` |
| `DocLayout` | frozen | WS C replaces `mkLayoutEnv` and `layoutPage`; `initialPageStart` and `pageStarts` are real |
| `Chart` | `renderChart` frozen | WS E |
| `MathLayout` | `layoutMath` frozen | WS F |
| `DocxDraw` | `DrawEnv`, `BoxLayout`, `renderDrawing` frozen | WS D |
| `test/DocModelSpec.hs` | coordinator | pins the contract; workstreams add their own spec files |

"Frozen" means a change goes to the coordinator, who lands it on the integration branch for everyone. A workstream may add *new* exports to the module it owns bodies for. It may not change or remove an exported type, field or signature, and may not add fields to a contract record, in its own branch.

When a workstream replaces a placeholder body, some `DocModelSpec` checks that pin placeholder behaviour will fail (they are named "the placeholder ..."). Delete those in the same commit and cover the real behaviour in your own spec. Every other check in `DocModelSpec` must keep passing.

## 3. Decisions made where the plan left a choice

### 3.1 Units and geometry

- `Twip64 = Int64`, 1280 per point. Every conversion helper clamps to `maxTwip64` (2^40), so no attribute value can overflow later sums or percentage products.
- `emuToTwip64` is the plan's formula made symmetric about zero. 635 is odd, so there are no ties; the error is at most 317/635 unit.
- Page space is y-down from the page's top-left, in `Twip64`. Object-local space is y-down from the object's top-left, in points (`Double`), because objects emit `Scene` commands directly.
- `sanitizeSect` implements §7's geometry clamps (page 0.1–22 in, body at least 0.5 in each way, at most 45 columns that fit). A applies it to every section; C then never checks.
- The gutter is folded into the margins by A. There is no gutter field.

### 3.2 Breaks and sections

- **There is no page-break, column-break or section-break block.** `Block` is `BPar | BTable`. This departs from the plan's wording, which lists `PageBreak` and `ColBreak` as blocks. A break in OOXML is a character in a run, and the text after it continues the same paragraph; a block-level break would split that paragraph and lose its ordinal, spacing and justification. Breaks are the inline `IBreak`, and `w:pageBreakBefore` is `ppPageBreakBefore`.
- A section is a contiguous range of `dmBlocks` (`secStart`, `secCount`). OOXML's "sectPr on the last paragraph describes the section ending there" is turned inside out by A.
- `spBreak` says how a section *begins*.
- Header and footer inheritance is **already resolved** by A. `HdrFtrRefs` holds ids into `dmHdrFtrs`, and `Nothing` means the section has none. Which kind a page uses is `DocLayoutTypes.pageHFKind`.

### 3.3 Paragraphs and runs

- Every `ParProps` and `RunProps` is fully resolved. Autospacing is resolved to 14 pt. A numbering level's indents and tab stop are merged into the paragraph's.
- `ppStyle` is an interned `Int`, compared only for contextual spacing.
- Tab positions are measured from the column's left edge, not from the indent.
- **Hidden text is filtered by A** (`w:vanish`, `w:del`, `w:moveFrom`). The paragraph and its ordinal remain. `w:webHidden` text is kept, since it is hidden only in web layout.
- A run's colour keeps "auto" as `Nothing`; every other colour in the model is concrete. Borders and shading are single resolved colours (a `w:shd` pattern is blended by A).
- `RunFonts` holds theme-resolved family names in all four slots, never empty.
- `rpKernHp` is the `w:kern` threshold; `TextShape.kernApplies` is the gate.
- List labels are finished text (`llText`). `formatNumber` is the single numeral formatter for A (labels), C (`PAGE`, note marks) and the painter (`NUMPAGES`).

### 3.4 Fields

- Only pagination-dependent fields exist in the model: `IField` with `FldPage`, `FldNumPages` or `FldSectionPages`, atomic, with its cached text.
- **Every other field is flattened by A into plain inlines** (`HYPERLINK`, `DATE`, `REF`, a TOC, and `TITLE`/`AUTHOR` from the core properties). This is structural: a cached result can be long enough to wrap, and a `BCPar` cursor of (inline, character) can only point into top-level `IRun`s.
- `PAGE` is set by C as ordinary glyphs, since the page number is in the checkpoint. `NUMPAGES` and `SECTIONPAGES` become `PlacedField` placeholders the painter fills in.

### 3.5 Tables

- `vMerge` is an explicit `cellRowSpan` on the origin cell. Covered cells stay in their rows with `cellRowSpan = 0` and no blocks, because OOXML takes the merged cell's lower borders from them.
- **Borders: the model holds the inputs to conflict resolution.** A resolves which border each cell asks for on each side (style, conditional formatting, `tblBorders` with inside edges distributed, `tcBorders`). C settles shared edges with `DocModel.strongerBorder`, because only C knows which edges meet after a row split.
- Cell margins are resolved per cell. Table widths stay as written (`TblWidth`), since auto-fit is C's.
- `rowHeader` is only ever set on a leading run of rows.
- Floating tables (`tblpPr`) are laid out in the flow, with a note from A.

### 3.6 Objects

- One `Object` sum (`ObjImage | ObjDrawing | ObjChart | ObjMath | ObjPlaceholder`) is shared by the inline form (`IObject InlineObj`) and the floating form (`FloatObj`). The plan's `InlineImage`/`InlineDrawing`/`InlineChart`/`InlineMath` are that one constructor.
- Floats live in `parFloats`; an `IAnchor i` inline marks where float `i` is anchored. `BCPar`'s placed-set holds those indices.
- `ImageRef` names a canonical ZIP member. External and missing targets never become one; they become `ObjPlaceholder`.
- Fills are `DocModel.Fill`, not `Scene.Paint`. `Paint` has no `Eq` and needs the shape's box, which only the renderer knows.
- `Drawing` covers DrawingML, VML and cached SmartArt. Guide formulas stay as text (`Guide`), evaluated by `DocxPreset`.
- A SmartArt node's or DrawingML shape's `a:txBody` is mapped by the parser onto ordinary `Par`s in a `TextBox`.
- Footnote references and floats inside a text box are dropped at parse time.

### 3.7 Faces and shaping

- `FaceId` is `FontProvider`'s key space. `FaceKey` is (lower-cased family, bold, italic).
- `FaceTable.ftChains` maps each requested key to a chain of loaded faces: the face or its substitute first, then fallbacks. `ftLastResort` follows every chain. Lookup is total.
- `docFaceNeeds :: DocModel -> [FaceKey]` replaces the plan's `docFontNeeds :: DocModel -> [FontRequest]`; `faceKeyRequest` gives the `FontRequest`. G needs the key to build the table, so returning requests would lose it.
- With no face, text measures at half an em and draws nothing, so pagination can run before fonts load. `ftVersion` identifies the font set for §5.1's re-pagination guard.
- Synthetic bold and italic are flags on `DocFace`. Advances are not widened.
- `shapeRun` is context-free at the call boundary (see its Haddock). C shapes inline by inline and may re-shape the tail of a run after a line break.
- `shapeRun` owns letter spacing, `w:w` scaling, case mapping, small-caps and super/subscript sizing. C does none of these.
- `GlyphRun.grMetrics` is at the run's size, not the reduced super/subscript size.
- `lineBreaks` is called once per paragraph on text C builds from the inlines (tab as U+0009, `IBreak` as U+2028, any atomic inline as U+FFFC). Kinsoku sets come from `breakRulesFor` the document's settings.

### 3.8 Checkpoints

- `PageStart` is as the plan specifies, with **one added field, `psFirstOfSect`**. `psSectPage` is the *printed* number and need not restart at a section, so "is this the section's first page" (which picks the first-page header) is not derivable from it.
- `CellCursor` is `CCAt block cursor | CCDone`. `BCTable`'s map is keyed by `cellGridCol` and is either empty or has an entry for every uncovered cell intersecting the row.
- `FootnoteState` carries `fsDone`, a monotone count of completely set footnotes. Without it a page that only continues footnotes has no measurable progress.
- `fsQueue` holds (note id, number given), since with `eachPage` restart the number is assigned where the reference is set.
- Endnote streams are addressed through `secEndnotes`, computed by A in reference order, so `EndnoteCursor` is three integers.

### 3.9 The progress measure

`pageStartKey :: PageStart -> ProgressKey` with the derived lexicographic `Ord`: body block, position in the block, mode, footnotes done, footnote continuation. `pageStartAdvances a b` is "next page number and strictly greater key".

At one body position the modes rank `FlowPendingBreak n` (n falling) < `FlowEndnotes` (cursor rising) < `FlowPendingBlank` < `FlowNormal`. **C must sequence same-position pages in that order.**

`DocLayout.pageStarts` stops at the first successor that fails `pageStartAdvances`, so a progress bug ends pagination early instead of looping.

### 3.10 `LayoutEnv` and its memo

`LayoutEnv` is in `DocLayoutTypes`. `leHdrFtr` is a lazy `Data.Map` from (section, kind) to `HFHeights`, built by `mkLayoutEnv` with one unevaluated measurement per entry. First use forces it. There is no `IORef` and no fixed point.

### 3.11 `PageLayout`

- Six item lists painted in order: behind, header, footer, body, footnotes, front. Reading order for selection is header, body, footnotes, footer.
- `PlacedRun` carries per-glyph offsets (justification already applied), the source text per glyph, the line's top and bottom, and decorations with resolved geometry.
- `ItFrame` gives rotated cell text and clipped rows a child coordinate system.
- Objects are carried by value in `PlacedObj` (a pointer into the model).
- `PaintEnv` is defined here. The painter's entry point is `paintPage :: PaintEnv -> DocModel -> PageLayout -> (Scene, [PageGlyph])` in C's `DocPaint`.
- `pageImages` tells the page job which members to decode.

### 3.12 Object renderers

- `ObjResult` is a record of the plan's five-tuple. For charts and drawings `orBase == orH`.
- `TextKit` is the measure/font callback: measure, draw one line, and one glyph's ink box. It is built by C's painter from the `FaceTable`, so object text uses the same quantised advances and glyph keys as body text. No object renderer sees a `Font`.
- `renderChart kit ir w h` and `renderDrawing env dr w h` take the box from the XML. `layoutMath kit ir avail` measures.
- `DrawEnv.deLayout` is the block-layout callback that breaks D → C. `deObject` renders a chart or equation nested in a group, so D imports neither E nor F.

## 4. Invariants by producer

### 4.1 Workstream A (parser) guarantees

1. Every invariant in `DocModel`'s Haddock for `DocModel`: non-empty sections whose ranges cover the body, every stored id valid, nesting within the bounds, `parOrd` strictly increasing over the body and `-1` elsewhere.
2. Every `SectProps` has been through `sanitizeSect`.
3. Every `Text` is `T.copy`-detached; every `Seq`/`IntMap` element is forced before it is stored.
4. `parInlines` has no empty `IRun`, adjacent `IRun`s with equal properties are merged, and each float has exactly one `IAnchor`.
5. Numbers in a `ChartIR` are finite. Series lists come from points present in the cache, capped at `maxChartPoints`.
6. Tables: 1–63 grid columns, every cell's columns exist, rows non-empty, uncovered cells have at least one block.
7. `dmEstBytes` is deterministic for a given file.
8. Anything it could not represent is an `ObjPlaceholder` or a `dmNotes` entry.

### 4.2 Workstream B (`TextShape`) guarantees

1. Totality and linear work for every exported function.
2. `shapeRun`'s four bullet points (coverage, context-free boundary, non-negative advances, no hidden ligatures).
3. `measureRun == sum . map grWidth . shapeRun`.
4. `lineBreaks`' listed guarantees.
5. All `Double` → `Twip64` conversion goes through `quantEm`.

### 4.3 Workstream C (`DocLayout`, `DocPaint`) guarantees

1. `layoutPage`'s five contract points: pure, progress, bounded, total, no media.
2. Same-position modes sequenced in key order (§3.9).
3. `psParOrd` non-decreasing; `psFirstOfSect` and `psSectPage` maintained.
4. `mkLayoutEnv` produces heights that are a pure function of (faces, model).
5. `PlacedRun` lines share one `prTop`/`prBottom`; `lgSrc` over a page's selectable runs reproduces the page's text.
6. The painter's `TextKit` obeys that record's laws, and its `deLayout` bounds text-box nesting by `maxShapeNestDepth`.
7. Glyph keys are packed with `PdfRenderFont.glyphKey`'s scheme from `(prFace, lgGid)`.

### 4.4 Workstreams D, E, F guarantee

1. Totality on every IR value, including the degenerate ones each signature's Haddock lists.
2. The returned box: exactly the size given for D and E; non-negative with `orBase <= orH` for F.
3. Work bounded by the `max*` constants in `DocModel` regardless of the IR.
4. Text only through the `TextKit`; pictures only through `DrawEnv`.

### 4.5 Workstream G (driver) guarantees

1. `FaceTable` invariants: ids valid, caps enforced (`maxDocFaces`, `maxDocFaceBytes`), `ftVersion` bumped when the face set changes.
2. One `LayoutEnv` per (path, epoch), never stored in editor state.
3. `PaintEnv` built per page job with media decoded under the page budget.
4. Checkpoints appended only when `pageStartAdvances` holds against the previous one.

### 4.6 Who calls whom at run time

- Pagination job: `docFaceNeeds` → load faces → `mkLayoutEnv` → `pageStarts` (or its own unfold of `layoutPage`).
- `layoutPage` calls `TextShape` and, for an inline equation, `layoutMath` with a kit built from the same faces. It calls neither `renderChart` nor `renderDrawing`.
- Page job: `layoutPage` from the checkpoint → `pageImages` → decode → `paintPage`, which calls `renderChart`, `layoutMath` and `renderDrawing`.

## 5. Open questions for review #1

1. **Block-level breaks (§3.2).** The plan names `PageBreak`/`ColBreak` blocks; the contract has only inline `IBreak`. Confirm.
2. **`psFirstOfSect` (§3.8).** One field beyond the plan's `PageStart`. Confirm, or say how first-page headers should otherwise be chosen.
3. **Parse-side hand-off for objects.** The contract fixes how a `Drawing`, `ChartIR` or `MathIR` is *rendered*, not who *parses* it. The plan's diagram has D producing `Drawing` and E/F reading their own XML, while A owns `XmlNs`. D, E and F cannot write parsers until `XmlNs`'s event type exists. Suggestion: land `XmlNs` in M0 as a fourth frozen module, and have each of D/E/F export a parser over it that A calls. Text boxes then need a parse callback from A into D, mirroring `deLayout`.
4. **Text in shapes is not selectable.** `BoxLayout` returns commands only, so box-select sees no glyphs inside text boxes, charts or equations. Adding glyph boxes means widening `BoxLayout` and `ObjResult`.
5. **Ligatures.** `shapeRun`'s contract allows them only if `sgChars` reports the cluster. The default is none (Word's). H's day-one check decides whether the pinned corpus needs more.
6. **Balanced columns and `SbContinuous`.** A continuous section break starts a new column set mid-page. `PageStart` has no column field (per the plan), so a page always begins at column 0 of the section at its top; `psSect` is that section. Nothing in the checkpoint records "the page's later sections", which is fine for layout but means `SECTIONPAGES` counts pages by the section at their top.
7. **Line numbering, frames (`framePr`), text direction at section level, hyphenation and drop caps** are not modelled. A notes them.
8. **`dmEstBytes`** is inside `DocModel` and so takes part in `Eq`. It is deterministic per file, so this is harmless, but a test comparing two hand-built models must set it equally.
9. **`TextKit.tkGlyphBox`** is the only access equations have to glyph shape. If F needs OpenType MATH-table constants or glyph variants, that is a contract extension.
10. **Embedded fonts.** `EmbeddedFont` records the member and key; de-obfuscation is G's. Nothing in the contract yet says which `FaceKey` an embedded face answers beyond (family, bold, italic), which matches `fontTable.xml`'s four embed slots.
