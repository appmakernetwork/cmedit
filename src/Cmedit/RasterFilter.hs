{-# LANGUAGE BangPatterns #-}
-- | SVG filter primitives over premultiplied float layers, for
-- "Cmedit.Raster".
--
-- A filter runs at device resolution over one box (the caller's filter
-- region intersected with the visible area plus whatever margin the
-- primitives read, see 'filterMargin'), with every intermediate result a
-- buffer of that box's geometry. Results are tagged with the colour space
-- they are in, and an input is converted only when the consuming primitive
-- wants the other one (@color-interpolation-filters@), so a chain of
-- linearRGB primitives pays for one conversion in and one out, and an
-- offset or a merge never converts at all. The output is always sRGB.
--
-- __Lengths are scaled per axis.__ @stdDeviation@ is a pair of lengths
-- along the x and y axes of the filter's user space (Filter Effects Level 1,
-- @feGaussianBlur@), so each is multiplied by how long the matrix makes a
-- unit step along that axis (the length of its column), and the blur stays
-- separable along the device axes. Under rotation or skew that is an
-- approximation (the blur's axes ought to turn with the element); it is the
-- one the renderers we compare against make too, and this module's output
-- is held to resvg's. An offset is a vector, so it goes through the whole
-- linear part of the matrix, and lands on whole device pixels.
--
-- __Gaussian blur__ is the specification's two-regime scheme: the true
-- kernel for small deviations, and beyond its threshold of 2 three
-- successive box blurs, which make a piecewise-quadratic kernel and keep a
-- large blur linear in the area rather than in area × radius. The spec's
-- note sizes the boxes by @d = floor(s·3·√(2π)/4 + 0.5)@ with half-pixel
-- shifts when @d@ is even; ours are sized instead so that their variances
-- sum to the Gaussian's (P. Kovesi, /Fast Almost-Gaussian Filtering/,
-- DICTA 2010), which needs only odd, centred boxes. See 'boxRadii'.
module Cmedit.RasterFilter
  ( runFilter
  , filterMargin
  , blurBuffer
  ) where

import Control.Monad (forM_, when, foldM)
import Control.Monad.ST (ST)
import Data.Array.Base (numElements)
import Data.Array.Unboxed (UArray, listArray)
import Data.Array.ST (STUArray, newArray)
import qualified Data.Map.Strict as M

import Cmedit.Geom
import Cmedit.RasterCore
import Cmedit.Scene

type Buf s = STUArray s Int Float

-- | Device pixels a chain of primitives may read beyond what it writes.
filterMargin :: Affine -> [FilterPrim] -> Double
filterMargin m prims = sum (map (one . fpOp) prims) + 2
  where
    (sx, sy) = axisScales m
    blurM a b = 3 * max (a * sx) (b * sy) + 3
    one op = case op of
      FeBlur a b -> blurM (abs a) (abs b)
      FeOffset dx dy -> offM dx dy
      FeDropShadow a b dx dy _ -> blurM (abs a) (abs b) + offM dx dy
      _ -> 0
    offM dx dy = let Pt x y = applyLinearA m (Pt dx dy) in abs x + abs y + 1

-- | An offset vector in the filter's user space as whole device pixels: the
-- full linear part of the matrix, so a rotated or flipped element's shadow
-- falls where the spec (and the browsers) put it. A fractional result drops
-- its fraction (toward zero), which is where the reference renderer puts
-- such a shadow; non-finite or absurd offsets become no shift.
deviceOffset :: Affine -> Double -> Double -> (Int, Int)
deviceOffset m dx dy =
  let Pt x y = applyLinearA m (Pt dx dy)
      -- (a hair of slack, so rotate(90)'s cos 90° = 6e-17 does not turn
      -- an exact -4 into -3.9999999, which truncates to -3)
      t v = if abs v < 1e9 then truncate (v + signum v * 1e-9) else 0
  in (t x, t y)

axisScales :: Affine -> (Double, Double)
axisScales (Affine a b c d _ _) = (sqrt (a * a + b * b), sqrt (c * c + d * d))

