{-# LANGUAGE BangPatterns, MagicHash #-}
-- | DEC sixel graphics decoder for the terminal panel's VT emulator.
--
-- Input is the body of a @DCS P1;P2;P3 q ... ST@ string: the bytes after the
-- final @q@, up to but not including the string terminator. Output is
-- straight RGBA, row-major, in a freshly allocated buffer (never a slice of
-- the input, so the caller may drop the body at once).
--
-- Semantics follow xterm / the VT340 and what modern terminals (foot) do:
--
-- * data bytes @0x3F..0x7E@: six vertical pixels (LSB on top) at the
--   current column of the current band; the column advances by one;
-- * @!Pn@ repeats the next data byte @Pn@ times (0 or absent means 1); a
--   repeat not followed by a data byte is dropped;
-- * @$@ returns to column 0 of the band, @-@ to column 0 of the next band;
-- * @#Pc@ selects colour register @Pc@; @#Pc;Pu;Px;Py;Pz@ defines it (and
--   selects it, as foot does): @Pu = 2@ RGB in percent, @Pu = 1@
--   HLS with the DEC hue origin (0 = blue, 120 = red, 240 = green). An
--   unknown @Pu@ only selects. Registers are @0..1023@; larger indices wrap.
--   Pixels store the colour, not the register: redefining a register does
--   not recolour what was already drawn;
-- * @"Pan;Pad;Ph;Pv@ declares the image size; the aspect ratio (Pan/Pad,
--   and the DCS P1) is ignored, pixels are 1:1;
-- * everything else (CR/LF, other controls, unknown bytes) is ignored.
--
-- The image is @max(declared, drawn)@ in each direction: the drawn width is
-- the furthest column any data byte reached (a @?@, which sets no pixel,
-- still advances it), the drawn height is one past the lowest pixel actually
-- set. Pixels never written are 'soBg' (opaque) or, with 'soTransparent',
-- alpha 0.
--
-- Bounds (hostile input is a 'Left', never an exception or a hang):
--
-- * a width or height (declared or drawn) above 'maxSixelDim' is a 'Left',
--   and the scan stops at the first data byte that crosses it, so
--   @!999999999~@ costs nothing;
-- * @width * height > soMaxPixels@ is a 'Left';
-- * an image with no area (empty body, only controls, or a declared or
--   drawn size of zero in either direction) is a 'Left' ("nothing to show");
-- * painting work is bounded: the pixels written, overdraw included, may
--   not exceed @'maxOverdraw' * width * height@ (plus a small allowance),
--   else 'Left'. Real encoders write each pixel about once; input that
--   returns with @$@ to repaint the same wide band over and over would
--   otherwise cost time quadratic in its length;
-- * numeric parameters saturate, so long digit runs cannot overflow.
--
-- Two passes over the body: the first computes the extent and the work
-- without allocating per pixel; the second allocates the output once and
-- paints with 32-bit stores. The result is lazy like any pure value: a
-- caller that wants the body freed should force it (a 1920x1080
-- full-colour image of 2-5 MB decodes in 20-50 ms at -O2).
module Cmedit.Sixel
  ( SixelOpts(..)
  , SixelImage(..)
  , decodeSixel
  , maxSixelDim
  ) where

