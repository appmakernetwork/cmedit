{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case -funfolding-use-threshold=20 #-}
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
  , SyncHold(..)
  , syncHoldTimeoutS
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
  , mapTerms
  , termList
  , closedList
  , blockList
  , addTerminal
  , removeTerminalId
  , cycleActive
  , setActiveIx
    -- * Theme colours for the emulator
  , themeTermColors
  , setTermColors
  , setPanelTheme
    -- * Process statistics (phase H3)
  , TermClock(..)
  , ClosedTerm(..)
  , ReportRef(..)
  , maxClosedTerms
  , retireTerminal
  , statsNow
  , SampWant(..)
  , liveInfo
  , signalStatus
  , longRunNote
    -- * Emulator plumbing
  , feedTerm
  , feedTermAt
  , displayScreen
  , displayScroll
  , maxScrollOf
  , gridSize
  , liveTop
  , viewLine
  , maxScroll
  , scrollBy
  , snapLive
    -- * Untrusted title and notification sanitizing
  , maxTabTitleCells
  , sanitizeTitle
  , maxNotifyChars
  , notifyCooldownS
  , sanitizeNotify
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
  , headerLayoutW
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
import Data.List (dropWhileEnd)
import Data.Maybe (fromMaybe, listToMaybe)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.ByteString as BS
import Data.Word (Word8)

import Cmedit.ConfigFile (KeySpec(..), ThemeName(..))
import Cmedit.History (pushHist)
import Cmedit.TermCouple (CmdBlock(..), PanelCouple, emptyCouple)
import Cmedit.TermStats
import Cmedit.TermTypes
import Cmedit.Types
import Cmedit.VtScreen
import Cmedit.Width (isControlChar, isInvisibleFormat, strCells, takeCells)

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
  , tpClock   :: !(Maybe TermClock)
    -- ^ The driver's clock as of the last sample or report: the pure side's
    -- "now" for elapsed times and for closing a command when its terminal
    -- goes.
  , tpClosed  :: !(Seq ClosedTerm)
    -- ^ Histories of closed terminals, newest first, at most
    -- 'maxClosedTerms': the report still lists what ran there.
  , tpReport  :: ![ReportRef]
    -- ^ The terminals of the report as last rendered, in its order, so a key
    -- on a report line reaches the terminal that line was about.
  , tpPendingKill :: !(Maybe (Int, Int))
    -- ^ The terminal and command run id ('crId') a "kill the command?" prompt
    -- is about.
  , tpCouple :: !PanelCouple
    -- ^ The coupling to the editor (phase H2): link hover, errors from
    -- output, @cmedit --wait@ clients, rerun on save.
  , tpTheme :: !(Maybe ThemeName)
    -- ^ The resolved theme last pushed to the terminals' emulators
    -- ('vtSetColors'). 'Nothing' before the first sync.
  , tpFocusSent :: !(Maybe Int)
    -- ^ The terminal id that last received keyboard focus (for ?1004 focus
    -- reporting transitions).
  , tpChildPress :: !(Maybe Int)
    -- ^ The terminal whose child was sent a mouse press that has had no
    -- release yet: until it comes, drags and the release are the child's
    -- wherever the pointer goes ('Cmedit.EditorTerm.termChildDrag').
  } deriving (Show)

emptyPanel :: TermPanel
emptyPanel = TermPanel False False Nothing False Seq.empty 0 1 Nothing Nothing True Nothing Seq.empty [] Nothing emptyCouple Nothing Nothing Nothing

-- | The driver's clocks, handed to the pure side with every sample and
-- report.
data TermClock = TermClock
  { tcMono :: !Double   -- ^ Monotonic seconds ('GHC.Clock.getMonotonicTime').
  , tcWall :: !Double   -- ^ POSIX seconds.
  , tcZone :: !Int      -- ^ The local zone's offset from UTC, seconds east.
  } deriving (Eq, Show)

