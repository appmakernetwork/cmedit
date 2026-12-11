{-# LANGUAGE OverloadedStrings #-}
-- | Tests for pictures and the real-terminal queries in the terminal
-- panel's emulator: "Cmedit.VtImage", the sixel and kitty graphics paths of
-- "Cmedit.VtScreen", the DCS/APC strings of "Cmedit.Vt", and the queries
-- answered from 'VtHost' (cell and text-area pixels, DA1's sixel attribute,
-- XTSMGRAPHICS, DECRQM for 1016/80/8452, DECRQSS) and the OSC 12/22 state.
--
-- Spec.hs calls 'vtGfxSpec' with its own @check@.
module VtGfxSpec (vtGfxSpec) where

import Control.Exception (SomeException, evaluate, try)
import Control.Monad (forM_)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import qualified Data.ByteString.Lazy as BL
import Data.ByteString.Builder (toLazyByteString)
import qualified Data.IntSet as IS
import Data.Array.Unboxed (listArray)
import Data.List (foldl')
import Data.Maybe (isJust, isNothing)
import qualified Data.Text as T
import Data.Word (Word8)

import Cmedit.App (termGfxFirstId, termGfxLastId)
import Cmedit.Caps (supportsUndercurl)
import Cmedit.DirOverlay (dirFirstId, dirLastId, menuFirstId, menuLastId, qlFirstId, qlLastId)
import Cmedit.TextOverlay (textFirstId, popupLastId)
import Cmedit.Deflate (zlibCompress)
import Cmedit.Gfx (base64Strict, sixelEncode)
import Cmedit.ImageEncode (encodePng)
import Cmedit.TermTypes
import Cmedit.Vt (VtOp(..), Step(..), groundParser, vtStep, maxGfxStrBytes)
import Cmedit.VtImage
import Cmedit.VtScreen

vtGfxSpec :: (String -> Bool -> IO ()) -> IO ()
vtGfxSpec check = do
  parserTests check
  hostQueryTests check
  kittyTests check
  kittyGeometryTests check
  sixelTests check
  oscTests check
  pieceTests check
  hostileTests check
  idRangeTests check
  reviewFixTests check

-- | The panel's kitty image ids share the real terminal with every other
-- overlay's: the ranges must not meet (strip pictures 100 000 up to
-- 2 000 000 000, then text/chrome/popups, folder menus, Quick Look, the
-- panel, folder tiles), and all must fit kitty's 32-bit ids.
idRangeTests :: (String -> Bool -> IO ()) -> IO ()
idRangeTests check = do
  let ranges = [ (100000, 2000000000), (textFirstId, popupLastId), (menuFirstId, menuLastId)
               , (qlFirstId, qlLastId), (termGfxFirstId, termGfxLastId), (dirFirstId, dirLastId) ]
      disjoint = and [ b1 <= a2 || b2 <= a1 | (i, (a1, b1)) <- zip [0 :: Int ..] ranges
                                            , (j, (a2, b2)) <- zip [0 ..] ranges, i < j ]
  check "terminal panel kitty ids clear of every other overlay's range" disjoint
  check "kitty id ranges are non-empty and fit 32 bits"
    (all (\(a, b) -> a > 0 && a < b && b <= 4294967295) ranges)

-- | Fixes from the merge review (plan 0052).
reviewFixTests :: (String -> Bool -> IO ()) -> IO ()
reviewFixTests check = do
  -- a 4-column, 6-row kitty picture at row 2 of the alternate screen,
  -- then line feeds at the bottom: it keeps scrolling after its top row
  -- leaves the screen, and goes when its last row does
  let px6 = b64 (solid 40 120 (255, 0, 0, 255))
      alt6 = feedS ("\ESC[?1049h\ESC[3;1H" <> kitty "a=T,f=32,s=40,v=120,i=21,C=1" px6 <> "\ESC[10;1H") gterm
      lfs n = BS.concat (replicate n "\n")
      rowsOf sc = [ r | (r, _) <- placesOf sc ]
  check "vtgfx: alt placement starts at row 2" (rowsOf alt6 == [2])
  check "vtgfx: alt placement keeps scrolling past the top (3 LFs: row -1)"
    (rowsOf (feedS (lfs 3) alt6) == [-1])
  check "vtgfx: alt placement keeps scrolling (7 LFs: row -5)"
    (rowsOf (feedS (lfs 7) alt6) == [-5])
  check "vtgfx: alt placement goes with its last row (8 LFs)"
    (null (rowsOf (feedS (lfs 8) alt6)))
  -- a DECSTBM region on the primary screen (rows 2-9, 1-based)
  let reg4 = feedS ("\ESC[2;9r\ESC[3;1H" <> kitty "a=T,f=32,s=40,v=80,i=22,C=1" (b64 (solid 40 80 (0, 0, 255, 255)))
                    <> "\ESC[9;1H") gterm
  check "vtgfx: region placement at row 2" (rowsOf reg4 == [2])
  check "vtgfx: region placement moves while any row is in the region (2 LFs: row 0)"
    (rowsOf (feedS (lfs 2) reg4) == [0])
  check "vtgfx: region placement goes when no row is left in it (5 LFs)"
    (null (rowsOf (feedS (lfs 5) reg4)))
  -- deferred scrolls give what one scroll at a time gives: the same
  -- stream fed whole and a byte at a time (every feed applies its
  -- scrolls at its end), with SU/SD, regions and screens mixed in
  let pics = BS.concat [ "\ESC[" <> BC.pack (show r) <> ";" <> BC.pack (show c) <> "H"
                         <> kitty ("a=T,f=32,s=10,v=" ++ show (20 * h) ++ ",C=1") (b64 (solid 10 (20 * h) (1, 2, 3, 255)))
                       | (r, c, h) <- [(2, 1, 1), (4, 5, 3), (6, 9, 2), (9, 13, 5), (1, 17, 9)] ]
      script = BS.concat
        [ pics, "\ESC[3;8r\ESC[8;1H", lfs 3, "\ESC[2T", lfs 2, "\ESC[r\ESC[10;1H", lfs 2
        , "\ESC[?1049h", pics, "\ESC[10;1H", lfs 4, "\ESC[4;7r\ESC[3S\ESC[1T\ESC[7;1H", lfs 6
        , "\ESC[?1049l\ESC[2;6r\ESC[6;1H", lfs 3, "\ESC[1T", lfs 9 ]
      whole = feedS script gterm
      bytewise = foldl' (\sc b -> feedS (BS.singleton b) sc) gterm (BS.unpack script)
      shape sc = [ (o, r, vpLine pl, vpRows pl, vpCol pl, vpAlt pl)
                 | o <- [0, 5, 20], (r, pl) <- vtViewPlaces sc o ]
  check "vtgfx: deferred region scrolls equal scrolling one line at a time"
    (shape whole == shape bytewise && not (null (shape whole)))
  -- the same over seeded random scripts: scrolls both ways (SU/SD, LF at
  -- the bottom, RI at the top), region and screen changes, new pictures,
  -- text, erases
  let lcg x = (x * 1103515245 + 12345) `mod` 2147483648
      gen :: Int -> Int -> [BS.ByteString]
      gen _ 0 = []
      gen x n =
        let x1 = lcg x; x2 = lcg x1; x3 = lcg x2
            a = x1 `div` 65536; b = x2 `div` 65536; c = x3 `div` 65536
            num v = BC.pack (show v)
            op = case a `mod` 12 of
              0 -> "\ESC[" <> num (1 + b `mod` 3) <> "S"
              1 -> "\ESC[" <> num (1 + b `mod` 3) <> "T"
              2 -> "\ESC[10;1H" <> lfs (1 + b `mod` 4)
              3 -> "\ESC[1;1H\ESCM"
              4 -> let t = 1 + b `mod` 5 in "\ESC[" <> num t <> ";" <> num (t + 2 + c `mod` 5) <> "r"
              5 -> "\ESC[r"
              6 -> if b `mod` 4 == 0 then "\ESC[?1049h" else if b `mod` 4 == 1 then "\ESC[?1049l" else "\ESC[3;1H\n\n"
              7 -> "\ESC[" <> num (1 + b `mod` 10) <> ";" <> num (1 + c `mod` 30) <> "H"
                   <> kitty ("a=T,f=32,s=10,v=" ++ show (20 * (1 + c `mod` 12)) ++ ",C=1") (b64 (solid 10 (20 * (1 + c `mod` 12)) (5, 6, 7, 255)))
              8 -> "\ESC[" <> num (1 + b `mod` 10) <> ";1Hxyz"
              9 -> "\ESC[" <> num (1 + b `mod` 10) <> ";1H" <> sixelOf 10 40 (solid 10 40 (0, 9, 0, 255))
              10 -> "\ESC[" <> num (1 + b `mod` 10) <> ";1H\ESC[K"
              _ -> "\ESC[" <> num (1 + b `mod` 10) <> ";1H" <> lfs (1 + c `mod` 3)
        in op : gen x3 (n - 1)
      agree seed =
        let sc = BS.concat (gen seed 150)
            w = feedS sc gterm
            bw = foldl' (\st ch -> feedS ch st) gterm (BS.groupBy (\_ _ -> False) sc)
        in shape w == shape bw
  check "vtgfx: deferred scrolls equal one at a time over 12 random scripts"
    (all agree [1 .. 12])
  -- a placement that leaves the region is gone even if the next scroll in
  -- the same feed would bring its rows back (the running total's extremes)
  let pic r h = "\ESC[" <> BC.pack (show r) <> ";1H"
                <> kitty ("a=T,f=32,s=10,v=" ++ show (20 * h) ++ ",C=1") (b64 (solid 10 (20 * h) (7, 7, 7, 255)))
      altWith r h = feedS ("\ESC[?1049h" <> pic r h) gterm
      both sc0 b = let one = feedS b sc0
                       each = foldl' (\st ch -> feedS ch st) sc0 (BS.groupBy (\_ _ -> False) b)
                   in (rowsOf one, rowsOf each)
  check "vtgfx: up then down: a 1-row picture at the top is gone"
    (both (altWith 1 1) "\ESC[S\ESC[T" == ([], []))
  check "vtgfx: down then up: a 1-row picture at the bottom is gone"
    (both (altWith 10 1) "\ESC[T\ESC[S" == ([], []))
  check "vtgfx: up 2 then down 2: a 3-row picture that kept a row comes back to row 0"
    (both (altWith 1 3) "\ESC[2S\ESC[2T" == ([0], [0]))
  check "vtgfx: down 1 then up 1 in a region: a picture that kept a row in it returns"
    (both (feedS ("\ESC[3;8r" <> pic 7 2) gterm) "\ESC[T\ESC[S" == ([6], [6]))
  check "vtgfx: down 2 then up 2 in a region: a picture pushed out is gone"
    (both (feedS ("\ESC[3;8r" <> pic 7 2) gterm) "\ESC[2T\ESC[2S" == ([], []))
  -- the layer reaches the real terminal: clamped to kitty's 32 bits
  let zHi = feedS (kitty "a=T,f=32,s=20,v=40,i=23,C=1,z=4294967295" (b64 (solid 20 40 (9, 9, 9, 255)))) gterm
      zLo = feedS (kitty "a=T,f=32,s=20,v=40,i=24,C=1,z=-4294967295" (b64 (solid 20 40 (9, 9, 9, 255)))) gterm
  check "vtgfx: z clamped to int32" (map (vpZ . snd) (placesOf zHi) == [2147483647]
                                      && map (vpZ . snd) (placesOf zLo) == [-2147483648])
  -- deletes naming id 0 or number 0 touch nothing (sixel and id-less
  -- pictures have id 0)
  let sx = feedS (sixelOf 20 40 (solid 20 40 (0, 255, 0, 255))) gterm
  check "vtgfx: the sixel is placed" (length (placesOf sx) == 1)
  check "vtgfx: a=d,d=i with no id keeps a sixel" (length (placesOf (feedS (kitty "a=d,d=i" "") sx)) == 1)
  check "vtgfx: a=d,d=I with no id keeps a sixel" (length (placesOf (feedS (kitty "a=d,d=I" "") sx)) == 1)
  check "vtgfx: a=d,d=r from 0 keeps a sixel" (length (placesOf (feedS (kitty "a=d,d=r,x=0,y=5" "") sx)) == 1)
  check "vtgfx: a=d,d=n with no number keeps a sixel" (length (placesOf (feedS (kitty "a=d,d=n" "") sx)) == 1)
  check "vtgfx: a=d,d=a still deletes it" (null (placesOf (feedS (kitty "a=d,d=a" "") sx)))

------------------------------------------------------------------------------
-- Helpers

host :: VtHost
host = VtHost (Just (10, 20)) True

-- | A 10 x 40 terminal (scrollback 100) whose real terminal draws pixels
-- with 10 x 20 cells.
gterm :: VtScreen
gterm = vtSetHost host (newVtScreen 100 10 40)

feedS :: BS.ByteString -> VtScreen -> VtScreen
feedS b s = fst (feed b s)

repliesOf :: BS.ByteString -> VtScreen -> [BS.ByteString]
repliesOf b s = [ r | VtReply r <- snd (feed b s) ]

-- | A kitty graphics command.
kitty :: String -> BS.ByteString -> BS.ByteString
kitty keys pay = BS.concat ["\ESC_G", BC.pack keys, ";", pay, "\ESC\\"]

-- | w x h solid RGBA.
solid :: Int -> Int -> (Word8, Word8, Word8, Word8) -> BS.ByteString
solid w h (r, g, b, a) = BS.concat (replicate h (BS.concat (replicate w (BS.pack [r, g, b, a]))))

b64 :: BS.ByteString -> BS.ByteString
b64 = base64Strict

placesOf :: VtScreen -> [(Int, VtPlace)]
placesOf s = vtViewPlaces s 0

sixelOf :: Int -> Int -> BS.ByteString -> BS.ByteString
sixelOf w h rgba = BL.toStrict (toLazyByteString (sixelEncode w h rgba))

opsOf :: [BS.ByteString] -> [VtOp]
opsOf chunks = go groundParser chunks
  where
    go _ [] = []
    go p (c : cs) = let (ops, p') = run p c 0 in ops ++ go p' cs
    run p c i = case vtStep p c i of
      Done p' -> ([], p')
      Step op p' j -> let (ops, p'') = run p' c j in (op : ops, p'')

------------------------------------------------------------------------------

parserTests :: (String -> Bool -> IO ()) -> IO ()
parserTests check = do
  check "vtgfx: a DCS string is collected" (opsOf ["\ESCPq#0!3~\ESC\\"] == [OpDcs "q#0!3~", OpEsc 0 0x5c])
  check "vtgfx: an APC string is collected" (opsOf ["\ESC_Ga=q;AAAA\ESC\\"] == [OpApc "Ga=q;AAAA", OpEsc 0 0x5c])
  check "vtgfx: a DCS split across chunks is the same string"
    (opsOf ["\ESCP1;", "1q\"1;1", ";2;2#0~-~\ESC", "\\"] == [OpDcs "1;1q\"1;1;2;2#0~-~", OpEsc 0 0x5c])
  check "vtgfx: BEL does not end a DCS" (opsOf ["\ESCPq\a~\ESC\\"] == [OpDcs "q\a~", OpEsc 0 0x5c])
  check "vtgfx: C1 ST ends an APC" (opsOf ["\ESC_Gx\xc2\x9c\&A"] == [OpApc "Gx", OpAscii 6 7])
  check "vtgfx: CAN aborts a DCS" (opsOf ["\ESCPq~\x18X"] == [OpAscii 5 6])
  check "vtgfx: SOS and PM are still swallowed" (opsOf ["\ESCXabc\ESC\\\ESC^def\ESC\\Z"] == [OpEsc 0 0x5c, OpEsc 0 0x5c, OpAscii 14 15])
  let big = BS.replicate (maxGfxStrBytes + 10) 0x7e
  check "vtgfx: a DCS over the cap is dropped whole"
    (opsOf ["\ESCPq", BS.take 1000000 big, BS.drop 1000000 big, "\ESC\\X"] == [OpEsc 0 0x5c, OpAscii 2 3])

hostQueryTests :: (String -> Bool -> IO ()) -> IO ()
hostQueryTests check = do
  let plain = newVtScreen 100 10 40
  check "vtgfx: DA1 without pictures has no sixel attribute" (repliesOf "\ESC[c" plain == ["\ESC[?62;22c"])
  check "vtgfx: DA1 with pictures says sixel" (repliesOf "\ESC[c" gterm == ["\ESC[?62;4;22c"])
  check "vtgfx: DA1 with graphics but no cell size has no sixel"
    (repliesOf "\ESC[c" (vtSetHost (VtHost Nothing True) plain) == ["\ESC[?62;22c"])
  check "vtgfx: CSI 16 t without a cell size is silent" (null (repliesOf "\ESC[16t" plain))
  check "vtgfx: CSI 16 t gives the cell" (repliesOf "\ESC[16t" gterm == ["\ESC[6;20;10t"])
  check "vtgfx: CSI 14 t gives the text area" (repliesOf "\ESC[14t" gterm == ["\ESC[4;200;400t"])
  check "vtgfx: CSI 14 t needs only the cell size"
    (repliesOf "\ESC[14t" (vtSetHost (VtHost (Just (8, 16)) False) plain) == ["\ESC[4;160;320t"])
  check "vtgfx: XTSMGRAPHICS colour registers" (repliesOf "\ESC[?1;1S" gterm == ["\ESC[?1;0;1024S"])
  check "vtgfx: XTSMGRAPHICS geometry" (repliesOf "\ESC[?2;1S" gterm == ["\ESC[?2;0;400;200S"])
  check "vtgfx: XTSMGRAPHICS silent without pictures" (null (repliesOf "\ESC[?1;1S" plain))
  check "vtgfx: DECRQM 1016 unknown without a cell size" (repliesOf "\ESC[?1016$p" plain == ["\ESC[?1016;0$y"])
  check "vtgfx: DECRQM 1016 reset with a cell size" (repliesOf "\ESC[?1016$p" gterm == ["\ESC[?1016;2$y"])
  check "vtgfx: ?1016 set needs the cell size"
    (vmMouseEnc (vtModes (feedS "\ESC[?1006h\ESC[?1016h" plain)) == EncSgr
     && vmMouseEnc (vtModes (feedS "\ESC[?1006h\ESC[?1016h" gterm)) == EncSgrPixels)
  check "vtgfx: ?1016 reset still resets" (vmMouseEnc (vtModes (feedS "\ESC[?1016h\ESC[?1016l" gterm)) == EncDefault)
  check "vtgfx: DECRQM 80 and 8452" (repliesOf "\ESC[?80h\ESC[?80$p\ESC[?8452$p" gterm == ["\ESC[?80;1$y", "\ESC[?8452;2$y"])
  check "vtgfx: DECRQSS margins" (repliesOf "\ESC[2;5r\ESCP$qr\ESC\\" gterm == ["\ESCP1$r2;5r\ESC\\"])
  check "vtgfx: DECRQSS cursor style" (repliesOf "\ESC[5 q\ESCP$q q\ESC\\" gterm == ["\ESCP1$r5 q\ESC\\"])
  check "vtgfx: DECRQSS unknown is invalid" (repliesOf "\ESCP$qzz\ESC\\" gterm == ["\ESCP0$r\ESC\\"])
  check "vtgfx: the real terminal's own emulator fingerprints for curly underline" (supportsUndercurl "cmedit(0046)")
  check "vtgfx: turning graphics off drops the pictures"
    (null (placesOf (vtSetHost (VtHost (Just (10, 20)) False)
                       (feedS (kitty "a=T,f=32,s=10,v=20,i=1" (b64 (solid 10 20 (255, 0, 0, 255)))) gterm))))

kittyTests :: (String -> Bool -> IO ()) -> IO ()
kittyTests check = do
  let px1 = b64 (solid 1 1 (0, 0, 0, 0))
  check "vtgfx: kitty query OK" (repliesOf (kitty "i=31,s=1,v=1,a=q,t=d,f=32" px1) gterm == ["\ESC_Gi=31;OK\ESC\\"])
  check "vtgfx: kitty is silent without pictures"
    (null (repliesOf (kitty "i=31,s=1,v=1,a=q,t=d,f=32" px1) (newVtScreen 100 10 40)))
  check "vtgfx: kitty refuses shared memory and files"
    (case repliesOf (kitty "i=32,s=1,v=1,a=q,t=s,f=32" (b64 "/x")) gterm of
       [r] -> "i=32;EINVAL" `BS.isInfixOf` r
       _ -> False)
  check "vtgfx: kitty takes zlib"
    (repliesOf (kitty "i=33,s=1,v=1,a=q,t=d,f=32,o=z" (b64 (zlibCompress (solid 1 1 (1, 2, 3, 4))))) gterm
       == ["\ESC_Gi=33;OK\ESC\\"])
  check "vtgfx: no reply without an id" (null (repliesOf (kitty "s=1,v=1,a=q,f=32" px1) gterm))
  check "vtgfx: q=2 silences errors" (null (repliesOf (kitty "i=9,s=1,v=1,a=q,t=f,q=2" px1) gterm))
  check "vtgfx: short data is an error"
    (case repliesOf (kitty "i=9,s=4,v=4,a=q,f=32" px1) gterm of [r] -> "ENODATA" `BS.isInfixOf` r; _ -> False)
  check "vtgfx: too large is an error"
    (case repliesOf (kitty "i=9,s=5000,v=5000,a=q,f=32" px1) gterm of [r] -> "EFBIG" `BS.isInfixOf` r; _ -> False)
  -- transmit and display: 20 x 40 pixels = 2 x 2 cells
  let red = b64 (solid 20 40 (255, 0, 0, 255))
      s1 = feedS ("ab" <> kitty "a=T,f=32,s=20,v=40,i=7" red) gterm
  check "vtgfx: a=T places at the cursor" (case placesOf s1 of
    [(0, pl)] -> vpCol pl == 2 && vpCols pl == 2 && vpRows pl == 2 && not (vpSixel pl)
    _ -> False)
  check "vtgfx: a=T moves the cursor to the last row, right of it" (vtCursor s1 == Just (1, 4))
  check "vtgfx: a=T replies OK with the id"
    (repliesOf ("ab" <> kitty "a=T,f=32,s=20,v=40,i=7" red) gterm == ["\ESC_Gi=7;OK\ESC\\"])
  check "vtgfx: half-block colours of a red picture"
    (case placesOf s1 of
       [(_, pl)] | Just img <- vtImage s1 (vpImg pl) ->
         [ halfBlockAt img pl i j | j <- [0, 1], i <- [0, 1] ] == replicate 4 (0xff0000, 0xff0000)
       _ -> False)
  let s2 = feedS (kitty "a=T,f=32,s=20,v=40,i=7,C=1" red) gterm
  check "vtgfx: C=1 leaves the cursor" (vtCursor s2 == Just (0, 0))
  check "vtgfx: text over a kitty placement leaves it" (length (placesOf (feedS "\rxxxxxx\r\nyyyyy" s1)) == 1)
  check "vtgfx: ED 2 removes it" (null (placesOf (feedS "\ESC[2J" s1)))
  check "vtgfx: EL does not" (length (placesOf (feedS "\ESC[H\ESC[2K" s1)) == 1)
  -- transmit then place
  let s3 = feedS (kitty "a=t,f=32,s=20,v=40,i=9" red) gterm
  check "vtgfx: a=t stores without placing" (null (placesOf s3) && repliesOf (kitty "a=t,f=32,s=20,v=40,i=9" red) gterm == ["\ESC_Gi=9;OK\ESC\\"])
  let s4 = feedS ("\ESC[3;5H" <> kitty "a=p,i=9,p=3" "") s3
  check "vtgfx: a=p places a stored picture" (case placesOf s4 of [(2, pl)] -> vpCol pl == 4 && vpPid pl == 3; _ -> False)
  check "vtgfx: a=p of an unknown id" (case repliesOf (kitty "a=p,i=99" "") s3 of [r] -> "ENOENT" `BS.isInfixOf` r; _ -> False)
  let s5 = feedS ("\ESC[6;1H" <> kitty "a=p,i=9,p=3" "") s4
  check "vtgfx: the same placement id moves it" (case placesOf s5 of [(5, pl)] -> vpCol pl == 0; _ -> False)
  let s6 = feedS (kitty "a=p,i=9,p=4" "") s5
  check "vtgfx: another placement id adds one" (length (placesOf s6) == 2)
  check "vtgfx: d=i deletes a picture's placements, keeps it"
    (let s = feedS (kitty "a=d,d=i,i=9" "") s6 in null (placesOf s) && isJust (imageByKid' 9 s))
  check "vtgfx: d=I frees it too"
    (let s = feedS (kitty "a=d,d=I,i=9" "") s6 in null (placesOf s) && isNothing (imageByKid' 9 s))
  check "vtgfx: d=i with p deletes one placement"
    (let s = feedS (kitty "a=d,d=i,i=9,p=4" "") s6 in map (vpPid . snd) (placesOf s) == [3])
  check "vtgfx: d=a deletes what is on screen" (null (placesOf (feedS (kitty "a=d" "") s6)))
  -- upper case frees every picture left without a placement, as kitty
  let cleared = feedS "\ESC[2J\ESC[3J" s6
      px1' = b64 (solid 1 1 (1, 2, 3, 255))
  check "vtgfx: a clear keeps the pictures" (null (placesOf cleared) && isJust (imageByKid' 9 cleared))
  check "vtgfx: d=a after a clear keeps them" (isJust (imageByKid' 9 (feedS (kitty "a=d,d=a" "") cleared)))
  check "vtgfx: d=A after a clear frees them" (isNothing (imageByKid' 9 (feedS (kitty "a=d,d=A" "") cleared)))
  check "vtgfx: d=A keeps a picture still placed"
    (let s = feedS (kitty "a=t,f=32,s=1,v=1,i=21" px1' <> kitty "a=p,i=21" "" <> kitty "a=d,d=Z,z=5" "") cleared
     in isJust (imageByKid' 21 s) && isNothing (imageByKid' 9 s))
  check "vtgfx: d=I frees only the one it names"
    (let s = feedS (kitty "a=t,f=32,s=1,v=1,i=22" px1' <> kitty "a=d,d=I,i=22" "") cleared
     in isNothing (imageByKid' 22 s) && isJust (imageByKid' 9 s))
  -- the store keeps at most maxImages pictures, the oldest going first
  let many = feedS (BS.concat [ kitty ("a=t,f=32,s=1,v=1,q=2,i=" ++ show i) px1' | i <- [1 .. maxImages + 20 :: Int] ]) gterm
  check "vtgfx: the picture count is capped"
    (isNothing (imageByKid' 1 many) && isNothing (imageByKid' 20 many) && isJust (imageByKid' 21 many)
     && isJust (imageByKid' (maxImages + 20) many))
  check "vtgfx: d=p deletes at a cell"
    (let s = feedS (kitty "a=d,d=p,x=1,y=6" "") s5 in null (placesOf s))
  check "vtgfx: d=z by layer"
    (let s = feedS (kitty "a=p,i=9,p=5,z=-3" "" <> kitty "a=d,d=z,z=-3" "") s5 in length (placesOf s) == 1)
  -- numbers
  let rs = repliesOf (kitty "a=t,f=32,s=1,v=1,I=42" px1) gterm
  check "vtgfx: a number gets an id" (case rs of [r] -> "I=42;OK" `BS.isInfixOf` r && "i=" `BS.isPrefixOf` BS.drop 3 r; _ -> False)
  -- chunked
  let raw = solid 20 40 (0, 0, 255, 255)
      enc = b64 raw
      (c1, rest) = BS.splitAt 4096 enc
      (c2, c3) = BS.splitAt 4096 rest
      sc = feedS (kitty "a=T,f=32,s=20,v=40,i=11,m=1" c1 <> kitty "m=1" c2 <> kitty "m=0" c3) gterm
  check "vtgfx: a chunked transfer" (case placesOf sc of
    [(_, pl)] -> maybe False ((== raw) . viRGBA) (vtImage sc (vpImg pl))
    _ -> False)
  check "vtgfx: the chunked reply comes at the end"
    (repliesOf (kitty "a=T,f=32,s=20,v=40,i=11,m=1" c1) gterm == [] &&
     snd (feed (kitty "m=0" (c2 <> c3)) (feedS (kitty "a=T,f=32,s=20,v=40,i=11,m=1" c1) gterm)) == [VtReply "\ESC_Gi=11;OK\ESC\\"])
  -- each chunk decoded on its own: a client may pad every chunk
  let raw3 = solid 3 3 (9, 8, 7, 255)
      (r1, r2) = BS.splitAt 16 raw3
      sp = feedS (kitty "a=T,f=32,s=3,v=3,i=13,m=1" (b64 r1) <> kitty "m=0" (b64 r2)) gterm
  check "vtgfx: chunks padded one by one" (case placesOf sp of
    [(_, pl)] -> maybe False ((== raw3) . viRGBA) (vtImage sp (vpImg pl))
    _ -> False)
  -- a bad chunk: the rest of the transfer is swallowed, the error is the answer
  let bad = feedS (kitty "a=T,f=32,s=20,v=40,i=14,m=1" c1) gterm
      (bad1, ev1) = feed (kitty "m=1" "!!!!") bad
      (bad2, ev2) = feed (kitty "m=0" c3) bad1
  check "vtgfx: a bad chunk is answered at the end"
    (null [ () | VtReply _ <- ev1 ] && [ r | VtReply r <- ev2 ] == ["\ESC_Gi=14;EINVAL:bad base64 data\ESC\\"]
     && null (placesOf bad2))
  check "vtgfx: after a bad transfer the next command is its own"
    (length (placesOf (feedS (kitty "a=T,f=32,s=1,v=1,i=15" px1) bad2)) == 1)
  check "vtgfx: a file transfer in chunks is refused at the end"
    ([ r | VtReply r <- snd (feed (kitty "m=0" "AAAA") (feedS (kitty "a=t,t=f,f=32,s=1,v=1,i=16,m=1" (b64 "/etc/passwd")) gterm)) ]
       == ["\ESC_Gi=16;EINVAL:unsupported transmission medium\ESC\\"])
  -- base64: every length round-trips; bad input is refused
  let bytesN n = BS.pack [ fromIntegral (i * 37 + 11) | i <- [0 .. n - 1 :: Int] ]
  check "vtgfx: base64 round trip at every length"
    (all (\n -> base64Decode (b64 (bytesN n)) == Just (bytesN n)) [0 .. 300])
  check "vtgfx: unpadded base64" (base64Decode "QUJDRA" == Just "ABCD" && base64Decode "QUI" == Just "AB")
  check "vtgfx: bad base64"
    (all ((== Nothing) . base64Decode) ["Q", "QUJ=D", "QU\nJD", "QU*D", "QUJDR"])
  -- formats
  let rgb = BS.concat (replicate 4 (BS.pack [10, 20, 30]))
      s24 = feedS (kitty "a=T,f=24,s=2,v=2,i=12" (b64 rgb)) gterm
  check "vtgfx: f=24" (case placesOf s24 of
    [(_, pl)] -> fmap viRGBA (vtImage s24 (vpImg pl)) == Just (BS.concat (replicate 4 (BS.pack [10, 20, 30, 255])))
    _ -> False)
  case encodePng 3 2 (listArray (0, 23) (concat (replicate 6 [0, 200, 0, 255]))) of
    Left _ -> check "vtgfx: PNG encodes" False
    Right png -> do
      let sp = feedS (kitty "a=T,f=100,i=13" (b64 png)) gterm
      check "vtgfx: f=100 (PNG)" (case placesOf sp of
        [(_, pl)] -> fmap (\i -> (viW i, viH i)) (vtImage sp (vpImg pl)) == Just (3, 2)
        _ -> False)
  check "vtgfx: f=100 that is not a PNG"
    (case repliesOf (kitty "a=T,f=100,i=13" (b64 "GIF89a....")) gterm of [r] -> "EBADPNG" `BS.isInfixOf` r; _ -> False)
  -- scrolling: the placement rides into the scrollback
  let sScroll = feedS (BS.concat (replicate 12 "\r\n")) s1
  check "vtgfx: a placement scrolls up with its text" (case placesOf sScroll of
    [] -> True   -- gone from the view (rows 0-1 scrolled 12 up)
    _ -> False)
  check "vtgfx: and is still in the scrollback" (case vtViewPlaces sScroll 12 of [(0, _)] -> True; _ -> False)
  -- alternate screen
  let sAlt = feedS ("\ESC[?1049h" <> kitty "a=T,f=32,s=20,v=40,i=14" red) gterm
  check "vtgfx: a placement on the alternate screen" (case placesOf sAlt of [(0, pl)] -> vpAlt pl; _ -> False)
  check "vtgfx: leaving the alternate screen drops it" (null (placesOf (feedS "\ESC[?1049l" sAlt)))
  check "vtgfx: the alternate screen's placement scrolls with it"
    (case placesOf (feedS "\ESC[3;1H\ESC[2S" (feedS "\ESC[3;1H" sAlt)) of
       [] -> True; _ -> False)
  let sAlt2 = feedS ("\ESC[?1049h\ESC[5;1H" <> kitty "a=T,f=32,s=20,v=40,i=14,C=1" red <> "\ESC[2S") gterm
  check "vtgfx: SU moves an alternate-screen placement up" (case placesOf sAlt2 of [(2, _)] -> True; _ -> False)
  let sReg = feedS ("\ESC[4;8r\ESC[5;1H" <> kitty "a=T,f=32,s=20,v=40,i=15,C=1" red <> "\ESC[8;1H\n") gterm
  check "vtgfx: a region scroll moves a primary placement in it" (case placesOf sReg of [(3, _)] -> True; _ -> False)
  check "vtgfx: RIS forgets everything" (null (placesOf (feedS "\ESCc" s6)) && isNothing (imageByKid' 9 (feedS "\ESCc" s6)))
  where
    imageByKid' k s = case [ () | Just _ <- [findKid k s] ] of [] -> Nothing; _ -> Just ()
    findKid k s = let probe = repliesOf (kitty ("a=p,i=" ++ show k ++ ",C=1") "") s
                  in if any ("OK" `BS.isInfixOf`) probe then Just () else Nothing

kittyGeometryTests :: (String -> Bool -> IO ()) -> IO ()
kittyGeometryTests check = do
  let spec = PlaceSpec 25 30 (0, 0, 0, 0) (0, 0) (0, 0) (10, 20)
  check "vtgfx: native size rounds up to cells" (placeBox spec == Just ((0, 0, 25, 30), (0, 0), (3, 2), False))
  check "vtgfx: offsets count" (fmap (\(_, o, b, _) -> (o, b)) (placeBox spec { psOff = (6, 15) }) == Just ((6, 15), (4, 3)))
  check "vtgfx: offsets are clamped into the cell" (fmap (\(_, o, _, _) -> o) (placeBox spec { psOff = (99, -4) }) == Just (9, 0))
  check "vtgfx: c and r stretch" (fmap (\(_, _, b, sc) -> (b, sc)) (placeBox spec { psBox = (5, 7) }) == Just ((5, 7), True))
  check "vtgfx: c alone keeps the aspect" (fmap (\(_, _, b, _) -> b) (placeBox spec { psBox = (5, 0) }) == Just (5, 3))
  check "vtgfx: a source rectangle is clamped" (fmap (\(s, _, _, _) -> s) (placeBox spec { psSrc = (20, 10, 100, 0) }) == Just (20, 10, 5, 20))
  check "vtgfx: an empty source is nothing" (isNothing (placeBox spec { psSrc = (25, 0, 0, 0) }))

sixelTests :: (String -> Bool -> IO ()) -> IO ()
sixelTests check = do
  -- 20 x 40 pixels = 2 x 2 cells
  let six = sixelOf 20 40 (solid 20 40 (0, 255, 0, 255))
      s1 = feedS ("ab" <> six) gterm
  check "vtgfx: a sixel picture is placed at the cursor" (case placesOf s1 of
    [(0, pl)] -> vpSixel pl && vpCol pl == 2 && vpCols pl == 2 && vpRows pl == 2
    _ -> False)
  check "vtgfx: the cursor ends below it at the left margin" (vtCursor s1 == Just (2, 0))
  check "vtgfx: its pixels" (case placesOf s1 of
    [(_, pl)] -> maybe False (\i -> viW i == 20 && viH i == 40 && BS.take 4 (viRGBA i) == BS.pack [0, 255, 0, 255])
                       (vtImage s1 (vpImg pl))
    _ -> False)
  check "vtgfx: sixel is ignored without pictures" (null (placesOf (feedS six (newVtScreen 100 10 40))))
  check "vtgfx: ?8452 leaves the cursor right of it" (vtCursor (feedS ("\ESC[?8452hab" <> six) gterm) == Just (1, 4))
  check "vtgfx: DECSDM puts it at the top left and leaves the cursor"
    (let s = feedS ("\ESC[?80h\ESC[5;5H" <> six) gterm
     in vtCursor s == Just (4, 4) && map fst (placesOf s) == [0] && map (vpCol . snd) (placesOf s) == [0])
  let s2 = feedS "\ESC[1;3HX" s1
  check "vtgfx: text over a sixel cell erases that cell" (case placesOf s2 of
    [(_, pl)] -> vpErased pl == IS.fromList [0]
    _ -> False)
  check "vtgfx: EL erases cells" (case placesOf (feedS "\ESC[2;1H\ESC[K" s1) of
    [(_, pl)] -> vpErased pl == IS.fromList [2, 3]
    _ -> False)
  check "vtgfx: erasing every cell removes the picture"
    (null (placesOf (feedS "\ESC[1;1H\ESC[K\ESC[2;1H\ESC[K" s1)))
  check "vtgfx: ED 2 removes it" (null (placesOf (feedS "\ESC[2J" s1)))
  let tall = sixelOf 10 (20 * 14) (solid 10 280 (9, 9, 9, 255))
      s3 = feedS tall gterm
  check "vtgfx: a tall sixel scrolls the screen" (vtCursor s3 == Just (9, 0) && case vtViewPlaces s3 5 of
    [(0, pl)] -> vpRows pl == 14
    _ -> False)
  check "vtgfx: a sixel that leaves the scrollback is dropped"
    (null (vtViewPlaces (feedS (BS.concat (replicate 200 "\n")) s3) 100))
  let transparent = BS.concat ["\ESCP0;1;0q\"1;1;4;6#1;2;100;0;0#1!4~\ESC\\"]
      st = feedS transparent gterm
  check "vtgfx: P2=1 is transparent where nothing is drawn" (case placesOf st of
    [(_, pl)] -> maybe False (\i -> viW i == 4 && viH i == 6 && BS.index (viRGBA i) 3 == 255) (vtImage st (vpImg pl))
    _ -> False)

oscTests :: (String -> Bool -> IO ()) -> IO ()
oscTests check = do
  let s = newVtScreen 100 5 20
  check "vtgfx: OSC 12 sets the cursor colour" (vtCursorColor (feedS "\ESC]12;#ff8000\a" s) == Just (255, 128, 0))
  check "vtgfx: OSC 12 rgb: form" (vtCursorColor (feedS "\ESC]12;rgb:00/80/ff\ESC\\" s) == Just (0, 128, 255))
  check "vtgfx: OSC 112 resets it" (isNothing (vtCursorColor (feedS "\ESC]12;#ff8000\a\ESC]112\a" s)))
  check "vtgfx: OSC 12 query reports it"
    (repliesOf "\ESC]12;?\a" (feedS "\ESC]12;#ff8000\a" s) == ["\ESC]12;rgb:ffff/8080/0000\a"])
  check "vtgfx: OSC 22 sets the pointer" (vtPointerShape (feedS "\ESC]22;pointer\a" s) == "pointer")
  check "vtgfx: OSC 22 refuses odd names" (vtPointerShape (feedS "\ESC]22;a b\a" s) == T.empty)
  check "vtgfx: OSC 22 empty resets" (vtPointerShape (feedS "\ESC]22;text\a\ESC]22;\a" s) == T.empty)

pieceTests :: (String -> Bool -> IO ()) -> IO ()
pieceTests check = do
  -- stretched over more cells than it has pixels: every cell has colour
  let up = feedS (kitty "a=T,f=32,s=1,v=1,i=30,c=40,r=20" (b64 (solid 1 1 (0, 0, 255, 255)))) gterm
  check "vtgfx: an upscaled picture fills its cells"
    (case placesOf up of
       [(_, p)] | Just img <- vtImage up (vpImg p) ->
         all (== (0xff, 0xff)) [ halfBlockAt img p i j | j <- [0, 7, 19], i <- [0, 13, 39] ]
       _ -> False)
  -- only the newest pictures up to twice the grid are drawn
  let full = "\ESC[H" <> BS.concat [ kitty ("a=p,i=30,C=1,q=2,c=10,r=6,p=" ++ show n) "" | n <- [1 .. 50 :: Int] ]
      many = feedS full up
      shown = drawnPlaces (6, 10) [ (vt, pl) | (vt, pl) <- placesOf many, vpPid pl > 0 ]
  check "vtgfx: drawn placements are cut at twice the grid"
    (length (placesOf many) == 51 && map (\(vt, pl) -> (vt, vpCol pl, vpPid pl)) shown == [(0, 0, 49), (0, 0, 50)])
  check "vtgfx: a placement out of the grid costs nothing"
    (length (drawnPlaces (6, 10) [ (100, pl) | (_, pl) <- placesOf many ]) == 51)
  let pl = VtPlace { vpKey = 1, vpImg = 1, vpPid = 0, vpAlt = False, vpLine = 0, vpCol = 2
                   , vpCols = 3, vpRows = 2, vpSrc = (0, 0, 25, 30), vpOff = (0, 0), vpScaled = False
                   , vpCell = (10, 20), vpZ = 0, vpSixel = True, vpErased = IS.empty }
  check "vtgfx: a whole placement is one native piece"
    (placePieces (10, 20) (10, 40) 1 pl == [GfxPiece 1 2 3 2 (0, 0, 25, 30) (0, 0) (25, 30) True])
  check "vtgfx: the grid clips it" (placePieces (10, 20) (10, 4) (-1) pl == [GfxPiece 0 2 2 1 (0, 20, 20, 10) (0, 0) (20, 10) True])
  check "vtgfx: an erased cell splits it"
    (placePieces (10, 20) (10, 40) 0 pl { vpErased = IS.fromList [1] }
       == [ GfxPiece 0 2 1 1 (0, 0, 10, 20) (0, 0) (10, 20) True
          , GfxPiece 0 4 1 1 (20, 0, 5, 20) (0, 0) (5, 20) True
          , GfxPiece 1 2 3 1 (0, 20, 25, 10) (0, 0) (25, 10) True ])
  check "vtgfx: another cell size scales a native piece"
    (placePieces (20, 40) (10, 40) 0 pl == [GfxPiece 0 2 3 2 (0, 0, 25, 30) (0, 0) (50, 60) False])
  let img = VtImg 1 0 0 2 1 (BS.pack [255, 0, 0, 255, 0, 0, 255, 255])
      out = cropScale img (GfxPiece 0 0 1 1 (0, 0, 2, 1) (0, 0) (2, 1) True) (2, 2)
  check "vtgfx: cropScale lays the source into the cells"
    (out == BS.pack ([255, 0, 0, 255, 0, 0, 255, 255] ++ replicate 8 0))

hostileTests :: (String -> Bool -> IO ()) -> IO ()
hostileTests check = do
  let streams =
        [ kitty "a=T,f=32,s=-5,v=3,i=1" "AAAA"
        , kitty "a=T,f=32,s=99999999999,v=99999999999,i=1" "AAAA"
        , kitty "a=T,f=32,s=1,v=1,i=1,c=999999,r=999999" (b64 (solid 1 1 (1, 1, 1, 1)))
        , kitty "a=T,f=32,s=1,v=1,i=1,x=-5,y=-5,w=-1,h=-1" (b64 (solid 1 1 (1, 1, 1, 1)))
        , kitty "a=T,f=32,s=2,v=2,o=z,i=1" "!!!!"
        , kitty "a=T,f=32,s=2,v=2,o=z,i=1" (b64 "not zlib at all")
        , kitty "a=T,f=100,i=1" (b64 "\137PNG\r\n\26\nbroken")
        , kitty "a=d,d=r,x=5,y=1" ""
        , kitty "a=p" ""
        , kitty "=====,,,;;;" "%%%"
        , kitty "a=T,m=1,i=4,f=32,s=1,v=1" "AA" <> "plain text in between" <> kitty "m=0" "AA"
        , "\ESCP9;9;9q\"0;0;0;0#99999;2;999;999;999!99999999~$-$-~\ESC\\"
        , "\ESCPq!2147483647~\ESC\\"
        , "\ESCP$q\ESC\\"
        , "\ESC]12;rgb:zz/zz/zz\a\ESC]22;" <> BS.replicate 5000 0x61 <> "\a"
        ]
  forM_ (zip [1 :: Int ..] streams) $ \(i, str) -> do
    r <- try (evaluate (let (s, es) = feed str gterm in length (placesOf s) + length es + length (vtScreenText s)))
    check ("vtgfx: hostile stream " ++ show i ++ " is harmless") (either (\(_ :: SomeException) -> False) (const True) r)
  -- many placements stay bounded
  let px = b64 (solid 1 1 (1, 1, 1, 255))
      many = feedS (kitty "a=t,f=32,s=1,v=1,i=1" px <> BS.concat (replicate 1500 (kitty "a=p,i=1,C=1" ""))) gterm
  check "vtgfx: placements are capped" (length (vtViewPlaces many 0) <= maxPlacements)
  -- the store is bounded by bytes: 7 pictures of 4096 x 1024 (16 MiB each)
  let bigPx = b64 (solid 4096 1024 (1, 1, 1, 255))
      st = foldl' (\s k -> feedS (kitty ("a=t,f=32,s=4096,v=1024,i=" ++ show k) bigPx) s) gterm [1 .. 7 :: Int]
      kept = length [ () | k <- [1 .. 7 :: Int], any ("OK" `BS.isInfixOf`) (repliesOf (kitty ("a=p,i=" ++ show k ++ ",C=1") "") st) ]
  check "vtgfx: the store drops the oldest pictures past its budget" (kept == maxStoreBytes `div` (4096 * 1024 * 4))
  check "vtgfx: the newest picture survives" (any ("OK" `BS.isInfixOf`) (repliesOf (kitty "a=p,i=7,C=1" "") st))
