{-# LANGUAGE BangPatterns #-}
-- | Image encoders: PNG and baseline JPEG, hand-rolled on GHC boot
-- libraries. Used by the image edit mode (Save / Save As / Copy).
--
-- Leaf module apart from "Cmedit.Deflate". Pure, deterministic, strict.
module Cmedit.ImageEncode
  ( encodePng
  , encodeJpeg
  , defaultJpegQuality
  , crc32
  ) where

import Control.Concurrent (yield)
import Control.Monad (when)
import Data.Array.Base (unsafeAt)
import Data.Array.Unboxed (UArray, bounds, listArray)
import Data.Bits
  ( (.&.), (.|.), complement, countLeadingZeros
  , shiftL, shiftR, unsafeShiftR, xor )
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import Data.Ix (rangeSize)
import Data.Word (Word8, Word32, Word64)
import Foreign.ForeignPtr (ForeignPtr, touchForeignPtr)
import Foreign.ForeignPtr.Unsafe (unsafeForeignPtrToPtr)
import Foreign.Marshal.Alloc (allocaBytes)
import Foreign.Marshal.Utils (copyBytes, fillBytes)
import Foreign.Ptr (Ptr, castPtr, plusPtr)
import Foreign.Storable (peekByteOff, peekElemOff, pokeByteOff, pokeElemOff)
import System.IO.Unsafe (unsafeDupablePerformIO)

import Cmedit.Deflate (zlibCompress)

------------------------------------------------------------------------------
-- Public constants and validation

-- | Quality used when the user does not choose one.
defaultJpegQuality :: Int
defaultJpegQuality = 90

-- Validate dimensions and pixel buffer length (exact @w*h*4@ RGBA bytes).
-- Uses 'Integer' for the product so pathological dimensions cannot wrap 'Int'.
validateRgba :: Int -> Int -> UArray Int Word8 -> Either String ()
validateRgba !w !h !pix
  | w <= 0 || h <= 0 = Left "image dimensions must be positive"
  | expected /= actual =
      Left ("pixel buffer length mismatch: expected "
            ++ show expected ++ ", got " ++ show actual)
  | otherwise = Right ()
  where
    expected :: Integer
    expected = fromIntegral w * fromIntegral h * 4
    actual :: Integer
    actual = fromIntegral (rangeSize (bounds pix))

------------------------------------------------------------------------------
-- CRC-32 (ISO-HDLC / PNG / ZIP, polynomial 0xEDB88320)

crc32Table :: UArray Int Word32
crc32Table = listArray (0, 255) [ entry (fromIntegral n) | n <- [0 .. 255 :: Int] ]
  where
    entry :: Word32 -> Word32
    entry = go (0 :: Int)
      where
        go !k !c
          | k >= 8    = c
          | c .&. 1 /= 0 = go (k + 1) ((c `shiftR` 1) `xor` 0xEDB88320)
          | otherwise    = go (k + 1) (c `shiftR` 1)

-- | CRC-32 (ISO-HDLC, as PNG and ZIP use it).
crc32 :: BS.ByteString -> Word32
crc32 bs = complement (go 0 0xFFFFFFFF)
  where
    !n = BS.length bs
    go !i !c
      | i >= n = c
      | otherwise =
          let !b   = fromIntegral (BU.unsafeIndex bs i) :: Word32
              !idx = fromIntegral ((c `xor` b) .&. 0xFF) :: Int
              !c'  = unsafeAt crc32Table idx `xor` (c `shiftR` 8)
          in go (i + 1) c'

-- Compute finalized ISO-HDLC CRC-32 directly over raw memory bytes.
crc32Ptr :: Ptr Word8 -> Int -> IO Word32
crc32Ptr !p !n = complement <$> go 0 0xFFFFFFFF
  where
    go !i !c
      | i >= n = pure c
      | otherwise = do
          !b <- peekByteOff p i :: IO Word8
          let !idx = fromIntegral ((c `xor` fromIntegral b) .&. 0xFF) :: Int
              !c'  = unsafeAt crc32Table idx `xor` (c `shiftR` 8)
          go (i + 1) c'

------------------------------------------------------------------------------
-- PNG Encoder

-- | Encode straight-alpha RGBA pixels (length @w*h*4@, row-major) as PNG.
-- Writes 8-bit RGB when every pixel is opaque, else 8-bit RGBA. 'Left' on
-- a non-positive size or a buffer of the wrong length; never throws.
encodePng :: Int -> Int -> UArray Int Word8 -> Either String BS.ByteString
encodePng !w !h !pix = do
  validateRgba w h pix
  if w > 0x7FFFFFFF || h > 0x7FFFFFFF
    then Left "PNG dimensions exceed 31-bit limit"
    else Right (encodePngChecked w h pix)

encodePngChecked :: Int -> Int -> UArray Int Word8 -> BS.ByteString
encodePngChecked !w !h !pix =
  let !opaque    = isAllOpaque (w * h) pix
      !colorType = if opaque then 2 else 6 :: Word8
      !bpp       = if opaque then 3 else 4 :: Int
      -- Filter scanlines into a single raw ByteString, then compress it so
      -- the filtered buffer becomes eligible for GC once zlibCompress returns.
      !zData     = zlibCompress (filterPngRows w h bpp pix)
  in assemblePng w h colorType zData

-- Scan every alpha byte (3, 7, 11, ...); True iff all pixels have alpha == 255.
isAllOpaque :: Int -> UArray Int Word8 -> Bool
isAllOpaque !nPix !pix = go 3
  where
    !end = nPix * 4
    go !i
      | i >= end              = True
      | unsafeAt pix i /= 255 = False
      | otherwise             = go (i + 4)

-- Magnitude of a byte interpreted as a signed 8-bit integer (-128..127).
{-# INLINE absSigned #-}
absSigned :: Int -> Int
absSigned !v = if v > 127 then 256 - v else v

-- PNG Paeth predictor (RFC 2083 §6.6).
{-# INLINE paeth #-}
paeth :: Int -> Int -> Int -> Int
paeth !a !b !c =
  let !bc = b - c
      !ac = a - c
      !pa = abs bc
      !pb = abs ac
      !pc = abs (bc + ac)
  in if pa <= pb && pa <= pc then a
     else if pb <= pc then b
     else c

-- Produce the unfiltered-header-plus-filtered-scanline buffer of exact length
-- @h * (1 + w * bpp)@ using libpng's minimum-sum-of-abs-signed heuristic over
-- None / Sub / Up / Average / Paeth with early-exit cutoffs.
filterPngRows :: Int -> Int -> Int -> UArray Int Word8 -> BS.ByteString
filterPngRows !w !h !bpp !pix =
  let !rowBytes = w * bpp
      !stride   = 1 + rowBytes
      !rawSize  = h * stride
  in unsafeDupablePerformIO $ BI.create rawSize $ \outPtr ->
       allocaBytes (4 * rowBytes) $ \scratch -> do
         let !buf0 = scratch
             !buf1 = plusPtr scratch rowBytes
             !buf2 = plusPtr scratch (2 * rowBytes)
             !buf3 = plusPtr scratch (3 * rowBytes)
         fillBytes buf1 0 rowBytes
         let rowLoop !y !curBuf !prevBuf !bestBuf !candBuf
               | y >= h = pure ()
               | otherwise = do
                   -- Yield periodically so single-capability (-N1) background
                   -- exports remain promptly cancellable on Esc.
                   when (y .&. 63 == 0 && y > 0) yield
                   loadRow pix w bpp y curBuf
                   -- Filter 0: None
                   !s0 <- scoreNone curBuf rowBytes
                   let !outRow = plusPtr outPtr (y * stride)
                   if s0 == 0
                     then do
                       pokeByteOff outRow 0 (0 :: Word8)
                       copyBytes (plusPtr outRow 1) curBuf rowBytes
                       rowLoop (y + 1) prevBuf curBuf bestBuf candBuf
                     else do
                       -- Filter 1: Sub
                       !s1 <- trySub curBuf candBuf rowBytes bpp s0
                       let (!bf1, !bs1, !bb1, !cb1) =
                             if s1 < s0 then (1 :: Word8, s1, candBuf, bestBuf)
                                        else (0 :: Word8, s0, bestBuf, candBuf)
                       -- On row 0, prevBuf is all zero so Up == None and Paeth == Sub.
                       (!bf2, !bs2, !bb2, !cb2) <-
                         if y == 0 || bs1 == 0
                           then pure (bf1, bs1, bb1, cb1)
                           else do
                             !s2 <- tryUp curBuf prevBuf cb1 rowBytes bs1
                             if s2 < bs1
                               then pure (2 :: Word8, s2, cb1, bb1)
                               else pure (bf1, bs1, bb1, cb1)
                       -- Filter 3: Average
                       (!bf3, !bs3, !bb3, !cb3) <-
                         if bs2 == 0
                           then pure (bf2, bs2, bb2, cb2)
                           else do
                             !s3 <- tryAvg curBuf prevBuf cb2 rowBytes bpp bs2
                             if s3 < bs2
                               then pure (3 :: Word8, s3, cb2, bb2)
                               else pure (bf2, bs2, bb2, cb2)
                       -- Filter 4: Paeth
                       (!bf4, !bb4, !cb4) <-
                         if y == 0 || bs3 == 0
                           then pure (bf3, bb3, cb3)
                           else do
                             !s4 <- tryPaeth curBuf prevBuf cb3 rowBytes bpp bs3
                             if s4 < bs3
                               then pure (4 :: Word8, cb3, bb3)
                               else pure (bf3, bb3, cb3)
                       pokeByteOff outRow 0 bf4
                       copyBytes (plusPtr outRow 1)
                                 (if bf4 == 0 then curBuf else bb4)
                                 rowBytes
                       rowLoop (y + 1) prevBuf curBuf bb4 cb4
         rowLoop 0 buf0 buf1 buf2 buf3

-- Extract one scanline (RGB or RGBA) from the source RGBA UArray into a raw buffer.
loadRow :: UArray Int Word8 -> Int -> Int -> Int -> Ptr Word8 -> IO ()
loadRow !pix !w !bpp !y !dst
  | bpp == 4 = goRgba 0 (y * w * 4)
  | otherwise = goRgb 0 (y * w * 4) 0
  where
    !rowBytes4 = w * 4
    goRgba !d !s
      | d >= rowBytes4 = pure ()
      | otherwise = do
          pokeByteOff dst d       (unsafeAt pix s)
          pokeByteOff dst (d + 1) (unsafeAt pix (s + 1))
          pokeByteOff dst (d + 2) (unsafeAt pix (s + 2))
          pokeByteOff dst (d + 3) (unsafeAt pix (s + 3))
          goRgba (d + 4) (s + 4)
    goRgb !x !s !d
      | x >= w = pure ()
      | otherwise = do
          pokeByteOff dst d       (unsafeAt pix s)
          pokeByteOff dst (d + 1) (unsafeAt pix (s + 1))
          pokeByteOff dst (d + 2) (unsafeAt pix (s + 2))
          goRgb (x + 1) (s + 4) (d + 3)

scoreNone :: Ptr Word8 -> Int -> IO Int
scoreNone !cur !n = go 0 0
  where
    go !i !acc
      | i >= n = pure acc
      | otherwise = do
          !v <- peekByteOff cur i :: IO Word8
          go (i + 1) (acc + absSigned (fromIntegral v))

trySub :: Ptr Word8 -> Ptr Word8 -> Int -> Int -> Int -> IO Int
trySub !cur !dst !n !bpp !limit = goHead 0 0
  where
    goHead !i !acc
      | acc >= limit = pure acc
      | i >= bpp     = goTail i acc
      | otherwise = do
          !v <- peekByteOff cur i :: IO Word8
          pokeByteOff dst i v
          goHead (i + 1) (acc + absSigned (fromIntegral v))
    goTail !i !acc
      | acc >= limit || i >= n = pure acc
      | otherwise = do
          !v <- peekByteOff cur i :: IO Word8
          !a <- peekByteOff cur (i - bpp) :: IO Word8
          let !d = (fromIntegral v - fromIntegral a) .&. 0xFF :: Int
          pokeByteOff dst i (fromIntegral d :: Word8)
          goTail (i + 1) (acc + absSigned d)

tryUp :: Ptr Word8 -> Ptr Word8 -> Ptr Word8 -> Int -> Int -> IO Int
tryUp !cur !prev !dst !n !limit = go 0 0
  where
    go !i !acc
      | acc >= limit || i >= n = pure acc
      | otherwise = do
          !v <- peekByteOff cur i :: IO Word8
          !b <- peekByteOff prev i :: IO Word8
          let !d = (fromIntegral v - fromIntegral b) .&. 0xFF :: Int
          pokeByteOff dst i (fromIntegral d :: Word8)
          go (i + 1) (acc + absSigned d)

tryAvg :: Ptr Word8 -> Ptr Word8 -> Ptr Word8 -> Int -> Int -> Int -> IO Int
tryAvg !cur !prev !dst !n !bpp !limit = goHead 0 0
  where
    goHead !i !acc
      | acc >= limit = pure acc
      | i >= bpp     = goTail i acc
      | otherwise = do
          !v <- peekByteOff cur i :: IO Word8
          !b <- peekByteOff prev i :: IO Word8
          let !predB = fromIntegral b `unsafeShiftR` 1 :: Int
              !d     = (fromIntegral v - predB) .&. 0xFF :: Int
          pokeByteOff dst i (fromIntegral d :: Word8)
          goHead (i + 1) (acc + absSigned d)
    goTail !i !acc
      | acc >= limit || i >= n = pure acc
      | otherwise = do
          !v <- peekByteOff cur i :: IO Word8
          !a <- peekByteOff cur (i - bpp) :: IO Word8
          !b <- peekByteOff prev i :: IO Word8
          let !predB = (fromIntegral a + fromIntegral b) `unsafeShiftR` 1 :: Int
              !d     = (fromIntegral v - predB) .&. 0xFF :: Int
          pokeByteOff dst i (fromIntegral d :: Word8)
          goTail (i + 1) (acc + absSigned d)

tryPaeth :: Ptr Word8 -> Ptr Word8 -> Ptr Word8 -> Int -> Int -> Int -> IO Int
tryPaeth !cur !prev !dst !n !bpp !limit = goHead 0 0
  where
    -- For i < bpp, a = 0 and c = 0, so paeth 0 b 0 == b.
    goHead !i !acc
      | acc >= limit = pure acc
      | i >= bpp     = goTail i acc
      | otherwise = do
          !v <- peekByteOff cur i :: IO Word8
          !b <- peekByteOff prev i :: IO Word8
          let !d = (fromIntegral v - fromIntegral b) .&. 0xFF :: Int
          pokeByteOff dst i (fromIntegral d :: Word8)
          goHead (i + 1) (acc + absSigned d)
    goTail !i !acc
      | acc >= limit || i >= n = pure acc
      | otherwise = do
          !v <- peekByteOff cur i :: IO Word8
          !a <- peekByteOff cur (i - bpp) :: IO Word8
          !b <- peekByteOff prev i :: IO Word8
          !c <- peekByteOff prev (i - bpp) :: IO Word8
          let !p = paeth (fromIntegral a) (fromIntegral b) (fromIntegral c)
              !d = (fromIntegral v - p) .&. 0xFF :: Int
          pokeByteOff dst i (fromIntegral d :: Word8)
          goTail (i + 1) (acc + absSigned d)

-- Maximum IDAT payload size (1 MiB).
idatMaxChunk :: Int
idatMaxChunk = 1048576

-- Write PNG signature, IHDR, one or more IDAT chunks, and IEND into one
-- exact-sized ByteString.
assemblePng :: Int -> Int -> Word8 -> BS.ByteString -> BS.ByteString
assemblePng !w !h !colorType !zData =
  let !zLen    = BS.length zData
      !nIdats  = max 1 ((zLen + idatMaxChunk - 1) `quot` idatMaxChunk)
      !total   = 8 + 25 + (nIdats * 12 + zLen) + 12
  in unsafeDupablePerformIO $ BI.create total $ \outPtr -> do
       -- 8-byte PNG signature: 89 50 4E 47 0D 0A 1A 0A
       pokeByteOff outPtr 0 (137 :: Word8)
       pokeByteOff outPtr 1 (80  :: Word8)
       pokeByteOff outPtr 2 (78  :: Word8)
       pokeByteOff outPtr 3 (71  :: Word8)
       pokeByteOff outPtr 4 (13  :: Word8)
       pokeByteOff outPtr 5 (10  :: Word8)
       pokeByteOff outPtr 6 (26  :: Word8)
       pokeByteOff outPtr 7 (10  :: Word8)

       -- IHDR chunk (offset 8, length 13, total 25 bytes)
       writeWord32BE outPtr 8 13
       pokeByteOff outPtr 12 (73 :: Word8)  -- 'I'
       pokeByteOff outPtr 13 (72 :: Word8)  -- 'H'
       pokeByteOff outPtr 14 (68 :: Word8)  -- 'D'
       pokeByteOff outPtr 15 (82 :: Word8)  -- 'R'
       writeWord32BE outPtr 16 (fromIntegral w)
       writeWord32BE outPtr 20 (fromIntegral h)
       pokeByteOff outPtr 24 (8 :: Word8)   -- bit depth 8
       pokeByteOff outPtr 25 colorType      -- 2 (RGB) or 6 (RGBA)
       pokeByteOff outPtr 26 (0 :: Word8)   -- compression: deflate
       pokeByteOff outPtr 27 (0 :: Word8)   -- filter: adaptive
       pokeByteOff outPtr 28 (0 :: Word8)   -- interlace: none
       !ihdrCrc <- crc32Ptr (plusPtr outPtr 12) 17
       writeWord32BE outPtr 29 ihdrCrc

       -- IDAT chunk(s)
       !afterIdats <- BU.unsafeUseAsCStringLen zData $ \(srcCStr, _) -> do
         let !srcPtr = castPtr srcCStr :: Ptr Word8
             writeIdats !zOff !oPos
               | zOff >= zLen && oPos > 33 = pure oPos
               | otherwise = do
                   let !cLen = min idatMaxChunk (zLen - zOff)
                   writeWord32BE outPtr oPos (fromIntegral cLen)
                   pokeByteOff outPtr (oPos + 4) (73 :: Word8) -- 'I'
                   pokeByteOff outPtr (oPos + 5) (68 :: Word8) -- 'D'
                   pokeByteOff outPtr (oPos + 6) (65 :: Word8) -- 'A'
                   pokeByteOff outPtr (oPos + 7) (84 :: Word8) -- 'T'
                   copyBytes (plusPtr outPtr (oPos + 8)) (plusPtr srcPtr zOff) cLen
                   !cCrc <- crc32Ptr (plusPtr outPtr (oPos + 4)) (4 + cLen)
                   writeWord32BE outPtr (oPos + 8 + cLen) cCrc
                   writeIdats (zOff + cLen) (oPos + 12 + cLen)
         writeIdats 0 33

       -- IEND chunk (length 0, CRC = 0xAE426082)
       writeWord32BE outPtr afterIdats 0
       pokeByteOff outPtr (afterIdats + 4) (73 :: Word8) -- 'I'
       pokeByteOff outPtr (afterIdats + 5) (69 :: Word8) -- 'E'
       pokeByteOff outPtr (afterIdats + 6) (78 :: Word8) -- 'N'
       pokeByteOff outPtr (afterIdats + 7) (68 :: Word8) -- 'D'
       writeWord32BE outPtr (afterIdats + 8) 0xAE426082

{-# INLINE writeWord32BE #-}
writeWord32BE :: Ptr Word8 -> Int -> Word32 -> IO ()
writeWord32BE !p !o !v = do
  pokeByteOff p o       (fromIntegral (v `shiftR` 24) :: Word8)
  pokeByteOff p (o + 1) (fromIntegral (v `shiftR` 16) :: Word8)
  pokeByteOff p (o + 2) (fromIntegral (v `shiftR` 8)  :: Word8)
  pokeByteOff p (o + 3) (fromIntegral v               :: Word8)

------------------------------------------------------------------------------
-- Baseline JPEG Encoder (JFIF 1.01, 4:4:4 YCbCr, AAN float FDCT, Annex K)

-- | Encode RGBA pixels as a baseline JFIF JPEG at @quality@ (1-100,
-- clamped). Alpha is composited over white. 'Left' on a non-positive size,
-- a side above 65535 or a buffer of the wrong length; never throws.
encodeJpeg :: Int -> Int -> Int -> UArray Int Word8 -> Either String BS.ByteString
encodeJpeg !w !h !quality !pix = do
  validateRgba w h pix
  if w > 65535 || h > 65535
    then Left "JPEG dimensions exceed 65535"
    else Right (encodeJpegChecked w h (max 1 (min 100 quality)) pix)

-- Zigzag index (0..63) -> natural 8x8 row-major index (r*8 + c).
zigzagToNatural :: UArray Int Int
zigzagToNatural = listArray (0, 63)
  [  0,  1,  8, 16,  9,  2,  3, 10
  , 17, 24, 32, 25, 18, 11,  4,  5
  , 12, 19, 26, 33, 40, 48, 41, 34
  , 27, 20, 13,  6,  7, 14, 21, 28
  , 35, 42, 49, 56, 57, 50, 43, 36
  , 29, 22, 15, 23, 30, 37, 44, 51
  , 58, 59, 52, 45, 38, 31, 39, 46
  , 53, 60, 61, 54, 47, 55, 62, 63
  ]

-- ITU-T T.81 Annex K.1 standard luminance quantization table (natural order).
stdLumaQuant :: UArray Int Int
stdLumaQuant = listArray (0, 63)
  [ 16, 11, 10, 16,  24,  40,  51,  61
  , 12, 12, 14, 19,  26,  58,  60,  55
  , 14, 13, 16, 24,  40,  57,  69,  56
  , 14, 17, 22, 29,  51,  87,  80,  62
  , 18, 22, 37, 56,  68, 109, 103,  77
  , 24, 35, 55, 64,  81, 104, 113,  92
  , 49, 64, 78, 87, 103, 121, 120, 101
  , 72, 92, 95, 98, 112, 100, 103,  99
  ]

-- ITU-T T.81 Annex K.1 standard chrominance quantization table (natural order).
stdChromaQuant :: UArray Int Int
stdChromaQuant = listArray (0, 63)
  [ 17, 18, 24, 47, 99, 99, 99, 99
  , 18, 21, 26, 66, 99, 99, 99, 99
  , 24, 26, 56, 99, 99, 99, 99, 99
  , 47, 66, 99, 99, 99, 99, 99, 99
  , 99, 99, 99, 99, 99, 99, 99, 99
  , 99, 99, 99, 99, 99, 99, 99, 99
  , 99, 99, 99, 99, 99, 99, 99, 99
  , 99, 99, 99, 99, 99, 99, 99, 99
  ]

-- AAN FDCT scale factors: aanScale[0] = 1, aanScale[k] = cos(k*pi/16) * sqrt(2).
aanScale :: UArray Int Double
aanScale = listArray (0, 7)
  [ 1.0
  , 1.3870398453221475
  , 1.3065629648763766
  , 1.1758756024193588
  , 1.0
  , 0.7856949583871022
  , 0.5411961001461970
  , 0.2758993792829431
  ]

-- IJG quality scaling (libjpeg jpeg_quality_scaling), clamped to 1..255.
-- Returns (quantZZ :: UArray Int Word8, invQuantZZ :: UArray Int Double)
-- where both tables are indexed by zigzag position 0..63, and invQuantZZ folds
-- in the 1 / (8 * aanScale[u] * aanScale[v]) AAN post-scaling factor.
buildQuantTables :: Int -> UArray Int Int -> (UArray Int Word8, UArray Int Double)
buildQuantTables !q !baseTbl = (qZZ, invZZ)
  where
    !scale = if q < 50 then 5000 `quot` q else 200 - q * 2
    qAt !nat =
      let !v = (unsafeAt baseTbl nat * scale + 50) `quot` 100
      in max 1 (min 255 v)
    qZZ = listArray (0, 63)
      [ fromIntegral (qAt (unsafeAt zigzagToNatural k)) | k <- [0 .. 63] ]
    invZZ = listArray (0, 63)
      [ let !nat = unsafeAt zigzagToNatural k
            !u   = nat `shiftR` 3
            !v   = nat .&. 7
            !qv  = fromIntegral (qAt nat) :: Double
        in 1.0 / (8.0 * unsafeAt aanScale u * unsafeAt aanScale v * qv)
      | k <- [0 .. 63] ]

------------------------------------------------------------------------------
-- ITU-T T.81 Annex K.3 Standard Huffman Tables

dcLumaBits :: [Word8]
dcLumaBits = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0]

dcLumaVals :: [Word8]
dcLumaVals = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]

dcChromaBits :: [Word8]
dcChromaBits = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0]

dcChromaVals :: [Word8]
dcChromaVals = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]

