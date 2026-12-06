{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Unit tests for "Cmedit.ImageRetouch" (stroke masks, clone stamp,
-- gradient-domain Poisson healing brush, spot healing, patches and hostile
-- input bounds). Spec.hs calls 'imageRetouchSpec' with its own @check@.
-- The test suite runs at -O0, so images here are small (<= 64x64) except for
-- an O(1) cap-rejection check.
module ImageRetouchSpec (imageRetouchSpec) where

import Control.Monad (forM_)
import Control.Monad.ST (runST)

import Data.List (isInfixOf)
import Data.Array.ST (STUArray, newArray, runSTUArray)
import Data.Array.Unboxed (UArray, bounds, listArray, (!))
import Data.List (foldl')
import Data.Word (Word8)

import Cmedit.Geom (Pt(..))
import Cmedit.Image (Image(..))
import Cmedit.ImageRetouch
  ( Brush(..)
  , Mask(..)
  , Patch(..)
  , RetouchOp(..)
  , applyPatch
  , applyRetouch
  , clonePreview
  , extractPatch
  , maskEmpty
  , maxBrushRadius
  , maxHealBrushRadius
  , maxHealPixels
  , maxRetouchPixels
  , strokeBoxFits
  , retouchReadWriteRect
  , newLiveClonePreview
  , newLiveClonePreviewFrom
  , PixelSource(..)
  , extendLiveClonePreview
  , liveClonePreviewPatch
  , patchEmpty
  , sourceOffset
  , sourcePointAt
  , sourcePointForOffset
  , spotSourceOffset
  , strokeMask
  )

imageRetouchSpec :: (String -> Bool -> IO ()) -> IO ()
imageRetouchSpec check = do
  helperAndMaskTests check
  cloneTests check
  patchRoundTripTests check
  healTests check
  spotHealTests check
  boundsAndHostileTests check
  determinismTests check
  reviewFixTests check
  readWriteRectTests check

------------------------------------------------------------------------------
-- Image builders and metrics

mkImg :: Int -> Int -> (Int -> Int -> (Word8, Word8, Word8, Word8)) -> Image
mkImg w h f = Image w h "TEST" $ listArray (0, w * h * 4 - 1)
  [ c
  | y <- [0 .. h - 1]
  , x <- [0 .. w - 1]
  , let (r, g, b, a) = f x y
  , c <- [r, g, b, a]
  ]

solidImg :: Int -> Int -> Word8 -> Word8 -> Word8 -> Word8 -> Image
solidImg w h r g b a = mkImg w h (\_ _ -> (r, g, b, a))

pxAt :: Image -> Int -> Int -> (Word8, Word8, Word8, Word8)
pxAt (Image w _ _ pix) x y =
  let o = (y * w + x) * 4
  in (pix ! o, pix ! (o + 1), pix ! (o + 2), pix ! (o + 3))

imgEq :: Image -> Image -> Bool
imgEq (Image w1 h1 _ p1) (Image w2 h2 _ p2) =
  w1 == w2 && h1 == h2 && bounds p1 == bounds p2
  && all (\i -> p1 ! i == p2 ! i) [0 .. w1 * h1 * 4 - 1]

-- Mean absolute RGB error between two images over a rectangular region.
regionRgbMae :: Image -> Image -> Int -> Int -> Int -> Int -> Double
regionRgbMae a b x0 y0 x1 y1 =
  let pts = [ (x, y) | y <- [y0 .. y1], x <- [x0 .. x1] ]
      tot = foldl' (\acc (x, y) ->
        let (r1, g1, b1, _) = pxAt a x y
            (r2, g2, b2, _) = pxAt b x y
            d = abs (fromIntegral r1 - fromIntegral r2 :: Int)
              + abs (fromIntegral g1 - fromIntegral g2 :: Int)
              + abs (fromIntegral b1 - fromIntegral b2 :: Int)
        in acc + d) 0 pts
  in fromIntegral tot / fromIntegral (max 1 (length pts * 3))

-- Maximum absolute RGB channel difference over a rectangular region.
regionRgbMaxErr :: Image -> Image -> Int -> Int -> Int -> Int -> Int
regionRgbMaxErr a b x0 y0 x1 y1 =
  foldl' (\acc (x, y) ->
    let (r1, g1, b1, _) = pxAt a x y
        (r2, g2, b2, _) = pxAt b x y
        dr = abs (fromIntegral r1 - fromIntegral r2 :: Int)
        dg = abs (fromIntegral g1 - fromIntegral g2 :: Int)
        db = abs (fromIntegral b1 - fromIntegral b2 :: Int)
    in max acc (max dr (max dg db))) 0 [ (x, y) | y <- [y0 .. y1], x <- [x0 .. x1] ]

isLeft :: Either a b -> Bool
isLeft (Left _) = True
isLeft _        = False

clampW8 :: Int -> Word8
clampW8 v
  | v <= 0    = 0
  | v >= 255  = 255
  | otherwise = fromIntegral v

------------------------------------------------------------------------------
-- Helpers and stroke masks

