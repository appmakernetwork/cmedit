{-# LANGUAGE OverloadedStrings #-}
-- | Tests for "Cmedit.Sixel": exact pixels from hand-written bodies, colour
-- registers (RGB, HLS, the VT340 defaults), raster attributes,
-- transparency, the caps against hostile input, and a round trip against
-- an ImageMagick-encoded fixture (@test/data/sixel/pal.png@ written with
-- @magick pal.png sixel:pal.six@; its 20 colours are each channel
-- @(p*255+50) div 100@ for an integer percent @p@, which ImageMagick writes
-- back as @p@, so the round trip is exact).
module SixelSpec (sixelSpec) where

import Control.Exception (SomeException, evaluate, try)
import Data.Bits (shiftR, (.&.))
import qualified Data.Array.Unboxed as U
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import Data.Word (Word8, Word32)

import Cmedit.Image (Image(..), decodeImage)
import Cmedit.Sixel

sixelSpec :: (String -> Bool -> IO ()) -> IO ()
sixelSpec check = do
  basicTests check
  colourTests check
  rasterTests check
  capTests check
  fuzzTests check
  roundTripTests check

bgC :: (Word8, Word8, Word8)
bgC = (10, 20, 30)

opts :: SixelOpts
opts = SixelOpts { soTransparent = False, soBg = bgC, soMaxPixels = 4000000 }

dec :: BS.ByteString -> Either String SixelImage
dec = decodeSixel opts

px :: SixelImage -> Int -> Int -> (Word8, Word8, Word8, Word8)
px im x y =
  let o = (y * sxW im + x) * 4
      at k = BS.index (sxRGBA im) (o + k)
  in (at 0, at 1, at 2, at 3)

size :: Either String SixelImage -> Maybe (Int, Int)
size = either (const Nothing) (\im -> Just (sxW im, sxH im))

isLeft' :: Either a b -> Bool
isLeft' = either (const True) (const False)

red, green, blue, bgPx :: (Word8, Word8, Word8, Word8)
red = (255, 0, 0, 255)
green = (0, 255, 0, 255)
blue = (0, 0, 255, 255)
bgPx = (10, 20, 30, 255)

-- | Every pixel of an image, row-major.
pixels :: SixelImage -> [(Word8, Word8, Word8, Word8)]
pixels im = [px im x y | y <- [0 .. sxH im - 1], x <- [0 .. sxW im - 1]]

wellFormed :: SixelImage -> Bool
wellFormed im = BS.length (sxRGBA im) == sxW im * sxH im * 4

basicTests :: (String -> Bool -> IO ()) -> IO ()
basicTests check = do
  -- column 0: '~' all six red; column 1: '@' top pixel red, then after '$'
  -- '}' (bits 1..5) blue below it; column 2 declared but never drawn.
  let tiny = dec "\"1;1;3;6#1;2;100;0;0#1~@$#2;2;0;0;100#2?}"
  check "sixel: tiny image is 3x6" (size tiny == Just (3, 6))
  case tiny of
    Left e -> check ("sixel: tiny decodes (" ++ e ++ ")") False
    Right im -> do
      let want x y = case x of
            0 -> red
            1 -> if y == 0 then red else blue
            _ -> bgPx
      check "sixel: tiny exact pixels"
        (pixels im == [want x y | y <- [0 .. 5], x <- [0 .. 2 :: Int]])
      check "sixel: tiny buffer length" (wellFormed im)

  -- repeat
  let rep = dec "#1;2;100;0;0!5~"
  check "sixel: !5~ is 5 wide" (size rep == Just (5, 6))
  check "sixel: !5~ all red" (either (const False) (all (== red) . pixels) rep)
  check "sixel: !0 and bare ! repeat once" (size (dec "#1!0~!~") == Just (2, 6))
  check "sixel: !3? then ~ is 4 wide" (size (dec "!3?~") == Just (4, 6))
  check "sixel: repeat before a non-data byte is dropped"
    (size (dec "~~!5$~") == Just (2, 6))

  -- '$' and '-'
  check "sixel: - starts a new band" (size (dec "~-~") == Just (1, 12))
  check "sixel: height is the lowest set pixel" (size (dec "~-@") == Just (1, 7))
  check "sixel: partial band" (size (dec "A") == Just (1, 2))
  check "sixel: trailing - adds no rows" (size (dec "~-") == Just (1, 6))
  check "sixel: - returns to column 0" (size (dec "~~~-~") == Just (3, 12))
  let ovr = dec "#1;2;100;0;0~~$#2;2;0;100;0~"
  check "sixel: $ returns to column 0 and overdraws"
    (fmap (\im -> (px im 0 3, px im 1 3)) (either (const Nothing) Just ovr)
       == Just (green, red))
  let band2 = dec "#1;2;100;0;0~-#2;2;0;0;100@"
  check "sixel: second band pixels"
    (fmap (\im -> (px im 0 5, px im 0 6)) (either (const Nothing) Just band2)
       == Just (red, blue))

  -- ignored bytes
  check "sixel: CR/LF and controls ignored" (size (dec "~\r\n\t~\x07~") == Just (3, 6))
  check "sixel: unknown bytes ignored" (size (dec "~ %&'()*+,./:<=>~") == Just (2, 6))

colourTests :: (String -> Bool -> IO ()) -> IO ()
colourTests check = do
  let one b = either (const Nothing) (\im -> Just (px im 0 0)) (dec b)
  check "sixel: HLS hue 120 = red" (one "#3;1;120;50;100~" == Just red)
  check "sixel: HLS hue 240 = green" (one "#3;1;240;50;100~" == Just green)
  check "sixel: HLS hue 0 = blue" (one "#3;1;0;50;100~" == Just blue)
  check "sixel: HLS hue 360 = blue" (one "#3;1;360;50;100~" == Just blue)
  check "sixel: HLS hue 180 = yellow" (one "#3;1;180;50;100~" == Just (255, 255, 0, 255))
  check "sixel: HLS hue 60 = magenta" (one "#3;1;60;50;100~" == Just (255, 0, 255, 255))
  check "sixel: HLS lightness 100 = white" (one "#3;1;77;100;40~" == Just (255, 255, 255, 255))
  check "sixel: HLS lightness 0 = black" (one "#3;1;77;0;40~" == Just (0, 0, 0, 255))
  check "sixel: HLS saturation 0 = grey" (one "#3;1;200;20;0~" == Just (51, 51, 51, 255))
  check "sixel: RGB percent" (one "#7;2;0;50;100~" == Just (0, 128, 255, 255))
  check "sixel: RGB percent clamped" (one "#7;2;250;0;0~" == Just red)
  check "sixel: VT340 default register 2" (one "#2~" == Just (204, 33, 33, 255))
  check "sixel: VT340 default register 15" (one "#15~" == Just (204, 204, 204, 255))
  check "sixel: initial colour is register 0 (black)" (one "~" == Just (0, 0, 0, 255))
  check "sixel: register above 15 defaults to black" (one "#40~" == Just (0, 0, 0, 255))
  check "sixel: definition selects" (one "#9;2;100;0;0~" == Just red)
  check "sixel: #Pc;Pu (2 params) only selects" (one "#2;2~" == Just (204, 33, 33, 255))
  check "sixel: unknown Pu only selects" (one "#2;7;1;2;3~" == Just (204, 33, 33, 255))
  check "sixel: register index wraps (1024 + 2)" (one "#1026~" == Just (204, 33, 33, 255))
  check "sixel: huge register index is harmless" (one "#99999999999999;2;100;0;0~" == Just red)
  -- pixels store the colour, not the register
  case dec "#5;2;100;0;0~#5;2;0;100;0~" of
    Left _ -> check "sixel: redefinition decodes" False
    Right im -> check "sixel: redefinition does not recolour drawn pixels"
                  (px im 0 0 == red && px im 1 0 == green)

rasterTests :: (String -> Bool -> IO ()) -> IO ()
rasterTests check = do
  let big = dec "\"1;1;10;20#1;2;100;0;0~"
  check "sixel: raster larger than drawn sets the size" (size big == Just (10, 20))
  check "sixel: undrawn area is the background"
    (either (const False) (\im -> px im 5 15 == bgPx && px im 0 0 == red) big)
  check "sixel: raster alone gives a background image"
    (either (const False) (\im -> (sxW im, sxH im) == (4, 3) && all (== bgPx) (pixels im))
            (dec "\"1;1;4;3"))
  check "sixel: drawn beyond a smaller raster grows" (size (dec "\"1;1;1;1!4~") == Just (4, 6))
  check "sixel: raster with only Ph" (size (dec "\"1;1;7~") == Just (7, 6))
  check "sixel: raster aspect ignored" (size (dec "\"2;1;3;4~") == Just (3, 6))
  -- transparency
  let topts = opts { soTransparent = True }
  case decodeSixel topts "\"1;1;2;6#1;2;100;0;0@" of
    Left _ -> check "sixel: transparent decodes" False
    Right im -> do
      check "sixel: transparent: drawn pixel opaque" (px im 0 0 == red)
      check "sixel: transparent: unset bit is alpha 0" (px im 0 1 == (0, 0, 0, 0))
      check "sixel: transparent: undrawn column is alpha 0" (px im 1 3 == (0, 0, 0, 0))
  case dec "\"1;1;2;6#1;2;100;0;0@" of
    Left _ -> check "sixel: opaque decodes" False
    Right im -> check "sixel: opaque: unset pixels are the background"
                  (px im 0 1 == bgPx && px im 1 3 == bgPx)

capTests :: (String -> Bool -> IO ()) -> IO ()
capTests check = do
  check "sixel: empty body is Left" (isLeft' (dec ""))
  check "sixel: controls only is Left" (isLeft' (dec "\r\n\r\n"))
  check "sixel: no pixel set and no raster is Left" (isLeft' (dec "!5?"))
  check "sixel: zero raster is Left" (isLeft' (dec "\"1;1;0;0"))
  check "sixel: huge repeat is Left" (isLeft' (dec "!999999999~"))
  check "sixel: huge repeat digits saturate" (isLeft' (dec (BC.pack ("!" ++ replicate 5000 '9' ++ "~"))))
  check "sixel: width just over the cap is Left"
    (isLeft' (dec (BC.pack ("~!" ++ show maxSixelDim ++ "~"))))
  check "sixel: width at the cap is fine"
    (size (decodeSixel opts { soMaxPixels = 100000000 } (BC.pack ("!" ++ show maxSixelDim ++ "~")))
       == Just (maxSixelDim, 6))
  check "sixel: huge declared raster is Left" (isLeft' (dec "\"1;1;99999;99999~"))
  check "sixel: declared raster over soMaxPixels is Left" (isLeft' (dec "\"1;1;5000;5000~"))
  check "sixel: drawn over soMaxPixels is Left"
    (isLeft' (decodeSixel opts { soMaxPixels = 100 } "!20~"))
  check "sixel: at soMaxPixels is fine"
    (size (decodeSixel opts { soMaxPixels = 120 } "!20~") == Just (20, 6))
  check "sixel: too many bands is Left"
    (isLeft' (dec (BC.pack (concat (replicate 2000 "-") ++ "~"))))
  check "sixel: many empty bands then nothing is Left"
    (isLeft' (dec (BC.pack (replicate 100000 '-'))))
  -- painting work is bounded: the same 10000-wide band repainted 200000
  -- times would be 1.2e10 stores
  let overdraw = BS.concat ("\"1;1;10000;6" : replicate 200000 "!10000~$")
  r <- try (evaluate (isLeft' (decodeSixel opts { soMaxPixels = 100000000 } overdraw)))
  check "sixel: unbounded overdraw is Left"
    (either (\(_ :: SomeException) -> False) id r)
  -- a little overdraw is fine
  check "sixel: modest overdraw decodes"
    (size (dec (BS.concat (replicate 8 "!50~$"))) == Just (50, 6))

-- | Random bodies over the sixel alphabet: never an exception, and every
-- Right is well formed and within the caps.
fuzzTests :: (String -> Bool -> IO ()) -> IO ()
fuzzTests check = do
  let alphabet = BC.pack "0123456789;;;!!##$-\"~?@A_^`ab\r\n\x1b"
      lcg :: Word32 -> Word32
      lcg s = s * 1664525 + 1013904223
      body seed n = BS.pack (go seed n)
        where go _ 0 = []
              go s k = let s' = lcg s
                           i = fromIntegral ((s' `shiftR` 16) .&. 0x7fff)
                                 `mod` BS.length alphabet
                       in BS.index alphabet i : go s' (k - 1 :: Int)
  results <- mapM (\seed -> do
                     let b = body (fromIntegral seed) (50 + seed * 7)
                         o = opts { soMaxPixels = 1000000, soTransparent = odd seed }
                     try (evaluate (case decodeSixel o b of
                                      Left e -> length e > 0
                                      Right im -> wellFormed im && sxW im * sxH im <= 1000000
                                                  && sxW im <= maxSixelDim && sxH im <= maxSixelDim)))
                  [1 .. 300 :: Int]
  check "sixel: fuzz never throws, Rights are well formed"
    (all (either (\(_ :: SomeException) -> False) id) results)

-- | The ImageMagick fixture decodes to the PNG it was made from, exactly.
roundTripTests :: (String -> Bool -> IO ()) -> IO ()
roundTripTests check = do
  png <- BS.readFile "test/data/sixel/pal.png"
  six <- BS.readFile "test/data/sixel/pal.six"
  case (decodeImage png, decodeSixel opts (dcsBody six)) of
    (Right img, Right im) -> do
      check "sixel: magick round trip size"
        ((sxW im, sxH im) == (imgW img, imgH img) && (sxW im, sxH im) == (37, 23))
      check "sixel: magick round trip pixels exact"
        (BS.unpack (sxRGBA im) == U.elems (imgPix img))
    (Left e, _) -> check ("sixel: fixture png decodes (" ++ e ++ ")") False
    (_, Left e) -> check ("sixel: fixture sixel decodes (" ++ e ++ ")") False

-- | Strip @ESC P params q@ and a trailing @ESC \\@.
dcsBody :: BS.ByteString -> BS.ByteString
dcsBody bs =
  let afterQ = BS.drop 1 (BC.dropWhile (/= 'q') bs)
  in if "\x1b\\" `BS.isSuffixOf` afterQ then BS.take (BS.length afterQ - 2) afterQ else afterQ
