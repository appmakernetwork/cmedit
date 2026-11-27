# 0043 contracts: guide for the workstreams

This is the companion to [`0043-docx-graphical-page-view.md`](0043-docx-graphical-page-view.md) §4.1. It covers the modules frozen in M0, who may edit what, the decisions made where the plan left a choice, what each producer guarantees, and what review #1 changed.

The Haddock in each module is the authority on a field. This guide covers what crosses module boundaries.

## 1. Module map

```text
Cmedit.Geom, Cmedit.Scene, Cmedit.Font*, Cmedit.PageGlyph   (existing)
        │
Cmedit.DocModel        ★ frozen      resolved IR, Twip64 units, bounds, walkers, forceDocModel
        │
        ├── Cmedit.XmlNs       ★ frozen      Ns, resolved events, Element tree (alternate content
        │                                     already resolved), queries, unit readers, RelLookup
        ├── Cmedit.DocxParse   ★ frozen signatures, WS A body
        │                                     Package, docxPartsToRead, parseDocx, canonicalParCount
        ├── Cmedit.TextShape   ★ frozen signatures, WS B bodies
        │                                     faces, docFaceNeeds, quantised shaping, line breaks
        ├── Cmedit.DocObject   ★ frozen      ObjResult, TextKit
        │        ├── Cmedit.Chart       ★ parse + render signatures, WS E bodies
        │        ├── Cmedit.MathLayout  ★ parse + layout signatures, WS F bodies
        │        └── Cmedit.DocxDraw    ★ parse + render envs and signatures, WS D bodies
        │
Cmedit.DocLayoutTypes  ★ frozen      PageStart, progress key, LayoutEnv, PageLayout, PaintEnv
        ├── Cmedit.DocLayout   ★ frozen signatures, WS C bodies
        │                             mkLayoutEnv, initialPageStart, layoutPage, pageStarts, pageStartsFrom
        └── Cmedit.DocPaint    ★ frozen signatures, WS C body
                                      paintPage, faceGlyphKey
```

Nothing in this graph imports the editor or the driver. `DocxDraw` does not import `DocLayout`, and `DocLayout` imports no object renderer except `layoutMath` (to measure an equation). `DocPaint` imports `PdfRenderFont` for `glyphKey`; nothing else here imports a PDF module.

Still to be created by their owners, not part of the freeze: `Opc`, `DocxStyle`, `DocxNum` (A); `DocLayoutTable`, `DocLayoutFloat` (C); `DocxPreset`, `DocxVml` (D).

## 2. Ownership

| Module or type | Types and signatures | Bodies and interiors |
|---|---|---|
| `DocModel` (everything except the three IRs below), `XmlNs`, `DocObject`, `DocLayoutTypes` | frozen | frozen (real, not placeholders) |
| `DocModel.Drawing` and the types under it (`Shape`, `ShapeKind`, `ShapeGeom`, `ShapeStyle`, `TextBox`, …) | **owned by D** | D may add fields and constructors |
| `DocModel.ChartIR` and the types under it | **owned by E** | E may add fields and constructors |
| `DocModel.MathIR`, `MathNode`, `MathStyle`, … | **owned by F** | F may add fields and constructors |
| `DocModel.Fill`, `LineStyle` | frozen (shared by D and E) | coordinator |
| `DocxParse` | `Package`, `docxPartsToRead`, `parseDocx`, `canonicalSkipped`, `canonicalParCount` frozen | WS A replaces `parseDocx` |
| `TextShape` | frozen | WS B replaces everything marked `PLACEHOLDER (WS B)` |
| `DocLayout`, `DocPaint` | frozen | WS C replaces `mkLayoutEnv`, `layoutPage`, `paintPage` |
| `Chart` | `ChartParseEnv`, `parseChart`, `renderChart` frozen | WS E |
| `MathLayout` | `MathParseEnv`, `parseMath`, `layoutMath` frozen | WS F |
| `DocxDraw` | `DrawParseEnv`, `VmlObject`, `parseDrawing`, `parsePicture`, `parseVml`, `DrawEnv`, `BoxSpec`, `BoxLayout`, `renderDrawing` frozen | WS D |
| `test/DocModelSpec.hs`, `test/XmlNsSpec.hs` | coordinator | pin the contract; workstreams add their own spec files |

"Frozen" means a change goes to the coordinator, who lands it on the integration branch for everyone. A workstream may add new exports to the module it owns bodies for.

**The condition on the three owned IRs.** D, E and F may extend their IR without a coordinator round trip provided that:

- the types keep `Eq` and `Show`;
- `DocModel`'s walkers (`foldBlocks`, `foldObject`, `mathArgs`), `directImages`/`objectImages`, `forceDocModel` and `TextShape.docFaceNeeds` stay complete for what is added (new text, run properties, objects, pictures, or any new list, `Maybe` or tuple);
- nobody else constructs those types positionally. Tests and other workstreams use record syntax or the owner's smart constructors.

