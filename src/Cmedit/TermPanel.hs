{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The integrated terminal panel's model (plan 0046): which terminals exist,
-- which one shows, how tall the panel is, what is selected and how far back
-- each one is scrolled. Pure; the hub ("Cmedit.EditorTerm") drives it and
-- the driver owns the pseudo-terminals the 'Terminal's stand for.
--
-- The panel is global UI state like the explorer: it lives in 'edTerm' and
-- never goes through 'captureDoc' / 'restoreDoc'. Everything that can grow
-- is bounded: terminals ('maxTerminals'), scrollback (the emulator's cap,
-- 'clampScrollback'), command blocks ('maxBlocks', via 'pushHist').
--
-- Positions in a terminal's text are /absolute lines/ (see
-- "Cmedit.VtScreen": every line that ever reached the primary screen keeps
-- its number) and cell columns, so a selection stays on the text it covers
-- while output scrolls it away.
module Cmedit.TermPanel
  ( -- * The panel
    TermPanel(..)
  , emptyPanel
  , PanelDrag(..)
  , maxTerminals
  , minPanelRows
  , minDocRows
  , panelRows
  , panelWantsRows
    -- * Terminals
  , Terminal(..)
  , TermStatus(..)
  , CmdBlock(..)
  , maxBlocks
  , pushBlock
  , defaultScrollback
  , clampScrollback
  , mkTerminal
  , termAlive
  , termDead
  , activeTerm
  , termById
  , termIndex
  , termCount
  , mapTermId
  , mapActive
  , addTerminal
  , removeTerminalId
  , cycleActive
  , setActiveIx
    -- * Emulator plumbing
  , feedTerm
  , gridSize
  , liveTop
  , viewLine
  , maxScroll
  , scrollBy
  , snapLive
    -- * Selection
  , TermSel(..)
  , SelMode(..)
  , selStart
  , selExtend
  , selBounds
  , selText
  , selSpanOn
    -- * The header row
  , HeaderItem(..)
  , HeaderSeg(..)
  , TabInfo(..)
  , headerLayout
  , headerHit
  , tabInfos
  , statusBadge
    -- * The toggle key
  , keySpecMatches
  , keySpecLegacyNul
  , keySpecLabel
  , keySpecShort
  , keySpecKey
  ) where

import Data.Char (isAlphaNum)
import Data.Foldable (toList)
import Data.Maybe (fromMaybe, listToMaybe)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.ByteString as BS

import Cmedit.ConfigFile (KeySpec(..))
import Cmedit.History (pushHist)
import Cmedit.TermCouple (CmdBlock(..), PanelCouple, emptyCouple)
import Cmedit.TermStats (TermStats, emptyStats)
import Cmedit.TermTypes
import Cmedit.Types
import Cmedit.VtScreen
import Cmedit.Width (charWidth, strCells, takeCells)

------------------------------------------------------------------------------
-- The panel

-- | A mouse gesture the panel owns until the button comes up.
data PanelDrag
  = DragEdge !Int   -- ^ Resizing by the header: the row the press was on, relative to the panel's top.
  | DragSelect      -- ^ Extending the active terminal's selection.
  | DragBar         -- ^ Dragging the scroll bar's thumb.
  deriving (Eq, Show)

data TermPanel = TermPanel
  { tpVisible :: !Bool            -- ^ The panel shows (the terminals live on while it is hidden).
  , tpFocused :: !Bool
    -- ^ The panel is where keys go when no menu, dialog or popup holds
    -- them: 'FTerm' and every overlay raised from it return here. Derived
    -- from 'edFocus' after each key ('Cmedit.EditorTerm.syncTermFocus').
  , tpHeight  :: !(Maybe Int)     -- ^ Rows (header included) the user dragged it to; 'Nothing' = the @terminal-height@ fraction.
  , tpMax     :: !Bool            -- ^ Maximised: every row but 'minDocRows'.
  , tpTerms   :: !(Seq Terminal)  -- ^ The tabs, in order; at most 'maxTerminals'.
  , tpActive  :: !Int             -- ^ Index into 'tpTerms' of the one showing.
  , tpNextId  :: !Int             -- ^ Next terminal id (ids are never reused, so a late message for a closed one is dropped).
  , tpDrag    :: !(Maybe PanelDrag)
  , tpPendingClose :: !(Maybe Int)  -- ^ The terminal a "close anyway?" prompt is about.
  , tpAvailable :: !Bool
    -- ^ This platform has pseudo-terminals ('ptySupported', set by the
    -- driver at startup). Without them the panel's entries are pruned and
    -- only the host split is offered.
  , tpCouple :: !PanelCouple
    -- ^ The coupling to the editor (phase H2): link hover, errors from
    -- output, @cmedit --wait@ clients, rerun on save.
  } deriving (Show)

