{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE ScopedTypeVariables #-}
-- | Whole-picture geometric transforms for image edit mode: exact 90°/180°
-- rotations, horizontal/vertical flips, and high-quality separable resampling
-- ('resize'), together with aspect-ratio dialog helpers and an inline-vs-job
-- cost estimator.
--
-- __Exact transforms ('applyTurn').__ Every 'Turn' is an exact index
-- permutation of the straight-alpha RGBA pixel buffer and is bit-exact.
-- 90° rotations are tiled in 32×32 pixel blocks inside parallel row bands so
-- reads and writes stay in L1 cache on large photos. The editor's undo stack
-- can apply 'inverseTurn' instead of retaining a full-image snapshot.
--
-- __Resampling ('resize').__ Separable 2-pass filtered resample in
-- premultiplied alpha, then un-premultiplied back to straight RGBA so
-- transparent edges never acquire dark fringes:
--
-- * Downscaling (@dstLen < srcLen@): __Lanczos-3__ with support widened by
--   the scale factor (@support = 3 * srcLen / dstLen@), matching Pillow's
--   @LANCZOS@ low-pass cutoff to prevent aliasing and moiré.
-- * Upscaling (@dstLen > srcLen@): __Mitchell-Netravali__ cubic
--   (@B = 1/3, C = 1/3@), chosen over Catmull-Rom for minimal haloing and
--   ringing on high-contrast edges while staying crisp.
-- * Unchanged axis (@dstLen == srcLen@): exact 1-tap identity (no blur);
--   when both axes are unchanged, the source image is returned directly.
--
-- Weights are precomputed in 'Double' per output row and column, normalised
-- to unit sum, and stored as 'Float'. Output rows are filled in disjoint
-- bands via 'Cmedit.JxlPar.parOrdered' (at most 4 workers), using bounded
-- per-band ring buffers (≤ 2 MiB per worker) pre-allocated before forking so
-- workers perform zero heap allocation (avoiding @-A1m@ nursery GC stalls),
-- peak RSS stays low, and output is byte-identical at any worker count.
-- Fully opaque images take a 3-channel fast path (skipping alpha
-- premultiply/un-premultiply).
--
-- __Named caps (hostile-input bounds).__ Every entry point validates dimensions
-- (positive, overflow-safe, within 'Cmedit.Image.maxPixels') and exact pixel
-- array bounds @(0, w*h*4 - 1)@ before touching any pixel with 'unsafeAt'.
-- 'resize' additionally enforces 'maxUpscaleFactor' (8× per side) and
-- 'maxDownscaleFactor' (256× per side).
--
-- A hot pixel-loop module (no @-fno-spec-constr@ pragma). Leaf: imports only
-- \"Cmedit.Image\" and \"Cmedit.JxlPar\".
module Cmedit.ImageTransform
  ( -- * Exact turns and flips
    Turn(..)
  , inverseTurn
  , applyTurn
  , applyTurnWith
    -- * High-quality resize
  , maxDim
  , maxUpscaleFactor
  , maxDownscaleFactor
  , resize
  , resizeWith
    -- * Dialog helpers
  , fitAspect
  , scalePercent
    -- * Cost estimation
  , TransformOp(..)
  , transformCost
  , transformSyncCostMax
  ) where

import Control.Monad (unless)
import Control.Monad.ST (ST, runST)
import Control.Monad.ST.Unsafe (unsafeIOToST, unsafeSTToIO)
import Data.Array (Array, listArray, (!))
import Data.Array.Base (unsafeAt, unsafeNewArray_, unsafeRead, unsafeWrite, unsafeFreeze)
import Data.Array.ST (STUArray)
import Data.Array.Unboxed (UArray, bounds)
import Data.Word (Word8)

import Cmedit.Image (Image(..), maxDim, maxPixels)
import Cmedit.JxlPar (parOrderedResumable, parWorkers)

------------------------------------------------------------------------------
-- Public types and named caps

-- | Whole-picture lossless axis-aligned transform.
data Turn
  = TurnCW    -- ^ Rotate 90° clockwise.
  | TurnCCW   -- ^ Rotate 90° anticlockwise.
  | Turn180   -- ^ Rotate 180°.
  | FlipH     -- ^ Mirror left-to-right.
  | FlipV     -- ^ Mirror top-to-bottom.
  deriving (Eq, Show, Enum, Bounded)

-- | A whole-picture transform operation, for cost estimation and job dispatch.
data TransformOp
  = OpTurn !Turn
  | OpResize !Int !Int   -- ^ Target width and height.
  deriving (Eq, Show)

-- | Maximum allowed upscale ratio per side in 'resize' (8×).
maxUpscaleFactor :: Int
maxUpscaleFactor = 8

-- | Maximum allowed downscale ratio per side in 'resize' (256×).
maxDownscaleFactor :: Int
maxDownscaleFactor = 256

-- Maximum number of worker threads used by 'parOrdered'.
maxWorkers :: Int
maxWorkers = 4

-- Minimum pixel area (max of source and output) before spawning parallel
-- workers in 'applyTurn' / 'resize'. Matches "Cmedit.ImageCrop".
parPixelThreshold :: Int
parPixelThreshold = 262144

-- Minimum rows per parallel band in automatic mode.
minParBandRows :: Int
minParBandRows = 32

-- Tile edge length (in pixels) for 90° rotations: a 32×32 RGBA tile is 4 KiB
-- of source + 4 KiB of destination, fitting comfortably in L1 cache.
rotTile :: Int
rotTile = 32

-- Maximum per-worker ring buffer size in Floats (524288 Floats = 2 MiB).
maxRingFloats :: Int
maxRingFloats = 524288

-- Maximum vertical taps for ring-buffer mode; above this we stream with a
-- 2-row buffer to keep per-worker scratch tiny.
maxRingTaps :: Int
maxRingTaps = 64

------------------------------------------------------------------------------
-- Validation helpers

validateDims :: Int -> Int -> Either String ()
validateDims !w !h
  | w <= 0 || h <= 0 =
      Left "Width and height must be positive"
  | w > maxDim || h > maxDim =
      Left ("Dimensions exceed the maximum side length (" ++ show maxDim ++ " px)")
  | w > maxPixels || h > maxPixels || w > maxPixels `div` h =
      Left ("Image exceeds the maximum size (" ++ show (maxPixels `div` 1000000) ++ " megapixels)")
  | otherwise = Right ()

validateImage :: Image -> Either String ()
validateImage (Image w h _ pix) = do
  validateDims w h
  let !expected = w * h * 4
  if bounds pix /= (0, expected - 1)
    then Left "the picture's pixels are not the expected size"
    else Right ()

validateScale :: Int -> Int -> Int -> Int -> Either String ()
validateScale !sw !sh !ow !oh
  | fromIntegral ow > (fromIntegral sw :: Integer) * fromIntegral maxUpscaleFactor
    || fromIntegral oh > (fromIntegral sh :: Integer) * fromIntegral maxUpscaleFactor =
      Left ("resize exceeds maximum upscale factor (" ++ show maxUpscaleFactor ++ "x)")
  | fromIntegral sw > (fromIntegral ow :: Integer) * fromIntegral maxDownscaleFactor
    || fromIntegral sh > (fromIntegral oh :: Integer) * fromIntegral maxDownscaleFactor =
      Left ("resize exceeds maximum downscale factor (" ++ show maxDownscaleFactor ++ "x)")
  | otherwise = Right ()

------------------------------------------------------------------------------
-- Parallelism and low-level helpers

autoWorkers :: Int -> Int -> ST s Int
autoWorkers !h !area
  | area < parPixelThreshold || h < minParBandRows * 2 = pure 1
  | otherwise = do
      n <- unsafeIOToST parWorkers
      pure (max 1 (min (min maxWorkers n) (h `div` minParBandRows)))

parBands :: Int -> Int -> (Int -> Int -> Int -> ST s ()) -> ST s ()
parBands !nb !h f = do
  let band !k = (k * h `div` nb, (k + 1) * h `div` nb)
  if nb <= 1
    then f 0 0 h
    else do
      ok <- unsafeIOToST $
        parOrderedResumable nb nb nb
          (\k -> let !(a, b) = band k in unsafeSTToIO (f k a b))
          (\_ _ -> pure True)
      unless ok (f 0 0 h)

loopI :: Int -> Int -> (Int -> ST s ()) -> ST s ()
loopI !lo !hi f = go lo
  where
    go !i
      | i >= hi   = pure ()
      | otherwise = f i >> go (i + 1)
{-# INLINE loopI #-}

clampI :: Int -> Int -> Int -> Int
clampI !lo !hi !v
  | v < lo    = lo
  | v > hi    = hi
  | otherwise = v
{-# INLINE clampI #-}

toW8F :: Float -> Word8
toW8F !v
  | v <= 0.0   = 0
  | v >= 255.0 = 255
  | otherwise  = fromIntegral (floor (v + 0.5) :: Int)
{-# INLINE toW8F #-}

unsafeFreezeU8 :: STUArray s Int Word8 -> ST s (UArray Int Word8)
unsafeFreezeU8 = unsafeFreeze
{-# INLINE unsafeFreezeU8 #-}

unsafeFreezeI :: STUArray s Int Int -> ST s (UArray Int Int)
unsafeFreezeI = unsafeFreeze
{-# INLINE unsafeFreezeI #-}

unsafeFreezeF :: STUArray s Int Float -> ST s (UArray Int Float)
unsafeFreezeF = unsafeFreeze
{-# INLINE unsafeFreezeF #-}

-- Copy one 4-byte RGBA pixel from src[so..so+3] to dst[doff..doff+3].
copyPx :: STUArray s Int Word8 -> Int -> UArray Int Word8 -> Int -> ST s ()
copyPx !dst !doff !src !so = do
  unsafeWrite dst doff       (unsafeAt src so)
  unsafeWrite dst (doff + 1) (unsafeAt src (so + 1))
  unsafeWrite dst (doff + 2) (unsafeAt src (so + 2))
  unsafeWrite dst (doff + 3) (unsafeAt src (so + 3))
{-# INLINE copyPx #-}

-- True iff every pixel in the image has alpha == 255.
isAllOpaque :: Int -> UArray Int Word8 -> Bool
isAllOpaque !nPix !pix = go 3
  where
    !end = nPix * 4
    go !i
      | i >= end              = True
      | unsafeAt pix i /= 255 = False
      | otherwise             = go (i + 4)

------------------------------------------------------------------------------
-- Exact turns and flips

-- | The exact inverse of a 'Turn': @applyTurn (inverseTurn t) <=< applyTurn t@
-- is the bit-exact identity on every valid image.
inverseTurn :: Turn -> Turn
inverseTurn = \case
  TurnCW  -> TurnCCW
  TurnCCW -> TurnCW
  Turn180 -> Turn180
  FlipH   -> FlipH
  FlipV   -> FlipV

-- | Apply an exact 90°/180° rotation or horizontal/vertical flip.
-- Returns 'Left' on invalid dimensions or mismatched pixel buffer bounds.
applyTurn :: Turn -> Image -> Either String Image
applyTurn !turn img = do
  validateImage img
  Right $! applyTurnCore Nothing turn img

-- | Internal / test entry point taking an explicit worker count (clamped to
-- @[1..4]@). Forces parallel band splitting even on small images so
-- determinism across worker counts can be verified directly.
applyTurnWith :: Int -> Turn -> Image -> Either String Image
applyTurnWith !nw !turn img = do
  validateImage img
  Right $! applyTurnCore (Just (max 1 nw)) turn img

applyTurnCore :: Maybe Int -> Turn -> Image -> Image
applyTurnCore mNw !turn (Image sw sh fmt src) = runST $ do
  let !(ow, oh) = case turn of
        TurnCW  -> (sh, sw)
        TurnCCW -> (sh, sw)
        Turn180 -> (sw, sh)
        FlipH   -> (sw, sh)
        FlipV   -> (sw, sh)
      !nPix = ow * oh
  dst <- unsafeNewArray_ (0, nPix * 4 - 1) :: ST s (STUArray s Int Word8)
  !nw <- case mNw of
    Just w  -> pure w
    Nothing -> autoWorkers oh nPix
  let !nb = max 1 (min (min maxWorkers nw) oh)
      fill _ = case turn of
        FlipV   -> flipVRows sw sh src dst
        FlipH   -> flipHRows sw src dst
        Turn180 -> turn180Rows sw sh src dst
        TurnCW  -> turnCWRows sw sh src dst
        TurnCCW -> turnCCWRows sw sh src dst
  parBands nb oh fill
  Image ow oh fmt <$> unsafeFreezeU8 dst

flipVRows :: Int -> Int -> UArray Int Word8 -> STUArray s Int Word8 -> Int -> Int -> ST s ()
flipVRows !sw !sh !src !dst !y0 !y1 = do
  let !rowBytes = sw * 4
  loopI y0 y1 $ \dy -> do
    let !so   = (sh - 1 - dy) * rowBytes
        !doff = dy * rowBytes
    loopI 0 rowBytes $ \k ->
      unsafeWrite dst (doff + k) (unsafeAt src (so + k))

flipHRows :: Int -> UArray Int Word8 -> STUArray s Int Word8 -> Int -> Int -> ST s ()
flipHRows !sw !src !dst !y0 !y1 = do
  let !swm1 = sw - 1
  loopI y0 y1 $ \dy -> do
    let !rowBase = dy * sw
    loopI 0 sw $ \dx ->
      copyPx dst ((rowBase + dx) * 4) src ((rowBase + (swm1 - dx)) * 4)

turn180Rows :: Int -> Int -> UArray Int Word8 -> STUArray s Int Word8 -> Int -> Int -> ST s ()
turn180Rows !sw !sh !src !dst !y0 !y1 = do
  let !swm1 = sw - 1
      !shm1 = sh - 1
  loopI y0 y1 $ \dy -> do
    let !dRow = dy * sw
        !sRow = (shm1 - dy) * sw
    loopI 0 sw $ \dx ->
      copyPx dst ((dRow + dx) * 4) src ((sRow + (swm1 - dx)) * 4)

-- 90° clockwise: dest (ow = sh, oh = sw), dest (dx, dy) = src (dy, sh - 1 - dx).
-- Tiled in rotTile × rotTile blocks within destination row band [y0, y1).
turnCWRows :: Int -> Int -> UArray Int Word8 -> STUArray s Int Word8 -> Int -> Int -> ST s ()
turnCWRows !sw !sh !src !dst !y0 !y1 = do
  let !ow   = sh
      !shm1 = sh - 1
      goTY !ty
        | ty >= y1  = pure ()
        | otherwise = do
            let !tyEnd = min y1 (ty + rotTile)
                goTX !tx
                  | tx >= ow  = pure ()
                  | otherwise = do
                      let !txEnd = min ow (tx + rotTile)
                      loopI ty tyEnd $ \dy -> do
                        let !dRow = dy * ow
                        loopI tx txEnd $ \dx ->
                          copyPx dst ((dRow + dx) * 4) src (((shm1 - dx) * sw + dy) * 4)
                      goTX txEnd
            goTX 0
            goTY tyEnd
  goTY y0

-- 90° anticlockwise: dest (ow = sh, oh = sw), dest (dx, dy) = src (sw - 1 - dy, dx).
-- Tiled in rotTile × rotTile blocks within destination row band [y0, y1).
turnCCWRows :: Int -> Int -> UArray Int Word8 -> STUArray s Int Word8 -> Int -> Int -> ST s ()
turnCCWRows !sw !sh !src !dst !y0 !y1 = do
  let !ow   = sh
      !swm1 = sw - 1
      goTY !ty
        | ty >= y1  = pure ()
        | otherwise = do
            let !tyEnd = min y1 (ty + rotTile)
                goTX !tx
                  | tx >= ow  = pure ()
                  | otherwise = do
                      let !txEnd = min ow (tx + rotTile)
                      loopI ty tyEnd $ \dy -> do
                        let !dRow = dy * ow
                            !sx   = swm1 - dy
                        loopI tx txEnd $ \dx ->
                          copyPx dst ((dRow + dx) * 4) src ((dx * sw + sx) * 4)
                      goTX txEnd
            goTX 0
            goTY tyEnd
  goTY y0

------------------------------------------------------------------------------
-- Resampling kernels and precomputed 1D weight tables

data AxisWeights = AxisWeights
  { awIdentity :: !Bool
  , awMaxTaps  :: !Int
  , awStart    :: !(UArray Int Int)
  , awLen      :: !(UArray Int Int)
  , awOff      :: !(UArray Int Int)
  , awCoef     :: !(UArray Int Float)
  }

sinc :: Double -> Double
sinc !x
  | ax < 1e-12 = 1.0
  | otherwise  = let !px = pi * ax in sin px / px
  where !ax = abs x
{-# INLINE sinc #-}

-- Lanczos-3 windowed sinc (radius 3): sharp anti-aliasing cutoff for downscaling.
lanczos3 :: Double -> Double
lanczos3 !x
  | ax >= 3.0 = 0.0
  | otherwise = sinc ax * sinc (ax * (1.0 / 3.0))
  where !ax = abs x
{-# INLINE lanczos3 #-}

-- Mitchell-Netravali cubic (B = 1/3, C = 1/3, radius 2): clean upscaling with
-- minimal ringing/haloing.
mitchell :: Double -> Double
mitchell !x
  | ax < 1.0  = (((7.0 / 6.0) * ax - 2.0) * ax) * ax + (8.0 / 9.0)
  | ax < 2.0  = ((((-7.0 / 18.0) * ax + 2.0) * ax - (10.0 / 3.0)) * ax) + (16.0 / 9.0)
  | otherwise = 0.0
  where !ax = abs x
{-# INLINE mitchell #-}

buildAxisWeights :: Int -> Int -> AxisWeights
buildAxisWeights !srcLen !dstLen
  | dstLen == srcLen = runST $ do
      starts <- unsafeNewArray_ (0, dstLen - 1) :: ST s (STUArray s Int Int)
      lens   <- unsafeNewArray_ (0, dstLen - 1) :: ST s (STUArray s Int Int)
      offs   <- unsafeNewArray_ (0, dstLen - 1) :: ST s (STUArray s Int Int)
      coefs  <- unsafeNewArray_ (0, dstLen - 1) :: ST s (STUArray s Int Float)
      loopI 0 dstLen $ \o -> do
        unsafeWrite starts o o
        unsafeWrite lens   o 1
        unsafeWrite offs   o o
        unsafeWrite coefs  o 1.0
      AxisWeights True 1
        <$> unsafeFreezeI starts
        <*> unsafeFreezeI lens
        <*> unsafeFreezeI offs
        <*> unsafeFreezeF coefs
  | otherwise = runST $ do
      let !down           = dstLen < srcLen
          !scale          = fromIntegral srcLen / fromIntegral dstLen :: Double
          !filterScale    = if down then scale else 1.0
          !invFilterScale = 1.0 / filterScale
          !support        = (if down then 3.0 else 2.0) * filterScale
          !kernel         = if down then lanczos3 else mitchell
      starts <- unsafeNewArray_ (0, dstLen - 1) :: ST s (STUArray s Int Int)
      lens   <- unsafeNewArray_ (0, dstLen - 1) :: ST s (STUArray s Int Int)
      offs   <- unsafeNewArray_ (0, dstLen - 1) :: ST s (STUArray s Int Int)
      -- Pass 1: compute [lo..hi] tap bounds and total weight entries.
      let pass1 !o !total !mTaps
            | o >= dstLen = pure (total, mTaps)
            | otherwise   = do
                let !center = (fromIntegral o + 0.5) * scale
                    !lo0    = max 0 (floor (center - support + 0.5))
                    !hi0    = min (srcLen - 1) (floor (center + support + 0.5) - 1)
                    !(lo, hi)
                      | lo0 <= hi0 = (lo0, hi0)
                      | otherwise  = let !c = clampI 0 (srcLen - 1) (floor center) in (c, c)
                    !len    = hi - lo + 1
                unsafeWrite starts o lo
                unsafeWrite lens   o len
                unsafeWrite offs   o total
                pass1 (o + 1) (total + len) (max mTaps len)
      !(totalCoefs, maxTaps) <- pass1 0 0 1
      -- Temporary Double buffer for exact kernel evaluation & normalisation,
      -- then cast to Float for cache-friendly inner loops.
      tmpD  <- unsafeNewArray_ (0, maxTaps - 1) :: ST s (STUArray s Int Double)
      coefs <- unsafeNewArray_ (0, totalCoefs - 1) :: ST s (STUArray s Int Float)
      loopI 0 dstLen $ \o -> do
        !lo  <- unsafeRead starts o
        !len <- unsafeRead lens o
        !off <- unsafeRead offs o
        let !center = (fromIntegral o + 0.5) * scale
            evalTaps !t !wSum
              | t >= len  = pure wSum
              | otherwise = do
                  let !s = lo + t
                      !d = ((fromIntegral s + 0.5) - center) * invFilterScale
                      !w = kernel d
                  unsafeWrite tmpD t w
                  evalTaps (t + 1) (wSum + w)
        !wSum <- evalTaps 0 0.0
        if abs wSum > 1e-12
          then do
            let !invSum = 1.0 / wSum
            loopI 0 len $ \t -> do
              !w <- unsafeRead tmpD t
              unsafeWrite coefs (off + t) (realToFrac (w * invSum))
          else do
            unsafeWrite coefs off 1.0
            loopI 1 len $ \t -> unsafeWrite coefs (off + t) 0.0
      AxisWeights False maxTaps
        <$> unsafeFreezeI starts
        <*> unsafeFreezeI lens
        <*> unsafeFreezeI offs
        <*> unsafeFreezeF coefs

------------------------------------------------------------------------------
-- High-quality separable resize

-- Per-band scratch buffers (acc row, ring/H-row buffer) pre-allocated on the
-- caller before forking workers, so worker threads perform zero heap
-- allocation inside 'parOrdered'.
data BandScratch s = BandScratch !(STUArray s Int Float) !(STUArray s Int Float)

allocBandScratch :: Int -> Int -> ST s (BandScratch s)
allocBandScratch !stride !bufLen = do
  acc <- unsafeNewArray_ (0, stride - 1) :: ST s (STUArray s Int Float)
  buf <- unsafeNewArray_ (0, bufLen - 1) :: ST s (STUArray s Int Float)
  pure (BandScratch acc buf)

allocScratches :: Int -> Int -> Int -> ST s (Array Int (BandScratch s))
allocScratches !nb !stride !bufLen = go 0 []
  where
    go !k acc
      | k >= nb   = pure (listArray (0, nb - 1) (reverse acc))
      | otherwise = do
          !s <- allocBandScratch stride bufLen
          go (k + 1) (s : acc)

-- | Resize an image to exact target dimensions @(ow, oh)@.
--
-- Downscaling uses Lanczos-3 (widened by the scale factor to avoid aliasing);
-- upscaling uses Mitchell-Netravali cubic (@B = 1/3, C = 1/3@); an unchanged
-- axis uses an exact identity tap; same-size returns the input unchanged.
-- Resamples in premultiplied alpha so transparent edges stay fringe-free.
--
-- Enforces 'maxPixels', 'maxUpscaleFactor' (8×), and 'maxDownscaleFactor'
-- (256×), returning 'Left' on any invalid input.
resize :: Int -> Int -> Image -> Either String Image
resize !ow !oh img = resizeCore Nothing ow oh img

-- | Internal / test entry point taking an explicit worker count (clamped to
-- @[1..4]@). Forces parallel band splitting even on small images so
-- determinism across worker counts can be verified directly.
resizeWith :: Int -> Int -> Int -> Image -> Either String Image
resizeWith !nw !ow !oh img = resizeCore (Just (max 1 nw)) ow oh img

resizeCore :: Maybe Int -> Int -> Int -> Image -> Either String Image
resizeCore mNw !ow !oh img@(Image sw sh fmt src) = do
  validateImage img
  validateDims ow oh
  validateScale sw sh ow oh
  if ow == sw && oh == sh
    then Right img
    else Right $! runST $ do
      let !hW     = buildAxisWeights sw ow
          !vW     = buildAxisWeights sh oh
          !opaque = isAllOpaque (sw * sh) src
          !area   = max (sw * sh) (ow * oh)
      dst <- unsafeNewArray_ (0, ow * oh * 4 - 1) :: ST s (STUArray s Int Word8)
      !nw <- case mNw of
        Just w  -> pure w
        Nothing -> autoWorkers oh area
      let !nb = max 1 (min (min maxWorkers nw) oh)
      if awIdentity vW
        then
          let fill _ = if opaque
                         then resizeBandHOnlyOpaque sw ow src dst hW
                         else resizeBandHOnlyAlpha  sw ow src dst hW
          in parBands nb oh fill
        else do
          let !chs     = if opaque then 3 else 4
              !stride  = ow * chs
              !ringCap = awMaxTaps vW
              !useRing = ringCap <= maxRingTaps && stride > 0 && ringCap <= maxRingFloats `div` stride
              !bufLen  = if useRing then ringCap * stride else stride
          !scratches <- allocScratches nb stride bufLen
          let fill !k !y0 !y1 =
                let !(BandScratch acc buf) = scratches ! k
                in if opaque
                     then resizeBandOpaque sw ow src dst hW vW useRing acc buf y0 y1
                     else resizeBandAlpha  sw ow src dst hW vW useRing acc buf y0 y1
          parBands nb oh fill
      Image ow oh fmt <$> unsafeFreezeU8 dst

-- Horizontal filter of source row sy into outBuf at offset dstBase (3 Floats/px).
filterRowHOpaque :: Int -> Int -> UArray Int Word8 -> AxisWeights
                 -> STUArray s Int Float -> Int -> Int -> ST s ()
filterRowHOpaque !sw !ow !src !hW !outBuf !dstBase !sy
  | awIdentity hW = do
      let !sRow = sy * sw
      loopI 0 ow $ \ox -> do
        let !so = (sRow + ox) * 4
            !d  = dstBase + ox * 3
        unsafeWrite outBuf d       (fromIntegral (unsafeAt src so))
        unsafeWrite outBuf (d + 1) (fromIntegral (unsafeAt src (so + 1)))
        unsafeWrite outBuf (d + 2) (fromIntegral (unsafeAt src (so + 2)))
  | otherwise = do
      let !hStart = awStart hW
          !hLen   = awLen hW
          !hOff   = awOff hW
          !hCoef  = awCoef hW
          !sRow   = sy * sw
      loopI 0 ow $ \ox -> do
        let !lo  = unsafeAt hStart ox
            !len = unsafeAt hLen ox
            !off = unsafeAt hOff ox
            go !t !rAcc !gAcc !bAcc
              | t >= len  = do
                  let !d = dstBase + ox * 3
                  unsafeWrite outBuf d       rAcc
                  unsafeWrite outBuf (d + 1) gAcc
                  unsafeWrite outBuf (d + 2) bAcc
              | otherwise = do
                  let !w  = unsafeAt hCoef (off + t)
                      !so = (sRow + lo + t) * 4
                      !r  = fromIntegral (unsafeAt src so)       :: Float
                      !g  = fromIntegral (unsafeAt src (so + 1)) :: Float
                      !b  = fromIntegral (unsafeAt src (so + 2)) :: Float
                  go (t + 1) (rAcc + w * r) (gAcc + w * g) (bAcc + w * b)
        go 0 0.0 0.0 0.0

-- Horizontal filter of source row sy into outBuf at offset dstBase (4 premultiplied Floats/px).
filterRowHAlpha :: Int -> Int -> UArray Int Word8 -> AxisWeights
                -> STUArray s Int Float -> Int -> Int -> ST s ()
filterRowHAlpha !sw !ow !src !hW !outBuf !dstBase !sy
  | awIdentity hW = do
      let !sRow = sy * sw
      loopI 0 ow $ \ox -> do
        let !so = (sRow + ox) * 4
            !d  = dstBase + ox * 4
            !r  = fromIntegral (unsafeAt src so)       :: Float
            !g  = fromIntegral (unsafeAt src (so + 1)) :: Float
            !b  = fromIntegral (unsafeAt src (so + 2)) :: Float
            !a  = fromIntegral (unsafeAt src (so + 3)) :: Float
        unsafeWrite outBuf d       (r * a)
        unsafeWrite outBuf (d + 1) (g * a)
        unsafeWrite outBuf (d + 2) (b * a)
        unsafeWrite outBuf (d + 3) a
  | otherwise = do
      let !hStart = awStart hW
          !hLen   = awLen hW
          !hOff   = awOff hW
          !hCoef  = awCoef hW
          !sRow   = sy * sw
      loopI 0 ow $ \ox -> do
        let !lo  = unsafeAt hStart ox
            !len = unsafeAt hLen ox
            !off = unsafeAt hOff ox
            go !t !rAcc !gAcc !bAcc !aAcc
              | t >= len  = do
                  let !d = dstBase + ox * 4
                  unsafeWrite outBuf d       rAcc
                  unsafeWrite outBuf (d + 1) gAcc
                  unsafeWrite outBuf (d + 2) bAcc
                  unsafeWrite outBuf (d + 3) aAcc
              | otherwise = do
                  let !w  = unsafeAt hCoef (off + t)
                      !so = (sRow + lo + t) * 4
                      !r  = fromIntegral (unsafeAt src so)       :: Float
                      !g  = fromIntegral (unsafeAt src (so + 1)) :: Float
                      !b  = fromIntegral (unsafeAt src (so + 2)) :: Float
                      !a  = fromIntegral (unsafeAt src (so + 3)) :: Float
                      !wa = w * a
                  go (t + 1) (rAcc + wa * r) (gAcc + wa * g) (bAcc + wa * b) (aAcc + wa)
        go 0 0.0 0.0 0.0 0.0

-- Combine vertical taps into acc (tap-outer, stride-1 inner loops).
accumRowInit :: STUArray s Int Float -> STUArray s Int Float -> Int -> Int -> Float -> ST s ()
accumRowInit !acc !srcBuf !srcBase !stride !w =
  loopI 0 stride $ \k -> do
    !v <- unsafeRead srcBuf (srcBase + k)
    unsafeWrite acc k (w * v)
{-# INLINE accumRowInit #-}

accumRowAdd :: STUArray s Int Float -> STUArray s Int Float -> Int -> Int -> Float -> ST s ()
accumRowAdd !acc !srcBuf !srcBase !stride !w =
  loopI 0 stride $ \k -> do
    !prev <- unsafeRead acc k
    !v    <- unsafeRead srcBuf (srcBase + k)
    unsafeWrite acc k (prev + w * v)
{-# INLINE accumRowAdd #-}

storeRowOpaque :: STUArray s Int Word8 -> Int -> Int -> STUArray s Int Float -> ST s ()
storeRowOpaque !dst !ow !oy !acc = do
  let !dRow = oy * ow * 4
  loopI 0 ow $ \ox -> do
    let !k = ox * 3
        !d = dRow + ox * 4
    !r <- unsafeRead acc k
    !g <- unsafeRead acc (k + 1)
    !b <- unsafeRead acc (k + 2)
    unsafeWrite dst d       (toW8F r)
    unsafeWrite dst (d + 1) (toW8F g)
    unsafeWrite dst (d + 2) (toW8F b)
    unsafeWrite dst (d + 3) 255
{-# INLINE storeRowOpaque #-}

storeRowAlpha :: STUArray s Int Word8 -> Int -> Int -> STUArray s Int Float -> ST s ()
storeRowAlpha !dst !ow !oy !acc = do
  let !dRow = oy * ow * 4
  loopI 0 ow $ \ox -> do
    let !k = ox * 4
        !d = dRow + ox * 4
    !a <- unsafeRead acc (k + 3)
    if a < 0.5
      then do
        unsafeWrite dst d       0
        unsafeWrite dst (d + 1) 0
        unsafeWrite dst (d + 2) 0
        unsafeWrite dst (d + 3) 0
      else do
        !r <- unsafeRead acc k
        !g <- unsafeRead acc (k + 1)
        !b <- unsafeRead acc (k + 2)
        let !invA = 1.0 / a
        unsafeWrite dst d       (toW8F (r * invA))
        unsafeWrite dst (d + 1) (toW8F (g * invA))
        unsafeWrite dst (d + 2) (toW8F (b * invA))
        unsafeWrite dst (d + 3) (toW8F a)
{-# INLINE storeRowAlpha #-}

-- Horizontal-only band (vertical axis unchanged, zero scratch allocation).
resizeBandHOnlyOpaque :: Int -> Int -> UArray Int Word8 -> STUArray s Int Word8
                      -> AxisWeights -> Int -> Int -> ST s ()
resizeBandHOnlyOpaque !sw !ow !src !dst !hW !y0 !y1 = do
  let !hStart = awStart hW
      !hLen   = awLen hW
      !hOff   = awOff hW
      !hCoef  = awCoef hW
  loopI y0 y1 $ \oy -> do
    let !sRow = oy * sw
        !dRow = oy * ow * 4
    loopI 0 ow $ \ox -> do
      let !lo  = unsafeAt hStart ox
          !len = unsafeAt hLen ox
          !off = unsafeAt hOff ox
          go !t !rAcc !gAcc !bAcc
            | t >= len  = do
                let !d = dRow + ox * 4
                unsafeWrite dst d       (toW8F rAcc)
                unsafeWrite dst (d + 1) (toW8F gAcc)
                unsafeWrite dst (d + 2) (toW8F bAcc)
                unsafeWrite dst (d + 3) 255
            | otherwise = do
                let !w  = unsafeAt hCoef (off + t)
                    !so = (sRow + lo + t) * 4
                    !r  = fromIntegral (unsafeAt src so)       :: Float
                    !g  = fromIntegral (unsafeAt src (so + 1)) :: Float
                    !b  = fromIntegral (unsafeAt src (so + 2)) :: Float
                go (t + 1) (rAcc + w * r) (gAcc + w * g) (bAcc + w * b)
      go 0 0.0 0.0 0.0

resizeBandHOnlyAlpha :: Int -> Int -> UArray Int Word8 -> STUArray s Int Word8
                     -> AxisWeights -> Int -> Int -> ST s ()
resizeBandHOnlyAlpha !sw !ow !src !dst !hW !y0 !y1 = do
  let !hStart = awStart hW
      !hLen   = awLen hW
      !hOff   = awOff hW
      !hCoef  = awCoef hW
  loopI y0 y1 $ \oy -> do
    let !sRow = oy * sw
        !dRow = oy * ow * 4
    loopI 0 ow $ \ox -> do
      let !lo  = unsafeAt hStart ox
          !len = unsafeAt hLen ox
          !off = unsafeAt hOff ox
          go !t !rAcc !gAcc !bAcc !aAcc
            | t >= len  = do
                let !d = dRow + ox * 4
                if aAcc < 0.5
                  then do
                    unsafeWrite dst d       0
                    unsafeWrite dst (d + 1) 0
                    unsafeWrite dst (d + 2) 0
                    unsafeWrite dst (d + 3) 0
                  else do
                    let !invA = 1.0 / aAcc
                    unsafeWrite dst d       (toW8F (rAcc * invA))
                    unsafeWrite dst (d + 1) (toW8F (gAcc * invA))
                    unsafeWrite dst (d + 2) (toW8F (bAcc * invA))
                    unsafeWrite dst (d + 3) (toW8F aAcc)
            | otherwise = do
                let !w  = unsafeAt hCoef (off + t)
                    !so = (sRow + lo + t) * 4
                    !r  = fromIntegral (unsafeAt src so)       :: Float
                    !g  = fromIntegral (unsafeAt src (so + 1)) :: Float
                    !b  = fromIntegral (unsafeAt src (so + 2)) :: Float
                    !a  = fromIntegral (unsafeAt src (so + 3)) :: Float
                    !wa = w * a
                go (t + 1) (rAcc + wa * r) (gAcc + wa * g) (bAcc + wa * b) (aAcc + wa)
      go 0 0.0 0.0 0.0 0.0

-- Resample output rows [y0, y1) for a fully opaque image (3-channel fast path).
resizeBandOpaque :: Int -> Int -> UArray Int Word8 -> STUArray s Int Word8
                 -> AxisWeights -> AxisWeights -> Bool
                 -> STUArray s Int Float -> STUArray s Int Float
                 -> Int -> Int -> ST s ()
resizeBandOpaque !sw !ow !src !dst !hW !vW !useRing !acc !buf !y0 !y1
  | y0 >= y1  = pure ()
  | otherwise = do
      let !stride  = ow * 3
          !ringCap = awMaxTaps vW
          !vStart  = awStart vW
          !vLen    = awLen vW
          !vOff    = awOff vW
          !vCoef   = awCoef vW
      if useRing
        then do
          let goY !oy !nextSy
                | oy >= y1  = pure ()
                | otherwise = do
                    let !vLo       = unsafeAt vStart oy
                        !len       = unsafeAt vLen oy
                        !vHi       = vLo + len - 1
                        !off       = unsafeAt vOff oy
                        !fillStart = max nextSy vLo
                    loopI fillStart (vHi + 1) $ \sy ->
                      filterRowHOpaque sw ow src hW buf ((sy `rem` ringCap) * stride) sy
                    let !w0 = unsafeAt vCoef off
                    accumRowInit acc buf ((vLo `rem` ringCap) * stride) stride w0
                    loopI 1 len $ \t -> do
                      let !wt = unsafeAt vCoef (off + t)
                      accumRowAdd acc buf (((vLo + t) `rem` ringCap) * stride) stride wt
                    storeRowOpaque dst ow oy acc
                    goY (oy + 1) (max nextSy (vHi + 1))
          goY y0 (unsafeAt vStart y0)
        else
          loopI y0 y1 $ \oy -> do
            let !vLo = unsafeAt vStart oy
                !len = unsafeAt vLen oy
                !off = unsafeAt vOff oy
            filterRowHOpaque sw ow src hW buf 0 vLo
            accumRowInit acc buf 0 stride (unsafeAt vCoef off)
            loopI 1 len $ \t -> do
              filterRowHOpaque sw ow src hW buf 0 (vLo + t)
              accumRowAdd acc buf 0 stride (unsafeAt vCoef (off + t))
            storeRowOpaque dst ow oy acc

-- Resample output rows [y0, y1) in premultiplied alpha.
resizeBandAlpha :: Int -> Int -> UArray Int Word8 -> STUArray s Int Word8
                -> AxisWeights -> AxisWeights -> Bool
                -> STUArray s Int Float -> STUArray s Int Float
                -> Int -> Int -> ST s ()
resizeBandAlpha !sw !ow !src !dst !hW !vW !useRing !acc !buf !y0 !y1
  | y0 >= y1  = pure ()
  | otherwise = do
      let !stride  = ow * 4
          !ringCap = awMaxTaps vW
          !vStart  = awStart vW
          !vLen    = awLen vW
          !vOff    = awOff vW
          !vCoef   = awCoef vW
      if useRing
        then do
          let goY !oy !nextSy
                | oy >= y1  = pure ()
                | otherwise = do
                    let !vLo       = unsafeAt vStart oy
                        !len       = unsafeAt vLen oy
                        !vHi       = vLo + len - 1
                        !off       = unsafeAt vOff oy
                        !fillStart = max nextSy vLo
                    loopI fillStart (vHi + 1) $ \sy ->
                      filterRowHAlpha sw ow src hW buf ((sy `rem` ringCap) * stride) sy
                    let !w0 = unsafeAt vCoef off
                    accumRowInit acc buf ((vLo `rem` ringCap) * stride) stride w0
                    loopI 1 len $ \t -> do
                      let !wt = unsafeAt vCoef (off + t)
                      accumRowAdd acc buf (((vLo + t) `rem` ringCap) * stride) stride wt
                    storeRowAlpha dst ow oy acc
                    goY (oy + 1) (max nextSy (vHi + 1))
          goY y0 (unsafeAt vStart y0)
        else
          loopI y0 y1 $ \oy -> do
            let !vLo = unsafeAt vStart oy
                !len = unsafeAt vLen oy
                !off = unsafeAt vOff oy
            filterRowHAlpha sw ow src hW buf 0 vLo
            accumRowInit acc buf 0 stride (unsafeAt vCoef off)
            loopI 1 len $ \t -> do
              filterRowHAlpha sw ow src hW buf 0 (vLo + t)
              accumRowAdd acc buf 0 stride (unsafeAt vCoef (off + t))
            storeRowAlpha dst ow oy acc

------------------------------------------------------------------------------
-- Dialog helpers

-- Exact half-up rounding of @num / den@ for positive Integers, clamped to
-- @[1 .. maxBound :: Int]@.
roundRatioPos :: Integer -> Integer -> Int
roundRatioPos !num !den =
  let !q  = (2 * num + den) `div` (2 * den)
      !hi = fromIntegral (maxBound :: Int) :: Integer
  in fromInteger (max 1 (min hi q))

-- | Compute aspect-preserving target dimensions from either a target width
-- ('Left') or target height ('Right'). Uses exact rational half-up rounding
-- (@0.5@ rounds up) and clamps both sides to at least @1@ px.
fitAspect :: (Int, Int) -> Either Int Int -> (Int, Int)
fitAspect (!origW, !origH) target =
  let !w0 = fromIntegral (max 1 origW) :: Integer
      !h0 = fromIntegral (max 1 origH) :: Integer
  in case target of
       Left tw ->
         let !w = max 1 tw
             !h = roundRatioPos (fromIntegral w * h0) w0
         in (w, h)
       Right th ->
         let !h = max 1 th
             !w = roundRatioPos (fromIntegral h * w0) h0
         in (w, h)

-- | Scale dimensions by a percentage (e.g. @50.0@ halves each side, @200.0@
-- doubles each side). Uses half-up rounding (@floor (v + 0.5)@) and clamps
-- both sides to at least @1@ px. Non-positive or @NaN@ percentages yield
-- @(1, 1)@.
scalePercent :: (Int, Int) -> Double -> (Int, Int)
scalePercent (!origW, !origH) !pct = (scaleAxis origW pct, scaleAxis origH pct)
  where
    scaleAxis :: Int -> Double -> Int
    scaleAxis !dim !p
      | isNaN p || p <= 0.0 = 1
      | isInfinite p        = maxPixels
      | otherwise =
          let !v = (fromIntegral (max 1 dim) * p) / 100.0
          in if v >= fromIntegral (maxBound :: Int)
               then maxBound
               else max 1 (floor (v + 0.5))

------------------------------------------------------------------------------
-- Cost estimation (inline vs background job)

-- | Rough work estimate (in weighted tap/copy units, saturated at
-- @maxBound :: Int@) for a whole-picture transform on an image of size
-- @(sw, sh)@. Compare against 'transformSyncCostMax' to choose inline
-- execution versus a background job.
--
-- Calibration from measured -O2 timings (4 workers, @-N4 -qm -A1m@):
--
-- * Van Gogh 1280×1014 (1.30 MP): turns 1.0–2.4 ms (cost 1.3M–3.9M, inline),
--   resize 25% 9.4 ms (cost 9.7M, inline), resize 50% 11.4 ms (cost 11.7M,
--   inline), resize 300% (11.7 MP out) 67–68 ms (cost 62.3M, background job).
-- * 28 MP (6000×4667): FlipH/FlipV 22–30 ms (cost 28M–56M, background job),
--   TurnCW 30–33 ms (cost 84M, background job), resize 50% 235 ms (cost 252M,
--   background job).
transformCost :: (Int, Int) -> TransformOp -> Int
transformCost (!sw0, !sh0) op =
  let !sw   = fromIntegral (max 0 sw0) :: Integer
      !sh   = fromIntegral (max 0 sh0) :: Integer
      !area = sw * sh
      !raw  = case op of
        OpTurn FlipV   -> area
        OpTurn FlipH   -> area * 2
        OpTurn Turn180 -> area * 2
        OpTurn TurnCW  -> area * 3
        OpTurn TurnCCW -> area * 3
        OpResize ow0 oh0 ->
          let !ow = fromIntegral (max 0 ow0) :: Integer
              !oh = fromIntegral (max 0 oh0) :: Integer
          in if ow == sw && oh == sh
               then 0
               else
                 let !hTaps
                       | ow == sw  = ow
                       | ow < sw   = 6 * sw
                       | otherwise = 4 * ow
                     !vTaps
                       | oh == sh  = oh
                       | oh < sh   = 6 * sh
                       | otherwise = 4 * oh
                 in sh * hTaps + ow * vTaps
      !cap = fromIntegral (maxBound :: Int) :: Integer
  in fromInteger (min cap raw)

-- | Cost threshold at or below which a transform completes inline within one
-- UI frame (~15–20 ms at -O2). Above this, dispatch on a background job.
transformSyncCostMax :: Int
transformSyncCostMax = 15000000
