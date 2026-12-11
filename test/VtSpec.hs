{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the terminal emulator core (plan 0046): "Cmedit.Vt" and
-- "Cmedit.VtScreen".
--
-- Hand-written cases per sequence family compare screen text, cells,
-- cursor, modes and events byte for byte. Then: the same stream fed in one
-- chunk and in any chunking gives the same screen; a fuzz of random byte
-- soup and real sequences (no exception, cursor in bounds, every row exactly
-- cols cells, also across resizes); captures of real programs
-- (@test/data/vt/@: ls, vim, less, top, bash line editing) look right; and
-- 10 000 lines of scrollback stay within the memory target.
--
-- Spec.hs calls 'vtSpec' with its own @check@.
module VtSpec (vtSpec) where

import Control.Exception (SomeException, evaluate, try)
import Control.Monad (forM_, unless)
import Data.Bits (shiftR, xor, (.&.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import Data.IORef (newIORef, readIORef)
import Data.List (foldl', isInfixOf)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import Data.Word (Word64, Word8)
import GHC.Clock (getMonotonicTime)
import GHC.Stats (GCDetails (..), RTSStats (..), getRTSStats, getRTSStatsEnabled)
import System.Directory (doesFileExist)
import System.Mem (performMajorGC)

import Cmedit.TermTypes
import Cmedit.Types
import Cmedit.VtScreen
import Cmedit.Width (charWidth)

vtSpec :: (String -> Bool -> IO ()) -> IO ()
vtSpec check = do
  printTests check
  controlTests check
  cursorTests check
  eraseTests check
  regionTests check
  charsetAndAltTests check
  modeTests check
  sgrTests check
  replyTests check
  eventTests check
  scrollbackTests check
  resizeTests check
  chunkTests check
  fuzzTests check
  recordedTests check
  memoryTests check
  reviewFixTests check
  reviewMemoryTests check

------------------------------------------------------------------------------
-- Helpers

utf8 :: String -> BS.ByteString
utf8 = TE.encodeUtf8 . T.pack

-- | A fresh rows x cols terminal (scrollback 100) fed the string (UTF-8).
term :: Int -> Int -> String -> VtScreen
term r c str = fst (feed (utf8 str) (newVtScreen 100 r c))

evs :: Int -> Int -> String -> [VtEvent]
evs r c str = snd (feed (utf8 str) (newVtScreen 100 r c))

more :: String -> VtScreen -> VtScreen
more str s = fst (feed (utf8 str) s)

rowsOf :: VtScreen -> [String]
rowsOf = map T.unpack . vtScreenText

cell :: VtScreen -> Int -> Int -> Cell
cell s r c = vtViewCells s 0 r !! c

styleOf :: VtScreen -> Int -> Int -> Style
styleOf s r c = cellStyle (cell s r c)

attrOf :: VtScreen -> Int -> Int -> Int
attrOf s r c = styleAttr (styleOf s r c)

viewText :: VtScreen -> Int -> Int -> String
viewText s off r = trimEnd [ ch | Cell ch _ <- vtViewCells s off r, ch /= '\0' ]

trimEnd :: String -> String
trimEnd = reverse . dropWhile (== ' ') . reverse

replies :: [VtEvent] -> [BS.ByteString]
replies es = [ b | VtReply b <- es ]

feedChunks :: [BS.ByteString] -> VtScreen -> (VtScreen, [VtEvent])
feedChunks cs s0 = let (s, acc) = foldl' step (s0, []) cs in (s, concat (reverse acc))
  where step (s, acc) c = let (s', e) = feed c s in (s', e : acc)

------------------------------------------------------------------------------
-- Printing, autowrap, wide and combining glyphs, UTF-8

printTests :: (String -> Bool -> IO ()) -> IO ()
printTests check = do
  let s1 = term 5 10 "hello"
  check "vt: print" (take 1 (rowsOf s1) == ["hello"] && vtCursor s1 == Just (0, 5))
  let s2 = term 5 10 "abcdefghijkl"
  check "vt: autowrap onto the next row"
    (take 2 (rowsOf s2) == ["abcdefghij", "kl"] && vtCursor s2 == Just (1, 2))
  check "vt: autowrap sets the soft-wrap flag"
    (vtLineText s2 0 == Just ("abcdefghij", True) && vtLineText s2 1 == Just ("kl", False))
  let s3 = term 5 10 "abcdefghij"
  check "vt: pending wrap keeps the cursor in the last column" (vtCursor s3 == Just (0, 9))
  check "vt: CR LF after a full row makes no blank row"
    (take 3 (rowsOf (more "\r\nX" s3)) == ["abcdefghij", "X", ""] && fmap snd (vtLineText (more "\r\nX" s3) 0) == Just False)
  check "vt: the next glyph wraps" (take 2 (rowsOf (more "X" s3)) == ["abcdefghij", "X"])
  check "vt: CUP cancels the pending wrap" (take 2 (rowsOf (more "\ESC[1;1HX" s3)) == ["Xbcdefghij", ""])
  let s4 = term 5 10 "\ESC[?7labcdefghijkl"
  check "vt: DECAWM off overwrites the last column"
    (take 2 (rowsOf s4) == ["abcdefghil", ""] && vtCursor s4 == Just (0, 9))
  let s5 = term 3 10 "中文x"
  check "vt: wide glyphs take a head and a continuation cell"
    (map cellChar (take 5 (vtViewCells s5 0 0)) == "中\0文\0x" && vtCursor s5 == Just (0, 5)
     && take 1 (rowsOf s5) == ["中文x"])
  let s6 = term 3 5 "abcd中"
  check "vt: a wide glyph at the last column wraps whole"
    (take 2 (rowsOf s6) == ["abcd", "中"] && vtCursor s6 == Just (1, 2)
     && fmap snd (vtLineText s6 0) == Just True && cellChar (cell s6 0 4) == ' ')
  check "vt: overwriting a wide head blanks its continuation"
    (map cellChar (take 2 (vtViewCells (term 3 10 "中\rx") 0 0)) == "x ")
  check "vt: overwriting a continuation blanks the head"
    (map cellChar (take 2 (vtViewCells (term 3 10 "中\r\ESC[Cy") 0 0)) == " y")
  let s7 = term 3 10 "e\x301x"
  check "vt: a combining mark rides on the glyph before it"
    (cellChar (cell s7 0 0) == 'e' && cellComb (cell s7 0 0) == "\x301" && cellChar (cell s7 0 1) == 'x'
     && vtCursor s7 == Just (0, 2) && vtLineText s7 0 == Just ("e\x301x", False))
  check "vt: a combining mark on a wide glyph goes to its head"
    (cellComb (cell (term 3 10 "中\x301") 0 0) == "\x301")
  let s8 = term 3 5 "abcde\x301"
  check "vt: a combining mark at the pending-wrap column"
    (cellComb (cell s8 0 4) == "\x301" && vtCursor s8 == Just (0, 4))
  check "vt: at most 8 combining marks per cell"
    (T.length (cellComb (cell (term 3 10 ('a' : replicate 50 '\x301')) 0 0)) == 8)
  check "vt: invisible format controls are dropped" (take 1 (rowsOf (term 3 10 "a\x200B\&b")) == ["ab"])
  let bytesTerm bs = fst (feed (BS.pack bs) (newVtScreen 10 3 20))
  check "vt: malformed UTF-8 becomes U+FFFD (invalid byte)"
    (take 1 (rowsOf (bytesTerm [0x61, 0xff, 0x62])) == ["a\xfffd\&b"])
  check "vt: malformed UTF-8 (overlong, truncated, surrogate)"
    (take 1 (rowsOf (bytesTerm [0xc0, 0x80, 0x41, 0xe2, 0x82, 0x41, 0xed, 0xa0, 0x80, 0x5a]))
       == ["\xfffd\xfffd\&A\xfffd\&A\xfffd\xfffd\xfffd\&Z"])
  check "vt: four-byte UTF-8 (emoji is wide)"
    (map cellChar (take 3 (vtViewCells (bytesTerm [0xf0, 0x9f, 0x98, 0x80, 0x41]) 0 0)) == "\x1f600\0A")
  check "vt: a C1 CSI in UTF-8 form" (take 1 (rowsOf (bytesTerm (map (fromIntegral . fromEnum) "abc" ++ [0xc2, 0x9b] ++ map (fromIntegral . fromEnum) "1;1HX"))) == ["Xbc"])
  check "vt: the emulator's width fast paths agree with Width.charWidth"
    (all (\c -> charWidth c == 1) ['\x2500' .. '\x259f']
     && all (\c -> charWidth c == 2) (['\x4e00', '\x4e01' .. '\x9fff'] ++ ['\xac00' .. '\xd7a3']))
  check "vt: DEL and NUL print nothing" (take 1 (rowsOf (term 3 10 "a\DEL\NULb")) == ["ab"])

------------------------------------------------------------------------------
-- C0 controls and tab stops

controlTests :: (String -> Bool -> IO ()) -> IO ()
controlTests check = do
  check "vt: BS" (take 1 (rowsOf (term 3 10 "abc\bX")) == ["abX"] && vtCursor (term 3 10 "\b\b") == Just (0, 0))
  check "vt: BS from the pending-wrap state" (take 1 (rowsOf (term 3 5 "abcde\bX")) == ["abcXe"])
  check "vt: HT to the default stops" (cellChar (cell (term 3 20 "a\tb") 0 8) == 'b')
  check "vt: HT stops at the last column" (vtCursor (term 3 10 (replicate 20 '\t')) == Just (0, 9))
  check "vt: LF keeps the column" (take 2 (rowsOf (term 3 10 "ab\ncd")) == ["ab", "  cd"])
  let lnm = term 3 10 "\ESC[20hab\ncd"
  check "vt: LNM makes LF a newline" (take 2 (rowsOf lnm) == ["ab", "cd"] && vmNewline (vtModes lnm))
  check "vt: VT and FF act as LF" (take 3 (rowsOf (term 3 10 "a\vb\fc")) == ["a", " b", "  c"])
  check "vt: TBC 3, HTS, HT" (cellChar (cell (term 3 20 "\ESC[3g\ESC[4G\ESCH\r\tX") 0 3) == 'X')
  check "vt: TBC 3 leaves no stops" (vtCursor (term 3 20 "\ESC[3g\t") == Just (0, 19))
  check "vt: TBC 0 clears the stop at the cursor" (vtCursor (term 3 30 "\ESC[9G\ESC[g\r\t") == Just (0, 16))
  check "vt: CHT" (vtCursor (term 3 20 "\ESC[2I") == Just (0, 16))
  check "vt: CBT" (vtCursor (term 3 20 "\ESC[10G\ESC[Z") == Just (0, 8) && vtCursor (term 3 20 "\ESC[10G\ESC[5Z") == Just (0, 0))
  check "vt: CAN aborts a sequence" (take 1 (rowsOf (term 3 10 "\ESC[3\CAN1;1Hx")) == ["1;1Hx"])
  check "vt: a C0 inside CSI is executed" (take 2 (rowsOf (term 3 10 "ab\ESC[\n2Dx")) == ["ab", "x"])

------------------------------------------------------------------------------
-- Cursor movement

cursorTests :: (String -> Bool -> IO ()) -> IO ()
cursorTests check = do
  check "vt: CUP" (cellChar (cell (term 10 20 "\ESC[5;7HX") 4 6) == 'X')
  check "vt: CUP clamps" (vtCursor (term 10 20 "\ESC[99;99H") == Just (9, 19))
  check "vt: CUP defaults" (vtCursor (term 10 20 "\ESC[5;5H\ESC[H") == Just (0, 0) && vtCursor (term 10 20 "\ESC[;5H") == Just (0, 4))
  let at s = vtCursor (term 10 20 ("\ESC[5;5H" ++ s))
  check "vt: CUU / CUD / CUF / CUB"
    (at "\ESC[2A" == Just (2, 4) && at "\ESC[3B" == Just (7, 4) && at "\ESC[2C" == Just (4, 6)
     && at "\ESC[10D" == Just (4, 0) && at "\ESC[0A" == Just (3, 4) && at "\ESC[99B" == Just (9, 4))
  check "vt: CNL / CPL" (at "\ESC[2E" == Just (6, 0) && at "\ESC[F" == Just (3, 0))
  check "vt: CHA / HPA / HPR" (at "\ESC[3G" == Just (4, 2) && at "\ESC[5`" == Just (4, 4) && at "\ESC[2a" == Just (4, 6))
  check "vt: VPA / VPR" (at "\ESC[2d" == Just (1, 4) && at "\ESC[2e" == Just (6, 4))
  check "vt: HVP" (at "\ESC[2;3f" == Just (1, 2))
  check "vt: CUU stops at the top margin from inside the region"
    (vtCursor (term 10 20 "\ESC[3;6r\ESC[5;1H\ESC[10A") == Just (2, 0))
  check "vt: CUU above the region goes to row 0"
    (vtCursor (term 10 20 "\ESC[3;6r\ESC[2;1H\ESC[5A") == Just (0, 0))
  check "vt: CUD stops at the bottom margin" (vtCursor (term 10 20 "\ESC[3;6r\ESC[4;1H\ESC[10B") == Just (5, 0))

------------------------------------------------------------------------------
-- Erasing, inserting, deleting

eraseTests :: (String -> Bool -> IO ()) -> IO ()
eraseTests check = do
  let base = "abcde\r\nfghij\r\nklmno"
  check "vt: ED 0" (rowsOf (term 3 5 (base ++ "\ESC[2;3H\ESC[J")) == ["abcde", "fg", ""])
  check "vt: ED 1" (rowsOf (term 3 5 (base ++ "\ESC[2;3H\ESC[1J")) == ["", "   ij", "klmno"])
  let ed2 = term 3 5 (base ++ "\ESC[2;3H\ESC[2J")
  check "vt: ED 2 keeps the cursor" (rowsOf ed2 == ["", "", ""] && vtCursor ed2 == Just (1, 2))
  check "vt: EL 0 / 1 / 2"
    (take 1 (rowsOf (term 3 5 "abcde\ESC[1;3H\ESC[K")) == ["ab"]
     && take 1 (rowsOf (term 3 5 "abcde\ESC[1;3H\ESC[1K")) == ["   de"]
     && take 1 (rowsOf (term 3 5 "abcde\ESC[1;3H\ESC[2K")) == [""])
  check "vt: ECH" (take 1 (rowsOf (term 3 5 "abcde\ESC[1;2H\ESC[2X")) == ["a  de"])
  let bce = term 3 5 "\ESC[1;4;41m\ESC[2J"
  check "vt: erase uses the background colour only (BCE)"
    (styleOf bce 1 1 == Style Default Red attrNone && cellChar (cell bce 1 1) == ' ')
  check "vt: EL with a pending wrap erases the last column and cancels the wrap"
    (take 2 (rowsOf (term 3 5 "abcde\ESC[KX")) == ["abcdX", ""])
  check "vt: ICH" (take 1 (rowsOf (term 3 5 "abcde\ESC[1;2H\ESC[2@")) == ["a  bc"])
  check "vt: ICH keeps a combining mark left of the cursor"
    (take 1 (rowsOf (term 3 6 "ae\x301\&b\ESC[1;3H\ESC[@")) == ["ae\x301 b"])
  check "vt: DCH" (take 1 (rowsOf (term 3 5 "abcde\ESC[1;2H\ESC[2P")) == ["ade"])
  check "vt: ICH splitting a wide glyph blanks both halves"
    (take 1 (rowsOf (term 3 6 "a中b\ESC[1;3H\ESC[@")) == ["a   b"])
  check "vt: DCH at a continuation blanks the head"
    (take 1 (rowsOf (term 3 6 "a中bc\ESC[1;3H\ESC[P")) == ["a bc"])
  let four = "a\r\nb\r\nc\r\nd"
  check "vt: IL" (rowsOf (term 4 5 (four ++ "\ESC[2;3H\ESC[L")) == ["a", "", "b", "c"]
                  && vtCursor (term 4 5 (four ++ "\ESC[2;3H\ESC[L")) == Just (1, 0))
  check "vt: DL" (rowsOf (term 4 5 (four ++ "\ESC[2;1H\ESC[M")) == ["a", "c", "d", ""])
  check "vt: IL inside a region" (rowsOf (term 4 5 (four ++ "\ESC[1;3r\ESC[2;1H\ESC[L")) == ["a", "", "b", "d"])
  check "vt: IL outside the region is ignored"
    (rowsOf (term 4 5 (four ++ "\ESC[1;2r\ESC[4;3H\ESC[L")) == ["a", "b", "c", "d"]
     && vtCursor (term 4 5 (four ++ "\ESC[1;2r\ESC[4;3H\ESC[L")) == Just (3, 2))
  check "vt: SU / SD"
    (rowsOf (term 4 5 (four ++ "\ESC[S")) == ["b", "c", "d", ""]
     && rowsOf (term 4 5 (four ++ "\ESC[T")) == ["", "a", "b", "c"]
     && rowsOf (term 4 5 (four ++ "\ESC[2;3r\ESC[S")) == ["a", "c", "", "d"])
  check "vt: SU pushes into the scrollback, SD does not"
    (vtScrollbackLen (term 4 5 (four ++ "\ESC[2S")) == 2 && vtScrollbackLen (term 4 5 (four ++ "\ESC[2T")) == 0)
  check "vt: REP" (take 1 (rowsOf (term 3 10 "a\ESC[3b")) == ["aaaa"])
  check "vt: REP of a wide glyph" (take 1 (rowsOf (term 3 10 "中\ESC[2b")) == ["中中中"])
  check "vt: REP wraps" (take 2 (rowsOf (term 3 5 "x\ESC[6b")) == ["xxxxx", "xx"])
  -- The checks below were confirmed against xterm 398.
  check "vt: REP acts only right after a glyph"
    (take 1 (rowsOf (term 3 10 "a\ESC[2b\ESC[2b")) == ["aaa"] && take 1 (rowsOf (term 3 10 "a\ESC[Ab\ESC[b")) == ["abb"]
     && take 1 (rowsOf (term 3 10 "a\r\ESC[b")) == ["a"])
  check "vt: SD with an explicit 0 or two params is mouse tracking"
    (rowsOf (term 4 5 (four ++ "\ESC[0T")) == ["a", "b", "c", "d"] && rowsOf (term 4 5 (four ++ "\ESC[1;1T")) == ["a", "b", "c", "d"])
  check "vt: VPR passes the bottom margin, except in origin mode"
    (vtCursor (term 8 5 "\ESC[3;6r\ESC[4;1H\ESC[9e") == Just (7, 0)
     && vtCursor (term 8 5 "\ESC[3;6r\ESC[?6h\ESC[2;1H\ESC[9e") == Just (5, 0))
  check "vt: DECAWM off keeps the pending-wrap flag"
    (take 2 (rowsOf (term 3 5 "\ESC[?7labcde\ESC[?7hX")) == ["abcde", "X"])
  check "vt: DECAWM off drops a wide glyph that does not fit"
    (take 1 (rowsOf (term 3 5 "\ESC[?7labcd中")) == ["abcd"] && take 1 (rowsOf (term 3 5 "\ESC[?7labc中")) == ["abc中"])
  check "vt: CBT keeps a pending wrap" (take 2 (rowsOf (term 3 10 "abcdefghij\ESC[ZX")) == ["abcdefghij", "X"])
  check "vt: EL with a bad param keeps a pending wrap" (take 2 (rowsOf (term 3 5 "abcde\ESC[5KX")) == ["abcde", "X"])
  check "vt: DECSTR keeps the pending wrap in the saved cursor"
    (take 2 (rowsOf (term 3 5 "abcde\ESC[!p\ESC[uX")) == ["abcde", "X"])
  check "vt: DECALN" (rowsOf (term 2 3 "\ESC#8") == ["EEE", "EEE"])

------------------------------------------------------------------------------
-- Scroll regions, origin mode, saved cursor, insert mode

regionTests :: (String -> Bool -> IO ()) -> IO ()
regionTests check = do
  let five = "1\r\n2\r\n3\r\n4\r\n5"
  check "vt: DECSTBM homes the cursor" (vtCursor (term 5 5 (five ++ "\ESC[2;4r")) == Just (0, 0))
  check "vt: LF at the bottom margin scrolls the region only"
    (rowsOf (term 5 5 (five ++ "\ESC[2;4r\ESC[4;1H\n")) == ["1", "3", "4", "", "5"])
  check "vt: RI at the top margin scrolls the region down"
    (rowsOf (term 5 5 (five ++ "\ESC[2;4r\ESC[2;1H\ESCM")) == ["1", "", "2", "3", "5"])
  check "vt: RI at the top of the screen scrolls down" (rowsOf (term 3 5 "a\r\nb\ESC[H\ESCM") == ["", "a", "b"])
  check "vt: a partial region scrolls nothing into the scrollback"
    (vtScrollbackLen (term 5 5 (five ++ "\ESC[2;4r\ESC[4;1H\n\n\n")) == 0)
  check "vt: LF below the region at the last row does not scroll"
    (rowsOf (term 5 5 (five ++ "\ESC[1;3r\ESC[5;1H\n")) == ["1", "2", "3", "4", "5"])
  check "vt: an invalid DECSTBM is ignored" (vtCursor (term 5 5 "\ESC[3;3H\ESC[4;2r") == Just (2, 2))
  let om = term 5 5 (five ++ "\ESC[2;4r\ESC[?6h\ESC[1;1HX")
  check "vt: origin mode CUP counts from the top margin" (rowsOf om !! 1 == "X")
  check "vt: origin mode clamps CUP to the region" (vtCursor (more "\ESC[9;1H" om) == Just (3, 0))
  check "vt: DSR 6 is origin-relative" (replies (snd (feed "\ESC[6n" om)) == ["\ESC[1;2R"])
  check "vt: origin mode set homes to the margin" (vtCursor (term 5 5 "\ESC[3;5r\ESC[?6h") == Just (2, 0))
  let sc = term 5 10 "\ESC[3;4H\ESC[1;31m\ESC7\ESC[H\ESC[0m\ESC8X"
  check "vt: DECSC / DECRC restore position and pen"
    (cellChar (cell sc 2 3) == 'X' && styleOf sc 2 3 == Style Red Default attrBold)
  check "vt: CSI s / CSI u" (cellChar (cell (term 5 10 "\ESC[2;2H\ESC[s\ESC[H\ESC[uY") 1 1) == 'Y')
  check "vt: CSI s / CSI u with params do nothing"
    (vtCursor (term 5 10 "\ESC[2;2H\ESC[1s\ESC[H\ESC[u") == Just (0, 0)
     && vtCursor (term 5 10 "\ESC[2;2H\ESC[s\ESC[H\ESC[1u") == Just (0, 0))
  check "vt: DECRC in origin mode clamps to the region"
    (vtCursor (term 8 5 "\ESC[?6h\ESC[7;1H\ESC7\ESC[1;3r\ESC8") == Just (2, 0))
  check "vt: DECRC with nothing saved homes" (vtCursor (term 5 10 "\ESC[3;3H\ESC8") == Just (0, 0))
  check "vt: DECSC keeps the charset" (take 1 (rowsOf (term 3 10 "\ESC(0\ESC7\ESC(B\ESC8q")) == ["─"])
  check "vt: IRM inserts" (take 1 (rowsOf (term 3 10 "abc\r\ESC[4hX")) == ["Xabc"])
  check "vt: IRM pushes cells off the end" (take 1 (rowsOf (term 3 5 "abcde\r\ESC[4hXY")) == ["XYabc"])

------------------------------------------------------------------------------
-- Character sets and the alternate screen

charsetAndAltTests :: (String -> Bool -> IO ()) -> IO ()
charsetAndAltTests check = do
  check "vt: DEC special graphics in G0" (take 1 (rowsOf (term 3 10 "\ESC(0lqqk\ESC(Bq")) == ["┌──┐q"])
  check "vt: G1 with SO / SI" (take 1 (rowsOf (term 3 10 "\ESC)0a\SOq\SIq")) == ["a─q"])
  let a0 = term 5 10 "prompt$ "
      a1 = more "\ESC[?1049h" a0
  check "vt: 1049 enters a blank alternate screen"
    (vtAltActive a1 && all null (rowsOf a1) && vmAltScreen (vtModes a1))
  let a2 = more "\ESC[Hvim stuff\ESC[?1049l" a1
  check "vt: 1049 set on the alternate screen saves into the alternate slot"
    (vtCursor (more "\ESC[2;3H\ESC[?1049h\ESC[H\ESC8" a1) == Just (1, 2)
     && vtCursor (more "\ESC[2;3H\ESC[?1049h\ESC[?1049l" a1) == Just (0, 8))
  check "vt: 1049 reset off the alternate screen still restores"
    (vtCursor (term 5 10 "\ESC[2;3H\ESC7\ESC[H\ESC[?1049l") == Just (1, 2))
  check "vt: 1049 set cancels a pending wrap"
    (take 1 (rowsOf (term 3 5 "abcde\ESC[?1049hX")) == ["    X"])
  check "vt: 1049 leaves with the primary screen and cursor restored"
    (not (vtAltActive a2) && take 1 (rowsOf a2) == ["prompt$"] && vtCursor a2 == Just (0, 8))
  let a3 = more "\ESC[?1049h" a2
  check "vt: 1049 clears the alternate screen on entry" (all null (rowsOf a3))
  let a4 = more (concat (replicate 20 "line\r\n")) a3
  check "vt: the alternate screen never feeds the scrollback" (vtScrollbackLen a4 == 0)
  check "vt: the view offset is ignored on the alternate screen"
    (vtViewCells a4 5 0 == vtViewCells a4 0 0)
  check "vt: the primary screen is readable while the alternate is up"
    (fmap fst (vtLineText a4 0) == Just "prompt$")
  let b1 = term 3 10 "\ESC[?47hx\ESC[?47l"
  check "vt: 47 keeps the alternate contents" (take 1 (rowsOf (more "\ESC[?47h" b1)) == ["x"] && take 1 (rowsOf b1) == [""])
  let b2 = term 3 10 "\ESC[?1047hx\ESC[?1047l\ESC[?1047h"
  check "vt: 1047 clears the alternate screen on leaving" (take 1 (rowsOf b2) == [""])
  check "vt: 1048 saves and restores the cursor" (vtCursor (term 5 10 "\ESC[3;3H\ESC[?1048h\ESC[H\ESC[?1048l") == Just (2, 2))

------------------------------------------------------------------------------
-- Modes

modeTests :: (String -> Bool -> IO ()) -> IO ()
modeTests check = do
  let md = vtModes . term 3 10
  check "vt: mouse tracking modes"
    (vmMouse (md "\ESC[?1000h") == MouseNormal && vmMouse (md "\ESC[?1002h") == MouseButtonEvt
     && vmMouse (md "\ESC[?1003h") == MouseAnyEvt && vmMouse (md "\ESC[?9h") == MouseX10
     && vmMouse (md "\ESC[?1003h\ESC[?1003l") == MouseOff && vmMouse (md "\ESC[?1000;1006h") == MouseNormal)
  check "vt: mouse encodings"
    (vmMouseEnc (md "\ESC[?1006h") == EncSgr && vmMouseEnc (md "\ESC[?1005h") == EncUtf8
     && vmMouseEnc (md "\ESC[?1015h") == EncUrxvt && vmMouseEnc (md "\ESC[?1016h") == EncDefault
     && vmMouseEnc (md "\ESC[?1006h\ESC[?1006l") == EncDefault)
  check "vt: focus, bracketed paste, DECCKM, keypad"
    (vmFocusEvents (md "\ESC[?1004h") && vmBracketedPaste (md "\ESC[?2004h") && vmAppCursor (md "\ESC[?1h")
     && not (vmAppCursor (md "\ESC[?1h\ESC[?1l")) && vmAppKeypad (md "\ESC=") && not (vmAppKeypad (md "\ESC=\ESC>")))
  check "vt: synchronized output" (vtSyncHeld (term 3 10 "\ESC[?2026h") && not (vtSyncHeld (term 3 10 "\ESC[?2026h\ESC[?2026l")))
  check "vt: DECTCEM hides the cursor" (vtCursor (term 3 10 "\ESC[?25l") == Nothing && vtCursor (term 3 10 "\ESC[?25l\ESC[?25h") == Just (0, 0))
  check "vt: DECSCUSR"
    (vtCursorShape (term 3 10 "\ESC[5 q") == (CursorBar, True) && vtCursorShape (term 3 10 "\ESC[2 q") == (CursorBlock, False)
     && vtCursorShape (term 3 10 "\ESC[4 q") == (CursorUnderline, False) && vtCursorShape (term 3 10 "\ESC[0 q") == (CursorBlock, True))
  let kf = vmKittyFlags . md
  check "vt: kitty keyboard push / pop"
    (kf "\ESC[>1u" == 1 && kf "\ESC[>1u\ESC[>5u" == 5 && kf "\ESC[>1u\ESC[>5u\ESC[<u" == 1
     && kf "\ESC[>1u\ESC[>5u\ESC[<2u" == 0 && kf "\ESC[<5u" == 0)
  check "vt: kitty keyboard set modes"
    (kf "\ESC[=5;1u" == 5 && kf "\ESC[=5u\ESC[=8;2u" == 13 && kf "\ESC[=13u\ESC[=1;3u" == 12)
  check "vt: kitty keyboard query" (replies (evs 3 10 "\ESC[>5u\ESC[?u") == ["\ESC[?5u"])
  -- flag 2 (event types) is never honoured: only presses reach the child
  check "vt: kitty keyboard flag 2 is masked"
    (kf "\ESC[>31u" == 29 && kf "\ESC[>3u" == 1 && kf "\ESC[=2u" == 0 && kf "\ESC[=1u\ESC[=7;2u" == 5
     && replies (evs 3 10 "\ESC[>31u\ESC[?u") == ["\ESC[?29u"])
  check "vt: kitty keyboard stacks are per screen"
    (kf "\ESC[>1u\ESC[?1049h" == 0 && kf "\ESC[>1u\ESC[?1049h\ESC[>4u" == 4
     && kf "\ESC[>1u\ESC[?1049h\ESC[>4u\ESC[?1049l" == 1)
  let r = term 3 10 "abc\ESC[?25l\ESC[4h\ESC[?1h\ESC[!p"
  check "vt: DECSTR resets modes and keeps the screen"
    (vtCursor r == Just (0, 3) && not (vmAppCursor (vtModes r)) && take 1 (rowsOf (more "\rX" r)) == ["Xbc"])
  let ris = term 3 10 "\ESC]2;t\a\ESC[?1049habc\ESC[?1000h\ESC[1mx\ESCc"
  check "vt: RIS resets everything but the title"
    (not (vtAltActive ris) && all null (rowsOf ris) && vtModes ris == defaultVtModes && vtCursor ris == Just (0, 0)
     && vtTitle ris == "t" && attrOf (more "y" ris) 0 0 == 0)

------------------------------------------------------------------------------
-- SGR

sgrTests :: (String -> Bool -> IO ()) -> IO ()
sgrTests check = do
  let st s = styleOf (term 3 10 (s ++ "X")) 0 0
  check "vt: SGR attributes"
    (styleAttr (st "\ESC[1;2;3;4;7;9m") == attrBold + attrDim + attrItalic + attrUnderline + attrReverse + attrStrike)
  check "vt: SGR named colours"
    (st "\ESC[31;42m" == Style Red Green 0 && st "\ESC[91;102m" == Style BrightRed BrightGreen 0
     && st "\ESC[37;40m" == Style White Black 0 && st "\ESC[97;107m" == Style BrightWhite BrightWhite 0)
  check "vt: SGR 256 and true colour, semicolon form"
    (st "\ESC[38;5;196;48;2;1;2;3m" == Style (Color256 196) (ColorRGB 1 2 3) 0)
  check "vt: SGR colon forms"
    (st "\ESC[38:2:10:20:30;48:2::40:50:60m" == Style (ColorRGB 10 20 30) (ColorRGB 40 50 60) 0
     && st "\ESC[38:5:100m" == Style (Color256 100) Default 0
     && st "\ESC[48:2:0:7:8:9m" == Style Default (ColorRGB 7 8 9) 0)
  check "vt: curly underline and underline colour"
    (st "\ESC[4:3;58:2::9:8:7m" == StyleU Default Default attrUndercurl (ColorRGB 9 8 7)
     && st "\ESC[58;5;4m" == StyleU Default Default 0 (Color256 4)
     && styleAttr (st "\ESC[4:3m\ESC[4m") == attrUnderline && styleAttr (st "\ESC[4:3m\ESC[4:0m") == 0
     && styleAttr (st "\ESC[4:4m") == attrUnderline && styleAttr (st "\ESC[21m") == attrUnderline)
  check "vt: SGR resets"
    (st "\ESC[1;2;3;4;7;8;9m\ESC[22;23;24;27;28;29m" == defaultStyle
     && st "\ESC[31;41;58:5:3m\ESC[39;49;59m" == defaultStyle
     && st "\ESC[1;31m\ESC[m" == defaultStyle && st "\ESC[1;0;3m" == Style Default Default attrItalic)
  check "vt: a malformed extended colour is dropped" (st "\ESC[38;5m" == defaultStyle && st "\ESC[1;38;9m" == Style Default Default attrBold)
  let inv = term 3 10 "\ESC[8mab\ESC[28mc"
  check "vt: invisible text draws as blank"
    (map cellChar (take 3 (vtViewCells inv 0 0)) == "  c" && take 1 (rowsOf inv) == ["  c"])
  check "vt: SGR is ignored with intermediates or a private marker"
    (st "\ESC[>1m" == defaultStyle && st "\ESC[?1m" == defaultStyle)

------------------------------------------------------------------------------
-- Replies

replyTests :: (String -> Bool -> IO ()) -> IO ()
replyTests check = do
  let rp = replies . evs 5 10
  check "vt: DA1" (rp "\ESC[c" == ["\ESC[?62;22c"] && rp "\ESC[0c" == ["\ESC[?62;22c"] && rp "\ESCZ" == ["\ESC[?62;22c"])
  check "vt: DA2" (rp "\ESC[>c" == ["\ESC[>1;10;0c"])
  check "vt: DA3 and unknown requests get no reply" (rp "\ESC[=c" == [] && rp "\ESC[?15n" == [] && rp "\ESC[1c" == [])
  check "vt: DSR 5" (rp "\ESC[5n" == ["\ESC[0n"])
  check "vt: DSR 6 (CPR)" (rp "\ESC[3;4H\ESC[6n" == ["\ESC[3;4R"])
  check "vt: DECXCPR" (rp "\ESC[3;4H\ESC[?6n" == ["\ESC[?3;4R"])
  check "vt: CPR in the pending-wrap state" (rp "abcdefghij\ESC[6n" == ["\ESC[1;10R"])
  check "vt: DECRQM private"
    (rp "\ESC[?2004$p" == ["\ESC[?2004;2$y"] && rp "\ESC[?2004h\ESC[?2004$p" == ["\ESC[?2004;1$y"]
     && rp "\ESC[?1049h\ESC[?1049$p" == ["\ESC[?1049;1$y"] && rp "\ESC[?9999$p" == ["\ESC[?9999;0$y"]
     && rp "\ESC[?7$p" == ["\ESC[?7;1$y"] && rp "\ESC[?2026$p" == ["\ESC[?2026;2$y"])
  check "vt: DECRQM ANSI" (rp "\ESC[4h\ESC[4$p" == ["\ESC[4;1$y"] && rp "\ESC[20$p" == ["\ESC[20;2$y"] && rp "\ESC[3$p" == ["\ESC[3;0$y"])
  check "vt: XTVERSION" (rp "\ESC[>q" == ["\ESCP>|cmedit(0046)\ESC\\"] && rp "\ESC[>0q" == ["\ESCP>|cmedit(0046)\ESC\\"])
  check "vt: OSC 10 / 11 / 12 queries"
    (rp "\ESC]11;?\a" == ["\ESC]11;rgb:0000/0000/0000\a"]
     && rp "\ESC]10;?\ESC\\" == ["\ESC]10;rgb:ffff/ffff/ffff\ESC\\"]
     && rp "\ESC]12;?\a" == ["\ESC]12;rgb:ffff/ffff/ffff\a"]
     && rp "\ESC]10;?;?\a" == ["\ESC]10;rgb:ffff/ffff/ffff\a", "\ESC]11;rgb:0000/0000/0000\a"]
     && rp "\ESC]11;#123456\a" == [])
  let pal = vtSetColors (0x12, 0x34, 0x56) (0xab, 0xcd, 0xef) (newVtScreen 10 5 10)
  check "vt: vtSetColors feeds the OSC 10 / 11 answers"
    (replies (snd (feed "\ESC]10;?\a\ESC]11;?\a" pal)) == ["\ESC]10;rgb:1212/3434/5656\a", "\ESC]11;rgb:abab/cdcd/efef\a"])
  check "vt: XTWINOPS 18 and nothing for 14 / 16" (rp "\ESC[18t" == ["\ESC[8;5;10t"] && rp "\ESC[14t\ESC[16t" == [])
  check "vt: replies come in stream order" (rp "\ESC[5n\ESC[c" == ["\ESC[0n", "\ESC[?62;22c"])

------------------------------------------------------------------------------
-- Events: bell, title, cwd, marks, notifications, clipboard, links

eventTests :: (String -> Bool -> IO ()) -> IO ()
eventTests check = do
  check "vt: BEL (consecutive bells coalesce)" (evs 3 10 "\a" == [VtBell] && evs 3 10 "\a\a\a" == [VtBell])
  check "vt: OSC 0 / 2 titles"
    (evs 3 10 "\ESC]0;hello\a" == [VtTitle "hello"] && vtTitle (term 3 10 "\ESC]2;wor ld\ESC\\") == "wor ld")
  check "vt: OSC 1 (icon name) is dropped" (evs 3 10 "\ESC]1;icon\a" == [])
  check "vt: titles are capped at 4 KiB" (T.length (vtTitle (term 3 10 ("\ESC]2;" ++ replicate 10000 'x' ++ "\a"))) == 4096)
  check "vt: titles lose control characters" (vtTitle (term 3 10 "\ESC]2;a\tb\x85\&c\a") == "abc")
  check "vt: title stack (XTWINOPS 22 / 23)"
    (vtTitle (term 3 10 "\ESC]2;one\a\ESC[22;0t\ESC]2;two\a\ESC[23;0t") == "one"
     && vtTitle (term 3 10 "\ESC]2;one\a\ESC[22;2t\ESC]2;two\a\ESC[23;1t") == "two"
     && evs 3 10 "\ESC[23;0t" == [])
  check "vt: OSC 7 cwd, percent-decoded"
    (evs 3 10 "\ESC]7;file://host/home/u/My%20Dir\a" == [VtCwd "host" "/home/u/My Dir"]
     && evs 3 10 "\ESC]7;file://host/caf%C3%A9\a" == [VtCwd "host" "/caf\xe9"]
     && evs 3 10 "\ESC]7;http://x/y\a" == [])
  let mk s = evs 5 20 ("abc\r\n" ++ s)
  check "vt: OSC 133 marks at the cursor's absolute line"
    (mk "\ESC]133;A\a" == [VtMark 1 MarkPrompt] && mk "\ESC]133;B\a" == [VtMark 1 (MarkInput 0)]
     && mk "\ESC]133;C\a" == [VtMark 1 (MarkExec Nothing False)] && mk "\ESC]133;D;2\a" == [VtMark 1 (MarkDone (Just 2))]
     && mk "\ESC]133;D\a" == [VtMark 1 (MarkDone Nothing)] && mk "\ESC]133;A;k=i\ESC\\" == [VtMark 1 MarkPrompt])
  check "vt: OSC 633 E gives the next C its command line"
    (mk "\ESC]633;E;ls\\x3b echo \\\\x;nonce\a\ESC]633;C\a\ESC]133;C\a"
       == [VtMark 1 (MarkExec (Just "ls; echo \\x") False), VtMark 1 (MarkExec Nothing False)]
     && mk "\ESC]633;A\a\ESC]633;B\a\ESC]633;D;0\a" == [VtMark 1 MarkPrompt, VtMark 1 (MarkInput 0), VtMark 1 (MarkDone (Just 0))])
  -- the shell integration's nonce: only a 633;E that carries it is
  -- authenticated, and the nonce itself is never part of the line
  let withNonce str = snd (feed (utf8 ("abc\r\n" ++ str)) (vtSetNonce "s3cr3t" (newVtScreen 100 5 20)))
  check "vt: a 633;E with the terminal's nonce is authenticated, the nonce stripped"
    (withNonce "\ESC]633;E;make test;s3cr3t\a\ESC]133;C\a" == [VtMark 1 (MarkExec (Just "make test") True)])
  check "vt: a 633;E without the nonce, or with another, is not"
    (withNonce "\ESC]633;E;make test\a\ESC]133;C\a" == [VtMark 1 (MarkExec (Just "make test") False)]
     && withNonce "\ESC]633;E;make test;guess\a\ESC]133;C\a" == [VtMark 1 (MarkExec (Just "make test") False)]
     && withNonce "\ESC]633;E;make test;s3cr3t;x\a\ESC]133;C\a" == [VtMark 1 (MarkExec (Just "make test") True)]
     && withNonce "\ESC]633;E;make test\\x3bs3cr3t\a\ESC]133;C\a" == [VtMark 1 (MarkExec (Just "make test;s3cr3t") False)])
  check "vt: no nonce set authenticates nothing, not even an empty one"
    (mk "\ESC]633;E;ls;\a\ESC]133;C\a" == [VtMark 1 (MarkExec (Just "ls") False)])
  check "vt: a reset (RIS) keeps the nonce"
    (withNonce "\ESCc\ESC]633;E;ls;s3cr3t\a\ESC]133;C\a" == [VtMark 0 (MarkExec (Just "ls") True)])
  check "vt: 133;B gives the column typing starts at"
    (evs 5 20 "$ \ESC]133;B\a" == [VtMark 0 (MarkInput 2)])
  check "vt: OSC 9 and OSC 777 notifications"
    (evs 3 10 "\ESC]9;Build done\a" == [VtNotify "" "Build done"] && evs 3 10 "\ESC]9;4;1;50\a" == []
     && evs 3 10 "\ESC]777;notify;T;B;c\a" == [VtNotify "T" "B;c"])
  check "vt: OSC 52 clipboard write"
    (evs 3 10 "\ESC]52;c;aGVsbG8=\a" == [VtClipboard "hello"] && evs 3 10 "\ESC]52;;w6k=\a" == [VtClipboard "\xe9"]
     && evs 3 10 "\ESC]52;c;?\a" == [] && evs 3 10 "\ESC]52;c;@@@\a" == [])
  let big = replicate 70000 'A'
  check "vt: OSC 52 may be long, other OSC strings are capped"
    (length (evs 3 10 ("\ESC]52;c;" ++ big ++ "\a")) == 1 && evs 3 10 ("\ESC]2;" ++ big ++ "\a") == []
     && take 1 (rowsOf (term 3 10 ("\ESC]2;" ++ big ++ "\ax"))) == ["x"])
  let ln = term 3 10 "\ESC]8;;https://x.org\aab\ESC]8;;\acd"
  check "vt: OSC 8 links go on the cells"
    (map cellLink (take 4 (vtViewCells ln 0 0)) == [Just "https://x.org", Just "https://x.org", Nothing, Nothing])
  check "vt: OSC 8 refuses other schemes"
    (cellLink (cell (term 3 10 "\ESC]8;;javascript:alert(1)\aab") 0 0) == Nothing)
  check "vt: OSC 8 on a wide glyph covers both cells"
    (map cellLink (take 2 (vtViewCells (term 3 10 "\ESC]8;id=1;file:///tmp\a中") 0 0)) == replicate 2 (Just "file:///tmp"))
  check "vt: OSC 8 caps the URI" (cellLink (cell (term 3 10 ("\ESC]8;;http://" ++ replicate 3000 'a' ++ "\ax")) 0 0) == Nothing)
  check "vt: unknown OSC is dropped" (evs 3 10 "\ESC]1337;foo\a\ESC]4;1;?\a" == [] && take 1 (rowsOf (term 3 10 "\ESC]1337;foo\ax")) == ["x"])
  check "vt: DCS / APC / PM / SOS are swallowed"
    (take 1 (rowsOf (term 3 10 "a\ESCP1$r0m\ESC\\b\ESC_Gi=31;OK\ESC\\c\ESC^pm\ESC\\d\ESCXsos\ESC\\e")) == ["abcde"]
     && evs 3 10 "\ESCP+q544e\ESC\\" == [])

------------------------------------------------------------------------------
-- Scrollback and absolute line numbers

scrollbackTests :: (String -> Bool -> IO ()) -> IO ()
scrollbackTests check = do
  let lines20 = concat [ (if i > 0 then "\r\n" else "") ++ "L" ++ show i | i <- [0 .. 19 :: Int] ]
      s = fst (feed (utf8 lines20) (newVtScreen 5 3 10))
  check "vt: scrollback is capped" (vtScrollbackLen s == 5 && vtFirstAbs s == 12 && vtLineCount s == 8)
  check "vt: absolute line numbers survive trimming"
    (vtLineText s 12 == Just ("L12", False) && vtLineText s 17 == Just ("L17", False)
     && vtLineText s 19 == Just ("L19", False) && vtLineText s 11 == Nothing && vtLineText s 20 == Nothing)
  check "vt: the view scrolls back" (viewText s 2 0 == "L15" && viewText s 2 2 == "L17" && viewText s 99 0 == "L12")
  let s3 = more "\ESC[3J" s
  check "vt: ED 3 clears the scrollback only"
    (vtScrollbackLen s3 == 0 && vtFirstAbs s3 == 17 && vtLineText s3 17 == Just ("L17", False) && take 1 (rowsOf s3) == ["L17"])
  let c0 = fst (feed (utf8 lines20) (newVtScreen 0 3 10))
  check "vt: scrollback cap 0 keeps numbering" (vtScrollbackLen c0 == 0 && vtFirstAbs c0 == 17 && vtLineText c0 18 == Just ("L18", False))
  let w = term 2 5 "abcdefgh\r\n1\r\n2"
  check "vt: soft wraps are kept in the scrollback"
    (vtLineText w 0 == Just ("abcde", True) && vtLineText w 1 == Just ("fgh", False))
  let col = term 2 10 "\ESC[31mred\ESC[0m \ESC[4:3;58:5:2mx\ESC[m\r\n1\r\n2\r\n3"
  check "vt: scrollback keeps styles"
    (styleOf' col 0 == Style Red Default 0 && styleOf' col 4 == StyleU Default Default attrUndercurl (Color256 2)
     && styleOf' col 3 == defaultStyle)
  let lk = term 2 10 "\ESC]8;;http://a\aab\ESC]8;;\ae\x301\r\n1\r\n2"
  check "vt: scrollback keeps links and combining marks"
    (cellLink (head (vtViewCells lk 1 0)) == Just "http://a" && cellLink (vtViewCells lk 1 0 !! 1) == Just "http://a"
     && cellLink (vtViewCells lk 1 0 !! 2) == Nothing && cellComb (vtViewCells lk 1 0 !! 2) == "\x301")
  let lk2 = term 2 10 "\ESC]8;;http://a\aa\ESC]8;;http://b\ab\x301\ESC]8;;\a\r\n1\r\n2"
  check "vt: scrollback keeps adjacent links apart"
    (map cellLink (take 3 (vtViewCells lk2 1 0)) == [Just "http://a", Just "http://b", Nothing]
     && cellComb (vtViewCells lk2 1 0 !! 1) == "\x301")
  check "vt: text range joins soft wraps" (vtTextRange (term 3 5 "abcdefgh") (0, 0) (1, 3) == "abcdefgh")
  check "vt: text range breaks hard lines" (vtTextRange (term 3 5 "ab\r\ncd") (0, 0) (1, 2) == "ab\ncd")
  check "vt: text range within a line" (vtTextRange (term 3 5 "abcde") (0, 1) (0, 3) == "bc")
  check "vt: text range reversed" (vtTextRange (term 3 5 "abcde") (0, 3) (0, 1) == "bc")
  check "vt: text range across scrollback and screen" (vtTextRange s (15, 1) (18, 2) == "15\nL16\nL17\nL1")
  check "vt: all text" (vtAllText (term 4 5 "abcdefg\r\nx\r\n") == "abcdefg\nx"
                        && vtAllText s == T.intercalate "\n" [ T.pack ("L" ++ show i) | i <- [12 .. 19 :: Int] ])
  let marks = fst (feed (utf8 (lines20 ++ "\r\n\ESC]133;A\a")) (newVtScreen 100 3 10))
  check "vt: a mark's line is the absolute line" (snd (feed "\ESC]133;A\a" marks) == [VtMark 20 MarkPrompt])
  where
    styleOf' sc c = cellStyle (vtViewCells sc 3 0 !! c)

------------------------------------------------------------------------------
-- Resize

resizeTests :: (String -> Bool -> IO ()) -> IO ()
resizeTests check = do
  let s = term 5 10 "1\r\n2\r\n3\r\n4\r\n5"
      sh = resizeVt 3 10 s
  check "vt: shrinking pushes lines off the top to keep the cursor"
    (rowsOf sh == ["3", "4", "5"] && vtCursor sh == Just (2, 1) && vtScrollbackLen sh == 2 && vtFirstAbs sh == 0)
  let gr = resizeVt 5 10 sh
  check "vt: growing brings them back" (rowsOf gr == ["1", "2", "3", "4", "5"] && vtCursor gr == Just (4, 1) && vtScrollbackLen gr == 0)
  let top = resizeVt 2 10 (term 3 10 "a\r\nb\r\nc\ESC[H")
  check "vt: shrinking drops rows below the cursor" (rowsOf top == ["a", "b"] && vtScrollbackLen top == 0)
  let nar = resizeVt 3 5 (term 3 10 "abcdefghij")
  check "vt: narrowing truncates rows and clamps the cursor"
    (take 1 (rowsOf nar) == ["abcde"] && vtCursor nar == Just (0, 4) && map length (map (vtViewCells nar 0) [0 .. 2]) == [5, 5, 5])
  check "vt: widening pads rows" (take 1 (rowsOf (resizeVt 3 12 nar)) == ["abcde"] && length (vtViewCells (resizeVt 3 12 nar) 0 0) == 12)
  check "vt: a wide glyph cut by narrowing is blanked"
    (map cellChar (vtViewCells (resizeVt 3 5 (term 3 10 "abcd中")) 0 0) == "abcd ")
  check "vt: tab stops reset on resize" (vtCursor (more "\r\t" (resizeVt 3 21 (term 3 20 "\ESC[3g"))) == Just (0, 8))
  check "vt: margins reset on resize" (rowsOf (more "\ESC[3;1H\n" (resizeVt 3 11 (term 3 10 "a\r\nb\r\nc\ESC[1;2r"))) == ["b", "c", ""])
  check "vt: sizes are clamped" (vtSize (resizeVt 0 5000 (newVtScreen 1 3 3)) == (1, 1000) && vtSize (newVtScreen 1 (-4) 2000) == (1, 1000))
  let alt = resizeVt 2 6 (term 5 10 "p1\r\np2\r\np3\ESC[?1049h\ESC[5;9Hx")
  check "vt: resizing on the alternate screen"
    (vtAltActive alt && vtCursor alt == Just (1, 5) && vtSize alt == (2, 6))
  let back = more "\ESC[?1049l" alt
  check "vt: the primary screen resized under the alternate one"
    (not (vtAltActive back) && rowsOf back == ["p2", "p3"] && vtCursor back == Just (1, 2))
  check "vt: scrollback rows wider than the screen are cut in the view"
    (length (vtViewCells (resizeVt 2 3 (term 2 10 "abcdefghij\r\n\r\n")) 5 0) == 3
     && vtLineText (resizeVt 2 3 (term 2 10 "abcdefghij\r\n\r\n")) 0 == Just ("abcdefghij", False))

------------------------------------------------------------------------------
-- Chunking invariant

-- Every observable thing, for comparing two runs.
snapshot :: VtScreen -> (([[Cell]], Maybe (Int, Int), VtModes, T.Text), (Bool, T.Text, Int, Int, (CursorShape, Bool), Bool))
snapshot s =
  ( ([ vtViewCells s 0 r | r <- [0 .. fst (vtSize s) - 1] ], vtCursor s, vtModes s, vtTitle s)
  , (vtAltActive s, vtAllText s, vtFirstAbs s, vtScrollbackLen s, vtCursorShape s, vtSyncHeld s) )

normEvents :: [VtEvent] -> [VtEvent]
normEvents (VtBell : VtBell : rest) = normEvents (VtBell : rest)
normEvents (x : rest) = x : normEvents rest
normEvents [] = []

-- A stream that exercises most of the parser and screen.
corpus :: BS.ByteString
corpus = utf8 $ concat
  [ "\ESC]0;title \x4e2d\a", "plain text ", "\ESC[1;31mred\ESC[0m ", "\ESC[38;2;1;2;3mrgb\ESC[m\r\n"
  , "中文 e\x301 \x1f600 tabs\tx\ty\r\n", "\ESC[2;5r\ESC[3;1H", "\ESC[2L\ESC[1M\ESCM\ESCD"
  , "\ESC]8;;https://example.org\alink\ESC]8;;\a ", "\ESC(0lqk\ESC(B", "\ESC[?1049h\ESC[Halt\ESC[?1049l"
  , "\ESC]133;A\a$ \ESC]133;B\als\ESC]133;C\a\r\nout\r\n\ESC]133;D;0\a", "\ESC[4h ins \ESC[4l"
  , "\ESC[r", concat (replicate 12 "scroll line\r\n"), "\ESC[5n\ESC[6n\ESC[c\ESC[>q", "\ESC]11;?\ESC\\"
  , "\ESC]52;c;aGk=\a", "\ESCP1$rm\ESC\\", "\ESC[?2026h\ESC[?2026l", "\ESC[>1u\ESC[?u\ESC[<u", "end\a\a" ]

chunkTests :: (String -> Bool -> IO ()) -> IO ()
chunkTests check = do
  let s0 = newVtScreen 4 6 20
      (whole, wholeEv) = feed corpus s0
      n = BS.length corpus
      splitAtEvery = and [ let (a, b) = BS.splitAt k corpus
                               (s', e') = feedChunks [a, b] s0
                           in snapshot s' == snapshot whole && normEvents e' == normEvents wholeEv
                         | k <- [1 .. n - 1] ]
  check "vt: feeding in two chunks at every split point gives the same screen" splitAtEvery
  let bytewise = feedChunks [ BS.singleton b | b <- BS.unpack corpus ] s0
  check "vt: feeding byte by byte gives the same screen"
    (snapshot (fst bytewise) == snapshot whole && normEvents (snd bytewise) == normEvents wholeEv)
  check "vt: the corpus produced replies and marks"
    (length (replies wholeEv) == 6 && length [ () | VtMark _ _ <- wholeEv ] == 4)

------------------------------------------------------------------------------
-- Fuzz

-- splitmix64
next64 :: Word64 -> (Word64, Word64)
next64 s =
  let s' = s + 0x9e3779b97f4a7c15
      z1 = (s' `xor` (s' `shiftR` 30)) * 0xbf58476d1ce4e5b9
      z2 = (z1 `xor` (z1 `shiftR` 27)) * 0x94d049bb133111eb
  in (z2 `xor` (z2 `shiftR` 31), s')

randR :: Int -> Word64 -> (Int, Word64)
randR n s = let (v, s') = next64 s in (fromIntegral (v `mod` fromIntegral (max 1 n)), s')

tokens :: [BS.ByteString]
tokens = map utf8
  [ "\ESC[", "\ESC]", "\ESC", ";", ":", "?", ">", "<", "=", "$", " ", "!", "0", "1", "2", "3", "5", "6", "9", "12", "65535"
  , "99999999", "A", "B", "C", "D", "H", "J", "K", "L", "M", "P", "S", "T", "X", "Z", "@", "`", "a", "b", "c", "d", "f"
  , "g", "h", "l", "m", "n", "p", "q", "r", "s", "t", "u", "y", "\a", "\r", "\n", "\b", "\t", "\SO", "\SI", "\ESC\\"
  , "\x9b", "中", "\x301", "\x1f600", "e", "xyz", "\ESC[?1049h", "\ESC[?1049l", "\ESC[?47h", "\ESC(0", "\ESC(B"
  , "\ESC#8", "\ESC]8;;http://a\a", "\ESC]8;;\a", "\ESCP", "\ESC_", "\ESC[4h", "\ESC[?6h", "\ESC[?6l", "\ESC[2;4r"
  , "\ESC[?7l", "\ESC[?7h", "\ESC7", "\ESC8", "\ESCM", "\ESCD", "\ESCE", "\ESCH", "\ESCc", "\ESC[3J", "\ESC[20h"
  , "\ESC]133;A\a", "\ESC]0;t\a", "\ESC]52;c;YQ==\a", "\CAN", "\SUB", "\DEL", "\ESC[38:2::1:2:3m", "\ESC[58;5;3m"
  , "\ESC[>1u", "\ESC[<u", "\ESC[=3;2u", "\ESC[5 q", "\ESC[!p", "\ESC[3b", "\ESC[2@", "\ESC[2P" ] ++
  [ BS.pack [b] | b <- [0x80, 0xbf, 0xc2, 0xe2, 0xed, 0xf0, 0xf4, 0xff, 0x00, 0x1b] ]

randomStream :: Int -> Word64 -> (BS.ByteString, Word64)
randomStream n s0 = go n s0 []
  where
    go 0 s acc = (BS.concat (reverse acc), s)
    go k s acc =
      let (pick, s1) = randR 10 s
          (tok, s2) = if pick < 8 then let (i, s') = randR (length tokens) s1 in (tokens !! i, s')
                      else let (b, s') = randR 256 s1 in (BS.singleton (fromIntegral b :: Word8), s')
      in go (k - 1) s2 (tok : acc)

randomChunks :: BS.ByteString -> Word64 -> ([BS.ByteString], Word64)
randomChunks b s
  | BS.null b = ([], s)
  | otherwise = let (k, s1) = randR (min 40 (BS.length b) + 1) s
                    k' = max 1 k
                    (rest, s2) = randomChunks (BS.drop k' b) s1
                in (BS.take k' b : rest, s2)

-- No exception, cursor in bounds, every row exactly cols cells.
wellFormed :: VtScreen -> Bool
wellFormed s =
  let (rows, cols) = vtSize s
      rowsOk = all (\r -> length (vtViewCells s 0 r) == cols && length (vtViewCells s 3 r) == cols) [0 .. rows - 1]
      curOk = case vtCursor s of
        Just (r, c) -> r >= 0 && r < rows && c >= 0 && c < cols
        Nothing -> True
      linesOk = all (\l -> maybe True ((>= 0) . T.length . fst) (vtLineText s l))
                    [vtFirstAbs s - 1 .. vtFirstAbs s + vtLineCount s]
  in rowsOk && curOk && linesOk && T.length (vtAllText s) >= 0 && vtScrollbackLen s <= 8

fuzzTests :: (String -> Bool -> IO ()) -> IO ()
fuzzTests check = do
  let cases = 2500 :: Int
      one (!okAll, !okSame, !s) i =
        let (rows, s1) = randR 8 s
            (cols, s2) = randR 16 s1
            (len, s3) = randR 120 s2
            (stream, s4) = randomStream (len + 1) s3
            (chunks, s5) = randomChunks stream s4
            v0 = newVtScreen 8 (rows + 1) (cols + 1)
            (whole, ew) = feed stream v0
            (parts, ep) = feedChunks chunks v0
            (rsz, s6) = randR 4 s5
            resized = if rsz == 0 then let (r', s7) = randR 9 s6; (c', _) = randR 17 s7
                                       in wellFormed (resizeVt (r' + 1) (c' + 1) whole) else True
            same = snapshot whole == snapshot parts && normEvents ew == normEvents ep
        in (okAll && wellFormed whole && resized, okSame && same, if i < 0 then s else s6)
  r <- try (evaluate (foldl' one (True, True, 42) [1 .. cases])) :: IO (Either SomeException (Bool, Bool, Word64))
  case r of
    Left ex -> check ("vt: fuzz raised " ++ take 200 (show ex)) False
    Right (okAll, okSame, _) -> do
      check "vt: fuzz: well-formed screens, cursor in bounds, across resizes" okAll
      check "vt: fuzz: any chunking gives the same screen and events" okSame
  -- A long stream through one screen, resizing between chunks.
  let long k s v
        | k == (0 :: Int) = Right v
        | otherwise =
            let (stream, s1) = randomStream 60 s
                (v', _) = feed stream v
                (rr, s2) = randR 6 s1
                (r', s3) = randR 12 s2
                (c', s4) = randR 30 s3
                v'' = if rr == 0 then resizeVt (r' + 1) (c' + 1) v' else v'
            in if wellFormed v'' then long (k - 1) s4 v'' else Left k
  r2 <- try (evaluate (either Just (const Nothing) (long 1500 7 (newVtScreen 8 6 20)))) :: IO (Either SomeException (Maybe Int))
  check "vt: fuzz: one long-lived screen with resizes stays well-formed" (either (const False) (== Nothing) r2)

------------------------------------------------------------------------------
-- Recorded programs (captured with a pty at 24 x 80, TERM=xterm-256color)

loadCapture :: FilePath -> IO (Maybe BS.ByteString)
loadCapture name = do
  let p = "test/data/vt/" ++ name
  ok <- doesFileExist p
  if ok then Just <$> BS.readFile p else return Nothing

-- The screen just before a marker in the capture (the program's last
-- frame before it reacted to the quit key), and after the whole capture.
screensAround :: BS.ByteString -> BS.ByteString -> (VtScreen, VtScreen)
screensAround marker cap =
  let (pre, _) = BS.breakSubstring marker cap
      v0 = newVtScreen 1000 24 80
      chunks b = if BS.null b then [] else BS.take 4096 b : chunks (BS.drop 4096 b)
  in (fst (feedChunks (chunks pre) v0), fst (feedChunks (chunks cap) v0))

recordedTests :: (String -> Bool -> IO ()) -> IO ()
recordedTests check = do
  let withCap name k = loadCapture name >>= \case
        Nothing -> check ("vt: capture " ++ name ++ " is present") False
        Just b -> k b
      sampleLine i = "line " ++ show (i :: Int) ++ " of the sample file"
  withCap "ls.bin" $ \cap -> do
    let s = fst (feed cap (newVtScreen 100 24 80))
        row0 = head (rowsOf s)
    check "vt: ls --color: names listed" (words row0 == ["adir", "link", "plain.txt", "run.sh"])
    check "vt: ls --color: colours"
      (styleOf s 0 0 == Style Blue Default attrBold && styleFg (styleOf s 0 6) == Cyan
       && styleOf s 0 12 == defaultStyle && styleFg (styleOf s 0 23) == Green && vtCursor s == Just (1, 0))
  withCap "vim.bin" $ \cap -> do
    let (inVim, after) = screensAround "\ESC[24;1H\ESC[K\ESC[24;1H:q" cap
        rs = rowsOf inVim
    check "vt: vim: the file's lines fill the window"
      (take 23 rs == [ sampleLine i | i <- [1 .. 23] ] && vtAltActive inVim)
    check "vt: vim: the message line names the file" ("\"sample.txt\" 40 lines" `isPrefixOf'` last rs)
    check "vt: vim: modes while running"
      (vmAppCursor (vtModes inVim) && vmAppKeypad (vtModes inVim) && vmBracketedPaste (vtModes inVim) && vtCursor inVim == Nothing)
    check "vt: vim: quitting restores the primary screen and modes"
      (not (vtAltActive after) && all null (rowsOf after) && not (vmAppCursor (vtModes after))
       && not (vmBracketedPaste (vtModes after)) && vtCursor after == Just (0, 0) && vtScrollbackLen after == 0)
  withCap "less.bin" $ \cap -> do
    let (inLess, after) = screensAround "\r\ESC[K\ESC[?1l" cap
        rs = rowsOf inLess
    check "vt: less: scrolled down three and back up one (RI)" (take 23 rs == [ sampleLine i | i <- [3 .. 25] ])
    check "vt: less: the prompt is on the last row" (last rs == ":" && vtCursor inLess == Just (23, 1))
    check "vt: less: quitting restores the primary screen" (not (vtAltActive after) && all null (rowsOf after))
  withCap "top.bin" $ \cap -> do
    let (inTop, after) = screensAround "\ESC[?1l\ESC>" cap
        rs = rowsOf inTop
        hdr = [ r | (r, row) <- zip [0 ..] rs, "PID USER" `isInfixOf` row ]
    check "vt: top: summary and process table"
      (take 6 (head rs) == "top - " && "Tasks:" `isPrefixOf'` (rs !! 1) && any ("sleep" `isInfixOf`) rs)
    check "vt: top: the table header is in reverse video"
      (case hdr of (r : _) -> attrOf inTop r 4 .&. attrReverse /= 0; [] -> False)
    check "vt: top: bold numbers in the summary" (attrOf inTop 1 9 .&. attrBold /= 0)
    check "vt: top: quitting shows the cursor on the last row" (vtCursor after == Just (23, 0))
  withCap "bash.bin" $ \cap -> do
    let s = fst (feed cap (newVtScreen 100 24 80))
        rs = rowsOf s
    check "vt: bash: a character inserted mid-line by readline"
      (take 5 rs == ["$ echo hXello", "hXello", "$ exit", "exit", ""])
    check "vt: bash: bracketed paste toggled around the command" (not (vmBracketedPaste (vtModes s)))
  where
    isPrefixOf' p xs = take (length p) xs == p

------------------------------------------------------------------------------
-- Memory

memoryTests :: (String -> Bool -> IO ()) -> IO ()
memoryTests check = do
  on <- getRTSStatsEnabled
  if not on then check "vt: scrollback memory (no RTS stats; skipped)" True else do
    let names = ["src", "README.md", "Makefile", "build.log", "notes-2026.txt", "a.out", "vendor", "test_data.csv"]
        lineFor i = let k = i `mod` 7
                        ws = [ if (i + j) `mod` 3 == 0 then "\ESC[01;34m" ++ n ++ "\ESC[0m" else n
                             | (j, n) <- zip [0 ..] (take (4 + k) (drop (i `mod` 3) (cycle names))) ]
                    in unwords ws ++ " " ++ show i
        stream = BC.pack (concatMap (\i -> lineFor i ++ "\r\n") [1 .. 10000 :: Int])
        live = gcdetails_live_bytes . gc <$> (performMajorGC >> getRTSStats)
    _ <- evaluate (BS.length stream)
    let empty = newVtScreen 10000 40 120
    _ <- evaluate empty
    l0 <- live
    let full = fst (feed stream empty)
    _ <- evaluate (vtScrollbackLen full)
    l1 <- live
    _ <- evaluate (BS.length stream)
    ok <- evaluate (vtScrollbackLen full == 10000 - 39 && vtLineText full 5000 == Just (T.pack (lineFor' 5001), False))
    let mib = fromIntegral (l1 - l0) / (1024 * 1024) :: Double
    check ("vt: 10 000 lines of scrollback in " ++ show (fromIntegral (round (mib * 100) :: Int) / 100 :: Double) ++ " MiB (< 3)")
      (ok && mib < 3)
    unless ok $ check "vt: memory stream decoded" False
  where
    lineFor' i = let names = ["src", "README.md", "Makefile", "build.log", "notes-2026.txt", "a.out", "vendor", "test_data.csv"]
                     k = i `mod` 7
                 in unwords (take (4 + k) (drop (i `mod` 3) (cycle names))) ++ " " ++ show i

------------------------------------------------------------------------------
-- Review fixes (plan 0046 review): behaviour

-- Every split of a stream gives the same screen and events as the whole.
splitsAgree :: Int -> Int -> BS.ByteString -> Bool
splitsAgree r c b =
  let s0 = newVtScreen 4 r c
      (whole, we) = feed b s0
  in and [ let (s', e') = feedChunks [x, y] s0 in snapshot s' == snapshot whole && normEvents e' == normEvents we
         | k <- [1 .. BS.length b - 1], let (x, y) = BS.splitAt k b ]

reviewFixTests :: (String -> Bool -> IO ()) -> IO ()
reviewFixTests check = do
  -- 1: REP in insert mode is one shift per row, and the bulk paths agree
  -- with printing the glyphs one by one.
  let pre = "0123456789abcdefghijklmnopqrstuv\r\n\ESC[2;3HXY\ESC[1;4H"
      setups = [ "", "\ESC[4h", "\ESC]8;;http://a\a", "\ESC[4h\ESC]8;;http://a\a", "\ESC[?7l", "\ESC[?7l\ESC[4h" ]
      agree = and [ snapshot (term 4 13 (pre ++ su ++ g ++ "\ESC[" ++ show k ++ "b"))
                      == snapshot (term 4 13 (pre ++ su ++ concat (replicate (k + 1) g)))
                  | su <- setups, g <- ["x", "中", "\x1f600", "\x2500"], k <- [1 .. 30] ]
  check "vt: REP in insert or link mode matches printing glyph by glyph" agree
  n20 <- opaque 20
  let repStream irm = BC.pack ((if irm then "\ESC[4h" else "") ++ concat (replicate n20 "a\ESC[65535b"))
      timeFeed b = do
        t0 <- getMonotonicTime
        _ <- evaluate (vtCursor (fst (feed b (newVtScreen 0 1000 1000))))
        t1 <- getMonotonicTime
        return (t1 - t0)
  tPlain <- timeFeed (repStream False)
  tIrm <- timeFeed (repStream True)
  check ("vt: REP under IRM costs about what plain REP does (" ++ show (round (tIrm * 1000) :: Int) ++ " ms vs "
         ++ show (round (tPlain * 1000) :: Int) ++ " ms)")
    (tIrm < 10 * tPlain + 0.15)
  -- 6: xterm keeps a pending wrap under DECAWM off and across DECAWM toggles
  -- (while DECAWM is still off, a following glyph overwrites the last column).
  let aw1 = term 3 5 "\ESC[?7labcde\ESC[?7hX"
      aw2 = term 3 5 "abcde\ESC[?7l\ESC[?7hX"
      aw3 = term 3 5 "\ESC[?7labcdeX"
  check "vt: DECAWM off keeps a pending wrap for when ?7h returns (xterm)"
    (rowsOf aw1 == ["abcde", "X", ""] && vtCursor aw1 == Just (1, 1)
     && rowsOf aw3 == ["abcdX", "", ""] && vtCursor aw3 == Just (0, 4))
  check "vt: toggling DECAWM keeps a pending wrap (xterm)"
    (rowsOf aw2 == ["abcde", "X", ""] && vtCursor aw2 == Just (1, 1))
  check "vt: DECAWM off: a combining mark after the last column joins it"
    (cellComb (cell (term 3 5 "\ESC[?7labcde\x301") 0 4) == "\x301"
     && replies (evs 3 5 "\ESC[?7labcde\ESC[6n") == ["\ESC[1;5R"])
  -- 7: after DECSTR, DECRC restores the pending wrap (xterm).
  let ds = term 3 10 "0123456789\ESC[!p\ESC8X"
  check "vt: DECRC after DECSTR restores the pending wrap (xterm)"
    (rowsOf ds == ["0123456789", "X", ""] && vtCursor ds == Just (1, 1))
  check "vt: DECRC restores a pending wrap saved in the last column"
    (rowsOf (term 3 5 "abcde\ESC7\ESC[H\ESC8X") == ["abcde", "X", ""])
  -- 8: a resize keeps the saved cursor's pending wrap (xterm).
  check "vt: a resize keeps the saved cursor's pending wrap (xterm)"
    (take 2 (rowsOf (more "\ESC8X" (resizeVt 3 10 (term 3 5 "abcde\ESC7")))) == ["abcde", "X"]
     && take 2 (rowsOf (more "\ESC8X" (resizeVt 2 5 (term 3 5 "abcde\ESC7")))) == ["abcde", "X"]
     && take 2 (rowsOf (more "\ESC8X" (resizeVt 3 3 (term 3 5 "abcde\ESC7")))) == ["abc", "X"])
  -- 9: on resize, saved cursors stay at the same screen row, clamped (xterm).
  let five = "L0\r\nL1\r\nL2\r\nL3\r\nL4"
  check "vt: a resize keeps the primary saved cursor at its screen row (xterm)"
    (rowsOf (more "\ESC8X" (resizeVt 3 10 (term 5 10 (five ++ "\ESC[3;1H\ESC7\ESC[5;1H")))) == ["L2", "L3", "X4"])
  let altS = resizeVt 3 10 (term 5 10 (five ++ "\ESC[?1049h\ESC[3;1HA2\ESC[4;1HA3\ESC[5;1HA4\ESC[3;1H\ESC7\ESC[5;1H"))
  check "vt: a resize keeps the alternate saved cursor at its screen row and clamps the primary (xterm)"
    (rowsOf (more "\ESC8X" altS) == ["A2", "A3", "X4"]
     && rowsOf (more "\ESC[?1049lX" altS) == ["L2", "L3", "L4X"])
  -- 10: DECSC / DECRC do not save or restore DECAWM (xterm).
  check "vt: DECRC does not restore DECAWM on (xterm)"
    (rowsOf (term 3 5 "\ESC7\ESC[?7l\ESC8abcdef") == ["abcdf", "", ""])
  check "vt: DECRC does not restore DECAWM off (xterm)"
    (rowsOf (term 3 5 "\ESC[?7l\ESC7\ESC[?7h\ESC8abcdef") == ["abcde", "f", ""]
     && replies (evs 3 5 "\ESC[?7l\ESC7\ESC[?7h\ESC8\ESC[?7$p") == ["\ESC[?7;1$y"])
  check "vt: DECRC with nothing saved leaves DECAWM alone"
    (rowsOf (term 3 5 "\ESC[?7l\ESC8abcdef") == ["abcdf", "", ""])
  -- 11: text extraction keeps real blanks before a soft wrap and drops padding.
  let hw = term 3 6 "hello world"
  check "vt: all text keeps the blank before a soft wrap"
    (vtAllText hw == "hello world" && vtTextRange hw (0, 0) (1, 5) == "hello world" && vtLineText hw 0 == Just ("hello", True))
  let wid = resizeVt 3 10 (term 3 5 "abcdefgh")
  check "vt: a soft wrap widened by a resize joins without the new blanks"
    (vtTextRange wid (0, 0) (1, 3) == "abcdefgh" && vtAllText wid == "abcdefgh")
  let wg = term 3 5 "abcd中"
  check "vt: a wide glyph wrapped early joins without the skipped column"
    (vtTextRange wg (0, 0) (1, 2) == "abcd中" && vtAllText wg == "abcd中")
  let sbw = term 2 6 "hello world\r\nx\r\ny\r\nz"
      sbw2 = resizeVt 2 10 (term 2 5 "abcdefgh\r\n1\r\n2\r\n3")
  check "vt: the same rules hold in the scrollback"
    (vtScrollbackLen sbw == 3 && vtAllText sbw == "hello world\nx\ny\nz" && vtTextRange sbw (0, 0) (1, 5) == "hello world"
     && vtAllText sbw2 == "abcdefgh\n1\n2\n3" && vtTextRange sbw2 (0, 2) (1, 2) == "cdefg")
  -- 12: the UTF-8 form of C1 ST ends OSC and the swallowed strings.
  check "vt: C1 ST (UTF-8) ends DCS, OSC, APC, PM and SOS"
    (take 1 (rowsOf (term 3 20 "\x90ignored\x9cvisible")) == ["visible"]
     && take 1 (rowsOf (term 3 20 "\x9d\&0;mytitle\x9cvisible")) == ["visible"]
     && evs 3 20 "\x9d\&0;mytitle\x9cvisible" == [VtTitle "mytitle"]
     && take 1 (rowsOf (term 3 20 "\x9f\&apc\x9c\&A\x9epm\x9c\&B\x98sos\x9c\&C\ESCPq\x9c\&D")) == ["ABCD"]
     && vtTitle (term 3 20 "\ESC]2;a\xa0\&b\x9c") == "a\xa0\&b")
  check "vt: C1 ST split across chunks"
    (all (splitsAgree 3 20 . utf8) ["\x90ignored\x9cvisible", "\x9d\&0;mytitle\x9cvisible", "\ESC]2;a\xc2\&b\x9c\&c"])
  -- 13: blanking half of a wide glyph drops its marks and link.
  let o1 = term 3 10 "中\x301\ESC[1;2Hx"
      o2 = term 3 10 "\ESC]8;;http://a\a中\ESC]8;;\a\ESC[1;1Hx"
      o3 = resizeVt 3 5 (term 3 10 "abcd中\x301")
      o4 = resizeVt 2 5 (term 2 10 "abcd中\x301\r\n1\r\n2")
  check "vt: an orphaned wide head loses its combining marks"
    (cell o1 0 0 == CellC ' ' defaultStyle Nothing "" && cellChar (cell o1 0 1) == 'x')
  check "vt: an orphaned continuation loses its link"
    (cellLink (cell o2 0 1) == Nothing && cellChar (cell o2 0 1) == ' ' && cellLink (cell o2 0 0) == Nothing)
  check "vt: a wide glyph cut by narrowing loses its marks (screen and scrollback)"
    (cellComb (cell o3 0 4) == "" && cellChar (cell o3 0 4) == ' '
     && cellComb (vtViewCells o4 1 0 !! 4) == "" && cellChar (vtViewCells o4 1 0 !! 4) == ' ')
  check "vt: ICH / DCH splitting a wide glyph drop its marks"
    (cellComb (cell (term 3 6 "a中\x301\&b\ESC[1;3H\ESC[@") 0 1) == ""
     && cellComb (cell (term 3 6 "a中\x301\&bc\ESC[1;3H\ESC[P") 0 1) == "")
  -- 14: the soft-wrap flag goes when the row no longer runs on.
  check "vt: rewriting the last column and a hard newline clear the soft wrap"
    (vtLineText (term 3 5 "abcdefgh\ESC[1;1H12345\r\nnext") 0 == Just ("12345", False))
  check "vt: DCH clears the soft wrap" (vtLineText (term 3 5 "abcdefgh\ESC[1;1H\ESC[2P") 0 == Just ("cde", False))
  check "vt: ICH clears the soft wrap only when the last column ends up blank"
    (vtLineText (term 3 5 "abcdefgh\ESC[1;4H\ESC[2@") 0 == Just ("abc", False)
     && vtLineText (term 3 5 "abcdefgh\ESC[1;1H\ESC[2@") 0 == Just ("  abc", True))
  check "vt: the soft wrap survives a partial rewrite and comes back with a real wrap"
    (vtLineText (term 3 5 "abcdefgh\ESC[1;1HXY") 0 == Just ("XYcde", True)
     && vtLineText (term 3 5 "abcdefgh\ESC[1;1H12345678") 0 == Just ("12345", True)
     && vtLineText (term 3 5 "abcdefgh\ESC[1;1H\ESC[P\ESC[1;5Hfg") 0 == Just ("bcdef", True))
  -- 15: control characters in links and paths, 1049 twice, DECSTBM on one row.
  check "vt: OSC 8 refuses control characters in the URI"
    (all (\u -> cellLink (cell (term 3 10 ("\ESC]8;;http://a" ++ u ++ "b\aX")) 0 0) == Nothing) ["\t", "\DEL", "\x85", "\n"]
     && cellLink (cell (term 3 10 "\ESC]8;;http://a\xe9\&b\aX") 0 0) == Just "http://a\xe9\&b")
  check "vt: OSC 7 refuses control characters in the path"
    (all (\p -> evs 3 10 ("\ESC]7;file://h/a" ++ p ++ "b\a") == []) ["%0A", "%7F", "%C2%85", "\t", "\x85"]
     && evs 3 10 "\ESC]7;file://h/a%C3%A9b\a" == [VtCwd "h" "/a\xe9\&b"])
  let tw = term 3 10 "\ESC[?1049hhello\ESC[?1049h"
  check "vt: 1049 set on the alternate screen clears it (xterm)" (all null (rowsOf tw) && vtCursor tw == Just (0, 5))
  check "vt: DECSTBM without parameters does not home on a one-row screen (xterm)" (rowsOf (term 1 10 "abc\ESC[rX") == ["abcX"])

------------------------------------------------------------------------------
-- Review fixes: memory (findings 2-5)

-- An Int the optimiser cannot see through, so no case is floated to a CAF.
opaque :: Int -> IO Int
opaque n = newIORef n >>= readIORef

liveBytes :: IO Word64
liveBytes = gcdetails_live_bytes . gc <$> (performMajorGC >> getRTSStats)

mibOf :: Word64 -> Word64 -> Double
mibOf a b = (fromIntegral b - fromIntegral a) / (1024 * 1024)

showMib :: Double -> String
showMib m = show (fromIntegral (round (m * 100) :: Int) / 100 :: Double) ++ " MiB"

-- Live bytes kept by building @x@ (forced by @force@), with @x@ still alive.
retained :: (Int -> a) -> (a -> Int) -> Int -> IO Double
retained mk force n = do
  l0 <- liveBytes
  let x = mk n
  _ <- evaluate (force x)
  l1 <- liveBytes
  _ <- evaluate (force x)
  return (mibOf l0 l1)

reviewMemoryTests :: (String -> Bool -> IO ()) -> IO ()
reviewMemoryTests check = do
  on <- getRTSStatsEnabled
  if not on then check "vt: review memory checks (no RTS stats; skipped)" True else do
    -- 2: an OSC 8 link keeps only its URI, not the OSC body (60 KB id here).
    n200 <- opaque 200
    let idp = replicate 60000 'i'
        linkStream k = BC.pack (concatMap (\i -> "\ESC]8;id=" ++ idp ++ ";http://a/" ++ show i ++ "\aab\ESC]8;;\a\r\n") [1 .. k])
        ls = linkStream n200
    _ <- evaluate (BS.length ls)
    m2 <- retained (\_ -> fst (feed ls (newVtScreen 1000 3 10))) vtScrollbackLen n200
    _ <- evaluate (BS.length ls)
    check ("vt: OSC 8 links do not keep their OSC body (200 lines with a 60 KB id: " ++ showMib m2 ++ ")") (m2 < 1)
    -- 2: the scrollback's link runs are built strictly (40 links per line).
    n500 <- opaque 500
    let runStream k = BC.pack (concat (replicate k (concat [ "\ESC]8;;http://x/" ++ show j ++ "\aabc\ESC]8;;\a" | j <- [1 .. 40 :: Int] ] ++ "\r\n")))
        rs = runStream n500
    _ <- evaluate (BS.length rs)
    m2b <- retained (\_ -> fst (feed rs (newVtScreen 1000 3 120))) vtScrollbackLen n500
    _ <- evaluate (BS.length rs)
    check ("vt: link runs in the scrollback are strict (500 lines x 40 links: " ++ showMib m2b ++ ")") (m2b < 3.5)
    -- 3: the kitty and title stacks and the saved cursors build no thunk chains.
    n100k <- opaque 100000
    m3a <- retained (\k -> fst (feed (BC.pack (concat (replicate k "\ESC[>1u"))) (newVtScreen 0 3 10)))
                    (vmKittyFlags . vtModes) n100k
    check ("vt: 100 000 kitty pushes keep the stack bounded (" ++ showMib m3a ++ ")") (m3a < 0.5)
    n2k <- opaque 2000
    m3b <- retained (\k -> fst (feed (BC.pack (concatMap (\i -> "\ESC]2;" ++ replicate 1000 't' ++ show i ++ "\a\ESC[22;0t") [1 .. k]))
                                     (newVtScreen 0 3 10)))
                    (T.length . vtTitle) n2k
    check ("vt: 2000 title pushes keep the stack bounded (" ++ showMib m3b ++ ")") (m3b < 0.5)
    n40k <- opaque 40000
    m3c <- retained (\k -> foldl' (\s i -> resizeVt (2 + i `mod` 2) 5 s) (term 3 5 "ab\ESC7\ESC[?1049h\ESC7") [1 .. k])
                    (fst . vtSize) n40k
    check ("vt: 40 000 resizes leave no thunks on the saved cursors (" ++ showMib m3c ++ ")") (m3c < 0.25)
    -- 4: an unfinished OSC keeps a copy, not the chunk it came in.
    n32 <- opaque 32
    m4a <- retained (\k -> [ fst (feed (BC.pack (replicate 65530 (toEnum (97 + i `mod` 26)) ++ "\ESC]0;a")) (newVtScreen 0 3 10))
                           | i <- [1 .. k] ])
                    (sum . map (fst . vtSize)) n32
    check ("vt: an OSC cut by a chunk end does not pin the chunk (32 x 64 KiB: " ++ showMib m4a ++ ")") (m4a < 0.5)
    n100k' <- opaque 100000
    let oneByOne k = foldl' (\s _ -> fst (feed "A" s)) (fst (feed "\ESC]52;c;" (newVtScreen 0 3 10))) [1 .. k]
    m4b <- retained oneByOne (fst . vtSize) n100k'
    check ("vt: an OSC fed a byte at a time stays compact (100 000 bytes: " ++ showMib m4b ++ ")") (m4b < 1)
    check "vt: and still decodes" (map (\case VtClipboard t -> T.length t; _ -> -1) (snd (feed "\a" (oneByOne n100k'))) == [75000])
    -- 5: a 1 MiB OSC 52 decodes in one strict pass. The bound is 16 MiB
    -- plus eight times what scanning an unknown OSC of the same length
    -- costs: about nothing when optimised, the per-byte boxing at -O0.
    n65k <- opaque 65000
    let body = concat (replicate n65k "aGVsbG8gd29ybGQh")
        payload = BC.pack ("\ESC]52;c;" ++ body ++ "\a")
        unknown = BC.pack ("\ESC]5;c;" ++ body ++ "\a")
        expected = T.replicate n65k "hello world!"
    _ <- evaluate (BS.length payload + BS.length unknown + T.length expected)
    a0 <- allocatedBytes
    _ <- evaluate (length (snd (feed unknown (newVtScreen 0 3 10))))
    a1 <- allocatedBytes
    ok5 <- evaluate (snd (feed payload (newVtScreen 0 3 10)) == [VtClipboard expected])
    a2 <- allocatedBytes
    let scan = mibOf a0 a1
        m5 = mibOf a1 a2
    check ("vt: a 1 MiB OSC 52 allocates " ++ showMib m5 ++ " (< 16 + 8 x " ++ showMib scan ++ " for the scan)")
      (ok5 && m5 < 16 + 8 * scan)
  where
    allocatedBytes = allocated_bytes <$> (performMajorGC >> getRTSStats)