emptyPanel :: TermPanel
emptyPanel = TermPanel False False Nothing False Seq.empty 0 1 Nothing Nothing True emptyCouple

-- | Bound on open terminals (tabs).
maxTerminals :: Int
maxTerminals = 9

-- | The smallest panel worth drawing: the header and two rows of output.
minPanelRows :: Int
minPanelRows = 3

-- | Rows the document area keeps whatever the panel does (maximised too).
minDocRows :: Int
minDocRows = 3

-- | The panel's rows (header included) out of @avail@ rows shared with the
-- document area (everything between the menu bar and the status bar), for
-- a @terminal-height@ fraction. 0 when hidden or when the window is too
-- short for both a document and a panel.
panelRows :: Double -> Int -> TermPanel -> Int
panelRows frac avail tp
  | not (tpVisible tp) = 0
  | room < minPanelRows = 0
  | tpMax tp = room
  | otherwise = max minPanelRows (min room (panelWantsRows frac avail tp))
  where room = avail - minDocRows

-- | The height the panel asks for before clamping.
panelWantsRows :: Double -> Int -> TermPanel -> Int
panelWantsRows frac avail tp =
  fromMaybe (round (max 0.05 (min 0.95 frac) * fromIntegral avail)) (tpHeight tp)

------------------------------------------------------------------------------
-- Terminals

data TermStatus
  = TSStarting          -- ^ Spawn asked for; the driver has not answered.
  | TSRunning !Int      -- ^ The shell's pid.
  | TSExited !Int       -- ^ Exit status (128+n for signal n).
  | TSFailed !Text      -- ^ The spawn failed: why.
  deriving (Eq, Show)

-- | Bound on remembered command blocks per terminal (newest first).
maxBlocks :: Int
maxBlocks = 2000

data Terminal = Terminal
  { tmId       :: !Int
  , tmShell    :: !FilePath       -- ^ The program run (shown until the child sets a title).
  , tmCwd      :: !FilePath       -- ^ Where it started (OSC 7 moves it in H2).
  , tmTitle    :: !Text           -- ^ The child's title (OSC 0/2), empty until it sets one.
  , tmScreen   :: !VtScreen
  , tmScroll   :: !Int            -- ^ Lines scrolled back from the live screen (0 = live).
  , tmSel      :: !(Maybe TermSel)
  , tmStatus   :: !TermStatus
  , tmStats    :: !TermStats      -- ^ Process statistics (phase H3).
  , tmBlocks   :: !(Seq CmdBlock) -- ^ Command blocks, newest first, at most 'maxBlocks' (phase H2).
  , tmActivity :: !Bool           -- ^ Output arrived while this tab was not showing.
  , tmCwdOsc   :: !Bool           -- ^ 'tmCwd' came from the shell (OSC 7), so it follows @cd@ (phase H2).
  , tmInteg    :: !Bool           -- ^ Its shell loaded the shell integration (marks its commands; phase H2).
  }

-- The emulator and statistics have no Show of their own to promise.
instance Show Terminal where
  show t = "Terminal " ++ show (tmId t) ++ " " ++ show (tmShell t) ++ " " ++ show (tmStatus t)

-- | Default scrollback (lines), and its bounds.
defaultScrollback :: Int
defaultScrollback = 10000