helperAndMaskTests :: (String -> Bool -> IO ()) -> IO ()
helperAndMaskTests check = do
  let off = sourceOffset (Pt 10 20) (Pt 30 5)
  check "retouch sourceOffset" (off == (-20, 15))
  check "retouch sourcePointForOffset" (sourcePointForOffset off (Pt 30 5) == Pt 10 20)
  check "retouch sourcePointAt OpClone" (sourcePointAt (OpClone off) (Pt 30 5) == Just (Pt 10 20))
  check "retouch sourcePointAt OpHeal"  (sourcePointAt (OpHeal off)  (Pt 30 5) == Just (Pt 10 20))
  check "retouch sourcePointAt OpSpot"  (sourcePointAt OpSpot        (Pt 30 5) == Nothing)

  -- Hard brush interior coverage = 255, outside = 0.
  case strokeMask (Brush 5.0 1.0) [Pt 16.5 16.5] (32, 32) of
    Left _ -> check "retouch hard mask builds" False
    Right m@(Mask mx my mw mh cov) -> do
      let covAt x y
            | x < mx || x >= mx + mw || y < my || y >= my + mh = 0
            | otherwise = cov ! ((y - my) * mw + (x - mx))
      check "retouch hard mask non-empty" (not (maskEmpty m))
      check "retouch hard mask centre full" (covAt 16 16 == 255)
      check "retouch hard mask inner ring full" (covAt 19 16 == 255 && covAt 16 13 == 255)
      check "retouch hard mask outside zero" (covAt 25 16 == 0 && covAt 16 25 == 0)

  -- Soft brush monotonicity: centre > mid > outer > outside.
  case strokeMask (Brush 8.0 0.0) [Pt 16.5 16.5] (32, 32) of
    Left _ -> check "retouch soft mask builds" False
    Right (Mask mx my mw mh cov) -> do
      let covAt x y
            | x < mx || x >= mx + mw || y < my || y >= my + mh = 0
            | otherwise = cov ! ((y - my) * mw + (x - mx))
          c0 = covAt 16 16
          c1 = covAt 19 16
          c2 = covAt 22 16
          c3 = covAt 26 16
      check "retouch soft mask monotone falloff" (c0 == 255 && c0 > c1 && c1 > c2 && c2 > c3 && c3 == 0)

  -- Multi-segment stroke covers the segment between endpoints cleanly.
  case strokeMask (Brush 2.5 1.0) [Pt 6.5 16.5, Pt 24.5 16.5] (32, 32) of
    Left _ -> check "retouch segment mask builds" False
    Right (Mask mx my mw mh cov) -> do
      let covAt x y
            | x < mx || x >= mx + mw || y < my || y >= my + mh = 0
            | otherwise = cov ! ((y - my) * mw + (x - mx))
      check "retouch segment mask covers midpoint"
        (covAt 6 16 == 255 && covAt 15 16 == 255 && covAt 24 16 == 255 && covAt 15 22 == 0)

  -- Stroke completely outside image yields empty mask and empty patches.
  case strokeMask (Brush 3.0 1.0) [Pt (-50) (-50)] (32, 32) of
    Right m -> check "retouch off-canvas mask is empty" (maskEmpty m)
    Left _  -> check "retouch off-canvas mask is empty" False

  let img = solidImg 16 16 10 20 30 255
  case applyRetouch img (Brush 3.0 1.0) [Pt 100 100] (OpClone (0, 0)) of
    Right (b, a) -> check "retouch off-canvas patches are empty" (patchEmpty b && patchEmpty a)
    Left _       -> check "retouch off-canvas patches are empty" False

------------------------------------------------------------------------------
-- Clone stamp tests

