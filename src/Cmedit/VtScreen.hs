-- STUB (plan 0046): replaced by the leaf package at merge.
{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Placeholder for the terminal emulator's screen (package VT). Just enough
-- to show a shell prompt in the panel while the hub is built: printable
-- text, CR/LF/BS/TAB, a few CSI cursor and erase forms, OSC 0/2 titles, and
-- everything else skipped. The export list is the contract's
-- (docs/plans/incomplete/0046-contracts.md); the whole file is overwritten
-- when the real package is merged.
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
  ) where

import qualified Data.ByteString as BS
import Data.Char (isDigit)
import Data.Foldable (toList)
import Data.Sequence (Seq, (|>))
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.Encoding.Error as TEE

import Cmedit.TermTypes
import Cmedit.Types

data Parse = PGround | PEsc | PCsi !String | POsc !String | POscEsc !String
  deriving (Show)

data VtScreen = VtScreen
  { vsCap     :: !Int
  , vsRows    :: !Int
  , vsCols    :: !Int
  , vsSb      :: !(Seq Text)
  , vsFirst   :: !Int
  , vsScreen  :: !(Seq (Seq Char))
  , vsRow     :: !Int
  , vsCol     :: !Int
  , vsTitle   :: !Text
  , vsParse   :: !Parse
  , vsPending :: !BS.ByteString
  } deriving (Show)

newVtScreen :: Int -> Int -> Int -> VtScreen
newVtScreen cap rows cols =
  let r = clampDim rows; c = clampDim cols
  in VtScreen (max 0 cap) r c Seq.empty 0 (Seq.replicate r (blankRow c)) 0 0 T.empty PGround BS.empty

clampDim :: Int -> Int
clampDim = max 1 . min 1000

blankRow :: Int -> Seq Char
blankRow c = Seq.replicate c ' '

feed :: BS.ByteString -> VtScreen -> (VtScreen, [VtEvent])
feed bs s0 =
  let buf = vsPending s0 <> bs
      cut = completePrefix buf
      (now, later) = BS.splitAt cut buf
      txt = TE.decodeUtf8With TEE.lenientDecode now
      (s1, evs) = T.foldl' step (s0 { vsPending = BS.copy later }, []) txt
  in (s1, reverse evs)

-- Length of the prefix that ends on a whole UTF-8 sequence.
completePrefix :: BS.ByteString -> Int
completePrefix b = go (BS.length b) (min 3 (BS.length b))
  where
    go n 0 = n
    go n k =
      let i = BS.length b - k
          w = BS.index b i
          need | w >= 0xF0 = 4 | w >= 0xE0 = 3 | w >= 0xC0 = 2 | otherwise = 0
      in if need > k then i else go n (k - 1)

