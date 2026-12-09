{-# LANGUAGE OverloadedStrings #-}
-- | Tests for "Cmedit.Thumb" (folder-view thumbnails, plan 0047). Spec.hs
-- calls 'thumbSpec' with its own @check@. Fixtures are small (the suite
-- also runs at -O0): encoded here with "Cmedit.ImageEncode", built byte by
-- byte (BMP, Netpbm, EXIF, gzip), or Pillow/ImageMagick output inlined as
-- hex (progressive JPEG, interlaced PNG, GIF, WebP).
module ThumbSpec (thumbSpec) where

import Control.Concurrent (forkIO, getNumCapabilities, killThread, setNumCapabilities, threadDelay)
import GHC.Conc.Sync (listThreads, threadStatus, ThreadStatus(..))
import Data.Maybe (isJust, isNothing)
import Control.Exception (SomeException, evaluate, try, finally)
import Control.Monad (forM_, unless, when)
import Data.Array.Unboxed (UArray, listArray, elems)
import Data.Bits ((.&.), shiftR, xor)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import Data.Char (digitToInt, ord)
import Data.Maybe (fromMaybe)
import Data.Either (isLeft, isRight)
import Data.Word (Word8, Word32)
import System.Directory (createDirectoryIfMissing, createFileLink, getTemporaryDirectory, removeDirectoryRecursive)
import System.FilePath ((</>))
import System.Posix.Files (createNamedPipe)
import System.Posix.Process (getProcessID)
import System.Timeout (timeout)

import Cmedit.Image (Image(..), decodeImage, decodeJPEGScaled, decodeJPEGThumb, scaleRGBA)
import Cmedit.ImageEncode (crc32, encodeJpeg, encodePng)
import Cmedit.Thumb

thumbSpec :: (String -> Bool -> IO ()) -> IO ()
thumbSpec check = do
  fitTests check
  jpegTests check
  exifThumbTests check
  restartBandTests check
  pngTests check
  rasterTests check
  otherFormatTests check
  svgTests check
  hostileTests check
  fileTests check

------------------------------------------------------------------------------
-- Helpers

-- An RGBA picture from a pixel function.
mkRgba :: Int -> Int -> (Int -> Int -> (Int, Int, Int)) -> UArray Int Word8
mkRgba w h f = listArray (0, w * h * 4 - 1)
  [ c | y <- [0 .. h - 1], x <- [0 .. w - 1]
      , let (r, g, b) = f x y, c <- map fromIntegral [r, g, b, 255] ]

-- Smooth, but not flat: what a photo looks like at thumbnail scale.
smooth :: Int -> Int -> Int -> Int -> (Int, Int, Int)
smooth w h x y = ((x * 255) `div` max 1 (w - 1), (y * 255) `div` max 1 (h - 1), ((x + y) * 255) `div` max 1 (w + h - 2))

ok :: Either String a -> a
ok = either error id

hexBytes :: String -> BS.ByteString
hexBytes = BS.pack . go
  where go (a : b : r) = fromIntegral (digitToInt a * 16 + digitToInt b) : go r
        go _ = []

-- Mean absolute difference per channel between two RGBA buffers.
meanDiff :: BS.ByteString -> BS.ByteString -> Double
meanDiff a b
  | BS.length a /= BS.length b || BS.null a = 1e9
  | otherwise = fromIntegral (sum (BS.zipWith (\x y -> abs (fromIntegral x - fromIntegral y :: Int)) a b))
                / fromIntegral (BS.length a)

-- The reference: decode at full size, then the area average to the thumbnail's size.
reference :: BS.ByteString -> Thumb -> BS.ByteString
reference bs t = let im = ok (decodeImage bs) in scaleRGBA im (0, 0, imgW im, imgH im) (thW t) (thH t)

-- Whether a thumbnail is well formed and fits its box.
fits :: Int -> Int -> Thumb -> Bool
fits bw bh t = thW t >= 1 && thH t >= 1 && thW t <= bw && thH t <= bh
               && BS.length (thRGBA t) == 4 * thW t * thH t

-- Aspect kept: the thumbnail's sides are the source's scaled by one factor,
-- each rounded.
aspectOK :: Thumb -> Bool
aspectOK t =
  let k = fromIntegral (thW t) / fromIntegral (thSrcW t) :: Double
  in abs (fromIntegral (thSrcH t) * k - fromIntegral (thH t)) <= 1
     || abs (fromIntegral (thH t) / fromIntegral (thSrcH t) * fromIntegral (thSrcW t) - fromIntegral (thW t)) <= 1

pixel :: Thumb -> Int -> Int -> (Int, Int, Int, Int)
pixel t x y = let o = 4 * (y * thW t + x); at i = fromIntegral (BS.index (thRGBA t) (o + i))
              in (at 0, at 1, at 2, at 3)

-- How evaluating a result completely went.
data Outcome = Done Bool | Threw | Hung
  deriving (Eq, Show)

-- @Done True@ for a thumbnail, @Done False@ for a 'Left'.
settled :: Either String Thumb -> IO Outcome
settled r = do
  m <- timeout 10000000 (try (evaluate (forceR r)))
  pure $ case m of
    Nothing -> Hung
    Just (Left e) -> const Threw (e :: SomeException)
    Just (Right b) -> Done b
  where forceR (Left s) = length s `seq` False
        forceR (Right t) = BS.foldl' (\a w -> a + fromIntegral w) (0 :: Int) (thRGBA t) + thSrcW t + length (thFormat t) `seq` True

noThrow :: Either String Thumb -> IO Bool
noThrow r = (`elem` [Done True, Done False]) <$> settled r

------------------------------------------------------------------------------

fitTests :: (String -> Bool -> IO ()) -> IO ()
fitTests check = do
  check "thumb fit: landscape fills the width" (thumbFit 128 128 6000 4000 == (128, 85))
  check "thumb fit: portrait fills the height" (thumbFit 128 128 4000 6000 == (85, 128))
  check "thumb fit: never larger than the source" (thumbFit 128 128 40 30 == (40, 30))
  check "thumb fit: a sliver is at least one pixel" (thumbFit 64 64 10000 1 == (64, 1))
  check "thumb fit: a zero box is one pixel" (thumbFit 0 0 100 100 == (1, 1))
  check "thumb fit: the box side is clamped" (thumbFit 100000 100000 5000 5000 == (maxThumbBox, maxThumbBox))
  check "thumbnailable: picture extensions, any case"
    (all thumbnailable ["a.png", "B.JPG", "c.jpeg", "d.gif", "e.bmp", "f.webp", "g.jxl", "h.ppm", "i.pgm", "j.pbm", "k.pnm", "l.svg", "m.SVGZ"])
  check "thumbnailable: not text or documents"
    (not (any thumbnailable ["a.txt", "b.pdf", "c", "d.png.txt", "Makefile"]))

------------------------------------------------------------------------------

-- A baseline JPEG of a smooth picture.
smoothJpeg :: Int -> Int -> BS.ByteString
smoothJpeg w h = ok (encodeJpeg w h 90 (mkRgba w h (smooth w h)))

-- An APP1 Exif segment holding one orientation tag, right after SOI.
withOrientation :: Int -> BS.ByteString -> BS.ByteString
withOrientation o jpg =
  let tiff = [0x49, 0x49, 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, fromIntegral o, 0, 0, 0, 0, 0, 0, 0]
      payload = map (fromIntegral . ord) "Exif" ++ [0, 0] ++ tiff
      len = length payload + 2
  in BS.concat [BS.take 2 jpg, BS.pack ([0xFF, 0xE1, fromIntegral (len `shiftR` 8), fromIntegral len] ++ payload), BS.drop 2 jpg]

jpegTests :: (String -> Bool -> IO ()) -> IO ()
jpegTests check = do
  let big = smoothJpeg 256 192
      t = ok (thumbnailBytes 32 32 "x.jpg" big)
  check "thumb jpeg: fits the box, aspect kept" (fits 32 32 t && (thW t, thH t) == (32, 24) && aspectOK t)
  check "thumb jpeg: source size and format" ((thSrcW t, thSrcH t, thFormat t) == (256, 192, "JPEG"))
  -- Decoded at 1/8 (32x24 straight from the DC terms), yet close to the
  -- full decode box-averaged down.
  check "thumb jpeg: the 1/8 decode is close to full decode then scale" (meanDiff (thRGBA t) (reference big t) < 3)
  let t2 = ok (thumbnailBytes 100 100 "x.jpg" big)
  check "thumb jpeg: a coarser box than 1/2 allows still fits, close to the reference"
    (fits 100 100 t2 && (thW t2, thH t2) == (100, 75) && meanDiff (thRGBA t2) (reference big t2) < 3)
  let small = smoothJpeg 20 10
      t3 = ok (thumbnailBytes 128 128 "x.jpg" small)
  check "thumb jpeg: a picture smaller than the box keeps its size" ((thW t3, thH t3) == (20, 10))
  -- EXIF 6: turned a quarter clockwise. Left half red, right half blue:
  -- upright, red is on top.
  let halves = ok (encodeJpeg 64 32 90 (mkRgba 64 32 (\x _ -> if x < 32 then (230, 20, 20) else (20, 20, 230))))
      tr = ok (thumbnailBytes 32 32 "r.jpg" (withOrientation 6 halves))
      (rt, _, bt, _) = pixel tr (thW tr `div` 2) 2
      (rb, _, bb, _) = pixel tr (thW tr `div` 2) (thH tr - 3)
  check "thumb jpeg: EXIF orientation 6 is turned (portrait, source size upright)"
    ((thW tr, thH tr, thSrcW tr, thSrcH tr) == (16, 32, 32, 64))
  check "thumb jpeg: EXIF orientation 6, red on top, blue below" (rt > bt + 100 && bb > rb + 100)
  -- The thumbnail decode skips AC scans the 1/8 output cannot read; on a
  -- well-formed progressive file it is the scaled decode, byte for byte.
  forM_ [("4:2:0", fxProg420), ("4:4:4", fxProg444)] $ \(lbl, f) ->
    forM_ [1, 2, 4, 8] $ \d ->
      check ("thumb jpeg: progressive " ++ lbl ++ " at 1/" ++ show d ++ " equals decodeJPEGScaled")
        (fmap pix (decodeJPEGThumb d f) == fmap pix (decodeJPEGScaled d f))
  check "thumb jpeg: progressive thumbnail is close to the reference"
    (let tp = ok (thumbnailBytes 8 8 "p.jpg" fxProg420) in fits 8 8 tp && meanDiff (thRGBA tp) (reference fxProg420 tp) < 6)
  where pix im = (imgW im, imgH im, elems (imgPix im))

------------------------------------------------------------------------------

pngTests :: (String -> Bool -> IO ()) -> IO ()
pngTests check = do
  let png = ok (encodePng 120 80 (mkRgba 120 80 (smooth 120 80)))
      t = ok (thumbnailBytes 30 30 "a.png" png)
  check "thumb png: fits, aspect kept, close to the reference"
    (fits 30 30 t && (thW t, thH t) == (30, 20) && aspectOK t && meanDiff (thRGBA t) (reference png t) < 2)
  -- Adam7: a box the first pass (8x6 of 64x48) covers decodes only that pass.
  let ti = ok (thumbnailBytes 8 8 "i.png" fxAdam7)
  check "thumb png: interlaced, first pass only: fits, source size" (fits 8 8 ti && (thW ti, thH ti, thSrcW ti, thSrcH ti) == (8, 6, 64, 48))
  check "thumb png: interlaced first pass is the picture's every eighth pixel"
    (let full = elems (imgPix (ok (decodeImage fxAdam7)))
         got x y = [ BS.index (thRGBA ti) (4 * ((y `div` 8) * 8 + x `div` 8) + c) | c <- [0 .. 3] ]
         want x y = [ full !! (4 * (y * 64 + x) + c) | c <- [0 .. 3] ]
     in and [ got x y == want x y | x <- [0, 8 .. 56], y <- [0, 8 .. 40] ])
  let ti2 = ok (thumbnailBytes 32 32 "i.png" fxAdam7)
  check "thumb png: interlaced, a box past the first pass decodes it all"
    (fits 32 32 ti2 && (thW ti2, thH ti2) == (32, 24) && meanDiff (thRGBA ti2) (reference fxAdam7 ti2) < 1)

------------------------------------------------------------------------------

le16b, le32b :: Int -> [Word8]
le16b v = [fromIntegral v, fromIntegral (v `shiftR` 8)]
le32b v = le16b v ++ le16b (v `shiftR` 16)

-- An uncompressed BMP: 24-bit, 8-bit (a 256-grey palette) or 1-bit
-- (black and white), bottom-up unless @topDown@.
mkBmp :: Int -> Bool -> Int -> Int -> (Int -> Int -> (Int, Int, Int)) -> BS.ByteString
mkBmp bpp topDown w h f =
  let rowBytes = ((w * bpp + 31) `div` 32) * 4
      palN = if bpp <= 8 then 2 ^ bpp else 0
      pal = concat [ [v, v, v, 0] | i <- [0 .. palN - 1], let v = fromIntegral (if bpp == 1 then i * 255 else i) ]
      dataOff = 14 + 40 + 4 * palN
      row y = let px = [ f x y | x <- [0 .. w - 1] ]
                  bytes = case bpp of
                    24 -> concat [ map fromIntegral [b, g, r] | (r, g, b) <- px ]
                    8  -> [ fromIntegral ((r + g + b) `div` 3) | (r, g, b) <- px ]
                    _  -> packBits [ (r + g + b) `div` 3 >= 128 | (r, g, b) <- px ]
              in bytes ++ replicate (rowBytes - length bytes) 0
      packBits bs = case splitAt 8 bs of
        ([], _) -> []
        (b8, rest) -> fromIntegral (sum [ 2 ^ (7 - i) | (i, True) <- zip [0 :: Int ..] b8 ] :: Int) : packBits rest
      rows = concat [ row y | y <- if topDown then [0 .. h - 1] else [h - 1, h - 2 .. 0] ]
      hdr = map (fromIntegral . ord) "BM" ++ le32b (dataOff + length rows) ++ le32b 0 ++ le32b dataOff
            ++ le32b 40 ++ le32b w ++ le32b (if topDown then (2 ^ (32 :: Int)) - h else h) ++ le16b 1 ++ le16b bpp
            ++ le32b 0 ++ le32b (length rows) ++ le32b 2835 ++ le32b 2835 ++ le32b palN ++ le32b 0
  in BS.pack (hdr ++ pal ++ rows)

mkPnm :: String -> Int -> Int -> Int -> (Int -> Int -> (Int, Int, Int)) -> BS.ByteString
mkPnm kind w h maxv f =
  let hdr = BC.pack (kind ++ "\n# a comment\n" ++ show w ++ " " ++ show h ++ "\n" ++ (if kind == "P4" then "" else show maxv ++ "\n"))
      sc v = (v * maxv) `div` 255
      sample v = if maxv > 255 then [fromIntegral (sc v `shiftR` 8), fromIntegral (sc v)] else [fromIntegral (sc v)]
      body = case kind of
        "P6" -> concat [ concatMap sample [r, g, b] | y <- [0 .. h - 1], x <- [0 .. w - 1], let (r, g, b) = f x y ]
        "P5" -> concat [ sample ((r + g + b) `div` 3) | y <- [0 .. h - 1], x <- [0 .. w - 1], let (r, g, b) = f x y ]
        _    -> concat [ bitsRow y | y <- [0 .. h - 1] ]
      bitsRow y = pack8 [ let (r, g, b) = f x y in (r + g + b) `div` 3 < 128 | x <- [0 .. w - 1] ]
      pack8 bs = case splitAt 8 bs of
        ([], _) -> []
        (b8, rest) -> fromIntegral (sum [ 2 ^ (7 - i) | (i, True) <- zip [0 :: Int ..] b8 ] :: Int) : pack8 rest
  in if kind == "P3"
       then BC.pack ("P3\n" ++ show w ++ " " ++ show h ++ "\n255\n"
                     ++ unwords [ show c | y <- [0 .. h - 1], x <- [0 .. w - 1], let (r, g, b) = f x y, c <- [r, g, b] ])
       else BS.append hdr (BS.pack body)

rasterTests :: (String -> Bool -> IO ()) -> IO ()
rasterTests check = do
  let w = 150; h = 100
      f = smooth w h
      cases =
        [ ("BMP 24-bit bottom-up", mkBmp 24 False w h f, "BMP", 2.5)
        , ("BMP 24-bit top-down", mkBmp 24 True w h f, "BMP", 2.5)
        , ("BMP 8-bit palette", mkBmp 8 False w h f, "BMP", 2.5)
        , ("BMP 1-bit", mkBmp 1 False w h (\x _ -> if x < 75 then (0, 0, 0) else (255, 255, 255)), "BMP", 2)
        , ("PPM P6", mkPnm "P6" w h 255 f, "PNM", 2.5)
        , ("PPM P6 16-bit", mkPnm "P6" w h 65535 f, "PNM", 2.5)
        , ("PGM P5 maxval 100", mkPnm "P5" w h 100 f, "PNM", 3.5)
        , ("PBM P4", mkPnm "P4" w h 1 (\x _ -> if x < 75 then (0, 0, 0) else (255, 255, 255)), "PNM", 2)
        , ("PPM P3 (ASCII, decoded)", mkPnm "P3" w h 255 f, "PNM", 1) ]
  forM_ cases $ \(lbl, bs, fmt, tol) -> do
    let t = ok (thumbnailBytes 30 30 "x" bs)
    check ("thumb " ++ lbl ++ ": fits, aspect kept, format") (fits 30 30 t && (thW t, thH t) == (30, 20) && aspectOK t && thFormat t == fmt)
    check ("thumb " ++ lbl ++ ": sampled close to the reference") (meanDiff (thRGBA t) (reference bs t) < tol)
  -- No reduction: the sampler copies every pixel.
  let bmp = mkBmp 24 False 12 7 f
      t = ok (thumbnailBytes 64 64 "x.bmp" bmp)
  check "thumb BMP: smaller than the box, exactly the decoded pixels" (thRGBA t == reference bmp t)
  check "thumb BMP: truncated pixel data is refused" (isLeft (thumbnailBytes 30 30 "x" (BS.take 3000 (mkBmp 24 False w h f))))
  check "thumb PNM: truncated raster is refused" (isLeft (thumbnailBytes 30 30 "x" (BS.take 3000 (mkPnm "P6" w h 255 f))))

------------------------------------------------------------------------------

otherFormatTests :: (String -> Bool -> IO ()) -> IO ()
otherFormatTests check = do
  forM_ [("GIF", fxGif), ("WebP", fxWebp), ("JPEG XL", fxJxl)] $ \(fmt, bs) -> do
    let r = thumbnailBytes 8 8 "x" bs
    check ("thumb " ++ fmt ++ ": fits, aspect kept, close to the reference")
      (case r of
         Right t -> fits 8 8 t && aspectOK t && thFormat t == fmt && meanDiff (thRGBA t) (reference bs t) < 1
         Left _ -> False)

------------------------------------------------------------------------------

svgDoc :: BS.ByteString
svgDoc = "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100'>\
         \<rect width='100' height='100' fill='#ff0000'/><rect x='100' width='100' height='100' fill='#0000ff'/></svg>"

-- A gzip member holding @raw@ in one stored DEFLATE block.
gzipStored :: BS.ByteString -> BS.ByteString
gzipStored raw =
  let n = BS.length raw
      crc = crc32 raw
  in BS.concat [ BS.pack [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff, 1]
               , BS.pack (le16b n ++ le16b (0xFFFF - n)), raw
               , BS.pack (le32b (fromIntegral crc) ++ le32b n) ]

svgTests :: (String -> Bool -> IO ()) -> IO ()
svgTests check = do
  let t = ok (thumbnailBytes 64 64 "pic.svg" svgDoc)
  check "thumb svg: fills the box, aspect kept, its own size as source"
    ((thW t, thH t, thSrcW t, thSrcH t, thFormat t) == (64, 32, 200, 100, "SVG") && fits 64 64 t)
  check "thumb svg: red on the left, blue on the right"
    (let (r1, _, b1, a1) = pixel t 8 16; (r2, _, b2, a2) = pixel t 56 16
     in r1 > 200 && b1 < 50 && b2 > 200 && r2 < 50 && a1 == 255 && a2 == 255)
  check "thumb svg: a small box is filled too (vector)" (fmap (\x -> (thW x, thH x)) (thumbnailBytes 400 400 "p.svg" svgDoc) == Right (400, 200))
  check "thumb svg: recognised by content without the extension" (isRight (thumbnailBytes 64 64 "noext" svgDoc))
  let z = gzipStored svgDoc
  check "thumb svgz: inflated and drawn like the plain file"
    (fmap thRGBA (thumbnailBytes 64 64 "pic.svgz" z) == Right (thRGBA t))
  check "thumb: text is not a picture" (isLeft (thumbnailBytes 64 64 "a.txt" "hello world\n"))

------------------------------------------------------------------------------

------------------------------------------------------------------------------
-- EXIF thumbnails

-- An APP1 Exif segment: IFD0 with the orientation, IFD1 pointing at an
-- embedded JPEG (offsets from the TIFF header), little-endian. @patch@
-- rewrites the TIFF block before the picture is appended (hostile cases).
exifApp1 :: Int -> BS.ByteString -> ([Word8] -> [Word8]) -> BS.ByteString
exifApp1 o emb patch =
  let ifd0 = le16b 1 ++ le16b 0x0112 ++ le16b 3 ++ le32b 1 ++ le16b o ++ le16b 0
      ifd1Off = 8 + length ifd0 + 4
      dataOff = ifd1Off + 2 + 12 * 3 + 4
      ifd1 = le16b 3 ++ le16b 0x0103 ++ le16b 3 ++ le32b 1 ++ le32b 6
             ++ le16b 0x0201 ++ le16b 4 ++ le32b 1 ++ le32b dataOff
             ++ le16b 0x0202 ++ le16b 4 ++ le32b 1 ++ le32b (BS.length emb) ++ le32b 0
      tiff = patch ([0x49, 0x49, 42, 0] ++ le32b 8 ++ ifd0 ++ le32b ifd1Off ++ ifd1) ++ BS.unpack emb
      payload = map (fromIntegral . ord) "Exif" ++ [0, 0] ++ tiff
      len = length payload + 2
  in BS.pack ([0xFF, 0xE1, fromIntegral (len `shiftR` 8), fromIntegral len] ++ payload)

afterSoi :: BS.ByteString -> BS.ByteString -> BS.ByteString
afterSoi seg jpg = BS.concat [BS.take 2 jpg, seg, BS.drop 2 jpg]

solidJpeg :: Int -> Int -> (Int -> Int -> (Int, Int, Int)) -> BS.ByteString
solidJpeg w h f = ok (encodeJpeg w h 95 (mkRgba w h f))

green :: Int -> Int -> (Int, Int, Int)
green _ _ = (20, 200, 40)

isGreen :: (Int, Int, Int, Int) -> Bool
isGreen (r, g, b, _) = g > 150 && r < 80 && b < 90

-- Every pixel of a thumbnail.
pixels :: Thumb -> [(Int, Int, Int, Int)]
pixels t = [ pixel t x y | y <- [0 .. thH t - 1], x <- [0 .. thW t - 1] ]

exifThumbTests :: (String -> Bool -> IO ()) -> IO ()
exifThumbTests check = do
  -- The main picture a grey ramp, the embedded one solid green: which one
  -- a thumbnail came from shows in its colour.
  let mainP = smoothJpeg 160 120
      emb = solidJpeg 40 30 green
      cam = afterSoi (exifApp1 1 emb id) mainP
      t = ok (thumbnailBytes 40 40 "c.jpg" cam)
  check "thumb exif: the embedded picture is found" (exifThumbBytes cam == Just emb)
  check "thumb exif: used for a box it covers (green, main picture's size as source)"
    ((thW t, thH t, thSrcW t, thSrcH t) == (40, 30, 160, 120) && all isGreen (pixels t))
  let t50 = ok (thumbnailBytes 50 50 "c.jpg" cam)
  check "thumb exif: used enlarged by up to 1.25" ((thW t50, thH t50) == (50, 38) && all isGreen (pixels t50))
  let t64 = ok (thumbnailBytes 64 64 "c.jpg" cam)
  check "thumb exif: a larger box decodes the main picture"
    ((thW t64, thH t64) == (64, 48) && not (all isGreen (pixels t64)) && meanDiff (thRGBA t64) (reference mainP t64) < 3)
  -- 3:2 main picture, 4:3 embedded with no bars: refused.
  let wide = afterSoi (exifApp1 1 emb id) (smoothJpeg 180 120)
      tw = ok (thumbnailBytes 40 40 "w.jpg" wide)
  check "thumb exif: a thumbnail of the wrong shape is not used" (not (all isGreen (pixels tw)) && (thW tw, thH tw) == (40, 27))
  -- The same with black bars above and below the picture area: cropped.
  let boxed = solidJpeg 40 30 (\_ y -> if y >= 2 && y < 28 then green 0 0 else (0, 0, 0))
      tb = ok (thumbnailBytes 40 40 "b.jpg" (afterSoi (exifApp1 1 boxed id) (smoothJpeg 180 120)))
  check "thumb exif: letterbox bars are cropped" ((thW tb, thH tb) == (40, 27) && all isGreen (pixels tb))
  let lopsided = solidJpeg 40 30 (\_ y -> if y >= 8 && y < 28 then green 0 0 else (0, 0, 0))
      tl = ok (thumbnailBytes 40 40 "b.jpg" (afterSoi (exifApp1 1 lopsided id) (smoothJpeg 180 120)))
  check "thumb exif: bars of the wrong size are not trusted" (not (all isGreen (pixels tl)))
  -- Orientation 6 applies to the embedded picture: left red, right blue,
  -- turned a quarter clockwise, red is on top.
  let halves = solidJpeg 40 30 (\x _ -> if x < 20 then (230, 20, 20) else (20, 20, 230))
      tr = ok (thumbnailBytes 40 40 "r.jpg" (afterSoi (exifApp1 6 halves id) (smoothJpeg 160 120)))
      (r1, _, b1, _) = pixel tr (thW tr `div` 2) 3
      (r2, _, b2, _) = pixel tr (thW tr `div` 2) (thH tr - 4)
  check "thumb exif: turned by the main picture's orientation"
    ((thW tr, thH tr, thSrcW tr, thSrcH tr) == (30, 40, 120, 160) && r1 > b1 + 100 && b2 > r2 + 100)
  -- Hostile directories: each falls back to the main picture, never throws.
  let setAt i v xs = take i xs ++ v ++ drop (i + length v) xs
      hostile =
        [ ("offset past the segment", setAt 48 (le32b 60000))
        , ("length past the segment", setAt 60 (le32b 60000))
        , ("IFD1 offset past the end", setAt 22 (le32b 9999))
        , ("IFD1 pointing into IFD0", setAt 22 (le32b 8))
        , ("an IFD claiming 65535 entries", setAt 26 (le16b 0xFFFF))
        , ("offset into the header", setAt 48 (le32b 0))
        , ("compression not JPEG", setAt 36 (le32b 1))
        , ("offset given twice", setAt 52 (le16b 0x0201))
        , ("bad byte order", setAt 0 [0x49, 0x4D])
        , ("not TIFF", setAt 2 [43, 0]) ]
  forM_ hostile $ \(lbl, patch) -> do
    let f = afterSoi (exifApp1 1 emb patch) mainP
        r = thumbnailBytes 40 40 "h.jpg" f
    settledOK <- noThrow r
    check ("thumb exif hostile, " ++ lbl ++ ": main picture instead")
      (settledOK && isNothing (exifThumbBytes f) && either (const False) (not . all isGreen . pixels) r)
  check "thumb exif hostile: an embedded picture that is not a JPEG"
    (isNothing (exifThumbBytes (afterSoi (exifApp1 1 (BS.replicate 200 7) id) mainP)))
  -- An embedded frame header declaring 20000x20000 is not decoded.
  let hugeEmb = BS.concat [BS.take 2 emb, BS.pack [0xFF, 0xC0, 0, 11, 8, 0x4E, 0x20, 0x4E, 0x20, 1, 1, 0x11, 0], BS.drop 2 emb]
  hugeOk <- timeout 2000000 (evaluate (either (const False) (not . all isGreen . pixels) (thumbnailBytes 40 40 "x.jpg" (afterSoi (exifApp1 1 hugeEmb id) mainP))))
  check "thumb exif hostile: an embedded picture declaring 20000x20000 is skipped at once" (hugeOk == Just True)
  let brokenEmb = afterSoi (exifApp1 1 (BS.take 300 emb) id) mainP
  okB <- noThrow (thumbnailBytes 40 40 "x.jpg" brokenEmb)
  check "thumb exif hostile: a truncated embedded picture settles" okB

------------------------------------------------------------------------------
-- Restart-interval bands

restartBandTests :: (String -> Bool -> IO ()) -> IO ()
restartBandTests check = do
  caps <- getNumCapabilities
  flip finally (setNumCapabilities caps) $ do
    setNumCapabilities 4
    let same a b = fmap pix a == fmap pix b
        pix im = (imgW im, imgH im, elems (imgPix im))
    forM_ [("4:2:0", fxDri420), ("4:4:4, two rows an interval", fxDri444), ("grey", fxDriGray), ("three-block intervals", fxDriBlocks)] $ \(lbl, f) -> do
      check ("thumb bands " ++ lbl ++ ": split") (isJust (jpegBandsDCWith 0 f))
      -- Every orientation on one fixture, the quarter turns on the rest.
      forM_ (if lbl == "4:2:0" then [1 .. 8] else [1, 6, 8]) $ \o -> do
        let g = if o == 1 then f else withOrientation o f
        check ("thumb bands " ++ lbl ++ ", orientation " ++ show o ++ ": the whole 1/8 decode, byte for byte")
          (maybe False (\r -> same r (decodeJPEGThumb 8 g)) (jpegBandsDCWith 0 g))
    check "thumb bands: no restart markers, not split" (isNothing (jpegBandsDCWith 0 (smoothJpeg 96 80)))
    check "thumb bands: progressive, not split" (isNothing (jpegBandsDCWith 0 fxProg420))
    check "thumb bands: small pictures are not split by default" (isNothing (jpegBandsDCWith (2 * 1000 * 1000) fxDri420))
    -- Damage: a missing restart marker or a cut file is not split, or
    -- settles; never an exception.
    let n = BS.length fxDri420
        variants = [ BS.take k fxDri420 | k <- [0, max 1 (n `div` 60) .. n - 1] ]
                   ++ [ BS.concat [BS.take i fxDri420, BS.singleton (BS.index fxDri420 i `xor` 0x10), BS.drop (i + 1) fxDri420]
                      | i <- [0, max 1 (n `div` 60) .. n - 1] ]
    rs <- mapM (\v -> try (evaluate (maybe (0 :: Int) (either length (BS.length . BS.pack . elems . imgPix)) (jpegBandsDCWith 0 v)))) variants
    check "thumb bands: cut and flipped files settle without an exception"
      (all (either (\e -> const False (e :: SomeException)) (const True)) rs)
    -- A decode killed while its bands run leaves no thread behind, and a
    -- thunk killed mid-decode and forced again gives the right picture.
    let liveThreads = do
          ts <- listThreads
          sts <- mapM threadStatus ts
          pure [ t | (t, st) <- zip ts sts, st /= ThreadFinished, st /= ThreadDied ]
    before <- liveThreads
    forM_ [0, 100, 300, 1000, 3000] $ \d -> do
      shared <- evaluate (jpegDC8 fxDri444)
      tid <- forkIO (mapM_ (\k -> evaluate (either length (BS.length . BS.pack . elems . imgPix) (fromMaybe (Left "") (jpegBandsDCWith (k - k) fxDri420)))) [1 .. 200 :: Int]
                     >> () <$ evaluate (either length (const 0) shared))
      threadDelay d
      killThread tid
      let waitDone = do st <- threadStatus tid
                        unless (st == ThreadFinished || st == ThreadDied) (threadDelay 100 >> waitDone)
      waitDone
      check ("thumb bands: killed after " ++ show d ++ " us, forced again: the whole decode")
        (same shared (decodeJPEGThumb 8 fxDri444))
    threadDelay 20000
    after <- liveThreads
    check "thumb bands: no thread outlives a killed decode" (null [ t | t <- after, t `notElem` before ])

-- Truncations and bit flips of every fixture: no
-- exception and no hang, whatever the answer.
hostileTests :: (String -> Bool -> IO ()) -> IO ()
hostileTests check = do
  let fixtures =
        [ ("jpeg", "x.jpg", smoothJpeg 40 24), ("progressive jpeg", "p.jpg", fxProg420)
        , ("png", "x.png", ok (encodePng 20 12 (mkRgba 20 12 (smooth 20 12)))), ("interlaced png", "i.png", fxAdam7)
        , ("gif", "g.gif", fxGif), ("webp", "w.webp", fxWebp), ("jxl", "j.jxl", fxJxl)
        , ("bmp", "b.bmp", mkBmp 24 False 20 12 (smooth 20 12)), ("bmp 8", "b.bmp", mkBmp 8 True 20 12 (smooth 20 12))
        , ("ppm", "p.ppm", mkPnm "P6" 20 12 255 (smooth 20 12)), ("pbm", "p.pbm", mkPnm "P4" 20 12 1 (smooth 20 12))
        , ("svg", "s.svg", svgDoc), ("svgz", "s.svgz", gzipStored svgDoc) ]
  forM_ fixtures $ \(lbl, path, bs) -> do
    let n = BS.length bs
        -- GIF, WebP and JPEG XL go straight to decodeImage, whose own
        -- sweeps are in Spec.hs (and slow at -O0): a few cuts only. The
        -- others get every cut in the headers, then a spread.
        light = lbl `elem` ["gif", "webp", "jxl"]
        (headCuts, spread, flipStep)
          | light = (24, 6, 8)
          | otherwise = (80, 48, 40)
        cuts = [ BS.take k bs | k <- [0 .. min headCuts n - 1] ++ [headCuts, headCuts + max 1 (n `div` spread) .. n - 1] ]
        flips = [ BS.concat [BS.take i bs, BS.singleton (BS.index bs i `xor` m), BS.drop (i + 1) bs]
                | i <- [0, max 1 (n `div` flipStep) .. n - 1], m <- [0x01, 0xFF] ]
    rs <- mapM (noThrow . thumbnailBytes 16 16 path) (cuts ++ flips)
    check ("thumb hostile " ++ lbl ++ ": every truncation and bit flip settles without an exception") (and rs)
    rs0 <- mapM (\k -> (== Done False) <$> settled (thumbnailBytes 16 16 path (BS.take k bs))) [0 .. min 3 n]
    check ("thumb hostile " ++ lbl ++ ": the first bytes alone are a Left") (and rs0)
  check "thumb hostile: garbage is a Left" (isLeft (thumbnailBytes 16 16 "x.png" (BS.replicate 5000 0x5a)))
  -- A header claiming a huge picture is refused before any work.
  let hugeBmp = BS.pack (map (fromIntegral . ord) "BM" ++ le32b 0 ++ le32b 0 ++ le32b 54 ++ le32b 40 ++ le32b 100000 ++ le32b 100000 ++ le16b 1 ++ le16b 24 ++ replicate 24 0)
  check "thumb hostile: a BMP declaring 100000x100000 is a Left" (isLeft (thumbnailBytes 16 16 "x.bmp" hugeBmp))
  check "thumb hostile: a PNM declaring 100000x100000 is a Left" (isLeft (thumbnailBytes 16 16 "x.ppm" "P6\n100000 100000\n255\n"))

------------------------------------------------------------------------------

fileTests :: (String -> Bool -> IO ()) -> IO ()
fileTests check = do
  tmp <- getTemporaryDirectory
  pid <- getProcessID
  let dir = tmp </> ("cmedit-thumb-test-" ++ show pid)
  createDirectoryIfMissing True dir
  flip finally (removeDirectoryRecursive dir) $ do
    let files =
          [ ("a.jpg", smoothJpeg 96 64), ("p.jpg", fxProg420)
          , ("a.png", ok (encodePng 96 64 (mkRgba 96 64 (smooth 96 64)))), ("i.png", fxAdam7)
          , ("a.bmp", mkBmp 24 False 96 64 (smooth 96 64)), ("a.ppm", mkPnm "P6" 96 64 255 (smooth 96 64))
          , ("a.pgm", mkPnm "P5" 96 64 65535 (smooth 96 64)), ("a.pbm", mkPnm "P4" 96 64 1 (smooth 96 64))
          , ("a.gif", fxGif), ("a.webp", fxWebp), ("a.jxl", fxJxl), ("a.svg", svgDoc), ("a.svgz", gzipStored svgDoc) ]
    forM_ files $ \(name, bs) -> do
      BS.writeFile (dir </> name) bs
      r <- thumbnailFile 24 24 (dir </> name)
      let want = thumbnailBytes 24 24 name bs
      check ("thumb file " ++ name ++ ": the same thumbnail as from the bytes")
        (fmap (\t -> (thW t, thH t, thRGBA t, thSrcW t, thSrcH t, thFormat t)) r
           == fmap (\t -> (thW t, thH t, thRGBA t, thSrcW t, thSrcH t, thFormat t)) want && isRight r)
    -- A camera file: its EXIF thumbnail is all that is read. Here the
    -- main picture's data is replaced with junk past the first bytes (so a
    -- decode of it would not be green), and the file is large enough that
    -- the reader stops after its headers. Then the same with 120 KB of
    -- comments ahead of the frame header (the second, longer header read).
    let emb = solidJpeg 40 30 green
        cam = afterSoi (exifApp1 1 emb id) (smoothJpeg 160 120)
        junked = BS.concat [BS.take (BS.length cam - 2000) cam, BS.replicate 300000 0x5a]
        com = BS.concat [BS.pack [0xFF, 0xFE, 0xEA, 0x60], BS.replicate 0xEA5E 0x20]
        late = BS.concat [BS.take (2 + BS.length (exifApp1 1 emb id)) junked, com, com, BS.drop (2 + BS.length (exifApp1 1 emb id)) junked]
    forM_ [("camera.jpg", junked), ("late.jpg", late)] $ \(name, bs) -> do
      BS.writeFile (dir </> name) bs
      r <- thumbnailFile 40 40 (dir </> name)
      check ("thumb file " ++ name ++ ": the EXIF thumbnail, from the headers alone")
        (either (const False) (\t -> (thW t, thH t, thSrcW t) == (40, 30, 160) && all isGreen (pixels t)) r)
    -- A file whose header promises more than it holds: sampled rows read
    -- from the file are refused like the bytes.
    BS.writeFile (dir </> "short.bmp") (BS.take 2000 (mkBmp 24 False 96 64 (smooth 96 64)))
    r1 <- thumbnailFile 24 24 (dir </> "short.bmp")
    check "thumb file: a truncated BMP is a Left" (isLeft r1)
    BS.writeFile (dir </> "cut.png") (BS.take 300 (ok (encodePng 96 64 (mkRgba 96 64 (smooth 96 64)))))
    r1b <- thumbnailFile 24 24 (dir </> "cut.png")
    ok1b <- noThrow r1b
    check "thumb file: a truncated PNG settles" ok1b
    r2 <- thumbnailFile 24 24 dir
    check "thumb file: a directory is a Left" (isLeft r2)
    r3 <- thumbnailFile 24 24 (dir </> "missing.png")
    check "thumb file: a missing file is a Left" (isLeft r3)
    createFileLink (dir </> "a.png") (dir </> "link.png")
    r4 <- thumbnailFile 24 24 (dir </> "link.png")
    check "thumb file: a symbolic link to a picture is followed" (isRight r4)
    createFileLink dir (dir </> "dirlink")
    r5 <- thumbnailFile 24 24 (dir </> "dirlink")
    check "thumb file: a symbolic link to a directory is a Left" (isLeft r5)
    -- A FIFO with no writer: opening it to read would block forever.
    createNamedPipe (dir </> "fifo.png") 0o600
    r6 <- timeout 3000000 (thumbnailFile 24 24 (dir </> "fifo.png"))
    check "thumb file: a FIFO is a Left, without blocking" (maybe False isLeft r6)
    r7 <- timeout 3000000 (thumbnailFile 24 24 "/dev/zero")
    check "thumb file: a device is a Left, without reading it" (maybe False isLeft r7)
    BS.writeFile (dir </> "text.png") "not a picture at all"
    r8 <- thumbnailFile 24 24 (dir </> "text.png")
    check "thumb file: a misnamed text file is a Left" (isLeft r8)