cloneTests :: (String -> Bool -> IO ()) -> IO ()
cloneTests check = do
  -- Patterned 48x48 image where every pixel has a unique colour.
  let pat = mkImg 48 48 $ \x y ->
        (fromIntegral (x * 5), fromIntegral (y * 5), fromIntegral ((x + y) * 2), 255)
      br  = Brush 6.0 1.0
      pts = [Pt 32.5 32.5]
      off = (-20.0, -20.0)   -- source = (x - 20, y - 20)

  case (strokeMask br pts (48, 48), applyRetouch pat br pts (OpClone off)) of
    (Right (Mask mx my mw mh cov), Right (_, afterP)) ->
      case applyPatch afterP pat of
        Left _ -> check "retouch clone applyPatch succeeds" False
        Right out -> do
          -- Exact copy everywhere coverage == 255.
          let fullPts =
                [ (mx + lx, my + ly)
                | ly <- [0 .. mh - 1], lx <- [0 .. mw - 1]
                , cov ! (ly * mw + lx) == 255
                ]
              exactOk = not (null fullPts) && all (\(x, y) -> pxAt out x y == pxAt pat (x - 20) (y - 20)) fullPts
          check "retouch clone integer offset exact where cov=1" exactOk

          -- Untouched pixels outside the mask/bbox are byte-identical to original.
          let outsideOk = all (\(x, y) ->
                let inBbox = x >= mx && x < mx + mw && y >= my && y < my + mh
                    inMask = inBbox && cov ! ((y - my) * mw + (x - mx)) > 0
                in inMask || pxAt out x y == pxAt pat x y)
                [ (x, y) | y <- [0 .. 47], x <- [0 .. 47] ]
          check "retouch clone untouched outside mask unchanged" outsideOk

          -- clonePreview matches OpClone after-patch byte-for-byte.
          case clonePreview pat br pts off of
            Right prevP -> check "retouch clonePreview matches OpClone" (prevP == afterP)
            Left _      -> check "retouch clonePreview matches OpClone" False
    _ -> check "retouch clone basic succeeds" False

  -- Source must be sampled from the ORIGINAL image, not from pixels written
  -- earlier in the same stroke.
  -- Image: left half red (250, 0, 0), right half blue (0, 0, 250).
  -- Horizontal stroke from x=16 to x=40 with offset (-8, 0) (source 8 px left):
  -- At x=24..31, source is x=16..23 (originally red!).
  -- At x=32..39, source is x=24..31 (originally BLUE, even though this stroke
  -- painted x=24..31 red!).
  let splitImg = mkImg 48 32 $ \x _ ->
        if x < 24 then (250, 0, 0, 255) else (0, 0, 250, 255)
      strokePts = [Pt 20.5 16.5, Pt 38.5 16.5]
  case applyRetouch splitImg (Brush 4.0 1.0) strokePts (OpClone (-8.0, 0.0)) of
    Right (_, afterP) ->
      case applyPatch afterP splitImg of
        Right out -> do
          -- At (26, 16), source is original (18, 16) = red.
          let p1 = pxAt out 26 16
          -- At (34, 16), source is original (26, 16) = BLUE (not the newly painted red!).
          let p2 = pxAt out 34 16
          check "retouch clone samples original not in-progress stroke"
            (p1 == (250, 0, 0, 255) && p2 == (0, 0, 250, 255))
        Left _ -> check "retouch clone samples original not in-progress stroke" False
    Left _ -> check "retouch clone samples original not in-progress stroke" False

  -- Edge clamping at the image border: source offset pushes past x=0 and y=0.
  let borderImg = mkImg 24 24 $ \x y ->
        if x == 0 && y == 0 then (11, 22, 33, 255)
        else if x == 0 then (44, 55, 66, 255)
        else (200, 200, 200, 255)
  case applyRetouch borderImg (Brush 3.0 1.0) [Pt 12.5 12.5] (OpClone (-50.0, -50.0)) of
    Right (_, afterP) ->
      case applyPatch afterP borderImg of
        Right out ->
          -- Every interior pixel maps to (-38, -38) -> clamped to (0, 0).
          check "retouch clone edge clamps to border pixel"
            (pxAt out 12 12 == (11, 22, 33, 255))
        Left _ -> check "retouch clone edge clamps to border pixel" False
    Left _ -> check "retouch clone edge clamps to border pixel" False

  -- Sub-pixel bilinear offset: offset (0.5, 0) on vertical black/white stripes
  -- averages 0 and 200 to 100.
  let stripes = mkImg 24 24 $ \x _ ->
        let v = if even x then 0 else 200 in (v, v, v, 255)
  case applyRetouch stripes (Brush 3.0 1.0) [Pt 12.5 12.5] (OpClone (0.5, 0.0)) of
    Right (_, afterP) ->
      case applyPatch afterP stripes of
        Right out ->
          let (r, g, b, a) = pxAt out 12 12
          in check "retouch clone sub-pixel bilinear averages"
               (r == 100 && g == 100 && b == 100 && a == 255)
        Left _ -> check "retouch clone sub-pixel bilinear averages" False
    Left _ -> check "retouch clone sub-pixel bilinear averages" False

  -- Alpha-weighted RGB blending: cloning opaque red onto transparent black with
  -- a soft brush must not produce dark RGB fringes (RGB stays pure red while
  -- alpha fades smoothly).
  let alphaImg = mkImg 32 32 $ \x _ ->
        if x < 16 then (255, 0, 0, 255) else (0, 0, 0, 0)
  case applyRetouch alphaImg (Brush 5.0 0.0) [Pt 24.5 16.5] (OpClone (-16.0, 0.0)) of
    Right (_, afterP) ->
      case applyPatch afterP alphaImg of
        Right out ->
          -- At (26, 16), coverage is partial (~0.5), dest alpha is 0, src is (255,0,0,255):
          -- alpha-weighted blend keeps RGB = (255, 0, 0) with partial alpha!
          let (r, g, b, a) = pxAt out 26 16
          in check "retouch clone alpha-weighted RGB avoids dark fringe"
               (r == 255 && g == 0 && b == 0 && a > 0 && a < 255)
        Left _ -> check "retouch clone alpha-weighted RGB avoids dark fringe" False
    Left _ -> check "retouch clone alpha-weighted RGB avoids dark fringe" False

------------------------------------------------------------------------------
-- Patch undo/redo round-trip tests

patchRoundTripTests :: (String -> Bool -> IO ()) -> IO ()
patchRoundTripTests check = do
  let img = mkImg 40 40 $ \x y ->
        (fromIntegral (x * 6), fromIntegral (y * 6), fromIntegral ((x * 3 + y * 2) `mod` 256), 255)
      br  = Brush 6.0 0.5
      pts = [Pt 24.5 24.5, Pt 28.5 26.5]

  -- Check before/after patch round-trip for OpClone, OpHeal, and OpSpot.
  let checkOp name op =
        case applyRetouch img br pts op of
          Left _ -> check ("retouch roundtrip " ++ name) False
          Right (beforeP, afterP) ->
            case applyPatch afterP img of
              Left _ -> check ("retouch roundtrip " ++ name) False
              Right edited ->
                case applyPatch beforeP edited of
                  Left _ -> check ("retouch roundtrip " ++ name) False
                  Right restored ->
                    case applyPatch afterP restored of
                      Left _ -> check ("retouch roundtrip " ++ name) False
                      Right redone -> do
                        check ("retouch " ++ name ++ " before-patch restores exact original")
                          (imgEq restored img)
                        check ("retouch " ++ name ++ " after-patch reproduces exact result")
                          (imgEq redone edited)
  checkOp "clone" (OpClone (-12, -12))
  checkOp "heal"  (OpHeal  (-12, -12))
  checkOp "spot"  OpSpot

  -- Direct extractPatch / applyPatch check.
  case extractPatch img 5 6 10 12 of
    Right p ->
      case applyPatch p img of
        Right img' -> check "retouch extractPatch + applyPatch is identity" (imgEq img' img)
        Left _     -> check "retouch extractPatch + applyPatch is identity" False
    Left _ -> check "retouch extractPatch + applyPatch is identity" False