acLumaBits :: [Word8]
acLumaBits = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125]

acLumaVals :: [Word8]
acLumaVals =
  [ 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12
  , 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07
  , 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08
  , 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52, 0xD1, 0xF0
  , 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16
  , 0x17, 0x18, 0x19, 0x1A, 0x25, 0x26, 0x27, 0x28
  , 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39
  , 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49
  , 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59
  , 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69
  , 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79
  , 0x7A, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89
  , 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98
  , 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7
  , 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6
  , 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5
  , 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2, 0xD3, 0xD4
  , 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2
  , 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA
  , 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8
  , 0xF9, 0xFA
  ]

acChromaBits :: [Word8]
acChromaBits = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 119]

acChromaVals :: [Word8]
acChromaVals =
  [ 0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21
  , 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71
  , 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91
  , 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33, 0x52, 0xF0
  , 0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34
  , 0xE1, 0x25, 0xF1, 0x17, 0x18, 0x19, 0x1A, 0x26
  , 0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38
  , 0x39, 0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48
  , 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58
  , 0x59, 0x5A, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68
  , 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78
  , 0x79, 0x7A, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87
  , 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96
  , 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5
  , 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4
  , 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3
  , 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA, 0xD2
  , 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA
  , 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9
  , 0xEA, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8
  , 0xF9, 0xFA
  ]