------------------------------------------------------------------------------
-- Fixtures: Pillow 11.1 (JPEG, GIF, WebP) and ImageMagick (interlaced PNG)
-- encodings of one 64x48 test pattern; the JPEG XL one is Spec.hs's
-- mkJxlLossy (16x16 VarDCT, libjxl).

fxProg420 :: BS.ByteString
fxProg420 = hexBytes $ concat
  [ "ffd8ffe000104a46494600010100000100010000ffdb00430005030404040305040404050505"
  , "06070c08070707070f0b0b090c110f1212110f111113161c1713141a1511111821181a1d1d1f"
  , "1f1f13172224221e241c1e1f1effdb0043010505050706070e08080e1e1411141e1e1e1e1e1e"
  , "1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e"
  , "1e1e1e1e1e1effc20011080030004003012200021101031101ffc40017000101010100000000"
  , "000000000000000004030607ffc4001801000301010000000000000000000000000405060703"
  , "ffda000c03010002100310000001e4cd5dcce446aec536239762db91acb14db1ed5de7b1e1b9"
  , "7629b11cbb16dc855ba168b3ed5de8f121b97629b90ab742d092cbb00eff00ffc40016100101"
  , "0100000000000000000000000000020022ffda00080101000105022222222222222222222222"
  , "22222222222222222222222222222222222222225a88888888888896a2222222222225a8888b"
  , "ffc400191100030101010000000000000000000000000304110102ffda0008010301013f014d"
  , "1a268d134689a344d1a268d13469337be7a268d13469337be7a4efe7399c3fffc4001f110000"
  , "0602030100000000000000000000000102031123043105122291ffda0008010201013f014541"
  , "1504541150454115045433f936f39beebf269d16e67e44404541150cfe4dbce6fbafc9a745b9"
  , "9f91101fcb71d70dd74e4cc7ffc4001910000203010000000000000000000000000111102031"
  , "40ffda0008010100063f02ef432e865d0c9fffc4001710010101010000000000000000000000"
  , "00006121f1ffda0008010100013f218a28a28a28a28a28a28a28a28a28a28a28a28a28a28a28"
  , "b6e94514514516dd28a28a28a2dba5145fffda000c0301000200030000001061f91366f80a66"
  , "efeeffc40017110101010100000000000000000000000000511101ffda0008010301013f10b9"
  , "72e5cb972e66b9ddd5cb99ae7775c00fffc4001f110001050100030101000000000000000001"
  , "00113171812151a1c191f1ffda0008010201013f102bbe422bbfc4577c84577c84577c84577c"
  , "84577c842ba507e8487b3e5812bbe422bbfc42ba507e8487b3e581fca80000800779dfe92bff"
  , "c4001910010101010101000000000000000000000031011171f0ffda0008010100013f109932"
  , "64c993264c993264c993264c993264c993264c993264c9932677cbdcc6fcf13264c9932677cb"
  , "dcc6fcf13264c9932677cbdcc6fcf13267ffd9"
  ]