------------------------------------------------------------------------------
-- Poisson healing brush tests

healTests :: (String -> Bool -> IO ()) -> IO ()
healTests check = do
  -- 1. Flat-colour destination healed from a different flat-colour source
  -- must match the destination colour (boundary matches lighting).
  let flatTwo = mkImg 48 48 $ \x _ ->
        if x < 24 then (40, 200, 60, 255) else (200, 80, 180, 255)
      br = Brush 7.0 1.0
  case applyRetouch flatTwo br [Pt 36.5 24.5] (OpHeal (-24.0, 0.0)) of
    Right (_, afterP) ->
      case applyPatch afterP flatTwo of
        Right out -> do
          let maxE = regionRgbMaxErr flatTwo out 0 0 47 47
          check "retouch heal flat-to-flat matches destination colour" (maxE <= 1)
        Left _ -> check "retouch heal flat-to-flat matches destination colour" False
    Left _ -> check "retouch heal flat-to-flat matches destination colour" False

  -- 2. Heal of a linear gradient continues the gradient seamlessly.
  -- Destination is a smooth linear ramp on the right half; source on the left
  -- is flat grey (zero Laplacian). Poisson reconstruction must recover the
  -- destination's exact linear gradient!
  let gradImg = mkImg 64 48 $ \x y ->
        if x < 22
          then (100, 100, 100, 255)
          else ( fromIntegral (40 + (x - 22) * 4)
               , fromIntegral (30 + y * 4)
               , fromIntegral (50 + (x - 22) * 2 + y * 2)
               , 255 )
  case applyRetouch gradImg (Brush 8.0 1.0) [Pt 44.5 24.5] (OpHeal (-34.0, 0.0)) of
    Right (_, afterP) ->
      case applyPatch afterP gradImg of
        Right out -> do
          let mae  = regionRgbMae gradImg out 35 15 53 33
              maxE = regionRgbMaxErr gradImg out 35 15 53 33
          check "retouch heal continues linear gradient" (mae < 0.5 && maxE <= 2)
        Left _ -> check "retouch heal continues linear gradient" False
    Left _ -> check "retouch heal continues linear gradient" False

  -- 3. Heal reproduces the source's texture shifted to the destination's mean.
  -- Left side: mean (60, 60, 60) + high-frequency texture bump in the centre
  -- (vanishing near the boundary of the 8 px disk).
  -- Right side: flat (180, 120, 90).
  let bump dx dy =
        let r2 = dx * dx + dy * dy
        in if r2 < 16
             then round (30.0 * cos (fromIntegral dx * 1.2) * cos (fromIntegral dy * 1.2)) :: Int
             else 0
      texImg = mkImg 64 48 $ \x y ->
        if x < 32
          then let b = bump (x - 16) (y - 24)
               in (clampW8 (60 + b), clampW8 (60 + b), clampW8 (60 + b), 255)
          else (180, 120, 90, 255)
      expectedTex = mkImg 64 48 $ \x y ->
        if x < 32
          then pxAt texImg x y
          else let b = bump (x - 48) (y - 24)
               in (clampW8 (180 + b), clampW8 (120 + b), clampW8 (90 + b), 255)
  case applyRetouch texImg (Brush 9.0 1.0) [Pt 48.5 24.5] (OpHeal (-32.0, 0.0)) of
    Right (_, afterP) ->
      case applyPatch afterP texImg of
        Right out -> do
          let mae = regionRgbMae expectedTex out 42 18 54 30
              (cr, cg, cb, _) = pxAt out 48 24
              -- At the centre bump = +30, so expected is ~(210, 150, 120).
              centreOk = abs (fromIntegral cr - 210 :: Int) <= 3
                      && abs (fromIntegral cg - 150 :: Int) <= 3
                      && abs (fromIntegral cb - 120 :: Int) <= 3
          check "retouch heal transfers texture shifted to dest mean" (mae < 1.5 && centreOk)
        Left _ -> check "retouch heal transfers texture shifted to dest mean" False
    Left _ -> check "retouch heal transfers texture shifted to dest mean" False

  -- 4. Heal preserves destination alpha channel and handles image borders.
  let alphaDest = mkImg 32 32 $ \x _ ->
        if x < 16 then (100, 100, 100, 255) else (180, 140, 100, 123)
  case applyRetouch alphaDest (Brush 4.0 1.0) [Pt 24.5 16.5] (OpHeal (-16.0, 0.0)) of
    Right (_, afterP) ->
      case applyPatch afterP alphaDest of
        Right out ->
          let (_, _, _, a) = pxAt out 24 16
          in check "retouch heal preserves destination alpha" (a == 123)
        Left _ -> check "retouch heal preserves destination alpha" False
    Left _ -> check "retouch heal preserves destination alpha" False

  -- Soft-brush heal (hardness = 0) on a flat-to-flat region stays seamless.
  case applyRetouch flatTwo (Brush 7.0 0.0) [Pt 36.5 24.5] (OpHeal (-24.0, 0.0)) of
    Right (_, afterP) ->
      case applyPatch afterP flatTwo of
        Right out ->
          let maxE = regionRgbMaxErr flatTwo out 0 0 47 47
          in check "retouch soft-brush heal flat-to-flat seamless" (maxE <= 1)
        Left _ -> check "retouch soft-brush heal flat-to-flat seamless" False
    Left _ -> check "retouch soft-brush heal flat-to-flat seamless" False

  -- Sub-pixel offset heal on a linear gradient continues the gradient.
  case applyRetouch gradImg (Brush 7.0 1.0) [Pt 44.5 24.5] (OpHeal (-33.5, 0.25)) of
    Right (_, afterP) ->
      case applyPatch afterP gradImg of
        Right out ->
          let maxE = regionRgbMaxErr gradImg out 36 16 52 32
          in check "retouch sub-pixel offset heal continues gradient" (maxE <= 2)
        Left _ -> check "retouch sub-pixel offset heal continues gradient" False
    Left _ -> check "retouch sub-pixel offset heal continues gradient" False

  -- Heal touching the top-left image border (Neumann boundary condition).
  let borderFlat = mkImg 32 32 $ \x _ ->
        if x < 16 then (170, 120, 80, 255) else (50, 50, 50, 255)
  case applyRetouch borderFlat (Brush 4.0 1.0) [Pt 1.5 1.5] (OpHeal (20.0, 10.0)) of
    Right (_, afterP) ->
      case applyPatch afterP borderFlat of
        Right out ->
          let maxE = regionRgbMaxErr borderFlat out 0 0 8 8
          in check "retouch heal at image border stays seamless" (maxE <= 1)
        Left _ -> check "retouch heal at image border stays seamless" False
    Left _ -> check "retouch heal at image border stays seamless" False

