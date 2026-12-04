{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Unit tests for "Cmedit.ImageTransform" (exact 90°/180° rotations,
-- horizontal/vertical flips, separable Lanczos-3/Mitchell resize with
-- premultiplied alpha, aspect helpers, hostile-input bounds, and worker-count
-- determinism). Spec.hs calls 'imageTransformSpec' with its own @check@.
-- The test suite runs at -O0, so images here are small (<= 64x64, or tiny 1D strips).
module ImageTransformSpec (imageTransformSpec) where

import Data.Array.Unboxed (UArray, bounds, listArray, (!))
import Data.Bits ((.&.), shiftL, shiftR, xor)
import Data.Either (isLeft, isRight)
import Data.List (foldl')
import Data.Word (Word8, Word32)

import Cmedit.Image (Image(..), maxDim, maxPixels)
import Cmedit.ImageTransform
  ( Turn(..)
  , TransformOp(..)
  , inverseTurn
  , applyTurn
  , applyTurnWith
  , maxUpscaleFactor
  , maxDownscaleFactor
  , resize
  , resizeWith
  , fitAspect
  , scalePercent
  , transformCost
  , transformSyncCostMax
  )

imageTransformSpec :: (String -> Bool -> IO ()) -> IO ()
imageTransformSpec check = do
  turnTests check
  resizeTests check
  aspectTests check
  hostileTests check
  determinismTests check
  costTests check

------------------------------------------------------------------------------
-- Helpers

mkImg :: Int -> Int -> (Int -> Int -> (Word8, Word8, Word8, Word8)) -> Image
mkImg w h f = Image w h "TEST" $ listArray (0, w * h * 4 - 1)
  [ c
  | y <- [0 .. h - 1]
  , x <- [0 .. w - 1]
  , let (r, g, b, a) = f x y
  , c <- [r, g, b, a]
  ]

solidImg :: Int -> Int -> (Word8, Word8, Word8, Word8) -> Image
solidImg w h rgba = mkImg w h (\_ _ -> rgba)

-- Deterministic pseudo-random RGBA image (with varying alpha when withAlpha is True).
noiseImg :: Int -> Int -> Word32 -> Bool -> Image
noiseImg w h seed0 withAlpha = Image w h "NOISE" $ listArray (0, w * h * 4 - 1) (go (w * h) seed0)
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
          a  = if withAlpha then fromIntegral ((s1 `shiftR` 24) .&. 0xFF) else 255
      in r : g : b : a : go (n - 1) s1

pxAt :: Image -> Int -> Int -> (Word8, Word8, Word8, Word8)
pxAt img x y =
  let o = (y * imgW img + x) * 4
      p = imgPix img
  in (p ! o, p ! (o + 1), p ! (o + 2), p ! (o + 3))

imgExact :: Image -> Image -> Bool
imgExact a b =
  imgW a == imgW b && imgH a == imgH b && imgFmt a == imgFmt b
  && bounds (imgPix a) == bounds (imgPix b)
  && let (lo, hi) = bounds (imgPix a)
     in all (\i -> imgPix a ! i == imgPix b ! i) [lo .. hi]

expectRight :: Either String a -> (a -> Bool) -> Bool
expectRight (Right x) p = p x
expectRight (Left _)  _ = False

applyChain :: [Turn] -> Image -> Either String Image
applyChain []     img = Right img
applyChain (t:ts) img = applyTurn t img >>= applyChain ts

allTurns :: [Turn]
allTurns = [minBound .. maxBound]

------------------------------------------------------------------------------
-- Exact turn and flip tests

turnTests :: (String -> Bool -> IO ()) -> IO ()
turnTests check = do
  -- Hand-computed 3x2 image:
  --   A B C
  --   D E F
  let pA = (10, 20, 30, 255)
      pB = (40, 50, 60, 200)
      pC = (70, 80, 90, 150)
      pD = (100, 110, 120, 100)
      pE = (130, 140, 150, 50)
      pF = (160, 170, 180, 0)
      fromGrid rows =
        let h = length rows
            w = length (head rows)
        in mkImg w h (\x y -> (rows !! y) !! x)
      img3x2 = fromGrid [[pA, pB, pC], [pD, pE, pF]]
      expCW  = fromGrid [[pD, pA], [pE, pB], [pF, pC]]
      expCCW = fromGrid [[pC, pF], [pB, pE], [pA, pD]]
      exp180 = fromGrid [[pF, pE, pD], [pC, pB, pA]]
      expFH  = fromGrid [[pC, pB, pA], [pF, pE, pD]]
      expFV  = fromGrid [[pD, pE, pF], [pA, pB, pC]]

  check "turn 3x2 CW exact"  (expectRight (applyTurn TurnCW  img3x2) (imgExact expCW))
  check "turn 3x2 CCW exact" (expectRight (applyTurn TurnCCW img3x2) (imgExact expCCW))
  check "turn 3x2 180 exact" (expectRight (applyTurn Turn180 img3x2) (imgExact exp180))
  check "turn 3x2 FlipH exact" (expectRight (applyTurn FlipH img3x2) (imgExact expFH))
  check "turn 3x2 FlipV exact" (expectRight (applyTurn FlipV img3x2) (imgExact expFV))

  -- Dimensions swap for 90-degree turns and stay for 180/flips.
  check "turn CW swaps dims"    (expectRight (applyTurn TurnCW  img3x2) (\r -> imgW r == 2 && imgH r == 3))
  check "turn CCW swaps dims"   (expectRight (applyTurn TurnCCW img3x2) (\r -> imgW r == 2 && imgH r == 3))
  check "turn 180 keeps dims"   (expectRight (applyTurn Turn180 img3x2) (\r -> imgW r == 3 && imgH r == 2))
  check "turn FlipH keeps dims" (expectRight (applyTurn FlipH   img3x2) (\r -> imgW r == 3 && imgH r == 2))
  check "turn FlipV keeps dims" (expectRight (applyTurn FlipV   img3x2) (\r -> imgW r == 3 && imgH r == 2))

  -- Hand-computed 1x4 vertical strip and 4x1 horizontal strip.
  let strip1x4 = fromGrid [[pA], [pB], [pC], [pD]]
      strip4x1 = fromGrid [[pA, pB, pC, pD]]
  check "turn 1x4 CW -> 4x1 reversed"
    (expectRight (applyTurn TurnCW strip1x4) (imgExact (fromGrid [[pD, pC, pB, pA]])))
  check "turn 1x4 CCW -> 4x1"
    (expectRight (applyTurn TurnCCW strip1x4) (imgExact (fromGrid [[pA, pB, pC, pD]])))
  check "turn 1x4 180 -> 1x4 reversed"
    (expectRight (applyTurn Turn180 strip1x4) (imgExact (fromGrid [[pD], [pC], [pB], [pA]])))
  check "turn 1x4 FlipH identity"
    (expectRight (applyTurn FlipH strip1x4) (imgExact strip1x4))
  check "turn 1x4 FlipV reversed"
    (expectRight (applyTurn FlipV strip1x4) (imgExact (fromGrid [[pD], [pC], [pB], [pA]])))
  check "turn 4x1 CW -> 1x4"
    (expectRight (applyTurn TurnCW strip4x1) (imgExact (fromGrid [[pA], [pB], [pC], [pD]])))
  check "turn 4x1 CCW -> 1x4 reversed"
    (expectRight (applyTurn TurnCCW strip4x1) (imgExact (fromGrid [[pD], [pC], [pB], [pA]])))

  -- 1x1 image is identity for every turn.
  let img1x1 = solidImg 1 1 (12, 34, 56, 78)
  check "turn 1x1 identity for all turns"
    (all (\t -> expectRight (applyTurn t img1x1) (imgExact img1x1)) allTurns)

  -- Non-square tile-crossing image (41x37 > 32x32 tile): every turn followed by
  -- its inverse is the bit-exact identity.
  let img41x37 = noiseImg 41 37 0xDEADBEEF True
  mapM_ (\t ->
    check ("turn inverse round-trip " ++ show t)
      (expectRight (applyChain [t, inverseTurn t] img41x37) (imgExact img41x37)))
    allTurns

  -- Group identities: 4x CW = id, 4x CCW = id, 2x FlipH = id, 2x FlipV = id,
  -- 2x CW = 180, FlipH then FlipV = 180.
  check "turn 4x CW is identity"
    (expectRight (applyChain [TurnCW, TurnCW, TurnCW, TurnCW] img41x37) (imgExact img41x37))
  check "turn 4x CCW is identity"
    (expectRight (applyChain [TurnCCW, TurnCCW, TurnCCW, TurnCCW] img41x37) (imgExact img41x37))
  check "turn 2x FlipH is identity"
    (expectRight (applyChain [FlipH, FlipH] img41x37) (imgExact img41x37))
  check "turn 2x FlipV is identity"
    (expectRight (applyChain [FlipV, FlipV] img41x37) (imgExact img41x37))
  check "turn 2x CW == Turn180" $
    case (applyChain [TurnCW, TurnCW] img41x37, applyTurn Turn180 img41x37) of
      (Right a, Right b) -> imgExact a b
      _                  -> False
  check "turn FlipH . FlipV == Turn180" $
    case (applyChain [FlipH, FlipV] img41x37, applyTurn Turn180 img41x37) of
      (Right a, Right b) -> imgExact a b
      _                  -> False

------------------------------------------------------------------------------
-- Resize tests

resizeTests :: (String -> Bool -> IO ()) -> IO ()
resizeTests check = do
  -- Same size is exact identity (both opaque and alpha).
  let imgOp = noiseImg 23 19 0x12345678 False
      imgAl = noiseImg 23 19 0x87654321 True
  check "resize same size opaque identity"
    (expectRight (resize 23 19 imgOp) (imgExact imgOp))
  check "resize same size alpha identity"
    (expectRight (resize 23 19 imgAl) (imgExact imgAl))

  -- Downscaling a constant image stays constant (opaque and semi-transparent).
  let cOp = solidImg 40 30 (42, 137, 201, 255)
      cAl = solidImg 40 30 (200, 100, 50, 128)
      allPxEq rgba r =
        all (\y -> all (\x -> pxAt r x y == rgba) [0 .. imgW r - 1]) [0 .. imgH r - 1]
  check "resize downscale constant opaque (2x)"
    (expectRight (resize 20 15 cOp) (\r -> imgW r == 20 && imgH r == 15 && allPxEq (42, 137, 201, 255) r))
  check "resize downscale constant opaque (non-integer)"
    (expectRight (resize 13 11 cOp) (\r -> imgW r == 13 && imgH r == 11 && allPxEq (42, 137, 201, 255) r))
  check "resize downscale constant alpha"
    (expectRight (resize 17 13 cAl) (\r -> imgW r == 17 && imgH r == 13 && allPxEq (200, 100, 50, 128) r))
  check "resize upscale constant opaque"
    (expectRight (resize 55 45 cOp) (allPxEq (42, 137, 201, 255)))
  check "resize upscale constant alpha"
    (expectRight (resize 55 45 cAl) (allPxEq (200, 100, 50, 128)))

  -- 2x downscale of a 64x64 1-pixel checkerboard comes out ~mid-grey.
  let checker = mkImg 64 64 $ \x y ->
        let v = if even (x + y) then 0 else 255 in (v, v, v, 255)
  check "resize 2x downscale checkerboard interior ~128" $
    expectRight (resize 32 32 checker) $ \r ->
      let interiorOk = all (\y -> all (\x ->
            let (cr, cg, cb, ca) = pxAt r x y
            in abs (fromIntegral cr - 128 :: Int) <= 2
               && cr == cg && cg == cb && ca == 255
            ) [3 .. 28]) [3 .. 28]
          -- Whole-image mean should also be very close to 127.5.
          n = imgW r * imgH r
          sumR = foldl' (\acc i -> acc + fromIntegral (imgPix r ! (i * 4))) (0 :: Int) [0 .. n - 1]
          meanR = fromIntegral sumR / fromIntegral n :: Double
      in imgW r == 32 && imgH r == 32 && interiorOk && abs (meanR - 127.5) <= 1.0

  -- Upscale preserves corner colours:
  -- 1) 2x2 with four distinct primary corners upscaled 3x to 6x6.
  let corners2x2 = mkImg 2 2 $ \x y -> case (x, y) of
        (0, 0) -> (255, 0, 0, 255)
        (1, 0) -> (0, 255, 0, 255)
        (0, 1) -> (0, 0, 255, 255)
        _      -> (255, 255, 255, 255)
  check "resize upscale 2x2->6x6 preserves corners" $
    expectRight (resize 6 6 corners2x2) $ \r ->
      pxAt r 0 0 == (255, 0, 0, 255)
      && pxAt r 5 0 == (0, 255, 0, 255)
      && pxAt r 0 5 == (0, 0, 255, 255)
      && pxAt r 5 5 == (255, 255, 255, 255)

  -- 2) 8x8 four-quadrant image with non-extreme colours upscaled 3x to 24x24.
  let quad8x8 = mkImg 8 8 $ \x y ->
        if x < 4
          then if y < 4 then (200, 40, 60, 255) else (50, 180, 90, 255)
          else if y < 4 then (70, 90, 210, 255) else (220, 190, 80, 255)
  check "resize upscale 8x8->24x24 preserves quadrant corners" $
    expectRight (resize 24 24 quad8x8) $ \r ->
      pxAt r 0  0  == (200, 40, 60, 255)
      && pxAt r 23 0  == (70, 90, 210, 255)
      && pxAt r 0  23 == (50, 180, 90, 255)
      && pxAt r 23 23 == (220, 190, 80, 255)

  -- Half-transparent edge gets NO dark fringe (both downscale and upscale).
  -- Left half opaque white (255,255,255,255), right half transparent black (0,0,0,0).
  let edgeWhite = mkImg 32 16 $ \x _ ->
        if x < 16 then (255, 255, 255, 255) else (0, 0, 0, 0)
      noDarkFringeWhite r =
        let pxs = [ pxAt r x y | y <- [0 .. imgH r - 1], x <- [0 .. imgW r - 1] ]
            hasSemi = any (\(_, _, _, a) -> a > 0 && a < 255) pxs
            allClean = all (\(cr, cg, cb, a) -> a == 0 || (cr >= 254 && cg >= 254 && cb >= 254)) pxs
        in hasSemi && allClean
  check "resize downscale white/transparent edge no dark fringe"
    (expectRight (resize 15 8 edgeWhite) noDarkFringeWhite)
  check "resize upscale white/transparent edge no dark fringe"
    (expectRight (resize 64 32 edgeWhite) noDarkFringeWhite)

  -- Semi-transparent coloured edge: (200, 100, 50, 128) next to (0, 0, 0, 0).
  let edgeSemi = mkImg 32 16 $ \x _ ->
        if x < 16 then (200, 100, 50, 128) else (0, 0, 0, 0)
      noDarkFringeSemi r =
        let pxs = [ pxAt r x y | y <- [0 .. imgH r - 1], x <- [0 .. imgW r - 1] ]
            hasBlended = any (\(_, _, _, a) -> a > 0 && a < 128) pxs
            allClean = all (\(cr, cg, cb, a) ->
              a == 0 || (abs (fromIntegral cr - 200 :: Int) <= 1
                         && abs (fromIntegral cg - 100 :: Int) <= 1
                         && abs (fromIntegral cb - 50  :: Int) <= 1)) pxs
        in hasBlended && allClean
  check "resize downscale semi-transparent edge no dark fringe"
    (expectRight (resize 15 8 edgeSemi) noDarkFringeSemi)
  check "resize upscale semi-transparent edge no dark fringe"
    (expectRight (resize 64 32 edgeSemi) noDarkFringeSemi)

  -- Single-axis resize keeps the unchanged axis exact (no cross-axis blur).
  let hStripes = mkImg 16 16 $ \_ y ->
        if even y then (240, 10, 20, 255) else (10, 240, 20, 255)
      vStripes = mkImg 16 16 $ \x _ ->
        if even x then (240, 10, 20, 255) else (10, 240, 20, 255)
  check "resize X-only keeps Y axis exact" $
    expectRight (resize 32 16 hStripes) $ \r ->
      all (\y -> all (\x -> pxAt r x y == pxAt hStripes 0 y) [0 .. 31]) [0 .. 15]
  check "resize Y-only keeps X axis exact" $
    expectRight (resize 16 32 vStripes) $ \r ->
      all (\y -> all (\x -> pxAt r x y == pxAt vStripes x 0) [0 .. 15]) [0 .. 15]

  -- 1xN and Nx1 resizes work cleanly.
  let s1x8 = solidImg 1 8 (90, 140, 190, 255)
      s8x1 = solidImg 8 1 (90, 140, 190, 255)
  check "resize 1x8 -> 4x4"
    (expectRight (resize 4 4 s1x8) (\r -> imgW r == 4 && imgH r == 4 && allPxEq (90, 140, 190, 255) r))
  check "resize 8x1 -> 4x4"
    (expectRight (resize 4 4 s8x1) (\r -> imgW r == 4 && imgH r == 4 && allPxEq (90, 140, 190, 255) r))

  -- Streaming 2-row fallback (vertical taps > 64) on tiny 1x130 strips (130 px).
  let tallOp = solidImg 1 130 (33, 144, 211, 255)
      tallAl = solidImg 1 130 (33, 144, 211, 160)
  check "resize streaming fallback constant opaque (1x130 -> 1x2)"
    (expectRight (resize 1 2 tallOp) (\r -> imgW r == 1 && imgH r == 2 && allPxEq (33, 144, 211, 255) r))
  check "resize streaming fallback constant alpha (1x130 -> 1x2)"
    (expectRight (resize 1 2 tallAl) (\r -> imgW r == 1 && imgH r == 2 && allPxEq (33, 144, 211, 160) r))