step :: (VtScreen, [VtEvent]) -> Char -> (VtScreen, [VtEvent])
step (s, evs) ch = case vsParse s of
  PGround -> case ch of
    '\ESC' -> (s { vsParse = PEsc }, evs)
    '\r'   -> (s { vsCol = 0 }, evs)
    '\n'   -> (lineFeed s, evs)
    '\b'   -> (s { vsCol = max 0 (vsCol s - 1) }, evs)
    '\t'   -> (s { vsCol = min (vsCols s - 1) ((vsCol s `div` 8 + 1) * 8) }, evs)
    '\a'   -> (s, VtBell : evs)
    _ | ch < ' ' || ch == '\DEL' -> (s, evs)
      | otherwise -> (putChar' ch s, evs)
  PEsc -> case ch of
    '[' -> (s { vsParse = PCsi "" }, evs)
    ']' -> (s { vsParse = POsc "" }, evs)
    _   -> (s { vsParse = PGround }, evs)
  PCsi acc
    | ch >= '@' && ch <= '~' -> csi (reverse acc) ch (s { vsParse = PGround }) evs
    | length acc > 64 -> (s { vsParse = PGround }, evs)
    | otherwise -> (s { vsParse = PCsi (ch : acc) }, evs)
  POsc acc
    | ch == '\a' -> osc (reverse acc) (s { vsParse = PGround }) evs
    | ch == '\ESC' -> (s { vsParse = POscEsc acc }, evs)
    | length acc > 4096 -> (s { vsParse = PGround }, evs)
    | otherwise -> (s { vsParse = POsc (ch : acc) }, evs)
  POscEsc acc -> osc (reverse acc) (s { vsParse = PGround }) evs

osc :: String -> VtScreen -> [VtEvent] -> (VtScreen, [VtEvent])
osc body s evs = case break (== ';') body of
  (n, ';' : t) | n `elem` ["0", "2"] -> (s { vsTitle = T.pack t }, VtTitle (T.pack t) : evs)
  _ -> (s, evs)

csi :: String -> Char -> VtScreen -> [VtEvent] -> (VtScreen, [VtEvent])
csi body final s evs =
  let private = take 1 body == "?"
      ps = map (\p -> if null p || not (all isDigit p) then 0 else read (take 5 p)) (splitOn (filter (/= '?') body))
      p1 d = case ps of (x : _) | x > 0 -> x; _ -> d
      p2 d = case ps of (_ : x : _) | x > 0 -> x; _ -> d
  in if private then (s, evs) else case final of
    'A' -> (s { vsRow = max 0 (vsRow s - p1 1) }, evs)
    'B' -> (s { vsRow = min (vsRows s - 1) (vsRow s + p1 1) }, evs)
    'C' -> (s { vsCol = min (vsCols s - 1) (vsCol s + p1 1) }, evs)
    'D' -> (s { vsCol = max 0 (vsCol s - p1 1) }, evs)
    'G' -> (s { vsCol = min (vsCols s - 1) (p1 1 - 1) }, evs)
    'H' -> (s { vsRow = min (vsRows s - 1) (p1 1 - 1), vsCol = min (vsCols s - 1) (p2 1 - 1) }, evs)
    'f' -> (s { vsRow = min (vsRows s - 1) (p1 1 - 1), vsCol = min (vsCols s - 1) (p2 1 - 1) }, evs)
    'K' -> (eraseLine (case ps of (x : _) -> x; _ -> 0) s, evs)
    'J' -> (eraseDisplay (case ps of (x : _) -> x; _ -> 0) s, evs)
    'c' -> (s, VtReply "\ESC[?62;22c" : evs)
    'n' | p1 0 == 6 -> (s, VtReply (TE.encodeUtf8 (T.pack ("\ESC[" ++ show (vsRow s + 1) ++ ";" ++ show (vsCol s + 1) ++ "R"))) : evs)
    _   -> (s, evs)

splitOn :: String -> [String]
splitOn str = case break (== ';') str of
  (a, ';' : rest) -> a : splitOn rest
  (a, _)          -> [a]

putChar' :: Char -> VtScreen -> VtScreen
putChar' ch s0 =
  let s = if vsCol s0 >= vsCols s0 then (lineFeed s0) { vsCol = 0 } else s0
      row = Seq.index (vsScreen s) (vsRow s)
      row' = Seq.update (vsCol s) ch row
  in s { vsScreen = Seq.update (vsRow s) row' (vsScreen s), vsCol = vsCol s + 1 }

lineFeed :: VtScreen -> VtScreen
lineFeed s
  | vsRow s < vsRows s - 1 = s { vsRow = vsRow s + 1 }
  | otherwise =
      let top = T.copy (T.stripEnd (T.pack (toList (Seq.index (vsScreen s) 0))))
          sb = vsSb s |> top
          over = Seq.length sb - vsCap s
          (sb', first') = if over > 0 then (Seq.drop over sb, vsFirst s + over) else (sb, vsFirst s)
      in s { vsSb = sb', vsFirst = first'
           , vsScreen = Seq.drop 1 (vsScreen s) |> blankRow (vsCols s) }

eraseLine :: Int -> VtScreen -> VtScreen
eraseLine mode s =
  let row = Seq.index (vsScreen s) (vsRow s)
      c = vsCol s
      row' = case mode of
        0 -> Seq.take c row <> Seq.replicate (vsCols s - c) ' '
        1 -> Seq.replicate (c + 1) ' ' <> Seq.drop (c + 1) row
        _ -> blankRow (vsCols s)
  in s { vsScreen = Seq.update (vsRow s) (Seq.take (vsCols s) row') (vsScreen s) }

eraseDisplay :: Int -> VtScreen -> VtScreen
eraseDisplay mode s = case mode of
  0 -> let s1 = eraseLine 0 s
       in s1 { vsScreen = Seq.mapWithIndex (\i r -> if i > vsRow s then blankRow (vsCols s) else r) (vsScreen s1) }
  3 -> s { vsSb = Seq.empty, vsFirst = vsFirst s + Seq.length (vsSb s) }
  _ -> s { vsScreen = Seq.replicate (vsRows s) (blankRow (vsCols s)) }

resizeVt :: Int -> Int -> VtScreen -> VtScreen
resizeVt rows cols s =
  let r = clampDim rows; c = clampDim cols
      fit row = Seq.take c (row <> blankRow c)
      scr0 = fmap fit (vsScreen s)
      -- rows that no longer fit go to the scrollback, from the top
      extra = max 0 (min (vsRow s + 1 - r) (Seq.length scr0 - r))
      pushed = fmap (T.stripEnd . T.pack . toList) (Seq.take extra scr0)
      scr1 = Seq.drop extra scr0
      scr = Seq.take r (scr1 <> Seq.replicate (max 0 (r - Seq.length scr1)) (blankRow c))
      sb = vsSb s <> pushed
      over = max 0 (Seq.length sb - vsCap s)
  in s { vsRows = r, vsCols = c, vsScreen = scr
       , vsSb = Seq.drop over sb, vsFirst = vsFirst s + over
       , vsRow = max 0 (min (r - 1) (vsRow s - extra)), vsCol = min (c - 1) (vsCol s) }

vtSize :: VtScreen -> (Int, Int)
vtSize s = (vsRows s, vsCols s)

vtModes :: VtScreen -> VtModes
vtModes _ = defaultVtModes

vtCursor :: VtScreen -> Maybe (Int, Int)
vtCursor s = Just (vsRow s, min (vsCols s - 1) (vsCol s))

vtCursorShape :: VtScreen -> (CursorShape, Bool)
vtCursorShape _ = (CursorBlock, False)

vtTitle :: VtScreen -> Text
vtTitle = vsTitle

vtSyncHeld :: VtScreen -> Bool
vtSyncHeld _ = False

vtAltActive :: VtScreen -> Bool
vtAltActive _ = False

vtFirstAbs :: VtScreen -> Int
vtFirstAbs = vsFirst

vtScrollbackLen :: VtScreen -> Int
vtScrollbackLen = Seq.length . vsSb

vtLineCount :: VtScreen -> Int
vtLineCount s = vtScrollbackLen s + vsRows s

vtViewCells :: VtScreen -> Int -> Int -> [Cell]
vtViewCells s offset row =
  let k = max 0 (min (vtScrollbackLen s) offset)
      i = vtScrollbackLen s - k + row          -- index into scrollback ++ screen
      chars | i < 0 = ""
            | i < vtScrollbackLen s = T.unpack (Seq.index (vsSb s) i)
            | i - vtScrollbackLen s < vsRows s = toList (Seq.index (vsScreen s) (i - vtScrollbackLen s))
            | otherwise = ""
  in take (vsCols s) (map (\c -> Cell c defaultStyle) chars ++ repeat (Cell ' ' defaultStyle))

lineAt :: VtScreen -> Int -> Maybe Text
lineAt s absL =
  let i = absL - vsFirst s
  in if i < 0 then Nothing
     else if i < vtScrollbackLen s then Just (Seq.index (vsSb s) i)
     else if i - vtScrollbackLen s < vsRows s
       then Just (T.stripEnd (T.pack (toList (Seq.index (vsScreen s) (i - vtScrollbackLen s)))))
     else Nothing

vtLineText :: VtScreen -> Int -> Maybe (Text, Bool)
vtLineText s l = fmap (\t -> (t, False)) (lineAt s l)

vtTextRange :: VtScreen -> (Int, Int) -> (Int, Int) -> Text
vtTextRange s (l0, c0) (l1, c1)
  | (l1, c1) <= (l0, c0) = T.empty
  | l0 == l1 = maybe T.empty (T.take (c1 - c0) . T.drop c0) (lineAt s l0)
  | otherwise =
      let first = maybe T.empty (T.drop c0) (lineAt s l0)
          mids = [ maybe T.empty id (lineAt s l) | l <- [l0 + 1 .. l1 - 1] ]
          lastL = maybe T.empty (T.take c1) (lineAt s l1)
      in T.intercalate "\n" (first : mids ++ [lastL])

vtAllText :: VtScreen -> Text
vtAllText s = T.intercalate "\n" [ t | l <- [vsFirst s .. vsFirst s + vtLineCount s - 1], Just t <- [lineAt s l] ]
