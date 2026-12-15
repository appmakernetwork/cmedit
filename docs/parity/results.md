# Haskell assertions run in Rust

The Linux run covers **6,880 of 10,412 assertions (66.1%)** from CMeDit [`378ba67`](reference.txt).
Of those run, **6,456 passed (93.8%)** and **424 differed**.
The passing cases account for 62.0% of the complete suite.

Each row counts calls to the original check function, including generated cases.
A single assertion can check a long sequence of events. Pending cases have no
result. Separate Cargo, PTY, differential and rendering checks add no rows here.

The [inventory](assertions.tsv) maps IDs to Rust modules. The
[failure list](../../tests/original/known.tsv) records the reason and
observed diagnostic for each difference. See the [test notes](../../tests/original/README.md)
for adaptations, runtime requirements and how to add a case.

## Results by Haskell test module

Modules with the most pending assertions appear first.

| Module | Original | Run | Passed | Failed | Pending |
| --- | ---: | ---: | ---: | ---: | ---: |
| `ImageEditSpec.hs` | 663 | 203 | 173 | 30 | 460 |
| `SvgSpec.hs` | 225 | 0 | 0 | 0 | 225 |
| `RenderCacheSpec.hs` | 182 | 0 | 0 | 0 | 182 |
| `ThumbSpec.hs` | 163 | 0 | 0 | 0 | 163 |
| `FileOpsSpec.hs` | 153 | 0 | 0 | 0 | 153 |
| `TextOverlaySpec.hs` | 153 | 0 | 0 | 0 | 153 |
| `PdfImageSpec.hs` | 140 | 0 | 0 | 0 | 140 |
| `FontSpec.hs` | 138 | 0 | 0 | 0 | 138 |
| `DocxViewSpec.hs` | 135 | 0 | 0 | 0 | 135 |
| `RasterSpec.hs` | 135 | 0 | 0 | 0 | 135 |
| `Spec.hs` | 4,135 | 4,003 | 3,783 | 220 | 132 |
| `DocLayoutSpec.hs` | 131 | 0 | 0 | 0 | 131 |
| `SvgViewSpec.hs` | 117 | 0 | 0 | 0 | 117 |
| `DocxParseSpec.hs` | 115 | 0 | 0 | 0 | 115 |
| `PdfViewSpec.hs` | 115 | 0 | 0 | 0 | 115 |
| `DocModelSpec.hs` | 108 | 0 | 0 | 0 | 108 |
| `PdfRenderSpec.hs` | 97 | 0 | 0 | 0 | 97 |
| `PageStripSpec.hs` | 95 | 0 | 0 | 0 | 95 |
| `ImageRetouchSpec.hs` | 82 | 0 | 0 | 0 | 82 |
| `QuickLookSpec.hs` | 149 | 72 | 65 | 7 | 77 |
| `TextShapeSpec.hs` | 77 | 0 | 0 | 0 | 77 |
| `XmlNsSpec.hs` | 73 | 0 | 0 | 0 | 73 |
| `PdfSelectSpec.hs` | 65 | 0 | 0 | 0 | 65 |
| `DocxDrawSpec.hs` | 63 | 0 | 0 | 0 | 63 |
| `DocxChartSpec.hs` | 55 | 0 | 0 | 0 | 55 |
| `DocxMathSpec.hs` | 51 | 0 | 0 | 0 | 51 |
| `DirViewSpec.hs` | 195 | 146 | 112 | 34 | 49 |
| `FileXferSpec.hs` | 114 | 77 | 70 | 7 | 37 |
| `FolderPolishSpec.hs` | 181 | 155 | 148 | 7 | 26 |
| `TermCoupleSpec.hs` | 240 | 216 | 192 | 24 | 24 |
| `TermActivitySpec.hs` | 174 | 155 | 140 | 15 | 19 |
| `VtSpec.hs` | 260 | 248 | 240 | 8 | 12 |
| `DirNavSpec.hs` | 151 | 142 | 129 | 13 | 9 |
| `ImageTransformSpec.hs` | 114 | 106 | 95 | 11 | 8 |
| `DirSortSpec.hs` | 112 | 108 | 94 | 14 | 4 |
| `TermStatsSpec.hs` | 177 | 173 | 167 | 6 | 4 |
| `TermPanelSpec.hs` | 161 | 159 | 150 | 9 | 2 |
| `PtySpec.hs` | 35 | 34 | 33 | 1 | 1 |
| `GfxTransportSpec.hs` | 72 | 72 | 62 | 10 | 0 |
| `HintBarSpec.hs` | 70 | 70 | 69 | 1 | 0 |
| `IconsSpec.hs` | 226 | 226 | 226 | 0 | 0 |
| `ImageEncodeSpec.hs` | 62 | 62 | 55 | 7 | 0 |
| `SixelSpec.hs` | 67 | 67 | 67 | 0 | 0 |
| `VtGfxSpec.hs` | 158 | 158 | 158 | 0 | 0 |
| `VtKeysSpec.hs` | 228 | 228 | 228 | 0 | 0 |
| **All 45 modules** | **10,412** | **6,880** | **6,456** | **424** | **3,532** |

Regenerate this page from a fresh Linux report in the Rust repository root.

```sh
make test-original
python3 -B tools/original_summary.py --write
```