------------------------------------------------------------------------------
-- Aspect-ratio and percent dialog helper tests

aspectTests :: (String -> Bool -> IO ()) -> IO ()
aspectTests check = do
  check "fitAspect Left exact 2:1"       (fitAspect (100, 50) (Left 200) == (200, 100))
  check "fitAspect Right exact 2:1"      (fitAspect (100, 50) (Right 25) == (50, 25))
  check "fitAspect Left identity"        (fitAspect (1280, 1014) (Left 1280) == (1280, 1014))
  check "fitAspect Right identity"       (fitAspect (1280, 1014) (Right 1014) == (1280, 1014))
  check "fitAspect half-up 1.5 -> 2"     (fitAspect (2, 1) (Left 3) == (3, 2))
  check "fitAspect round 1.25 -> 1"      (fitAspect (4, 1) (Left 5) == (5, 1))
  check "fitAspect round 1.75 -> 2"      (fitAspect (4, 1) (Left 7) == (7, 2))
  check "fitAspect min 1 on tiny"        (fitAspect (1000, 10) (Left 1) == (1, 1))
  check "fitAspect min 1 on zero"        (fitAspect (100, 50) (Left 0) == (1, 1))
  check "fitAspect neg Right keeps ratio"(fitAspect (100, 50) (Right (-10)) == (2, 1))
  check "fitAspect min 1 on neg Right"   (fitAspect (10, 1000) (Right (-10)) == (1, 1))
  check "fitAspect zero orig dims"       (fitAspect (0, 0) (Left 5) == (5, 5))
  check "fitAspect no overflow" $
    let (w, h) = fitAspect (1, 100) (Left maxBound)
    in w == maxBound && h > 0

  check "scalePercent 100%"          (scalePercent (100, 50) 100.0 == (100, 50))
  check "scalePercent 50%"           (scalePercent (100, 50) 50.0  == (50, 25))
  check "scalePercent 200%"          (scalePercent (100, 50) 200.0 == (200, 100))
  check "scalePercent half-up"       (scalePercent (101, 3) 50.0   == (51, 2))
  check "scalePercent min 1 tiny"    (scalePercent (100, 50) 0.1   == (1, 1))
  check "scalePercent min 1 zero"    (scalePercent (100, 50) 0.0   == (1, 1))
  check "scalePercent min 1 neg"     (scalePercent (100, 50) (-25) == (1, 1))
  check "scalePercent min 1 NaN"     (scalePercent (100, 50) (0.0 / 0.0) == (1, 1))