-- | What is left of a closed terminal: its name in the report and its
-- command history.
data ClosedTerm = ClosedTerm
  { ctName  :: !Text
  , ctShell :: !FilePath
  , ctCwd   :: !FilePath
  , ctStats :: !TermStats
  }

instance Show ClosedTerm where
  show c = "ClosedTerm " ++ show (ctName c)

-- | A terminal section of the report: a live tab (by terminal id) or a
-- closed terminal (they have no child to signal or type to).
data ReportRef
  = RefLive !Int     -- ^ The terminal's id.
  | RefClosed !Int   -- ^ Its place in 'tpClosed' when the report was rendered.
  deriving (Eq, Show)

-- | What the driver's sampler needs to know about one live terminal.
data SampWant = SampWant
  { swId    :: !Int    -- ^ The terminal.
  , swPid   :: !Int    -- ^ Its shell.
  , swMarks :: !Bool   -- ^ Shell marks own the command boundaries ('statsHasMarks').
  , swBusy  :: !Bool   -- ^ A command is running ('statsBusy').
  } deriving (Eq, Show)

-- | Bound on remembered closed terminals.
maxClosedTerms :: Int
maxClosedTerms = 8

-- | The latest monotonic time the pure side knows.
statsNow :: TermPanel -> Double
statsNow tp = maybe 0 tcMono (tpClock tp)

-- | Keep a terminal's history as it leaves the panel (closed, or restarted
-- in its tab): its running command ends now, hung up. A terminal in which
-- nothing ran leaves nothing.
retireTerminal :: Int -> TermPanel -> TermPanel
retireTerminal tid tp = case termIndex tid tp of
  Nothing -> tp
  Just i -> case Seq.lookup i (tpTerms tp) of
    Nothing -> tp
    Just t ->
      let !st = statsEnd (statsNow tp) (Just 129) (tmStats t)
          c = ClosedTerm (T.pack ("Terminal " ++ show (i + 1) ++ " (closed)")) (tmShell t) (tmCwd t) st
      in if statsFinished st == 0 then tp
         else tp { tpClosed = pushHist maxClosedTerms c (tpClosed tp) }

-- | The exit status a shell reports for a command a signal ended.
signalStatus :: PtySignal -> Maybe Int
signalStatus s = case s of
  PSInt  -> Just 130
  PSQuit -> Just 131
  PSKill -> Just 137
  PSTerm -> Just 143
  PSHup  -> Just 129
  _      -> Nothing

-- | The note for a command that ended out of sight: 'Nothing' when
-- notifications are off (@after@ 0) or it ran for less than @after@ seconds.
longRunNote :: Int -> CmdRun -> Maybe Text
longRunNote after r = case crEnd r of
  Just e | after > 0, e - crStart r >= fromIntegral after ->
    let cmd = if T.null (crCmd r) then "command" else T.take 60 (crCmd r)
        took = fmtDuration (e - crStart r)
    in Just $ case crExit r of
         Just 0  -> "\x2713 " <> cmd <> " finished in " <> took
         Just n  -> "\x2717 " <> cmd <> " failed (exit " <> T.pack (show n) <> ") after " <> took
         Nothing -> "\x2713 " <> cmd <> " ended after " <> took
  _ -> Nothing