clampScrollback :: Int -> Int
clampScrollback = max 100 . min 100000

-- | A fresh terminal (not yet spawned) with a grid of @(rows, cols)@.
mkTerminal :: Int -> Int -> FilePath -> FilePath -> (Int, Int) -> Terminal
mkTerminal tid cap shell cwd (rows, cols) = Terminal
  { tmId = tid, tmShell = shell, tmCwd = cwd, tmTitle = T.empty
  , tmScreen = newVtScreen (clampScrollback cap) (max 1 rows) (max 1 cols)
  , tmScroll = 0, tmSel = Nothing, tmStatus = TSStarting
  , tmStats = emptyStats 200, tmBlocks = Seq.empty, tmActivity = False, tmCwdOsc = False, tmInteg = False }

termAlive :: Terminal -> Bool
termAlive t = case tmStatus t of
  TSStarting  -> True
  TSRunning _ -> True
  _           -> False

termDead :: Terminal -> Bool
termDead = not . termAlive

activeTerm :: TermPanel -> Maybe Terminal
activeTerm tp = Seq.lookup (tpActive tp) (tpTerms tp)

termIndex :: Int -> TermPanel -> Maybe Int
termIndex tid tp = Seq.findIndexL ((== tid) . tmId) (tpTerms tp)

termById :: Int -> TermPanel -> Maybe Terminal
termById tid tp = termIndex tid tp >>= \i -> Seq.lookup i (tpTerms tp)

termCount :: TermPanel -> Int
termCount = Seq.length . tpTerms