------------------------------------------------------------------------------
-- Hostile-input validation tests

hostileTests :: (String -> Bool -> IO ()) -> IO ()
hostileTests check = do
  let ok4 = solidImg 4 4 (10, 20, 30, 255)
      emptyArr = listArray (0, -1) [] :: UArray Int Word8
      shortArr = listArray (0, 4 * 4 * 4 - 2) (repeat 0) :: UArray Int Word8
      longArr  = listArray (0, 4 * 4 * 4)     (repeat 0) :: UArray Int Word8
      offArr   = listArray (1, 4 * 4 * 4)     (repeat 0) :: UArray Int Word8

  -- Zero and negative source sizes.
  check "hostile turn zero width"     (isLeft (applyTurn TurnCW (Image 0 4 "T" emptyArr)))
  check "hostile turn negative height"(isLeft (applyTurn TurnCW (Image 4 (-1) "T" emptyArr)))
  check "hostile resize zero src"     (isLeft (resize 4 4 (Image 0 4 "T" emptyArr)))
  check "hostile resize neg src"      (isLeft (resize 4 4 (Image (-2) 4 "T" emptyArr)))

  -- Zero and negative target sizes.
  check "hostile resize zero dst w"   (isLeft (resize 0 4 ok4))
  check "hostile resize zero dst h"   (isLeft (resize 4 0 ok4))
  check "hostile resize neg dst w"    (isLeft (resize (-4) 4 ok4))
  check "hostile resize neg dst h"    (isLeft (resize 4 (-4) ok4))

  -- Wrong array bounds.
  check "hostile turn short array"    (isLeft (applyTurn TurnCW (Image 4 4 "T" shortArr)))
  check "hostile turn long array"     (isLeft (applyTurn FlipH  (Image 4 4 "T" longArr)))
  check "hostile turn nonzero lo"     (isLeft (applyTurn FlipV  (Image 4 4 "T" offArr)))
  check "hostile resize short array"  (isLeft (resize 2 2 (Image 4 4 "T" shortArr)))
  check "hostile resize long array"   (isLeft (resize 2 2 (Image 4 4 "T" longArr)))
  check "hostile resize nonzero lo"   (isLeft (resize 2 2 (Image 4 4 "T" offArr)))

  -- Oversize / overflow target dimensions.
  check "hostile resize > maxPixels"  (isLeft (resize 10000 5000 ok4))
  check "hostile resize overflow mul" (isLeft (resize maxBound 2 ok4))
  check "hostile resize huge dims"    (isLeft (resize (maxPixels + 1) 1 ok4))
  check "hostile turn huge src dims"  (isLeft (applyTurn TurnCW (Image maxBound 2 "T" emptyArr)))

  -- Extreme scale factors (up and down).
  let maxUpW = 4 * maxUpscaleFactor
  check "resize exact maxUpscaleFactor allowed" (isRight (resize maxUpW 4 ok4))
  check "hostile resize > maxUpscaleFactor X"   (isLeft (resize (maxUpW + 1) 4 ok4))
  check "hostile resize > maxUpscaleFactor Y"   (isLeft (resize 4 (maxUpW + 1) ok4))

  let stripOk  = solidImg maxDownscaleFactor 1 (50, 60, 70, 255)
      stripBad = solidImg (maxDownscaleFactor + 1) 1 (50, 60, 70, 255)
  check "resize exact maxDownscaleFactor allowed" (isRight (resize 1 1 stripOk))
  check "hostile resize > maxDownscaleFactor"     (isLeft (resize 1 1 stripBad))

  -- One side past Image.maxDim is refused even when the area is small (the
  -- decoders never produce such a picture, so neither may Resize).
  let strip = solidImg 4000 1 (50, 60, 70, 255)
  check "resize: a side past maxDim is refused"
    (isLeft (resize (maxDim + 1) 2 strip) && isLeft (resize 2 (maxDim + 1) (solidImg 1 4000 (1, 2, 3, 255))))
  check "resize: a side of exactly maxDim is allowed (extreme aspect, small area)"
    (case resize maxDim 1 (solidImg 2500 1 (50, 60, 70, 255)) of
       Right o -> imgW o == maxDim && imgH o == 1
                  && bounds (imgPix o) == (0, maxDim * 4 - 1)
                  && all (\i -> imgPix o ! i == 60) [1, 4 * 9999 + 1, 4 * (maxDim - 1) + 1]
       Left _ -> False)
  check "resize: a tall 1-pixel strip resamples (vertical axis, extreme aspect)"
    (case resize 1 maxDim (solidImg 1 2500 (9, 8, 7, 255)) of
       Right o -> imgH o == maxDim && imgPix o ! (4 * (maxDim - 1)) == 9
       Left _ -> False)