When a workstream replaces a placeholder body, the checks named "the placeholder …" in `DocModelSpec` and `XmlNsSpec` will fail. Delete those in the same commit and cover the real behaviour in your own spec. Every other check in the two files must keep passing.

**Imports.** `DocModel.Theme` and `DocModel.Cell` clash with names in the editor. G's modules import `Cmedit.DocModel` qualified (as `DM`). `TextShape`'s item type is `FaceItem`, so it does not clash with `DocLayoutTypes.Item` in C's modules.

## 3. Decisions

### 3.1 Units and geometry

- `Twip64 = Int64`, 1280 per point. Every conversion helper clamps to `maxTwip64` (2^40).
- `emuToTwip64` is the plan's formula made symmetric about zero. 635 is odd, so there are no ties; the error is at most 317/635 unit.
- **`mulDivT a b c` is the only way to scale a length by a ratio of lengths** (auto-fit distribution, group scaling). A plain product of two lengths can reach 2^80.
- A clamps to Word's own ranges: letter spacing and baseline shift to ±`maxRunSpacing` (1584 pt); indents, tab stops and table indents to ±`maxIndent` (22 in). `TextShape` clamps every glyph advance to `0..maxAdvance` (2^31). Together these keep every sum over a line, page or document far from overflow.
- Page space is y-down from the page's top-left, in `Twip64`. Object-local space is y-down from the object's top-left, in points.
- `sanitizeSect` implements §7's geometry clamps. A applies it to every section; C then never checks.
- The gutter is folded into the margins by A.

### 3.2 Breaks and sections

- **There is no page-break, column-break or section-break block** (accepted at review). `Block` is `BPar | BTable`. Breaks are the inline `IBreak`; `w:pageBreakBefore` is `ppPageBreakBefore`.
- A section is a contiguous range of `dmBlocks` (`secStart`, `secCount`).
- `spBreak` says how a section *begins*.
- Header and footer inheritance is **already resolved** by A. Which kind a page uses is `DocLayoutTypes.pageHFKind`.

#### 3.2.1 How the layout handles breaks

These rules are part of the contract, because they decide what the next checkpoint is.

1. **A page break in the middle of a paragraph.** The line ends at the `IBreak BrPage`. The page ends there. The next checkpoint is `BCPar (i + 1) 0 placed` in the same block, where `i` is the break's inline index. The continuation is not a new paragraph: no space-before, no first-line indent, no list label. The line the break ended is set like a paragraph's last line. The paragraph's space-after applies only after its real last line.
2. **A page break as the paragraph's last inline.** With `setSplitPgBreakAndParaMark` off (the default at every compatibility mode), the paragraph is finished: the next checkpoint is the next block at `BCStart`, and the paragraph's space-after is dropped at the page boundary. With the flag on, the next checkpoint is `BCPar n 0 placed` with `n` equal to the number of inlines, and that page begins with one empty line at the mark's height.
3. **A page break as the paragraph's first inline.** Nothing of the paragraph is placed before the break, not even its space-before. If the page already holds body content, it ends. If the paragraph is at the top of the page, the page is emitted with no body content from this paragraph. Either way the next checkpoint is `BCPar 1 0 placed`. *Verify against LibreOffice and Word:* the reviewer recalls (untested) that Word makes an extra page when the break-only line itself does not fit on the current page. C should check this on the oracle corpus before relying on the rule; the rule stands until a measurement says otherwise.
4. **Consecutive breaks.** One `IBreak BrPage` is consumed per page boundary through the cursor. `FlowPendingBreak` stays in the type for a layout that prefers to consume a run of breaks at once; whichever C chooses must be deterministic and satisfy `pageStartAdvances`.
5. **`ppPageBreakBefore`.** If any body content has been placed on the current page, the page ends before the paragraph and the next checkpoint is that block at `BCStart`. If the paragraph is already at the top of a page, the property does nothing. Inside a table cell, a text box, a header, a footer or a note it is ignored.
6. **Column breaks.** `IBreak BrColumn` follows rules 1 to 3 with "column" for "page". In the last column, or in a single-column section, it is a page break.
7. **Breaks inside table cells, text boxes, headers, footers and notes** are treated as line breaks.
8. **Explicit breaks override the keep rules.**

#### 3.2.2 Which section a page belongs to

