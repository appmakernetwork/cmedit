{-# LANGUAGE RankNTypes, MagicHash, UnboxedTuples #-}
-- Pinned function alignment: the decode loops measured up to ~12% apart
-- between builds that differed only in unrelated code, from where the
-- linker happened to place them. 64-byte alignment removes that swing.
{-# OPTIONS_GHC -fproc-alignment=64 #-}
-- | Self-contained raster-image support, written from first principles using
-- only GHC boot libraries (no @JuicyPixels@, no @zlib@ — the DEFLATE, LZW,
-- Huffman and IDCT machinery below is all hand-rolled). The editor uses this to
-- offer a read-only image *view* mode (see 'Cmedit.Editor' @edImage@), the way
-- CSV files get a table view — handy for glancing at an image over SSH where a
-- real graphical viewer is not available.
--
-- The module decodes BMP, PNM (PPM/PGM/PBM), GIF, PNG, baseline JPEG and WebP
-- (both lossless VP8L and lossy VP8, including the ALPH alpha channel), plus
-- JPEG XL via "Cmedit.Jxl", into a
-- common RGBA 'Image', then 'renderImage' scales that to fit a character grid
-- and paints it with Unicode half-block glyphs (two vertical pixels per cell,
-- 24-bit colour) or an ASCII luminance ramp.
--
-- It depends only on "Cmedit.Types" (for 'Cell'/'Color'/'Style'); nothing here
-- touches IO or the rest of the editor, so it adds no cost unless an image is
-- actually opened.
--
-- The JPEG decoder is written from the published standards (ITU-T T.81,
-- JFIF 1.02 / T.871, and the IDCT of Loeffler, Ligtenberg and Moschytz, each
-- cited at its kernel) and reproduces libjpeg-turbo's output exactly. This
-- software is based in part on the work of the Independent JPEG Group.
module Cmedit.Image
  ( Image(..)
  , ImgMode(..)
  , decodeImage
  , decodeJPEG
  , decodeJPEGScaled
  , decodeJPEGThumb
  , jpegDims
  , jpegStoredDims
  , jpegOrientation
  , decodeJPEGStored
  , jpegFitScale
  , JpegSamples(..)
  , decodeJPEGSamples
  , jpegCostHint
  , maxDim
  , maxPixels
  , decodeFrames
  , decodePNGParts
  , pngParts
  , pngParRetry
  , decodeGIFFrames
  , sniffImage
  , renderImage
  , renderImagePlaced
  , viewFit
  , scaleRGBA
  , reduceImage
  ) where

import Control.Concurrent (yield)
import Control.Concurrent.MVar (MVar, newEmptyMVar, putMVar, readMVar, takeMVar, tryPutMVar, tryTakeMVar)
import Control.Monad (when, unless, void, forM, forM_, foldM)
import Cmedit.Jxl (isJxl, decodeJxl)
import Cmedit.JxlPar (parOrderedResumable, parWorkers)
import Control.Monad.ST.Unsafe (unsafeIOToST, unsafeSTToIO)
import Control.Monad.ST (ST, runST)
import Data.Array (Array, listArray)
import qualified Data.Array as A
import Data.Array.ST (STArray, STUArray, newArray, readArray, writeArray, runSTUArray)
import Data.Array.MArray (freeze, thaw)
import Data.Array.Base (STUArray(..), UArray(..), unsafeRead, unsafeWrite, unsafeAt, unsafeNewArray_)
import GHC.Exts (Int(I#), Int#, Word(W#), Word#, ByteArray#, MutableByteArray#, shrinkMutableByteArray#, copyMutableByteArray#, atomicReadIntArray#, atomicWriteIntArray#, setByteArray#, (*#), indexWord32Array#, readWord8ArrayAsWord32#, readWord8ArrayAsWord64#, writeWord8ArrayAsWord16#, writeWord8ArrayAsWord32#, writeWord8ArrayAsWord64#)
import GHC.Word (Word16(W16#), Word32(W32#), Word64(W64#))
import GHC.ST (ST(..))
import Data.Array.Unsafe (castSTUArray, unsafeFreeze)
import Data.Array.Unboxed (UArray, (!), bounds)
import qualified Data.Array.Unboxed as U
import Data.Bits
import Data.Char (ord)
import Data.Maybe (fromMaybe, isJust, isNothing)
import Data.STRef
import Data.Word (Word8, Word16, Word32, Word64, byteSwap32)
import Data.Int (Int16)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Unsafe as BSU
import qualified Data.ByteString.Internal as BI
import Foreign.Storable (pokeByteOff)
import GHC.ByteOrder (ByteOrder(..), targetByteOrder)

import Cmedit.Inflate (Huff(..), buildHuff, inflateIntoSegs, InflateStepRes(..), newInflateStream, inflateStep, InflateHuff(..), buildInflateHuffN, decodeSymSlow)
import Cmedit.Types (Cell(..), Style(..), Color(..), attrNone)

------------------------------------------------------------------------------
-- Core image type

-- | A decoded image: row-major, top-down, 4 bytes (R,G,B,A) per pixel.
data Image = Image
  { imgW   :: !Int
  , imgH   :: !Int
  , imgFmt :: !String                 -- ^ Human-readable source format, for the status line.
  , imgPix :: !(UArray Int Word8)     -- ^ Length @imgW*imgH*4@, RGBA.
  } deriving (Show)

-- | How to paint an image into the character grid.
data ImgMode = HalfBlock | Ascii
  deriving (Eq, Show)

-- Largest image we will decode, as a guard against pathological dimensions
-- (a 4096x4096 RGBA image is already 64 MiB).
maxDim :: Int
maxDim = 20000

maxPixels :: Int
maxPixels = 40 * 1000 * 1000   -- 40 megapixels

------------------------------------------------------------------------------
-- Construction helpers

-- | Build an image by filling a mutable RGBA buffer. Indices are
-- @(y*w + x)*4 + channel@.
buildImage :: String -> Int -> Int
           -> (forall s. STUArray s Int Word8 -> ST s ())
           -> Image
buildImage fmt w h fill =
  Image w h fmt $ runSTUArray $ do
    a <- newArray (0, max 0 (w * h * 4 - 1)) 0
    fill a
    pure a

checkDims :: Int -> Int -> Either String ()
checkDims w h
  | w <= 0 || h <= 0           = Left "image has zero or negative dimensions"
  | w > maxDim || h > maxDim   = Left ("image too large (" ++ show w ++ "x" ++ show h ++ ")")
  | w * h > maxPixels          = Left "image exceeds the size limit"
  | otherwise                  = Right ()

------------------------------------------------------------------------------
-- Little byte helpers over a ByteString (all O(1) indexing)

-- Total: a byte past either end reads as 0. Header and segment parsers call
-- this with offsets taken from the file, and a truncated or lying file must
-- come out as a decode error (or a damaged picture), never an exception.
at :: BS.ByteString -> Int -> Int
at bs i | i >= 0 && i < BS.length bs = fromIntegral (BSU.unsafeIndex bs i)
        | otherwise                  = 0

-- Bounds-checked byte read; Nothing past the end.
atM :: BS.ByteString -> Int -> Maybe Int
atM bs i | i >= 0 && i < BS.length bs = Just (fromIntegral (BS.index bs i))
         | otherwise                  = Nothing

le16 :: BS.ByteString -> Int -> Int
le16 bs i = at bs i .|. (at bs (i+1) `shiftL` 8)

le32 :: BS.ByteString -> Int -> Int
le32 bs i = at bs i .|. (at bs (i+1) `shiftL` 8)
        .|. (at bs (i+2) `shiftL` 16) .|. (at bs (i+3) `shiftL` 24)

be16 :: BS.ByteString -> Int -> Int
be16 bs i = (at bs i `shiftL` 8) .|. at bs (i+1)

be32 :: BS.ByteString -> Int -> Int
be32 bs i = (at bs i `shiftL` 24) .|. (at bs (i+1) `shiftL` 16)
        .|. (at bs (i+2) `shiftL` 8) .|. at bs (i+3)

-- Interpret a 4-byte little-endian field as signed 32-bit.
le32s :: BS.ByteString -> Int -> Int
le32s bs i = let v = le32 bs i in if v >= 0x80000000 then v - 0x100000000 else v

------------------------------------------------------------------------------
-- Format detection + dispatch

pngSig :: BS.ByteString
pngSig = BS.pack [137,80,78,71,13,10,26,10]

-- | Does this byte string look like a supported image? Returns the format name.
-- Used by the driver to decide whether to open a file in image-view mode (we
-- sniff magic bytes rather than trusting the extension).
sniffImage :: BS.ByteString -> Maybe String
sniffImage bs
  | BS.length bs < 4                         = Nothing
  | bsTake 8 == pngSig                        = Just "PNG"
  | at bs 0 == 0xFF && at bs 1 == 0xD8        = Just "JPEG"
  | bsTake 4 == BS.pack (map (fromIntegral . ord) "GIF8") = Just "GIF"
  | at bs 0 == 0x42 && at bs 1 == 0x4D        = Just "BMP"
  | BS.length bs >= 12 && bsTake 4 == fourCC "RIFF"
      && BS.take 4 (BS.drop 8 bs) == fourCC "WEBP" = Just "WebP"
  | isJxl bs                                  = Just "JPEG XL"
  | at bs 0 == ord' 'P' && (at bs 1 >= ord' '1' && at bs 1 <= ord' '6') = Just "PNM"
  | otherwise                                 = Nothing
  where bsTake n = BS.take n bs
        ord' = ord

fourCC :: String -> BS.ByteString
fourCC = BS.pack . map (fromIntegral . ord)

-- | Decode a recognised image, or explain why we cannot. (Unrecognised input is
-- a 'Left' too, so the caller can surface a clear up-front error.)
decodeImage :: BS.ByteString -> Either String Image
decodeImage bs = case sniffImage bs of
  Just "PNG"  -> decodePNG bs
  Just "JPEG" -> decodeJPEGFit bs
  Just "GIF"  -> decodeGIF bs
  Just "BMP"  -> decodeBMP bs
  Just "PNM"  -> decodePNM bs
  Just "WebP" -> decodeWebP bs
  Just "JPEG XL" -> decodeJXL bs
  _           -> Left "unrecognised image format"

-- | Decode a recognised image into its full frame sequence: every frame is a
-- fully-composed canvas-sized RGBA image paired with its display time in
-- milliseconds. Static formats yield a single frame; an animated GIF yields
-- them all (up to the 'maxAnimBytes' memory budget). Never returns an empty
-- list on 'Right'.
decodeFrames :: BS.ByteString -> Either String [(Image, Int)]
decodeFrames bs = case sniffImage bs of
  Just "GIF" -> decodeGIFAnim bs
  _          -> (\img -> [(img, 0)]) <$> decodeImage bs

------------------------------------------------------------------------------
-- JPEG XL (the decoder lives in "Cmedit.Jxl"; this is only the adapter)

decodeJXL :: BS.ByteString -> Either String Image
decodeJXL bs = do
  (w, h, px) <- decodeJxl maxPixels bs
  checkDims w h
  pure (Image w h "JPEG XL" px)

------------------------------------------------------------------------------
-- BMP (Windows bitmap)

decodeBMP :: BS.ByteString -> Either String Image
decodeBMP bs = do
  when' (BS.length bs < 54) "truncated BMP header"
  let dataOff = le32 bs 10
      dibSize = le32 bs 14
      w       = le32s bs 18
      hRaw    = le32s bs 22
      topDown = hRaw < 0
      h       = abs hRaw
      bpp     = le16 bs 28
      comp    = le32 bs 30
  checkDims w h
  unless (comp == 0 || comp == 3) $
    Left ("unsupported BMP compression " ++ show comp)
  unless (bpp `elem` [1,4,8,24,32]) $
    Left ("unsupported BMP bit depth " ++ show bpp)
  -- Palette (for <= 8bpp): entries are BGRA, starts right after the DIB header.
  let palOff   = 14 + dibSize          -- colour table follows the DIB header
      palAt k  = let o = palOff + k*4
                 in if o + 2 < BS.length bs
                      then (at bs (o+2), at bs (o+1), at bs o)   -- R,G,B from BGRA
                      else (0,0,0)
      rowBytes = ((w * bpp + 31) `div` 32) * 4   -- padded to 4 bytes
  when' (dataOff + rowBytes * h > BS.length bs) "truncated BMP pixel data"
  let srcRow y = dataOff + rowBytes * (if topDown then y else h-1-y)
      -- Every index a pixel can hold, resolved once ('palAt', so an index
      -- past the colour table still reads whatever bytes follow it), as
      -- opaque RGBA words: built as bytes and viewed through 'asWords', so
      -- the byte order is the canvas's, and a pixel is one read and one write.
      -- (The word view keeps the byte bounds; it is read only below 256.)
      pal = runST $ do
        bytes <- newBytes (4*256)
        forLoop 0 255 $ \k -> do
          let (r,g,b) = palAt k
          unsafeWrite bytes (k*4)     (fromIntegral r)
          unsafeWrite bytes (k*4 + 1) (fromIntegral g)
          unsafeWrite bytes (k*4 + 2) (fromIntegral b)
          unsafeWrite bytes (k*4 + 3) 255
        asWords bytes >>= unsafeFreeze
        :: UArray Int Word32
      byteAt i = BSU.unsafeIndex bs i
  -- The raster's extent was checked above, so each row's reads are in range.
  pure $ buildImage "BMP" w h $ \a -> do
   aw <- asWords a
   forLoop 0 (h-1) $ \y -> do
      let base = srcRow y
          oRow = y*w*4
          putPal x idx = unsafeWrite aw (y*w + x) (pal `unsafeAt` idx)
          putBGR x i = do
            let o = oRow + x*4
            unsafeWrite a o       (byteAt (i + 2))
            unsafeWrite a (o + 1) (byteAt (i + 1))
            unsafeWrite a (o + 2) (byteAt i)
            unsafeWrite a (o + 3) 255
      case bpp of
        24 -> forLoop 0 (w-1) $ \x -> putBGR x (base + x*3)
        32 -> forLoop 0 (w-1) $ \x -> putBGR x (base + x*4)
        8  -> forLoop 0 (w-1) $ \x -> putPal x (fromIntegral (byteAt (base + x)))
        4  -> forLoop 0 (w-1) $ \x -> do
                let byte = fromIntegral (byteAt (base + (x `shiftR` 1))) :: Int
                putPal x (if even x then byte `shiftR` 4 else byte .&. 0x0F)
        1  -> forLoop 0 (w-1) $ \x -> do
                let byte = fromIntegral (byteAt (base + (x `shiftR` 3))) :: Int
                putPal x ((byte `shiftR` (7 - (x .&. 7))) .&. 1)
        _  -> forLoop 0 (w-1) $ \x -> do
                let o = oRow + x*4
                unsafeWrite a o 0; unsafeWrite a (o+1) 0; unsafeWrite a (o+2) 0
                unsafeWrite a (o+3) 255

-- Guarded index helpers shared by decoders.
putRGBA :: STUArray s Int Word8 -> Int -> Int -> Int -> Int -> Int -> Int -> Int -> ST s ()
putRGBA a w x y r g b al = do
  let i = (y * w + x) * 4
  writeArray a i     (fromIntegral r)
  writeArray a (i+1) (fromIntegral g)
  writeArray a (i+2) (fromIntegral b)
  writeArray a (i+3) (fromIntegral al)

when' :: Bool -> String -> Either String ()
when' c msg = if c then Left msg else Right ()

------------------------------------------------------------------------------
-- PNM (Netpbm: PBM/PGM/PPM, ASCII or binary)

decodePNM :: BS.ByteString -> Either String Image
decodePNM bs = do
  when' (BS.length bs < 2 || at bs 0 /= ord 'P') "not a PNM file"
  let kind = at bs 1 - ord '0'
  unless (kind >= 1 && kind <= 6) $ Left "unsupported PNM type"
  -- Parse whitespace/comment-separated header tokens after the magic.
  let needMax = kind `elem` [2,3,5,6]
      nTok    = if needMax then 3 else 2
  (toks, pos) <- readTokens bs 2 nTok
  let w = toks !! 0
      h = toks !! 1
      maxv = if needMax then toks !! 2 else 1
  checkDims w h
  unless (maxv >= 1 && maxv <= 65535) $ Left "bad PNM maxval"
  case kind of
    6 -> binaryPPM bs pos w h maxv False
    5 -> binaryPPM bs pos w h maxv True
    4 -> binaryPBM bs pos w h
    3 -> asciiPNM bs pos w h maxv False
    2 -> asciiPNM bs pos w h maxv True
    1 -> asciiPBM bs pos w h
    _ -> Left "unsupported PNM type"

-- Read @n@ whitespace-separated decimal tokens starting at @i@, skipping
-- @#@ comments. Returns the tokens and the index just past the final token's
-- single trailing whitespace byte (the start of binary raster data).
readTokens :: BS.ByteString -> Int -> Int -> Either String ([Int], Int)
readTokens bs i0 n = go i0 n []
  where
    len = BS.length bs
    go i 0 acc = Right (reverse acc, i)          -- i already points past last delim
    go i k acc =
      let i1 = skipWsC i
      in if i1 >= len then Left "truncated PNM header"
         else let (v, i2) = readNum i1 0
              in if not (hadDigit i1 i2) then Left "malformed PNM header"
                 else go (i2 + 1) (k-1) (v : acc)  -- consume exactly one trailing delim
    hadDigit a b = b > a
    skipWsC i
      | i >= len = i
      | c == ord '#' = skipWsC (skipLine i)
      | isWs c       = skipWsC (i+1)
      | otherwise    = i
      where c = at bs i
    skipLine i | i >= len = i
               | at bs i == 10 = i+1
               | otherwise = skipLine (i+1)
    readNum i acc
      | i < len && isDig (at bs i) = readNum (i+1) (acc*10 + (at bs i - ord '0'))
      | otherwise = (acc, i)
    isDig c = c >= ord '0' && c <= ord '9'
    isWs c = c == 32 || c == 9 || c == 10 || c == 13 || c == 11 || c == 12

-- Samples are scaled from maxval to 255 as v * 255 `div` maxval, truncated
-- to a byte (maxval >= 1 is checked by the caller). Off the 8-bit/255 fast
-- paths that is a table over every value a sample can hold (256 entries, or
-- 65536 for 16-bit samples; a corrupt sample can exceed maxval), holding the
-- very bytes the division gave: a division per sample was most of the time.
binaryPPM :: BS.ByteString -> Int -> Int -> Int -> Int -> Bool
          -> Either String Image
binaryPPM bs pos w h maxv gray = do
  let bytesPer = if maxv > 255 then 2 else 1
      scaleTab = runSTUArray $ do
        t <- newArray (0, 256^bytesPer - 1) 0
        forLoop 0 (256^bytesPer - 1) $ \v ->
          unsafeWrite t v (fromIntegral ((v * 255) `div` maxv) :: Word8)
        pure t
      scale v = scaleTab `unsafeAt` v
      chans    = if gray then 1 else 3
      need     = w * h * chans * bytesPer
  when' (pos + need > BS.length bs) "truncated PNM raster"
  -- The raster's extent is checked, so its reads are unchecked.
  let byteAt i = fromIntegral (BSU.unsafeIndex bs i) :: Int
      rd o = if bytesPer == 2 then (byteAt o `shiftL` 8) .|. byteAt (o+1) else byteAt o
  pure $ buildImage "PNM" w h $ \a -> do
    let n = w*h
        wr o v = unsafeWrite a o (v :: Word8)
    if | bytesPer == 1 && maxv == 255 && gray ->
           forLoop 0 (n-1) $ \i -> do
             let v = BSU.unsafeIndex bs (pos + i); o = 4*i
             unsafeWrite a o v; unsafeWrite a (o+1) v; unsafeWrite a (o+2) v
             unsafeWrite a (o+3) 255
       | bytesPer == 1 && maxv == 255 ->
           forLoop 0 (n-1) $ \i -> do
             let s = pos + 3*i; o = 4*i
             unsafeWrite a o       (BSU.unsafeIndex bs s)
             unsafeWrite a (o + 1) (BSU.unsafeIndex bs (s + 1))
             unsafeWrite a (o + 2) (BSU.unsafeIndex bs (s + 2))
             unsafeWrite a (o + 3) 255
       | gray ->
           forLoop 0 (n-1) $ \i -> do
             let v = scale (rd (pos + i*bytesPer)); o = 4*i
             wr o v; wr (o+1) v; wr (o+2) v; wr (o+3) 255
       | otherwise ->
           forLoop 0 (n-1) $ \i -> do
             let s = pos + i*3*bytesPer; o = 4*i
             wr o (scale (rd s))
             wr (o+1) (scale (rd (s + bytesPer)))
             wr (o+2) (scale (rd (s + 2*bytesPer)))
             wr (o+3) 255

binaryPBM :: BS.ByteString -> Int -> Int -> Int -> Either String Image
binaryPBM bs pos w h = do
  let rowBytes = (w + 7) `div` 8
  when' (pos + rowBytes*h > BS.length bs) "truncated PBM raster"
  pure $ buildImage "PNM" w h $ \a -> do
    -- White and black (1 = black in PBM) as RGBA words, built as bytes so
    -- the byte order is the canvas's; then eight pixels per input byte.
    bw <- newBytes 8
    forLoop 0 3 $ \i -> unsafeWrite bw i 255
    unsafeWrite bw 7 255
    pal <- asWords bw
    white <- unsafeRead pal 0
    black <- unsafeRead pal 1
    aw <- asWords a
    forLoop 0 (h-1) $ \y -> do
      let src = pos + y*rowBytes
          o = y*w
          px x byte b = unsafeWrite aw (o + x) (if testBit byte b then black else white)
          full = w `shiftR` 3
      forLoop 0 (full - 1) $ \q -> do
        let byte = BSU.unsafeIndex bs (src + q); x = q*8
        px x byte 7; px (x+1) byte 6; px (x+2) byte 5; px (x+3) byte 4
        px (x+4) byte 3; px (x+5) byte 2; px (x+6) byte 1; px (x+7) byte 0
      forLoop (full*8) (w-1) $ \x ->
        px x (BSU.unsafeIndex bs (src + (x `shiftR` 3))) (7 - (x .&. 7))

-- ASCII PNM (P2/P3, and P1 via 'asciiPBM'): w*h*chans whitespace-separated
-- samples, parsed straight into the image instead of into a list and a boxed
-- array first (a 640x507 P3 held 199 MB that way). The tokenizer is the old
-- one exactly: whitespace and # comments are skipped, a sample is a run of
-- digits, and a stray non-digit yields a 0 sample without advancing; the
-- raster ending early is still an error.
-- The sample scaling is written out here (it is 'decodePNM''s @scale@) rather
-- than passed in: as a function argument it boxed every sample's result.
asciiPNM :: BS.ByteString -> Int -> Int -> Int -> Int -> Bool
         -> Either String Image
asciiPNM bs pos w h maxv gray = asciiRaster bs pos w h (if gray then 1 else 3) $ \_ v ->
  if maxv == 255 then v else if maxv <= 0 then 0 else (v * 255) `div` maxv

asciiPBM :: BS.ByteString -> Int -> Int -> Int -> Either String Image
asciiPBM bs pos w h = asciiRaster bs pos w h 1 $ \_ v -> if v == 1 then 0 else 255

-- Fill an image from ASCII samples, @chans@ per pixel (1 = the sample is
-- written to R, G and B). @val c v@ gives output channel c's byte.
{-# INLINE asciiRaster #-}
asciiRaster :: BS.ByteString -> Int -> Int -> Int -> Int -> (Int -> Int -> Int)
            -> Either String Image
asciiRaster bs pos w h chans val = runST $ do
  a <- newBytes (w*h*4)
  let len = BS.length bs
      byteAt i = fromIntegral (BSU.unsafeIndex bs i) :: Int
      isWs c = c==32||c==9||c==10||c==13||c==11||c==12
      skipLine i | i >= len = i | byteAt i == 10 = i+1 | otherwise = skipLine (i+1)
      skip i | i >= len = i
             | c == 35 = skip (skipLine i)              -- '#'
             | isWs c = skip (i+1)
             | otherwise = i
        where c = byteAt i
      total = w*h*chans
      -- go and digits only call each other in tail position, so both are
      -- join points: a sample costs no allocation.
      go !k !i
        | k >= total = pure True
        | otherwise =
            let i1 = skip i in
            if i1 >= len then pure False else digits k i1 0
      digits !k !i !v
        | i < len, let c = byteAt i, c >= 48 && c <= 57 = digits k (i+1) (v*10 + c - 48)
        | otherwise = do
            let px = k `quot` chans
                o = 4*px
            if chans == 1
              then do
                unsafeWrite a o (fromIntegral (val 0 v))
                unsafeWrite a (o+1) (fromIntegral (val 1 v))
                unsafeWrite a (o+2) (fromIntegral (val 2 v))
                unsafeWrite a (o+3) 255
              else do
                let c = k - px*chans
                unsafeWrite a (o + c) (fromIntegral (val c v))
                when (c == 2) $ unsafeWrite a (o+3) 255
            go (k+1) i
  ok <- go 0 pos
  if ok then Right . Image w h "PNM" <$> unsafeFreeze a
        else pure (Left "truncated ASCII PNM raster")

------------------------------------------------------------------------------
-- Stubs filled in by later slices (kept here so the module type-checks while
-- the harder decoders are written).

------------------------------------------------------------------------------
-- GIF (87a/89a) — LZW-compressed, palette-indexed. Every frame is decoded and
-- composed onto the logical-screen canvas (honouring each frame's
-- sub-rectangle, local palette, transparency and disposal method), so an
-- animation comes out as a list of full-canvas RGBA frames plus per-frame
-- delays. 'decodeGIF' keeps the cheap single-image path (it stops after the
-- first frame).

-- Memory budget for a decoded animation (RGBA bytes across all frames): a
-- longer GIF is truncated to the frames that fit rather than exhausting
-- memory. 256 MiB holds e.g. ~340 full-canvas frames of a 640x480 GIF.
maxAnimBytes :: Int
maxAnimBytes = 256 * 1024 * 1024

decodeGIF :: BS.ByteString -> Either String Image
decodeGIF = fmap (fst . head) . decodeGIFFrames 1

-- All frames within the memory budget.
decodeGIFAnim :: BS.ByteString -> Either String [(Image, Int)]
decodeGIFAnim bs = do
  when' (BS.length bs < 13) "truncated GIF header"
  let w = le16 bs 6; h = le16 bs 8
  checkDims w h
  decodeGIFFrames (max 1 (maxAnimBytes `div` max 1 (w * h * 4))) bs

-- The most recent Graphic Control Extension's fields, as they apply to the
-- frame that follows it.
data GifGce = GifGce
  { gceTrans    :: !(Maybe Int)  -- ^ Transparent palette index.
  , gceDelayMs  :: !Int          -- ^ Display time, clamped ('gifDelayMs').
  , gceDisposal :: !Int          -- ^ 0/1 leave, 2 clear to transparent, 3 restore previous.
  }

gceDefault :: GifGce
gceDefault = GifGce Nothing (gifDelayMs 0) 0

-- Centiseconds -> milliseconds; a zero or tiny delay means 100ms, the
-- convention browsers settled on for GIFs authored with delay 0.
gifDelayMs :: Int -> Int
gifDelayMs cs = let ms = cs * 10 in if ms < 20 then 100 else ms

-- One image descriptor, validated, with the GCE in effect when it appeared.
data GifFrame = GifFrame
  { gfLeft, gfTop, gfW, gfH :: !Int
  , gfInterlace :: !Bool
  , gfPalOff    :: !Int          -- ^ Colour-table offset in the file (local wins over global).
  , gfMinCode   :: !Int
  , gfDataOff   :: !Int          -- ^ Offset of the LZW minimum-code byte's first sub-block.
  , gfGce       :: !GifGce
  }

-- | Decode at most @cap@ frames (the animation entry point computes the cap
-- from the memory budget; 'decodeGIF' passes 1). A malformed *first* frame is
-- an error; damage after at least one good frame truncates the animation
-- instead — a partly-downloaded GIF still shows what it has.
decodeGIFFrames :: Int -> BS.ByteString -> Either String [(Image, Int)]
decodeGIFFrames cap bs = do
  when' (BS.length bs < 13) "truncated GIF header"
  let w = le16 bs 6
      h = le16 bs 8
      packed = at bs 10
      gctFlag = testBit packed 7
      gctSize = 1 `shiftL` ((packed .&. 7) + 1)
      p0 = 13 + (if gctFlag then 3*gctSize else 0)
  checkDims w h
  case walkFrames bs gctFlag cap p0 gceDefault of
    (frames, merr)
      | null frames -> Left (maybe "GIF has no image data" id merr)
      | otherwise   -> Right (composeGifFrames bs w h frames)

-- Walk the top-level block stream collecting frame descriptors; returns the
-- frames found and the error that stopped the walk early, if any.
walkFrames :: BS.ByteString -> Bool -> Int -> Int -> GifGce
           -> ([GifFrame], Maybe String)
walkFrames bs gctFlag cap0 pos0 gce0 = go cap0 pos0 gce0
  where
    go cap pos gce
      | cap <= 0            = ([], Nothing)
      | pos >= BS.length bs = ([], Just "GIF ended before any image")
      | otherwise = case at bs pos of
          0x3B -> ([], Just "GIF has no image data")
          0x21 ->                                   -- extension
            let label = atSafe bs (pos+1)
                -- Bounds-guarded: a GIF cut off inside a GCE truncates the
                -- animation instead of indexing past the end.
                gce' | label == 0xF9 && atSafe bs (pos+2) == 4
                       && pos + 7 <= BS.length bs =
                         let p2 = at bs (pos+3)
                         in GifGce
                              { gceTrans = if testBit p2 0 then Just (at bs (pos+6)) else Nothing
                              , gceDelayMs = gifDelayMs (le16 bs (pos+4))
                              , gceDisposal = (p2 `shiftR` 2) .&. 7
                              }
                     | otherwise = gce
            in go cap (skipSubBlocks bs (pos+2)) gce'
          0x2C -> case frameAt bs gctFlag pos gce of
            Left err        -> ([], Just err)
            Right (f, pos') -> let (fs, merr) = go (cap-1) pos' gceDefault
                               in (f : fs, merr)
          b    -> ([], Just ("unexpected GIF block 0x" ++ show b))

-- Validate one image descriptor at pos; also returns the position just past
-- its pixel data.
frameAt :: BS.ByteString -> Bool -> Int -> GifGce -> Either String (GifFrame, Int)
frameAt bs gctFlag pos gce = do
  let left = le16 bs (pos+1)
      top  = le16 bs (pos+3)
      iw   = le16 bs (pos+5)
      ih   = le16 bs (pos+7)
      ipacked = at bs (pos+9)
      lctFlag  = testBit ipacked 7
      interlace = testBit ipacked 6
      lctSize  = 1 `shiftL` ((ipacked .&. 7) + 1)
      lctOff   = pos + 10
      dataOff0 = pos + 10 + (if lctFlag then 3*lctSize else 0)
      palOff
        | lctFlag   = lctOff                 -- local colour table takes priority
        | gctFlag   = 13
        | otherwise = -1
  when' (pos + 10 > BS.length bs) "truncated GIF image descriptor"
  when' (iw <= 0 || ih <= 0) "GIF image has zero size"
  -- The frame is decoded at its own size before it is clipped to the canvas,
  -- so that size must be believable: two bytes each let a 500-byte file ask
  -- for a 4-gigapixel frame. A frame may overhang a small logical screen (real
  -- files do), but not by orders of magnitude.
  let canvas = le16 bs 6 * le16 bs 8
  when' (iw * ih > maxPixels || iw * ih > 16 * canvas + 65536) "GIF frame is larger than its canvas"
  when' (not lctFlag && not gctFlag) "GIF has no colour table"
  let minCode = atSafe bs dataOff0
  when' (minCode < 1 || minCode > 11) "bad GIF LZW code size"
  pure ( GifFrame { gfLeft = left, gfTop = top, gfW = iw, gfH = ih
                  , gfInterlace = interlace, gfPalOff = palOff
                  , gfMinCode = minCode, gfDataOff = dataOff0
                  , gfGce = gce }
       , skipSubBlocks bs (dataOff0 + 1) )

-- Compose the frame sequence onto a shared canvas. Each displayed frame is
-- the canvas after drawing; the working canvas for the next frame follows the
-- previous frame's disposal method (0/1 leave, 2 clear the frame's rectangle
-- to transparent, 3 restore the canvas from before the frame was drawn).
-- The next frame's base is carried as a canvas plus an optional rectangle to
-- clear, so disposal 2 costs nothing beyond the copy the next frame makes
-- anyway; and the first frame draws onto a fresh transparent canvas rather
-- than copying an empty one.
composeGifFrames :: BS.ByteString -> Int -> Int -> [GifFrame] -> [(Image, Int)]
composeGifFrames bs w h = go Nothing Nothing
  where
    go _ _ [] = []
    go base clr (f:fs) =
      let drawn = drawGifFrame bs w h base clr f
          (base', clr') = case gceDisposal (gfGce f) of
                   2 -> (Just drawn, Just f)
                   3 -> (base, clr)
                   _ -> (Just drawn, Nothing)
      in (Image w h "GIF" drawn, gceDelayMs (gfGce f)) : go base' clr' fs

-- Draw one frame's (possibly offset, possibly interlaced) pixels over a copy
-- of the canvas (with a disposal-2 rectangle cleared first); transparent-index
-- pixels leave the canvas showing through.
drawGifFrame :: BS.ByteString -> Int -> Int -> Maybe (UArray Int Word8) -> Maybe GifFrame
             -> GifFrame -> UArray Int Word8
drawGifFrame bs w h mbase mclear f
  -- An opaque, non-interlaced frame covering the whole canvas replaces every
  -- pixel, so it needs no copy of the canvas below and no index buffer: its
  -- LZW output is written straight into a fresh canvas as colours. Positions
  -- the stream never reaches get palette entry 0, which is what the zeroed
  -- index buffer gave them.
  | gfLeft f == 0 && gfTop f == 0 && gfW f == w && gfH f == h
  , not (gfInterlace f), Nothing <- gceTrans (gfGce f) = runSTUArray $ do
      a <- newBytes (w*h*4)
      pal <- gifPalette bs (gfPalOff f)
      aw <- asWords a
      let (lzwData, _) = collectSubBlocksBS bs (gfDataOff f + 1)
          n = w*h
      done <- lzwDecodeWith (gfMinCode f) lzwData n $ \p k ->
                unsafeRead pal k >>= unsafeWrite aw p
      when (done < n) $ do
        c0 <- unsafeRead pal 0
        forLoop done (n-1) $ \p -> unsafeWrite aw p c0
      pure a
  | otherwise = runSTUArray $ do
  a <- case mbase of
         Nothing   -> newBytes (w*h*4)
         Just base -> thaw base
  case mclear of
    Nothing -> pure ()
    Just c  -> forLoop (max 0 (gfTop c)) (min (h-1) (gfTop c + gfH c - 1)) $ \y ->
                 forLoop (max 0 (gfLeft c)) (min (w-1) (gfLeft c + gfW c - 1)) $ \x -> do
                   let o = (y*w + x)*4
                   unsafeWrite a o 0; unsafeWrite a (o+1) 0
                   unsafeWrite a (o+2) 0; unsafeWrite a (o+3) 0
  let iw = gfW f; ih = gfH f
      (lzwData, _) = collectSubBlocksBS bs (gfDataOff f + 1)
      idxRaw = lzwDecode (gfMinCode f) lzwData (iw*ih)
      -- LZW output rows are in storage order; for an interlaced image that is
      -- the 4-pass sequence, so map each actual raster row to its stored row.
      invRow :: UArray Int Int
      invRow | gfInterlace f = U.array (0, ih-1) (zip (gifInterlaceOrder ih) [0 ..])
             | otherwise     = U.listArray (0, ih-1) [0 .. ih-1]
      palOff = gfPalOff f
      trans = maybe (-1) id (gceTrans (gfGce f))
      x0 = max 0 (gfLeft f); x1 = min (w-1) (gfLeft f + iw - 1)
  pal <- gifPalette bs palOff
  aw  <- asWords a
  forLoop (max 0 (gfTop f)) (min (h-1) (gfTop f + ih - 1)) $ \y -> do
    let iy = y - gfTop f
        d = invRow `unsafeAt` iy
    forLoop x0 x1 $ \x -> do
      let ix = x - gfLeft f
          k = if d < ih then fromIntegral (idxRaw `unsafeAt` (d*iw + ix)) else 0
      when (k /= trans) $
        unsafeRead pal k >>= unsafeWrite aw (y*w + x)
  pure a

-- The colour of every index LZW can produce, as opaque RGBA quads viewed as
-- words like the canvas, so a pixel is one read and one write. Built as
-- bytes and viewed through 'asWords', so the byte order is the canvas's on
-- any platform. As before, an index past the colour table reads whatever file
-- bytes follow it, and one past the end of the file is black.
gifPalette :: BS.ByteString -> Int -> ST s (STUArray s Int Word32)
gifPalette bs palOff = do
  palB <- newBytes (4*4096)
  forLoop 0 4095 $ \k -> do
    let o = palOff + k*3
        ok = palOff >= 0 && o+2 < BS.length bs
        q = 4*k
    unsafeWrite palB q       (if ok then BSU.unsafeIndex bs o else 0)
    unsafeWrite palB (q + 1) (if ok then BSU.unsafeIndex bs (o+1) else 0)
    unsafeWrite palB (q + 2) (if ok then BSU.unsafeIndex bs (o+2) else 0)
    unsafeWrite palB (q + 3) 255
  asWords palB

atSafe :: BS.ByteString -> Int -> Int
atSafe bs i = maybe (-1) id (atM bs i)

-- pos points at the first sub-block length byte; returns the index just past
-- the 0x00 terminator.
skipSubBlocks :: BS.ByteString -> Int -> Int
skipSubBlocks bs = go
  where go p = case atM bs p of
                 Nothing -> BS.length bs
                 Just 0  -> p+1
                 Just n  -> go (p + 1 + n)

-- The raster rows in GIF interlace storage order (4 passes).
gifInterlaceOrder :: Int -> [Int]
gifInterlaceOrder h =
  concat [ [r | r <- [s0, s0+step .. h-1]] | (s0,step) <- [(0,8),(4,8),(2,4),(1,2)] ]

-- Gather GIF sub-blocks into one ByteString of LZW data; returns it and the
-- position past the terminator.
collectSubBlocksBS :: BS.ByteString -> Int -> (BS.ByteString, Int)
collectSubBlocksBS bs = go []
  where go acc p = case atM bs p of
          Nothing -> (BS.concat (reverse acc), BS.length bs)
          Just 0  -> (BS.concat (reverse acc), p+1)
          Just n  -> go (BS.take n (BS.drop (p+1) bs) : acc) (p + 1 + n)

-- GIF LZW decompression to a flat array of palette indices (length == count).
-- Indices are 16-bit: a minimum code size up to 11 is accepted, so a base
-- code can exceed 255.
lzwDecode :: Int -> BS.ByteString -> Int -> UArray Int Word16
lzwDecode minCode dat count = runSTUArray $ do
  out <- newArray (0, max 0 (count-1)) 0 :: ST s (STUArray s Int Word16)
  _ <- lzwDecodeWith minCode dat count (\p v -> unsafeWrite out p (fromIntegral v))
  pure out

-- The decoder proper, handing each index to @sink@ at its output position
-- (always < count); returns how many positions were produced. Inlined into
-- each caller so the sink is a known function there.
--
-- The dictionary records each code's prefix code, last symbol, first symbol
-- and length, so a code's string is written straight into place from its end
-- backwards (no stack) and the first symbol a new entry needs is one read.
-- That is exact for every entry whose chain is intact, which is every entry
-- of a valid stream. A corrupt stream can break one in exactly one way: a
-- code past the next free entry is accepted (as the KwKwK case), and the
-- entry made after it takes that code as its prefix, naming an entry that
-- does not exist yet or is left over from before the last clear. Such an
-- entry is given an impossible length, which every entry built on it
-- inherits, and codes like that (or the stale code itself) are decoded by the
-- exact chain walk the decoder always used ('lzwSlowEmit').
{-# INLINE lzwDecodeWith #-}
lzwDecodeWith :: Int -> BS.ByteString -> Int -> (Int -> Int -> ST s ()) -> ST s Int
lzwDecodeWith minCode dat count sink = do
  prefix <- newArray (0, 4095) (-1) :: ST s (STUArray s Int Int)
  suffix <- newArray (0, 4095) 0    :: ST s (STUArray s Int Int)
  first  <- newArray (0, 4095) 0    :: ST s (STUArray s Int Int)
  len    <- newArray (0, 4095) 1    :: ST s (STUArray s Int Int)
  stack  <- newArray (0, 4096) 0    :: ST s (STUArray s Int Int)
  root   <- newArray (0, 0) 0       :: ST s (STUArray s Int Int)
  let clear = 1 `shiftL` minCode
      end   = clear + 1
      dlen  = BS.length dat
      suspect = 100000 :: Int       -- longer than any real chain
  forLoop 0 (clear-1) $ \c -> do   -- base codes are literals
    unsafeWrite suffix c c
    unsafeWrite first c c
  let nbits = 8 * dlen
      byteAt i = if i < dlen then fromIntegral (BSU.unsafeIndex dat i) else 0 :: Int
      readCode bitpos size =
        let byteOff = bitpos `shiftR` 3
            raw | byteOff + 2 < dlen =
                    fromIntegral (BSU.unsafeIndex dat byteOff)
                    .|. (fromIntegral (BSU.unsafeIndex dat (byteOff+1)) `shiftL` 8)
                    .|. (fromIntegral (BSU.unsafeIndex dat (byteOff+2)) `shiftL` 16)
                | otherwise = byteAt byteOff .|. (byteAt (byteOff+1) `shiftL` 8)
                                             .|. (byteAt (byteOff+2) `shiftL` 16)
        in (raw `shiftR` (bitpos .&. 7)) .&. ((1 `shiftL` size) - 1)
      -- Write an intact code's string at outPos (dropping what falls past
      -- count) and return the next position.
      emit c l outPos = do
        let walk !j !cc
              | j < 0 = pure ()
              | otherwise = do
                  when (outPos + j < count) $ unsafeRead suffix cc >>= sink (outPos + j)
                  unsafeRead prefix cc >>= walk (j - 1)
        walk (l - 1) c
        pure (outPos + l)
  let loop !bitpos !size !next !prev !outPos
        | outPos >= count = pure count
        | bitpos + size > nbits = pure outPos
        | otherwise = do
            let code = readCode bitpos size
                bp'  = bitpos + size
            if code == clear
              then loop bp' (minCode+1) (clear+2) (-1) outPos
            else if code == end
              then pure (min count outPos)
            else if prev < 0
              then do
                -- first code: must be a base entry
                when (outPos < count) $ sink outPos code
                loop bp' size next code (outPos+1)
            else do
              -- The string to emit (code's, or prev's for the special case)
              -- through the fast walk when its entry is intact, else the
              -- exact chain walk; -1 back means a cyclic chain: stop there.
              let special = code >= next
                  src = if special then prev else code
              l <- unsafeRead len src
              let intact = src < next && l <= 4096
              p1 <- if intact then emit src l outPos
                              else lzwSlowEmit prefix suffix stack root count sink src outPos
              k <- if intact then unsafeRead first src else unsafeRead root 0
              if p1 < 0 then pure (min count outPos) else do
                -- special case: code == next ; entry = seq[prev]+first(prev)
                outPos' <- if special
                             then do when (p1 < count) $ sink p1 k
                                     pure (p1 + 1)
                             else pure p1
                -- add new entry seq[prev] + k
                if next <= 4095
                  then do
                    unsafeWrite prefix next prev
                    unsafeWrite suffix next k
                    if prev >= next
                      then unsafeWrite len next suspect
                      else do unsafeRead len prev >>= unsafeWrite len next . (+ 1)
                              unsafeRead first prev >>= unsafeWrite first next
                    let next' = next+1
                        size' = if next' == (1 `shiftL` size) && size < 12 then size+1 else size
                    loop bp' size' next' code outPos'
                  else loop bp' size next code outPos'
  loop 0 (minCode+1) (clear+2) (-1) 0

-- The original stack-based chain walk, for chains the fast walk found
-- inconsistent (only a corrupt stream makes one); out of line, as it is
-- never on the hot path. A chain longer than the dictionary can only be
-- cyclic; the old walk then indexed past its stack (or, finding the first
-- symbol, spun forever), and an exception escaping a pure decoder takes the
-- editor down with it. It now ends the stream there instead (-1), keeping
-- what was decoded.
{-# NOINLINE lzwSlowEmit #-}
lzwSlowEmit :: STUArray s Int Int -> STUArray s Int Int -> STUArray s Int Int
            -> STUArray s Int Int -> Int -> (Int -> Int -> ST s ()) -> Int -> Int
            -> ST s Int
lzwSlowEmit prefix suffix stack root count sink c outPos = do
  let push !depth cc
        | cc < 0 = pure depth
        | depth > 4096 = pure (-1)
        | otherwise = do
            fb <- unsafeRead suffix cc
            unsafeWrite stack depth fb
            pr <- unsafeRead prefix cc
            push (depth+1) pr
  d <- push 0 c
  if d < 0 then pure (-1) else do
    let popOut !j !p
          | j < 0 = pure p
          | otherwise = do
              v <- unsafeRead stack j
              when (p < count) $ sink p v
              popOut (j-1) (p+1)
    p' <- popOut (d-1) outPos
    unsafeRead stack (d-1) >>= unsafeWrite root 0
    pure p'

------------------------------------------------------------------------------
-- PNG — chunked, zlib/DEFLATE-compressed, scanline-filtered.

decodePNG :: BS.ByteString -> Either String Image
decodePNG bs = do
  parts <- pngParts bs
  -- The chunks are slices of bs, so the second decode reads them again.
  case decodePNGParts True parts of
    Left e | e == pngParRetry -> decodePNGParts False parts
    r -> r

-- | A PNG file's chunks as 'decodePNGParts' takes them: IHDR's fields
-- (width, height, bit depth, colour type, interlace), PLTE, tRNS and the
-- non-empty IDAT payloads in order, all slices of the file.
pngParts :: BS.ByteString
         -> Either String ((Int,Int,Int,Int,Int), BS.ByteString, BS.ByteString, [BS.ByteString])
pngParts bs = do
  when' (BS.length bs < 8 || BS.take 8 bs /= pngSig) "not a PNG file"
  pngChunks bs 8 Nothing BS.empty BS.empty []

-- | What 'decodePNGParts' answers when its parallel stage was interrupted
-- and the thunk forced again (see 'parOrderedResumable'): the rows are then
-- in an unknown state, and the caller must decode again from the chunks
-- with the stage off. 'decodePNG' does; a caller whose payloads were a
-- stream it cannot replay has to read them again (@Cmedit.App.streamPng@
-- gives the file to the whole-file read).
pngParRetry :: String
pngParRetry = "\0PNG parallel stage interrupted"

-- | 'decodePNG' from a file's chunks, already walked: IHDR's fields, PLTE,
-- tRNS and the IDAT payloads in order. The payloads are consumed as a
-- stream (see 'inflateIntoSegs'), so a lazily read list of them is never
-- resident as a whole; the editor reads a PNG that way (@Cmedit.App.streamPng@).
--
-- @allowPar@ pipelines resumable inflate ('inflateStep'), wavefront
-- unfiltering ('pngWavePipeJob') and row conversion across capabilities
-- (falling back to 'pngParJobs' / 'pngWaveJob' when the compressed stream
-- is small); with it the answer may be @Left pngParRetry@, which is not
-- an error to show but a request to call again with 'False'.
decodePNGParts :: Bool
               -> ((Int,Int,Int,Int,Int), BS.ByteString, BS.ByteString, [BS.ByteString])
               -> Either String Image
decodePNGParts allowPar (ihdr, plte, trns, idats) = do
  let (w,h,bd,ct,interlace) = ihdr
  checkDims w h
  chans <- pngChannels ct
  unless (validDepth ct bd) $
    Left ("unsupported PNG bit depth " ++ show bd ++ " for colour type " ++ show ct)
  when (ct == 3 && BS.null plte) $ Left "PNG palette image without PLTE"
  when' (null idats) "PNG has no image data"
  let bitsPP   = chans * bd
      bpp      = max 1 ((bitsPP + 7) `div` 8)
      rowBytes pw = (bitsPP * pw + 7) `div` 8
      passes   = if interlace == 1 then adam7Passes w h
                                    else [(0,0,1,1,w,h)]
      rawSize  = sum [ ph * (1 + rowBytes pw)
                     | (_,_,_,_,pw,ph) <- passes, pw > 0, ph > 0 ]
  -- Validate the zlib header (CM=8 deflate, FCHECK), then inflate.
  -- Join at most two bytes when the first IDAT chunk is a single byte.
  let (z0, z1, hasZlibHdr) = case idats of
        (c:_) | BS.length c >= 2 -> (at c 0, at c 1, True)
        (c1:c2:_)                -> (at c1 0, at c2 0, True)
        _                        -> (0, 0, False)
      zlibOk = hasZlibHdr && (z0 .&. 0x0f) == 8
               && ((z0 * 256 + z1) `mod` 31) == 0
  unless zlibOk $ Left "corrupt PNG (bad zlib header)"
  let -- Eight-bit samples already have the output range; avoid a division
      -- for every colour/alpha component in the common RGB/RGBA path.
      scale v | bd == 8 = v
              | otherwise = v * 255 `div` ((1 `shiftL` bd) - 1)
      palAt i  = let o = i*3 in if o+2 < BS.length plte
                                  then (at plte o, at plte (o+1), at plte (o+2))
                                  else (0,0,0)
      palAlpha i = if i < BS.length trns then at trns i else 255
      grayTrans  = if ct == 0 && BS.length trns >= 2 then Just (be16 trns 0) else Nothing
      rgbTrans   = if ct == 2 && BS.length trns >= 6
                     then Just (be16 trns 0, be16 trns 2, be16 trns 4) else Nothing
      -- The palette as RGBA words in memory order, so a palette pixel is one
      -- indexed read and one write (sub-byte depths index the same table).
      palWords = U.listArray (0, 255)
                   [ if le then pack al b g r else pack r g b al
                   | i <- [0 .. 255]
                   , let (r,g,b) = palAt i; al = palAlpha i ] :: UArray Int Word32
      pack b3 b2 b1 b0 = fromIntegral (((b3*256 + b2)*256 + b1)*256 + b0)
      le = targetByteOrder == LittleEndian
      grayWords = U.listArray (0, 255)
                    [ if le then pack al g g g else pack g g g al
                    | i <- [0 .. 255]
                    , let g = if bd <= 8 && i < (1 `shiftL` bd) then scale i else 0
                          al = if grayTrans == Just i then 0 else 255 ] :: UArray Int Word32
      -- A pixel as one word, its bytes r, g, b, a in memory.
      rgbaWord :: Word8 -> Word8 -> Word8 -> Word8 -> Word64
      rgbaWord r g b al
        | le = fromIntegral r .|. (fromIntegral g `unsafeShiftL` 8)
               .|. (fromIntegral b `unsafeShiftL` 16) .|. (fromIntegral al `unsafeShiftL` 24)
        | otherwise = fromIntegral al .|. (fromIntegral b `unsafeShiftL` 8)
               .|. (fromIntegral g `unsafeShiftL` 16) .|. (fromIntegral r `unsafeShiftL` 24)
      -- An opaque gray pixel as one word.
      grayOpaque g = if le then 0xff000000 .|. (g * 0x010101)
                           else (g * 0x01010100) .|. 0xff :: Word64
      outSize = w*h*4
      -- A non-interlaced image is decoded in place: one buffer of
      -- max outSize rawSize bytes, the stream inflated into its tail, each
      -- row unfiltered into the scratch rows and then converted to its
      -- final position at the front. That never overwrites a row still to
      -- be read. With k = 4w - (1 + rowBytes) (output minus raw bytes per
      -- row), output row y ends at 4w(y+1) and raw row y+1 starts at
      -- bufSize - h(1+rb) + (y+1)(1+rb); the first is no later exactly when
      -- (y+1)k <= hk + (bufSize - outSize), which holds for every y < h:
      -- for k >= 0 with no slack, and for k < 0 (RGBA8 is one byte per row
      -- over; 16-bit layouts more) because the slack is -hk. The buffer is
      -- then shrunk to the image. It saves a raw-sized allocation: 8 MB for
      -- a 1920x1080 RGBA screenshot. Interlaced passes scatter their output
      -- across the image, so they keep a separate raw buffer.
      inPlace = interlace /= 1
      bufSize = if inPlace then max outSize rawSize else outSize
  px <- runST $ do
   a <- newBytesZeroedFrom bufSize (if inPlace then bufSize - rawSize else bufSize)
   (rawArr, base) <- if inPlace then pure (a, bufSize - rawSize)
                                 else do r <- newBytes rawSize; pure (r, 0)
   nwAll <- if allowPar then unsafeIOToST parWorkers else pure 1
   let nw = min 4 nwAll
       !rb0 = rowBytes w
       -- Only pipeline when the compressed stream is large enough for inflate
       -- to dominate (at least 192 KiB, fitting inside streamPng's first
       -- 256 KiB read); tiny compressed streams like flat screenshots finish
       -- inflate in ~1 ms and are faster through 4-worker pngParJobs.
       pipeOk = inPlace && pngWordsOk && nw > 1 && h >= 64
                && rawSize >= 0x100000 && hasAtLeastBytes 196608 idats
   do
     -- One row converter per image, chosen once: (recon row offset, output
     -- byte offset of the row's first pixel, output stride per pixel, pixels).
     -- The common layouts get their own loops; anything else takes the
     -- general per-pixel path.
     let conv = case (ct, bd) of
           -- RGBA8 rows are already the output's bytes: one block copy,
           -- unless Adam7 scatters the pixels (stride > 4).
           (6, 8) -> \recon !ro !o0 !st !n -> if st == 4 then copyBytesU8 recon ro a o0 (4*n) else forLoop 0 (n-1) $ \px -> do
                       let i = ro + 4*px; o = o0 + px*st
                       unsafeRead recon i       >>= unsafeWrite a o
                       unsafeRead recon (i + 1) >>= unsafeWrite a (o + 1)
                       unsafeRead recon (i + 2) >>= unsafeWrite a (o + 2)
                       unsafeRead recon (i + 3) >>= unsafeWrite a (o + 3)
           (2, 8) | Nothing <- rgbTrans ->
                     \recon !ro !o0 !st !n -> if st == 4 && pngWordsOk then pngRgbRow recon ro a o0 n else forLoop 0 (n-1) $ \px -> do
                       let i = ro + 3*px
                       r <- unsafeRead recon i
                       g <- unsafeRead recon (i + 1)
                       b <- unsafeRead recon (i + 2)
                       pngWr32 a (o0 + px*st) (rgbaWord r g b 255)
           (0, 8) | Nothing <- grayTrans ->
                     \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       g <- unsafeRead recon (ro + px)
                       pngWr32 a (o0 + px*st) (grayOpaque (fromIntegral g))
           (4, 8) -> \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       g <- unsafeRead recon (ro + 2*px)
                       al <- unsafeRead recon (ro + 2*px + 1)
                       pngWr32 a (o0 + px*st) (rgbaWord g g g al)
           (0, 16) | Nothing <- grayTrans ->
                     \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       g <- s16 recon (ro + 2*px)
                       pngWr32 a (o0 + px*st) (grayOpaque (fromIntegral g))
           (2, 16) | Nothing <- rgbTrans ->
                     \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       let i = ro + 6*px; o = o0 + px*st
                       s16 recon i       >>= unsafeWrite a o
                       s16 recon (i + 2) >>= unsafeWrite a (o + 1)
                       s16 recon (i + 4) >>= unsafeWrite a (o + 2)
                       unsafeWrite a (o + 3) 255
           (6, 16) -> \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       let i = ro + 8*px; o = o0 + px*st
                       s16 recon i       >>= unsafeWrite a o
                       s16 recon (i + 2) >>= unsafeWrite a (o + 1)
                       s16 recon (i + 4) >>= unsafeWrite a (o + 2)
                       s16 recon (i + 6) >>= unsafeWrite a (o + 3)
           (4, 16) -> \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       g <- s16 recon (ro + 4*px)
                       al <- s16 recon (ro + 4*px + 2)
                       pngWr32 a (o0 + px*st) (rgbaWord g g g al)
           -- Sub-byte gray is a palette of its own (gray level and tRNS).
           (0, _) | bd < 8 && pngWordsOk -> \recon !ro !o0 !st !n -> case bd of
                       1 -> pngPalRow1 grayWords recon ro a o0 st n
                       2 -> pngPalRow2 grayWords recon ro a o0 st n
                       _ -> pngPalRow4 grayWords recon ro a o0 st n
           -- The tRNS colour-key layouts: alpha is 0 where the samples as
           -- stored equal the key, as in 'pngPixel'.
           (0, 8) -> \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       g <- unsafeRead recon (ro + px)
                       pngWr32 a (o0 + px*st) (fromIntegral (grayWords `unsafeAt` fromIntegral g))
           (0, 16) | Just t <- grayTrans ->
                     \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       let i = ro + 2*px
                       hi <- unsafeRead recon i
                       lo <- unsafeRead recon (i + 1)
                       let g = if lo < hi then hi - 1 else hi
                           al = if fromIntegral hi * 256 + fromIntegral lo == t then 0 else 255
                       pngWr32 a (o0 + px*st) (rgbaWord g g g al)
           (2, 8) | Just (tr, tg, tb) <- rgbTrans ->
                     \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       let i = ro + 3*px
                       r <- unsafeRead recon i
                       g <- unsafeRead recon (i + 1)
                       b <- unsafeRead recon (i + 2)
                       let al = if fromIntegral r == tr && fromIntegral g == tg
                                   && fromIntegral b == tb then 0 else 255
                       pngWr32 a (o0 + px*st) (rgbaWord r g b al)
           (2, 16) | Just (tr, tg, tb) <- rgbTrans ->
                     \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       let i = ro + 6*px
                           raw16 j = do hi <- unsafeRead recon j
                                        lo <- unsafeRead recon (j + 1)
                                        pure (fromIntegral hi * 256 + fromIntegral lo :: Int)
                       rv <- raw16 i; gv <- raw16 (i + 2); bv <- raw16 (i + 4)
                       r <- s16 recon i; g <- s16 recon (i + 2); b <- s16 recon (i + 4)
                       let al = if rv == tr && gv == tg && bv == tb then 0 else 255
                       pngWr32 a (o0 + px*st) (rgbaWord r g b al)
           (0, _) | bd <= 8 -> \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       v <- rawSampleU recon ro bd px
                       let g = fromIntegral (scale v)
                           al = if grayTrans == Just v then 0 else 255
                           o = o0 + px*st
                       unsafeWrite a o g; unsafeWrite a (o+1) g; unsafeWrite a (o+2) g
                       unsafeWrite a (o+3) al
           (3, _) | bd < 8 && pngWordsOk -> \recon !ro !o0 !st !n -> case bd of
                       1 -> pngPalRow1 palWords recon ro a o0 st n
                       2 -> pngPalRow2 palWords recon ro a o0 st n
                       _ -> pngPalRow4 palWords recon ro a o0 st n
           (3, _) -> \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                       idx <- rawSampleU recon ro bd px
                       pngWr32 a (o0 + px*st) (fromIntegral (palWords `unsafeAt` idx))
           _ -> \recon !ro !o0 !st !n -> forLoop 0 (n-1) $ \px -> do
                  (r,g,b,al) <- pngPixel recon ro bd ct chans scale palAt palAlpha
                                         grayTrans rgbTrans px
                  let o = o0 + px*st
                  unsafeWrite a o       (fromIntegral r)
                  unsafeWrite a (o + 1) (fromIntegral g)
                  unsafeWrite a (o + 2) (fromIntegral b)
                  unsafeWrite a (o + 3) (fromIntegral al)
     -- Rows are unfiltered where they were inflated: the row above is the
     -- unfiltered raw row above, and the first row of a pass reads a row of
     -- zeros instead. In place, converting row y can overwrite raw row y
     -- (never row y+1, by the argument above), so a row is converted only
     -- after the row below it has been unfiltered against it.
     zrow <- newBytes (rowBytes w + 8)
     -- Eight-bit RGB and RGBA, not interlaced, go from the filtered row
     -- straight to the output ('pngFuseRow').
     let fused = inPlace && pngWordsOk && bd == 8 && (ct == 6 || (ct == 2 && isNothing rgbTrans))
     if pipeOk
       then do
         -- Pipelined parallel decode: resumable inflate produces raw scanlines
         -- in 128 KiB bands into the buffer tail, releasing each row once
         -- DEFLATE's 32 KiB lookback window has moved past it. On 3+
         -- capabilities the calling thread runs inflate (in consume 0) so all
         -- input/stream allocation stays on the caller's capability under -qm,
         -- while nw - 2 workers run the chunked wavefront ('pngWavePipeJob')
         -- and 1 worker converts completed rows in order while warm in cache.
         -- Every wait uses 'pngAwait' (spin/yield, then MVar block) so workers
         -- never starve when capabilities outnumber usable cores.
         let !stride       = 1 + rb0
             !ostep        = w * 4
             !bandBytes    = 131072
             !windowMargin = 32832
             !nWave        = if nw == 2 then 0 else nw - 2
             !nInfWake     = if nw == 2 then 1 else nWave
             !nWaiters     = if nw == 2 then 1 else nWave + 1
         stream  <- newInflateStream idats 2 a base rawSize
         meta    <- newArray (0, 0) 0 :: ST s (STUArray s Int Int)
         waiting <- newArray (0, nWaiters * 8 - 1) 0 :: ST s (STUArray s Int Int)
         wakes   <- unsafeIOToST (listArray (0, nWaiters - 1) <$> mapM (const newEmptyMVar) [1 .. nWaiters])
         errRef  <- newSTRef Nothing
         let wakeIf !tag !w = do
               wt <- atomicReadInt waiting (w * 8)
               when (wt == tag) $ unsafeIOToST (void (tryPutMVar (wakes A.! w) ()))
             wakeAny !w = do
               wt <- atomicReadInt waiting (w * 8)
               when (wt /= 0) $ unsafeIOToST (void (tryPutMVar (wakes A.! w) ()))
             signalInflate = forLoop 0 (nInfWake - 1) (wakeIf 1)
             signalAll     = forLoop 0 (nWaiters - 1) wakeAny
             inflateJob = go 0 0
               where
                 go !prod !pub = do
                   res <- inflateStep stream (prod + bandBytes)
                   case res of
                     InflatePaused !p -> do
                       let !safe = max pub ((p - windowMargin) `quot` stride)
                       when (safe > pub) $ do
                         atomicWriteInt meta 0 safe
                         signalInflate
                       go p safe
                     InflateDone _ Nothing -> do
                       atomicWriteInt meta 0 h
                       signalInflate
                     InflateDone _ (Just e) -> do
                       writeSTRef errRef (Just e)
                       atomicWriteInt meta 0 (-1)
                       signalAll
         ok <- if nw == 2
           then do
             let !wake0 = wakes A.! 0
                 seqConsumer = do
                   pat0 <- pngWaitSafe meta waiting 0 wake0 0 pngAwaitMax
                   when (pat0 >= 0) $ do
                     unfilterPngRow a base bpp rb0 zrow 0 False
                     if fused
                       then do
                         conv a (base + 1) 0 4 w
                         let go !ry !pat
                               | ry >= h = pure ()
                               | otherwise = do
                                   pat1 <- pngWaitSafe meta waiting 0 wake0 ry pat
                                   when (pat1 >= 0) $ do
                                     let !l = base + ry * stride
                                     ft <- unsafeRead a l
                                     if bpp == 3
                                       then pngFuseRow3 (fromIntegral ft) a (l + 1) (ry * ostep) w
                                       else pngFuseRow4 (fromIntegral ft) a (l + 1) (ry * ostep) w
                                     go (ry + 1) (if ry .&. 63 == 63 then pngAwaitMax else pat1)
                         go 1 pat0
                       else do
                         let go !ry !pat
                               | ry >= h = conv a (base + (h - 1) * stride + 1) ((h - 1) * ostep) 4 w
                               | otherwise = do
                                   pat1 <- pngWaitSafe meta waiting 0 wake0 ry pat
                                   when (pat1 >= 0) $ do
                                     let !l = base + ry * stride
                                     unfilterPngRow a l bpp rb0 a (l - rb0) True
                                     conv a (l - rb0) ((ry - 1) * ostep) 4 w
                                     go (ry + 1) (if ry .&. 63 == 63 then pngAwaitMax else pat1)
                         go 1 pat0
             unsafeIOToST $ parOrderedResumable 2 2 2
               (\k -> unsafeSTToIO (if k == 0 then inflateJob else seqConsumer))
               (\_ _ -> pure True)
           else do
             prog <- newArray (0, h - 1) 0 :: ST s (STUArray s Int Int)
             let !convWake = wakes A.! nWave
                 convJob = go 0 pngAwaitMax
                   where
                     go !y !pat
                       | y >= h = pure ()
                       | otherwise = do
                           pat1 <- pngWaitProg prog meta waiting nWave convWake y rb0 pat
                           when (pat1 >= 0) $ do
                             pat2 <- if y + 1 < h
                                       then pngWaitProg prog meta waiting nWave convWake (y + 1) rb0 pat1
                                       else pure pat1
                             when (pat2 >= 0) $ do
                               conv a (base + y * stride + 1) (y * ostep) 4 w
                               go (y + 1) (if y .&. 63 == 63 then pngAwaitMax else pat2)
                 -- Job 0 is a no-op so consume 0 runs inflateJob immediately on
                 -- the calling thread (keeping stream/inflate allocations on the
                 -- caller's capability); the nw - 1 workers run the wavefront
                 -- (jobs 1..nWave) and the in-order converter (job nw - 1).
                 job k
                   | k == 0     = pure ()
                   | k <= nWave = pngWavePipeJob a base bpp rb0 h zrow prog meta waiting
                                    wakes nWave (k - 1)
                   | otherwise  = convJob
             unsafeIOToST $ parOrderedResumable (nw - 1) nw nw
               (\k -> unsafeSTToIO (job k))
               (\k _ -> if k == 0 then True <$ unsafeSTToIO inflateJob else pure True)
         if not ok
           then pure (Left pngParRetry)
           else do
             ierr <- readSTRef errRef
             case ierr of
               Just e  -> pure (Left e)
               Nothing -> do
                 a' <- if bufSize > outSize then shrinkBytes a outSize else pure a
                 Right <$> unsafeFreeze a'
       else do
         ierr <- inflateIntoSegs idats 2 rawArr base rawSize   -- skip the 2-byte zlib header
         case ierr of
           Just e -> pure (Left e)
           Nothing -> do
             interrupted <- newSTRef False
             _ <- foldM (\off (x0,y0,dx,dy,pw,ph) ->
                     if pw <= 0 || ph <= 0 then pure off else do
                       let !rb = rowBytes pw
                           !l0 = base + off
                           !o0 = (y0*w + x0)*4
                           !ostep = dy*w*4
                           !st = 4*dx
                           unfilterRow ry
                             | ry == 0 = unfilterPngRow rawArr l0 bpp rb zrow 0 False
                             | otherwise = let !l = l0 + ry*(1+rb)
                                           in unfilterPngRow rawArr l bpp rb rawArr (l - rb) pngWordsOk
                       jobs <- if inPlace && pngWordsOk && nw > 1 && ph >= 64 && ph*rb >= 0x100000
                                 then pngParJobs rawArr l0 rb ph (4*nw) else pure []
                       waveOk <- if null jobs && inPlace && pngWordsOk && nw > 1 && ph >= 64
                                      && ph*rb >= 0x100000
                                   then pngMostlyDependent rawArr l0 rb ph else pure False
                       if waveOk
                         then do
                           prog <- newArray (0, ph - 1) 0 :: ST s (STUArray s Int Int)
                           rowDone <- unsafeIOToST (listArray (0, ph - 1) <$> mapM (const newEmptyMVar) [1 .. ph])
                           ok <- unsafeIOToST $ parOrderedResumable nw nw nw
                                   (\k -> unsafeSTToIO (pngWaveJob rawArr l0 bpp rb ph zrow prog rowDone nw k))
                                   (\_ _ -> pure True)
                           if ok then forLoop 0 (ph-1) $ \ry ->
                                        conv rawArr (l0 + ry*(1+rb) + 1) (o0 + ry*ostep) st pw
                                 else writeSTRef interrupted True
                         else if not (null jobs)
                         then do
                           let jobArr = listArray (0, length jobs - 1) jobs :: Array Int (Int, Int)
                               job j = let (r0, r1) = jobArr A.! j in forLoop r0 (r1 - 1) unfilterRow
                           ok <- unsafeIOToST $ parOrderedResumable nw nw (length jobs)
                                   (\j -> unsafeSTToIO (job j)) (\_ _ -> pure True)
                           if ok then forLoop 0 (ph-1) $ \ry ->
                                        conv rawArr (l0 + ry*(1+rb) + 1) (o0 + ry*ostep) st pw
                                 else writeSTRef interrupted True
                         else if fused
                         then do
                           unfilterRow 0
                           conv rawArr (l0 + 1) o0 st pw
                           forLoop 1 (ph-1) $ \ry -> do
                             let !l = l0 + ry*(1+rb)
                             ft <- unsafeRead a l
                             if bpp == 3 then pngFuseRow3 (fromIntegral ft) a (l + 1) (ry*ostep) pw
                                         else pngFuseRow4 (fromIntegral ft) a (l + 1) (ry*ostep) pw
                         else do
                           unfilterRow 0
                           forLoop 1 (ph-1) $ \ry -> do
                             unfilterRow ry
                             conv rawArr (l0 + (ry-1)*(1+rb) + 1) (o0 + (ry-1)*ostep) st pw
                           conv rawArr (l0 + (ph-1)*(1+rb) + 1) (o0 + (ph-1)*ostep) st pw
                       pure (off + ph*(1+rb)))
                   0 passes
             stopped <- readSTRef interrupted
             if stopped then pure (Left pngParRetry) else do
               a' <- if bufSize > outSize then shrinkBytes a outSize else pure a
               Right <$> unsafeFreeze a'
  pure (Image w h "PNG" px)

-- Unfilter one row where it lies. Dispatch once per row and read only the
-- neighbours used by that filter. Each loop is split at bpp: before it there
-- is no left neighbour, so Sub leaves the bytes alone, Average halves the byte above, and Paeth (whose predictor
-- with left = upper-left = 0 is always the byte above) takes the byte above.
-- Reads of the inflated stream are unchecked: it is exactly as long as the
-- passes' rows, which is what 'inflate' was asked for.
unfilterPngRow :: STUArray s Int Word8 -> Int -> Int -> Int
               -> STUArray s Int Word8 -> Int -> Bool -> ST s ()
unfilterPngRow raw lineOff bpp rb prev prevOff wordsOk =
  unfilterPngRange raw lineOff bpp rb prev prevOff wordsOk 0 rb

-- Bytes [p, q) of a row ('unfilterPngRow' is the whole of it), given that
-- the bytes before p are done; p and q are whole pixels, or q the row's end.
{-# NOINLINE unfilterPngRange #-}
unfilterPngRange :: STUArray s Int Word8 -> Int -> Int -> Int
                 -> STUArray s Int Word8 -> Int -> Bool -> Int -> Int -> ST s ()
unfilterPngRange raw lineOff bpp rb prev prevOff wordsOk p q = do
  ftype <- unsafeRead raw lineOff
  let !lead = min bpp rb
      !rowOff = lineOff + 1
      !end = rowOff + q
      !from = rowOff + max p lead
      -- d: from a row position to the same byte of the row above.
      !d = prevOff - rowOff
  case ftype of
    1 -> if wordsOk then pngSubWords bpp raw from end
                    else pngSubBytes raw from end bpp
    2 -> if wordsOk then pngUpWords raw (rowOff + p) end d
                    else pngUpBytes raw (rowOff + p) end prev d
    3 -> do
      let goLead !i | i >= rowOff + lead = pure ()
                    | otherwise = do
                        v <- unsafeRead raw i
                        b <- unsafeRead prev (i + d)
                        unsafeWrite raw i (v + (b `shiftR` 1))
                        goLead (i + 1)
      when (p == 0) $ goLead rowOff
      if wordsOk then pngAvgWords bpp raw from end d
                 else pngAvgBytes raw from end bpp prev d
    4 -> do
      when (p == 0) $ pngUpBytes raw rowOff (rowOff + lead) prev d
      if not wordsOk then pngPaethBytes raw from end bpp prev d else
        case bpp of
          1 -> pngPaeth1 raw from end d
          2 -> pngPaeth2 raw from end d
          3 -> pngPaeth3 raw from end d
          4 -> pngPaeth4 raw from end d
          6 -> pngPaeth6 raw from end d
          8 -> pngPaeth8 raw from end d
          _ -> pngPaethBytes raw from end bpp prev d
    _ -> pure ()   -- None (and unknown): the row is already itself

-- The pixel-at-a-time loops below read a pixel as one little-endian word
-- (otherwise every row takes the byte loops).
pngWordsOk :: Bool
pngWordsOk = targetByteOrder == LittleEndian

{-# INLINE pngRd32 #-}
pngRd32 :: STUArray s Int Word8 -> Int -> ST s Word64
pngRd32 (STUArray _ _ _ m) (I# i) = ST $ \s -> case readWord8ArrayAsWord32# m i s of
  (# s', v #) -> (# s', fromIntegral (W32# v) #)

{-# INLINE pngRd64 #-}
pngRd64 :: STUArray s Int Word8 -> Int -> ST s Word64
pngRd64 (STUArray _ _ _ m) (I# i) = ST $ \s -> case readWord8ArrayAsWord64# m i s of
  (# s', v #) -> (# s', W64# v #)

{-# INLINE pngWr16 #-}
pngWr16 :: STUArray s Int Word8 -> Int -> Word64 -> ST s ()
pngWr16 (STUArray _ _ _ m) (I# i) v = case fromIntegral v of
  W16# w -> ST $ \s -> case writeWord8ArrayAsWord16# m i w s of s' -> (# s', () #)

{-# INLINE pngWr32 #-}
pngWr32 :: STUArray s Int Word8 -> Int -> Word64 -> ST s ()
pngWr32 (STUArray _ _ _ m) (I# i) v = case fromIntegral v of
  W32# w -> ST $ \s -> case writeWord8ArrayAsWord32# m i w s of s' -> (# s', () #)

{-# INLINE pngWr64 #-}
pngWr64 :: STUArray s Int Word8 -> Int -> Word64 -> ST s ()
pngWr64 (STUArray _ _ _ m) (I# i) (W64# w) =
  ST $ \s -> case writeWord8ArrayAsWord64# m i w s of s' -> (# s', () #)

-- Paeth over whole pixels of nb bytes (a literal at every call, so each
-- instance is its own loop). The byte loop reloaded the byte it had just
-- stored and took two hard-to-predict branches per byte; here the pixel to
-- the left and the one above it are carried in registers, four bytes to a
-- word with each byte in its own 16-bit lane, and 'paethLanes' predicts
-- all four at once without a branch. A pixel is loaded as 4 or 8 bytes, so
-- bytes past it ride along in the upper lanes (lanes are independent, and
-- only nb bytes are stored); a load never overlaps an earlier store of this
-- loop. Pixels whose load would pass the row's end go to the byte loop.
-- The row above is in the same array, d bytes away (a pass's first row,
-- whose row above is the zero row, takes the byte loops): one array and a
-- handful of words are all the loop keeps live, which matters to a code
-- generator that spills what does not fit in eleven registers.
{-# INLINE pngPaethWords #-}
pngPaethWords :: Int -> STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngPaethWords nb raw from end d
  | from + lw > end = pngPaethBytes raw from end nb raw d
  | nb > 4 = do
      a <- pngRd64 raw (from - nb)
      c <- pngRd64 raw (from - nb + d)
      go2 from (spread (lo32 a)) (spread (a `unsafeShiftR` 32)) (spread (lo32 c)) (spread (c `unsafeShiftR` 32))
  | otherwise = do
      a <- pngRd32 raw (from - nb)
      c <- pngRd32 raw (from - nb + d)
      go1 from (spreadN a) (spreadN c)
  where
    lw = if nb > 4 then 8 else 4 :: Int
    lo32 v = v .&. 0xffffffff
    -- Four bytes (a word below 2^32), one per 16-bit lane, and back.
    spread v0 = let v1 = (v0 .|. (v0 `unsafeShiftL` 16)) .&. 0x0000ffff0000ffff
                in (v1 .|. (v1 `unsafeShiftL` 8)) .&. 0x00ff00ff00ff00ff
    squeeze v0 = let v1 = (v0 .|. (v0 `unsafeShiftR` 8)) .&. 0x0000ffff0000ffff
                 in (v1 .|. (v1 `unsafeShiftR` 16)) .&. 0xffffffff
    -- Three bytes spread with one multiplication (see 'pngFuse'); the
    -- lanes then hold bytes 0, 2, 1, which only the store needs to know.
    spreadN v = if nb == 3 then ((v .&. 0xffffff) * 0x1000001000001) .&. 0x000000ff00ff00ff
                           else spread v
    squeezeN v = if nb == 3 then (v .|. (v `unsafeShiftR` 24)) .&. 0xffffff else squeeze v
    step a b c x = (x + paethLanes a b c) .&. 0x00ff00ff00ff00ff
    go1 !i !a !c
      | i + 4 > end = pngPaethBytes raw i end nb raw d
      | otherwise = do
          x <- pngRd32 raw i
          b0 <- pngRd32 raw (i + d)
          let b = spreadN b0
              r = step a b c (spreadN x)
              o = squeezeN r
          case nb of
            1 -> unsafeWrite raw i (fromIntegral o)
            2 -> pngWr16 raw i o
            3 -> pngWr16 raw i o >> unsafeWrite raw (i + 2) (fromIntegral (o `unsafeShiftR` 16))
            _ -> pngWr32 raw i o
          go1 (i + nb) r b
    go2 !i !a0 !a1 !c0 !c1
      | i + 8 > end = pngPaethBytes raw i end nb raw d
      | otherwise = do
          x <- pngRd64 raw i
          bw <- pngRd64 raw (i + d)
          let b0 = spread (lo32 bw)
              b1 = spread (bw `unsafeShiftR` 32)
              r0 = step a0 b0 c0 (spread (lo32 x))
              r1 = step a1 b1 c1 (spread (x `unsafeShiftR` 32))
              o1 = squeeze r1
          pngWr32 raw i (squeeze r0)
          if nb == 6 then pngWr16 raw (i + 4) o1 else pngWr32 raw (i + 4) o1
          go2 (i + nb) r0 r1 b0 b1

-- The Paeth predictor of four byte triples at once, each byte in a 16-bit
-- lane. With u = 2a+b, v = a+2b and k = 3c, 'paethPredict's two tests
-- (max a b <= 3c-a-b, and 3c-a-b <= min a b) are "u <= k and v <= k" and
-- "u >= k and v >= k": four differences whose sign, biased into bit 15 of
-- the lane, is the answer, and none of which needs more than two operations
-- on a, the value that arrives last. No lane borrows from its neighbour:
-- every biased difference lies within 0x8000 +- 765.
{-# INLINE paethLanes #-}
paethLanes :: Word64 -> Word64 -> Word64 -> Word64
paethLanes a b c =
  let h = 0x8000800080008000
      k = c + c + c
      a2 = a + a
      t0 = (k + h) - b
      bh = b + h
      s0 = bh - k
      e1 = t0 - a2                         -- u <= k
      e2 = (t0 - b) - a                    -- v <= k
      f1 = s0 + a2                         -- u >= k
      f2 = (s0 + b) + a                    -- v >= k
      g  = bh - a                          -- a <= b
      c1 = e1 .&. e2                       -- take min a b
      c2 = f1 .&. f2                       -- else take max a b
      sw = (c1 `xor` c2) .&. g
      mask q = let s = q .&. h in s - (s `unsafeShiftR` 15)
      ma = mask (c2 `xor` sw)              -- the answer is a
      mb = mask (c1 `xor` sw)              -- the answer is b
  in c `xor` ((c `xor` a) .&. ma) `xor` ((c `xor` b) .&. mb)

pngPaeth1, pngPaeth2, pngPaeth3, pngPaeth4, pngPaeth6, pngPaeth8
  :: STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngPaeth1 raw from end d
  | from >= end = pure ()
  | otherwise = do
      a0 <- unsafeRead raw (from - 1)
      c0 <- unsafeRead raw (from - 1 + d)
      go from (fromIntegral a0 :: Int) (fromIntegral c0 :: Int)
  where
    -- One byte per pixel: nothing for the lanes to share, so one scalar
    -- chain, 'paethPredict' with its two comparisons as sign masks.
    go !i !a !c
      | i >= end = pure ()
      | otherwise = do
          x <- unsafeRead raw i
          b0 <- unsafeRead raw (i + d)
          let b = fromIntegral b0 :: Int
              dd = a - b
              dm = dd .&. (dd `unsafeShiftR` 63)
              lo = b + dm; hi = a - dm
              t = 3*c - a - b
              m1 = (t - hi) `unsafeShiftR` 63      -- all ones unless hi <= t
              m2 = (lo - t) `unsafeShiftR` 63      -- all ones unless t <= lo
              inner = hi `xor` ((hi `xor` c) .&. m2)
              p = lo `xor` ((lo `xor` inner) .&. m1)
              r = (fromIntegral x + p) .&. 255
          unsafeWrite raw i (fromIntegral r)
          go (i + 1) r b
pngPaeth2 raw from end d = pngPaethWords 2 raw from end d
pngPaeth3 raw from end d = pngPaethWords 3 raw from end d
pngPaeth4 raw from end d = pngPaethWords 4 raw from end d
pngPaeth6 raw from end d = pngPaethWords 6 raw from end d
pngPaeth8 raw from end d = pngPaethWords 8 raw from end d
{-# NOINLINE pngPaeth1 #-}
{-# NOINLINE pngPaeth2 #-}
{-# NOINLINE pngPaeth3 #-}
{-# NOINLINE pngPaeth4 #-}
{-# NOINLINE pngPaeth6 #-}
{-# NOINLINE pngPaeth8 #-}

-- One row of 8-bit RGB (nb 3) or RGBA (nb 4), from its filtered bytes at i
-- straight to its RGBA output at o, in the same buffer; the row above is
-- read from the output, wd = 4w bytes back, so the row is touched once and
-- never stored unfiltered. ft and nb are literals at every call. Writing
-- pixel p never reaches a filtered byte not yet read: the output of p ends
-- at o + 4(p+1), the filtered bytes of p+1 start at i + nb(p+1), and the
-- first is no later at p+1 = 0 (the output row starts no later than the
-- row's filter byte) and at p+1 = w (the in-place argument in 'decodePNG'),
-- so everywhere between. Sub, Up and Average add byte lanes of whole pixel
-- words ('swarAdd'); Paeth is 'paethLanes'. The pixel left of the first is
-- zero, which is every filter's rule for it (Paeth of (0, b, 0) is b). An
-- RGB pixel is loaded as four bytes, the fourth being the next pixel's
-- first; so the row's last pixel, whose fourth byte may lie past the
-- buffer, is 'pngLastPixel''s.
{-# INLINE pngFuse #-}
pngFuse :: Int -> Int -> STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngFuse ft nb buf i0 o0 w = go i0 o0 0 0
  where
    !oLast = o0 + 4*(w - 1)
    !wd = 4*w
    spread v0 = let v1 = (v0 .|. (v0 `unsafeShiftL` 16)) .&. 0x0000ffff0000ffff
                in (v1 .|. (v1 `unsafeShiftL` 8)) .&. 0x00ff00ff00ff00ff
    squeeze v0 = let v1 = (v0 .|. (v0 `unsafeShiftR` 8)) .&. 0x0000ffff0000ffff
                 in v1 .|. (v1 `unsafeShiftR` 16)
    -- Three bytes to lanes with one multiplication: the three copies it
    -- adds (0, 24 and 48 bits up) do not overlap, and bytes 0, 2 and 1 are
    -- then at bits 0, 16 and 32. The lanes' order is nobody's business but
    -- the store's, which shifts byte 1 back down.
    spread3 v = ((v .&. 0xffffff) * 0x1000001000001) .&. 0x000000ff00ff00ff
    put o v = pngWr32 buf o (if nb == 3 then v .|. 0xff000000 else v)
    go !i !o !a !c
      | o >= oLast = pngLastPixel ft nb buf i o wd
      | otherwise = do
          x <- pngRd32 buf i
          case ft of
            1 -> do let r = swarAdd x a
                    put o r; go (i + nb) (o + 4) r 0
            2 -> do b <- pngRd32 buf (o - wd)
                    put o (swarAdd x b); go (i + nb) (o + 4) 0 0
            3 -> do b <- pngRd32 buf (o - wd)
                    let r = swarAdd x ((a .&. b) + (((a `xor` b) .&. 0xfefefefefefefefe) `unsafeShiftR` 1))
                    put o r; go (i + nb) (o + 4) r 0
            4 -> do b0 <- pngRd32 buf (o - wd)
                    if nb == 3
                      then do
                        let b = spread3 b0
                            r = (spread3 x + paethLanes a b c) .&. 0x000000ff00ff00ff
                        put o ((r .|. (r `unsafeShiftR` 24)) .&. 0xffffff)
                        go (i + nb) (o + 4) r b
                      else do
                        let b = spread b0
                            r = (spread x + paethLanes a b c) .&. 0x00ff00ff00ff00ff
                        put o (squeeze r); go (i + nb) (o + 4) r b
            _ -> do put o x; go (i + nb) (o + 4) 0 0

-- The last pixel of a 'pngFuse' row, a byte at a time (wd = 4w). Strict in
-- its numbers: boxed, they cost the caller's loop a heap check per pixel.
pngLastPixel :: Int -> Int -> STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngLastPixel !ft !nb buf !i !o !wd = go 0
  where
    rdI j = (fromIntegral :: Word8 -> Int) <$> unsafeRead buf j
    go !ch
      | ch >= nb = when (nb == 3) $ unsafeWrite buf (o + 3) 255
      | otherwise = do
          x <- rdI (i + ch)
          b <- rdI (o - wd + ch)
          a <- if wd > 4 then rdI (o - 4 + ch) else pure 0
          c <- if wd > 4 then rdI (o - wd - 4 + ch) else pure 0
          unsafeWrite buf (o + ch) (fromIntegral (x + paethPredict ft a b c))
          go (ch + 1)

-- (filter type, buffer, filtered bytes, output offset, width)
pngFuseRow3, pngFuseRow4 :: Int -> STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngFuseRow3 ft buf i o w = case ft of
  1 -> pngFuse 1 3 buf i o w
  2 -> pngFuse 2 3 buf i o w
  3 -> pngFuse 3 3 buf i o w
  4 -> pngFuse 4 3 buf i o w
  _ -> pngFuse 0 3 buf i o w
pngFuseRow4 ft buf i o w = case ft of
  1 -> pngFuse 1 4 buf i o w
  2 -> pngUpRow4 buf i o w
  3 -> pngFuse 3 4 buf i o w
  4 -> pngFuse 4 4 buf i o w
  _ -> copyBytesU8 buf i buf o (4*w)     -- None: the row is its output
{-# NOINLINE pngFuseRow3 #-}
{-# NOINLINE pngFuseRow4 #-}

-- An RGBA row under Up, two pixels at a time: no pixel depends on its
-- neighbour, and filtered and output bytes are the same four per pixel.
-- (Each word is read before the write that may overlap it.)
pngUpRow4 :: STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngUpRow4 buf !i0 !o0 !w = go i0 o0
  where
    !wd = 4*w
    !oEnd = o0 + wd
    go !i !o
      | o + 8 <= oEnd = do
          x <- pngRd64 buf i
          b <- pngRd64 buf (o - wd)
          pngWr64 buf o (swarAdd x b)
          go (i + 8) (o + 8)
      | o < oEnd = do
          x <- pngRd32 buf i
          b <- pngRd32 buf (o - wd)
          pngWr32 buf o (swarAdd x b)
      | otherwise = pure ()

-- Byte-wise addition of two words: no carry crosses a lane.
{-# INLINE swarAdd #-}
swarAdd :: Word64 -> Word64 -> Word64
swarAdd x y = ((x .&. 0x7f7f7f7f7f7f7f7f) + (y .&. 0x7f7f7f7f7f7f7f7f))
              `xor` ((x `xor` y) .&. 0x8080808080808080)

-- A row of palette indices at 1, 2 or 4 bits (bd, a literal at every call)
-- to RGBA: one read per packed byte and one table word per pixel, rather
-- than a byte read, a shift and a mask per pixel. The pixels of the last,
-- partly used byte are the tail loop's. In place this keeps the argument in
-- 'decodePNG': a byte's pixels end, in the output, no later than its last
-- pixel alone did.
{-# INLINE pngPalRow #-}
pngPalRow :: Int -> UArray Int Word32 -> STUArray s Int Word8 -> Int
          -> STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngPalRow bd pal src ro out o0 st n = go 0 o0
  where
    !ppb = 8 `quot` bd
    !full = n `quot` ppb
    !m = (1 `unsafeShiftL` bd) - 1 :: Int
    put o idx = pngWr32 out o (fromIntegral (pal `unsafeAt` idx))
    go !j !o
      | j >= full = tailPx (full * ppb) o
      | otherwise = do
          v <- (fromIntegral :: Word8 -> Int) <$> unsafeRead src (ro + j)
          case bd of
            4 -> do put o (v `unsafeShiftR` 4); put (o + st) (v .&. 15)
            2 -> do put o (v `unsafeShiftR` 6)
                    put (o + st) ((v `unsafeShiftR` 4) .&. 3)
                    put (o + 2*st) ((v `unsafeShiftR` 2) .&. 3)
                    put (o + 3*st) (v .&. 3)
            _ -> do put o (v `unsafeShiftR` 7)
                    put (o + st) ((v `unsafeShiftR` 6) .&. 1)
                    put (o + 2*st) ((v `unsafeShiftR` 5) .&. 1)
                    put (o + 3*st) ((v `unsafeShiftR` 4) .&. 1)
                    put (o + 4*st) ((v `unsafeShiftR` 3) .&. 1)
                    put (o + 5*st) ((v `unsafeShiftR` 2) .&. 1)
                    put (o + 6*st) ((v `unsafeShiftR` 1) .&. 1)
                    put (o + 7*st) (v .&. 1)
          go (j + 1) (o + ppb*st)
    tailPx !px !o
      | px >= n = pure ()
      | otherwise = do
          v <- (fromIntegral :: Word8 -> Int) <$> unsafeRead src (ro + (px*bd) `unsafeShiftR` 3)
          put o ((v `unsafeShiftR` (8 - bd - ((px*bd) .&. 7))) .&. m)
          tailPx (px + 1) (o + st)

pngPalRow1, pngPalRow2, pngPalRow4
  :: UArray Int Word32 -> STUArray s Int Word8 -> Int
  -> STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngPalRow1 pal src ro out o0 st n = pngPalRow 1 pal src ro out o0 st n
pngPalRow2 pal src ro out o0 st n = pngPalRow 2 pal src ro out o0 st n
pngPalRow4 pal src ro out o0 st n = pngPalRow 4 pal src ro out o0 st n
{-# NOINLINE pngPalRow1 #-}
{-# NOINLINE pngPalRow2 #-}
{-# NOINLINE pngPalRow4 #-}

-- Sub (ft 1) or Average (ft 3) over whole pixels of nb bytes, in place,
-- both literals at every call. As in 'pngPaethWords' the left pixel is
-- carried in a register and the row above is d bytes away in the same
-- array, but a pixel stays packed: both filters are additions within byte
-- lanes ('swarAdd'; the average of two bytes is their common bits plus half
-- their differing ones). Bytes loaded past the pixel are lanes nobody
-- stores.
{-# INLINE pngAddWords #-}
pngAddWords :: Int -> Int -> STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngAddWords ft nb raw from end d
  | from + lw > end = bytes from
  | otherwise = load (from - nb) >>= go from
  where
    lw = if nb > 4 then 8 else 4 :: Int
    load i = if nb > 4 then pngRd64 raw i else pngRd32 raw i
    bytes i = if ft == 1 then pngSubBytes raw i end nb else pngAvgBytes raw i end nb raw d
    go !i !a
      | i + lw > end = bytes i
      | otherwise = do
          x <- load i
          r <- if ft == 1 then pure (swarAdd x a) else do
                 b <- load (i + d)
                 pure (swarAdd x ((a .&. b) + (((a `xor` b) .&. 0xfefefefefefefefe) `unsafeShiftR` 1)))
          case nb of
            1 -> unsafeWrite raw i (fromIntegral r)
            2 -> pngWr16 raw i r
            3 -> pngWr16 raw i r >> unsafeWrite raw (i + 2) (fromIntegral (r `unsafeShiftR` 16))
            4 -> pngWr32 raw i r
            6 -> pngWr32 raw i r >> pngWr16 raw (i + 4) (r `unsafeShiftR` 32)
            _ -> pngWr64 raw i r
          go (i + nb) r

-- (bytes per pixel, buffer, from, end[, distance to the row above])
pngSubWords :: Int -> STUArray s Int Word8 -> Int -> Int -> ST s ()
pngSubWords bpp raw from end = case bpp of
  1 -> pngAddWords 1 1 raw from end 0
  2 -> pngAddWords 1 2 raw from end 0
  3 -> pngAddWords 1 3 raw from end 0
  4 -> pngAddWords 1 4 raw from end 0
  6 -> pngAddWords 1 6 raw from end 0
  8 -> pngAddWords 1 8 raw from end 0
  _ -> pngSubBytes raw from end bpp
{-# NOINLINE pngSubWords #-}

pngAvgWords :: Int -> STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngAvgWords bpp raw from end d = case bpp of
  1 -> pngAddWords 3 1 raw from end d
  2 -> pngAddWords 3 2 raw from end d
  3 -> pngAddWords 3 3 raw from end d
  4 -> pngAddWords 3 4 raw from end d
  6 -> pngAddWords 3 6 raw from end d
  8 -> pngAddWords 3 8 raw from end d
  _ -> pngAvgBytes raw from end bpp raw d
{-# NOINLINE pngAvgWords #-}

-- Up, eight bytes at a time; the row above is d bytes away.
pngUpWords :: STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngUpWords raw from end d = go from
  where go !i | i + 8 > end = pngUpBytes raw i end raw d
              | otherwise = do
                  x <- pngRd64 raw i
                  b <- pngRd64 raw (i + d)
                  pngWr64 raw i (swarAdd x b)
                  go (i + 8)

-- Where to cut a pass of ph rows (filter bytes at l0, l0 + 1 + rb, ...)
-- into about njobs runs that can be unfiltered independently: a run starts
-- at a row whose filter does not read the row above (None, Sub or an
-- unknown type; the first row reads zeros). Encoders that choose a filter
-- per row emit such rows regularly. The answer is [] when the cut is not
-- worth making: fewer than two runs, one run of more than half the rows
-- (the workers would wait for it), or mostly rows that need no work.
pngParJobs :: STUArray s Int Word8 -> Int -> Int -> Int -> Int -> ST s [(Int, Int)]
pngParJobs raw l0 rb ph njobs = go 1 0 1 0 0 []
  where
    -- y: row; s: start of the open run; k: next cut is due at row k*ph/njobs;
    -- dep: rows that read the row above; big: longest run so far.
    go !y !s !k !dep !big acc
      | y >= ph =
          let runs = reverse ((s, ph) : acc)
              big' = max big (ph - s)
          in pure (if null acc || 2*big' > ph || 2*dep < ph then [] else runs)
      | otherwise = do
          ft <- unsafeRead raw (l0 + y*(1+rb))
          let needsAbove = ft >= 2 && ft <= 4
          if not needsAbove && y*njobs >= k*ph
            then go (y + 1) y (y*njobs `quot` ph + 1) dep (max big (y - s)) ((s, y) : acc)
            else go (y + 1) s k (if needsAbove then dep + 1 else dep) big acc

-- Whether at least half of a pass's rows read the row above.
pngMostlyDependent :: STUArray s Int Word8 -> Int -> Int -> Int -> ST s Bool
pngMostlyDependent raw l0 rb ph = go 0 (0 :: Int)
  where go !y !dep | y >= ph = pure (2*dep >= ph)
                   | otherwise = do
                       ft <- unsafeRead raw (l0 + y*(1+rb))
                       go (y + 1) (if ft >= 2 && ft <= 4 then dep + 1 else dep)

-- Worker k of nw: rows k, k + nw, ... of a pass, unfiltered in place. A row
-- is taken in chunks of whole pixels; before a chunk ending at byte q, the
-- worker waits until the row above has finished its bytes up to q, which is
-- everything the chunk reads of it (prog holds each row's finished bytes,
-- read and written with full barriers, so the bytes are visible before the
-- count is). A row's own bytes are written by its worker alone. The wait
-- is 'pngAwait'; rowDone holds an MVar per row, filled when the row is
-- finished, for a waiter that has given up spinning.
pngWaveJob :: STUArray s Int Word8 -> Int -> Int -> Int -> Int
           -> STUArray s Int Word8 -> STUArray s Int Int -> Array Int (MVar ())
           -> Int -> Int -> ST s ()
pngWaveJob raw !l0 !bpp !rb !ph zrow prog rowDone !nw !k = rows k pngAwaitMax
  where
    !chunk = bpp * 1024
    -- pat: this worker's patience ('pngAwait'), restored now and then so a
    -- passing shortage of cores does not cost the rest of the picture.
    rows !y !pat
      | y >= ph = pure ()
      | otherwise = do
          pat' <- chunks y 0 pat
          unsafeIOToST (putMVar (rowDone A.! y) ())
          rows (y + nw) (if (y `quot` nw) .&. 63 == 63 then pngAwaitMax else pat')
    chunks !y !p !pat
      | p >= rb = pure pat
      | otherwise = do
          let !q = min rb (p + chunk)
              !l = l0 + y*(1+rb)
          pat' <- if y == 0
            then pat <$ unfilterPngRange raw l bpp rb zrow 0 False p q
            else do
              pat1 <- pngAwait ((>= q) <$> atomicReadInt prog (y - 1))
                               (readMVar (rowDone A.! (y - 1))) pat
              unfilterPngRange raw l bpp rb raw (l - rb) True p q
              pure pat1
          atomicWriteInt prog y q
          chunks y q pat'

-- Wait for another worker: until @ready@ answers True, which it certainly
-- does once @block@ returns (here: the row above is finished, announced
-- through its MVar). The wait escalates. It spins first, because what it
-- waits for is usually a fraction of a chunk away (microseconds) and
-- blocking costs more than that; between rounds it yields, which lets a
-- worker sharing this capability run. But 'yield' hands over only to
-- another Haskell thread on the same capability: with none there this OS
-- thread keeps its core, and if the worker it waits for has no core of its
-- own (more capabilities than the process may use: an affinity mask, a
-- busy machine) that worker does not move until the kernel preempts us, a
-- timeslice per chunk. Measured, a 4096x4096 picture took 90 s on one core
-- with four capabilities. So after @pat@ rounds it blocks, which gives the
-- core away and is woken by the worker itself rather than by a timer
-- (sleeping in steps of 30 us and up still took 3 s for that picture: a
-- poll per chunk).
--
-- The patience adapts, and the answer is the next wait's. It has to be
-- long while the workers all run: a worker just woken takes tens of
-- microseconds to publish its first chunk, and a waiter that gave up
-- sooner would block for the whole row, as would the one behind it, and
-- the stage would run one row at a time for good (measured: 143 ms became
-- 226 ms with a fixed short patience). It has to be short when they do
-- not, since every round spent spinning is then a round the awaited worker
-- cannot have. So a wait that had to block halves it, and one that
-- spinning settled doubles it, up to 'pngAwaitMax'.
-- The yields and the block are also where a kill reaches a waiting worker.
{-# INLINE pngAwait #-}
pngAwait :: ST s Bool -> IO () -> Int -> ST s Int
pngAwait ready block !pat = do
  ok0 <- ready
  if ok0 then pure pat else spin (1 :: Int) (0 :: Int)
  where
    spin !n !rounds = do
      ok <- ready
      if ok then pure (min pngAwaitMax (2 * pat))
        else if n < 200 then spin (n + 1) rounds
        else if rounds < pat then unsafeIOToST yield >> spin 0 (rounds + 1)
        else max 1 (pat `quot` 2) <$ unsafeIOToST block

pngAwaitMax :: Int
pngAwaitMax = 512

-- Whether a lazy chunk list has at least @n@ bytes, forcing only as many
-- prefix chunks as needed to tell.
hasAtLeastBytes :: Int -> [BS.ByteString] -> Bool
hasAtLeastBytes !n _ | n <= 0 = True
hasAtLeastBytes _ []          = False
hasAtLeastBytes !n (c:cs)     = hasAtLeastBytes (n - BS.length c) cs

-- Cold blocking helper for 'pngWaitSafe': publishes waiting[w*8] = 1 (waiting
-- on inflate) under a full barrier before re-checking meta[0], then blocks on
-- wake until meta[0] > y or meta[0] < 0.
{-# NOINLINE pngBlockSafe #-}
pngBlockSafe :: STUArray s Int Int -> STUArray s Int Int
             -> Int -> MVar () -> Int -> ST s ()
pngBlockSafe meta waiting !w wake !y = go
  where
    !slot = w * 8
    go = do
      _ <- unsafeIOToST (tryTakeMVar wake)
      atomicWriteInt waiting slot 1
      s <- atomicReadInt meta 0
      if s > y || s < 0
        then atomicWriteInt waiting slot 0
        else do
          unsafeIOToST (takeMVar wake)
          atomicWriteInt waiting slot 0
          s2 <- atomicReadInt meta 0
          unless (s2 > y || s2 < 0) go

-- Cold blocking helper for 'pngWaitProg': publishes waiting[w*8] = 2 (waiting
-- on row progress) under a full barrier before re-checking prog[r] and meta[0].
{-# NOINLINE pngBlockProg #-}
pngBlockProg :: STUArray s Int Int -> STUArray s Int Int -> STUArray s Int Int
             -> Int -> MVar () -> Int -> Int -> ST s ()
pngBlockProg prog meta waiting !w wake !r !q = go
  where
    !slot = w * 8
    go = do
      _ <- unsafeIOToST (tryTakeMVar wake)
      atomicWriteInt waiting slot 2
      v <- atomicReadInt prog r
      done <- if v >= q then pure True else (< 0) <$> atomicReadInt meta 0
      if done
        then atomicWriteInt waiting slot 0
        else do
          unsafeIOToST (takeMVar wake)
          atomicWriteInt waiting slot 0
          v2 <- atomicReadInt prog r
          done2 <- if v2 >= q then pure True else (< 0) <$> atomicReadInt meta 0
          unless done2 go

-- Wait until inflate has released row y (meta[0] > y) or failed (meta[0] < 0),
-- using 'pngAwait' so a worker gives up its core on a core-constrained machine.
-- Returns updated patience (>= 1) on success, or -1 if inflate failed.
pngWaitSafe :: STUArray s Int Int -> STUArray s Int Int
            -> Int -> MVar () -> Int -> Int -> ST s Int
pngWaitSafe meta waiting !w wake !y !pat = do
  s0 <- atomicReadInt meta 0
  if s0 > y then pure pat
    else if s0 < 0 then pure (-1)
    else do
      pat' <- pngAwait
                (do s <- atomicReadInt meta 0
                    pure (s > y || s < 0))
                (unsafeSTToIO (pngBlockSafe meta waiting w wake y))
                pat
      s1 <- atomicReadInt meta 0
      pure (if s1 > y then pat' else -1)
{-# INLINE pngWaitSafe #-}

-- Wait until row r has unfiltered at least q bytes (prog[r] >= q), or inflate
-- failed (meta[0] < 0). Returns updated patience (>= 1) on success, or -1 on
-- abort.
pngWaitProg :: STUArray s Int Int -> STUArray s Int Int -> STUArray s Int Int
            -> Int -> MVar () -> Int -> Int -> Int -> ST s Int
pngWaitProg prog meta waiting !w wake !r !q !pat = do
  v0 <- atomicReadInt prog r
  if v0 >= q then pure pat
    else do
      pat' <- pngAwait
                (do v <- atomicReadInt prog r
                    if v >= q then pure True
                      else (< 0) <$> atomicReadInt meta 0)
                (unsafeSTToIO (pngBlockProg prog meta waiting w wake r q))
                pat
      v1 <- atomicReadInt prog r
      pure (if v1 >= q then pat' else -1)
{-# INLINE pngWaitProg #-}

-- Pipelined wavefront unfilter worker k of nWave: rows k, k + nWave, ...
-- Waits for inflate to release row y past the 32 KiB lookback window, then
-- unfilters in place and wakes the next wave worker and converter if either
-- is blocked on this row.
{-# NOINLINE pngWavePipeJob #-}
pngWavePipeJob :: STUArray s Int Word8 -> Int -> Int -> Int -> Int
               -> STUArray s Int Word8 -> STUArray s Int Int -> STUArray s Int Int
               -> STUArray s Int Int -> Array Int (MVar ()) -> Int -> Int -> ST s ()
pngWavePipeJob raw !l0 !bpp !rb !ph zrow prog meta waiting wakes !nWave !k = rows k pngAwaitMax
  where
    !stride   = 1 + rb
    !chunk    = bpp * 1024
    !wake     = wakes A.! k
    !nextK    = if k + 1 == nWave then 0 else k + 1
    !nextWake = wakes A.! nextK
    !convWake = wakes A.! nWave
    restorePat !y !p = if (y `quot` nWave) .&. 63 == 63 then pngAwaitMax else p
    signalRowDone = do
      when (nWave > 1) $ do
        wt <- atomicReadInt waiting (nextK * 8)
        when (wt == 2) $ unsafeIOToST (void (tryPutMVar nextWake ()))
      wtc <- atomicReadInt waiting (nWave * 8)
      when (wtc == 2) $ unsafeIOToST (void (tryPutMVar convWake ()))
    rows !y !pat
      | y >= ph = pure ()
      | otherwise = do
          pat1 <- pngWaitSafe meta waiting k wake y pat
          when (pat1 >= 0) $ do
            let !l = l0 + y * stride
            ft <- unsafeRead raw l
            if ft == 0 || ft > 4
              then do
                atomicWriteInt prog y rb
                signalRowDone
                rows (y + nWave) (restorePat y pat1)
              else if y == 0 || ft == 1
              then do
                let !wOk = y > 0
                    goInd !p
                      | p >= rb = pure ()
                      | otherwise = do
                          let !q = min rb (p + chunk)
                          unfilterPngRange raw l bpp rb zrow 0 wOk p q
                          atomicWriteInt prog y q
                          goInd q
                goInd 0
                signalRowDone
                rows (y + nWave) (restorePat y pat1)
              else do
                let goDep !p !patC
                      | p >= rb = pure patC
                      | otherwise = do
                          let !q = min rb (p + chunk)
                          patC' <- pngWaitProg prog meta waiting k wake (y - 1) q patC
                          if patC' < 0 then pure (-1) else do
                            unfilterPngRange raw l bpp rb raw (l - rb) True p q
                            atomicWriteInt prog y q
                            goDep q patC'
                pat2 <- goDep 0 pat1
                when (pat2 >= 0) $ do
                  signalRowDone
                  rows (y + nWave) (restorePat y pat2)

atomicReadInt :: STUArray s Int Int -> Int -> ST s Int
atomicReadInt (STUArray _ _ _ m) (I# i) = ST $ \s -> case atomicReadIntArray# m i s of
  (# s', v #) -> (# s', I# v #)
{-# INLINE atomicReadInt #-}

atomicWriteInt :: STUArray s Int Int -> Int -> Int -> ST s ()
atomicWriteInt (STUArray _ _ _ m) (I# i) (I# v) =
  ST $ \s -> case atomicWriteIntArray# m i v s of s' -> (# s', () #)
{-# INLINE atomicWriteInt #-}

-- A row of 8-bit RGB to opaque RGBA, a pixel per word. The fourth byte
-- loaded is the next pixel's first, so the last pixel goes a byte at a
-- time; in place, each word is read before the write that may overlap it.
pngRgbRow :: STUArray s Int Word8 -> Int -> STUArray s Int Word8 -> Int -> Int -> ST s ()
pngRgbRow src !ro out !o0 !n = go ro o0
  where
    !oLast = o0 + 4*(n - 1)
    go !i !o
      | o < oLast = do
          x <- pngRd32 src i
          pngWr32 out o (x .|. 0xff000000)
          go (i + 3) (o + 4)
      | otherwise = do
          r <- unsafeRead src i
          g <- unsafeRead src (i + 1)
          b <- unsafeRead src (i + 2)
          unsafeWrite out o r; unsafeWrite out (o + 1) g; unsafeWrite out (o + 2) b
          unsafeWrite out (o + 3) 255

-- The byte-at-a-time filter loops over raw[from, end), in place.
pngSubBytes :: STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
pngSubBytes raw from end bpp = go from
  where go !i | i >= end = pure ()
              | otherwise = do
                  v <- unsafeRead raw i
                  a <- unsafeRead raw (i - bpp)
                  unsafeWrite raw i (v + a)
                  go (i + 1)

pngUpBytes :: STUArray s Int Word8 -> Int -> Int -> STUArray s Int Word8 -> Int -> ST s ()
pngUpBytes raw from end prev d = go from
  where go !i | i >= end = pure ()
              | otherwise = do
                  v <- unsafeRead raw i
                  b <- unsafeRead prev (i + d)
                  unsafeWrite raw i (v + b)
                  go (i + 1)

pngAvgBytes :: STUArray s Int Word8 -> Int -> Int -> Int -> STUArray s Int Word8 -> Int -> ST s ()
pngAvgBytes raw from end bpp prev d = go from
  where go !i | i >= end = pure ()
              | otherwise = do
                  v <- unsafeRead raw i
                  a <- unsafeRead raw (i - bpp)
                  b <- unsafeRead prev (i + d)
                  let m = (fromIntegral a + fromIntegral b :: Int) `shiftR` 1
                  unsafeWrite raw i (v + fromIntegral m)
                  go (i + 1)

pngPaethBytes :: STUArray s Int Word8 -> Int -> Int -> Int -> STUArray s Int Word8 -> Int -> ST s ()
pngPaethBytes raw from end bpp prev d = go from
  where go !i | i >= end = pure ()
              | otherwise = do
                  v <- unsafeRead raw i
                  a <- unsafeRead raw (i - bpp)
                  b <- unsafeRead prev (i + d)
                  c <- unsafeRead prev (i + d - bpp)
                  let pr = paethPredict 4 (fromIntegral a) (fromIntegral b) (fromIntegral c)
                  unsafeWrite raw i (v + fromIntegral pr)
                  go (i + 1)

-- Convert one pixel (component samples) from an unfiltered scanline to RGBA.
{-# INLINE pngPixel #-}
pngPixel :: STUArray s Int Word8 -> Int -> Int -> Int -> Int
         -> (Int -> Int) -> (Int -> (Int,Int,Int)) -> (Int -> Int)
         -> Maybe Int -> Maybe (Int,Int,Int) -> Int
         -> ST s (Int,Int,Int,Int)
pngPixel recon rowOff bd ct chans scale palAt palAlpha grayTrans rgbTrans px = do
  let samp c = rawSampleST recon rowOff bd chans px c
  case ct of
    0 -> do s <- samp 0
            let g = scale s; al = if grayTrans == Just s then 0 else 255
            pure (g,g,g,al)
    2 -> do r <- samp 0; g <- samp 1; b <- samp 2
            let al = if rgbTrans == Just (r,g,b) then 0 else 255
            pure (scale r, scale g, scale b, al)
    3 -> do i <- samp 0
            let (r,g,b) = palAt i
            pure (r,g,b, palAlpha i)
    4 -> do g <- samp 0; al <- samp 1
            let gg = scale g in pure (gg,gg,gg, scale al)
    6 -> do r <- samp 0; g <- samp 1; b <- samp 2; al <- samp 3
            pure (scale r, scale g, scale b, scale al)
    _ -> pure (0,0,0,255)

-- Raw sample value (unscaled) from a scanline, handling 1/2/4/8/16-bit depths.
{-# INLINE rawSampleST #-}
rawSampleST :: STUArray s Int Word8 -> Int -> Int -> Int -> Int -> Int -> ST s Int
rawSampleST recon rowOff bd chans x c
  | bd == 8  = fromIntegral <$> rd recon (rowOff + x*chans + c)
  | bd == 16 = do hi <- rd recon (rowOff + 2*(x*chans+c))
                  lo <- rd recon (rowOff + 2*(x*chans+c) + 1)
                  pure (fromIntegral hi * 256 + fromIntegral lo)
  | otherwise = do                          -- sub-byte (gray/palette, chans==1)
      let bitIndex = x * bd
          byteI    = rowOff + bitIndex `div` 8
          within   = bitIndex `mod` 8
          shiftAmt = 8 - bd - within
          mask     = (1 `shiftL` bd) - 1
      byte <- rd recon byteI
      pure ((fromIntegral byte `shiftR` shiftAmt) .&. mask)

-- A big-endian 16-bit sample scaled to 8 bits as 'pngPixel' scales it:
-- (hi*256 + lo) * 255 `div` 65535 is exactly hi, less one when lo < hi
-- (checked for all 65536 inputs), so no division is needed.
{-# INLINE s16 #-}
s16 :: STUArray s Int Word8 -> Int -> ST s Word8
s16 recon i = do
  hi <- unsafeRead recon i
  lo <- unsafeRead recon (i + 1)
  pure (if lo < hi then hi - 1 else hi)

-- A one-channel sample (palette index) at depth 1/2/4/8, unchecked: the
-- converters only ask for pixels inside the row.
{-# INLINE rawSampleU #-}
rawSampleU :: STUArray s Int Word8 -> Int -> Int -> Int -> ST s Int
rawSampleU recon rowOff bd x
  | bd == 8 = fromIntegral <$> unsafeRead recon (rowOff + x)
  | otherwise = do
      let bitIndex = x * bd
          shiftAmt = 8 - bd - (bitIndex .&. 7)
      byte <- unsafeRead recon (rowOff + (bitIndex `shiftR` 3))
      pure ((fromIntegral byte `shiftR` shiftAmt) .&. ((1 `shiftL` bd) - 1))

rd :: STUArray s Int Word8 -> Int -> ST s Word8
rd = readArray

paethPredict :: Int -> Int -> Int -> Int -> Int
paethPredict ft a b c = case ft of
  0 -> 0
  1 -> a
  2 -> b
  3 -> (a + b) `div` 2
  -- The textbook form compares |p-a|, |p-b|, |p-c| for p = a+b-c. With
  -- lo/hi the smaller/larger of a and b and t = 3c-a-b, it reduces to two
  -- comparisons (checked equal on all 2^24 byte triples).
  4 -> let lo = min a b; hi = max a b; t = 3*c - a - b
       in if hi <= t then lo else if t <= lo then hi else c
  _ -> 0

pngChannels :: Int -> Either String Int
pngChannels ct = case ct of
  0 -> Right 1; 2 -> Right 3; 3 -> Right 1; 4 -> Right 2; 6 -> Right 4
  _ -> Left ("unsupported PNG colour type " ++ show ct)

validDepth :: Int -> Int -> Bool
validDepth ct bd = case ct of
  0 -> bd `elem` [1,2,4,8,16]
  3 -> bd `elem` [1,2,4,8]
  _ -> bd `elem` [8,16]

-- Adam7 interlace passes: (xStart, yStart, xStep, yStep, passWidth, passHeight).
adam7Passes :: Int -> Int -> [(Int,Int,Int,Int,Int,Int)]
adam7Passes w h =
  [ (x0,y0,dx,dy, ceilDiv (w - x0) dx, ceilDiv (h - y0) dy)
  | (x0,y0,dx,dy) <- [(0,0,8,8),(4,0,8,8),(0,4,4,8),(2,0,4,4),(0,2,2,4),(1,0,2,2),(0,1,1,2)] ]
  where ceilDiv a b = if a <= 0 then 0 else (a + b - 1) `div` b

-- Walk PNG chunks, accumulating IHDR fields, PLTE, tRNS and non-empty IDAT slices.
pngChunks :: BS.ByteString -> Int
          -> Maybe (Int,Int,Int,Int,Int) -> BS.ByteString -> BS.ByteString -> [BS.ByteString]
          -> Either String ((Int,Int,Int,Int,Int), BS.ByteString, BS.ByteString, [BS.ByteString])
pngChunks bs pos mihdr plte trns idats
  | pos + 8 > BS.length bs = finish
  | otherwise =
      let clen  = be32 bs pos
          ctype = BS.take 4 (BS.drop (pos+4) bs)
          dstart = pos + 8
          cdata = BS.take clen (BS.drop dstart bs)
          next  = dstart + clen + 4
      in if dstart + clen > BS.length bs
           then finish
           else case map (chr8) (BS.unpack ctype) of
             "IHDR" -> let w = be32 cdata 0; h = be32 cdata 4
                           bd = at cdata 8; ct = at cdata 9; il = at cdata 12
                       in pngChunks bs next (Just (w,h,bd,ct,il)) plte trns idats
             "PLTE" -> pngChunks bs next mihdr cdata trns idats
             "tRNS" -> pngChunks bs next mihdr plte cdata idats
             "IDAT" -> pngChunks bs next mihdr plte trns (cdata : idats)
             "IEND" -> finishWith
             _      -> pngChunks bs next mihdr plte trns idats
  where
    chr8 = toEnum . fromIntegral :: Word8 -> Char
    finish = finishWith
    finishWith = case mihdr of
      Nothing -> Left "PNG missing IHDR"
      Just ih -> Right (ih, plte, trns, filter (not . BS.null) (reverse idats))

------------------------------------------------------------------------------
-- DEFLATE lives in "Cmedit.Inflate" (a leaf module), which PNG shares with the
-- PDF view's content streams. 'Huff'/'buildHuff' come from there too, for
-- VP8L's prefix codes (JPEG's tables are 'JFast', below).
------------------------------------------------------------------------------
-- JPEG: baseline AND progressive sequential DCT (Huffman). Arithmetic and
-- lossless are rejected. Both modes decode their scan(s) into a per-component
-- DCT-coefficient buffer; the picture is reconstructed (dequantise + IDCT +
-- upsample) only after every scan, so progressive's multi-pass coefficient
-- refinement and baseline's single full scan share one reconstruction path.

data JComp = JComp { jcId :: !Int, jcH :: !Int, jcV :: !Int, jcTq :: !Int }

data JFrame = JFrame { jfW :: !Int, jfH :: !Int, jfComps :: ![JComp] }

-- | Decode a JPEG to RGBA for display, turned the right way up: the
-- orientation an EXIF segment records ('jpegOrientation') is applied to the
-- pixels, as every browser and photo viewer applies it, so a phone held
-- upright shows upright (and a picture saved from the view is upright with
-- no tag at all). 'decodeJPEGSamples' (a PDF's @DCTDecode@) leaves the
-- samples as stored, because PDF ignores EXIF, and so does
-- 'decodeJPEGStored' (a Word document's pictures).
--
-- The samples are libjpeg-turbo's (its default decode: the accurate integer
-- IDCT and the triangle-filter chroma upsampling; see the reconstruction
-- kernels). A three-component file is YCbCr or RGB by libjpeg's rule: a
-- JFIF marker means YCbCr; otherwise an Adobe APP14 marker decides (its
-- transform code 0 is RGB); otherwise component ids @R@, @G@, @B@ mean RGB;
-- otherwise YCbCr.
--
-- Four-component (CMYK and YCCK) files are converted with the multiplicative
-- formula @R = (1 - C)(1 - K)@, ImageMagick's (no ICC profile is
-- interpreted; a PDF's CMYK images go through "Cmedit.PdfImage" and
-- its conversion measured from pdftoppm's output instead), after undoing the
-- Adobe convention when the file carries an Adobe APP14 marker: Photoshop
-- writes CMYK /inverted/ (0 = full ink), and every reader that honours the
-- marker (libjpeg's users, GIMP, pdf.js) un-inverts it.
decodeJPEG :: BS.ByteString -> Either String Image
decodeJPEG = decodeJPEGScaled 1

-- | Decode a JPEG to RGBA at 1/@den@ of its size, for @den@ 1, 2, 4 or 8:
-- @ceil (W/den)@ by @ceil (H/den)@ pixels, exactly the picture libjpeg-turbo
-- decodes at that scale (its default decode, scale 1/den: see the
-- reduced-size kernels), turned upright as 'decodeJPEG' is (an orientation
-- of 5 to 8 swaps the two sides). @den@ 1 is 'decodeJPEG'. The reduction
-- happens in the inverse DCT, so a smaller picture costs less to
-- reconstruct (the entropy decoding is the same at every scale) and never
-- exists at full size. The size limits apply to the /output/; the source frame is bounded
-- separately (see 'jpegFrameScaled').
decodeJPEGScaled :: Int -> BS.ByteString -> Either String Image
decodeJPEGScaled = decodeJPEGScaledAs True

-- | 'decodeJPEGScaled' without the EXIF turn: the picture as stored
-- ('jpegStoredDims'), for a container that places it itself. A Word
-- document draws a picture's stored pixels and turns or flips it by its
-- drawing's own @a:xfrm@ (what a program inserting a phone photo writes),
-- so applying EXIF as well would turn it twice.
decodeJPEGStored :: Int -> BS.ByteString -> Either String Image
decodeJPEGStored = decodeJPEGScaledAs False

decodeJPEGScaledAs :: Bool -> Int -> BS.ByteString -> Either String Image
decodeJPEGScaledAs upright den bs = do
  when' (den `notElem` [1, 2, 4, 8]) "unsupported JPEG scale"
  (w, h, comps) <- jpegFrameScaled den bs
  Right (decodeJpegImage False den (if upright then jpegOrientation bs else 1) (jpegViewMode bs comps) bs w h comps)

-- | 'decodeJPEGScaled' for a thumbnail: the same picture, upright, at
-- 1/@den@, but a progressive scan whose every component is reconstructed
-- from its DC term alone (block size 1: luma at 1/8) is not entropy-decoded
-- at all, since nothing the output reads is in it. At 1/8 that drops a
-- progressive photo's luma AC scans, most of its decode. A file with a scan
-- layout that would make the skip unsound skips nothing (see @dcSkip@ in
-- 'decodeJpegST'). Byte-identical to 'decodeJPEGScaled' on well-formed
-- files (the whole JPEG corpus, at every scale); on a corrupt one the walk
-- may resynchronise differently after a skipped scan (it resumes after the
-- scan's header, not where a reader that overran a marker stopped), so this
-- is not the display decode. Baseline files have no scan to skip, but
-- their one streamed scan does not store the AC terms of those components
-- (@acSkip@ in 'jScanRows'), with the same picture.
decodeJPEGThumb :: Int -> BS.ByteString -> Either String Image
decodeJPEGThumb den bs = do
  when' (den `notElem` [1, 2, 4, 8]) "unsupported JPEG scale"
  (w, h, comps) <- jpegFrameScaled den bs
  Right (decodeJpegImage True den (jpegOrientation bs) (jpegViewMode bs comps) bs w h comps)

-- The display colour mode of a frame's components ('decodeJPEGScaledAs').
jpegViewMode :: BS.ByteString -> [JComp] -> JOut
jpegViewMode bs comps =
  let (jfif, adobe) = jpegColourMarkers bs
      rgbCoded = not jfif && maybe (map jcId comps == [82, 71, 66]) (== 0) adobe
  -- libjpeg reads any non-zero Adobe transform on four components as
  -- YCCK (2 is the only one defined; it warns about the others).
  in if | length comps == 4 -> JView4 (maybe False (/= 0) adobe) (isJust adobe)
        | length comps == 3 && rgbCoded -> JViewRgb
        | otherwise -> JView

-- | 'decodeImage''s JPEG decode: full size when the picture is within the
-- size limits, otherwise the first of 1/2, 1/4 and 1/8 that is, so a photo
-- too large to show whole opens at a resolution it can be shown at instead
-- of being refused. The scale is chosen from the frame header alone.
-- (A caller that needs the full-size pixels, or a particular scale, calls
-- 'decodeJPEG' or 'decodeJPEGScaled'; 'jpegDims' gives the full size.)
decodeJPEGFit :: BS.ByteString -> Either String Image
decodeJPEGFit bs = decodeJPEGScaled (maybe 1 jpegFitScale (jpegDims bs)) bs

-- | The finest scale denominator (1, 2, 4 or 8) at which a JPEG of this
-- full size passes the size limits: 1 for any picture that can be shown
-- whole, 1 also when no scale fits (the decode then says why). The image
-- view never decodes finer than this ("Cmedit.EditorState"'s refinement).
jpegFitScale :: (Int, Int) -> Int
jpegFitScale (w, h) =
  head ([ d | d <- [1, 2, 4, 8], fits (scaledDim w d) (scaledDim h d) ] ++ [1])
  where fits a b = either (const False) (const True) (checkDims a b)

-- | A JPEG's full-size dimensions as shown, upright ('decodeJPEG'): the
-- frame's, swapped when the EXIF orientation turns the picture a quarter.
-- From a walk over its headers (nothing is decoded); 'Nothing' when there
-- is no frame header.
jpegDims :: BS.ByteString -> Maybe (Int, Int)
jpegDims bs = case jpegStoredDims bs of
  Just (w, h) | jpegOrientation bs >= 5 -> Just (h, w)
  d -> d

-- | A JPEG's frame dimensions as stored, before any EXIF turn (the size
-- 'decodeJPEGStored' decodes at 1/1).
jpegStoredDims :: BS.ByteString -> Maybe (Int, Int)
jpegStoredDims bs
  | BS.length bs < 2 || at bs 0 /= 0xFF || at bs 1 /= 0xD8 = Nothing
  | otherwise = case findFrame bs 2 of
      Right fr -> Just (jfW fr, jfH fr)
      Left _   -> Nothing

-- | The orientation a JPEG's EXIF data records (TIFF tag 0x0112, 1 to 8;
-- 1 is "as stored"): from the first APP1 segment before the first scan
-- that starts with @Exif@ and two zero bytes, as Chromium and libexif take
-- it, read from its first IFD. Anything absent, malformed or out of range
-- is 1: every read is bounded by the segment, and the walk by 512 markers,
-- like 'jpegColourMarkers'. XMP's copy of the tag is ignored, as browsers
-- ignore it.
jpegOrientation :: BS.ByteString -> Int
jpegOrientation bs = go 2 (0 :: Int)
  where
    n = BS.length bs
    go pos k
      | k > 512 || pos + 3 >= n = 1
      | at bs pos /= 0xFF = go (pos + 1) (k + 1)
      | otherwise =
          let m = at bs (pos + 1) in
          if m == 0xFF then go (pos + 1) (k + 1)
          else if m == 0xD8 || (m >= 0xD0 && m <= 0xD7) then go (pos + 2) (k + 1)
          else if m == 0xDA || m == 0xD9 then 1
          else
            let len = be16 bs (pos + 2); seg = pos + 4 in
            if len < 2 then 1
            else if m == 0xE1 && len >= 8 && BS.take 6 (BS.drop seg bs) == fourCC "Exif\0\0"
              then exifOrientation (BS.take (len - 8) (BS.drop (seg + 6) bs))
            else go (pos + 2 + len) (k + 1)

-- The orientation tag of an EXIF block's TIFF structure (byte order mark,
-- 42, the first IFD's offset; each IFD entry 12 bytes: tag, type, count,
-- value). The tag must be one SHORT (type 3) holding 1 to 8. The entries
-- read are those present, whatever the count claims.
exifOrientation :: BS.ByteString -> Int
exifOrientation t
  | tl < 8 = 1
  | BS.take 2 t == fourCC "II" = look False
  | BS.take 2 t == fourCC "MM" = look True
  | otherwise = 1
  where
    tl = BS.length t
    u16 big o | big       = at t o * 256 + at t (o + 1)
              | otherwise = at t o + at t (o + 1) * 256
    u32 big o | big       = u16 big o * 65536 + u16 big (o + 2)
              | otherwise = u16 big o + u16 big (o + 2) * 65536
    look big
      | u16 big 2 /= 42 || ifd < 8 || ifd + 2 > tl = 1
      | otherwise = entry 0
      where
        ifd = u32 big 4
        cnt = min (u16 big ifd) ((tl - ifd - 2) `quot` 12)
        entry i
          | i >= cnt = 1
          | u16 big e /= 0x0112 = entry (i + 1)
          | u16 big (e + 2) == 3 && u32 big (e + 4) == 1
          , let v = u16 big (e + 8), v >= 1 && v <= 8 = v
          | otherwise = 1
          where e = ifd + 2 + 12 * i

-- A dimension at 1/den: rounded up, as libjpeg sizes its scaled output.
scaledDim :: Int -> Int -> Int
scaledDim n den = (n + den - 1) `quot` den

-- | A JPEG's decoded component samples, before any colour conversion beyond
-- the JPEG-level transform: what a PDF @DCTDecode@ filter produces.
data JpegSamples = JpegSamples
  { jsWidth  :: !Int
  , jsHeight :: !Int
  , jsComps  :: !Int                  -- ^ 1, 3 or 4.
  , jsAdobe  :: !(Maybe Int)          -- ^ The Adobe APP14 transform code (0 none, 1 YCbCr, 2 YCCK), when the marker is present.
  , jsData   :: !(UArray Int Word8)
      -- ^ Four bytes per pixel, row-major: component @i@ at byte @i@, unused
      -- bytes 255. Samples are as stored (CMYK from an Adobe file is still
      -- inverted: in a PDF the image's @\/Decode@ says what they mean).
  }

-- | Decode a JPEG to its component samples, as stored (no EXIF orientation:
-- PDF ignores it). Whether the colour transform
-- (YCbCr to RGB for three components, YCCK to CMYK for four) is applied
-- follows pdf.js and libjpeg: the Adobe marker's flag when there is one,
-- else the caller's override (PDF's @\/ColorTransform@), else "yes" for three
-- components unless their ids are @R@, @G@, @B@, and "no" for four.
decodeJPEGSamples :: Maybe Bool -> BS.ByteString -> Either String JpegSamples
decodeJPEGSamples override bs = do
  (w, h, comps) <- jpegFrame bs
  let n = length comps
      adobe = jpegAdobeTransform bs
      transform = case adobe of
        Just t  -> t /= 0
        Nothing -> fromMaybe (n == 3 && map jcId comps /= [82, 71, 66]) override
      img = decodeJpegImage False 1 1 (JRaw (transform && n >= 3)) bs w h comps
  Right (JpegSamples w h n adobe (imgPix img))

-- The checked frame header: dimensions and components.
jpegFrame :: BS.ByteString -> Either String (Int, Int, [JComp])
jpegFrame = jpegFrameScaled 1

-- The frame header checked for a decode at 1/den: the size limits apply to
-- the picture decoded ('checkDims' on the output), and for den > 1 the
-- source frame has bounds of its own, because the decoder still visits
-- every one of its blocks. A file decoded streaming (a single scan that is
-- the whole picture, 'jpegStreamable') holds a few MCU rows of
-- coefficients at a time, entropy-decoded one MCU row per call, so its
-- frame may be up to 'maxJpegSourcePixels' (four times the full-size limit:
-- as large as fits at half size); any other is decoded through whole-image
-- coefficient buffers, two bytes a sample, with each scan decoded in one
-- call that a kill cannot interrupt, so it keeps the full-size pixel limit
-- exactly, and neither its memory nor the time a cancelled decode takes to
-- stop grows with the scale. Either way a side may be at most
-- 'maxJpegSourceDim'.
jpegFrameScaled :: Int -> BS.ByteString -> Either String (Int, Int, [JComp])
jpegFrameScaled den bs = do
  when' (BS.length bs < 2 || at bs 0 /= 0xFF || at bs 1 /= 0xD8) "not a JPEG file"
  fr <- findFrame bs 2
  let w = jfW fr; h = jfH fr; comps = jfComps fr
  -- When the output is past a limit the source is too (it is at least as
  -- large), so the source's own check reports it, in the file's terms.
  either (const (checkDims w h)) Right (checkDims (scaledDim w den) (scaledDim h den))
  -- Sampling factors are 1..4 and a quantisation table id 0..3; anything
  -- else divides by zero or indexes outside the tables and the planes.
  when' (any (\c -> jcH c < 1 || jcH c > 4 || jcV c < 1 || jcV c > 4 || jcTq c > 3) comps)
        "bad JPEG frame header"
  when' (null comps) "JPEG missing frame header"
  when' (not (length comps `elem` [1,3,4])) "unsupported JPEG component count"
  when (den > 1) $ do
    when' (w > maxJpegSourceDim || h > maxJpegSourceDim)
          ("image too large (" ++ show w ++ "x" ++ show h ++ ")")
    when' (w * h > (if jpegStreamable bs comps then maxJpegSourcePixels else maxPixels))
          "image exceeds the size limit"
  jpegScanWork bs w h comps
  Right (w, h, comps)

-- The largest JPEG frame decoded at a reduced scale, in pixels and per
-- side (see 'jpegFrameScaled').
maxJpegSourcePixels, maxJpegSourceDim :: Int
maxJpegSourcePixels = 4 * maxPixels
maxJpegSourceDim = 2 * maxDim

-- | The most scans a JPEG may have. A progressive file has about ten
-- (libjpeg's default script has ten), so this refuses only files built to
-- exhaust the decoder: each scan visits every block of the
-- components it codes, so 2000 empty scans in a 20 KB file at 6000x6000
-- ran for minutes. libjpeg-turbo grew a scan limit for the same attack.
maxJpegScans :: Int
maxJpegScans = 1000

-- | The block visits the scans may make, per block of the frame: ten times
-- what libjpeg's default progressive script makes (it visits a luma block
-- six times, a chroma block four). Without it, 999 scans would pass the
-- scan limit and still take minutes.
jpegVisitsPerBlock :: Int
jpegVisitsPerBlock = 64

-- Refuse a JPEG whose scans would exceed 'maxJpegScans' or the block-visit
-- budget, before decoding any of them. Every scan the decoder's walk can
-- reach starts at an FF DA byte pair and each pair is reached at most once,
-- so summing over every such pair in the file bounds the real walk from
-- above whatever the restart searches skip (a pair inside another segment
-- only adds its own, bounded, share). A scan's visits are its units times
-- its blocks per unit, as 'jScanRows' iterates them; the budget is
-- 'jpegVisitsPerBlock' per frame block plus a fixed million, so a small
-- picture is never refused for its script.
jpegScanWork :: BS.ByteString -> Int -> Int -> [JComp] -> Either String ()
jpegScanWork bs w h comps = go 2 (0 :: Int) (0 :: Int)
  where
    n = BS.length bs
    hmax = maximum (map jcH comps)
    vmax = maximum (map jcV comps)
    mpr = (w + 8*hmax - 1) `div` (8*hmax)
    mpc = (h + 8*vmax - 1) `div` (8*vmax)
    frameBlocks = sum [ mpr * jcH c * mpc * jcV c | c <- comps ]
    budget = jpegVisitsPerBlock * frameBlocks + 1000000
    -- A single-component scan iterates that component's true extent.
    ownBlocks c = let cw = (w*jcH c + hmax-1) `div` hmax
                      ch = (h*jcV c + vmax-1) `div` vmax
                  in ((cw+7) `div` 8) * ((ch+7) `div` 8)
    visits seg = case jpegScanComps bs seg comps of
      [(ci, _, _)] -> ownBlocks (comps !! ci)
      cs -> mpr * mpc * max 1 (sum [ jcH c * jcV c | (ci, _, _) <- cs, let c = comps !! ci ])
    go !p !k !work = case BS.elemIndex 0xFF (BS.drop p bs) of
      Nothing -> Right ()
      Just i
        | q + 1 >= n -> Right ()
        | at bs (q+1) /= 0xDA -> go (q+1) k work
        | k >= maxJpegScans -> Left ("JPEG has more than " ++ show maxJpegScans ++ " scans")
        | work' > budget -> Left "JPEG scans exceed the decoding work limit"
        | otherwise -> go (q+2) (k+1) work'
        where q = p + i
              work' = work + visits (q+4)

-- | What a JPEG's headers say about its decode cost, from as much of the
-- file as is given: the frame's pixel count, and how many scans (SOS marker
-- pairs) the bytes contain. 'Nothing' when no supported frame header is in
-- them. A cheap header walk; nothing is decoded.
jpegCostHint :: BS.ByteString -> Maybe (Int, Int)
jpegCostHint bs = case findFrame bs 2 of
  Right fr -> Just (jfW fr * jfH fr, scans 0 0)
  Left _   -> Nothing
  where
    n = BS.length bs
    scans !p !k = case BS.elemIndex 0xFF (BS.drop p bs) of
      Nothing -> k
      Just i  -> let q = p + i
                 in if q + 1 < n && at bs (q+1) == 0xDA then scans (q+2) (k+1 :: Int)
                    else scans (q+1) k

-- | The transform code of the Adobe APP14 segment before the first scan
-- that libjpeg honours (see 'jpegColourMarkers'), if there is one.
jpegAdobeTransform :: BS.ByteString -> Maybe Int
jpegAdobeTransform = snd . jpegColourMarkers

-- | The markers before the first scan that say what a file's components
-- are: whether there is a JFIF APP0 segment (identifier @JFIF\0@ and the
-- full 16-byte fixed part of T.871 section 10.1), and the transform code of
-- the last Adobe APP14 segment long enough to hold one (libjpeg's
-- @examine_app14@: 12 payload bytes, the transform the last), since each
-- one libjpeg reads overwrites the last.
jpegColourMarkers :: BS.ByteString -> (Bool, Maybe Int)
jpegColourMarkers bs = go 2 (0 :: Int) False Nothing
  where
    n = BS.length bs
    go pos k jfif adobe
      | k > 512 || pos + 3 >= n = (jfif, adobe)
      | at bs pos /= 0xFF = go (pos + 1) (k + 1) jfif adobe
      | otherwise =
          let m = at bs (pos + 1) in
          if m == 0xFF then go (pos + 1) (k + 1) jfif adobe
          else if m == 0xD8 || (m >= 0xD0 && m <= 0xD7) then go (pos + 2) (k + 1) jfif adobe
          else if m == 0xDA || m == 0xD9 then (jfif, adobe)
          else
            let len = be16 bs (pos + 2); seg = pos + 4
                adobe' | m == 0xEE && len >= 14 && BS.take 5 (BS.drop seg bs) == fourCC "Adobe"
                       = Just (at bs (seg + 11))
                       | otherwise = adobe
                jfif' = jfif || (m == 0xE0 && len >= 16 && BS.take 5 (BS.drop seg bs) == fourCC "JFIF\0")
            in if len < 2 then (jfif', adobe') else go (pos + 2 + len) (k + 1) jfif' adobe'

-- What 'decodeJpegImage' writes into its four bytes per pixel.
data JOut
  = JView               -- ^ RGBA for display (one component, or three that are YCbCr).
  | JViewRgb            -- ^ RGBA for display from three components that are RGB.
  | JView4 !Bool !Bool  -- ^ RGBA from four components: YCCK?, Adobe-inverted?
  | JRaw !Bool          -- ^ Component samples; apply the YCbCr/YCCK transform?

-- The row kernel a reconstruction state runs (see 'mkConv' in
-- 'decodeJpegST'): grey for display, one raw sample, YCbCr to RGB, RGB as
-- stored, and four components with 'cvtFour''s flags added.
kGray, kRaw1, kYcc, kRgb :: Int
kGray = 0; kRaw1 = 1; kYcc = 2; kRgb = 3

kFour :: Int -> Int
kFour fl = 8 + fl

-- Where an EXIF orientation puts a decoded @w@ x @h@ picture's pixels:
-- stored pixel (x, y) goes to output pixel @t0 + x*dx + y*dy@ (in pixels,
-- row-major in the turned picture, which is @h@ x @w@ for 5 to 8). 2
-- mirrors, 3 is a half turn, 4 flips, 5 transposes, 6 is a quarter turn
-- clockwise, 7 transverses and 8 is a quarter turn anticlockwise, as EXIF
-- defines them (and "Cmedit.Jxl" applies JPEG XL's); 1 and anything else
-- leave the picture as stored.
jTurn :: Int -> Int -> Int -> (Int, Int, Int)
jTurn o w h = case o of
  2 -> (w - 1, -1, w)
  3 -> (w * h - 1, -1, -w)
  4 -> ((h - 1) * w, 1, -w)
  5 -> (0, h, 1)
  6 -> (h - 1, h, -1)
  7 -> (w * h - 1, -h, -1)
  8 -> ((w - 1) * h, -h, 1)
  _ -> (0, 1, w)

-- Walk markers to the frame (SOF) header, rejecting unsupported variants.
findFrame :: BS.ByteString -> Int -> Either String JFrame
findFrame bs pos
  | pos + 1 >= BS.length bs = Left "JPEG: no frame header"
  | at bs pos /= 0xFF = findFrame bs (pos+1)
  | otherwise =
      let m = at bs (pos+1) in
      if m == 0xFF then findFrame bs (pos+1)
      else if m == 0xD8 then findFrame bs (pos+2)
      else if m == 0xD9 then Left "JPEG ended before a frame"
      else if m >= 0xD0 && m <= 0xD7 then findFrame bs (pos+2)
      else
        let len = be16 bs (pos+2); seg = pos+4; next = pos+2+len in
        -- C0 baseline, C1 extended, C2 progressive: all sequential DCT/Huffman,
        -- decoded by the same coefficient-buffer path.
        if m == 0xC0 || m == 0xC1 || m == 0xC2
          then if at bs seg == 8 then Right (frameAt seg)
               -- 12-bit samples (extended and progressive allow them) need
               -- other tables and arithmetic throughout; refused, not
               -- decoded as garbage. libjpeg built for 8 bits refuses too.
               else Left ("unsupported JPEG sample precision (" ++ show (at bs seg) ++ " bits)")
        else if m == 0xC3 then Left "lossless JPEG is not supported"
        else if m `elem` [0xC5,0xC6,0xC7,0xC9,0xCA,0xCB,0xCD,0xCE,0xCF]
               then Left "unsupported JPEG SOF variant"
        else findFrame bs next
  where
    frameAt seg =
      let nf = at bs (seg+5)
          comp i = let o = seg+6+3*i; hv = at bs (o+1)
                   in JComp (at bs o) (hv `shiftR` 4) (hv .&. 15) (at bs (o+2))
      in JFrame (be16 bs (seg+3)) (be16 bs (seg+1)) (map comp [0 .. nf-1])

-- Slots of the entropy reader's unboxed state array (see 'jScanRows', which
-- carries them in loop arguments and writes them back after each call).
iPos, iAcc, iNb, iEob, iRst :: Int
iPos = 0   -- byte offset of the next byte to load (never past a marker)
iAcc = 1   -- bit accumulator: the next iNb bits of the stream, MSB first
iNb  = 2   -- valid bits in the accumulator ('jHuge' once at a marker)
iEob = 3   -- progressive AC: blocks left in the current end-of-band run
iRst = 4   -- MCUs since the last restart marker

-- The natural-order index for each zig-zag position.
zigzag :: UArray Int Int
zigzag = U.listArray (0,63)
  [ 0, 1, 8,16, 9, 2, 3,10,17,24,32,25,18,11, 4, 5
  ,12,19,26,33,40,48,41,34,27,20,13, 6, 7,14,21,28
  ,35,42,49,56,57,50,43,36,29,22,15,23,30,37,44,51
  ,58,59,52,45,38,31,39,46,53,60,61,54,47,55,62,63]

------------------------------------------------------------------------------
-- The entropy decoder ('jScanRows'), for every scan kind: baseline and
-- extended scans (T.81 Annex F), progressive DC and AC first passes (Annex
-- G.1.2.1, G.1.2.2) and their refinements (G.1.2.3).
--
-- Decoding is T.81's DECODE (F.2.2.3), RECEIVE and EXTEND (F.2.2.4,
-- F.2.2.1), and G.1.2.2's EOBRUN, made fast by three standard techniques:
--
-- * The reader state (byte position, a 64-bit accumulator holding the next
--   bits MSB first, its bit count) is carried in loop arguments for a whole
--   run of MCU rows and written back once, instead of living in memory.
-- * The accumulator is refilled several bytes at a time from one 64-bit
--   big-endian word whenever none of those bytes is 0xFF (no stuffing and
--   no marker), and a byte at a time otherwise.
-- * Huffman codes are decoded through a 'jLook'-bit lookahead table, the
--   canonical-code technique, whose entry also carries the coefficient value
--   when the code and its magnitude bits both fit in the lookahead, so most
--   coefficients cost one table read.
--
-- It reproduces the plain bit-serial reader it replaced (one bit at a time,
-- a canonical-code walk per symbol) exactly, corrupt input included, which
-- the fuzz outcome lists of plan 0035 pin. The reader never loads past a
-- marker (so the restart and segment searches from
-- 'iPos' are unchanged); bits past a marker or the end of the data read as
-- zeros, which the accumulator gives for free because consumed bits are
-- shifted out at the top and nothing past a marker is ever loaded at the
-- bottom; and once that point is reached the bit count is set to 'jHuge'
-- so the reader stops looking. Codes longer than the lookahead take the same
-- canonical walk as that reader, so a malformed table decodes the same
-- way, and the rare cases (a DC magnitude category over 16, which only a
-- corrupt file has; an AC symbol that is an EOB run in a baseline scan) keep
-- their old meaning.

-- Lookahead width of 'JFast'.
jLook :: Int
jLook = 10

-- The bit count once the reader has met a marker or the end of the data:
-- the accumulator then reads as zeros forever, and no scan consumes this
-- many bits.
jHuge :: Int
jHuge = bit 50

-- A DHT table for the first-scan decoder: the lookahead, the code-length
-- counts (indices 1..16) and the symbols, all unboxed. A lookahead entry is
--
-- >  bits 0..4    code length (1..jLook); 0 = no code that short: walk
-- >  bits 5..9    code length plus magnitude bits, when resolved
-- >  bit  10      resolved: the value is in bits 32 and up
-- >  bits 16..23  the symbol
-- >  bits 32..    the coefficient (DC: the difference), signed
--
-- Like the old table, each entry is made by running the canonical walk on
-- its prefix, so a malformed table means exactly what the walk makes of it.
-- Symbols past the segment read as zeros ('at' is total), as before.
data JFast = JFast !(UArray Int Int) !(UArray Int Int) !(UArray Int Int)

mkJFast :: Bool -> [Int] -> [Int] -> JFast
mkJFast isDc counts syms = JFast lut cnt sy
  where
    cnt = U.listArray (0, 16) (0 : take 16 (counts ++ repeat 0)) :: UArray Int Int
    nsym = sum counts
    sy = U.listArray (0, max 0 (nsym - 1)) (syms ++ [0]) :: UArray Int Int
    lut = U.listArray (0, bit jLook - 1) (map entry [0 .. bit jLook - 1]) :: UArray Int Int
    entry v = go 1 0 0 0
      where
        go len code first idx
          | len > jLook = 0
          | otherwise =
              let b = (v `shiftR` (jLook - len)) .&. 1
                  code1 = (code `shiftL` 1) .|. b
                  c = cnt ! len
                  k = idx + (code1 - first)
              in if code1 - first < c
                   then (if k <= nsym - 1 then resolve len (sy ! k) else 0)
                   else go (len + 1) code1 ((first + c) `shiftL` 1) (idx + c)
        resolve len sym =
          let s = if isDc then sym else sym .&. 15
              ok = (isDc || s /= 0) && s <= 16 && len + s <= jLook
              mag = (v `shiftR` (jLook - len - s)) .&. (bit s - 1)
              val = if s == 0 then 0 else jExtend mag s
          in len .|. (sym `shiftL` 16)
             .|. (if ok then ((len + s) `shiftL` 5) .|. bit 10 .|. (val `shiftL` 32) else 0)

-- EXTEND (T.81 F.2.2.1) of an s-bit magnitude, s in 1..16.
{-# INLINE jExtend #-}
jExtend :: Int -> Int -> Int
jExtend v s = if v < unsafeShiftL 1 (s - 1) then v - unsafeShiftL 1 s + 1 else v

-- A code longer than the lookahead: the canonical walk over a 16-bit
-- window, answered in the layout of an unresolved lookahead entry. A window
-- that is no code at all decodes as symbol 0 and consumes 16 bits, as the
-- bit-serial reader it replaced did.
jSlowSym :: UArray Int Int -> UArray Int Int -> Int -> Int
jSlowSym cnt sy v = go 1 0 0 0
  where
    go !len !code !first !idx
      | len > 16 = 16
      | otherwise =
          let b = (v `unsafeShiftR` (16 - len)) .&. 1
              code1 = (code `unsafeShiftL` 1) .|. b
              c = cnt `unsafeAt` len
          in if code1 - first < c
               then len .|. ((sy `unsafeAt` (idx + (code1 - first))) `unsafeShiftL` 16)
               else go (len + 1) code1 ((first + c) `unsafeShiftL` 1) (idx + c)

-- Does a word contain a 0xFF byte? (Its complement has a zero byte: the
-- usual exact test for one.)
{-# INLINE jHasFF #-}
jHasFF :: Word -> Bool
jHasFF w = let z = complement w
           in ((z - 0x0101010101010101) .&. complement z .&. 0x8080808080808080) /= 0

-- Eight bytes from p, big-endian (p + 8 <= length).
{-# INLINE jBe64 #-}
jBe64 :: BS.ByteString -> Int -> Word
jBe64 bs p =
  let b i = fromIntegral (BSU.unsafeIndex bs (p + i)) :: Word
  in (b 0 `unsafeShiftL` 56) .|. (b 1 `unsafeShiftL` 48) .|. (b 2 `unsafeShiftL` 40)
     .|. (b 3 `unsafeShiftL` 32) .|. (b 4 `unsafeShiftL` 24) .|. (b 5 `unsafeShiftL` 16)
     .|. (b 6 `unsafeShiftL` 8) .|. b 7

-- Refill the accumulator, which holds nb < 32 bits: at least 57 afterwards,
-- or 'jHuge' once a marker or the end of the data is reached. A word load
-- ORs in bytes beyond the ones it counts; those are the same stream bits a
-- later load puts there (no byte in the word is 0xFF, so none is stuffed),
-- which is why OR-ing them twice is harmless.
jFill :: BS.ByteString -> Int -> Word -> Int -> (# Int#, Word#, Int# #)
jFill bs !pos !acc !nb
  | pos + 8 <= n, let w = jBe64 bs pos, not (jHasFF w) =
      let !k = (64 - nb) `unsafeShiftR` 3
      in ret (pos + k) (acc .|. (w `unsafeShiftR` nb)) (nb + 8 * k)
  | otherwise = bytes pos acc nb
  where
    n = BS.length bs
    byte i = fromIntegral (BSU.unsafeIndex bs i) :: Word
    bytes !p !a !c
      | c > 56 = ret p a c
      | p >= n = ret p a jHuge
      | otherwise =
          let b = byte p in
          if b /= 0xFF then bytes (p + 1) (a .|. (b `unsafeShiftL` (56 - c))) (c + 8)
          else if p + 1 >= n then ret p a jHuge
          else if byte (p + 1) == 0 then bytes (p + 2) (a .|. (0xFF `unsafeShiftL` (56 - c))) (c + 8)
          else ret p a jHuge
    ret (I# p) (W# a) (I# c) = (# p, a, c #)

-- RECEIVE of a DC magnitude category over 16, which only corrupt data has:
-- read in 16-bit pieces and extended with the replaced bit-serial reader's
-- arithmetic (shifts of 64 or more are 0), so it wraps the same way.
-- Rare, so it may allocate.
jRecvLong :: BS.ByteString -> Int -> Word -> Int -> Int -> (Int, Int, Word, Int)
jRecvLong bs pos0 acc0 nb0 t = go pos0 acc0 nb0 0 t
  where
    go !p !a !n !v !k
      | k <= 0 = (ext v, p, a, n)
      | n < 32 = case jFill bs p a n of (# p', a', n' #) -> go (I# p') (W# a') (I# n') v k
      | otherwise =
          let c = min 16 k
              bits = fromIntegral (a `unsafeShiftR` (64 - c)) :: Int
          in go p (a `unsafeShiftL` c) (n - c) ((v `shiftL` c) .|. bits) (k - c)
    ext v = if v < (1 `shiftL` (t - 1)) then v - (1 `shiftL` t) + 1 else v

-- One scan, resolved for 'jScanRows': its spectral band and
-- successive-approximation bits, restart interval, and the blocks of one
-- unit (an MCU of an interleaved scan, a block of a single-component one),
-- per block: frame component, buffer offset as @(row - base*rowScale) *
-- rowMul + off + unit*step@, and Huffman tables.
data JScan = JScan
  !Int !Int !Int !Int !Int                                  -- Ss Se Ah Al, restart interval
  !Int !Int !Int !Int                                       -- blocks per unit, units per row, last row, rowScale
  !(UArray Int Int) !(UArray Int Int) !(UArray Int Int) !(UArray Int Int)  -- per block: component, rowMul, off, step
  !(Array Int JFast) !(Array Int JFast)                     -- per block: DC and AC tables

-- Decode rows r0..r1 of a scan into @coefA@ (per unit block, the frame
-- component's buffer, holding rows from @base@ on), continuing from the
-- reader, EOB-run and restart state in @st@ and the DC predictors in
-- @preds@, and leaving them there for the next call: the same contract as
-- 'decodeJpegST''s @decodeRows@. Every loop is a join point; nothing in it
-- allocates.
--
-- @acSkip@ is a bit set of frame components whose AC terms an AC first
-- scan decodes but does not store (they are still read: the stream must
-- be walked); 'decodeJPEGThumb' sets it for components reconstructed from
-- their DC term alone, 0 everywhere else.
jScanRows :: forall s. BS.ByteString -> Int -> STUArray s Int Int -> STUArray s Int Int -> JScan
          -> Array Int (STUArray s Int Int16) -> Int -> Int -> Int -> ST s ()
jScanRows bs !acSkip st preds@(STUArray _ _ npred _)
          (JScan ss se ah al ri nBlk units rowLast rowScale comp rowMul offs step dcA acA)
          coefA !base !r0 !r1 = do
  pos0 <- unsafeRead st iPos
  acc0 <- unsafeRead st iAcc
  nb0  <- unsafeRead st iNb
  eob0 <- unsafeRead st iEob
  rst0 <- unsafeRead st iRst
  let !rEnd = min r1 rowLast
      !acStart = max ss 1
      !doDc = ss == 0
      !doAc = acStart <= se
      !rowBase = base * rowScale
      -- Refinement's correction bit +1 / -1 at bit al (G.1.2.3).
      !plus1 = unsafeShiftL 1 al
      !minus1 = negate plus1
      finish !pos !acc !nb !eob !rst = do
        unsafeWrite st iPos pos
        unsafeWrite st iAcc (fromIntegral (acc :: Word))
        unsafeWrite st iNb nb
        unsafeWrite st iEob eob
        unsafeWrite st iRst rst
      rows !row !pos !acc !nb !eob !rst
        | row > rEnd = finish pos acc nb eob rst
        | otherwise = unitL row 0 pos acc nb eob rst
      unitL !row !mx !pos !acc !nb !eob !rst
        | mx >= units = rows (row + 1) pos acc nb eob rst
        | otherwise = blockL row mx 0 pos acc nb eob rst
      -- After each unit, the restart count (T.81 F.1.2.3; RST resets the
      -- reader, the DC predictors and the EOB run). There is no restart
      -- after the scan's last unit, even when the interval divides the unit
      -- count: an encoder writes none there, so a search would run on past
      -- the next scan's header to its first RST and lose that scan.
      tick !row !mx !pos !acc !nb !eob !rst
        | ri <= 0 = unitL row (mx + 1) pos acc nb eob rst
        | rst + 1 /= ri || (row >= rowLast && mx + 1 >= units) =
            unitL row (mx + 1) pos acc nb eob (rst + 1)
        | otherwise = do
            forLoop 0 (npred - 1) $ \i -> unsafeWrite preds i 0
            unitL row (mx + 1) (findRST bs pos) 0 0 0 0
      blockL !row !mx !j !pos !acc !nb !eob !rst
        | j >= nBlk = tick row mx pos acc nb eob rst
        | otherwise = do
          let !ci = comp `unsafeAt` j
              !keepAc = not (testBit acSkip ci)
              !boff = (row - rowBase) * (rowMul `unsafeAt` j) + offs `unsafeAt` j
                      + mx * (step `unsafeAt` j)
              !coef = coefA `unsafeAt` j
              next !p !a !n !e = blockL row mx (j + 1) p a n e rst
              ----------------------------------------------------------------
              -- First scans (Ah = 0).
              --
              -- The AC band: an EOB run in progress skips the block
              -- (G.1.2.2); otherwise decode from 'acStart'.
              acFirst !p !a !n !e
                | not doAc = next p a n e
                | e > 0 = next p a n (e - 1)
                | otherwise = case acA `unsafeAt` j of
                    JFast alut acnt asym ->
                      let acLoop !k !p1 !a1 !n1
                            | k > se = next p1 a1 n1 0
                            | n1 < 32 = case jFill bs p1 a1 n1 of
                                (# p', a', n' #) -> acLoop k (I# p') (W# a') (I# n')
                            | otherwise =
                                let !en = alut `unsafeAt` fromIntegral (a1 `unsafeShiftR` (64 - jLook))
                                in if en .&. 1024 /= 0
                                  then
                                    -- Code and magnitude both in the lookahead.
                                    let !k' = k + ((en `unsafeShiftR` 20) .&. 15) in
                                    if k' > se
                                      then let !l = en .&. 31
                                           in next p1 (a1 `unsafeShiftL` l) (n1 - l) 0
                                      else do
                                        when keepAc $ wrC16 coef (boff + zigzag `unsafeAt` k')
                                              ((en `unsafeShiftR` 32) `unsafeShiftL` al)
                                        let !t = (en `unsafeShiftR` 5) .&. 31
                                        acLoop (k' + 1) p1 (a1 `unsafeShiftL` t) (n1 - t)
                                  else
                                    let !su = if en /= 0 then en
                                              else jSlowSym acnt asym (fromIntegral (a1 `unsafeShiftR` 48))
                                        !l = su .&. 31
                                        !sym = (su `unsafeShiftR` 16) .&. 255
                                        !r = sym `unsafeShiftR` 4
                                        !s = sym .&. 15
                                        !a2 = a1 `unsafeShiftL` l
                                        !n2 = n1 - l
                                    in if s == 0
                                      then if r < 15
                                        then
                                          -- EOB (r = 0) or an EOB run of 2^r + extra.
                                          let !extra = if r == 0 then 0
                                                       else fromIntegral (a2 `unsafeShiftR` (64 - r))
                                          in next p1 (a2 `unsafeShiftL` r) (n2 - r)
                                                  (unsafeShiftL 1 r - 1 + extra)
                                        else acLoop (k + 16) p1 a2 n2       -- ZRL
                                      else
                                        let !k' = k + r in
                                        if k' > se then next p1 a2 n2 0
                                        else do
                                          let !v = jExtend (fromIntegral (a2 `unsafeShiftR` (64 - s))) s
                                          when keepAc $ wrC16 coef (boff + zigzag `unsafeAt` k') (v `unsafeShiftL` al)
                                          acLoop (k' + 1) p1 (a2 `unsafeShiftL` s) (n2 - s)
                      in acLoop acStart p a n
              dcDone !p !a !n !diff = do
                pv <- unsafeRead preds ci
                let !dc = pv + diff
                unsafeWrite preds ci dc
                wrC16 coef boff (dc `unsafeShiftL` al)
                acFirst p a n eob
              dcFirst !p !a !n
                | n < 32 = case jFill bs p a n of (# p', a', n' #) -> dcFirst (I# p') (W# a') (I# n')
                | otherwise = case dcA `unsafeAt` j of
                    JFast dlut dcnt dsym ->
                      let !en = dlut `unsafeAt` fromIntegral (a `unsafeShiftR` (64 - jLook)) in
                      if en .&. 1024 /= 0
                        then let !t = (en `unsafeShiftR` 5) .&. 31
                             in dcDone p (a `unsafeShiftL` t) (n - t) (en `unsafeShiftR` 32)
                        else
                          let !su = if en /= 0 then en
                                    else jSlowSym dcnt dsym (fromIntegral (a `unsafeShiftR` 48))
                              !l = su .&. 31
                              !t = (su `unsafeShiftR` 16) .&. 255
                              !a2 = a `unsafeShiftL` l
                              !n2 = n - l
                          in if t == 0 then dcDone p a2 n2 0
                             else if t <= 16
                               then dcDone p (a2 `unsafeShiftL` t) (n2 - t)
                                           (jExtend (fromIntegral (a2 `unsafeShiftR` (64 - t))) t)
                             else case jRecvLong bs p a2 n2 t of
                                    (v, p', a', n') -> dcDone p' a' n' v
              ----------------------------------------------------------------
              -- Refinement scans (Ah > 0, G.1.2.3). Every loop reads at most
              -- one bit per step and refills at its head; the Huffman step
              -- reads a code plus at most 14 bits.
              --
              -- A coefficient already non-zero gets a correction bit,
              -- applied (away from zero) only when bit al is still clear.
              refineAt !idx !a = do
                v <- rdC16 coef idx
                when (v /= 0 && a `unsafeShiftR` 63 /= 0 && v .&. plus1 == 0) $
                  wrC16 coef idx (if v > 0 then v + plus1 else v + minus1)
                pure v
              acRefine !p !a !n !e
                | not doAc = next p a n e
                | e == 0 = case acA `unsafeAt` j of
                    JFast alut acnt asym ->
                      let -- The next symbol: a run of zero-history
                          -- coefficients to skip, and either a new
                          -- coefficient or an EOB run.
                          outer !k !p1 !a1 !n1
                            | k > se = next p1 a1 n1 0
                            | n1 < 32 = case jFill bs p1 a1 n1 of
                                (# p', a', n' #) -> outer k (I# p') (W# a') (I# n')
                            | otherwise =
                                let !en = alut `unsafeAt` fromIntegral (a1 `unsafeShiftR` (64 - jLook))
                                    !su = if en /= 0 then en
                                          else jSlowSym acnt asym (fromIntegral (a1 `unsafeShiftR` 48))
                                    !l = su .&. 31
                                    !sym = (su `unsafeShiftR` 16) .&. 255
                                    !r = sym `unsafeShiftR` 4
                                    !s = sym .&. 15
                                    !a2 = a1 `unsafeShiftL` l
                                    !n2 = n1 - l
                                in if s == 0
                                  then if r < 15
                                    then
                                      -- An EOB run of 2^r + extra, this block its first.
                                      let !extra = if r == 0 then 0
                                                   else fromIntegral (a2 `unsafeShiftR` (64 - r))
                                      in rest k p1 (a2 `unsafeShiftL` r) (n2 - r) (unsafeShiftL 1 r + extra)
                                    else adv k 15 0 p1 a2 n2                  -- ZRL
                                  else
                                    -- One new coefficient, its sign the next bit.
                                    adv k r (if a2 `unsafeShiftR` 63 /= 0 then plus1 else minus1)
                                        p1 (a2 `unsafeShiftL` 1) (n2 - 1)
                          -- Skip rr zero-history coefficients, correcting
                          -- the non-zero ones passed on the way.
                          adv !k !rr !nv !p1 !a1 !n1
                            | k > se = place k nv p1 a1 n1
                            | n1 < 32 = case jFill bs p1 a1 n1 of
                                (# p', a', n' #) -> adv k rr nv (I# p') (W# a') (I# n')
                            | otherwise = do
                                let !idx = boff + zigzag `unsafeAt` k
                                v <- refineAt idx a1
                                if v /= 0 then adv (k + 1) rr nv p1 (a1 `unsafeShiftL` 1) (n1 - 1)
                                else if rr == 0 then place k nv p1 a1 n1
                                else adv (k + 1) (rr - 1) nv p1 a1 n1
                          place !k !nv !p1 !a1 !n1 = do
                            when (nv /= 0 && k <= se) $ wrC16 coef (boff + zigzag `unsafeAt` k) nv
                            outer (k + 1) p1 a1 n1
                      in outer acStart p a n
                | otherwise = rest acStart p a n e
              -- Inside an EOB run: correct the rest of the band.
              rest !k !p !a !n !e
                | k > se = next p a n (e - 1)
                | n < 32 = case jFill bs p a n of (# p', a', n' #) -> rest k (I# p') (W# a') (I# n') e
                | otherwise = do
                    v <- refineAt (boff + zigzag `unsafeAt` k) a
                    if v /= 0 then rest (k + 1) p (a `unsafeShiftL` 1) (n - 1) e
                    else rest (k + 1) p a n e
              dcRefine !p !a !n
                | n < 32 = case jFill bs p a n of (# p', a', n' #) -> dcRefine (I# p') (W# a') (I# n')
                | otherwise = do
                    when (a `unsafeShiftR` 63 /= 0) $ do
                      v <- rdC16 coef boff
                      wrC16 coef boff (v .|. plus1)
                    acRefine p (a `unsafeShiftL` 1) (n - 1) eob
          if | ah == 0 -> if doDc then dcFirst pos acc nb else acFirst pos acc nb eob
             | doDc -> dcRefine pos acc nb
             | otherwise -> acRefine pos acc nb eob
  rows r0 pos0 (fromIntegral acc0) nb0 eob0 rst0

{-# INLINE rdC16 #-}
rdC16 :: STUArray s Int Int16 -> Int -> ST s Int
rdC16 a i = fromIntegral <$> unsafeRead a i

{-# INLINE wrC16 #-}
wrC16 :: STUArray s Int Int16 -> Int -> Int -> ST s ()
wrC16 a i v = unsafeWrite a i (fromIntegral v)

-- Where reconstruction ('decodeJpegImage''s @runRange@) reads a component's
-- DCT coefficients for MCU row m: the buffers in 'csArrays' (one per frame
-- component, each @blocksPerRow * V * 64@ coefficients per MCU row it holds)
-- hold MCU rows from 'csBase' on, so block row @by@ is buffer row
-- @by - base*V@. With 'csPerRow' the buffers hold the one MCU row being
-- reconstructed, which 'csFetch' fills (base m) just before it is read: the
-- streaming baseline path, where entropy decoding is pulled in on demand.
data CoefSrc s = CoefSrc
  { csArrays :: [STUArray s Int Int16]
  , csBase   :: !Int
  , csPerRow :: !Bool
  , csFetch  :: Int -> ST s ()
  }

decodeJpegImage :: Bool -> Int -> Int -> JOut -> BS.ByteString -> Int -> Int -> [JComp] -> Image
decodeJpegImage dcSkip den orient mode bs w h comps =
  -- Not 'buildImage': on the whole-image path the RGBA buffer is allocated
  -- only after the scans, so it is never live alongside the entropy
  -- decoder's garbage; on the streaming path there are no whole-image
  -- coefficient buffers at all (see 'jpegStreamable').
  let ow = scaledDim w den; oh = scaledDim h den
      (iw, ih) = if orient >= 5 && orient <= 8 then (oh, ow) else (ow, oh)
  in Image iw ih "JPEG" (runSTUArray (decodeJpegST True dcSkip den orient mode bs w h comps))

-- The decoder proper. Its own function so that @s@ is in scope for the
-- local signatures below: without them @mkConv@ is let-generalised over
-- the array's element type and the monad, and every sample read and pixel
-- write in its loops goes through an 'MArray' dictionary (measured 10-20%
-- slower across the corpus, with no change in allocation).
--
-- @allowPar@ permits banded parallel reconstruction. It is 'False' only for
-- the restart after an interrupted parallel stage (see
-- 'parOrderedResumable'): this function runs inside the 'Image' thunk,
-- which a killed job leaves frozen and a later job forces again; the
-- workers do not survive that, and the entropy reader has moved on past
-- what the abandoned bands consumed, so the only sound recovery is to
-- discard everything and decode again from the start, sequentially.
--
-- @orient@ is an EXIF orientation (2 to 8 turn or flip the picture; anything
-- else leaves it as stored): each converted row is written to the output
-- already in its turned place ('jTurn'), so a turned picture costs no second
-- whole-picture buffer.
--
-- @den@ (1, 2, 4 or 8) is the scale: the picture is @ow@ x @oh@, w and h
-- divided by den and rounded up. Entropy decoding and the coefficient
-- buffers are the same at every scale; what changes is each component's
-- block size in its plane ('juDs', from 8 down to 8 / den, chosen by
-- 'jUpFor'), and so the IDCT kernel, the plane geometry and the upsampling.
--
-- @dcSkip@ ('decodeJPEGThumb' only) leaves out, on the whole-image path,
-- every AC scan (Ss > 0) all of whose components have block size 1, whose
-- reconstruction reads the DC term alone: nothing in such a scan reaches
-- the output.
decodeJpegST :: forall s. Bool -> Bool -> Int -> Int -> JOut -> BS.ByteString -> Int -> Int -> [JComp]
             -> ST s (STUArray s Int Word8)
decodeJpegST allowPar dcSkip den orient mode bs w h comps = do
    let hmax = maximum (map jcH comps)
        vmax = maximum (map jcV comps)
        mcuW = 8*hmax; mcuH = 8*vmax
        mpr  = (w + mcuW - 1) `div` mcuW       -- MCUs per row / col
        mpc  = (h + mcuH - 1) `div` mcuH
        -- The output: its size, the smallest block size any component can
        -- have at this scale, and the output rows one MCU row makes.
        ow = scaledDim w den; oh = scaledDim h den
        turned = orient >= 2 && orient <= 8
        (t0, tdx, tdy) = jTurn orient ow oh
        mind = 8 `quot` den
        oMcuH = mind * vmax
        ncomp = length comps
        -- per component: (blocksPerRow, blocksPerCol) on the MCU-padded grid,
        -- and (blocksWide, blocksHigh) for its true (non-interleaved) extent.
        compInfo = [ (mpr*jcH c, mpc*jcV c, (cw+7)`div`8, (ch+7)`div`8)
                   | c <- comps
                   , let cw = (w*jcH c + hmax-1) `div` hmax
                   , let ch = (h*jcV c + vmax-1) `div` vmax ]
        infoOf ci = compInfo !! ci
        planeDims c u = (mpr*jcH c*juDs u, mpc*jcV c*juDs u)
        --
        -- The planes are not the image's height: reconstruction and colour
        -- conversion run one MCU row at a time (see 'sync' in @mkConv@), so
        -- a plane holds a ring of three MCU rows' worth of sample rows, and
        -- plane row r lives at ring row r `mod` rows ('prep' in @mkConv@
        -- reduces every row it reads). The planes, rings and IDCT geometry
        -- are written in terms of the component's block size 'juDs' (8 at
        -- full size; less in a reduced-size decode).
        planeRows c u = min (snd (planeDims c u)) (3 * juDs u * jcV c)
    -- Mutable decode tables (DQT/DHT may appear or change between scans).
    quantT <- newArray (0,3) (U.listArray (0,63) (replicate 64 1))
                :: ST s (STArray s Int (UArray Int Int))
    latched <- newArray (0, ncomp - 1) Nothing :: ST s (STArray s Int (Maybe (UArray Int Int)))
    dcF    <- newArray (0,3) (mkJFast True [] []) :: ST s (STArray s Int JFast)
    acF    <- newArray (0,3) (mkJFast False [] []) :: ST s (STArray s Int JFast)
    driRef <- newSTRef 0
    -- Entropy bit reader.
    --
    -- The four hot state slots live in ONE unboxed array rather than four
    -- 'STRef Int's. An STRef holds a boxed value, so every write allocates a
    -- fresh Int on the heap — and this state is written several times per
    -- *bit* of the entropy stream. Measured in isolation, the STRef shape
    -- costs ~110 bytes per iteration (522 MB over 5M iterations) against zero
    -- for the unboxed array; decoding a 603 KiB JPEG churned 830 MB, which at
    -- GHC's allocation rate was most of its 679 ms.
    st <- newArray (0, 4) 0 :: ST s (STUArray s Int Int)
    writeArray st iPos 2
    -- After a scan, advance to the next real marker (skipping the entropy
    -- stream's stuffed 0xFF00 and any RST markers).
    let syncToMarker = writeArray st iPos . jpegNextMarker bs =<< readArray st iPos
    -- DQT / DHT into the mutable tables.
    let applyDQT seg end = goD seg
          where goD p | p >= end = pure ()
                      | otherwise = do
                          let pqtq = at bs p; pq = pqtq `shiftR` 4; tq = pqtq .&. 15
                              readVal i = if pq == 0 then at bs (p+1+i) else be16 bs (p+1+2*i)
                              tbl = U.array (0,63) [ (zigzag ! i, readVal i) | i <- [0..63] ]
                                      :: UArray Int Int
                          when (tq <= 3) (writeArray quantT tq tbl)   -- ids are 0..3
                          goD (p + 1 + (if pq == 0 then 64 else 128))
        applyDHT seg end = goH seg
          where goH p | p >= end = pure ()
                      | otherwise = do
                          let tcth = at bs p; tc = tcth `shiftR` 4; th = tcth .&. 15
                              counts = [ at bs (p+1+i) | i <- [0..15] ]
                              nsym = sum counts
                              syms = [ at bs (p+17+i) | i <- [0..nsym-1] ]
                          when (th <= 3) $                            -- ids are 0..3
                            if tc == 0 then writeArray dcF th (mkJFast True counts syms)
                                       else writeArray acF th (mkJFast False counts syms)
                          goH (p+17+nsym)
    -- Set up one scan (its band [Ss,Se] at successive-approximation Ah/Al):
    -- reset the reader to the scan's data, resolve its components' tables,
    -- and return @decodeRows target base r0 r1@, which decodes the scan's
    -- rows r0..r1 into the coefficient buffers @target@ (one per frame
    -- component, holding rows from @base@ on: see 'CoefSrc'), and how many
    -- of those rows make an MCU row. A row is an MCU row of an interleaved
    -- scan (one to an MCU row), a block row of a single-component one (V).
    -- Calls must cover the rows in order, each once: the reader, the DC
    -- predictors, the EOB run and the restart count carry over between them.
    -- Handles baseline, DC first/refine and AC first/refine; the AC routines
    -- maintain an EOB-run counter.
    let scanSetup :: Int -> Int -> Int -> ST s ([STUArray s Int Int16] -> Int -> Int -> Int -> ST s (), Int)
        scanSetup acSkip seg next = do
          let ns = at bs seg
              -- The spectral band is 0..63; clamped (a no-op for any valid
              -- file) so a corrupt scan header decodes to noise instead of
              -- indexing out of range.
              hdr = seg + 1 + 2*ns
              ss = min 63 (at bs hdr); se = min 63 (at bs (hdr+1)); ahal = at bs (hdr+2)
              ah = ahal `shiftR` 4; al = ahal .&. 15
              scanComps = jpegScanComps bs seg comps
          -- The first scan that codes a component fixes its quantisation
          -- table, as libjpeg latches it: a DQT that redefines the table
          -- later (after the last scan, or between progressive scans) does
          -- not change that component.
          forM_ scanComps $ \(ci, _, _) -> do
            l <- readArray latched ci
            when (isNothing l) $ readArray quantT (jcTq (comps !! ci)) >>= writeArray latched ci . Just
          writeArray st iPos next
          writeArray st iAcc 0; writeArray st iNb 0
          preds  <- newArray (0, max 0 (ncomp-1)) 0 :: ST s (STUArray s Int Int)
          writeArray st iEob 0
          ri <- readSTRef driRef
          writeArray st iRst 0
          -- Each scan component's geometry and Huffman tables, looked up once
          -- per scan rather than once per block.
          resolved <- forM scanComps $ \(ci,td,ta) -> do
            dctbl <- readArray dcF td
            actbl <- readArray acF ta
            let (bpr,_,bw,bh) = infoOf ci
                c = comps !! ci
            pure (ci, bpr, bw, bh, jcH c, jcV c, dctbl, actbl)
          -- The scan's units for 'jScanRows': an interleaved scan (more than
          -- one scan component) iterates MCUs, every block of each in order;
          -- a single-component scan iterates that component's blocks in
          -- raster order, over its true (unpadded) extent.
          let scanPlan = case resolved of
                [(ci, bpr, bw, bh, _, cv, df, af)] ->
                  mkPlan bw (bh - 1) cv [(ci, bpr * 64, 0, 64, df, af)]
                _ -> mkPlan mpr (mpc - 1) 1
                       [ (ci, cv * bpr * 64, (by * bpr + bx) * 64, ch * 64, df, af)
                       | (ci, bpr, _, _, ch, cv, df, af) <- resolved
                       , by <- [0 .. cv - 1], bx <- [0 .. ch - 1] ]
              mkPlan nu lastRow scale blks =
                let nbk = length blks
                    ua f = U.listArray (0, nbk - 1) (map f blks) :: UArray Int Int
                    ba f = A.listArray (0, nbk - 1) (map f blks)
                in JScan ss se ah al ri nbk nu lastRow scale
                         (ua (\(c,_,_,_,_,_) -> c)) (ua (\(_,m,_,_,_,_) -> m))
                         (ua (\(_,_,o,_,_,_) -> o)) (ua (\(_,_,_,t,_,_) -> t))
                         (ba (\(_,_,_,_,d,_) -> d)) (ba (\(_,_,_,_,_,t) -> t))
              blockComps = case scanPlan of JScan _ _ _ _ _ _ _ _ _ cs _ _ _ _ _ -> U.elems cs
              decodeRows target !base !r0 !r1 =
                jScanRows bs acSkip st preds scanPlan
                  (A.listArray (0, length blockComps - 1) [ target !! c | c <- blockComps ])
                  base r0 r1
              -- Rows per MCU row: a single-component scan's rows are block
              -- rows, V of them to an MCU row.
              unit = case resolved of
                [(_, _, _, _, _, cv, _, _)] -> cv
                _ -> 1
          pure (decodeRows, unit)
    -- Marker walk: apply tables and hand every scan to @onScan@ until EOI,
    -- or until @onScan@ says to stop. 'jpegStreamable' mirrors this walk.
    let walk onScan = loop
          where
            loop = do
              p <- readArray st iPos
              if p + 1 >= BS.length bs then pure ()
              else if at bs p /= 0xFF then writeArray st iPos (p+1) >> loop
              else let m = at bs (p+1) in
                if m == 0xFF then writeArray st iPos (p+1) >> loop
                else if m == 0xD9 then pure ()                            -- EOI
                else if m == 0xD8 || (m >= 0xD0 && m <= 0xD7) then writeArray st iPos (p+2) >> loop
                else do
                  let len = be16 bs (p+2); seg = p+4; next = p+2+len
                  if      m == 0xDB then applyDQT seg next >> writeArray st iPos next >> loop
                  else if m == 0xC4 then applyDHT seg next >> writeArray st iPos next >> loop
                  else if m == 0xDD then writeSTRef driRef (be16 bs seg) >> writeArray st iPos next >> loop
                  else if m == 0xDA then do                               -- leaves iPos at the next marker
                    more <- onScan seg next
                    when more loop
                  else writeArray st iPos next >> loop                     -- APPn / COM / SOF (already parsed)
    -- How each component reaches the output grid (see 'jUpFor'), and which
    -- row kernel turns the component rows into output bytes.
    let ups = map (jUpFor mind w h hmax vmax) comps
        kernel = case mode of
          JView | ncomp == 1 -> kGray
                | otherwise  -> kYcc
          JViewRgb           -> kRgb
          JRaw tr | ncomp == 1 -> kRaw1
                  | ncomp == 3 -> if tr then kYcc else kRgb
                  | otherwise  -> kFour (if tr then 1 else 0)
          JView4 ycck inv    -> kFour ((if ycck then 1 else 0) .|. 2 .|. (if inv then 4 else 0))
    -- One reconstruction state (the component rings, the IDCT workspace,
    -- the upsampled row buffers and the driver's progress) writing into
    -- @img@, with each component's quantisation table as given. Returns
    -- @runRange src mLo mHi y0 y1@, which converts output rows y0..y1-1,
    -- reconstructing MCU rows from @src@ on demand: from mLo - 1 (the
    -- halo above a band) on, as far as the rows need (which may reach mHi,
    -- the halo below). Only a component whose upsampling reads neighbouring
    -- rows ('juHalo') is ever read outside [mLo, mHi), so only those are
    -- reconstructed outside it. The whole picture is
    -- @runRange src 0 mpc 0 oh@.
    let mkConv :: STUArray s Int Word8 -> [UArray Int Int]
               -> ST s (CoefSrc s -> Int -> Int -> Int -> Int -> ST s ())
        mkConv img qtbls = do
          planes <- mapM (\(c, u) -> let (pw,_) = planeDims c u; rr = planeRows c u
                                     in do a <- newArray (0, max 0 (pw*rr-1)) 0 :: ST s (STUArray s Int Word8)
                                           pure (pw,rr,a)) (zip comps ups)
          -- The IDCT's workspace: one block's column-pass output.
          ws <- newArray (0, 63) 0 :: ST s (STUArray s Int Int)
          -- A subsampled component's current output-resolution row (a
          -- full-resolution one is read straight from its ring). Rounded to
          -- 8 bits here, before colour conversion, as libjpeg does.
          bufs <- mapM (\u -> newArray (0, max ow (2 * juDw u) + 7) 0 :: ST s (STUArray s Int Word8)) ups
          -- The component row each buffer holds, so a box-upsampled row
          -- shared by several output rows is expanded once.
          tags   <- newArray (0, 3) (-1) :: ST s (STUArray s Int Int)
          mDone  <- newArray (0, 0) 0 :: ST s (STUArray s Int Int)
          -- A turned picture's rows are converted here first, then placed.
          rowBuf <- newArray (0, if turned then ow * 4 - 1 else 0) 0 :: ST s (STUArray s Int Word8)
          row32 <- castSTUArray rowBuf :: ST s (STUArray s Int Word32)
          img32 <- castSTUArray img :: ST s (STUArray s Int Word32)
          let recon = [ (c, bpr, pl, qtbl, u)
                      | (c, (bpr,_,_,_), pl, qtbl, u) <- zip5 comps compInfo planes qtbls ups ]
              -- 'idctRow m' reconstructs MCU row m of every component into
              -- its ring (block rows m*V .. m*V+V-1). The ring height is a
              -- multiple of the block size and every plane is MCU-padded,
              -- so a block's rows are contiguous in the ring and always
              -- inside it.
              idctRow src !mLo !mHi !m = do
                when (csPerRow src) (csFetch src m)
                let !base = if csPerRow src then m else csBase src
                forM_ (zip recon (csArrays src)) $ \((c, bpr, (pw,rr,plane), qtbl, u), coef) ->
                 unless (not (juHalo u) && (m < mLo || m >= mHi)) $ do
                  let !by0 = m * jcV c; !by1 = (m+1) * jcV c - 1
                      !brow0 = base * jcV c
                  forLoop by0 by1 $ \by ->
                    jIdctBlockRow coef qtbl plane ws pw (juDs u) ((by - brow0)*bpr*64) ((by * juDs u) `rem` rr)
              -- Per component (the last repeated to fill four slots): its
              -- geometry, ring, row buffer and the array its rows are read
              -- from by the row kernel.
              slot k = let ci = min k (ncomp - 1); (pw, rr, pl) = planes !! ci; u = ups !! ci
                           buf = bufs !! ci
                       in (u, pw, rr, pl, buf, if juMeth u == jmFull then pl else buf, k)
              s0 = slot 0; s1 = slot 1; s2 = slot 2; s3 = slot 3
              srcOf (_, _, _, _, _, a, _) = a
              -- Make output row y's samples of one component available and
              -- return where they start in 'srcOf' it: in the ring for a
              -- full-resolution component, else upsampled into its buffer.
              -- Neighbour rows clamp to the component's true height.
              prep (u, pw, rr, pl, buf, _, k) !y = do
                let !cy = juRow u y
                    ring r = (r `rem` rr) * pw
                    far = if odd y then min (juDh u - 1) (cy + 1) else max 0 (cy - 1)
                    meth = juMeth u
                if | meth == jmFull -> pure (ring cy)
                   | meth == jmH2V1 -> upH2V1 pl (ring cy) (juDw u) buf >> pure 0
                   | meth == jmH2V2 -> upH2V2 pl (ring cy) (ring far) (juDw u) buf >> pure 0
                   | meth == jmH1V2 -> upH1V2 pl (ring cy) (ring far) ow (if odd y then 2 else 1) buf >> pure 0
                   | otherwise -> do
                       t <- unsafeRead tags k
                       when (t /= cy) $ do
                         upBox pl (ring cy) (juNumX u) (juDenX u) ow buf
                         unsafeWrite tags k cy
                       pure 0
              -- With m MCU rows reconstructed, a component's ring holds its
              -- rows up to m*ds*V - 1.
              ready !m !y = all (\(c, u) -> juNeed u y <= m * juDs u * jcV c - 1) (zip comps ups)
          let runRange src !mLo !mHi !y0 !y1 = do
                -- The buffers' tags name component rows of whatever range
                -- ran last: start them empty.
                forLoop 0 3 $ \i -> unsafeWrite tags i (-1)
                unsafeWrite mDone 0 (max 0 (mLo - 1))
                -- Reconstruction is interleaved with conversion: before
                -- output row y, 'sync' reconstructs MCU rows until every
                -- component row y reads is in. A ring row is overwritten
                -- only when a later row needs MCU row m+1, and by then the
                -- oldest row anything pending reads is at most one MCU row
                -- behind m, while the ring keeps two: no pending read is
                -- ever overwritten. Output is identical to reconstructing
                -- whole planes first, at a fraction of their memory.
                let sync !y = do
                      m <- unsafeRead mDone 0
                      unless (m >= mpc || ready m y) $ do
                        idctRow src mLo mHi m
                        unsafeWrite mDone 0 (m+1)
                        sync y
                forLoop y0 (y1-1) $ \y -> do
                  sync y
                  let !io = if turned then 0 else y*ow*4
                      dst = if turned then rowBuf else img
                  o0 <- prep s0 y
                  case kernel of
                    k | k == kGray -> cvtGray False dst io ow (srcOf s0) o0
                      | k == kRaw1 -> cvtGray True dst io ow (srcOf s0) o0
                      | otherwise -> do
                          o1 <- prep s1 y
                          o2 <- prep s2 y
                          if | k == kYcc -> cvtYcc dst io ow (srcOf s0) o0 (srcOf s1) o1 (srcOf s2) o2 jYccTab
                             | k == kRgb -> cvtRgb dst io ow (srcOf s0) o0 (srcOf s1) o1 (srcOf s2) o2
                             | otherwise -> do
                                 o3 <- prep s3 y
                                 cvtFour (k - kFour 0) dst io ow (srcOf s0) o0 (srcOf s1) o1
                                         (srcOf s2) o2 (srcOf s3) o3 jYccTab
                  when turned $ do
                    let place !x !d
                          | x >= ow = pure ()
                          | otherwise = do
                              unsafeRead row32 x >>= unsafeWrite img32 d
                              place (x + 1) (d + tdx)
                    place 0 (t0 + y * tdy)
          pure runRange
    -- The output image, unfilled: the fill is dead work, since every
    -- conversion branch writes all four bytes of every pixel (w, h >= 1 and
    -- the component count is 1, 3 or 4, by 'jpegFrame').
    let newImg = unsafeNewArray_ (0, max 0 (ow * oh * 4 - 1)) :: ST s (STUArray s Int Word8)
        -- Each component's table as latched by its first scan; one no scan
        -- codes has only zero coefficients, so any table gives the same.
        quantNow = forM (zip [0 ..] comps) $ \(ci, c) ->
          readArray latched ci >>= maybe (readArray quantT (jcTq c)) pure
    -- Parallel reconstruction: the picture is cut into bands of kB MCU
    -- rows, each reconstructed and converted by its own reconstruction
    -- state on a worker ('Cmedit.JxlPar.parOrdered'), writing only its own
    -- output rows. A band also reconstructs the components whose
    -- upsampling filters vertically ('juHalo': the 2x2 and 1x2 triangle
    -- filters read one component row past each edge) for the MCU row above
    -- it and the one below, the same computation the neighbouring band
    -- does, so every sample is bit-identical to the sequential pass.
    -- One capability, or a picture too small to be worth it, runs the
    -- sequential code exactly as it was. So does a decode at 1/8: a block
    -- is then one sample, a single read, and the entropy decoder (on the
    -- calling thread either way) is the whole cost, so bands would add
    -- only their buffers (measured on a 28-megapixel photo at four
    -- capabilities: the same time, and 18 MB more peak memory).
    nwAll <- unsafeIOToST parWorkers
    let nw = min 4 nwAll
        parallel = allowPar && nw > 1 && den < 8 && mpc >= 16 && ow * oh >= 262144
        -- What an interrupted-and-resumed parallel stage falls back to.
        restart = decodeJpegST False dcSkip den orient mode bs w h comps
        -- Bands of 4..8 MCU rows, at least two per worker. Measured at 4
        -- workers, 8 rows were as fast as 16 (the halo rows cost a few per
        -- cent of a 4:2:0 picture's IDCT) and held 17 MB less coefficient
        -- buffer on a 28-megapixel photo.
        kB = max 4 (min 8 (mpc `div` (2 * nw)))
        nb = (mpc + kB - 1) `div` kB
        bandLo j = j * kB
        bandHi j = min mpc ((j + 1) * kB)
        bandY0 j = j * kB * oMcuH
        bandY1 j = min oh ((j + 1) * kB * oMcuH)
        -- Everything the reconstruction states share, evaluated here on the
        -- calling thread rather than by whichever worker reaches it first.
        forceShared qtbls = do
          forM_ qtbls $ \q -> q `seq` pure ()
          forM_ ups $ \u -> u `seq` pure ()
          jYccTab `seq` pure ()
          forM_ compInfo $ \(a, b, c, d) -> a `seq` b `seq` c `seq` d `seq` pure ()
        noFetch :: Int -> ST s ()
        noFetch _ = pure ()
    scanRef <- newSTRef Nothing
    -- ('decodeJPEGThumb' only) The components reconstructed from their DC
    -- term alone, whose AC terms the one streamed scan need not store. Not
    -- on the whole-image path, where a later refinement scan could read
    -- them.
    let dcAcSkip = if dcSkip then foldr (.|.) 0 [ bit ci | (ci, u) <- zip [0 ..] ups, juDs u == 1 ] else 0 :: Int
    if jpegStreamable bs comps
      then do
        -- Streaming: entropy decoding is pulled in one MCU row at a time,
        -- by reconstruction (or, in parallel, a band ahead of it), into
        -- buffers a few MCU rows high. The walk stops at the scan:
        -- 'jpegStreamable' has shown nothing after it can change the
        -- output, so the tables as they stand now are final.
        img <- newImg
        let rowLens = [ bpr * jcV c * 64 | (c, (bpr,_,_,_)) <- zip comps compInfo ]
        walk $ \seg next -> do
          r <- scanSetup dcAcSkip seg next
          writeSTRef scanRef (Just r)
          pure False
        scanned <- readSTRef scanRef
        qtbls <- quantNow
        completed <- case scanned of
          Just (rows, unit)
            | parallel -> do
                -- Banded. Slot k (of look) owns a reconstruction state
                -- and coefficient buffers of kB + 2 MCU rows, holding band
                -- j's MCU rows j*kB - 1 .. j*kB + kB (its halos included)
                -- for every j = k mod look. The calling thread fills a
                -- slot before the job that reads it can be claimed: bands
                -- 0 .. look-1 up front, then band i + look as band i is
                -- consumed ('parOrdered' credits a claim only once consume
                -- returns, so job i, the slot's previous user, is done).
                -- Entropy decoding stays on the calling thread, in order,
                -- each MCU row once: band j decodes rows j*kB + 1 ..
                -- j*kB + kB and copies its first two rows from band j - 1,
                -- whose slot is intact (look >= 2) and only ever read.
                forceShared qtbls
                let look = nw + 2
                slots <- forM [1 .. look] $ \_ -> do
                  run <- mkConv img qtbls
                  bufs <- mapM (\len -> newCoefs (len * (kB + 2))) rowLens
                  pure (run, bufs)
                let slotA = listArray (0, look - 1) slots
                    slotOf j = slotA A.! (j `mod` look)
                    decodeBand j = do
                      let bufs = snd (slotOf j)
                      if j == 0
                        then mapM_ zeroCoefs bufs
                        else forM_ (zip3 rowLens (snd (slotOf (j - 1))) bufs) $ \(len, p, b) -> do
                          copyCoefs p (kB * len) b 0 (2 * len)
                          zeroCoefRange b (2 * len) (kB * len)
                      let m0 = if j == 0 then 0 else j * kB + 1
                          m1 = min (mpc - 1) (j * kB + kB)
                      when (m0 <= m1) $
                        rows bufs (j * kB - 1) (m0 * unit) ((m1 + 1) * unit - 1)
                    job j = let (run, bufs) = slotOf j
                            in run (CoefSrc bufs (j * kB - 1) False noFetch)
                                   (bandLo j) (bandHi j) (bandY0 j) (bandY1 j)
                -- Entropy decoding runs in @consume@, ahead of the jobs
                -- that read it, so an exception from it would surface
                -- before a lower-index job's own error, and which of two
                -- messages is reported would then depend on the
                -- capability count. The entropy path must therefore stay
                -- free of 'error' (and anything else that throws) and
                -- handle corruption as data, as it does today.
                forM_ [0 .. min nb look - 1] decodeBand
                unsafeIOToST $ parOrderedResumable nw look nb (\j -> unsafeSTToIO (job j))
                  (\i _ -> unsafeSTToIO (when (i + look < nb) (decodeBand (i + look))) >> pure True)
            | otherwise -> do
                -- One buffer of one MCU row per component, refilled as
                -- reconstruction reaches each row. Zeroed first: a scan
                -- writes only the coefficients it codes.
                bufs <- mapM newCoefs rowLens
                run <- mkConv img qtbls
                run (CoefSrc bufs 0 True (\m -> mapM_ zeroCoefs bufs
                                               >> rows bufs m (m * unit) (m * unit + unit - 1)))
                    0 mpc 0 oh
                pure True
          Nothing -> do
            -- No scan (unreachable when 'jpegStreamable' holds, which found
            -- one): every coefficient is zero, as on the whole-image path.
            bufs <- mapM newCoefs rowLens
            run <- mkConv img qtbls
            run (CoefSrc bufs 0 True noFetch) 0 mpc 0 oh
            pure True
        if completed then pure img else restart
      else do
        -- Whole-image coefficient buffers, every scan decoded into them,
        -- then one reconstruction pass. Int16, not Int: these hold every
        -- coefficient of the image at once (31 MB of Int for a 1280x1014
        -- 4:4:4 photo; 7.8 MB as Int16), and a DCT coefficient fits in 16
        -- bits at every sample precision JPEG defines (8 and 12 bits),
        -- successive-approximation shifts included. Only a corrupt stream
        -- can produce one that does not, and then it wraps: different
        -- garbage from what an Int buffer would show, never a crash.
        coefs <- mapM (\(bpr,bpc,_,_) -> newCoefs (bpr*bpc*64)) compInfo
        -- A scan 'dcSkip' leaves out is still set up (it latches its
        -- components' quantisation tables like any scan) but not read;
        -- the walk resumes at the first marker after its header. Sound only
        -- when no scan that is read touches a skipped coefficient: an AC
        -- refinement's bit count depends on which coefficients of its band
        -- are already non-zero, so a scan coding AC terms of a DC-only
        -- component alongside DC terms (Ss = 0, Se > 0) or alongside
        -- another component must not run over a skipped history. A file
        -- with such a scan (none that libjpeg writes) skips nothing.
        let dcOnly = U.listArray (0, max 0 (ncomp - 1)) [ juDs u == 1 | u <- ups ] :: UArray Int Bool
            band seg = let hdr = seg + 1 + 2 * at bs seg in (at bs hdr, at bs (hdr + 1))
            dcOf seg = [ dcOnly U.! ci | (ci, _, _) <- jpegScanComps bs seg comps ]
            skipSound = and [ ss > 0 && (and dcs || not (or dcs))
                            | seg <- jpegScanSegs bs, let (ss, se) = band seg
                            , ss > 0 || se > 0, let dcs = dcOf seg ]
            unread seg = dcSkip && fst (band seg) > 0 && and (dcOf seg) && skipSound
        walk $ \seg next -> do
          (rows, _) <- scanSetup 0 seg next
          unless (unread seg) $ rows coefs 0 0 maxBound
          syncToMarker
          pure True
        img <- newImg
        qtbls <- quantNow
        let src = CoefSrc coefs 0 False noFetch
        completed <- if parallel
          then do
            -- Banded over the whole-image coefficients, which every job
            -- only reads: one reconstruction state per worker, job j in
            -- state j mod nw (job j + nw is claimed only once job j has
            -- been consumed).
            forceShared qtbls
            runs <- forM [1 .. nw] $ \_ -> mkConv img qtbls
            let runA = listArray (0, nw - 1) runs
            unsafeIOToST $ parOrderedResumable nw nw nb
              (\j -> unsafeSTToIO ((runA A.! (j `mod` nw)) src (bandLo j) (bandHi j) (bandY0 j) (bandY1 j)))
              (\_ _ -> pure True)
          else do
            run <- mkConv img qtbls
            run src 0 mpc 0 oh
            pure True
        if completed then pure img else restart

-- The scan headers' segment offsets, in the order 'decodeJpegST''s marker
-- walk meets them when it resumes after each scan's header (as it does
-- after a scan 'decodeJPEGThumb' skips). Every step moves forward.
jpegScanSegs :: BS.ByteString -> [Int]
jpegScanSegs bs = go 2
  where
    n = BS.length bs
    go p
      | p + 1 >= n = []
      | at bs p /= 0xFF = go (p + 1)
      | m == 0xFF = go (p + 1)
      | m == 0xD9 = []
      | m == 0xD8 || (m >= 0xD0 && m <= 0xD7) = go (p + 2)
      | m == 0xDA = (p + 4) : go (jpegNextMarker bs next)
      | otherwise = go next
      where m = at bs (p + 1)
            next = p + 2 + be16 bs (p + 2)

-- Where a scan's reader leaves the walk ('decodeJpegImage''s
-- @syncToMarker@): the first marker at or after p that is neither a
-- stuffed 0xFF00 nor an RST, or the end of the data.
jpegNextMarker :: BS.ByteString -> Int -> Int
jpegNextMarker bs = go
  where
    n = BS.length bs
    go p | p+1 >= n = n
         | at bs p == 0xFF && at bs (p+1) /= 0
           && not (at bs (p+1) >= 0xD0 && at bs (p+1) <= 0xD7) = p
         | otherwise = go (p+1)

-- | Whether 'decodeJpegImage' may decode a JPEG streaming (entropy decoding
-- pulled in one MCU row at a time by reconstruction, never holding the
-- whole image's coefficients) and get exactly what the whole-image path
-- gets. That path decodes every scan into whole-image buffers and then
-- reconstructs, so streaming is legal only when one scan is the whole
-- story. (Quantisation tables are latched by a component's first scan, so
-- a DQT after the scan changes nothing on either path.) Mirroring the
-- decoder's marker walk to its first scan, all of these must hold:
--
-- 1. The frame (the first SOF, as 'findFrame' reads it) is baseline or
--    extended sequential (C0/C1), and comes before the scan.
-- 2. The scan writes MCU row m's coefficients while reading row m: it is
--    interleaved (any number of coded components but one), or the frame
--    is one component, whose block rows m*V .. m*V+V-1 are MCU row m.
-- 3. No later scan (SOS) is ever reached. The reader never loads past a
--    marker, so with no restart interval the walk resumes at M, the first
--    non-RST marker after the scan header ('jpegNextMarker'), and the rest
--    of the walk is followed from there to EOI. With one, a restart search
--    (from wherever the reader stopped, at or before M until a search has
--    passed M) jumps to just past the next RST pair, over any markers
--    between. One that lands at or before M leaves the walk resuming at M,
--    as before; one that passes M lands past R, the first RST pair at or
--    after M, and every scan the walk can then reach starts at an FF DA
--    pair after R. So: the walk from M reaches no SOS, and, with a restart
--    interval, there is no FF DA pair after R (which holds outright in a
--    valid file, where no RST follows the scan's data).
jpegStreamable :: BS.ByteString -> [JComp] -> Bool
jpegStreamable bs comps = go 2 False 0
  where
    n = BS.length bs
    -- The decoder's walk, tracking whether the frame header has been seen
    -- and the restart interval in force.
    go !p !sof !dri
      | p + 1 >= n = False
      | at bs p /= 0xFF = go (p+1) sof dri
      | otherwise =
          let m = at bs (p+1) in
          if m == 0xFF then go (p+1) sof dri
          else if m == 0xD9 then False
          else if m == 0xD8 || (m >= 0xD0 && m <= 0xD7) then go (p+2) sof dri
          else
            let len = be16 bs (p+2); seg = p+4; next = p+2+len in
            if m == 0xDA then sof && shapeOK seg && afterScan next dri
            else if m == 0xDD then go next sof (be16 bs seg)
            else if not sof && (m == 0xC0 || m == 0xC1) then go next True dri
            else if not sof && m == 0xC2 then False
            else go next sof dri
    shapeOK seg = length (jpegScanComps bs seg comps) /= 1 || length comps == 1
    afterScan next dri =
      let m0 = jpegNextMarker bs next in rest m0 && (dri == 0 || noScan (findRST bs m0))
    -- The walk after the scan: anything but SOS until EOI.
    rest !p
      | p + 1 >= n = True
      | at bs p /= 0xFF = rest (p+1)
      | otherwise =
          let m = at bs (p+1) in
          if m == 0xFF then rest (p+1)
          else if m == 0xD9 then True
          else if m == 0xD8 || (m >= 0xD0 && m <= 0xD7) then rest (p+2)
          else if m == 0xDA then False
          else rest (p+2+be16 bs (p+2))
    -- No FF DA pair at or after p.
    noScan !p = case BS.elemIndex 0xFF (BS.drop p bs) of
      Nothing -> True
      Just i  -> let q = p + i in at bs (q+1) /= 0xDA && noScan (q+1)

-- | The frame components a scan header (the SOS segment's payload at @seg@)
-- codes, as (frame component index, DC table, AC table), by libjpeg's rule
-- (@get_sos@): each selector names the first frame component with that id
-- not already named by an earlier one, and at most four are read (T.81's
-- limit). libjpeg refuses a header that breaks the rules; here a selector
-- naming nothing new is dropped, so a corrupt header decodes to noise, but
-- a scan never codes a component twice and never more than four, which is
-- what bounds its work (255 selectors matching four components sharing one
-- id made 1020 blocks an MCU). Table selectors are masked to 0..3 (a no-op
-- for any valid file) so they never index outside the tables.
--
-- INLINE because 'decodeJpegST' calls it (twice, through the scan setup and
-- 'jpegStreamable'): a call that passed the ByteString to an out-of-line
-- function would make GHC's boxity analysis keep @bs@ boxed in the decoder's
-- worker, and every byte read in the entropy loops then pays for it
-- (measured: the entropy stage 10-15% slower, the whole decode 4-12%).
{-# INLINE jpegScanComps #-}
jpegScanComps :: BS.ByteString -> Int -> [JComp] -> [(Int, Int, Int)]
jpegScanComps bs seg comps = pick [] [0 .. min 4 (at bs seg) - 1]
  where
    pick _ [] = []
    pick used (i : is) =
      let o = seg + 1 + 2 * i
          cs = at bs o
          tdta = at bs (o + 1)
      in case [ ci | (ci, c) <- zip [0 ..] comps, jcId c == cs, ci `notElem` used ] of
           ci : _ -> (ci, (tdta `shiftR` 4) .&. 3, tdta .&. 3) : pick (ci : used) is
           []     -> pick used is

-- Zero a coefficient buffer.
zeroCoefs :: STUArray s Int Int16 -> ST s ()
zeroCoefs (STUArray _ _ (I# n) marr) =
  ST $ \s -> case setByteArray# marr 0# (n *# 2#) 0# s of s' -> (# s', () #)

-- Zero n coefficients of a buffer from offset o.
zeroCoefRange :: STUArray s Int Int16 -> Int -> Int -> ST s ()
zeroCoefRange (STUArray _ _ _ marr) (I# o) (I# n) =
  ST $ \s -> case setByteArray# marr (o *# 2#) (n *# 2#) 0# s of s' -> (# s', () #)

-- Copy n coefficients from offset so of one buffer to offset d of another.
copyCoefs :: STUArray s Int Int16 -> Int -> STUArray s Int Int16 -> Int -> Int -> ST s ()
copyCoefs (STUArray _ _ _ src) (I# so) (STUArray _ _ _ dst) (I# d) (I# n) =
  ST $ \s -> case copyMutableByteArray# src (so *# 2#) dst (d *# 2#) (n *# 2#) s of s' -> (# s', () #)

zip5 :: [a] -> [b] -> [c] -> [d] -> [e] -> [(a, b, c, d, e)]
zip5 (a:as) (b:bs) (c:cs) (d:ds) (e:es) = (a, b, c, d, e) : zip5 as bs cs ds es
zip5 _ _ _ _ _ = []

------------------------------------------------------------------------------
-- JPEG reconstruction kernels: the inverse DCT, chroma upsampling and colour
-- conversion, in integers, arranged so the output is bit-identical to
-- libjpeg-turbo's default decode (accurate integer IDCT, "fancy"
-- upsampling, table colour conversion; 'docs/plans/bench/jpegcheck.sh' holds
-- the decoder to that, and 'docs/plans/bench/jpeg_ref.py' is the same
-- arithmetic as an executable specification). Each kernel is written from
-- the published algorithm it cites; matching libjpeg means making the same
-- arithmetic choices (rounding, precision, edge handling), which are stated
-- at each kernel.
--
-- Every kernel works on bare byte arrays: the entry points take their arrays
-- by constructor pattern, so a worker receives only the 'MutableByteArray#'
-- (the bounds are absent and dropped) and stays inside GHC's worker-argument
-- limit with every 'Int' unboxed. The element accessors below ignore bounds,
-- which 'unsafeRead'/'unsafeWrite' never consult anyway; every index is in
-- range by construction, as each caller notes.

{-# INLINE rdW8 #-}
rdW8 :: forall s. MutableByteArray# s -> Int -> ST s Int
rdW8 m i = do v <- unsafeRead (STUArray 0 0 0 m :: STUArray s Int Word8) i; pure (fromIntegral v)

{-# INLINE wrW8 #-}
wrW8 :: forall s. MutableByteArray# s -> Int -> Int -> ST s ()
wrW8 m i v = unsafeWrite (STUArray 0 0 0 m :: STUArray s Int Word8) i (fromIntegral v)

{-# INLINE rdI16 #-}
rdI16 :: forall s. MutableByteArray# s -> Int -> ST s Int
rdI16 m i = do v <- unsafeRead (STUArray 0 0 0 m :: STUArray s Int Int16) i; pure (fromIntegral v)

{-# INLINE rdW64 #-}
rdW64 :: forall s. MutableByteArray# s -> Int -> ST s Word64
rdW64 m i = unsafeRead (STUArray 0 0 0 m :: STUArray s Int Word64) i

{-# INLINE wrW64 #-}
wrW64 :: forall s. MutableByteArray# s -> Int -> Word64 -> ST s ()
wrW64 m i v = unsafeWrite (STUArray 0 0 0 m :: STUArray s Int Word64) i v

{-# INLINE rdInt #-}
rdInt :: forall s. MutableByteArray# s -> Int -> ST s Int
rdInt m i = unsafeRead (STUArray 0 0 0 m :: STUArray s Int Int) i

{-# INLINE wrInt #-}
wrInt :: forall s. MutableByteArray# s -> Int -> Int -> ST s ()
wrInt m i v = unsafeWrite (STUArray 0 0 0 m :: STUArray s Int Int) i v

{-# INLINE tabAt #-}
tabAt :: ByteArray# -> Int -> Int
tabAt b i = unsafeAt (UArray 0 0 0 b :: UArray Int Int) i

-- Saturate to a sample: the value itself when it is already 0..255.
{-# INLINE sat8 #-}
sat8 :: Int -> Int
sat8 y | y .&. complement 255 == 0 = y
       | y < 0 = 0
       | otherwise = 255

-- | The 8-point one-dimensional inverse DCT of Loeffler, Ligtenberg and
-- Moschytz ("Practical fast 1-D DCT algorithms with 11 multiplications",
-- ICASSP 1989), in fixed point, handing its eight outputs (in order) to the
-- continuation. The even half (inputs 0, 2, 4, 6) is a butterfly of x0 and
-- x4 plus one rotation by 6pi/16 of x2 and x6; the odd half (inputs 1, 3,
-- 5, 7) is four butterflies sharing the 3pi/16 rotation; a final butterfly
-- joins the halves. Each multiplier is its real value times 2^13, rounded to
-- nearest (c_k = cos (k pi / 16)):
--
-- >  4433 = sqrt2 c6               6270 = sqrt2 (c2 - c6)
-- > 15137 = sqrt2 (c2 + c6)        9633 = sqrt2 c3
-- >  2446 = sqrt2 (c3 + c5 - c1 - c7)    16819 = sqrt2 (c1 + c3 - c5 + c7)
-- > 25172 = sqrt2 (c1 + c3 + c5 - c7)    12299 = sqrt2 (c1 + c3 - c5 - c7)
-- >  7373 = sqrt2 (c3 - c7)        20995 = sqrt2 (c1 + c3)
-- > 16069 = sqrt2 (c3 + c5)         3196 = sqrt2 (c3 - c5)
--
-- The outputs carry 13 more fraction bits than the inputs, plus @bias@,
-- which the caller sets to its rounding half (and any offset it wants
-- applied before the shift): added once into the two even-part terms every
-- output is built from, rather than into each of the eight outputs. Integer
-- arithmetic is exact, so the order of the additions cannot matter; only the
-- descale points, which are the callers', decide the result.
{-# INLINE idct8 #-}
idct8 :: Int -> Int -> Int -> Int -> Int -> Int -> Int -> Int -> Int
      -> (Int -> Int -> Int -> Int -> Int -> Int -> Int -> Int -> r) -> r
idct8 bias x0 x1 x2 x3 x4 x5 x6 x7 k =
  let -- Even half.
      !rot = (x2 + x6) * 4433
      !e2 = rot - x6 * 15137
      !e3 = rot + x2 * 6270
      !e0 = ((x0 + x4) `unsafeShiftL` 13) + bias
      !e1 = ((x0 - x4) `unsafeShiftL` 13) + bias
      !a0 = e0 + e3
      !a3 = e0 - e3
      !a1 = e1 + e2
      !a2 = e1 - e2
      -- Odd half.
      !s71 = x7 + x1
      !s53 = x5 + x3
      !s73 = x7 + x3
      !s51 = x5 + x1
      !rot3 = (s73 + s51) * 9633
      !m71 = s71 * (-7373)
      !m53 = s53 * (-20995)
      !m73 = rot3 - s73 * 16069
      !m51 = rot3 - s51 * 3196
      !b0 = x7 * 2446 + m71 + m73
      !b1 = x5 * 16819 + m53 + m51
      !b2 = x3 * 25172 + m53 + m73
      !b3 = x1 * 12299 + m71 + m51
  in k (a0 + b3) (a1 + b2) (a2 + b1) (a3 + b0) (a3 - b0) (a2 - b1) (a1 - b2) (a0 - b3)

-- The two-dimensional IDCT of T.81 A.3.3 is separable: 'idct8' down each
-- column of the dequantised block, then along each row of the result. The
-- column pass keeps two extra fraction bits (it descales by 13 - 2 = 11),
-- the row pass descales by 13 + 2 + 3 = 18 (the 3 is the 2-D transform's
-- factor 1/8), each descale rounds to nearest (half added, then an
-- arithmetic shift), and the row pass applies the level shift of T.81 A.3.1
-- (+128) and saturates to 0..255. A column (or row) whose inputs 1..7 are
-- all zero has eight equal outputs, x0 << 2 for a column and
-- (x0 + 16) >> 5 for a row: exactly what the full transform computes there,
-- without the arithmetic.
colBias, rowBias, rowDcBias :: Int
colBias = 1 `unsafeShiftL` 10                                     -- half of 2^11
rowBias = (1 `unsafeShiftL` 17) + (128 `unsafeShiftL` 18)         -- half of 2^18, plus the level shift
rowDcBias = 16 + (128 `unsafeShiftL` 5)                           -- the same for (x0 + 16) >> 5

-- Dequantise and transform one block's columns into the workspace (64
-- Ints, row-major). @bo@ is the block's first coefficient (natural order,
-- as the scan decoder stores them; the quantisation table is in natural
-- order too).
jIdctCols :: MutableByteArray# s -> ByteArray# -> MutableByteArray# s -> Int -> ST s ()
jIdctCols c q ws !bo = go 0
  where
    go !x
      | x > 7 = pure ()
      | otherwise = do
          let rd r = do v <- rdI16 c (bo + r*8 + x); pure (v * tabAt q (r*8 + x))
              {-# INLINE rd #-}
          x1 <- rd 1; x2 <- rd 2; x3 <- rd 3; x4 <- rd 4
          x5 <- rd 5; x6 <- rd 6; x7 <- rd 7; x0 <- rd 0
          if (x1 .|. x2 .|. x3 .|. x4 .|. x5 .|. x6 .|. x7) == 0
            then do
              let !d = x0 `unsafeShiftL` 2
              wrInt ws x d; wrInt ws (8+x) d; wrInt ws (16+x) d; wrInt ws (24+x) d
              wrInt ws (32+x) d; wrInt ws (40+x) d; wrInt ws (48+x) d; wrInt ws (56+x) d
            else idct8 colBias x0 x1 x2 x3 x4 x5 x6 x7 $ \o0 o1 o2 o3 o4 o5 o6 o7 -> do
              let wr r o = wrInt ws (r*8 + x) (o `unsafeShiftR` 11)
                  {-# INLINE wr #-}
              wr 0 o0; wr 1 o1; wr 2 o2; wr 3 o3; wr 4 o4; wr 5 o5; wr 6 o6; wr 7 o7
          go (x + 1)

-- Transform the workspace's rows into eight samples each, row r at plane
-- offset po + r*pw.
jIdctRows :: MutableByteArray# s -> MutableByteArray# s -> Int -> Int -> ST s ()
jIdctRows ws pl !po !pw = go 0
  where
    go !r
      | r > 7 = pure ()
      | otherwise = do
          let !o = r*8; !p = po + r*pw
          x0 <- rdInt ws o;       x1 <- rdInt ws (o+1); x2 <- rdInt ws (o+2); x3 <- rdInt ws (o+3)
          x4 <- rdInt ws (o+4);   x5 <- rdInt ws (o+5); x6 <- rdInt ws (o+6); x7 <- rdInt ws (o+7)
          if (x1 .|. x2 .|. x3 .|. x4 .|. x5 .|. x6 .|. x7) == 0
            then wrW64 pl (p `unsafeShiftR` 3) (spread8 (sat8 ((x0 + rowDcBias) `unsafeShiftR` 5)))
            else idct8 rowBias x0 x1 x2 x3 x4 x5 x6 x7 $ \o0 o1 o2 o3 o4 o5 o6 o7 -> do
              let wr i v = wrW8 pl (p + i) (sat8 (v `unsafeShiftR` 18))
                  {-# INLINE wr #-}
              wr 0 o0; wr 1 o1; wr 2 o2; wr 3 o3; wr 4 o4; wr 5 o5; wr 6 o6; wr 7 o7
          go (r + 1)

-- A byte in all eight lanes of a word (a row of eight equal samples).
{-# INLINE spread8 #-}
spread8 :: Int -> Word64
spread8 v = fromIntegral v * 0x0101010101010101

-- | Dequantise and inverse-transform one block row of one component into its
-- ring, at ds samples a block side (8 at full size; 4, 2 or 1 in a
-- reduced-size decode): blocks 0 .. pw/ds-1 (a plane is exactly its blocks
-- wide), whose coefficients start at cOff and whose samples land at ring
-- rows gy0 .. gy0+ds-1. Every block lies inside the plane (planes are
-- MCU-padded and a ring is a whole number of block rows high), so no write
-- is checked, and every block's rows start at a multiple of ds bytes (pw
-- is), so an 8-sample row can be written as one word.
--
-- Each block is classified from its 128 bytes read as sixteen words (a
-- block's offset is a multiple of 64 coefficients, so they are aligned):
-- when rows 1..7 are all zero every column is a constant column, so the
-- workspace's eight rows are equal and the row transform is done once and
-- copied; when only the DC remains the block is one value,
-- (DC * q + 4) >> 3 plus the level shift, which is what both passes give
-- for it. Both are exact restatements of the full transform, and between
-- them they cover most blocks of most photographs.
jIdctBlockRow :: STUArray s Int Int16 -> UArray Int Int -> STUArray s Int Word8
              -> STUArray s Int Int -> Int -> Int -> Int -> Int -> ST s ()
jIdctBlockRow (STUArray _ _ _ c) (UArray _ _ _ q) (STUArray _ _ _ pl) (STUArray _ _ _ ws) !pw !ds !cOff !gy0 =
  -- One loop per block size, so the block loop tests none of them.
  case ds of
    8 -> goB8 0
    4 -> goB4 0
    2 -> goB2 0
    _ -> goB1 0
  where
    !nb = pw `quot` ds
    !row0 = gy0 * pw
    goB8 !bx
      | bx >= nb = pure ()
      | otherwise = do
          jIdctBlock c q pl ws (cOff + bx*64) (row0 + bx*8) pw
          goB8 (bx + 1)
    goB4 !bx
      | bx >= nb = pure ()
      | otherwise = do
          jIdctBlock4 c q pl ws (cOff + bx*64) (row0 + bx*4) pw
          goB4 (bx + 1)
    goB2 !bx
      | bx >= nb = pure ()
      | otherwise = do
          jIdctBlock2 c q pl ws (cOff + bx*64) (row0 + bx*2) pw
          goB2 (bx + 1)
    -- One sample a block: only the DC term survives (see 'kern2'), so the
    -- block is the DC value, (DC * q + 4) >> 3 plus the level shift.
    goB1 !bx
      | bx >= nb = pure ()
      | otherwise = do
          dc <- rdI16 c (cOff + bx*64)
          wrW8 pl (row0 + bx) (sat8 ((dc * tabAt q 0 + 4 + (128 `unsafeShiftL` 3)) `unsafeShiftR` 3))
          goB1 (bx + 1)

jIdctBlock :: MutableByteArray# s -> ByteArray# -> MutableByteArray# s -> MutableByteArray# s
           -> Int -> Int -> Int -> ST s ()
jIdctBlock c q pl ws !bo !po !pw = do
  let !wb = bo `unsafeShiftR` 2
      rw i = rdW64 c (wb + i)
      {-# INLINE rw #-}
  w2 <- rw 2;   w3 <- rw 3;   w4 <- rw 4;   w5 <- rw 5;   w6 <- rw 6;   w7 <- rw 7
  w8 <- rw 8;   w9 <- rw 9;   w10 <- rw 10; w11 <- rw 11; w12 <- rw 12; w13 <- rw 13
  w14 <- rw 14; w15 <- rw 15
  if (w2 .|. w3 .|. w4 .|. w5 .|. w6 .|. w7 .|. w8 .|. w9 .|. w10 .|. w11 .|. w12
        .|. w13 .|. w14 .|. w15) /= 0
    then jIdctCols c q ws bo >> jIdctRows ws pl po pw
    else do
      -- Row 0 alone: its coefficients 4..7 are word 1, 1..3 read singly
      -- (endian-neutral: no lane masking).
      w1 <- rw 1
      a1 <- rdI16 c (bo + 1); a2 <- rdI16 c (bo + 2); a3 <- rdI16 c (bo + 3)
      dc <- rdI16 c bo
      let !wi = po `unsafeShiftR` 3; !ws8 = pw `unsafeShiftR` 3
          fillRows v = do
            wrW64 pl (wi + ws8)   v; wrW64 pl (wi + 2*ws8) v; wrW64 pl (wi + 3*ws8) v
            wrW64 pl (wi + 4*ws8) v; wrW64 pl (wi + 5*ws8) v; wrW64 pl (wi + 6*ws8) v
            wrW64 pl (wi + 7*ws8) v
          {-# INLINE fillRows #-}
      if w1 == 0 && (a1 .|. a2 .|. a3) == 0
        then do
          let !v = spread8 (sat8 ((dc * tabAt q 0 + 4 + (128 `unsafeShiftL` 3)) `unsafeShiftR` 3))
          wrW64 pl wi v
          fillRows v
        else do
          -- Every column is constant at its row-0 input << 2; one row pass.
          let col k = do v <- rdI16 c (bo + k); pure ((v * tabAt q k) `unsafeShiftL` 2)
              {-# INLINE col #-}
          x0 <- col 0; x1 <- col 1; x2 <- col 2; x3 <- col 3
          x4 <- col 4; x5 <- col 5; x6 <- col 6; x7 <- col 7
          idct8 rowBias x0 x1 x2 x3 x4 x5 x6 x7 $ \o0 o1 o2 o3 o4 o5 o6 o7 -> do
            let wr i v = wrW8 pl (po + i) (sat8 (v `unsafeShiftR` 18))
                {-# INLINE wr #-}
            wr 0 o0; wr 1 o1; wr 2 o2; wr 3 o3; wr 4 o4; wr 5 o5; wr 6 o6; wr 7 o7
          v <- rdW64 pl wi
          fillRows v

-- | Reduced-size inverse DCTs, for decoding at 1/2, 1/4 and 1/8 scale: an
-- 8x8 block of coefficients becomes an N x N block of samples (N = 4, 2,
-- 1) that is the full-size block averaged over g x g squares (g = 8 / N).
-- The averaging is folded into the transform, the idea of DCT-domain
-- downsampling (Merhav and Bhaskaran, "Fast algorithms for DCT-domain image
-- down-sampling and for inverse motion compensation", IEEE Trans. Circuits
-- Syst. Video Technol. 7(3), 1997): the transform is linear, so "inverse
-- DCT, then sum each group of g outputs" is one N x 8 matrix per axis,
-- applied separably like 'idct8', and the 8x8 picture never exists.
--
-- In 'idct8''s normalisation an 8-point output is
--   f(m) = x0 + sum over k = 1..7 of sqrt2 cos ((2m + 1) k pi / 16) xk,
-- so the sum of output n's group, m = g n .. g n + g - 1, gives xk the weight
--   W(k, n) = sqrt2 * sum over the group of cos ((2m + 1) k pi / 16)
-- and x0 the weight g. As in 'idct8', each weight is its real value times
-- 2^13, rounded to nearest (and x0's is exact, x0 << (13 + log2 g)). A
-- frequency whose cosines cancel over every group has weight zero and is
-- never read: 4 for N = 4; 2, 4 and 6 for N = 2; every k > 0 for N = 1. The
-- weights are antisymmetric in n for odd k and symmetric for even k, so
-- each kernel computes the even and odd sums for the first half of its
-- outputs and forms the rest by a butterfly, like 'idct8'.
--
-- Descaling follows 'idct8''s passes with the group sums' extra factor g
-- divided out in each: the column pass descales by 11 + log2 g (keeping two
-- extra fraction bits), the row pass by 18 + log2 g, rounding to nearest,
-- and the row pass adds the level shift and saturates. A column or row
-- whose read inputs other than x0 are zero is constant at x0 << 2 or
-- (x0 + 16) >> 5, exactly what the full arithmetic gives, so it is filled
-- without it (and a block whose only coefficient is the DC is
-- (DC * q + 4) >> 3, as at full size). These are the same choices libjpeg
-- makes for its scaled decode, which is what makes the output identical.
--
-- 'kern4': N = 4, g = 2. The weights times 2^13 (outputs 0 and 1; outputs
-- 3 and 2 are the butterflies):
--
-- > x2: 15137, -15137     x6: -6270, 6270     ('idct8''s sqrt2 (c2 + c6), sqrt2 (c2 - c6))
-- > x1: 20995, 8697       x3: 7373, -17799
-- > x5: -4926, 11893      x7: -4176, -1730
--
-- with x0's weight 2^14.
{-# INLINE kern4 #-}
kern4 :: Int -> Int -> Int -> Int -> Int -> Int -> Int -> Int
      -> (Int -> Int -> Int -> Int -> r) -> r
kern4 bias x0 x1 x2 x3 x5 x6 x7 k =
  let !e = (x0 `unsafeShiftL` 14) + bias
      !t = x2 * 15137 - x6 * 6270
      !e0 = e + t
      !e1 = e - t
      !o0 = x1 * 20995 + x3 * 7373 - x5 * 4926 - x7 * 4176
      !o1 = x1 * 8697 - x3 * 17799 + x5 * 11893 - x7 * 1730
  in k (e0 + o0) (e1 + o1) (e1 - o1) (e0 - o0)

-- 'kern2': N = 2, g = 4; only x0 and the odd frequencies are read. The
-- weights times 2^13 for output 0 (output 1 is the butterfly):
--
-- > x1: 29692    x3: -10426    x5: 6967    x7: -5906
--
-- with x0's weight 2^15. (For N = 1 every cosine sum but the DC's is zero:
-- the one sample is x0's.)
{-# INLINE kern2 #-}
kern2 :: Int -> Int -> Int -> Int -> Int -> Int -> (Int -> Int -> r) -> r
kern2 bias x0 x1 x3 x5 x7 k =
  let !e = (x0 `unsafeShiftL` 15) + bias
      !o = x1 * 29692 - x3 * 10426 + x5 * 6967 - x7 * 5906
  in k (e + o) (e - o)

col4Bias, row4Bias, col2Bias, row2Bias :: Int
col4Bias = 1 `unsafeShiftL` 11                                    -- half of 2^12
row4Bias = (1 `unsafeShiftL` 18) + (128 `unsafeShiftL` 19)        -- half of 2^19, plus the level shift
col2Bias = 1 `unsafeShiftL` 12                                    -- half of 2^13
row2Bias = (1 `unsafeShiftL` 19) + (128 `unsafeShiftL` 20)        -- half of 2^20, plus the level shift

-- One block at N = 4: samples at po + r*pw + i, r, i in 0..3. Classified
-- like 'jIdctBlock', over the coefficients the kernel reads (rows and
-- columns 0..3 and 5..7): with rows 1..3 and 5..7 zero every column is
-- constant, and with row 0's AC zero too the block is one value.
jIdctBlock4 :: MutableByteArray# s -> ByteArray# -> MutableByteArray# s -> MutableByteArray# s
            -> Int -> Int -> Int -> ST s ()
jIdctBlock4 c q pl ws !bo !po !pw = do
  let !wb = bo `unsafeShiftR` 2
      rw i = rdW64 c (wb + i)
      {-# INLINE rw #-}
  w2 <- rw 2;   w3 <- rw 3;   w4 <- rw 4;   w5 <- rw 5;   w6 <- rw 6;   w7 <- rw 7
  w10 <- rw 10; w11 <- rw 11; w12 <- rw 12; w13 <- rw 13; w14 <- rw 14; w15 <- rw 15
  if (w2 .|. w3 .|. w4 .|. w5 .|. w6 .|. w7 .|. w10 .|. w11 .|. w12 .|. w13 .|. w14 .|. w15) /= 0
    then do
      -- Columns 0..3 and 5..7 into the workspace's rows 0..3.
      let col !x
            | x > 7 = pure ()
            | x == 4 = col 5
            | otherwise = do
                let rd r = do v <- rdI16 c (bo + r*8 + x); pure (v * tabAt q (r*8 + x))
                    {-# INLINE rd #-}
                x1 <- rd 1; x2 <- rd 2; x3 <- rd 3; x5 <- rd 5; x6 <- rd 6; x7 <- rd 7; x0 <- rd 0
                if (x1 .|. x2 .|. x3 .|. x5 .|. x6 .|. x7) == 0
                  then do
                    let !d = x0 `unsafeShiftL` 2
                    wrInt ws x d; wrInt ws (8+x) d; wrInt ws (16+x) d; wrInt ws (24+x) d
                  else kern4 col4Bias x0 x1 x2 x3 x5 x6 x7 $ \o0 o1 o2 o3 -> do
                    wrInt ws x (o0 `unsafeShiftR` 12); wrInt ws (8+x) (o1 `unsafeShiftR` 12)
                    wrInt ws (16+x) (o2 `unsafeShiftR` 12); wrInt ws (24+x) (o3 `unsafeShiftR` 12)
                col (x + 1)
          row !r
            | r > 3 = pure ()
            | otherwise = do
                let !o = r*8; !p = po + r*pw
                x0 <- rdInt ws o; x1 <- rdInt ws (o+1); x2 <- rdInt ws (o+2); x3 <- rdInt ws (o+3)
                x5 <- rdInt ws (o+5); x6 <- rdInt ws (o+6); x7 <- rdInt ws (o+7)
                rowOut p x0 x1 x2 x3 x5 x6 x7
                row (r + 1)
      col 0
      row 0
    else do
      -- Rows 1..3 and 5..7 are zero: every column is constant at its row-0
      -- input << 2, so one row transform, copied.
      let cf k = do v <- rdI16 c (bo + k); pure ((v * tabAt q k) `unsafeShiftL` 2)
          {-# INLINE cf #-}
      x0 <- cf 0; x1 <- cf 1; x2 <- cf 2; x3 <- cf 3; x5 <- cf 5; x6 <- cf 6; x7 <- cf 7
      rowOut po x0 x1 x2 x3 x5 x6 x7
      forLoop 1 3 $ \r -> forLoop 0 3 $ \i -> rdW8 pl (po + i) >>= wrW8 pl (po + r*pw + i)
  where
    -- One workspace row (two extra fraction bits) to four samples at p.
    rowOut !p x0 x1 x2 x3 x5 x6 x7
      | (x1 .|. x2 .|. x3 .|. x5 .|. x6 .|. x7) == 0 = do
          let !v = sat8 ((x0 + rowDcBias) `unsafeShiftR` 5)
          wrW8 pl p v; wrW8 pl (p+1) v; wrW8 pl (p+2) v; wrW8 pl (p+3) v
      | otherwise = kern4 row4Bias x0 x1 x2 x3 x5 x6 x7 $ \o0 o1 o2 o3 -> do
          wrW8 pl p (sat8 (o0 `unsafeShiftR` 19)); wrW8 pl (p+1) (sat8 (o1 `unsafeShiftR` 19))
          wrW8 pl (p+2) (sat8 (o2 `unsafeShiftR` 19)); wrW8 pl (p+3) (sat8 (o3 `unsafeShiftR` 19))
    {-# INLINE rowOut #-}

-- One block at N = 2: samples at po + r*pw + i, r, i in 0..1, from rows and
-- columns 0, 1, 3, 5 and 7, classified the same way.
jIdctBlock2 :: MutableByteArray# s -> ByteArray# -> MutableByteArray# s -> MutableByteArray# s
            -> Int -> Int -> Int -> ST s ()
jIdctBlock2 c q pl ws !bo !po !pw = do
  let !wb = bo `unsafeShiftR` 2
      rw i = rdW64 c (wb + i)
      {-# INLINE rw #-}
  w2 <- rw 2; w3 <- rw 3; w6 <- rw 6; w7 <- rw 7; w10 <- rw 10; w11 <- rw 11; w14 <- rw 14; w15 <- rw 15
  if (w2 .|. w3 .|. w6 .|. w7 .|. w10 .|. w11 .|. w14 .|. w15) /= 0
    then do
      let col !x
            | x > 7 = pure ()
            | otherwise = do
                let rd r = do v <- rdI16 c (bo + r*8 + x); pure (v * tabAt q (r*8 + x))
                    {-# INLINE rd #-}
                x1 <- rd 1; x3 <- rd 3; x5 <- rd 5; x7 <- rd 7; x0 <- rd 0
                if (x1 .|. x3 .|. x5 .|. x7) == 0
                  then do
                    let !d = x0 `unsafeShiftL` 2
                    wrInt ws x d; wrInt ws (8+x) d
                  else kern2 col2Bias x0 x1 x3 x5 x7 $ \o0 o1 -> do
                    wrInt ws x (o0 `unsafeShiftR` 13); wrInt ws (8+x) (o1 `unsafeShiftR` 13)
                -- Columns 0, 1, 3, 5, 7: the row pass reads no others.
                col (if x == 0 then 1 else x + 2)
          row !r
            | r > 1 = pure ()
            | otherwise = do
                let !o = r*8
                x0 <- rdInt ws o; x1 <- rdInt ws (o+1); x3 <- rdInt ws (o+3)
                x5 <- rdInt ws (o+5); x7 <- rdInt ws (o+7)
                rowOut (po + r*pw) x0 x1 x3 x5 x7
                row (r + 1)
      col 0
      row 0
    else do
      let cf k = do v <- rdI16 c (bo + k); pure ((v * tabAt q k) `unsafeShiftL` 2)
          {-# INLINE cf #-}
      x0 <- cf 0; x1 <- cf 1; x3 <- cf 3; x5 <- cf 5; x7 <- cf 7
      rowOut po x0 x1 x3 x5 x7
      rdW8 pl po >>= wrW8 pl (po + pw)
      rdW8 pl (po + 1) >>= wrW8 pl (po + pw + 1)
  where
    rowOut !p x0 x1 x3 x5 x7
      | (x1 .|. x3 .|. x5 .|. x7) == 0 = do
          let !v = sat8 ((x0 + rowDcBias) `unsafeShiftR` 5)
          wrW8 pl p v; wrW8 pl (p+1) v
      | otherwise = kern2 row2Bias x0 x1 x3 x5 x7 $ \o0 o1 -> do
          wrW8 pl p (sat8 (o0 `unsafeShiftR` 20)); wrW8 pl (p+1) (sat8 (o1 `unsafeShiftR` 20))
    {-# INLINE rowOut #-}

-- | Chroma upsampling: the triangle (linear-interpolation) filter for
-- chroma sited midway between luma samples, which is JFIF's (T.871) and
-- T.81's default siting: an output sample a quarter of the way between two
-- input samples weighs them 3/4 and 1/4, per axis, so 9, 3, 3, 1 sixteenths
-- in two dimensions. Samples past an edge replicate the edge sample (the
-- true downsampled width @dw@, never the MCU padding), and the result is
-- rounded to 8 bits before colour conversion. The rounding offsets alternate
-- between the two outputs of each input (1 and 2 of 4 in one dimension; 8
-- and 7 of 16 in two) so the rounding error does not bias the picture. These
-- are libjpeg's "fancy upsampling" choices. Used only where libjpeg uses
-- them: 2x1 and 2x2 when the component is more than two samples wide, and
-- 1x2; every other ratio replicates ('upBox').
--
-- 2x1: input row at po, dw samples, into 2*dw outputs.
upH2V1 :: STUArray s Int Word8 -> Int -> Int -> STUArray s Int Word8 -> ST s ()
upH2V1 (STUArray _ _ _ pl) !po !dw (STUArray _ _ _ out) = do
  c0 <- rdW8 pl po
  let go !i !l !c
        | i >= dw - 1 = do
            wrW8 out (2*i)     ((3*c + l + 1) `unsafeShiftR` 2)
            wrW8 out (2*i + 1) c
        | otherwise = do
            n <- rdW8 pl (po + i + 1)
            wrW8 out (2*i)     ((3*c + l + 1) `unsafeShiftR` 2)
            wrW8 out (2*i + 1) ((3*c + n + 2) `unsafeShiftR` 2)
            go (i + 1) c n
  go 0 c0 c0

-- 2x2: the output row between input rows near (at no, weight 3/4) and far
-- (at fo, 1/4): the vertical sums 3*near + far, then the same horizontal
-- filter over them, in sixteenths.
upH2V2 :: STUArray s Int Word8 -> Int -> Int -> Int -> STUArray s Int Word8 -> ST s ()
upH2V2 (STUArray _ _ _ pl) !no !fo !dw (STUArray _ _ _ out) = do
  let col i = do a <- rdW8 pl (no + i); b <- rdW8 pl (fo + i); pure (3*a + b)
      {-# INLINE col #-}
  t0 <- col 0
  let go !i !l !t
        | i >= dw - 1 = do
            wrW8 out (2*i)     ((3*t + l + 8) `unsafeShiftR` 4)
            wrW8 out (2*i + 1) ((4*t + 7) `unsafeShiftR` 4)
        | otherwise = do
            n <- col (i + 1)
            wrW8 out (2*i)     ((3*t + l + 8) `unsafeShiftR` 4)
            wrW8 out (2*i + 1) ((3*t + n + 7) `unsafeShiftR` 4)
            go (i + 1) t n
  go 0 t0 t0

-- 1x2: n outputs, 3/4 near plus 1/4 far, rounding offset @bias@ (1 for the
-- upper output row of a pair, whose far row is above; 2 for the lower).
upH1V2 :: STUArray s Int Word8 -> Int -> Int -> Int -> Int -> STUArray s Int Word8 -> ST s ()
upH1V2 (STUArray _ _ _ pl) !no !fo !n !bias (STUArray _ _ _ out) = go 0
  where
    go !x | x >= n = pure ()
          | otherwise = do
              a <- rdW8 pl (no + x); b <- rdW8 pl (fo + x)
              wrW8 out x ((3*a + b + bias) `unsafeShiftR` 2)
              go (x + 1)

-- Replication (box) upsampling of one row: output x takes input
-- (x * num) `quot` den, which for an integral ratio he = den/num is x / he.
-- A fractional ratio (which libjpeg refuses) replicates by the same rule.
upBox :: STUArray s Int Word8 -> Int -> Int -> Int -> Int -> STUArray s Int Word8 -> ST s ()
upBox (STUArray _ _ _ pl) !po !num !den !n (STUArray _ _ _ out) = go 0
  where
    go !x | x >= n = pure ()
          | otherwise = do
              v <- rdW8 pl (po + (x * num) `quot` den)
              wrW8 out x v
              go (x + 1)

-- | YCbCr to RGB (JFIF 1.02: R = Y + 1.402 Cr', G = Y - 0.34414 Cb' -
-- 0.71414 Cr', B = Y + 1.772 Cb', with Cb' = Cb - 128 and Cr' = Cr - 128),
-- by table: each product is the coefficient in 16-bit fixed point (rounded
-- to nearest) times the chroma value. R and B round each term to an
-- integer; G sums its two terms and one half and shifts once. Layout:
-- [0..255] Cr -> R term, [256..511] Cb -> B term, [512..767] Cr -> G
-- product, [768..1023] Cb -> G product plus the half.
jYccTab :: UArray Int Int
jYccTab = U.listArray (0, 1023) (map crR xs ++ map cbB xs ++ map crG xs ++ map cbG xs)
  where
    xs = [-128 .. 127] :: [Int]
    fix16 :: Double -> Int
    fix16 c = floor (c * 65536 + 0.5)
    half = 1 `shiftL` 15
    crR x = (fix16 1.402 * x + half) `shiftR` 16
    cbB x = (fix16 1.772 * x + half) `shiftR` 16
    crG x = negate (fix16 0.71414) * x
    cbG x = negate (fix16 0.34414) * x + half

-- Store pixel x of the output row at byte io (a multiple of 4) as one
-- 32-bit word, bytes in memory order c0 c1 c2 c3 whatever the host's byte
-- order. (Measured 10-15 ms faster than four byte stores on a 28-megapixel
-- picture.)
{-# INLINE wrPx #-}
wrPx :: forall s. MutableByteArray# s -> Int -> Int -> Int -> Int -> Int -> Int -> ST s ()
wrPx img io x c0 c1 c2 c3 =
  unsafeWrite (STUArray 0 0 0 img :: STUArray s Int Word32) ((io `unsafeShiftR` 2) + x) (fromIntegral px)
  where
    px = case targetByteOrder of
      LittleEndian -> c0 .|. (c1 `unsafeShiftL` 8) .|. (c2 `unsafeShiftL` 16) .|. (c3 `unsafeShiftL` 24)
      BigEndian    -> (c0 `unsafeShiftL` 24) .|. (c1 `unsafeShiftL` 16) .|. (c2 `unsafeShiftL` 8) .|. c3

-- One output row of RGBA (at byte io, w pixels) from component rows, each
-- given as an array and the offset of the row's first sample in it.
cvtYcc :: STUArray s Int Word8 -> Int -> Int -> STUArray s Int Word8 -> Int
       -> STUArray s Int Word8 -> Int -> STUArray s Int Word8 -> Int -> UArray Int Int -> ST s ()
cvtYcc (STUArray _ _ _ img) !io !w (STUArray _ _ _ s0) !o0 (STUArray _ _ _ s1) !o1
       (STUArray _ _ _ s2) !o2 (UArray _ _ _ t) = go 0
  where
    go !x | x >= w = pure ()
          | otherwise = do
              y <- rdW8 s0 (o0 + x); cb <- rdW8 s1 (o1 + x); cr <- rdW8 s2 (o2 + x)
              wrPx img io x (sat8 (y + tabAt t cr))
                            (sat8 (y + ((tabAt t (768 + cb) + tabAt t (512 + cr)) `unsafeShiftR` 16)))
                            (sat8 (y + tabAt t (256 + cb))) 255
              go (x + 1)

-- Three components that already are R, G and B (no colour transform).
cvtRgb :: STUArray s Int Word8 -> Int -> Int -> STUArray s Int Word8 -> Int
       -> STUArray s Int Word8 -> Int -> STUArray s Int Word8 -> Int -> ST s ()
cvtRgb (STUArray _ _ _ img) !io !w (STUArray _ _ _ s0) !o0 (STUArray _ _ _ s1) !o1
       (STUArray _ _ _ s2) !o2 = go 0
  where
    go !x | x >= w = pure ()
          | otherwise = do
              r <- rdW8 s0 (o0 + x); g <- rdW8 s1 (o1 + x); b <- rdW8 s2 (o2 + x)
              wrPx img io x r g b 255
              go (x + 1)

-- One component: grey for display (v, v, v, 255), or a raw sample
-- (v, 255, 255, 255).
cvtGray :: Bool -> STUArray s Int Word8 -> Int -> Int -> STUArray s Int Word8 -> Int -> ST s ()
cvtGray !raw (STUArray _ _ _ img) !io !w (STUArray _ _ _ s0) !o0 = go 0
  where
    go !x | x >= w = pure ()
          | otherwise = do
              g <- rdW8 s0 (o0 + x)
              let !gb = if raw then 255 else g
              wrPx img io x g gb gb 255
              go (x + 1)

-- Four components. @fl@: bit 0 applies the YCCK transform (the YCbCr one,
-- then C, M, Y = 255 - R, G, B; K passes through), bit 1 converts to RGB
-- for display, bit 2 says the file is Adobe-inverted (0 = full ink). For
-- display the ink amounts go through the multiplicative R = (1 - C)(1 - K)
-- (ImageMagick's; Pillow's identical rounding), otherwise the samples are
-- stored as they are.
cvtFour :: Int -> STUArray s Int Word8 -> Int -> Int -> STUArray s Int Word8 -> Int
        -> STUArray s Int Word8 -> Int -> STUArray s Int Word8 -> Int
        -> STUArray s Int Word8 -> Int -> UArray Int Int -> ST s ()
cvtFour !fl img !io !w s0 !o0 s1 !o1 s2 !o2 s3 !o3 t =
  -- One loop per flag combination, so the pixel loop tests none of them.
  case fl .&. 7 of
    0 -> cvtFourL False False False img io w s0 o0 s1 o1 s2 o2 s3 o3 t
    1 -> cvtFourL True  False False img io w s0 o0 s1 o1 s2 o2 s3 o3 t
    2 -> cvtFourL False True  False img io w s0 o0 s1 o1 s2 o2 s3 o3 t
    3 -> cvtFourL True  True  False img io w s0 o0 s1 o1 s2 o2 s3 o3 t
    4 -> cvtFourL False False True  img io w s0 o0 s1 o1 s2 o2 s3 o3 t
    5 -> cvtFourL True  False True  img io w s0 o0 s1 o1 s2 o2 s3 o3 t
    6 -> cvtFourL False True  True  img io w s0 o0 s1 o1 s2 o2 s3 o3 t
    _ -> cvtFourL True  True  True  img io w s0 o0 s1 o1 s2 o2 s3 o3 t

{-# INLINE cvtFourL #-}
cvtFourL :: Bool -> Bool -> Bool -> STUArray s Int Word8 -> Int -> Int -> STUArray s Int Word8 -> Int
         -> STUArray s Int Word8 -> Int -> STUArray s Int Word8 -> Int
         -> STUArray s Int Word8 -> Int -> UArray Int Int -> ST s ()
cvtFourL tr view inv (STUArray _ _ _ img) !io !w (STUArray _ _ _ s0) !o0 (STUArray _ _ _ s1) !o1
         (STUArray _ _ _ s2) !o2 (STUArray _ _ _ s3) !o3 (UArray _ _ _ t) = go 0
  where
    go !x | x >= w = pure ()
          | otherwise = do
              v0 <- rdW8 s0 (o0 + x); v1 <- rdW8 s1 (o1 + x)
              v2 <- rdW8 s2 (o2 + x); k0 <- rdW8 s3 (o3 + x)
              let !c0 = if tr then 255 - sat8 (v0 + tabAt t v2) else v0
                  !m0 = if tr then 255 - sat8 (v0 + ((tabAt t (768 + v1) + tabAt t (512 + v2)) `unsafeShiftR` 16)) else v1
                  !y0 = if tr then 255 - sat8 (v0 + tabAt t (256 + v1)) else v2
              if view
                then do
                  let ink v = if inv then 255 - v else v
                      !nk = 255 - ink k0
                      chan v = div255 ((255 - ink v) * nk)
                  wrPx img io x (chan c0) (chan m0) (chan y0) 255
                else wrPx img io x c0 m0 y0 k0
              go (x + 1)

-- A product of two bytes divided by 255, rounded to nearest: the same as
-- @(p + 127) `quot` 255@ for every such product (checked on all 65 536),
-- without the division.
{-# INLINE div255 #-}
div255 :: Int -> Int
div255 p = let t = p + 128 in ((t `unsafeShiftR` 8) + t) `unsafeShiftR` 8

-- | How one component reaches the output grid, decided once per frame.
data JUp = JUp
  { juMeth :: !Int   -- ^ 'jmFull', 'jmH2V1', 'jmH2V2', 'jmH1V2' or 'jmBox'.
  , juDs   :: !Int   -- ^ Samples per block side in the component's plane: 8, 4, 2 or 1 (the IDCT's size).
  , juDw   :: !Int   -- ^ The component's true width in samples (not its MCU padding).
  , juDh   :: !Int   -- ^ Its true height.
  , juNumX :: !Int   -- ^ Box upsampling: output x reads column x * numX `quot` denX ...
  , juDenX :: !Int
  , juNumY :: !Int   -- ^ ... and output y reads row y * numY `quot` denY.
  , juDenY :: !Int
  }

jmFull, jmH2V1, jmH2V2, jmH1V2, jmBox :: Int
jmFull = 0; jmH2V1 = 1; jmH2V2 = 2; jmH1V2 = 3; jmBox = 4

-- | How a component of a w x h frame with maximum sampling factors
-- hmax x vmax reaches the output, decoded at scale mind / 8 (mind = 8 at
-- full size; 4, 2 or 1 at 1/2, 1/4, 1/8).
--
-- Block size: a block of an H x V component covers 8 hmax / H by
-- 8 vmax / V output samples' worth of the full-size picture, so at scale
-- mind / 8 a component whose blocks are reconstructed at ds samples a side
-- is expanded to the output by he = hmax mind / (H ds) and
-- ve = vmax mind / (V ds). Each component starts at ds = mind (what the
-- component with the largest factors needs to land at the output size)
-- and, while both expansions are even and ds < 8, has its ds doubled
-- instead: the IDCT then enlarges the component, reconstructing from its
-- coefficients the detail an upsampling filter could only interpolate.
-- So a 4:2:0 picture at 1/2 is luma at ds 4 and chroma at
-- ds 8, neither upsampled; at full size every ds is 8, as before. This
-- choice, like the filter selection below, is libjpeg-turbo's, and
-- matching its output means making it.
--
-- Upsampling: the triangle filter for 2x1 and 2x2 on a component more
-- than two samples wide and for 1x2, replication for every other ratio,
-- including the fractional ones a frame can declare; at 1/8 (mind = 1,
-- one sample per luma block) the filter is not used at all, since its
-- neighbours are whole blocks apart. Sizes are true sizes: a component is
-- ceil (w H ds / (8 hmax)) samples wide.
jUpFor :: Int -> Int -> Int -> Int -> Int -> JComp -> JUp
jUpFor mind w h hmax vmax c =
  let grow s | s < 8 && (hmax * mind) `rem` (jcH c * s * 2) == 0
                     && (vmax * mind) `rem` (jcV c * s * 2) == 0 = grow (2 * s)
             | otherwise = s
      ds = grow mind
      numX = jcH c * ds; denX = hmax * mind
      numY = jcV c * ds; denY = vmax * mind
      dw = (w * numX + hmax * 8 - 1) `quot` (hmax * 8)
      dh = (h * numY + vmax * 8 - 1) `quot` (vmax * 8)
      integral = denX `rem` numX == 0 && denY `rem` numY == 0
      he = denX `quot` numX; ve = denY `quot` numY
      fancy = mind > 1
      meth | integral && he == 1 && ve == 1 = jmFull
           | fancy && integral && he == 2 && ve == 1 && dw > 2 = jmH2V1
           | fancy && integral && he == 2 && ve == 2 && dw > 2 = jmH2V2
           | fancy && integral && he == 1 && ve == 2 = jmH1V2
           | otherwise = jmBox
  in JUp meth ds dw dh numX denX numY denY

-- Whether a component reads the sample rows next to the one an output row
-- maps to (so a band must reconstruct its neighbours' edge MCU rows too).
juHalo :: JUp -> Bool
juHalo u = juMeth u == jmH2V2 || juMeth u == jmH1V2

-- The component row output row y maps to.
{-# INLINE juRow #-}
juRow :: JUp -> Int -> Int
juRow u y
  | m == jmFull || m == jmH2V1 = y
  | m == jmBox = (y * juNumY u) `quot` juDenY u
  | otherwise = y `unsafeShiftR` 1
  where m = juMeth u

-- The highest component row output row y reads.
{-# INLINE juNeed #-}
juNeed :: JUp -> Int -> Int
juNeed u y
  | juHalo u && odd y = min (juDh u - 1) (juRow u y + 1)
  | otherwise = juRow u y

newCoefs :: Int -> ST s (STUArray s Int Int16)
newCoefs n = newArray (0, max 0 (n - 1)) 0

clamp8 :: Int -> Int
clamp8 v = max 0 (min 255 v)

clampI :: Int -> Int -> Int -> Int
clampI lo hi v = max lo (min hi v)

-- | A strict counted loop. @forM_ [lo..hi]@ builds a list and a closure per
-- element; in the JPEG reconstruct path that runs ~200 times per 8x8 block
-- over tens of thousands of blocks, which is real allocation. This compiles to
-- a plain tail-recursive loop.
forLoop :: Int -> Int -> (Int -> ST s ()) -> ST s ()
forLoop lo hi act = go lo
  where go !i | i > hi = pure ()
              | otherwise = act i >> go (i + 1)
{-# INLINE forLoop #-}

-- Find and skip past the next restart marker (0xFF 0xD0..0xD7).
findRST :: BS.ByteString -> Int -> Int
findRST bs = go
  where len = BS.length bs
        go p | p+1 >= len = len
             | at bs p == 0xFF && at bs (p+1) >= 0xD0 && at bs (p+1) <= 0xD7 = p+2
             | otherwise = go (p+1)

------------------------------------------------------------------------------
-- WebP: a RIFF container holding either a VP8L (lossless) or VP8 (lossy)
-- bitstream, optionally with a separate ALPH alpha plane, or an animation
-- whose ANMF frames hold the same. Both codecs are decoded from first
-- principles below; for an animation we render the first frame (like GIF).

le24 :: BS.ByteString -> Int -> Int
le24 bs i = at bs i .|. (at bs (i+1) `shiftL` 8) .|. (at bs (i+2) `shiftL` 16)

decodeWebP :: BS.ByteString -> Either String Image
decodeWebP bs = do
  when' (BS.length bs < 20) "truncated WebP file"
  wpDecodeChunks bs (wpChunks bs 12 (BS.length bs))

-- (tag, payload offset, payload size) for each chunk between two offsets.
-- Chunk payloads are padded to even sizes; a truncated final chunk is clamped.
wpChunks :: BS.ByteString -> Int -> Int -> [(BS.ByteString, Int, Int)]
wpChunks bs = go
  where
    go p end
      | p + 8 > end || end > BS.length bs = []
      | otherwise =
          let tag = BS.take 4 (BS.drop p bs)
              sz  = min (le32 bs (p+4)) (end - (p+8))
          in (tag, p+8, sz) : go (p + 8 + sz + (sz .&. 1)) end

wpDecodeChunks :: BS.ByteString -> [(BS.ByteString, Int, Int)] -> Either String Image
wpDecodeChunks bs chunks
  | Just (o,n) <- findC "VP8L" = decodeVP8L (sub o n)
  | Just (o,n) <- findC "VP8 " =
      case findC "ALPH" of
        Nothing      -> decodeVP8 (sub o n) Nothing
        Just (ao,an) -> do
          (w,h)  <- vp8Dims (sub o n)
          alpha  <- decodeALPH (sub ao an) w h
          decodeVP8 (sub o n) (Just alpha)
  | Just (o,n) <- findC "ANMF" = do
      when' (n < 16) "truncated WebP animation frame"
      frame <- wpDecodeChunks bs (wpChunks bs (o+16) (o+n))
      let fx = 2 * le24 bs o
          fy = 2 * le24 bs (o+3)
      pure (wpPlaceFrame (findC "VP8X") bs fx fy frame)
  | otherwise = Left "WebP has no image data"
  where
    findC t = case [ (o,n) | (tag,o,n) <- chunks, tag == fourCC t ] of
                (c:_) -> Just c
                []    -> Nothing
    sub o n = BS.take n (BS.drop o bs)

-- Composite an animation's first frame onto the VP8X canvas at its offset
-- (transparent elsewhere), when the canvas is sane; otherwise show the frame.
wpPlaceFrame :: Maybe (Int,Int) -> BS.ByteString -> Int -> Int -> Image -> Image
wpPlaceFrame mvp8x bs fx fy frame = case mvp8x of
  Just (co,cn)
    | cn >= 10
    , cw <- le24 bs (co+4) + 1
    , ch <- le24 bs (co+7) + 1
    , cw /= imgW frame || ch /= imgH frame
    , cw > 0 && ch > 0 && cw <= maxDim && ch <= maxDim && cw*ch <= maxPixels
    -> buildImage (imgFmt frame) cw ch $ \a ->
         forM_ [0 .. ch-1] $ \y -> forM_ [0 .. cw-1] $ \x -> do
           let ix = x - fx; iy = y - fy
           if ix >= 0 && ix < imgW frame && iy >= 0 && iy < imgH frame
             then do let o = (iy * imgW frame + ix) * 4
                         p k = fromIntegral (imgPix frame ! (o+k)) :: Int
                     putRGBA a cw x y (p 0) (p 1) (p 2) (p 3)
             else putRGBA a cw x y 0 0 0 0
  _ -> frame

-- ALPH chunk: the alpha plane for a lossy frame. One header byte (bits 0-1
-- compression, 2-3 filter), then either raw bytes or a headerless VP8L image
-- stream whose green channel carries the alpha values.
decodeALPH :: BS.ByteString -> Int -> Int -> Either String (UArray Int Word8)
decodeALPH bs w h = do
  when' (BS.null bs) "truncated WebP alpha"
  let hdr  = at bs 0
      comp = hdr .&. 3
      filt = (hdr `shiftR` 2) .&. 3
      body = BS.drop 1 bs
      n    = w*h
  -- The raw plane is written into the result and defiltered there in place.
  src <- case comp of
    0 -> do when' (BS.length body < n) "truncated WebP alpha"
            pure Nothing
    1 -> Just <$> vlDecodeStream body w h
    _ -> Left "unsupported WebP alpha compression"
  pure $ runSTUArray $ do
    a <- newArray (0, n-1) 0
    case src of
      Nothing -> forLoop 0 (n-1) $ \i -> unsafeWrite a i (BSU.unsafeIndex body i)
      Just px -> forLoop 0 (n-1) $ \i ->
                   unsafeWrite a i (fromIntegral ((px `unsafeAt` i) `shiftR` 8))
    when (filt /= 0) $ alphaDefilter filt w h a
    pure a

-- Undo ALPH scanline filtering (1 horizontal, 2 vertical, 3 gradient) in
-- place: every predictor reads only neighbours (left, above, above-left)
-- that are already reconstructed, and the residual at i before writing it.
alphaDefilter :: Int -> Int -> Int -> STUArray s Int Word8 -> ST s ()
alphaDefilter filt w h a = do
  let rd8 i = (fromIntegral :: Word8 -> Int) <$> unsafeRead a i
  forLoop 0 (h-1) $ \y -> forLoop 0 (w-1) $ \x -> do
    let i = y*w + x
    p <- if | x == 0 && y == 0 -> pure 0
            | filt == 1 -> if x == 0 then rd8 (i-w) else rd8 (i-1)
            | filt == 2 -> if y == 0 then rd8 (i-1) else rd8 (i-w)
            | x == 0    -> rd8 (i-w)
            | y == 0    -> rd8 (i-1)
            | otherwise -> do l <- rd8 (i-1); t <- rd8 (i-w); tl <- rd8 (i-w-1)
                              pure (clamp8 (l + t - tl))
    r <- rd8 i
    unsafeWrite a i (fromIntegral (r + p))

------------------------------------------------------------------------------
-- VP8L (WebP lossless): an LSB-first bit stream of canonical prefix codes.
-- Pixels are ARGB Word32s produced by literals, LZ77 back-references over the
-- flattened pixel array (with a 2-D short-distance map) and a small hashed
-- colour cache; up to four invertible transforms (predictor, colour,
-- subtract-green, palette with pixel bundling) are undone afterwards.

-- The reader's state: slot 0 of an unboxed array is the bit position (an
-- 'STRef Int' would box on every write, which is every symbol). Slot 0 is
-- also where "Cmedit.Inflate"'s 'decodeSymSlow' keeps it, so the two
-- readers share the canonical walk.
type VLSt s = STUArray s Int Int

newVLSt :: Int -> ST s (VLSt s)
newVLSt bitPos = do
  st <- newArray (0, 0) 0
  unsafeWrite st 0 bitPos
  pure st

-- 32 bits starting at byte @off@, LSB-first, zero past the end. Every read
-- but the last few takes the first branch.
{-# INLINE vlPeek #-}
vlPeek :: BS.ByteString -> Int -> Int
vlPeek bs off
  | off >= 0 && off + 3 < BS.length bs =
      u off .|. (u (off+1) `shiftL` 8) .|. (u (off+2) `shiftL` 16)
            .|. (u (off+3) `shiftL` 24)
  | otherwise = b off .|. (b (off+1) `shiftL` 8) .|. (b (off+2) `shiftL` 16)
                      .|. (b (off+3) `shiftL` 24)
  where u i = fromIntegral (BSU.unsafeIndex bs i)
        b i = if i >= 0 && i < BS.length bs then u i else 0

-- Read n bits (n <= 24) LSB-first.
{-# INLINE vlBits #-}
vlBits :: BS.ByteString -> VLSt s -> Int -> ST s Int
vlBits bs st n = do
  p <- unsafeRead st 0
  unsafeWrite st 0 (p + n)
  pure ((vlPeek bs (p `shiftR` 3) `shiftR` (p .&. 7)) .&. ((1 `shiftL` n) - 1))

-- A prefix code: a code with a single used symbol consumes no bits at all.
-- Otherwise DEFLATE's table: VP8L's canonical codes are read exactly like
-- DEFLATE's (first stream bit = code MSB), so the prefix table and its
-- canonical-walk fallback are "Cmedit.Inflate"'s own, built 'vlTableBits'
-- wide.
data VHuff = VSingle !Int | VTable {-# UNPACK #-} !(UArray Int Int) !Huff

mkVHuff :: [Int] -> VHuff
mkVHuff lens = case [ s | (s,l) <- zip [0..] lens, l > 0 ] of
  [s] -> VSingle s
  _   -> case buildInflateHuffN vlTableBits lens of
           InflateHuff hf table -> VTable table hf

vlTableBits :: Int
vlTableBits = 9

-- Decode one symbol; -1 on an invalid code.
{-# INLINE vlSym #-}
vlSym :: BS.ByteString -> VLSt s -> VHuff -> ST s Int
vlSym _ _ (VSingle s) = pure s
vlSym bs st (VTable table hf) = do
  p <- unsafeRead st 0
  let e = table `unsafeAt`
            ((vlPeek bs (p `shiftR` 3) `shiftR` (p .&. 7))
               .&. ((1 `shiftL` vlTableBits) - 1))
      l = e .&. 15
  if l == 0 then vlSymSlow bs st hf
            else do unsafeWrite st 0 (p + l); pure (e `shiftR` 4)

-- Codes longer than the table, or missing from it: rare, so one shared copy
-- of the canonical walk rather than one inlined at every symbol read. (Its
-- boxed result makes the fast path box too; routing the symbol through a
-- state slot instead removed 8 MB of churn on a photo but measured 10% slower.)
{-# NOINLINE vlSymSlow #-}
vlSymSlow :: BS.ByteString -> VLSt s -> Huff -> ST s Int
vlSymSlow = decodeSymSlow

vlCLOrder :: [Int]
vlCLOrder = [17,18,0,1,2,3,4,5,16,6,7,8,9,10,11,12,13,14,15]

-- Read one prefix code: the "simple" 1/2-symbol form, or code lengths that
-- are themselves prefix-coded (with 16/17/18 repeat codes, as in DEFLATE
-- except 16 repeats the previous *non-zero* length, initially 8).
vlReadCode :: BS.ByteString -> VLSt s -> STRef s (Maybe String) -> Int
           -> ST s VHuff
vlReadCode bs st errR alphaSize = do
  simple <- vlBits bs st 1
  if simple == 1
    then do
      two  <- vlBits bs st 1
      wide <- vlBits bs st 1
      s0   <- vlBits bs st (if wide == 1 then 8 else 1)
      ss   <- if two == 1 then do s1 <- vlBits bs st 8; pure [s0,s1]
                          else pure [s0]
      if any (>= alphaSize) ss
        then do writeSTRef errR (Just "corrupt WebP (bad prefix code)")
                pure (VSingle 0)
        else pure (mkVHuff [ if s `elem` ss then 1 else 0 | s <- [0..alphaSize-1] ])
    else do
      nCodes <- (+4) <$> vlBits bs st 4
      clRaw  <- mapM (const (vlBits bs st 3)) [1 .. min 19 nCodes]
      let clLens = A.elems (A.accumArray (\_ x -> x) 0 (0,18)
                             (zip vlCLOrder clRaw)) :: [Int]
          clHuff = mkVHuff clLens
      useMax <- vlBits bs st 1
      maxSym <- if useMax == 1
                  then do nb <- vlBits bs st 3
                          v  <- vlBits bs st (2 + 2*nb)
                          pure (2 + v)
                  else pure alphaSize
      lens <- vlReadLens bs st errR clHuff alphaSize maxSym
      pure (mkVHuff lens)

vlReadLens :: BS.ByteString -> VLSt s -> STRef s (Maybe String) -> VHuff
           -> Int -> Int -> ST s [Int]
vlReadLens bs st errR clHuff total maxSym0 = go 0 8 maxSym0 []
  where
    go n prev maxSym acc
      | n >= total  = pure (reverse acc)
      | maxSym == 0 = pure (reverse acc ++ replicate (total - n) 0)
      | otherwise = do
          s <- vlSym bs st clHuff
          if s < 0 || s > 18
            then do writeSTRef errR (Just "corrupt WebP (bad prefix code)")
                    pure (reverse acc ++ replicate (total - n) 0)
          else if s < 16
            then go (n+1) (if s /= 0 then s else prev) (maxSym-1) (s:acc)
          else do
            (rep, val) <- case s of
              16 -> do r <- vlBits bs st 2; pure (r+3, prev)
              17 -> do r <- vlBits bs st 3; pure (r+3, 0)
              _  -> do r <- vlBits bs st 7; pure (r+11, 0)
            let k = min rep (total - n)
            go (n+k) prev (maxSym-1) (replicate k val ++ acc)

-- Ceiling-divide a dimension by a power-of-two tile size.
vlSub :: Int -> Int -> Int
vlSub s bits = (s + (1 `shiftL` bits) - 1) `shiftR` bits

vlWidthBits :: Int -> Int
vlWidthBits n | n <= 2 = 3 | n <= 4 = 2 | n <= 16 = 1 | otherwise = 0

-- Per-channel helpers on ARGB words.
chan :: Word32 -> Int -> Int
chan v sh = fromIntegral ((v `shiftR` sh) .&. 0xff)
{-# INLINE chan #-}

pack32 :: Int -> Int -> Int -> Int -> Word32
pack32 a r g b = (fromIntegral a `shiftL` 24) .|. (fromIntegral r `shiftL` 16)
             .|. (fromIntegral g `shiftL` 8)  .|. fromIntegral b
{-# INLINE pack32 #-}

-- Per-channel add mod 256 (SWAR on the two interleaved lane pairs).
addPix32 :: Word32 -> Word32 -> Word32
addPix32 a b = (((a .&. 0xff00ff00) + (b .&. 0xff00ff00)) .&. 0xff00ff00)
           .|. (((a .&. 0x00ff00ff) + (b .&. 0x00ff00ff)) .&. 0x00ff00ff)
{-# INLINE addPix32 #-}

-- Per-channel floor average.
avg2 :: Word32 -> Word32 -> Word32
avg2 a b = (a .&. b) + (((a `xor` b) .&. 0xfefefefe) `shiftR` 1)
{-# INLINE avg2 #-}

-- Every transform records the pixel width it operates at: the palette
-- transform narrows the entropy-coded image, so a transform read after it
-- works on the bundled width.
data VLTransform
  = VLPredictor !Int !(UArray Int Word32) !Int   -- tile bits, tiles, width
  | VLColor     !Int !(UArray Int Word32) !Int
  | VLSubGreen  !Int
  | VLPalette   !(UArray Int Word32) !Int        -- palette, unpacked width

-- Decode a whole VP8L image stream without the 5-byte container header
-- (this exact form is also how ALPH lossless alpha is stored).
vlDecodeStream :: BS.ByteString -> Int -> Int -> Either String (UArray Int Word32)
vlDecodeStream body w h = runST $ do
  st   <- newVLSt 0
  errR <- newSTRef Nothing
  out  <- newArray (0, max 0 (w*h-1)) 0
  vlMainInto body st errR w h out
  err  <- readSTRef errR
  case err of
    Just e  -> pure (Left e)
    Nothing -> Right <$> unsafeFreeze out

-- The whole image lives in one buffer from the first symbol to the last
-- byte: allocated RGBA-sized as bytes and viewed as ARGB words, it receives
-- the entropy-coded pixels, every inverse transform runs over it in place,
-- and the final swizzle to RGBA rewrites each word as its own four bytes.
-- One image-sized allocation, against one per transform plus the RGBA copy.
decodeVP8L :: BS.ByteString -> Either String Image
decodeVP8L bs = do
  when' (BS.length bs < 5) "truncated WebP lossless data"
  when' (at bs 0 /= 0x2f) "corrupt WebP (bad lossless signature)"
  let v = le32 bs 1
      w = (v .&. 0x3fff) + 1
      h = ((v `shiftR` 14) .&. 0x3fff) + 1
      ver = (v `shiftR` 29) .&. 7
  when' (ver /= 0) "unsupported WebP lossless version"
  checkDims w h
  px <- runST $ do
    st    <- newVLSt 40                -- past signature + size header
    errR  <- newSTRef Nothing
    bytes <- newBytes (w*h*4)
    out   <- asWords bytes
    vlMainInto bs st errR w h out
    err   <- readSTRef errR
    case err of
      Just e  -> pure (Left e)
      Nothing -> do
        forLoop 0 (w*h - 1) $ \i -> do
          p <- unsafeRead out i
          let o = 4*i
          unsafeWrite bytes o       (fromIntegral (p `shiftR` 16))
          unsafeWrite bytes (o + 1) (fromIntegral (p `shiftR` 8))
          unsafeWrite bytes (o + 2) (fromIntegral p)
          unsafeWrite bytes (o + 3) (fromIntegral (p `shiftR` 24))
        Right <$> unsafeFreeze bytes
  pure (Image w h "WebP" px)

-- The top-level image: transforms, then the entropy-coded pixels (into the
-- first @w'*h@ words of @out@, which must hold @w*h@), then the inverse
-- transforms in reverse read order, all in place.
vlMainInto :: BS.ByteString -> VLSt s -> STRef s (Maybe String) -> Int -> Int
           -> STUArray s Int Word32 -> ST s ()
vlMainInto bs st errR w h out = do
  (transforms, w') <- vlReadTransforms bs st errR h w
  vlEntropyInto bs st errR True w' h out
  err <- readSTRef errR
  when (err == Nothing) $ forM_ transforms $ \t -> case t of
    VLSubGreen tw          -> vlInvGreen (tw*h) out
    VLColor bits tiles tw  -> vlInvColor bits tiles tw h out
    VLPredictor bits tiles tw -> vlInvPredictor bits tiles tw h out
    VLPalette pal tw       -> vlInvPalette pal tw h out

-- A sub-image (transform data, the meta prefix image, a palette): entropy
-- coded with no transforms of its own and no meta image.
vlSubImage :: BS.ByteString -> VLSt s -> STRef s (Maybe String) -> Int -> Int
           -> ST s (UArray Int Word32)
vlSubImage bs st errR w h = do
  buf <- newArray (0, max 0 (w*h-1)) 0
  vlEntropyInto bs st errR False w h buf
  unsafeFreeze buf

-- Transforms, most recently read first (= inverse application order).
vlReadTransforms :: BS.ByteString -> VLSt s -> STRef s (Maybe String)
                 -> Int -> Int -> ST s ([VLTransform], Int)
vlReadTransforms bs st errR h = go []
  where
    go acc w = do
      more <- vlBits bs st 1
      if more == 0 then pure (acc, w) else do
        t <- vlBits bs st 2
        case t of
          0 -> do bits <- (+2) <$> vlBits bs st 3
                  timg <- vlSubImage bs st errR (vlSub w bits) (vlSub h bits)
                  go (VLPredictor bits timg w : acc) w
          1 -> do bits <- (+2) <$> vlBits bs st 3
                  timg <- vlSubImage bs st errR (vlSub w bits) (vlSub h bits)
                  go (VLColor bits timg w : acc) w
          2 -> go (VLSubGreen w : acc) w
          _ -> do n <- (+1) <$> vlBits bs st 8
                  praw <- vlSubImage bs st errR n 1
                  let pal = U.listArray (0, n-1)
                              (scanl1 addPix32 (U.elems praw)) :: UArray Int Word32
                  go (VLPalette pal w : acc) (vlSub w (vlWidthBits n))

vlInvGreen :: Int -> STUArray s Int Word32 -> ST s ()
vlInvGreen n out = forLoop 0 (n-1) $ \i -> do
  v <- unsafeRead out i
  let g = (v `shiftR` 8) .&. 0xff
      r = ((v `shiftR` 16) + g) .&. 0xff
      b = (v + g) .&. 0xff
  unsafeWrite out i ((v .&. 0xff00ff00) .|. (r `shiftL` 16) .|. b)

-- Spatial predictor transform: add the per-tile predictor to each residual,
-- scanning in raster order. In place is exact: every neighbour a predictor
-- reads (left, top-left, top, top-right) precedes the pixel being written.
vlInvPredictor :: Int -> UArray Int Word32 -> Int -> Int -> STUArray s Int Word32
               -> ST s ()
vlInvPredictor bits tiles w h out = when (w > 0 && h > 0) $ do
  let tw = vlSub w bits
  -- Row 0: the first pixel predicts opaque black, the rest their left.
  p0 <- unsafeRead out 0
  unsafeWrite out 0 (addPix32 p0 0xff000000)
  forLoop 1 (w-1) $ \x -> do
    l <- unsafeRead out (x-1); s <- unsafeRead out x
    unsafeWrite out x (addPix32 s l)
  forLoop 1 (h-1) $ \y -> do
    let row = y*w
        trow = (y `shiftR` bits) * tw
    -- Column 0 predicts from the pixel above.
    t0 <- unsafeRead out (row - w); s0 <- unsafeRead out row
    unsafeWrite out row (addPix32 s0 t0)
    -- The rest of the row in tile runs: one mode per run, dispatched once.
    forLoop 0 (tw-1) $ \tx -> do
      let x0 = max 1 (tx `shiftL` bits)
          x1 = min (w-1) (((tx + 1) `shiftL` bits) - 1)
          mode = fromIntegral ((tiles `unsafeAt` (trow + tx) `shiftR` 8) .&. 0xff)
      when (x0 <= x1) $ vlPredRun mode out w (row + x0) (row + x1)

-- One run of pixels under a single predictor mode. Each mode gets its own
-- loop (via the inlined 'vlRun'), so the per-pixel work is the arithmetic
-- alone. For the last column i-w+1 is the first pixel of the current row:
-- that is the format's actual top-right rule, not an accident.
vlPredRun :: Int -> STUArray s Int Word32 -> Int -> Int -> Int -> ST s ()
vlPredRun mode out w i0 i1 = case mode of
  0  -> vlRun out w i0 i1 (\_ _ _ _ -> 0xff000000)
  1  -> vlRun out w i0 i1 (\l _ _ _ -> l)
  2  -> vlRun out w i0 i1 (\_ t _ _ -> t)
  3  -> vlRun out w i0 i1 (\_ _ _ tr -> tr)
  4  -> vlRun out w i0 i1 (\_ _ tl _ -> tl)
  5  -> vlRun out w i0 i1 (\l t _ tr -> avg2 (avg2 l tr) t)
  6  -> vlRun out w i0 i1 (\l _ tl _ -> avg2 l tl)
  7  -> vlRun out w i0 i1 (\l t _ _ -> avg2 l t)
  8  -> vlRun out w i0 i1 (\_ t tl _ -> avg2 tl t)
  9  -> vlRun out w i0 i1 (\_ t _ tr -> avg2 t tr)
  10 -> vlRun out w i0 i1 (\l t tl tr -> avg2 (avg2 l tl) (avg2 t tr))
  11 -> vlRun out w i0 i1 (\l t tl _ -> vlPredict 11 l t tl 0)
  12 -> vlRun out w i0 i1 (\l t tl _ -> vlPredict 12 l t tl 0)
  13 -> vlRun out w i0 i1 (\l t tl _ -> vlPredict 13 l t tl 0)
  _  -> vlRun out w i0 i1 (\l _ _ _ -> l)

{-# INLINE vlRun #-}
vlRun :: STUArray s Int Word32 -> Int -> Int -> Int
      -> (Word32 -> Word32 -> Word32 -> Word32 -> Word32) -> ST s ()
vlRun out w i0 i1 f = do
  l0 <- unsafeRead out (i0 - 1)
  let go !i !l
        | i > i1 = pure ()
        | otherwise = do
            t  <- unsafeRead out (i - w)
            tl <- unsafeRead out (i - w - 1)
            tr <- unsafeRead out (i - w + 1)
            s  <- unsafeRead out i
            let v = addPix32 s (f l t tl tr)
            unsafeWrite out i v
            go (i + 1) v
  go i0 l0

{-# INLINE vlPredict #-}
vlPredict :: Int -> Word32 -> Word32 -> Word32 -> Word32 -> Word32
vlPredict m l t tl tr = case m of
  0  -> 0xff000000
  1  -> l
  2  -> t
  3  -> tr
  4  -> tl
  5  -> avg2 (avg2 l tr) t
  6  -> avg2 l tl
  7  -> avg2 l t
  8  -> avg2 tl t
  9  -> avg2 t tr
  10 -> avg2 (avg2 l tl) (avg2 t tr)
  11 -> let d sh = abs (chan l sh - chan tl sh) - abs (chan t sh - chan tl sh)
        in if d 24 + d 16 + d 8 + d 0 <= 0 then t else l
  12 -> let f sh = clamp8 (chan l sh + chan t sh - chan tl sh)
        in pack32 (f 24) (f 16) (f 8) (f 0)
  13 -> let av = avg2 l t
            f sh = clamp8 (chan av sh + (chan av sh - chan tl sh) `quot` 2)
        in pack32 (f 24) (f 16) (f 8) (f 0)
  _  -> l

-- Cross-colour transform inverse: signed fixed-point green/red corrections.
vlInvColor :: Int -> UArray Int Word32 -> Int -> Int -> STUArray s Int Word32
           -> ST s ()
vlInvColor bits tiles w h out = forLoop 0 (h-1) $ \y -> do
  let row = y*w
      trow = (y `shiftR` bits) * tw
  -- One tile run at a time, its three signed multipliers decoded once.
  forLoop 0 (tw-1) $ \tx -> do
    let cte = tiles `unsafeAt` (trow + tx)
        g2r = s8 (chan cte 0); g2b = s8 (chan cte 8); r2b = s8 (chan cte 16)
        x0 = tx `shiftL` bits
        x1 = min (w-1) (((tx + 1) `shiftL` bits) - 1)
    forLoop (row + x0) (row + x1) $ \i -> do
      v <- unsafeRead out i
      let g  = s8 (chan v 8)
          r' = (chan v 16 + dlt g2r g) .&. 0xff
          b' = (chan v 0 + dlt g2b g + dlt r2b (s8 r')) .&. 0xff
      unsafeWrite out i
        ((v .&. 0xff00ff00) .|. (fromIntegral r' `shiftL` 16) .|. fromIntegral b')
  where tw = vlSub w bits
        s8 n = if n >= 128 then n - 256 else n
        dlt a c = (a * c) `shiftR` 5

-- Palette lookup, unbundling packed sub-byte indices when the palette is
-- small enough that several pixels share one green byte. The bundled image
-- occupies the front of the buffer, so it is expanded back to front: a
-- packed source index never exceeds the destination being written, and every
-- index already written is larger than any still to be read.
vlInvPalette :: UArray Int Word32 -> Int -> Int -> STUArray s Int Word32
             -> ST s ()
vlInvPalette pal w h out = go (h-1) (w-1)
  where
    n   = snd (bounds pal) + 1
    wb  = vlWidthBits n
    bpp = 8 `shiftR` wb
    pw  = vlSub w wb
    xm  = (1 `shiftL` wb) - 1
    im  = (1 `shiftL` bpp) - 1
    go !y !x
      | y < 0 = pure ()
      | x < 0 = go (y-1) (w-1)
      | otherwise = do
          packed <- unsafeRead out (y*pw + (x `shiftR` wb))
          let idx = (chan packed 8 `shiftR` ((x .&. xm) * bpp)) .&. im
          unsafeWrite out (y*w + x) (if idx < n then pal `unsafeAt` idx else 0)
          go y (x-1)

data VGroup = VGroup !VHuff !VHuff !VHuff !VHuff !VHuff

-- The entropy-coded pixels: optional colour cache, optional meta prefix-code
-- image (top level only), then per-pixel symbols: literal / back-reference /
-- cache hit. Writes the first @w*h@ words of @out@.
vlEntropyInto :: BS.ByteString -> VLSt s -> STRef s (Maybe String) -> Bool
              -> Int -> Int -> STUArray s Int Word32 -> ST s ()
vlEntropyInto bs st errR level0 w h out = do
  ccBit <- vlBits bs st 1
  cacheBits <- if ccBit == 1 then vlBits bs st 4 else pure 0
  when (ccBit == 1 && (cacheBits < 1 || cacheBits > 11)) $
    writeSTRef errR (Just "corrupt WebP (bad colour cache)")
  let cacheSize = if ccBit == 1 && cacheBits >= 1 && cacheBits <= 11
                    then 1 `shiftL` cacheBits else 0
  (metaBits, metaImg) <- if level0
    then do useMeta <- vlBits bs st 1
            if useMeta == 1
              then do mb <- (+2) <$> vlBits bs st 3
                      mi <- vlSubImage bs st errR (vlSub w mb) (vlSub h mb)
                      pure (mb, Just mi)
              else pure (0, Nothing)
    else pure (0, Nothing)
  let nGroups = case metaImg of
        Nothing -> 1
        Just mi -> 1 + maximum
                     (0 : [ fromIntegral ((v `shiftR` 8) .&. 0xffff) | v <- U.elems mi ])
      rc = vlReadCode bs st errR
  groups <- mapM (\_ -> VGroup <$> rc (256 + 24 + cacheSize) <*> rc 256
                               <*> rc 256 <*> rc 256 <*> rc 40) [1 .. nGroups]
  let garr = A.listArray (0, nGroups-1) groups :: Array Int VGroup
      g0 = garr A.! 0
      mtw = vlSub w metaBits
      total = w * h
      groupAt x y = case metaImg of
        Nothing -> g0
        Just mi ->
          let gi = fromIntegral ((mi `unsafeAt` ((y `shiftR` metaBits)*mtw
                                                 + (x `shiftR` metaBits))
                                   `shiftR` 8) .&. 0xffff)
          in if gi < nGroups then garr A.! gi else g0
  cache <- newArray (0, max 0 cacheSize) 0 :: ST s (STUArray s Int Word32)
  let insertC !px = when (cacheSize > 0) $
        unsafeWrite cache
          (fromIntegral ((0x1e35a7bd * px) `shiftR` (32 - cacheBits))) px
      bail m = writeSTRef errR (Just m)
      next !pos !x !y | x + 1 == w = loop (pos+1) 0 (y+1)
                      | otherwise  = loop (pos+1) (x+1) y
      loop !pos !x !y
        | pos >= total = pure ()
        | otherwise = do
            let !(VGroup gT rT bT aT dT) = groupAt x y
            s <- vlSym bs st gT
            if s < 0 then bail "corrupt WebP (bad prefix code)"
            else if s < 256 then do
              r <- vlSym bs st rT
              b <- vlSym bs st bT
              a <- vlSym bs st aT
              if r < 0 || b < 0 || a < 0
                then bail "corrupt WebP (bad prefix code)"
                else do let px = pack32 a r s b
                        unsafeWrite out pos px
                        insertC px
                        next pos x y
            else if s < 280 then do
              len <- vlPrefixVal bs st (s - 256)
              dc  <- vlSym bs st dT
              if dc < 0 || dc > 39 then bail "corrupt WebP (bad distance)"
              else do
                dv <- vlPrefixVal bs st dc
                let dist = vlPlaneDist w dv
                if dist > pos || len <= 0
                  then bail "corrupt WebP (bad back-reference)"
                  else do
                    let k = min len (total - pos)
                        copy !j | j >= k = pure ()
                                | otherwise = do
                                    v <- unsafeRead out (pos - dist + j)
                                    unsafeWrite out (pos + j) v
                                    insertC v
                                    copy (j + 1)
                    copy 0
                    let pos' = pos + k
                        x' = x + k
                    if x' < w then loop pos' x' y
                              else let (q, r) = pos' `quotRem` w in loop pos' r q
            else do
              let ci = s - 280
              if ci >= cacheSize then bail "corrupt WebP (bad cache index)"
              else do v <- unsafeRead cache ci
                      unsafeWrite out pos v
                      next pos x y
  err0 <- readSTRef errR
  when (err0 == Nothing) $ loop 0 0 0

-- A byte buffer zeroed only from index z on. PNG's output buffer: every
-- pixel is written by the row converters, so only the part the stream is
-- inflated into (which a short stream leaves zero-padded) needs clearing.
-- Zeroing the rest cost a pass over the whole image before decoding began.
newBytesZeroedFrom :: Int -> Int -> ST s (STUArray s Int Word8)
newBytesZeroedFrom n z = do
  arr@(STUArray _ _ _ marr) <- unsafeNewArray_ (0, max 0 (n - 1))
  let !(I# z#) = z; !(I# len#) = max 0 (n - z)
  ST $ \s -> case setByteArray# marr z# len# 0# s of s' -> (# s', () #)
  pure arr

newBytes :: Int -> ST s (STUArray s Int Word8)
newBytes n = newArray (0, max 0 (n - 1)) 0

-- memcpy between two 0-based byte buffers (STUArray indices are byte
-- offsets).
{-# INLINE copyBytesU8 #-}
copyBytesU8 :: STUArray s Int Word8 -> Int -> STUArray s Int Word8 -> Int -> Int -> ST s ()
copyBytesU8 (STUArray _ _ _ src#) (I# so#) (STUArray _ _ _ dst#) (I# do#) (I# n#) =
  ST $ \s# -> case copyMutableByteArray# src# so# dst# do# n# s# of s1# -> (# s1#, () #)

-- Shrink a byte buffer in place to its first n > 0 bytes (no copy).
shrinkBytes :: STUArray s Int Word8 -> Int -> ST s (STUArray s Int Word8)
shrinkBytes (STUArray _ _ _ marr) n@(I# n#) =
  ST $ \s -> case shrinkMutableByteArray# marr n# s of
               s' -> (# s', STUArray 0 (n - 1) n marr #)

-- A word view of a byte buffer. Its bounds are still the byte bounds, so it
-- is only ever accessed with 'unsafeRead'/'unsafeWrite' inside the first
-- quarter.
asWords :: STUArray s Int Word8 -> ST s (STUArray s Int Word32)
asWords = castSTUArray

-- LZ77 length/distance prefix values: 24 codes, low four literal.
{-# INLINE vlPrefixVal #-}
vlPrefixVal :: BS.ByteString -> VLSt s -> Int -> ST s Int
vlPrefixVal bs st code
  | code < 4 = pure (code + 1)
  | otherwise = do
      let eb = (code - 2) `shiftR` 1
      extra <- vlBits bs st eb
      pure (((2 + (code .&. 1)) `shiftL` eb) + extra + 1)

-- Map a distance prefix value to a linear pixel distance: the first 120
-- codes are a 2-D neighbourhood (see 'vlDistMap'), the rest are literal.
vlPlaneDist :: Int -> Int -> Int
vlPlaneDist w code
  | code > 120 = code - 120
  | otherwise  = let v  = vlDistMap ! (code - 1)
                     dy = v `shiftR` 4
                     dx = 8 - (v .&. 0xf)
                 in max 1 (dy * w + dx)

------------------------------------------------------------------------------
-- VP8 (WebP lossy): a single intra-only key frame (RFC 6386). A boolean
-- arithmetic decoder drives everything: the frame header, per-macroblock
-- intra modes, and the DCT token partitions. Reconstruction is intra
-- prediction + dequantise + 4x4 IDCT (plus a WHT for the luma DC plane),
-- followed by the in-loop deblocking filter and 4:2:0 chroma upsampling.
--
-- Everything up to the reconstructed planes is written from the RFC, which
-- is the format's specification and fixes its results exactly; mode numbers
-- and table layouts are the RFC's. The tables at the end of this module
-- ('vpCoeffProbs', 'vpCoeffUpdate', 'vpBModeProbs', 'vpDcQ', 'vpAcQ') are
-- the format's constants, reproduced from its sections 13.4, 13.5, 11.5 and
-- 14.1 (code components (c) 2010, 2011 Google Inc., BSD licence: see the
-- acknowledgements in @README.md@). Decoded output is compared with
-- libwebp's and is identical to it.

-- RFC 6386 section 13.3: the probability band of each scan position.
vpBands :: UArray Int Int
vpBands = U.listArray (0,15) [0,1,2,3,6,4,5,6,6,6,6,6,6,6,6,7]

vpZigzag :: UArray Int Int
vpZigzag = U.listArray (0,15) [0,1,4,8,5,2,3,6,9,12,13,10,7,11,14,15]

-- Extra-bit probabilities for the large-coefficient categories 3..6, flat:
-- category k's run is [vpCatStart!k, vpCatStart!(k+1)).
vpCatProbs, vpCatStart :: UArray Int Int
vpCatProbs = U.listArray (0, 22)
  [ 173,148,140
  , 176,155,140,135
  , 180,157,141,134,130
  , 254,254,243,230,196,177,153,140,133,130,129 ]
vpCatStart = U.listArray (0, 4) [0, 3, 7, 12, 23]

-- Boolean arithmetic decoder: RFC 6386 section 7.3's, with its @value@
-- widened from two bytes to a 64-bit window. The RFC keeps the byte being
-- compared with the split on top of @value@ and shifts new bits in from
-- below, one doubling of the range at a time; here the window is kept the
-- same way round (the compared byte is its top byte), the doublings a
-- decision needs are counted and done as one shift, and input is taken
-- seven bytes at a time whenever fewer than eight valid bits remain. The
-- split, the comparison and the two outcomes are the RFC's own. State lives
-- in an unboxed array: 0 byte position, 1 the window, 2 how many of its top
-- bits are valid, 3 the range (128..255). Reads past the end of the
-- partition yield zero bytes, as the format prescribes.
data VPBool s = VPBool !BS.ByteString !Int !(STUArray s Int Int)
                       -- buffer, end, state

vpNewBool :: BS.ByteString -> Int -> Int -> ST s (VPBool s)
vpNewBool bs off len = do
  let end = min (BS.length bs) (max off (off + len))
  st <- newArray (0, 3) 0
  unsafeWrite st 0 off
  unsafeWrite st 3 255
  pure (VPBool bs end st)

-- Top the window up with the next seven bytes. It holds fewer than eight
-- valid bits whenever this runs, and the bits below them are zero, so the
-- new bytes are or-ed in directly beneath.
vpRefill :: BS.ByteString -> Int -> STUArray s Int Int -> ST s ()
vpRefill bs end st = do
  pos   <- unsafeRead st 0
  win   <- unsafeRead st 1
  valid <- unsafeRead st 2
  let byte i | i >= 0 && i < end = fromIntegral (BSU.unsafeIndex bs i) :: Int
             | otherwise = 0
      fast i = fromIntegral (BSU.unsafeIndex bs (pos + i)) :: Int
      seven | pos >= 0 && pos + 7 <= end =
                (fast 0 `shiftL` 48) .|. (fast 1 `shiftL` 40) .|. (fast 2 `shiftL` 32)
                .|. (fast 3 `shiftL` 24) .|. (fast 4 `shiftL` 16) .|. (fast 5 `shiftL` 8) .|. fast 6
            | otherwise = foldl (\acc i -> (acc `shiftL` 8) .|. byte (pos + i)) 0 [0 .. 6]
  unsafeWrite st 1 (win .|. (seven `shiftL` (8 - valid)))
  unsafeWrite st 2 (valid + 56)
  unsafeWrite st 0 (pos + 7)

-- One exit, with the bit and the new range/window picked as pure values:
-- two monadic exits let case-of-case copy each call site's continuation into
-- both, and this is inlined at every token, which multiplied the frame
-- decoder's code size many times over.
{-# INLINE vpGetBool #-}
vpGetBool :: VPBool s -> Int -> ST s Int
vpGetBool (VPBool bs end st) prob = do
  valid0 <- unsafeRead st 2
  when (valid0 < 8) $ vpRefill bs end st
  win   <- unsafeRead st 1
  valid <- unsafeRead st 2
  rng   <- unsafeRead st 3
  let split = 1 + (((rng - 1) * prob) `shiftR` 8)
      big   = split `shiftL` 56                -- the split against the window's top byte
      bit   = if (fromIntegral win :: Word) >= fromIntegral big then 1 else 0
      r     = if bit == 1 then rng - split else split
      -- Doublings that bring range r (1..255) back to at least 128.
      sh    = countLeadingZeros r - (finiteBitSize r - 8)
  unsafeWrite st 1 ((win - big * bit) `shiftL` sh)
  unsafeWrite st 2 (valid - sh)
  unsafeWrite st 3 (r `shiftL` sh)
  pure bit

vpFlag :: VPBool s -> ST s Int
vpFlag bd = vpGetBool bd 128

-- An n-bit unsigned literal, most significant bit first.
vpLit :: VPBool s -> Int -> ST s Int
vpLit bd n = foldM (\acc _ -> do b <- vpFlag bd; pure (acc*2 + b)) 0 [1..n]

-- A flagged, sign-and-magnitude delta (0 when the flag is clear).
vpFlagged :: VPBool s -> Int -> ST s Int
vpFlagged bd n = do
  f <- vpFlag bd
  if f == 0 then pure 0 else do
    v <- vpLit bd n
    s <- vpFlag bd
    pure (if s == 1 then negate v else v)

-- Frame dimensions from the uncompressed 10-byte VP8 frame header.
vp8Dims :: BS.ByteString -> Either String (Int, Int)
vp8Dims bs = do
  when' (BS.length bs < 10) "truncated WebP lossy data"
  when' (le24 bs 0 .&. 1 /= 0) "WebP lossy frame is not a key frame"
  when' (not (at bs 3 == 0x9d && at bs 4 == 0x01 && at bs 5 == 0x2a))
        "corrupt WebP (bad VP8 start code)"
  pure (le16 bs 6 .&. 0x3fff, le16 bs 8 .&. 0x3fff)

decodeVP8 :: BS.ByteString -> Maybe (UArray Int Word8) -> Either String Image
decodeVP8 bs malpha = do
  (w, h) <- vp8Dims bs
  checkDims w h
  let part0 = le24 bs 0 `shiftR` 5
  when' (part0 <= 0 || 10 + part0 > BS.length bs) "truncated WebP lossy data"
  let (yP, uP, vP) = runST (vpDecodeFrame bs part0 w h)
      mbW = (w + 15) `div` 16
  pure (vpToImage w h (mbW*16) (mbW*8) yP uP vP malpha)

-- The whole frame decode: header, modes, residuals+reconstruction, filter.
vpDecodeFrame :: BS.ByteString -> Int -> Int -> Int
              -> ST s (UArray Int Word8, UArray Int Word8, UArray Int Word8)
vpDecodeFrame bs part0 w h = do
  let mbW = (w + 15) `div` 16
      mbH = (h + 15) `div` 16
      yW = mbW*16; yH = mbH*16
      cW = mbW*8;  cH = mbH*8
      nMB = mbW * mbH
  bd0 <- vpNewBool bs 10 part0

  -- Frame header ------------------------------------------------------------
  _colourSpace <- vpFlag bd0
  _clamping    <- vpFlag bd0
  -- Segmentation.
  segEnabled <- vpFlag bd0
  (segUpdMap, segAbs, segQ, segLf, segProbs) <-
    if segEnabled == 1
      then do
        updMap  <- vpFlag bd0
        updData <- vpFlag bd0
        (sAbs, sq, sl) <-
          if updData == 1
            then do sAbs <- vpFlag bd0
                    sq <- mapM (const (vpFlagged bd0 7)) [1..4::Int]
                    sl <- mapM (const (vpFlagged bd0 6)) [1..4::Int]
                    pure (sAbs, sq, sl)
            else pure (0, [0,0,0,0], [0,0,0,0])
        probs <- if updMap == 1
                   then mapM (\_ -> do f <- vpFlag bd0
                                       if f == 1 then vpLit bd0 8 else pure 255)
                             [1..3::Int]
                   else pure [255,255,255]
        pure (updMap, sAbs, sq, sl, probs)
      else pure (0, 0, [0,0,0,0], [0,0,0,0], [255,255,255])
  -- Loop filter.
  fSimple <- vpFlag bd0
  fLevel  <- vpLit bd0 6
  fSharp  <- vpLit bd0 3
  lfDelta <- vpFlag bd0
  (refDelta0, modeDelta0) <-
    if lfDelta == 1
      then do upd <- vpFlag bd0
              if upd == 1
                then do rs <- mapM (const (vpFlagged bd0 6)) [1..4::Int]
                        ms <- mapM (const (vpFlagged bd0 6)) [1..4::Int]
                        pure (head rs, head ms)
                else pure (0, 0)
      else pure (0, 0)
  -- Token partitions.
  nPartsL2 <- vpLit bd0 2
  let nParts = 1 `shiftL` nPartsL2
      sizesOff = 10 + part0
      dataOff  = sizesOff + 3*(nParts-1)
      fileLen  = BS.length bs
      partAt i off
        | i >= nParts = []
        | i == nParts - 1 = [(off, max 0 (fileLen - off))]
        | otherwise =
            let sz = if sizesOff + 3*i + 3 <= fileLen then le24 bs (sizesOff + 3*i) else 0
            in (off, sz) : partAt (i+1) (off + sz)
      parts = partAt 0 dataOff
  partBds <- mapM (\(o,n) -> vpNewBool bs o n) parts
  let partArr = A.listArray (0, nParts-1) partBds
  -- Quantisers.
  qBase  <- vpLit bd0 7
  qYdc   <- vpFlagged bd0 4
  qY2dc  <- vpFlagged bd0 4
  qY2ac  <- vpFlagged bd0 4
  qUVdc  <- vpFlagged bd0 4
  qUVac  <- vpFlagged bd0 4
  let dcq i = vpDcQ ! clampI 0 127 i
      acq i = vpAcQ ! clampI 0 127 i
      segQIndex s | segEnabled == 1 = clampI 0 127 (if segAbs == 1 then segQ !! s
                                                    else qBase + segQ !! s)
                  | otherwise = qBase
      quants = A.listArray (0, 3)
        [ let q = segQIndex s
          in ( dcq (q + qYdc), acq q
             , dcq (q + qY2dc) * 2, max 8 (acq (q + qY2ac) * 155 `div` 100)
             , min 132 (dcq (q + qUVdc)), acq (q + qUVac) )
        | s <- [0..3] ] :: Array Int (Int,Int,Int,Int,Int,Int)
  -- Coefficient probabilities (defaults, then per-frame updates).
  _refreshEntropy <- vpFlag bd0
  probs <- newArray (0, 1055) 0 :: ST s (STUArray s Int Int)
  forLoop 0 1055 $ \i -> writeArray probs i (vpCoeffProbs ! i)
  forLoop 0 1055 $ \i -> do
    u <- vpGetBool bd0 (vpCoeffUpdate ! i)
    when (u == 1) $ writeArray probs i =<< vpLit bd0 8
  useSkip  <- vpFlag bd0
  skipProb <- if useSkip == 1 then vpLit bd0 8 else pure 0

  -- Pass A: per-MB modes (rest of the first partition) -----------------------
  segIds  <- newArray (0, max 0 (nMB-1)) 0    :: ST s (STUArray s Int Int)
  skips   <- newArray (0, max 0 (nMB-1)) 0    :: ST s (STUArray s Int Int)
  ymodes  <- newArray (0, max 0 (nMB-1)) 0    :: ST s (STUArray s Int Int)
  uvmodes <- newArray (0, max 0 (nMB-1)) 0    :: ST s (STUArray s Int Int)
  bmodes  <- newArray (0, max 0 (nMB*16-1)) 0 :: ST s (STUArray s Int Int)
  aboveB  <- newArray (0, max 0 (mbW*4-1)) 0  :: ST s (STUArray s Int Int)
  leftB   <- newArray (0, 3) 0                :: ST s (STUArray s Int Int)
  let spr k = segProbs !! k
  forLoop (0) (mbH-1) $ \mby -> do
    forLoop 0 3 $ \i -> writeArray leftB i 0
    forLoop (0) (mbW-1) $ \mbx -> do
      let mi = mby*mbW + mbx
      when (segUpdMap == 1) $ do
        b0 <- vpGetBool bd0 (spr 0)
        s  <- if b0 == 0 then do b <- vpGetBool bd0 (spr 1); pure b
                         else do b <- vpGetBool bd0 (spr 2); pure (2 + b)
        writeArray segIds mi s
      when (useSkip == 1) $ writeArray skips mi =<< vpGetBool bd0 skipProb
      -- Key-frame luma mode (fixed probabilities).
      b145 <- vpGetBool bd0 145
      ym <- if b145 == 0 then pure 4 else do          -- 4 = B_PRED
              b156 <- vpGetBool bd0 156
              if b156 == 0
                then do b163 <- vpGetBool bd0 163
                        pure (if b163 == 0 then 0 else 1)   -- DC / V
                else do b128 <- vpGetBool bd0 128
                        pure (if b128 == 0 then 2 else 3)   -- H / TM
      writeArray ymodes mi ym
      if ym == 4
        then forLoop 0 15 $ \j -> do
               let r = j `shiftR` 2; c = j .&. 3
               a <- if r == 0 then rdI aboveB (mbx*4 + c)
                              else rdI bmodes (mi*16 + j - 4)
               l <- if c == 0 then rdI leftB r
                              else rdI bmodes (mi*16 + j - 1)
               m <- vpReadBMode bd0 ((a*10 + l)*9)
               writeArray bmodes (mi*16 + j) m
               when (r == 3) $ writeArray aboveB (mbx*4 + c) m
               when (c == 3) $ writeArray leftB r m
        else do
          -- Implied sub-modes give the neighbours' contexts.
          let imp = case ym of 0 -> 0; 1 -> 2; 2 -> 3; _ -> 1
          forLoop 0 15 $ \j -> writeArray bmodes (mi*16 + j) imp
          forLoop 0 3 $ \i -> do writeArray aboveB (mbx*4 + i) imp
                                 writeArray leftB i imp
      -- Chroma mode.
      b142 <- vpGetBool bd0 142
      uvm <- if b142 == 0 then pure 0 else do
               b114 <- vpGetBool bd0 114
               if b114 == 0 then pure 1 else do
                 b183 <- vpGetBool bd0 183
                 pure (if b183 == 0 then 2 else 3)
      writeArray uvmodes mi uvm

  -- Pass B: residuals + reconstruction ---------------------------------------
  yPl <- newArray (0, max 0 (yW*yH-1)) 0 :: ST s (STUArray s Int Word8)
  uPl <- newArray (0, max 0 (cW*cH-1)) 0 :: ST s (STUArray s Int Word8)
  vPl <- newArray (0, max 0 (cW*cH-1)) 0 :: ST s (STUArray s Int Word8)
  coeffs  <- newArray (0, 25*16-1) 0 :: ST s (STUArray s Int Int)
  nCoefs  <- newArray (0, 24) 0      :: ST s (STUArray s Int Int)
  aboveNZ <- newArray (0, max 0 (mbW*9-1)) 0 :: ST s (STUArray s Int Int)
  leftNZ  <- newArray (0, 8) 0               :: ST s (STUArray s Int Int)
  fLevels <- newArray (0, max 0 (nMB-1)) 0   :: ST s (STUArray s Int Int)
  fInner  <- newArray (0, max 0 (nMB-1)) 0   :: ST s (STUArray s Int Int)
  tmp16   <- newArray (0, 15) 0              :: ST s (STUArray s Int Int)
  edge    <- newArray (0, 12) 0              :: ST s (STUArray s Int Int)
  trMB    <- newArray (0, 3) 0               :: ST s (STUArray s Int Int)

  forLoop (0) (mbH-1) $ \mby -> do
    forLoop 0 8 $ \i -> writeArray leftNZ i 0
    forLoop (0) (mbW-1) $ \mbx -> do
      let mi = mby*mbW + mbx
          bd = partArr A.! (mby `mod` nParts)
      ym   <- rdI ymodes mi
      uvm  <- rdI uvmodes mi
      seg  <- rdI segIds mi
      skip <- rdI skips mi
      let hasY2 = ym /= 4
          (y1dc, y1ac, y2dc, y2ac, uvdc, uvac) = quants A.! seg
      forLoop (0) (25*16-1) $ \i -> writeArray coeffs i 0
      forLoop 0 24 $ \i -> writeArray nCoefs i 0
      hasCoeff <-
        if skip == 1
          then do
            forLoop 0 3 $ \i -> do writeArray aboveNZ (mbx*9 + i) 0
                                   writeArray leftNZ i 0
            forLoop 4 7 $ \i -> do writeArray aboveNZ (mbx*9 + i) 0
                                   writeArray leftNZ i 0
            when hasY2 $ do writeArray aboveNZ (mbx*9 + 8) 0
                            writeArray leftNZ 8 0
            pure False
          else do
            -- Y2 (luma DC) block.
            (firstY, tyY, dcNz) <-
              if hasY2
                then do
                  aY2 <- rdI aboveNZ (mbx*9 + 8)
                  lY2 <- rdI leftNZ 8
                  vpBlockCoeffs bd probs 1 (aY2 + lY2) 0 (y2dc, y2ac) coeffs (24*16)
                                nCoefs 24
                  n <- rdI nCoefs 24
                  writeArray aboveNZ (mbx*9 + 8) (if n > 0 then 1 else 0)
                  writeArray leftNZ 8 (if n > 0 then 1 else 0)
                  -- Inverse WHT scatters the DC values into the 16 Y blocks.
                  nz <- vpWhtScatter tmp16 coeffs (24*16)
                  pure (1, 0, nz)
                else pure (0, 3, False)
            -- Y blocks.
            let anyBlocks lo hi body = go lo False
                  where go !b !acc | b > hi = pure acc
                                   | otherwise = do nz <- body b; go (b + 1) (acc || nz)
            yNz <- anyBlocks 0 15 (\b -> do
                     let bx = b .&. 3; by = b `shiftR` 2
                     aN <- rdI aboveNZ (mbx*9 + bx)
                     lN <- rdI leftNZ by
                     vpBlockCoeffs bd probs tyY (aN + lN) firstY (y1dc, y1ac)
                                   coeffs (b*16) nCoefs b
                     n <- rdI nCoefs b
                     let nz = if n > firstY then 1 else 0
                     writeArray aboveNZ (mbx*9 + bx) nz
                     writeArray leftNZ by nz
                     pure (nz == 1))
            -- Chroma blocks (U then V).
            uvNz <- anyBlocks 16 23 (\b -> do
                     let j = b - 16
                         pl = j `shiftR` 2         -- 0 = U, 1 = V
                         bx = j .&. 1; by = (j `shiftR` 1) .&. 1
                         ni = 4 + pl*2
                     aN <- rdI aboveNZ (mbx*9 + ni + bx)
                     lN <- rdI leftNZ (ni + by)
                     vpBlockCoeffs bd probs 2 (aN + lN) 0 (uvdc, uvac)
                                   coeffs (b*16) nCoefs b
                     n <- rdI nCoefs b
                     let nz = if n > 0 then 1 else 0
                     writeArray aboveNZ (mbx*9 + ni + bx) nz
                     writeArray leftNZ (ni + by) nz
                     pure (nz == 1))
            pure (yNz || uvNz || dcNz)
      -- Reconstruction.
      let x0 = mbx*16; y0 = mby*16
          idctIf pl pw px py b = do
            n  <- rdI nCoefs b
            dc <- rdI coeffs (b*16)
            if n > 1 then vpIdctAdd tmp16 pl pw px py coeffs (b*16)
            else when (dc /= 0) $ vpIdctDcAdd pl pw px py dc
      if ym == 4
        then do
          -- Above-MB-row pixels right of this MB: every right-column
          -- subblock's top-right predictor (the format's rule).
          forLoop 0 3 $ \i -> vpRd yPl yW (x0 + 16 + i) (y0 - 1) >>= writeArray trMB i
          forLoop 0 15 $ \j -> do
            let r = j `shiftR` 2; c = j .&. 3
                bx = x0 + c*4; by = y0 + r*4
            m <- rdI bmodes (mi*16 + j)
            vpRd yPl yW (bx-1) (by-1) >>= unsafeWrite edge 4
            forLoop 0 3 $ \i -> do
              vpRd yPl yW (bx+i) (by-1) >>= unsafeWrite edge (5+i)
              vpRd yPl yW (bx-1) (by+i) >>= unsafeWrite edge (3-i)
              if c == 3 then unsafeRead trMB i >>= unsafeWrite edge (9+i)
                        else vpRd yPl yW (bx+4+i) (by-1) >>= unsafeWrite edge (9+i)
            vpPredB edge yPl yW bx by m
            idctIf yPl yW bx by j
        else do
          vpPredBlock yPl yW x0 y0 16 ym
          forLoop 0 15 $ \j ->
            idctIf yPl yW (x0 + (j .&. 3)*4) (y0 + (j `shiftR` 2)*4) j
      let cx0 = mbx*8; cy0 = mby*8
      vpPredBlock uPl cW cx0 cy0 8 uvm
      forLoop 16 19 $ \b -> do
        let j = b - 16
        idctIf uPl cW (cx0 + (j .&. 1)*4) (cy0 + ((j `shiftR` 1) .&. 1)*4) b
      vpPredBlock vPl cW cx0 cy0 8 uvm
      forLoop 20 23 $ \b -> do
        let j = b - 20
        idctIf vPl cW (cx0 + (j .&. 1)*4) (cy0 + ((j `shiftR` 1) .&. 1)*4) b
      -- Loop-filter strength for this MB.
      let lvl0 = if segEnabled == 1
                   then clampI 0 63 (if segAbs == 1 then segLf !! seg
                                     else fLevel + segLf !! seg)
                   else fLevel
          lvl1 = if lfDelta == 1
                   then clampI 0 63 (lvl0 + refDelta0
                                     + (if ym == 4 then modeDelta0 else 0))
                   else lvl0
      writeArray fLevels mi lvl1
      writeArray fInner mi (if ym == 4 || hasCoeff then 1 else 0)

  -- In-loop deblocking filter -------------------------------------------------
  when (fLevel > 0 && fSimple <= 1) $                    -- 0 = normal, 1 = simple
    vpFilterFrame yPl uPl vPl yW cW mbW mbH fLevels fInner fSharp (fSimple == 1)
  -- Nothing writes the planes after this point, so they need no copy.
  yF <- unsafeFreeze yPl
  uF <- unsafeFreeze uPl
  vF <- unsafeFreeze vPl
  pure (yF, uF, vF)

rdI :: STUArray s Int Int -> Int -> ST s Int
rdI = readArray

-- Key-frame 4x4 sub-mode, context-coded against the above/left sub-modes
-- (RFC 6386 section 11.2: @bmode_tree@ walked with @kf_bmode_prob[A][L]@).
-- Modes are numbered as the RFC's @intra_bmode@ enum, 0..9 = DC TM VE HE LD
-- RD VR VL HD HU, which is also how 'vpBModeProbs' is indexed.
vpReadBMode :: VPBool s -> Int -> ST s Int
vpReadBMode bd base = do
  let pr i = vpGetBool bd (vpBModeProbs ! (base + i))
  b0 <- pr 0
  if b0 == 0 then pure 0 else do
    b1 <- pr 1
    if b1 == 0 then pure 1 else do
      b2 <- pr 2
      if b2 == 0 then pure 2 else do
        b3 <- pr 3
        if b3 == 0
          then do b4 <- pr 4
                  if b4 == 0 then pure 3
                  else do b5 <- pr 5; pure (if b5 == 0 then 5 else 6)
          else do b6 <- pr 6
                  if b6 == 0 then pure 4
                  else do b7 <- pr 7
                          if b7 == 0 then pure 7
                          else do b8 <- pr 8; pure (if b8 == 0 then 8 else 9)

-- Decode one 4x4 block's DCT tokens into dequantised coefficients (natural
-- order via the zig-zag); returns the position the scan stopped at.
-- The scan position the block stopped at is written to @res!ri@ rather than
-- returned: a non-inlined 'ST' function boxes an 'Int' result on every call.
-- The token loop is a local function called only in tail position, so it
-- compiles to a join point and allocates nothing. (Carrying the decoder
-- state in loop arguments instead of the state array was tried: no faster,
-- and its continuations did not all become join points.)
vpBlockCoeffs :: VPBool s -> STUArray s Int Int -> Int -> Int -> Int
              -> (Int, Int) -> STUArray s Int Int -> Int
              -> STUArray s Int Int -> Int -> ST s ()
vpBlockCoeffs bd probs ty ctx0 first (dqDc, dqAc) out boff res ri =
  loop True first (vpPIdx ty first ctx0)
  where
    -- @mayEob@ is False straight after a zero token, which the format
    -- follows without an end-of-block check.
    loop !mayEob !n !p = do
      let prB i = do pv <- unsafeRead probs (p + i); vpGetBool bd pv
      e <- if mayEob then prB 0 else pure 1
      if e == 0 then unsafeWrite res ri n else do
        z <- prB 1
        if z == 0
          then do
            let n1 = n + 1
            if n1 == 16 then unsafeWrite res ri 16
                        else loop False n1 (vpPIdx ty n1 0)
          else do
            one <- prB 2
            v <- if one == 0 then pure 1 else vpLargeValue bd probs p
            sgn <- vpFlag bd
            let v' = if sgn == 1 then negate v else v
                dq = if n > 0 then dqAc else dqDc
            unsafeWrite out (boff + vpZigzag `unsafeAt` n) (v' * dq)
            let n1 = n + 1
            if n1 >= 16 then unsafeWrite res ri 16
                        else loop True n1 (vpPIdx ty n1 (if one == 0 then 1 else 2))

-- Probability-row index for a token at scan position @n@ in context @ctx@.
{-# INLINE vpPIdx #-}
vpPIdx :: Int -> Int -> Int -> Int
vpPIdx ty n ctx = ((ty*8 + vpBands `unsafeAt` n)*3 + ctx)*11

-- Coefficient magnitudes above 4: category trees with fixed extra-bit probs.
vpLargeValue :: VPBool s -> STUArray s Int Int -> Int -> ST s Int
vpLargeValue bd probs p = do
  let prB i = do pv <- rdI probs (p + i); vpGetBool bd pv
  b3 <- prB 3
  if b3 == 0
    then do b4 <- prB 4
            if b4 == 0 then pure 2
                       else do b5 <- prB 5; pure (3 + b5)
    else do
      b6 <- prB 6
      if b6 == 0
        then do b7 <- prB 7
                if b7 == 0
                  then do e <- vpGetBool bd 159; pure (5 + e)
                  else do e1 <- vpGetBool bd 165
                          e0 <- vpGetBool bd 145
                          pure (7 + 2*e1 + e0)
        else do
          bit1 <- prB 8
          bit0 <- prB (9 + bit1)
          let cat = 2*bit1 + bit0
              lo = vpCatStart `unsafeAt` cat
              hi = vpCatStart `unsafeAt` (cat + 1)
              extra !k !acc | k >= hi = pure acc
                            | otherwise = do
                                b <- vpGetBool bd (vpCatProbs `unsafeAt` k)
                                extra (k + 1) (2*acc + b)
          v <- extra lo 0
          pure (v + 3 + (8 `shiftL` cat))

-- The exact integer 4x4 inverse DCT (RFC 6386 section 14.4), added onto the
-- prediction already in the plane. Columns go through a 16-entry scratch
-- buffer; rows are written straight into the plane.
vpIdctAdd :: STUArray s Int Int -> STUArray s Int Word8 -> Int -> Int -> Int
          -> STUArray s Int Int -> Int -> ST s ()
vpIdctAdd tmp pl pw px py coeffs boff = do
  forLoop 0 3 $ \i -> do
    i0  <- unsafeRead coeffs (boff + i)
    i4  <- unsafeRead coeffs (boff + i + 4)
    i8  <- unsafeRead coeffs (boff + i + 8)
    i12 <- unsafeRead coeffs (boff + i + 12)
    let a1 = i0 + i8; b1 = i0 - i8
        c1 = vpM2 i4 - vpM1 i12
        d1 = vpM1 i4 + vpM2 i12
    unsafeWrite tmp i        (a1 + d1)
    unsafeWrite tmp (4 + i)  (b1 + c1)
    unsafeWrite tmp (8 + i)  (b1 - c1)
    unsafeWrite tmp (12 + i) (a1 - d1)
  forLoop 0 3 $ \r -> do
    t0 <- unsafeRead tmp (r*4)
    t1 <- unsafeRead tmp (r*4 + 1)
    t2 <- unsafeRead tmp (r*4 + 2)
    t3 <- unsafeRead tmp (r*4 + 3)
    let a1 = t0 + t2; b1 = t0 - t2
        c1 = vpM2 t1 - vpM1 t3
        d1 = vpM1 t1 + vpM2 t3
        o = (py + r)*pw + px
    vpAddPx pl o       ((a1 + d1 + 4) `shiftR` 3)
    vpAddPx pl (o + 1) ((b1 + c1 + 4) `shiftR` 3)
    vpAddPx pl (o + 2) ((b1 - c1 + 4) `shiftR` 3)
    vpAddPx pl (o + 3) ((a1 - d1 + 4) `shiftR` 3)

-- The same transform when only the DC coefficient can be non-zero: every
-- column but the first is zero, so all sixteen outputs are (dc + 4) >> 3.
vpIdctDcAdd :: STUArray s Int Word8 -> Int -> Int -> Int -> Int -> ST s ()
vpIdctDcAdd pl pw px py dc = do
  let d = (dc + 4) `shiftR` 3
  forLoop 0 3 $ \r -> do
    let o = (py + r)*pw + px
    vpAddPx pl o d; vpAddPx pl (o + 1) d; vpAddPx pl (o + 2) d; vpAddPx pl (o + 3) d

{-# INLINE vpM1 #-}
vpM1, vpM2 :: Int -> Int
vpM1 x = x + ((x * 20091) `shiftR` 16)
{-# INLINE vpM2 #-}
vpM2 x = (x * 35468) `shiftR` 16

{-# INLINE vpAddPx #-}
vpAddPx :: STUArray s Int Word8 -> Int -> Int -> ST s ()
vpAddPx pl o d = do
  old <- unsafeRead pl o
  unsafeWrite pl o (fromIntegral (clamp8 (fromIntegral old + d)))

-- Inverse Walsh-Hadamard transform for the luma DC plane (section 14.3):
-- reads the Y2 block at @boff@ and scatters one DC value into each of the
-- sixteen Y blocks' coefficient 0. Returns whether any of them is non-zero.
vpWhtScatter :: STUArray s Int Int -> STUArray s Int Int -> Int -> ST s Bool
vpWhtScatter tmp coeffs boff = do
  forLoop 0 3 $ \i -> do
    i0  <- unsafeRead coeffs (boff + i)
    i4  <- unsafeRead coeffs (boff + i + 4)
    i8  <- unsafeRead coeffs (boff + i + 8)
    i12 <- unsafeRead coeffs (boff + i + 12)
    let a1 = i0 + i12; b1 = i4 + i8
        c1 = i4 - i8;  d1 = i0 - i12
    unsafeWrite tmp i        (a1 + b1)
    unsafeWrite tmp (4 + i)  (c1 + d1)
    unsafeWrite tmp (8 + i)  (a1 - b1)
    unsafeWrite tmp (12 + i) (d1 - c1)
  let row !r !nz
        | r > 3 = pure nz
        | otherwise = do
            t0 <- unsafeRead tmp (r*4)
            t1 <- unsafeRead tmp (r*4 + 1)
            t2 <- unsafeRead tmp (r*4 + 2)
            t3 <- unsafeRead tmp (r*4 + 3)
            let a1 = t0 + t3; b1 = t1 + t2
                c1 = t1 - t2; d1 = t0 - t3
                v0 = (a1 + b1 + 3) `shiftR` 3
                v1 = (c1 + d1 + 3) `shiftR` 3
                v2 = (a1 - b1 + 3) `shiftR` 3
                v3 = (d1 - c1 + 3) `shiftR` 3
                b = r*4
            unsafeWrite coeffs (b*16)       v0
            unsafeWrite coeffs ((b+1)*16)   v1
            unsafeWrite coeffs ((b+2)*16)   v2
            unsafeWrite coeffs ((b+3)*16)   v3
            row (r + 1) (nz || v0 /= 0 || v1 /= 0 || v2 /= 0 || v3 /= 0)
  row 0 False

-- A reconstructed sample with the frame-border rules: the row above the
-- frame reads 127, the column left of it 129, and reads past the right edge
-- clamp to the last column. A top-level INLINE function rather than a
-- closure, which would box every sample it returned.
{-# INLINE vpRd #-}
vpRd :: STUArray s Int Word8 -> Int -> Int -> Int -> ST s Int
vpRd pl pw x y
  | y < 0     = pure 127
  | x < 0     = pure 129
  | otherwise = fromIntegral <$> unsafeRead pl (y*pw + min x (pw-1))

-- Whole-block intra prediction (16x16 luma or 8x8 chroma): DC / V / H / TM.
vpPredBlock :: STUArray s Int Word8 -> Int
            -> Int -> Int -> Int -> Int -> ST s ()
vpPredBlock pl pw x0 y0 sz mode = case mode of
  0 -> do
    let hasA = y0 > 0; hasL = x0 > 0
        lg = if sz == 16 then 4 else 3
        sumOf f = let go !i !acc | i >= sz = pure acc
                                 | otherwise = do v <- f i; go (i + 1) (acc + v)
                  in go 0 0
    a <- if hasA then sumOf (\i -> vpRd pl pw (x0+i) (y0-1)) else pure 0
    l <- if hasL then sumOf (\i -> vpRd pl pw (x0-1) (y0+i)) else pure 0
    let v | hasA && hasL = (a + l + sz) `shiftR` (lg + 1)
          | hasA         = (a + sz `div` 2) `shiftR` lg
          | hasL         = (l + sz `div` 2) `shiftR` lg
          | otherwise    = 128
        v8 = fromIntegral v :: Word8
    forLoop 0 (sz-1) $ \y -> do
      let o = (y0+y)*pw + x0
      forLoop 0 (sz-1) $ \x -> unsafeWrite pl (o + x) v8
  1 -> forLoop 0 (sz-1) $ \x -> do
         v <- vpRd pl pw (x0+x) (y0-1)
         let v8 = fromIntegral v :: Word8
         forLoop 0 (sz-1) $ \y -> unsafeWrite pl ((y0+y)*pw + x0+x) v8
  2 -> forLoop 0 (sz-1) $ \y -> do
         v <- vpRd pl pw (x0-1) (y0+y)
         let v8 = fromIntegral v :: Word8
             o = (y0+y)*pw + x0
         forLoop 0 (sz-1) $ \x -> unsafeWrite pl (o + x) v8
  _ -> do
    p <- vpRd pl pw (x0-1) (y0-1)
    forLoop 0 (sz-1) $ \y -> do
      lv <- vpRd pl pw (x0-1) (y0+y)
      let o = (y0+y)*pw + x0
      forLoop 0 (sz-1) $ \x -> do
        av <- vpRd pl pw (x0+x) (y0-1)
        unsafeWrite pl (o + x) (fromIntegral (clamp8 (lv + av - p)))

-- 4x4 luma sub-block prediction: the ten B_* modes (section 12.3). The
-- thirteen edge pixels are in @edge@: 0..3 the left column bottom-up
-- (L3 L2 L1 L0), 4 the corner, 5..8 the row above, 9..12 above-right.
vpPredB :: STUArray s Int Int -> STUArray s Int Word8 -> Int -> Int -> Int -> Int
        -> ST s ()
-- The mode is dispatched once per block, each case its own copy of the
-- sample loop (via the inlined 'vpPredBRun'), and B_DC's eight-sample sum is
-- taken once rather than per sample (its average of bytes needs no clamp).
vpPredB edge pl pw x0 y0 mode = case mode of
  0 -> do
    a <- vpE edge 0; b <- vpE edge 1; c <- vpE edge 2; d <- vpE edge 3
    e <- vpE edge 5; f <- vpE edge 6; g <- vpE edge 7; h <- vpE edge 8
    let v = fromIntegral ((a+b+c+d+e+f+g+h+4) `shiftR` 3)
    forLoop 0 15 $ \k -> unsafeWrite pl ((y0+(k `shiftR` 2))*pw + x0 + (k .&. 3)) v
  1 -> vpPredBRun edge pl pw x0 y0 1
  2 -> vpPredBRun edge pl pw x0 y0 2
  3 -> vpPredBRun edge pl pw x0 y0 3
  4 -> vpPredBRun edge pl pw x0 y0 4
  5 -> vpPredBRun edge pl pw x0 y0 5
  6 -> vpPredBRun edge pl pw x0 y0 6
  7 -> vpPredBRun edge pl pw x0 y0 7
  8 -> vpPredBRun edge pl pw x0 y0 8
  _ -> vpPredBRun edge pl pw x0 y0 9

-- One flat loop over the sixteen samples: nested inside another loop's body
-- the inner counter was compiled boxed, one 'I#' per sample.
{-# INLINE vpPredBRun #-}
vpPredBRun :: STUArray s Int Int -> STUArray s Int Word8 -> Int -> Int -> Int -> Int -> ST s ()
vpPredBRun edge pl pw x0 y0 mode =
  forLoop 0 15 $ \k -> do
    let row = k `shiftR` 2; c = k .&. 3
    v <- vpBPix edge mode row c
    unsafeWrite pl ((y0+row)*pw + x0 + c) (fromIntegral (clampI 0 255 v))

-- One predicted sample, read straight from the edge buffer and inlined into
-- the write loop. As local functions over captured edge values these
-- allocated a set of closures on every 4x4 block, and as a separate function
-- returning through 'ST' it boxed every sample.
{-# INLINE vpBPix #-}
vpBPix :: STUArray s Int Int -> Int -> Int -> Int -> ST s Int
vpBPix edge mode row c = case mode of
  0 -> do s <- sumE 0 3; t <- sumE 5 8; pure ((s + t + 4) `shiftR` 3)   -- B_DC
  1 -> do l <- e (3-row); a <- e (5+c); p <- e 4                        -- B_TM
          pure (clamp8 (l + a - p))
  2 -> a3 (4+c) (5+c) (6+c)                                             -- B_VE
  3 -> if row == 3 then a3 1 0 0 else a3 (4-row) (3-row) (2-row)        -- B_HE
  4 -> let k = row + c                                                  -- B_LD
       in if k < 6 then a3 (5+k) (6+k) (7+k) else a3 11 12 12
  5 -> let d = c - row in a3 (d+3) (d+4) (d+5)                          -- B_RD
  6 -> case row of                                                      -- B_VR
         0 -> a2 (4+c) (5+c)
         1 -> a3 (3+c) (4+c) (5+c)
         2 -> if c == 0 then a3 2 3 4 else a2 (3+c) (4+c)
         _ -> if c == 0 then a3 1 2 3 else a3 (2+c) (3+c) (4+c)
  7 -> case row of                                                      -- B_VL
         0 -> a2 (5+c) (6+c)
         1 -> a3 (5+c) (6+c) (7+c)
         2 -> if c < 3 then a2 (6+c) (7+c) else a3 9 10 11
         _ -> if c < 3 then a3 (6+c) (7+c) (8+c) else a3 10 11 12
  -- B_HD and B_HU repeat their own values two columns over, one row down
  -- (HD) or up (HU).
  8 | c >= 2 && row >= 1 -> hd (row-1) (c-2)                          -- B_HD
    | otherwise -> hd row c
  _ | c >= 2 && row < 3 -> hu (row+1) (c-2)                            -- B_HU
    | otherwise -> hu row c
  where
    e = vpE edge
    a3 = vpA3 edge
    a2 = vpA2 edge
    -- At most one step of that repetition is ever needed (c <= 3), so the
    -- two kernels are written without recursion, which keeps this function
    -- inlinable.
    hd r' c' | r' == 0 = case c' of
                 0 -> a2 3 4
                 1 -> a3 3 4 5
                 2 -> a3 4 5 6
                 _ -> a3 5 6 7
             | c' == 0 = a2 (3-r') (4-r')
             | otherwise = a3 (3-r') (4-r') (5-r')
    hu r' c' | r' == 3 || (r' == 2 && c' >= 2) = e 0
             | r' == 2 = if c' == 0 then a2 1 0 else a3 1 0 0
             | c' == 0 = a2 (3-r') (2-r')
             | otherwise = a3 (3-r') (2-r') (1-r')
    sumE lo hi = let go !i !acc | i > hi = pure acc
                                | otherwise = do v <- e i; go (i + 1) (acc + v)
                 in go lo 0

-- The edge readers for 'vpBPix', top-level so that inlining them leaves no
-- closure behind (as @where@-bound helpers they were allocated per sample).
{-# INLINE vpE #-}
vpE :: STUArray s Int Int -> Int -> ST s Int
vpE edge i = unsafeRead edge i

{-# INLINE vpA3 #-}
vpA3 :: STUArray s Int Int -> Int -> Int -> Int -> ST s Int
vpA3 edge i j k = do
  x <- unsafeRead edge i; y <- unsafeRead edge j; z <- unsafeRead edge k
  pure ((x + 2*y + z + 2) `shiftR` 2)

{-# INLINE vpA2 #-}
vpA2 :: STUArray s Int Int -> Int -> Int -> ST s Int
vpA2 edge i j = do
  x <- unsafeRead edge i; y <- unsafeRead edge j
  pure ((x + y + 1) `shiftR` 1)

-- In-loop deblocking: per macroblock, left edge, interior vertical edges,
-- top edge, interior horizontal edges (RFC 6386 section 15). The simple
-- variant touches only luma; the normal variant also filters chroma and the
-- wider macroblock edges.
vpFilterFrame :: STUArray s Int Word8 -> STUArray s Int Word8
              -> STUArray s Int Word8 -> Int -> Int -> Int -> Int
              -> STUArray s Int Int -> STUArray s Int Int -> Int -> Bool
              -> ST s ()
vpFilterFrame yPl uPl vPl yW cW mbW mbH fLevels fInner sharp simple =
  forLoop 0 (mbH-1) $ \mby -> forLoop 0 (mbW-1) $ \mbx -> do
    let mi = mby*mbW + mbx
    level <- rdI fLevels mi
    inner <- rdI fInner mi
    when (level > 0) $ do
      let ilev0 = if sharp > 0
                    then min (9 - sharp)
                             (level `shiftR` (if sharp > 4 then 2 else 1))
                    else level
          ilev  = max 1 ilev0
          mbLim  = 2*level + ilev + 4
          subLim = 2*level + ilev
          hev    = if level >= 40 then 2 else if level >= 15 then 1 else 0
          doInner = inner == 1
          x0 = mbx*16; y0 = mby*16
      if simple
        then do
          when (mbx > 0) $ forLoop 0 15 $ \r ->
            vpSimpleEdge yPl ((y0+r)*yW + x0) 1 mbLim
          when doInner $ forLoop 1 3 $ \k -> forLoop 0 15 $ \r ->
            vpSimpleEdge yPl ((y0+r)*yW + x0 + 4*k) 1 subLim
          when (mby > 0) $ forLoop 0 15 $ \c ->
            vpSimpleEdge yPl (y0*yW + x0+c) yW mbLim
          when doInner $ forLoop 1 3 $ \k -> forLoop 0 15 $ \c ->
            vpSimpleEdge yPl ((y0 + 4*k)*yW + x0+c) yW subLim
        else do
          let cx0 = mbx*8; cy0 = mby*8
          when (mbx > 0) $ do
            forLoop 0 15 $ \r -> vpEdge True yPl ((y0+r)*yW + x0) 1 mbLim ilev hev
            forLoop 0 7 $ \r -> do
              vpEdge True uPl ((cy0+r)*cW + cx0) 1 mbLim ilev hev
              vpEdge True vPl ((cy0+r)*cW + cx0) 1 mbLim ilev hev
          when doInner $ do
            forLoop 1 3 $ \k -> forLoop 0 15 $ \r ->
              vpEdge False yPl ((y0+r)*yW + x0 + 4*k) 1 subLim ilev hev
            forLoop 0 7 $ \r -> do
              vpEdge False uPl ((cy0+r)*cW + cx0+4) 1 subLim ilev hev
              vpEdge False vPl ((cy0+r)*cW + cx0+4) 1 subLim ilev hev
          when (mby > 0) $ do
            forLoop 0 15 $ \c -> vpEdge True yPl (y0*yW + x0+c) yW mbLim ilev hev
            forLoop 0 7 $ \c -> do
              vpEdge True uPl (cy0*cW + cx0+c) cW mbLim ilev hev
              vpEdge True vPl (cy0*cW + cx0+c) cW mbLim ilev hev
          when doInner $ do
            forLoop 1 3 $ \k -> forLoop 0 15 $ \c ->
              vpEdge False yPl ((y0 + 4*k)*yW + x0+c) yW subLim ilev hev
            forLoop 0 7 $ \c -> do
              vpEdge False uPl ((cy0+4)*cW + cx0+c) cW subLim ilev hev
              vpEdge False vPl ((cy0+4)*cW + cx0+c) cW subLim ilev hev

clampS :: Int -> Int
clampS v = clampI (-128) 127 v
{-# INLINE clampS #-}

-- The 2-tap adjustment shared by every filter (common_adjust with outer
-- taps), given the four pixels around the edge.
{-# INLINE vpAdjust2 #-}
vpAdjust2 :: STUArray s Int Word8 -> Int -> Int -> Int -> Int -> Int -> Int -> ST s ()
vpAdjust2 pl o step p1 p0 q0 q1 = do
  let a  = clampS (3*(q0 - p0) + clampS (p1 - q1))
      f  = clampS (a + 4) `shiftR` 3
      e' = clampS (a + 3) `shiftR` 3
  unsafeWrite pl o (fromIntegral (clamp8 (q0 - f)))
  unsafeWrite pl (o-step) (fromIntegral (clamp8 (p0 + e')))

{-# INLINE rdP8 #-}
rdP8 :: STUArray s Int Word8 -> Int -> ST s Int
rdP8 pl i = fromIntegral <$> unsafeRead pl i

vpSimpleEdge :: STUArray s Int Word8 -> Int -> Int -> Int -> ST s ()
vpSimpleEdge pl o step lim = do
  p1 <- rdP8 pl (o-2*step); p0 <- rdP8 pl (o-step)
  q0 <- rdP8 pl o;          q1 <- rdP8 pl (o+step)
  when (2*abs (p0-q0) + (abs (p1-q1) `shiftR` 1) <= lim) $ vpAdjust2 pl o step p1 p0 q0 q1

-- Normal filter for one edge position: macroblock edges use the wide 6-tap
-- smoothing, interior edges the 4-tap one; high edge variance falls back to
-- the 2-tap adjustment in both.
vpEdge :: Bool -> STUArray s Int Word8 -> Int -> Int -> Int -> Int -> Int
       -> ST s ()
vpEdge mbEdge pl o step lim ilim hevT = do
  p1 <- rdP8 pl (o-2*step); p0 <- rdP8 pl (o-step)
  q0 <- rdP8 pl o;          q1 <- rdP8 pl (o+step)
  -- The cheap edge-difference test rejects most positions before the outer
  -- taps are read.
  when (2*abs (p0-q0) + (abs (p1-q1) `shiftR` 1) <= lim) $ do
    p3 <- rdP8 pl (o-4*step); p2 <- rdP8 pl (o-3*step)
    q2 <- rdP8 pl (o+2*step); q3 <- rdP8 pl (o+3*step)
    let ok = abs (p3-p2) <= ilim && abs (p2-p1) <= ilim && abs (p1-p0) <= ilim
             && abs (q3-q2) <= ilim && abs (q2-q1) <= ilim && abs (q1-q0) <= ilim
        isHev = abs (p1-p0) > hevT || abs (q1-q0) > hevT
    when ok $
      if isHev
        then vpAdjust2 pl o step p1 p0 q0 q1
        else if mbEdge
          then do
            let wv = clampS (clampS (p1 - q1) + 3*(q0 - p0))
                a1 = (27*wv + 63) `shiftR` 7
                a2 = (18*wv + 63) `shiftR` 7
                a3 = (9*wv + 63) `shiftR` 7
            unsafeWrite pl (o-3*step) (fromIntegral (clamp8 (p2 + a3)))
            unsafeWrite pl (o-2*step) (fromIntegral (clamp8 (p1 + a2)))
            unsafeWrite pl (o-step)   (fromIntegral (clamp8 (p0 + a1)))
            unsafeWrite pl o          (fromIntegral (clamp8 (q0 - a1)))
            unsafeWrite pl (o+step)   (fromIntegral (clamp8 (q1 - a2)))
            unsafeWrite pl (o+2*step) (fromIntegral (clamp8 (q2 - a3)))
          else do
            let a  = clampS (3*(q0 - p0))
                a1 = clampS (a + 4) `shiftR` 3
                a2 = clampS (a + 3) `shiftR` 3
                a3 = (a1 + 1) `shiftR` 1
            unsafeWrite pl (o-2*step) (fromIntegral (clamp8 (p1 + a3)))
            unsafeWrite pl (o-step)   (fromIntegral (clamp8 (p0 + a2)))
            unsafeWrite pl o          (fromIntegral (clamp8 (q0 - a1)))
            unsafeWrite pl (o+step)   (fromIntegral (clamp8 (q1 - a3)))

-- YUV 4:2:0 planes to RGBA. Neither RFC 6386 nor the WebP container
-- specification fixes the arithmetic of this step (the container says only
-- that the colour is ITU-R BT.601), so the bar is libwebp's output, which
-- this matches bit for bit: chroma is upsampled bilinearly, each output
-- sample weighing its four nearest chroma samples 9:3:3:1, and the
-- conversion is BT.601's studio-range matrix in fixed point ('vpYuv'). The
-- two chroma rows and the clamped column pair are resolved once per row and
-- per pixel respectively.
--
-- The matrix: luma is scaled by 255/219 and chroma by 255/224 (the studio
-- ranges 16..235 and 16..240), with BT.601's luma weights Kr = 0.299 and
-- Kb = 0.114. Coefficients carry 14 fractional bits; a sample times a
-- coefficient is reduced by 8 bits, leaving 6, and each channel's constant
-- gathers the 16 and 128 offsets and the rounding half at that precision.
-- Returned as (y, v to r, u to g, v to g, u to b, r constant, g constant,
-- b constant) = (19077, 26149, 6419, 13320, 33050, -14234, 8708, -17685).
vpYuv :: (Int, Int, Int, Int, Int, Int, Int, Int)
vpYuv = (q fy, q frv, q fgu, q fgv, q fbu, c (negate (16 * fy + 128 * frv)),
         c (128 * fgu + 128 * fgv - 16 * fy), c (negate (16 * fy + 128 * fbu)))
  where
    kr = 0.299; kb = 0.114; kg = 1 - kr - kb :: Double
    luma = 255 / 219; chroma = 255 / 224 :: Double
    fy = luma
    frv = 2 * (1 - kr) * chroma
    fbu = 2 * (1 - kb) * chroma
    fgu = 2 * (1 - kb) * kb / kg * chroma
    fgv = 2 * (1 - kr) * kr / kg * chroma
    q x = round (x * 16384) :: Int               -- 14 fractional bits
    c x = truncate (x * 64 + 32) :: Int          -- 6 fractional bits, plus the rounding half
vpToImage :: Int -> Int -> Int -> Int -> UArray Int Word8 -> UArray Int Word8
          -> UArray Int Word8 -> Maybe (UArray Int Word8) -> Image
vpToImage w h yW cW yP uP vP malpha =
  Image w h "WebP" $ runSTUArray $ do
    a <- newBytes (w*h*4)
    let chW = (w + 1) `shiftR` 1; chH = (h + 1) `shiftR` 1
        c8 pl i = fromIntegral (pl `unsafeAt` i) :: Int
        !(!kY, !kRV, !kGU, !kGV, !kBU, !cR, !cG, !cB) = vpYuv
    forLoop 0 (h-1) $ \y -> do
      let cy = y `shiftR` 1
          dy = if odd y then 1 else -1
          rA = clampI 0 (chH-1) cy * cW
          rB = clampI 0 (chH-1) (cy + dy) * cW
          yRow = y*yW
          oRow = y*w
      forLoop 0 (w-1) $ \x -> do
        let cx = x `shiftR` 1
            dx = if odd x then 1 else -1
            xA = clampI 0 (chW-1) cx
            xB = clampI 0 (chW-1) (cx + dx)
            up pl = (9 * c8 pl (rA + xA) + 3 * c8 pl (rA + xB)
                     + 3 * c8 pl (rB + xA) + c8 pl (rB + xB) + 8) `shiftR` 4
            yv = c8 yP (yRow + x)
            uv = up uP
            vv = up vP
            mh val co = (val * co) `shiftR` 8
            clip v = if v < 0 then 0 else if v >= 16384 then 255 else v `shiftR` 6
            yy = mh yv kY
            o = (oRow + x) * 4
        unsafeWrite a o       (fromIntegral (clip (yy + mh vv kRV + cR)))
        unsafeWrite a (o + 1) (fromIntegral (clip (yy - mh uv kGU - mh vv kGV + cG)))
        unsafeWrite a (o + 2) (fromIntegral (clip (yy + mh uv kBU + cB)))
        unsafeWrite a (o + 3) (case malpha of
                                 Nothing -> 255
                                 Just ap -> ap `unsafeAt` (oRow + x))
    pure a

------------------------------------------------------------------------------
-- Scaling + painting to a character grid

-- | The placement of a @cropW x cropH@ source rectangle inside a @cols x rows@
-- cell grid (sub-pixel canvas is @cols x 2*rows@, since each cell stacks two
-- pixels). Returns @(outW, outH, offX, offY)@ — the fitted size and centring
-- offsets, in sub-pixel/column units. Shared by 'renderImage' and the mouse
-- code that maps a drag rectangle back to source pixels, so the two agree.
--
-- @aspect@ is one sub-pixel's height in units of the cell width
-- ('Cmedit.EditorState.cellAspect'): 1.0 assumes the classic 2:1 cell; when
-- the terminal reports its real cell pixel size the fit compensates, so
-- pictures keep their true proportions in any font.
--
-- @maxScale@ optionally caps the fit scale (in the same cell-widths-per-source-
-- pixel units): @Nothing@ scales the crop to fill the canvas as before, while
-- @Just m@ refuses to enlarge past @m@ — used to pin an image at native size
-- (centred, not blown up) when the terminal's real pixel geometry is known.
viewFit :: Double -> Maybe Double -> Int -> Int -> Int -> Int -> (Int, Int, Int, Int)
viewFit aspect maxScale cols rows cropW cropH =
  let cols' = max 1 cols
      subH  = max 1 rows * 2
      cw = max 1 cropW; ch = max 1 cropH
      a  = if aspect > 0 then aspect else 1
      -- Uniform physical scale (cell-widths per source pixel), bounded by the
      -- canvas in both directions; a sub-pixel is 1 wide and @a@ tall.
      scFit = min (fromIntegral cols' / fromIntegral cw)
                  (fromIntegral subH * a / fromIntegral ch) :: Double
      sc = case maxScale of Nothing -> scFit; Just m -> min m scFit
      outW = max 1 (min cols' (round (fromIntegral cw * sc)))
      outH = max 1 (min subH  (round (fromIntegral ch * sc / a)))
  in (outW, outH, (cols' - outW) `div` 2, (subH - outH) `div` 2)

-- | Render a sub-rectangle @(cropX, cropY, cropW, cropH)@ (in source pixels) of
-- an image into a @rows x cols@ grid of styled cells, scaled to fit while
-- preserving aspect ratio and centred (@maxScale@ as in 'viewFit' — pass
-- @Just@ to keep a small image at native size instead of enlarging it). Pass
-- the whole image rectangle for the default (unzoomed) view. In 'HalfBlock'
-- mode each cell is a @▀@ glyph whose
-- foreground is the top sub-pixel and background the bottom, doubling vertical
-- resolution; in 'Ascii' mode each cell is a luminance-ramp character tinted
-- with the average colour. The grid is indexed @(row, col)@.
renderImage :: Double -> Maybe Double -> ImgMode -> Int -> Int
            -> (Int, Int, Int, Int) -> Image
            -> Array (Int, Int) Cell
renderImage aspect maxScale mode cols rows crop@(_, _, cropW, cropH) img =
  renderImagePlaced mode cols rows (viewFit aspect maxScale cols rows (max 1 cropW) (max 1 cropH)) crop img

-- | 'renderImage' with the placement given rather than fitted: the crop is
-- drawn into the @outW x outH@ sub-pixel box at @(offX, offY)@ of the
-- @cols x 2*rows@ canvas. The vector view ("Cmedit.VecView") rasterises its
-- scene at exactly the fitted sub-pixel size and passes that placement with
-- the whole raster as the crop, so every sub-pixel is one rasterised pixel
-- and nothing is resampled.
renderImagePlaced :: ImgMode -> Int -> Int -> (Int, Int, Int, Int)
                  -> (Int, Int, Int, Int) -> Image -> Array (Int, Int) Cell
renderImagePlaced mode cols rows (outW, outH, offX, offY) (cropX, cropY, cropW, cropH) img =
  listArray ((0,0),(rows-1,cols-1))
    [ cellAt r c | r <- [0 .. rows-1], c <- [0 .. cols-1] ]
  where
    iw = imgW img
    ih = imgH img
    cw = max 1 cropW; ch = max 1 cropH
    pix  = imgPix img

    -- Average source RGBA over the box that output sub-pixel (sx,sy) maps from
    -- (within the crop rectangle).
    sample sx sy =
      let x0 = cropX + (sx * cw) `div` outW
          x1 = max (x0+1) (cropX + ((sx+1) * cw) `div` outW)
          y0 = cropY + (sy * ch) `div` outH
          y1 = max (y0+1) (cropY + ((sy+1) * ch) `div` outH)
      in boxMean pix iw ih x0 x1 y0 y1

    -- Colour of a sub-pixel at output position (sx,sy), or Nothing if outside
    -- the placed image. Composites alpha over a checkerboard so transparency
    -- shows. Coordinates here are in canvas space (0..cols', 0..subH).
    subColor cx cy =
      let sx = cx - offX; sy = cy - offY
      in if sx < 0 || sx >= outW || sy < 0 || sy >= outH
           then Nothing
           else let (r,g,b,a) = sample sx sy
                    (br,bg,bb) = checker cx cy
                    comp v bgc = (v*a + bgc*(255-a)) `div` 255
                in Just (comp r br, comp g bg, comp b bb)
    checker cx cy = if ((cx `div` 8) + (cy `div` 8)) .&. 1 == 0
                      then (60,60,60) else (40,40,40)

    cellAt r c = case mode of
      HalfBlock ->
        let top = subColor c (2*r)
            bot = subColor c (2*r+1)
        in case (top, bot) of
             (Nothing, Nothing) -> blank
             (Just t, Nothing)  -> Cell '\x2580' (Style (rgb t) Default attrNone)        -- ▀ top only
             (Nothing, Just b)  -> Cell '\x2584' (Style (rgb b) Default attrNone)        -- ▄ bottom only
             (Just t, Just b)   -> Cell '\x2580' (Style (rgb t) (rgb b) attrNone)
      Ascii ->
        case (subColor c (2*r), subColor c (2*r+1)) of
          (Nothing, Nothing) -> blank
          (mt, mb) ->
            let cols2 = [v | Just v <- [mt, mb]]
                (r',g',b') = avgC cols2
                lum = (r'*30 + g'*59 + b'*11) `div` 100
                ch  = ramp lum
            in Cell ch (Style (rgb (r',g',b')) Default attrNone)
    blank = Cell ' ' (Style Default Default attrNone)
    rgb (r,g,b) = ColorRGB (fromIntegral r) (fromIntegral g) (fromIntegral b)
    avgC [] = (0,0,0)
    avgC vs = let n = length vs
                  (sr,sg,sb) = foldr (\(a,b,c) (x,y,z) -> (a+x,b+y,c+z)) (0,0,0) vs
              in (sr `div` n, sg `div` n, sb `div` n)

-- | The mean RGBA of the source box @[x0,x1) x [y0,y1)@ (pixels outside
-- the image are not counted; an empty box is all zeros), shared by the cell
-- picture ('renderImage') and the pixel overlay ('scaleRGBA'). Out of line
-- with strict loops: as a local function of 'renderImagePlaced' it boxed its
-- accumulators, 1.1 GB of allocation and 100 ms for the cell picture of a
-- 4096x4096 image (67 bytes per source pixel). The box is clipped to the
-- image once, rather than each pixel tested, and a pixel is one 32-bit
-- load; the sums, and so the means, are exactly the per-byte ones.
{-# NOINLINE boxMean #-}
boxMean :: UArray Int Word8 -> Int -> Int -> Int -> Int -> Int -> Int -> (Int, Int, Int, Int)
boxMean (UArray _ _ _ ba) !iw !ih !x0 !x1 !y0 !y1
  | nx <= 0 || ny <= 0 = (0, 0, 0, 0)
  | otherwise = goY ya 0 0 0 0
  where
    !xa = max 0 x0; !xb = min iw x1
    !ya = max 0 y0; !yb = min ih y1
    !nx = xb - xa; !ny = yb - ya
    !n = nx * ny
    goY !y !r !g !b !a
      | y >= yb = let !r' = r `quot` n; !g' = g `quot` n; !b' = b `quot` n; !a' = a `quot` n
                  in (r', g', b', a')
      | otherwise = let !row = y * iw in goX (row + xa) (row + xb) y r g b a
    goX !i !e !y !r !g !b !a
      | i >= e = goY (y + 1) r g b a
      | otherwise =
          let !w = pixWord ba i
          in goX (i + 1) e y (r + (w .&. 255)) (g + ((w `unsafeShiftR` 8) .&. 255))
                 (b + ((w `unsafeShiftR` 16) .&. 255)) (a + (w `unsafeShiftR` 24))

-- | Pixel @i@ of an RGBA buffer as one word, R in the low byte.
{-# INLINE pixWord #-}
pixWord :: ByteArray# -> Int -> Int
pixWord ba (I# i) =
  let w = W32# (indexWord32Array# ba i)
  in fromIntegral (if targetByteOrder == LittleEndian then w else byteSwap32 w)

-- | Area-average a source crop rectangle @(cropX, cropY, cropW, cropH)@ down
-- to exactly @outW x outH@ raw RGBA bytes — the pixel payload for the
-- kitty-graphics / sixel display paths ("Cmedit.Gfx"). The same box-average
-- sampling as 'renderImage', so both views agree on what a pixel looks like.
scaleRGBA :: Image -> (Int, Int, Int, Int) -> Int -> Int -> BS.ByteString
scaleRGBA img (cropX, cropY, cropW, cropH) outW0 outH0 =
  -- Written straight into the result buffer, one output pixel (all four
  -- channels) per box walk, with unboxed accumulators and unchecked reads;
  -- the box edges along x are computed once per column. Building the output
  -- as a list of boxed Word8s and packing it cost 63 MB and 66 ms per
  -- 800x600 placement, and the per-byte 'BS.unfoldrN' that replaced it still
  -- walked every box four times (190 ms for a 1.8 MP source).
  BI.unsafeCreate (outW * outH * 4) $ \ptr ->
    let row !sy
          | sy >= outH = pure ()
          | otherwise = do
              let !y0 = cropY + (sy * ch) `div` outH
                  !y1 = max (y0 + 1) (cropY + ((sy + 1) * ch) `div` outH)
                  col !sx
                    | sx >= outW = pure ()
                    | otherwise = do
                        let !x0 = unsafeAt xs0 sx
                            !x1 = unsafeAt xs1 sx
                            !d = (sy * outW + sx) * 4
                        case boxMean pix iw ih x0 x1 y0 y1 of
                          (r, g, b, a) -> do
                            pokeByteOff ptr d (fromIntegral r :: Word8)
                            pokeByteOff ptr (d + 1) (fromIntegral g :: Word8)
                            pokeByteOff ptr (d + 2) (fromIntegral b :: Word8)
                            pokeByteOff ptr (d + 3) (fromIntegral a :: Word8)
                        col (sx + 1)
              col 0
              row (sy + 1)
    in row 0
  where
    outW = max 1 outW0; outH = max 1 outH0
    cw = max 1 cropW; ch = max 1 cropH
    iw = imgW img
    ih = imgH img
    pix = imgPix img
    xs0, xs1 :: UArray Int Int
    xs0 = U.listArray (0, outW - 1) [ cropX + (sx * cw) `div` outW | sx <- [0 .. outW - 1] ]
    xs1 = U.listArray (0, outW - 1)
            [ max (cropX + (sx * cw) `div` outW + 1) (cropX + ((sx + 1) * cw) `div` outW) | sx <- [0 .. outW - 1] ]


-- | Shrink an image by an integer factor @k@ per side, each output pixel the
-- mean of its @k x k@ source box (clipped at the right and bottom edges, so
-- the output is @ceil (w/k) x ceil (h/k)@, the size a JPEG decoded at a
-- further @1/k@ comes out). The image view uses it to fall back from a
-- refined JPEG decode to its opening scale when the document goes inactive
-- ("Cmedit.EditorDoc"'s @parkImage@); the result is a box filter, not
-- libjpeg's DCT-domain reduction, which is immaterial for a picture that is
-- area-averaged again on its way to the screen. Every source pixel is read
-- once, as one word. Factors above 16 are not supported (the identity).
reduceImage :: Int -> Image -> Image
reduceImage k img
  | k <= 1 || k > 16 = img
  | otherwise = img { imgW = ow, imgH = oh, imgPix = out }
  where
    !iw = imgW img
    !ih = imgH img
    !ow = (iw + k - 1) `quot` k
    !oh = (ih + k - 1) `quot` k
    !src@(UArray _ _ _ ba) = imgPix img
    -- One 32-bit load per pixel, the four channels summed two at a time in
    -- 16-bit lanes (a box is at most 16 x 16 = 256 pixels, 65280 per lane).
    -- Bytes 0 and 2 accumulate in @ev@, bytes 1 and 3 in @od@; which byte
    -- is which channel depends on the load's byte order.
    px :: Int -> Word
    px (I# i) = fromIntegral (W32# (indexWord32Array# ba i))
    le = targetByteOrder == LittleEndian
    out = src `seq` runSTUArray $ do
      a <- unsafeNewArray_ (0, ow * oh * 4 - 1)
      let pixel !ox !oy = do
            let !x0 = ox * k
                !x1 = min iw (x0 + k)
                !y0 = oy * k
                !y1 = min ih (y0 + k)
                !n = (x1 - x0) * (y1 - y0)
                !h = n `quot` 2
                goY !y !ev !od
                  | y >= y1 = (ev, od)
                  | otherwise = goX x0 (y * iw) y ev od
                goX !x !base !y !ev !od
                  | x >= x1 = goY (y + 1) ev od
                  | otherwise =
                      let !w = px (base + x)
                      in goX (x + 1) base y (ev + (w .&. 0x00ff00ff)) (od + ((w `unsafeShiftR` 8) .&. 0x00ff00ff))
                (e, o) = goY y0 0 0
                lo16 v = fromIntegral (v .&. 0xffff) :: Int
                hi16 v = fromIntegral (v `unsafeShiftR` 16) :: Int
                (sr, sg, sb, sa)
                  | le        = (lo16 e, lo16 o, hi16 e, hi16 o)
                  | otherwise = (hi16 o, hi16 e, lo16 o, lo16 e)
                !d = (oy * ow + ox) * 4
            unsafeWrite a d (fromIntegral ((sr + h) `quot` n) :: Word8)
            unsafeWrite a (d + 1) (fromIntegral ((sg + h) `quot` n))
            unsafeWrite a (d + 2) (fromIntegral ((sb + h) `quot` n))
            unsafeWrite a (d + 3) (fromIntegral ((sa + h) `quot` n))
          rows !oy | oy >= oh = pure ()
                   | otherwise = cols 0 oy >> rows (oy + 1)
          cols !ox !oy | ox >= ow = pure ()
                       | otherwise = pixel ox oy >> cols (ox + 1) oy
      rows 0
      pure a

-- ASCII luminance ramp, darkest -> brightest (more ink == brighter pixel on a
-- dark terminal).
rampChars :: String
rampChars = " .:-=+*#%@"

ramp :: Int -> Char
ramp lum =
  let n = length rampChars
      i = (lum * (n-1)) `div` 255
  in rampChars !! max 0 (min (n-1) i)
-- Default DCT-token probabilities, [type][band][ctx][11] flattened.
vpCoeffProbs :: UArray Int Int
vpCoeffProbs = U.listArray (0,1055)
  [ 128,128,128,128,128,128,128,128,128,128,128
  , 128,128,128,128,128,128,128,128,128,128,128
  , 128,128,128,128,128,128,128,128,128,128,128
  , 253,136,254,255,228,219,128,128,128,128,128
  , 189,129,242,255,227,213,255,219,128,128,128
  , 106,126,227,252,214,209,255,255,128,128,128
  , 1,98,248,255,236,226,255,255,128,128,128
  , 181,133,238,254,221,234,255,154,128,128,128
  , 78,134,202,247,198,180,255,219,128,128,128
  , 1,185,249,255,243,255,128,128,128,128,128
  , 184,150,247,255,236,224,128,128,128,128,128
  , 77,110,216,255,236,230,128,128,128,128,128
  , 1,101,251,255,241,255,128,128,128,128,128
  , 170,139,241,252,236,209,255,255,128,128,128
  , 37,116,196,243,228,255,255,255,128,128,128
  , 1,204,254,255,245,255,128,128,128,128,128
  , 207,160,250,255,238,128,128,128,128,128,128
  , 102,103,231,255,211,171,128,128,128,128,128
  , 1,152,252,255,240,255,128,128,128,128,128
  , 177,135,243,255,234,225,128,128,128,128,128
  , 80,129,211,255,194,224,128,128,128,128,128
  , 1,1,255,128,128,128,128,128,128,128,128
  , 246,1,255,128,128,128,128,128,128,128,128
  , 255,128,128,128,128,128,128,128,128,128,128
  , 198,35,237,223,193,187,162,160,145,155,62
  , 131,45,198,221,172,176,220,157,252,221,1
  , 68,47,146,208,149,167,221,162,255,223,128
  , 1,149,241,255,221,224,255,255,128,128,128
  , 184,141,234,253,222,220,255,199,128,128,128
  , 81,99,181,242,176,190,249,202,255,255,128
  , 1,129,232,253,214,197,242,196,255,255,128
  , 99,121,210,250,201,198,255,202,128,128,128
  , 23,91,163,242,170,187,247,210,255,255,128
  , 1,200,246,255,234,255,128,128,128,128,128
  , 109,178,241,255,231,245,255,255,128,128,128
  , 44,130,201,253,205,192,255,255,128,128,128
  , 1,132,239,251,219,209,255,165,128,128,128
  , 94,136,225,251,218,190,255,255,128,128,128
  , 22,100,174,245,186,161,255,199,128,128,128
  , 1,182,249,255,232,235,128,128,128,128,128
  , 124,143,241,255,227,234,128,128,128,128,128
  , 35,77,181,251,193,211,255,205,128,128,128
  , 1,157,247,255,236,231,255,255,128,128,128
  , 121,141,235,255,225,227,255,255,128,128,128
  , 45,99,188,251,195,217,255,224,128,128,128
  , 1,1,251,255,213,255,128,128,128,128,128
  , 203,1,248,255,255,128,128,128,128,128,128
  , 137,1,177,255,224,255,128,128,128,128,128
  , 253,9,248,251,207,208,255,192,128,128,128
  , 175,13,224,243,193,185,249,198,255,255,128
  , 73,17,171,221,161,179,236,167,255,234,128
  , 1,95,247,253,212,183,255,255,128,128,128
  , 239,90,244,250,211,209,255,255,128,128,128
  , 155,77,195,248,188,195,255,255,128,128,128
  , 1,24,239,251,218,219,255,205,128,128,128
  , 201,51,219,255,196,186,128,128,128,128,128
  , 69,46,190,239,201,218,255,228,128,128,128
  , 1,191,251,255,255,128,128,128,128,128,128
  , 223,165,249,255,213,255,128,128,128,128,128
  , 141,124,248,255,255,128,128,128,128,128,128
  , 1,16,248,255,255,128,128,128,128,128,128
  , 190,36,230,255,236,255,128,128,128,128,128
  , 149,1,255,128,128,128,128,128,128,128,128
  , 1,226,255,128,128,128,128,128,128,128,128
  , 247,192,255,128,128,128,128,128,128,128,128
  , 240,128,255,128,128,128,128,128,128,128,128
  , 1,134,252,255,255,128,128,128,128,128,128
  , 213,62,250,255,255,128,128,128,128,128,128
  , 55,93,255,128,128,128,128,128,128,128,128
  , 128,128,128,128,128,128,128,128,128,128,128
  , 128,128,128,128,128,128,128,128,128,128,128
  , 128,128,128,128,128,128,128,128,128,128,128
  , 202,24,213,235,186,191,220,160,240,175,255
  , 126,38,182,232,169,184,228,174,255,187,128
  , 61,46,138,219,151,178,240,170,255,216,128
  , 1,112,230,250,199,191,247,159,255,255,128
  , 166,109,228,252,211,215,255,174,128,128,128
  , 39,77,162,232,172,180,245,178,255,255,128
  , 1,52,220,246,198,199,249,220,255,255,128
  , 124,74,191,243,183,193,250,221,255,255,128
  , 24,71,130,219,154,170,243,182,255,255,128
  , 1,182,225,249,219,240,255,224,128,128,128
  , 149,150,226,252,216,205,255,171,128,128,128
  , 28,108,170,242,183,194,254,223,255,255,128
  , 1,81,230,252,204,203,255,192,128,128,128
  , 123,102,209,247,188,196,255,233,128,128,128
  , 20,95,153,243,164,173,255,203,128,128,128
  , 1,222,248,255,216,213,128,128,128,128,128
  , 168,175,246,252,235,205,255,255,128,128,128
  , 47,116,215,255,211,212,255,255,128,128,128
  , 1,121,236,253,212,214,255,255,128,128,128
  , 141,84,213,252,201,202,255,219,128,128,128
  , 42,80,160,240,162,185,255,205,128,128,128
  , 1,1,255,128,128,128,128,128,128,128,128
  , 244,1,255,128,128,128,128,128,128,128,128
  , 238,1,255,128,128,128,128,128,128,128,128 ]

-- Probability that each token probability is updated in the header.
vpCoeffUpdate :: UArray Int Int
vpCoeffUpdate = U.listArray (0,1055)
  [ 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 176,246,255,255,255,255,255,255,255,255,255
  , 223,241,252,255,255,255,255,255,255,255,255
  , 249,253,253,255,255,255,255,255,255,255,255
  , 255,244,252,255,255,255,255,255,255,255,255
  , 234,254,254,255,255,255,255,255,255,255,255
  , 253,255,255,255,255,255,255,255,255,255,255
  , 255,246,254,255,255,255,255,255,255,255,255
  , 239,253,254,255,255,255,255,255,255,255,255
  , 254,255,254,255,255,255,255,255,255,255,255
  , 255,248,254,255,255,255,255,255,255,255,255
  , 251,255,254,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,253,254,255,255,255,255,255,255,255,255
  , 251,254,254,255,255,255,255,255,255,255,255
  , 254,255,254,255,255,255,255,255,255,255,255
  , 255,254,253,255,254,255,255,255,255,255,255
  , 250,255,254,255,254,255,255,255,255,255,255
  , 254,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 217,255,255,255,255,255,255,255,255,255,255
  , 225,252,241,253,255,255,254,255,255,255,255
  , 234,250,241,250,253,255,253,254,255,255,255
  , 255,254,255,255,255,255,255,255,255,255,255
  , 223,254,254,255,255,255,255,255,255,255,255
  , 238,253,254,254,255,255,255,255,255,255,255
  , 255,248,254,255,255,255,255,255,255,255,255
  , 249,254,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,253,255,255,255,255,255,255,255,255,255
  , 247,254,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,253,254,255,255,255,255,255,255,255,255
  , 252,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,254,254,255,255,255,255,255,255,255,255
  , 253,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,254,253,255,255,255,255,255,255,255,255
  , 250,255,255,255,255,255,255,255,255,255,255
  , 254,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 186,251,250,255,255,255,255,255,255,255,255
  , 234,251,244,254,255,255,255,255,255,255,255
  , 251,251,243,253,254,255,254,255,255,255,255
  , 255,253,254,255,255,255,255,255,255,255,255
  , 236,253,254,255,255,255,255,255,255,255,255
  , 251,253,253,254,254,255,255,255,255,255,255
  , 255,254,254,255,255,255,255,255,255,255,255
  , 254,254,254,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,254,255,255,255,255,255,255,255,255,255
  , 254,254,255,255,255,255,255,255,255,255,255
  , 254,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 254,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 248,255,255,255,255,255,255,255,255,255,255
  , 250,254,252,254,255,255,255,255,255,255,255
  , 248,254,249,253,255,255,255,255,255,255,255
  , 255,253,253,255,255,255,255,255,255,255,255
  , 246,253,253,255,255,255,255,255,255,255,255
  , 252,254,251,254,254,255,255,255,255,255,255
  , 255,254,252,255,255,255,255,255,255,255,255
  , 248,254,253,255,255,255,255,255,255,255,255
  , 253,255,254,254,255,255,255,255,255,255,255
  , 255,251,254,255,255,255,255,255,255,255,255
  , 245,251,254,255,255,255,255,255,255,255,255
  , 253,253,254,255,255,255,255,255,255,255,255
  , 255,251,253,255,255,255,255,255,255,255,255
  , 252,253,254,255,255,255,255,255,255,255,255
  , 255,254,255,255,255,255,255,255,255,255,255
  , 255,252,255,255,255,255,255,255,255,255,255
  , 249,255,254,255,255,255,255,255,255,255,255
  , 255,255,254,255,255,255,255,255,255,255,255
  , 255,255,253,255,255,255,255,255,255,255,255
  , 250,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255
  , 254,255,255,255,255,255,255,255,255,255,255
  , 255,255,255,255,255,255,255,255,255,255,255 ]

-- Key-frame B-mode probabilities (RFC 6386 section 11.5, @kf_bmode_prob@):
-- [above][left][9] flattened, modes in the RFC's enum order.
vpBModeProbs :: UArray Int Int
vpBModeProbs = U.listArray (0,899)
  [ 231,120,48,89,115,113,120,152,112
  , 152,179,64,126,170,118,46,70,95
  , 175,69,143,80,85,82,72,155,103
  , 56,58,10,171,218,189,17,13,152
  , 144,71,10,38,171,213,144,34,26
  , 114,26,17,163,44,195,21,10,173
  , 121,24,80,195,26,62,44,64,85
  , 170,46,55,19,136,160,33,206,71
  , 63,20,8,114,114,208,12,9,226
  , 81,40,11,96,182,84,29,16,36
  , 134,183,89,137,98,101,106,165,148
  , 72,187,100,130,157,111,32,75,80
  , 66,102,167,99,74,62,40,234,128
  , 41,53,9,178,241,141,26,8,107
  , 104,79,12,27,217,255,87,17,7
  , 74,43,26,146,73,166,49,23,157
  , 65,38,105,160,51,52,31,115,128
  , 87,68,71,44,114,51,15,186,23
  , 47,41,14,110,182,183,21,17,194
  , 66,45,25,102,197,189,23,18,22
  , 88,88,147,150,42,46,45,196,205
  , 43,97,183,117,85,38,35,179,61
  , 39,53,200,87,26,21,43,232,171
  , 56,34,51,104,114,102,29,93,77
  , 107,54,32,26,51,1,81,43,31
  , 39,28,85,171,58,165,90,98,64
  , 34,22,116,206,23,34,43,166,73
  , 68,25,106,22,64,171,36,225,114
  , 34,19,21,102,132,188,16,76,124
  , 62,18,78,95,85,57,50,48,51
  , 193,101,35,159,215,111,89,46,111
  , 60,148,31,172,219,228,21,18,111
  , 112,113,77,85,179,255,38,120,114
  , 40,42,1,196,245,209,10,25,109
  , 100,80,8,43,154,1,51,26,71
  , 88,43,29,140,166,213,37,43,154
  , 61,63,30,155,67,45,68,1,209
  , 142,78,78,16,255,128,34,197,171
  , 41,40,5,102,211,183,4,1,221
  , 51,50,17,168,209,192,23,25,82
  , 125,98,42,88,104,85,117,175,82
  , 95,84,53,89,128,100,113,101,45
  , 75,79,123,47,51,128,81,171,1
  , 57,17,5,71,102,57,53,41,49
  , 115,21,2,10,102,255,166,23,6
  , 38,33,13,121,57,73,26,1,85
  , 41,10,67,138,77,110,90,47,114
  , 101,29,16,10,85,128,101,196,26
  , 57,18,10,102,102,213,34,20,43
  , 117,20,15,36,163,128,68,1,26
  , 138,31,36,171,27,166,38,44,229
  , 67,87,58,169,82,115,26,59,179
  , 63,59,90,180,59,166,93,73,154
  , 40,40,21,116,143,209,34,39,175
  , 57,46,22,24,128,1,54,17,37
  , 47,15,16,183,34,223,49,45,183
  , 46,17,33,183,6,98,15,32,183
  , 65,32,73,115,28,128,23,128,205
  , 40,3,9,115,51,192,18,6,223
  , 87,37,9,115,59,77,64,21,47
  , 104,55,44,218,9,54,53,130,226
  , 64,90,70,205,40,41,23,26,57
  , 54,57,112,184,5,41,38,166,213
  , 30,34,26,133,152,116,10,32,134
  , 75,32,12,51,192,255,160,43,51
  , 39,19,53,221,26,114,32,73,255
  , 31,9,65,234,2,15,1,118,73
  , 88,31,35,67,102,85,55,186,85
  , 56,21,23,111,59,205,45,37,192
  , 55,38,70,124,73,102,1,34,98
  , 102,61,71,37,34,53,31,243,192
  , 69,60,71,38,73,119,28,222,37
  , 68,45,128,34,1,47,11,245,171
  , 62,17,19,70,146,85,55,62,70
  , 75,15,9,9,64,255,184,119,16
  , 37,43,37,154,100,163,85,160,1
  , 63,9,92,136,28,64,32,201,85
  , 86,6,28,5,64,255,25,248,1
  , 56,8,17,132,137,255,55,116,128
  , 58,15,20,82,135,57,26,121,40
  , 164,50,31,137,154,133,25,35,218
  , 51,103,44,131,131,123,31,6,158
  , 86,40,64,135,148,224,45,183,128
  , 22,26,17,131,240,154,14,1,209
  , 83,12,13,54,192,255,68,47,28
  , 45,16,21,91,64,222,7,1,197
  , 56,21,39,155,60,138,23,102,213
  , 85,26,85,85,128,128,32,146,171
  , 18,11,7,63,144,171,4,4,246
  , 35,27,10,146,174,171,12,26,128
  , 190,80,35,99,180,80,126,54,45
  , 85,126,47,87,176,51,41,20,32
  , 101,75,128,139,118,146,116,128,85
  , 56,41,15,176,236,85,37,9,62
  , 146,36,19,30,171,255,97,27,20
  , 71,30,17,119,118,255,17,18,138
  , 101,38,60,138,55,70,43,26,142
  , 138,45,61,62,219,1,81,188,64
  , 32,41,20,117,151,142,20,21,163
  , 112,19,12,61,195,128,48,4,24 ]

vpDcQ :: UArray Int Int
vpDcQ = U.listArray (0,127)
  [ 4,5,6,7,8,9,10,10,11,12,13,14,15,16,17,17
  , 18,19,20,20,21,21,22,22,23,23,24,25,25,26,27,28
  , 29,30,31,32,33,34,35,36,37,37,38,39,40,41,42,43
  , 44,45,46,46,47,48,49,50,51,52,53,54,55,56,57,58
  , 59,60,61,62,63,64,65,66,67,68,69,70,71,72,73,74
  , 75,76,76,77,78,79,80,81,82,83,84,85,86,87,88,89
  , 91,93,95,96,98,100,101,102,104,106,108,110,112,114,116,118
  , 122,124,126,128,130,132,134,136,138,140,143,145,148,151,154,157 ]

vpAcQ :: UArray Int Int
vpAcQ = U.listArray (0,127)
  [ 4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19
  , 20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35
  , 36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51
  , 52,53,54,55,56,57,58,60,62,64,66,68,70,72,74,76
  , 78,80,82,84,86,88,90,92,94,96,98,100,102,104,106,108
  , 110,112,114,116,119,122,125,128,131,134,137,140,143,146,149,152
  , 155,158,161,164,167,170,173,177,181,185,189,193,197,201,205,209
  , 213,217,221,225,229,234,239,245,249,254,259,264,269,274,279,284 ]

-- VP8L short-distance map, packed (dy<<4)|(8-dx).
vlDistMap :: UArray Int Int
vlDistMap = U.listArray (0,119)
  [ 24,7,23,25,40,6,39,41,22,26,38,42,56,5,55,57
  , 21,27,54,58,37,43,72,4,71,73,20,28,53,59,70,74
  , 36,44,88,69,75,52,60,3,87,89,19,29,86,90,35,45
  , 68,76,85,91,51,61,104,2,103,105,18,30,102,106,34,46
  , 84,92,67,77,101,107,50,62,120,1,119,121,83,93,17,31
  , 100,108,66,78,118,122,33,47,117,123,49,63,99,109,82,94
  , 0,116,124,65,79,16,32,98,110,48,115,125,81,95,64,114
  , 126,97,111,80,113,127,96,112 ]