fxProg444 :: BS.ByteString
fxProg444 = hexBytes $ concat
  [ "ffd8ffe000104a46494600010100000100010000ffdb00430005030404040305040404050505"
  , "06070c08070707070f0b0b090c110f1212110f111113161c1713141a1511111821181a1d1d1f"
  , "1f1f13172224221e241c1e1f1effdb0043010505050706070e08080e1e1411141e1e1e1e1e1e"
  , "1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e"
  , "1e1e1e1e1e1effc20011080030004003011100021101031101ffc40018000101010101000000"
  , "00000000000000000403060507ffc40018010101010101000000000000000000000004050702"
  , "06ffda000c03010002100310000001f26eb96d54dc8e6d5458ae7554d88e6d6463fcce457235"
  , "b5536239d5936235d55362bb1fe67216d54d88e755458ae7554d88e2e5d678da0e237235b553"
  , "6239d5936234b975a757467efe2cdaa9b11ceaa8b15c5cbad3ab22c3771b41c46e4736aa2c47"
  , "172eb2eae9b0dd623bffc400161001010100000000000000000000000000020022ffda000801"
  , "0100010502222222222222222222222222222222222222222222222222222222222222225a88"
  , "888888888896a2222222222225a8888bffc40019110003000300000000000000000000000000"
  , "0203012122ffda0008010301013f014a0941282504a0941282504a0941282504a0941282504a"
  , "0941282504a0941282504a0941282504a094128439de44a0941282504a09421cef22504a0941"
  , "282504a10e779128250fffc4001f110101000103050100000000000000000001000503041333"
  , "51b1e1f032ffda0008010201013f012222222222222222222222222222222cce6dde3c5a5d3f"
  , "3ebb1f044444599cdbbc78b4ba7e7d763e088888b339b778f1697e3cfaec7c117fffc4001910"
  , "00020301000000000000000000000000011110203140ffda0008010100063f02ef432e865d0c"
  , "9fffc400171001010101000000000000000000000000006121f1ffda0008010100013f218a28"
  , "a28a28a28a28a28a28a28a28a28a28a28a28a28a28b6e94514514516dd28a28a28a2dba5145f"
  , "ffda000c03010002000300000010317a9587e1d8333a9287e0e1333b3383ff00a6ffc4001a11"
  , "000105010000000000000000000000002010214071b141ffda0008010301013f109eaaaaaaaa"
  , "aaaaaaadc61aaab5d30d556e157fffc4001e1101010000060300000000000000000000010011"
  , "21314171f01051c1ffda0008010201013f10739ce739ce739ce739ce739ce739ce739cfc5ce6"
  , "ee81e166ef46ae7811ce739ce6ee81e166ef46ae7811ce739ce6ee85e166efa1f473c08e77ff"
  , "c4001910010101010101000000000000000000000031011171f0ffda0008010100013f109932"
  , "64c993264c993264c993264c993264c993264c993264c9932677cbdcc6fcf13264c9932677cb"
  , "dcc6fcf13264c9932677cbdcc6fcf13267ffd9"
  ]

