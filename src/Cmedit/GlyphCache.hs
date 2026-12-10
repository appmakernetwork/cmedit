{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns #-}
-- | Shared bounded single-ppem glyph coverage mask cache and direct-RGBA
-- blitting primitives.
--
-- Used by "Cmedit.FineFont" (4 quarter-pixel phases per glyph for proportional
-- labels and graphical menus), "Cmedit.TextStrip" (1 integer-snapped phase per
-- glyph per style face, with optional synthetic oblique, for monospace
-- graphical text strips), and "Cmedit.ChromeGfx" (rounded pills, circles,
-- scrollbars, and mini vector icons, plan 0049).
--
-- Design invariants:
--
-- * __Bounded, evictable, single-ppem.__ No top-level CAF tables are retained
--   across sizes; each cache holds only its active pixel size's hinter state
--   and the glyphs actually drawn, dropping intermediate 'Path' lists
--   immediately after rasterisation.
-- * __Shared 'RasterCore.Env' per miss batch.__ All unseen glyphs in a call
--   are rasterised through one 'ST' environment, matching "Cmedit.Raster"'s
--   coverage semantics (non-zero fill, baseline snapped to whole pixels).
module Cmedit.GlyphCache
  ( GlyphMask(..)
  , GlyphPhases(..)
  , emptyMask
  , maxMaskPixels
  , fitsPixelCap
  , snapQuarterPx
  , pickPhase
  , rasterGlyphMaskST
    -- * Bounded single-phase cache (monospace text faces)
  , SingleMaskCache(..)
  , maxSingleCacheGlyphs
  , singleCacheSize
  , singleCacheFor
  , singleCacheForOblique
  , populateSingleMissing
    -- * Direct RGBA buffer primitives
  , fillRGBA
  , fillRectRGBA
  , drawRoundedRectRGBA
  , drawFilledCircleRGBA
  , blitRgbaClipped
  , blitOpaqueSubRgba
  , blendSolidPx
  , blitGlyphMaskClipped
  , blitMaskOpaque
  , blendRGB
  ) where

import Control.Monad (when)
import Control.Monad.ST (ST, runST)
import Data.Array.Base (unsafeAt, unsafeFreeze)
import Data.Array.ST (STUArray, newArray)
import Data.Array.Unboxed (UArray)
import qualified Data.Array.Unboxed as UA
import qualified Data.ByteString as BS
import qualified Data.ByteString.Unsafe as BU
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (foldl')
import Data.Maybe (fromMaybe)
import Data.Word (Word8)
import Foreign.Marshal.Utils (copyBytes, fillBytes)
import Foreign.Ptr (Ptr, castPtr, plusPtr)
import Foreign.Storable (peekByteOff, pokeByteOff)

import Cmedit.Font (Font, fontUnitsPerEm, glyphHinter, glyphPath)
import Cmedit.Geom (Affine(..), Path, Rect(..), pathBounds, transformPath)
import Cmedit.Raster (defaultBudget)
import Cmedit.RasterCore (Env, IBox(..), Sink(SkMask), beginFill, flattenFill, newEnv, rasterFill, rdA, rectToIBox, wrA)
import Cmedit.Scene (FillRule(NonZero))

-- | A rasterised glyph's tight 8-bit coverage mask (0..255) with its baseline
-- snapped to whole pixels: @(x, y, w, h, coverage)@.
data GlyphMask = GlyphMask !Int !Int !Int !Int !(UArray Int Word8)

-- | The four quarter-pixel horizontal phases (@0.00, 0.25, 0.50, 0.75@) of
-- one hinted glyph at the active @ppem@.
data GlyphPhases = GlyphPhases !GlyphMask !GlyphMask !GlyphMask !GlyphMask

emptyMask :: GlyphMask
emptyMask = GlyphMask 0 0 0 0 (UA.listArray (0, -1) [])

-- | Maximum pixels in a single cached glyph mask (same ceiling as Raster,
-- widened slightly for zoomed / 2-cell wide glyphs).
maxMaskPixels :: Int
maxMaskPixels = 128 * 128

-- | Overflow-safe check that @w > 0 && h > 0 && w * h <= cap@ without ever
-- computing @w * h@ when it would wrap 'Int'.
fitsPixelCap :: Int -> Int -> Int -> Bool
fitsPixelCap cap w h = w > 0 && h > 0 && w <= cap && h <= cap `div` w

-- | Snap a horizontal pen coordinate to @(integerPx, phaseIdx)@ with 4
-- quarter-pixel phases (@0..3@ -> 0.00, 0.25, 0.50, 0.75), matching
-- "Cmedit.Raster"'s glyph cache quantisation.
snapQuarterPx :: Double -> (Int, Int)
snapQuarterPx !e =
  let !ix0 = floor e :: Int
      !px0 = round ((e - fromIntegral ix0) * 4) :: Int
  in if px0 >= 4 then (ix0 + 1, 0) else (ix0, px0)
{-# INLINE snapQuarterPx #-}

-- | Pick one of the four phases from a 'GlyphPhases'.
pickPhase :: GlyphPhases -> Int -> GlyphMask
pickPhase (GlyphPhases m0 m1 m2 m3) !p = case p of
  0 -> m0
  1 -> m1
  2 -> m2
  _ -> m3
{-# INLINE pickPhase #-}

-- | Rasterise a path under @dev@ (non-zero fill) to a tight 8-bit coverage
-- mask, reusing the caller's 'Env' so a batch of cache misses allocates one
-- 'Env'.
rasterGlyphMaskST :: Env s -> Affine -> Path -> ST s GlyphMask
rasterGlyphMaskST env dev path
  | null path = pure emptyMask
  | otherwise = case pathBounds (transformPath dev path) of
      Nothing -> pure emptyMask
      Just r@(Rect x0 y0 x1 y1)
        | not (all ok [x0, y0, x1, y1]) -> pure emptyMask
        | otherwise ->
            let IBox gx gy gx1 gy1 = rectToIBox r
                !gw = gx1 - gx
                !gh = gy1 - gy
            in if not (fitsPixelCap maxMaskPixels gw gh)
                 then pure emptyMask
                 else do
                   let !n = gw * gh
                   fmask <- newArray (0, n - 1) 0 :: ST s (STUArray s Int Float)
                   beginFill env
                   fine <- flattenFill env dev (fromIntegral gx) (fromIntegral gy) gw gh path
                   if not fine
                     then pure emptyMask
                     else do
                       rasterFill env gx gy gw gh NonZero Nothing (SkMask gx gy gw fmask)
                       bmask <- newArray (0, n - 1) 0 :: ST s (STUArray s Int Word8)
                       let conv !i
                             | i >= n = pure ()
                             | otherwise = do
                                 !v <- rdA fmask i
                                 let !b | v <= 0    = 0 :: Word8
                                        | v >= 1    = 255
                                        | otherwise = fromIntegral (truncate (v * 255 + 0.5) :: Int)
                                 wrA bmask i b
                                 conv (i + 1)
                       conv 0
                       frozen <- unsafeFreeze bmask
                       pure (GlyphMask gx gy gw gh frozen)
  where
    ok v = not (isNaN v || isInfinite v) && abs v < 1e6

------------------------------------------------------------------------------
-- Bounded single-phase glyph-mask cache (integer-snapped monospace faces)

-- | Maximum distinct glyphs retained in one 'SingleMaskCache' (~45 KiB worst
-- case at HiDPI; 95 ASCII glyphs occupy ~17 KiB).
maxSingleCacheGlyphs :: Int
maxSingleCacheGlyphs = 256

-- | Bounded single-ppem, single-phase (phase 0) glyph-mask cache for a
-- specific 'Font' face identified by 'smcFaceKey'. When 'smcOblique' is
-- 'True', glyphs are sheared 12° right for anti-aliased synthetic italics.
data SingleMaskCache = SingleMaskCache
  { smcFaceKey :: !Int
  , smcPpem    :: !Int
  , smcOblique :: !Bool
  , smcScale   :: !Double
  , smcHinter  :: !(Maybe (Int -> Maybe Path))
  , smcMasks   :: !(IM.IntMap GlyphMask)
  }

-- | Number of distinct glyphs currently cached.
singleCacheSize :: SingleMaskCache -> Int
singleCacheSize = IM.size . smcMasks

-- | Obtain or rebuild an upright 'SingleMaskCache' for @(faceKey, ppem)@,
-- dropping any previous size or face immediately.
singleCacheFor :: Int -> Font -> Int -> Maybe SingleMaskCache -> SingleMaskCache
singleCacheFor !fk f !ppem = singleCacheForOblique fk f ppem False

-- | Like 'singleCacheFor', with explicit synthetic oblique flag.
singleCacheForOblique :: Int -> Font -> Int -> Bool -> Maybe SingleMaskCache -> SingleMaskCache
singleCacheForOblique !fk _ !ppem !obliq (Just sc)
  | smcFaceKey sc == fk && smcPpem sc == ppem && smcOblique sc == obliq = sc
singleCacheForOblique !fk f !ppem !obliq _ =
  let !s = fromIntegral ppem / fontUnitsPerEm f
      !mh = glyphHinter f s s
  in SingleMaskCache fk ppem obliq s mh IM.empty

-- | Hint and rasterise every missing GID in @missing@ at phase 0 using a
-- single shared 'Env', discarding intermediate paths immediately.
populateSingleMissing :: Font -> SingleMaskCache -> IS.IntSet -> SingleMaskCache
populateSingleMissing f sc missing
  | IS.null missing = sc
  | otherwise =
      let !s = smcScale sc
          !shear = if smcOblique sc then 0.21 * s else 0
          !dev = Affine s 0 shear (-s) 0 0
          mHint = smcHinter sc
          !newEntries = runST $ do
            env <- newEnv defaultBudget
            let go [] acc = pure acc
                go (gid : rest) acc = do
                  let path = case mHint of
                        Just h  -> fromMaybe (glyphPath f gid) (h gid)
                        Nothing -> glyphPath f gid
                  !m <- rasterGlyphMaskST env dev path
                  go rest ((gid, m) : acc)
            go (IS.toList missing) []
          !nNew = IS.size missing
          base = if IM.size (smcMasks sc) + nNew > maxSingleCacheGlyphs
                   then IM.empty
                   else smcMasks sc
          !masks' = foldl' (\m (gid, gm) -> IM.insert gid gm m) base newEntries
      in sc { smcMasks = masks' }

------------------------------------------------------------------------------
-- Direct RGBA compositing primitives

-- | Fill an RGBA buffer with an opaque solid colour (or zero if transparent).
-- Uses doubling 'copyBytes' (@memcpy@) after seeding the first row for speed.
fillRGBA :: Ptr Word8 -> Int -> Int -> Maybe (Word8, Word8, Word8) -> IO ()
fillRGBA dst !w !h Nothing = fillBytes dst 0 (w * h * 4)
fillRGBA dst !w !h (Just (!r, !g, !b))
  | w <= 0 || h <= 0 = pure ()
  | otherwise = do
      let !totalBytes = w * h * 4
          !seedBytes  = min totalBytes (max 64 (w * 4))
          seed !o
            | o >= seedBytes = pure ()
            | otherwise = do
                pokeByteOff dst o       r
                pokeByteOff dst (o + 1) g
                pokeByteOff dst (o + 2) b
                pokeByteOff dst (o + 3) (255 :: Word8)
                seed (o + 4)
          dup !filled
            | filled >= totalBytes = pure ()
            | otherwise = do
                let !chunk = min filled (totalBytes - filled)
                copyBytes (dst `plusPtr` filled) dst chunk
                dup (filled + chunk)
      seed 0
      dup seedBytes

-- | Fill a clipped opaque solid rectangle @(rx, ry, rw, rh)@ inside a
-- @w × h@ RGBA buffer, seeding row @y0@ and duplicating via 'copyBytes'.
fillRectRGBA :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> Int -> (Word8, Word8, Word8) -> IO ()
fillRectRGBA dst !w !h !rx !ry !rw !rh (!r, !g, !b) =
  let !x0 = max 0 rx
      !y0 = max 0 ry
      !x1 = min w (rx + rw)
      !y1 = min h (ry + rh)
      !spanBytes = (x1 - x0) * 4
      !rowStride = w * 4
      !firstRow  = dst `plusPtr` ((y0 * w + x0) * 4)
      seedRow !o
        | o >= spanBytes = pure ()
        | otherwise = do
            pokeByteOff firstRow o       r
            pokeByteOff firstRow (o + 1) g
            pokeByteOff firstRow (o + 2) b
            pokeByteOff firstRow (o + 3) (255 :: Word8)
            seedRow (o + 4)
      copyRows !y
        | y >= y1 = pure ()
        | otherwise = do
            copyBytes (dst `plusPtr` (y * rowStride + x0 * 4)) firstRow spanBytes
            copyRows (y + 1)
  in if x0 < x1 && y0 < y1
       then seedRow 0 >> copyRows (y0 + 1)
       else pure ()

-- | Draw an anti-aliased solid rounded rectangle @(rx, ry, rw, rh)@ with
-- corner radius @rad@ (clamped to half the shorter side) and opacity
-- @alpha8@ (0..255) onto a @w × h@ RGBA buffer.
drawRoundedRectRGBA
  :: Ptr Word8 -> Int -> Int
  -> Int -> Int -> Int -> Int -> Int
  -> (Word8, Word8, Word8) -> Word8 -> IO ()
drawRoundedRectRGBA dst !w !h !rx !ry !rw !rh !rad0 (!r8, !g8, !b8) !alpha8
  | rw <= 0 || rh <= 0 || alpha8 == 0 = pure ()
  | otherwise = do
      let !rad = max 0 (min rad0 (min (rw `div` 2) (rh `div` 2)))
          !x0  = max 0 rx
          !y0  = max 0 ry
          !x1  = min w (rx + rw)
          !y1  = min h (ry + rh)
          !sr  = fromIntegral r8 :: Int
          !sg  = fromIntegral g8 :: Int
          !sb  = fromIntegral b8 :: Int
          !sa0 = fromIntegral alpha8 :: Int
          !rf  = fromIntegral rad :: Double
          !ix0 = fromIntegral rx + rf
          !iy0 = fromIntegral ry + rf
          !ix1 = fromIntegral (rx + rw) - rf
          !iy1 = fromIntegral (ry + rh) - rf
          rowLoop !y
            | y >= y1 = pure ()
            | otherwise = do
                let !py = fromIntegral y + 0.5 :: Double
                    !dy | py < iy0  = iy0 - py
                        | py > iy1  = py - iy1
                        | otherwise = 0
                    !dy2 = dy * dy
                    !rowOff = y * w
                    colLoop !x
                      | x >= x1 = pure ()
                      | otherwise = do
                          let !px = fromIntegral x + 0.5 :: Double
                              !dx | px < ix0  = ix0 - px
                                  | px > ix1  = px - ix1
                                  | otherwise = 0
                              !cov
                                | rad <= 0 || (dx == 0 && dy == 0) = sa0
                                | otherwise =
                                    let !dist = sqrt (dx * dx + dy2) - rf
                                        !t = max 0 (min 1 (0.5 - dist))
                                    in round (t * fromIntegral sa0) :: Int
                          when (cov > 0) $ blendSolidPx dst ((rowOff + x) * 4) sr sg sb cov
                          colLoop (x + 1)
                colLoop x0
                rowLoop (y + 1)
      when (x0 < x1 && y0 < y1) $ rowLoop y0

-- | Draw an anti-aliased filled circle centred at @(cx, cy)@ with radius
-- @rad@ onto a @w × h@ RGBA buffer.
drawFilledCircleRGBA
  :: Ptr Word8 -> Int -> Int
  -> Double -> Double -> Double
  -> (Word8, Word8, Word8) -> IO ()
drawFilledCircleRGBA dst !w !h !cx !cy !rad (!r8, !g8, !b8)
  | rad <= 0 = pure ()
  | otherwise = do
      let !x0 = max 0 (floor (cx - rad - 1))
          !y0 = max 0 (floor (cy - rad - 1))
          !x1 = min w (ceiling (cx + rad + 1))
          !y1 = min h (ceiling (cy + rad + 1))
          !sr = fromIntegral r8 :: Int
          !sg = fromIntegral g8 :: Int
          !sb = fromIntegral b8 :: Int
          rowLoop !y
            | y >= y1 = pure ()
            | otherwise = do
                let !dy = (fromIntegral y + 0.5) - cy
                    !dy2 = dy * dy
                    !rowOff = y * w
                    colLoop !x
                      | x >= x1 = pure ()
                      | otherwise = do
                          let !dx = (fromIntegral x + 0.5) - cx
                              !d  = sqrt (dx * dx + dy2) - rad
                              !t  = max 0 (min 1 (0.5 - d))
                              !cov = round (t * 255) :: Int
                          when (cov > 0) $ blendSolidPx dst ((rowOff + x) * 4) sr sg sb cov
                          colLoop (x + 1)
                colLoop x0
                rowLoop (y + 1)
      when (x0 < x1 && y0 < y1) $ rowLoop y0

-- | Alpha-composite a straight-alpha RGBA image @(sw × sh)@ onto @dst@
-- (@w × h@ RGBA) at @(dx, dy)@.
blitRgbaClipped :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> Int -> BS.ByteString -> IO ()
blitRgbaClipped dst !w !h !dx !dy !sw !sh !src
  | sw <= 0 || sh <= 0 || BS.length src < sw * sh * 4 = pure ()
  | otherwise = do
      let !x0 = max 0 dx
          !y0 = max 0 dy
          !x1 = min w (dx + sw)
          !y1 = min h (dy + sh)
          rowLoop !y
            | y >= y1 = pure ()
            | otherwise = do
                let !sy = y - dy
                    !dstRow = y * w
                    !srcRow = sy * sw
                    colLoop !x
                      | x >= x1 = pure ()
                      | otherwise = do
                          let !sOff = (srcRow + (x - dx)) * 4
                              !sa   = fromIntegral (BU.unsafeIndex src (sOff + 3)) :: Int
                          when (sa > 0) $ do
                            let !sr = fromIntegral (BU.unsafeIndex src sOff)       :: Int
                                !sg = fromIntegral (BU.unsafeIndex src (sOff + 1)) :: Int
                                !sb = fromIntegral (BU.unsafeIndex src (sOff + 2)) :: Int
                            blendSolidPx dst ((dstRow + x) * 4) sr sg sb sa
                          colLoop (x + 1)
                colLoop x0
                rowLoop (y + 1)
      when (x0 < x1 && y0 < y1) $ rowLoop y0

-- | Fast opaque sub-rectangle blit via C @memcpy@ ('copyBytes'): copies
-- @(srcX, srcY, blitW, blitH)@ from an opaque RGBA image of width @srcW@ into
-- @dst@ (@dstW × dstH@ RGBA) at @(dstX, dstY)@, clipping safely to both
-- source and destination bounds.
blitOpaqueSubRgba
  :: Ptr Word8 -> Int -> Int   -- ^ @dst@, @dstW@, @dstH@
  -> Int -> Int                -- ^ @dstX@, @dstY@
  -> Int -> Int                -- ^ @srcX@, @srcY@
  -> Int -> Int                -- ^ @blitW@, @blitH@
  -> Int -> BS.ByteString      -- ^ @srcW@, @src@
  -> IO ()
blitOpaqueSubRgba dst !dstW !dstH !dstX !dstY !srcX !srcY !blitW !blitH !srcW !src
  | blitW <= 0 || blitH <= 0 || srcW <= 0 || dstW <= 0 || dstH <= 0 = pure ()
  | otherwise = do
      let !srcH = BS.length src `quot` (srcW * 4)
          -- Clip left/top against destination and source origins.
          !clipL = max 0 (max (-dstX) (-srcX))
          !clipT = max 0 (max (-dstY) (-srcY))
          !dx0   = dstX + clipL
          !dy0   = dstY + clipT
          !sx0   = srcX + clipL
          !sy0   = srcY + clipT
          !cw    = min (blitW - clipL) (min (dstW - dx0) (srcW - sx0))
          !ch    = min (blitH - clipT) (min (dstH - dy0) (srcH - sy0))
      when (cw > 0 && ch > 0) $
        BU.unsafeUseAsCString src $ \csrc -> do
          let !sPtr = castPtr csrc :: Ptr Word8
              !dstStride = dstW * 4
              !srcStride = srcW * 4
              !rowBytes  = cw * 4
          if dx0 == 0 && sx0 == 0 && cw == dstW && cw == srcW
            then copyBytes (dst `plusPtr` (dy0 * dstStride))
                           (sPtr `plusPtr` (sy0 * srcStride))
                           (ch * rowBytes)
            else
              let go !r
                    | r >= ch = pure ()
                    | otherwise = do
                        copyBytes (dst  `plusPtr` ((dy0 + r) * dstStride + dx0 * 4))
                                  (sPtr `plusPtr` ((sy0 + r) * srcStride + sx0 * 4))
                                  rowBytes
                        go (r + 1)
              in go 0

-- | Composite one 8-bit coverage value of solid @(sr, sg, sb)@ onto pixel
-- byte offset @off@ of a straight-alpha RGBA buffer.
blendSolidPx :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> IO ()
blendSolidPx dst !off !sr !sg !sb !sa
  | sa <= 0 = pure ()
  | sa >= 255 = do
      pokeByteOff dst off       (fromIntegral sr :: Word8)
      pokeByteOff dst (off + 1) (fromIntegral sg :: Word8)
      pokeByteOff dst (off + 2) (fromIntegral sb :: Word8)
      pokeByteOff dst (off + 3) (255 :: Word8)
  | otherwise = do
      da8 <- peekByteOff dst (off + 3) :: IO Word8
      let !da = fromIntegral da8 :: Int
      if da == 0
        then do
          pokeByteOff dst off       (fromIntegral sr :: Word8)
          pokeByteOff dst (off + 1) (fromIntegral sg :: Word8)
          pokeByteOff dst (off + 2) (fromIntegral sb :: Word8)
          pokeByteOff dst (off + 3) (fromIntegral sa :: Word8)
        else if da == 255
          then do
            dr8 <- peekByteOff dst off       :: IO Word8
            dg8 <- peekByteOff dst (off + 1) :: IO Word8
            db8 <- peekByteOff dst (off + 2) :: IO Word8
            let !ia = 255 - sa
                !r' = (sr * sa + fromIntegral dr8 * ia + 127) `quot` 255
                !g' = (sg * sa + fromIntegral dg8 * ia + 127) `quot` 255
                !b' = (sb * sa + fromIntegral db8 * ia + 127) `quot` 255
            pokeByteOff dst off       (fromIntegral r' :: Word8)
            pokeByteOff dst (off + 1) (fromIntegral g' :: Word8)
            pokeByteOff dst (off + 2) (fromIntegral b' :: Word8)
          else do
            dr8 <- peekByteOff dst off       :: IO Word8
            dg8 <- peekByteOff dst (off + 1) :: IO Word8
            db8 <- peekByteOff dst (off + 2) :: IO Word8
            let !dr = fromIntegral dr8 :: Int
                !dg = fromIntegral dg8 :: Int
                !db = fromIntegral db8 :: Int
                !ia = 255 - sa
            if dr == sr && dg == sg && db == sb
              then do
                let !outA = sa + ((da * ia + 127) `quot` 255)
                pokeByteOff dst (off + 3) (fromIntegral outA :: Word8)
              else do
                let !dScale = da * ia
                    !outA255 = sa * 255 + dScale
                    !outA = (outA255 + 127) `quot` 255
                    !half = outA255 `quot` 2
                    !r' = (sr * sa * 255 + dr * dScale + half) `quot` outA255
                    !g' = (sg * sa * 255 + dg * dScale + half) `quot` outA255
                    !b' = (sb * sa * 255 + db * dScale + half) `quot` outA255
                pokeByteOff dst off       (fromIntegral r' :: Word8)
                pokeByteOff dst (off + 1) (fromIntegral g' :: Word8)
                pokeByteOff dst (off + 2) (fromIntegral b' :: Word8)
                pokeByteOff dst (off + 3) (fromIntegral outA :: Word8)
{-# INLINE blendSolidPx #-}

-- | Blit a cached 'GlyphMask' onto @dst@ (@w × h@ RGBA), clipped to
-- @[cx0, cx1) × [cy0, cy1)@, at integer origin @(ix, iy)@ in solid RGB.
blitGlyphMaskClipped :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> Int
                     -> GlyphMask -> Int -> Int -> (Word8, Word8, Word8) -> IO ()
blitGlyphMaskClipped dst !w !h !cx0 !cy0 !cx1 !cy1 (GlyphMask !gx !gy !gw !gh cov) !ix !iy (!r8, !g8, !b8)
  | gw <= 0 || gh <= 0 = pure ()
  | otherwise = do
      let !dx0 = ix + gx
          !dy0 = iy + gy
          !x0  = max (max 0 cx0) dx0
          !x1  = min (min w cx1) (dx0 + gw)
          !y0  = max (max 0 cy0) dy0
          !y1  = min (min h cy1) (dy0 + gh)
          !sr  = fromIntegral r8 :: Int
          !sg  = fromIntegral g8 :: Int
          !sb  = fromIntegral b8 :: Int
          rows !y
            | y >= y1 = pure ()
            | otherwise = do
                let !srcRow = (y - dy0) * gw - dx0
                    !dstRow = y * w
                    cols !x
                      | x >= x1 = pure ()
                      | otherwise = do
                          let !sa = fromIntegral (unsafeAt cov (srcRow + x)) :: Int
                          when (sa > 0) $ blendSolidPx dst ((dstRow + x) * 4) sr sg sb sa
                          cols (x + 1)
                cols x0
                rows (y + 1)
      when (x0 < x1 && y0 < y1) $ rows y0

-- | Faster variant of 'blitGlyphMaskClipped' when the destination RGBA buffer
-- is known to be everywhere opaque (@da == 255@): skips reading and updating
-- alpha.
blitMaskOpaque :: Ptr Word8 -> Int -> Int -> Int -> Int -> (Word8, Word8, Word8) -> GlyphMask -> IO ()
blitMaskOpaque dst !w !h !penX !penY (!r8, !g8, !b8) (GlyphMask gx gy gw gh cov)
  | gw <= 0 || gh <= 0 = pure ()
  | otherwise =
      let !dx0 = penX + gx
          !dy0 = penY + gy
          !cx0 = max 0 (-dx0)
          !cy0 = max 0 (-dy0)
          !cx1 = min gw (w - dx0)
          !cy1 = min gh (h - dy0)
          !sr  = fromIntegral r8 :: Int
          !sg  = fromIntegral g8 :: Int
          !sb  = fromIntegral b8 :: Int
          rowLoop !my
            | my >= cy1 = pure ()
            | otherwise = do
                let !dstRow = (dy0 + my) * w + dx0
                    !srcRow = my * gw
                    colLoop !mx
                      | mx >= cx1 = pure ()
                      | otherwise = do
                          let !sa = fromIntegral (unsafeAt cov (srcRow + mx)) :: Int
                          if sa == 0
                            then colLoop (mx + 1)
                            else do
                              let !off = (dstRow + mx) * 4
                              if sa >= 255
                                then do
                                  pokeByteOff dst off       r8
                                  pokeByteOff dst (off + 1) g8
                                  pokeByteOff dst (off + 2) b8
                                else do
                                  dr8 <- peekByteOff dst off       :: IO Word8
                                  dg8 <- peekByteOff dst (off + 1) :: IO Word8
                                  db8 <- peekByteOff dst (off + 2) :: IO Word8
                                  let !ia = 255 - sa
                                      !r' = (sr * sa + fromIntegral dr8 * ia + 127) `quot` 255
                                      !g' = (sg * sa + fromIntegral dg8 * ia + 127) `quot` 255
                                      !b' = (sb * sa + fromIntegral db8 * ia + 127) `quot` 255
                                  pokeByteOff dst off       (fromIntegral r' :: Word8)
                                  pokeByteOff dst (off + 1) (fromIntegral g' :: Word8)
                                  pokeByteOff dst (off + 2) (fromIntegral b' :: Word8)
                              colLoop (mx + 1)
                colLoop cx0
                rowLoop (my + 1)
      in if cx0 < cx1 && cy0 < cy1 then rowLoop cy0 else pure ()

-- | Linearly blend @a@ toward @b@ by @num / den@ (rounded).
blendRGB :: (Word8, Word8, Word8) -> (Word8, Word8, Word8) -> Int -> Int -> (Word8, Word8, Word8)
blendRGB (r1, g1, b1) (r2, g2, b2) num den =
  (mix r1 r2, mix g1 g2, mix b1 b2)
  where
    mix a b = fromIntegral ((fromIntegral a * (den - num) + fromIntegral b * num + den `div` 2) `div` den :: Int)