------------------------------------------------------------------------------
-- Spot healing tests

spotHealTests :: (String -> Bool -> IO ()) -> IO ()
spotHealTests check = do
  -- 1. Blemish in a smooth gradient.
  let cleanGrad = mkImg 64 64 $ \x y ->
        ( fromIntegral (40 + x * 3)
        , fromIntegral (30 + y * 3)
        , fromIntegral (60 + x + y)
        , 255 )
      blemishedGrad = mkImg 64 64 $ \x y ->
        let dx = x - 32; dy = y - 32
        in if dx * dx + dy * dy <= 16
             then (255, 10, 200, 255)  -- bright magenta blemish
             else pxAt cleanGrad x y
      errBefore = regionRgbMae cleanGrad blemishedGrad 26 26 38 38
  case applyRetouch blemishedGrad (Brush 6.0 1.0) [Pt 32.5 32.5] OpSpot of
    Right (_, afterP) ->
      case applyPatch afterP blemishedGrad of
        Right healed -> do
          let errAfter = regionRgbMae cleanGrad healed 26 26 38 38
          check "retouch spot heal removes blemish on smooth gradient"
            (errBefore > 20.0 && errAfter < 1.5 && errAfter < errBefore * 0.1)
        Left _ -> check "retouch spot heal removes blemish on smooth gradient" False
    Left _ -> check "retouch spot heal removes blemish on smooth gradient" False

  -- 2. Blemish in a periodic textured region (horizontal + vertical sine wave).
  -- Spot heal should find an in-phase texture patch and reconstruct both the
  -- mean AND the periodic texture!
  let cleanTex = mkImg 64 64 $ \x y ->
        let w1 = round (35.0 * sin (fromIntegral x * (2.0 * pi / 12.0))) :: Int
            w2 = round (25.0 * cos (fromIntegral y * (2.0 * pi / 12.0))) :: Int
            r  = clampW8 (130 + w1 + w2)
            g  = clampW8 (120 + w1)
            b  = clampW8 (110 + w2)
        in (r, g, b, 255)
      blemishedTex = mkImg 64 64 $ \x y ->
        let dx = x - 32; dy = y - 32
        in if dx * dx + dy * dy <= 16
             then (10, 250, 10, 255)   -- bright green blemish
             else pxAt cleanTex x y
      texErrBefore = regionRgbMae cleanTex blemishedTex 24 24 40 40
  case applyRetouch blemishedTex (Brush 6.0 1.0) [Pt 32.5 32.5] OpSpot of
    Right (_, afterP) ->
      case applyPatch afterP blemishedTex of
        Right healed -> do
          let texErrAfter = regionRgbMae cleanTex healed 24 24 40 40
          check "retouch spot heal removes blemish on textured image"
            (texErrBefore > 15.0 && texErrAfter < 3.0 && texErrAfter < texErrBefore * 0.2)
        Left _ -> check "retouch spot heal removes blemish on textured image" False
    Left _ -> check "retouch spot heal removes blemish on textured image" False

  -- 3. Spot heal Laplace fallback when mask covers almost the whole image
  -- (so no non-overlapping source candidate exists).
  let tinyClean = solidImg 16 16 140 160 180 255
      tinyBlem  = mkImg 16 16 $ \x y ->
        let dx = x - 8; dy = y - 8
        in if dx * dx + dy * dy <= 16
          then (0, 0, 0, 255)
          else (140, 160, 180, 255)
  case spotSourceOffset tinyBlem (Brush 5.5 1.0) [Pt 8.0 8.0] of
    Right Nothing -> check "retouch spotSourceOffset falls back when no candidate fits" True
    _             -> check "retouch spotSourceOffset falls back when no candidate fits" False
  case applyRetouch tinyBlem (Brush 5.5 1.0) [Pt 8.0 8.0] OpSpot of
    Right (_, afterP) ->
      case applyPatch afterP tinyBlem of
        Right healed ->
          let mae = regionRgbMae tinyClean healed 0 0 15 15
          in check "retouch spot heal Laplace fallback fills cleanly" (mae < 1.0)
        Left _ -> check "retouch spot heal Laplace fallback fills cleanly" False
    Left _ -> check "retouch spot heal Laplace fallback fills cleanly" False

------------------------------------------------------------------------------
-- Bounds and hostile input tests

