{-# LANGUAGE BangPatterns #-}
-- | Streaming area-averaging image reduction for the rasteriser and the PDF
-- renderer ('prescaleRGBA', 'prescaleMask'); re-exported by "Cmedit.Raster".
--
-- __A safe point per source row.__ The loops allocate nothing, so without
-- one a 12-megapixel picture (a scanned PDF page reduced to its page cap)
-- ran for a few hundred milliseconds without a heap check: every other
-- thread waited that long at the next collection (the folder view's keys
-- behind a document thumbnail, plan 0050 section 4a) and a kill could not
-- land. 'rowSafePoint' allocates a few bytes, so the heap check before it
-- lets the scheduler in: a pending collection, the timer's context switch,
-- an asynchronous exception. It does not give the timeslice away: an
-- explicit 'yield' per row did, and with another busy thread on the same
-- capability (jobs are pinned, @-qm@) the prescale advanced one row per
-- competitor timeslice (4 ms alone, 6 s beside one competitor; a scanned
-- page in the PDF view 0.65 s alone, 244 s beside one). Building the module
-- with @-fno-omit-yields@ instead puts a heap check in every inner loop
-- and made that page 20% slower alone (plan 0050, "Section 4 review fixes").
module Cmedit.RasterPrescale
  ( prescaleRGBA
  , prescaleMask
  ) where

import Control.Monad (forM_)
import Control.Monad.ST (ST, runST)
import Control.Monad.ST.Unsafe (unsafeIOToST)
import Data.IORef (newIORef)
import Data.Array.Base (unsafeFreeze, STUArray(..))
import Data.Array.ST (newArray)
import Data.Array.Unboxed (UArray)
import Data.Bits (shiftR, (.&.))
import Data.Word (Word8)

import Cmedit.RasterCore (rdA, wrA, atA, rgbaWord)

-- | Exact area-averaging box filter from @w × h@ to @w' × h'@ (each no
-- larger), straight RGBA bytes in and out, averaged premultiplied.
--
-- __Memory is independent of the source size.__ The obvious separable
-- filter keeps its horizontal pass, @w' × h@ floats, and for a 36 MP photo
-- on a page that was more than the whole render's memory cap, so the photo
-- was refused. This streams instead: each output row is built from the
-- source rows it covers, each reduced horizontally into one reusable row
-- and accumulated, so the live state is the result plus two rows. A source
-- row straddling two output rows is reduced twice, which costs @h'@ extra
-- rows out of @h@. The result is stored as 8-bit straight RGBA (a quarter
-- of the float texture's memory, and sampled exactly like a decoded image).
--
-- __It is also fast:__ a span's interior pixels have weight 1, so they are
-- summed in integers (premultiplied by an integer multiply), and only the
-- two edge pixels of each span take fractional weights.
prescaleRGBA :: Int -> Int -> UArray Int Word8 -> Int -> Int -> UArray Int Word8
prescaleRGBA w h px w' h' = runST $ do
  out <- newArray (0, max 1 (4 * w' * h') - 1) 0 :: ST s (STUArray s Int Word8)
  hrow <- newArray (0, 4 * w' + 3) 0 :: ST s (STUArray s Int Int)
  acc <- newArray (0, 4 * w' + 3) 0 :: ST s (STUArray s Int Int)
  let sx = fromIntegral w / fromIntegral w' :: Double
      sy = fromIntegral h / fromIntegral h' :: Double
  -- Column spans are the same for every row: computed once.
  (spanI, spanW) <- columnSpans w w'
  let -- One source row, reduced to w' premultiplied columns (unnormalised,
      -- in 1/256ths of a texel's weight).
      reduceRow !y = do
        let rowBase = y * w
            col !j
              | j >= w' = return ()
              | otherwise = do
                  let i0 = atA spanI (2 * j); i1 = atA spanI (2 * j + 1)
                      wl = atA spanW (2 * j); wr = atA spanW (2 * j + 1)
                      o = 4 * j
                      -- interior pixels: integer sums, written once at the end
                      inner !k !e !r !g !b !a
                        | k >= e = do
                            let vl = rgbaWord px (rowBase + i0); vr = rgbaWord px (rowBase + i1)
                                la = fromIntegral (vl `shiftR` 24) :: Int
                                ra = fromIntegral (vr `shiftR` 24) :: Int
                                edge sh = wl * (fromIntegral ((vl `shiftR` sh) .&. 0xff) * la)
                                          + wr * (fromIntegral ((vr `shiftR` sh) .&. 0xff) * ra)
                            wrA hrow o (r * 256 + edge 0)
                            wrA hrow (o + 1) (g * 256 + edge 8)
                            wrA hrow (o + 2) (b * 256 + edge 16)
                            wrA hrow (o + 3) (a * 256 + wl * la + wr * ra)
                            col (j + 1)
                        | otherwise = do
                            let v = rgbaWord px k
                                al = fromIntegral (v `shiftR` 24) :: Int
                                ch sh = fromIntegral ((v `shiftR` sh) .&. 0xff) * al
                            inner (k + 1) e (r + ch 0) (g + ch 8) (b + ch 16) (a + al)
                  if i1 > i0 + 1
                    then inner (rowBase + i0 + 1) (rowBase + i1) 0 0 0 0
                    else inner 0 0 0 0 0 0
        col 0
      addRow !wt = let go !k | k >= 4 * w' = return ()
                                | otherwise = do
                                    v <- rdA hrow k
                                    o <- rdA acc k
                                    wrA acc k (o + v * wt)
                                    go (k + 1)
                   in go 0
      clear = let go !k | k >= 4 * w' = return ()
                        | otherwise = wrA acc k 0 >> go (k + 1)
              in go 0
      -- Sums of channel × alpha and of alpha, each in 1/65536ths of a
      -- texel's weight, over an area of sx·sy texels → straight bytes:
      -- alpha is its mean, a channel its sum over alpha's.
      emit !j = do
        let norm = 1 / (sx * sy * 65536)
            go !c
              | c >= w' = return ()
              | otherwise = do
                  let o = 4 * c
                  a <- rdA acc (o + 3)
                  let al = fromIntegral a * norm                -- alpha in [0, 255]
                      ob = 4 * (j * w' + c)
                      b8 v = let r = truncate (v + 0.5) :: Int in fromIntegral (max 0 (min 255 r)) :: Word8
                  if al < 0.5 then go (c + 1) else do
                    r <- rdA acc o
                    g <- rdA acc (o + 1)
                    b <- rdA acc (o + 2)
                    let k = 1 / fromIntegral a :: Double     -- straight = premult / alpha
                    wrA out ob (b8 (fromIntegral r * k))
                    wrA out (ob + 1) (b8 (fromIntegral g * k))
                    wrA out (ob + 2) (b8 (fromIntegral b * k))
                    wrA out (ob + 3) (b8 al)
                    go (c + 1)
        go 0
      rowsOut !j
        | j >= h' = return ()
        | otherwise = do
            let ya = fromIntegral j * sy; yb = ya + sy
                r0 = min (h - 1) (floor ya) :: Int
                r1 = min (h - 1) (max r0 (ceiling yb - 1)) :: Int
                srcRows !r
                  | r > r1 = return ()
                  | otherwise = do
                      rowSafePoint
                      reduceRow r
                      addRow (fixed (min (fromIntegral r + 1) yb - max (fromIntegral r) ya))
                      srcRows (r + 1)
            clear
            srcRows r0
            emit j
            rowsOut (j + 1)
  rowsOut 0
  unsafeFreeze out


-- A fractional weight as 1/256ths. Edge weights are at most one texel and
-- a whole span at most the reduction factor, so the sums stay far inside an
-- Int; an eighth of a percent of an edge texel is below what 8-bit output
-- can show.
fixed :: Double -> Int
fixed v = round (v * 256)
{-# INLINE fixed #-}

-- The source span of each output column when @w@ texels are box-averaged
-- down to @w'@: first and last texel, and the fractional weights of those
-- two in 1/256ths (the texels between them weigh 1).
columnSpans :: Int -> Int -> ST s (UArray Int Int, UArray Int Int)
columnSpans w w' = do
  is <- newArray (0, max 1 (2 * w') - 1) 0 :: ST s (STUArray s Int Int)
  ws <- newArray (0, max 1 (2 * w') - 1) 0 :: ST s (STUArray s Int Int)
  let sx = fromIntegral w / fromIntegral w' :: Double
  forM_ [0 .. w' - 1] $ \j -> do
    let xa = fromIntegral j * sx; xb = xa + sx
        i0 = min (w - 1) (floor xa) :: Int
        i1 = min (w - 1) (max i0 (ceiling xb - 1)) :: Int
    wrA is (2 * j) i0
    wrA is (2 * j + 1) i1
    wrA ws (2 * j) (fixed (if i1 > i0 then fromIntegral (i0 + 1) - xa else sx))
    wrA ws (2 * j + 1) (fixed (if i1 > i0 then xb - fromIntegral i1 else 0))
  a <- unsafeFreeze is
  b <- unsafeFreeze ws
  return (a, b)

-- | The same for a single-channel mask (bytes in, bytes out), streamed the
-- same way.
prescaleMask :: Int -> Int -> UArray Int Word8 -> Int -> Int -> UArray Int Word8
prescaleMask w h px w' h' = runST $ do
  out <- newArray (0, max 1 (w' * h') - 1) 0 :: ST s (STUArray s Int Word8)
  hrow <- newArray (0, w' + 1) 0 :: ST s (STUArray s Int Double)
  acc <- newArray (0, w' + 1) 0 :: ST s (STUArray s Int Double)
  let sx = fromIntegral w / fromIntegral w' :: Double
      sy = fromIntegral h / fromIntegral h' :: Double
  (spanI, spanW) <- columnSpans w w'
  let reduceRow !y = do
        let rowBase = y * w
            col !j
              | j >= w' = return ()
              | otherwise = do
                  let i0 = atA spanI (2 * j); i1 = atA spanI (2 * j + 1)
                      wl = fromIntegral (atA spanW (2 * j)) / 256 :: Double
                      wr = fromIntegral (atA spanW (2 * j + 1)) / 256 :: Double
                      at i = fromIntegral (atA px (rowBase + i)) :: Int
                      inner !i !s | i >= i1 = s
                                  | otherwise = inner (i + 1) (s + at i)
                      mid = if i1 > i0 + 1 then inner (i0 + 1) 0 else 0
                  wrA hrow j (fromIntegral mid + wl * fromIntegral (at i0) + wr * fromIntegral (at i1))
                  col (j + 1)
        col 0
      rowsOut !j
        | j >= h' = return ()
        | otherwise = do
            let ya = fromIntegral j * sy; yb = ya + sy
                r0 = min (h - 1) (floor ya) :: Int
                r1 = min (h - 1) (max r0 (ceiling yb - 1)) :: Int
                srcRows !r
                  | r > r1 = return ()
                  | otherwise = do
                      rowSafePoint
                      reduceRow r
                      let wt = min (fromIntegral r + 1) yb - max (fromIntegral r) ya
                          go !c | c >= w' = return ()
                                | otherwise = do
                                    v <- rdA hrow c
                                    o <- rdA acc c
                                    wrA acc c (o + v * wt)
                                    go (c + 1)
                      go 0
                      srcRows (r + 1)
                clear !c | c >= w' = return ()
                         | otherwise = wrA acc c 0 >> clear (c + 1)
                emit !c | c >= w' = return ()
                        | otherwise = do
                            v <- rdA acc c
                            let r = truncate (v / (sx * sy) + 0.5) :: Int
                            wrA out (j * w' + c) (fromIntegral (max 0 (min 255 r)))
                            emit (c + 1)
            clear 0
            srcRows r0
            emit 0
            rowsOut (j + 1)
  rowsOut 0
  unsafeFreeze out

-- | A safe point (see the module header): one tiny allocation, so its heap
-- check lets the scheduler in without giving the timeslice away. NOINLINE
-- so the allocation, and with it the check, cannot be optimised out of the
-- caller's loop.
rowSafePoint :: ST s ()
rowSafePoint = unsafeIOToST (newIORef () >>= \r -> r `seq` pure ())
{-# NOINLINE rowSafePoint #-}