-- Build a 256-entry lookup table mapping symbol -> (bitLen << 16) | code
-- (canonical MSB-first JPEG Huffman codes, Annex C).
buildJpegHuff :: [Word8] -> [Word8] -> UArray Int Word32
buildJpegHuff bits vals = listArray (0, 255) [ lookupSym s | s <- [0 .. 255] ]
  where
    pairs = assign 1 0 bits vals
    assign :: Int -> Word32 -> [Word8] -> [Word8] -> [(Int, Word32)]
    assign _ _ [] _ = []
    assign !len !code (cnt : bs) vs =
      let !n = fromIntegral cnt :: Int
          (here, rest) = splitAt n vs
          emit !c []     = assign (len + 1) (c `shiftL` 1) bs rest
          emit !c (v:xs) = (fromIntegral v, (fromIntegral len `shiftL` 16) .|. c)
                         : emit (c + 1) xs
      in emit code here
    lookupSym s = case lookup s pairs of
      Just e  -> e
      Nothing -> 0

dcLumaHuff, dcChromaHuff, acLumaHuff, acChromaHuff :: UArray Int Word32
dcLumaHuff   = buildJpegHuff dcLumaBits   dcLumaVals
dcChromaHuff = buildJpegHuff dcChromaBits dcChromaVals
acLumaHuff   = buildJpegHuff acLumaBits   acLumaVals
acChromaHuff = buildJpegHuff acChromaBits acChromaVals

