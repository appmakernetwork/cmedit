{-# LANGUAGE MagicHash #-}
{-# LANGUAGE UnboxedTuples #-}
-- | The terminal emulator's screen model (plan 0046): grid, modes, the
-- alternate screen, scroll regions, scrollback, and 'feed', which folds the
-- child's output into it. Pure; follows xterm (398), including pending wraps
-- under DECAWM off, through DECSTR and across resizes, saved cursors staying
-- at their screen row on resize without saving DECAWM, a second 1049 set
-- clearing the alternate screen, and DECSTBM requiring at least two rows.
--
-- Representation. The live grid is one unboxed array per row, two words per
-- cell: the code point (21 bits) with the underline colour above it, and the
-- style (foreground, background, attribute bits). Combining marks and OSC 8
-- links sit in a sparse per-row 'IM.IntMap'. A wide glyph is a head cell and
-- a continuation cell whose code point is 0. 'feed' thaws the active grid in
-- O(rows), copying a row only the first time it writes to it, so an older
-- 'VtScreen' is never changed.
--
-- Scrollback rows are packed: the cells up to the last non-blank one as
-- UTF-8 (a continuation is a 0 byte), then one 14-byte record per style
-- change, in a single 'ByteArray'. Measured (GHC.Stats live bytes after a
-- major GC) for 10 000 lines on a 120-column screen: 1.2 MiB of coloured
-- @ls@-like output (the spec checks this), 1.8 MiB of full-width lines with
-- 12 colour runs each. Throughput at -O2 is about 80 MB/s for typical
-- output fed in 64 KiB chunks.
--
-- Bounds: rows and columns 1..1000, scrollback by the cap given to
-- 'newVtScreen', 8 combining marks per cell, a kitty keyboard stack of 16
-- (flags masked to 'kittyFlagsHonoured', so the @CSI ? u@ reply claims only
-- what "Cmedit.VtKeys" does), a title stack of 10, REP up to one
-- screenful; the parser's own caps are in "Cmedit.Vt".
module Cmedit.VtScreen
  ( VtScreen
  , newVtScreen
  , feed
  , resizeVt
  , vtSize
  , vtModes
  , vtCursor
  , vtCursorShape
  , vtTitle
  , vtSyncHeld
  , vtAltActive
  , vtFirstAbs
  , vtScrollbackLen
  , vtLineCount
  , vtViewCells
  , vtLineText
  , vtTextRange
  , vtAllText
  , vtSetColors
  , vtSetNonce
  , vtSetHost
  , vtHost
  , vtPointerShape
  , vtCursorColor
  , vtViewPlaces
  , vtImage
  , vtHasPlaces
  , vtScreenText
  , vtScrollbackCap
  ) where

import Control.Monad (forM_, unless, when)
import Control.Monad.ST (ST, runST)
import Data.Array (Array, bounds, listArray, (!))
import Data.Array.Base (STUArray (..), UArray, numElements, unsafeAt, unsafeFreezeSTUArray,
                        unsafeNewArray_, unsafeRead, unsafeThawSTUArray, unsafeWrite)
import Data.Array.Byte (ByteArray(..))
import Data.Array.ST (freeze, getBounds, newArray, newArray_, runSTUArray, thaw)
import qualified Data.Array.Unboxed as U
import Data.Bits (complement, shiftL, shiftR, (.&.), (.|.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import Data.Char (isDigit, toLower)
import qualified Data.IntMap.Strict as IM
import Data.List (foldl')
import Data.Maybe (isJust)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.STRef (STRef, modifySTRef', newSTRef, readSTRef, writeSTRef)
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import Data.Word (Word8)
import GHC.Base (unsafeChr)
import GHC.Arr (STArray (..), freezeSTArray, thawSTArray, unsafeFreezeSTArray)
import GHC.Exts (ByteArray#, Int (I#), MutableByteArray#, copyMutableArray#, copyMutableByteArray#,
                 indexWord8Array#, int2Word#,
                 newByteArray#, sizeofByteArray#, unsafeFreezeByteArray#, word2Int#,
                 word8ToWord#, wordToWord8#, writeWord8Array#)
import GHC.ST (ST (..))

import qualified Data.IntSet as IS

import Cmedit.Caps (parseOscColor)
import Cmedit.Sixel (SixelImage(..), SixelOpts(..), decodeSixel)
import Cmedit.TermTypes
import Cmedit.Types
import Cmedit.Vt
import Cmedit.VtImage
import Cmedit.Width (charWidth, isInvisibleFormat)

------------------------------------------------------------------------------
-- Types

-- | Combining marks and the OSC 8 link of one cell.
data Extra = Extra !(Maybe Text) !Text

noExtra :: Extra
noExtra = Extra Nothing T.empty

-- | A frozen grid: rows of 2*cols words, soft-wrap columns, sparse extras.
--
-- A row's soft-wrap column is 0 when the row does not run on into the next
-- one, else the number of its cells that belong to the wrapped text: the
-- width when autowrap carried on from the last column, one less when a wide
-- glyph did not fit and moved down whole. It survives a resize, so a row
-- widened after it wrapped still joins without the new blanks. Writing the
-- last column clears it (the next autowrap sets it again), and so do DCH and
-- an ICH that leaves the last column blank: the row no longer runs on.
data Grid = Grid
  { gRows  :: !(Array Int (UArray Int Int))
  , gWrap  :: !(UArray Int Int)
  , gExtra :: !(Array Int (IM.IntMap Extra))
  }

-- | A packed scrollback row: (UTF-8 byte length * 2048 + soft-wrap column),
-- the UTF-8 text followed by the style runs, and the row's marks and links.
data SbRow = SbRow {-# UNPACK #-} !Int {-# UNPACK #-} !ByteArray !SbExtra

-- | Links as runs (a linked word would otherwise cost a map entry per cell
-- for as long as the scrollback keeps it).
data SbExtra = SbNone | SbExtra !(IM.IntMap Text) ![LinkRun]

-- | Cells [start, end) link to the target.
data LinkRun = LinkRun {-# UNPACK #-} !Int {-# UNPACK #-} !Int !Text

-- | DECSC state (as xterm: DECAWM is not saved).
data Saved = Saved
  { svX :: !Int, svY :: !Int, svWrap :: !Int, svPen0 :: !Int, svPen1 :: !Int
  , svCset :: !Int, svOrigin :: !Bool }

data RGB = RGB !Word8 !Word8 !Word8

-- | State that changes rarely; kept out of the register file.
data Cold = Cold
  { cModes       :: !VtModes
  , cOther       :: !Grid          -- the inactive screen (alternate, or primary while the alternate is up)
  , cSaveMain    :: !(Maybe Saved)
  , cSaveAlt     :: !(Maybe Saved)
  , cTitle       :: !Text
  , cTitles      :: ![Text]        -- XTWINOPS 22/23 stack
  , cShape       :: !CursorShape
  , cBlink       :: !Bool
  , cSync        :: !Bool
  , cKitty       :: ![Int]         -- the active screen's kitty stack below the current flags
  , cKittyO      :: !Int           -- the inactive screen's current flags
  , cKittyOS     :: ![Int]         -- and its stack
  , cFg          :: !RGB
  , cBg          :: !RGB
  , cLink        :: !(Maybe Text)
  , cCmd         :: !(Maybe Text)  -- OSC 633;E command line waiting for its C
  , cCmdOk       :: !Bool          -- and whether it carried 'cNonce'
  , cNonce       :: !BS.ByteString -- the shell integration's nonce ('vtSetNonce'); empty: none
  , cTabs        :: !(UArray Int Bool)
  , cHost        :: !VtHost        -- the real terminal ('vtSetHost')
  , cImg         :: !ImgStore      -- pictures and their placements ("Cmedit.VtImage")
  , cSixDM       :: !Bool          -- DECSDM (?80): sixels at the top left, no scrolling
  , cSixRight    :: !Bool          -- ?8452: the cursor ends right of a sixel picture
  , cPointer     :: !Text          -- OSC 22 pointer shape (sanitized); empty: the default
  , cCurCol      :: !(Maybe RGB)   -- OSC 12 cursor colour; Nothing: the default
  }

-- | The emulator: screen contents, modes, scrollback and the parser state.
data VtScreen = VtScreen
  { vsRegs   :: !(UArray Int Int)
  , vsGrid   :: !Grid
  , vsCold   :: !Cold
  , vsSb     :: !(Seq SbRow)
  , vsCap    :: !Int
  , vsParser :: !VtParser
  }

-- Register file (hot state). rWRAP is 1 for a pending wrap (set even with
-- DECAWM off, as xterm), else 0.
rCX, rCY, rWRAP, rPEN0, rPEN1, rTOP, rBOT, rROWS, rCOLS, rFLAGS, rCSET, rLAST, rFIRST, nRegs :: Int
rCX = 0; rCY = 1; rWRAP = 2; rPEN0 = 3; rPEN1 = 4; rTOP = 5; rBOT = 6; rROWS = 7
rCOLS = 8; rFLAGS = 9; rCSET = 10; rLAST = 11; rFIRST = 12; nRegs = 13

fAutowrap, fOrigin, fInsert, fLnm, fAlt, fLink :: Int
fAutowrap = 1; fOrigin = 2; fInsert = 4; fLnm = 8; fAlt = 16; fLink = 32

-- Cell word layout.
cpMask, colMask, bgMask :: Int
cpMask = 0x1fffff
colMask = 0x3ffffff
bgMask = colMask `shiftL` 26

attrShift :: Int
attrShift = 52

attrInvisible :: Int
attrInvisible = 128

------------------------------------------------------------------------------
-- Construction and queries

-- | A blank emulator: scrollback cap (lines), rows, columns.
newVtScreen :: Int -> Int -> Int -> VtScreen
newVtScreen cap r c =
  VtScreen
    { vsRegs = U.listArray (0, nRegs - 1) [0, 0, 0, 0, 0, 0, rows - 1, rows, cols, fAutowrap, 0, -1, 0]
    , vsGrid = blankGrid rows cols
    , vsCold = initCold rows cols
    , vsSb = Seq.empty
    , vsCap = max 0 cap
    , vsParser = groundParser }
  where rows = clampDim r; cols = clampDim c

initCold :: Int -> Int -> Cold
initCold rows cols = Cold
  { cModes = defaultVtModes, cOther = blankGrid rows cols, cSaveMain = Nothing, cSaveAlt = Nothing
  , cTitle = T.empty, cTitles = [], cShape = CursorBlock, cBlink = False, cSync = False
  , cKitty = [], cKittyO = 0, cKittyOS = []
  , cFg = RGB 255 255 255, cBg = RGB 0 0 0, cLink = Nothing, cCmd = Nothing
  , cCmdOk = False, cNonce = BS.empty
  , cTabs = defaultTabs cols
  , cHost = defaultVtHost, cImg = emptyStore, cSixDM = False, cSixRight = False
  , cPointer = T.empty, cCurCol = Nothing }

clampDim :: Int -> Int
clampDim = max 1 . min 1000

blankRowU :: Int -> UArray Int Int
blankRowU cols = U.listArray (0, 2 * cols - 1) (concat (replicate cols [0x20, 0]))

-- Every row shares one frozen blank array; the first write copies it.
blankGrid :: Int -> Int -> Grid
blankGrid rows cols =
  let !b = blankRowU cols
  in Grid (listArray (0, rows - 1) (replicate rows b))
          (U.listArray (0, rows - 1) (replicate rows 0))
          (listArray (0, rows - 1) (replicate rows IM.empty))

defaultTabs :: Int -> UArray Int Bool
defaultTabs cols = U.listArray (0, cols - 1) [c > 0 && c `mod` 8 == 0 | c <- [0 .. cols - 1]]

reg :: VtScreen -> Int -> Int
reg s k = vsRegs s `unsafeAt` k
{-# INLINE reg #-}

vtSize :: VtScreen -> (Int, Int)
vtSize s = (reg s rROWS, reg s rCOLS)

vtModes :: VtScreen -> VtModes
vtModes = cModes . vsCold

-- | The cursor (row, col) on the live screen; Nothing while DECTCEM hides it.
vtCursor :: VtScreen -> Maybe (Int, Int)
vtCursor s
  | vmCursorVisible (vtModes s) = Just (reg s rCY, min (reg s rCX) (reg s rCOLS - 1))
  | otherwise = Nothing

vtCursorShape :: VtScreen -> (CursorShape, Bool)
vtCursorShape s = (cShape (vsCold s), cBlink (vsCold s))

vtTitle :: VtScreen -> Text
vtTitle = cTitle . vsCold

-- | Synchronized output (?2026) is set: the child is in the middle of a frame.
vtSyncHeld :: VtScreen -> Bool
vtSyncHeld = cSync . vsCold

vtAltActive :: VtScreen -> Bool
vtAltActive s = reg s rFLAGS .&. fAlt /= 0

vtFirstAbs :: VtScreen -> Int
vtFirstAbs s = reg s rFIRST

vtScrollbackLen :: VtScreen -> Int
vtScrollbackLen = Seq.length . vsSb

vtLineCount :: VtScreen -> Int
vtLineCount s = vtScrollbackLen s + reg s rROWS

vtScrollbackCap :: VtScreen -> Int
vtScrollbackCap = vsCap

-- | The colours OSC 10/11 (and 12, the cursor) report: foreground, background.
vtSetColors :: (Word8, Word8, Word8) -> (Word8, Word8, Word8) -> VtScreen -> VtScreen
vtSetColors (fr, fg, fb) (br, bgc, bb) s =
  s { vsCold = (vsCold s) { cFg = RGB fr fg fb, cBg = RGB br bgc bb } }

-- | The nonce the shell integration appends to its OSC 633;E command lines
-- (@633;E;line;nonce@, as VS Code's). A line that carries it is reported
-- authenticated ('MarkExec'); one without it (or with another) came from
-- some program's output and is reported unauthenticated. The nonce itself
-- is never reported. Empty: no line is authenticated.
vtSetNonce :: BS.ByteString -> VtScreen -> VtScreen
vtSetNonce n s = s { vsCold = (vsCold s) { cNonce = BS.copy n } }

-- | What the editor knows about the real terminal ('VtHost'). Turning
-- graphics off drops the pictures.
vtSetHost :: VtHost -> VtScreen -> VtScreen
vtSetHost h s =
  let c = vsCold s
      img = if vhGraphics h then cImg c else emptyStore
  in s { vsCold = c { cHost = h, cImg = img } }

vtHost :: VtScreen -> VtHost
vtHost = cHost . vsCold

-- | The mouse pointer shape the program asked for (OSC 22); empty: none.
vtPointerShape :: VtScreen -> Text
vtPointerShape = cPointer . vsCold

-- | The cursor colour the program set (OSC 12), if any.
vtCursorColor :: VtScreen -> Maybe (Word8, Word8, Word8)
vtCursorColor s = case cCurCol (vsCold s) of
  Just (RGB r g b) -> Just (r, g, b)
  Nothing -> Nothing

vtHasPlaces :: VtScreen -> Bool
vtHasPlaces s = not (null (isPlaces (cImg (vsCold s))))

-- | The placements in the view scrolled @offset@ lines back (as
-- 'vtViewCells'), oldest first, each with the view row of its top (which
-- may be above the view).
vtViewPlaces :: VtScreen -> Int -> [(Int, VtPlace)]
vtViewPlaces s offset
  | null pls = []
  | vtAltActive s = [ (vpLine pl, pl) | pl <- pls, vpAlt pl, vpLine pl < rows, vpLine pl + vpRows pl > 0 ]
  | otherwise =
      let sbl = Seq.length (vsSb s)
          k = max 0 (min sbl offset)
          base = reg s rFIRST + sbl - k
      in [ (t, pl) | pl <- pls, not (vpAlt pl), let t = vpLine pl - base, t < rows, t + vpRows pl > 0 ]
  where
    pls = reverse (isPlaces (cImg (vsCold s)))
    rows = reg s rROWS

-- | A placement's picture.
vtImage :: VtScreen -> Int -> Maybe VtImg
vtImage s key = IM.lookup key (isImgs (cImg (vsCold s)))

primaryGrid :: VtScreen -> Grid
primaryGrid s = if vtAltActive s then cOther (vsCold s) else vsGrid s

------------------------------------------------------------------------------
-- Reading cells

decColor :: Int -> Color
decColor v = case v `shiftR` 24 of
  0 -> Default
  1 -> named (v .&. 15)
  2 -> Color256 (fromIntegral (v .&. 255))
  _ -> ColorRGB (fromIntegral (v `shiftR` 16)) (fromIntegral (v `shiftR` 8)) (fromIntegral v)
  where
    named i = case i of
      0 -> Black; 1 -> Red; 2 -> Green; 3 -> Yellow; 4 -> Blue; 5 -> Magenta; 6 -> Cyan; 7 -> White
      8 -> BrightBlack; 9 -> BrightRed; 10 -> BrightGreen; 11 -> BrightYellow
      12 -> BrightBlue; 13 -> BrightMagenta; 14 -> BrightCyan; _ -> BrightWhite

mkCell :: Int -> Int -> Maybe Extra -> Cell
mkCell w0 w1 mex =
  let cp = w0 .&. cpMask
      at = (w1 `shiftR` attrShift) .&. 0xff
      inv = at .&. attrInvisible /= 0
      st = StyleU (decColor (w1 .&. colMask)) (decColor ((w1 `shiftR` 26) .&. colMask))
                  (at .&. 127) (decColor ((w0 `shiftR` 21) .&. colMask))
      ch | cp == 0 = '\0'
         | inv = ' '
         | otherwise = unsafeChr cp
  in case mex of
       Nothing -> CellC ch st Nothing T.empty
       Just (Extra l cm) -> CellC ch st l (if inv then T.empty else cm)

rowCells :: Int -> UArray Int Int -> IM.IntMap Extra -> [Cell]
rowCells cols arr ex = map cellAt [0 .. cols - 1]
  where
    nullEx = IM.null ex
    cellAt c = mkCell (arr `unsafeAt` (2 * c)) (arr `unsafeAt` (2 * c + 1))
                      (if nullEx then Nothing else IM.lookup c ex)

-- | Row @vrow@ of the view scrolled @offset@ lines back (clamped); exactly
-- cols cells. On the alternate screen the offset is ignored.
vtViewCells :: VtScreen -> Int -> Int -> [Cell]
vtViewCells s offset vrow
  | vrow < 0 || vrow >= rows = replicate cols blankCell
  | vtAltActive s = live (vsGrid s) vrow
  | otherwise =
      let sbl = Seq.length (vsSb s)
          k = max 0 (min sbl offset)
          l = sbl - k + vrow
      in if l < sbl
           then let r = Seq.index (vsSb s) l
                    (arr, cut) = sbToRow cols r
                in rowCells cols arr (if cut then IM.delete (cols - 1) (sbExtras r) else sbExtras r)
           else live (vsGrid s) (l - sbl)
  where
    rows = reg s rROWS
    cols = reg s rCOLS
    live g r = rowCells cols (gRows g ! r) (gExtra g ! r)

-- | The text of one cell range of a row: continuation cells give nothing,
-- invisible text a space, combining marks follow their glyph.
rowString :: Int -> Int -> UArray Int Int -> IM.IntMap Extra -> String
rowString a b arr ex = go a
  where
    go c | c >= b = []
         | otherwise =
             let w0 = arr `unsafeAt` (2 * c)
                 w1 = arr `unsafeAt` (2 * c + 1)
                 cp = w0 .&. cpMask
                 inv = (w1 `shiftR` attrShift) .&. attrInvisible /= 0
             in if | cp == 0 -> go (c + 1)
                   | inv -> ' ' : go (c + 1)
                   | otherwise -> case IM.lookup c ex of
                       Just (Extra _ cm) | not (T.null cm) -> unsafeChr cp : T.unpack cm ++ go (c + 1)
                       _ -> unsafeChr cp : go (c + 1)

-- A line by absolute number: its cells (at its own width), extras, soft-wrap column.
lineAt :: VtScreen -> Int -> Maybe (Int, UArray Int Int, IM.IntMap Extra, Int)
lineAt s ab
  | i < 0 = Nothing
  | i < sbl = let r@(SbRow meta _ _) = Seq.index (vsSb s) i
                  w = max cols (sbCells r)
              in Just (w, fst (sbToRow w r), sbExtras r, sbWrapCol meta)
  | i - sbl < rows = let g = primaryGrid s; r = i - sbl
                     in Just (cols, gRows g ! r, gExtra g ! r, gWrap g `unsafeAt` r)
  | otherwise = Nothing
  where
    i = ab - reg s rFIRST
    sbl = Seq.length (vsSb s)
    rows = reg s rROWS
    cols = reg s rCOLS

-- | The text of an absolute line without trailing blanks, and whether it is
-- soft-wrapped into the next.
vtLineText :: VtScreen -> Int -> Maybe (Text, Bool)
vtLineText s ab = case lineAt s ab of
  Nothing -> Nothing
  Just (w, arr, ex, wc) -> Just (T.dropWhileEnd (== ' ') (T.pack (rowString 0 w arr ex)), wc > 0)

-- | Where a soft-wrapped row's text ends: at its wrap column, blanks
-- included (they were written: "hello " wrapping into "world"), or past it
-- when something was written there since.
wrapEnd :: Int -> UArray Int Int -> IM.IntMap Extra -> Int -> Int
wrapEnd w arr ex wc = min w (max wc (lastUsed (w - 1)))
  where
    lastUsed c | c < 0 = 0
               | arr `unsafeAt` (2 * c) .&. cpMask /= 0x20 || IM.member c ex = c + 1
               | otherwise = lastUsed (c - 1)

-- | Text from (abs line, col) inclusive to (abs line, col) exclusive: soft
-- wraps joined (a wrapped row's text runs to its wrap column, see 'Grid'),
-- hard line breaks as newlines, blanks before a hard break dropped.
vtTextRange :: VtScreen -> (Int, Int) -> (Int, Int) -> Text
vtTextRange s p q =
  let ((l0, c0), (l1, c1)) = if p <= q then (p, q) else (q, p)
      lo = vtFirstAbs s
      hi = lo + vtLineCount s - 1
      a = max lo l0
      b = min hi l1
      seg l = case lineAt s l of
        Nothing -> T.empty
        Just (w, arr, ex, wc) ->
          let from = if l == l0 then max 0 c0 else 0
              to   = if l == l1 then min w c1 else w
              txt  = T.pack (rowString from to arr ex)
          in if | l == b && to < w -> txt
                | l < b && wc > 0 -> T.pack (rowString from (min to (wrapEnd w arr ex wc)) arr ex)
                | l < b -> T.dropWhileEnd (== ' ') txt `T.snoc` '\n'
                | otherwise -> T.dropWhileEnd (== ' ') txt
  in if a > b then T.empty else T.concat (map seg [a .. b])

-- | Scrollback and the primary screen as one text, trailing empty lines
-- dropped; soft wraps joined as in 'vtTextRange'.
vtAllText :: VtScreen -> Text
vtAllText s =
  let lo = vtFirstAbs s
      line l = case lineAt s l of
        Nothing -> (T.empty, False)
        Just (w, arr, ex, wc)
          | wc > 0 -> (T.pack (rowString 0 (wrapEnd w arr ex wc) arr ex), True)
          | otherwise -> (T.dropWhileEnd (== ' ') (T.pack (rowString 0 w arr ex)), False)
      ls = map line [lo .. lo + vtLineCount s - 1]
      trimmed = reverse (dropWhile (\(t, _) -> T.null (T.dropWhileEnd (== ' ') t)) (reverse ls))
      join [] = []
      join [(t, _)] = [T.dropWhileEnd (== ' ') t]
      join ((t, wr) : rest) = (if wr then t else t `T.snoc` '\n') : join rest
  in T.concat (join trimmed)

-- | The active screen's rows as text, trailing blanks dropped (for tests and
-- debugging).
vtScreenText :: VtScreen -> [Text]
vtScreenText s =
  let g = vsGrid s
      cols = reg s rCOLS
  in [ T.dropWhileEnd (== ' ') (T.pack (rowString 0 cols (gRows g ! r) (gExtra g ! r)))
     | r <- [0 .. reg s rROWS - 1] ]

------------------------------------------------------------------------------
-- Packed scrollback rows

data MBA s = MBA (MutableByteArray# s)

newMBA :: Int -> ST s (MBA s)
newMBA (I# n) = ST (\s -> case newByteArray# n s of (# s', m #) -> (# s', MBA m #))

wr8 :: MBA s -> Int -> Int -> ST s ()
wr8 (MBA m) (I# i) (I# v) = ST (\s -> (# writeWord8Array# m i (wordToWord8# (int2Word# v)) s, () #))
{-# INLINE wr8 #-}

freezeMBA :: MBA s -> ST s ByteArray
freezeMBA (MBA m) = ST (\s -> case unsafeFreezeByteArray# m s of (# s', b #) -> (# s', ByteArray b #))

ix8 :: ByteArray -> Int -> Int
ix8 (ByteArray b) (I# i) = I# (word2Int# (word8ToWord# (indexWord8Array# b i)))
{-# INLINE ix8 #-}

baSize :: ByteArray -> Int
baSize (ByteArray b) = I# (sizeofByteArray# (b :: ByteArray#))

utf8Len :: Int -> Int
utf8Len cp | cp < 0x80 = 1 | cp < 0x800 = 2 | cp < 0x10000 = 3 | otherwise = 4
{-# INLINE utf8Len #-}

putUtf8 :: MBA s -> Int -> Int -> ST s Int
putUtf8 m t cp
  | cp < 0x80 = wr8 m t cp >> return (t + 1)
  | cp < 0x800 = do wr8 m t (0xc0 .|. (cp `shiftR` 6)); wr8 m (t + 1) (0x80 .|. (cp .&. 0x3f)); return (t + 2)
  | cp < 0x10000 = do
      wr8 m t (0xe0 .|. (cp `shiftR` 12)); wr8 m (t + 1) (0x80 .|. ((cp `shiftR` 6) .&. 0x3f))
      wr8 m (t + 2) (0x80 .|. (cp .&. 0x3f)); return (t + 3)
  | otherwise = do
      wr8 m t (0xf0 .|. (cp `shiftR` 18)); wr8 m (t + 1) (0x80 .|. ((cp `shiftR` 12) .&. 0x3f))
      wr8 m (t + 2) (0x80 .|. ((cp `shiftR` 6) .&. 0x3f)); wr8 m (t + 3) (0x80 .|. (cp .&. 0x3f))
      return (t + 4)

getUtf8 :: ByteArray -> Int -> (Int, Int)
getUtf8 ba i =
  let b0 = ix8 ba i
      cont k = ix8 ba (i + k) .&. 0x3f
  in if | b0 < 0x80 -> (b0, i + 1)
        | b0 < 0xe0 -> (((b0 .&. 0x1f) `shiftL` 6) .|. cont 1, i + 2)
        | b0 < 0xf0 -> (((b0 .&. 0x0f) `shiftL` 12) .|. (cont 1 `shiftL` 6) .|. cont 2, i + 3)
        | otherwise -> (((b0 .&. 0x07) `shiftL` 18) .|. (cont 1 `shiftL` 12) .|. (cont 2 `shiftL` 6) .|. cont 3, i + 4)
{-# INLINE getUtf8 #-}

runBytes :: Int
runBytes = 14

-- | Pack a row (2*cols words, soft-wrap column) for the scrollback.
packRow :: Int -> STUArray s Int Int -> IM.IntMap Extra -> Int -> ST s SbRow
packRow cols row ex wrapCol = do
  let rd = unsafeRead row
      sig c | c < 0 = return (-1)
            | otherwise = do
                w0 <- rd (2 * c); w1 <- rd (2 * c + 1)
                if w0 == 0x20 && w1 == 0 then sig (c - 1) else return c
  l0 <- sig (cols - 1)
  let n = 1 + case IM.lookupMax ex of
                Just (k, _) | k < cols -> max l0 k
                _ -> l0
      measure !c !tb !nr !ph !pw
        | c >= n = return (tb, nr)
        | otherwise = do
            w0 <- rd (2 * c); w1 <- rd (2 * c + 1)
            let h = w0 `shiftR` 21
            if h == ph && w1 == pw then measure (c + 1) (tb + utf8Len (w0 .&. cpMask)) nr ph pw
            else measure (c + 1) (tb + utf8Len (w0 .&. cpMask)) (nr + 1) h w1
  (tl, nr) <- measure 0 0 0 0 0
  m <- newMBA (tl + nr * runBytes)
  let text !c !t
        | c >= n = return ()
        | otherwise = do w0 <- rd (2 * c); t' <- putUtf8 m t (w0 .&. cpMask); text (c + 1) t'
      runs !c !t !ph !pw
        | c >= n = return ()
        | otherwise = do
            w0 <- rd (2 * c); w1 <- rd (2 * c + 1)
            let h = w0 `shiftR` 21
            if h == ph && w1 == pw then runs (c + 1) t ph pw
            else do
              wr8 m t (c .&. 0xff); wr8 m (t + 1) (c `shiftR` 8)
              forM_ [0 .. 7] $ \k -> wr8 m (t + 2 + k) ((w1 `shiftR` (8 * k)) .&. 0xff)
              forM_ [0 .. 3] $ \k -> wr8 m (t + 10 + k) ((h `shiftR` (8 * k)) .&. 0xff)
              runs (c + 1) (t + runBytes) h w1
  text 0 0
  runs 0 tl 0 0
  ba <- freezeMBA m
  let !sx = compressExtras ex
  return $! SbRow (tl * metaWrapSpan + wrapCol) ba sx

-- | Wrap columns are at most 1000 (the column cap), below this.
metaWrapSpan :: Int
metaWrapSpan = 2048

sbTextLen, sbWrapCol :: Int -> Int
sbTextLen meta = meta `quot` metaWrapSpan
sbWrapCol meta = meta `rem` metaWrapSpan

-- | The run list is built in full here: a lazy spine would keep the whole
-- per-cell map alive for as long as the scrollback keeps the row.
compressExtras :: IM.IntMap Extra -> SbExtra
compressExtras ex
  | IM.null ex = SbNone
  | otherwise = let !lr = strictList (runs [ (k, l) | (k, Extra (Just l) _) <- IM.toAscList ex ])
                in SbExtra combs lr
  where
    combs = IM.mapMaybe (\(Extra _ c) -> if T.null c then Nothing else Just c) ex
    runs ((k, l) : rest) = grow k (k + 1) l rest
    runs [] = []
    grow a b l ((k, l') : rest)
      | k == b && (ptrEq l l' || l == l') = grow a (b + 1) l rest
    grow a b l rest = LinkRun a b l : runs rest

sbExtras :: SbRow -> IM.IntMap Extra
sbExtras (SbRow _ _ SbNone) = IM.empty
sbExtras (SbRow _ _ (SbExtra cm lr)) =
  IM.unionWith (\(Extra l _) (Extra _ c) -> Extra l c)
    (IM.fromList [ (k, Extra (Just t) T.empty) | LinkRun a b t <- lr, k <- [a .. b - 1] ])
    (IM.map (Extra Nothing) cm)

-- | Cells stored in a packed row.
sbCells :: SbRow -> Int
sbCells (SbRow meta ba _) = go 0 0
  where
    tl = sbTextLen meta
    go !i !n | i >= tl = n
             | otherwise = go i' (n + 1) where (_, i') = getUtf8 ba i

-- | Unpack to exactly @cols@ cells: truncated (a cut wide glyph blanked) or
-- padded with default blanks. True when the last cell is a blanked head
-- (its marks and link are then not the blank's).
sbToRow :: Int -> SbRow -> (UArray Int Int, Bool)
sbToRow cols (SbRow meta ba _) = runST $ do
  arr <- newArray (0, 2 * cols - 1) 0
  forM_ [0 .. cols - 1] $ \c -> unsafeWrite arr (2 * c) 0x20
  let tl = sbTextLen meta
      total = baSize ba
      text !i !c
        | i >= tl = return (c, False)
        | c >= cols = return (c, True)
        | otherwise = do let (cp, i') = getUtf8 ba i
                         unsafeWrite arr (2 * c) cp
                         text i' (c + 1)
  (nc, cut) <- text 0 0
  let runAt j = ( ix8 ba j .|. (ix8 ba (j + 1) `shiftL` 8)
                , foldr (\k acc -> (acc `shiftL` 8) .|. ix8 ba (j + 2 + k)) 0 [0 .. 7]
                , foldr (\k acc -> (acc `shiftL` 8) .|. ix8 ba (j + 10 + k)) 0 [0 .. 3] )
      go j
        | j >= total = return ()
        | otherwise = do
            let (c0, w1, h) = runAt j
                cEnd = if j + runBytes < total then let (c', _, _) = runAt (j + runBytes) in c' else nc
            forM_ [c0 .. min nc cEnd - 1] $ \c -> do
              w0 <- unsafeRead arr (2 * c)
              unsafeWrite arr (2 * c) ((w0 .&. cpMask) .|. (h `shiftL` 21))
              unsafeWrite arr (2 * c + 1) w1
            go (j + runBytes)
  go tl
  blanked <- if not cut then return False else do
    w0 <- unsafeRead arr (2 * (cols - 1))
    if isWideCp (w0 .&. cpMask) then unsafeWrite arr (2 * (cols - 1)) 0x20 >> return True else return False
  a <- unsafeFreezeSTUArray arr
  return (a, blanked)

-- | A list with its spine and elements evaluated.
strictList :: [a] -> [a]
strictList [] = []
strictList (x : xs) = let !rest = strictList xs in x `seq` (x : rest)

-- | Push onto a stack of at most n, evaluated in full (a lazy 'take' would
-- chain a thunk per push).
pushCapped :: Int -> a -> [a] -> [a]
pushCapped n x xs = strictList (take n (x : xs))

isWideCp :: Int -> Bool
isWideCp cp = cp >= 0x1100 && charWidth (unsafeChr cp) == 2

------------------------------------------------------------------------------
-- The mutable world inside 'feed'

data MG s = MG
  { mRows  :: !(STArray s Int (STUArray s Int Int))
  , mOwn   :: !(STUArray s Int Word8)   -- bytes, so a scroll can memmove them
  , mWrap  :: !(STUArray s Int Int)     -- soft-wrap columns (see 'Grid')
  , mExtra :: !(STArray s Int (IM.IntMap Extra))
  }

data Env s = Env
  { eReg  :: !(STUArray s Int Int)
  , eG    :: !(STRef s (MG s))
  , eCold :: !(STRef s Cold)
  , eSb   :: !(STRef s (Seq SbRow))
  , eEv   :: !(STRef s [VtEvent])
  , eCap  :: !Int
  , eBs   :: !BS.ByteString
  , eScr  :: !(STRef s ScrollPend)
      -- ^ Region scrolls not yet applied to the placements ('imgScroll').
  }

-- | Consecutive scrolls of one region, summed: (alternate screen, the
-- anchor of row 0 then, top, bottom, rows moved, and the lowest and
-- highest the running total reached). Applied when anything next reads
-- the store ('getStore', 'flushScroll'), so a flood of line feeds or
-- SU/SD in a scroll region costs one pass over the placements, not one
-- per line. The sum is exact: a placement outside the region never moves;
-- one with a row in it moves with every step and goes at the first step
-- that leaves none of its rows there, which the extremes tell.
data ScrollPend = NoScroll | ScrollPend !Bool !Int !Int !Int !Int !Int !Int

thawGrid :: Grid -> ST s (MG s)
thawGrid g = do
  let hi = snd (bounds (gRows g))
  rows <- newArray_ (0, hi)
  forM_ [0 .. hi] $ \r -> unsafeThawSTUArray (gRows g ! r) >>= unsafeWrite rows r
  own <- newArray (0, hi) 0
  wrap <- thaw (gWrap g)
  -- The boxed arrays are copied with the primops: the generic thaw/freeze
  -- (all there is without the RULES, at -O0) fill the copy with thunks
  -- indexing the old array, chaining every feed's grid to the one before.
  extra <- thawSTArray (gExtra g)
  return (MG rows own wrap extra)

freezeGrid :: MG s -> ST s Grid
freezeGrid mg = do
  (_, hi) <- getBounds (mRows mg)
  fr <- newArray_ (0, hi) :: ST s (STArray s Int (UArray Int Int))
  forM_ [0 .. hi] $ \r -> unsafeRead (mRows mg) r >>= unsafeFreezeSTUArray >>= unsafeWrite fr r
  rows <- unsafeFreezeSTArray fr
  wrap <- freeze (mWrap mg)
  extra <- freezeSTArray (mExtra mg)
  return $! Grid rows wrap extra

rd :: Env s -> Int -> ST s Int
rd e = unsafeRead (eReg e)
{-# INLINE rd #-}

wr :: Env s -> Int -> Int -> ST s ()
wr e = unsafeWrite (eReg e)
{-# INLINE wr #-}

grid :: Env s -> ST s (MG s)
grid e = readSTRef (eG e)
{-# INLINE grid #-}

getCold :: Env s -> ST s Cold
getCold e = readSTRef (eCold e)

modCold :: Env s -> (Cold -> Cold) -> ST s ()
modCold e = modifySTRef' (eCold e)

modModes :: Env s -> (VtModes -> VtModes) -> ST s ()
modModes e f = modCold e (\c -> c { cModes = f (cModes c) })

emit :: Env s -> VtEvent -> ST s ()
emit e ev = modifySTRef' (eEv e) $ \evs -> case (ev, evs) of
  (VtBell, VtBell : _) -> evs
  _ -> ev : evs

reply :: Env s -> String -> ST s ()
reply e = emit e . VtReply . BC.pack

------------------------------------------------------------------------------
-- Pictures: the store's upkeep as the screen changes

getStore :: Env s -> ST s ImgStore
getStore e = flushScroll e >> cImg <$> getCold e
{-# INLINE getStore #-}

-- | The store as it is, region scrolls not yet applied: only for questions
-- a scroll cannot change the answer to from no to yes (are there any
-- placements, any sixel ones).
peekStore :: Env s -> ST s ImgStore
peekStore e = cImg <$> getCold e

-- | Apply the pending region scrolls ('ScrollPend') to the placements.
flushScroll :: Env s -> ST s ()
flushScroll e = do
  pend <- readSTRef (eScr e)
  case pend of
    NoScroll -> return ()
    ScrollPend alt base top bot d lo hi -> do
      writeSTRef (eScr e) NoScroll
      modCold e (\c -> c { cImg = mapPlaces (scrollPlace alt base top bot d lo hi) (cImg c) })

putStore :: Env s -> ImgStore -> ST s ()
putStore e st = modCold e (\c -> c { cImg = st })

-- | Whether the active screen is the alternate one, and the anchor
-- ('vpLine') of its screen row r.
anchorOf :: Env s -> Int -> ST s (Bool, Int)
anchorOf e r = do
  fl <- rd e rFLAGS
  if fl .&. fAlt /= 0 then return (True, r) else do
    first <- rd e rFIRST
    sbl <- Seq.length <$> readSTRef (eSb e)
    return (False, first + sbl + r)

-- | Cells [a, b) of screen row r were written or erased: a sixel picture
-- there loses them (a kitty placement is a layer of its own and stays).
sixErase :: Env s -> Int -> Int -> Int -> ST s ()
sixErase e r a b = do
  raw <- peekStore e
  st <- if isSixels raw > 0 && a < b then getStore e else return raw
  when (isSixels st > 0 && a < b) $ do
    (alt, line) <- anchorOf e r
    let hit pl = vpSixel pl && vpAlt pl == alt && line >= vpLine pl && line < vpLine pl + vpRows pl
                 && a < vpCol pl + vpCols pl && b > vpCol pl
        eraseIn pl =
          let j = line - vpLine pl
              cs = [ max a (vpCol pl) - vpCol pl .. min b (vpCol pl + vpCols pl) - 1 - vpCol pl ]
              er = foldl' (\acc i -> IS.insert (j * vpCols pl + i) acc) (vpErased pl) cs
          in if IS.size er >= vpCols pl * vpRows pl then Nothing else Just pl { vpErased = er }
    when (any hit (isPlaces st)) $
      putStore e $! mapPlaces (\pl -> if hit pl then eraseIn pl else Just pl) st

-- | Rows [top, bot] of the active screen moved by d rows (negative: up)
-- without the scrollback taking any: placements with a row there move
-- with them (kitty's rule: any row in the region, not just the top), and
-- go when none of their rows is left in it. Deferred and summed while the
-- scrolls keep to one region and direction ('ScrollPend').
imgScroll :: Env s -> Int -> Int -> Int -> ST s ()
imgScroll e top bot d = do
  st <- peekStore e
  unless (null (isPlaces st) || d == 0) $ do
    (alt, base) <- anchorOf e 0
    pend <- readSTRef (eScr e)
    case pend of
      ScrollPend a b t bo d0 lo hi
        | a == alt, b == base, t == top, bo == bot ->
            let d1 = d0 + d
            in writeSTRef (eScr e) $! ScrollPend a b t bo d1 (min lo d1) (max hi d1)
      _ -> do
        flushScroll e
        writeSTRef (eScr e) $! ScrollPend alt base top bot d d d

-- | One placement after rows [top, bot] (screen rows over anchor @base@)
-- of the alternate (or primary) screen moved by steps adding up to @d@,
-- whose running total went as low as @lo@ and as high as @hi@.
scrollPlace :: Bool -> Int -> Int -> Int -> Int -> Int -> Int -> VtPlace -> Maybe VtPlace
scrollPlace alt base top bot d lo hi pl
  | vpAlt pl /= alt = Just pl
  | r > bot || r + vpRows pl <= top = Just pl
  | r + lo + vpRows pl <= top || r + hi > bot = Nothing
  | otherwise = Just pl { vpLine = vpLine pl + d }
  where
    r = vpLine pl - base

-- | Placements on the active screen whose rows meet [r0, r1) go (ED 2, a
-- screen cleared by 1049).
imgClearRows :: Env s -> Int -> Int -> ST s ()
imgClearRows e r0 r1 = do
  st <- getStore e
  unless (null (isPlaces st)) $ do
    (alt, base) <- anchorOf e 0
    let meets pl = vpAlt pl == alt && vpLine pl - base < r1 && vpLine pl - base + vpRows pl > r0
    when (any meets (isPlaces st)) $ putStore e $! deletePlaces meets False [] st

-- | After a feed: placements the scrollback has dropped go.
imgPrune :: Env s -> ST s ()
imgPrune e = do
  st <- getStore e
  unless (null (isPlaces st)) $ do
    first <- rd e rFIRST
    let stale pl = not (vpAlt pl) && vpLine pl + vpRows pl <= first
    when (any stale (isPlaces st)) $ putStore e $! deletePlaces stale False [] st

-- | The row, writable: copied on the first write in this 'feed'.
wrow :: MG s -> Int -> Int -> ST s (STUArray s Int Int)
wrow mg r cols = do
  o <- unsafeRead (mOwn mg) r
  row <- unsafeRead (mRows mg) r
  if o /= 0 then return row else do
    new <- unsafeNewArray_ (0, 2 * cols - 1)
    let copy i | i >= 2 * cols = return ()
               | otherwise = unsafeRead row i >>= unsafeWrite new i >> copy (i + 1)
    copy 0
    unsafeWrite (mRows mg) r new
    unsafeWrite (mOwn mg) r 1
    return new
{-# INLINE wrow #-}

-- Background of erased cells: the pen's background only (BCE).
blankW1 :: Env s -> ST s Int
blankW1 e = (.&. bgMask) <$> rd e rPEN1

fillRow :: STUArray s Int Int -> Int -> Int -> ST s ()
fillRow row cols w1 = go 0
  where go c | c >= cols = return ()
             | otherwise = unsafeWrite row (2 * c) 0x20 >> unsafeWrite row (2 * c + 1) w1 >> go (c + 1)

newBlankRow :: Int -> Int -> ST s (STUArray s Int Int)
newBlankRow cols w1 = do
  row <- unsafeNewArray_ (0, 2 * cols - 1)
  fillRow row cols w1
  return row

-- | Blank a whole row (BCE) without copying it first.
blankRow :: Env s -> Int -> ST s ()
blankRow e r = do
  mg <- grid e
  cols <- rd e rCOLS
  sixErase e r 0 cols
  w1 <- blankW1 e
  o <- unsafeRead (mOwn mg) r
  if o /= 0 then unsafeRead (mRows mg) r >>= \row -> fillRow row cols w1
  else newBlankRow cols w1 >>= unsafeWrite (mRows mg) r >> unsafeWrite (mOwn mg) r 1
  unsafeWrite (mWrap mg) r 0
  unsafeWrite (mExtra mg) r IM.empty

dropRange :: Int -> Int -> IM.IntMap a -> IM.IntMap a
dropRange a b m
  | IM.null m = m
  | otherwise = let (lo, rest) = IM.split a m
                    (_, hi) = IM.split (b - 1) rest
                in IM.union lo hi

clearExtras :: MG s -> Int -> Int -> Int -> ST s ()
clearExtras mg r a b = do
  m <- unsafeRead (mExtra mg) r
  unless (IM.null m) $ unsafeWrite (mExtra mg) r $! dropRange a b m
{-# INLINE clearExtras #-}

-- | Drop the marks and link of one cell (it was blanked as half of a wide glyph).
dropExtra :: MG s -> Int -> Int -> ST s ()
dropExtra mg r c = do
  m <- unsafeRead (mExtra mg) r
  unless (IM.null m) $ unsafeWrite (mExtra mg) r $! IM.delete c m

-- | Before overwriting [a, b) of row r: a wide glyph cut by either edge
-- loses its other half, with that half's marks and link.
fixBounds :: MG s -> Int -> STUArray s Int Int -> Int -> Int -> Int -> ST s ()
fixBounds mg r row cols a b = do
  when (a > 0 && a < cols) $ do
    w0 <- unsafeRead row (2 * a)
    when (w0 .&. cpMask == 0) $ unsafeWrite row (2 * (a - 1)) 0x20 >> dropExtra mg r (a - 1)
  when (b > 0 && b < cols) $ do
    w0 <- unsafeRead row (2 * b)
    when (w0 .&. cpMask == 0) $ unsafeWrite row (2 * b) 0x20 >> dropExtra mg r b
{-# INLINE fixBounds #-}

-- | Blank every orphaned half of a wide glyph in [a, b]; the columns blanked.
fixRange :: STUArray s Int Int -> Int -> Int -> Int -> ST s [Int]
fixRange row cols a b = go (max 0 a) []
  where
    go c acc
      | c > min (cols - 1) b = return acc
      | otherwise = do
          cp <- (.&. cpMask) <$> unsafeRead row (2 * c)
          ok <- if cp == 0
                  then if c == 0 then return False
                       else isWideCp . (.&. cpMask) <$> unsafeRead row (2 * (c - 1))
                  else if not (isWideCp cp) then return True
                  else if c + 1 >= cols then return False
                  else (== 0) . (.&. cpMask) <$> unsafeRead row (2 * (c + 1))
          if ok then go (c + 1) acc else unsafeWrite row (2 * c) 0x20 >> go (c + 1) (c : acc)

-- | Set row r's soft-wrap column (0: the row does not run on).
setWrap :: MG s -> Int -> Int -> ST s ()
setWrap mg r v = unsafeWrite (mWrap mg) r v
{-# INLINE setWrap #-}

setWrapFlag :: Env s -> Int -> Int -> ST s ()
setWrapFlag e r v = grid e >>= \mg -> setWrap mg r v

------------------------------------------------------------------------------
-- feed

-- | Fold a chunk of the child's output into the screen. Any chunking gives
-- the same result: a split UTF-8 sequence or escape is carried in the
-- state. Events come back in stream order (consecutive bells coalesced).
feed :: BS.ByteString -> VtScreen -> (VtScreen, [VtEvent])
feed bs s
  | BS.null bs = (s, [])
  | otherwise = runST $ do
      regs <- thaw (vsRegs s)
      mg <- thawGrid (vsGrid s)
      gref <- newSTRef mg
      cref <- newSTRef (vsCold s)
      sref <- newSTRef (vsSb s)
      eref <- newSTRef []
      scr <- newSTRef NoScroll
      let e = Env regs gref cref sref eref (vsCap s) bs scr
          loop !i p = case vtStep p bs i of
            Done p' -> return p'
            Step op p' j -> exec e op >> loop j p'
      p <- loop 0 (vsParser s)
      flushScroll e
      imgPrune e
      regs' <- freeze regs
      g <- grid e >>= freezeGrid
      cold <- readSTRef cref
      sb <- readSTRef sref
      evs <- readSTRef eref
      let !s' = VtScreen regs' g cold sb (vsCap s) p
      return (s', reverse evs)

-- REP repeats only a glyph that came right before it (ECMA-48; xterm).
exec :: Env s -> VtOp -> ST s ()
exec e op = case op of
  OpAscii a b -> printAscii e a b
  OpChar c -> printCode e c
  OpCtl c -> wr e rLAST (-1) >> control e c
  OpEsc it f -> wr e rLAST (-1) >> escape e it f
  OpCsi m it f ps -> csiOp e m it f ps >> wr e rLAST (-1)   -- REP does not chain
  OpOsc body bel -> wr e rLAST (-1) >> oscOp e body bel
  OpDcs body -> wr e rLAST (-1) >> dcsOp e body
  OpApc body -> wr e rLAST (-1) >> apcOp e body

decActive :: Int -> Bool
decActive cs = if cs .&. 4 == 0 then cs .&. 1 /= 0 else cs .&. 2 /= 0
{-# INLINE decActive #-}

printAscii :: Env s -> Int -> Int -> ST s ()
printAscii e a b = do
  fl <- rd e rFLAGS
  cs <- rd e rCSET
  if fl .&. (fInsert .|. fLink) /= 0 || decActive cs
    then let go i = when (i < b) (printCode e (byteAt i) >> go (i + 1)) in go a
    else fastRun e (b - a) (\k -> byteAt (a + k))
  where byteAt i = fromIntegral (BU.unsafeIndex (eBs e) i)

-- | Write @total@ narrow glyphs (no insert mode, no link) with autowrap.
fastRun :: Env s -> Int -> (Int -> Int) -> ST s ()
fastRun e total chAt = go 0 >> when (total > 0) (wr e rLAST (chAt (total - 1)))
  where
    go !k = when (k < total) $ do
      cols <- rd e rCOLS
      fl <- rd e rFLAGS
      let aw = fl .&. fAutowrap /= 0
      wn <- rd e rWRAP
      when (wn /= 0 && aw) (wrapLine e)
      cx <- rd e rCX
      cy <- rd e rCY
      mg <- grid e
      row <- wrow mg cy cols
      p0 <- rd e rPEN0
      p1 <- rd e rPEN1
      let left = total - k
          room = cols - cx
          put n = loop 0
            where loop j | j >= n = return ()
                         | otherwise = do
                             unsafeWrite row (2 * (cx + j)) (chAt (k + j) .|. p0)
                             unsafeWrite row (2 * (cx + j) + 1) p1
                             loop (j + 1)
      if left <= room || aw
        then do
          let n = min left room
          fixBounds mg cy row cols cx (cx + n)
          clearExtras mg cy cx (cx + n)
          sixErase e cy cx (cx + n)
          put n
          let cx' = cx + n
          if cx' >= cols then atMargin e mg cy cols
          else wr e rCX cx' >> wr e rWRAP 0
          go (k + n)
        else do
          -- No autowrap: everything past the margin lands in the last column.
          fixBounds mg cy row cols cx cols
          clearExtras mg cy cx cols
          sixErase e cy cx cols
          put (room - 1)
          unsafeWrite row (2 * (cols - 1)) (chAt (total - 1) .|. p0)
          unsafeWrite row (2 * (cols - 1) + 1) p1
          atMargin e mg cy cols
{-# INLINE fastRun #-}

-- | The last column was just written: the cursor stays there with a pending
-- wrap (even with DECAWM off, as xterm), and the row no longer runs on into
-- the next until an autowrap says so again.
atMargin :: Env s -> MG s -> Int -> Int -> ST s ()
atMargin e mg cy cols = do
  wr e rCX (cols - 1)
  wr e rWRAP 1
  setWrap mg cy 0
{-# INLINE atMargin #-}

decGraphic :: Int -> Int
decGraphic c = case c of
  0x5f -> 0x20; 0x60 -> 0x25c6; 0x61 -> 0x2592; 0x62 -> 0x2409; 0x63 -> 0x240c
  0x64 -> 0x240d; 0x65 -> 0x240a; 0x66 -> 0xb0; 0x67 -> 0xb1; 0x68 -> 0x2424
  0x69 -> 0x240b; 0x6a -> 0x2518; 0x6b -> 0x2510; 0x6c -> 0x250c; 0x6d -> 0x2514
  0x6e -> 0x253c; 0x6f -> 0x23ba; 0x70 -> 0x23bb; 0x71 -> 0x2500; 0x72 -> 0x23bc
  0x73 -> 0x23bd; 0x74 -> 0x251c; 0x75 -> 0x2524; 0x76 -> 0x2534; 0x77 -> 0x252c
  0x78 -> 0x2502; 0x79 -> 0x2264; 0x7a -> 0x2265; 0x7b -> 0x3c0; 0x7c -> 0x2260
  0x7d -> 0xa3; 0x7e -> 0xb7; _ -> c

printCode :: Env s -> Int -> ST s ()
printCode e cp0 = do
  cs <- rd e rCSET
  let cp = if cp0 >= 0x5f && cp0 <= 0x7e && decActive cs then decGraphic cp0 else cp0
  if | cp < 0x300 || (cp >= 0x2500 && cp < 0x25a0) -> putGlyph e cp 1   -- box drawing: tmux, htop, mc
     | (cp >= 0x4e00 && cp <= 0x9fff) || (cp >= 0xac00 && cp <= 0xd7a3) -> putGlyph e cp 2
     | otherwise ->
       let c = unsafeChr cp
           wd = charWidth c
       in if wd == 0 then unless (isInvisibleFormat c) (combine e c)
          else putGlyph e cp wd

-- | Print one glyph of width 1 or 2 at the cursor.
putGlyph :: Env s -> Int -> Int -> ST s ()
putGlyph e cp w = do
  cols <- rd e rCOLS
  fl <- rd e rFLAGS
  let aw = fl .&. fAutowrap /= 0
  wn <- rd e rWRAP
  when (wn /= 0 && aw) (wrapLine e)
  cx0 <- rd e rCX
  if w == 2 && cx0 >= cols - 1
    then if | cols < 2 -> return ()
            | aw -> do
                -- A wide glyph never splits; xterm leaves the last column as it was.
                cy <- rd e rCY
                setWrapFlag e cy (cols - 1)
                wr e rCX 0
                index e
                placeOne e cp w
            | otherwise -> return ()   -- xterm drops it
    else placeOne e cp w
  wr e rLAST cp   -- REP repeats a dropped glyph too

-- | 'placeRun' for one glyph, without the loops (the common non-ASCII path).
placeOne :: Env s -> Int -> Int -> ST s ()
placeOne e cp w = do
  cols <- rd e rCOLS
  fl <- rd e rFLAGS
  cx <- rd e rCX
  cy <- rd e rCY
  when (fl .&. fInsert /= 0) $ insertCells e cy cx w
  mg <- grid e
  row <- wrow mg cy cols
  fixBounds mg cy row cols cx (cx + w)
  clearExtras mg cy cx (cx + w)
  sixErase e cy cx (cx + w)
  p0 <- rd e rPEN0
  p1 <- rd e rPEN1
  unsafeWrite row (2 * cx) (cp .|. p0)
  unsafeWrite row (2 * cx + 1) p1
  when (w == 2) $ do
    unsafeWrite row (2 * cx + 2) p0
    unsafeWrite row (2 * cx + 3) p1
  when (fl .&. fLink /= 0) $ do
    c <- getCold e
    m <- unsafeRead (mExtra mg) cy
    let ex = Extra (cLink c) T.empty
        m' = if w == 2 then IM.insert (cx + 1) ex (IM.insert cx ex m) else IM.insert cx ex m
    unsafeWrite (mExtra mg) cy $! m'
  let cx' = cx + w
  if cx' >= cols then atMargin e mg cy cols
  else wr e rCX cx' >> wr e rWRAP 0

-- | Place m glyphs of width w at the cursor, which has no pending wrap and
-- room for all of them before the margin: insert mode shifts the rest of
-- the line once, and an OSC 8 link covers every cell.
placeRun :: Env s -> Int -> Int -> Int -> ST s ()
placeRun e cp w m = do
  cols <- rd e rCOLS
  fl <- rd e rFLAGS
  cx <- rd e rCX
  cy <- rd e rCY
  let nCells = m * w
  when (fl .&. fInsert /= 0) $ insertCells e cy cx nCells
  mg <- grid e
  row <- wrow mg cy cols
  fixBounds mg cy row cols cx (cx + nCells)
  clearExtras mg cy cx (cx + nCells)
  sixErase e cy cx (cx + nCells)
  p0 <- rd e rPEN0
  p1 <- rd e rPEN1
  let put j = when (j < m) $ do
        let c = cx + j * w
        unsafeWrite row (2 * c) (cp .|. p0)
        unsafeWrite row (2 * c + 1) p1
        when (w == 2) $ do
          unsafeWrite row (2 * c + 2) p0
          unsafeWrite row (2 * c + 3) p1
        put (j + 1)
  put 0
  when (fl .&. fLink /= 0) $ do
    c <- getCold e
    m0 <- unsafeRead (mExtra mg) cy
    let ex = Extra (cLink c) T.empty
        m' = foldl' (\acc k -> IM.insert k ex acc) m0 [cx .. cx + nCells - 1]
    unsafeWrite (mExtra mg) cy $! m'
  let cx' = cx + nCells
  if cx' >= cols then atMargin e mg cy cols
  else wr e rCX cx' >> wr e rWRAP 0

-- | REP of a glyph that needs the general path (insert mode, a link, not
-- ASCII): the same screen as n 'putGlyph's, with one shift per row.
putRun :: Env s -> Int -> Int -> Int -> ST s ()
putRun e cp w = go
  where
    go !k = when (k > 0) $ do
      cols <- rd e rCOLS
      fl <- rd e rFLAGS
      wn <- rd e rWRAP
      cx <- rd e rCX
      let aw = fl .&. fAutowrap /= 0
      if | wn /= 0 && not aw -> putGlyph e cp w   -- each lands in the last column: the last one stays
         | w == 2 && cx >= cols - 1 -> putGlyph e cp w >> when aw (go (k - 1))
         | wn /= 0 -> putGlyph e cp w >> go (k - 1)   -- wraps, then places one
         | otherwise -> do
             let m = min k ((cols - cx) `quot` w)
             placeRun e cp w m
             wr e rLAST cp
             go (k - m)

-- | A combining mark joins the glyph before the cursor.
combine :: Env s -> Char -> ST s ()
combine e c = do
  cx <- rd e rCX
  wn <- rd e rWRAP
  cy <- rd e rCY
  let t0 = if wn /= 0 then cx else cx - 1
  when (t0 >= 0) $ do
    mg <- grid e
    row <- unsafeRead (mRows mg) cy
    w0 <- unsafeRead row (2 * t0)
    let t = if w0 .&. cpMask == 0 && t0 > 0 then t0 - 1 else t0
    m <- unsafeRead (mExtra mg) cy
    let Extra l cm = IM.findWithDefault noExtra t m
    when (T.length cm < 8) $ unsafeWrite (mExtra mg) cy $! IM.insert t (Extra l (T.snoc cm c)) m

wrapLine :: Env s -> ST s ()
wrapLine e = do
  cy <- rd e rCY
  rd e rCOLS >>= setWrapFlag e cy
  wr e rCX 0
  index e

------------------------------------------------------------------------------
-- Scrolling

-- | IND: down one line, scrolling the region at its bottom margin.
index :: Env s -> ST s ()
index e = do
  cy <- rd e rCY
  bot <- rd e rBOT
  wr e rWRAP 0
  if cy == bot
    then rd e rTOP >>= \top -> scrollUp e True top bot 1
    else do rows <- rd e rROWS
            when (cy < rows - 1) $ wr e rCY (cy + 1)

reverseIndex :: Env s -> ST s ()
reverseIndex e = do
  cy <- rd e rCY
  top <- rd e rTOP
  wr e rWRAP 0
  if cy == top
    then rd e rBOT >>= \bot -> scrollDown e top bot 1
    else when (cy > 0) $ wr e rCY (cy - 1)

-- | Move rows [src, src+n) to [dst, dst+n) in all four arrays (memmove;
-- the ranges may overlap).
shiftRows :: MG s -> Int -> Int -> Int -> ST s ()
shiftRows mg (I# src) (I# dst) (I# n) = do
  boxed (mRows mg)
  boxed (mExtra mg)
  bytes (mOwn mg)
  ints (mWrap mg)
  where
    boxed :: STArray s Int e -> ST s ()
    boxed (STArray _ _ _ m) = ST (\st -> (# copyMutableArray# m src m dst n st, () #))
    bytes :: STUArray s Int Word8 -> ST s ()
    bytes (STUArray _ _ _ m) = ST (\st -> (# copyMutableByteArray# m src m dst n st, () #))
    ints :: STUArray s Int Int -> ST s ()
    ints (STUArray _ _ _ m) =
      let !(I# s8) = I# src * 8; !(I# d8) = I# dst * 8; !(I# n8) = I# n * 8
      in ST (\st -> (# copyMutableByteArray# m s8 m d8 n8 st, () #))

-- Rows taken out by a scroll come back blank at the other end; an owned
-- row is refilled in place rather than reallocated.
recycle :: MG s -> Int -> Int -> [(STUArray s Int Int, Word8)] -> Int -> ST s ()
recycle mg cols w1 out r0 = go r0 out
  where
    go _ [] = return ()
    go r ((row, o) : rest) = do
      row' <- if o /= 0 then fillRow row cols w1 >> return row else newBlankRow cols w1
      unsafeWrite (mRows mg) r row'
      unsafeWrite (mOwn mg) r 1
      unsafeWrite (mWrap mg) r 0
      unsafeWrite (mExtra mg) r IM.empty
      go (r + 1) rest

takeOut :: MG s -> [Int] -> ST s [(STUArray s Int Int, Word8)]
takeOut mg = mapM (\r -> (,) <$> unsafeRead (mRows mg) r <*> unsafeRead (mOwn mg) r)

-- | Scroll [top, bot] up by n. Lines leave into the scrollback only from
-- the primary screen with a full-screen region.
scrollUp :: Env s -> Bool -> Int -> Int -> Int -> ST s ()
scrollUp e allowSb top bot n0 = do
  let n = min n0 (bot - top + 1)
  when (n > 0) $ do
    mg <- grid e
    rows <- rd e rROWS
    cols <- rd e rCOLS
    fl <- rd e rFLAGS
    let pushed = allowSb && fl .&. fAlt == 0 && top == 0 && bot == rows - 1
    if pushed then forM_ [0 .. n - 1] $ \r -> pushRow e mg cols r
    else imgScroll e top bot (negate n)
    out <- takeOut mg [top .. top + n - 1]
    when (bot - n >= top) $ shiftRows mg (top + n) top (bot - n - top + 1)
    w1 <- blankW1 e
    recycle mg cols w1 out (bot - n + 1)

scrollDown :: Env s -> Int -> Int -> Int -> ST s ()
scrollDown e top bot n0 = do
  let n = min n0 (bot - top + 1)
  when (n > 0) $ do
    imgScroll e top bot n
    mg <- grid e
    cols <- rd e rCOLS
    out <- takeOut mg [bot - n + 1 .. bot]
    when (bot - n >= top) $ shiftRows mg top (top + n) (bot - n - top + 1)
    w1 <- blankW1 e
    recycle mg cols w1 out top

pushRow :: Env s -> MG s -> Int -> Int -> ST s ()
pushRow e mg cols r
  | eCap e <= 0 = rd e rFIRST >>= wr e rFIRST . (+ 1)
  | otherwise = do
      row <- unsafeRead (mRows mg) r
      ex <- unsafeRead (mExtra mg) r
      wf <- unsafeRead (mWrap mg) r
      sr <- packRow cols row ex wf
      pushSb e sr

pushSb :: Env s -> SbRow -> ST s ()
pushSb e r = do
  sb <- readSTRef (eSb e)
  let sb1 = sb Seq.|> r
  if Seq.length sb1 > eCap e
    then do writeSTRef (eSb e) $! dropFront 1 sb1
            rd e rFIRST >>= wr e rFIRST . (+ 1)
    else writeSTRef (eSb e) $! sb1

-- | 'Seq.drop' splits the tree; dropping a few from the front is an
-- amortised O(1) uncons each.
dropFront :: Int -> Seq a -> Seq a
dropFront k sq
  | k <= 0 = sq
  | otherwise = case Seq.viewl sq of
      _ Seq.:< rest -> dropFront (k - 1) rest
      Seq.EmptyL -> sq

------------------------------------------------------------------------------
-- Erasing, inserting, deleting

eraseCells :: Env s -> Int -> Int -> Int -> ST s ()
eraseCells e r a b = when (a < b) $ do
  mg <- grid e
  cols <- rd e rCOLS
  sixErase e r (max 0 a) (min cols b)
  w1 <- blankW1 e
  if a <= 0 && b >= cols
  then do wf <- unsafeRead (mWrap mg) r
          blankRow e r
          unsafeWrite (mWrap mg) r wf
  else do
    row <- wrow mg r cols
    fixBounds mg r row cols a b
    let go c | c >= b = return ()
             | otherwise = unsafeWrite row (2 * c) 0x20 >> unsafeWrite row (2 * c + 1) w1 >> go (c + 1)
    go a
    clearExtras mg r a b

-- | Insert n blank cells at the cursor (ICH, insert mode): the rest of the line moves right.
insertCells :: Env s -> Int -> Int -> Int -> ST s ()
insertCells e r cx n0 = do
  cols <- rd e rCOLS
  let n = min n0 (cols - cx)
  when (n > 0) $ do
    sixErase e r cx cols
    mg <- grid e
    row <- wrow mg r cols
    w1 <- blankW1 e
    let mv c | c < cx + n = return ()
             | otherwise = do
                 unsafeRead row (2 * (c - n)) >>= unsafeWrite row (2 * c)
                 unsafeRead row (2 * (c - n) + 1) >>= unsafeWrite row (2 * c + 1)
                 mv (c - 1)
    mv (cols - 1)
    forM_ [cx .. cx + n - 1] $ \c -> unsafeWrite row (2 * c) 0x20 >> unsafeWrite row (2 * c + 1) w1
    m <- unsafeRead (mExtra mg) r
    unless (IM.null m) $ do
      let (lo, hi) = IM.partitionWithKey (\k _ -> k < cx) m
          hi' = IM.filterWithKey (\k _ -> k < cols) (IM.mapKeysMonotonic (+ n) hi)
      unsafeWrite (mExtra mg) r $! IM.union lo hi'
    b1 <- fixRange row cols (cx - 1) (cx + n)
    b2 <- fixRange row cols (cols - 1) (cols - 1)
    mapM_ (dropExtra mg r) (b1 ++ b2)
    -- A row whose last column is now blank no longer runs on.
    lastCp <- (.&. cpMask) <$> unsafeRead row (2 * (cols - 1))
    when (lastCp == 0x20) $ setWrap mg r 0

deleteCells :: Env s -> Int -> Int -> Int -> ST s ()
deleteCells e r cx n0 = do
  cols <- rd e rCOLS
  let n = min n0 (cols - cx)
  when (n > 0) $ do
    sixErase e r cx cols
    mg <- grid e
    row <- wrow mg r cols
    w1 <- blankW1 e
    fixBounds mg r row cols cx (cx + n)
    forM_ [cx .. cols - 1 - n] $ \c -> do
      unsafeRead row (2 * (c + n)) >>= unsafeWrite row (2 * c)
      unsafeRead row (2 * (c + n) + 1) >>= unsafeWrite row (2 * c + 1)
    forM_ [cols - n .. cols - 1] $ \c -> unsafeWrite row (2 * c) 0x20 >> unsafeWrite row (2 * c + 1) w1
    m <- unsafeRead (mExtra mg) r
    unless (IM.null m) $ do
      let (lo, rest) = IM.split cx m
          (_, hi) = IM.split (cx + n - 1) rest
      unsafeWrite (mExtra mg) r $! IM.union lo (IM.mapKeysMonotonic (subtract n) hi)
    fixRange row cols (cx - 1) cx >>= mapM_ (dropExtra mg r)
    setWrap mg r 0   -- the last column is blank now: the row no longer runs on

eraseDisplay :: Env s -> Int -> ST s ()
eraseDisplay e mode = do
  rows <- rd e rROWS
  cols <- rd e rCOLS
  cx <- rd e rCX
  cy <- rd e rCY
  case mode of
    0 -> do eraseCells e cy cx cols
            setWrapFlag e cy 0
            forM_ [cy + 1 .. rows - 1] (blankRow e)
            wr e rWRAP 0
    1 -> do forM_ [0 .. cy - 1] (blankRow e)
            eraseCells e cy 0 (min cols (cx + 1))
            wr e rWRAP 0
    2 -> forM_ [0 .. rows - 1] (blankRow e) >> wr e rWRAP 0 >> imgClearRows e 0 rows
    3 -> do sb <- readSTRef (eSb e)
            rd e rFIRST >>= wr e rFIRST . (+ Seq.length sb)
            writeSTRef (eSb e) Seq.empty
            (_, base) <- anchorOf e 0
            st <- getStore e
            let gone pl = not (vpAlt pl) && vpLine pl < base
            when (any gone (isPlaces st)) $ putStore e $! deletePlaces gone False [] st
    _ -> return ()

eraseLine :: Env s -> Int -> ST s ()
eraseLine e mode = do
  cols <- rd e rCOLS
  cx <- rd e rCX
  cy <- rd e rCY
  case mode of
    0 -> eraseCells e cy cx cols >> setWrapFlag e cy 0 >> wr e rWRAP 0
    1 -> eraseCells e cy 0 (min cols (cx + 1)) >> wr e rWRAP 0
    2 -> eraseCells e cy 0 cols >> setWrapFlag e cy 0 >> wr e rWRAP 0
    _ -> return ()

------------------------------------------------------------------------------
-- Cursor

setCursor :: Env s -> Int -> Int -> ST s ()
setCursor e y x = do
  rows <- rd e rROWS
  cols <- rd e rCOLS
  wr e rCY (max 0 (min (rows - 1) y))
  wr e rCX (max 0 (min (cols - 1) x))
  wr e rWRAP 0

-- | CUP with origin mode: rows count from the top margin and stay inside the region.
cursorTo :: Env s -> Int -> Int -> ST s ()
cursorTo e row col = do
  fl <- rd e rFLAGS
  rows <- rd e rROWS
  cols <- rd e rCOLS
  if fl .&. fOrigin /= 0
    then do top <- rd e rTOP; bot <- rd e rBOT
            wr e rCY (max top (min bot (top + row - 1)))
    else wr e rCY (max 0 (min (rows - 1) (row - 1)))
  wr e rCX (max 0 (min (cols - 1) (col - 1)))
  wr e rWRAP 0

cursorUp :: Env s -> Int -> ST s ()
cursorUp e n = do
  cy <- rd e rCY
  top <- rd e rTOP
  wr e rCY (if cy >= top then max top (cy - n) else max 0 (cy - n))
  wr e rWRAP 0

cursorDown :: Env s -> Int -> ST s ()
cursorDown e n = do
  cy <- rd e rCY
  bot <- rd e rBOT
  rows <- rd e rROWS
  wr e rCY (if cy <= bot then min bot (cy + n) else min (rows - 1) (cy + n))
  wr e rWRAP 0

cursorCol :: Env s -> Int -> ST s ()
cursorCol e x = do
  cols <- rd e rCOLS
  wr e rCX (max 0 (min (cols - 1) x))
  wr e rWRAP 0

tabForward :: Env s -> Int -> ST s ()
tabForward e n = do
  cols <- rd e rCOLS
  cx <- rd e rCX
  tabs <- cTabs <$> getCold e
  let next c = case [ t | t <- [c + 1 .. cols - 1], tabs `unsafeAt` t ] of
                 (t : _) -> t
                 [] -> cols - 1
      go c k = if k <= 0 || c >= cols - 1 then c else go (next c) (k - 1)
  wr e rCX (go cx n)

tabBack :: Env s -> Int -> ST s ()
tabBack e n = do
  cx <- rd e rCX
  tabs <- cTabs <$> getCold e
  let prev c = case [ t | t <- [c - 1, c - 2 .. 1], tabs `unsafeAt` t ] of
                 (t : _) -> t
                 [] -> 0
      go c k = if k <= 0 || c <= 0 then c else go (prev c) (k - 1)
  wr e rCX (go cx n)   -- xterm keeps a pending wrap here

saveCursor :: Env s -> ST s ()
saveCursor e = do
  fl <- rd e rFLAGS
  sv <- Saved <$> rd e rCX <*> rd e rCY <*> rd e rWRAP <*> rd e rPEN0 <*> rd e rPEN1
              <*> rd e rCSET <*> pure (fl .&. fOrigin /= 0)
  modCold e $ \c -> if fl .&. fAlt /= 0 then c { cSaveAlt = Just sv } else c { cSaveMain = Just sv }

-- | DECRC (as xterm: restores a saved pending wrap and leaves DECAWM alone).
restoreCursor :: Env s -> ST s ()
restoreCursor e = do
  fl <- rd e rFLAGS
  c <- getCold e
  let sv = maybe (Saved 0 0 0 0 0 0 False) id
                 (if fl .&. fAlt /= 0 then cSaveAlt c else cSaveMain c)
  rows <- rd e rROWS
  cols <- rd e rCOLS
  wr e rCX (min (cols - 1) (svX sv))
  top <- rd e rTOP
  bot <- rd e rBOT
  wr e rCY (if svOrigin sv then max top (min bot (svY sv)) else min (rows - 1) (svY sv))
  wr e rWRAP (if svX sv < cols then svWrap sv else 0)
  wr e rPEN0 (svPen0 sv)
  wr e rPEN1 (svPen1 sv)
  wr e rCSET (svCset sv)
  wr e rFLAGS (if svOrigin sv then fl .|. fOrigin else fl .&. complement fOrigin)

------------------------------------------------------------------------------
-- Controls and escapes

control :: Env s -> Int -> ST s ()
control e c = case c of
  0x07 -> emit e VtBell
  0x08 -> do cx <- rd e rCX; wr e rCX (max 0 (cx - 1)); wr e rWRAP 0
  0x09 -> tabForward e 1
  0x0a -> newline
  0x0b -> newline
  0x0c -> newline
  0x0d -> wr e rCX 0 >> wr e rWRAP 0
  0x0e -> rd e rCSET >>= wr e rCSET . (.|. 4)
  0x0f -> rd e rCSET >>= wr e rCSET . (.&. complement 4)
  0x84 -> index e
  0x85 -> wr e rCX 0 >> index e
  0x88 -> setTab e True
  0x8d -> reverseIndex e
  _ -> return ()
  where
    newline = do
      index e
      fl <- rd e rFLAGS
      when (fl .&. fLnm /= 0) $ wr e rCX 0

setTab :: Env s -> Bool -> ST s ()
setTab e v = do
  cx <- rd e rCX
  modCold e $ \c -> c { cTabs = cTabs c U.// [(cx, v)] }

escape :: Env s -> Int -> Int -> ST s ()
escape e it f
  | it == 0 = case f of
      0x37 -> saveCursor e                           -- 7 DECSC
      0x38 -> restoreCursor e                        -- 8 DECRC
      0x44 -> index e                                -- D IND
      0x45 -> wr e rCX 0 >> index e                  -- E NEL
      0x48 -> setTab e True                          -- H HTS
      0x4d -> reverseIndex e                         -- M RI
      0x63 -> fullReset e                            -- c RIS
      0x3d -> modModes e (\m -> m { vmAppKeypad = True })   -- = DECKPAM
      0x3e -> modModes e (\m -> m { vmAppKeypad = False })  -- > DECKPNM
      0x5a -> da1 e                                  -- Z DECID
      _ -> return ()
  | it == 0x23 && f == 0x38 = alignmentTest e        -- # 8 DECALN
  | it == 0x28 = designate 1                         -- ( G0
  | it == 0x29 = designate 2                         -- ) G1
  | otherwise = return ()
  where
    designate bit = do
      cs <- rd e rCSET
      wr e rCSET (if f == 0x30 then cs .|. bit else cs .&. complement bit)

-- | DA1: a VT220 with ANSI colour, and sixel graphics (4) when the real
-- terminal can show pictures.
da1 :: Env s -> ST s ()
da1 e = do
  c <- getCold e
  reply e (if gfxCell c /= Nothing then "\ESC[?62;4;22c" else "\ESC[?62;22c")

-- | The cell size in pixels when the panel takes pictures: the real terminal
-- draws pixels and said how big a cell is.
gfxCell :: Cold -> Maybe (Int, Int)
gfxCell c = if vhGraphics (cHost c) then vhCellPx (cHost c) else Nothing

alignmentTest :: Env s -> ST s ()
alignmentTest e = do
  rows <- rd e rROWS
  cols <- rd e rCOLS
  mg <- grid e
  forM_ [0 .. rows - 1] $ \r -> do
    row <- newBlankRow cols 0
    forM_ [0 .. cols - 1] $ \c -> unsafeWrite row (2 * c) 0x45
    unsafeWrite (mRows mg) r row
    unsafeWrite (mOwn mg) r 1
    unsafeWrite (mWrap mg) r 0
    unsafeWrite (mExtra mg) r IM.empty
  wr e rTOP 0
  wr e rBOT (rows - 1)
  rd e rFLAGS >>= wr e rFLAGS . (.&. complement fOrigin)
  setCursor e 0 0

-- | Switch between the primary and the alternate screen (no clearing).
switchScreen :: Env s -> Bool -> ST s ()
switchScreen e toAlt = do
  fl <- rd e rFLAGS
  when ((fl .&. fAlt /= 0) /= toAlt) $ do
    flushScroll e
    g <- grid e >>= freezeGrid
    c <- getCold e
    mg' <- thawGrid (cOther c)
    writeSTRef (eG e) mg'
    let m = cModes c
    writeSTRef (eCold e) $! c
      { cOther = g, cKitty = cKittyOS c, cKittyO = vmKittyFlags m, cKittyOS = cKitty c
      , cModes = m { vmKittyFlags = cKittyO c, vmAltScreen = toAlt }
      , cImg = if toAlt || not (any vpAlt (isPlaces (cImg c))) then cImg c
               else deletePlaces vpAlt False [] (cImg c) }
    wr e rFLAGS (if toAlt then fl .|. fAlt else fl .&. complement fAlt)

clearScreen :: Env s -> ST s ()
clearScreen e = do
  rows <- rd e rROWS
  forM_ [0 .. rows - 1] (blankRow e)
  wr e rWRAP 0
  imgClearRows e 0 rows

fullReset :: Env s -> ST s ()
fullReset e = do
  switchScreen e False
  rows <- rd e rROWS
  cols <- rd e rCOLS
  forM_ [(rCX, 0), (rCY, 0), (rWRAP, 0), (rPEN0, 0), (rPEN1, 0), (rTOP, 0), (rBOT, rows - 1)
        , (rFLAGS, fAutowrap), (rCSET, 0), (rLAST, -1)] $ \(k, v) -> wr e k v
  clearScreen e
  modCold e $ \c -> (initCold rows cols) { cTitle = cTitle c, cFg = cFg c, cBg = cBg c, cNonce = cNonce c
                                          , cHost = cHost c }

softReset :: Env s -> ST s ()
softReset e = do
  rows <- rd e rROWS
  fl <- rd e rFLAGS
  wr e rFLAGS ((fl .&. complement (fOrigin .|. fInsert .|. fLink)) .|. fAutowrap)
  forM_ [(rPEN0, 0), (rPEN1, 0), (rTOP, 0), (rBOT, rows - 1), (rCSET, 0)] $ \(k, v) -> wr e k v
  wn <- rd e rWRAP
  -- As xterm: only the active screen's saved cursor resets, and it keeps the pending wrap.
  let sv = Just (Saved 0 0 wn 0 0 0 False)
  modCold e $ \c ->
    let c' = c { cModes = (cModes c) { vmCursorVisible = True, vmAppCursor = False, vmAppKeypad = False }
               , cLink = Nothing }
    in if fl .&. fAlt /= 0 then c' { cSaveAlt = sv } else c' { cSaveMain = sv }

------------------------------------------------------------------------------
-- CSI

csiOp :: Env s -> Int -> Int -> Int -> [Param] -> ST s ()
csiOp e m it f ps
  | m == 0 && it == 0 = plain
  | m == 0x3f && it == 0 = case f of
      0x68 -> mapM_ (decset e True) ps                    -- h
      0x6c -> mapM_ (decset e False) ps                   -- l
      0x6e -> when (p0 == 6) $ do                         -- n DECXCPR
                (r, c) <- cpr
                reply e ("\ESC[?" ++ show r ++ ";" ++ show c ++ "R")
      0x4a -> eraseDisplay e p0                           -- J DECSED
      0x4b -> eraseLine e p0                              -- K DECSEL
      0x75 -> do k <- vmKittyFlags . cModes <$> getCold e -- u kitty query
                 reply e ("\ESC[?" ++ show k ++ "u")
      0x53 -> xtsmgraphics                                -- S XTSMGRAPHICS
      _ -> return ()
  | m == 0x3f && it == 0x24 && f == 0x70 = do             -- ? $ p DECRQM
      st <- privateMode e p0
      reply e ("\ESC[?" ++ show p0 ++ ";" ++ show st ++ "$y")
  | m == 0x3e && it == 0 = case f of
      0x63 -> when (p0 == 0) $ reply e "\ESC[>1;10;0c"   -- c DA2
      0x71 -> when (p0 == 0) $ reply e "\ESCP>|cmedit(0046)\ESC\\"  -- q XTVERSION
      0x75 -> do                                          -- u kitty push
        let flags = p0 .&. kittyFlagsHonoured
        modCold e $ \c -> c { cKitty = pushCapped 16 (vmKittyFlags (cModes c)) (cKitty c)
                            , cModes = (cModes c) { vmKittyFlags = flags } }
      _ -> return ()
  | m == 0x3c && it == 0 && f == 0x75 =                   -- < u kitty pop
      modCold e $ \c ->
        let st = drop (paramAt 0 1 ps - 1) (cKitty c)
            (cur, rest) = case st of (x : xs) -> (x, xs); [] -> (0, [])
        in c { cKitty = rest, cModes = (cModes c) { vmKittyFlags = cur } }
  | m == 0x3d && it == 0 && f == 0x75 =                   -- = u kitty set
      modModes e $ \md ->
        let fl = p0 .&. kittyFlagsHonoured
            cur = vmKittyFlags md
        in md { vmKittyFlags = case paramAt 1 1 ps of
                                 2 -> cur .|. fl
                                 3 -> cur .&. complement fl
                                 _ -> fl }
  | m == 0 && it == 0x20 && f == 0x71 =                   -- SP q DECSCUSR
      modCold e $ \c ->
        let (sh, bl) = case p0 of
              2 -> (CursorBlock, False); 3 -> (CursorUnderline, True); 4 -> (CursorUnderline, False)
              5 -> (CursorBar, True); 6 -> (CursorBar, False); _ -> (CursorBlock, True)
        in c { cShape = sh, cBlink = bl }
  | m == 0 && it == 0x21 && f == 0x70 = softReset e      -- ! p DECSTR
  | m == 0 && it == 0x24 && f == 0x70 = do               -- $ p DECRQM (ANSI)
      fl <- rd e rFLAGS
      let st = case p0 of
            4 -> setReset (fl .&. fInsert /= 0)
            20 -> setReset (fl .&. fLnm /= 0)
            _ -> 0 :: Int
      reply e ("\ESC[" ++ show p0 ++ ";" ++ show st ++ "$y")
  | otherwise = return ()
  where
    p0 = paramAt 0 0 ps
    n1 = paramAt 0 1 ps
    -- colour registers (1) and the largest sixel (2), read (1, 4) or
    -- reset/set (2, 3: kept as they are); silent without pictures
    xtsmgraphics = do
      c <- getCold e
      rows <- rd e rROWS
      cols <- rd e rCOLS
      let pa = paramAt 1 0 ps
      case gfxCell c of
        Nothing -> return ()
        Just (cw, ch)
          | pa < 1 || pa > 4 -> reply e ("\ESC[?" ++ show p0 ++ ";2;0S")
          | p0 == 1 -> reply e "\ESC[?1;0;1024S"
          | p0 == 2 -> reply e ("\ESC[?2;0;" ++ show (min 4096 (cols * cw)) ++ ";"
                                ++ show (min 4096 (rows * ch)) ++ "S")
          | otherwise -> reply e ("\ESC[?" ++ show p0 ++ ";1;0S")
    cpr = do
      cy <- rd e rCY
      cx <- rd e rCX
      fl <- rd e rFLAGS
      top <- rd e rTOP
      return (if fl .&. fOrigin /= 0 then cy - top + 1 else cy + 1, cx + 1)
    plain = case f of
      0x40 -> rd e rCY >>= \cy -> rd e rCX >>= \cx -> insertCells e cy cx n1 >> wr e rWRAP 0  -- @ ICH
      0x41 -> cursorUp e n1                                          -- A CUU
      0x42 -> cursorDown e n1                                        -- B CUD
      0x43 -> rd e rCX >>= \cx -> cursorCol e (cx + n1)              -- C CUF
      0x44 -> rd e rCX >>= \cx -> cursorCol e (cx - n1)              -- D CUB
      0x45 -> cursorDown e n1 >> wr e rCX 0                          -- E CNL
      0x46 -> cursorUp e n1 >> wr e rCX 0                            -- F CPL
      0x47 -> cursorCol e (n1 - 1)                                   -- G CHA
      0x48 -> cursorTo e n1 (paramAt 1 1 ps)                         -- H CUP
      0x49 -> tabForward e n1                                        -- I CHT
      0x4a -> eraseDisplay e p0                                      -- J ED
      0x4b -> eraseLine e p0                                         -- K EL
      0x4c -> insertLines                                            -- L IL
      0x4d -> deleteLines                                            -- M DL
      0x50 -> rd e rCY >>= \cy -> rd e rCX >>= \cx -> deleteCells e cy cx n1 >> wr e rWRAP 0  -- P DCH
      0x53 -> region >>= \(t, b) -> scrollUp e True t b n1          -- S SU
      0x54 -> case ps of                                             -- T SD; xterm reads other forms as mouse tracking
                [Param v _] | v == 0 -> return ()
                _ | length ps <= 1 -> region >>= \(t, b) -> scrollDown e t b n1
                  | otherwise -> return ()
      0x58 -> do cy <- rd e rCY; cx <- rd e rCX; cols <- rd e rCOLS     -- X ECH
                 eraseCells e cy cx (min cols (cx + n1)); wr e rWRAP 0
      0x5a -> tabBack e n1                                           -- Z CBT
      0x60 -> cursorCol e (n1 - 1)                                   -- ` HPA
      0x61 -> rd e rCX >>= \cx -> cursorCol e (cx + n1)              -- a HPR
      0x62 -> repeatLast                                             -- b REP
      0x63 -> when (p0 == 0) $ da1 e                                 -- c DA1
      0x64 -> do fl <- rd e rFLAGS; cx <- rd e rCX                   -- d VPA
                 if fl .&. fOrigin /= 0 then cursorTo e n1 (cx + 1) else setCursor e (n1 - 1) cx
      0x65 -> do cy <- rd e rCY; cx <- rd e rCX; fl <- rd e rFLAGS   -- e VPR: only origin mode keeps it in the region
                 top <- if fl .&. fOrigin /= 0 then rd e rTOP else return 0
                 cursorTo e (cy - top + n1 + 1) (cx + 1)
      0x66 -> cursorTo e n1 (paramAt 1 1 ps)                         -- f HVP
      0x67 -> case p0 of                                             -- g TBC
                0 -> setTab e False
                3 -> rd e rCOLS >>= \cols -> modCold e (\c -> c { cTabs = U.listArray (0, cols - 1) (replicate cols False) })
                _ -> return ()
      0x68 -> mapM_ (ansiMode True) ps                               -- h SM
      0x6c -> mapM_ (ansiMode False) ps                              -- l RM
      0x6d -> do p0' <- rd e rPEN0; p1' <- rd e rPEN1                -- m SGR
                 let (a, b) = sgr ps p0' p1'
                 wr e rPEN0 a; wr e rPEN1 b
      0x6e -> case p0 of                                             -- n DSR
                5 -> reply e "\ESC[0n"
                6 -> cpr >>= \(r, c) -> reply e ("\ESC[" ++ show r ++ ";" ++ show c ++ "R")
                _ -> return ()
      0x72 -> do rows <- rd e rROWS                                  -- r DECSTBM
                 let t = paramAt 0 1 ps
                     b = min rows (paramAt 1 rows ps)
                 when (t < b) $ do
                   wr e rTOP (t - 1)
                   wr e rBOT (b - 1)
                   cursorTo e 1 1
      0x73 -> when (null ps) $ saveCursor e                          -- s SCOSC (with parameters: DECSLRM, not supported)
      0x74 -> winops                                                 -- t XTWINOPS
      0x75 -> when (null ps) $ restoreCursor e                       -- u SCORC
      _ -> return ()
    region = (,) <$> rd e rTOP <*> rd e rBOT
    insertLines = do
      cy <- rd e rCY
      (t, b) <- region
      when (cy >= t && cy <= b) $ do
        scrollDown e cy b n1
        wr e rCX 0
        wr e rWRAP 0
    deleteLines = do
      cy <- rd e rCY
      (t, b) <- region
      when (cy >= t && cy <= b) $ do
        scrollUp e False cy b n1
        wr e rCX 0
        wr e rWRAP 0
    repeatLast = do
      lastc <- rd e rLAST
      rows <- rd e rROWS
      cols <- rd e rCOLS
      let n = min n1 (rows * cols)
      fl <- rd e rFLAGS
      when (lastc >= 0) $
        if lastc < 0x300 && fl .&. (fInsert .|. fLink) == 0
          then fastRun e n (const lastc)
          else let w = if lastc < 0x300 then 1 else charWidth (unsafeChr lastc)
               in when (w > 0) $ putRun e lastc w n
    ansiMode on (Param k _) = case k of
      4 -> flag fInsert on
      20 -> do flag fLnm on; modModes e (\md -> md { vmNewline = on })
      _ -> return ()
    flag bit on = rd e rFLAGS >>= \fl -> wr e rFLAGS (if on then fl .|. bit else fl .&. complement bit)
    titleOnly = paramAt 1 0 ps /= 1   -- 1 is the icon name, which is not kept
    winops = case p0 of
      18 -> do rows <- rd e rROWS; cols <- rd e rCOLS
               reply e ("\ESC[8;" ++ show rows ++ ";" ++ show cols ++ "t")
      -- the text area and a cell in pixels, when the real terminal said
      14 -> do c <- getCold e; rows <- rd e rROWS; cols <- rd e rCOLS
               case vhCellPx (cHost c) of
                 Just (cw, ch) -> reply e ("\ESC[4;" ++ show (rows * ch) ++ ";" ++ show (cols * cw) ++ "t")
                 Nothing -> return ()
      16 -> do c <- getCold e
               case vhCellPx (cHost c) of
                 Just (cw, ch) -> reply e ("\ESC[6;" ++ show ch ++ ";" ++ show cw ++ "t")
                 Nothing -> return ()
      22 | titleOnly -> modCold e $ \c -> c { cTitles = pushCapped 10 (cTitle c) (cTitles c) }
      23 | titleOnly -> do
        c <- getCold e
        case cTitles c of
          (t : rest) -> do writeSTRef (eCold e) $! c { cTitle = t, cTitles = rest }
                           emit e (VtTitle t)
          [] -> return ()
      _ -> return ()

setReset :: Bool -> Int
setReset b = if b then 1 else 2

privateMode :: Env s -> Int -> ST s Int
privateMode e k = do
  fl <- rd e rFLAGS
  c <- getCold e
  let md = cModes c
      alt = fl .&. fAlt /= 0
  return $ case k of
    1 -> setReset (vmAppCursor md)
    6 -> setReset (fl .&. fOrigin /= 0)
    7 -> setReset (fl .&. fAutowrap /= 0)
    12 -> setReset (cBlink c)
    25 -> setReset (vmCursorVisible md)
    66 -> setReset (vmAppKeypad md)
    9 -> setReset (vmMouse md == MouseX10)
    1000 -> setReset (vmMouse md == MouseNormal)
    1002 -> setReset (vmMouse md == MouseButtonEvt)
    1003 -> setReset (vmMouse md == MouseAnyEvt)
    1004 -> setReset (vmFocusEvents md)
    1005 -> setReset (vmMouseEnc md == EncUtf8)
    1006 -> setReset (vmMouseEnc md == EncSgr)
    1015 -> setReset (vmMouseEnc md == EncUrxvt)
    1016 | vhCellPx (cHost c) == Nothing -> 0
         | otherwise -> setReset (vmMouseEnc md == EncSgrPixels)
    80 | gfxCell c == Nothing -> 0
       | otherwise -> setReset (cSixDM c)
    8452 | gfxCell c == Nothing -> 0
         | otherwise -> setReset (cSixRight c)
    47 -> setReset alt
    1047 -> setReset alt
    1049 -> setReset alt
    2004 -> setReset (vmBracketedPaste md)
    2026 -> setReset (cSync c)
    _ -> 0

decset :: Env s -> Bool -> Param -> ST s ()
decset e on (Param k _) = case k of
  1 -> modModes e (\m -> m { vmAppCursor = on })
  6 -> do flag fOrigin; cursorTo e 1 1
  7 -> flag fAutowrap
  12 -> modCold e (\c -> c { cBlink = on })
  25 -> modModes e (\m -> m { vmCursorVisible = on })
  66 -> modModes e (\m -> m { vmAppKeypad = on })
  9 -> mouse MouseX10
  1000 -> mouse MouseNormal
  1002 -> mouse MouseButtonEvt
  1003 -> mouse MouseAnyEvt
  1004 -> modModes e (\m -> m { vmFocusEvents = on })
  1005 -> enc EncUtf8
  1006 -> enc EncSgr
  1015 -> enc EncUrxvt
  1016 -> do c <- getCold e   -- pixels only when the cell size is known
             when (not on || vhCellPx (cHost c) /= Nothing) (enc EncSgrPixels)
  80 -> modCold e (\c -> c { cSixDM = on })
  8452 -> modCold e (\c -> c { cSixRight = on })
  47 -> switchScreen e on
  1047 -> if on then switchScreen e True
          else do alt <- (/= 0) . (.&. fAlt) <$> rd e rFLAGS
                  when alt (clearScreen e)
                  switchScreen e False
  1048 -> if on then saveCursor e else restoreCursor e
  1049 -> if on
            then saveCursor e >> switchScreen e True >> clearScreen e
            else switchScreen e False >> restoreCursor e   -- restores even when not on the alternate screen, as xterm
  2004 -> modModes e (\m -> m { vmBracketedPaste = on })
  2026 -> modCold e (\c -> c { cSync = on })
  _ -> return ()
  where
    flag bit = rd e rFLAGS >>= \fl -> wr e rFLAGS (if on then fl .|. bit else fl .&. complement bit)
    mouse t = modModes e (\m -> m { vmMouse = if on then t else MouseOff })
    enc t = modModes e (\m -> m { vmMouseEnc = if on then t else EncDefault })

------------------------------------------------------------------------------
-- SGR

encNamed :: Int -> Int
encNamed i = (1 `shiftL` 24) .|. i

-- | Apply SGR parameters to the pen: (underline colour word, style word).
sgr :: [Param] -> Int -> Int -> (Int, Int)
sgr [] _ _ = (0, 0)
sgr ps0 a0 b0 = go ps0 a0 b0
  where
    go [] !a !b = (a, b)
    go (Param v subs : rest) !a !b
      | v >= 30 && v <= 37 = go rest a (fg (encNamed (v - 30)))
      | v >= 40 && v <= 47 = go rest a (bg (encNamed (v - 40)))
      | v >= 90 && v <= 97 = go rest a (fg (encNamed (v - 82)))
      | v >= 100 && v <= 107 = go rest a (bg (encNamed (v - 92)))
      | otherwise = case v of
          0 -> go rest 0 0
          1 -> on attrBold
          2 -> on attrDim
          3 -> on attrItalic
          4 -> case subs of
                 (0 : _) -> off (attrUnderline .|. attrUndercurl)
                 (3 : _) -> go rest a (setA (clr b attrUnderline) attrUndercurl)
                 _ -> go rest a (setA (clr b attrUndercurl) attrUnderline)
          7 -> on attrReverse
          8 -> on attrInvisible
          9 -> on attrStrike
          21 -> go rest a (setA (clr b attrUndercurl) attrUnderline)
          22 -> off (attrBold .|. attrDim)
          23 -> off attrItalic
          24 -> off (attrUnderline .|. attrUndercurl)
          27 -> off attrReverse
          28 -> off attrInvisible
          29 -> off attrStrike
          38 -> ext (\c -> (a, fg c))
          39 -> go rest a (fg 0)
          48 -> ext (\c -> (a, bg c))
          49 -> go rest a (bg 0)
          58 -> ext (\c -> (c `shiftL` 21, b))
          59 -> go rest 0 b
          _ -> go rest a b
      where
        on x = go rest a (setA b x)
        off x = go rest a (clr b x)
        fg c = (b .&. complement colMask) .|. c
        bg c = (b .&. complement bgMask) .|. (c `shiftL` 26)
        -- 38/48/58 take colon sub-parameters or the following parameters; a
        -- malformed semicolon form ends the sequence, as nothing after it
        -- can be trusted.
        ext k = case subs of
          (5 : n : _) -> apply k (idx n) rest
          [2, r, g, bl] -> apply k (rgb r g bl) rest
          (2 : _ : r : g : bl : _) -> apply k (rgb r g bl) rest
          (_ : _) -> go rest a b
          [] -> case rest of
            (Param 5 _ : Param n _ : rest') -> apply k (idx n) rest'
            (Param 2 _ : Param r _ : Param g _ : Param bl _ : rest') -> apply k (rgb r g bl) rest'
            _ -> (a, b)
        apply k c r = let (a', b') = k c in go r a' b'
    setA b x = b .|. (x `shiftL` attrShift)
    clr b x = b .&. complement (x `shiftL` attrShift)
    idx n = (2 `shiftL` 24) .|. (n .&. 255)
    rgb r g bl = (3 `shiftL` 24) .|. ((r .&. 255) `shiftL` 16) .|. ((g .&. 255) `shiftL` 8) .|. (bl .&. 255)

------------------------------------------------------------------------------
-- DCS: sixel pictures, DECRQSS

dcsOp :: Env s -> BS.ByteString -> ST s ()
dcsOp e body =
  let (hdr, rest) = BS.span (\b -> b >= 0x30 && b <= 0x3f) body
      (inter, rest2) = BS.span (\b -> b >= 0x20 && b <= 0x2f) rest
      params = [ maybe 0 fst (BC.readInt f) | f <- BC.split ';' hdr ]
  in case BS.uncons rest2 of
       Just (0x71, dat)
         | BS.null inter && BC.all (\c -> isDigit c || c == ';') hdr -> sixel params dat
         | inter == "$" -> decrqss dat
       _ -> return ()
  where
    sixel ps dat = do
      c <- getCold e
      case gfxCell c of
        Nothing -> return ()   -- a terminal without sixel ignores it
        Just cell -> do
          let RGB br bg' bb = cBg c
              transparent = case drop 1 ps of (1 : _) -> True; _ -> False
          case decodeSixel (SixelOpts transparent (br, bg', bb) maxImgPixels) dat of
            Left _ -> return ()
            Right sx -> placeSixel cell (cSixDM c) (cSixRight c) sx
    placeSixel cell dm right sx = do
      st <- getStore e
      let (img, st1) = addImage 0 0 (sxW sx) (sxH sx) (sxRGBA sx) st
      case placeBox (PlaceSpec (sxW sx) (sxH sx) (0, 0, 0, 0) (0, 0) (0, 0) cell) of
        Nothing -> return ()
        Just (src, off, (pc, pr), scaled) -> do
          cy <- rd e rCY
          cx <- rd e rCX
          let (row, col) = if dm then (0, 0) else (cy, cx)
          (alt, line) <- anchorOf e row
          putStore e $! addPlacement (newPlace img alt line col src off (pc, pr) scaled cell 0 True) st1
          -- As xterm: the picture scrolls the screen as it goes down, and
          -- the cursor ends below it at the left margin (or right of it on
          -- its last row with ?8452); with DECSDM nothing moves.
          unless dm $ do
            forM_ [2 .. pr] $ \_ -> index e
            cols <- rd e rCOLS
            if right
              then if cx + pc >= cols then wr e rCX (cols - 1) >> wr e rWRAP 1
                   else wr e rCX (cx + pc) >> wr e rWRAP 0
              else wr e rCX 0 >> index e
    decrqss dat = do
      c <- getCold e
      top <- rd e rTOP
      bot <- rd e rBOT
      p0 <- rd e rPEN0
      p1 <- rd e rPEN1
      let ok v = reply e ("\ESCP1$r" ++ v ++ "\ESC\\")
          shape = case (cShape c, cBlink c) of
            (CursorBlock, True) -> 1; (CursorBlock, False) -> 2
            (CursorUnderline, True) -> 3; (CursorUnderline, False) -> 4
            (CursorBar, True) -> 5; (CursorBar, False) -> 6 :: Int
      case BC.unpack dat of
        "r" -> ok (show (top + 1) ++ ";" ++ show (bot + 1) ++ "r")
        " q" -> ok (show shape ++ " q")
        "\"p" -> ok "62;1\"p"
        "m" | p0 .&. complement cpMask == 0 && p1 == 0 -> ok "0m"
        _ -> reply e "\ESCP0$r\ESC\\"

-- | A new placement of a picture at a cell of the active screen.
newPlace :: VtImg -> Bool -> Int -> Int -> (Int, Int, Int, Int) -> (Int, Int) -> (Int, Int)
         -> Bool -> (Int, Int) -> Int -> Bool -> VtPlace
newPlace img alt line col src off (pc, pr) scaled cell pid six =
  VtPlace { vpKey = 0, vpImg = viKey img, vpPid = pid, vpAlt = alt, vpLine = line, vpCol = col
          , vpCols = pc, vpRows = pr, vpSrc = src, vpOff = off, vpScaled = scaled, vpCell = cell
          , vpZ = 0, vpSixel = six, vpErased = IS.empty }

------------------------------------------------------------------------------
-- APC: the kitty graphics protocol

apcOp :: Env s -> BS.ByteString -> ST s ()
apcOp e body = case BS.uncons body of
  Just (0x47, rest) -> do
    c <- getCold e
    case gfxCell c of
      Nothing -> return ()   -- a terminal without the protocol ignores it
      Just cell -> mapM_ (kittyCmd e cell) (parseKCmd rest)
  _ -> return ()

kittyCmd :: Env s -> (Int, Int) -> KCmd -> ST s ()
kittyCmd e cell k0 = do
  st <- getStore e
  case isPending st of
    -- a chunk of a transfer in progress: only m (and the payload) count.
    -- Each chunk is decoded as it comes, so the work is spread over the
    -- transfer ('Gather' keeps the pieces).
    Just (Pending k1 pcs n err) -> do
      let n' = n + BS.length (kPay k0)
          (pcs', err') = case err of
            Just _ -> (pcs, err)
            Nothing -> case chunk k1 (kPay k0) of
              Left why -> (emptyGather, Just why)
              Right raw -> (gatherAdd raw pcs, Nothing)
      if | n' > maxTransferBytes -> do
             putStore e st { isPending = Nothing }
             answer k1 0 "EFBIG:transfer too large"
         | kM k0 == 1 -> putStore e $! st { isPending = Just (Pending k1 pcs' n' err') }
         | otherwise -> do
             putStore e st { isPending = Nothing }
             finish k1 (maybe (decodeRaw k1 (gatherAll pcs')) Left err')
    Nothing
      | kM k0 == 1 && kA k0 `elem` ("tTq" :: String) ->
          let k1 = k0 { kPay = BS.empty }
              n = BS.length (kPay k0)
              p | n > maxTransferBytes = Pending k1 emptyGather n (Just "EFBIG:transfer too large")
                | otherwise = case chunk k0 (kPay k0) of
                    Left why -> Pending k1 emptyGather n (Just why)
                    Right raw -> Pending k1 (gatherAdd raw emptyGather) n Nothing
          in putStore e $! st { isPending = Just p }
      | otherwise -> finish k0 (decodePayload k0 (kPay k0))
  where
    answer k kid msg = mapM_ (emit e . VtReply) (kittyReply k kid msg)
    -- one chunk's base64, decoded (a fresh buffer); only direct
    -- transmission carries pixels
    chunk k pay
      | kT k /= 'd' = Left "EINVAL:unsupported transmission medium"
      | otherwise = maybe (Left "EINVAL:bad base64 data") Right (base64Decode pay)
    -- @res@ (the picture, decoded) is only looked at by the actions that
    -- carry one
    finish k res = case kA k of
      'q' -> answer k 0 (either id (const "OK") res)
      't' -> transmit k res False
      'T' -> transmit k res True
      'p' -> do
        st <- getStore e
        let found | kI k > 0 = imageByKid (kI k) st
                  | kN k > 0 = imageByNum (kN k) st
                  | otherwise = Nothing
        case found of
          Nothing -> answer k 0 "ENOENT:image not found"
          Just img -> place k img
      'd' -> delete k
      _ -> answer k 0 "EINVAL:unsupported action"
    transmit k res display
      | kU k /= 0 = answer k 0 "EINVAL:unicode placeholders are not supported"
      | otherwise = case res of
          Left err -> answer k 0 err
          Right (w, h, px) -> do
            st <- getStore e
            let (img, st1) = addImage (kI k) (kN k) w h px st
            putStore e st1
            if display then place k img else answer k (viKid img) "OK"
    place k img = case placeBox (PlaceSpec (viW img) (viH img) (kX k, kY k, kW k, kH k)
                                           (kOX k, kOY k) (kC k, kR k) cell) of
      Nothing -> answer k (viKid img) "EINVAL:empty source rectangle"
      Just (src, off, (pc, pr), scaled) -> do
        cy <- rd e rCY
        cx <- rd e rCX
        (alt, line) <- anchorOf e cy
        st <- getStore e
        let pl = (newPlace img alt line cx src off (pc, pr) scaled cell (max 0 (kP k)) False) { vpZ = kZ k }
        putStore e $! addPlacement pl st
        answer k (viKid img) "OK"
        -- the cursor moves past the picture: down to its last row (scrolling
        -- as needed) and right of it, unless C=1
        unless (kCur k == 1) $ do
          forM_ [2 .. pr] $ \_ -> index e
          cols <- rd e rCOLS
          if cx + pc >= cols then wr e rCX (cols - 1) >> wr e rWRAP 1
          else wr e rCX (cx + pc) >> wr e rWRAP 0
    delete k = do
      st <- getStore e
      rows <- rd e rROWS
      cy <- rd e rCY
      cx <- rd e rCX
      (alt, base) <- anchorOf e 0
      let d = kD k
          free = d >= 'A' && d <= 'Z'
          kidOf pl = maybe 0 viKid (IM.lookup (vpImg pl) (isImgs st))
          onScreen pl = vpAlt pl == alt && vpLine pl - base < rows && vpLine pl - base + vpRows pl > 0
          at r c pl = vpAlt pl == alt && r >= vpLine pl - base && r < vpLine pl - base + vpRows pl
                      && c >= vpCol pl && c < vpCol pl + vpCols pl
          pidOk pl = kP k <= 0 || vpPid pl == kP k
          -- id and number 0 name nothing (sixel and id-less pictures have
          -- id 0, pictures sent without a number have number 0)
          byNum = if kN k <= 0 then [] else maybe [] (\i -> [viKey i]) (imageByNum (kN k) st)
          (sel, also) = case toLowerC d of
            'a' -> (onScreen, [])
            'i' | kI k <= 0 -> (const False, [])
                | otherwise -> (\pl -> kidOf pl == kI k && pidOk pl, maybe [] (\i -> [viKey i]) (imageByKid (kI k) st))
            'n' -> (\pl -> vpImg pl `elem` byNum && pidOk pl, byNum)
            'c' -> (at cy cx, [])
            'p' -> (at (kY k - 1) (kX k - 1), [])
            'q' -> (\pl -> at (kY k - 1) (kX k - 1) pl && vpZ pl == kZ k, [])
            'x' -> (\pl -> vpAlt pl == alt && kX k - 1 >= vpCol pl && kX k - 1 < vpCol pl + vpCols pl, [])
            'y' -> (\pl -> vpAlt pl == alt && kY k - 1 >= vpLine pl - base && kY k - 1 < vpLine pl - base + vpRows pl, [])
            'z' -> (\pl -> vpZ pl == kZ k, [])
            'r' -> (\pl -> kidOf pl > 0 && kidOf pl >= kX k && kidOf pl <= kY k
                   , [ viKey i | i <- IM.elems (isImgs st), viKid i > 0, viKid i >= kX k, viKid i <= kY k ])
            _ -> (const False, [])
          -- upper case frees the pictures left with no placement: for i, n
          -- and r the ones it names, otherwise every one (as kitty does,
          -- so `clear` and then d=A gives the memory back)
          freeing | toLowerC d `elem` ("inr" :: String) = also
                  | otherwise = IM.keys (isImgs st)
      putStore e $! deletePlaces sel free (if free then freeing else []) st
    toLowerC ch = if ch >= 'A' && ch <= 'Z' then toEnum (fromEnum ch + 32) else ch

------------------------------------------------------------------------------
-- OSC

oscOp :: Env s -> BS.ByteString -> Bool -> ST s ()
oscOp e body bel =
  let (numB, rest) = BS.break (== 0x3b) body
      arg = BS.drop 1 rest
  in case readNum numB of
       Just 0 -> title arg
       Just 2 -> title arg
       Just 7 -> cwd arg
       Just 8 -> link arg
       Just 9 -> notify9 arg
       Just n | n >= 10 && n <= 12 -> colours n arg
       Just 22 -> pointer arg
       Just 52 -> clipboard arg
       Just 112 -> modCold e (\c -> c { cCurCol = Nothing })
       Just 133 -> mark arg
       Just 633 -> mark arg
       Just 777 -> notify777 arg
       _ -> return ()
  where
    title arg = do
      let t = T.filter printableC (TE.decodeUtf8Lenient (utf8Prefix 4096 arg))
      modCold e (\c -> c { cTitle = t })
      emit e (VtTitle t)
    -- a path or URI with control characters (raw or percent-encoded) is refused, as in titles
    cwd arg = case BS.stripPrefix "file://" arg of
      Just rest | not (BS.null p), T.all printableC path, T.all printableC host ->
                    emit e (VtCwd (forceString (T.unpack host)) (forceString (T.unpack path)))
        where (h, p) = BS.break (== 0x2f) rest
              path = TE.decodeUtf8Lenient (percentDecode p)
              host = TE.decodeUtf8Lenient (BS.take 255 h)
      _ -> return ()
    link arg = do
      let uri = BS.drop 1 (BS.dropWhile (/= 0x3b) arg)
          scheme = map toLower (BC.unpack (BC.takeWhile (/= ':') uri))
          t = TE.decodeUtf8Lenient uri
          ok = not (BS.null uri) && BS.length uri <= 2048 && BC.elem ':' uri
               && scheme `elem` ["http", "https", "file", "mailto"] && T.all printableC t
          -- evaluated now: a thunk here would keep the whole OSC body (and
          -- every scrollback row the link reaches) alive
          !l = if ok then Just $! t else Nothing
      modCold e (\c -> c { cLink = l })
      fl <- rd e rFLAGS
      wr e rFLAGS (if ok then fl .|. fLink else fl .&. complement fLink)
    notify9 arg
      | BS.null arg = return ()
      | BC.all isDigit (BC.takeWhile (/= ';') arg) = return ()   -- ConEmu's OSC 9;n;... progress and friends
      | otherwise = emit e (VtNotify T.empty (TE.decodeUtf8Lenient arg))
    notify777 arg = case BC.split ';' arg of
      ("notify" : t : body') -> emit e (VtNotify (TE.decodeUtf8Lenient t)
                                          (TE.decodeUtf8Lenient (BS.intercalate ";" body')))
      _ -> return ()
    colours n arg = do
      c <- getCold e
      let fields = zip [n ..] (BC.split ';' arg)
          spec (RGB r g b) = "rgb:" ++ hex4 r ++ "/" ++ hex4 g ++ "/" ++ hex4 b
          end = if bel then "\a" else "\ESC\\"
          cur = maybe (cFg c) id (cCurCol c)
      forM_ fields $ \(k, f) ->
        if | f == "?" && k <= 12 ->
               reply e ("\ESC]" ++ show k ++ ";" ++ spec (case k of 11 -> cBg c; 12 -> cur; _ -> cFg c) ++ end)
           -- the cursor colour (fg and bg stay the theme's)
           | k == 12, Just (r, g, b) <- parseOscColor (BC.unpack (BS.take 64 f)) ->
               modCold e (\c' -> c' { cCurCol = Just (RGB r g b) })
           | otherwise -> return ()
    -- OSC 22: a pointer shape name (letters, digits, - and _, as the CSS and
    -- X cursor names are); anything else, or empty, is the default
    pointer arg =
      let ok = not (BS.null arg) && BS.length arg <= 32
               && BC.all (\ch -> ch == '-' || ch == '_' || (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') || isDigit ch) arg
      in unless (arg == "?__current__") $
           modCold e (\c -> c { cPointer = if ok then T.pack (BC.unpack arg) else T.empty })
    clipboard arg = do
      let dat = BS.drop 1 (BS.dropWhile (/= 0x3b) arg)
      unless (dat == "?") $ case base64Decode dat of
        Just bytes -> emit e (VtClipboard (TE.decodeUtf8Lenient bytes))
        Nothing -> return ()
    mark arg = do
      let fields = BC.split ';' arg
      cy <- rd e rCY
      first <- rd e rFIRST
      sbl <- Seq.length <$> readSTRef (eSb e)
      let at = first + sbl + cy
      case fields of
        ("A" : _) -> emit e (VtMark at MarkPrompt)
        ("B" : _) -> do cx <- rd e rCX
                        cols <- rd e rCOLS
                        emit e (VtMark at (MarkInput (min cx (cols - 1))))
        ("C" : _) -> do c <- getCold e
                        writeSTRef (eCold e) $! c { cCmd = Nothing, cCmdOk = False }
                        emit e (VtMark at (MarkExec (cCmd c) (cCmdOk c && isJust (cCmd c))))
        ("D" : rest) -> emit e (VtMark at (MarkDone (case rest of
                                                       (s : _) -> readSigned s
                                                       [] -> Nothing)))
        -- the nonce is the field after the (escaped, so ';'-free) line
        ("E" : cmd : rest) -> do
          c <- getCold e
          let !t = TE.decodeUtf8Lenient (unescape633 cmd)
              ok = not (BS.null (cNonce c)) && take 1 rest == [cNonce c]
          writeSTRef (eCold e) $! c { cCmd = Just t, cCmdOk = ok }
        _ -> return ()

-- | Neither a C0 or C1 control nor DEL.
printableC :: Char -> Bool
printableC c = c >= ' ' && c /= '\DEL' && (c < '\x80' || c >= '\xa0')

forceString :: String -> String
forceString str = length str `seq` str

readNum :: BS.ByteString -> Maybe Int
readNum b
  | BS.null b || BS.length b > 5 || not (BC.all isDigit b) = Nothing
  | otherwise = Just (BS.foldl' (\n d -> n * 10 + fromIntegral d - 48) 0 b)

readSigned :: BS.ByteString -> Maybe Int
readSigned b = case BC.uncons b of
  Just ('-', r) -> negate <$> readNum r
  _ -> readNum b

hex4 :: Word8 -> String
hex4 w = let h = hexDigit (fromIntegral w `shiftR` 4) ; l = hexDigit (fromIntegral w .&. 15) in [h, l, h, l]
  where hexDigit :: Int -> Char
        hexDigit d = "0123456789abcdef" !! d

-- | At most n bytes, not cutting a UTF-8 sequence.
utf8Prefix :: Int -> BS.ByteString -> BS.ByteString
utf8Prefix n b
  | BS.length b <= n = b
  | otherwise = let cut k = if k > 0 && BS.index b k .&. 0xc0 == 0x80 then cut (k - 1) else k
                in BS.take (cut n) b

hexVal :: Word8 -> Maybe Int
hexVal c
  | c >= 0x30 && c <= 0x39 = Just (fromIntegral c - 0x30)
  | c >= 0x61 && c <= 0x66 = Just (fromIntegral c - 0x57)
  | c >= 0x41 && c <= 0x46 = Just (fromIntegral c - 0x37)
  | otherwise = Nothing

percentDecode :: BS.ByteString -> BS.ByteString
percentDecode = BS.pack . go . BS.unpack
  where
    go (0x25 : h : l : rest) | Just a <- hexVal h, Just b <- hexVal l = fromIntegral (a * 16 + b) : go rest
    go (c : rest) = c : go rest
    go [] = []

-- | VS Code's OSC 633 escaping: @\\\\@ is a backslash, @\\xAB@ a byte.
unescape633 :: BS.ByteString -> BS.ByteString
unescape633 = BS.pack . go . BS.unpack
  where
    go (0x5c : 0x5c : rest) = 0x5c : go rest
    go (0x5c : 0x78 : h : l : rest) | Just a <- hexVal h, Just b <- hexVal l = fromIntegral (a * 16 + b) : go rest
    go (c : rest) = c : go rest
    go [] = []

------------------------------------------------------------------------------
-- Resize

-- | Change the size (rows, cols). Rows are cut or padded, never re-wrapped
-- (soft-wrap columns are kept). Shrinking the primary screen pushes lines off
-- its top into the scrollback as far as needed to keep the cursor row, and
-- growing it brings them back, as xterm does. Saved cursors stay at the same
-- screen row (clamped) and keep their pending wrap, as xterm. Margins reset
-- to the whole screen and tab stops to every 8 columns.
resizeVt :: Int -> Int -> VtScreen -> VtScreen
resizeVt r c s
  | rows == oRows && cols == oCols = s
  | otherwise = runST $ do
      -- primary: lines off the top into the scrollback
      let k = if rows < oRows then max 0 (mainY + 1 - rows) else 0
      -- (thawed only to be read)
      pushed <- mapM (\i -> do row <- unsafeThawSTUArray (gRows mainG ! i)
                               packRow oCols row (gExtra mainG ! i) (gWrap mainG `unsafeAt` i))
                     [0 .. k - 1]
      let sbPushed = foldl (Seq.|>) (vsSb s) pushed
          over = max 0 (Seq.length sbPushed - vsCap s)
          sb1 = Seq.drop over sbPushed
          first1 = reg s rFIRST + (if vsCap s <= 0 then k else over)
          sb1' = if vsCap s <= 0 then Seq.empty else sb1
          pull = if rows > oRows then min (rows - oRows) (Seq.length sb1') else 0
          (sb2, back) = Seq.splitAt (Seq.length sb1' - pull) sb1'
          backRows = [ let (arr, cut) = sbToRow cols x
                           ex = cutEx (sbExtras x)
                       in (arr, if cut then IM.delete (cols - 1) ex else ex, sbWrapCol meta)
                     | x@(SbRow meta _ _) <- foldr (:) [] back ]
          keptMain = [ cutLine mainG i | i <- [k .. min oRows (k + rows - pull) - 1] ]
          mainRows = take rows (backRows ++ keptMain ++ repeat (blankRowU cols, IM.empty, 0))
          kAlt = if rows < oRows then max 0 (altY + 1 - rows) else 0
          altRows = take rows ([ cutLine altG i | i <- [kAlt .. oRows - 1] ] ++ repeat (blankRowU cols, IM.empty, 0))
          mainG' = mkGrid mainRows
          altG' = mkGrid altRows
          dyMain = pull - k
          cy' = if alt then cy - kAlt else cy + dyMain
          -- Saved cursors stay at the same screen row (clamped) and keep
          -- their pending wrap (as xterm); built strictly, or each resize
          -- would wrap another thunk.
          clampS msv = case msv of
            Nothing -> Nothing
            Just sv -> Just $! sv { svX = min (cols - 1) (svX sv)
                                  , svY = max 0 (min (rows - 1) (svY sv)) }
          cold' = cold { cOther = if alt then mainG' else altG'
                       , cSaveMain = clampS (cSaveMain cold)
                       , cSaveAlt = clampS (cSaveAlt cold)
                       , cTabs = defaultTabs cols
                       -- alternate-screen placements move with its rows
                       , cImg = if kAlt == 0 then cImg cold
                                else mapPlaces (\pl -> if not (vpAlt pl) then Just pl
                                                       else let l = vpLine pl - kAlt
                                                            in if l + vpRows pl <= 0 then Nothing
                                                               else Just pl { vpLine = l }) (cImg cold) }
          regs' = vsRegs s U.// [ (rCX, min (cols - 1) cx), (rCY, max 0 (min (rows - 1) cy'))
                                , (rWRAP, 0), (rTOP, 0), (rBOT, rows - 1), (rROWS, rows), (rCOLS, cols)
                                , (rFIRST, first1) ]
      return $! s { vsRegs = regs', vsGrid = if alt then altG' else mainG', vsCold = cold', vsSb = sb2 }
  where
    rows = clampDim r
    cols = clampDim c
    oRows = reg s rROWS
    oCols = reg s rCOLS
    cx = reg s rCX
    cy = reg s rCY
    alt = vtAltActive s
    cold = vsCold s
    (mainG, altG) = if alt then (cOther cold, vsGrid s) else (vsGrid s, cOther cold)
    mainY = if alt then maybe (oRows - 1) svY (cSaveMain cold) else cy
    altY = if alt then cy else 0
    cutEx ex = if IM.null ex then ex else fst (IM.split cols ex)
    -- a row cut (or padded) to the new width; a cut wide head loses its extras
    cutLine g i = let (arr, bl) = cutRow (gRows g ! i)
                  in (arr, foldr IM.delete (cutEx (gExtra g ! i)) bl, gWrap g `unsafeAt` i)
    cutRow :: UArray Int Int -> (UArray Int Int, [Int])
    cutRow old = runST $ do
      arr <- newArray (0, 2 * cols - 1) 0
      forM_ [0 .. cols - 1] $ \i ->
        if i < oCols
          then unsafeWrite arr (2 * i) (old `unsafeAt` (2 * i)) >> unsafeWrite arr (2 * i + 1) (old `unsafeAt` (2 * i + 1))
          else unsafeWrite arr (2 * i) 0x20
      bl <- fixRange arr cols (cols - 1) (cols - 1)
      a <- unsafeFreezeSTUArray arr
      return (a, bl)
    mkGrid rs =
      let n = length rs
          !rowsA = listArray (0, n - 1) (map (\(a, _, _) -> a) rs)
          !wrapA = U.listArray (0, n - 1) (map (\(_, _, w) -> w) rs)
          !exA = listArray (0, n - 1) (map (\(_, x, _) -> x) rs)
      in forceArr rowsA `seq` forceArr exA `seq` Grid rowsA wrapA exA
    forceArr a = foldr seq () [a ! i | i <- [0 .. length a - 1]]