fxAdam7 :: BS.ByteString
fxAdam7 = hexBytes $ concat
  [ "89504e470d0a1a0a0000000d4948445200000040000000300802000001592edbde0000002063"
  , "48524d00007a26000080840000fa00000080e8000075300000ea6000003a98000017709cba51"
  , "3c00000006624b474400ff00ff00ffa0bda7930000016a4944415468deed95418e83300c455f"
  , "041355280b161ca0cb4a2375d50370ff2b5462c50138c02c661115312894d031c5a14816b23e"
  , "3fb1ff77020638539fe946cf9c4b0d1d8c9f3997008ae80a53e2147645e54a5cc9adc495b4b3"
  , "b9dfc9410b3f309ffb9ea2a83e5f54a1f30b622a74e0a0eedd88a27adc9cb00b5daa1c2c889c"
  , "eaf668c3c17cfe4a85d8bd7d7e68584583a1b027fab80ef24604f71dd947c8e7dea3fe4533c8"
  , "65f0772868c5bb1ee2a9cea07d8f02273b83f03ee20adc08ffe70ce6d58b28704f3826275bf9"
  , "5b54d84165f9d84581ebc46991c17761d1ea05e47d1fe2bbb0e8b807db5b74dc83ed2d3aeec1"
  , "f616ad5bc0f095e504e37b02bf2be31716b250a4811f02b6c6fd7728b8e03e81ebe2ef6102ba"
  , "1afa44014d12677d8abf8709e86ae81305a471d6a19912a0cbd168dca62be00f212d0181570a"
  , "ff03cbfad13f01fb9caf59808de1eb1460e3f91bfe0764ee9e9e09d8d7f6d12020eaaceb14b0"
  , "e0ac4fe1bfdbdd08d73b522ecb0000002574455874646174653a63726561746500323032362d"
  , "31322d30395431303a31313a32312b30303a3030e5d4565a0000002574455874646174653a6d"
  , "6f6469667900323032362d31322d30395431303a31313a32312b30303a30309489eee6000000"
  , "2874455874646174653a74696d657374616d7000323032362d31322d30395431303a31313a32"
  , "312b30303a3030c39ccf390000000049454e44ae426082"
  ]

