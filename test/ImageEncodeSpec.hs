{-# LANGUAGE OverloadedStrings #-}
-- | Unit tests for "Cmedit.ImageEncode" (CRC-32, PNG and baseline JPEG
-- encoders). Spec.hs calls 'imageEncodeSpec' with its own @check@.
-- The test suite runs at -O0, so images here are small (<= 64x64).
module ImageEncodeSpec (imageEncodeSpec) where

import Data.Array.Unboxed (UArray, listArray, (!))
import Data.Bits ((.&.), shiftL, shiftR, xor)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import Data.List (foldl')
import Data.Word (Word8, Word32)

import Cmedit.Image (Image(..), decodeImage)
import Cmedit.ImageEncode
  ( crc32
  , defaultJpegQuality
  , encodeJpeg
  , encodePng
  )

imageEncodeSpec :: (String -> Bool -> IO ()) -> IO ()
imageEncodeSpec check = do
  crcTests check
  validationTests check
  pngTests check
  jpegTests check

------------------------------------------------------------------------------
-- Helpers

mkRgba :: Int -> Int -> (Int -> Int -> (Word8, Word8, Word8, Word8)) -> UArray Int Word8
mkRgba w h f = listArray (0, w * h * 4 - 1)
  [ c
  | y <- [0 .. h - 1]
  , x <- [0 .. w - 1]
  , let (r, g, b, a) = f x y
  , c <- [r, g, b, a]
  ]

solidRgba :: Int -> Int -> Word8 -> Word8 -> Word8 -> Word8 -> UArray Int Word8
solidRgba w h r g b a = mkRgba w h (\_ _ -> (r, g, b, a))

-- Smooth 2D RGB gradient, opaque.
gradientRgba :: Int -> Int -> UArray Int Word8
gradientRgba w h = mkRgba w h $ \x y ->
  let r = fromIntegral ((x * 255) `div` max 1 (w - 1))
      g = fromIntegral ((y * 255) `div` max 1 (h - 1))
      b = fromIntegral (((x + y) * 255) `div` max 1 (w + h - 2))
  in (r, g, b, 255)

-- Deterministic pseudo-random RGBA (opaque) via xorshift32.
noiseRgba :: Int -> Int -> Word32 -> UArray Int Word8
noiseRgba w h seed0 = listArray (0, w * h * 4 - 1) (go (w * h) seed0)
  where
    step :: Word32 -> Word32
    step s =
      let s1 = s `xor` (s `shiftL` 13)
          s2 = s1 `xor` (s1 `shiftR` 17)
      in s2 `xor` (s2 `shiftL` 5)
    go 0 _ = []
    go n s =
      let s1 = step s
          r  = fromIntegral (s1 .&. 0xFF)
          g  = fromIntegral ((s1 `shiftR` 8) .&. 0xFF)
          b  = fromIntegral ((s1 `shiftR` 16) .&. 0xFF)
      in r : g : b : 255 : go (n - 1) s1

-- Exact RGBA pixel equality between an encoded source buffer and decoded Image.
pixelsExact :: Int -> Int -> UArray Int Word8 -> Image -> Bool
pixelsExact w h src img =
  imgW img == w && imgH img == h &&
  all (\i -> src ! i == imgPix img ! i) [0 .. w * h * 4 - 1]

-- Mean absolute error per RGB channel (ignoring alpha).
rgbMae :: Int -> Int -> UArray Int Word8 -> Image -> Double
rgbMae w h src img =
  let n = w * h
      total = foldl' (\acc i ->
        let o  = i * 4
            dr = abs (fromIntegral (src ! o)       - fromIntegral (imgPix img ! o)       :: Int)
            dg = abs (fromIntegral (src ! (o + 1)) - fromIntegral (imgPix img ! (o + 1)) :: Int)
            db = abs (fromIntegral (src ! (o + 2)) - fromIntegral (imgPix img ! (o + 2)) :: Int)
        in acc + dr + dg + db) 0 [0 .. n - 1]
  in fromIntegral total / fromIntegral (n * 3)

-- Maximum absolute error across all RGB channels.
rgbMaxErr :: Int -> Int -> UArray Int Word8 -> Image -> Int
rgbMaxErr w h src img =
  foldl' (\acc i ->
    let o  = i * 4
        dr = abs (fromIntegral (src ! o)       - fromIntegral (imgPix img ! o)       :: Int)
        dg = abs (fromIntegral (src ! (o + 1)) - fromIntegral (imgPix img ! (o + 1)) :: Int)
        db = abs (fromIntegral (src ! (o + 2)) - fromIntegral (imgPix img ! (o + 2)) :: Int)
    in max acc (max dr (max dg db))) 0 [0 .. w * h - 1]