-- | The header's text for a running command, for a width in cells: the
-- command line (cut), the time it has run, its CPU and memory now and a
-- sparkline of its memory. The narrower the header, the fewer parts: the
-- sparkline goes first, then CPU, then memory, then the command line.
liveInfo :: Double -> TermStats -> Int -> Maybe String
liveInfo now st w = case statsCurrent st of
  Nothing -> Nothing
  Just r ->
    let live = statsLive st
        sampled = crSamples r > 0
        el = T.unpack (fmtDuration (max 0 (now - crStart r)))
        rss = sum (map (psRss . lpSample) live)
        cpu = sum (map lpCpuPct live)
        cpuS = if sampled then show (round cpu :: Int) ++ "%" else ""
        rssS = if sampled then T.unpack (fmtBytes rss) else ""
        sparkS = if sampled then T.unpack (sparkline 8 (toList (crRssSpark r))) else ""
        cmd0 = let c = T.unpack (T.map (\ch -> if ch < ' ' then ' ' else ch) (crCmd r))
               in if null c then "command" else c
        join' = foldr1 (\a b -> a ++ " \x00b7 " ++ b)
        build minCmd parts =
          let fixed = filter (not . null) parts
              tailS = join' fixed
              room = w - strCells tailS - 5      -- "● " before, " · " between
          in if null fixed then Nothing
             else if room >= minCmd then Just ("\x25cf " ++ cutCells room cmd0 ++ " \x00b7 " ++ tailS)
             else Nothing
        bare = if w >= strCells el + 2 then Just ("\x25cf " ++ el) else Just (takeCells w el)
        firstJust = foldr (\m rest -> maybe rest Just m) Nothing
    in firstJust
         [ build 8 [el, cpuS, rssS ++ (if null sparkS then "" else ' ' : sparkS)]
         , build 8 [el, cpuS, rssS]
         , build 6 [el, rssS]
         , build 4 [el]
         , bare ]
  where
    cutCells n str
      | strCells str <= n = str
      | otherwise = takeCells (max 0 (n - 1)) str ++ "\x2026"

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

-- | A synchronized-output (?2026) frame hold: the pre-hold persistent
-- 'VtScreen' shown until the child releases ?2026 or 'syncHoldTimeoutS'
-- elapses.
data SyncHold = SyncHold
  { shScreen :: !VtScreen  -- ^ The last screen before ?2026 was set.
  , shSince  :: !Double    -- ^ Monotonic seconds when the hold began.
  }

-- | Maximum time (seconds) a ?2026 synchronized-output hold freezes the
-- rendered frame before falling back to the live screen.
syncHoldTimeoutS :: Double
syncHoldTimeoutS = 0.15

-- | Bound on remembered command blocks per terminal (newest first).
maxBlocks :: Int
maxBlocks = 2000

data Terminal = Terminal
  { tmId       :: !Int
  , tmShell    :: !FilePath       -- ^ The program run (shown until the child sets a title).
  , tmCwd      :: !FilePath       -- ^ Where it started (OSC 7 moves it in H2).
  , tmTitle    :: !Text           -- ^ The child's sanitized title (OSC 0/2), empty until it sets one.
  , tmScreen   :: !VtScreen
  , tmSyncHold :: !(Maybe SyncHold)
    -- ^ Pre-hold screen while DEC mode ?2026 (synchronized output) is active.
  , tmLastNotify :: !(Maybe Double)
    -- ^ Monotonic seconds of the last accepted OSC 9/777 notification (rate limit).
  , tmScroll   :: !Int            -- ^ Lines scrolled back from the live screen (0 = live).
  , tmSel      :: !(Maybe TermSel)
  , tmStatus   :: !TermStatus
  , tmStats    :: !TermStats      -- ^ Process statistics (phase H3).
  , tmBlocks   :: !(Seq CmdBlock) -- ^ Command blocks, newest first, at most 'maxBlocks' (phase H2).
  , tmActivity :: !Bool           -- ^ Output arrived while this tab was not showing.
  , tmSigAt    :: !(Maybe (Int, Int, Double))
    -- ^ The editor signalled this command: its id, the exit status that
    -- signal gives, and when (monotonic). Without shell integration it is
    -- the only word on how the command ended.
  , tmCwdOsc   :: !Bool           -- ^ 'tmCwd' came from the shell (OSC 7), so it follows @cd@ (phase H2).
  , tmCwdHost  :: !String         -- ^ The host that OSC 7 named for 'tmCwd' (empty: none); Follow Terminal Folder only follows this machine.
  , tmInteg    :: !Bool           -- ^ Its shell loaded the shell integration (marks its commands; phase H2).
  , tmPaused   :: !(Maybe Int)    -- ^ Process group the editor stopped with SIGSTOP, until resumed or gone.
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
  , tmSyncHold = Nothing, tmLastNotify = Nothing
  , tmScroll = 0, tmSel = Nothing, tmStatus = TSStarting
  , tmStats = emptyStats 200, tmBlocks = Seq.empty, tmActivity = False, tmSigAt = Nothing
  , tmCwdOsc = False, tmCwdHost = "", tmInteg = False, tmPaused = Nothing }