boundsAndHostileTests :: (String -> Bool -> IO ()) -> IO ()
boundsAndHostileTests check = do
  let goodImg = solidImg 16 16 100 100 100 255
      goodBr  = Brush 3.0 0.5
      goodPts = [Pt 8.0 8.0]
      nanD    = 0.0 / 0.0 :: Double
      infD    = 1.0 / 0.0 :: Double

  -- Empty path.
  check "retouch rejects empty path in strokeMask"
    (isLeft (strokeMask goodBr [] (16, 16)))
  check "retouch rejects empty path in applyRetouch"
    (isLeft (applyRetouch goodImg goodBr [] (OpClone (0, 0))))

  -- NaN and infinite coordinates / offsets / brush params.
  check "retouch rejects NaN point"
    (isLeft (applyRetouch goodImg goodBr [Pt nanD 5.0] (OpClone (0, 0))))
  check "retouch rejects Infinite point"
    (isLeft (applyRetouch goodImg goodBr [Pt 5.0 infD] (OpHeal (0, 0))))
  check "retouch rejects NaN offset"
    (isLeft (applyRetouch goodImg goodBr goodPts (OpClone (nanD, 0))))
  check "retouch rejects Infinite offset"
    (isLeft (applyRetouch goodImg goodBr goodPts (OpHeal (0, infD))))

  -- Invalid brush radius and hardness.
  check "retouch rejects zero radius"
    (isLeft (applyRetouch goodImg (Brush 0.0 0.5) goodPts OpSpot))
  check "retouch rejects negative radius"
    (isLeft (applyRetouch goodImg (Brush (-2.0) 0.5) goodPts OpSpot))
  check "retouch rejects huge radius"
    (isLeft (applyRetouch goodImg (Brush (maxBrushRadius + 1.0) 0.5) goodPts (OpClone (0, 0))))
  check "retouch rejects NaN radius"
    (isLeft (applyRetouch goodImg (Brush nanD 0.5) goodPts (OpClone (0, 0))))
  check "retouch rejects hardness > 1"
    (isLeft (applyRetouch goodImg (Brush 3.0 1.5) goodPts (OpClone (0, 0))))
  check "retouch rejects hardness < 0"
    (isLeft (applyRetouch goodImg (Brush 3.0 (-0.1)) goodPts (OpClone (0, 0))))

  -- Wrong image array bounds / non-positive dimensions.
  let badBoundsImg = Image 16 16 "BAD" (listArray (0, 10) (replicate 11 0))
      zeroDimImg   = Image 0 16 "BAD" (listArray (0, -1) [])
      badOffsetImg = Image 2 2 "BAD" (listArray (1, 16) (replicate 16 0))
  check "retouch rejects wrong image array length"
    (isLeft (applyRetouch badBoundsImg goodBr goodPts (OpClone (0, 0))))
  check "retouch rejects zero image dimension"
    (isLeft (applyRetouch zeroDimImg goodBr goodPts (OpClone (0, 0))))
  check "retouch rejects non-zero-indexed image array"
    (isLeft (applyRetouch badOffsetImg goodBr [Pt 1 1] (OpClone (0, 0))))

  -- Invalid patch bounds in applyPatch.
  let oobPatch  = Patch 14 14 4 4 (listArray (0, 4 * 4 * 4 - 1) (replicate 64 0))
      badLenP   = Patch 0 0 2 2 (listArray (0, 3) (replicate 4 0))
      negDimP   = Patch 0 0 (-1) 2 (listArray (0, -1) [])
  check "retouch applyPatch rejects out-of-bounds patch" (isLeft (applyPatch oobPatch goodImg))
  check "retouch applyPatch rejects mismatched patch buffer" (isLeft (applyPatch badLenP goodImg))
  check "retouch applyPatch rejects negative patch dims" (isLeft (applyPatch negDimP goodImg))

  -- Extreme finite coordinate does not overflow Int or crash.
  case applyRetouch goodImg goodBr [Pt 1e30 1e30] (OpClone (0, 0)) of
    Right (b, a) -> check "retouch extreme coordinate safely off-canvas" (patchEmpty b && patchEmpty a)
    Left _       -> check "retouch extreme coordinate safely off-canvas" False

  -- Heal bbox exceeding maxHealPixels returns Left without running solver.
  -- 1400x1400 solid buffer built cheaply via memset (newArray).
  let bigPix = runSTUArray (newArray (0, 1400 * 1400 * 4 - 1) 128)
      bigImg = Image 1400 1400 "BIG" bigPix
  check "retouch heal exceeding maxHealPixels returns Left"
    (maxHealPixels < 1400 * 1400
     && isLeft (applyRetouch bigImg (Brush 240.0 1.0) [Pt 200.0 200.0, Pt 1200.0 1200.0] (OpHeal (0, 0))))

------------------------------------------------------------------------------
-- Determinism tests

determinismTests :: (String -> Bool -> IO ()) -> IO ()
determinismTests check = do
  let img = mkImg 48 48 $ \x y ->
        ( fromIntegral ((x * 7 + y * 3) `mod` 256)
        , fromIntegral ((x * 3 + y * 11) `mod` 256)
        , fromIntegral ((x * 5 + y * 5) `mod` 256)
        , 255 )
      br  = Brush 6.0 0.4
      pts = [Pt 20.5 20.5, Pt 28.5 26.5]
  check "retouch OpClone deterministic"
    (applyRetouch img br pts (OpClone (-10.5, -8.25))
     == applyRetouch img br pts (OpClone (-10.5, -8.25)))
  check "retouch OpHeal deterministic"
    (applyRetouch img br pts (OpHeal (-10.0, -8.0))
     == applyRetouch img br pts (OpHeal (-10.0, -8.0)))
  check "retouch OpSpot deterministic"
    (applyRetouch img br pts OpSpot
     == applyRetouch img br pts OpSpot)

