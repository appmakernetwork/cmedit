{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Thumbnails for the graphical folder view (plan 0047): a picture file
-- reduced to fit a small pixel box, read and decoded as little as each
-- format allows.
--
-- A dispatcher over the decoders in "Cmedit.Image", "Cmedit.Svg" and
-- "Cmedit.VecView", so it is a cold module (the loops it drives are theirs).
-- Per format:
--
-- * JPEG: decoded at the coarsest DCT scale (1/8, 1/4, 1/2) still at least
--   the thumbnail's size ('Image.decodeJPEGThumb'); at 1/8 a block is its
--   DC term, and a progressive file's luma AC scans are not even read.
--   Upright (EXIF orientation applied).
-- * PNG: an interlaced (Adam7) file's first pass is a free 1/8 picture at
--   the front of the stream, so only that much is inflated (and, from a
--   file, read). Otherwise the whole decode, which is unavoidable (every
--   row is filtered against the one above it), but from a file the IDAT
--   payloads are read lazily as the inflate consumes them, so the file is
--   never resident beside the decoded picture.
-- * BMP (uncompressed) and binary Netpbm (P4, P5, P6): only the rows the
--   sampler needs are read ('thumbnailFile' seeks to them; nothing is
--   decoded at full size), a few points per output pixel averaged.
-- * GIF (first frame), WebP, JPEG XL, ASCII Netpbm, compressed BMP:
--   'Image.decodeImage' then a box reduction. None of them has a cheaper
--   reduced decode in this code base.
-- * SVG / .svgz: parsed once and rasterised straight at the thumbnail size
--   ('VecView.rasterVecWith'), with the vector picture filling the box.
--
-- Output is straight (not premultiplied) RGBA, what "Cmedit.Gfx" sends.
-- Hostile input: every decoder's own bounds apply, the file read is capped
-- ('maxThumbFileBytes'), the sampler's reads are bounded by the box, and a
-- malformed file is a 'Left'. 'thumbnailFile' also turns any synchronous
-- exception into a 'Left' and forces the whole result on the calling thread,
-- so a background job gets a finished thumbnail or an error, never a thunk.
-- No parallel workers are started here; the JPEG and PNG decoders may use
-- their own ('JxlPar.parOrdered', only with more than one capability).
module Cmedit.Thumb
  ( Thumb(..)
  , thumbnailBytes
  , thumbnailBytesWith
  , thumbnailFile
  , thumbnailFileWith
  , thumbnailable
  , thumbFit, resizeRGBA
  , maxThumbFileBytes
  , maxThumbBox
    -- * Exposed for the tests
  , jpegDC8
  , jpegBandsDCWith
  , exifThumbBytes
  ) where

import Control.Exception (SomeException, SomeAsyncException, evaluate, fromException, throwIO, try)
import Control.Monad (forM_, when)
import Control.Monad.ST (ST, runST)
import Data.Array.ST (STUArray, newArray, runSTUArray, writeArray)
import Data.Array.Unsafe (unsafeFreeze)
import Data.Array.Unboxed (UArray, bounds, listArray)
import Data.Array.Base (unsafeAt)
import Data.Bits ((.&.), (.|.), shiftL, shiftR, testBit)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BSU
import Data.Char (toLower)
import Data.Functor.Identity (Identity(..))
import Data.IORef (modifyIORef', newIORef, readIORef, writeIORef)
import Data.Maybe (fromMaybe, isJust, listToMaybe)
import Data.Word (Word8)
import Foreign.Storable (pokeByteOff)
import System.Directory (canonicalizePath)
import System.FilePath (takeExtension)
import System.IO (Handle, IOMode(ReadMode), SeekMode(AbsoluteSeek), hFileSize, hSeek, withBinaryFile)
import System.IO.Unsafe (unsafeInterleaveIO, unsafePerformIO)

import Cmedit.Geom (Rect(..))
import Cmedit.Image
  ( Image(..), decodeImage, decodeJPEGStored, decodeJPEGThumb, decodePNGParts, pngParRetry, pngParts
  , jpegDims, jpegOrientation, jpegStoredDims, maxDim, maxPixels, reduceImage, scaleRGBA, sniffImage )
import Cmedit.JxlPar (parOrderedResumable, parWorkers)
import Cmedit.Inflate (inflateIntoSegs)
import Cmedit.Scene (Scene(..))
import Cmedit.Svg (SvgEnv(..), defaultSvgEnv, parseSvg, sniffSvg)
import Cmedit.Term (EntryStat(..), statEntry)
import Cmedit.VecView (imageRGBA, rasterVecWith, vecDims, maxVecRasterPixels)

-- | A thumbnail: @thW x thH@ straight RGBA pixels (@4 * thW * thH@ bytes),
-- the source picture's size (upright, for a turned JPEG; an SVG's own
-- extent, rounded) and its format name ('Image.sniffImage''s, or @"SVG"@).
data Thumb = Thumb
  { thW, thH       :: !Int
  , thRGBA         :: !BS.ByteString
  , thSrcW, thSrcH :: !Int
  , thFormat       :: !String
  }

instance Show Thumb where
  show t = "Thumb " ++ show (thW t) ++ "x" ++ show (thH t) ++ " of "
           ++ thFormat t ++ " " ++ show (thSrcW t) ++ "x" ++ show (thSrcH t)

-- | The most bytes 'thumbnailFile' reads into memory. Above it a file is
-- refused, except where only sampled rows are read (BMP, binary Netpbm),
-- which costs the same at any file size. The editor opens nothing larger
-- than 100 MiB ('EditorState.maxOpenBytes'); a little over that, so every
-- picture the editor can open has a thumbnail.
maxThumbFileBytes :: Integer
maxThumbFileBytes = 128 * 1024 * 1024

-- | The largest thumbnail side: a larger box is clamped to it. Keeps every
-- reduction bounded whatever a caller asks for. The folder view's tiles ask
-- for at most 192 pixels; Quick Look (plan 0050, section 4a) asks for its
-- panel, at most 'Cmedit.QuickLook.maxQLBoxSide'. An SVG raster is held to
-- 'VecView.maxVecRasterPixels' besides ('svgThumb').
maxThumbBox :: Int
maxThumbBox = 4096

-- | Worth asking for a thumbnail? A cheap test of the extension, for the
-- formats this module reads ('thumbnailBytes' itself goes by content).
thumbnailable :: FilePath -> Bool
thumbnailable p = map toLower (takeExtension p) `elem`
  [ ".png", ".jpg", ".jpeg", ".jpe", ".jfif", ".gif", ".bmp", ".dib", ".webp", ".jxl"
  , ".ppm", ".pgm", ".pbm", ".pnm", ".svg", ".svgz" ]

-- | The size a @sw x sh@ picture is shown at in a @bw x bh@ box: aspect kept,
-- never larger than the source, never smaller than 1x1, never outside the box.
thumbFit :: Int -> Int -> Int -> Int -> (Int, Int)
thumbFit bw bh sw sh = fitScale False bw bh (fromIntegral (max 1 sw)) (fromIntegral (max 1 sh))

-- Fit (w, h) into the box, aspect kept; up-scaling only when @grow@.
fitScale :: Bool -> Int -> Int -> Double -> Double -> (Int, Int)
fitScale grow bw0 bh0 w h =
  let bw = clampBox bw0; bh = clampBox bh0
      k0 = min (fromIntegral bw / w) (fromIntegral bh / h)
      k = if grow then k0 else min 1 k0
      side v b = max 1 (min b (round (v * k)))
  in (side w bw, side h bh)

clampBox :: Int -> Int
clampBox = max 1 . min maxThumbBox

------------------------------------------------------------------------------
-- Pure entry points

-- | A thumbnail of a picture file's bytes, fitting a @maxW x maxH@ box (each
-- side clamped to 1 .. 'maxThumbBox'). The path is only a hint: an SVG is
-- recognised by its @.svg@/@.svgz@ extension or by its content. SVG text is
-- drawn without fonts here; see 'thumbnailBytesWith'.
thumbnailBytes :: Int -> Int -> FilePath -> BS.ByteString -> Either String Thumb
thumbnailBytes = thumbnailBytesWith svgEnv

-- | The external-reference-free SVG environment: an @<image href>@ to a
-- file is not followed (a thumbnail reads one file).
svgEnv :: SvgEnv
svgEnv = defaultSvgEnv { seResolve = const Nothing }

-- | 'thumbnailBytes' with the SVG environment given (its fonts; set
-- 'seResolve' to @const Nothing@ unless external images are wanted).
thumbnailBytesWith :: SvgEnv -> Int -> Int -> FilePath -> BS.ByteString -> Either String Thumb
thumbnailBytesWith env bw0 bh0 path bs =
  let bw = clampBox bw0; bh = clampBox bh0 in
  case sniffImage bs of
    Just "JPEG" -> jpegThumb bw bh bs
    Just "PNG"  -> pngParts bs >>= pngThumb True bw bh
    Just fmt | fmt == "BMP" || fmt == "PNM"
             , Right r <- rasterHeader bs (BS.length bs) ->
                 Right (runIdentity (sampleThumb r bw bh fmt (\o n -> Identity (BS.take n (BS.drop o bs)))))
    Just fmt -> decodedThumb bw bh fmt (decodeImage bs)
    Nothing
      | isSvgName path || sniffSvg bs -> svgThumb env bw bh bs
      | otherwise -> Left "not a picture"

isSvgName :: FilePath -> Bool
isSvgName p = map toLower (takeExtension p) `elem` [".svg", ".svgz"]

-- A decoded picture reduced to fit the box.
decodedThumb :: Int -> Int -> String -> Either String Image -> Either String Thumb
decodedThumb bw bh fmt dec = do
  img <- dec
  let (tw, th) = thumbFit bw bh (imgW img) (imgH img)
  pure (Thumb tw th (shrink img tw th) (imgW img) (imgH img) fmt)

-- | Box-reduce a picture to exactly @tw x th@ (at most its own size): an
-- integer pre-reduction by 'reduceImage' (one word read per pixel, the
-- fastest pass over a large picture) to within twice the target, then
-- 'scaleRGBA''s exact area average for the rest.
shrink :: Image -> Int -> Int -> BS.ByteString
shrink img tw th =
  let k = min 16 (min (imgW img `div` (2 * tw)) (imgH img `div` (2 * th)))
      img' = if k >= 2 then reduceImage k img else img
  in scaleRGBA img' (0, 0, imgW img', imgH img') tw th

------------------------------------------------------------------------------
-- JPEG

-- | A JPEG thumbnail from its EXIF thumbnail alone ('exifThumb'), from the
-- file's first bytes (the frame header must be among them).
jpegExifThumb :: Int -> Int -> BS.ByteString -> Maybe Thumb
jpegExifThumb bw bh hd = do
  (sw, sh) <- jpegDims hd
  when (sw <= 0 || sh <= 0) Nothing
  let (tw, th) = thumbFit bw bh sw sh
  px <- exifThumb hd tw th
  pure (Thumb tw th px sw sh "JPEG")

-- | How much of a JPEG is read for its headers: an EXIF segment is at most
-- 64 KiB, and an ICC profile or maker notes may come before the frame header.
jpegHeadBytes :: Integer
jpegHeadBytes = 256 * 1024

jpegThumb :: Int -> Int -> BS.ByteString -> Either String Thumb
jpegThumb bw bh bs = do
  (sw, sh) <- maybe (Left "JPEG missing frame header") Right (jpegDims bs)
  when (sw <= 0 || sh <= 0) $ Left "image has zero or negative dimensions"
  let (tw, th) = thumbFit bw bh sw sh
  case exifThumb bs tw th of
    Just px -> pure (Thumb tw th px sw sh "JPEG")
    Nothing -> do
      let -- The coarsest DCT scale whose picture still covers the thumbnail.
          den = head ([ d | d <- [8, 4, 2], ceilDiv sw d >= tw, ceilDiv sh d >= th ] ++ [1])
      img <- if den == 8 then jpegDC8 bs else decodeJPEGThumb den bs
      pure (Thumb tw th (shrink img tw th) sw sh "JPEG")

ceilDiv :: Int -> Int -> Int
ceilDiv a b = (a + b - 1) `div` b

------------------------------------------------------------------------------
-- JPEG: the EXIF thumbnail

-- | The picture a camera or phone embeds in its EXIF block (IFD1's
-- JPEGInterchangeFormat, typically 160x120), when it is good enough for a
-- @tw x th@ thumbnail: its picture area (after trimming black letterbox or
-- pillarbox bars, which cameras add to a 4:3 thumbnail of a 3:2 or 16:9
-- photo) has the main picture's aspect within 2%, and is at least 80% of
-- the thumbnail's size per side (a little enlargement is invisible at
-- tile size). Turned by the main picture's orientation. 'Nothing' on any
-- doubt: then the main picture is decoded.
exifThumb :: BS.ByteString -> Int -> Int -> Maybe BS.ByteString
exifThumb bs tw th = do
  emb <- exifThumbBytes bs
  (mw, mh) <- jpegStoredDims bs
  -- Sized before it is decoded: 64 KiB can declare a 40-megapixel frame.
  (ew0, eh0) <- jpegStoredDims emb
  when (ew0 < 1 || eh0 < 1 || ew0 > maxExifThumbSide || eh0 > maxExifThumbSide || mw < 1 || mh < 1) Nothing
  img <- either (const Nothing) Just (decodeJPEGStored 1 emb)
  (cx, cy, cw, ch) <- letterboxCrop img (fromIntegral mw / fromIntegral mh)
  let o = jpegOrientation bs
      (uw, uh) = if o >= 5 && o <= 8 then (ch, cw) else (cw, ch)
  when (4 * tw > 5 * uw + 4 || 4 * th > 5 * uh + 4) Nothing
  let cropped = cropRGBA img cx cy cw ch
      turned = turnRGBA o cw ch cropped
  pure (resizeRGBA turned uw uh tw th)