fxGif :: BS.ByteString
fxGif = hexBytes $ concat
  [ "47494638376140003000840000dcdc3cdcbc399adc3edc9b45dc7d619a9bb59a7dd35adcdc5a"
  , "bcc81cdcae1cbc995a9bb55a7da31c9b861c7d75dc41df9a5fc19a41afdc26d0dc0ac09a269e"
  , "9a0a8e5a5f915a417f1c5f611c41515a266e5a0a5e1c26401c0a2e0000000000002c00000000"
  , "400030004008ff003b081c4890e0860d020f2a5c78b082c3860e234a74386102c58a183366e4"
  , "c0b1a3c78f1c34881c49b2a4060a2853aa5c494182cb9730634ac840b3264d0c38715ed88961"
  , "a7cf9d1682068d40d402d1a34421285dfae00184a6509b0e984a7500010758b36addea8081d7"
  , "af60c3323040b6acd9b306aa568d2a754083b770e32a98bba06e83ba78f122d8cbd74081bf80"
  , "ff0a0840b87000b484d5529d3b3781e3048c232be07ba07265be981108d8cc7973e0bf86438b"
  , "2e5c70e047851d181e2c1971c344872b3156d05851a64b9bb87367f8c9bbf705a4c08347604b"
  , "9c6dcee318b60ac520b479d8a516964a476bc0e953b68aa73a880b97ebdbbc79c52eff2840bd"
  , "7cdaec6dab727f2b79f25e05e01764cefc593067c364478f7eccbf3f7fcb00060860679d5546"
  , "20000826a8e0820896561047a8a5a6da6a1ab4f69a4428c9361b6d18c1e460071f8dc4c18425"
  , "a554e16b2bbd440187b649c0516e2071908106be99442305c2b184a34bc4d9f6806e40eee6db"
  , "90c215395c7148e6861c4ecbf1d69c50d001279d744d5d875d764be2c455500e3c19d4734a31"
  , "30a552e69175a5625ca59995586c7e55265ad90d10957aebd5f95d7c788ef7e6597106909d9d"
  , "92e1055f7cf3ed559f7da299259a62ed49e6185fee158a40807c7d46a07e9812e69f638df527"
  , "e0659f12c8d9809b3168aa829ba69ac0a7ac1e20eaaba59eff7aea87054538e142adb9766144"
  , "1a72c8e187a71d242143ac3d74616c156da8518bc0063ba26ac55670e244c84eb0226dcc3e08"
  , "92880bd978818918b214818acbfaf8004834c51812493ed978924a47e9d8524c4db508a44736"
  , "0d39126f45a6041c922fb115a46e4312696470482669534e40fed49cc1492d5564c2c501b964"
  , "503df5f66494c18d59657171de9465725d62cc9c974289a99451634e579d53206399a57218a3"
  , "0c2604d18d599e52c4c53932575e95fc645865a93ce59e7366a7a69a6db6b9a759719eb95577"
  , "6982159e58e43d4d56d4e94d652756ebe5e91578596b1de7796ad969679e7896fd749f865105"
  , "686478dd4568a18716b059a28a2662f6679dedbd87a7a479df875f7e997a0d57a373410a9fa4"
  , "941d60a8a586136640a6a131de1fa485b28ad90180898af97e9b3aea98e79f1bf8aa65821176"
  , "6a6809aaba69aba1aeae7aacb23228bb7fb40b08abab07e6aefbeefff54e2aacc10baf604000"
  , "3b"
  ]

fxWebp :: BS.ByteString
fxWebp = hexBytes $ concat
  [ "524946465801000057454250565038204c010000b00a009d012a400030003e6d3697492422a2"
  , "3522a972a00d896a018403f806d2cfc01fc965ffe74e21e8fc525bc1cb92a1aff5bbac033002"
  , "836a04023a507ac7e62335abeaa580a0e37fe6d71b1499a4cd8bd3edb6a5513fdca73e7d3bd0"
  , "00fef46ef9b0be53d8d52f65a52df950ffe4a80977b8a7ef9ee6ad1db67962f47cbbe9b7efda"
  , "654486cb368e7c3099bf8ccf9f2ce90e0789ccdeaf282ac4de061b975b488468ec941302bdc3"
  , "b20ed13be456861dc305b5d38976a9e0e21518e83ccea9ff3b004d6026b6411bc10209695c59"
  , "a8fffa01f2bdff87c841df681ea4513f33429f46b6affc6a527fb83e0a75cc940ae15f3c8107"
  , "3b815ee1d8a2b7f39fe2e9b5bb3c97c82b0f5b09c832b1616c726cda08a03ea9326428dc8ffe"
  , "807caf7fe1f2106d1a0ea6ea400a07a728e06ae3f91cbcd373d17e3c7decf066a5c3c4484afc"
  , "ca1fc30d4b1be7e00000"
  ]

fxJxl :: BS.ByteString
fxJxl = BS.pack
  [ 255,10,67,6,0,19,136,2,0,112,1,181,159,32,0,0,21,42
  , 163,140,27,188,156,235,249,242,67,135,197,180,141,235,12,109,181,109
  , 97,9,99,179,189,48,72,72,56,130,109,147,14,222,155,199,36,178
  , 120,89,202,228,222,222,199,218,201,145,158,33,139,1,160,146,68,42
  , 162,77,118,190,110,81,1,48,168,195,167,223,231,123,222,93,221,207
  , 66,58,96,10,40,128,212,181,37,93,81,173,51
  ]

