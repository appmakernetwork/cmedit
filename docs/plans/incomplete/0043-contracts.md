# 0043 contracts: guide for the workstreams

This is the companion to [`0043-docx-graphical-page-view.md`](0043-docx-graphical-page-view.md) §4.1. It covers the modules frozen in M0, who may edit what, the decisions made where the plan left a choice, what each producer guarantees, and the questions still open for review #1.

The Haddock in each module is the authority on a field. This guide covers what crosses module boundaries.

## 1. Module map

```text
Cmedit.Geom, Cmedit.Scene            (existing, unchanged)
        │
Cmedit.DocModel        ★ frozen      resolved IR, Twip64 units, bounds, walkers
        │
        ├── Cmedit.XmlNs       ★ frozen      Ns, resolved events, Element tree,
        │                                     queries, unit readers, AlternateContent,
        │                                     RelLookup  (over Cmedit.Xml)
        ├── Cmedit.TextShape   ★ frozen signatures, WS B bodies
        │        │                    faces, quantised shaping, line breaks
        ├── Cmedit.DocObject   ★ frozen      ObjResult, TextKit
        │        ├── Cmedit.Chart       ★ parse + render signatures, WS E bodies
        │        ├── Cmedit.MathLayout  ★ parse + layout signatures, WS F bodies
        │        └── Cmedit.DocxDraw    ★ parse + render envs and signatures, WS D bodies
        │
Cmedit.DocLayoutTypes  ★ frozen      PageStart, progress key, LayoutEnv,
        │                             PageLayout, PaintEnv
Cmedit.DocLayout       ★ frozen signatures, WS C bodies
                                      mkLayoutEnv, initialPageStart, layoutPage, pageStarts
```

Nothing in this graph imports the editor, the driver or a PDF module. `DocxDraw` does not import `DocLayout` and `DocLayout` does not import `DocxDraw`, `Chart` or `MathLayout` except that C calls `layoutMath` to measure an equation (see §4.6).

`Chart`, `MathLayout` and `DocxDraw` also import `XmlNs`, for the parser half each of them owns (§3.13).

Modules still to be created by their owners, not part of the freeze: `Opc`, `DocxStyle`, `DocxNum`, `DocxParse` (A); `DocLayoutTable`, `DocLayoutFloat`, `DocPaint` (C); `DocxPreset`, `DocxVml` (D).

## 2. Ownership

| Module | Types and signatures | Bodies |
|---|---|---|
| `DocModel`, `XmlNs`, `DocObject`, `DocLayoutTypes` | frozen | frozen (they are real, not placeholders) |
| `TextShape` | frozen | WS B replaces everything marked `PLACEHOLDER (WS B)` |
| `DocLayout` | frozen | WS C replaces `mkLayoutEnv` and `layoutPage`; `initialPageStart` and `pageStarts` are real |
| `Chart` | `ChartParseEnv`, `parseChart`, `renderChart` frozen | WS E |
| `MathLayout` | `MathParseEnv`, `parseMath`, `layoutMath` frozen | WS F |
| `DocxDraw` | `DrawParseEnv`, `VmlObject`, `parseDrawing`, `parsePicture`, `parseVml`, `DrawEnv`, `BoxLayout`, `renderDrawing` frozen | WS D |
| `test/DocModelSpec.hs`, `test/XmlNsSpec.hs` | coordinator | pin the contract; workstreams add their own spec files |

"Frozen" means a change goes to the coordinator, who lands it on the integration branch for everyone. A workstream may add *new* exports to the module it owns bodies for. It may not change or remove an exported type, field or signature, and may not add fields to a contract record, in its own branch.

When a workstream replaces a placeholder body, some checks that pin placeholder behaviour will fail (they are named "the placeholder ..." in `DocModelSpec` and `XmlNsSpec`). Delete those in the same commit and cover the real behaviour in your own spec. Every other check in the two files must keep passing.

## 3. Decisions made where the plan left a choice

### 3.1 Units and geometry

- `Twip64 = Int64`, 1280 per point. Every conversion helper clamps to `maxTwip64` (2^40), so no attribute value can overflow later sums or percentage products.
- `emuToTwip64` is the plan's formula made symmetric about zero. 635 is odd, so there are no ties; the error is at most 317/635 unit.
- Page space is y-down from the page's top-left, in `Twip64`. Object-local space is y-down from the object's top-left, in points (`Double`), because objects emit `Scene` commands directly.
- `sanitizeSect` implements §7's geometry clamps (page 0.1–22 in, body at least 0.5 in each way, at most 45 columns that fit). A applies it to every section; C then never checks.
- The gutter is folded into the margins by A. There is no gutter field.