import Data.Bits ((.&.), (.|.), shiftL, unsafeShiftL, unsafeShiftR, countTrailingZeros)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BSU
import Data.Word (Word8, Word32)
import Foreign.Marshal.Alloc (allocaBytes)
import Foreign.Marshal.Utils (fillBytes)
import Foreign.Ptr (Ptr, castPtr, plusPtr, minusPtr)
import Foreign.Storable (peekByteOff, peekElemOff, pokeElemOff)
import GHC.ByteOrder (ByteOrder(..), targetByteOrder)
import GHC.Exts (Int(I#), indexWord8OffAddr#, word2Int#, word8ToWord#)
import System.IO.Unsafe (unsafeDupablePerformIO)

-- | Decoding options.
data SixelOpts = SixelOpts
  { soTransparent :: !Bool
    -- ^ DCS P2 == 1: pixels never written stay alpha 0; otherwise they are
    -- 'soBg' (alpha 255).
  , soBg          :: !(Word8, Word8, Word8)
    -- ^ Background for unwritten pixels when not transparent.
  , soMaxPixels   :: !Int
    -- ^ Hard cap on width*height; exceeding it is a 'Left'.
  }

-- | A decoded image.
data SixelImage = SixelImage
  { sxW    :: !Int
  , sxH    :: !Int
  , sxRGBA :: !BS.ByteString
    -- ^ Straight RGBA, row-major, exactly @sxW*sxH*4@ bytes, a fresh copy.
  }

-- | Largest width or height accepted, declared or drawn.
maxSixelDim :: Int
maxSixelDim = 10000

-- | Painting work allowed per output pixel (see the module notes).
maxOverdraw :: Int
maxOverdraw = 16

-- | Work allowed regardless of the image size, so tiny images that overdraw
-- a little are never refused.
overdrawSlack :: Int
overdrawSlack = 1048576

-- | Numeric parameters saturate here (well above every cap, far below
-- overflow even when multiplied together).
numCap :: Int
numCap = 1000000000

nRegs :: Int
nRegs = 1024

-- | Decode a sixel body (bytes after the DCS's final @q@, ST excluded).
decodeSixel :: SixelOpts -> BS.ByteString -> Either String SixelImage
decodeSixel opts body = unsafeDupablePerformIO $
  BSU.unsafeUseAsCStringLen body $ \(cp, len) -> do
    let p = castPtr cp :: Ptr Word8
    ext <- scanExtent p len
    case ext of
      Left e -> pure (Left e)
      Right (w, h, work)
        | w <= 0 || h <= 0 -> pure (Left "sixel: empty image")
        | w > maxSixelDim || h > maxSixelDim ->
            pure (Left ("sixel: image too large (" ++ show w ++ "x" ++ show h ++ ")"))
        | w * h > soMaxPixels opts ->
            pure (Left ("sixel: image exceeds the pixel cap (" ++ show w ++ "x" ++ show h ++ ")"))
        | work > maxOverdraw * w * h + overdrawSlack ->
            pure (Left "sixel: too much overdraw")
        | otherwise -> do
            out <- BI.create (w * h * 4) $ \op -> paint opts p len w h op
            pure (Right (SixelImage w h out))
{-# NOINLINE decodeSixel #-}

-- Byte access --------------------------------------------------------------

byteAt :: Ptr Word8 -> Int -> IO Word8
byteAt = peekByteOff
{-# INLINE byteAt #-}

isDigitB :: Word8 -> Bool
isDigitB c = c >= 0x30 && c <= 0x39
{-# INLINE isDigitB #-}

isDataB :: Word8 -> Bool
isDataB c = c >= 0x3F && c <= 0x7E
{-# INLINE isDataB #-}

-- | Read a decimal number at @i@ (possibly no digits, giving 0); returns
-- the saturated value and the index after the digits.
readNum :: Ptr Word8 -> Int -> Int -> IO (Int, Int)
readNum p len = go 0
  where
    go !acc !i
      | i >= len = pure (acc, i)
      | otherwise = do
          c <- byteAt p i
          if isDigitB c
            then go (min numCap (acc * 10 + fromIntegral (c - 0x30))) (i + 1)
            else pure (acc, i)
{-# INLINE readNum #-}

-- | Read a @;@-separated parameter list at @i@ into @buf@: at most @maxP@
-- values are stored (missing ones read as 0), the rest consumed. Returns
-- how many were stored and the index of the first byte that is neither a
-- digit nor @;@. A scratch buffer rather than a list: colour selections run
-- to hundreds of thousands in a full-colour image.
readParams :: Ptr Int -> Int -> Ptr Word8 -> Int -> Int -> IO (Int, Int)
readParams buf maxP p len = go 0
  where
    go !k !i = do
      (v, j) <- readNum p len i
      k' <- if k < maxP then pokeElemOff buf k v >> pure (k + 1) else pure k
      if j < len
        then do
          c <- byteAt p j
          if c == 0x3B then go k' (j + 1) else pure (k', j)
        else pure (k', j)
{-# INLINE readParams #-}

-- | Parameter @k@ of the last 'readParams', 0 when absent.
param :: Ptr Int -> Int -> Int -> IO Int
param buf n k = if k < n then peekElemOff buf k else pure 0
{-# INLINE param #-}

-- | For a six-bit value @b@: the low nibble is one past its highest set bit
-- (0 for 0), the high nibble its population count. A table, because
-- 'popCount' is an out-of-line call unless the build targets SSE4.2.
bitsInfo :: Int -> Int
bitsInfo (I# b) = I# (word2Int# (word8ToWord# (indexWord8OffAddr# tbl b)))
  where
    tbl = "\x00\x11\x12\x22\x13\x23\x23\x33\x14\x24\x24\x34\x24\x34\x34\x44\
          \\x15\x25\x25\x35\x25\x35\x35\x45\x25\x35\x35\x45\x35\x45\x45\x55\
          \\x16\x26\x26\x36\x26\x36\x36\x46\x26\x36\x36\x46\x36\x46\x46\x56\
          \\x26\x36\x36\x46\x36\x46\x46\x56\x36\x46\x46\x56\x46\x56\x56\x66"#
{-# INLINE bitsInfo #-}

-- Pass 1: extent ------------------------------------------------------------

-- | Width, height (max of declared and drawn) and painting work, or 'Left'
-- as soon as a data byte crosses 'maxSixelDim'.
scanExtent :: Ptr Word8 -> Int -> IO (Either String (Int, Int, Int))
scanExtent p len = allocaBytes (8 * 8) $ \buf ->
  let -- i: index; x: column; y: band top; mw/mh: drawn extent (mh without
      -- the current band); bo: OR of the current band's sixels; work:
      -- pixels to paint; dw/dh: declared size.
      go :: Int -> Int -> Int -> Int -> Int -> Int -> Int -> Int -> Int
         -> IO (Either String (Int, Int, Int))
      go !i !x !y !mw !mh !bo !work !dw !dh
        | i >= len = pure (Right (max mw dw, max (fold y mh bo) dh, work))
        | otherwise = do
            c <- byteAt p i
            if isDataB c
              then sixel (i + 1) 1 c
              else case c of
                0x21 -> do                                   -- '!'
                  (n, j) <- readNum p len (i + 1)
                  if j < len
                    then do
                      c2 <- byteAt p j
                      if isDataB c2 then sixel (j + 1) (max 1 n) c2
                                    else go j x y mw mh bo work dw dh
                    else go j x y mw mh bo work dw dh
                0x24 -> go (i + 1) 0 y mw mh bo work dw dh   -- '$'
                0x2D ->                                      -- '-'
                  go (i + 1) 0 (if y > maxSixelDim then y else y + 6)
                     mw (fold y mh bo) 0 work dw dh
                0x23 -> do                                   -- '#'
                  (_, j) <- readParams buf 0 p len (i + 1)
                  go j x y mw mh bo work dw dh
                0x22 -> do                                   -- '"'
                  (n, j) <- readParams buf 4 p len (i + 1)
                  dw' <- if n >= 3 then param buf n 2 else pure dw
                  dh' <- if n >= 4 then param buf n 3 else pure dh
                  go j x y mw mh bo work dw' dh'
                _ -> go (i + 1) x y mw mh bo work dw dh
        where
          sixel !j !n !c
            | x' > maxSixelDim = pure tooWide
            | otherwise =
                go j x' y (max mw x') mh (bo .|. b)
                   (work + n * (bitsInfo b `unsafeShiftR` 4)) dw dh
            where
              x' = x + n
              b = fromIntegral (c - 0x3F) :: Int
  in go 0 0 0 0 0 0 0 0 0
  where
    tooWide = Left "sixel: image too wide"
    -- The drawn height is folded in once per band from the OR of every
    -- sixel in it: a per-byte max would be an unpredictable branch on a
    -- dithered image.
    fold !y !mh !bo
      | bo == 0 = mh
      | otherwise = max mh (y + (bitsInfo bo .&. 15))

-- Pass 2: paint ---------------------------------------------------------------

-- | Pack a colour as the 32-bit word whose memory image is R,G,B,A.
packRGBA :: Word8 -> Word8 -> Word8 -> Word8 -> Word32
packRGBA r g b a = case targetByteOrder of
  LittleEndian -> fromIntegral r .|. (fromIntegral g `shiftL` 8)
                  .|. (fromIntegral b `shiftL` 16) .|. (fromIntegral a `shiftL` 24)
  BigEndian    -> (fromIntegral r `shiftL` 24) .|. (fromIntegral g `shiftL` 16)
                  .|. (fromIntegral b `shiftL` 8) .|. fromIntegral a
{-# INLINE packRGBA #-}

-- | Percent (clamped to 0..100) to a byte, rounded.
pct :: Int -> Word8
pct v = fromIntegral ((max 0 (min 100 v) * 255 + 50) `div` 100)

rgbPct :: Int -> Int -> Int -> Word32
rgbPct r g b = packRGBA (pct r) (pct g) (pct b) 255

-- | DEC HLS (hue origin at blue, so standard hue = (H + 240) mod 360;
-- lightness and saturation in percent) to an opaque colour.
hlsColour :: Int -> Int -> Int -> Word32
hlsColour h l s
  | sf == 0   = packRGBA lb lb lb 255
  | otherwise = packRGBA (chan (hk + 1 / 3)) (chan hk) (chan (hk - 1 / 3)) 255
  where
    hStd = (max 0 (min 360 h) + 240) `mod` 360
    hk = fromIntegral hStd / 360 :: Double
    lf = fromIntegral (max 0 (min 100 l)) / 100 :: Double
    sf = fromIntegral (max 0 (min 100 s)) / 100 :: Double
    q | lf < 0.5  = lf * (1 + sf)
      | otherwise = lf + sf - lf * sf
    p0 = 2 * lf - q
    toB v = fromIntegral (round (max 0 (min 1 v) * 255) :: Int) :: Word8
    lb = toB lf
    chan t0 =
      let t | t0 < 0 = t0 + 1
            | t0 > 1 = t0 - 1
            | otherwise = t0
          v | t < 1 / 6 = p0 + (q - p0) * 6 * t
            | t < 1 / 2 = q
            | t < 2 / 3 = p0 + (q - p0) * (2 / 3 - t) * 6
            | otherwise = p0
      in toB v

-- | The VT340 default palette (registers 0..15), in percent.
vt340 :: [(Int, Int, Int)]
vt340 =
  [ (0, 0, 0), (20, 20, 80), (80, 13, 13), (20, 80, 20)
  , (80, 20, 80), (20, 80, 80), (80, 80, 20), (53, 53, 53)
  , (26, 26, 26), (33, 33, 60), (60, 26, 26), (33, 60, 33)
  , (60, 33, 60), (33, 60, 60), (60, 60, 33), (80, 80, 80) ]

-- | Paint into the @w*h*4@ output buffer. The extent pass guaranteed every
-- set pixel lies inside; the stores are bounds-checked anyway (clipped), so
-- a divergence between the passes can never write out of bounds.
paint :: SixelOpts -> Ptr Word8 -> Int -> Int -> Int -> Ptr Word8 -> IO ()
paint opts p len w h op =
  allocaBytes (nRegs * 4) $ \pal -> allocaBytes (8 * 8) $ \buf ->
  allocaBytes 8 $ \dummy -> do
  let palW = castPtr pal :: Ptr Word32
      outW = castPtr op :: Ptr Word32
      npx = w * h
  -- background
  if soTransparent opts
    then fillBytes op 0 (npx * 4)
    else do
      let (br, bg, bb) = soBg opts
          bgw = packRGBA br bg bb 255
          fillBg !k | k >= npx = pure ()
                    | otherwise = pokeElemOff outW k bgw >> fillBg (k + 1)
      fillBg 0
  -- palette
  let black = packRGBA 0 0 0 255
      initPal !k | k >= nRegs = pure ()
                 | otherwise = pokeElemOff palW k black >> initPal (k + 1)
  initPal 0
  mapM_ (\(k, (r, g, b)) -> pokeElemOff palW k (rgbPct r g b)) (zip [0 ..] vt340)
  c0 <- peekElemOff palW 0
  let -- n words of colour col from word index k
      fillRun :: Int -> Int -> Word32 -> IO ()
      fillRun !k !n !col
        | n <= 0 = pure ()
        | otherwise = pokeElemOff outW k col >> fillRun (k + 1) (n - 1) col
      -- i: index; x: column; y: band top; col: current colour
      go :: Int -> Int -> Int -> Word32 -> IO ()
      go !i !x !y !col
        | i >= len = pure ()
        | otherwise = do
            c <- byteAt p i
            if isDataB c
              then sixel (i + 1) 1 c
              else case c of
                0x21 -> do
                  (n, j) <- readNum p len (i + 1)
                  if j < len
                    then do
                      c2 <- byteAt p j
                      if isDataB c2 then sixel (j + 1) (max 1 n) c2
                                    else go j x y col
                    else pure ()
                0x24 -> go (i + 1) 0 y col
                0x2D -> go (i + 1) 0 (if y > maxSixelDim then y else y + 6) col
                0x23 -> do
                  (n, j) <- readParams buf 5 p len (i + 1)
                  reg <- (.&. (nRegs - 1)) <$> param buf n 0
                  if n >= 5
                    then do
                      pu <- param buf n 1
                      px <- param buf n 2
                      py <- param buf n 3
                      pz <- param buf n 4
                      case pu of
                        1 -> pokeElemOff palW reg (hlsColour px py pz)
                        2 -> pokeElemOff palW reg (rgbPct px py pz)
                        _ -> pure ()
                    else pure ()
                  col' <- peekElemOff palW reg
                  go j x y col'
                0x22 -> do
                  (_, j) <- readParams buf 0 p len (i + 1)
                  go j x y col
                _ -> go (i + 1) x y col
        where
          sixel !j !n !c = do
            let b = fromIntegral (c - 0x3F) :: Int
                n' = min n (w - x)
            if n' == 1 && x >= 0
              then paintOne (b .&. rowMask y) (outW `plusPtr` ((y * w + x) * 4))
              else if n' > 0 && x >= 0 then paintBits b n' else pure ()
            go j (x + n) y col
            where
              -- A single sixel: six stores, each to its pixel when the bit
              -- is set and to a scratch word otherwise, so there is no
              -- branch on the (dither-random) bits.
              paintOne :: Int -> Ptr Word32 -> IO ()
              paintOne !bm !base = do
                let d = base `minusPtr` dummy
                    st !k = pokeElemOff
                      (dummy `plusPtr` ((d + k * w * 4) * ((bm `unsafeShiftR` k) .&. 1)))
                      0 col
                st 0 >> st 1 >> st 2 >> st 3 >> st 4 >> st 5
              -- a run: visit only the set bits (lowest first)
              paintBits !b !n'
                | b == 0 = pure ()
                | otherwise = do
                    let row = y + countTrailingZeros b
                    if row < h then fillRun (row * w + x) n' col else pure ()
                    paintBits (b .&. (b - 1)) n'
      -- the bits of a band at y that fall inside the image
      rowMask !y
        | h - y >= 6 = 63
        | h - y <= 0 = 0
        | otherwise = (1 `unsafeShiftL` (h - y)) - 1
  go 0 0 0 c0