isLeft :: Either a b -> Bool
isLeft (Left _) = True
isLeft _        = False

-- Read the IHDR colour type byte (offset 8 sig + 4 len + 4 "IHDR" + 4 w + 4 h + 1 bd = 25).
pngColorType :: BS.ByteString -> Maybe Word8
pngColorType bs
  | BS.length bs >= 26 = Just (BS.index bs 25)
  | otherwise          = Nothing

-- Find SOF0 (0xFF 0xC0) sampling factor bytes for 3 components.
jpegSof0Sampling :: BS.ByteString -> Maybe (Word8, Word8, Word8)
jpegSof0Sampling bs = go 2
  where
    n = BS.length bs
    go i
      | i + 3 >= n = Nothing
      | BS.index bs i /= 0xFF = Nothing
      | otherwise =
          let m  = BS.index bs (i + 1)
              ln = (fromIntegral (BS.index bs (i + 2)) `shiftL` 8)
                   + fromIntegral (BS.index bs (i + 3))
          in if m == 0xC0 && i + 2 + ln <= n && ln >= 17
               then Just ( BS.index bs (i + 11)
                         , BS.index bs (i + 14)
                         , BS.index bs (i + 17) )
               else if m == 0xDA || m == 0xD9 || ln < 2
                 then Nothing
                 else go (i + 2 + ln)

------------------------------------------------------------------------------
-- CRC-32 tests

crcTests :: (String -> Bool -> IO ()) -> IO ()
crcTests check = do
  check "imgenc: crc32 empty"        (crc32 BS.empty == 0x00000000)
  check "imgenc: crc32 123456789"    (crc32 (BC.pack "123456789") == 0xCBF43926)
  check "imgenc: crc32 IEND"         (crc32 (BC.pack "IEND") == 0xAE426082)
  check "imgenc: crc32 single zero"  (crc32 (BS.pack [0]) == 0xD202EF8D)
  check "imgenc: crc32 single 0xFF"  (crc32 (BS.pack [0xFF]) == 0xFF000000)
  check "imgenc: defaultJpegQuality" (defaultJpegQuality == 90)

------------------------------------------------------------------------------
-- Input validation tests

validationTests :: (String -> Bool -> IO ()) -> IO ()
validationTests check = do
  let emptyArr = listArray (0, -1) [] :: UArray Int Word8
      onePix   = solidRgba 1 1 10 20 30 255
      shortBuf = listArray (0, 2) [1, 2, 3] :: UArray Int Word8
      longBuf  = listArray (0, 4) [1, 2, 3, 4, 5] :: UArray Int Word8
      wideBuf  = listArray (0, 65536 * 4 - 1) (replicate (65536 * 4) 128) :: UArray Int Word8

  check "imgenc: png Left on w=0"          (isLeft (encodePng 0 4 emptyArr))
  check "imgenc: png Left on h=0"          (isLeft (encodePng 4 0 emptyArr))
  check "imgenc: png Left on w<0"          (isLeft (encodePng (-1) 4 emptyArr))
  check "imgenc: png Left on h<0"          (isLeft (encodePng 4 (-2) emptyArr))
  check "imgenc: png Left on short buf"    (isLeft (encodePng 1 1 shortBuf))
  check "imgenc: png Left on long buf"     (isLeft (encodePng 1 1 longBuf))
  check "imgenc: png Left on mismatch"     (isLeft (encodePng 2 2 onePix))

  check "imgenc: jpeg Left on w=0"         (isLeft (encodeJpeg 0 4 90 emptyArr))
  check "imgenc: jpeg Left on h=0"         (isLeft (encodeJpeg 4 0 90 emptyArr))
  check "imgenc: jpeg Left on w<0"         (isLeft (encodeJpeg (-1) 4 90 emptyArr))
  check "imgenc: jpeg Left on h<0"         (isLeft (encodeJpeg 4 (-2) 90 emptyArr))
  check "imgenc: jpeg Left on short buf"   (isLeft (encodeJpeg 1 1 90 shortBuf))
  check "imgenc: jpeg Left on long buf"    (isLeft (encodeJpeg 1 1 90 longBuf))
  check "imgenc: jpeg Left on w>65535"     (isLeft (encodeJpeg 65536 1 90 wideBuf))
  check "imgenc: jpeg Left on h>65535"     (isLeft (encodeJpeg 1 65536 90 wideBuf))