------------------------------------------------------------------------------
-- Determinism across worker counts 1 and 4

determinismTests :: (String -> Bool -> IO ()) -> IO ()
determinismTests check = do
  let imgOp = noiseImg 48 37 0xCAFEBABE False
      imgAl = noiseImg 48 37 0xFEEDFACE True
      tallNoise = noiseImg 3 140 0x13572468 True
      sameEither a b = case (a, b) of
        (Right x, Right y) -> imgExact x y
        _                  -> False

  mapM_ (\t ->
    check ("determinism turn 1 vs 4 workers: " ++ show t)
      (sameEither (applyTurnWith 1 t imgAl) (applyTurnWith 4 t imgAl)))
    allTurns

  check "determinism resize opaque downscale 1 vs 4"
    (sameEither (resizeWith 1 23 17 imgOp) (resizeWith 4 23 17 imgOp))
  check "determinism resize opaque upscale 1 vs 4"
    (sameEither (resizeWith 1 64 53 imgOp) (resizeWith 4 64 53 imgOp))
  check "determinism resize alpha downscale 1 vs 4"
    (sameEither (resizeWith 1 23 17 imgAl) (resizeWith 4 23 17 imgAl))
  check "determinism resize alpha upscale 1 vs 4"
    (sameEither (resizeWith 1 64 53 imgAl) (resizeWith 4 64 53 imgAl))
  check "determinism resize X-only 1 vs 4"
    (sameEither (resizeWith 1 24 37 imgAl) (resizeWith 4 24 37 imgAl))
  check "determinism resize Y-only 1 vs 4"
    (sameEither (resizeWith 1 48 19 imgAl) (resizeWith 4 48 19 imgAl))
  check "determinism resize streaming fallback 1 vs 4"
    (sameEither (resizeWith 1 3 4 tallNoise) (resizeWith 4 3 4 tallNoise))

------------------------------------------------------------------------------
-- Cost estimation sanity tests

costTests :: (String -> Bool -> IO ()) -> IO ()
costTests check = do
  check "cost same-size resize is 0"
    (transformCost (1000, 1000) (OpResize 1000 1000) == 0)
  check "cost positive for turns"
    (all (\t -> transformCost (100, 100) (OpTurn t) > 0) allTurns)
  check "cost grows with image size"
    (transformCost (2000, 2000) (OpResize 1000 1000) > transformCost (200, 200) (OpResize 100 100))
  check "cost resize exceeds flip on same size"
    (transformCost (1000, 1000) (OpResize 500 500) > transformCost (1000, 1000) (OpTurn FlipV))
  check "cost threshold positive"
    (transformSyncCostMax > 0)
  check "cost overflow-safe on maxBound"
    (transformCost (maxBound, maxBound) (OpResize maxBound maxBound) >= 0)