-- Prebuilt constant DHT segments (DC0, AC0, DC1, AC1) + SOS segment for 4:4:4.
dhtAndSosBytes :: BS.ByteString
dhtAndSosBytes = BS.pack $
     mkDht 0x00 dcLumaBits   dcLumaVals
  ++ mkDht 0x10 acLumaBits   acLumaVals
  ++ mkDht 0x01 dcChromaBits dcChromaVals
  ++ mkDht 0x11 acChromaBits acChromaVals
  ++ [ 0xFF, 0xDA, 0x00, 0x0C   -- SOS, length 12
     , 0x03                     -- 3 components
     , 0x01, 0x00               -- Y:  Td=0, Ta=0
     , 0x02, 0x11               -- Cb: Td=1, Ta=1
     , 0x03, 0x11               -- Cr: Td=1, Ta=1
     , 0x00, 0x3F, 0x00         -- Ss=0, Se=63, Ah/Al=0
     ]
  where
    mkDht tcTh bs vs =
      let len = 2 + 1 + 16 + length vs
      in [ 0xFF, 0xC4
         , fromIntegral (len `shiftR` 8)
         , fromIntegral (len .&. 0xFF)
         , tcTh ] ++ bs ++ vs

------------------------------------------------------------------------------
-- JPEG Header & Streaming MCU Encoder