-- Pillow 11.1, 96x80 (6x5 MCUs at 4:2:0), restart markers
-- (restart_marker_rows / restart_marker_blocks).
fxDri420 :: BS.ByteString
fxDri420 = hexBytes $ concat
  [ "ffd8ffe000104a46494600010100000100010000ffdb00430005030404040305040404050505"
  , "06070c08070707070f0b0b090c110f1212110f111113161c1713141a1511111821181a1d1d1f"
  , "1f1f13172224221e241c1e1f1effdb0043010505050706070e08080e1e1411141e1e1e1e1e1e"
  , "1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e"
  , "1e1e1e1e1e1effc00011080050006003012200021101031101ffc4001f000001050101010101"
  , "0100000000000000000102030405060708090a0bffc400b51000020103030204030505040400"
  , "00017d01020300041105122131410613516107227114328191a1082342b1c11552d1f0243362"
  , "7282090a161718191a25262728292a3435363738393a434445464748494a535455565758595a"
  , "636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6"
  , "a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7"
  , "e8e9eaf1f2f3f4f5f6f7f8f9faffc4001f010003010101010101010101000000000000010203"
  , "0405060708090a0bffc400b51100020102040403040705040400010277000102031104052131"
  , "061241510761711322328108144291a1b1c109233352f0156272d10a162434e125f11718191a"
  , "262728292a35363738393a434445464748494a535455565758595a636465666768696a737475"
  , "767778797a82838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7"
  , "b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae2e3e4e5e6e7e8e9eaf2f3f4f5f6f7f8f9"
  , "faffdd00040006ffda000c03010002110311003f00f9061b7f6ad78adbdaae416fed4e86dbda"
  , "bb39fea1fdee6f96df7f7270b8ae629c36ded5af0dafb55e82d7da9f05afb53f65f51fef737c"
  , "b6fbfb9f4985c5f319f0da7b56bc369ed5a505a7b53e0b4f6a7f52fa874e6e6f96df7f73e930"
  , "b8de63321b3f6ad786cfdab560b3f6a7c167ed4ffb27ea3d39b9be5b7dfdcfa5c2e3b9ba9910"
  , "d97fb35af0d8fb56cc165ed4e86c7da8fec1fa874e6e6f96df7f73e930b8fe6ea70fe3cb1ff8"
  , "a42f7e5ff9e7ff00a316bcea1b0ff66bde3c7763ff001485ef1ff3cfff00462d7934161fecd7"
  , "d6645c33f51c3bd39b99fa6c97af73f23f12f31e6ce296bff2ed7fe9533fffd0f9c20b7f6ada"
  , "82dbdaac5bdbfb54d6f6dd38a7869fd47fbdcdf2dbefee7cde1b15cc5682dbdab6a0b5f6ab96"
  , "f6ded535bdafb57bb87a5f50fef737cb6fbfb9efe1b17cc5282d3dab6e0b4f6abd6f69ed535b"
  , "da7b57bd86c17d47a73737cb6fbfb9f4186c6f319f059fb56b886284032baa719193d7fc6abb"
  , "dd4d2fcb02f949ebfc47fc3fcf35b6c6dedb891b2dfdd5e4ff00f5ab832dcef2de4af2a15128"
  , "c397df92b46eefb2ba6f6f2f2b9f4d87ad3bc6e5482cbdaa35b9ba7e1152319e303271e9cd4b"
  , "6f65d38ab31dabc8c1a46673d32c735f0b9b713e32ad38c70aa54af7bf2cb7dbad9356f2defd"
  , "2c7d7606a453f79dccaf881259c7e10bf1bf791e5f08339fde2f7e95e370587fb35ee9e39b1f"
  , "f8a42f78ff009e7ffa316bca6dec3fd9afa85531799528bc442364e5649356bf2eedb777b765"
  , "a6c7e49e23e2a30cde9d9ffcbb8ffe9533ffd1f1eb6b7e9c56f5b5b7b54b6b6fd38ab36b6dd3"
  , "8ae4cba7f50b7dae6f96df7f73f38c3e2b9886dad7a715bd6d6bd38ab16b6dd38ab36b6bd38a"
  , "fbbcba97d46df6b9be5b7dfdcf6f0f8be62b5b5a74e2a979525c4c6597927f203d055c11c971"
  , "29965e49fc80f415a170cf77200015894fcabfd4fbd7e6d9e71061f33c3b8c5b8a8bf763ff00"
  , "3f3cdf48f2aff17c5eacfb0c055706bfab11cd72ee4c76c0a2f4dfdcfd3d2ad5b59f4e2af5ad"
  , "9f4e2ad5ad9f4e2ba2bd5c6e2abfb6c5cb9dcb65b28f925aff009bb6adb3e8f078a8c55a3a19"
  , "f6d65d38adeb6b1e9c55bf2e1b640d29c67a00324d5c4b78a08fcc94855ce335ee6032fc365c"
  , "e7194d37149cb54b95746fb5f5dedb1f4187c6ca76391f1c58ff00c5217bf2ff00cf3ffd18b5"
  , "e48b733b8c4512c431d7ef1af5ff001c58ff00c5217bf2ff00cf3ffd18b5e5d059b3b6e72598"
  , "f527935e5e5fc458d9e094309174af277b34efa2ebca9ab796f7f247e5be24d58ff6cd27277f"
  , "ddc7ff004a99ffd2e36d2dfa715d0da5b74e296d2dfa71576cedba715e464d3fa8dbed737cb6"
  , "fbfb9f8b51c5730cb4b5e9c549a98f36e040bf763ebeedff00d6ff001ade8e210c0f2903e55c"
  , "e09c67daac4cbf66b46900f98fca9f53fe735f579c6061fd9b5284abf246ca53f76ef955ecb7"
  , "5bb5dfa5ba9eee071befa7631f5125e4fb3479daa7e7c1e18fa7e1fe7a55db4b4e9c558b4b4e"
  , "9c55db4b4e9c57c74b155f158d962eb7bce7b2fe54b64beff2bbbbdd9f5984c4a8c545742b5a"
  , "59f4e2b4e7912d488d103cb8e9d97ebfe156eec9b58d52300cae38ff00647ad4d7726ccdbdbf"
  , "dfe8cc3f87d87bd776331f87ca30f5e952afcb523cb77cb777776a314da4e4d2d5ed15f87d1e"
  , "0f10ea38b6b4219dd2d488d103ca474ecbf5ff000a5b4b1e9c55eb4b2e9c55db4b1e0715e1e3"
  , "3138acc7111a95a3eeebcb15f65697d6d76de977f7247d460f13182b26721e37b1ff008a42f7"
  , "8ff9e7ff00a316bcf0a416a079992c464281926bd77e23cc5bc217d1daf0a44797c60ffac5e9"
  , "e95e5d24cee7cbb6051738dfdd87f4af7f87f39cb72cc157861aaa94d3493e5e64ddb5e55cca"
  , "f6eb26d476f8af67f9378995a73ce68dff00e7daff00d2a67fffd38ecedfa715d2d95b74e29b"
  , "656fd38ad0b2b6e9c57ce70ecfea16fb5cdf2dbefee7f39d2c5730b676dd38aa9676bd38ad2d"
  , "462df7a106708a060f4c9e7fc29d6f019256919402cc58e3debcfe24cea9d5c6470b18dfd94a"
  , "51bdf7dafd34b356eb7f2b1f4f97d66a3cd7dc8aced3a715bfe5adb5b9959738e00f5356acad"
  , "3a715762852084cb203b547615f4b96611e5d869ca3351ba7ef35a46cb76badaf7dd6c7bf431"
  , "9cf24675d1fb2c6a91806571c7fb23d6a4b3b2e9f2d58b2b3e9c5685959f4e2be5aae6188cc7"
  , "151ad523eeed18df48ed7d6dab6f776ecba1f5784c42846c995acecba714e95e4bafddaaec8b"
  , "3c0ee7eb572e07daa60a99f297a0f53eb53c70497131965e58fe407a0af99cd7398ca32c160a"
  , "4f92f66d6d35d75dd24f65aa9a77764b5faac0d6da52ff0086397f88714975e15bd771851e5e"
  , "d51d00f316b80b3b0e9c57b478e6d523f065fc9261557cbc93ff005d16bcb76436aa37f2e465"
  , "50753fe15fa470b60e9e5f46ae2f1f5149c9de4dbb35a2b77df68a5dac9743f1ff0013718e79"
  , "c528c7fe7daffd2a67ffd9"
  ]