### 3.2 Breaks and sections

- **There is no page-break, column-break or section-break block** (accepted at review). `Block` is `BPar | BTable`. A break in OOXML is a character in a run, and the text after it continues the same paragraph; a block-level break would split that paragraph and lose its ordinal, spacing and justification. Breaks are the inline `IBreak`, and `w:pageBreakBefore` is `ppPageBreakBefore`. How C handles them is §3.2.1.
- A section is a contiguous range of `dmBlocks` (`secStart`, `secCount`). OOXML's "sectPr on the last paragraph describes the section ending there" is turned inside out by A.
- `spBreak` says how a section *begins*.
- Header and footer inheritance is **already resolved** by A. `HdrFtrRefs` holds ids into `dmHdrFtrs`, and `Nothing` means the section has none. Which kind a page uses is `DocLayoutTypes.pageHFKind`.

#### 3.2.1 How the layout handles breaks

These rules are part of the contract, because they decide what the next checkpoint is.

1. **A page break in the middle of a paragraph.** The line ends at the `IBreak BrPage`. The page ends there. The next checkpoint is `BCPar (i + 1) 0 placed` in the same block, where `i` is the break's inline index. The continuation is not a new paragraph: no space-before, no first-line indent (it uses the paragraph's ordinary left indent), no list label. The line the break ended is set like a paragraph's last line (not stretched when justified). The paragraph's space-after applies only after its real last line.
2. **A page break as the paragraph's last inline.** With `setSplitPgBreakAndParaMark` off (the default at every compatibility mode), the paragraph is finished: the next checkpoint is the next block at `BCStart`, and the paragraph's space-after is dropped at the page boundary. With the flag on, the paragraph mark moves to the next page: the next checkpoint is `BCPar n 0 placed` with `n` equal to the number of inlines, and that page begins with one empty line at the mark's height (`parMark`).
3. **A page break as the paragraph's first inline.** Nothing of the paragraph is placed before the break, not even its space-before. If the page already holds body content, it ends. If the paragraph is at the top of the page, the page is emitted with no body content from this paragraph (a legitimate empty page). Either way the next checkpoint is `BCPar 1 0 placed`, so the checkpoint advances.
4. **Consecutive breaks.** One `IBreak BrPage` is consumed per page boundary through the cursor, as rule 3. `FlowPendingBreak` stays in the type for a layout that prefers to consume a run of breaks at once; whichever C chooses, it must be the same choice every time (`layoutPage` is deterministic) and must satisfy `pageStartAdvances`.
5. **`ppPageBreakBefore`.** If any body content has been placed on the current page, the page ends before the paragraph and the next checkpoint is that block at `BCStart`, `FlowNormal`. If the paragraph is already at the top of a page (including the document's first block), the property does nothing. It never produces a blank page, and progress holds because the page that ended had content. Inside a table cell, a text box, a header, a footer or a note it is ignored.
6. **Column breaks.** `IBreak BrColumn` follows rules 1 to 3 with "column" for "page". In the last column, or in a single-column section, it is a page break.
7. **Breaks inside table cells, text boxes, headers, footers and notes** are treated as line breaks.
8. **Explicit breaks override the keep rules.** `keepNext`, `keepLines` and widow control never move content across an explicit break.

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

### 3.13 `XmlNs` and the parse-side hand-off

Decided at review: **each object workstream owns both the parser and the renderer for its objects**, and workstream A calls the parsers. `Cmedit.XmlNs` is the type that hand-off is written in.

**`XmlNs` in one paragraph.** `Ns` is the namespace enum; `uriNs` maps both the Transitional and the Strict URI of a vocabulary to one constructor. `nsEvents :: Text -> [NsEvent]` is a lazy, always well-nested stream with every name resolved through the `xmlns` declarations in scope. `takeElement budget events` builds one strict `Element` subtree and returns the rest of the stream; `parseTree` does that for a whole small part. Beyond the plan's list, `Ns` has `NsNone` (no namespace), `NsXml`, `NsW10`, `NsW14`, `NsWp14`, `NsWpc`, `NsDcTerms` and `NsEp`.

Rules every parser relies on:

- An unprefixed **attribute** is in `NsNone`, whatever its element's namespace. Use `ownAttr "val"` (the element's namespace, else none) for a vocabulary's own attributes, and `attr NsR "id"` for another vocabulary's.
- A prefix nothing declared resolves to `NsOther`. An unprefixed element takes the default namespace, or `NsNone` when there is none.
- In an element that has element children, whitespace-only text between them is dropped. An element with only text keeps it exactly.
- Every `Text` in an `Element` is already detached. Local names are interned per parse.
- Bounds: depth `maxNsDepth` (256), bindings in scope `maxNsBindings` (256), a tree its node budget (`maxTreeNodes`, one million, for `parseTree`). `takeElement` reports a cut with its `Bool`; the caller writes the note.