------------------------------------------------------------------------------
-- PNG tests

pngTests :: (String -> Bool -> IO ()) -> IO ()
pngTests check = do
  let roundTrip name w h pix expectedCT =
        case encodePng w h pix of
          Left _ -> check name False
          Right bs ->
            let ctOk = pngColorType bs == Just expectedCT
                decOk = case decodeImage bs of
                  Right img -> pixelsExact w h pix img
                  Left _    -> False
            in check name (ctOk && decOk)

  -- 1x1 opaque RGB & translucent RGBA
  roundTrip "imgenc: png 1x1 opaque RGB (ct=2)"      1 1 (solidRgba 1 1 12 34 56 255) 2
  roundTrip "imgenc: png 1x1 translucent RGBA (ct=6)" 1 1 (solidRgba 1 1 12 34 56 128) 6

  -- Opaque RGB with varied colours
  let rgb16 = mkRgba 16 12 (\x y -> (fromIntegral (x * 16), fromIntegral (y * 20), fromIntegral ((x `xor` y) * 15), 255))
  roundTrip "imgenc: png 16x12 opaque RGB (ct=2)" 16 12 rgb16 2

  -- Varied alpha (including 0, 1, 127, 254, 255)
  let rgba20 = mkRgba 20 15 (\x y ->
        ( fromIntegral ((x * 13) .&. 255)
        , fromIntegral ((y * 17) .&. 255)
        , fromIntegral (((x + y) * 7) .&. 255)
        , fromIntegral ((x * 13 + y * 5) `mod` 256) ))
  roundTrip "imgenc: png 20x15 varied alpha RGBA (ct=6)" 20 15 rgba20 6

  -- Single non-255 alpha pixel forces colour type 6
  let oneTrans = mkRgba 8 8 (\x y -> (100, 150, 200, if x == 7 && y == 7 then 254 else 255))
  roundTrip "imgenc: png single alpha=254 forces ct=6" 8 8 oneTrans 6

  -- Odd dimensions
  roundTrip "imgenc: png 17x5 odd gradient (ct=2)" 17 5 (gradientRgba 17 5) 2
  roundTrip "imgenc: png 5x17 odd RGBA (ct=6)" 5 17
    (mkRgba 5 17 (\x y -> (fromIntegral (x * 50), fromIntegral (y * 14), 99, fromIntegral (y * 15)))) 6
  roundTrip "imgenc: png 1x19 thin vertical" 1 19 (gradientRgba 1 19) 2
  roundTrip "imgenc: png 19x1 thin horizontal" 19 1 (gradientRgba 19 1) 2

  -- Smooth 64x64 gradient (exercises Sub/Up/Average/Paeth filters)
  let grad64 = gradientRgba 64 64
  roundTrip "imgenc: png 64x64 gradient exact" 64 64 grad64 2

  -- Noisy 32x32 image (exercises incompressible rows / None filter)
  roundTrip "imgenc: png 32x32 pseudo-random exact" 32 32 (noiseRgba 32 32 0x12345678) 2

  -- Determinism + PNG signature + IEND trailer
  case (encodePng 17 5 (gradientRgba 17 5), encodePng 17 5 (gradientRgba 17 5)) of
    (Right a, Right b) -> do
      check "imgenc: png deterministic" (a == b)
      check "imgenc: png signature" (BS.take 8 a == BS.pack [137, 80, 78, 71, 13, 10, 26, 10])
      check "imgenc: png IEND trailer"
        (BS.drop (BS.length a - 12) a == BS.pack [0, 0, 0, 0, 73, 69, 78, 68, 0xAE, 0x42, 0x60, 0x82])
    _ -> check "imgenc: png deterministic" False