------------------------------------------------------------------------------
-- Review fixes: caps checked before the work, Spot Heal with nothing around
-- it, and the incremental live preview against the whole-stroke one.

reviewFixTests :: (String -> Bool -> IO ()) -> IO ()
reviewFixTests check = do
  -- #4: a Spot Heal stroke covering the whole picture has no ring and no
  -- source; it used to solve an all-zero membrane and paint black.
  let tiny = solidImg 2 2 200 150 100 255
  check "spot heal over the whole picture is a plain-language Left, not black"
    (case applyRetouch tiny (Brush 2 0.55) [Pt 1 1] OpSpot of
       Left e  -> "nothing around it to heal from" `isInfixOf` e
       Right _ -> False)
  -- ... while healing from a source over the whole picture still clones.
  let grad = mkImg 8 8 (\x y -> (fromIntegral (x * 20), fromIntegral (y * 20), 90, 255))
  check "heal from a source over the whole picture still works"
    (case applyRetouch grad (Brush 12 0.55) [Pt 4 4] (OpHeal (1, 0)) of
       Right (_, a) -> not (patchEmpty a)
       Left _ -> False)

  -- #3: the largest Heal brush, a single click, always fits the solver cap
  -- (it used to fail for any brush over about 222 px).
  let bigPix = runSTUArray (newArray (0, 500 * 500 * 4 - 1) 128)
      bigImg = Image 500 500 "BIG" bigPix
      hugeImg = Image 1400 1400 "HUGE" (runSTUArray (newArray (0, 1400 * 1400 * 4 - 1) 128))
      -- the clipped mask box is at most 2*ceil(r + 0.5) + 1 a side, and the
      -- solver adds a one-pixel ring all round
      healSide = 2 * ceiling (maxHealBrushRadius + 0.5) + 3 :: Int
  check "heal: the maximum heal brush's single click fits maxHealPixels"
    (healSide * healSide <= maxHealPixels
     && strokeBoxFits True (Brush maxHealBrushRadius 0.55) (500, 500) (250, 250, 250, 250))
  check "heal: a click with the maximum heal brush heals (spot and from source)"
    (case (applyRetouch bigImg (Brush maxHealBrushRadius 0.55) [Pt 250 250] OpSpot,
           applyRetouch bigImg (Brush maxHealBrushRadius 0.55) [Pt 250 250] (OpHeal (3, 0))) of
       (Right (_, a), Right (_, b)) -> not (patchEmpty a) && not (patchEmpty b)
       _ -> False)
  check "heal: a stroke past the cap is refused by strokeBoxFits and applyRetouch alike"
    (not (strokeBoxFits True (Brush 100 0.55) (1400, 1400) (100, 100, 1300, 1300))
     && isLeft (applyRetouch hugeImg (Brush 100 0.55) [Pt 100 100, Pt 1300 1300] OpSpot))
  check "heal: the refusal is plain language, not an internal name"
    (case applyRetouch hugeImg (Brush 100 0.55) [Pt 100 100, Pt 1300 1300] OpSpot of
       Left e -> "Heal strokes are limited" `isInfixOf` e && not ("maxHealPixels" `isInfixOf` e)
       Right _ -> False)

  -- #2: Clone has a named pixel cap, checked before any buffer is made, and
  -- one step's before/after pair fits well inside the 64 MiB undo budget.
  let side = 2100   -- 2100^2 > 4 MiP
      hugePix = runSTUArray (newArray (0, side * side * 4 - 1) 7)
      hugeImg = Image side side "BIG" hugePix
  check "clone: a stroke past maxRetouchPixels is refused before the work"
    (maxRetouchPixels * 8 <= 64 * 1024 * 1024
     && not (strokeBoxFits False (Brush 40 0.55) (side, side) (10, 10, 2090, 2090))
     && case applyRetouch hugeImg (Brush 40 0.55) [Pt 10 10, Pt 2090 2090] (OpClone (1, 1)) of
          Left e -> "Clone strokes are limited" `isInfixOf` e
          Right _ -> False)
  check "clone: a stroke within the cap fits"
    (strokeBoxFits False (Brush 40 0.55) (side, side) (100, 100, 900, 900))

  -- #7: the incremental live preview stamps only the new segment per motion
  -- event and is bit-identical to rasterising the whole stroke at once.
  let pic = mkImg 64 48 (\x y -> (fromIntegral (x * 4), fromIntegral (y * 5), fromIntegral ((x + y) * 2), 255))
      strokePts = [ Pt (10 + fromIntegral i * 1.7) (12 + 9 * sin (fromIntegral i * 0.4)) | i <- [0 .. 24 :: Int] ]
  forM_ [ ((-20.0, 3.0), "integer offset"), ((-17.5, 4.25), "sub-pixel offset") ] $ \(off, what) -> do
    let br = Brush 5.5 0.55
    el <- newLiveClonePreview pic br off (head strokePts)
    case el of
      Left _ -> check ("live preview equals clonePreview (" ++ what ++ ")") False
      Right lcp -> do
        mapM_ (extendLiveClonePreview lcp) (tail strokePts)
        p <- liveClonePreviewPatch lcp
        check ("live preview equals clonePreview (" ++ what ++ ")")
          (Right p == clonePreview pic br strokePts off)

  -- The live buffer grows by carrying its old pixels over and reading only
  -- the new strips: through a source that hands out copied sub-rectangles
  -- (as the presented tiles do), a long stroke that grows it many times
  -- still equals the whole-picture preview.
  let wide = mkImg 900 160 (\x y -> (fromIntegral (x `mod` 251), fromIntegral ((x * 3 + y) `mod` 241), fromIntegral (y * 2), 255))
      subSource (Image iw ih fmt px) = PixelSource iw ih $ \x y w h ->
        pure (x, y, Image w h fmt (listArray (0, w * h * 4 - 1)
          [ px ! (((y + j) * iw + x + i) * 4 + c) | j <- [0 .. h - 1], i <- [0 .. w - 1], c <- [0 .. 3] ]))
      longPts = [ Pt (30 + fromIntegral i * 4.1) (80 + 50 * sin (fromIntegral i * 0.09)) | i <- [0 .. 200 :: Int] ]
      brW = Brush 6 0.55
  elW <- newLiveClonePreviewFrom (subSource wide) brW (-21.5, 7.25) (head longPts)
  case elW of
    Left _ -> check "live preview through sub-rectangle reads equals clonePreview" False
    Right lcp -> do
      mapM_ (extendLiveClonePreview lcp) (tail longPts)
      p <- liveClonePreviewPatch lcp
      check "live preview through sub-rectangle reads equals clonePreview"
        (Right p == clonePreview wide brW longPts (-21.5, 7.25))

