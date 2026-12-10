{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns #-}
-- | CMeDit Fine, the editor's own reading face (plan 0048), carried in the
-- binary ("Cmedit.FontFineData") and drawn with "Cmedit.Raster": the folder
-- view's labels and graphical context menus are pictures of text set in it
-- ("Cmedit.DirOverlay").
--
-- Decisions that carry weight here:
--
-- * __Parsed once; bounded, evictable mask cache per active size.__
--   'fineFont' is a top-level value (~105 KiB). Rather than retaining
--   unbounded top-level tables of hinted 'Path' lists across every pixel size,
--   callers thread a 'FineCache' (owned by "Cmedit.DirOverlay"'s 'DirDrv' and
--   cleared on wipe or leaving folder view). A 'FineCache' holds only the
--   active @ppem@'s TrueType hinter state and a sparse strict 'IM.IntMap'
--   keyed by GID of the 4 quarter-pixel 8-bit coverage masks actually drawn
--   (matching "Cmedit.Raster", baseline snapped to whole pixels), capped at
--   'maxFineCacheGlyphs' glyphs (~65 KiB for typical ASCII filenames,
--   ~130 KiB worst case). Each unseen glyph is hinted once, all 4 phases are
--   rasterised through a single shared 'RasterCore.Env', and the intermediate
--   'Path' list is discarded immediately.
--
-- * __Layout is the caller's, measuring is here.__ A label is split and
--   shortened by "Cmedit.DirView"'s 'Cmedit.DirView.splitLabelBy' with
--   'labelWidth' as the measure, so the rules for where a name breaks are
--   the same in cells and in pixels.
--
-- * __Menu backdrop separated from hover state.__ 'renderMenuBackdrop' draws
--   the rounded card, soft drop shadow, separators, scroll arrows and 1px
--   border once; 'renderMenuOverCached' copies that backdrop and composites
--   the active selection pill and all text runs from 'FineCache', so hovering
--   across rows never re-blurs the shadow.
--
-- * __A label the face cannot set is not drawn here.__ 'fineCovers' says
--   whether every character has a glyph; the folder view keeps such a name
--   as terminal text (the terminal's fonts and fallbacks cover far more).
module Cmedit.FineFont
  ( fineFont
  , fineCovers
  , fineHinted
  , FineCache
  , maxFineCacheGlyphs
  , fineCacheSize
  , labelPpem
  , labelWidth
  , maxLabelPpem
  , LabelLine(..)
  , LabelSpec(..)
  , maxLabelPixels
  , labelDrawable
  , renderLabel
  , renderLabelCached
  , MenuRow(..)
  , MenuSpec(..)
  , MenuBackdropKey
  , menuBackdropKey
  , renderMenuBackdrop
  , renderMenuOver
  , renderMenuOverCached
  , maxMenuPixels
  , fitsPixelCap
  , blendRGB
  , renderMenu
  ) where

import Control.Monad (when)
import Control.Monad.ST (ST, runST)
import Data.Array.Base (unsafeAt, unsafeFreeze)
import Data.Array.ST (STUArray, newArray)
import Data.Array.Unboxed (UArray)
import qualified Data.Array.Unboxed as UA
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (foldl')
import Data.Maybe (fromMaybe, isJust)
import Data.Word (Word8)
import Foreign.Marshal.Utils (copyBytes, fillBytes)
import Foreign.Ptr (Ptr, castPtr)
import Foreign.Storable (peekByteOff, pokeByteOff)

import Cmedit.Font
import Cmedit.FontFineData (fineTTF)
import Cmedit.Geom (Affine(..), Path, Pt(..), Rect(..), Seg(..), identityA, pathBounds, rectPath, transformPath)
import Cmedit.Image (Image(..))
import Cmedit.Raster (RenderOpts(..), defaultBudget, defaultRenderOpts, renderScene)
import Cmedit.RasterCore (Env, IBox(..), Sink(SkMask), beginFill, flattenFill, newEnv, rasterFill, rdA, rectToIBox, wrA)
import Cmedit.Scene
import Cmedit.VecView (imageRGBA)

-- | The face, or 'Nothing' if the embedded file did not parse (it always
-- does; the test suite checks).
fineFont :: Maybe Font
fineFont = either (const Nothing) Just (parseFont fineTTF)
{-# NOINLINE fineFont #-}

-- | Every character of the string has a glyph in Fine.
fineCovers :: String -> Bool
fineCovers s = case fineFont of
  Nothing -> False
  Just f -> all (\c -> c >= ' ' && isJust (glyphForChar f c)) s

-- | Maximum pixel size for labels.
maxLabelPpem :: Int
maxLabelPpem = 64

-- | Fine's hinting ('glyphHinter') at scale @(sx, sy)@.
fineHinted :: Double -> Double -> Maybe (Int -> Maybe Path)
fineHinted sx sy = fineFont >>= \f -> glyphHinter f sx sy

------------------------------------------------------------------------------
-- Bounded single-ppem glyph-mask cache

-- | A rasterised glyph's tight 8-bit coverage mask (0..255) at one
-- quarter-pixel horizontal phase with its baseline snapped to whole pixels:
-- @(x, y, w, h, coverage)@.
data GlyphMask = GlyphMask !Int !Int !Int !Int !(UArray Int Word8)

-- | The four quarter-pixel horizontal phases (@0.00, 0.25, 0.50, 0.75@) of
-- one hinted glyph at the active @ppem@.
data GlyphPhases = GlyphPhases !GlyphMask !GlyphMask !GlyphMask !GlyphMask

emptyMask :: GlyphMask
emptyMask = GlyphMask 0 0 0 0 (UA.listArray (0, -1) [])

-- Maximum pixels in a single cached glyph mask (same ceiling as Raster).
maxMaskPixels :: Int
maxMaskPixels = 64 * 64

-- | Maximum distinct glyphs retained in one 'FineCache' (~130 KiB worst case
-- at HiDPI; covers all 95 printable ASCII characters plus 65 extras).
maxFineCacheGlyphs :: Int
maxFineCacheGlyphs = 160

-- | Bounded single-ppem cache of rasterised 8-bit glyph coverage masks for
-- CMeDit Fine. Holds only the active pixel size's hinter state (never the
-- intermediate hinted 'Path' lists) and the glyphs actually drawn.
data FineCache = FineCache
  { fcPpem   :: !Int
  , fcScale  :: !Double
  , fcHinter :: !(Maybe (Int -> Maybe Path))
  , fcMasks  :: !(IM.IntMap GlyphPhases)
  }

-- | Number of distinct glyphs currently held in a 'FineCache'.
fineCacheSize :: FineCache -> Int
fineCacheSize = IM.size . fcMasks

-- Obtain or rebuild a 'FineCache' for @ppem@ (replacing any previous size).
cacheForPpem :: Font -> Int -> Maybe FineCache -> FineCache
cacheForPpem _ !ppem (Just fc) | fcPpem fc == ppem = fc
cacheForPpem f !ppem _ =
  let !s = fromIntegral ppem / fontUnitsPerEm f
      !mh = glyphHinter f s s
  in FineCache ppem s mh IM.empty

-- Snap a horizontal pen coordinate to @(integerPx, phaseIdx)@ with 4
-- quarter-pixel phases (@0..3@ -> 0.00, 0.25, 0.50, 0.75), matching
-- "Cmedit.Raster"'s glyph cache quantisation.
snapQuarterPx :: Double -> (Int, Int)
snapQuarterPx !e =
  let !ix0 = floor e :: Int
      !px0 = round ((e - fromIntegral ix0) * 4) :: Int
  in if px0 >= 4 then (ix0 + 1, 0) else (ix0, px0)
{-# INLINE snapQuarterPx #-}

-- Strict list of placed glyphs so cmap/kerning/advance are evaluated once per
-- run rather than repeated across missing-mask check and blitting.
data Placed = PNil | PCons !Int !Double !Placed

placeRunWithWidth :: Font -> Int -> String -> (Placed, Double)
placeRunWithWidth f !ppem = go 0 (-1)
  where
    !k = fromIntegral ppem / fontUnitsPerEm f
    go !x _ [] = (PNil, x)
    go !x !prev (c : cs) =
      let !g = fromMaybe 0 (glyphForChar f c)
          !kern = if prev < 0 then 0 else glyphKerning f prev g * k
          !x' = x + kern
          !nextX = x' + glyphAdvance f g * k
          (rest, !endX) = go nextX g cs
      in (PCons g x' rest, endX)

-- Rasterise a path under @dev@ (non-zero fill) to a tight 8-bit coverage mask,
-- reusing the caller's 'Env' so a batch of cache misses allocates one 'Env'.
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

-- Collect any GIDs from an already-placed run not present in @masks@.
-- On a warm hit this allocates nothing.
collectMissingGids :: IM.IntMap GlyphPhases -> Placed -> IS.IntSet -> IS.IntSet
collectMissingGids masks = step
  where
    step PNil !s = s
    step (PCons g _ rest) !s
      | g <= 0 || IM.member g masks = step rest s
      | otherwise = step rest (IS.insert g s)

-- Hint each missing GID once, rasterise all 4 quarter-pixel phases using one
-- shared 'Env', and discard the intermediate 'Path' immediately.
populateMissing :: Font -> FineCache -> IS.IntSet -> FineCache
populateMissing f fc missing
  | IS.null missing = fc
  | otherwise =
      let !s = fcScale fc
          mHint = fcHinter fc
          !newEntries = runST $ do
            env <- newEnv defaultBudget
            let go [] acc = pure acc
                go (gid : rest) acc = do
                  let path = case mHint of
                        Just h  -> fromMaybe (glyphPath f gid) (h gid)
                        Nothing -> glyphPath f gid
                  !m0 <- rasterGlyphMaskST env (Affine s 0 0 (-s) 0.00 0) path
                  !m1 <- rasterGlyphMaskST env (Affine s 0 0 (-s) 0.25 0) path
                  !m2 <- rasterGlyphMaskST env (Affine s 0 0 (-s) 0.50 0) path
                  !m3 <- rasterGlyphMaskST env (Affine s 0 0 (-s) 0.75 0) path
                  go rest ((gid, GlyphPhases m0 m1 m2 m3) : acc)
            go (IS.toList missing) []
          !nNew = IS.size missing
          base = if IM.size (fcMasks fc) + nNew > maxFineCacheGlyphs
                   then IM.empty
                   else fcMasks fc
          !masks' = foldl' (\m (gid, gp) -> IM.insert gid gp m) base newEntries
      in fc { fcMasks = masks' }

------------------------------------------------------------------------------
-- Direct RGBA compositing primitives

-- Fill an RGBA buffer with an opaque solid colour (or zero if transparent).
fillRGBA :: Ptr Word8 -> Int -> Int -> Maybe (Word8, Word8, Word8) -> IO ()
fillRGBA dst !w !h Nothing = fillBytes dst 0 (w * h * 4)
fillRGBA dst !w !h (Just (!r, !g, !b)) = go 0
  where
    !n = w * h * 4
    go !o
      | o >= n = pure ()
      | otherwise = do
          pokeByteOff dst o       r
          pokeByteOff dst (o + 1) g
          pokeByteOff dst (o + 2) b
          pokeByteOff dst (o + 3) (255 :: Word8)
          go (o + 4)

-- Composite one 8-bit coverage value of solid @(sr, sg, sb)@ onto pixel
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

-- Blit a cached 'GlyphMask' onto @dst@ (@w x h@ RGBA), clipped to
-- @[cx0, cx1) x [cy0, cy1)@, at integer origin @(ix, iy)@ in solid RGB.
blitGlyphMask :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> Int
              -> GlyphMask -> Int -> Int -> (Word8, Word8, Word8) -> IO ()
blitGlyphMask dst !w !h !cx0 !cy0 !cx1 !cy1 (GlyphMask !gx !gy !gw !gh cov) !ix !iy (!r8, !g8, !b8)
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

-- Blit an already-placed run of glyphs onto @dst@ from @masks@.
blitPlaced :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> Int
           -> IM.IntMap GlyphPhases -> Int -> Double -> Int
           -> (Word8, Word8, Word8) -> Bool -> Placed -> IO ()
blitPlaced dst !w !h !cx0 !cy0 !cx1 !cy1 masks !ppem !x0 !iy !rgb !bold placed = do
  onePass 0
  when bold $ onePass (max 0.5 (0.045 * fromIntegral ppem))
  where
    onePass !dx = go placed
      where
        go PNil = pure ()
        go (PCons g x rest) = do
          when (g > 0) $
            case IM.lookup g masks of
              Just (GlyphPhases m0 m1 m2 m3) -> do
                let (!ix, !px) = snapQuarterPx (x0 + x + dx)
                    gm = case px of
                           0 -> m0
                           1 -> m1
                           2 -> m2
                           _ -> m3
                blitGlyphMask dst w h cx0 cy0 cx1 cy1 gm ix iy rgb
              Nothing -> pure ()
          go rest

-- Blit an anti-aliased solid rounded rectangle directly onto @dst@, clipped
-- to @[cx0, cx1) x [cy0, cy1)@. Exact area on straight edges and interior,
-- 8x8 supersampling on the four small corner boxes.
blitRoundedRect :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> Int
                -> Double -> Double -> Double -> Double -> Double -> (Word8, Word8, Word8) -> IO ()
blitRoundedRect dst !w !h !cx0 !cy0 !cx1 !cy1 !rx0 !ry0 !rw !rh !r0 (!r8, !g8, !b8) = do
  let !rx1 = rx0 + rw
      !ry1 = ry0 + rh
      !rad = max 0 (min r0 (min (rw * 0.5) (rh * 0.5)))
      !rad2 = rad * rad
      !x0 = max (max 0 cx0) (floor rx0)
      !x1 = min (min w cx1) (ceiling rx1)
      !y0 = max (max 0 cy0) (floor ry0)
      !y1 = min (min h cy1) (ceiling ry1)
      !inX0 = rx0 + rad
      !inX1 = rx1 - rad
      !inY0 = ry0 + rad
      !inY1 = ry1 - rad
      !sr = fromIntegral r8 :: Int
      !sg = fromIntegral g8 :: Int
      !sb = fromIntegral b8 :: Int
      !flatX0 = ceiling rx0 :: Int
      !flatX1 = floor rx1 :: Int
      !flatInX0 = ceiling inX0 :: Int
      !flatInX1 = floor inX1 :: Int
      clamp01 v | v <= 0 = 0 :: Double | v >= 1 = 1 | otherwise = v
      cornerCov !ix !iy =
        let !fx0 = fromIntegral ix :: Double
            !fy0 = fromIntegral iy :: Double
            goY !sy !acc
              | sy >= 8 = (acc * 255 + 32) `quot` 64
              | otherwise =
                  let !py = fy0 + (fromIntegral sy + 0.5) * 0.125
                      !dy | py < inY0 = inY0 - py
                          | py > inY1 = py - inY1
                          | otherwise = 0
                      !dy2 = dy * dy
                      goX !sx !a
                        | sx >= 8 = goY (sy + 1) a
                        | otherwise =
                            let !px = fx0 + (fromIntegral sx + 0.5) * 0.125
                                !dx | px < inX0 = inX0 - px
                                    | px > inX1 = px - inX1
                                    | otherwise = 0
                                !inside = px >= rx0 && px <= rx1 && py >= ry0 && py <= ry1
                                          && dx * dx + dy2 <= rad2
                            in goX (sx + 1) (if inside then a + 1 else a)
                  in goX 0 acc
        in goY 0 0
      rows !y
        | y >= y1 = pure ()
        | otherwise = do
            let !yf = fromIntegral y :: Double
                !yInFlat = yf >= inY0 && yf + 1 <= inY1
                !ycov = clamp01 (min (yf + 1) ry1 - max yf ry0)
                !dstRow = y * w
                cols !x
                  | x >= x1 = pure ()
                  | otherwise = do
                      let !xf = fromIntegral x :: Double
                          !sa
                            | yInFlat && x >= flatX0 && x < flatX1 = 255
                            | not yInFlat && yf >= ry0 && yf + 1 <= ry1 && x >= flatInX0 && x < flatInX1 = 255
                            | yInFlat || (xf >= inX0 && xf + 1 <= inX1) =
                                let !xcov = clamp01 (min (xf + 1) rx1 - max xf rx0)
                                    !cov = xcov * ycov
                                in if cov <= 0 then 0 else if cov >= 1 then 255 else truncate (cov * 255 + 0.5)
                            | otherwise = cornerCov x y
                      when (sa > 0) $ blendSolidPx dst ((dstRow + x) * 4) sr sg sb sa
                      cols (x + 1)
            cols x0
            rows (y + 1)
  when (x0 < x1 && y0 < y1) $ rows y0

------------------------------------------------------------------------------
-- Measurement and layout helpers

-- | The pixel size for labels on a terminal cell @ch@ pixels tall: two
-- lines of text sit in two rows with a little air, as the terminal's own
-- font would (Fine's line is 1.23 em).
labelPpem :: Int -> Int
labelPpem ch = max 8 (min maxLabelPpem (round (fromIntegral ch * 0.8 :: Double)))

-- | A string's width in pixels at a size, kerned.
labelWidth :: Int -> String -> Double
labelWidth ppem s = case fineFont of
  Nothing -> 0
  Just f -> runWidth f ppem s

-- Total kerned advance width of a string in pixels, without intermediate lists.
runWidth :: Font -> Int -> String -> Double
runWidth f !ppem = go 0 (-1)
  where
    !k = fromIntegral ppem / fontUnitsPerEm f
    go !x _ [] = x
    go !x !prev (c : cs) =
      let !g = fromMaybe 0 (glyphForChar f c)
          !kern = if prev < 0 then 0 else glyphKerning f prev g * k
          !nextX = x + kern + glyphAdvance f g * k
      in go nextX g cs

-- | One line of a label: its text, colour and weight.
data LabelLine = LabelLine
  { llText  :: !String
  , llColor :: !(Word8, Word8, Word8)
  , llBold  :: !Bool
  } deriving (Eq, Ord, Show)

-- | A label picture: its size in pixels, the pitch of its lines (a cell's
-- height), the type size, the background (opaque, or 'Nothing' for a
-- transparent picture the terminal lays over the cells) and the lines,
-- each centred across the width. Also the picture's cache key.
data LabelSpec = LabelSpec
  { lsW     :: !Int
  , lsH     :: !Int
  , lsLineH :: !Int
  , lsPpem  :: !Int
  , lsBg    :: !(Maybe (Word8, Word8, Word8))
  , lsLines :: [LabelLine]
  } deriving (Eq, Ord, Show)

-- | Baseline y-coordinate that vertically centres text at @ppem@ inside a
-- row of height @rowH@ starting at @rowTop@.
rowBaseline :: Font -> Int -> Double -> Double -> Double
rowBaseline f ppem rowTop rowH =
  let pp = fromIntegral ppem
      asc = fontAscent f
      desc = fontDescent f
  in rowTop + (rowH - (asc - desc) * pp) / 2 + asc * pp

rgbColor :: (Word8, Word8, Word8) -> Double -> Color
rgbColor (r, g, b) a = Color (c8 r) (c8 g) (c8 b) a
  where c8 v = fromIntegral v / 255

blendRGB :: (Word8, Word8, Word8) -> (Word8, Word8, Word8) -> Int -> Int -> (Word8, Word8, Word8)
blendRGB (r1, g1, b1) (r2, g2, b2) num den =
  (mix r1 r2, mix g1 g2, mix b1 b2)
  where
    mix a b = fromIntegral ((fromIntegral a * (den - num) + fromIntegral b * num + den `div` 2) `div` den :: Int)

-- | A rounded rectangle path (cubic Bézier quarter-circles).
roundedRectPath :: Double -> Double -> Double -> Double -> Double -> Path
roundedRectPath x y w h r0 =
  let r = max 0 (min r0 (min (w / 2) (h / 2)))
      k = 0.5522847498 * r
      x1 = x + w
      y1 = y + h
  in if r <= 0
       then rectPath x y w h
       else
         [ MoveTo (Pt (x + r) y)
         , LineTo (Pt (x1 - r) y)
         , CubicTo (Pt (x1 - r + k) y) (Pt x1 (y + r - k)) (Pt x1 (y + r))
         , LineTo (Pt x1 (y1 - r))
         , CubicTo (Pt x1 (y1 - r + k)) (Pt (x1 - r + k) y1) (Pt (x1 - r) y1)
         , LineTo (Pt (x + r) y1)
         , CubicTo (Pt (x + r - k) y1) (Pt x (y1 - r + k)) (Pt x (y1 - r))
         , LineTo (Pt x (y + r))
         , CubicTo (Pt x (y + r - k)) (Pt (x + r - k) y) (Pt (x + r) y)
         , ClosePath
         ]

-- | Maximum pixel area of a rendered label picture (4 MP).
maxLabelPixels :: Int
maxLabelPixels = 4 * 1024 * 1024

-- | Overflow-safe pixel-area check: @w > 0 && h > 0 && w * h <= cap@.
fitsPixelCap :: Int -> Int -> Int -> Bool
fitsPixelCap cap w h = w > 0 && h > 0 && w <= cap && h <= cap `div` w

-- | Whether 'renderLabel' will succeed for this spec (without allocating
-- pixels). Used by "Cmedit.DirOverlay" so label RGBA is rendered lazily on
-- upload/resend misses only.
labelDrawable :: LabelSpec -> Bool
labelDrawable ls = isJust fineFont && fitsPixelCap maxLabelPixels (lsW ls) (lsH ls)

-- | Render a label using and updating a bounded 'FineCache'. Replaces the
-- cache when @lsPpem ls@ changes so only the active pixel size stays live.
renderLabelCached :: Maybe FineCache -> LabelSpec -> (Maybe FineCache, Maybe BS.ByteString)
renderLabelCached mfc ls = case fineFont of
  Just f | fitsPixelCap maxLabelPixels w h ->
    let !ppem   = lsPpem ls
        !lh     = fromIntegral (lsLineH ls) :: Double
        !fc0    = cacheForPpem f ppem mfc
        !masks0 = fcMasks fc0
        -- Place each line once (1 cmap/kerning pass) and gather any misses.
        prep _ !acc [] = ([], acc)
        prep !i !acc (LabelLine t rgb bold : rest) =
          let (placed, !runW) = placeRunWithWidth f ppem t
              !x0   = fromIntegral (round ((fromIntegral w - runW) / 2 :: Double) :: Int)
              !iy   = round (rowBaseline f ppem (fromIntegral i * lh) lh) :: Int
              !acc' = collectMissingGids masks0 placed acc
              (others, !miss) = prep (i + 1) acc' rest
          in ((x0, iy, rgb, bold, placed) : others, miss)
        (laid, !missing) = prep (0 :: Int) IS.empty (lsLines ls)
        !fc1     = populateMissing f fc0 missing
        !masks1  = fcMasks fc1
        !bs      = BI.unsafeCreate (w * h * 4) $ \dst -> do
                     fillRGBA dst w h (lsBg ls)
                     mapM_ (\(x0, iy, rgb, bold, placed) ->
                              blitPlaced dst w h 0 0 w h masks1 ppem x0 iy rgb bold placed)
                           laid
    in (Just fc1, Just bs)
  _ -> (mfc, Nothing)
  where
    !w = lsW ls
    !h = lsH ls

-- | The label as @lsW x lsH@ straight-alpha RGBA, hinted, or 'Nothing'
-- when it cannot be drawn (no face, an empty or oversized box).
renderLabel :: LabelSpec -> Maybe BS.ByteString
renderLabel ls = snd (renderLabelCached Nothing ls)

------------------------------------------------------------------------------
-- Graphical context menus

-- | Maximum pixel area of a rendered menu picture (4 MP, same cap as labels).
maxMenuPixels :: Int
maxMenuPixels = 4 * 1024 * 1024

-- | One visible row of a graphical context menu.
data MenuRow
  = MenuItem
      { miLabel :: !String
      , miHint  :: !String
      , miSel   :: !Bool
      }
  | MenuSep
  deriving (Eq, Ord, Show)

-- | A graphical context menu picture: pixel dimensions matching its cell
-- rectangle, cell pitch (row @j@ aligns with cell row @j + 1@ so hit-testing
-- is unchanged), type size, theme colours, outer canvas background
-- ('Nothing' for transparent corners and soft shadow on kitty, 'Just' for an
-- opaque sixel picture on the panel ground), scroll arrows and visible rows.
-- Also the menu's cache key.
data MenuSpec = MenuSpec
  { msW          :: !Int
  , msH          :: !Int
  , msCellW      :: !Int
  , msCellH      :: !Int
  , msPpem       :: !Int
  , msBg         :: !(Maybe (Word8, Word8, Word8))
  , msCardBg     :: !(Word8, Word8, Word8)
  , msTextFg     :: !(Word8, Word8, Word8)
  , msAccelFg    :: !(Word8, Word8, Word8)
  , msSelBg      :: !(Word8, Word8, Word8)
  , msSelFg      :: !(Word8, Word8, Word8)
  , msBorder     :: !(Word8, Word8, Word8)
  , msSep        :: !(Word8, Word8, Word8)
  , msShadowA    :: !Word8
  , msScrollUp   :: !Bool
  , msScrollDown :: !Bool
  , msRows       :: ![MenuRow]
  } deriving (Eq, Ord, Show)

-- | Everything about a 'MenuSpec' that determines its static card, shadow,
-- border, separators and scroll arrows — invariant across row hovers.
data MenuBackdropKey = MenuBackdropKey
  { mbW          :: !Int
  , mbH          :: !Int
  , mbCellW      :: !Int
  , mbCellH      :: !Int
  , mbBg         :: !(Maybe (Word8, Word8, Word8))
  , mbCardBg     :: !(Word8, Word8, Word8)
  , mbAccelFg    :: !(Word8, Word8, Word8)
  , mbBorder     :: !(Word8, Word8, Word8)
  , mbSep        :: !(Word8, Word8, Word8)
  , mbShadowA    :: !Word8
  , mbScrollUp   :: !Bool
  , mbScrollDown :: !Bool
  , mbSeps       :: ![Int]
  } deriving (Eq, Ord, Show)

menuBackdropKey :: MenuSpec -> MenuBackdropKey
menuBackdropKey ms = MenuBackdropKey
  { mbW          = msW ms
  , mbH          = msH ms
  , mbCellW      = msCellW ms
  , mbCellH      = msCellH ms
  , mbBg         = msBg ms
  , mbCardBg     = msCardBg ms
  , mbAccelFg    = msAccelFg ms
  , mbBorder     = msBorder ms
  , mbSep        = msSep ms
  , mbShadowA    = msShadowA ms
  , mbScrollUp   = msScrollUp ms
  , mbScrollDown = msScrollDown ms
  , mbSeps       = [ j | (j, MenuSep) <- zip [0 :: Int ..] (msRows ms) ]
  }

-- Card geometry shared by 'renderMenuBackdrop' and 'renderMenuOver'.
menuCardGeom :: MenuSpec -> (Double, Double, Double, Double, Double, Double)
menuCardGeom ms =
  let wf  = fromIntegral (msW ms) :: Double
      hf  = fromIntegral (msH ms) :: Double
      cwf = fromIntegral (msCellW ms) :: Double
      chf = fromIntegral (msCellH ms) :: Double
      padL   = min (wf * 0.25) (max 3 (cwf * 0.40))
      padR   = min (wf * 0.25) (max 5 (cwf * 0.65))
      cardX  = padL
      cardW  = max 2 (wf - padL - padR)
      inV    = min (chf * 0.45) (max 4 (chf * 0.42))
      cardY  = max 2 (min (hf * 0.25) (chf - inV))
      cardY2 = min (hf - 2) (max (cardY + 2) (hf - chf + inV))
      cardH  = max 2 (cardY2 - cardY)
      cardR  = max 4 (min 10 (chf * 0.32))
  in (cardX, cardY, cardW, cardH, cardY2, cardR)

-- | Render only the hover-invariant backdrop of a graphical context menu:
-- rounded card, soft drop shadow, hairline separators, scroll triangles and
-- 1px rounded border. Cached by 'MenuBackdropKey' in "Cmedit.DirOverlay" so
-- hovering across rows never re-blurs the shadow.
renderMenuBackdrop :: MenuSpec -> Maybe BS.ByteString
renderMenuBackdrop ms = case fineFont of
  Just _ | cw > 0, ch > 0, fitsPixelCap maxMenuPixels w h ->
    let wf  = fromIntegral w :: Double
        hf  = fromIntegral h :: Double
        cwf = fromIntegral cw :: Double
        chf = fromIntegral ch :: Double
        (cardX, cardY, cardW, cardH, cardY2, cardR) = menuCardGeom ms
        cardPath = roundedRectPath cardX cardY cardW cardH cardR
        borderPath = roundedRectPath (cardX + 0.5) (cardY + 0.5)
                       (max 1 (cardW - 1)) (max 1 (cardH - 1)) (max 1 (cardR - 0.5))
        fullRect = Rect 0 0 wf hf
        blur = min 4.0 (max 1.8 (chf * 0.13))
        sdx = blur * 0.40
        sdy = blur * 0.85
        shadowCol = Color 0 0 0 (fromIntegral (msShadowA ms) / 255)
        shadowFilter = Filter fullRect identityA
          [ FilterPrim (FeDropShadow blur blur sdx sdy shadowCol) [SourceGraphic] Nothing False 0 ]
        cardCmd = CGroup defaultGroup { goIsolated = True, goFilter = Just shadowFilter }
          [ CFill identityA NonZero (PSolid (rgbColor (msCardBg ms) 1)) cardPath ]
        pillInset = max 4 (cwf * 0.50)
        sepCmds =
          [ CStroke identityA (defaultStroke { ssWidth = 1 }) (PSolid (rgbColor (msSep ms) 1))
              [ MoveTo (Pt sx1 sy), LineTo (Pt sx2 sy) ]
          | (j, MenuSep) <- zip [0 :: Int ..] (msRows ms)
          , let rowTop = fromIntegral (j + 1) * chf
                sy = fromIntegral (floor (rowTop + chf / 2) :: Int) + 0.5
                sx1 = cardX + pillInset + 2
                sx2 = cardX + cardW - pillInset - 2
          , sx2 > sx1
          ]
        scrollArrows =
          let cx = cardX + cardW / 2
              tw = max 3 (chf * 0.20)
              th = max 2.5 (chf * 0.16)
              col = PSolid (rgbColor (msAccelFg ms) 1)
              upY = (cardY + 1 + chf) / 2
              dnY = (hf - chf + cardY2 - 1) / 2
              tri yTop yBot = [ MoveTo (Pt cx yTop), LineTo (Pt (cx - tw) yBot), LineTo (Pt (cx + tw) yBot), ClosePath ]
          in [ CFill identityA NonZero col (tri (upY - th / 2) (upY + th / 2)) | msScrollUp ms ]
          ++ [ CFill identityA NonZero col (tri (dnY + th / 2) (dnY - th / 2)) | msScrollDown ms ]
        interior = sepCmds ++ scrollArrows
        borderCmd = CStroke identityA (defaultStroke { ssWidth = 1, ssJoin = JoinRound })
                      (PSolid (rgbColor (msBorder ms) 1)) borderPath
        bg = maybe transparent (`rgbColor` 1) (msBg ms)
        opts = (defaultRenderOpts w h identityA) { roBackground = bg }
        cmds = cardCmd
             : ([ CClip [ClipShape identityA NonZero cardPath] interior | not (null interior) ]
             ++ [ borderCmd ])
        (img, _) = renderScene opts (Scene fullRect cmds [])
    in if imgW img == w && imgH img == h then Just (imageRGBA img) else Nothing
  _ -> Nothing
  where
    w = msW ms; h = msH ms; cw = msCellW ms; ch = msCellH ms

-- Pre-placed row for 'renderMenuOverCached' so cmap/kerning run once per row.
data LaidRow = LaidRow
  !Double !Int !Bool
  !(Word8, Word8, Word8) !Int !Placed
  !(Word8, Word8, Word8) !Double !Placed

-- | Composite a menu's selection highlight pill and all visible item labels
-- and shortcut hints onto a pre-rendered 'renderMenuBackdrop' RGBA buffer,
-- using and updating a bounded 'FineCache'.
renderMenuOverCached :: Maybe FineCache -> MenuSpec -> BS.ByteString
                     -> (Maybe FineCache, Maybe BS.ByteString)
renderMenuOverCached mfc ms backdrop = case fineFont of
  Just f | cw > 0, ch > 0, fitsPixelCap maxMenuPixels w h, BS.length backdrop == nBytes ->
    let cwf  = fromIntegral cw :: Double
        chf  = fromIntegral ch :: Double
        ppem = msPpem ms
        (cardX, cardY, cardW, _cardH, cardY2, _cardR) = menuCardGeom ms
        pillInset = max 4 (cwf * 0.50)
        textInset = max 8 (cwf * 1.25)
        pillR     = max 3 (min 6 (chf * 0.20))
        rowPadV   = max 1.0 (chf * 0.06)
        selHintRgb = blendRGB (msSelFg ms) (msSelBg ms) 24 100
        -- Stay strictly inside the 1px rounded card border.
        !clipX0 = max 0 (ceiling (cardX + 1))
        !clipX1 = min w (floor (cardX + cardW - 1))
        !clipY0 = max 0 (ceiling (cardY + 1))
        !clipY1 = min h (floor (cardY2 - 1))
        !lblX   = fromIntegral (round (cardX + textInset) :: Int)
        !fc0    = cacheForPpem f ppem mfc
        !masks0 = fcMasks fc0
        prep _ !acc [] = ([], acc)
        prep !j !acc (MenuSep : rest) = prep (j + 1) acc rest
        prep !j !acc (MenuItem lbl hint sel : rest) =
          let !rowTop  = fromIntegral (j + 1) * chf
              !iy      = round (rowBaseline f ppem rowTop chf) :: Int
              (hintP, !hintW) = if null hint then (PNil, 0) else placeRunWithWidth f ppem hint
              !hintX   = fromIntegral (round (cardX + cardW - textInset - hintW) :: Int)
              !hintRgb = if sel then selHintRgb else msAccelFg ms
              !lblRgb  = if sel then msSelFg ms else msTextFg ms
              !lblMaxX = if null hint then cardX + cardW - textInset else hintX - max 6 (cwf * 0.8)
              (lblP, !lClipX1) = if lblMaxX > lblX && not (null lbl)
                                   then (fst (placeRunWithWidth f ppem lbl), min clipX1 (round lblMaxX))
                                   else (PNil, clipX0)
              !acc1    = collectMissingGids masks0 lblP acc
              !acc2    = collectMissingGids masks0 hintP acc1
              (others, !miss) = prep (j + 1) acc2 rest
          in (LaidRow rowTop iy sel lblRgb lClipX1 lblP hintRgb hintX hintP : others, miss)
        (laid, !missing) = prep (0 :: Int) IS.empty (msRows ms)
        !fc1     = populateMissing f fc0 missing
        !masks1  = fcMasks fc1
        !bs = BI.unsafeCreate nBytes $ \dst -> do
                BU.unsafeUseAsCString backdrop $ \src -> copyBytes dst (castPtr src) nBytes
                let drawRow (LaidRow rowTop iy sel lblRgb lClipX1 lblP hintRgb hintX hintP) = do
                      when sel $
                        blitRoundedRect dst w h clipX0 clipY0 clipX1 clipY1
                          (cardX + pillInset) (rowTop + rowPadV)
                          (max 1 (cardW - 2 * pillInset)) (max 1 (chf - 2 * rowPadV))
                          pillR (msSelBg ms)
                      case lblP of
                        PNil -> pure ()
                        _ -> do
                          let !lClipY0 = max clipY0 (floor rowTop)
                              !lClipY1 = min clipY1 (ceiling (rowTop + chf))
                          blitPlaced dst w h clipX0 lClipY0 lClipX1 lClipY1
                            masks1 ppem lblX iy lblRgb False lblP
                      case hintP of
                        PNil -> pure ()
                        _ -> blitPlaced dst w h clipX0 clipY0 clipX1 clipY1
                               masks1 ppem hintX iy hintRgb False hintP
                mapM_ drawRow laid
    in (Just fc1, Just bs)
  _ -> (mfc, Nothing)
  where
    !w = msW ms; !h = msH ms; !cw = msCellW ms; !ch = msCellH ms
    !nBytes = w * h * 4

-- | Composite a menu's selection highlight pill and all visible item labels
-- and shortcut hints onto a pre-rendered 'renderMenuBackdrop' RGBA buffer.
renderMenuOver :: MenuSpec -> BS.ByteString -> Maybe BS.ByteString
renderMenuOver ms backdrop = snd (renderMenuOverCached Nothing ms backdrop)

-- | Render a graphical context menu to @msW x msH@ straight-alpha RGBA,
-- hinted in CMeDit Fine, with rounded corners, a subtle 1px border, soft
-- shadow, rounded highlight pill, right-aligned dimmer shortcut hints and
-- hairline separators. Returns 'Nothing' when the face is unavailable or the
-- dimensions are empty or exceed 'maxMenuPixels'.
renderMenu :: MenuSpec -> Maybe BS.ByteString
renderMenu ms = renderMenuBackdrop ms >>= renderMenuOver ms