-- | The bytes of IFD1's JPEG thumbnail, from the first @Exif@ APP1 before
-- the first scan. Every offset is checked against the segment; at most
-- 'maxExifIfdEntries' entries a directory, and the picture must be a JPEG
-- (SOI) of at most 64 KiB, which a segment cannot exceed anyway.
exifThumbBytes :: BS.ByteString -> Maybe BS.ByteString
exifThumbBytes bs = findApp1 2
  where
    n = BS.length bs
    findApp1 p
      | p + 4 > n || at bs p /= 0xFF = Nothing
      | m == 0xFF = findApp1 (p + 1)
      | m == 0xD8 || (m >= 0xD0 && m <= 0xD7) = findApp1 (p + 2)
      | m == 0xDA || m == 0xD9 = Nothing
      | m == 0xE1 && BS.take 6 (BS.drop (p + 4) bs) == "Exif\0\0" =
          tiff (BS.take (len - 8) (BS.drop (p + 10) bs))
      | otherwise = findApp1 (p + 2 + len)
      where m = at bs (p + 1)
            len = be16 bs (p + 2)
    tiff t = do
      big <- case BS.take 2 t of
        "II" -> Just False
        "MM" -> Just True
        _ -> Nothing
      let u16 i = if big then be16 t i else le16 t i
          u32 i = if big then be32 t i else le32 t i
          tl = BS.length t
          -- (tag, type, count, value-or-offset field position)
          ifd o
            | o < 8 || o + 2 > tl = Nothing
            | otherwise =
                let cnt = u16 o
                in if cnt > maxExifIfdEntries || o + 2 + 12 * cnt + 4 > tl then Nothing
                   else Just ([ (u16 e, u16 (e + 2), u32 (e + 4), e + 8) | k <- [0 .. cnt - 1], let e = o + 2 + 12 * k ]
                             , u32 (o + 2 + 12 * cnt))
          value (_, ty, c, f)
            | c /= 1 = Nothing
            | ty == 4 = Just (u32 f)
            | ty == 3 = Just (u16 f)
            | otherwise = Nothing
      when (u16 2 /= 42) Nothing
      (_, next) <- ifd (u32 4)
      (es, _) <- ifd next
      let tag k = [ e | e@(t', _, _, _) <- es, t' == k ]
      off <- listToMaybe (tag 0x0201) >>= value
      len <- listToMaybe (tag 0x0202) >>= value
      case listToMaybe (tag 0x0103) >>= value of
        Just c | c /= 6 -> Nothing
        _ -> Just ()
      when (off < 8 || len < 4 || len > 65536 || off + len > tl) Nothing
      let j = BS.take len (BS.drop off t)
      when (BS.take 2 j /= BS.pack [0xFF, 0xD8]) Nothing
      pure j

-- | The largest embedded thumbnail decoded (EXIF says 160x120; phones store
-- up to 512x384).
maxExifThumbSide :: Int
maxExifThumbSide = 1024

-- | Most entries read from one EXIF directory (a real IFD0 has a few dozen).
maxExifIfdEntries :: Int
maxExifIfdEntries = 512

-- | The picture area of an embedded thumbnail whose main picture has aspect
-- @a@ (width / height): the whole of it when its aspect is within 2%,
-- otherwise the part between black bars along the long sides, when bars of
-- the expected total thickness (within a pixel) are there and dark.
letterboxCrop :: Image -> Double -> Maybe (Int, Int, Int, Int)
letterboxCrop img a
  | close (fromIntegral w / fromIntegral h) = Just (0, 0, w, h)
  | fromIntegral w / fromIntegral h < a =
      -- Wider picture in a taller box: bars above and below.
      trim (\y -> darkRun [ (x, y) | x <- [0 .. w - 1] ]) h (fromIntegral w / a)
        >>= \(t, b) -> Just (0, t, w, h - t - b)
  | otherwise =
      trim (\x -> darkRun [ (x, y) | y <- [0 .. h - 1] ]) w (fromIntegral h * a)
        >>= \(l, r) -> Just (l, 0, w - l - r, h)
  where
    w = imgW img; h = imgH img
    close r = abs (r - a) <= 0.02 * a
    px = imgPix img
    darkRun pts = all (\(x, y) -> let o = 4 * (y * w + x)
                                  in maximum [ px `unsafeAt` (o + c) | c <- [0, 1, 2] ] <= 40) pts
    -- Bars along one axis of length @len@ around content @want@ long.
    trim dark len want =
      let excess = fromIntegral len - want :: Double
          lim = ceiling excess + 1
          t = length (takeWhile dark (take lim [0 ..]))
          b = length (takeWhile dark (take lim [len - 1, len - 2 ..]))
          kept = len - t - b
      in if excess < 1 || abs (fromIntegral (t + b) - excess) > 1.5 || kept < 1
            || not (close' kept) then Nothing else Just (t, b)
      where close' k = abs (fromIntegral k - want) <= max 1.5 (0.02 * want)

cropRGBA :: Image -> Int -> Int -> Int -> Int -> BS.ByteString
cropRGBA img x0 y0 cw ch = BI.unsafeCreate (cw * ch * 4) $ \p ->
  forM_ [0 .. ch - 1] $ \y -> forM_ [0 .. cw * 4 - 1] $ \i ->
    pokeByteOff p (y * cw * 4 + i) (imgPix img `unsafeAt` (((y0 + y) * imgW img + x0) * 4 + i))

-- | A stored @w x h@ RGBA picture turned upright by EXIF orientation @o@
-- (2 to 8; anything else is as stored), as 'Image.decodeJPEG' turns one.
turnRGBA :: Int -> Int -> Int -> BS.ByteString -> BS.ByteString
turnRGBA o w h src
  | o < 2 || o > 8 = src
  | otherwise = BI.unsafeCreate (w * h * 4) $ \p ->
      forM_ [0 .. oh - 1] $ \y -> forM_ [0 .. ow - 1] $ \x -> do
        let (sx, sy) = turnSrc o w h x y
            s = 4 * (sy * w + sx); d = 4 * (y * ow + x)
        forM_ [0 .. 3] $ \c -> pokeByteOff p (d + c) (BSU.unsafeIndex src (s + c))
  where (ow, oh) = if o >= 5 then (h, w) else (w, h)

-- The stored pixel upright pixel (x, y) shows, for a stored w x h picture.
turnSrc :: Int -> Int -> Int -> Int -> Int -> (Int, Int)
turnSrc o w h x y = case o of
  2 -> (w - 1 - x, y)
  3 -> (w - 1 - x, h - 1 - y)
  4 -> (x, h - 1 - y)
  5 -> (y, x)
  6 -> (y, h - 1 - x)
  7 -> (w - 1 - y, h - 1 - x)
  8 -> (w - 1 - y, x)
  _ -> (x, y)

-- | An RGBA picture resized to exactly @tw x th@: area average down,
-- bilinear up (an embedded thumbnail may be enlarged a little).
resizeRGBA :: BS.ByteString -> Int -> Int -> Int -> Int -> BS.ByteString
resizeRGBA src w h tw th
  | tw <= w && th <= h = let img = Image w h "" (listArray (0, w * h * 4 - 1) (BS.unpack src))
                         in scaleRGBA img (0, 0, w, h) tw th
  | otherwise = BI.unsafeCreate (tw * th * 4) $ \p ->
      forM_ [0 .. th - 1] $ \y -> forM_ [0 .. tw - 1] $ \x -> do
        let fx = max 0 ((fromIntegral x + 0.5) * fromIntegral w / fromIntegral tw - 0.5) :: Double
            fy = max 0 ((fromIntegral y + 0.5) * fromIntegral h / fromIntegral th - 0.5) :: Double
            x0 = min (w - 1) (floor fx); y0 = min (h - 1) (floor fy)
            x1 = min (w - 1) (x0 + 1); y1 = min (h - 1) (y0 + 1)
            ax = fx - fromIntegral x0; ay = fy - fromIntegral y0
            s xx yy c = fromIntegral (BSU.unsafeIndex src (4 * (yy * w + xx) + c)) :: Double
        forM_ [0 .. 3] $ \c ->
          let v = (s x0 y0 c * (1 - ax) + s x1 y0 c * ax) * (1 - ay) + (s x0 y1 c * (1 - ax) + s x1 y1 c * ax) * ay
          in pokeByteOff p (4 * (y * tw + x) + c) (fromIntegral (round v :: Int) :: Word8)

------------------------------------------------------------------------------
-- JPEG: restart intervals in parallel

-- | 'decodeJPEGThumb' 8, by restart-interval bands where 'jpegBandsDC'
-- can (the same picture, byte for byte).
jpegDC8 :: BS.ByteString -> Either String Image
jpegDC8 bs = fromMaybe (decodeJPEGThumb 8 bs) (jpegBandsDC bs)

-- | 'decodeJPEGThumb' at 1/8 for a baseline JPEG with restart markers, its
-- scan cut at restart markers that begin an MCU row into up to four bands
-- decoded at once ('JxlPar.parOrderedResumable'). Each band is a JPEG of
-- its own: the file's tables, a frame header of the band's height, the
-- scan header and the band's entropy-coded data. A restart resets the DC
-- predictors and the bit reader, and at 1/8 a block is its DC term with no
-- upsampling filter reaching across rows, so the bands, stacked and turned
-- by the EXIF orientation, are the whole decode's picture byte for byte.
-- 'Nothing' (decode it whole) unless every condition holds: one baseline
-- frame, one interleaved scan coding every component followed by EOI, a
-- restart interval, exactly the restart markers it implies, more than one
-- capability and a picture worth splitting.
jpegBandsDC :: BS.ByteString -> Maybe (Either String Image)
jpegBandsDC = jpegBandsDCWith bandMinPixels

-- | 'jpegBandsDC' with the smallest picture it splits given (the tests
-- split small fixtures).
jpegBandsDCWith :: Int -> BS.ByteString -> Maybe (Either String Image)
jpegBandsDCWith minPixels bs = do
  (tables, (sofM, sof), ri, sosP) <- headers 2 [] Nothing 0
  let ncomp = at sof 7
      comps = [ (at sof (9 + 3 * k) `shiftR` 4, at sof (9 + 3 * k) .&. 15) | k <- [0 .. ncomp - 1] ]
      fh = be16 sof 3; fw = be16 sof 5
      hmax = maximum (map fst comps); vmax = maximum (map snd comps)
      mcuH = 8 * vmax
      mpr = ceilDiv fw (8 * hmax); mpc = ceilDiv fh mcuH
      sosLen = be16 bs (sosP + 2)
      dataP = sosP + 2 + sosLen
  when (ncomp < 1 || ncomp > 4 || BS.length sof < 8 + 3 * ncomp || any (\(a, b) -> a < 1 || a > 4 || b < 1 || b > 4) comps) Nothing
  -- One component: a scan's unit is a block, which is an MCU only at 1x1.
  when (ncomp == 1 && comps /= [(1, 1)]) Nothing
  when (fw <= 0 || fh <= 0 || ri <= 0 || at bs (sosP + 4) /= ncomp) Nothing
  when (fw * fh < minPixels) Nothing
  let nw = unsafePerformIO parWorkers
  when (nw < 2) Nothing
  -- Interval k starts at starts !! k; the data ends at EOI.
  (starts, dataEnd) <- rstStarts dataP
  let nInt = ceilDiv (mpr * mpc) ri
  when (length starts /= nInt) Nothing
  let startA = listArray (0, nInt - 1) starts :: UArray Int Int
      -- MCU rows a band may begin at: an interval begins there.
      okRow r = (r * mpr) `mod` ri == 0
      nb = min 4 nw
      cuts = dedupe ([0] ++ [ head ([ r | r <- [want .. mpc - 1], okRow r ] ++ [mpc]) | j <- [1 .. nb - 1], let want = (j * mpc) `div` nb ] ++ [mpc])
      bands = zip cuts (drop 1 cuts)
  when (length bands < 2) Nothing
  let segStart r = startA `unsafeAt` ((r * mpr) `div` ri)
      -- A band's data ends just before the RST marker that starts the next.
      segEnd r1 = if r1 >= mpc then dataEnd else segStart r1 - 2
      sofFor r0 r1 = let hgt = min fh (r1 * mcuH) - r0 * mcuH
                     in BS.concat [BS.take 3 sof, BS.pack [fromIntegral (hgt `shiftR` 8), fromIntegral hgt], BS.drop 5 sof]
      bandJpeg (r0, r1) = BS.concat
        [ BS.pack [0xFF, 0xD8], tables, BS.pack [0xFF, fromIntegral sofM], sofFor r0 r1
        , BS.pack [0xFF, 0xDD, 0, 4, fromIntegral (ri `shiftR` 8), fromIntegral ri]
        , BS.take (2 + sosLen) (BS.drop sosP bs)
        , BS.take (segEnd r1 - segStart r0) (BS.drop (segStart r0) bs)
        , BS.pack [0xFF, 0xD9] ]
      ow = ceilDiv fw 8; oh = ceilDiv fh 8
      orient = jpegOrientation bs
      run = do
        out <- newIORef []
        okRun <- parOrderedResumable nb nb (length bands)
          (\j -> let r = decodeJPEGStored 8 (bandJpeg (bands !! j))
                 in either (const (pure ())) (\i -> () <$ evaluate (imgPix i)) r >> pure r)
          (\_ r -> modifyIORef' out (r :) >> pure True)
        rs <- reverse <$> readIORef out
        pure (if okRun then sequence rs else Left "interrupted")
  pure $ case unsafePerformIO run of
    Left _ -> decodeJPEGThumb 8 bs
    Right imgs
      | map imgW imgs /= map (const ow) imgs || sum (map imgH imgs) /= oh -> decodeJPEGThumb 8 bs
      | otherwise ->
          let (uw, uh) = if orient >= 5 && orient <= 8 then (oh, ow) else (ow, oh)
          in Right (Image uw uh "JPEG" (stackTurned orient ow oh imgs))
  where
    dedupe (a : b : r) | a == b = dedupe (b : r)
                       | otherwise = a : dedupe (b : r)
    dedupe r = r
    n = BS.length bs
    -- The table segments in order (as written), the frame header's body,
    -- the restart interval and the scan header's position.
    headers p tabs sof ri
      | p + 4 > n || at bs p /= 0xFF = Nothing
      | m == 0xFF = headers (p + 1) tabs sof ri
      | m == 0xD8 = headers (p + 2) tabs sof ri
      | m == 0xDA = sof >>= \s -> Just (BS.concat (reverse tabs), s, ri, p)
      | m == 0xC0 || m == 0xC1 = if isJust sof then Nothing else headers next tabs (Just (m, BS.take len (BS.drop (p + 2) bs))) ri
      | m >= 0xC2 && m <= 0xCF && m /= 0xC4 && m /= 0xC8 && m /= 0xCC = Nothing
      | m == 0xC4 || m == 0xDB = headers next (BS.take (2 + len) (BS.drop p bs) : tabs) sof ri
      | m == 0xDD = headers next tabs sof (be16 bs (p + 4))
      | m >= 0xD0 && m <= 0xD9 = Nothing
      | otherwise = headers next tabs sof ri
      where m = at bs (p + 1)
            len = be16 bs (p + 2)
            next = p + 2 + len
    -- Where each restart interval's data starts, and where the scan's data
    -- ends (at EOI, which must be the next marker).
    rstStarts p0 = go p0 [p0]
      where
        go p acc = case BS.elemIndex 0xFF (BS.drop p bs) of
          Nothing -> Nothing
          Just k ->
            let q = p + k; c = at bs (q + 1) in
            if q + 1 >= n then Nothing
            else if c == 0 || c == 0xFF then go (q + 1) acc
            else if c >= 0xD0 && c <= 0xD7 then go (q + 2) ((q + 2) : acc)
            else if c == 0xD9 then Just (reverse acc, q)
            else Nothing

-- | Bands of a stored @w x h@ picture, top to bottom, as one picture turned
-- upright by EXIF orientation @o@ ('turnSrc'), each pixel moved once as a
-- word.
stackTurned :: Int -> Int -> Int -> [Image] -> UArray Int Word8
stackTurned o w h bands = runSTUArray $ do
  out <- newArray (0, w * h * 4 - 1) 0
  let ow = if o >= 5 && o <= 8 then h else w
  forM_ (zip (scanl (+) 0 (map imgH bands)) bands) $ \(y0, b) -> do
    let px = imgPix b; bh = imgH b
        go !y !x
          | y >= bh = pure ()
          | x >= w = go (y + 1) 0
          | otherwise = do
              let (ux, uy) = upright (y0 + y) x
                  s = 4 * (y * w + x); d = 4 * (uy * ow + ux)
              writeArray out d (px `unsafeAt` s)
              writeArray out (d + 1) (px `unsafeAt` (s + 1))
              writeArray out (d + 2) (px `unsafeAt` (s + 2))
              writeArray out (d + 3) (px `unsafeAt` (s + 3))
              go y (x + 1)
    go 0 0
  pure out
  where
    -- Where stored pixel (x, sy) lands upright: the inverse of 'turnSrc'.
    upright sy x = case o of
      2 -> (w - 1 - x, sy)
      3 -> (w - 1 - x, h - 1 - sy)
      4 -> (x, h - 1 - sy)
      5 -> (sy, x)
      6 -> (h - 1 - sy, x)
      7 -> (h - 1 - sy, w - 1 - x)
      8 -> (sy, w - 1 - x)
      _ -> (x, sy)

-- | The smallest picture 'jpegBandsDC' splits (below it the decode takes a
-- few milliseconds and the bands' setup would be most of it).
bandMinPixels :: Int
bandMinPixels = 2 * 1000 * 1000

------------------------------------------------------------------------------
-- PNG

type PngParts = ((Int, Int, Int, Int, Int), BS.ByteString, BS.ByteString, [BS.ByteString])

-- | A PNG thumbnail from its chunks ('Image.pngParts', or 'pngFileParts'
-- reading the IDAT payloads lazily: then only as much of the file is read
-- as the inflate consumes).
--
-- @replay@: the payloads can be read again, so a decode whose parallel
-- stage was interrupted ('Image.pngParRetry') is redone sequentially. A
-- lazily read stream cannot (and holding on to it for a retry would keep
-- the whole file resident), so it answers 'Left' instead.
pngThumb :: Bool -> Int -> Int -> PngParts -> Either String Thumb
pngThumb replay bw bh ((w, h, bd, ct, il), plte, trns, idats) = do
  when (w <= 0 || h <= 0) $ Left "image has zero or negative dimensions"
  let (tw, th) = thumbFit bw bh w h
      pw = ceilDiv w 8; ph = ceilDiv h 8
  if il == 1 && pw >= tw && ph >= th
    then do
      -- The decoder's own limits, though only the first pass is decoded.
      when (w > maxDim || h > maxDim || w * h > maxPixels) $ Left "image exceeds the size limit"
      chans <- maybe (Left "unsupported PNG colour type") Right (lookup ct [(0,1),(2,3),(3,1),(4,2),(6,4)])
      when (bd `notElem` [1, 2, 4, 8, 16]) $ Left ("unsupported PNG bit depth " ++ show bd)
      let rawSize = ph * (1 + ceilDiv (chans * bd * pw) 8)
      raw <- adam7Pass1 idats rawSize
      -- Pass 1's rows are exactly a non-interlaced pw x ph image's
      -- filtered rows: the decoder takes them as one, from a stored
      -- (uncompressed) zlib stream around them.
      img <- decodePNGParts False ((pw, ph, bd, ct, 0), plte, trns, [storedZlib raw])
      pure (Thumb tw th (shrink img tw th) w h "PNG")
    else do
      img <- if replay
        then let parts = ((w, h, bd, ct, il), plte, trns, idats)
             in case decodePNGParts True parts of
                  Left e | e == pngParRetry -> decodePNGParts False parts
                  r -> r
        else case decodePNGParts True ((w, h, bd, ct, il), plte, trns, idats) of
               Left e | e == pngParRetry -> Left "PNG decode interrupted"
               r -> r
      pure (Thumb tw th (shrink img tw th) w h "PNG")

-- Inflate only the first @n@ bytes of the IDAT stream (after its two-byte
-- zlib header): the decoder stops once its output is full.
adam7Pass1 :: [BS.ByteString] -> Int -> Either String BS.ByteString
adam7Pass1 idats n = do
  let hdr = BS.take 2 (BS.concat (map (BS.take 2) (take 2 idats)))
      z0 = fromIntegral (BS.index hdr 0) :: Int
      z1 = fromIntegral (BS.index hdr 1) :: Int
  when (BS.length hdr < 2 || z0 .&. 0x0f /= 8 || (z0 * 256 + z1) `mod` 31 /= 0) $
    Left "corrupt PNG (bad zlib header)"
  let (err, arr) = runST (inflatePrefix idats n)
  maybe (Right (uarrayBytes arr n)) Left err

inflatePrefix :: [BS.ByteString] -> Int -> ST s (Maybe String, UArray Int Word8)
inflatePrefix idats n = do
  a <- newArray (0, n - 1) 0 :: ST s (STUArray s Int Word8)
  e <- inflateIntoSegs idats 2 a 0 n
  fr <- unsafeFreeze a
  pure (e, fr)

uarrayBytes :: UArray Int Word8 -> Int -> BS.ByteString
uarrayBytes arr n =
  let m = min n (snd (bounds arr) + 1)
  in BI.unsafeCreate m (\p -> mapM_ (\i -> pokeByteOff p i (unsafeAt arr i)) [0 .. m - 1])

-- A zlib stream of stored DEFLATE blocks holding @raw@ (no compression),
-- with its Adler-32.
storedZlib :: BS.ByteString -> BS.ByteString
storedZlib raw = BS.concat ([BS.pack [0x78, 0x01]] ++ blocks raw ++ [beBytes (adler32 raw)])
  where
    blocks b
      | BS.length b <= 65535 = [block 1 b]
      | otherwise = let (x, rest) = BS.splitAt 65535 b in block 0 x : blocks rest
    block final x =
      let l = BS.length x; nl = 0xFFFF - l
      in BS.pack [final, fromIntegral l, fromIntegral (l `shiftR` 8), fromIntegral nl, fromIntegral (nl `shiftR` 8)]
           `BS.append` x
    beBytes v = BS.pack [fromIntegral (v `shiftR` 24), fromIntegral (v `shiftR` 16), fromIntegral (v `shiftR` 8), fromIntegral v]

adler32 :: BS.ByteString -> Int
adler32 = finish . BS.foldl' step (1, 0)
  where step (!a, !b) w = let a' = (a + fromIntegral w) `rem` 65521 in (a', (b + a') `rem` 65521)
        finish (a, b) = (b `shiftL` 16) .|. a

------------------------------------------------------------------------------
-- Sampled rasters: uncompressed BMP and binary Netpbm

-- | Where an uncompressed raster's rows are and how to read a pixel of one.
data Raster = Raster
  { rsW, rsH    :: !Int
  , rsRowOff    :: Int -> Int          -- ^ File offset of (top-down) row y.
  , rsRowBytes  :: !Int
  , rsPixel     :: BS.ByteString -> Int -> (Int, Int, Int, Int)
    -- ^ Pixel x of a row's bytes, as RGBA.
  }

-- | A BMP or binary PNM header, from the file's first bytes @hd@ (the whole
-- file, or a prefix) and its length @flen@. The same acceptance as the
-- decoders ('Image.decodeImage' says why a refused file is refused);
-- 'Left' also for anything the sampler does not read (compressed BMP,
-- ASCII PNM, a header past the prefix), which then goes the decoder's way.
rasterHeader :: BS.ByteString -> Int -> Either String Raster
rasterHeader hd flen
  | BS.take 2 hd == "BM" = bmpHeader hd flen
  | BS.length hd >= 2 && BS.index hd 0 == 0x50 && BS.index hd 1 `elem` [0x34, 0x35, 0x36] = pnmHeader hd flen
  | otherwise = Left "not a sampled raster"

okDims :: Int -> Int -> Bool
okDims w h = w > 0 && h > 0 && w <= maxDim && h <= maxDim && w * h <= maxPixels

bmpHeader :: BS.ByteString -> Int -> Either String Raster
bmpHeader hd flen = do
  when (BS.length hd < 54) $ Left "truncated BMP header"
  let dataOff = le32 hd 10; dibSize = le32 hd 14
      w = signed (le32 hd 18); hRaw = signed (le32 hd 22)
      h = abs hRaw; topDown = hRaw < 0
      bpp = le16 hd 28; comp = le32 hd 30
      palOff = 14 + dibSize
      rowBytes = ((w * bpp + 31) `div` 32) * 4
  when (not (okDims w h) || comp `notElem` [0, 3] || bpp `notElem` [1, 4, 8, 24, 32]) $
    Left "not sampled"
  when (dataOff + rowBytes * h > flen) $ Left "truncated BMP pixel data"
  -- The colour table as the decoder reads it: an entry the file does not
  -- reach is black. Read from the prefix, so it must hold the table.
  when (bpp <= 8 && palOff + 4 * 256 > BS.length hd && BS.length hd < flen) $ Left "not sampled"
  let pal = [ if o + 2 < flen then (at hd (o + 2), at hd (o + 1), at hd o) else (0, 0, 0)
            | k <- [0 .. 255 :: Int], let o = palOff + k * 4 ]
      palR = mkTab [ r | (r, _, _) <- pal ]; palG = mkTab [ g | (_, g, _) <- pal ]
      palB = mkTab [ b | (_, _, b) <- pal ]
      palPx i = (unsafeAt palR i, unsafeAt palG i, unsafeAt palB i, 255)
      px row x = case bpp of
        24 -> let o = 3 * x in (at row (o + 2), at row (o + 1), at row o, 255)
        32 -> let o = 4 * x in (at row (o + 2), at row (o + 1), at row o, 255)
        8  -> palPx (at row x)
        4  -> let b = at row (x `shiftR` 1) in palPx (if even x then b `shiftR` 4 else b .&. 15)
        _  -> palPx ((at row (x `shiftR` 3) `shiftR` (7 - (x .&. 7))) .&. 1)
  pure Raster { rsW = w, rsH = h
              , rsRowOff = \y -> dataOff + rowBytes * (if topDown then y else h - 1 - y)
              , rsRowBytes = rowBytes, rsPixel = px }
  where signed v = if v >= 0x80000000 then v - 0x100000000 else v

pnmHeader :: BS.ByteString -> Int -> Either String Raster
pnmHeader hd flen = do
  let kind = at hd 1 - 0x30
      nTok = if kind == 4 then 2 else 3
  (toks, pos) <- maybe (Left "not sampled") Right (pnmTokens hd 2 nTok)
  let w = head toks; h = toks !! 1
      maxv = if kind == 4 then 1 else toks !! 2
  when (not (okDims w h) || maxv < 1 || maxv > 65535) $ Left "not sampled"
  let bytesPer = if maxv > 255 then 2 else 1
      chans = if kind == 6 then 3 else 1
      rowBytes = if kind == 4 then ceilDiv w 8 else w * chans * bytesPer
      sample row o = if bytesPer == 2 then (at row o `shiftL` 8) .|. at row (o + 1) else at row o
      sc v = min 255 ((v * 255) `div` maxv)
      px row x = case kind of
        4 -> let v = if testBit (at row (x `shiftR` 3)) (7 - (x .&. 7)) then 0 else 255 in (v, v, v, 255)
        5 -> let v = sc (sample row (x * bytesPer)) in (v, v, v, 255)
        _ -> let o = x * 3 * bytesPer
             in (sc (sample row o), sc (sample row (o + bytesPer)), sc (sample row (o + 2 * bytesPer)), 255)
  when (pos + rowBytes * h > flen) $ Left "truncated PNM raster"
  pure Raster { rsW = w, rsH = h, rsRowOff = \y -> pos + rowBytes * y
              , rsRowBytes = rowBytes, rsPixel = px }

-- @n@ header numbers after the magic, '#' comments and whitespace skipped,
-- then exactly one delimiter (the decoder's tokenizer). 'Nothing' when the
-- header does not complete inside the bytes given, or is malformed.
pnmTokens :: BS.ByteString -> Int -> Int -> Maybe ([Int], Int)
pnmTokens bs = go []
  where
    len = BS.length bs
    go acc i 0 = Just (reverse acc, i)
    go acc i k =
      let i1 = skipWs i
          (v, i2) = num i1 0
      in if i1 >= len || i2 == i1 || i2 >= len then Nothing
         else go (v : acc) (i2 + 1) (k - 1 :: Int)
    skipWs i
      | i >= len = i
      | c == 0x23 = skipWs (skipLine i)
      | c `elem` [32, 9, 10, 13, 11, 12] = skipWs (i + 1)
      | otherwise = i
      where c = at bs i
    skipLine i | i >= len = i
               | at bs i == 10 = i + 1
               | otherwise = skipLine (i + 1)
    num i acc
      | i < len, d <- at bs i, d >= 0x30, d <= 0x39, acc < 100000000 = num (i + 1) (acc * 10 + d - 0x30)
      | otherwise = (acc, i)

-- | Sample a raster down to the thumbnail: each output pixel the mean of up
-- to 'samplesPerSide' x 'samplesPerSide' source points spread over its box.
-- Rows come from @fetch offset length@, one output row's few rows at a
-- time, so only the rows sampled are ever read.
sampleThumb :: Monad m => Raster -> Int -> Int -> String
            -> (Int -> Int -> m BS.ByteString) -> m Thumb
sampleThumb r bw bh fmt fetch = do
  let sw = rsW r; sh = rsH r
      (tw, th) = thumbFit bw bh sw sh
      xsOf = [ spread sw tw ox | ox <- [0 .. tw - 1] ]
  rowsOut <- mapM (\oy -> do
                      rows <- mapM (\y -> fetch (rsRowOff r y) (rsRowBytes r)) (spread sh th oy)
                      pure $! outRow r tw xsOf rows)
                  [0 .. th - 1]
  pure (Thumb tw th (BS.concat rowsOut) sw sh fmt)

-- Up to this many sample points per side of an output pixel's box.
samplesPerSide :: Int
samplesPerSide = 4

-- The sample positions along one axis inside output step @o@'s box.
spread :: Int -> Int -> Int -> [Int]
spread s t o =
  let a = (o * s) `div` t
      b = max (a + 1) (((o + 1) * s) `div` t)
      n = min samplesPerSide (b - a)
  in [ a + ((2 * j + 1) * (b - a)) `div` (2 * n) | j <- [0 .. n - 1] ]

outRow :: Raster -> Int -> [[Int]] -> [BS.ByteString] -> BS.ByteString
outRow r tw xsOf rows = BI.unsafeCreate (tw * 4) $ \p ->
  mapM_ (\(ox, xs) -> do
           let pts = [ rsPixel r row x | row <- rows, x <- xs ]
               n = max 1 (length pts)
               avg f = fromIntegral ((sum (map f pts) + n `div` 2) `div` n) :: Word8
           pokeByteOff p (4 * ox) (avg (\(a, _, _, _) -> a))
           pokeByteOff p (4 * ox + 1) (avg (\(_, b, _, _) -> b))
           pokeByteOff p (4 * ox + 2) (avg (\(_, _, c, _) -> c))
           pokeByteOff p (4 * ox + 3) (avg (\(_, _, _, d) -> d)))
        (zip [0 ..] xsOf)

mkTab :: [Int] -> UArray Int Int
mkTab = listArray (0, 255)

-- Bytes past either end read as 0 (a short row read is a damaged picture,
-- never an exception).
at :: BS.ByteString -> Int -> Int
at bs i | i >= 0 && i < BS.length bs = fromIntegral (BSU.unsafeIndex bs i)
        | otherwise = 0

le16, le32, be16, be32 :: BS.ByteString -> Int -> Int
be16 bs i = (at bs i `shiftL` 8) .|. at bs (i + 1)
le16 bs i = at bs i .|. (at bs (i + 1) `shiftL` 8)
le32 bs i = le16 bs i .|. (le16 bs (i + 2) `shiftL` 16)
be32 bs i = (at bs i `shiftL` 24) .|. (at bs (i + 1) `shiftL` 16) .|. (at bs (i + 2) `shiftL` 8) .|. at bs (i + 3)

------------------------------------------------------------------------------
-- SVG

-- | Rasterise an SVG to fill the box (aspect kept): a vector picture has no
-- resolution of its own to stay under.
svgThumb :: SvgEnv -> Int -> Int -> BS.ByteString -> Either String Thumb
svgThumb env bw bh bs = do
  sc <- parseSvg env bs
  let Rect x0 y0 x1 y1 = scBounds sc
      fin v = if isNaN v || isInfinite v || v <= 0 then 1 else v
      w = fin (x1 - x0); h = fin (y1 - y0)
      (tw0, th0) = fitScale True bw bh w h
      -- (a box this large is Quick Look's: held to the rasteriser's cap)
      k = min 1 (sqrt (fromIntegral maxVecRasterPixels / (fromIntegral tw0 * fromIntegral th0))) :: Double
      tw = max 1 (floor (fromIntegral tw0 * k)); th = max 1 (floor (fromIntegral th0 * k))
      (vw, vh) = vecDims (w, h)
  case rasterVecWith svgThumbBudget sc (0, 0, vw, vh) tw th of
    Nothing -> Left "SVG could not be drawn"
    Just (img, _) ->
      pure (Thumb tw th (imageRGBA img) (max 1 (round (min 1e9 w))) (max 1 (round (min 1e9 h))) "SVG")

-- | Work budget for one thumbnail raster: a quarter of the interactive
-- view's ('VecView.vecBudget'). A drawing that needs more is shown cut
-- short, as the view would show it.
svgThumbBudget :: Int
svgThumbBudget = 25 * 1000 * 1000

------------------------------------------------------------------------------
-- Files

-- | 'thumbnailBytes' for a file. Refuses what is not a regular file (a
-- directory, pipe or device: nothing is opened that a read could block on
-- or consume) and a file over 'maxThumbFileBytes' that would have to be
-- read whole. A BMP or binary Netpbm file is not read whole: its header,
-- then only the sampled rows. Any synchronous exception (I/O, or a decoder
-- breaking its promise) is a 'Left'; asynchronous ones (a cancelled job)
-- propagate. The result is fully evaluated.
thumbnailFile :: Int -> Int -> FilePath -> IO (Either String Thumb)
thumbnailFile = thumbnailFileWith svgEnv

-- | 'thumbnailFile' with the SVG environment given.
thumbnailFileWith :: SvgEnv -> Int -> Int -> FilePath -> IO (Either String Thumb)
thumbnailFileWith env bw bh path = do
  r <- trySync $ do
    -- One lstat, then (for a symbolic link) one of its resolved target:
    -- nothing but a regular file is ever opened.
    st <- statEntry path
    target <- case st of
      Just EntryOther -> do
        real <- canonicalizePath path
        st' <- if real == path then pure st else statEntry real
        pure (case st' of Just (EntryFile _) -> Right real; _ -> Left "not a regular file")
      Just (EntryFile _) -> pure (Right path)
      Just EntryDir -> pure (Left "a directory")
      Nothing -> pure (Left "no such file")
    case target of
      Left e -> pure (Left e)
      Right p -> withBinaryFile p ReadMode $ \h -> do
        n <- hFileSize h
        fromFile env bw bh path h n
  case r of
    Left e -> pure (Left (show e))
    Right (Left e) -> pure (Left e)
    Right (Right t) -> do
      _ <- evaluate (BS.length (thRGBA t) + thSrcW t + length (thFormat t))
      pure (Right t)

fromFile :: SvgEnv -> Int -> Int -> FilePath -> Handle -> Integer -> IO (Either String Thumb)
fromFile env bw bh path h n = do
  hd <- BS.hGet h (fromIntegral (min n headBytes))
  let flen = fromIntegral n :: Int
      whole = n <= maxThumbFileBytes
  case sniffImage hd of
    -- The headers first: a picture whose EXIF thumbnail will do is never
    -- read past them.
    Just "JPEG" | Just t <- jpegExifThumb (clampBox bw) (clampBox bh) hd -> evalE (Right t)
                | n > headBytes -> do
        more <- BS.hGet h (fromIntegral (min n jpegHeadBytes) - BS.length hd)
        let hd' = hd `BS.append` more
        case jpegExifThumb (clampBox bw) (clampBox bh) hd' of
          Just t -> evalE (Right t)
          Nothing | not whole -> pure (Left "file too large for a thumbnail")
                  | otherwise -> do
                      -- (read again whole rather than appended: no copy)
                      hSeek h AbsoluteSeek 0
                      bs <- BS.hGet h flen
                      evalE (thumbnailBytesWith env bw bh path bs)
    Just "PNG" -> do
      parts <- pngFileParts h flen
      evalE (parts >>= pngThumb False (clampBox bw) (clampBox bh))
    Just fmt | fmt == "BMP" || fmt == "PNM"
             , Right r <- rasterHeader hd flen -> do
        sampleThumb r (clampBox bw) (clampBox bh) fmt (readAt h) >>= evalE . Right
    _ | not whole -> pure (Left "file too large for a thumbnail")
      | toInteger (BS.length hd) == n -> evalE (thumbnailBytesWith env bw bh path hd)
      | otherwise -> do
          hSeek h AbsoluteSeek 0
          bs <- BS.hGet h flen
          evalE (thumbnailBytesWith env bw bh path bs)
  where
    evalE e = case e of
      Left err -> pure (Left err)
      Right t -> evaluate (BS.length (thRGBA t)) >> pure (Right t)

-- | 'Image.pngParts' from an open file: the chunks up to the first IDAT
-- read eagerly, the IDAT payloads as a lazy list of slices of at most
-- 'pngReadBlock' bytes, read as the inflate reaches them (the caller forces
-- the decode while the handle is open). The walk ends at IEND, at a
-- truncated chunk, or at a header chunk out of place after the image data
-- (which the whole-file walk would let override the earlier one: a file
-- the PNG specification calls invalid). A short read ends the stream and
-- the decoder pads it as it pads any truncated file.
pngFileParts :: Handle -> Int -> IO (Either String PngParts)
pngFileParts h size = do
  cur <- newIORef (0 :: Int, BS.empty)
  let -- Up to n bytes from offset o, from the cached block where it can.
      bytes o n
        | n <= 0 || o >= size = pure BS.empty
        | otherwise = do
            (b0, b) <- readIORef cur
            if o >= b0 && o + n <= b0 + BS.length b then pure (BS.take n (BS.drop (o - b0) b)) else
              if n > pngReadBlock then hSeek h AbsoluteSeek (fromIntegral o) >> BS.hGet h n else do
                hSeek h AbsoluteSeek (fromIntegral o)
                b' <- BS.hGet h (min pngReadBlock (size - o))
                writeIORef cur (o, b')
                pure (BS.take n b')
      chunkAt pos = do
        hdr <- bytes pos 8
        let clen = be32 hdr 0; dstart = pos + 8
        pure $ if BS.length hdr < 8 || dstart + clen > size then Nothing
               else Just (clen, BC.unpack (BS.drop 4 hdr), dstart, dstart + clen + 4)
      prefix pos ihdr plte trns = do
        c <- if pos + 8 > size then pure Nothing else chunkAt pos
        case c of
          Nothing -> pure (Nothing, ihdr, plte, trns)
          Just (clen, ty, d, next) -> case ty of
            "IHDR" -> do
              b <- bytes d (min clen 13)
              prefix next (Just (be32 b 0, be32 b 4, at b 8, at b 9, at b 12)) plte trns
            "PLTE" -> bytes d (min clen 1024) >>= \b -> prefix next ihdr (BS.copy b) trns
            "tRNS" -> bytes d (min clen 1024) >>= \b -> prefix next ihdr plte (BS.copy b)
            "IDAT" -> pure (Just pos, ihdr, plte, trns)
            "IEND" -> pure (Nothing, ihdr, plte, trns)
            _      -> prefix next ihdr plte trns
      chunks pos = unsafeInterleaveIO $ do
        c <- if pos + 8 > size then pure Nothing else chunkAt pos
        case c of
          Just (clen, "IDAT", d, next) -> payload d clen next
          Just (_, ty, _, next) | ty `notElem` ["IEND", "IHDR", "PLTE", "tRNS"] -> chunks next
          _ -> pure []
      payload o n next
        | n <= 0 = chunks next
        | otherwise = do
            piece <- bytes o (min n pngReadBlock)
            if BS.null piece then pure [] else do
              rest <- unsafeInterleaveIO (payload (o + BS.length piece) (n - BS.length piece) next)
              pure (piece : rest)
  (first, mihdr, plte, trns) <- prefix 8 Nothing BS.empty BS.empty
  idats <- maybe (pure []) chunks first
  pure $ case mihdr of
    Nothing -> Left "PNG missing IHDR"
    Just ih -> Right (ih, plte, trns, filter (not . BS.null) idats)

-- The PNG reader's block: one read, and the most of the file held at once.
pngReadBlock :: Int
pngReadBlock = 256 * 1024

-- A row's bytes at an offset; short at the end of a file that shrank
-- (the sampler reads a short row as zeros).
readAt :: Handle -> Int -> Int -> IO BS.ByteString
readAt h off len = do
  hSeek h AbsoluteSeek (fromIntegral off)
  BS.hGet h len

-- The prefix read first: enough for every header the sampler reads (a BMP's
-- colour table, a Netpbm header with comments).
headBytes :: Integer
headBytes = 64 * 1024

trySync :: IO a -> IO (Either SomeException a)
trySync act = do
  r <- try act
  case r of
    Left e | Just (_ :: SomeAsyncException) <- fromException e -> throwIO e
    _ -> pure r