termAlive :: Terminal -> Bool
termAlive t = case tmStatus t of
  TSStarting  -> True
  TSRunning _ -> True
  _           -> False

termDead :: Terminal -> Bool
termDead = not . termAlive

-- The accessors below are never inlined: a 'Seq' lookup or fold unfolded
-- into a hub function that holds an 'Cmedit.EditorState.Editor' open
-- costs kilobytes of code at each use (plan 0046 §8); a call costs
-- nothing that matters at one per key.
{-# NOINLINE activeTerm #-}
{-# NOINLINE termIndex #-}
{-# NOINLINE termById #-}
{-# NOINLINE mapTermId #-}
{-# NOINLINE mapActive #-}
{-# NOINLINE mapTerms #-}
{-# NOINLINE termList #-}
{-# NOINLINE closedList #-}
{-# NOINLINE blockList #-}

-- | Every terminal, in tab order.
termList :: TermPanel -> [Terminal]
termList = toList . tpTerms

-- | The closed terminals' histories, newest first.
closedList :: TermPanel -> [ClosedTerm]
closedList = toList . tpClosed

-- | A terminal's command blocks, newest first.
blockList :: Terminal -> [CmdBlock]
blockList = toList . tmBlocks

-- | Apply a function to every terminal.
mapTerms :: (Terminal -> Terminal) -> TermPanel -> TermPanel
mapTerms f tp = tp { tpTerms = fmap f (tpTerms tp) }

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
-- Theme colours for the emulator

-- | Default foreground and background RGB for each resolved theme, matching
-- "Cmedit.Render"'s @thText@ (and the forced themes' @Default@ remap). Passed
-- to 'vtSetColors' so OSC 10/11/12 queries from child programs report the
-- panel's actual colours.
themeTermColors :: ThemeName -> ((Word8, Word8, Word8), (Word8, Word8, Word8))
themeTermColors th = case th of
  ThemeDark          -> ((255, 255, 255), (0, 0, 0))
  ThemeLight         -> ((0, 0, 0), (255, 255, 255))
  ThemeCherryBlossom -> ((45, 37, 48), (255, 240, 250))
  ThemeFlashbang     -> ((26, 26, 26), (255, 255, 255))
  ThemeMidnight      -> ((192, 202, 240), (13, 16, 33))
  ThemeGraphite      -> ((204, 204, 204), (31, 31, 33))
  ThemeAuto          -> ((255, 255, 255), (0, 0, 0))

-- | Push a resolved theme's fg/bg colours into one terminal's emulator.
setTermColors :: ThemeName -> Terminal -> Terminal
setTermColors th t =
  let (fg, bg) = themeTermColors th
  in t { tmScreen = vtSetColors fg bg (tmScreen t)
       , tmSyncHold = fmap (\h -> h { shScreen = vtSetColors fg bg (shScreen h) }) (tmSyncHold t) }

-- | Keep every terminal's emulator colours in step with the resolved theme.
-- O(1) no-op when the resolved theme has not changed.
setPanelTheme :: ThemeName -> TermPanel -> TermPanel
setPanelTheme th tp
  | tpTheme tp == Just th = tp
  | otherwise = tp { tpTheme = Just th, tpTerms = fmap (setTermColors th) (tpTerms tp) }

------------------------------------------------------------------------------
-- Untrusted title and notification sanitizing

-- | Maximum display width (in cells) kept from a child's OSC 0/2 title.
maxTabTitleCells :: Int
maxTabTitleCells = 28

-- | Sanitize an untrusted child title (OSC 0/2): strip C0/DEL/C1 control
-- characters and invisible format controls, trim surrounding spaces, and cut
-- to 'maxTabTitleCells' display cells (measured with 'takeCells'). Empty
-- result leaves the default shell label in place.
sanitizeTitle :: Text -> Text
sanitizeTitle raw =
  let s0 = dropWhile (== ' ') (filter isSafeChromeChar (T.unpack raw))
      s1 = dropWhileEnd (== ' ') (takeCells maxTabTitleCells s0)
  in T.pack s1

-- | Maximum character length of a child notification (OSC 9 / OSC 777).
maxNotifyChars :: Int
maxNotifyChars = 200

-- | Minimum gap (seconds) between accepted notifications from the same
-- terminal.
notifyCooldownS :: Double
notifyCooldownS = 1.0

-- | Sanitize a child notification's title and body: strip control and
-- invisible format characters, combine non-empty parts, and cap at
-- 'maxNotifyChars'. Returns 'Nothing' when nothing printable remains.
sanitizeNotify :: Text -> Text -> Maybe Text
sanitizeNotify title body =
  let t = T.strip (T.filter isSafeChromeChar title)
      b = T.strip (T.filter isSafeChromeChar body)
      msg | T.null t  = b
          | T.null b  = t
          | otherwise = t <> ": " <> b
  in if T.null msg then Nothing else Just (T.copy (T.take maxNotifyChars msg))

isSafeChromeChar :: Char -> Bool
isSafeChromeChar c = c >= ' ' && not (isControlChar c) && not (isInvisibleFormat c)

------------------------------------------------------------------------------
-- Emulator plumbing

-- | Feed child output to a terminal (at monotonic time 0).
feedTerm :: Bool -> BS.ByteString -> Terminal -> (Terminal, [VtEvent])
feedTerm = feedTermAt 0

-- | Feed child output to a terminal at monotonic time @now@. A terminal
-- scrolled back stays on the text it shows (its offset grows with the lines
-- pushed into the scrollback); one not showing is marked as having activity.
-- Synchronized output (?2026) freezes the rendered frame on the pre-hold
-- screen until released or 'syncHoldTimeoutS' elapses.
feedTermAt :: Double -> Bool -> BS.ByteString -> Terminal -> (Terminal, [VtEvent])
feedTermAt now showing bytes t =
  let s0 = tmScreen t
      (s1, evs) = feed bytes s0
      grown = liveTop s1 - liveTop s0
      scroll | tmScroll t > 0 = max 0 (min (vtScrollbackLen s1) (tmScroll t + grown))
             | otherwise = 0
      title = case [ x | VtTitle x <- evs ] of
                [] -> tmTitle t
                xs -> sanitizeTitle (last xs)
      hold | not (vtSyncHeld s1) = Nothing
           | not (vtSyncHeld s0) = Just (SyncHold s0 now)
           | otherwise = case tmSyncHold t of
               Just h | now - shSince h >= syncHoldTimeoutS -> Nothing
               other -> other
  in (t { tmScreen = s1, tmSyncHold = hold, tmScroll = scroll, tmTitle = title
        , tmActivity = tmActivity t || not showing }, evs)

-- | The screen to render for this terminal: the pre-hold snapshot while
-- synchronized output (?2026) is held, otherwise the live 'tmScreen'.
displayScreen :: Terminal -> VtScreen
displayScreen t = maybe (tmScreen t) shScreen (tmSyncHold t)

-- | The scrollback offset into 'displayScreen' matching 'tmScroll'.
displayScroll :: Terminal -> Int
displayScroll t
  | tmScroll t <= 0 = 0
  | otherwise =
      let scr = displayScreen t
          sb = maxScrollOf scr
          delta = liveTop (tmScreen t) - liveTop scr
      in max 0 (min sb (tmScroll t - delta))

-- | The maximum scrollback offset of a 'VtScreen' (0 on the alternate screen).
maxScrollOf :: VtScreen -> Int
maxScrollOf s
  | vtAltActive s = 0
  | otherwise = vtScrollbackLen s

-- | The absolute line of the live screen's top row.
liveTop :: VtScreen -> Int
liveTop s = vtFirstAbs s + vtScrollbackLen s

-- | The terminal's grid, (rows, cols).
gridSize :: Terminal -> (Int, Int)
gridSize = vtSize . tmScreen

-- | How far back the view can scroll (nothing on the alternate screen,
-- which has no scrollback).
maxScroll :: Terminal -> Int
maxScroll = maxScrollOf . tmScreen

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
    -- one entry per cell of the row as it is drawn: a combining mark rides
    -- on its glyph's cell and a wide glyph's second cell is '\0', which is
    -- never a word character
    cellsOf l = map cellChar (selRowCells s l)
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

-- | The cells of the row an absolute line number stands for /in the view/:
-- the line itself on the primary screen (cut to the grid's width), and on
-- the alternate screen the row of that screen drawn in its place (a
-- selection's lines are 'viewLine's, and there the view is the alternate
-- grid, never the shell's text hidden behind it).
selRowCells :: VtScreen -> Int -> [Cell]
selRowCells s l
  | vtAltActive s = if r >= 0 && r < rows then vtViewCells s 0 r else []
  | i < 0 || i >= sbl + rows = []
  | i < sbl = vtViewCells s (sbl - i) 0
  | otherwise = vtViewCells s 0 (i - sbl)
  where
    (rows, _) = vtSize s
    sbl = vtScrollbackLen s
    i = l - vtFirstAbs s
    r = l - liveTop s

-- | The selected text (soft wraps joined, hard breaks as newlines). On the
-- alternate screen it is the text of the displayed cells (one line per
-- row), like 'Cmedit.EditorTerm.termLinkAt': the absolute lines there
-- number the primary screen's rows, which a full-screen program hides.
selText :: VtScreen -> TermSel -> Maybe Text
selText s sel = do
  (a, b) <- selBounds s sel
  let t = if vtAltActive s then altTextRange s a b else vtTextRange s a b
  if T.null t then Nothing else Just (T.copy t)

-- 'vtTextRange' over the alternate screen's rows: continuation cells give
-- nothing, combining marks follow their glyph, blanks before a line's end
-- are dropped.
altTextRange :: VtScreen -> (Int, Int) -> (Int, Int) -> Text
altTextRange s (l0, c0) (l1, c1) =
  let (rows, cols) = vtSize s
      top = liveTop s
      a = max top l0
      b = min (top + rows - 1) l1
      seg l =
        let from = if l == l0 then max 0 c0 else 0
            to   = if l == l1 then min cols c1 else cols
            txt  = T.concat [ T.cons (cellChar x) (cellComb x)
                            | x <- take (to - from) (drop from (vtViewCells s 0 (l - top)))
                            , cellChar x /= '\0' ]
        in if | l == b && to < cols -> txt
              | l < b -> T.dropWhileEnd (== ' ') txt `T.snoc` '\n'
              | otherwise -> T.dropWhileEnd (== ' ') txt
  in if a > b then T.empty else T.concat (map seg [a .. b])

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
  | HActivity      -- ^ Open the Terminal Activity report.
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
headerLayout width active tabs info = headerLayoutW width active tabs (const info)

-- | 'headerLayout' with an info text that depends on the cells it gets
-- (the running command's figures: 'liveInfo'), and the @≡@ button that
-- opens the Terminal Activity report.
headerLayoutW :: Int -> Int -> [TabInfo] -> (Int -> String) -> String -> Bool -> [HeaderSeg]
headerLayoutW width active tabs infoFor keyHint maxed =
  let buttons = [ (" \x2261 ", HActivity), (" + ", HNew), (if maxed then " \x25BE " else " \x25B4 ", HMax)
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
      info = if infoW >= 4 then infoFor infoW else ""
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