- `psSect` is the section containing `psBlock`: the section of the first body content the page places (the last section once the body is finished).
- **A continuous section that begins part-way down a page** does not change that page's `psSect`. The page keeps the page setup, headers and footers of the section at its top. The new section's first *page* (`psFirstOfSect`) is the next page that starts in it.
- **A parity blank** (`FlowPendingBlank`) has the new section as `psSect` (so it has that section's page size) but is not yet numbered by it: its `psSectPage` is the previous page's number plus one and `psFirstOfSect` is `False`. The page after it is the section's first: `psFirstOfSect` is `True` and `psSectPage` is the section's `pnStart`, or the blank's number plus one. Whether a blank is needed is decided from the number that first page would otherwise print against the parity the section asks for. The blank draws no header or footer.
- **`FlowNormal` (or `FlowPendingBlank`) at a section's first block means the previous section's endnotes are complete.** With endnotes at section end, C emits `FlowEndnotes` pages for the ending section first.
- **`npPos` is read only from `dmEndnotePr`.** A section's own `spEndnotePr` supplies format, start and restart, never position.
- `SECTIONPAGES` counts the pages whose `psSect` is the section.

### 3.3 Paragraphs and runs

- Every `ParProps` and `RunProps` is fully resolved. Autospacing is resolved to 14 pt. A numbering level's indents and tab stop are merged into the paragraph's.
- `ppStyle` is an interned `Int`, compared only for contextual spacing.
- Tab positions are measured from the column's left edge, not from the indent.
- **Hidden text is filtered by A** (`w:vanish`, `w:del`, `w:moveFrom`). The paragraph and its ordinal remain. `w:webHidden` text is kept.
- A run's colour keeps "auto" as `Nothing`; every other colour is concrete.
- `RunFonts` holds theme-resolved family names in all four slots, never empty.
- `rpKernHp` is the `w:kern` threshold; `TextShape.kernApplies` is the gate.
- `VertAlign` is `VertBaseline | VertSuper | VertSub` (the `Va` prefix now belongs to `VAlign` alone).
- List labels are finished text. `formatNumber` is the single numeral formatter. `NfChicago` falls back to decimal past 16, so a mark is never long.
- **Runs are at most `maxRunChars` (2048) characters.** A merges adjacent equal-property runs, then cuts the merged text every 2048 characters, a cut moving back so it never precedes a combining mark. The rule is deterministic because `BCPar` addresses inlines by index. It keeps a cursor's character offset a short seek and bounds what a resumed page re-shapes.
- **A interns equal `RunProps`, `ParProps` and `RunFonts` per parse.** A million unshared runs would be hundreds of megabytes.
- **A calls `forceDocModel` on the finished model.** Record fields are strict but list, `Seq`, `IntMap`, `Maybe` and tuple contents are not; one thunk can pin a decoded part.

### 3.4 Fields

- Only pagination-dependent fields exist in the model: `IField` with `FldPage`, `FldNumPages` or `FldSectionPages`, atomic, with its cached text.
- Every other field is flattened by A into plain inlines. A cached result can be long enough to wrap, and a cursor can only point into top-level `IRun`s.
- `PAGE` is set by C as ordinary glyphs. `NUMPAGES` and `SECTIONPAGES` become `PlacedField` placeholders the painter fills in.

### 3.5 Tables

- `vMerge` is an explicit `cellRowSpan` on the origin cell. Covered cells stay in their rows with `cellRowSpan = 0`.
- **`cellGridCol` is an absolute index into `tblGrid`** (at least the row's `rowGridBefore`). A covered cell has the same value as the cell covering it. `BCTable`'s map is keyed by it.
- **Borders: the model holds the inputs to conflict resolution.** A resolves which border each cell asks for on each side. C settles shared edges with `DocModel.strongerBorder`.
- `tblBorders` holds the table's own outer borders, drawn only when `tblCellSpacing` is non-zero.
- `rowHeader` is only ever set on a leading run of rows.
- Floating tables (`tblpPr`) are laid out in the flow, with a note.

### 3.6 Objects and pictures

- One `Object` sum is shared by `IObject InlineObj` and `FloatObj`.
- Floats live in `parFloats`; an `IAnchor i` inline marks where float `i` is anchored.
- `ImageRef` names a canonical ZIP member. External and missing targets become `ObjPlaceholder`.
- **Who crops.** The page job (G) decodes the *whole member*, reduced, memoised by `imPart`, and looks at neither `imCrop` nor `imAlpha`. Whoever draws the picture applies crop and opacity once: the painter for an `ObjImage`, `DocxDraw` for a picture or image fill inside a drawing. `peImage` and `deImage` hand over the same uncropped picture.
- `pageImages :: PageLayout -> [(ImageRef, Twip64, Twip64)]` gives each picture with the box of the object that places it. G uses the box to choose the `decodeJPEGScaled` denominator, under `maxImagePixels` (8 MP) per picture and `maxPageImagePixels` (32 MP) per page.
- **A `ChartIR` holds no pictures.** E's parser turns a picture fill into a flat colour and a note, so `renderChart` needs no image lookup and `objectImages` reports nothing for a chart.
- `dmBackground` is the document background, painted in `layBehind`.
- Footnote and endnote references never occur in a header, footer, note or text box. A drops them there.

### 3.7 Faces and shaping

- **`FaceId` is a newtype, and it identifies one way of drawing with one font program.** G allocates a distinct id from `FontProvider.allocFaceKeys` for every (font program, synthetic bold, synthetic italic, symbol font) combination a document uses. Two `DocFace`s can share one `dfFont`; `dfProgram` says so. `DocPaint.faceGlyphKey` packs the id with `PdfRenderFont.glyphKey`, so emboldened and plain outlines never share a cache key.
- **`maxDocFaces` and `maxDocFaceBytes` count font programs**, not faces.
- `dfSymbols :: Maybe FontSys.SymbolFont` replaces the contract's own symbol enum, so Webdings and Wingdings 2/3 are covered.
- **`docFaceNeeds :: DocModel -> [(FaceKey, CharNeeds)]`**, in order of first use. A key is reported only for a font slot that some character of the run actually falls in, so a Western document whose styles name an East Asian font asks for no CJK face. `CharNeeds` is a small bit set (Latin, CJK, symbol, math, other); G adds a fallback to a key's chain only where the bits say one is needed (`fontForClass`).
- `faceRequests model key` gives the requests to try for a key using `dmFonts` (the font table's alternate names, family and pitch).
- `FaceTable.ftChains` maps each key to a chain; `ftLastResort` follows every chain. Lookup is total. With no face, text measures at half an em and draws nothing.
- **A tail re-shapes to the tail.** For any cluster boundary `k`, shaping `T.drop k text` gives the glyphs and advances of the whole text's shaping from `k` on. No look-behind in itemisation, case mapping or advances; a pair's kerning is carried by its left glyph.
- **Zero-width characters** (`zeroWidthChar`: U+00AD, U+200B–U+200D, U+2060, U+FEFF) have zero advance and no outline. C draws the hyphen itself when it breaks at a soft hyphen.
- `shapeRun` owns letter spacing, `w:w` scaling, case mapping, small-caps and super/subscript sizing. `faceMetrics` reads `FontCore`'s vertical metrics; `shapeRun` applies `fontGposKerning`, then legacy `fontKerning`, under the gate.
- **Break text.** C builds a paragraph's text from its inlines: a tab as U+0009, an `IBreak` as U+2028, an `IObject` as `objectChar` (U+FFFC, breakable either side), and a field, note reference or note mark as `inlineLetter` (a plain letter, so a footnote mark never wraps away from its word).
- **`lineBreaks` may be called on the text from a line start on**, so a resumed paragraph is not re-analysed in full. B's rules may look back no further than the previous break opportunity.

### 3.8 Checkpoints

- `PageStart` is as the plan specifies plus `psFirstOfSect` (accepted at review).
- `CellCursor` is `CCAt block cursor | CCDone`. `BCTable`'s map is either empty or has an entry for every uncovered cell intersecting the row.
- `FootnoteState`: `fsDone` (accepted), `fsQueue :: Seq QueuedNote` with strict fields (id, number, section of the reference), `fsCont :: Maybe NoteCont` with `ncSect`. There is no endnote counter: A numbers endnotes.
- `secEndnotes :: Seq SectEndnote` carries each endnote's id and number. `IEndnoteRef` carries the number too.
- **Strictness is the builder's job in two places**: `BCTable` maps are built with `Data.IntMap.Strict`, and the pagination job forces each checkpoint (`ps == ps`) before posting it.

### 3.9 The progress measure

`pageStartKey :: PageStart -> ProgressKey` with the derived lexicographic `Ord`: body block, position in the block, mode, footnotes done, footnote continuation. `pageStartAdvances a b` is "next page number and strictly greater key".

At one body position the modes rank `FlowPendingBreak n` (n falling) < `FlowEndnotes` (cursor rising) < `FlowPendingBlank` < `FlowNormal`. **C must sequence same-position pages in that order.**

`DocLayout.pageStartsFrom env model start` is the unfold from any checkpoint (resuming a parked document); `pageStarts` starts at page 1. Both stop at the first successor that fails `pageStartAdvances`.

### 3.10 `LayoutEnv` and its memos

Two lazy maps built by `mkLayoutEnv`, each value an unevaluated measurement forced on first use:

- `leHdrFtr :: Map (Int, HFKind) HFHeights`, the header and footer heights per (section, kind).
- `leTables :: IntMap [(Twip64, Twip64)]`, per top-level auto-fit table (by block index), each grid column's minimum and maximum content width. Without it every page a table spans, and every page job, would re-measure the whole table.

There is no `IORef` and no fixed point. **An unforced entry holds the `DocModel`**, so G evicts the environment together with the model.

### 3.11 `PageLayout`

- Six item lists painted in order: behind, header, footer, body, footnotes, front. Reading order for selection is header, body, footnotes, footer.
- `PlacedRun` carries per-glyph offsets, the source text per glyph, the line's top and bottom, and decorations with resolved geometry.
- `ItFrame` gives rotated cell text and clipped rows a child coordinate system.
- `PlacedObj` carries the object by value and **`poAvail`**, the width an equation was measured against, so the painter's second `layoutMath` call gets the same argument.

### 3.12 Object renderers

- `ObjResult` is a record of the plan's five-tuple.
- `TextKit` is the measure/font callback, built by C's painter from the `FaceTable`. No object renderer sees a `Font`.
- `renderChart kit ir w h` and `renderDrawing env dr w h` take the box from the XML. `layoutMath kit ir avail` measures.
- `DrawEnv.deLayout :: BoxSpec -> Seq Block -> BoxLayout` is the block-layout callback that breaks D → C. `BoxSpec` carries the width, whether lines wrap (`tbWrap`), and the flat fill the text sits on, which is what an automatic text colour resolves against.
- `deObject` renders a chart or equation nested in a group, so D imports neither E nor F.
- **Math constants.** F starts from TeX-style constants scaled from the font size, with glyph shape only through `TextKit.tkGlyphBox`. Needing the OpenType MATH table is a contract extension to request.

### 3.13 The driver's entry points (A ↔ G)

The parser is pure, so G reads the archive:

1. G lists the archive and calls `DocxParse.docxPartsToRead names`: every `.xml` and `.rels` member that is not payload, most important first, at most `maxDocParts`.
2. G reads those members in that order under `Zip.maxMemberBytes` each and `maxDocXmlBytes` in total, stopping at whichever cap is reached. **G enforces both package caps.**
3. G builds `Package { pkgMembers, pkgRead }` and calls `parseDocx :: Package -> DocModel`. `pkgRead` returns `Nothing` for anything not read; A turns that part's content into placeholders and a note.
4. G calls `docFaceNeeds`, loads faces, calls `mkLayoutEnv`, then streams `pageStarts` (or `pageStartsFrom` a parked checkpoint).
5. A page job calls `layoutPage`, then `pageImages`, decodes, builds a `PaintEnv`, and calls `DocPaint.paintPage :: PaintEnv -> DocModel -> PageLayout -> (Scene, [PageGlyph])`.

`parseDocx` does not return the reflow-paragraph ↔ ordinal map. That belongs to the reflow mapping (`Docx.docxParsIndexed`, also A's), which reads one member and must stay cheap.

### 3.14 `XmlNs` and the parse-side hand-off

Each object workstream owns both the parser and the renderer for its objects; A calls the parsers. `Cmedit.XmlNs` is the type that hand-off is written in.

**`XmlNs` in one paragraph.** `Ns` is the namespace enum; `uriNs` maps both the Transitional and the Strict URI of a vocabulary to one constructor. `nsEvents :: Text -> [NsEvent]` is a lazy, always well-nested stream with every name resolved. `takeElement supported budget events` builds one strict `Element` subtree and returns the rest of the stream; `parseTree` does that for a whole small part. Beyond the plan's list, `Ns` has `NsNone`, `NsXml`, `NsLc` (locked canvas), `NsW10`, `NsW14`, `NsWp14`, `NsWpc`, `NsDcTerms` and `NsEp`.

Rules every parser relies on:

- **An `Element` never contains an `mc:AlternateContent`.** `takeElement` replaces each one, in place, with the one branch `selectAlternate` picks, nested ones included. `child`, `children` and `textOf` therefore never see both a shape and its fallback, and no parser has a predicate to remember. `defaultSupportedNs` rejects `NsWpc` (the canvas is drawn from its VML fallback) and `NsWp14` (a `Choice` requiring it positions a float by percentage, which the model cannot express; the `Fallback` has the plain offset).
- An unprefixed **attribute** is in `NsNone`. Use `ownAttr "val"` for a vocabulary's own attributes and `attr NsR "id"` for another vocabulary's.
- A prefix nothing declared resolves to `NsOther`. An unprefixed element takes the default namespace, or `NsNone`.
- Whitespace-only text between element children is dropped. An element with only text keeps it exactly.
- Every `Text` in an `Element` is detached and already evaluated. Local names are interned per parse.
- Bounds: depth `maxNsDepth` (256, where the tokeniser ends its stream, so a part nested deeper loses everything after that point), `maxNsBindings` (64) bindings in scope, `maxNsAttrs` (256) attributes per element, and a node budget in which each attribute costs a node. `takeElement` reports a cut; the caller writes the note.
- `readInt` saturates at ±10^18. `readPct50` reads a table width's percentage in either family's spelling.

**Streaming.** A streams `word/document.xml` with `nsEvents` and takes one `w:p` or `w:tbl` at a time. **A streams *into* a body-level `w:sdt`/`w:sdtContent`, `w:customXml` and `mc:AlternateContent`** instead of taking them whole: a document whose entire body sits in one content control would otherwise be one tree. For a body-level alternate content A applies the same selection rule itself (`selectAlternate` is exported for that) and counts ordinals as §3.15 says. The final `w:sectPr` arriving last is no obstacle, since A knows the current section index as it goes.

**Relationships.** `RelLookup = Text -> RelTarget` resolves an `r:id` for the part being parsed. `RelPart path kind` carries the canonical member name and the last segment of the relationship type; `RelExternal` is never fetched or opened; `RelMissing` covers everything else.

**The parsers A calls.**

| Call | Element given | A supplies |
|---|---|---|
| `DocxDraw.parseDrawing env w h el` | the child of `a:graphicData` (`wps:wsp`, `wpg:wgp`, `wpc:wpc`, `lc:lockedCanvas`, `pic:pic`, `dgm:relIds`) or a `dsp:drawing` root; `w`, `h` from `wp:extent` | `DrawParseEnv` |
| `DocxDraw.parsePicture env el` | a `pic:pic`, for the plain-picture fast path to `ObjImage` | `DrawParseEnv` |
| `DocxDraw.parseVml env el` | a `w:pict` or `w:object`, or one VML shape | `DrawParseEnv` |
| `Chart.parseChart env el` | the chart part's root, `c:chartSpace` | `ChartParseEnv` |
| `MathLayout.parseMath env el` | an `m:oMath` or `m:oMathPara` | `MathParseEnv` (base run props, the document's math font, a `w:rPr` resolver) |

Each returns `(Maybe result, [String])`. `Nothing` means A places an `ObjPlaceholder` (or, for math, drops it).

- **`parsePicture` returns `Nothing` for anything more than a plain rectangle of pixels** (a rotation, flip, outline, non-rectangular geometry or effects). A then falls through to `parseDrawing`.
- **`dpTextBox :: Maybe Color -> Element -> Seq Block`.** The colour is the shape's own text colour (its `wps:style` font reference), which replaces the automatic colour of the box's text. This is how a default Word shape gets white text on its accent fill. *Worth confirming against one real file* that the default shape style is accent fill with `lt1` text.
- **The SmartArt hop.** `dgm:relIds` does not name the cached drawing. D resolves `r:dm` to the data part (`dpPart`), reads `dsp:dataModelExt@relId` there, and resolves that id through the body part's `dpRels`; when the extension is missing it takes the first target of `dpRelsOfKind "diagramDrawing"`.
- A parses `wp:inline` and `wp:anchor` itself. VML has no wrapper, so `parseVml` returns its own placement (`VmlObject`).
- D resolves VML shapetypes by `o:spt` number, since the `v:shapetype` definition may sit in a different `w:pict`.

### 3.15 The canonical `<w:p>` ordinal

Plan §4.3's definition, made exact. `DocxParse.canonicalParCount :: [NsEvent] -> Int` is its executable form and `XmlNsSpec` pins it on a hand-built body.

- The ordinal of a paragraph is the 0-based count of `<w:p>` elements before it inside `<w:body>`, in document order, table cells included, outside every `canonicalSkipped` subtree (`w:drawing`, `w:pict`, `w:object`, `w:txbxContent`, `mc:Fallback`, `w:del`, `w:moveFrom` and the property subtrees: the set `Docx.hs` skips).
- **A paragraph inside an `mc:Choice` counts whether or not A selects that choice.** One inside an `mc:Fallback` never counts.
- **When A selects a body-level `Fallback`**, its paragraphs take no ordinals: each carries the ordinal before it (0 at the very start), and the counter still advances past the paragraphs of the choices not taken.
- **A synthesised paragraph** (an empty trailing section, a cell with no paragraph) likewise repeats the ordinal before it.
- So `parOrd` over the body is non-decreasing, not strictly increasing (`DocModel.bodyParOrds`), and `dmParCount == canonicalParCount` of the same part.
- **Text parity** (plan §4.3 and §9.2) needs one more normalisation than the plan lists: `Docx.hs` keeps `w:vanish` text and A drops it. Compare after removing vanished runs from the reflow side (or have `docxParsIndexed` drop them too).

**Test for A** (in `DocxParseSpec`): for each corpus document, `dmParCount (parseDocx pkg) == canonicalParCount (nsEvents body)`, `bodyParOrds` is non-decreasing and starts at 0, every ordinal `docxParsIndexed` records is one `bodyParOrds` contains, and a fixture with a body-level `AlternateContent` whose `Choice` is unsupported shows the repeated-ordinal rule.

## 4. Invariants by producer

### 4.1 Workstream A (parser)

1. Every invariant in `DocModel`'s Haddock: non-empty sections whose ranges cover the body, every stored id valid, nesting within the bounds, `parOrd` as §3.15.
2. Every `SectProps` has been through `sanitizeSect`; lengths are within the ranges of §3.1.
3. Every `Text` is detached; the model has been through `forceDocModel`; equal property records are interned.
4. `parInlines` follows the merge-then-cut rule of §3.3; each float has exactly one `IAnchor`.
5. Note references occur only in the body. Endnotes are numbered in `secEndnotes` and on `IEndnoteRef`.
6. Tables: 1–63 grid columns, absolute `cellGridCol`, rows non-empty, uncovered cells have at least one block.
7. `dmEstBytes` is deterministic for a given file.
8. Anything it could not represent is an `ObjPlaceholder` or a `dmNotes` entry.
9. Parse side: it resolves every relationship itself and hands the object parsers total lookups; `dpTextBox` and `dpPart` are pure, total and bounded; it reports a `takeElement` cut as a note.
10. `setSplitPgBreakAndParaMark` is the compat flag's own value.

### 4.2 Workstream B (`TextShape`)

1. Totality and linear work for every exported function.
2. `shapeRun`'s contract: coverage, context-free boundary, tail re-shapes to tail, advances in `0..maxAdvance`, zero-width characters, no hidden ligatures.
3. `measureRun == sum . map grWidth . shapeRun`.
4. `lineBreaks`' guarantees, including the suffix property.
5. All `Double` → `Twip64` conversion goes through `quantEm`.

### 4.3 Workstream C (`DocLayout`, `DocPaint`)

1. `layoutPage`'s five contract points: pure, progress, bounded, total, no media.
2. Same-position modes sequenced in key order; the section rules of §3.2.2.
3. `psParOrd` non-decreasing; `psFirstOfSect` and `psSectPage` maintained.
4. `mkLayoutEnv`'s memos are pure functions of (faces, model).
5. `PlacedRun` lines share one `prTop`/`prBottom`; `lgSrc` over a page's selectable runs reproduces the page's text.
6. The painter's `TextKit` obeys that record's laws; its `deLayout` honours `BoxSpec` and bounds text-box nesting.
7. Glyph keys come from `faceGlyphKey`. Crop and opacity of an `ObjImage` are applied in the painter.
8. `BCTable` maps are strict; lengths are scaled with `mulDivT`.

### 4.4 Workstreams D, E, F

0. Parse side: each parser is total on any `Element`, bounded by the `max*` constants regardless of declared counts, never turns an external or missing relationship into an `ImageRef`, and produces an IR satisfying `DocModel`'s invariants.
1. Totality on every IR value, including the degenerate ones each signature's Haddock lists.
2. The returned box: exactly the size given for D and E; non-negative with `orBase <= orH` for F.
3. Work bounded by the `max*` constants regardless of the IR.
4. Text only through the `TextKit`; pictures only through `DrawEnv`, with crop and opacity applied by D.
5. The ownership condition of §2 on their IR.

### 4.5 Workstream G (driver)

1. Reads the package as §3.13 says and enforces `maxDocXmlBytes` and `maxDocParts`.
2. `FaceTable` invariants: ids valid, a distinct `FaceId` per (program, synthetic bold, synthetic italic, symbol font), caps counted in programs, `ftVersion` bumped when the face set changes.
3. One `LayoutEnv` per (path, epoch), never in editor state, evicted with its model.
4. `PaintEnv` built per page job: whole members reduced, memoised by `imPart`, under the picture and page pixel budgets.
5. Checkpoints forced, and appended only when `pageStartAdvances` holds against the previous one.
6. `Cmedit.DocModel` imported qualified.

### 4.6 Who calls whom at run time

- Parse (inside the layout job): G reads parts; A's `parseDocx` streams the body through `XmlNs` and calls `parseDrawing`/`parsePicture`/`parseVml`/`parseChart`/`parseMath`. Those call back only through their environments.
- Pagination: `docFaceNeeds` → load faces → `mkLayoutEnv` → `pageStarts`/`pageStartsFrom`.
- `layoutPage` calls `TextShape` and, for an equation, `layoutMath`. It calls neither `renderChart` nor `renderDrawing`.
- Page job: `layoutPage` → `pageImages` → decode → `paintPage`, which calls `renderChart`, `layoutMath` and `renderDrawing`.

## 5. Advice for C (not contract)

- **Share header measurements.** Sections that name the same story at the same body width should share one `leHdrFtr` thunk. A document with thousands of sections otherwise measures one header thousands of times.
- **Clamp the header and footer reservation** so a pathological header cannot leave no room for body text (a body of at least a line, or the half inch `sanitizeSect` guarantees).
- **Widow and orphan control needs only a page plus two lines of lookahead**, not the rest of the paragraph.

## 6. Review history

### 6.1 Decided at the coordinator's first pass

1. No block-level breaks.
2. `psFirstOfSect` and `fsDone`.
3. `XmlNs` frozen; D, E and F own parser and renderer.
4. `SECTIONPAGES` counts pages by the section at their top.
5. Math constants from the font size; MATH table data on request.

### 6.2 Applied from Fable Review #1

| Finding | Change |
|---|---|
| B1 | `DocxParse` (`Package`, `docxPartsToRead`, `parseDocx`), `DocPaint.paintPage`, `DocLayout.pageStartsFrom` (§3.13) |
| B2 | `docFaceNeeds` reports only used slots, with `CharNeeds`, in first-use order |
| B3 | One `FaceId` per (program, synthetic bold, synthetic italic, symbol font); caps count programs |
| B4 | G hands over whole members; the drawer crops; `pageImages` returns boxes |
| B5 | Alternate content resolved in `takeElement`; `kidsAlt`, `childElemsAlt`, `dpSupported` removed; `NsWp14` unsupported |
| B6 | `BoxSpec` for `deLayout`; `dpTextBox` takes the shape's text colour |
| B7 | `cellGridCol` is absolute |
| S1 | Attribute names and values forced before they are stored |
| S2 | `readInt` saturates before the multiply can wrap |
| S3 | `maxNsAttrs`; attributes charged to the node budget |
| S4 | `maxNsBindings` lowered to 64 |
| S5 | `QueuedNote`; strict-map and force-before-post rules stated |
| S6 | `ncSect`, `qnSect`; `secEndnotes :: Seq SectEndnote`; no endnote counter |
| S7 | `leTables` memo |
| S8 | `maxRunChars`; `lineBreaks` on a suffix |
| S9 | `poAvail` |
| S10 | `inlineLetter` for note marks and fields |
| S11 | Zero-width characters and the tail property in `shapeRun`'s contract |
| S12 | `mulDivT`, `maxAdvance`, A's clamp ranges |
| S13 | `forceDocModel`; interning; env evicted with the model |
| S14 | `-fno-omit-yields` on the four modules that lacked it |
| S15 | `dpRelsOfKind`; the SmartArt hop; `parsePicture`'s `Nothing` cases |
| S16 | Note-reference invariant, `tblBorders`, `dmBackground`, `SymbolFont`, `dmFonts` |
| S17 | No pictures in a chart; `axBetween`, `dlText`, `chPlotBorder` |
| S18 | `msProps`, `meMathFont`, `BorderBoxProps` |
| S19 | D, E and F own their IRs (§2) |
| S20 | `FaceItem`; qualified import of `DocModel` in G's modules |
| Notes | Comment fixes, dead depth-skip removed, `NsLc`, `readPct50`, §3.2.2, §3.15, `lineBreaks ""`, `NfChicago` cap, `FaceId` newtype, `Vert*` constructors, pixel constants |

### 6.3 Corrected earlier

- `setSplitPgBreakAndParaMark` was documented backwards and defaulted on.
- `BCPar`'s inline index may equal the number of inlines.

## 7. Known limitations and fidelity gaps

Not modelled. A writes a note where the document uses one; each is a candidate for the plan's §11 follow-ups.

- **Text inside objects is not selectable** (text boxes, charts, equations). Fixing it means widening `ObjResult` and `BoxLayout`.
- CJK and ordinal number formats (`NumFmt` has the Western ones).
- `w:mirrorIndents`; `w:autoSpaceDE` / `w:autoSpaceDN`.
- Ruby text.
- Complex-script size and bold (`w:szCs`, `w:bCs`).
- Picture bullets.
- `STYLEREF` fields (shown from their cached result, which is wrong in a running header).
- DrawingML WordArt warp (`a:prstTxWarp`); a custom geometry's own text rectangle.
- A chart's `c:dispBlanksAs`.
- A `w:pict` holding several shapes (`parseVml` returns one object).
- `w:spacing w:beforeLines` and `w:ind w:firstLineChars`: they need the section's `docGrid`, which arrives after the paragraphs in a streamed body. A resolves them against the document's first grid, or ignores them, and notes it.
- Line numbering, frames (`framePr`), section-level text direction, hyphenation, drop caps.
- The drawing canvas (`wpc`) and percentage float positions (`wp14`), drawn from their fallbacks.

## 8. Still open

1. **Ligatures.** The default is none (Word's). H's day-one check decides whether the pinned corpus needs more.
2. **`dmEstBytes`** takes part in `Eq`. It is deterministic per file; a test comparing hand-built models must set it equally.
3. **Embedded fonts.** `EmbeddedFont` records the member and key; de-obfuscation is G's.
4. **Theme format scheme.** D gets the theme part's root (`dpThemeXml`). If A ends up parsing the format scheme anyway, a typed table in `Theme` would be cleaner.
5. **Chart parts are reached two ways** (inline by A, inside groups through `dpObject`). Both must end in the same `parseChart` call with the chart part's own relationships.
6. **The default Word shape's text colour** (§3.14) and **rule 3 of §3.2.1** each need one check against a real file or the oracle.