------------------------------------------------------------------------------
-- JPEG tests

jpegTests :: (String -> Bool -> IO ()) -> IO ()
jpegTests check = do
  -- Smooth 64x64 gradient at q=90: right size, small MAE (< 3)
  let grad64 = gradientRgba 64 64
  case encodeJpeg 64 64 90 grad64 of
    Left _ -> check "imgenc: jpeg 64x64 gradient q90" False
    Right bs -> do
      check "imgenc: jpeg SOI + JFIF APP0"
        (BS.take 11 bs == BS.pack [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00])
      check "imgenc: jpeg EOI trailer"
        (BS.drop (BS.length bs - 2) bs == BS.pack [0xFF, 0xD9])
      check "imgenc: jpeg SOF0 4:4:4 sampling"
        (jpegSof0Sampling bs == Just (0x11, 0x11, 0x11))
      case decodeImage bs of
        Left _ -> check "imgenc: jpeg 64x64 gradient decodes" False
        Right img -> do
          check "imgenc: jpeg 64x64 gradient dims" (imgW img == 64 && imgH img == 64)
          check "imgenc: jpeg 64x64 gradient MAE < 3" (rgbMae 64 64 grad64 img < 3.0)

  -- Flat solid colours near-exact (max channel error <= 2)
  let checkFlat name r g b =
        let src = solidRgba 16 16 r g b 255
        in case encodeJpeg 16 16 90 src >>= decodeImage of
             Right img -> check name (imgW img == 16 && imgH img == 16 && rgbMaxErr 16 16 src img <= 2)
             Left _    -> check name False
  checkFlat "imgenc: jpeg flat white"    255 255 255
  checkFlat "imgenc: jpeg flat black"      0   0   0
  checkFlat "imgenc: jpeg flat mid-gray" 128 128 128
  checkFlat "imgenc: jpeg flat red"      220  30  25
  checkFlat "imgenc: jpeg flat green"     25 210  40
  checkFlat "imgenc: jpeg flat blue"      30  50 230

  -- Odd / non-multiple-of-8 dimensions: edge replication avoids dark border on bright image
  let checkEdge name w h =
        let src = solidRgba w h 240 240 240 255
        in case encodeJpeg w h 90 src >>= decodeImage of
             Right img -> check name (imgW img == w && imgH img == h && rgbMaxErr w h src img <= 2)
             Left _    -> check name False
  checkEdge "imgenc: jpeg 1x1 edge replication"   1  1
  checkEdge "imgenc: jpeg 17x5 edge replication" 17  5
  checkEdge "imgenc: jpeg 5x17 edge replication"  5 17
  checkEdge "imgenc: jpeg 9x9 edge replication"   9  9

  -- Sharp coloured annotation lines stay sharp in 4:4:4 (1px red line on blue background)
  let lineImg = mkRgba 16 16 (\x _ -> if x == 8 then (255, 0, 0, 255) else (0, 0, 255, 255))
  case encodeJpeg 16 16 95 lineImg >>= decodeImage of
    Right img ->
      let o = (8 * 16 + 8) * 4
          r = imgPix img ! o
          b = imgPix img ! (o + 2)
      in check "imgenc: jpeg 4:4:4 sharp 1px red line on blue" (r > 220 && b < 35)
    Left _ -> check "imgenc: jpeg 4:4:4 sharp 1px red line on blue" False

  -- Quality clamping: <= 1 equals 1; >= 100 equals 100
  let qImg = gradientRgba 24 24
  check "imgenc: jpeg quality clamp low (0 == 1, -50 == 1)"
    (encodeJpeg 24 24 0 qImg == encodeJpeg 24 24 1 qImg &&
     encodeJpeg 24 24 (-50) qImg == encodeJpeg 24 24 1 qImg)
  check "imgenc: jpeg quality clamp high (101 == 100, 999 == 100)"
    (encodeJpeg 24 24 101 qImg == encodeJpeg 24 24 100 qImg &&
     encodeJpeg 24 24 999 qImg == encodeJpeg 24 24 100 qImg)

  -- Higher quality yields lower error & larger output on textured image
  let tex = noiseRgba 32 32 0xCAFEBABE
  case (encodeJpeg 32 32 20 tex, encodeJpeg 32 32 95 tex) of
    (Right loBs, Right hiBs) ->
      case (decodeImage loBs, decodeImage hiBs) of
        (Right loImg, Right hiImg) -> do
          check "imgenc: jpeg q95 larger than q20" (BS.length hiBs > BS.length loBs)
          check "imgenc: jpeg q95 lower MAE than q20"
            (rgbMae 32 32 tex hiImg < rgbMae 32 32 tex loImg)
        _ -> check "imgenc: jpeg q20/q95 decode" False
    _ -> check "imgenc: jpeg q20/q95 encode" False

  -- Alpha composited over white
  let trans0 = solidRgba 16 16 0 0 0 0          -- fully transparent black -> white (255,255,255)
      expW   = solidRgba 16 16 255 255 255 255
      trans50 = solidRgba 16 16 0 0 0 128       -- ~50% black over white -> (127,127,127)
      expG    = solidRgba 16 16 127 127 127 255
      transRed = solidRgba 16 16 255 0 0 128    -- ~50% red over white -> (255,127,127)
      expPink  = solidRgba 16 16 255 127 127 255
  case encodeJpeg 16 16 90 trans0 >>= decodeImage of
    Right img -> check "imgenc: jpeg alpha=0 over white -> white" (rgbMaxErr 16 16 expW img <= 2)
    Left _    -> check "imgenc: jpeg alpha=0 over white -> white" False
  case encodeJpeg 16 16 90 trans50 >>= decodeImage of
    Right img -> check "imgenc: jpeg alpha=128 black over white -> gray" (rgbMaxErr 16 16 expG img <= 2)
    Left _    -> check "imgenc: jpeg alpha=128 black over white -> gray" False
  case encodeJpeg 16 16 90 transRed >>= decodeImage of
    Right img -> check "imgenc: jpeg alpha=128 red over white -> pink" (rgbMaxErr 16 16 expPink img <= 3)
    Left _    -> check "imgenc: jpeg alpha=128 red over white -> pink" False

  -- High-entropy noisy 64x64 at q=98 exercises 0xFF byte stuffing and decodes cleanly
  let hiNoise = noiseRgba 64 64 0xDEADBEEF
  case encodeJpeg 64 64 98 hiNoise of
    Right bs ->
      let hasStuffedFF = BS.isInfixOf (BS.pack [0xFF, 0x00]) bs
          decOk = case decodeImage bs of
            Right img -> imgW img == 64 && imgH img == 64 && rgbMae 64 64 hiNoise img < 4.0
            Left _    -> False
      in check "imgenc: jpeg 0xFF byte stuffing + noisy decode" (hasStuffedFF && decOk)
    Left _ -> check "imgenc: jpeg 0xFF byte stuffing + noisy decode" False


  -- Extreme high-contrast checkerboard at q=1 and q=100 (max DC diff / AC range)
  let checker = mkRgba 16 16 (\x y -> if ((x `shiftR` 3) + (y `shiftR` 3)) .&. 1 == 0
                                      then (0, 0, 0, 255) else (255, 255, 255, 255))
  case encodeJpeg 16 16 100 checker >>= decodeImage of
    Right img -> check "imgenc: jpeg q100 extreme checkerboard"
                   (imgW img == 16 && imgH img == 16 && rgbMaxErr 16 16 checker img <= 3)
    Left _    -> check "imgenc: jpeg q100 extreme checkerboard" False
  case encodeJpeg 16 16 1 checker >>= decodeImage of
    Right img -> check "imgenc: jpeg q1 extreme checkerboard decodes"
                   (imgW img == 16 && imgH img == 16)
    Left _    -> check "imgenc: jpeg q1 extreme checkerboard decodes" False

  -- Determinism
  check "imgenc: jpeg deterministic"
    (encodeJpeg 32 32 85 tex == encodeJpeg 32 32 85 tex)