**Streaming versus trees.** A streams `word/document.xml` with `nsEvents` and takes one `w:p` or `w:tbl` at a time with `takeElement`, so the body never exists as one tree. Small parts (styles, numbering, theme, settings, a chart, a diagram drawing) go through `parseTree`. A strict subtree is fine under `Zip.maxMemberBytes` because the node budget bounds it: about 100 bytes a node, so on the order of 100 MiB for the worst part the member cap admits and a few MiB for a real one.

**`mc:AlternateContent`.** `selectAlternate supported el` returns the children of exactly one branch: the first `mc:Choice` whose `Requires` prefixes all resolve, in that choice's scope, to a namespace `supported` accepts; else the `mc:Fallback`; else nothing. `kidsAlt` splices that into an element's children in place. Parsers iterate `kidsAlt`/`childElemsAlt` wherever alternate content can appear, and never look inside an `AlternateContent` themselves. `defaultSupportedNs` accepts every named namespace except `NsWpc` (the canvas: its VML fallback is drawn). If D implements the canvas, it asks for that default to change.

**Relationships.** `RelLookup = Text -> RelTarget` resolves an `r:id` for the part being parsed. A supplies it from `Cmedit.Opc`. `RelPart path kind` carries the canonical ZIP member name and the last segment of the relationship type; `RelExternal` is for display only and is never fetched or opened; `RelMissing` covers everything else. An object parser never sees a raw target string and never builds a path.

**The parsers A calls.**

| Call | Element given | A supplies |
|---|---|---|
| `DocxDraw.parseDrawing env w h el` | the child of `a:graphicData` (`wps:wsp`, `wpg:wgp`, `wpc:wpc`, `pic:pic`, `dgm:relIds`) or a `dsp:drawing` root; `w`, `h` from `wp:extent` | `DrawParseEnv` |
| `DocxDraw.parsePicture env el` | a `pic:pic`, for the plain-picture fast path to `ObjImage` | `DrawParseEnv` |
| `DocxDraw.parseVml env el` | a `w:pict` or `w:object`, or one VML shape | `DrawParseEnv` |
| `Chart.parseChart env el` | the chart part's root, `c:chartSpace` | `ChartParseEnv` (theme, base run props, the chart part's rels) |
| `MathLayout.parseMath env el` | an `m:oMath` or `m:oMathPara` | `MathParseEnv` (base run props, a `w:rPr` resolver) |

Each returns `(Maybe result, [String])`. `Nothing` means "not something this module shows": A places an `ObjPlaceholder` (or, for math, drops it). The strings go to `dmNotes`.

`DrawParseEnv` is how D reaches what is A's without importing A:

- `dpRels`: the current part's relationships.
- `dpPart`: another part by canonical name, already parsed, with its own relationships. SmartArt reaches its cached `drawing*.xml` this way. A serves it under the package's byte and part budgets.
- `dpTextBox :: Element -> Seq Block`: A's body parser applied to a `w:txbxContent`. A bounds the nesting.
- `dpObject`: an `a:graphicData` child that is not D's (a chart inside a group). A dispatches to E.
- `dpTheme`, `dpThemeXml`, `dpBase`, `dpSupported`.

Who parses the wrapper: A parses `wp:inline` and `wp:anchor` (extent, position, wrap, distances) into `InlineObj`/`FloatObj`, because those are layout's. VML has no such wrapper and carries its placement in a CSS `style`, so `parseVml` returns a `VmlObject`: `VmlInline w h object` or `VmlFloat floatObj`.

