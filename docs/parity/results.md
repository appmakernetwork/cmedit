# Haskell assertions run in Rust

Rust ran all **10,412 assertions** from the Linux suite at CMeDit [`378ba67`](reference.txt).
**9,209 passed (88.4%)** and **1,203 differed (11.6%)**.

Each row counts calls to the original check function, including generated cases.
One assertion can cover a sequence of events or a whole corpus. The pass rate
measures these checks. Separate Cargo, PTY and rendering tests add no rows here.
A difference can reflect unsupported behaviour, a deliberate choice, fixture
validation or a change in wording. Several assertions can fail for one reason.

The [inventory](assertions.tsv) maps IDs to Rust modules. The
[failure list](../../tests/original/known.tsv) records the reason and
observed diagnostic for each difference. See the [test notes](../../tests/original/README.md)
for adaptations, runtime requirements and how to add a case.

## Results by Haskell test module

Modules with the most differences appear first. Follow an ID range to see the
assertions in Haskell execution order and the Rust files that run them.

| Haskell module | Original IDs | Run | Passed | Failed | Pass rate |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Spec.hs` | [1–4135](assertions.tsv#L2-L4136) | 4,135 | 3,881 | 254 | 93.9% |
| `ImageEditSpec.hs` | [5532–6194](assertions.tsv#L5533-L6195) | 663 | 460 | 203 | 69.4% |
| `FileOpsSpec.hs` | [9315–9467](assertions.tsv#L9316-L9468) | 153 | 102 | 51 | 66.7% |
| `DocxParseSpec.hs` | [10298–10412](assertions.tsv#L10299-L10413) | 115 | 66 | 49 | 57.4% |
| `DirViewSpec.hs` | [8939–9133](assertions.tsv#L8940-L9134) | 195 | 147 | 48 | 75.4% |
| `DocModelSpec.hs` | [8143–8250](assertions.tsv#L8144-L8251) | 108 | 60 | 48 | 55.6% |
| `TextShapeSpec.hs` | [8251–8327](assertions.tsv#L8252-L8328) | 77 | 45 | 32 | 58.4% |
| `ThumbSpec.hs` | [8627–8789](assertions.tsv#L8628-L8790) | 163 | 131 | 32 | 80.4% |
| `DocxViewSpec.hs` | [5006–5140](assertions.tsv#L5007-L5141) | 135 | 104 | 31 | 77.0% |
| `TermCoupleSpec.hs` | [7721–7960](assertions.tsv#L7722-L7961) | 240 | 209 | 31 | 87.1% |
| `XmlNsSpec.hs` | [8328–8400](assertions.tsv#L8329-L8401) | 73 | 48 | 25 | 65.8% |
| `SvgViewSpec.hs` | [4774–4890](assertions.tsv#L4775-L4891) | 117 | 93 | 24 | 79.5% |
| `FontSpec.hs` | [4271–4408](assertions.tsv#L4272-L4409) | 138 | 115 | 23 | 83.3% |
| `DocxMathSpec.hs` | [10247–10297](assertions.tsv#L10248-L10298) | 51 | 30 | 21 | 58.8% |
| `QuickLookSpec.hs` | [8790–8938](assertions.tsv#L8791-L8939) | 149 | 128 | 21 | 85.9% |
| `DocxDrawSpec.hs` | [10129–10191](assertions.tsv#L10130-L10192) | 63 | 43 | 20 | 68.3% |
| `PdfViewSpec.hs` | [4891–5005](assertions.tsv#L4892-L5006) | 115 | 95 | 20 | 82.6% |
| `TermActivitySpec.hs` | [6622–6795](assertions.tsv#L6623-L6796) | 174 | 154 | 20 | 88.5% |
| `DirNavSpec.hs` | [9468–9618](assertions.tsv#L9469-L9619) | 151 | 132 | 19 | 87.4% |
| `DocLayoutSpec.hs` | [9998–10128](assertions.tsv#L9999-L10129) | 131 | 113 | 18 | 86.3% |
| `FileXferSpec.hs` | [9731–9844](assertions.tsv#L9732-L9845) | 114 | 96 | 18 | 84.2% |
| `RasterSpec.hs` | [4136–4270](assertions.tsv#L4137-L4271) | 135 | 118 | 17 | 87.4% |
| `SvgSpec.hs` | [4549–4773](assertions.tsv#L4550-L4774) | 225 | 208 | 17 | 92.4% |
| `PdfImageSpec.hs` | [4409–4548](assertions.tsv#L4410-L4549) | 140 | 124 | 16 | 88.6% |
| `DirSortSpec.hs` | [9619–9730](assertions.tsv#L9620-L9731) | 112 | 97 | 15 | 86.6% |
| `PdfRenderSpec.hs` | [5301–5397](assertions.tsv#L5302-L5398) | 97 | 83 | 14 | 85.6% |
| `DocxChartSpec.hs` | [10192–10246](assertions.tsv#L10193-L10247) | 55 | 42 | 13 | 76.4% |
| `PageStripSpec.hs` | [5206–5300](assertions.tsv#L5207-L5301) | 95 | 82 | 13 | 86.3% |
| `ImageTransformSpec.hs` | [6277–6390](assertions.tsv#L6278-L6391) | 114 | 103 | 11 | 90.4% |
| `VtSpec.hs` | [7126–7385](assertions.tsv#L7127-L7386) | 260 | 249 | 11 | 95.8% |
| `GfxTransportSpec.hs` | [5398–5469](assertions.tsv#L5399-L5470) | 72 | 62 | 10 | 86.1% |
| `RenderCacheSpec.hs` | [7961–8142](assertions.tsv#L7962-L8143) | 182 | 172 | 10 | 94.5% |
| `TermPanelSpec.hs` | [6461–6621](assertions.tsv#L6462-L6622) | 161 | 151 | 10 | 93.8% |
| `TextOverlaySpec.hs` | [9845–9997](assertions.tsv#L9846-L9998) | 153 | 143 | 10 | 93.5% |
| `FolderPolishSpec.hs` | [9134–9314](assertions.tsv#L9135-L9315) | 181 | 172 | 9 | 95.0% |
| `TermStatsSpec.hs` | [7544–7720](assertions.tsv#L7545-L7721) | 177 | 169 | 8 | 95.5% |
| `ImageEncodeSpec.hs` | [5470–5531](assertions.tsv#L5471-L5532) | 62 | 55 | 7 | 88.7% |
| `PtySpec.hs` | [6796–6830](assertions.tsv#L6797-L6831) | 35 | 33 | 2 | 94.3% |
| `HintBarSpec.hs` | [6391–6460](assertions.tsv#L6392-L6461) | 70 | 69 | 1 | 98.6% |
| `PdfSelectSpec.hs` | [5141–5205](assertions.tsv#L5142-L5206) | 65 | 64 | 1 | 98.5% |
| `IconsSpec.hs` | [8401–8626](assertions.tsv#L8402-L8627) | 226 | 226 | 0 | 100.0% |
| `ImageRetouchSpec.hs` | [6195–6276](assertions.tsv#L6196-L6277) | 82 | 82 | 0 | 100.0% |
| `SixelSpec.hs` | [7059–7125](assertions.tsv#L7060-L7126) | 67 | 67 | 0 | 100.0% |
| `VtGfxSpec.hs` | [7386–7543](assertions.tsv#L7387-L7544) | 158 | 158 | 0 | 100.0% |
| `VtKeysSpec.hs` | [6831–7058](assertions.tsv#L6832-L7059) | 228 | 228 | 0 | 100.0% |
| **All 45 modules** | 1–10412 | **10,412** | **9,209** | **1,203** | **88.4%** |

Regenerate this page from a fresh Linux report in the Rust repository root.

```sh
make test-original
python3 -B tools/original_summary.py --write
```
