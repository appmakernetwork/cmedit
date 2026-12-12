{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns #-}
-- | Content-addressed per-visual-row RGBA strip rasteriser for optional
-- Kitty graphical text editing (plan 0049).
--
-- Pure/ST core with no driver or terminal protocol dependencies:
--
-- * 'monoFont', 'monoBoldFont', 'monoItalicFont', 'monoBoldItalicFont' and
--   'builtinTextFaces' expose CMeDit's embedded hand-rolled monospace family
--   (@CMeDitMono-{Regular,Bold,Italic,BoldItalic}.ttf@ via
--   "Cmedit.FontMonoData" / "Cmedit.FontMonoStylesData"), available
--   immediately on frame 1 with zero system font scanning.
-- * 'buildRowStripKey' and 'buildRowStripKeySlice' inspect one visual row,
--   verify that every non-space cell is covered by the primary face or an
--   optional fallback face ('tfsFallbacks'), resolve attributes (bold,
--   italic/synthetic oblique, dim, reverse, underline, undercurl, strike,
--   2-cell wide glyphs) and colours into a packed 16-byte-per-cell
--   'ByteString' prefixed with a 64-bit FNV-1a digest for O(1) cache
--   rejection and zero hash collisions. Rows containing uncovered glyphs or
--   combining sequences return 'Nothing' so the terminal's native text shows
--   through untouched.
-- * 'renderRowStrip' updates a bounded per-style 'TextFaceCache' (1-phase
--   integer-snapped masks from "Cmedit.GlyphCache", ~17 KiB per ASCII face)
--   and paints one opaque @(cols * cw) × ch@ RGBA strip with coalesced
--   background fills, hinted glyphs, synthetic bold & anti-aliased oblique
--   italics, anti-aliased undercurls, underlines, strikethroughs and an
--   optional bar/block pixel cursor.
-- * 'subtractIntervals' computes disjoint visible horizontal pixel spans
--   around cell-rendered occluders for zero-upload 'kittyPlaceAt' clipping.
module Cmedit.TextStrip
  ( monoFont
  , monoBoldFont
  , monoItalicFont
  , monoBoldItalicFont
  , builtinFaceKey
  , builtinBoldFaceKey
  , builtinItalicFaceKey
  , builtinBoldItalicFaceKey
  , builtinTextFaces
  , TextFaceSet(..)
  , maxFallbackFaces
  , textFaceIds
  , TextMetrics(..)
  , maxTextPpem
  , maxRowStripPixels
  , textMetrics
  , TextFaceCache(..)
  , emptyTextFaceCache
  , textFaceCacheGlyphs
  , StripCursor(..)
  , RowStripKey(..)
  , buildRowStripKey, buildSurfaceRowStripKey
  , buildRowStripKeySlice
  , renderRowStrip, drawUndercurl
  , subtractIntervals
  ) where

import Control.Monad (when)
import Data.Array (Array, bounds)
import Data.Array.Base (unsafeAt)
import Data.Bits (shiftL, shiftR, xor, (.&.), (.|.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (foldl', sortOn)
import Data.Maybe (fromMaybe)
import qualified Data.Text as T
import Data.Word (Word32, Word64, Word8)
import Foreign.Ptr (Ptr)
import Foreign.Storable (peekByteOff, pokeByteOff)

import Cmedit.Font (Font, fontAscent, fontDescent, fontUnitsPerEm, glyphAdvance, glyphForChar, parseFont)
import Cmedit.FontMonoData (monoTTF)
import Cmedit.FontMonoStylesData (monoBoldTTF, monoItalicTTF, monoBoldItalicTTF)
import Cmedit.GlyphCache
  ( SingleMaskCache(..), blendRGB, blitMaskOpaque, fillRectRGBA, fitsPixelCap
  , populateSingleMissing, singleCacheFor, singleCacheForOblique, singleCacheSize )
import Cmedit.Types
  ( Cell(..), Color(..), Style(..), attrBold, attrDim, attrItalic, attrReverse
  , attrStrike, attrUndercurl, attrUnderline, hasAttr )
import Cmedit.Width (charWidth)

-- | Embedded hand-rolled monospace Regular face (@CMeDitMono-Regular.ttf@),
-- parsed once from read-only binary data.
monoFont :: Maybe Font
monoFont = either (const Nothing) Just (parseFont monoTTF)
{-# NOINLINE monoFont #-}

-- | Embedded hand-rolled monospace Bold face (@CMeDitMono-Bold.ttf@),
-- inflated and parsed lazily on first use.
monoBoldFont :: Maybe Font
monoBoldFont = either (const Nothing) Just (parseFont monoBoldTTF)
{-# NOINLINE monoBoldFont #-}

-- | Embedded hand-rolled monospace Italic face (@CMeDitMono-Italic.ttf@),
-- inflated and parsed lazily on first use.
monoItalicFont :: Maybe Font
monoItalicFont = either (const Nothing) Just (parseFont monoItalicTTF)
{-# NOINLINE monoItalicFont #-}

-- | Embedded hand-rolled monospace Bold Italic face
-- (@CMeDitMono-BoldItalic.ttf@), inflated and parsed lazily on first use.
monoBoldItalicFont :: Maybe Font
monoBoldItalicFont = either (const Nothing) Just (parseFont monoBoldItalicTTF)
{-# NOINLINE monoBoldItalicFont #-}

-- | Reserved negative face keys for the embedded CMeDit Mono family (clear of
-- positive 'FontProvider' keys).
builtinFaceKey, builtinBoldFaceKey, builtinItalicFaceKey, builtinBoldItalicFaceKey :: Int
builtinFaceKey           = -1
builtinBoldFaceKey       = -2
builtinItalicFaceKey     = -3
builtinBoldItalicFaceKey = -4

-- | Maximum number of fallback faces checked for codepoints absent from the
-- primary face (e.g. CJK, extra symbols).
maxFallbackFaces :: Int
maxFallbackFaces = 4

-- | Loaded monospace font family for graphical text strips. Bold, Italic and
-- BoldItalic are optional; when absent, Regular is used with synthetic 1 px
-- emboldening for Bold and 12° anti-aliased oblique shear for Italic.
-- 'tfsFallbacks' is consulted only for codepoints missing from the primary
-- face.
data TextFaceSet = TextFaceSet
  { tfsRegKey        :: !Int
  , tfsReg           :: !Font
  , tfsBoldKey       :: !(Maybe Int)
  , tfsBold          :: !(Maybe Font)
  , tfsItalicKey     :: !(Maybe Int)
  , tfsItalic        :: !(Maybe Font)
  , tfsBoldItalicKey :: !(Maybe Int)
  , tfsBoldItalic    :: !(Maybe Font)
  , tfsFallbacks     :: ![(Int, Font)]
  }

-- | Default 'TextFaceSet' built from CMeDit's embedded 4-style CMeDit Mono
-- family (Regular, Bold, Italic, Bold Italic; zero system font scan).
builtinTextFaces :: Maybe TextFaceSet
builtinTextFaces =
  (\f -> TextFaceSet
            builtinFaceKey f
            (builtinBoldFaceKey <$ monoBoldFont) monoBoldFont
            (builtinItalicFaceKey <$ monoItalicFont) monoItalicFont
            (builtinBoldItalicFaceKey <$ monoBoldItalicFont) monoBoldItalicFont
            [])
  <$> monoFont

-- | Stable identity tuple of the loaded faces, folded into 'RowStripKey'.
textFaceIds :: TextFaceSet -> (Int, Int, Int, Int, [Int])
textFaceIds tfs =
  ( tfsRegKey tfs
  , fromMaybe 0 (tfsBoldKey tfs)
  , fromMaybe 0 (tfsItalicKey tfs)
  , fromMaybe 0 (tfsBoldItalicKey tfs)
  , map fst (take maxFallbackFaces (tfsFallbacks tfs))
  )

-- | Maximum font ppem rendered by 'TextStrip'.
maxTextPpem :: Int
maxTextPpem = 96

-- | Overflow-safe ceiling on one row strip's pixel area (2 MP, e.g. 8192×256).
maxRowStripPixels :: Int
maxRowStripPixels = 8192 * 256

-- | Pixel metrics fitting the Regular monospace face cleanly into @(cw, ch)@.
data TextMetrics = TextMetrics
  { tmCw         :: !Int
  , tmCh         :: !Int
  , tmPpem       :: !Int
  , tmBaselineY  :: !Int
  , tmGlyphOffX  :: !Int
  , tmUnderlineY :: !Int
  , tmStrikeY    :: !Int
  , tmStrokePx   :: !Int
  } deriving (Eq, Ord, Show)

-- | Derive crisp pixel metrics from a monospace Regular face and cell size
-- @(cw, ch)@.
textMetrics :: Font -> Int -> Int -> TextMetrics
textMetrics f cw ch =
  let !upem = max 1 (fontUnitsPerEm f)
      !asc  = max 0.5 (fontAscent f)
      !desc = abs (min 0 (fontDescent f))
      !tot  = max 1.0 (asc + desc)
      !gM   = fromMaybe 0 (glyphForChar f 'M')
      !advEm = if gM > 0 then glyphAdvance f gM / upem else 0.6
      !ppemV = floor (fromIntegral ch / tot :: Double) :: Int
      !ppemH = if advEm > 0.1 then floor (fromIntegral cw / advEm :: Double) else ch
      !ppem  = max 6 (min maxTextPpem (min ppemV ppemH))
      !pp    = fromIntegral ppem :: Double
      !base0 = round ((fromIntegral ch - tot * pp) / 2 + asc * pp) :: Int
      !baseY = max 1 (min (ch - 1) base0)
      !offX  = max 0 (round ((fromIntegral cw - advEm * pp) / 2) :: Int)
      !stroke = max 1 (min 2 (round (fromIntegral ch / 14 :: Double) :: Int))
      !ulY    = min (ch - stroke) (baseY + max 1 (round (desc * pp * 0.45) :: Int))
      !stY    = max 0 (min (ch - stroke) (baseY - round (asc * pp * 0.36)))
  in TextMetrics cw ch ppem baseY offX ulY stY stroke

-- | Bounded per-style + per-fallback single-phase glyph-mask caches for the
-- active ppem.
data TextFaceCache = TextFaceCache
  { tfcPpem       :: !Int
  , tfcReg        :: !(Maybe SingleMaskCache)
  , tfcBold       :: !(Maybe SingleMaskCache)
  , tfcItalic     :: !(Maybe SingleMaskCache)
  , tfcBoldItalic :: !(Maybe SingleMaskCache)
  , tfcFallbacks  :: !(IM.IntMap SingleMaskCache)
  }

emptyTextFaceCache :: TextFaceCache
emptyTextFaceCache = TextFaceCache 0 Nothing Nothing Nothing Nothing IM.empty

-- | Total number of cached glyph masks across all style and fallback slots.
textFaceCacheGlyphs :: TextFaceCache -> Int
textFaceCacheGlyphs tfc =
  sz (tfcReg tfc) + sz (tfcBold tfc) + sz (tfcItalic tfc) + sz (tfcBoldItalic tfc)
    + sum (map singleCacheSize (IM.elems (tfcFallbacks tfc)))
  where
    sz = maybe 0 singleCacheSize

-- | Pixel cursor drawn on a row strip when the editor cursor sits on it.
data StripCursor = StripCursor
  { scCol   :: !Int
  , scColor :: !(Word8, Word8, Word8)
  , scBar   :: !Bool
  } deriving (Eq, Ord, Show)

-- | Exact, content-addressed key for one visual row strip.
-- 'rskHash' is compared first for O(1) cache rejection; remaining fields
-- guarantee zero hash collisions.
data RowStripKey = RowStripKey
  { rskHash   :: !Word64
  , rskCols   :: !Int
  , rskCw     :: !Int
  , rskCh     :: !Int
  , rskFaces  :: !(Int, Int, Int, Int, [Int])
  , rskCursor :: !(Maybe StripCursor)
  , rskCells  :: !BS.ByteString
  } deriving (Eq, Ord)

-- Packed cell byte stride and decor bit flags.
cellStride :: Int
cellStride = 16

flagUnderline, flagUndercurl, flagStrike, flagSynthBold, flagWide :: Word8
flagUnderline = 0x01
flagUndercurl = 0x02
flagStrike    = 0x04
flagSynthBold = 0x08
flagWide      = 0x40

faceSlotShift :: Int
faceSlotShift = 4

-- Pick (faceSlot 0..3, Font, synthBold) for a cell's bold/italic flags.
-- Slot 2 is Italic (either real tfsItalic or synthetic oblique of tfsReg);
-- Slot 3 is BoldItalic (real tfsBoldItalic or synthetic oblique of tfsBold).
pickFace :: TextFaceSet -> Bool -> Bool -> (Word8, Font, Bool)
pickFace tfs bold ital = case (bold, ital) of
  (False, False) -> (0, tfsReg tfs, False)
  (True,  False) -> case tfsBold tfs of
    Just f  -> (1, f, False)
    Nothing -> (0, tfsReg tfs, True)
  (False, True)  -> case tfsItalic tfs of
    Just f  -> (2, f, False)
    Nothing -> (2, tfsReg tfs, False)
  (True,  True)  -> case tfsBoldItalic tfs of
    Just f  -> (3, f, False)
    Nothing -> case tfsBold tfs of
      Just f  -> (3, f, False)
      Nothing -> case tfsItalic tfs of
        Just f  -> (2, f, True)
        Nothing -> (2, tfsReg tfs, True)
{-# INLINE pickFace #-}

-- Resolve a non-space character against the primary face first, then any
-- fallback face in 'tfsFallbacks'. Returns @(gid, faceSlot, fbIdx, synthBold)@
-- where @fbIdx == 0@ means primary face and @1..maxFallbackFaces@ indexes
-- 'tfsFallbacks'.
resolveGlyph :: TextFaceSet -> Bool -> Bool -> Char -> Maybe (Int, Word8, Word8, Bool)
resolveGlyph tfs bold ital !ch0 =
  let (!slot, !face, !synthB) = pickFace tfs bold ital
  in case glyphForChar face ch0 of
       Just g | g > 0 -> Just (g, slot, 0, synthB)
       _ -> case (if slot /= 0 then glyphForChar (tfsReg tfs) ch0 else Nothing) of
              Just g | g > 0 -> Just (g, if ital then 2 else 0, 0, bold)
              _ -> findFallback 1 (take maxFallbackFaces (tfsFallbacks tfs))
  where
    findFallback !_ [] = Nothing
    findFallback !idx ((_, fbFace) : rest) = case glyphForChar fbFace ch0 of
      Just g | g > 0 -> Just (g, 0, idx, bold)
      _              -> findFallback (idx + 1) rest
{-# INLINE resolveGlyph #-}

-- 64-bit FNV-1a helpers.
fnvOffset, fnvPrime :: Word64
fnvOffset = 14695981039346656037
fnvPrime  = 1099511628211

fnvByte :: Word64 -> Word8 -> Word64
fnvByte !h !b = (h `xor` fromIntegral b) * fnvPrime
{-# INLINE fnvByte #-}

fnvInt :: Word64 -> Int -> Word64
fnvInt !h !n =
  let !u = fromIntegral n :: Word64
      !h1 = fnvByte h  (fromIntegral (u .&. 0xFF))
      !h2 = fnvByte h1 (fromIntegral ((u `shiftR` 8) .&. 0xFF))
      !h3 = fnvByte h2 (fromIntegral ((u `shiftR` 16) .&. 0xFF))
  in fnvByte h3 (fromIntegral ((u `shiftR` 24) .&. 0xFF))
{-# INLINE fnvInt #-}

fnvBS :: Word64 -> BS.ByteString -> Word64
fnvBS !h0 !bs = go 0 h0
  where
    !len = BS.length bs
    go !i !h
      | i >= len = h
      | otherwise = go (i + 1) (fnvByte h (BU.unsafeIndex bs i))

-- | Build a content-addressed 'RowStripKey' for row @row@, columns
-- @[col0 .. col0 + stripCols - 1]@ of a full 'Screen' cell array (row stride
-- @scrCols@).
buildRowStripKey
  :: TextFaceSet
  -> TextMetrics
  -> (Bool -> Color -> (Word8, Word8, Word8))
  -> Array Int Cell
  -> Int          -- ^ Screen width (cells per row).
  -> Int          -- ^ 0-based screen row.
  -> Int          -- ^ 0-based starting column.
  -> Int          -- ^ Number of columns in the strip.
  -> Maybe StripCursor
  -> Maybe RowStripKey
buildRowStripKey tfs tm resolveCol cells scrCols row col0 stripCols mCur
  | row < 0 || col0 < 0 || col0 + stripCols > scrCols = Nothing
  | otherwise = buildRowStripKeyAt False tfs tm resolveCol cells (row * scrCols + col0) stripCols mCur

-- | Build a content-addressed 'RowStripKey' from a standalone 0-based row
-- slice @cells@ of length @>= stripCols@ (used for zoomed or smooth-scrolled
-- rows whose dimensions differ from the terminal cell grid).
buildRowStripKeySlice
  :: TextFaceSet
  -> TextMetrics
  -> (Bool -> Color -> (Word8, Word8, Word8))
  -> Array Int Cell
  -> Int          -- ^ Number of columns in the strip.
  -> Maybe StripCursor
  -> Maybe RowStripKey
buildRowStripKeySlice tfs tm resolveCol cells stripCols mCur =
  buildRowStripKeyAt False tfs tm resolveCol cells 0 stripCols mCur

-- A standalone surface has no terminal text behind it. Keep the rest of
-- the row visible if one symbol has no face. Preserve the original cell
-- widths and use the normal fallback fonts before substituting a glyph.
buildSurfaceRowStripKey :: TextFaceSet -> TextMetrics -> (Bool -> Color -> (Word8,Word8,Word8))
                        -> Array Int Cell -> Int -> Int -> Int -> Int -> Maybe StripCursor
                        -> Maybe RowStripKey
buildSurfaceRowStripKey tfs tm res cells cols row x n cur
  | row < 0 || x < 0 || x+n > cols = Nothing
  | otherwise = buildRowStripKeyAt True tfs tm res cells (row*cols+x) n cur

surfaceFallback :: Char -> Char
surfaceFallback c = case c of
  '│' -> '|'; '─' -> '-'; '▸' -> '>'; '▾' -> 'v'; '‹' -> '<'; '›' -> '>'
  '▲' -> '^'; '▼' -> 'v'; '×' -> 'x'; '…' -> '.'; '↵' -> '<'
  '█' -> '#'; '▀' -> '"'; '▄' -> '_'
  _ -> '?'

buildRowStripKeyAt
  :: Bool -> TextFaceSet
  -> TextMetrics
  -> (Bool -> Color -> (Word8, Word8, Word8))
  -> Array Int Cell
  -> Int          -- ^ Starting linear index in @cells@.
  -> Int          -- ^ Number of columns in the strip.
  -> Maybe StripCursor
  -> Maybe RowStripKey
buildRowStripKeyAt surface tfs tm resolveCol cells base stripCols mCur
  | stripCols <= 0 || cw <= 0 || ch <= 0 = Nothing
  | not (fitsPixelCap maxRowStripPixels (stripCols * cw) ch) = Nothing
  | base < lo || base + stripCols - 1 > hi = Nothing
  | not surface && not covered = Nothing
  | otherwise =
      let !packed = BI.unsafeCreate (stripCols * cellStride) $ \dst ->
            let writeCol !i
                  | i >= stripCols = pure ()
                  | otherwise = do
                      let !cell = unsafeAt cells (base + i)
                          !ch0  = cellChar cell
                          !st   = cellStyle cell
                          !at   = styleAttr st
                          !bold = hasAttr attrBold at
                          !ital = hasAttr attrItalic at
                          !rev  = hasAttr attrReverse at
                          !dim  = hasAttr attrDim at
                          (!gid32, !slot, !fbIdx, !synthB, !isWide)
                            | ch0 == ' ' || ch0 == '\0' = (0 :: Word32, 0 :: Word8, 0 :: Word8, False, False)
                            | otherwise = case resolveGlyph tfs bold ital ch0 of
                                Just (g, sl, fb, sb) -> (fromIntegral g, sl, fb, sb, charWidth ch0 == 2)
                                Nothing | surface, Just (g,sl,fb,sb) <- resolveGlyph tfs bold ital (surfaceFallback ch0) ->
                                  (fromIntegral g, sl, fb, sb, charWidth ch0 == 2)
                                Nothing -> (0, 0, 0, False, False)
                          !fg0  = resolveCol True (styleFg st)
                          !bg0  = resolveCol False (styleBg st)
                          (!fg1, !bg1) = if rev then (bg0, fg0) else (fg0, bg0)
                          !fg2  = if dim then blendRGB fg1 bg1 45 100 else fg1
                          (!fgR, !fgG, !fgB) = fg2
                          (!bgR, !bgG, !bgB) = bg1
                          (!ulR, !ulG, !ulB) = case styleUl st of
                            Default -> fg2
                            ulCol   -> resolveCol True ulCol
                          !decor = (if hasAttr attrUnderline at then flagUnderline else 0)
                               .|. (if hasAttr attrUndercurl at then flagUndercurl else 0)
                               .|. (if hasAttr attrStrike at then flagStrike else 0)
                               .|. (if synthB then flagSynthBold else 0)
                               .|. (if isWide then flagWide else 0)
                               .|. (slot `shiftL` faceSlotShift)
                          !off = i * cellStride
                      pokeByteOff dst off        (fromIntegral (gid32 .&. 0xFF) :: Word8)
                      pokeByteOff dst (off + 1)  (fromIntegral ((gid32 `shiftR` 8) .&. 0xFF) :: Word8)
                      pokeByteOff dst (off + 2)  (fromIntegral ((gid32 `shiftR` 16) .&. 0xFF) :: Word8)
                      pokeByteOff dst (off + 3)  (fromIntegral ((gid32 `shiftR` 24) .&. 0xFF) :: Word8)
                      pokeByteOff dst (off + 4)  fgR
                      pokeByteOff dst (off + 5)  fgG
                      pokeByteOff dst (off + 6)  fgB
                      pokeByteOff dst (off + 7)  bgR
                      pokeByteOff dst (off + 8)  bgG
                      pokeByteOff dst (off + 9)  bgB
                      pokeByteOff dst (off + 10) decor
                      pokeByteOff dst (off + 11) ulR
                      pokeByteOff dst (off + 12) ulG
                      pokeByteOff dst (off + 13) ulB
                      pokeByteOff dst (off + 14) fbIdx
                      pokeByteOff dst (off + 15) (0 :: Word8)
                      writeCol (i + 1)
            in writeCol 0
          !fids@(f0, f1, f2, f3, fbs) = textFaceIds tfs
          !h00 = fnvInt (fnvInt (fnvInt (fnvInt (fnvInt (fnvInt (fnvInt fnvOffset stripCols) cw) ch) f0) f1) f2) f3
          !h0  = foldl' fnvInt h00 fbs
          !h1  = case mCur of
            Nothing -> fnvByte h0 0
            Just (StripCursor cc (cr, cg, cb) isBar) ->
              fnvByte (fnvByte (fnvByte (fnvByte (fnvInt (fnvByte h0 1) cc) cr) cg) cb) (if isBar then 1 else 0)
          !h2 = fnvBS h1 packed
      in Just RowStripKey
           { rskHash   = h2
           , rskCols   = stripCols
           , rskCw     = cw
           , rskCh     = ch
           , rskFaces  = fids
           , rskCursor = mCur
           , rskCells  = packed
           }
  where
    !cw = tmCw tm
    !ch = tmCh tm
    (!lo, !hi) = bounds cells
    covered = checkCol 0 False
    checkCol !i !expectCont
      | i >= stripCols = True
      | otherwise =
          let !cell = unsafeAt cells (base + i)
              !ch0  = cellChar cell
          in if expectCont
               then if ch0 == '\0' && T.null (cellComb cell)
                      then checkCol (i + 1) False
                      else False
               else if not (T.null (cellComb cell))
                 then False
                 else if ch0 == ' '
                   then checkCol (i + 1) False
                   else if ch0 == '\0' || ch0 < ' '
                     then False
                     else
                       let !w0 = charWidth ch0
                       in if w0 /= 1 && w0 /= 2
                            then False
                            else if w0 == 2 && i + 1 >= stripCols
                              then False
                              else
                                let !at = styleAttr (cellStyle cell)
                                in case resolveGlyph tfs (hasAttr attrBold at) (hasAttr attrItalic at) ch0 of
                                     Just _  -> checkCol (i + 1) (w0 == 2)
                                     Nothing -> False

-- Unpack a little-endian Word32 GID from @packed@ at byte offset @off@.
unpackGid :: BS.ByteString -> Int -> Int
unpackGid !bs !off =
  let !b0 = fromIntegral (BU.unsafeIndex bs off)       :: Int
      !b1 = fromIntegral (BU.unsafeIndex bs (off + 1)) :: Int
      !b2 = fromIntegral (BU.unsafeIndex bs (off + 2)) :: Int
      !b3 = fromIntegral (BU.unsafeIndex bs (off + 3)) :: Int
  in b0 .|. (b1 `shiftL` 8) .|. (b2 `shiftL` 16) .|. (b3 `shiftL` 24)
{-# INLINE unpackGid #-}

-- | Render a validated 'RowStripKey' into an opaque @(cols * cw) × ch@ RGBA
-- 'ByteString', updating the bounded 'TextFaceCache' for any unseen glyphs.
renderRowStrip
  :: TextFaceSet
  -> TextMetrics
  -> TextFaceCache
  -> RowStripKey
  -> (TextFaceCache, BS.ByteString)
renderRowStrip tfs tm tfc0 key =
  let !cols   = rskCols key
      !cw     = rskCw key
      !ch     = rskCh key
      !w      = cols * cw
      !ppem   = tmPpem tm
      !packed = rskCells key
      !baseY  = tmBaselineY tm
      !offX   = tmGlyphOffX tm
      !ulY    = tmUnderlineY tm
      !stY    = tmStrikeY tm
      !stroke = tmStrokePx tm
      -- Ensure active single-phase caches match (faceKey, ppem, oblique).
      !scR0  = singleCacheFor (tfsRegKey tfs) (tfsReg tfs) ppem (tfcReg tfc0)
      !mScB0 = (\fk f -> singleCacheFor fk f ppem (tfcBold tfc0)) <$> tfsBoldKey tfs <*> tfsBold tfs
      -- Slot 2: real Italic if present, otherwise synthetic oblique of Regular.
      !(italFace, scI0) = case (tfsItalicKey tfs, tfsItalic tfs) of
        (Just ik, Just inf) -> (inf, singleCacheForOblique ik inf ppem False (tfcItalic tfc0))
        _ -> (tfsReg tfs, singleCacheForOblique (tfsRegKey tfs) (tfsReg tfs) ppem True (tfcItalic tfc0))
      -- Slot 3: real BoldItalic if present, otherwise synthetic oblique of Bold.
      !(mBiFace, mScBI0) = case (tfsBoldItalicKey tfs, tfsBoldItalic tfs) of
        (Just bik, Just bif) -> (Just bif, Just (singleCacheForOblique bik bif ppem False (tfcBoldItalic tfc0)))
        _ -> case (tfsBoldKey tfs, tfsBold tfs) of
               (Just bk, Just bf) -> (Just bf, Just (singleCacheForOblique bk bf ppem True (tfcBoldItalic tfc0)))
               _ -> (Nothing, Nothing)
      !fbs = take maxFallbackFaces (tfsFallbacks tfs)
      !fbCaches0 = IM.fromList
        [ (idx, singleCacheFor fk ff ppem (IM.lookup idx (tfcFallbacks tfc0)))
        | (idx, (fk, ff)) <- zip [1 ..] fbs ]
      !fbFonts = IM.fromList (zip [1 ..] (map snd fbs))
      -- Pass 1: collect missing GIDs per style slot and fallback slot.
      collectMiss !i !mR !mB !mI !mBI !mFB
        | i >= cols = (mR, mB, mI, mBI, mFB)
        | otherwise =
            let !off = i * cellStride
                !gid = unpackGid packed off
            in if gid <= 0
                 then collectMiss (i + 1) mR mB mI mBI mFB
                 else
                   let !fbIdx = fromIntegral (BU.unsafeIndex packed (off + 14)) :: Int
                   in if fbIdx > 0
                        then case IM.lookup fbIdx fbCaches0 of
                               Just sc | IM.notMember gid (smcMasks sc) ->
                                 collectMiss (i + 1) mR mB mI mBI
                                   (IM.insertWith IS.union fbIdx (IS.singleton gid) mFB)
                               _ -> collectMiss (i + 1) mR mB mI mBI mFB
                        else
                          let !slot = (BU.unsafeIndex packed (off + 10) `shiftR` faceSlotShift) .&. 0x03
                          in case slot of
                               1 -> case mScB0 of
                                      Just sc | IM.notMember gid (smcMasks sc) ->
                                        collectMiss (i + 1) mR (IS.insert gid mB) mI mBI mFB
                                      _ -> collectMiss (i + 1) mR mB mI mBI mFB
                               2 -> if IM.notMember gid (smcMasks scI0)
                                      then collectMiss (i + 1) mR mB (IS.insert gid mI) mBI mFB
                                      else collectMiss (i + 1) mR mB mI mBI mFB
                               3 -> case mScBI0 of
                                      Just sc | IM.notMember gid (smcMasks sc) ->
                                        collectMiss (i + 1) mR mB mI (IS.insert gid mBI) mFB
                                      _ -> collectMiss (i + 1) mR mB mI mBI mFB
                               _ -> if IM.notMember gid (smcMasks scR0)
                                      then collectMiss (i + 1) (IS.insert gid mR) mB mI mBI mFB
                                      else collectMiss (i + 1) mR mB mI mBI mFB
      (!missR, !missB, !missI, !missBI, !missFB) =
        collectMiss 0 IS.empty IS.empty IS.empty IS.empty IM.empty
      !scR1   = populateSingleMissing (tfsReg tfs) scR0 missR
      !mScB1  = (\f sc -> populateSingleMissing f sc missB) <$> tfsBold tfs <*> mScB0
      !scI1   = populateSingleMissing italFace scI0 missI
      !mScBI1 = (\f sc -> populateSingleMissing f sc missBI) <$> mBiFace <*> mScBI0
      !fbCaches1 = IM.mapWithKey
        (\idx sc -> case (IM.lookup idx fbFonts, IM.lookup idx missFB) of
                      (Just ff, Just ms) -> populateSingleMissing ff sc ms
                      _                  -> sc)
        fbCaches0
      !tfc1   = TextFaceCache ppem (Just scR1) mScB1 (Just scI1) mScBI1 fbCaches1
      !masksR  = smcMasks scR1
      !masksB  = maybe masksR smcMasks mScB1
      !masksI  = smcMasks scI1
      !masksBI = maybe masksI smcMasks mScBI1
      lookupMask !fbIdx !slot !gid
        | fbIdx > 0 = IM.lookup fbIdx fbCaches1 >>= IM.lookup gid . smcMasks
        | otherwise = case slot of
            1 -> IM.lookup gid masksB
            2 -> IM.lookup gid masksI
            3 -> IM.lookup gid masksBI
            _ -> IM.lookup gid masksR
      -- Pass 2: paint coalesced backgrounds, glyphs, decorations, cursor.
      !rgba = BI.unsafeCreate (w * ch * 4) $ \dst -> do
        -- 2a. Coalesced solid background runs.
        let bgRuns !i
              | i >= cols = pure ()
              | otherwise = do
                  let !off0 = i * cellStride
                      !r0 = BU.unsafeIndex packed (off0 + 7)
                      !g0 = BU.unsafeIndex packed (off0 + 8)
                      !b0 = BU.unsafeIndex packed (off0 + 9)
                      findEnd !j
                        | j >= cols = j
                        | otherwise =
                            let !oj = j * cellStride
                            in if BU.unsafeIndex packed (oj + 7) == r0
                                  && BU.unsafeIndex packed (oj + 8) == g0
                                  && BU.unsafeIndex packed (oj + 9) == b0
                                 then findEnd (j + 1)
                                 else j
                      !end = findEnd (i + 1)
                  fillRectRGBA dst w ch (i * cw) 0 ((end - i) * cw) ch (r0, g0, b0)
                  bgRuns end
        bgRuns 0
        -- 2b. Glyphs + underline / undercurl / strikethrough.
        let drawCells !i
              | i >= cols = pure ()
              | otherwise = do
                  let !off   = i * cellStride
                      !gid   = unpackGid packed off
                      !decor = BU.unsafeIndex packed (off + 10)
                      !fbIdx = fromIntegral (BU.unsafeIndex packed (off + 14)) :: Int
                      !x0    = i * cw
                      !cellW = if decor .&. flagWide /= 0 then 2 * cw else cw
                  when (gid > 0) $ do
                    let !slot  = (decor `shiftR` faceSlotShift) .&. 0x03
                        !fgRgb = ( BU.unsafeIndex packed (off + 4)
                                 , BU.unsafeIndex packed (off + 5)
                                 , BU.unsafeIndex packed (off + 6) )
                    case lookupMask fbIdx slot gid of
                      Just gm -> do
                        let !px = x0 + offX
                        blitMaskOpaque dst w ch px baseY fgRgb gm
                        when (decor .&. flagSynthBold /= 0) $
                          blitMaskOpaque dst w ch (px + 1) baseY fgRgb gm
                      Nothing -> pure ()
                  when (decor .&. (flagUnderline .|. flagUndercurl .|. flagStrike) /= 0) $ do
                    let !ulRgb = ( BU.unsafeIndex packed (off + 11)
                                 , BU.unsafeIndex packed (off + 12)
                                 , BU.unsafeIndex packed (off + 13) )
                    when (decor .&. flagUnderline /= 0) $
                      fillRectRGBA dst w ch x0 ulY cellW stroke ulRgb
                    when (decor .&. flagUndercurl /= 0) $
                      drawUndercurl dst w ch x0 cellW cellW ulY stroke ulRgb
                    when (decor .&. flagStrike /= 0) $ do
                      let !fgRgb = ( BU.unsafeIndex packed (off + 4)
                                   , BU.unsafeIndex packed (off + 5)
                                   , BU.unsafeIndex packed (off + 6) )
                      fillRectRGBA dst w ch x0 stY cellW stroke fgRgb
                  drawCells (i + 1)
        drawCells 0
        -- 2c. Pixel cursor (bar in insert mode, contrasting block in overwrite).
        case rskCursor key of
          Just (StripCursor cc curRgb@(cr, cg, cb) isBar)
            | cc >= 0 && cc < cols -> do
                let !cx = cc * cw
                if isBar
                  then fillRectRGBA dst w ch cx 0 (max 2 (cw `div` 6)) ch curRgb
                  else do
                    let !off   = cc * cellStride
                        !gid   = unpackGid packed off
                        !decor = BU.unsafeIndex packed (off + 10)
                        !fbIdx = fromIntegral (BU.unsafeIndex packed (off + 14)) :: Int
                        !curW  = if decor .&. flagWide /= 0 && cc + 1 < cols then 2 * cw else cw
                        !lum   = (299 * fromIntegral cr + 587 * fromIntegral cg + 114 * fromIntegral cb) :: Int
                        !invFg = if lum >= 128000 then (0x14, 0x14, 0x14) else (0xF8, 0xF8, 0xF8)
                    fillRectRGBA dst w ch cx 0 curW ch curRgb
                    when (gid > 0) $
                      case lookupMask fbIdx ((decor `shiftR` faceSlotShift) .&. 0x03) gid of
                        Just gm -> do
                          let !px = cx + offX
                          blitMaskOpaque dst w ch px baseY invFg gm
                          when (decor .&. flagSynthBold /= 0) $
                            blitMaskOpaque dst w ch (px + 1) baseY invFg gm
                        Nothing -> pure ()
          _ -> pure ()
  in (tfc1, rgba)

-- Anti-aliased continuous sine-wave undercurl across pixel span [x0 .. x0 + cw).
drawUndercurl :: Ptr Word8 -> Int -> Int -> Int -> Int -> Int -> Int -> Int -> (Word8, Word8, Word8) -> IO ()
drawUndercurl dst !w !h !x0 !cw !pitch !ulY !stroke (!r8, !g8, !b8) =
  let !period = max 6.0 (fromIntegral pitch * 0.75 :: Double)
      !omega  = (2 * pi) / period
      !amp    = max 1.0 (min 2.0 (fromIntegral h * 0.075 :: Double))
      !halfW  = max 0.55 (fromIntegral stroke * 0.55 :: Double)
      !baseCy = fromIntegral (min (h - 2) ulY) + 0.5 :: Double
      !sr     = fromIntegral r8 :: Int
      !sg     = fromIntegral g8 :: Int
      !sb     = fromIntegral b8 :: Int
      !xEnd   = min w (x0 + cw)
      colLoop !px
        | px >= xEnd = pure ()
        | otherwise = do
            let !cy  = baseCy + amp * sin (omega * fromIntegral px)
                !yLo = max 0 (floor (cy - halfW - 1))
                !yHi = min (h - 1) (ceiling (cy + halfW + 1))
                pixLoop !py
                  | py > yHi = pure ()
                  | otherwise = do
                      let !dist = abs ((fromIntegral py + 0.5) - cy)
                          !covF = max 0.0 (min 1.0 (halfW + 0.5 - dist))
                          !sa   = round (covF * 255) :: Int
                      when (sa > 0) $ do
                        let !off = (py * w + px) * 4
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
                      pixLoop (py + 1)
            pixLoop yLo
            colLoop (px + 1)
  in if x0 < xEnd then colLoop (max 0 x0) else pure ()

-- | Subtract a set of occluded half-open intervals @[(o0, o1)]@ from a base
-- span @(a, b)@, returning sorted non-empty visible sub-intervals @[(x0, x1)]@.
-- Used by "Cmedit.TextOverlay" for horizontal source-rect clipping around
-- narrow cell-rendered popups or dialogs without re-uploading any strip.
subtractIntervals :: (Int, Int) -> [(Int, Int)] -> [(Int, Int)]
subtractIntervals (a, b) occls
  | b <= a = []
  | otherwise =
      let clipped = sortOn fst
            [ (max a o0, min b o1)
            | (o0, o1) <- occls
            , o1 > a && o0 < b && o1 > o0 ]
          go !cur [] = [ (cur, b) | cur < b ]
          go !cur ((o0, o1) : rest)
            | o0 <= cur = go (max cur o1) rest
            | otherwise = (cur, o0) : go (max cur o1) rest
      in go a clipped
