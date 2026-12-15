# Quick Look fixtures

These are the original `QuickLookSpec.hs` loader inputs at the
[reference revision](../../../docs/parity/reference.txt). The ZIP
fixtures intentionally have zero CRC fields. Keep those bytes intact
for the numbered assertions. The companion checks use fresh copies
with their checksums filled in to reach the document readers.

To reproduce them, copy `test/QuickLookSpec.hs` to a scratch directory,
replace the module declaration with `module Main where`, and append the
following. Use the reference test flags and run in an empty directory.

```haskell
main :: IO ()
main = mapM_ (uncurry BS.writeFile)
  [ ("two.pdf", pdfOf 2), ("letter.docx", docxOf), ("book.epub", epubOf True)
  , ("nocover.epub", epubOf False), ("report.odt", odtOf), ("image.png", pngOf 64 32) ]
```