fxDri444 :: BS.ByteString
fxDri444 = hexBytes $ concat
  [ "ffd8ffe000104a46494600010100000100010000ffdb00430005030404040305040404050505"
  , "06070c08070707070f0b0b090c110f1212110f111113161c1713141a1511111821181a1d1d1f"
  , "1f1f13172224221e241c1e1f1effdb0043010505050706070e08080e1e1411141e1e1e1e1e1e"
  , "1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e"
  , "1e1e1e1e1e1effc00011080050006003011100021101031101ffc4001f000001050101010101"
  , "0100000000000000000102030405060708090a0bffc400b51000020103030204030505040400"
  , "00017d01020300041105122131410613516107227114328191a1082342b1c11552d1f0243362"
  , "7282090a161718191a25262728292a3435363738393a434445464748494a535455565758595a"
  , "636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6"
  , "a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7"
  , "e8e9eaf1f2f3f4f5f6f7f8f9faffc4001f010003010101010101010101000000000000010203"
  , "0405060708090a0bffc400b51100020102040403040705040400010277000102031104052131"
  , "061241510761711322328108144291a1b1c109233352f0156272d10a162434e125f11718191a"
  , "262728292a35363738393a434445464748494a535455565758595a636465666768696a737475"
  , "767778797a82838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7"
  , "b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae2e3e4e5e6e7e8e9eaf2f3f4f5f6f7f8f9"
  , "faffdd00040018ffda000c03010002110311003f00f9061b7f6ac1cc74aa9af15b7b57d63773"
  , "ae9551d0db7b57c63573daa554d786d7dabeb5d33ae956161b4f6af8c746e7b74ab1af0da7b5"
  , "7d63c39d74ab0e86cfdabe31e16e7b54ab9af0d9fb57d6bc1dceba55c586cbfd9af8c781bf43"
  , "dba55cd786c7dabeb5e5f7e875d2c4185e3cb1ff008a42f7e5ff009e7ffa316be732acb7fdae"
  , "1a77fc99e371e623fe31dc47fdb9ff00a5c4f3a86c3fd9afd85e577e87f3852c49720b7f6af9"
  , "4533cea5547436ded5f268f669553660b5f6afb44ae7552aa3e0b5f6af9354cf669563660b4f"
  , "6afb4546e7552ac3e0b4f6af935873d9a558d982cfdabed1616e7552ae3e0b3f6af94583b9ec"
  , "d2ae6cc165ed5f68b03e47552c40e86c7dabe4d65f7e87b34b1045e3bb1ff8a42f78ff009e7f"
  , "fa316bf45ca32dff006b869dff00267cb71ee23fe31dc47fdb9ffa5c4f2682c3fd9ae8595dfa"
  , "1fcfd4b127ffd0f9c20b7f6af1613b9f3f4aa9b505b7b57ddc19d14aa92c16ded5f3508dcf66"
  , "95536a0b5f6afbb853b9d14ab12c169ed5f370a27b14ab1b705a7b57ddc30f73a69562482cfd"
  , "abe6e1853d8a55cd710c508065754e32327aff008d7d5e371582cba1cf8bab182b36aef576de"
  , "cb76fc926f6ee75d0a929bf755cb10597b57970c0dcf56957235b9ba7e1152319e303271e9cd"
  , "7e698ce3fce71375414692bdd595ddbb372ba7e6d456aba2d0f7e852a6b7d483e2049671f842"
  , "fc6fde4797c20ce7f78bdfa57dfe1b8b722c162d2f6bcf25d20b9af75d25a41dafafbddd6fa1"
  , "f2dc751ab2e1dc4696f87ff4b89e370587fb35f2b0cafc8fc1e9620d5b7b7f6a74a678f4ea93"
  , "5bdb74e2bc2a4ee7ad4ea9bb6f6ded5fa1d2573a29d526b7b5f6af06953b9ebd3ac6e5bda7b5"
  , "7e854a8dcde9d626b7b4f6af0a961cf5e9d611eea697e5817ca4f5fe23fe1fe79af82ce7c42c"
  , "7636f4b011f650dafbcdad56fb46e9a7a6a9ad267b986a318eb2d59b6c6dedb891b2dfdd5e4f"
  , "ff005abef337e23caf25f77113bcff00923acba6eb65a3bfbcd5d6d73a30ca7536d8ab6f65d3"
  , "8afc729607c8fa3a75cb31dabc8c1a46673d32c735e5d586271b355313394e495af26dbb76bb"
  , "be87ab46b28ab2d08bc7363ff1485ef1ff003cff00f462d7e959265b7c5c34eff933e578f711"
  , "ff0018ee23fedcff00d2e2794dbd87fb35ebd2caefd0fe7ca7883fffd1f1eb6b7e9c57c9509d"
  , "cfcfa9d537adadbdabf4aa0cda9d52c5b5af4e2bc9a0ae7ad4ea9bd6d6bd38afd2a85336a758"
  , "b16d69d38af26851b9eb53ac52f2a4b898cb2f24fe407a0afc3f30cc3159c629e2b152bc9fdc"
  , "97449744bfe0bbb6d9f49879c69c79626c4d72ee4c76c0a2f4dfdcfd3d2beb7883c40af8a6f0"
  , "f95de10bb5cff6a4ad6d135eeadda7f16cfdd77475e16928eb3d4b56d67d38ae3a1833d4a75c"
  , "b16d65d38af270f81bf43d5a75cdeb6b1e9c57e95432ff00237a788323c7163ff1485efcbff3"
  , "cfff00462d659165b7c5c34eff00933c1e3ec47fc63b88ff00b73ff4b89e48b733b8c4512c43"
  , "1d7ef1a78ce3fcc710b97074a349596bf14af7e8da51b35a59c5f5d76b7e01429417c4ee5eb5"
  , "b7e9c57ce61667994ea966d6dba715c185773d5a754e82d6dba715fa96155cd69d52cdadaf4e"
  , "2b830b0b9ea53ac5511c97129965e49fc80f415f8be3b32c56718a78ac54af27f725d125d12f"
  , "f82eedb67d1d09469c7962685c33ddc800056253f2aff53ef5ddc49c4d5f882ba4938d18bf76"
  , "3ffb74bbc9fdd15a2eadfa1844a92f3352d6cfa715f4386c2dceda75cb56b67d38ae0c360ee7"
  , "ab4eb9b3e5c36c81a538cf400649afb8cc732c0e4b4555c64ad7bd92d5c9a57b25fabb24dabb"
  , "573a70f29547689712de2823f325215738cd6589ab84cae87d631935085d2bebbbe892bb6fd1"
  , "6c9bd933d3a152537689caf8e2c7fe290bdf97fe79ff00e8c5afc9787f2dff006b869dff0026"
  , "79fc7d88ff008c7711ff006e7fe9713cba0b3676dce4b31ea4f26bead612b62aa3ab5e4e527b"
  , "b6db6fa6ef5d8fe79a55d45591ffd2e36d2dfa715f9f60e773f1d8553a1b4b6e9c57eb38365c"
  , "2a96ed2d7a715860d5cf5215493531e6dc0817eec7d7ddbffadfe35f2fe20e77f5dc7470149f"
  , "b94b7b6ce6f7d9b4f9569b269f3a3d8cbdf2c799eecbda892f27d9a3ced53f3e0f0c7d3f0ff3"
  , "d2af8fb889e2abff0065e1dbe483f7ecd5a52d1a5a748f54dfc5babc533d2c07bab9df52eda5"
  , "a74e2ab07873d28562e5a59f4e2b9f09853d385734e7912d488d103cb8e9d97ebfe15ee71171"
  , "6d0c89ac3d18aa959adafa474d1cbcf67cba36b56d5d5fbb09175756ec8b73ba5a911a207948"
  , "e9d97ebfe158711715d0c8dac3d18aa959adafa474d1cbbbd9f2e8dad5b5757f4f09175756ec"
  , "85b4b1e9c57c3e0f2ff23db8620cbf1bd8ff00c5217bc7fcf3ff00d18b5d5c3b96df170d3bfe"
  , "4cf9fe3ec47fc63b88ff00b73ff4b89e78520b503ccc96232140c935fb4e679b65d9124b1527"
  , "ced5d462af26af6bf4497ab57b3b5dab1fcdf8794eafc23ed2dfa715f97e0677b1c90aa5db3b"
  , "6e9c518177b1e942a9bf1c42181e5207cab9c138cfb57ea188c7c32ec155c5ced6845bb376bb"
  , "e8afddbb25beaf635a33e7928aea58997ecd68d201f31f953ea7fce6bc8e21ce7fb172b9e222"
  , "fdf7eec3fc4f67b35a2bcb5d1dadd4f5b08fda4d2e832d2d3a715f9ce068ec7bd0ac5db4b4e9"
  , "c5181c3dec7a50ac6add936b1aa460195c71fec8f5afa3e2ce24791508d1c3a4eb544edb7bab"
  , "f99aeffcb7566d36ef6b3ecc1af6aeef644d7726ccdbdbfdfe8cc3f87d87bd785c5bc5df55e6"
  , "cbb2e97ef369cd7d9ef18ff7bbbfb3b2f7be1f5f071e6b4e7b166d2cba715e6607037e87ad0a"
  , "e5db4b1e07146072fbf43d28620caf88f316f085f476bc2911e5f183feb17a7a5695f8de5571"
  , "71c2e52fdd69de7669eabec5ecd5968db57bbf76d6527e071c53b70ee21d4fee69ff006fc4f2"
  , "e926773e5db028b9c6feec3fa57d5675c6b5f14de1f2bbc2176b9fed495ada26bdd5bb4fe2d9"
  , "fbaee8fe79c35351d67a9fffd38ecedfa715f95e5f3d8fe7b8553a5b2b6e9c57ed197bbd8a85"
  , "52fd9db74e2b7cbe3b1e8c2a952ced7a715f8ce5f4ef63e8a158bf6769d38ae8cbe8ec7a30ac"
  , "6ff96b6d6e6565ce3803d4d7e9b986674725c0cb19555eda25749c9bd92bfdef76926ecec6d8"
  , "793a925144d747ecb1aa460195c71fec8f5af138ab891e45423470e93ad513b6deeafe66bbff"
  , "002dd59b4dbbdacfd7c1af6aeef64496765d3e5af96cbf07b1ec42b97ececba715be5f81db43"
  , "d18571d2bc975fbb55d916781dcfd6be4f3be28c567b7c3d35c942fa2eb2edceef6df549689e"
  , "fccd267b58551a5abd5995f10e292ebc2b7aee30a3cbdaa3a01e62d286638acff36857afa455"
  , "f962b68ab3fbdbeafaf92492f078e651a5c39884bfb9ff00a5c4e02cec3a715fbde5f95eda1f"
  , "cd90c412d95bf4e2bf37cb677b1c51aa68595b74e2bbb2d7b1e846a963518b7de8419c228183"
  , "d3279ff0af1f8f71df59ce5504dda9452b3daefde6d6bd538a6f47a7648f5b013b53bf71d6f0"
  , "19256919402cc58e3debe469579e37133c4d4494a727276daeddddbc8f669d451492e8749656"
  , "9d38afd972da37b151ac5d8a1482132c80ed51d8529e2e8657849e2f117e482d6caef5764979"
  , "b6d2eddda5a9e9d19b9c945115959f4e2bf31cb70b7b1ef46b9a16567d38aeecb7077b1e846b"
  , "92dc0fb54c1533e52f41ea7d6be6f89f3dfeddc52a7876fd84365fccf5bcedbeda24f54b5d1c"
  , "9a3d8c27eea377b93c70497131965e58fe407a0af1eb57c56718a78ac53bc9fdc97449744bfe"
  , "0bbb6d9eb51a91a71e588be39b548fc197f2498555f2f24ffd745afd8f24a543055162311251"
  , "84536dbf47f8f4496ade8b53e478f6b3970f6212fee7fe9713cb76436aa37f2e46550753fe15"
  , "f4d98e6f81c869fef9dea3578c16efa6af68abf57d9d936ac7f3d61dcaabd363ffd9"
  ]

