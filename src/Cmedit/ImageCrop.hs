{-# LANGUAGE BangPatterns #-}
-- | Cropping a picture, turned a little to straighten it (image edit mode's
-- Crop, "Cmedit.ImageEdit"): the crop frame's geometry and the resampler
-- that cuts it out of the decoded pixels.
--
-- __The frame__ is a rectangle in the picture's full-resolution source
-- pixels, turned about its centre by a small angle ('frDeci': tenths of a
-- degree, clockwise on screen, at most 'maxCropDeci' either way). It always
-- lies wholly inside the picture, so a crop never has empty corners. The
-- picture is an axis-aligned box, so the frame is inside it exactly when the
-- frame's axis-aligned bounding box is ('frameInside'): every check here is
-- a handful of arithmetic, never a walk over pixels.
--
-- __Straightening__ follows phone and Lightroom straighten tools (the
-- inscribed rectangle): a rotation that would push the frame out shrinks it
-- about its centre, keeping its proportions, until it fits ('fitFrame').
-- Moving keeps it inside by stopping the centre ('moveFrame'); resizing and
-- drawing stop the dragged edge at the picture's border ('resizeFrame',
-- 'newFrame'). At 0° the edges are whole pixels ('snapFrame'), so what the
-- frame shows is exactly what is cut.
--
-- __Turning by hand__ is a drag in a band just outside a corner ('hitTurn',
-- beyond the corner's own resize handle), as in Photoshop and Lightroom:
-- the angle follows the pointer round the frame's centre ('turnDeci').
--
-- __The resampler__ ('rotateCrop') turns the frame into a new upright
-- picture: bilinear over premultiplied alpha (no dark fringes at
-- transparent edges), edges clamped. At 0° on whole pixels it is an exact
-- copy. Large outputs are filled in row bands on up to four workers
-- ('Cmedit.JxlPar.parOrdered'); each band writes only its own rows and reads
-- only the source, so the result is the same at any capability count.
-- 'parOrdered' (not the resumable form) is enough because the crop job
-- builds and forces its own result: a killed crop leaves a poisoned thunk
-- that nothing else holds.
--
-- A hot module (no @-fno-spec-constr@ pragma): the resampler is a pixel
-- loop. Leaf: geometry, the image type and the parallel helper only.
module Cmedit.ImageCrop
  ( -- * The frame
    Frame(..)
  , maxCropDeci
  , clampDeci
  , deciRad
  , showDeci
  , wholeFrame
  , toLocal
  , fromLocal
  , frameCorners
  , frameExtents
  , frameInside
  , fitFrame
  , snapFrame
  , moveFrame
    -- * Handles
  , Handle(..)
  , hitHandle
  , hitTurn
  , turnDeci
  , resizeFrame
  , newFrame
    -- * Cutting it out
  , cropOutSize
  , rotateCrop
  ) where

import Control.Monad.ST (ST, runST)
import Control.Monad.ST.Unsafe (unsafeIOToST, unsafeSTToIO)
import Data.Array.Base (unsafeAt, unsafeWrite, unsafeFreeze)
import Data.Array.ST (STUArray, newArray)
import Data.Array.Unboxed (UArray, bounds)
import Data.Word (Word8)

import Cmedit.Geom (Pt(..))
import Cmedit.Image (Image(..), maxPixels)
import Cmedit.JxlPar (parOrdered, parWorkers)

------------------------------------------------------------------------------
-- The frame

-- | A crop frame: centre and size in source pixels, turned clockwise (as
-- the screen shows it, y pointing down) by 'frDeci' tenths of a degree.
data Frame = Frame
  { frCx   :: !Double
  , frCy   :: !Double
  , frW    :: !Double
  , frH    :: !Double
  , frDeci :: !Int
  } deriving (Eq, Show)

-- | The steepest the frame turns: 45° either way (a straighten, not a
-- rotation; quarter turns are not this tool's).
maxCropDeci :: Int
maxCropDeci = 450

clampDeci :: Int -> Int
clampDeci = max (-maxCropDeci) . min maxCropDeci

deciRad :: Int -> Double
deciRad d = fromIntegral d * pi / 1800

-- | An angle as the crop bar shows it: @"−1.5°"@, @"0.0°"@, @"12.0°"@
-- (a true minus sign; one decimal, always).
showDeci :: Int -> String
showDeci d = sign ++ show (a `quot` 10) ++ "." ++ show (a `rem` 10) ++ "\x00B0"
  where a = abs d
        sign = if d < 0 then "\x2212" else ""

-- | The whole picture, upright.
wholeFrame :: (Int, Int) -> Frame
wholeFrame (w, h) = Frame (fromIntegral w / 2) (fromIntegral h / 2) (fromIntegral w) (fromIntegral h) 0

cosSin :: Frame -> (Double, Double)
cosSin f
  | frDeci f == 0 = (1, 0)
  | otherwise = let t = deciRad (frDeci f) in (cos t, sin t)

-- | A source point in the frame's own coordinates: from its centre, along
-- its (turned) edges.
toLocal :: Frame -> Pt -> Pt
toLocal f (Pt x y) =
  let (c, s) = cosSin f
      dx = x - frCx f; dy = y - frCy f
  in Pt (dx * c + dy * s) (dy * c - dx * s)

fromLocal :: Frame -> Pt -> Pt
fromLocal f (Pt u v) =
  let (c, s) = cosSin f
  in Pt (frCx f + u * c - v * s) (frCy f + u * s + v * c)

-- | The corners, clockwise from the top left.
frameCorners :: Frame -> [Pt]
frameCorners f =
  let hw = frW f / 2; hh = frH f / 2
  in map (fromLocal f) [Pt (-hw) (-hh), Pt hw (-hh), Pt hw hh, Pt (-hw) hh]

-- | Half the width and height of the frame's axis-aligned bounding box.
frameExtents :: Frame -> (Double, Double)
frameExtents f =
  let (c, s) = cosSin f
      ac = abs c; as = abs s
  in ((frW f * ac + frH f * as) / 2, (frW f * as + frH f * ac) / 2)

-- | Does the frame lie wholly inside a @w × h@ picture? (A convex box holds
-- the turned rectangle exactly when it holds its corners, that is its
-- bounding box.)
frameInside :: (Int, Int) -> Frame -> Bool
frameInside (iw, ih) f =
  let (ex, ey) = frameExtents f
  in frCx f - ex >= -eps && frCx f + ex <= fromIntegral iw + eps
     && frCy f - ey >= -eps && frCy f + ey <= fromIntegral ih + eps
     && frW f >= 0 && frH f >= 0

eps :: Double
eps = 1e-6

-- | The frame as it can be cut from a @w × h@ picture: shrunk about its
-- centre (proportions kept) until it fits, then 'snapFrame'd. A frame that
-- fits is unchanged (bar the snap). This is what a rotation shows: the
-- frame the user set, at the new angle, as large as the picture allows.
fitFrame :: (Int, Int) -> Frame -> Frame
fitFrame dims@(iw, ih) f0 =
  let pw = fromIntegral iw; ph = fromIntegral ih
      f = f0 { frCx = clampD 0 pw (frCx f0), frCy = clampD 0 ph (frCy f0)
             , frW = max 0 (frW f0), frH = max 0 (frH f0) }
      (ex, ey) = frameExtents f
      room a e = if e <= 0 then 1 else max 0 a / e
      s = minimum [1, room (frCx f) ex, room (pw - frCx f) ex, room (frCy f) ey, room (ph - frCy f) ey]
  in snapFrame dims f { frW = frW f * s, frH = frH f * s }

-- | Upright, the frame's edges go to whole pixels inside the picture, so a
-- 0° crop shows and cuts the same pixels. Turned, it is left alone.
snapFrame :: (Int, Int) -> Frame -> Frame
snapFrame (iw, ih) f
  | frDeci f /= 0 = f
  | otherwise =
      let x0 = clampI 0 iw (rnd (frCx f - frW f / 2))
          x1 = clampI x0 iw (rnd (frCx f + frW f / 2))
          y0 = clampI 0 ih (rnd (frCy f - frH f / 2))
          y1 = clampI y0 ih (rnd (frCy f + frH f / 2))
      in Frame (fromIntegral (x0 + x1) / 2) (fromIntegral (y0 + y1) / 2)
               (fromIntegral (x1 - x0)) (fromIntegral (y1 - y0)) 0
  where rnd v = floor (v + 0.5) :: Int   -- not 'round': ties must go one way at both edges

-- | Move the frame by @(dx, dy)@ source pixels, stopping where it would
-- leave the picture.
moveFrame :: (Int, Int) -> Double -> Double -> Frame -> Frame
moveFrame dims@(iw, ih) dx dy f =
  let (ex, ey) = frameExtents f
      cx = slide ex (fromIntegral iw) (frCx f + dx)
      cy = slide ey (fromIntegral ih) (frCy f + dy)
  in snapFrame dims f { frCx = cx, frCy = cy }
  where slide e full v
          | 2 * e >= full = full / 2
          | otherwise = clampD e (full - e) v

------------------------------------------------------------------------------
-- Handles

-- | What a press on the frame takes hold of: the whole frame, the edges a
-- drag moves (@x@: -1 the left, 1 the right, 0 neither; @y@ likewise, top
-- and bottom), so a corner is two edges, or its angle ('HTurn': the drag
-- turns it about its centre, 'turnDeci').
data Handle = HMove | HSide !Int !Int | HTurn
  deriving (Eq, Show)

-- | The handle under a source point, within @tol@ source pixels of an edge
-- (the whole edge is a handle, its corners both edges); inside the frame
-- (away from the edges) it is the frame itself; 'Nothing' outside it.
hitHandle :: Double -> Frame -> Pt -> Maybe Handle
hitHandle tol f p
  | inner = Just HMove
  | sx /= 0 || sy /= 0 = Just (HSide sx sy)
  | inside = Just HMove
  | otherwise = Nothing
  where
    Pt u v = toLocal f p
    t = max 0 tol
    hw = frW f / 2; hh = frH f / 2
    inner = abs u < hw - t && abs v < hh - t
    inside = abs u <= hw && abs v <= hh
    sx = pick u hw v hh
    sy = pick v hh u hw
    pick a half other otherHalf
      | abs other > otherHalf + t = 0
      | dHi <= t && (dHi <= dLo || dLo > t) = 1
      | dLo <= t = -1
      | otherwise = 0
      where dHi = abs (a - half); dLo = abs (a + half)

-- | The corner whose turning band holds a source point (@Just (sx, sy)@,
-- signs as in 'HSide'). The band wraps the outside of each corner's resize
-- handle: farther than @tol@ from the corner (the reach of 'hitHandle', so
-- the corner and the edges stay resize handles, and win) and no farther
-- than @reach@, each measured along the frame's own axes, so the band
-- turns with the frame. Seen from a corner it is the square from @-tol@ to
-- @reach@ outwards along both axes, less the handle's own square (@±tol@):
-- an L round the handle, not reaching along the edges (beside an edge, off
-- the frame, a press still draws a new frame). 'Nothing' inside the frame,
-- on a handle, or farther out.
hitTurn :: Double -> Double -> Frame -> Pt -> Maybe (Int, Int)
hitTurn tol reach f p
  | (a > t || b > t) && a <= r && b <= r && a >= -t && b >= -t = Just (sx, sy)
  | otherwise = Nothing
  where
    Pt u v = toLocal f p
    t = max 0 tol
    r = max t reach
    hw = max 0 (frW f / 2); hh = max 0 (frH f / 2)
    sx = if u < 0 then -1 else 1
    sy = if v < 0 then -1 else 1
    -- how far past the nearest corner, outwards along each axis
    a = abs u - hw
    b = abs v - hh

-- | The angle a turning drag sets: @d0@ (the frame's at the press) plus the
-- angle the pointer has swept about the pivot @c@ (the frame's centre at
-- the press, held for the whole drag, so the frame shrinking to fit cannot
-- make it wobble) from @from@ to @to@. Clockwise on screen is positive, as
-- for 'frDeci'; the sweep is taken the short way round, so crossing
-- atan2's ±180° seam is a small step, not a whole turn. To the nearest
-- tenth of a degree, or whole degree when @whole@ (Ctrl or Shift held),
-- and within ±'maxCropDeci'.
turnDeci :: Bool -> Pt -> Int -> Pt -> Pt -> Int
turnDeci whole (Pt cx cy) d0 (Pt fx fy) (Pt tx ty) =
  let sweep = wrapAngle (atan2 (ty - cy) (tx - cx) - atan2 (fy - cy) (fx - cx))
      tenths = fromIntegral d0 + sweep * 1800 / pi
      q | whole = 10 * nearest (tenths / 10)
        | otherwise = nearest tenths
  in clampDeci q
  where nearest x = floor (x + 0.5) :: Int

-- An angle difference (radians, within ±2π) the short way round: (-π, π].
wrapAngle :: Double -> Double
wrapAngle a
  | a > pi = a - 2 * pi
  | a <= -pi = a + 2 * pi
  | otherwise = a

-- | Drag edges of a frame (@sx@, @sy@ as in 'HSide') from where the press
-- was to the pointer now: the edges follow the pointer along the frame's
-- own axes, the opposite ones stay put, the frame keeps at least @minSz@
-- source pixels across, and an edge stops at the picture's border.
--
-- The least size is per axis, and never more than the frame already is
-- that way: a frame narrower than @minSz@ (a picture thinner than that, or
-- a small frame set while zoomed in and dragged zoomed out) keeps its size
-- rather than jumping to @minSz@, which could put it past the picture's
-- border and leave nothing the drag may do. So a drag that has not moved
-- builds exactly the frame it started from.
resizeFrame :: (Int, Int) -> Double -> Int -> Int -> Frame -> Pt -> Pt -> Frame
resizeFrame dims minSz sx sy f0 from to
  | not (frameInside dims (build 0 0)) = f0
  | otherwise = snapFrame dims (uncurry build (fitDelta dims build))
  where
    Pt fu fv = toLocal f0 from
    Pt tu tv = toLocal f0 to
    du = tu - fu; dv = tv - fv
    hw = frW f0 / 2; hh = frH f0 / 2
    m = max 0 minSz
    mu = min m (max 0 (frW f0)); mv = min m (max 0 (frH f0))
    build ku kv =
      let (l, r) = edges mu sx (-hw) hw (ku * du)
          (t, b) = edges mv sy (-hh) hh (kv * dv)
          Pt cx cy = fromLocal f0 (Pt ((l + r) / 2) ((t + b) / 2))
      in f0 { frCx = cx, frCy = cy, frW = r - l, frH = b - t }
    edges least s lo hi d = case s of
      1    -> (lo, max (lo + least) (hi + d))
      (-1) -> (min (hi - least) (lo + d), hi)
      _    -> (lo, hi)

-- | Draw a new frame from an anchor (clamped into the picture) to the
-- pointer, at the given angle: the two points are opposite corners along
-- the turned axes. It stops at the picture's border.
newFrame :: (Int, Int) -> Int -> Pt -> Pt -> Frame
newFrame dims@(iw, ih) deci (Pt ax ay) p =
  snapFrame dims (uncurry build (fitDelta dims build))
  where
    a = Pt (clampD 0 (fromIntegral iw) ax) (clampD 0 (fromIntegral ih) ay)
    f0 = let Pt x y = a in Frame x y 0 0 (clampDeci deci)
    Pt du dv = toLocal f0 p
    build ku kv =
      let u = ku * du; v = kv * dv
          Pt cx cy = fromLocal f0 (Pt (u / 2) (v / 2))
      in f0 { frCx = cx, frCy = cy, frW = abs u, frH = abs v }

-- The largest fractions (ku, kv) of a drag that keep the frame built from
-- them inside the picture, given that (0, 0) does: one axis, then the
-- other, then the first again with the second settled. Every builder here
-- moves an edge monotonically with its fraction, so each search is a
-- bisection.
fitDelta :: (Int, Int) -> (Double -> Double -> Frame) -> (Double, Double)
fitDelta dims build =
  let ok ku kv = frameInside dims (build ku kv)
      ku1 = largest (\k -> ok k 0)
      kv1 = largest (\k -> ok ku1 k)
      ku2 = largest (\k -> ok k kv1)
  in (max ku1 ku2, kv1)
  where
    largest p
      | p 1 = 1
      | otherwise = go (0 :: Int) 0 1
      where go n lo hi
              | n >= 40 = lo
              | p mid = go (n + 1) mid hi
              | otherwise = go (n + 1) lo mid
              where mid = (lo + hi) / 2

------------------------------------------------------------------------------
-- Cutting it out

-- | The size of the picture a frame cuts, in source pixels (at least one
-- each way; a turned frame's fraction of a pixel is left off, so the cut
-- stays inside it).
cropOutSize :: Frame -> (Int, Int)
cropOutSize f = (max 1 (floor (frW f + eps)), max 1 (floor (frH f + eps)))

-- | @rotateCrop src (cx, cy) (hw, hh) (ow, oh) deci@: the @ow × oh@ upright
-- picture whose pixel @(i, j)@ is @src@ sampled at the frame point
-- @(i + 0.5 - hw, j + 0.5 - hh)@ from its centre @(cx, cy)@ along its axes,
-- turned @deci@ tenths of a degree clockwise. Everything is in @src@'s own
-- pixels (pixel @(x, y)@ covers @[x, x+1) × [y, y+1)@). Bilinear over
-- premultiplied alpha, coordinates clamped to the picture; an exact copy
-- when upright with whole-pixel edges inside the picture.
--
-- Total, since the pixel loops read with 'unsafeAt': a 'Left' unless the
-- source's pixels are exactly @sw × sh × 4@ bytes indexed from 0, the
-- geometry is finite, and the output is at most 'maxPixels' (checked one
-- side at a time first, so the product cannot overflow).
rotateCrop :: Image -> (Double, Double) -> (Double, Double) -> (Int, Int) -> Int -> Either String Image
rotateCrop img@(Image sw sh _ src) c h o@(ow0, oh0) deci
  | sw <= 0 || sh <= 0 || sw > maxPixels || sh > maxPixels
    || bounds src /= (0, sw * sh * 4 - 1) =
      Left "the picture's pixels are not the expected size"
  | any (\v -> isNaN v || isInfinite v) [fst c, snd c, fst h, snd h] =
      Left "the crop frame is not a place on the picture"
  | ow > maxPixels || oh > maxPixels || ow * oh > maxPixels =
      Left "the cropped picture would be too large"
  | otherwise = Right (rotateCropUnchecked img c h o deci)
  where ow = max 1 ow0; oh = max 1 oh0

rotateCropUnchecked :: Image -> (Double, Double) -> (Double, Double) -> (Int, Int) -> Int -> Image
rotateCropUnchecked (Image sw sh fmt src) (cx, cy) (hw, hh) (ow0, oh0) deci = runST $ do
  let ow = max 1 ow0; oh = max 1 oh0
  dst <- newArray (0, ow * oh * 4 - 1) 0 :: ST s (STUArray s Int Word8)
  let x0d = cx - hw; y0d = cy - hh
      x0 = round x0d :: Int; y0 = round y0d :: Int
      exact = deci == 0 && abs (x0d - fromIntegral x0) < 1e-9 && abs (y0d - fromIntegral y0) < 1e-9
              && x0 >= 0 && y0 >= 0 && x0 + ow <= sw && y0 + oh <= sh
      t = deciRad deci
      c = if deci == 0 then 1 else cos t
      s = if deci == 0 then 0 else sin t
      copyRows a b = loopI a b $ \j -> do
        let so = ((y0 + j) * sw + x0) * 4
            d = j * ow * 4
        loopI 0 (ow * 4) $ \k -> unsafeWrite dst (d + k) (unsafeAt src (so + k))
      sampleRows a b = loopI a b $ \j -> do
        let v = fromIntegral j + 0.5 - hh
            -- the frame point (u, v) for u at the row's first pixel; each
            -- step right adds (c, s)
            u0 = 0.5 - hw
            sx0 = cx + u0 * c - v * s - 0.5
            sy0 = cy + u0 * s + v * c - 0.5
            go !i !fx !fy
              | i >= ow = pure ()
              | otherwise = do
                  writePx dst ((j * ow + i) * 4) (bilinear sw sh src fx fy)
                  go (i + 1) (fx + c) (fy + s)
        go 0 sx0 sy0
      fill = if exact then copyRows else sampleRows
  if sw <= 0 || sh <= 0
    then pure ()
    else parRowsST oh (ow * oh) fill
  Image ow oh fmt <$> unsafeFreeze dst

-- One output pixel, premultiplied bilinear at pixel-index coordinates
-- (fx, fy) (pixel centres at whole numbers), clamped to the picture.
data Px = Px !Word8 !Word8 !Word8 !Word8

bilinear :: Int -> Int -> UArray Int Word8 -> Double -> Double -> Px
bilinear sw sh src fx fy =
  let xf = floor fx :: Int; yf = floor fy :: Int
      ax = fx - fromIntegral xf; ay = fy - fromIntegral yf
      xa = clampI 0 (sw - 1) xf; xb = clampI 0 (sw - 1) (xf + 1)
      ya = clampI 0 (sh - 1) yf; yb = clampI 0 (sh - 1) (yf + 1)
      w00 = (1 - ax) * (1 - ay); w10 = ax * (1 - ay)
      w01 = (1 - ax) * ay;       w11 = ax * ay
      tap x y = (y * sw + x) * 4
      i00 = tap xa ya; i10 = tap xb ya; i01 = tap xa yb; i11 = tap xb yb
      ch o i = fromIntegral (unsafeAt src (i + o)) :: Double
      a00 = ch 3 i00; a10 = ch 3 i10; a01 = ch 3 i01; a11 = ch 3 i11
      wa00 = w00 * a00; wa10 = w10 * a10; wa01 = w01 * a01; wa11 = w11 * a11
      outA = wa00 + wa10 + wa01 + wa11
      col o
        | outA <= 0 = 0
        | otherwise = toW8 ((wa00 * ch o i00 + wa10 * ch o i10 + wa01 * ch o i01 + wa11 * ch o i11) / outA)
  in Px (col 0) (col 1) (col 2) (toW8 outA)
{-# INLINE bilinear #-}

writePx :: STUArray s Int Word8 -> Int -> Px -> ST s ()
writePx dst d (Px r g b a) = do
  unsafeWrite dst d r
  unsafeWrite dst (d + 1) g
  unsafeWrite dst (d + 2) b
  unsafeWrite dst (d + 3) a
{-# INLINE writePx #-}

toW8 :: Double -> Word8
toW8 v
  | v <= 0 = 0
  | v >= 255 = 255
  | otherwise = fromIntegral (floor (v + 0.5) :: Int)
{-# INLINE toW8 #-}

-- Rows [0, h) in bands, one per worker (at most four), when the picture is
-- big enough to be worth it; sequential otherwise.
parRowsST :: Int -> Int -> (Int -> Int -> ST s ()) -> ST s ()
parRowsST h area f = do
  n <- unsafeIOToST parWorkers
  let nb = if area < 262144 then 1 else max 1 (min (min 4 n) (h `div` 32))
      band k = (k * h `div` nb, (k + 1) * h `div` nb)
  if nb <= 1 then f 0 h else unsafeIOToST $
    parOrdered nb nb nb (\k -> let (a, b) = band k in unsafeSTToIO (f a b)) (\_ _ -> pure True)

loopI :: Int -> Int -> (Int -> ST s ()) -> ST s ()
loopI lo hi f = go lo
  where go !i | i >= hi = pure ()
              | otherwise = f i >> go (i + 1)
{-# INLINE loopI #-}

clampI :: Int -> Int -> Int -> Int
clampI lo hi v = max lo (min hi v)
{-# INLINE clampI #-}

clampD :: Double -> Double -> Double -> Double
clampD lo hi v = max lo (min hi v)
{-# INLINE clampD #-}
