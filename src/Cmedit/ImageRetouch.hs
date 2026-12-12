{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE RankNTypes #-}
{-# LANGUAGE ScopedTypeVariables #-}
-- | Pure pixel algorithms for clone stamp, healing brush (gradient-domain
-- Poisson seamless cloning) and spot healing.
--
-- This is a leaf pixel-processing module (imports only "Cmedit.Geom",
-- "Cmedit.Image" and "Cmedit.JxlPar"). All operations work on a stroke's
-- clipped bounding box and return @(before, after)@ 'Patch' rectangles so the
-- editor's undo stack stores only the touched region rather than whole images.
--
-- __Coordinate convention.__ Pixel @(x, y)@ covers @[x, x+1) x [y, y+1)@ with
-- its centre at @(x + 0.5, y + 0.5)@, matching "Cmedit.ImageCrop" and
-- "Cmedit.Raster". Aligned clone/heal offsets @(dx, dy)@ map each destination
-- pixel @(x, y)@ to source @(x + dx, y + dy)@. Sources outside the image clamp
-- to the nearest image edge pixel.
--
-- __Clone stamp ('OpClone').__ Reads exclusively from the original input
-- 'Image' (never from pixels already written by the same stroke). Integer
-- offsets are exact copies where mask coverage is 1; sub-pixel offsets use
-- premultiplied-alpha bilinear filtering. Soft edges blend RGB weighted by
-- alpha (premultiplied linear interpolation, un-premultiplied back to straight
-- RGBA).
--
-- __Healing brush ('OpHeal').__ Gradient-domain seamless cloning (Pérez et al.
-- 2003) in membrane form: inside the stroke mask @Omega@, solves the Laplace
-- equation @Delta m = 0@ per RGB channel with Dirichlet boundary
-- @m = dest - src@ on @dOmega@ (and Neumann boundary where @Omega@ touches an
-- image border), then sets @healed = src + m@ and keeps the destination alpha.
-- Solved with a cell-centred multigrid V-cycle (Red-Black Gauss-Seidel
-- smoother, 2x2 box restriction, bilinear prolongation) capped at
-- 'maxSolverIters' cycles and 'maxHealPixels' solver-domain pixels. When the
-- solver domain is large and multiple capabilities are active, the three
-- independent RGB channels run in parallel through
-- 'Cmedit.JxlPar.parOrderedResumable' (byte-identical at any worker count).
-- The healed result reaches full strength at a small fraction of the brush's
-- edge coverage ('healBlend'): the solve is already seamless at the mask's
-- boundary, so only a thin anti-aliasing rim blends with the original.
--
-- __Spot healing ('OpSpot').__ Deterministically searches candidate integer
-- offsets in a bounded window around the stroke bounding box, scoring each by
-- boundary-ring SSD outside the mask while penalising self-overlap with the
-- mask, then runs Poisson healing from the best candidate. Falls back to pure
-- Laplace membrane fill (@src = 0@) if no suitable candidate exists (for
-- example, near image borders or when the mask fills the image).
--
-- __Conservative read-or-write region ('retouchReadWriteRect').__ Reports a
-- bounding rectangle in image pixels covering every pixel 'applyRetouch' may
-- read or write (destination mask box, shifted source region with bilinear
-- padding, Poisson boundary ring, and Spot Heal's automatic search window plus
-- refinement margin), allowing higher layers to flatten only the vector
-- annotations that can actually affect the stroke.
--
-- A hot pixel-loop module (no @-fno-spec-constr@ pragma).
module Cmedit.ImageRetouch
  ( -- * Types
    Brush(..)
  , RetouchOp(..), RegionFilter(..), checkFilterBox
  , Mask(..)
  , Patch(..)
    -- * Named limits
  , maxBrushRadius
  , maxHealBrushRadius
  , maxStrokePoints
  , maxRetouchPixels
  , maxHealPixels
  , maxSolverIters
  , maxSpotCandidates
  , maxSpotRingSamples
    -- * Masks, geometry and preview helpers
  , strokeMask
  , checkStrokeBox
  , strokeBoxFits
  , retouchReadWriteRect
  , retouchRegions
  , maskEmpty
  , patchEmpty
  , sourceOffset
  , sourcePointAt
  , sourcePointForOffset
    -- * Retouching
  , applyRetouch
  , applyRetouchAfter
  , applyRetouchAfterWith
  , clonePreview
  , clonePreviewFrom
  , spotSourceOffset
    -- * Incremental live clone preview
  , PixelSource(..)
  , imagePixelSource
  , LiveClonePreview
  , newLiveClonePreview
  , newLiveClonePreviewFrom
  , extendLiveClonePreview
  , liveClonePreviewPatch
  , liveClonePreviewBytes
  , liveClonePreviewScale
    -- * Patches
  , extractPatch
  , applyPatch
  , applyPatches
  , applyPatchInPlace
  ) where

import Control.Monad (when, forM_)
import Control.Monad.ST (ST, runST)
import Control.Monad.ST.Unsafe (unsafeIOToST)
import Data.Array (Array)
import qualified Data.Array as A
import Data.Array.Base (unsafeAt, unsafeRead, unsafeWrite, unsafeFreeze, unsafeThaw, unsafeNewArray_)
import Data.Array.IO (IOArray, IOUArray)
import Data.Array.MArray (thaw)
import Data.Array.ST (STArray, STUArray, newArray, newArray_, readArray, writeArray)
import Data.Array.Unboxed (UArray, bounds, listArray)
import Data.Bits ((.&.), shiftR)
import Data.IORef (IORef, newIORef, readIORef, writeIORef)
import Data.Ix (rangeSize)
import Data.List (sortBy)
import Data.Maybe (isNothing)
import Data.Ord (comparing)
import Data.STRef (newSTRef, readSTRef, writeSTRef, modifySTRef')
import Data.Word (Word8)

import Cmedit.Geom (Pt(..))
import Cmedit.Image (Image(..), maxPixels)
import Cmedit.JxlPar (parOrderedResumable, parWorkers)

------------------------------------------------------------------------------
-- Public types

-- | Brush radius (in source pixels) and edge hardness (@0@ = soft falloff from
-- centre to edge, @1@ = hard edge with 1 px anti-aliased rim).
data Brush = Brush
  { brRadius   :: !Double
  , brHardness :: !Double
  } deriving (Eq, Show)

data RegionFilter = BoxBlur | Pixelate deriving (Eq, Show)

-- | Retouch operation. For 'OpClone' and 'OpHeal', @opOffset = (dx, dy)@ means
-- each destination pixel @(x, y)@ samples @(x + dx, y + dy)@ in the original
-- image.
data RetouchOp
  = OpClone { opOffset :: !(Double, Double) }
  | OpHeal  { opOffset :: !(Double, Double) }
  | OpSpot
  | OpFilter !RegionFilter !Int -- ^ Rectangle between endpoints, size in source pixels.
  deriving (Eq, Show)

-- | Stroke coverage mask over a clipped bounding box in source pixels.
-- 'mCov' has bounds @(0, mW * mH - 1)@ (or @(0, -1)@ when empty) with values
-- in @[0..255]@ representing coverage @[0..1]@.
data Mask = Mask
  { mX   :: !Int
  , mY   :: !Int
  , mW   :: !Int
  , mH   :: !Int
  , mCov :: !(UArray Int Word8)
  } deriving (Eq, Show)

-- | A rectangular straight-alpha RGBA patch. 'pPix' has bounds
-- @(0, pW * pH * 4 - 1)@ (or @(0, -1)@ when empty).
data Patch = Patch
  { pX   :: !Int
  , pY   :: !Int
  , pW   :: !Int
  , pH   :: !Int
  , pPix :: !(UArray Int Word8)
  } deriving (Eq, Show)

------------------------------------------------------------------------------
-- Named limits (hostile-input bounds)

-- | Maximum allowed brush radius in source pixels.
maxBrushRadius :: Double
maxBrushRadius = 512.0

-- | Maximum brush radius in decoded pixels for Heal and Spot Heal, chosen so
-- even a full-diameter single click plus its 1 px solver boundary ring fits
-- comfortably under 'maxHealPixels'.
maxHealBrushRadius :: Double
maxHealBrushRadius = 210.0

-- | Maximum number of points accepted in a single stroke path.
maxStrokePoints :: Int
maxStrokePoints = 100000

-- | Maximum number of pixels in a Clone stroke's clipped bounding box
-- (4 megapixels = 16 MiB per patch, 32 MiB for a before/after pair, well
-- within the 64 MiB undo budget so a single stroke never wipes undo history).
maxRetouchPixels :: Int
maxRetouchPixels = 4 * 1024 * 1024

-- | Maximum number of pixels in the Poisson solver's padded bounding box
-- (1.6 megapixels, about 1264x1264: a stroke bbox plus its 1 px border ring).
maxHealPixels :: Int
maxHealPixels = 1600000

-- | Maximum number of multigrid V-cycles per channel in the Poisson solver.
maxSolverIters :: Int
maxSolverIters = 64

-- | Maximum number of candidate offsets evaluated in spot healing's coarse
-- search (plus up to 64 local refinement probes).
maxSpotCandidates :: Int
maxSpotCandidates = 448

-- | Maximum number of boundary-ring pixels scored per spot-heal candidate.
maxSpotRingSamples :: Int
maxSpotRingSamples = 256

-- Internal constants for spot healing and solver termination.
maxSpotInteriorSamples :: Int
maxSpotInteriorSamples = 128

maxSpotRefineCandidates :: Int
maxSpotRefineCandidates = 64

spotRingWidth :: Int
spotRingWidth = 2

-- Maximum per-pixel RGB SSD on the boundary ring before falling back to pure
-- Laplace fill (roughly average channel error > 90/255 across all 3 channels).
maxSpotMatchSsd :: Double
maxSpotMatchSsd = 3.0 * 90.0 * 90.0

-- Convergence threshold on the discrete Laplacian residual (in 0..255 units).
solverResTol :: Double
solverResTol = 1e-3

-- Minimum solver-domain pixel count to run the 3 RGB channels in parallel.
parHealThreshold :: Int
parHealThreshold = 8192

maxMgLevels :: Int
maxMgLevels = 12

-- | Why a Spot Heal stroke that leaves no picture around it does nothing.
spotNoRingMsg :: String
spotNoRingMsg =
  "the stroke covers the whole picture, so there is nothing around it to heal from"

------------------------------------------------------------------------------
-- Small utilities and validation

emptyU8 :: UArray Int Word8
emptyU8 = listArray (0, -1) []

emptyMask :: Mask
emptyMask = Mask 0 0 0 0 emptyU8

emptyPatch :: Patch
emptyPatch = Patch 0 0 0 0 emptyU8

-- | True when the mask covers no pixels.
maskEmpty :: Mask -> Bool
maskEmpty m = mW m <= 0 || mH m <= 0

-- | True when the patch covers no pixels.
patchEmpty :: Patch -> Bool
patchEmpty p = pW p <= 0 || pH p <= 0

-- | Compute the aligned offset @(dx, dy)@ from a sampled source point to the
-- start of a destination stroke, such that @dest + offset == source@.
sourceOffset :: Pt -> Pt -> (Double, Double)
sourceOffset (Pt sx sy) (Pt dx dy) = (sx - dx, sy - dy)
{-# INLINE sourceOffset #-}

-- | Source sample point corresponding to destination point @p@ for a given
-- aligned offset @(dx, dy)@.
sourcePointForOffset :: (Double, Double) -> Pt -> Pt
sourcePointForOffset (dx, dy) (Pt x y) = Pt (x + dx) (y + dy)
{-# INLINE sourcePointForOffset #-}

-- | Source sample point corresponding to destination point @p@ (for drawing
-- the source crosshair): 'Just' for 'OpClone' and 'OpHeal', 'Nothing' for
-- 'OpSpot'.
sourcePointAt :: RetouchOp -> Pt -> Maybe Pt
sourcePointAt (OpClone off) p = Just (sourcePointForOffset off p)
sourcePointAt (OpHeal off)  p = Just (sourcePointForOffset off p)
sourcePointAt OpFilter{}    _ = Nothing
sourcePointAt OpSpot        _ = Nothing
{-# INLINE sourcePointAt #-}

isFinite :: Double -> Bool
isFinite x = not (isNaN x || isInfinite x)
{-# INLINE isFinite #-}

clampI :: Int -> Int -> Int -> Int
clampI lo hi x
  | x < lo    = lo
  | x > hi    = hi
  | otherwise = x
{-# INLINE clampI #-}

clampD :: Double -> Double -> Double -> Double
clampD lo hi x
  | x < lo    = lo
  | x > hi    = hi
  | otherwise = x
{-# INLINE clampD #-}

toW8 :: Double -> Word8
toW8 v
  | v <= 0    = 0
  | v >= 255  = 255
  | otherwise = fromIntegral (floor (v + 0.5) :: Int)
{-# INLINE toW8 #-}

-- Safe conversion from Double to Int clamped to [lo, hi], avoiding Int
-- overflow on extreme Double values like 1e30.
floorClampI :: Int -> Int -> Double -> Int
floorClampI lo hi v
  | v <= fromIntegral lo = lo
  | v >= fromIntegral hi = hi
  | otherwise            = clampI lo hi (floor v)
{-# INLINE floorClampI #-}

validateDims :: (Int, Int) -> Either String ()
validateDims (w, h)
  | w <= 0 || h <= 0 =
      Left "Picture dimensions must be positive"
  | w > maxPixels || h > maxPixels
    || (fromIntegral w :: Integer) * fromIntegral h > fromIntegral maxPixels =
      Left ("Picture exceeds the maximum size (" ++ show (maxPixels `div` 1000000) ++ " megapixels)")
  | otherwise = Right ()

validateImage :: Image -> Either String ()
validateImage (Image w h _ pix) = do
  validateDims (w, h)
  let !expected = w * h * 4
  if bounds pix /= (0, expected - 1)
    then Left "Picture pixel buffer has an unexpected size"
    else Right ()

validateBrush :: Brush -> Either String ()
validateBrush (Brush r h)
  | not (isFinite r) || r <= 0 =
      Left "Brush size must be positive"
  | r > maxBrushRadius =
      Left ("Brush radius is too large (maximum " ++ show (round maxBrushRadius :: Int) ++ " px)")
  | not (isFinite h) || h < 0 || h > 1 =
      Left "Brush hardness must be between 0 and 1"
  | otherwise = Right ()

validateOffset :: (Double, Double) -> Either String ()
validateOffset (dx, dy)
  | not (isFinite dx) || not (isFinite dy) =
      Left "Retouch source offset is invalid"
  | otherwise = Right ()

-- Walk the path once, validating non-emptiness, length cap, finite
-- coordinates, and computing its raw axis-aligned bounding box.
validatePath :: [Pt] -> Either String (Double, Double, Double, Double)
validatePath [] = Left "Retouch stroke has no points"
validatePath (Pt x0 y0 : rest)
  | not (isFinite x0 && isFinite y0) = Left "Retouch stroke has invalid coordinates"
  | otherwise = go (1 :: Int) x0 y0 x0 y0 rest
  where
    go !_ !minX !minY !maxX !maxY [] = Right (minX, minY, maxX, maxY)
    go !n !minX !minY !maxX !maxY (Pt x y : ps)
      | n >= maxStrokePoints = Left ("Retouch stroke is too long (maximum " ++ show maxStrokePoints ++ " points)")
      | not (isFinite x && isFinite y) = Left "Retouch stroke has invalid coordinates"
      | otherwise = go (n + 1) (min minX x) (min minY y) (max maxX x) (max maxY y) ps

-- Check if a Double offset is effectively an integer (and safely fits in Int
-- without overflow when added to image coordinates).
asIntOffset :: (Double, Double) -> Maybe (Int, Int)
asIntOffset (dx, dy)
  | abs dx < 1e9 && abs dy < 1e9
    && abs (dx - fromIntegral ix) < 1e-9
    && abs (dy - fromIntegral iy) < 1e-9 = Just (ix, iy)
  | otherwise = Nothing
  where
    ix = round dx :: Int
    iy = round dy :: Int
{-# INLINE asIntOffset #-}

-- Strict integer loop over [a, b).
unsafeFreezeU8 :: STUArray s Int Word8 -> ST s (UArray Int Word8)
unsafeFreezeU8 = unsafeFreeze
{-# INLINE unsafeFreezeU8 #-}

unsafeFreezeUD :: STUArray s Int Double -> ST s (UArray Int Double)
unsafeFreezeUD = unsafeFreeze
{-# INLINE unsafeFreezeUD #-}

loopI :: Int -> Int -> (Int -> ST s ()) -> ST s ()
loopI a b body = go a
  where
    go !i
      | i >= b    = pure ()
      | otherwise = body i >> go (i + 1)
{-# INLINE loopI #-}

------------------------------------------------------------------------------
-- Brush falloff and stroke mask

-- Inner solid radius r0 and outer falloff radius r1 for a brush.
-- At hardness = 1, r0 = max 0 (r - 0.5) and r1 = r + 0.5 (1 px AA rim).
-- At hardness = 0, r0 = 0 and r1 = r (smooth falloff across the whole radius).
brushRadii :: Brush -> (Double, Double)
brushRadii (Brush r h) =
  let !r0 = max 0 (h * (r - 0.5))
      !r1 = r + 0.5 * h
  in (r0, r1)
{-# INLINE brushRadii #-}

-- Smoothstep brush coverage in [0..255] for Euclidean distance d from the
-- stroke skeleton.
brushCov :: Double -> Double -> Double -> Word8
brushCov !r0 !r1 !d
  | d <= r0   = 255
  | d >= r1   = 0
  | otherwise =
      let !u = (r1 - d) / (r1 - r0)
          !s = u * u * (3.0 - 2.0 * u)
      in toW8 (s * 255.0)
{-# INLINE brushCov #-}

-- Compute the stroke's clipped pixel bounding box (x0, y0, mw, mh), or Nothing
-- if completely outside the image.
clippedMaskBox :: Brush -> (Int, Int) -> (Double, Double, Double, Double) -> Maybe (Int, Int, Int, Int)
clippedMaskBox br (iw, ih) (pMinX, pMinY, pMaxX, pMaxY)
  | pMaxX + r1 <= 0 || pMinX - r1 >= fromIntegral iw
    || pMaxY + r1 <= 0 || pMinY - r1 >= fromIntegral ih = Nothing
  | x0 > x1 || y0 > y1 = Nothing
  | otherwise = Just (x0, y0, x1 - x0 + 1, y1 - y0 + 1)
  where
    !(_, r1) = brushRadii br
    !x0 = floorClampI 0 (iw - 1) (pMinX - r1)
    !y0 = floorClampI 0 (ih - 1) (pMinY - r1)
    !x1 = floorClampI 0 (iw - 1) (pMaxX + r1)
    !y1 = floorClampI 0 (ih - 1) (pMaxY + r1)

-- Validate a Clone stroke's clipped bounding box against 'maxRetouchPixels'
-- before allocating mask or patch buffers.
checkRetouchBox :: (Int, Int, Int, Int) -> Either String ()
checkRetouchBox (_, _, mw, mh)
  | mw > maxRetouchPixels || mh > maxRetouchPixels
    || (fromIntegral mw :: Integer) * fromIntegral mh > fromIntegral maxRetouchPixels =
      let !side = floor (sqrt (fromIntegral maxRetouchPixels :: Double)) :: Int
      in Left ("Clone strokes are limited to about " ++ show side ++ "\x00D7" ++ show side
               ++ " pixels; release and start another stroke")
  | otherwise = Right ()

-- Compute and validate the 1 px padded Poisson solver domain before doing any
-- allocation or rasterisation.
checkHealBox :: (Int, Int) -> (Int, Int, Int, Int) -> Either String (Int, Int, Int, Int)
checkHealBox (iw, ih) (mx, my, mw, mh)
  | bw > maxHealPixels || bh > maxHealPixels
    || (fromIntegral bw :: Integer) * fromIntegral bh > fromIntegral maxHealPixels =
      let !side = floor (sqrt (fromIntegral maxHealPixels :: Double)) :: Int
      in Left ("Heal strokes are limited to about " ++ show side ++ "\x00D7" ++ show side
               ++ " pixels; release and start another stroke")
  | otherwise = Right (bx0, by0, bw, bh)
  where
    !bx0 = max 0 (mx - 1)
    !by0 = max 0 (my - 1)
    !bx1 = min (iw - 1) (mx + mw)
    !by1 = min (ih - 1) (my + mh)
    !bw  = bx1 - bx0 + 1
    !bh  = by1 - by0 + 1

-- | Validate that a stroke with raw path bounding box @(minX, minY, maxX, maxY)@
-- (in decoded image pixels) fits within the area cap for Heal (@isHeal = True@)
-- or Clone (@isHeal = False@), returning the exact same 'Left' error message as
-- 'applyRetouch' when over the cap.
checkStrokeBox :: Bool -> Brush -> (Int, Int) -> (Double, Double, Double, Double) -> Either String ()
checkStrokeBox isHeal br dims@(iw, ih) bbox
  | iw <= 0 || ih <= 0 = Right ()
  | otherwise = case clippedMaskBox br dims bbox of
      Nothing  -> Right ()
      Just box -> if isHeal then () <$ checkHealBox dims box else checkRetouchBox box

-- | Check whether a stroke with raw path bounding box @(minX, minY, maxX, maxY)@
-- (in decoded image pixels) fits within the area cap for Heal (@isHeal = True@)
-- or Clone (@isHeal = False@). Uses the exact same box check as 'applyRetouch'.
strokeBoxFits :: Bool -> Brush -> (Int, Int) -> (Double, Double, Double, Double) -> Bool
strokeBoxFits isHeal br dims bbox = case checkStrokeBox isHeal br dims bbox of
  Right () -> True
  Left  _  -> False

-- | Conservative bounding rectangle @(x0, y0, w, h)@ in image pixels covering
-- every pixel that 'applyRetouch' may read from or write to, or 'Nothing' when
-- the stroke lies completely outside the image.
--
-- * 'OpClone': union of the clipped destination mask box and its shifted source
--   box (exact for integer offsets; 2x2 bilinear footprint for fractional
--   offsets, edge-clamped to the image).
-- * 'OpHeal': union of the 1 px padded Poisson solver domain (which includes
--   the Dirichlet boundary ring) and its shifted source box.
-- * 'OpSpot': the stroke mask box expanded by the boundary-ring width
--   ('spotRingWidth'), the coarse candidate search radius, and the local
--   refinement margin (4 px), clamped to the image.
retouchReadWriteRect :: (Int, Int) -> Brush -> [Pt] -> RetouchOp
                     -> Either String (Maybe (Int, Int, Int, Int))
retouchReadWriteRect dims@(iw, ih) br pts op = do
  validateDims dims
  validateBrush br
  case op of
    OpClone off -> validateOffset off
    OpHeal  off -> validateOffset off
    OpFilter{}  -> Right ()
    OpSpot      -> Right ()
  bbox <- validatePath pts
  case operationBox op br dims bbox of
    Nothing -> Right Nothing
    Just (mx, my, mw, mh) ->
      let !mx1 = mx + mw - 1
          !my1 = my + mh - 1
          shiftedBox !lx0 !ly0 !lx1 !ly1 off@(dx, dy) = case asIntOffset off of
            Just (dxI, dyI) ->
              ( clampI 0 (iw - 1) (lx0 + dxI)
              , clampI 0 (ih - 1) (ly0 + dyI)
              , clampI 0 (iw - 1) (lx1 + dxI)
              , clampI 0 (ih - 1) (ly1 + dyI) )
            Nothing ->
              ( clampI 0 (iw - 1) (floorClampI (-1) iw (fromIntegral lx0 + dx))
              , clampI 0 (ih - 1) (floorClampI (-1) ih (fromIntegral ly0 + dy))
              , clampI 0 (iw - 1) (floorClampI (-1) iw (fromIntegral lx1 + dx) + 1)
              , clampI 0 (ih - 1) (floorClampI (-1) ih (fromIntegral ly1 + dy) + 1) )
          unionBox (!ax0, !ay0, !ax1, !ay1) (!bx0, !by0, !bx1, !by1) =
            let !x0 = min ax0 bx0
                !y0 = min ay0 by0
                !x1 = max ax1 bx1
                !y1 = max ay1 by1
            in (x0, y0, x1 - x0 + 1, y1 - y0 + 1)
      in Right $ Just $ case op of
           OpClone off ->
             unionBox (mx, my, mx1, my1) (shiftedBox mx my mx1 my1 off)
           OpHeal off ->
             let !bx0 = max 0 (mx - 1)
                 !by0 = max 0 (my - 1)
                 !bx1 = min (iw - 1) (mx + mw)
                 !by1 = min (ih - 1) (my + mh)
             in unionBox (bx0, by0, bx1, by1) (shiftedBox bx0 by0 bx1 by1 off)
           OpFilter{} -> (mx,my,mw,mh)
           OpSpot ->
             let !rx0 = max 0 (mx - spotRingWidth)
                 !ry0 = max 0 (my - spotRingWidth)
                 !rx1 = min (iw - 1) (mx1 + spotRingWidth)
                 !ry1 = min (ih - 1) (my1 + spotRingWidth)
                 !searchRx = min (iw - 1) (max 8 (mw * 2))
                 !searchRy = min (ih - 1) (max 8 (mh * 2))
                 -- Local refinement in findSpotOffset probes up to rad = min 4 step beyond searchR.
                 !maxDx = searchRx + 4
                 !maxDy = searchRy + 4
                 !sx0 = max 0 (rx0 - maxDx)
                 !sy0 = max 0 (ry0 - maxDy)
                 !sx1 = min (iw - 1) (rx1 + maxDx)
                 !sy1 = min (ih - 1) (ry1 + maxDy)
             in (sx0, sy0, sx1 - sx0 + 1, sy1 - sy0 + 1)

-- | Shifted source rectangle in image pixels needed to sample @[lx0..lx0+lw-1]
-- x [ly0..ly0+lh-1]@ at offset @(dx, dy)@ (exact for integer offsets, 2x2
-- bilinear footprint for fractional offsets, edge-clamped to @(iw, ih)@).
shiftedBoxRect :: (Int, Int) -> (Int, Int, Int, Int) -> (Double, Double) -> (Int, Int, Int, Int)
shiftedBoxRect (iw, ih) (lx0, ly0, lw, lh) off@(dx, dy) =
  let !lx1 = lx0 + lw - 1
      !ly1 = ly0 + lh - 1
      !(sx0, sy0, sx1, sy1) = case asIntOffset off of
        Just (dxI, dyI) ->
          ( clampI 0 (iw - 1) (lx0 + dxI)
          , clampI 0 (ih - 1) (ly0 + dyI)
          , clampI 0 (iw - 1) (lx1 + dxI)
          , clampI 0 (ih - 1) (ly1 + dyI) )
        Nothing ->
          ( clampI 0 (iw - 1) (floorClampI (-1) iw (fromIntegral lx0 + dx))
          , clampI 0 (ih - 1) (floorClampI (-1) ih (fromIntegral ly0 + dy))
          , clampI 0 (iw - 1) (floorClampI (-1) iw (fromIntegral lx1 + dx) + 1)
          , clampI 0 (ih - 1) (floorClampI (-1) ih (fromIntegral ly1 + dy) + 1) )
  in (sx0, sy0, sx1 - sx0 + 1, sy1 - sy0 + 1)

-- | Conservative Spot Heal search window in image pixels around write box
-- @(mx, my, mw, mh)@ (covers the 1 px solver domain, 2 px ring, coarse search
-- radius, and local refinement margin).
spotSearchBox :: (Int, Int) -> (Int, Int, Int, Int) -> (Int, Int, Int, Int)
spotSearchBox (iw, ih) (mx, my, mw, mh) =
  let !mx1 = mx + mw - 1
      !my1 = my + mh - 1
      !rx0 = max 0 (mx - spotRingWidth)
      !ry0 = max 0 (my - spotRingWidth)
      !rx1 = min (iw - 1) (mx1 + spotRingWidth)
      !ry1 = min (ih - 1) (my1 + spotRingWidth)
      !searchRx = min (iw - 1) (max 8 (mw * 2))
      !searchRy = min (ih - 1) (max 8 (mh * 2))
      !maxDx = searchRx + 4
      !maxDy = searchRy + 4
      !sx0 = max 0 (rx0 - maxDx)
      !sy0 = max 0 (ry0 - maxDy)
      !sx1 = min (iw - 1) (rx1 + maxDx)
      !sy1 = min (ih - 1) (ry1 + maxDy)
  in (sx0, sy0, sx1 - sx0 + 1, sy1 - sy0 + 1)

-- | Return the stroke's write rectangle @W@ (clipped mask box: the only pixels
-- modified by 'applyRetouch') together with the list of read rectangles that
-- 'applyRetouch' reads from, or 'Nothing' if the stroke lies completely outside
-- the image. Separating @W@ from the read rectangles lets callers read source
-- pixels from the presented picture without baking untouched source drawings.
retouchRegions :: (Int, Int) -> Brush -> [Pt] -> RetouchOp
               -> Either String (Maybe ((Int, Int, Int, Int), [(Int, Int, Int, Int)]))
retouchRegions dims@(iw, ih) br pts op = do
  validateDims dims
  validateBrush br
  case op of
    OpClone off -> validateOffset off
    OpHeal  off -> validateOffset off
    OpFilter{}  -> Right ()
    OpSpot      -> Right ()
  bbox <- validatePath pts
  case operationBox op br dims bbox of
    Nothing -> Right Nothing
    Just wBox@(mx, my, mw, mh) ->
      let readsList = case op of
            OpClone off ->
              let !sBox = shiftedBoxRect dims wBox off
              in if sBox == wBox then [wBox] else [wBox, sBox]
            OpHeal off ->
              let !bx0 = max 0 (mx - 1)
                  !by0 = max 0 (my - 1)
                  !bx1 = min (iw - 1) (mx + mw)
                  !by1 = min (ih - 1) (my + mh)
                  !dBox = (bx0, by0, bx1 - bx0 + 1, by1 - by0 + 1)
                  !sBox = shiftedBoxRect dims dBox off
              in if sBox == dBox then [dBox] else [dBox, sBox]
            OpFilter{} -> [wBox]
            OpSpot -> [spotSearchBox dims wBox]
      in Right (Just (wBox, readsList))

-- | Rasterise a brush stroke polyline into a coverage 'Mask' clipped to
-- @(imgW, imgH)@. Each pixel receives the maximum coverage over all points and
-- segments of the path (exact union, never additive over-accumulation).
-- Returns 'Left' on invalid dimensions, brush, or stroke path. Returns an
-- empty 'Mask' if the stroke lies completely outside the image.
strokeMask :: Brush -> [Pt] -> (Int, Int) -> Either String Mask
strokeMask br pts dims = do
  validateDims dims
  validateBrush br
  bbox <- validatePath pts
  case clippedMaskBox br dims bbox of
    Nothing  -> Right emptyMask
    Just box -> Right (strokeMaskBox br pts box)

strokeMaskBox :: Brush -> [Pt] -> (Int, Int, Int, Int) -> Mask
strokeMaskBox br pts (!x0, !y0, !mw, !mh) = runST $ do
  arr <- newArray (0, mw * mh - 1) 0 :: ST s (STUArray s Int Word8)
  case pts of
    []     -> pure ()
    [p]    -> stampCircle arr p
    (p:ps) -> stampPoly arr p ps
  Mask x0 y0 mw mh <$> unsafeFreezeU8 arr
  where
    !(r0, r1) = brushRadii br
    !r1Sq     = r1 * r1
    !r0Sq     = r0 * r0
    !x1       = x0 + mw - 1
    !y1       = y0 + mh - 1

    stampCircle :: forall s. STUArray s Int Word8 -> Pt -> ST s ()
    stampCircle arr (Pt cx cy) = do
      let !sx0 = floorClampI x0 x1 (cx - r1)
          !sy0 = floorClampI y0 y1 (cy - r1)
          !sx1 = floorClampI x0 x1 (cx + r1)
          !sy1 = floorClampI y0 y1 (cy + r1)
      when (cx + r1 > fromIntegral x0 && cx - r1 < fromIntegral (x1 + 1)
            && cy + r1 > fromIntegral y0 && cy - r1 < fromIntegral (y1 + 1)) $
        loopI sy0 (sy1 + 1) $ \y -> do
          let !dy  = (fromIntegral y + 0.5) - cy
              !dy2 = dy * dy
              !row = (y - y0) * mw
          loopI sx0 (sx1 + 1) $ \x -> do
            let !dx = (fromIntegral x + 0.5) - cx
                !d2 = dx * dx + dy2
            when (d2 < r1Sq) $ do
              let !idx = row + (x - x0)
              old <- unsafeRead arr idx
              when (old < 255) $ do
                let !c = if d2 <= r0Sq then 255 else brushCov r0 r1 (sqrt d2)
                when (c > old) $ unsafeWrite arr idx c

    stampPoly :: forall s. STUArray s Int Word8 -> Pt -> [Pt] -> ST s ()
    stampPoly arr pStart rest = go pStart rest
      where
        go !p0 [] = stampCircle arr p0
        go !p0 [p1] = stampSegment arr p0 p1
        go !p0@(Pt ax ay) (p1@(Pt bx by) : ps) =
          let !dx = bx - ax
              !dy = by - ay
          in if dx * dx + dy * dy < 0.0625   -- < 0.25 px jitter point
               then go p0 ps
               else stampSegment arr p0 p1 >> go p1 ps

    stampSegment :: forall s. STUArray s Int Word8 -> Pt -> Pt -> ST s ()
    stampSegment arr (Pt ax ay) (Pt bx by) = do
      let !abx   = bx - ax
          !aby   = by - ay
          !lenSq = abx * abx + aby * aby
      if lenSq < 1e-12
        then stampCircle arr (Pt ax ay)
        else do
          let !invLenSq = 1.0 / lenSq
              !sMinX = min ax bx - r1
              !sMaxX = max ax bx + r1
              !sMinY = min ay by - r1
              !sMaxY = max ay by + r1
          when (sMaxX > fromIntegral x0 && sMinX < fromIntegral (x1 + 1)
                && sMaxY > fromIntegral y0 && sMinY < fromIntegral (y1 + 1)) $ do
            let !sx0 = floorClampI x0 x1 sMinX
                !sy0 = floorClampI y0 y1 sMinY
                !sx1 = floorClampI x0 x1 sMaxX
                !sy1 = floorClampI y0 y1 sMaxY
            loopI sy0 (sy1 + 1) $ \y -> do
              let !py  = fromIntegral y + 0.5
                  !apy = py - ay
                  !row = (y - y0) * mw
              loopI sx0 (sx1 + 1) $ \x -> do
                let !idx = row + (x - x0)
                old <- unsafeRead arr idx
                when (old < 255) $ do
                  let !px  = fromIntegral x + 0.5
                      !apx = px - ax
                      !t   = clampD 0.0 1.0 ((apx * abx + apy * aby) * invLenSq)
                      !ex  = apx - t * abx
                      !ey  = apy - t * aby
                      !d2  = ex * ex + ey * ey
                  when (d2 < r1Sq) $ do
                    let !c = if d2 <= r0Sq then 255 else brushCov r0 r1 (sqrt d2)
                    when (c > old) $ unsafeWrite arr idx c

------------------------------------------------------------------------------
-- Patch extraction and application

-- | Extract a rectangular RGBA 'Patch' from an 'Image'. Returns an empty
-- 'Patch' when @w == 0 || h == 0@ (with non-negative sizes), or 'Left' if the
-- image or rectangle is out of bounds.
extractPatch :: Image -> Int -> Int -> Int -> Int -> Either String Patch
extractPatch img@(Image iw ih _ _) x y w h = do
  validateImage img
  if w < 0 || h < 0
    then Left "Patch dimensions must be non-negative"
    else if w == 0 || h == 0
      then Right emptyPatch
      else if x < 0 || y < 0 || w > iw - x || h > ih - y
        then Left "Patch lies outside the picture"
        else Right $! extractPatchUnchecked img x y w h

extractPatchUnchecked :: Image -> Int -> Int -> Int -> Int -> Patch
extractPatchUnchecked (Image iw _ _ src) !px !py !pw !ph
  | pw <= 0 || ph <= 0 = emptyPatch
  | otherwise = Patch px py pw ph $ runST $ do
      dst <- unsafeNewArray_ (0, pw * ph * 4 - 1) :: ST s (STUArray s Int Word8)
      let !rowBytes = pw * 4
      loopI 0 ph $ \ly -> do
        let !so   = ((py + ly) * iw + px) * 4
            !doff = ly * rowBytes
        loopI 0 rowBytes $ \k ->
          unsafeWrite dst (doff + k) (unsafeAt src (so + k))
      unsafeFreeze dst

-- | Apply a 'Patch' onto an 'Image', returning a new 'Image' with the patch's
-- rectangle overwritten. An empty patch returns the image unchanged. Returns
-- 'Left' if the image or patch bounds are invalid.
applyPatch :: Patch -> Image -> Either String Image
applyPatch (Patch px py pw ph pBuf) img@(Image iw ih fmt src) = do
  validateImage img
  if pw < 0 || ph < 0
    then Left "Patch dimensions must be non-negative"
    else if pw == 0 || ph == 0
      then if rangeSize (bounds pBuf) == 0
             then Right img
             else Left "Empty patch has unexpected pixel data"
      else if px < 0 || py < 0 || pw > iw - px || ph > ih - py
        then Left "Patch lies outside the picture"
        else if bounds pBuf /= (0, pw * ph * 4 - 1)
          then Left "Patch pixel buffer has an unexpected size"
          else if px == 0 && py == 0 && pw == iw && ph == ih
            then Right $! Image iw ih fmt pBuf
            else Right $! Image iw ih fmt $! runST $ do
            dst <- thaw src :: ST s (STUArray s Int Word8)
            writePatchST px py pw ph pBuf iw dst
            unsafeFreeze dst

-- | Apply a list of 'Patch'es onto an 'Image' with at most one full-image copy.
-- Empty patches are skipped; a single full-image patch is returned in O(1).
applyPatches :: [Patch] -> Image -> Either String Image
applyPatches ps img@(Image iw ih fmt src) = do
  validateImage img
  nonEmpty <- validateList ps
  case nonEmpty of
    [] -> Right img
    [Patch 0 0 pw ph pBuf] | pw == iw && ph == ih -> Right $! Image iw ih fmt pBuf
    _ -> Right $! Image iw ih fmt $! runST $ do
           dst <- thaw src :: ST s (STUArray s Int Word8)
           forM_ nonEmpty $ \(Patch px py pw ph pBuf) ->
             writePatchST px py pw ph pBuf iw dst
           unsafeFreeze dst
  where
    validateList [] = Right []
    validateList (p@(Patch px py pw ph pBuf) : rest)
      | pw < 0 || ph < 0 = Left "Patch dimensions must be non-negative"
      | pw == 0 || ph == 0 =
          if rangeSize (bounds pBuf) == 0
            then validateList rest
            else Left "Empty patch has unexpected pixel data"
      | px < 0 || py < 0 || pw > iw - px || ph > ih - py =
          Left "Patch lies outside the picture"
      | bounds pBuf /= (0, pw * ph * 4 - 1) =
          Left "Patch pixel buffer has an unexpected size"
      | otherwise = (p :) <$> validateList rest

writePatchST :: Int -> Int -> Int -> Int -> UArray Int Word8 -> Int -> STUArray s Int Word8 -> ST s ()
writePatchST !px !py !pw !ph !pBuf !iw !dst = do
  let !rowBytes = pw * 4
  loopI 0 ph $ \ly -> do
    let !so   = ly * rowBytes
        !doff = ((py + ly) * iw + px) * 4
    loopI 0 rowBytes $ \k ->
      unsafeWrite dst (doff + k) (unsafeAt pBuf (so + k))

-- | Apply a 'Patch' directly into an 'Image' whose pixel array is freshly
-- allocated and unshared, avoiding a full-image copy.
--
-- __Safety precondition:__ the caller MUST guarantee that no other reference
-- can observe @imgPix img@ after this call, and that @pPix pat@ has already
-- been fully computed (holds no unevaluated thunks referencing @imgPix img@).
applyPatchInPlace :: Patch -> Image -> Either String Image
applyPatchInPlace (Patch px py pw ph !pBuf) img@(Image iw ih fmt src) = do
  validateImage img
  if pw < 0 || ph < 0
    then Left "Patch dimensions must be non-negative"
    else if pw == 0 || ph == 0
      then if rangeSize (bounds pBuf) == 0
             then Right img
             else Left "Empty patch has unexpected pixel data"
      else if px < 0 || py < 0 || pw > iw - px || ph > ih - py
        then Left "Patch lies outside the picture"
        else if bounds pBuf /= (0, pw * ph * 4 - 1)
          then Left "Patch pixel buffer has an unexpected size"
          else if px == 0 && py == 0 && pw == iw && ph == ih
            then Right $! Image iw ih fmt pBuf
            else
              -- Force pBuf to WHNF before unsafeThaw so any producer of pBuf
              -- that read from src has finished completely before mutation.
              let !_ = rangeSize (bounds pBuf)
              in Right $! Image iw ih fmt $! runST $ do
                dst <- unsafeThaw src :: ST s (STUArray s Int Word8)
                writePatchST px py pw ph pBuf iw dst
                unsafeFreeze dst

------------------------------------------------------------------------------
-- Sampling helpers (exact integer + premultiplied bilinear, edge-clamped)

data PxD = PxD !Double !Double !Double !Double

-- Sub-rectangle view of an iw x ih RGBA image: its origin (x, y) in the
-- picture, its width and height, and its pixels.
data SubView = SubView !Int !Int !Int !Int !(UArray Int Word8)

subH :: SubView -> Int
subH (SubView _ _ _ h _) = h

subIdx :: SubView -> Int -> Int -> Int
subIdx (SubView ox oy sw _ _) !gx !gy = ((gy - oy) * sw + (gx - ox)) * 4
{-# INLINE subIdx #-}

validateSubView :: (Int, Int) -> (Int, Int, Int, Int) -> (Int, Int, Image) -> Either String SubView
validateSubView (iw, ih) (rx, ry, rw, rh) (ox, oy, img@(Image sw sh _ pix)) = do
  validateImage img
  if ox < 0 || oy < 0 || ox > rx || oy > ry
     || ox + sw < rx + rw || oy + sh < ry + rh
     || rx < 0 || ry < 0 || rx + rw > iw || ry + rh > ih
    then Left "Sub-image view does not cover the requested region"
    else Right (SubView ox oy sw sh pix)

-- Premultiplied bilinear sample at pixel-index coordinates (fx, fy) (pixel
-- centres at whole numbers) of an iw x ih picture seen through a 'SubView',
-- clamped to [0..iw-1] x [0..ih-1]. Matches Cmedit.ImageCrop.bilinear.
sampleBilinearSub :: Int -> Int -> SubView -> Double -> Double -> PxD
sampleBilinearSub !iw !ih sv@(SubView _ _ _ _ src) !fx !fy =
  let !xf  = floorClampI (-1) iw fx
      !yf  = floorClampI (-1) ih fy
      !ax  = clampD 0.0 1.0 (fx - fromIntegral xf)
      !ay  = clampD 0.0 1.0 (fy - fromIntegral yf)
      !xa  = clampI 0 (iw - 1) xf
      !xb  = clampI 0 (iw - 1) (xf + 1)
      !ya  = clampI 0 (ih - 1) yf
      !yb  = clampI 0 (ih - 1) (yf + 1)
      !w00 = (1.0 - ax) * (1.0 - ay)
      !w10 = ax * (1.0 - ay)
      !w01 = (1.0 - ax) * ay
      !w11 = ax * ay
      !i00 = subIdx sv xa ya
      !i10 = subIdx sv xb ya
      !i01 = subIdx sv xa yb
      !i11 = subIdx sv xb yb
      ch !o !i = fromIntegral (unsafeAt src (i + o)) :: Double
      !a00  = ch 3 i00
      !a10  = ch 3 i10
      !a01  = ch 3 i01
      !a11  = ch 3 i11
      !wa00 = w00 * a00
      !wa10 = w10 * a10
      !wa01 = w01 * a01
      !wa11 = w11 * a11
      !outA = wa00 + wa10 + wa01 + wa11
      col !o
        | outA <= 0 = 0.0
        | otherwise = (wa00 * ch o i00 + wa10 * ch o i10
                       + wa01 * ch o i01 + wa11 * ch o i11) / outA
  in PxD (col 0) (col 1) (col 2) outA
{-# INLINE sampleBilinearSub #-}

-- Straight-alpha weighted blend between destination (dr,dg,db,da) and source
-- (sr,sg,sb,sa) by mask coverage t in (0, 1): RGB is weighted by alpha
-- (premultiplied linear interpolation, un-premultiplied back to straight RGBA).
blendAlphaWeighted :: STUArray s Int Word8 -> Int
                   -> Double -> Double -> Double -> Double
                   -> Double -> Double -> Double -> Double
                   -> Double -> ST s ()
blendAlphaWeighted !dst !off !dr !dg !db !da !sr !sg !sb !sa !t = do
  let !om   = 1.0 - t
      !wd   = om * da
      !ws   = t * sa
      !outA = wd + ws
  if outA <= 1e-12
    then do
      unsafeWrite dst off       0
      unsafeWrite dst (off + 1) 0
      unsafeWrite dst (off + 2) 0
      unsafeWrite dst (off + 3) 0
    else do
      let !invA = 1.0 / outA
      unsafeWrite dst off       (toW8 ((wd * dr + ws * sr) * invA))
      unsafeWrite dst (off + 1) (toW8 ((wd * dg + ws * sg) * invA))
      unsafeWrite dst (off + 2) (toW8 ((wd * db + ws * sb) * invA))
      unsafeWrite dst (off + 3) (toW8 outA)
{-# INLINE blendAlphaWeighted #-}

------------------------------------------------------------------------------
-- Clone stamp (and live preview)

-- | Cheap clone-only 'Patch' for live drag previews (for both 'OpClone' and
-- 'OpHeal' while the user is dragging, before running Poisson healing on
-- release). Does not allocate a before-patch.
clonePreview :: Image -> Brush -> [Pt] -> (Double, Double) -> Either String Patch
clonePreview img@(Image iw ih _ _) br pts off = do
  validateImage img
  validateBrush br
  validateOffset off
  bbox <- validatePath pts
  case clippedMaskBox br (iw, ih) bbox of
    Nothing  -> Right emptyPatch
    Just box -> do
      checkRetouchBox box
      let !mask = strokeMaskBox br pts box
      Right $! cloneWithMask img mask off

cloneWithMask :: Image -> Mask -> (Double, Double) -> Patch
cloneWithMask (Image iw ih _ src) =
  let !sv = SubView 0 0 iw ih src
  in cloneWithMaskSub iw ih sv sv

cloneWithMaskSub :: Int -> Int -> SubView -> SubView -> Mask -> (Double, Double) -> Patch
cloneWithMaskSub !iw !ih dSV@(SubView dox doy dsw _ dSrc) sSV@(SubView sox soy ssw _ sSrc) (Mask mx my mw mh covArr) off@(dx, dy) =
  Patch mx my mw mh $ runST $ do
    dst <- unsafeNewArray_ (0, mw * mh * 4 - 1) :: ST s (STUArray s Int Word8)
    case asIntOffset off of
      Just (dxI, dyI) ->
        loopI 0 mh $ \ly -> do
          let !gy   = my + ly
              !sy   = clampI 0 (ih - 1) (gy + dyI)
              !mRow = ly * mw
              !dRow = ly * mw * 4
              !gRow = (gy - doy) * dsw
              !sRow = (sy - soy) * ssw
          loopI 0 mw $ \lx -> do
            let !cov  = unsafeAt covArr (mRow + lx)
                !doff = dRow + lx * 4
                !gx   = mx + lx
                !goff = (gRow + (gx - dox)) * 4
            if cov == 0
              then do
                unsafeWrite dst doff       (unsafeAt dSrc goff)
                unsafeWrite dst (doff + 1) (unsafeAt dSrc (goff + 1))
                unsafeWrite dst (doff + 2) (unsafeAt dSrc (goff + 2))
                unsafeWrite dst (doff + 3) (unsafeAt dSrc (goff + 3))
              else do
                let !sx   = clampI 0 (iw - 1) (gx + dxI)
                    !soff = (sRow + (sx - sox)) * 4
                if cov == 255
                  then do
                    unsafeWrite dst doff       (unsafeAt sSrc soff)
                    unsafeWrite dst (doff + 1) (unsafeAt sSrc (soff + 1))
                    unsafeWrite dst (doff + 2) (unsafeAt sSrc (soff + 2))
                    unsafeWrite dst (doff + 3) (unsafeAt sSrc (soff + 3))
                  else do
                    let !t  = fromIntegral cov / 255.0
                        !dr = fromIntegral (unsafeAt dSrc goff)
                        !dg = fromIntegral (unsafeAt dSrc (goff + 1))
                        !db = fromIntegral (unsafeAt dSrc (goff + 2))
                        !da = fromIntegral (unsafeAt dSrc (goff + 3))
                        !sr = fromIntegral (unsafeAt sSrc soff)
                        !sg = fromIntegral (unsafeAt sSrc (soff + 1))
                        !sb = fromIntegral (unsafeAt sSrc (soff + 2))
                        !sa = fromIntegral (unsafeAt sSrc (soff + 3))
                    blendAlphaWeighted dst doff dr dg db da sr sg sb sa t
      Nothing ->
        loopI 0 mh $ \ly -> do
          let !gy   = my + ly
              !fy   = fromIntegral gy + dy
              !mRow = ly * mw
              !dRow = ly * mw * 4
              !gRow = (gy - doy) * dsw
          loopI 0 mw $ \lx -> do
            let !cov  = unsafeAt covArr (mRow + lx)
                !doff = dRow + lx * 4
                !gx   = mx + lx
                !goff = (gRow + (gx - dox)) * 4
            if cov == 0
              then do
                unsafeWrite dst doff       (unsafeAt dSrc goff)
                unsafeWrite dst (doff + 1) (unsafeAt dSrc (goff + 1))
                unsafeWrite dst (doff + 2) (unsafeAt dSrc (goff + 2))
                unsafeWrite dst (doff + 3) (unsafeAt dSrc (goff + 3))
              else do
                let !fx = fromIntegral gx + dx
                    !(PxD sr sg sb sa) = sampleBilinearSub iw ih sSV fx fy
                if cov == 255
                  then do
                    unsafeWrite dst doff       (toW8 sr)
                    unsafeWrite dst (doff + 1) (toW8 sg)
                    unsafeWrite dst (doff + 2) (toW8 sb)
                    unsafeWrite dst (doff + 3) (toW8 sa)
                  else do
                    let !t  = fromIntegral cov / 255.0
                        !dr = fromIntegral (unsafeAt dSrc goff)
                        !dg = fromIntegral (unsafeAt dSrc (goff + 1))
                        !db = fromIntegral (unsafeAt dSrc (goff + 2))
                        !da = fromIntegral (unsafeAt dSrc (goff + 3))
                    blendAlphaWeighted dst doff dr dg db da sr sg sb sa t
    let !_ = dSV
    unsafeFreeze dst

------------------------------------------------------------------------------
-- Multigrid Poisson solver (membrane form: Delta m = 0 in Omega)

-- Interior mask (1 = interior, 0 = Dirichlet boundary) at one multigrid level.
data LevelMask = LevelMask !Int !Int !(UArray Int Word8)

-- Build coarsened mask pyramid for cell-centred multigrid.
-- A coarse cell is interior iff ALL of its in-bounds 2x2 fine children are
-- interior; otherwise it is a Dirichlet boundary cell (homogeneous 0 for error).
buildPyramid :: LevelMask -> Array Int LevelMask
buildPyramid lvl0 =
  let lvls = lvl0 : coarsen (1 :: Int) lvl0
  in A.listArray (0, length lvls - 1) lvls
  where
    coarsen !depth (LevelMask w h mInt)
      | depth >= maxMgLevels || (w <= 3 && h <= 3) = []
      | otherwise =
          let !cw = (w + 1) `shiftR` 1
              !ch = (h + 1) `shiftR` 1
              !(hasInt, cm) = runST $ do
                arr <- unsafeNewArray_ (0, cw * ch - 1) :: ST s (STUArray s Int Word8)
                flag <- newSTRef False
                loopI 0 ch $ \cy -> do
                  let !fy0  = cy * 2
                      !fy1  = min (h - 1) (fy0 + 1)
                      !cRow = cy * cw
                  loopI 0 cw $ \cx -> do
                    let !fx0 = cx * 2
                        !fx1 = min (w - 1) (fx0 + 1)
                        !v00 = unsafeAt mInt (fy0 * w + fx0)
                        !v10 = unsafeAt mInt (fy0 * w + fx1)
                        !v01 = unsafeAt mInt (fy1 * w + fx0)
                        !v11 = unsafeAt mInt (fy1 * w + fx1)
                        !allIn = v00 /= 0 && v10 /= 0 && v01 /= 0 && v11 /= 0
                    if allIn
                      then do
                        unsafeWrite arr (cRow + cx) 1
                        writeSTRef flag True
                      else
                        unsafeWrite arr (cRow + cx) 0
                h' <- readSTRef flag
                frozen <- unsafeFreezeU8 arr
                pure (h', frozen)
          in if not hasInt
               then []
               else let !next = LevelMask cw ch cm
                    in next : coarsen (depth + 1) next

-- Red-Black Gauss-Seidel smoother for A u = f on a masked domain with Neumann
-- BC where interior pixels touch the grid border.
smoothRB :: forall s. LevelMask -> Bool -> STUArray s Int Double -> STUArray s Int Double -> Int -> ST s ()
smoothRB (LevelMask w h mInt) !hasRhs !u !f !nSweeps =
  loopI 0 nSweeps $ \_ -> do
    rbPass 0
    rbPass 1
  where
    !wm1 = w - 1
    !hm1 = h - 1

    rbPass :: Int -> ST s ()
    rbPass !color = do
      -- Top border row y = 0 (handles h == 1 too)
      when (h >= 1) $ borderRow 0 color
      -- Strictly interior rows y in [1 .. h - 2]
      when (h >= 3) $
        loopI 1 hm1 $ \y -> do
          let !row = y * w
              !xStart = (y + color) .&. 1
          -- Left edge x = 0 if it matches this parity
          when (xStart == 0) $ updateGeneral 0 y row
          -- Interior columns x in [1 .. w - 2]
          let !x0 = if xStart == 0 then 2 else 1
              goX !x
                | x >= wm1 = pure ()
                | otherwise = do
                    let !idx = row + x
                    when (unsafeAt mInt idx /= 0) $ do
                      !l <- unsafeRead u (idx - 1)
                      !r <- unsafeRead u (idx + 1)
                      !t <- unsafeRead u (idx - w)
                      !b <- unsafeRead u (idx + w)
                      !val <- if hasRhs
                                then do !rhs <- unsafeRead f idx
                                        pure ((l + r + t + b + rhs) * 0.25)
                                else pure ((l + r + t + b) * 0.25)
                      unsafeWrite u idx val
                    goX (x + 2)
          goX x0
          -- Right edge x = w - 1 if it matches this parity and w > 1
          when (wm1 > 0 && ((wm1 + y) .&. 1) == color) $
            updateGeneral wm1 y (row + wm1)
      -- Bottom border row y = h - 1 (when h >= 2)
      when (h >= 2) $ borderRow hm1 color

    borderRow :: Int -> Int -> ST s ()
    borderRow !y !color = do
      let !row = y * w
          goX !x
            | x >= w = pure ()
            | otherwise = updateGeneral x y (row + x) >> goX (x + 2)
      goX ((y + color) .&. 1)

    updateGeneral :: Int -> Int -> Int -> ST s ()
    updateGeneral !x !y !idx =
      when (unsafeAt mInt idx /= 0) $ do
        !s0 <- if x > 0   then unsafeRead u (idx - 1) else pure 0.0
        !s1 <- if x < wm1 then unsafeRead u (idx + 1) else pure 0.0
        !s2 <- if y > 0   then unsafeRead u (idx - w) else pure 0.0
        !s3 <- if y < hm1 then unsafeRead u (idx + w) else pure 0.0
        let !deg = (if x > 0 then 1 else 0)
                 + (if x < wm1 then 1 else 0)
                 + (if y > 0 then 1 else 0)
                 + (if y < hm1 then 1 else 0) :: Int
        when (deg > 0) $ do
          !rhs <- if hasRhs then unsafeRead f idx else pure 0.0
          unsafeWrite u idx ((s0 + s1 + s2 + s3 + rhs) / fromIntegral deg)
    {-# INLINE updateGeneral #-}

-- Restrict residual r_f = f_f - A_f u_f onto the coarse RHS f_c (with 4x
-- cell-centred scaling) and zero u_c.
restrictResidual :: forall s. LevelMask -> Bool -> STUArray s Int Double -> STUArray s Int Double
                 -> LevelMask -> STUArray s Int Double -> STUArray s Int Double
                 -> ST s ()
restrictResidual (LevelMask wf hf mIntF) !hasRhs !uF !fF (LevelMask wc hc mIntC) !uC !fC = do
  let !wfm1 = wf - 1
      !hfm1 = hf - 1
      resAt :: Int -> Int -> ST s Double
      resAt !x !y = do
        let !idx = y * wf + x
        !c <- unsafeRead uF idx
        !rhs <- if hasRhs then unsafeRead fF idx else pure 0.0
        if x > 0 && x < wfm1 && y > 0 && y < hfm1
          then do
            !l <- unsafeRead uF (idx - 1)
            !r <- unsafeRead uF (idx + 1)
            !t <- unsafeRead uF (idx - wf)
            !b <- unsafeRead uF (idx + wf)
            pure (rhs - (4.0 * c - (l + r + t + b)))
          else do
            !s0 <- if x > 0    then unsafeRead uF (idx - 1)  else pure 0.0
            !s1 <- if x < wfm1 then unsafeRead uF (idx + 1)  else pure 0.0
            !s2 <- if y > 0    then unsafeRead uF (idx - wf) else pure 0.0
            !s3 <- if y < hfm1 then unsafeRead uF (idx + wf) else pure 0.0
            let !deg = (if x > 0 then 1 else 0)
                     + (if x < wfm1 then 1 else 0)
                     + (if y > 0 then 1 else 0)
                     + (if y < hfm1 then 1 else 0) :: Int
            pure (rhs - (fromIntegral deg * c - (s0 + s1 + s2 + s3)))
      {-# INLINE resAt #-}
  loopI 0 hc $ \cy -> do
    let !cRow  = cy * wc
        !fy0   = cy * 2
        !fy1   = fy0 + 1
        !hasY1 = fy1 < hf
    loopI 0 wc $ \cx -> do
      let !cIdx = cRow + cx
      unsafeWrite uC cIdx 0.0
      if unsafeAt mIntC cIdx == 0
        then unsafeWrite fC cIdx 0.0
        else do
          let !fx0   = cx * 2
              !fx1   = fx0 + 1
              !hasX1 = fx1 < wf
          !r00 <- resAt fx0 fy0
          if hasX1 && hasY1
            then do
              !r10 <- resAt fx1 fy0
              !r01 <- resAt fx0 fy1
              !r11 <- resAt fx1 fy1
              -- 4 children: 4 * ((r00 + r10 + r01 + r11) / 4) = sum
              unsafeWrite fC cIdx (r00 + r10 + r01 + r11)
            else if hasX1
              then do
                !r10 <- resAt fx1 fy0
                unsafeWrite fC cIdx (2.0 * (r00 + r10))
              else if hasY1
                then do
                  !r01 <- resAt fx0 fy1
                  unsafeWrite fC cIdx (2.0 * (r00 + r01))
                else
                  unsafeWrite fC cIdx (4.0 * r00)
          let !_ = mIntF
          pure ()

-- Cell-centred bilinear prolongation: add coarse error u_c to fine u_f on
-- fine interior pixels only (never touches fine Dirichlet boundary pixels).
prolongAdd :: forall s. LevelMask -> STUArray s Int Double
           -> LevelMask -> STUArray s Int Double
           -> ST s ()
prolongAdd (LevelMask wc hc _) !uC (LevelMask wf hf mIntF) !uF = do
  let !wcm1 = wc - 1
      !hcm1 = hc - 1
  loopI 0 hf $ \y -> do
    let !fRow  = y * wf
        !cy    = y `shiftR` 1
        !cyFar = if (y .&. 1) == 0 then max 0 (cy - 1) else min hcm1 (cy + 1)
        !cRowN = cy * wc
        !cRowF = cyFar * wc
    loopI 0 wf $ \x -> do
      let !fIdx = fRow + x
      when (unsafeAt mIntF fIdx /= 0) $ do
        let !cx    = x `shiftR` 1
            !cxFar = if (x .&. 1) == 0 then max 0 (cx - 1) else min wcm1 (cx + 1)
        !eNN <- unsafeRead uC (cRowN + cx)
        !eFN <- unsafeRead uC (cRowN + cxFar)
        !eNF <- unsafeRead uC (cRowF + cx)
        !eFF <- unsafeRead uC (cRowF + cxFar)
        !old <- unsafeRead uF fIdx
        unsafeWrite uF fIdx (old + (9.0 * eNN + 3.0 * eFN + 3.0 * eNF + eFF) * 0.0625)

-- Maximum absolute residual |A_0 u_0| over all fine interior pixels (f_0 == 0).
maxFineResidual :: forall s. LevelMask -> STUArray s Int Double -> ST s Double
maxFineResidual (LevelMask w h mInt) !u = do
  let !wm1 = w - 1
      !hm1 = h - 1
      goY !y !best
        | y >= h = pure best
        | otherwise = do
            let !row = y * w
                goX !x !b
                  | x >= w = pure b
                  | otherwise = do
                      let !idx = row + x
                      if unsafeAt mInt idx == 0
                        then goX (x + 1) b
                        else do
                          !c <- unsafeRead u idx
                          !r <- if x > 0 && x < wm1 && y > 0 && y < hm1
                                  then do
                                    !l  <- unsafeRead u (idx - 1)
                                    !ri <- unsafeRead u (idx + 1)
                                    !t  <- unsafeRead u (idx - w)
                                    !bo <- unsafeRead u (idx + w)
                                    pure (abs (4.0 * c - (l + ri + t + bo)))
                                  else do
                                    !s0 <- if x > 0   then unsafeRead u (idx - 1) else pure 0.0
                                    !s1 <- if x < wm1 then unsafeRead u (idx + 1) else pure 0.0
                                    !s2 <- if y > 0   then unsafeRead u (idx - w) else pure 0.0
                                    !s3 <- if y < hm1 then unsafeRead u (idx + w) else pure 0.0
                                    let !deg = (if x > 0 then 1 else 0)
                                             + (if x < wm1 then 1 else 0)
                                             + (if y > 0 then 1 else 0)
                                             + (if y < hm1 then 1 else 0) :: Int
                                    pure (abs (fromIntegral deg * c - (s0 + s1 + s2 + s3)))
                          goX (x + 1) (max b r)
            !b' <- goX 0 best
            goY (y + 1) b'
  goY 0 0.0

-- Solve Delta m = 0 on one channel given boundary values and the mask pyramid.
-- Returns the converged membrane UArray Int Double of size bw * bh.
solveChannelMembrane :: Array Int LevelMask -> UArray Int Double -> Double -> UArray Int Double
solveChannelMembrane !pyr !initBnd !meanB = runST (solveChannelST pyr initBnd meanB)

solveChannelST :: forall s. Array Int LevelMask -> UArray Int Double -> Double -> ST s (UArray Int Double)
solveChannelST !pyr !initBnd !meanB = do
  let !(_, maxLvl) = A.bounds pyr
      !(LevelMask w0 h0 mInt0) = pyr A.! 0
      !n0 = w0 * h0
  uArrs <- newArray_ (0, maxLvl) :: ST s (STArray s Int (STUArray s Int Double))
  fArrs <- newArray_ (0, maxLvl) :: ST s (STArray s Int (STUArray s Int Double))
  loopI 0 (maxLvl + 1) $ \l -> do
    let !(LevelMask wl hl _) = pyr A.! l
        !nl = wl * hl
    ul <- newArray (0, nl - 1) 0.0 :: ST s (STUArray s Int Double)
    fl <- newArray (0, nl - 1) 0.0 :: ST s (STUArray s Int Double)
    writeArray uArrs l ul
    writeArray fArrs l fl
  -- Initialise level 0: Dirichlet boundary from initBnd, interior to meanB.
  u0 <- readArray uArrs 0
  f0 <- readArray fArrs 0
  loopI 0 n0 $ \i ->
    if unsafeAt mInt0 i == 0
      then unsafeWrite u0 i (unsafeAt initBnd i)
      else unsafeWrite u0 i meanB
  let vcycle :: Int -> ST s ()
      vcycle !l = do
        let !lvl = pyr A.! l
        ul <- readArray uArrs l
        fl <- readArray fArrs l
        if l == maxLvl
          then smoothRB lvl (l > 0) ul fl (if maxLvl == 0 then 4 else 24)
          else do
            let !lvlC = pyr A.! (l + 1)
            uc <- readArray uArrs (l + 1)
            fc <- readArray fArrs (l + 1)
            smoothRB lvl (l > 0) ul fl 2
            restrictResidual lvl (l > 0) ul fl lvlC uc fc
            vcycle (l + 1)
            prolongAdd lvlC uc lvl ul
            smoothRB lvl (l > 0) ul fl 2
      runIters :: Int -> ST s ()
      runIters !it
        | it >= maxSolverIters = pure ()
        | otherwise = do
            vcycle 0
            !res <- maxFineResidual (pyr A.! 0) u0
            when (res > solverResTol) $ runIters (it + 1)
  !res0 <- maxFineResidual (pyr A.! 0) u0
  when (res0 > solverResTol) $ runIters 0
  let !_ = f0
  unsafeFreeze u0

------------------------------------------------------------------------------
-- Healing brush (Poisson seamless cloning, or pure Laplace fill if Nothing)

healUnchecked :: Image -> Mask -> Maybe (Double, Double) -> Int -> Int -> Int -> Int -> Either String Patch
healUnchecked (Image iw ih _ src) =
  let !sv = SubView 0 0 iw ih src
  in healUncheckedSub iw ih sv sv

healUncheckedSub :: Int -> Int -> SubView -> SubView -> Mask -> Maybe (Double, Double)
                 -> Int -> Int -> Int -> Int -> Either String Patch
healUncheckedSub !iw !ih dSV@(SubView dox doy dsw _ dSrc) sSV (Mask mx my mw mh covArr) mOff !bx0 !by0 !bw !bh =
  let !nDom = bw * bh
      !(mInt0, nInt0, nDir0, gR, gG, gB, bndR, bndG, bndB, meanR, meanG, meanB) =
        buildHealSetupSub iw ih dSV sSV mx my mw mh covArr mOff bx0 by0 bw bh
  in if | nInt0 == 0 -> Right (extractPatchUnchecked (Image dsw (subH dSV) "" dSrc) (mx - dox) (my - doy) mw mh) { pX = mx, pY = my }
        -- No pixel outside the stroke (it covers the whole picture) and no
        -- source: there is nothing to blend from, and the membrane would be
        -- all zeros (black). Say so rather than paint it.
        | nDir0 == 0 && isNothing mOff -> Left spotNoRingMsg
        | otherwise -> Right $!
         let !(memR, memG, memB)
               | nDir0 == 0 =
                   let !z = listArray (0, nDom - 1) (replicate nDom 0.0)
                   in (z, z, z)
               | otherwise =
                   let !pyr = buildPyramid (LevelMask bw bh mInt0)
                   in solveThreeChannels nDom pyr bndR bndG bndB meanR meanG meanB
         in Patch mx my mw mh $ runST $ do
              dst <- unsafeNewArray_ (0, mw * mh * 4 - 1) :: ST s (STUArray s Int Word8)
              loopI 0 mh $ \ly -> do
                let !gy   = my + ly
                    !mRow = ly * mw
                    !dRow = ly * mw * 4
                    !bRow = (gy - by0) * bw
                    !gRow = (gy - doy) * dsw
                loopI 0 mw $ \lx -> do
                  let !cov  = unsafeAt covArr (mRow + lx)
                      !doff = dRow + lx * 4
                      !gx   = mx + lx
                      !goff = (gRow + (gx - dox)) * 4
                      !da   = unsafeAt dSrc (goff + 3)
                  if cov == 0
                    then do
                      unsafeWrite dst doff       (unsafeAt dSrc goff)
                      unsafeWrite dst (doff + 1) (unsafeAt dSrc (goff + 1))
                      unsafeWrite dst (doff + 2) (unsafeAt dSrc (goff + 2))
                      unsafeWrite dst (doff + 3) da
                    else do
                      let !bIdx = bRow + (gx - bx0)
                          !hr   = clampD 0.0 255.0 (unsafeAt gR bIdx + unsafeAt memR bIdx)
                          !hg   = clampD 0.0 255.0 (unsafeAt gG bIdx + unsafeAt memG bIdx)
                          !hb   = clampD 0.0 255.0 (unsafeAt gB bIdx + unsafeAt memB bIdx)
                      if cov == 255
                        then do
                          unsafeWrite dst doff       (toW8 hr)
                          unsafeWrite dst (doff + 1) (toW8 hg)
                          unsafeWrite dst (doff + 2) (toW8 hb)
                          unsafeWrite dst (doff + 3) da
                        else do
                          let !t  = healBlend cov
                              !om = 1.0 - t
                              !dr = fromIntegral (unsafeAt dSrc goff)
                              !dg = fromIntegral (unsafeAt dSrc (goff + 1))
                              !db = fromIntegral (unsafeAt dSrc (goff + 2))
                          unsafeWrite dst doff       (toW8 (om * dr + t * hr))
                          unsafeWrite dst (doff + 1) (toW8 (om * dg + t * hg))
                          unsafeWrite dst (doff + 2) (toW8 (om * db + t * hb))
                          unsafeWrite dst (doff + 3) da
              unsafeFreeze dst

-- | How much of the healed result a pixel of the stroke mask takes. The
-- Poisson solve already meets the original seamlessly at the mask's edge, so
-- the heal does not need a paint brush's wide feather: blending it by the raw
-- coverage would let most of the soft rim (everything past 'brHardness' of the
-- radius) mix the blemish back in, leaving a ring where the brush visibly
-- covered it. Full strength from 1/16 coverage (about 93% of the radius at the
-- editor's hardness) keeps only a thin anti-aliasing rim.
healBlend :: Word8 -> Double
healBlend cov = min 1.0 (fromIntegral cov * (16.0 / 255.0))
{-# INLINE healBlend #-}

buildHealSetupSub :: Int -> Int -> SubView -> SubView
                  -> Int -> Int -> Int -> Int -> UArray Int Word8
                  -> Maybe (Double, Double) -> Int -> Int -> Int -> Int
                  -> ( UArray Int Word8, Int, Int
                     , UArray Int Double, UArray Int Double, UArray Int Double
                     , UArray Int Double, UArray Int Double, UArray Int Double
                     , Double, Double, Double )
buildHealSetupSub !iw !ih (SubView dox doy dsw _ dSrc) sSV@(SubView sox soy ssw _ sSrc) !mx !my !mw !mh !covArr mOff !bx0 !by0 !bw !bh = runST $ do
  let !nDom = bw * bh
  mi <- unsafeNewArray_ (0, nDom - 1) :: ST s (STUArray s Int Word8)
  sR <- unsafeNewArray_ (0, nDom - 1) :: ST s (STUArray s Int Double)
  sG <- unsafeNewArray_ (0, nDom - 1) :: ST s (STUArray s Int Double)
  sB <- unsafeNewArray_ (0, nDom - 1) :: ST s (STUArray s Int Double)
  dR <- unsafeNewArray_ (0, nDom - 1) :: ST s (STUArray s Int Double)
  dG <- unsafeNewArray_ (0, nDom - 1) :: ST s (STUArray s Int Double)
  dB <- unsafeNewArray_ (0, nDom - 1) :: ST s (STUArray s Int Double)
  nIRef   <- newSTRef (0 :: Int)
  nDRef   <- newSTRef (0 :: Int)
  sumRRef <- newSTRef (0.0 :: Double)
  sumGRef <- newSTRef (0.0 :: Double)
  sumBRef <- newSTRef (0.0 :: Double)
  let !mIntOff = mOff >>= asIntOffset
  loopI 0 bh $ \ly -> do
    let !gy   = by0 + ly
        !dRow = ly * bw
        !gRow = (gy - doy) * dsw
        !inMY = gy >= my && gy < my + mh
    loopI 0 bw $ \lx -> do
      let !gx   = bx0 + lx
          !idx  = dRow + lx
          !goff = (gRow + (gx - dox)) * 4
          !inM  = inMY && gx >= mx && gx < mx + mw
                  && unsafeAt covArr ((gy - my) * mw + (gx - mx)) > 0
          !dr   = fromIntegral (unsafeAt dSrc goff)       :: Double
          !dg   = fromIntegral (unsafeAt dSrc (goff + 1)) :: Double
          !db   = fromIntegral (unsafeAt dSrc (goff + 2)) :: Double
      !(sr, sg, sb) <- case mOff of
        Nothing -> pure (0.0, 0.0, 0.0)
        Just (dx, dy) -> case mIntOff of
          Just (dxI, dyI) -> do
            let !sx   = clampI 0 (iw - 1) (gx + dxI)
                !sy   = clampI 0 (ih - 1) (gy + dyI)
                !soff = ((sy - soy) * ssw + (sx - sox)) * 4
            pure ( fromIntegral (unsafeAt sSrc soff)
                 , fromIntegral (unsafeAt sSrc (soff + 1))
                 , fromIntegral (unsafeAt sSrc (soff + 2)) )
          Nothing -> do
            let !(PxD r' g' b' _) =
                  sampleBilinearSub iw ih sSV (fromIntegral gx + dx) (fromIntegral gy + dy)
            pure (r', g', b')
      unsafeWrite sR idx sr
      unsafeWrite sG idx sg
      unsafeWrite sB idx sb
      if inM
        then do
          unsafeWrite mi idx 1
          unsafeWrite dR idx 0.0
          unsafeWrite dG idx 0.0
          unsafeWrite dB idx 0.0
          modifySTRef' nIRef (+ 1)
        else do
          let !vr = dr - sr
              !vg = dg - sg
              !vb = db - sb
          unsafeWrite mi idx 0
          unsafeWrite dR idx vr
          unsafeWrite dG idx vg
          unsafeWrite dB idx vb
          modifySTRef' nDRef (+ 1)
          modifySTRef' sumRRef (+ vr)
          modifySTRef' sumGRef (+ vg)
          modifySTRef' sumBRef (+ vb)
  !ni    <- readSTRef nIRef
  !nd    <- readSTRef nDRef
  !srTot <- readSTRef sumRRef
  !sgTot <- readSTRef sumGRef
  !sbTot <- readSTRef sumBRef
  let !invD = if nd > 0 then 1.0 / fromIntegral nd else 0.0
  !miF <- unsafeFreezeU8 mi
  !sRF <- unsafeFreezeUD sR
  !sGF <- unsafeFreezeUD sG
  !sBF <- unsafeFreezeUD sB
  !dRF <- unsafeFreezeUD dR
  !dGF <- unsafeFreezeUD dG
  !dBF <- unsafeFreezeUD dB
  pure (miF, ni, nd, sRF, sGF, sBF, dRF, dGF, dBF, srTot * invD, sgTot * invD, sbTot * invD)

-- Solve the three independent RGB membrane channels, using parOrderedResumable
-- (at most 3 workers) when the domain is large and multiple capabilities exist.
-- Output is bit-for-bit identical at any capability count.
solveThreeChannels :: Int -> Array Int LevelMask
                   -> UArray Int Double -> UArray Int Double -> UArray Int Double
                   -> Double -> Double -> Double
                   -> (UArray Int Double, UArray Int Double, UArray Int Double)
solveThreeChannels !nDom !pyr !bndR !bndG !bndB !meanR !meanG !meanB =
  let solveSeq =
        let !r = solveChannelMembrane pyr bndR meanR
            !g = solveChannelMembrane pyr bndG meanG
            !b = solveChannelMembrane pyr bndB meanB
        in (r, g, b)
      solveCh !c = case c of
        0 -> solveChannelMembrane pyr bndR meanR
        1 -> solveChannelMembrane pyr bndG meanG
        _ -> solveChannelMembrane pyr bndB meanB
  in if nDom < parHealThreshold
       then solveSeq
       else runST $ unsafeIOToST $ do
         nw <- parWorkers
         if nw <= 1
           then pure solveSeq
           else do
             let !workers = min 3 (min 4 nw)
             res <- newArray_ (0, 2) :: IO (IOArray Int (UArray Int Double))
             ok <- parOrderedResumable workers 3 3
               (\c -> let !arr = solveCh c in pure arr)
               (\c arr -> writeArray res c arr >> pure True)
             if not ok
               then pure solveSeq
               else do
                 !r <- readArray res 0
                 !g <- readArray res 1
                 !b <- readArray res 2
                 pure (r, g, b)

------------------------------------------------------------------------------
-- Spot healing: automatic candidate search

-- | Deterministically find the best aligned source offset @(dx, dy)@ for spot
-- healing a stroke, or 'Nothing' when no suitable candidate exists (indicating
-- pure Laplace membrane fill fallback).
spotSourceOffset :: Image -> Brush -> [Pt] -> Either String (Maybe (Double, Double))
spotSourceOffset img@(Image iw ih _ _) br pts = do
  validateImage img
  validateBrush br
  bbox <- validatePath pts
  case clippedMaskBox br (iw, ih) bbox of
    Nothing  -> Right Nothing
    Just box -> do
      _ <- checkHealBox (iw, ih) box
      let !mask = strokeMaskBox br pts box
      Right (fmap (\(dx, dy) -> (fromIntegral dx, fromIntegral dy)) (findSpotOffset img mask))

-- Subsample a list deterministically down to at most @cap@ elements.
subsampleList :: Int -> [a] -> [a]
subsampleList !cap xs
  | len <= cap || cap <= 0 = xs
  | otherwise =
      let !arr = A.listArray (0, len - 1) xs
      in [ arr A.! ((i * len) `quot` cap) | i <- [0 .. cap - 1] ]
  where
    !len = length xs

-- Collect boundary-ring pixels outside the mask (within Chebyshev distance
-- spotRingWidth of an interior pixel) and interior mask pixels, both
-- deterministically subsampled to bounded arrays.
collectSpotSamples :: Int -> Int -> Mask -> (Array Int (Int, Int), Array Int (Int, Int))
collectSpotSamples !iw !ih (Mask mx my mw mh covArr) =
  let !rx0 = max 0 (mx - spotRingWidth)
      !ry0 = max 0 (my - spotRingWidth)
      !rx1 = min (iw - 1) (mx + mw - 1 + spotRingWidth)
      !ry1 = min (ih - 1) (my + mh - 1 + spotRingWidth)
      inMask !x !y =
        x >= mx && x < mx + mw && y >= my && y < my + mh
        && unsafeAt covArr ((y - my) * mw + (x - mx)) > 0
      nearMask !x !y =
        let !nx0 = max mx (x - spotRingWidth)
            !nx1 = min (mx + mw - 1) (x + spotRingWidth)
            !ny0 = max my (y - spotRingWidth)
            !ny1 = min (my + mh - 1) (y + spotRingWidth)
            goY !ny
              | ny > ny1  = False
              | otherwise = goX nx0 || goY (ny + 1)
              where
                goX !nx
                  | nx > nx1 = False
                  | unsafeAt covArr ((ny - my) * mw + (nx - mx)) > 0 = True
                  | otherwise = goX (nx + 1)
        in nx0 <= nx1 && ny0 <= ny1 && goY ny0
      ringAll =
        [ (x, y)
        | y <- [ry0 .. ry1]
        , x <- [rx0 .. rx1]
        , not (inMask x y)
        , nearMask x y
        ]
      intAll =
        [ (x, y)
        | y <- [my .. my + mh - 1]
        , x <- [mx .. mx + mw - 1]
        , unsafeAt covArr ((y - my) * mw + (x - mx)) > 0
        ]
      ringSub = subsampleList maxSpotRingSamples ringAll
      intSub  = subsampleList maxSpotInteriorSamples intAll
      mkA xs  = A.listArray (0, length xs - 1) xs
  in (mkA ringSub, mkA intSub)

-- Deterministically search candidate integer offsets around (0, 0).
-- Returns Nothing if no candidate fits well enough (triggers Laplace fallback).
findSpotOffset :: Image -> Mask -> Maybe (Int, Int)
findSpotOffset (Image iw ih _ src) = findSpotOffsetSub iw ih (SubView 0 0 iw ih src)

findSpotOffsetSub :: Int -> Int -> SubView -> Mask -> Maybe (Int, Int)
findSpotOffsetSub !iw !ih (SubView sox soy ssw _ src) mask@(Mask mx my mw mh covArr) =
  let !(ringA, intA) = collectSpotSamples iw ih mask
      !(_, ringHi) = A.bounds ringA
      !(_, intHi)  = A.bounds intA
      !nRing = ringHi + 1
      !nInt  = intHi + 1
  in if nRing <= 0 || nInt <= 0
       then Nothing
       else
         let !searchRx = min (iw - 1) (max 8 (mw * 2))
             !searchRy = min (ih - 1) (max 8 (mh * 2))
             !spanX    = 2 * searchRx + 1
             !spanY    = 2 * searchRy + 1
             !totalPts = (fromIntegral spanX :: Double) * fromIntegral spanY
             !step     = max 1 (ceiling (sqrt (totalPts / fromIntegral maxSpotCandidates)) :: Int)
             !invRing  = 1.0 / fromIntegral nRing
             !invInt   = 1.0 / fromIntegral nInt
             !oobPen   = 3.0 * 255.0 * 255.0

             inMask !x !y =
               x >= mx && x < mx + mw && y >= my && y < my + mh
               && unsafeAt covArr ((y - my) * mw + (x - mx)) > 0

             scoreOff :: (Int, Int) -> Maybe (Double, Double)
             scoreOff (!dx, !dy)
               | dx == 0 && dy == 0 = Nothing
               | otherwise = checkInt 0 0
               where
                 checkInt !i !ov
                   | i >= nInt =
                       let !ovFrac = fromIntegral ov * invInt
                       in if ovFrac >= 0.5
                            then Nothing
                            else scoreRing 0 0.0 ovFrac
                   | otherwise =
                       let !(x, y) = intA A.! i
                           !sx = x + dx
                           !sy = y + dy
                       in if sx < 0 || sx >= iw || sy < 0 || sy >= ih
                            then Nothing
                            else let !ov' = if inMask sx sy then ov + 1 else ov
                                 in checkInt (i + 1) ov'

                 scoreRing !i !acc !ovFrac
                   | i >= nRing =
                       let !ringSsd = acc * invRing
                           !distTie = 0.01 * fromIntegral (dx * dx + dy * dy)
                           !ovPen   = ovFrac * oobPen
                       in Just (ringSsd + ovPen + distTie, ringSsd)
                   | otherwise =
                       let !(x, y) = ringA A.! i
                           !sx = x + dx
                           !sy = y + dy
                       in if sx < 0 || sx >= iw || sy < 0 || sy >= ih
                            then scoreRing (i + 1) (acc + oobPen) ovFrac
                            else
                              let !doff = ((y - soy) * ssw + (x - sox)) * 4
                                  !soff = ((sy - soy) * ssw + (sx - sox)) * 4
                                  !dr = fromIntegral (unsafeAt src doff)       - fromIntegral (unsafeAt src soff)       :: Int
                                  !dg = fromIntegral (unsafeAt src (doff + 1)) - fromIntegral (unsafeAt src (soff + 1)) :: Int
                                  !db = fromIntegral (unsafeAt src (doff + 2)) - fromIntegral (unsafeAt src (soff + 2)) :: Int
                                  !sq = fromIntegral (dr * dr + dg * dg + db * db) :: Double
                              in scoreRing (i + 1) (acc + sq) ovFrac

             coarseRaw =
               [ (dx, dy)
               | dy <- [-searchRy, -searchRy + step .. searchRy]
               , dx <- [-searchRx, -searchRx + step .. searchRx]
               , dx /= 0 || dy /= 0
               ]
             orderOff (dx, dy) = (dx * dx + dy * dy, dy, dx)
             coarseCands = take maxSpotCandidates (sortBy (comparing orderOff) coarseRaw)

             evalBest :: Maybe ((Int, Int), Double, Double) -> [(Int, Int)]
                      -> Maybe ((Int, Int), Double, Double)
             evalBest !best [] = best
             evalBest !best (c : cs) =
               case scoreOff c of
                 Nothing -> evalBest best cs
                 Just (!sc, !rSsd) ->
                   case best of
                     Nothing -> evalBest (Just (c, sc, rSsd)) cs
                     Just (_, !bSc, _)
                       | sc < bSc  -> evalBest (Just (c, sc, rSsd)) cs
                       | otherwise -> evalBest best cs

             bestCoarse = evalBest Nothing coarseCands

             bestFinal = case bestCoarse of
               Nothing -> Nothing
               Just ((bx, by), _, _)
                 | step <= 1 -> bestCoarse
                 | otherwise ->
                     let !rad   = min 4 step
                         !rStep = max 1 (rad `quot` 3)
                         refineCands = take maxSpotRefineCandidates $
                           sortBy (comparing orderOff)
                             [ (bx + ddx, by + ddy)
                             | ddy <- [-rad, -rad + rStep .. rad]
                             , ddx <- [-rad, -rad + rStep .. rad]
                             , ddx /= 0 || ddy /= 0
                             ]
                     in evalBest bestCoarse refineCands
         in case bestFinal of
              Just (off, _, !rSsd) | rSsd <= maxSpotMatchSsd -> Just off
              _ -> Nothing

------------------------------------------------------------------------------
-- Top-level entry point

-- | Apply a retouch stroke to an 'Image', returning @(before, after)@ 'Patch'
-- rectangles covering the stroke's clipped bounding box.
--
-- Applying @before@ via 'applyPatch' restores the original image; applying
-- @after@ produces the retouched image. Returns 'Left' on malformed inputs or
-- when the heal region exceeds 'maxHealPixels'.
applyRetouch :: Image -> Brush -> [Pt] -> RetouchOp -> Either String (Patch, Patch)
applyRetouch img@(Image iw ih _ _) br pts op = do
  validateImage img
  validateBrush br
  case op of
    OpClone off -> validateOffset off
    OpHeal off  -> validateOffset off
    OpFilter{}  -> Right ()
    OpSpot      -> Right ()
  bbox <- validatePath pts
  case operationBox op br (iw, ih) bbox of
    Nothing -> Right (emptyPatch, emptyPatch)
    Just box@(mx, my, mw, mh) -> do
      !after <- computeRetouchAfter img br pts op box
      let !before = extractPatchUnchecked img mx my mw mh
      Right (before, after)

-- | Like 'applyRetouch', computing only the @after@ 'Patch' without allocating
-- a @before@ patch (used when the caller extracts a wider before-patch from an
-- earlier base image).
applyRetouchAfter :: Image -> Brush -> [Pt] -> RetouchOp -> Either String Patch
applyRetouchAfter img@(Image iw ih _ _) br pts op = do
  validateImage img
  validateBrush br
  case op of
    OpClone off -> validateOffset off
    OpHeal off  -> validateOffset off
    OpFilter{}  -> Right ()
    OpSpot      -> Right ()
  bbox <- validatePath pts
  case operationBox op br (iw, ih) bbox of
    Nothing  -> Right emptyPatch
    Just box -> computeRetouchAfter img br pts op box

-- | Like 'applyRetouchAfter', but reads destination and source pixels on demand
-- from caller-provided sub-images covering only the requested read rectangles
-- (avoiding a full-image composite when retouching against the presented picture).
applyRetouchAfterWith
  :: (Int, Int)
  -> ((Int, Int, Int, Int) -> Either String (Int, Int, Image))
  -> Brush -> [Pt] -> RetouchOp -> Either String Patch
applyRetouchAfterWith dims@(iw, ih) readRect br pts op = do
  validateDims dims
  validateBrush br
  case op of
    OpClone off -> validateOffset off
    OpHeal off  -> validateOffset off
    OpFilter{}  -> Right ()
    OpSpot      -> Right ()
  bbox <- validatePath pts
  case operationBox op br dims bbox of
    Nothing -> Right emptyPatch
    Just box -> case op of
      OpFilter pix n -> do
        checkFilterBox box
        sv <- readRect box >>= validateSubView dims box
        Right $! filterPatch pix n sv box
      OpClone off -> do
        checkRetouchBox box
        let !sBox = shiftedBoxRect dims box off
        dSV <- readRect box >>= validateSubView dims box
        sSV <- if sBox == box then Right dSV else readRect sBox >>= validateSubView dims sBox
        let !mask = strokeMaskBox br pts box
        Right $! cloneWithMaskSub iw ih dSV sSV mask off
      OpHeal off -> do
        dBox@(bx0, by0, bw, bh) <- checkHealBox dims box
        let !sBox = shiftedBoxRect dims dBox off
        dSV <- readRect dBox >>= validateSubView dims dBox
        sSV <- if sBox == dBox then Right dSV else readRect sBox >>= validateSubView dims sBox
        let !mask = strokeMaskBox br pts box
        healUncheckedSub iw ih dSV sSV mask (Just off) bx0 by0 bw bh
      OpSpot -> do
        (bx0, by0, bw, bh) <- checkHealBox dims box
        let !rSpot = spotSearchBox dims box
        sv <- readRect rSpot >>= validateSubView dims rSpot
        let !mask = strokeMaskBox br pts box
            !mOff = fmap (\(dx, dy) -> (fromIntegral dx, fromIntegral dy))
                         (findSpotOffsetSub iw ih sv mask)
        healUncheckedSub iw ih sv sv mask mOff bx0 by0 bw bh

-- A rectangular filter has no brush fringe. Clip before allocating or
-- asking the presented-image reader for a composite.
operationBox :: RetouchOp -> Brush -> (Int, Int) -> (Double,Double,Double,Double)
             -> Maybe (Int,Int,Int,Int)
operationBox OpFilter{} _ (w,h) (l,t,r,b)
  | x < x1 && y < y1 = Just (x,y,x1-x,y1-y)
  | otherwise = Nothing
  where
    x = floorClampI 0 w l
    y = floorClampI 0 h t
    x1 = ceiling (max 0 (min (fromIntegral w) r))
    y1 = ceiling (max 0 (min (fromIntegral h) b))
operationBox _ br dims box = clippedMaskBox br dims box

checkFilterBox :: (Int,Int,Int,Int) -> Either String ()
checkFilterBox box = case checkRetouchBox box of
  Left _ -> Left "Select a smaller rectangle (maximum 4 megapixels)"
  Right () -> Right ()

-- Two separable passes, O(area) even at the largest radius. Average in
-- premultiplied space to keep hidden colours out of transparent edges.
filterPatch :: RegionFilter -> Int -> SubView -> (Int,Int,Int,Int) -> Patch
filterPatch mode size sv@(SubView _ _ stride _ src) (x,y,w,h) =
  let pixelate = mode == Pixelate
      !radius = max 1 (min 250 size)
      !block = max 2 radius
      pass :: Bool -> UArray Int Word8 -> Int -> Int -> UArray Int Word8
      pass horizontal source offset pitch = runST $ do
        dst <- newArray_ (0,w*h*4-1) :: ST s (STUArray s Int Word8)
        let (linesN,len) = if horizontal then (h,w) else (w,h)
        loopI 0 linesN $ \line -> do
          let idx row j = if horizontal then line*row+j else j*row+line
              sample j k = fromIntegral (unsafeAt source (offset+4*idx pitch j+k)) :: Int
              go !j !lo !hi !red !green !blue !alpha
                | j == len = pure ()
                | lo < left = add lo (-1) (lo+1) hi
                | hi < right = add hi 1 lo (hi+1)
                | otherwise = do
                    let dest = 4*idx w j
                        avg n d = fromIntegral ((n+d `div` 2) `div` max 1 d)
                    unsafeWrite dst dest (avg red alpha)
                    unsafeWrite dst (dest+1) (avg green alpha)
                    unsafeWrite dst (dest+2) (avg blue alpha)
                    unsafeWrite dst (dest+3) (avg alpha (hi-lo))
                    go (j+1) lo hi red green blue alpha
                where
                  left = if pixelate then j - j `mod` block else max 0 (j-radius)
                  right = min len (if pixelate then left+block else j+radius+1)
                  add i sign l r =
                    let a = sign * sample i 3
                    in go j l r (red+a*sample i 0) (green+a*sample i 1)
                         (blue+a*sample i 2) (alpha+a)
          go 0 0 0 0 0 0 0
        unsafeFreeze dst
      !tmp = pass True src (subIdx sv x y) stride
  in Patch x y w h (pass False tmp 0 w)

computeRetouchAfter :: Image -> Brush -> [Pt] -> RetouchOp -> (Int, Int, Int, Int) -> Either String Patch
computeRetouchAfter img@(Image iw ih _ _) br pts op box = case op of
  OpFilter pix n -> do
    checkFilterBox box
    Right $! filterPatch pix n (SubView 0 0 iw ih (imgPix img)) box
  OpClone off -> do
    checkRetouchBox box
    let !mask = strokeMaskBox br pts box
    Right $! cloneWithMask img mask off
  OpHeal off -> do
    (bx0, by0, bw, bh) <- checkHealBox (iw, ih) box
    let !mask = strokeMaskBox br pts box
    healUnchecked img mask (Just off) bx0 by0 bw bh
  OpSpot -> do
    (bx0, by0, bw, bh) <- checkHealBox (iw, ih) box
    let !mask = strokeMaskBox br pts box
        !mOff = fmap (\(dx, dy) -> (fromIntegral dx, fromIntegral dy))
                     (findSpotOffset img mask)
    healUnchecked img mask mOff bx0 by0 bw bh

------------------------------------------------------------------------------
-- Incremental live clone preview (O(r^2) per motion event)

data LiveBuf = LiveBuf
  { lbX     :: !Int
  , lbY     :: !Int
  , lbW     :: !Int
  , lbH     :: !Int
  , lbCov   :: !(IOUArray Int Word8)
  , lbPix   :: !(IOUArray Int Word8)
  , lbDirty :: !(Int, Int, Int, Int)   -- ^ Inclusive tight dirty box (x0, y0, x1, y1); empty when x0 > x1
  , lbLast  :: !Pt                     -- ^ Last stamped point (matches stampPoly jitter filter)
  }

-- | On-demand pixel source for incremental live previews ('LiveClonePreview'
-- and 'clonePreviewFrom'). @psReadRect x y w h@ returns @(ox, oy, img)@ where
-- @img@ covers at least @[x..x+w-1] x [y..y+h-1]@ anchored at @(ox, oy)@.
-- Callers with no annotations return @(0, 0, baseImg)@ with zero copy.
data PixelSource = PixelSource
  { psW        :: !Int
  , psH        :: !Int
  , psReadRect :: !(Int -> Int -> Int -> Int -> IO (Int, Int, Image))
  }

-- | Zero-copy 'PixelSource' backed directly by a full 'Image'.
imagePixelSource :: Image -> PixelSource
imagePixelSource img = PixelSource (imgW img) (imgH img) (\_ _ _ _ -> pure (0, 0, img))

-- | Like 'clonePreview', reading only the destination and shifted source
-- rectangles from a 'PixelSource' instead of requiring a full presented image.
clonePreviewFrom :: PixelSource -> Brush -> [Pt] -> (Double, Double) -> IO (Either String Patch)
clonePreviewFrom psrc@(PixelSource iw ih readRect) br pts off =
  case validateDims (iw, ih) >> validateBrush br >> validateOffset off >> validatePath pts of
    Left err -> pure (Left err)
    Right bbox -> case clippedMaskBox br (iw, ih) bbox of
      Nothing -> pure (Right emptyPatch)
      Just box@(mx, my, mw, mh) -> case checkRetouchBox box of
        Left err -> pure (Left err)
        Right () -> do
          let !sBox@(sx, sy, sw, sh) = shiftedBoxRect (iw, ih) box off
          dRes <- readRect mx my mw mh
          sRes <- if sBox == box then pure dRes else readRect sx sy sw sh
          let !_ = psrc
          pure $ do
            dSV <- validateSubView (iw, ih) box dRes
            sSV <- validateSubView (iw, ih) sBox sRes
            let !mask = strokeMaskBox br pts box
            Right $! cloneWithMaskSub iw ih dSV sSV mask off

-- | Mutable incremental preview accumulator for an in-progress Clone or
-- Heal-from-source drag. Keeps a growing coverage mask and blended RGBA buffer
-- with headroom so each pointer motion stamps only the new segment and updates
-- only pixels whose coverage strictly increased.
data LiveClonePreview = LiveClonePreview
  { lcpSrc   :: !PixelSource
  , lcpBrush :: !Brush
  , lcpOff   :: !(Double, Double)
  , lcpInt   :: !(Maybe (Int, Int))
  , lcpRef   :: !(IORef LiveBuf)
  }

loopIO :: Int -> Int -> (Int -> IO ()) -> IO ()
loopIO !a !b body = go a
  where
    go !i
      | i >= b    = pure ()
      | otherwise = body i >> go (i + 1)
{-# INLINE loopIO #-}

-- Write one blended RGBA pixel into a mutable preview buffer at offset @doff@
-- for global pixel @(gx, gy)@ with non-zero coverage @cov@, reading destination
-- from @dSV@ and source from @sSV@.
writeClonePixelSubIO :: Int -> Int -> SubView -> SubView -> (Double, Double) -> Maybe (Int, Int)
                     -> IOUArray Int Word8 -> Int -> Int -> Int -> Word8 -> IO ()
writeClonePixelSubIO !iw !ih dSV@(SubView _ _ _ _ dSrc) sSV@(SubView _ _ _ _ sSrc) !(dx, dy) mIntOff dst !doff !gx !gy !cov = do
  let !goff = subIdx dSV gx gy
  case mIntOff of
    Just (dxI, dyI) -> do
      let !sx   = clampI 0 (iw - 1) (gx + dxI)
          !sy   = clampI 0 (ih - 1) (gy + dyI)
          !soff = subIdx sSV sx sy
      if cov == 255
        then do
          unsafeWrite dst doff       (unsafeAt sSrc soff)
          unsafeWrite dst (doff + 1) (unsafeAt sSrc (soff + 1))
          unsafeWrite dst (doff + 2) (unsafeAt sSrc (soff + 2))
          unsafeWrite dst (doff + 3) (unsafeAt sSrc (soff + 3))
        else do
          let !t  = fromIntegral cov / 255.0
              !dr = fromIntegral (unsafeAt dSrc goff)
              !dg = fromIntegral (unsafeAt dSrc (goff + 1))
              !db = fromIntegral (unsafeAt dSrc (goff + 2))
              !da = fromIntegral (unsafeAt dSrc (goff + 3))
              !sr = fromIntegral (unsafeAt sSrc soff)
              !sg = fromIntegral (unsafeAt sSrc (soff + 1))
              !sb = fromIntegral (unsafeAt sSrc (soff + 2))
              !sa = fromIntegral (unsafeAt sSrc (soff + 3))
          blendAlphaWeightedIO dst doff dr dg db da sr sg sb sa t
    Nothing -> do
      let !(PxD sr sg sb sa) =
            sampleBilinearSub iw ih sSV (fromIntegral gx + dx) (fromIntegral gy + dy)
      if cov == 255
        then do
          unsafeWrite dst doff       (toW8 sr)
          unsafeWrite dst (doff + 1) (toW8 sg)
          unsafeWrite dst (doff + 2) (toW8 sb)
          unsafeWrite dst (doff + 3) (toW8 sa)
        else do
          let !t  = fromIntegral cov / 255.0
              !dr = fromIntegral (unsafeAt dSrc goff)
              !dg = fromIntegral (unsafeAt dSrc (goff + 1))
              !db = fromIntegral (unsafeAt dSrc (goff + 2))
              !da = fromIntegral (unsafeAt dSrc (goff + 3))
          blendAlphaWeightedIO dst doff dr dg db da sr sg sb sa t
{-# INLINE writeClonePixelSubIO #-}

blendAlphaWeightedIO :: IOUArray Int Word8 -> Int
                     -> Double -> Double -> Double -> Double
                     -> Double -> Double -> Double -> Double
                     -> Double -> IO ()
blendAlphaWeightedIO dst !off !dr !dg !db !da !sr !sg !sb !sa !t = do
  let !om   = 1.0 - t
      !wd   = om * da
      !ws   = t * sa
      !outA = wd + ws
  if outA <= 1e-9
    then do
      unsafeWrite dst off       0
      unsafeWrite dst (off + 1) 0
      unsafeWrite dst (off + 2) 0
      unsafeWrite dst (off + 3) 0
    else do
      let !invA = 1.0 / outA
      unsafeWrite dst off       (toW8 ((wd * dr + ws * sr) * invA))
      unsafeWrite dst (off + 1) (toW8 ((wd * dg + ws * sg) * invA))
      unsafeWrite dst (off + 2) (toW8 ((wd * db + ws * sb) * invA))
      unsafeWrite dst (off + 3) (toW8 outA)
{-# INLINE blendAlphaWeightedIO #-}

-- Allocate a fresh preview buffer covering [bx0..bx0+bw-1] x [by0..by0+bh-1],
-- initialised with zero coverage and original presented pixels.
allocLiveBuf :: PixelSource -> Int -> Int -> Int -> Int -> Pt -> IO LiveBuf
allocLiveBuf (PixelSource _ _ readRect) !bx0 !by0 !bw !bh !p0
  | bw <= 0 || bh <= 0 = do
      cov <- newArray (0, -1) 0 :: IO (IOUArray Int Word8)
      pix <- newArray (0, -1) 0 :: IO (IOUArray Int Word8)
      pure (LiveBuf 0 0 0 0 cov pix (1, 1, 0, 0) p0)
  | otherwise = do
      cov <- newArray (0, bw * bh - 1) 0 :: IO (IOUArray Int Word8)
      pix <- unsafeNewArray_ (0, bw * bh * 4 - 1) :: IO (IOUArray Int Word8)
      fillLiveRect readRect pix bx0 by0 bw bx0 by0 bw bh
      pure (LiveBuf bx0 by0 bw bh cov pix (1, 1, 0, 0) p0)

-- Copy the source pixels of the rectangle @(x0, y0, w, h)@ into a preview
-- buffer anchored at @(bx0, by0)@ with row width @bw@.
fillLiveRect :: (Int -> Int -> Int -> Int -> IO (Int, Int, Image)) -> IOUArray Int Word8
             -> Int -> Int -> Int -> Int -> Int -> Int -> Int -> IO ()
fillLiveRect readRect pix !bx0 !by0 !bw !x0 !y0 !w !h
  | w <= 0 || h <= 0 = pure ()
  | otherwise = do
      (ox, oy, Image sw _ _ src) <- readRect x0 y0 w h
      let !rowBytes = w * 4
      loopIO 0 h $ \ly -> do
        let !so   = ((y0 + ly - oy) * sw + (x0 - ox)) * 4
            !doff = ((y0 + ly - by0) * bw + (x0 - bx0)) * 4
        loopIO 0 rowBytes $ \k ->
          unsafeWrite pix (doff + k) (unsafeAt src (so + k))

-- Grow a LiveBuf to cover [nx0..nx1] x [ny0..ny1] (with headroom, clamped to
-- image bounds and capped by maxRetouchPixels), preserving existing coverage
-- and pixels.
ensureLiveBox :: LiveClonePreview -> LiveBuf -> Int -> Int -> Int -> Int -> IO LiveBuf
ensureLiveBox lcp lb !reqX0 !reqY0 !reqX1 !reqY1
  | lbW lb > 0 && lbH lb > 0
    && reqX0 >= lbX lb && reqY0 >= lbY lb
    && reqX1 < lbX lb + lbW lb && reqY1 < lbY lb + lbH lb = pure lb
  | otherwise = do
      let PixelSource iw ih readRect = lcpSrc lcp
          !pad = 192
          -- Union of existing dirty box (if any) and requested box
          !(dx0, dy0, dx1, dy1) = lbDirty lb
          !uX0 = if dx0 <= dx1 then min dx0 reqX0 else reqX0
          !uY0 = if dx0 <= dx1 then min dy0 reqY0 else reqY0
          !uX1 = if dx0 <= dx1 then max dx1 reqX1 else reqX1
          !uY1 = if dx0 <= dx1 then max dy1 reqY1 else reqY1
          -- Add headroom if it still fits within maxRetouchPixels; else tight box
          !pX0 = max 0 (uX0 - pad)
          !pY0 = max 0 (uY0 - pad)
          !pX1 = min (iw - 1) (uX1 + pad)
          !pY1 = min (ih - 1) (uY1 + pad)
          !pW  = pX1 - pX0 + 1
          !pH  = pY1 - pY0 + 1
          !(nx0, ny0, nw, nh)
            | (fromIntegral pW :: Integer) * fromIntegral pH <= fromIntegral maxRetouchPixels =
                (pX0, pY0, pW, pH)
            | otherwise =
                let !tX0 = max 0 uX0; !tY0 = max 0 uY0
                    !tX1 = min (iw - 1) uX1; !tY1 = min (ih - 1) uY1
                in (tX0, tY0, tX1 - tX0 + 1, tY1 - tY0 + 1)
      if nw <= 0 || nh <= 0
        || (fromIntegral nw :: Integer) * fromIntegral nh > fromIntegral maxRetouchPixels
        then pure lb
        else do
          cov' <- newArray (0, nw * nh - 1) 0 :: IO (IOUArray Int Word8)
          pix' <- unsafeNewArray_ (0, nw * nh * 4 - 1) :: IO (IOUArray Int Word8)
          -- The old buffer already holds the presented pixels (stamped inside
          -- its dirty box, as read elsewhere): carry over all of it that
          -- the new box keeps, and read only the newly exposed strips.
          let !ox0 = max nx0 (lbX lb)
              !oy0 = max ny0 (lbY lb)
              !ox1 = min (nx0 + nw) (lbX lb + lbW lb)
              !oy1 = min (ny0 + nh) (lbY lb + lbH lb)
              !fill = fillLiveRect readRect pix' nx0 ny0 nw
          if lbW lb <= 0 || lbH lb <= 0 || ox1 <= ox0 || oy1 <= oy0
            then fill nx0 ny0 nw nh
            else do
              fill nx0 ny0 nw (oy0 - ny0)
              fill nx0 oy1 nw (ny0 + nh - oy1)
              fill nx0 oy0 (ox0 - nx0) (oy1 - oy0)
              fill ox1 oy0 (nx0 + nw - ox1) (oy1 - oy0)
              let !oldW = lbW lb
                  !oldCov = lbCov lb
                  !oldPix = lbPix lb
                  !cw = ox1 - ox0
                  !cBytes = cw * 4
              loopIO oy0 oy1 $ \gy -> do
                let !sCovRow = (gy - lbY lb) * oldW + (ox0 - lbX lb)
                    !dCovRow = (gy - ny0) * nw + (ox0 - nx0)
                    !sPixRow = sCovRow * 4
                    !dPixRow = dCovRow * 4
                loopIO 0 cw $ \i -> do
                  c <- unsafeRead oldCov (sCovRow + i)
                  unsafeWrite cov' (dCovRow + i) c
                loopIO 0 cBytes $ \k -> do
                  b <- unsafeRead oldPix (sPixRow + k)
                  unsafeWrite pix' (dPixRow + k) b
          pure lb { lbX = nx0, lbY = ny0, lbW = nw, lbH = nh, lbCov = cov', lbPix = pix' }

-- | Initialise an incremental live clone preview at the stroke's starting point
-- backed by a full 'Image'.
newLiveClonePreview :: Image -> Brush -> (Double, Double) -> Pt -> IO (Either String LiveClonePreview)
newLiveClonePreview img br off p0 = case validateImage img of
  Left err -> pure (Left err)
  Right () -> newLiveClonePreviewFrom (imagePixelSource img) br off p0

-- | Initialise an incremental live clone preview backed by an on-demand
-- 'PixelSource' (so annotations are only rasterised for tiles actually read).
newLiveClonePreviewFrom :: PixelSource -> Brush -> (Double, Double) -> Pt -> IO (Either String LiveClonePreview)
newLiveClonePreviewFrom psrc@(PixelSource iw ih _) br off p0@(Pt cx cy) =
  case validateDims (iw, ih) >> validateBrush br >> validateOffset off >> validatePath [p0] of
    Left err -> pure (Left err)
    Right _  -> do
      let !(_, r1) = brushRadii br
          !mInt    = asIntOffset off
      lb0 <- case clippedMaskBox br (iw, ih) (cx, cy, cx, cy) of
        Nothing -> allocLiveBuf psrc 0 0 0 0 p0
        Just (mx, my, mw, mh) -> do
          let !pad = 128
              !px0 = max 0 (mx - pad)
              !py0 = max 0 (my - pad)
              !px1 = min (iw - 1) (mx + mw - 1 + pad)
              !py1 = min (ih - 1) (my + mh - 1 + pad)
              !pw  = px1 - px0 + 1
              !ph  = py1 - py0 + 1
              !(bx0, by0, bw, bh)
                | (fromIntegral pw :: Integer) * fromIntegral ph <= fromIntegral maxRetouchPixels =
                    (px0, py0, pw, ph)
                | otherwise = (mx, my, mw, mh)
          if (fromIntegral bw :: Integer) * fromIntegral bh > fromIntegral maxRetouchPixels
            then allocLiveBuf psrc 0 0 0 0 p0
            else allocLiveBuf psrc bx0 by0 bw bh p0
      ref <- newIORef lb0
      let !lcp = LiveClonePreview psrc br off mInt ref
      when (cx + r1 > 0 && cx - r1 < fromIntegral iw && cy + r1 > 0 && cy - r1 < fromIntegral ih) $
        stampLiveCircle lcp p0
      pure (Right lcp)

fetchPairSubViews :: PixelSource -> (Int, Int, Int, Int) -> (Double, Double) -> IO (SubView, SubView)
fetchPairSubViews (PixelSource iw ih readRect) dstBox@(dx0, dy0, dw, dh) off = do
  let !srcBox@(sx0, sy0, sw, sh) = shiftedBoxRect (iw, ih) dstBox off
  (dox, doy, Image dsw dsh _ dPix) <- readRect dx0 dy0 dw dh
  let !dSV = SubView dox doy dsw dsh dPix
  if srcBox == dstBox
    then pure (dSV, dSV)
    else do
      (sox, soy, Image ssw ssh _ sPix) <- readRect sx0 sy0 sw sh
      pure (dSV, SubView sox soy ssw ssh sPix)

stampLiveCircle :: LiveClonePreview -> Pt -> IO ()
stampLiveCircle lcp (Pt cx cy) = do
  let psrc@(PixelSource iw ih _) = lcpSrc lcp
      !(r0, r1) = brushRadii (lcpBrush lcp)
      !r0Sq = r0 * r0
      !r1Sq = r1 * r1
  when (cx + r1 > 0 && cx - r1 < fromIntegral iw && cy + r1 > 0 && cy - r1 < fromIntegral ih) $ do
    let !sx0 = floorClampI 0 (iw - 1) (cx - r1)
        !sy0 = floorClampI 0 (ih - 1) (cy - r1)
        !sx1 = floorClampI 0 (iw - 1) (cx + r1)
        !sy1 = floorClampI 0 (ih - 1) (cy + r1)
    lb0 <- readIORef (lcpRef lcp)
    lb  <- ensureLiveBox lcp lb0 sx0 sy0 sx1 sy1
    when (lbW lb > 0 && lbH lb > 0) $ do
      let !bx0 = lbX lb; !by0 = lbY lb; !bw = lbW lb; !bh = lbH lb
          !cx0 = max bx0 sx0; !cy0 = max by0 sy0
          !cx1 = min (bx0 + bw - 1) sx1; !cy1 = min (by0 + bh - 1) sy1
          !covArr = lbCov lb; !pixArr = lbPix lb
          !off = lcpOff lcp; !mInt = lcpInt lcp
      when (cx0 <= cx1 && cy0 <= cy1) $ do
        (dSV, sSV) <- fetchPairSubViews psrc (cx0, cy0, cx1 - cx0 + 1, cy1 - cy0 + 1) off
        loopIO cy0 (cy1 + 1) $ \y -> do
          let !dy  = (fromIntegral y + 0.5) - cy
              !dy2 = dy * dy
              !row = (y - by0) * bw
          loopIO cx0 (cx1 + 1) $ \x -> do
            let !dx = (fromIntegral x + 0.5) - cx
                !d2 = dx * dx + dy2
            when (d2 < r1Sq) $ do
              let !idx = row + (x - bx0)
              old <- unsafeRead covArr idx
              when (old < 255) $ do
                let !c = if d2 <= r0Sq then 255 else brushCov r0 r1 (sqrt d2)
                when (c > old) $ do
                  unsafeWrite covArr idx c
                  writeClonePixelSubIO iw ih dSV sSV off mInt pixArr (idx * 4) x y c
        let !(dx0, dy0, dx1, dy1) = lbDirty lb
            !dirty' = if dx0 > dx1
                        then (cx0, cy0, cx1, cy1)
                        else (min dx0 cx0, min dy0 cy0, max dx1 cx1, max dy1 cy1)
        writeIORef (lcpRef lcp) lb { lbDirty = dirty' }

-- | Extend an incremental live clone preview with the next pointer position.
-- Stamps only the single new segment @(lastPt, pt)@ and updates only pixels
-- whose coverage increased.
extendLiveClonePreview :: LiveClonePreview -> Pt -> IO ()
extendLiveClonePreview lcp p1@(Pt bx by)
  | not (isFinite bx && isFinite by) = pure ()
  | otherwise = do
      lb0 <- readIORef (lcpRef lcp)
      let !(Pt ax ay) = lbLast lb0
          !abx   = bx - ax
          !aby   = by - ay
          !lenSq = abx * abx + aby * aby
      when (lenSq >= 0.0625) $ do
        let psrc@(PixelSource iw ih _) = lcpSrc lcp
            !(r0, r1) = brushRadii (lcpBrush lcp)
            !r0Sq     = r0 * r0
            !r1Sq     = r1 * r1
            !invLenSq = 1.0 / lenSq
            !sMinX    = min ax bx - r1
            !sMaxX    = max ax bx + r1
            !sMinY    = min ay by - r1
            !sMaxY    = max ay by + r1
        if sMaxX <= 0 || sMinX >= fromIntegral iw || sMaxY <= 0 || sMinY >= fromIntegral ih
          then writeIORef (lcpRef lcp) lb0 { lbLast = p1 }
          else do
            let !sx0 = floorClampI 0 (iw - 1) sMinX
                !sy0 = floorClampI 0 (ih - 1) sMinY
                !sx1 = floorClampI 0 (iw - 1) sMaxX
                !sy1 = floorClampI 0 (ih - 1) sMaxY
            lb <- ensureLiveBox lcp lb0 sx0 sy0 sx1 sy1
            if lbW lb <= 0 || lbH lb <= 0
              then writeIORef (lcpRef lcp) lb { lbLast = p1 }
              else do
                let !bx0 = lbX lb; !by0 = lbY lb; !bw = lbW lb; !bh = lbH lb
                    !cx0 = max bx0 sx0; !cy0 = max by0 sy0
                    !cx1 = min (bx0 + bw - 1) sx1; !cy1 = min (by0 + bh - 1) sy1
                    !covArr = lbCov lb; !pixArr = lbPix lb
                    !off = lcpOff lcp; !mInt = lcpInt lcp
                when (cx0 <= cx1 && cy0 <= cy1) $ do
                  (dSV, sSV) <- fetchPairSubViews psrc (cx0, cy0, cx1 - cx0 + 1, cy1 - cy0 + 1) off
                  loopIO cy0 (cy1 + 1) $ \y -> do
                    let !py  = fromIntegral y + 0.5
                        !apy = py - ay
                        !row = (y - by0) * bw
                    loopIO cx0 (cx1 + 1) $ \x -> do
                      let !idx = row + (x - bx0)
                      old <- unsafeRead covArr idx
                      when (old < 255) $ do
                        let !px  = fromIntegral x + 0.5
                            !apx = px - ax
                            !t   = clampD 0.0 1.0 ((apx * abx + apy * aby) * invLenSq)
                            !ex  = apx - t * abx
                            !ey  = apy - t * aby
                            !d2  = ex * ex + ey * ey
                        when (d2 < r1Sq) $ do
                          let !c = if d2 <= r0Sq then 255 else brushCov r0 r1 (sqrt d2)
                          when (c > old) $ do
                            unsafeWrite covArr idx c
                            writeClonePixelSubIO iw ih dSV sSV off mInt pixArr (idx * 4) x y c
                let !(dx0, dy0, dx1, dy1) = lbDirty lb
                    !dirty'
                      | cx0 > cx1 || cy0 > cy1 = (dx0, dy0, dx1, dy1)
                      | dx0 > dx1              = (cx0, cy0, cx1, cy1)
                      | otherwise              = (min dx0 cx0, min dy0 cy0, max dx1 cx1, max dy1 cy1)
                writeIORef (lcpRef lcp) lb { lbDirty = dirty', lbLast = p1 }

-- | Bytes a 'LiveClonePreview' holds (its coverage and RGBA buffers), so a
-- caller dropping one knows whether a collection is worth it.
liveClonePreviewBytes :: LiveClonePreview -> IO Int
liveClonePreviewBytes lcp = do
  lb <- readIORef (lcpRef lcp)
  pure (max 0 (lbW lb) * max 0 (lbH lb) * 5)

-- | Snapshot the tight dirty rectangle of an incremental live clone preview as
-- a 'Patch' (equivalent to 'clonePreview' over the same stroke points).
liveClonePreviewPatch :: LiveClonePreview -> IO Patch
liveClonePreviewPatch lcp = do
  lb <- readIORef (lcpRef lcp)
  let !(dx0, dy0, dx1, dy1) = lbDirty lb
  if lbW lb <= 0 || lbH lb <= 0 || dx0 > dx1 || dy0 > dy1
    then pure emptyPatch
    else do
      let !pw = dx1 - dx0 + 1
          !ph = dy1 - dy0 + 1
          !bw = lbW lb
          !bx0 = lbX lb
          !by0 = lbY lb
          !pixArr = lbPix lb
          !rowBytes = pw * 4
      out <- unsafeNewArray_ (0, pw * ph * 4 - 1) :: IO (IOUArray Int Word8)
      loopIO 0 ph $ \ly -> do
        let !so   = ((dy0 + ly - by0) * bw + (dx0 - bx0)) * 4
            !doff = ly * rowBytes
        loopIO 0 rowBytes $ \k -> do
          v <- unsafeRead pixArr (so + k)
          unsafeWrite out (doff + k) v
      !frozen <- unsafeFreeze out
      pure (Patch dx0 dy0 pw ph frozen)

-- | Scale the visible intersection of an incremental live clone preview
-- directly from its mutable RGBA buffer into a display-resolution tile
-- @(ox0, oy0, img)@, avoiding any full-resolution patch copy on motion events.
liveClonePreviewScale :: LiveClonePreview -> Int -> (Int, Int, Int, Int) -> Int -> Int
                      -> IO (Maybe (Int, Int, Image))
liveClonePreviewScale lcp den0 (cx, cy, cw, ch) boxW boxH = do
  lb <- readIORef (lcpRef lcp)
  let !(dx0, dy0, dx1, dy1) = lbDirty lb
      !den = max 1 den0
      !denD = fromIntegral den :: Double
  if lbW lb <= 0 || lbH lb <= 0 || dx0 > dx1 || dy0 > dy1 || boxW <= 0 || boxH <= 0
    then pure Nothing
    else do
      let !pw = dx1 - dx0 + 1
          !ph = dy1 - dy0 + 1
          !sx0 = fromIntegral dx0 * denD
          !sy0 = fromIntegral dy0 * denD
          !sx1 = fromIntegral (dx0 + pw) * denD
          !sy1 = fromIntegral (dy0 + ph) * denD
          !vx0 = max sx0 (fromIntegral cx)
          !vy0 = max sy0 (fromIntegral cy)
          !vx1 = min sx1 (fromIntegral (cx + cw))
          !vy1 = min sy1 (fromIntegral (cy + ch))
      if vx1 <= vx0 || vy1 <= vy0
        then pure Nothing
        else do
          let !scX = fromIntegral boxW / fromIntegral (max 1 cw)
              !scY = fromIntegral boxH / fromIntegral (max 1 ch)
              !ox0 = max 0 (min boxW (floor ((vx0 - fromIntegral cx) * scX)))
              !oy0 = max 0 (min boxH (floor ((vy0 - fromIntegral cy) * scY)))
              !ox1 = max 0 (min boxW (ceiling ((vx1 - fromIntegral cx) * scX)))
              !oy1 = max 0 (min boxH (ceiling ((vy1 - fromIntegral cy) * scY)))
              !ow  = ox1 - ox0
              !oh  = oy1 - oy0
          if ow <= 0 || oh <= 0
            then pure Nothing
            else do
              let !subX0 = max 0 (min (pw - 1) (floor ((fromIntegral cx + fromIntegral ox0 / scX) / denD) - dx0))
                  !subY0 = max 0 (min (ph - 1) (floor ((fromIntegral cy + fromIntegral oy0 / scY) / denD) - dy0))
                  !subX1 = max (subX0 + 1) (min pw (ceiling ((fromIntegral cx + fromIntegral ox1 / scX) / denD) - dx0))
                  !subY1 = max (subY0 + 1) (min ph (ceiling ((fromIntegral cy + fromIntegral oy1 / scY) / denD) - dy0))
                  !scW   = max 1 (subX1 - subX0)
                  !scH   = max 1 (subY1 - subY0)
                  !bw    = lbW lb
                  !bx0   = lbX lb
                  !by0   = lbY lb
                  !pix   = lbPix lb
                  !offX  = dx0 - bx0 + subX0
                  !offY  = dy0 - by0 + subY0
                  !xs0   = listArray (0, ow - 1) [ offX + (sx * scW) `div` ow | sx <- [0 .. ow - 1] ] :: UArray Int Int
                  !xs1   = listArray (0, ow - 1) [ max (offX + (sx * scW) `div` ow + 1) (offX + ((sx + 1) * scW) `div` ow) | sx <- [0 .. ow - 1] ] :: UArray Int Int
                  !limX  = dx0 - bx0 + pw
                  !limY  = dy0 - by0 + ph
              out <- unsafeNewArray_ (0, ow * oh * 4 - 1) :: IO (IOUArray Int Word8)
              loopIO 0 oh $ \sy -> do
                let !y0 = min (limY - 1) (offY + (sy * scH) `div` oh)
                    !y1 = min limY (max (y0 + 1) (offY + ((sy + 1) * scH) `div` oh))
                    !dRow = sy * ow
                loopIO 0 ow $ \sx -> do
                  let !x0 = min (limX - 1) (unsafeAt xs0 sx)
                      !x1 = min limX (max (x0 + 1) (unsafeAt xs1 sx))
                      !n  = (y1 - y0) * (x1 - x0)
                      !doff = (dRow + sx) * 4
                  if n <= 1
                    then do
                      let !so = (y0 * bw + x0) * 4
                      unsafeRead pix so       >>= unsafeWrite out doff
                      unsafeRead pix (so + 1) >>= unsafeWrite out (doff + 1)
                      unsafeRead pix (so + 2) >>= unsafeWrite out (doff + 2)
                      unsafeRead pix (so + 3) >>= unsafeWrite out (doff + 3)
                    else do
                      let goY !yy !sr !sg !sb !sa
                            | yy >= y1 = do
                                let !half = n `shiftR` 1
                                unsafeWrite out doff       (fromIntegral ((sr + half) `div` n))
                                unsafeWrite out (doff + 1) (fromIntegral ((sg + half) `div` n))
                                unsafeWrite out (doff + 2) (fromIntegral ((sb + half) `div` n))
                                unsafeWrite out (doff + 3) (fromIntegral ((sa + half) `div` n))
                            | otherwise = goX (yy * bw) x0 sr sg sb sa
                            where
                              goX !row !xx !sr' !sg' !sb' !sa'
                                | xx >= x1  = goY (yy + 1) sr' sg' sb' sa'
                                | otherwise = do
                                    let !so = (row + xx) * 4
                                    !r <- unsafeRead pix so
                                    !g <- unsafeRead pix (so + 1)
                                    !b <- unsafeRead pix (so + 2)
                                    !a <- unsafeRead pix (so + 3)
                                    goX row (xx + 1) (sr' + fromIntegral r) (sg' + fromIntegral g) (sb' + fromIntegral b) (sa' + fromIntegral a)
                      goY y0 (0 :: Int) 0 0 0
              !frozen <- unsafeFreeze out
              pure (Just (ox0, oy0, Image ow oh "RGBA" frozen))