-- | Run a filter: the matrix from the filter's user space to device, the
-- working box, the filter region's pixel box, the primitives, and the
-- source graphic (a layer over the working box). Returns a layer over the
-- working box holding the result, transparent outside the region.
runFilter :: Env s -> Affine -> IBox -> IBox -> [FilterPrim] -> Layer s -> ST s (Layer s)
runFilter env m fb@(IBox fx0 fy0 fx1 fy1) region prims src = do
  let w = fx1 - fx0; h = fy1 - fy0; n = w * h
      srcBuf = lyPix src
      newBuf = newArray (0, max 1 (4 * n) - 1) 0 :: ST s (Buf s)
      needAlpha = any ((SourceAlpha `elem`) . fpIns) prims
  alphaRef <- if needAlpha
    then do
      ab <- newBuf
      let copyA !i | i >= n = return ()
                   | otherwise = rdA srcBuf (4 * i + 3) >>= wrA ab (4 * i + 3) >> copyA (i + 1)
      copyA 0
      return ab
    else return srcBuf
  let sourceG = (srcBuf, False)
      sourceA = (alphaRef, False)
      resolve prev results inp = case inp of
        SourceGraphic -> sourceG
        SourceAlpha -> sourceA
        Previous -> prev
        Result k -> M.findWithDefault prev k results
      step acc@(prev, results) prim = do
        charge env (n * 4)
        ok <- budgetLeft env
        if not ok then return acc else stepPrim prev results prim
      stepPrim prev results prim = do
        let lin = fpLinearRGB prim
            sub = iboxIntersect fb (iboxIntersect region (case fpSubregion prim of
                    Nothing -> region
                    Just r -> rectToIBox (transformRect m r)))
            ins = map (resolve prev results) (fpIns prim)
            in1 = case ins of (a : _) -> a; [] -> prev
            in2 = case ins of (_ : b : _) -> b; _ -> prev
            inSp (b, l) = toSpace env n lin b l
        out <- newBuf
        case fpOp prim of
          FeBlur sx sy -> do
            b <- inSp in1
            copyBuf b out n
            let (kx, ky) = axisScales m
            blurBuffer out w h (max 0 sx * kx) (max 0 sy * ky)
          FeOffset dx dy -> do
            b <- inSp in1
            let (ox, oy) = deviceOffset m dx dy
            shiftBuf b out w h ox oy
          FeFlood (Color r g bl a) -> do
            let conv v = if lin then toLinear v else v
                a' = realToFrac (clamp01 a) :: Float
                C4 pr pg pb pa = C4 (realToFrac (conv (clamp01 r)) * a') (realToFrac (conv (clamp01 g)) * a')
                                    (realToFrac (conv (clamp01 bl)) * a') a'
            fillBox out w fb sub pr pg pb pa
          FeColorMatrix vs -> do
            b <- inSp in1
            colorMatrix b out n (if length vs == 20 then map realToFrac vs else identityCM)
          FeComposite op -> do
            a <- inSp in1
            b <- inSp in2
            composite op a b out n
          FeMerge -> do
            bufs <- mapM inSp ins
            forM_ bufs $ \b -> overInto b out n
          FeBlend bm -> do
            a <- inSp in1
            b <- inSp in2
            let go !i | i >= n = return ()
                      | otherwise = do
                          let j = 4 * i
                          sr <- rdA a j; sg <- rdA a (j + 1); sb <- rdA a (j + 2); sa <- rdA a (j + 3)
                          dr <- rdA b j; dg <- rdA b (j + 1); db <- rdA b (j + 2); da <- rdA b (j + 3)
                          let C4 r g bb aa = blendOver bm sr sg sb sa dr dg db da
                          wrA out j r; wrA out (j + 1) g; wrA out (j + 2) bb; wrA out (j + 3) aa
                          go (i + 1)
            go 0
          FeDropShadow sx sy dx dy (Color r g bl a) -> do
            b <- inSp in1
            -- Blur only the alpha channel (1 float/px instead of 4), then fuse
            -- tint, offset and source-over compositing in a single pass.
            aBuf <- newArray (0, max 1 n - 1) 0 :: ST s (Buf s)
            let loadA !i | i >= n = return ()
                         | otherwise = rdA b (4 * i + 3) >>= wrA aBuf i >> loadA (i + 1)
            loadA 0
            let (kx, ky) = axisScales m
            blurAlpha aBuf w h (max 0 sx * kx) (max 0 sy * ky)
            let conv v = if lin then toLinear v else v
                !a'  = realToFrac (clamp01 a) :: Float
                !fr  = realToFrac (conv (clamp01 r)) :: Float
                !fg  = realToFrac (conv (clamp01 g)) :: Float
                !fbl = realToFrac (conv (clamp01 bl)) :: Float
                !(ox, oy) = deviceOffset m dx dy
                !xSh0 = max 0 (min w ox)
                !xSh1 = max xSh0 (min w (w + ox))
                copySpan !dstRow !x !xEnd
                  | x >= xEnd = return ()
                  | otherwise = do
                      let !j = 4 * (dstRow + x)
                      !sa <- rdA b (j + 3)
                      when (sa > 0) $ do
                        rdA b j       >>= wrA out j
                        rdA b (j + 1) >>= wrA out (j + 1)
                        rdA b (j + 2) >>= wrA out (j + 2)
                        wrA out (j + 3) sa
                      copySpan dstRow (x + 1) xEnd
                shadowSpan !srcRow !dstRow !x
                  | x >= xSh1 = return ()
                  | otherwise = do
                      let !j = 4 * (dstRow + x)
                      !sa <- rdA b (j + 3)
                      if sa >= 1
                        then do
                          rdA b j       >>= wrA out j
                          rdA b (j + 1) >>= wrA out (j + 1)
                          rdA b (j + 2) >>= wrA out (j + 2)
                          wrA out (j + 3) sa
                        else do
                          !al <- rdA aBuf (srcRow + (x - ox))
                          let !k = al * a'
                          if sa > 0
                            then do
                              !sr <- rdA b j; !sg <- rdA b (j + 1); !sb <- rdA b (j + 2)
                              let !ia = 1 - sa
                                  !ki = k * ia
                              wrA out j       (sr + fr * ki)
                              wrA out (j + 1) (sg + fg * ki)
                              wrA out (j + 2) (sb + fbl * ki)
                              wrA out (j + 3) (sa + ki)
                            else when (k > 0) $ do
                              wrA out j       (fr * k)
                              wrA out (j + 1) (fg * k)
                              wrA out (j + 2) (fbl * k)
                              wrA out (j + 3) k
                      shadowSpan srcRow dstRow (x + 1)
                rows !y
                  | y >= h = return ()
                  | otherwise = do
                      let !sy' = y - oy
                          !dstRow = y * w
                      if sy' >= 0 && sy' < h
                        then do
                          copySpan dstRow 0 xSh0
                          shadowSpan (sy' * w) dstRow xSh0
                          copySpan dstRow xSh1 w
                        else copySpan dstRow 0 w
                      rows (y + 1)
            rows 0
        when (sub /= fb) $ clearOutside out w fb sub
        let r = (out, lin)
        return (r, M.insert (fpResult prim) r results)
  (final, _) <- foldM step (sourceG, M.empty) prims
  res <- toSpace env n False (fst final) (snd final)
  -- Keep the result inside the filter region.
  out <- if res == srcBuf then do b <- newBuf; copyBuf res b n; return b else return res
  let clipR = iboxIntersect fb region
  when (clipR /= fb) $ clearOutside out w fb clipR
  return (Layer fx0 fy0 w h out Nothing Nothing)
  where
    clamp01 :: Double -> Double
    clamp01 v = if v <= 0 then 0 else if v >= 1 then 1 else v
    identityCM = [1,0,0,0,0, 0,1,0,0,0, 0,0,1,0,0, 0,0,0,1,0]

copyBuf :: Buf s -> Buf s -> Int -> ST s ()
copyBuf a b n = let go !i | i >= 4 * n = return ()
                          | otherwise = rdA a i >>= wrA b i >> go (i + 1)
                in go 0

-- Convert between sRGB and linearRGB (premultiplied in, premultiplied out),
-- returning the input itself when no conversion is needed.
toSpace :: Env s -> Int -> Bool -> Buf s -> Bool -> ST s (Buf s)
toSpace _ n want b have
  | want == have = return b
  | otherwise = do
      out <- newArray (0, max 1 (4 * n) - 1) 0
      let f = if want then toLinear else fromLinear
          go !i | i >= n = return ()
                | otherwise = do
                    let j = 4 * i
                    a <- rdA b (j + 3)
                    when (a > 0) $ do
                      r <- rdA b j; g <- rdA b (j + 1); bl <- rdA b (j + 2)
                      let cv v = realToFrac (f (realToFrac (min 1 (v / a)))) * a
                      wrA out j (cv r); wrA out (j + 1) (cv g); wrA out (j + 2) (cv bl)
                      wrA out (j + 3) a
                    go (i + 1)
      go 0
      return out

toLinear :: Double -> Double
toLinear c | c <= 0.04045 = c / 12.92
           | otherwise = ((c + 0.055) / 1.055) ** 2.4

fromLinear :: Double -> Double
fromLinear c | c <= 0.0031308 = c * 12.92
             | otherwise = 1.055 * c ** (1 / 2.4) - 0.055

-- Zero everything outside a sub-box (both in device coordinates).
clearOutside :: Buf s -> Int -> IBox -> IBox -> ST s ()
clearOutside b w (IBox fx0 fy0 fx1 fy1) (IBox sx0 sy0 sx1 sy1) = do
  let h = fy1 - fy0
      zeroR !base !lo !hi = go lo
        where
          go !c | c >= hi = return ()
                | otherwise = do
                    let j = 4 * (base + c)
                    wrA b j 0; wrA b (j + 1) 0; wrA b (j + 2) 0; wrA b (j + 3) 0
                    go (c + 1)
      rows !r
        | r >= h = return ()
        | otherwise = do
            let y = fy0 + r
                base = r * w
            if y < sy0 || y >= sy1
              then zeroR base 0 w
              else do
                zeroR base 0 (max 0 (min w (sx0 - fx0)))
                zeroR base (max 0 (min w (sx1 - fx0))) w
            rows (r + 1)
  rows 0
  where _ = fx1

fillBox :: Buf s -> Int -> IBox -> IBox -> Float -> Float -> Float -> Float -> ST s ()
fillBox b w (IBox fx0 fy0 _ _) (IBox sx0 sy0 sx1 sy1) r g bl a =
  forM_ [sy0 .. sy1 - 1] $ \y -> forM_ [sx0 .. sx1 - 1] $ \x -> do
    let j = 4 * ((y - fy0) * w + (x - fx0))
    wrA b j r; wrA b (j + 1) g; wrA b (j + 2) bl; wrA b (j + 3) a

-- Integer shift: out(x, y) = in(x - dx, y - dy).
shiftBuf :: Buf s -> Buf s -> Int -> Int -> Int -> Int -> ST s ()
shiftBuf a out w h dx dy = rows 0
  where
    !x0 = max 0 dx
    !x1 = min w (w + dx)
    rows !y
      | y >= h = return ()
      | otherwise = do
          let !sy = y - dy
          when (sy >= 0 && sy < h && x0 < x1) $ do
            let !sRow = sy * w - dx
                !dRow = y * w
                cols !x
                  | x >= x1 = return ()
                  | otherwise = do
                      let !s = 4 * (sRow + x); !d = 4 * (dRow + x)
                      rdA a s >>= wrA out d
                      rdA a (s + 1) >>= wrA out (d + 1)
                      rdA a (s + 2) >>= wrA out (d + 2)
                      rdA a (s + 3) >>= wrA out (d + 3)
                      cols (x + 1)
            cols x0
          rows (y + 1)

colorMatrix :: Buf s -> Buf s -> Int -> [Float] -> ST s ()
colorMatrix a out n ms = do
  let mv = listArray (0, 19) (take 20 (ms ++ repeat 0)) :: UArray Int Float
      mm k = atA mv k
      m0 = mm 0; m1 = mm 1; m2 = mm 2; m3 = mm 3; m4 = mm 4
      m5 = mm 5; m6 = mm 6; m7 = mm 7; m8 = mm 8; m9 = mm 9
      m10 = mm 10; m11 = mm 11; m12 = mm 12; m13 = mm 13; m14 = mm 14
      m15 = mm 15; m16 = mm 16; m17 = mm 17; m18 = mm 18; m19 = mm 19
      cl v = if v < 0 then 0 else if v > 1 then 1 else v
      go !i | i >= n = return ()
            | otherwise = do
                let j = 4 * i
                pa <- rdA a (j + 3)
                pr <- rdA a j; pg <- rdA a (j + 1); pb <- rdA a (j + 2)
                let ua = if pa > 0 then 1 / pa else 0
                    r = cl (pr * ua); g = cl (pg * ua); b = cl (pb * ua); al = pa
                    r' = cl (m0 * r + m1 * g + m2 * b + m3 * al + m4)
                    g' = cl (m5 * r + m6 * g + m7 * b + m8 * al + m9)
                    b' = cl (m10 * r + m11 * g + m12 * b + m13 * al + m14)
                    a' = cl (m15 * r + m16 * g + m17 * b + m18 * al + m19)
                wrA out j (r' * a'); wrA out (j + 1) (g' * a')
                wrA out (j + 2) (b' * a'); wrA out (j + 3) a'
                go (i + 1)
  go 0

composite :: CompOp -> Buf s -> Buf s -> Buf s -> Int -> ST s ()
composite op a b out n =
  forM_ [0 .. n - 1] $ \i -> do
    let j = 4 * i
    aa <- rdA a (j + 3)
    ba <- rdA b (j + 3)
    forM_ [0 .. 3] $ \k -> do
      av <- rdA a (j + k)
      bv <- rdA b (j + k)
      let v = case op of
            CompOver -> av + bv * (1 - aa)
            CompIn -> av * ba
            CompOut -> av * (1 - ba)
            CompAtop -> av * ba + bv * (1 - aa)
            CompXor -> av * (1 - ba) + bv * (1 - aa)
            CompArithmetic k1 k2 k3 k4 ->
              let r = realToFrac k1 * av * bv + realToFrac k2 * av + realToFrac k3 * bv + realToFrac k4
              in if r < 0 then 0 else if r > 1 then 1 else r
      wrA out (j + k) v
    case op of
      CompArithmetic {} -> do
        al <- rdA out (j + 3)
        forM_ [0 .. 2] $ \k -> do
          v <- rdA out (j + k)
          when (v > al) $ wrA out (j + k) al
      _ -> return ()

overInto :: Buf s -> Buf s -> Int -> ST s ()
overInto a out n = go 0
  where
    go !i | i >= n = return ()
          | otherwise = do
              let j = 4 * i
              sa <- rdA a (j + 3)
              when (sa > 0) $ do
                let !ia = 1 - sa
                s0 <- rdA a j;       d0 <- rdA out j;       wrA out j       (s0 + d0 * ia)
                s1 <- rdA a (j + 1); d1 <- rdA out (j + 1); wrA out (j + 1) (s1 + d1 * ia)
                s2 <- rdA a (j + 2); d2 <- rdA out (j + 2); wrA out (j + 2) (s2 + d2 * ia)
                d3 <- rdA out (j + 3);                      wrA out (j + 3) (sa + d3 * ia)
              go (i + 1)

------------------------------------------------------------------------------
-- Separable Gaussian blur (4-channel RGBA and 1-channel alpha)

-- | Gaussian blur in place (premultiplied RGBA, @w × h@) with device
-- standard deviations; a zero deviation leaves that axis alone.
blurBuffer :: Buf s -> Int -> Int -> Double -> Double -> ST s ()
blurBuffer b w h sx sy = do
  let longest = max w h
  tmp1 <- newArray (0, max 1 (4 * longest) - 1) 0 :: ST s (Buf s)
  tmp2 <- newArray (0, max 1 (4 * longest) - 1) 0 :: ST s (Buf s)
  when (sx > 0 && w > 1) $
    if sx > 2
      then let rs = filter (> 0) (boxRadii sx)
               rows !y | y >= h = return ()
                       | otherwise = boxLine4 b tmp1 tmp2 (4 * y * w) 4 w rs >> rows (y + 1)
           in when (not (null rs)) $ rows 0
      else let !ker = gaussKernel sx
               rows !y | y >= h = return ()
                       | otherwise = gaussPass4 b tmp1 (4 * y * w) 4 w ker >> rows (y + 1)
           in rows 0
  when (sy > 0 && h > 1) $
    if sy > 2
      then let rs = filter (> 0) (boxRadii sy)
               cols !x | x >= w = return ()
                       | otherwise = boxLine4 b tmp1 tmp2 (4 * x) (4 * w) h rs >> cols (x + 1)
           in when (not (null rs)) $ cols 0
      else let !ker = gaussKernel sy
               cols !x | x >= w = return ()
                       | otherwise = gaussPass4 b tmp1 (4 * x) (4 * w) h ker >> cols (x + 1)
           in cols 0

-- | Gaussian blur in place over a single-channel (@w × h@) float buffer
-- (used by 'FeDropShadow', where only alpha is non-zero).
blurAlpha :: Buf s -> Int -> Int -> Double -> Double -> ST s ()
blurAlpha b w h sx sy = do
  let longest = max w h
  tmp1 <- newArray (0, max 1 longest - 1) 0 :: ST s (Buf s)
  tmp2 <- newArray (0, max 1 longest - 1) 0 :: ST s (Buf s)
  when (sx > 0 && w > 1) $
    if sx > 2
      then let rs = filter (> 0) (boxRadii sx)
               rows !y | y >= h = return ()
                       | otherwise = boxLine1 b tmp1 tmp2 (y * w) 1 w rs >> rows (y + 1)
           in when (not (null rs)) $ rows 0
      else let !ker = gaussKernel sx
               rows !y | y >= h = return ()
                       | otherwise = gaussPass1 b tmp1 (y * w) 1 w ker >> rows (y + 1)
           in rows 0
  when (sy > 0 && h > 1) $
    if sy > 2
      then let rs = filter (> 0) (boxRadii sy)
               cols !x | x >= w = return ()
                       | otherwise = boxLine1 b tmp1 tmp2 x w h rs >> cols (x + 1)
           in when (not (null rs)) $ cols 0
      else let !ker = gaussKernel sy
               cols !x | x >= w = return ()
                       | otherwise = gaussPass1 b tmp1 x w h ker >> cols (x + 1)
           in cols 0

-- The radii of three centred boxes whose successive convolution stands in
-- for a Gaussian of deviation sigma (Kovesi 2010). A box of odd width w
-- is a uniform distribution over w pixels, of variance (w² − 1)/12, and
-- variances add under convolution, so the three widths must satisfy
--
-- >  (w1² − 1) + (w2² − 1) + (w3² − 1) = 12σ²
--
-- Equal widths would each be √(4σ² + 1), which is rarely an odd integer.
-- So take the odd width at or below that, @lo@, and the next odd one up,
-- @hi = lo + 2@, and use @k@ of the first and @3 − k@ of the second, with
-- k solving the equation above:
--
-- >  k = (3(hi² − 1) − 12σ²) / ((hi² − 1) − (lo² − 1))
--
-- rounded to the nearest whole box. The narrow boxes go first (the order
-- does not matter to the result, convolution being commutative).
boxRadii :: Double -> [Int]
boxRadii sigma =
  let want = 12 * sigma * sigma                 -- twelve times the variance wanted
      var12 w = fromIntegral (w * w - 1) :: Double  -- twelve times a width-w box's
      equal = sqrt (want / 3 + 1)
      whole = if equal < 1e9 then floor equal else 1000000000 :: Int
      lo = if even whole then whole - 1 else whole
      hi = lo + 2
      kIdeal = (3 * var12 hi - want) / (var12 hi - var12 lo)
      -- (a deviation too large for the arithmetic gets three wide boxes; the
      -- line is far shorter than any of them by then)
      k = if abs kIdeal < 10 then round kIdeal else 0 :: Int
  in [ w `div` 2 | w <- replicate (max 0 (min 3 k)) lo ++ replicate (3 - max 0 (min 3 k)) hi ]

-- Copy one 4-channel line out to a contiguous scratch row.
loadLine4 :: Buf s -> Buf s -> Int -> Int -> Int -> ST s ()
loadLine4 b tmp !off !stride !len = go 0
  where
    go !i | i >= len = return ()
          | otherwise = do
              let !s = off + i * stride; !d = 4 * i
              rdA b s >>= wrA tmp d
              rdA b (s + 1) >>= wrA tmp (d + 1)
              rdA b (s + 2) >>= wrA tmp (d + 2)
              rdA b (s + 3) >>= wrA tmp (d + 3)
              go (i + 1)

-- Copy one 1-channel line out to a contiguous scratch row.
loadLine1 :: Buf s -> Buf s -> Int -> Int -> Int -> ST s ()
loadLine1 b tmp !off !stride !len = go 0
  where
    go !i | i >= len = return ()
          | otherwise = rdA b (off + i * stride) >>= wrA tmp i >> go (i + 1)

-- Run a list of box-blur radii over one 4-channel line, ping-ponging between
-- contiguous scratch rows so strided column memory is touched only twice.
boxLine4 :: Buf s -> Buf s -> Buf s -> Int -> Int -> Int -> [Int] -> ST s ()
boxLine4 b tmp1 tmp2 !off !stride !len rs = do
  loadLine4 b tmp1 off stride len
  go tmp1 tmp2 rs
  where
    go _ _ [] = return ()
    go src _ [r] = box1D4 src b off stride len r
    go src dst (r : rest) = box1D4 src dst 0 4 len r >> go dst src rest

-- One 4-channel running-sum box pass from contiguous @src@ into strided @dst@.
box1D4 :: Buf s -> Buf s -> Int -> Int -> Int -> Int -> ST s ()
box1D4 src dst !off !stride !len !r = do
  let !inv = 1 / fromIntegral (2 * r + 1) :: Float
      !initEnd = min (len - 1) r
      initSum !i !sr !sg !sb !sa
        | i > initEnd = goLeft 0 sr sg sb sa
        | otherwise = do
            let !j = 4 * i
            !v0 <- rdA src j; !v1 <- rdA src (j + 1); !v2 <- rdA src (j + 2); !v3 <- rdA src (j + 3)
            initSum (i + 1) (sr + v0) (sg + v1) (sb + v2) (sa + v3)
      !leftEnd = min len r
      !midEnd  = len - r - 1
      -- Phase 1: 0 <= i < min len r (i - r < 0, nothing subtracted)
      goLeft !i !sr !sg !sb !sa
        | i >= leftEnd = goMid i sr sg sb sa
        | otherwise = do
            let !o = off + i * stride
            wrA dst o (sr * inv); wrA dst (o + 1) (sg * inv)
            wrA dst (o + 2) (sb * inv); wrA dst (o + 3) (sa * inv)
            let !ia = i + r + 1
            if ia < len
              then do
                let !ja = 4 * ia
                !a0 <- rdA src ja; !a1 <- rdA src (ja + 1); !a2 <- rdA src (ja + 2); !a3 <- rdA src (ja + 3)
                goLeft (i + 1) (sr + a0) (sg + a1) (sb + a2) (sa + a3)
              else goLeft (i + 1) sr sg sb sa
      -- Phase 2: r <= i < len - r - 1 (branchless interior)
      goMid !i !sr !sg !sb !sa
        | i >= midEnd = goRight i sr sg sb sa
        | otherwise = do
            let !o = off + i * stride
            wrA dst o (sr * inv); wrA dst (o + 1) (sg * inv)
            wrA dst (o + 2) (sb * inv); wrA dst (o + 3) (sa * inv)
            let !ja = 4 * (i + r + 1); !jd = 4 * (i - r)
            !a0 <- rdA src ja; !a1 <- rdA src (ja + 1); !a2 <- rdA src (ja + 2); !a3 <- rdA src (ja + 3)
            !d0 <- rdA src jd; !d1 <- rdA src (jd + 1); !d2 <- rdA src (jd + 2); !d3 <- rdA src (jd + 3)
            goMid (i + 1) (sr + a0 - d0) (sg + a1 - d1) (sb + a2 - d2) (sa + a3 - d3)
      -- Phase 3: max r (len - r - 1) <= i < len (i + r + 1 >= len, nothing added)
      goRight !i !sr !sg !sb !sa
        | i >= len = return ()
        | otherwise = do
            let !o = off + i * stride
            wrA dst o (sr * inv); wrA dst (o + 1) (sg * inv)
            wrA dst (o + 2) (sb * inv); wrA dst (o + 3) (sa * inv)
            let !jd = 4 * (i - r)
            !d0 <- rdA src jd; !d1 <- rdA src (jd + 1); !d2 <- rdA src (jd + 2); !d3 <- rdA src (jd + 3)
            goRight (i + 1) (sr - d0) (sg - d1) (sb - d2) (sa - d3)
  initSum 0 0 0 0 0

-- Run a list of box-blur radii over one 1-channel line, ping-ponging between
-- contiguous scratch rows.
boxLine1 :: Buf s -> Buf s -> Buf s -> Int -> Int -> Int -> [Int] -> ST s ()
boxLine1 b tmp1 tmp2 !off !stride !len rs = do
  loadLine1 b tmp1 off stride len
  go tmp1 tmp2 rs
  where
    go _ _ [] = return ()
    go src _ [r] = box1D1 src b off stride len r
    go src dst (r : rest) = box1D1 src dst 0 1 len r >> go dst src rest

-- One 1-channel running-sum box pass from contiguous @src@ into strided @dst@.
box1D1 :: Buf s -> Buf s -> Int -> Int -> Int -> Int -> ST s ()
box1D1 src dst !off !stride !len !r = do
  let !inv = 1 / fromIntegral (2 * r + 1) :: Float
      !initEnd = min (len - 1) r
      initSum !i !s
        | i > initEnd = goLeft 0 s
        | otherwise = do !v <- rdA src i; initSum (i + 1) (s + v)
      !leftEnd = min len r
      !midEnd  = len - r - 1
      goLeft !i !s
        | i >= leftEnd = goMid i s
        | otherwise = do
            wrA dst (off + i * stride) (s * inv)
            let !ia = i + r + 1
            if ia < len
              then do !a <- rdA src ia; goLeft (i + 1) (s + a)
              else goLeft (i + 1) s
      goMid !i !s
        | i >= midEnd = goRight i s
        | otherwise = do
            wrA dst (off + i * stride) (s * inv)
            !a <- rdA src (i + r + 1)
            !d <- rdA src (i - r)
            goMid (i + 1) (s + a - d)
      goRight !i !s
        | i >= len = return ()
        | otherwise = do
            wrA dst (off + i * stride) (s * inv)
            !d <- rdA src (i - r)
            goRight (i + 1) (s - d)
  initSum 0 0

-- Normalised Gaussian weights, radius ceil(3σ).
gaussKernel :: Double -> UArray Int Float
gaussKernel sigma =
  let r = max 1 (ceiling (3 * sigma)) :: Int
      ws = [ exp (-(fromIntegral (i * i)) / (2 * sigma * sigma)) | i <- [-r .. r] ] :: [Double]
      tot = sum ws
  in listArray (0, 2 * r) (map (\v -> realToFrac (v / tot)) ws)

gaussPass4 :: Buf s -> Buf s -> Int -> Int -> Int -> UArray Int Float -> ST s ()
gaussPass4 b tmp !off !stride !len ker = do
  loadLine4 b tmp off stride len
  let !r = (numElements ker - 1) `div` 2
      px !i
        | i >= len = return ()
        | otherwise = do
            let !lo = max (-r) (-i); !hi = min r (len - 1 - i)
                acc !d !sr !sg !sb !sa
                  | d > hi = do
                      let !o = off + i * stride
                      wrA b o sr
                      wrA b (o + 1) sg
                      wrA b (o + 2) sb
                      wrA b (o + 3) sa
                  | otherwise = do
                      let !wt = atA ker (d + r); !j = 4 * (i + d)
                      !vr <- rdA tmp j
                      !vg <- rdA tmp (j + 1)
                      !vb <- rdA tmp (j + 2)
                      !va <- rdA tmp (j + 3)
                      acc (d + 1) (sr + vr * wt) (sg + vg * wt) (sb + vb * wt) (sa + va * wt)
            acc lo 0 0 0 0
            px (i + 1)
  px 0

gaussPass1 :: Buf s -> Buf s -> Int -> Int -> Int -> UArray Int Float -> ST s ()
gaussPass1 b tmp !off !stride !len ker = do
  loadLine1 b tmp off stride len
  let !r = (numElements ker - 1) `div` 2
      px !i
        | i >= len = return ()
        | otherwise = do
            let !lo = max (-r) (-i); !hi = min r (len - 1 - i)
                acc !d !sa
                  | d > hi = wrA b (off + i * stride) sa
                  | otherwise = do
                      let !wt = atA ker (d + r)
                      !va <- rdA tmp (i + d)
                      acc (d + 1) (sa + va * wt)
            acc lo 0
            px (i + 1)
  px 0