------------------------------------------------------------------------------
-- Conservative read-or-write rectangle ('retouchReadWriteRect') and full-patch fast path

readWriteRectTests :: (String -> Bool -> IO ()) -> IO ()
readWriteRectTests check = do
  let w = 64; h = 48
      img = mkImg w h $ \x y ->
        ( fromIntegral ((x * 5 + y * 3 + 20) `mod` 256)
        , fromIntegral ((x * 2 + y * 7 + 40) `mod` 256)
        , fromIntegral ((x * 11 + y * 2 + 10) `mod` 256)
        , 255 )
      perturbOutside (rx, ry, rw, rh) = mkImg w h $ \x y ->
        let inR = x >= rx && x < rx + rw && y >= ry && y < ry + rh
            off = (y * w + x) * 4
            r = imgPix img ! off
            g = imgPix img ! (off + 1)
            b = imgPix img ! (off + 2)
            a = imgPix img ! (off + 3)
        in if inR then (r, g, b, a) else (255 - r, 255 - g, 255 - b, a)
      patchInside (rx, ry, rw, rh) (Patch px py pw ph _) =
        px >= rx && py >= ry && px + pw <= rx + rw && py + ph <= ry + rh
      checkConservative label br pts op =
        case retouchReadWriteRect (w, h) br pts op of
          Right (Just r@(_, _, rw, rh)) ->
            let img2 = perturbOutside r
                res1 = applyRetouch img  br pts op
                res2 = applyRetouch img2 br pts op
                ok = case (res1, res2) of
                  (Right (b1, a1), Right (b2, a2)) ->
                    b1 == b2 && a1 == a2 && patchInside r b1 && patchInside r a1
                    && rw > 0 && rh > 0
                  _ -> False
            in check label ok
          _ -> check label False

  checkConservative "readWriteRect: OpClone integer offset is conservative"
    (Brush 4.0 0.55) [Pt 14 14, Pt 20 18] (OpClone (20, 10))
  checkConservative "readWriteRect: OpClone fractional offset is conservative"
    (Brush 4.5 0.55) [Pt 14 14, Pt 20 18] (OpClone (18.3, 9.7))
  checkConservative "readWriteRect: OpClone extreme offset clamps conservatively"
    (Brush 3.0 0.55) [Pt 30 24] (OpClone (1e12, -1e12))
  checkConservative "readWriteRect: OpHeal integer offset includes 1 px solver boundary on dest & src"
    (Brush 4.0 0.55) [Pt 16 16, Pt 22 18] (OpHeal (20, 10))
  checkConservative "readWriteRect: OpHeal fractional offset is conservative"
    (Brush 4.0 0.55) [Pt 16 16, Pt 22 18] (OpHeal (19.4, 9.6))
  -- Small Spot Heal stroke near top-left of 64x48 so R is strictly smaller than whole image
  checkConservative "readWriteRect: OpSpot covers ring + search window + refinement margin"
    (Brush 2.0 0.55) [Pt 10 10] OpSpot
  check "readWriteRect: OpSpot rect is strictly smaller than the whole image for a small dab"
    (case retouchReadWriteRect (w, h) (Brush 2.0 0.55) [Pt 10 10] OpSpot of
       Right (Just (_, _, rw, rh)) -> rw < w && rh < h
       _ -> False)
  check "readWriteRect: off-image stroke returns Right Nothing"
    (retouchReadWriteRect (w, h) (Brush 3.0 0.55) [Pt 200 200] (OpClone (5, 5)) == Right Nothing)
  check "readWriteRect: invalid inputs return Left"
    (isLeft (retouchReadWriteRect (0, 10) (Brush 3 0.55) [Pt 5 5] OpSpot)
     && isLeft (retouchReadWriteRect (w, h) (Brush (-1) 0.55) [Pt 5 5] OpSpot)
     && isLeft (retouchReadWriteRect (w, h) (Brush 3 0.55) [] OpSpot)
     && isLeft (retouchReadWriteRect (w, h) (Brush 3 0.55) [Pt 5 5] (OpClone (0 / 0, 0))))

  -- Full-image applyPatch fast path
  let imgB = solidImg w h 10 20 30 255
      fullP = extractPatch img 0 0 w h
  check "applyPatch: full-image patch restores exact pixels"
    (case fullP >>= (\pat -> applyPatch pat imgB) of
       Right out -> imgPix out == imgPix img
       Left _ -> False)