**Math constants.** F starts from TeX-style constants scaled from the font size, with glyph shape only through `TextKit.tkGlyphBox`. Needing the OpenType MATH table is a contract extension to request, not something to work around.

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
9. Parse side: it resolves every relationship itself and hands the object parsers a total `RelLookup`; it passes the same `supported` predicate everywhere; `dpTextBox` and `dpPart` are pure, total and bounded; it reports a `takeElement` cut as a note.
10. `setSplitPgBreakAndParaMark` is the compat flag's own value (off when absent), not derived from the compatibility mode.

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

0. Parse side: each parser is total on any `Element` (the wrong root, an empty one, a cut tree), bounded by the `max*` constants regardless of declared counts, uses `kidsAlt` for alternate content, never turns an external or missing relationship into an `ImageRef`, and produces an IR satisfying `DocModel`'s invariants (finite numbers, nesting within bounds).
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

- Parse (inside the pagination job): A reads parts, streams the body through `XmlNs`, and calls `parseDrawing`/`parsePicture`/`parseVml`/`parseChart`/`parseMath` as it meets objects. Those call back only through their environments.
- Pagination job: `docFaceNeeds` → load faces → `mkLayoutEnv` → `pageStarts` (or its own unfold of `layoutPage`).
- `layoutPage` calls `TextShape` and, for an inline equation, `layoutMath` with a kit built from the same faces. It calls neither `renderChart` nor `renderDrawing`.
- Page job: `layoutPage` from the checkpoint → `pageImages` → decode → `paintPage`, which calls `renderChart`, `layoutMath` and `renderDrawing`.

## 5. Review #1 decisions, known limitations and what is still open

### 5.1 Decided

1. **No block-level breaks**: accepted. §3.2.1 states how C handles a break at the start, middle and end of a paragraph, and `pageBreakBefore`.
2. **`psFirstOfSect` and `fsDone`**: accepted.
3. **Parse-side hand-off**: `Cmedit.XmlNs` is a fourth frozen module; D, E and F each own parser and renderer; A calls them (§3.13).
4. **`SECTIONPAGES`** counts the pages whose top is in the section (`psSect`), since a checkpoint records only the section at the page's top.
5. **Math constants**: TeX-style from the font size through `TextKit`; OpenType MATH data is a contract extension on request (§3.13).

### 5.2 Known limitations

- **Text inside objects is not selectable.** `ObjResult` and `BoxLayout` return drawing commands only, so box-select sees no glyphs inside text boxes, charts or equations. Deferred at review; a candidate for the plan's §11 follow-ups. Fixing it means widening both records.
- **Line numbering, frames (`framePr`), section-level text direction, hyphenation and drop caps** are not modelled. A notes them.
- **The drawing canvas (`wpc`)** is drawn from its VML fallback (`defaultSupportedNs`).

### 5.3 Corrected since the first freeze

- `setSplitPgBreakAndParaMark` was documented backwards and defaulted on. It now means what ECMA-376 says: when set, a paragraph mark after a trailing page break moves to the next page; off by default at every compatibility mode.
- `BCPar`'s inline index may equal the number of inlines (only the paragraph mark's line is left), which rule 2 of §3.2.1 needs.

### 5.4 Still open

1. **Ligatures.** `shapeRun`'s contract allows them only if `sgChars` reports the cluster. The default is none (Word's). H's day-one check decides whether the pinned corpus needs more.
2. **`dmEstBytes`** is inside `DocModel` and so takes part in `Eq`. It is deterministic per file, so this is harmless, but a test comparing two hand-built models must set it equally.
3. **Embedded fonts.** `EmbeddedFont` records the member and key; de-obfuscation is G's. An embedded face answers the `FaceKey` (family, bold, italic), which matches `fontTable.xml`'s four embed slots.
4. **Theme format scheme.** D gets the theme part's root (`dpThemeXml`) to resolve `a:fillRef`/`a:lnRef`. If A ends up parsing the format scheme anyway, a typed table in `Theme` would be cleaner; that is a `DocModel` change.
5. **Chart parts are reached two ways**: A resolves an inline `c:chart` reference itself, and D reaches one inside a group through `dpObject`. Both must end in the same `parseChart` call with the chart part's own rels.