mapTermId :: Int -> (Terminal -> Terminal) -> TermPanel -> TermPanel
mapTermId tid f tp = case termIndex tid tp of
  Just i  -> tp { tpTerms = Seq.adjust' f i (tpTerms tp) }
  Nothing -> tp

mapActive :: (Terminal -> Terminal) -> TermPanel -> TermPanel
mapActive f tp = tp { tpTerms = Seq.adjust' f (tpActive tp) (tpTerms tp) }

-- | Append a terminal and make it the active one ('Nothing' at the cap).
addTerminal :: Terminal -> TermPanel -> Maybe TermPanel
addTerminal t tp
  | termCount tp >= maxTerminals = Nothing
  | otherwise = Just tp { tpTerms = tpTerms tp Seq.|> t, tpActive = termCount tp
                        , tpNextId = max (tpNextId tp) (tmId t + 1) }

-- | Drop a terminal; the active index follows the tab that was showing (or
-- the neighbour that takes the closed one's place).
removeTerminalId :: Int -> TermPanel -> TermPanel
removeTerminalId tid tp = case termIndex tid tp of
  Nothing -> tp
  Just i ->
    let ts = Seq.deleteAt i (tpTerms tp)
        a | i < tpActive tp = tpActive tp - 1
          | otherwise       = tpActive tp
    in tp { tpTerms = ts, tpActive = max 0 (min (Seq.length ts - 1) a), tpDrag = Nothing }

cycleActive :: Int -> TermPanel -> TermPanel
cycleActive d tp
  | n <= 1 = tp
  | otherwise = setActiveIx ((tpActive tp + d) `mod` n) tp
  where n = termCount tp

setActiveIx :: Int -> TermPanel -> TermPanel
setActiveIx i tp
  | i < 0 || i >= termCount tp = tp
  | otherwise = (mapActive (\t -> t { tmActivity = False }) tp { tpActive = i }) { tpDrag = Nothing }

------------------------------------------------------------------------------
-- Emulator plumbing

-- | Feed child output to a terminal. A terminal scrolled back stays on the
-- text it shows (its offset grows with the lines pushed into the
-- scrollback); one not showing is marked as having activity.
feedTerm :: Bool -> BS.ByteString -> Terminal -> (Terminal, [VtEvent])
feedTerm showing bytes t =
  let s0 = tmScreen t
      (s1, evs) = feed bytes s0
      grown = liveTop s1 - liveTop s0
      scroll | tmScroll t > 0 = max 0 (min (vtScrollbackLen s1) (tmScroll t + grown))
             | otherwise = 0
      title = case [ x | VtTitle x <- evs ] of
                [] -> tmTitle t
                xs -> T.copy (last xs)
  in (t { tmScreen = s1, tmScroll = scroll, tmTitle = title
        , tmActivity = tmActivity t || not showing }, evs)

-- | The absolute line of the live screen's top row.
liveTop :: VtScreen -> Int
liveTop s = vtFirstAbs s + vtScrollbackLen s

-- | The terminal's grid, (rows, cols).
gridSize :: Terminal -> (Int, Int)
gridSize = vtSize . tmScreen

-- | How far back the view can scroll (nothing on the alternate screen,
-- which has no scrollback).
maxScroll :: Terminal -> Int
maxScroll t
  | vtAltActive (tmScreen t) = 0
  | otherwise = vtScrollbackLen (tmScreen t)

-- | The absolute line a view row shows.
viewLine :: Terminal -> Int -> Int
viewLine t r = liveTop (tmScreen t) - min (maxScroll t) (tmScroll t) + r

scrollBy :: Int -> Terminal -> Terminal
scrollBy d t = t { tmScroll = max 0 (min (maxScroll t) (tmScroll t + d)) }

snapLive :: Terminal -> Terminal
snapLive t = t { tmScroll = 0 }

------------------------------------------------------------------------------
-- Selection

data SelMode = SelChar | SelWord | SelLine
  deriving (Eq, Show)

-- | A selection between two (absolute line, cell column) points, as the
-- mouse made it: the anchor stays, the head follows the pointer.
data TermSel = TermSel
  { tsAnchor :: !(Int, Int)
  , tsHead   :: !(Int, Int)
  , tsMode   :: !SelMode
  } deriving (Eq, Show)

selStart :: SelMode -> (Int, Int) -> TermSel
selStart m p = TermSel p p m

selExtend :: (Int, Int) -> TermSel -> TermSel
selExtend p s = s { tsHead = p }

-- | The selected range: start inclusive, end exclusive, both (line, cell),
-- widened to words or whole lines by the mode. 'Nothing' for an empty
-- character selection (a click without a drag).
selBounds :: VtScreen -> TermSel -> Maybe ((Int, Int), (Int, Int))
selBounds s sel =
  let (a, b) = (min (tsAnchor sel) (tsHead sel), max (tsAnchor sel) (tsHead sel))
      (_, cols) = vtSize s
  in case tsMode sel of
       -- both end cells count, whichever way the drag went
       SelChar | a == b -> Nothing
               | otherwise -> Just (a, (fst b, snd b + 1))
       SelLine -> Just ((fst a, 0), (fst b, max cols (lineCells (fst b))))
       SelWord ->
         let (l0, c0) = a; (l1, c1) = b
         in Just ((l0, wordStart l0 c0), (l1, wordEnd l1 c1))
  where
    lineCells l = maybe 0 (strCells . T.unpack . fst) (vtLineText s l)
    cellsOf l = maybe [] (cellChars . T.unpack . fst) (vtLineText s l)
    isWordCh c = isAlphaNum c || c `elem` ("_-./~:@%+=" :: String)
    wordStart l c =
      let cs = cellsOf l
      in case drop c cs of
           (x : _) | isWordCh x -> c - length (takeWhile isWordCh (reverse (take c cs)))
           _ -> c
    wordEnd l c =
      let cs = cellsOf l
      in case drop c cs of
           (x : _) | isWordCh x -> c + length (takeWhile isWordCh (drop c cs))
           _ -> c + 1

-- One entry per cell: a wide glyph fills its second cell with a marker
-- that is never a word character.
cellChars :: String -> [Char]
cellChars = concatMap (\c -> if charWidth c == 2 then [c, '\0'] else [c])

-- | The selected text (soft wraps joined, hard breaks as newlines).
selText :: VtScreen -> TermSel -> Maybe Text
selText s sel = do
  (a, b) <- selBounds s sel
  let t = vtTextRange s a b
  if T.null t then Nothing else Just (T.copy t)

-- | The cells of absolute line @l@ the selection covers: @(from, to)@,
-- @to@ exclusive and clipped to @cols@.
selSpanOn :: Int -> Int -> ((Int, Int), (Int, Int)) -> Maybe (Int, Int)
selSpanOn cols l ((l0, c0), (l1, c1))
  | l < l0 || l > l1 = Nothing
  | otherwise =
      let from = if l == l0 then c0 else 0
          to   = if l == l1 then c1 else cols
          to'  = min cols to
      in if to' > from then Just (max 0 from, to') else Nothing

------------------------------------------------------------------------------
-- The header row

-- | What a header cell does when clicked.
data HeaderItem
  = HTab !Int      -- ^ Show this terminal (index into 'tpTerms').
  | HNew           -- ^ A new terminal.
  | HMax           -- ^ Maximise / restore.
  | HHide          -- ^ Hide the panel.
  | HClose         -- ^ Close the active terminal.
  | HKey           -- ^ The toggle key's hint (a click is the key).
  | HInfo          -- ^ The active terminal's title or directory (inert: a press here drags the edge).
  deriving (Eq, Show)

-- | One drawn span of the header: first column, text, what it is.
data HeaderSeg = HeaderSeg
  { hsCol  :: !Int
  , hsText :: !String
  , hsItem :: !HeaderItem
  } deriving (Eq, Show)

-- | What a tab says about its terminal.
data TabInfo = TabInfo
  { tiLabel    :: !String
  , tiBadge    :: !String   -- ^ "[exited 1]", "[failed]" or "".
  , tiActivity :: !Bool
  } deriving (Eq, Show)

tabInfos :: TermPanel -> [TabInfo]
tabInfos tp = [ TabInfo (label t) (statusBadge (tmStatus t)) (tmActivity t) | t <- toList (tpTerms tp) ]
  where
    label t | not (T.null (tmTitle t)) = T.unpack (tmTitle t)
            | otherwise = baseName (tmShell t)
    baseName = reverse . takeWhile (/= '/') . reverse

statusBadge :: TermStatus -> String
statusBadge st = case st of
  TSExited n -> "[exited " ++ show n ++ "]"
  TSFailed _ -> "[failed]"
  _          -> ""

-- | Lay the header out on a row @width@ cells wide: the tabs from the left
-- (numbered once there is more than one), the active terminal's info after
-- them, and at the right the toggle key's hint and the buttons
-- @+@ (new), @▴@/@▾@ (maximise/restore), @–@ (hide) and @✕@ (close the
-- terminal). The renderer draws exactly these segments and 'headerHit'
-- presses exactly these, like the hint bar.
headerLayout :: Int -> Int -> [TabInfo] -> String -> String -> Bool -> [HeaderSeg]
headerLayout width active tabs info keyHint maxed =
  let buttons = [ (" + ", HNew), (if maxed then " \x25BE " else " \x25B4 ", HMax)
                , (" \x2013 ", HHide), (" \x2715 ", HClose) ]
      btnW = sum (map (strCells . fst) buttons)
      keyW = if null keyHint then 0 else strCells keyHint + 2
      rightW = btnW + keyW
      -- the right-hand block only when there is room for it and one tab
      showRight = width - rightW >= 8
      leftEnd = if showRight then width - rightW else width
      n = length tabs
      perTab = max 4 ((leftEnd - 1) `div` max 1 n - 1)
      tabText i ti =
        let num = if n > 1 then show (i + 1) ++ ":" else ""
            dot = if tiActivity ti && i /= active then "\x2022" else ""
            badge = if null (tiBadge ti) then "" else ' ' : tiBadge ti
            body = takeCells (max 1 (perTab - 2 - strCells num - strCells badge - strCells dot)) (tiLabel ti)
        in " " ++ num ++ body ++ badge ++ dot ++ " "
      placeTabs _ [] = []
      placeTabs col ((i, ti) : rest)
        | col >= leftEnd = []
        | otherwise =
            let t = takeCells (leftEnd - col) (tabText i ti)
            in HeaderSeg col t (HTab i) : placeTabs (col + strCells t) rest
      tabSegs = placeTabs 0 (zip [0 ..] tabs)
      afterTabs = case reverse tabSegs of
                    (s : _) -> hsCol s + strCells (hsText s)
                    []      -> 0
      infoW = leftEnd - afterTabs - 2
      infoSeg = [ HeaderSeg (afterTabs + 1) (takeCells infoW info) HInfo | infoW >= 4, not (null info) ]
      keySeg = [ HeaderSeg leftEnd (" " ++ keyHint ++ " ") HKey | showRight, keyW > 0 ]
      placeBtns _ [] = []
      placeBtns col ((t, it) : rest) = HeaderSeg col t it : placeBtns (col + strCells t) rest
      btnSegs = if showRight then placeBtns (leftEnd + keyW) buttons else []
  in tabSegs ++ infoSeg ++ keySeg ++ btnSegs

-- | The header item under column @col@, if any.
headerHit :: [HeaderSeg] -> Int -> Maybe HeaderItem
headerHit segs col =
  listToMaybe [ hsItem s | s <- segs, col >= hsCol s, col < hsCol s + strCells (hsText s) ]

------------------------------------------------------------------------------
-- The toggle key (@terminal-key@)

-- | Does a key press the configured toggle?
keySpecMatches :: KeySpec -> Key -> Bool
keySpecMatches spec k = case (spec, k) of
  (KSCtrl c, KCtrlChar c')           -> c == c'
  (KSCtrlShift c, KCtrlShiftChar c') -> c == c'
  (KSAlt c, KAltChar c')             -> c == c'
  (KSFn n s, KFn n' m)               -> n == n' && modShift m == s && not (modCtrl m) && not (modAlt m)
  _ -> False

-- | A terminal without the kitty keyboard protocol sends the same byte
-- (NUL, which the input parser reads as Ctrl+Space) for Ctrl+`, Ctrl+@,
-- Ctrl+2 and Ctrl+Space. When the toggle is one of those, NUL may stand for
-- it (the hub decides where; see 'Cmedit.EditorTerm.isTermToggle').
keySpecLegacyNul :: KeySpec -> Bool
keySpecLegacyNul (KSCtrl c) = c `elem` ("`@2 " :: String)
keySpecLegacyNul _ = False

-- | "Ctrl+`", for menus and the manual.
keySpecLabel :: KeySpec -> String
keySpecLabel spec = case spec of
  KSCtrl c      -> "Ctrl+" ++ name c
  KSCtrlShift c -> "Ctrl+Shift+" ++ name c
  KSAlt c       -> "Alt+" ++ name c
  KSFn n s      -> (if s then "Shift+" else "") ++ "F" ++ show n
  where name ' ' = "Space"
        name c | c >= 'a' && c <= 'z' = [toEnum (fromEnum c - 32)]
               | otherwise = [c]

-- | "^`", for the header and the hint bar.
keySpecShort :: KeySpec -> String
keySpecShort spec = case spec of
  KSCtrl c      -> '^' : name c
  KSCtrlShift c -> "^S+" ++ name c
  KSAlt c       -> "A+" ++ name c
  KSFn n s      -> (if s then "S+" else "") ++ "F" ++ show n
  where name ' ' = "Spc"
        name c | c >= 'a' && c <= 'z' = [toEnum (fromEnum c - 32)]
               | otherwise = [c]

-- | Remember a command block (newest first, bounded).
pushBlock :: CmdBlock -> Terminal -> Terminal
pushBlock b t = t { tmBlocks = pushHist maxBlocks b (tmBlocks t) }

-- | The key a click on the toggle's hint presses (the spec as the input
-- parser would decode it).
keySpecKey :: KeySpec -> Key
keySpecKey spec = case spec of
  KSCtrl c      -> KCtrlChar c
  KSCtrlShift c -> KCtrlShiftChar c
  KSAlt c       -> KAltChar c
  KSFn n s      -> KFn n noMods { modShift = s }
