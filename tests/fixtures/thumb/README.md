# Thumbnail fixtures

These are byte-for-byte inputs from `test/ThumbSpec.hs` at the revision in
[reference.txt](../../../docs/parity/reference.txt). The damaged-input
tests cut or flip bytes at particular offsets. Recompressing the fixtures
changes which headers and payloads those tests cover. The JPEG XL input
already exists at `../images/JxlLossy.jxl`.

To re-create the inputs, copy `ThumbSpec.hs` to a scratch directory, change
its module declaration to `module Main where` and append the following.
Compile with the reference test flags and run in an empty directory.

```haskell
main :: IO ()
main = do
  let write n x = BS.writeFile (n) x
  mapM_ (uncurry write) [("prog420.jpg",fxProg420), ("prog444.jpg",fxProg444), ("adam7.png",fxAdam7),("a.gif",fxGif),("a.webp",fxWebp), ("dri420.jpg",fxDri420),("dri444.jpg",fxDri444),("driGray.jpg",fxDriGray),("driBlocks.jpg",fxDriBlocks)]
  forM_ [(40,24),(96,64),(160,120),(180,120),(96,80),(20,10),(256,192)] $ \(w,h) -> write ("smooth-"++show w++"x"++show h++".jpg") (smoothJpeg w h)
  forM_ [(20,12),(96,64),(120,80)] $ \(w,h) -> write ("smooth-"++show w++".png") (ok (encodePng w h (mkRgba w h (smooth w h))))
  write "green.jpg" (solidJpeg 40 30 green)
  write "boxed.jpg" (solidJpeg 40 30 (\_ y -> if y >= 2 && y < 28 then green 0 0 else (0, 0, 0)))
  write "lopsided.jpg" (solidJpeg 40 30 (\_ y -> if y >= 8 && y < 28 then green 0 0 else (0, 0, 0)))
  write "halves.jpg" (solidJpeg 40 30 (\x _ -> if x < 20 then (230, 20, 20) else (20, 20, 230)))
  write "split.jpg" (ok (encodeJpeg 64 32 90 (mkRgba 64 32 (\x _ -> if x < 32 then (230, 20, 20) else (20, 20, 230)))))
```