fxDriGray :: BS.ByteString
fxDriGray = hexBytes $ concat
  [ "ffd8ffe000104a46494600010100000100010000ffdb00430005030404040305040404050505"
  , "06070c08070707070f0b0b090c110f1212110f111113161c1713141a1511111821181a1d1d1f"
  , "1f1f13172224221e241c1e1f1effc0000b080050006001011100ffc4001f0000010501010101"
  , "010100000000000000000102030405060708090a0bffc400b510000201030302040305050404"
  , "0000017d01020300041105122131410613516107227114328191a1082342b1c11552d1f02433"
  , "627282090a161718191a25262728292a3435363738393a434445464748494a53545556575859"
  , "5a636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5"
  , "a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6"
  , "e7e8e9eaf1f2f3f4f5f6f7f8f9faffdd0004000cffda0008010100003f00f9061b7f6ad78adb"
  , "da9d0db7b56bc36bed4b0da7b56bc369ed4e86cfdab5e1b3f6a586cbfd9ad786c7dab0bc7963"
  , "ff001485efcbff003cff00f462d79d4361fecd7fffd0f9920b7f6a7436ded5b305afb53e0b5f"
  , "6ad982d3da9f05a7b56cc167ed4f82cfdab660b2f6a74363ed5178eec7fe290bde3fe79ffe8c"
  , "5af2682c3fd9afffd1f9c20b7f6ada82dbdaa582dbdab6a0b5f6a960b4f6adb82d3daa482cfd"
  , "ab5c431420195d538c8c9ebfe35620b2f6a8d6e6e9f84548c678c0c9c7a73507c4092ce3f085"
  , "f8dfbc8f2f8419cfef17bf4af1b82c3fd9afffd2f12b7b7f6a9adedba715bb6f6ded535bdafb"
  , "56e5bda7b54d6f69ed48f7534bf2c0be527aff0011ff000ff3cd6db1b7b6e246cb7f75793ffd"
  , "6aab6f65d38ab31dabc8c1a46673d32c735178e6c7fe290bde3fe79ffe8c5af29b7b0ff66bff"
  , "d3f1eb6b7e9c56f5b5b7b558b6b5e9c56f5b5af4e2ac5b5a74e2a979525c4c6597927f203d05"
  , "6c4d72ee4c76c0a2f4dfdcfd3d2ad5b59f4e2ac5b5974e2b7adac7a71591e38b1ff8a42f7e5f"
  , "f9e7ff00a316bc916e677188a258863afde35fffd4e06d6dfa71566d6dba715d05adb74e2acd"
  , "adaf4e2aa88e4b894cb2f24fe407a0ad0b867bb90000ac4a7e55fea7deb52d6cfa7156ad6cfa"
  , "715b3e5c36c81a538cf400649ab896f1411f99290ab9c66b95f1c58ffc5217bf2ffcf3ff00d1"
  , "8b5e5d059b3b6e72598f527935ffd5e36d2dfa715d0da5b74e2adda5af4e2a4d4c79b70205fb"
  , "b1f5f76ffeb7f8d5ed449793ecd1e76a9f9f07863e9f87f9e9576d2d3a71572d2cfa715a73c8"
  , "96a446881e5c74ecbf5ff0ab73ba5a911a207948e9d97ebfe14b6963d38acbf1bd8ffc5217bc"
  , "7fcf3ffd18b5e78520b503ccc96232140c935fffd6cfb4b7e9c55db3b6e9c56fc71086079481"
  , "f2ae704e33ed56265fb35a34807cc7e54fa9ff0039a65a5a74e2aeda5a74e2b56ec9b58d5230"
  , "0cae38ff00647ad4d7726ccdbdbfdfe8cc3f87d87bd59b4b2e9c55db4b1e071595f11e62de10"
  , "be8ed785223cbe307fd62f4f4af2e926773e5db028b9c6feec3fa57fffd78ecedfa715d2d95b"
  , "74e2afd9db74e2aa59daf4e2afd9da74e2b7fcb5b6b732b2e71c01ea6a6ba3f658d52300cae3"
  , "8ff647ad496765d3e5abf6765d38a74af25d7eed576459e0773f5acaf88714975e15bd771851"
  , "e5ed51d00f316b80b3b0e9c57fffd0dfb2b7e9c568595b74e2ac6a316fbd08338450307a64f3"
  , "fe14eb780c92b48ca01662c71ef5d2595a74e2aec50a4109964076a8ec2a2b2b3e9c5685959f"
  , "4e2a5b81f6a982a67ca5e83d4fad4f1c125c4c6597963f901e8297c736a91f832fe4930aabe5"
  , "e49ffae8b5e5bb21b551bf97232a83a9ff000affd9"
  ]

fxDriBlocks :: BS.ByteString
fxDriBlocks = hexBytes $ concat
  [ "ffd8ffe000104a46494600010100000100010000ffdb00430005030404040305040404050505"
  , "06070c08070707070f0b0b090c110f1212110f111113161c1713141a1511111821181a1d1d1f"
  , "1f1f13172224221e241c1e1f1effdb0043010505050706070e08080e1e1411141e1e1e1e1e1e"
  , "1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e"
  , "1e1e1e1e1e1effc00011080050006003012200021101031101ffc4001f000001050101010101"
  , "0100000000000000000102030405060708090a0bffc400b51000020103030204030505040400"
  , "00017d01020300041105122131410613516107227114328191a1082342b1c11552d1f0243362"
  , "7282090a161718191a25262728292a3435363738393a434445464748494a535455565758595a"
  , "636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6"
  , "a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7"
  , "e8e9eaf1f2f3f4f5f6f7f8f9faffc4001f010003010101010101010101000000000000010203"
  , "0405060708090a0bffc400b51100020102040403040705040400010277000102031104052131"
  , "061241510761711322328108144291a1b1c109233352f0156272d10a162434e125f11718191a"
  , "262728292a35363738393a434445464748494a535455565758595a636465666768696a737475"
  , "767778797a82838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7"
  , "b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae2e3e4e5e6e7e8e9eaf2f3f4f5f6f7f8f9"
  , "faffdd00040003ffda000c03010002110311003f00f9061b7f6ad78adbdaae416fed4e86dbda"
  , "bb39fea1fdee6f96df7f7270b8ae629c36ded5af0dafb55e82d7da9f05afb53f65f51fef737c"
  , "b6fbfb9f4985c5f319f0da7b56bc369ed5a505a7b53e0b4f6a7f52fa874e6e6f96df7f73e930"
  , "b8de63ffd0f0b86cfdab5e1b3f6ad582cfda9f059fb577ff0064fd47a73737cb6fbfb9fb5e17"
  , "1dcdd4c886cbfd9ad786c7dab660b2f6a74363ed47f60fd43a73737cb6fbfb9f4985c7f37538"
  , "7f1e58ff00c5217bf2ff00cf3ffd18b5e750d87fb35ef1e3bb1ff8a42f78ff009e7ffa316bc9"
  , "a0b0ff0066beb322e19fa8e1de9cdccfd364bd7b9f91f89798f36714b5ff00976bff004a99ff"
  , "d1f9c20b7f6ada82dbdaac5bdbfb54d6f6dd38a7869fd47fbdcdf2dbefee7cde1b15cc5682db"
  , "dab6a0b5f6ab96f6ded535bdafb57bb87a5f50fef737cb6fbfb9efe1b17cc5282d3dab6e0b4f"
  , "6abd6f69ed535bda7b57bd86c17d47a73737cb6fbfb9f4186c6f31ffd2e360b3f6ad710c5080"
  , "65754e32327aff008d577ba9a5f9605f293d7f88ff0087f9e6b6d8dbdb712365bfbabc9ffeb5"
  , "7d6e5b9de5bc95e542a251872fbf2568dddf6574dede5e573f41c3d69de372a4165ed51adcdd"
  , "3f08a918cf181938f4e6a5b7b2e9c5598ed5e460d23339e99639af85cdb89f19569c638552a5"
  , "7bdf965bedd6c9ab796f7e963ebb035229fbcee657c4092ce3f085f8dfbc8f2f8419cfef17bf"
  , "4af1b82c3fd9af74f1cd8ffc5217bc7fcf3ffd18b5e536f61fecd7d42a98bcca945e2211b272"
  , "b249ab5f9776dbbbdbb2d363f24f11f151866f4ecffe5dc7ff004a99ffd3f1eb6b7e9c56f5b5"
  , "b7b54b6b6fd38ab36b6dd38ae4cba7f50b7dae6f96df7f73f38c3e2b9886dad7a715bd6d6bd3"
  , "8ab16b6dd38ab36b6bd38afbbcba97d46df6b9be5b7dfdcf6f0f8be62b5b5a74e2a979525c4c"
  , "6597927f203d055c11c97129965e49fc80f415a170cf77200015894fcabfd4fbd7e6d9e71061"
  , "f33c3b8c5b8a8bf763ff003f3cdf48f2aff17c5eacfb0c055706bfab1fffd4ab35cbb931db02"
  , "8bd37f73f4f4ab56d67d38abd6b67d38ab56b67d38af3abd5c6e2abfb6c5cb9dcb65b28f925a"
  , "ff009bb6adb3e9f078a8c55a3a19f6d65d38adeb6b1e9c55bf2e1b640d29c67a00324d5c4b78"
  , "a08fcc94855ce335ee6032fc365ce7194d37149cb54b95746fb5f5dedb1f4187c6ca76391f1c"
  , "58ff00c5217bf2ff00cf3ffd18b5e48b733b8c4512c431d7ef1af5ff001c58ff00c5217bf2ff"
  , "00cf3ffd18b5e5d059b3b6e72598f527935e5e5fc458d9e094309174af277b34efa2ebca9ab7"
  , "96f7f247e5be24d58ff6cd27277fddc7ff004a99ffd5e36d2dfa715d0da5b74e296d2dfa7157"
  , "6cedba715e464d3fa8dbed737cb6fbfb9f8b51c5730cb4b5e9c549a98f36e040bf763ebeedff"
  , "00d6ff001ade8e210c0f2903e55ce09c67daac4cbf66b46900f98fca9f53fe735f579c6061fd"
  , "9b5284abf246ca53f76ef955ecb75bb5dfa5ba9eee071befa7631f5125e4fb3479daa7e7c1e1"
  , "8fa7e1fe7a55db4b4e9c558b4b4e9c55db4b4e9c57c74b155f158d962eb7bce7b2fe54b64bef"
  , "f2bbbbdd9f5984c4a8c545743fffd6e96d2cfa715a73c896a446881e5c74ecbf5ff0ab7764da"
  , "c6a91806571c7fb23d6a6bb93666dedfeff4661fc3ec3deb83198fc3e5187af4a957e5a91e5b"
  , "be5bbbbbb518a6d272696af68afc2f0788751c5b5a10cee96a446881e523a765faff00852da5"
  , "8f4e2af5a5974e2aeda58f038af0f1989c5663888d4ad1f775e58afb2b4beb6bb6f4bbfb923e"
  , "a307898c1593390f1bd8ff00c5217bc7fcf3ff00d18b5e78520b503ccc96232140c935ebbf11"
  , "e62de10be8ed785223cbe307fd62f4f4af2e926773e5db028b9c6feec3fa57bfc3f9ce5b9660"
  , "abc30d554a69a49f2f326edaf2ae657b75936a3b7c57b3fc9bc4cad39e7346ff00f3ed7fe953"
  , "3fffd78ecedfa715d2d95b74e29b656fd38ad0b2b6e9c57ce70ecfea16fb5cdf2dbefee7f39d"
  , "2c5730b676dd38aa9676bd38ad2d462df7a106708a060f4c9e7fc29d6f019256919402cc58e3"
  , "debcfe24cea9d5c6470b18dfd94a51bdf7dafd34b356eb7f2b1f4f97d66a3cd7dc8aced3a715"
  , "bfe5adb5b9959738e00f5356acad3a715762852084cb203b547615f4b96611e5d869ca3351ba"
  , "7ef35a46cb76badaf7dd6c7bf4319cf247ffd0f59ba3f658d52300cae38ff647ad496765d3e5"
  , "ab16567d38ad0b2b3e9c57c455cc31198e2a35aa47ddda31be91dafadb56deeedd9743c4c262"
  , "142364cad6765d38a74af25d7eed576459e0773f5ab9703ed53054cf94bd07a9f5a9e3824b89"
  , "8cb2f2c7f203d057cce6b9cc651960b0527c97b36b69aebaee927b2d54d3bbb25afd5606b6d2"
  , "97fc31cbfc438a4baf0adebb8c28f2f6a8e80798b5c059d874e2bda3c736a91f832fe4930aab"
  , "e5e49ffae8b5e5bb21b551bf97232a83a9ff000afd2385b074f2fa357178fa8a4e4ef26dd9ad"
  , "15bbefb452ed64ba1f8ff89b8c73ce29463ff3ed7fe9533fffd9"
  ]