jpegChunkCap :: Int
jpegChunkCap = 65536

-- Minimum headroom required before encoding one 4:4:4 MCU (3 blocks).
-- Worst-case entropy output per block is <= 418 bytes (even with 100% 0xFF
-- byte stuffing), so 2048 bytes per MCU is strictly safe.
jpegMcuHeadroom :: Int
jpegMcuHeadroom = 2048

encodeJpegChecked :: Int -> Int -> Int -> UArray Int Word8 -> BS.ByteString
encodeJpegChecked !w !h !q !pix =
  let (!qLumaZZ,   !invLumaZZ)   = buildQuantTables q stdLumaQuant
      (!qChromaZZ, !invChromaZZ) = buildQuantTables q stdChromaQuant
      !hdr = buildJpegHeader w h qLumaZZ qChromaZZ
      !mcuW = (w + 7) `shiftR` 3
      !mcuH = (h + 7) `shiftR` 3
  in unsafeDupablePerformIO $
       allocaBytes (3 * 64 * 8) $ \blkMem -> do
         let !yBlk  = blkMem :: Ptr Double
             !cbBlk = plusPtr blkMem (64 * 8) :: Ptr Double
             !crBlk = plusPtr blkMem (128 * 8) :: Ptr Double
         fp0 <- BI.mallocByteString jpegChunkCap
         let !ptr0 = unsafeForeignPtrToPtr fp0
         chunks <- encodeAllMcus w h mcuW mcuH pix
                                 invLumaZZ invChromaZZ
                                 yBlk cbBlk crBlk
                                 fp0 ptr0 0 [hdr]
         pure (BS.concat (reverse chunks))

buildJpegHeader :: Int -> Int -> UArray Int Word8 -> UArray Int Word8 -> BS.ByteString
buildJpegHeader !w !h !qLumaZZ !qChromaZZ = BS.concat [prefix, dhtAndSosBytes]
  where
    prefix = BS.pack $
      -- SOI
      [ 0xFF, 0xD8
      -- APP0 (JFIF 1.01, aspect ratio 1:1, no thumbnail)
      , 0xFF, 0xE0, 0x00, 0x10
      , 0x4A, 0x46, 0x49, 0x46, 0x00  -- "JFIF\0"
      , 0x01, 0x01                    -- version 1.01
      , 0x00                          -- density units: none (ratio)
      , 0x00, 0x01, 0x00, 0x01        -- Xdensity=1, Ydensity=1
      , 0x00, 0x00                    -- no thumbnail
      -- DQT 0 (Luminance, 8-bit, zigzag order)
      , 0xFF, 0xDB, 0x00, 0x43, 0x00
      ] ++ [ unsafeAt qLumaZZ k | k <- [0 .. 63] ] ++
      -- DQT 1 (Chrominance, 8-bit, zigzag order)
      [ 0xFF, 0xDB, 0x00, 0x43, 0x01
      ] ++ [ unsafeAt qChromaZZ k | k <- [0 .. 63] ] ++
      -- SOF0 (Baseline DCT, 8-bit, 3 components, 4:4:4 sampling)
      [ 0xFF, 0xC0, 0x00, 0x11
      , 0x08
      , fromIntegral (h `shiftR` 8), fromIntegral (h .&. 0xFF)
      , fromIntegral (w `shiftR` 8), fromIntegral (w .&. 0xFF)
      , 0x03
      , 0x01, 0x11, 0x00              -- Y:  1x1, quant 0
      , 0x02, 0x11, 0x01              -- Cb: 1x1, quant 1
      , 0x03, 0x11, 0x01              -- Cr: 1x1, quant 1
      ]

-- Encode all MCUs in raster order, streaming into 64 KiB chunks.
encodeAllMcus
  :: Int -> Int -> Int -> Int -> UArray Int Word8
  -> UArray Int Double -> UArray Int Double
  -> Ptr Double -> Ptr Double -> Ptr Double
  -> ForeignPtr Word8 -> Ptr Word8 -> Int -> [BS.ByteString]
  -> IO [BS.ByteString]
encodeAllMcus !w !h !mcuW !mcuH !pix !invLumaZZ !invChromaZZ !yBlk !cbBlk !crBlk =
  rowLoop 0 0 0 0 0 0
  where
    rowLoop !by !pY !pCb !pCr !bb !bc !fp !ptr !pos !acc
      | by >= mcuH = do
          -- Flush trailing bits (padded with 1-bits), stuff if 0xFF, append EOI.
          -- Ensure headroom for final flush + EOI (at most 16 bytes).
          (!fp1, !ptr1, !pos1, !acc1) <- ensureRoom 32 fp ptr pos acc
          !pos2 <- flushFinalBits ptr1 pos1 bb bc
          pokeByteOff ptr1 pos2       (0xFF :: Word8)
          pokeByteOff ptr1 (pos2 + 1) (0xD9 :: Word8)
          let !finalPos = pos2 + 2
          touchForeignPtr fp1
          let !lastChunk = BI.fromForeignPtr0 fp1 finalPos
          pure (lastChunk : acc1)
      | otherwise =
          colLoop by 0 pY pCb pCr bb bc fp ptr pos acc

    colLoop !by !bx !pY !pCb !pCr !bb !bc !fp !ptr !pos !acc
      | bx >= mcuW = rowLoop (by + 1) pY pCb pCr bb bc fp ptr pos acc
      | otherwise = do
          (!fp1, !ptr1, !pos1, !acc1) <- ensureRoom jpegMcuHeadroom fp ptr pos acc
          let !x0 = bx `shiftL` 3
              !y0 = by `shiftL` 3
          if x0 + 8 <= w && y0 + 8 <= h
            then extractBlockFast w pix x0 y0 yBlk cbBlk crBlk
            else extractBlockEdge w h pix x0 y0 yBlk cbBlk crBlk
          fdct2d yBlk
          (!pY', !bb1, !bc1, !pos2) <-
            encodeBlock yBlk invLumaZZ dcLumaHuff acLumaHuff pY ptr1 pos1 bb bc
          fdct2d cbBlk
          (!pCb', !bb2, !bc2, !pos3) <-
            encodeBlock cbBlk invChromaZZ dcChromaHuff acChromaHuff pCb ptr1 pos2 bb1 bc1
          fdct2d crBlk
          (!pCr', !bb3, !bc3, !pos4) <-
            encodeBlock crBlk invChromaZZ dcChromaHuff acChromaHuff pCr ptr1 pos3 bb2 bc2
          colLoop by (bx + 1) pY' pCb' pCr' bb3 bc3 fp1 ptr1 pos4 acc1

    ensureRoom !need !fp !ptr !pos !acc
      | pos + need <= jpegChunkCap = pure (fp, ptr, pos, acc)
      | otherwise = do
          touchForeignPtr fp
          let !chunk = BI.fromForeignPtr0 fp pos
          fpNew <- BI.mallocByteString jpegChunkCap
          let !ptrNew = unsafeForeignPtrToPtr fpNew
          pure (fpNew, ptrNew, 0, chunk : acc)

------------------------------------------------------------------------------
-- Pixel extraction (alpha over white + BT.601 JFIF RGB -> level-shifted YCbCr)

-- Fast exact (c * a + 255 * (255 - a) + 127) `quot` 255 for c, a in 0..255.
{-# INLINE overWhite #-}
overWhite :: Int -> Int -> Int
overWhite !c !a =
  let !x = c * a + 255 * (255 - a) + 127
  in (x + 1 + (x `unsafeShiftR` 8)) `unsafeShiftR` 8

-- Convert RGBA pixel at array offset @o@ into level-shifted Y, Cb, Cr in [-128, 127]
-- using libjpeg's exact 16-bit fixed-point BT.601 JFIF coefficients.
{-# INLINE storePixelYCbCr #-}
storePixelYCbCr :: UArray Int Word8 -> Int -> Ptr Double -> Ptr Double -> Ptr Double -> Int -> IO ()
storePixelYCbCr !pix !o !yBlk !cbBlk !crBlk !k = do
  let !r0 = fromIntegral (unsafeAt pix o)       :: Int
      !g0 = fromIntegral (unsafeAt pix (o + 1)) :: Int
      !b0 = fromIntegral (unsafeAt pix (o + 2)) :: Int
      !a0 = fromIntegral (unsafeAt pix (o + 3)) :: Int
      (!r, !g, !b) =
        if a0 == 255
          then (r0, g0, b0)
          else (overWhite r0 a0, overWhite g0 a0, overWhite b0 a0)
      !y  = (( 19595 * r + 38470 * g +  7471 * b + 32768) `shiftR` 16) - 128
      !cb = ((-11059 * r - 21709 * g + 32768 * b + 32767) `shiftR` 16)
      !cr = (( 32768 * r - 27439 * g -  5329 * b + 32767) `shiftR` 16)
  pokeElemOff yBlk  k (fromIntegral y  :: Double)
  pokeElemOff cbBlk k (fromIntegral cb :: Double)
  pokeElemOff crBlk k (fromIntegral cr :: Double)

-- Interior 8x8 block (no bounds clamping).
extractBlockFast :: Int -> UArray Int Word8 -> Int -> Int
                 -> Ptr Double -> Ptr Double -> Ptr Double -> IO ()
extractBlockFast !w !pix !x0 !y0 !yBlk !cbBlk !crBlk = goRow 0
  where
    goRow !dy
      | dy >= 8 = pure ()
      | otherwise = do
          let !rowOff = ((y0 + dy) * w + x0) * 4
              !dstRow = dy `shiftL` 3
          goCol 0 rowOff dstRow
          goRow (dy + 1)
    goCol :: Int -> Int -> Int -> IO ()
    goCol !dx !o !k
      | dx >= 8 = pure ()
      | otherwise = do
          storePixelYCbCr pix o yBlk cbBlk crBlk k
          goCol (dx + 1) (o + 4) (k + 1)

-- Edge 8x8 block: replicates the last valid row / column.
extractBlockEdge :: Int -> Int -> UArray Int Word8 -> Int -> Int
                 -> Ptr Double -> Ptr Double -> Ptr Double -> IO ()
extractBlockEdge !w !h !pix !x0 !y0 !yBlk !cbBlk !crBlk = goRow 0
  where
    !maxX = w - 1
    !maxY = h - 1
    goRow !dy
      | dy >= 8 = pure ()
      | otherwise = do
          let !sy     = min maxY (y0 + dy)
              !rowBase = sy * w
              !dstRow = dy `shiftL` 3
          goCol 0 rowBase dstRow
          goRow (dy + 1)
    goCol !dx !rowBase !k
      | dx >= 8 = pure ()
      | otherwise = do
          let !sx = min maxX (x0 + dx)
              !o  = (rowBase + sx) * 4
          storePixelYCbCr pix o yBlk cbBlk crBlk k
          goCol (dx + 1) rowBase (k + 1)

------------------------------------------------------------------------------
-- 2D Forward DCT (Arai, Agui, Nakajima 1988, Double precision)

-- In-place 2D AAN FDCT on an 8x8 row-major Double block.
-- Output scaling factor (8 * aanScale[u] * aanScale[v]) is absorbed into
-- 'invQuantZZ'.
fdct2d :: Ptr Double -> IO ()
fdct2d !blk = do
  rowPass 0
  colPass 0
  where
    rowPass !r
      | r >= 8 = pure ()
      | otherwise = do
          let !i = r `shiftL` 3
          !d0 <- peekElemOff blk i
          !d1 <- peekElemOff blk (i + 1)
          !d2 <- peekElemOff blk (i + 2)
          !d3 <- peekElemOff blk (i + 3)
          !d4 <- peekElemOff blk (i + 4)
          !d5 <- peekElemOff blk (i + 5)
          !d6 <- peekElemOff blk (i + 6)
          !d7 <- peekElemOff blk (i + 7)
          let !t0  = d0 + d7; !t7  = d0 - d7
              !t1  = d1 + d6; !t6  = d1 - d6
              !t2  = d2 + d5; !t5  = d2 - d5
              !t3  = d3 + d4; !t4  = d3 - d4
              !t10 = t0 + t3; !t13 = t0 - t3
              !t11 = t1 + t2; !t12 = t1 - t2
              !o0  = t10 + t11
              !o4  = t10 - t11
              !z1  = (t12 + t13) * 0.7071067811865476
              !o2  = t13 + z1
              !o6  = t13 - z1
              !u10 = t4 + t5
              !u11 = t5 + t6
              !u12 = t6 + t7
              !z5  = (u10 - u12) * 0.3826834323650898
              !z2  = 0.5411961001461970 * u10 + z5
              !z4  = 1.3065629648763766 * u12 + z5
              !z3  = u11 * 0.7071067811865476
              !z11 = t7 + z3
              !z13 = t7 - z3
              !o5  = z13 + z2
              !o3  = z13 - z2
              !o1  = z11 + z4
              !o7  = z11 - z4
          pokeElemOff blk i       o0
          pokeElemOff blk (i + 1) o1
          pokeElemOff blk (i + 2) o2
          pokeElemOff blk (i + 3) o3
          pokeElemOff blk (i + 4) o4
          pokeElemOff blk (i + 5) o5
          pokeElemOff blk (i + 6) o6
          pokeElemOff blk (i + 7) o7
          rowPass (r + 1)

    colPass !c
      | c >= 8 = pure ()
      | otherwise = do
          !d0 <- peekElemOff blk c
          !d1 <- peekElemOff blk (c + 8)
          !d2 <- peekElemOff blk (c + 16)
          !d3 <- peekElemOff blk (c + 24)
          !d4 <- peekElemOff blk (c + 32)
          !d5 <- peekElemOff blk (c + 40)
          !d6 <- peekElemOff blk (c + 48)
          !d7 <- peekElemOff blk (c + 56)
          let !t0  = d0 + d7; !t7  = d0 - d7
              !t1  = d1 + d6; !t6  = d1 - d6
              !t2  = d2 + d5; !t5  = d2 - d5
              !t3  = d3 + d4; !t4  = d3 - d4
              !t10 = t0 + t3; !t13 = t0 - t3
              !t11 = t1 + t2; !t12 = t1 - t2
              !o0  = t10 + t11
              !o4  = t10 - t11
              !z1  = (t12 + t13) * 0.7071067811865476
              !o2  = t13 + z1
              !o6  = t13 - z1
              !u10 = t4 + t5
              !u11 = t5 + t6
              !u12 = t6 + t7
              !z5  = (u10 - u12) * 0.3826834323650898
              !z2  = 0.5411961001461970 * u10 + z5
              !z4  = 1.3065629648763766 * u12 + z5
              !z3  = u11 * 0.7071067811865476
              !z11 = t7 + z3
              !z13 = t7 - z3
              !o5  = z13 + z2
              !o3  = z13 - z2
              !o1  = z11 + z4
              !o7  = z11 - z4
          pokeElemOff blk c        o0
          pokeElemOff blk (c + 8)  o1
          pokeElemOff blk (c + 16) o2
          pokeElemOff blk (c + 24) o3
          pokeElemOff blk (c + 32) o4
          pokeElemOff blk (c + 40) o5
          pokeElemOff blk (c + 48) o6
          pokeElemOff blk (c + 56) o7
          colPass (c + 1)

------------------------------------------------------------------------------
-- Quantization + Huffman Entropy Coding + MSB-first Bit Writer

-- Round half away from zero (matching libjpeg), compiling to cvttsd2si.
{-# INLINE roundDouble #-}
roundDouble :: Double -> Int
roundDouble !x
  | x >= 0.0  = truncate (x + 0.5)
  | otherwise = negate (truncate (0.5 - x))

{-# INLINE clampInt #-}
clampInt :: Int -> Int -> Int -> Int
clampInt !lo !hi !x
  | x < lo    = lo
  | x > hi    = hi
  | otherwise = x

-- Magnitude category (bit length of |v|) for non-zero v.
{-# INLINE magCat #-}
magCat :: Int -> Int
magCat !av = 64 - countLeadingZeros (fromIntegral av :: Word64)

-- Push @nb@ MSB-first bits (in [0, 2^nb - 1]) into the 64-bit accumulator and
-- flush 4 bytes whenever at least 32 bits are buffered.
{-# INLINE emitBits #-}
emitBits :: Ptr Word8 -> Int -> Word64 -> Int -> Int -> Word64
         -> IO (Word64, Int, Int)
emitBits !ptr !pos !bb !bc !nb !bits = do
  let !bb1 = (bb `shiftL` nb) .|. bits
      !bc1 = bc + nb
  if bc1 >= 32
    then do
      let !bc2 = bc1 - 32
          !w32 = fromIntegral (bb1 `shiftR` bc2) :: Word32
      !pos1 <- writeWord32Stuffed ptr pos w32
      pure (bb1, bc2, pos1)
    else pure (bb1, bc1, pos)

-- Write 4 big-endian bytes with JPEG 0xFF -> 0xFF 0x00 byte stuffing.
-- Fast-paths the >98% case where none of the 4 bytes is 0xFF.
{-# INLINE writeWord32Stuffed #-}
writeWord32Stuffed :: Ptr Word8 -> Int -> Word32 -> IO Int
writeWord32Stuffed !ptr !pos !w32 =
  let !inv   = complement w32
      !hasFF = ((inv - 0x01010101) .&. w32 .&. 0x80808080) /= 0
      !b0    = fromIntegral (w32 `shiftR` 24) :: Word8
      !b1    = fromIntegral (w32 `shiftR` 16) :: Word8
      !b2    = fromIntegral (w32 `shiftR` 8)  :: Word8
      !b3    = fromIntegral w32               :: Word8
  in if not hasFF
       then do
         pokeByteOff ptr pos       b0
         pokeByteOff ptr (pos + 1) b1
         pokeByteOff ptr (pos + 2) b2
         pokeByteOff ptr (pos + 3) b3
         pure (pos + 4)
       else do
         !p1 <- writeByteStuffed ptr pos b0
         !p2 <- writeByteStuffed ptr p1  b1
         !p3 <- writeByteStuffed ptr p2  b2
         writeByteStuffed ptr p3 b3

{-# INLINE writeByteStuffed #-}
writeByteStuffed :: Ptr Word8 -> Int -> Word8 -> IO Int
writeByteStuffed !ptr !pos !b = do
  pokeByteOff ptr pos b
  if b == 0xFF
    then do
      pokeByteOff ptr (pos + 1) (0x00 :: Word8)
      pure (pos + 2)
    else pure (pos + 1)

-- Flush all remaining whole bytes plus 1-bit padding of the final partial byte.
flushFinalBits :: Ptr Word8 -> Int -> Word64 -> Int -> IO Int
flushFinalBits !ptr !pos0 !bb !bc0 = go pos0 bc0
  where
    go !pos !bc
      | bc >= 8 = do
          let !bc' = bc - 8
              !b   = fromIntegral ((bb `shiftR` bc') .&. 0xFF) :: Word8
          !pos' <- writeByteStuffed ptr pos b
          go pos' bc'
      | bc > 0 = do
          let !sh  = 8 - bc
              !pad = (1 `shiftL` sh) - 1
              !b   = fromIntegral (((bb `shiftL` sh) .|. pad) .&. 0xFF) :: Word8
          writeByteStuffed ptr pos b
      | otherwise = pure pos

-- Quantize one transformed 8x8 block in zigzag order and emit its DC + AC
-- Huffman codes into the bitstream.
encodeBlock :: Ptr Double -> UArray Int Double
            -> UArray Int Word32 -> UArray Int Word32
            -> Int -> Ptr Word8 -> Int -> Word64 -> Int
            -> IO (Int, Word64, Int, Int)
encodeBlock !blk !invQZZ !dcTbl !acTbl !prevDC !ptr !pos0 !bb0 !bc0 = do
  -- DC coefficient (index 0)
  !d0 <- peekElemOff blk 0
  let !dc   = clampInt (-1024) 1023 (roundDouble (d0 * unsafeAt invQZZ 0))
      !diff = dc - prevDC
  (!bb1, !bc1, !pos1) <-
    if diff == 0
      then do
        let !e   = unsafeAt dcTbl 0
            !len = fromIntegral (e `shiftR` 16) :: Int
            !cod = fromIntegral (e .&. 0xFFFF)  :: Word64
        emitBits ptr pos0 bb0 bc0 len cod
      else do
        let !av    = abs diff
            !cat   = magCat av
            !extra = if diff > 0
                       then fromIntegral diff :: Word64
                       else fromIntegral ((diff - 1) .&. ((1 `shiftL` cat) - 1)) :: Word64
            !e     = unsafeAt dcTbl cat
            !len   = fromIntegral (e `shiftR` 16) :: Int
            !cod   = fromIntegral (e .&. 0xFFFF)  :: Word64
        emitBits ptr pos0 bb0 bc0 (len + cat) ((cod `shiftL` cat) .|. extra)

  -- AC coefficients (zigzag indices 1..63)
  let !zrlEntry = unsafeAt acTbl 0xF0
      !zrlLen   = fromIntegral (zrlEntry `shiftR` 16) :: Int
      !zrlCod   = fromIntegral (zrlEntry .&. 0xFFFF)  :: Word64
      !eobEntry = unsafeAt acTbl 0x00
      !eobLen   = fromIntegral (eobEntry `shiftR` 16) :: Int
      !eobCod   = fromIntegral (eobEntry .&. 0xFFFF)  :: Word64

      acLoop !k !zrun !bb !bc !pos
        | k >= 64 =
            if zrun > 0
              then do
                (!bb', !bc', !pos') <- emitBits ptr pos bb bc eobLen eobCod
                pure (dc, bb', bc', pos')
              else pure (dc, bb, bc, pos)
        | otherwise = do
            let !nat = unsafeAt zigzagToNatural k
            !dk <- peekElemOff blk nat
            let !v = clampInt (-1023) 1023 (roundDouble (dk * unsafeAt invQZZ k))
            if v == 0
              then acLoop (k + 1) (zrun + 1) bb bc pos
              else emitRun k zrun v bb bc pos

      emitRun !k !zrun !v !bb !bc !pos
        | zrun >= 16 = do
            (!bb', !bc', !pos') <- emitBits ptr pos bb bc zrlLen zrlCod
            emitRun k (zrun - 16) v bb' bc' pos'
        | otherwise = do
            let !av    = abs v
                !cat   = magCat av
                !extra = if v > 0
                           then fromIntegral v :: Word64
                           else fromIntegral ((v - 1) .&. ((1 `shiftL` cat) - 1)) :: Word64
                !sym   = (zrun `shiftL` 4) .|. cat
                !e     = unsafeAt acTbl sym
                !len   = fromIntegral (e `shiftR` 16) :: Int
                !cod   = fromIntegral (e .&. 0xFFFF)  :: Word64
            (!bb', !bc', !pos') <-
              emitBits ptr pos bb bc (len + cat) ((cod `shiftL` cat) .|. extra)
            acLoop (k + 1) 0 bb' bc' pos'

  acLoop 1 0 bb1 bc1 pos1
