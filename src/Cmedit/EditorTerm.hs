{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case -funfolding-use-threshold=20 #-}
-- | The terminal panel in the hub (plan 0046): showing, focusing and
-- resizing the panel, terminals as tabs, the keys and mouse while it has
-- the focus, and the driver's callbacks (output, exit, spawn results).
--
-- The panel is global UI state ('edTerm', "Cmedit.TermPanel"); the driver
-- owns one pseudo-terminal per terminal id. Everything here is pure: the
-- child is reached through 'EffTermSpawn', 'EffTermWrite', 'EffTermResize',
-- 'EffTermSignal', 'EffTermClose' and 'EffTermBusy'.
--
-- __Keys while the panel has the focus__ ('FTerm') go to the child,
-- through "Cmedit.VtKeys" and the child's modes, except:
--
--  * the toggle (@terminal-key@, Ctrl+` by default: 'isTermToggle'),
--    Ctrl+Shift+` (a new terminal), Shift+F9 (the report), Shift+F10 (the
--    header's menu) and F10 (the menu bar; the child's while a live
--    terminal shows its alternate screen, 'termF10Child': mc and htop quit
--    with it), handled by the hub before 'handleTermKey';
--  * Shift+PgUp\/PgDn\/Home\/End (scroll back), Ctrl+PgUp\/PgDn (the
--    previous\/next terminal, with more than one), Ctrl+Shift+Up\/Down
--    (the previous\/next command, with command blocks and off the
--    alternate screen), and Ctrl+C while text is selected (copy);
--  * on a terminal whose child has exited, Enter (restart) and Ctrl+D or
--    Ctrl+W (close).
module Cmedit.EditorTerm where

import qualified Data.ByteString as BS
import Data.Foldable (foldl', toList)
import Data.List (find, minimumBy)
import Data.Maybe (fromMaybe, isJust, isNothing, listToMaybe)
import Data.Ord (comparing)
import qualified Data.Sequence as Seq
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import System.FilePath (isAbsolute, takeDirectory)

import Cmedit.ConfigFile (Config(..))
import Cmedit.Dialog
import Cmedit.Menu (MenuAction(..))
import Cmedit.ShellInteg (shellKind)
import Cmedit.TermCouple
import Cmedit.TermPanel
import Cmedit.TermReport
import Cmedit.TermStats
import Cmedit.TermTypes
import Cmedit.TextBuffer (Buffer, Encoding(..), LineEnding(..), bufLines, fromText, lineCount, getLine')
import Cmedit.Types
import Cmedit.VtKeys (encodeFocus, encodeKey, encodeMouse, encodePaste)
import Cmedit.VtScreen

import Cmedit.EditorState
import Cmedit.EditorEdit (ensureVisible)
import Cmedit.EditorDoc

------------------------------------------------------------------------------
-- Queries

-- | The message for a platform without pseudo-terminals.
termUnavailableMsg :: T.Text
termUnavailableMsg = "The terminal panel needs a pseudo-terminal, which this platform does not have yet \x2014 Terminal \x25b8 Open Terminal Here splits the host terminal instead"

-- | The directory a new terminal (or a host split) starts in: the workspace
-- folder, else the active file's directory, else cmedit's own (empty).
termStartDir :: Editor -> FilePath
termStartDir ed = case explorerRoot ed of
  Just r -> r
  Nothing -> case edPath ed of
    Just p | isAbsolute p -> takeDirectory p
    _ -> ""

-- | Is this key the panel's toggle? The configured @terminal-key@, and on a
-- terminal without the kitty keyboard protocol the NUL that Ctrl+` arrives
-- as there (shared with Ctrl+Space): it toggles while the panel shows and
-- is word completion while the panel is hidden.
isTermToggle :: Editor -> Key -> Bool
isTermToggle ed key =
  keySpecMatches spec key
    || (key == KCtrlChar ' ' && keySpecLegacyNul spec && not (edKittyKeys ed)
        && (edFocus ed == FTerm || termShowing ed))
  where spec = cfgTermKey (edConfig ed)

-- | Is F10 the child's now? While a live terminal shows its alternate
-- screen a full-screen program has the panel (mc and htop quit with F10);
-- at a shell prompt F10 is the menu bar as everywhere else.
termF10Child :: Editor -> Bool
termF10Child ed = case activeTerm (edTerm ed) of
  Just t -> termAlive t && vtAltActive (tmScreen t)
  Nothing -> False

-- | The focus the panel hands back to: the search view or the document.
docFocus :: Editor -> Focus
docFocus = contentFocus

-- | Keep 'tpFocused' in step with where the keys went: set by 'FTerm',
-- cleared by the document, the search view and the explorer, kept across
-- menus, dialogs and pickers (so closing them returns to the panel). A
-- panel that stopped showing gives the focus back.
syncTermFocus :: Editor -> Editor
syncTermFocus ed
  | edFocus ed == FTerm, not (termShowing ed) = setTF False (setFocusE (docFocus ed) ed)
  | edFocus ed == FTerm = setTF True ed
  | edFocus ed `elem` [FEdit, FSearch, FExplorer] = setTF False ed
  | otherwise = ed
  where setTF b e | tpFocused (edTerm e) == b = e
                  | otherwise = modifyPanel (\p -> p { tpFocused = b }) e

-- | Reconcile focus reporting (?1004) with the current keyboard focus: when
-- the focused live terminal changes (entering/leaving 'FTerm', switching tabs
-- while in 'FTerm', closing/restarting a tab), emit 'encodeFocus' False to
-- the previous live terminal and 'encodeFocus' True to the new one, and
-- record the new id in 'tpFocusSent'. Idempotent: a second call emits nothing.
syncTermFocusReport :: Editor -> (Editor, [Effect])
syncTermFocusReport ed =
  let tp = edTerm ed
      prev = tpFocusSent tp
      want = if edFocus ed == FTerm
               then activeTerm tp >>= \t -> if termAlive t then Just (tmId t) else Nothing
               else Nothing
  in if prev == want
       then noEff ed
       else
         let outEff = case prev of
               Just tid | Just t <- termById tid tp, termAlive t
                        , Just bs <- encodeFocus (vtModes (tmScreen t)) False -> [EffTermWrite tid bs]
               _ -> []
             inEff = case want of
               Just tid | Just t <- termById tid tp, termAlive t
                        , Just bs <- encodeFocus (vtModes (tmScreen t)) True -> [EffTermWrite tid bs]
               _ -> []
             ed' = modifyPanel (\p -> p { tpFocusSent = want }) ed
         in (ed', outEff ++ inEff)

-- | Forward the editor window's own focus-in/out ('KFocus') to the active
-- terminal while the panel has keyboard focus and the child enabled ?1004.
termWindowFocus :: Bool -> Editor -> (Editor, [Effect])
termWindowFocus focused ed
  | edFocus ed == FTerm
  , Just t <- activeTerm (edTerm ed)
  , termAlive t
  , Just bs <- encodeFocus (vtModes (tmScreen t)) focused =
      (ed, [EffTermWrite (tmId t) bs])
  | otherwise = noEff ed

-- | Earliest monotonic time (seconds) at which any terminal's synchronized
-- output (?2026) frame hold expires, if any terminal is currently held.
termSyncDue :: Editor -> Maybe Double
termSyncDue ed = case [ shSince h + syncHoldTimeoutS
                      | t <- termList (edTerm ed)
                      , Just h <- [tmSyncHold t] ] of
  [] -> Nothing
  ds -> Just (minimum ds)

-- | Drop any synchronized-output (?2026) hold whose 'syncHoldTimeoutS' has
-- elapsed by monotonic time @now@, so the renderer switches back to the live
-- screen even when no further output arrives.
termExpireSync :: Double -> Editor -> Editor
termExpireSync now ed =
  let tp = edTerm ed
      expired t = case tmSyncHold t of
        Just h -> now - shSince h >= syncHoldTimeoutS
        Nothing -> False
  in if any expired (termList tp)
       then modifyPanel (mapTerms (\t -> if expired t then t { tmSyncHold = Nothing } else t)) ed
       else ed

-- | The panel's scroll bar: @(column, top row, height, total lines, window
-- start)@, like 'scrollBarInfo', while the active terminal has scrollback.
termScrollBar :: Editor -> Maybe (Int, Int, Int, Int, Int)
termScrollBar ed = do
  let lo = computeLayout ed
  t <- activeTerm (edTerm ed)
  (rows, _) <- termGridOf lo
  let sb = maxScrollOf (displayScreen t)
      sc = displayScroll t
  if loVBarW lo == 0 || sb <= 0 then Nothing else
    Just (loCols lo - 1, loPanelTop lo + 1, rows, sb + rows, sb - min sb sc)

------------------------------------------------------------------------------
-- Showing, hiding, focusing

-- Code size (plan 0045, 0046 §8). 'Editor' has well over a hundred strict
-- fields, and every place that builds one compiles to several kilobytes;
-- a function that builds it in three branches pays three times, and one
-- that holds its fields across an inlined 'Seq' fold pays for them at
-- every return point. So in this module an 'Editor' is built only by the
-- few setters below, which are never inlined, and by the handful of
-- functions that change several fields at once (one record update each).
-- Everything else composes those. A call costs one more 'Editor' on the
-- heap than a fused update would; all of this runs per key or per batch
-- of output, never per byte.

modifyPanel :: (TermPanel -> TermPanel) -> Editor -> Editor
modifyPanel f ed = ed { edTerm = f (edTerm ed) }
{-# NOINLINE modifyPanel #-}

-- | Where the keys go.
setFocusE :: Focus -> Editor -> Editor
setFocusE f ed = ed { edFocus = f }
{-# NOINLINE setFocusE #-}

-- | The link the pointer is over (the status bar's hint).
setHoverUrl :: Maybe T.Text -> Editor -> Editor
setHoverUrl u ed = ed { edHoverUrl = u }
{-# NOINLINE setHoverUrl #-}

-- | The editor's clipboard and the note about it.
setClipboard :: T.Text -> T.Text -> Editor -> Editor
setClipboard txt note ed = ed { edClipboard = txt, edStatus = note }
{-# NOINLINE setClipboard #-}

-- | The toggle key (and View ▸ Terminal): hidden → show and focus (starting
-- a shell the first time); focused → back to the document, the panel
-- stays; showing but not focused → focus it.
termToggle :: Editor -> (Editor, [Effect])
termToggle ed
  | not (tpAvailable tp) = noEff (setStatus termUnavailableMsg ed)
  | not (tpVisible tp) = showPanel ed
  | edFocus ed == FTerm = noEff (setFocusE (docFocus ed) ed)
  | otherwise = focusPanel ed
  where tp = edTerm ed

-- | File ▸ Open Terminal Panel: like the toggle, but it only ever brings
-- the panel up and gives it the keys.
termOpen :: Editor -> (Editor, [Effect])
termOpen ed
  | not (tpAvailable (edTerm ed)) = noEff (setStatus termUnavailableMsg ed)
  | not (tpVisible (edTerm ed)) = showPanel ed
  | otherwise = focusPanel ed

-- | Show the panel and give it the keys; start a terminal if there is none.
showPanel :: Editor -> (Editor, [Effect])
showPanel ed0 =
  let ed = relayout (modifyPanel (\p -> p { tpVisible = True }) ed0)
  in if termCount (edTerm ed) == 0 then newTerminal (focusOnly ed) else focusPanel ed

-- | Focus the showing panel (a status note when the window has no room).
focusPanel :: Editor -> (Editor, [Effect])
focusPanel ed
  | not (termShowing ed) = noEff (setStatus "The window is too small for the terminal panel" ed)
  | termCount (edTerm ed) == 0 = newTerminal (focusOnly ed)
  | otherwise = noEff (focusOnly ed)

focusOnly :: Editor -> Editor
focusOnly ed
  | termShowing ed = ed { edFocus = FTerm, edComplete = Nothing, edTerm = (edTerm ed) { tpFocused = True } }
  | otherwise = unfocused ed
  where unfocused e = e { edComplete = Nothing, edTerm = (edTerm e) { tpFocused = False } }
{-# NOINLINE focusOnly #-}

-- | Hide the panel (its terminals keep running).
hidePanel :: Editor -> Editor
hidePanel ed =
  let ed1 = modifyPanel (\p -> p { tpVisible = False, tpFocused = False, tpDrag = Nothing }) ed
  in relayout (if edFocus ed == FTerm then setFocusE (docFocus ed) ed1 else ed1)

toggleMaximise :: Editor -> Editor
toggleMaximise ed
  | not (tpVisible (edTerm ed)) = ed
  | otherwise = relayout (modifyPanel (\p -> p { tpMax = not (tpMax p) }) ed)

------------------------------------------------------------------------------
-- Terminals

-- | Start another terminal and show it (focused).
newTerminal :: Editor -> (Editor, [Effect])
newTerminal ed = newTerminalIn (termStartDir ed) ed

-- | Start another terminal whose shell starts in @dir@ and show it (focused):
-- the folder view's Open Terminal Here (plan 0050, section 3).
newTerminalIn :: FilePath -> Editor -> (Editor, [Effect])
newTerminalIn dir ed0
  | not (tpAvailable (edTerm ed0)) = noEff (setStatus termUnavailableMsg ed0)
  | termCount (edTerm ed0) >= maxTerminals =
      noEff (setStatus (T.pack ("At most " ++ show maxTerminals ++ " terminals can be open")) ed0)
  | otherwise =
      let ed = if tpVisible (edTerm ed0) then ed0 else relayout (modifyPanel (\p -> p { tpVisible = True }) ed0)
          cfg = edConfig ed
          tid = tpNextId (edTerm ed)
          grid = fromMaybe (24, 80) (termGridOf (computeLayout ed))
          th = resolvedTheme ed
          t = setTermColors th (mkTerminal tid (cfgTermScrollback cfg) (cfgTermShell cfg) dir grid)
      in case addTerminal t (edTerm ed) of
           Nothing -> noEff ed
           Just tp ->
             let (ed1, fEffs) = syncTermFocusReport (focusOnly (modifyPanel (const tp { tpTheme = Just th }) ed))
             in (ed1, fEffs ++ [EffTermSpawn tid (cfgTermShell cfg) dir grid])

-- | Close the active terminal, asking first when it runs a command.
closeTerminalFlow :: Editor -> (Editor, [Effect])
closeTerminalFlow ed = case activeTerm (edTerm ed) of
  Nothing -> noEff ed
  Just t | termAlive t -> (ed, [EffTermBusy (AskClose (tmId t))])
         | otherwise   -> closeTerminalNow (tmId t) ed

-- | Close a terminal now: hang it up and drop its tab. The last one hides
-- the panel.
closeTerminalNow :: Int -> Editor -> (Editor, [Effect])
closeTerminalNow tid ed0 =
  -- (its command history stays in the Terminal Activity report)
  let tp = removeTerminalId tid (retireTerminal tid (edTerm ed0))
      ed = modifyPanel (const tp { tpPendingClose = Nothing }) ed0
      ed' = if termCount tp == 0 then hidePanel ed else ed
  in (ed', EffTermClose tid : [ EffTermReport | reportOpen ed' ])

-- | Start the active (exited) terminal's shell again in its tab.
restartTerminal :: Editor -> (Editor, [Effect])
restartTerminal ed = case activeTerm (edTerm ed) of
  Just t | termDead t ->
    let tp = edTerm ed
        tid = tpNextId tp
        cfg = edConfig ed
        grid = fromMaybe (gridSize t) (termGridOf (computeLayout ed))
        th = resolvedTheme ed
        -- the tab keeps its command history across the restart
        t' = (setTermColors th (mkTerminal tid (cfgTermScrollback cfg) (cfgTermShell cfg) (tmCwd t) grid)) { tmStats = tmStats t }
        tp' = (mapActive (const t') tp) { tpNextId = tid + 1, tpTheme = Just th }
        (ed1, fEffs) = syncTermFocusReport (modifyPanel (const tp') ed)
    -- the old pty (its master fd, its threads) goes before the new starts
    in (ed1, fEffs ++ [EffTermClose (tmId t), EffTermSpawn tid (cfgTermShell cfg) (tmCwd t) grid])
  _ -> noEff ed

-- | The Terminal menu's actions (and View ▸ Terminal).
termAction :: MenuAction -> Editor -> (Editor, [Effect])
termAction a ed =
  let (ed1, effs1) = termActionCore a ed
      (ed2, effsF) = syncTermFocusReport (syncTermFocus ed1)
  in (ed2, effsF ++ effs1)

termActionCore :: MenuAction -> Editor -> (Editor, [Effect])
termActionCore a ed = case a of
  MAToggleTerminal   -> termToggle ed
  MAOpenTerminal     -> termOpen ed
  MAHostSplit        -> (ed, [EffHostSplit (termStartDir ed)])
  _ | not (tpAvailable (edTerm ed)) -> noEff (setStatus termUnavailableMsg ed)
  MANewTerminal      -> newTerminal ed
  MACloseTerminal    -> closeTerminalFlow ed
  MANextTerminal     -> noEff (switchTerm 1 ed)
  MAPrevTerminal     -> noEff (switchTerm (-1) ed)
  MAMaximiseTerminal -> noEff (toggleMaximise ed)
  MAHideTerminal     -> noEff (hidePanel ed)
  MAClearScrollback  -> noEff (modifyPanel (mapActive clearScrollback) ed)
  MATermInterrupt    -> signalActive PSInt ed
  MATermKill         -> signalActive PSKill ed
  MATermTerminate    -> signalActive PSTerm ed
  MATermPause        -> signalActive PSStop ed
  MATermResume       -> signalActive PSCont ed
  MATermActivity     -> openActivity ed
  MATermPrevCmd      -> noEff (termJumpCmd (-1) ed)
  MATermNextCmd      -> noEff (termJumpCmd 1 ed)
  _ -> noEff ed

-- | Terminal actions that keep (or give) the panel the focus when run from
-- the menu; every other action brings the keys back to the document.
termFocusActions :: [MenuAction]
termFocusActions =
  [ MANewTerminal, MANextTerminal, MAPrevTerminal, MAMaximiseTerminal, MAClearScrollback
  , MATermInterrupt, MATermKill, MATermTerminate, MATermPause, MATermResume
  , MATermPrevCmd, MATermNextCmd ]

-- | Every terminal action ('runAction' sends these to 'termAction').
termActions :: [MenuAction]
termActions =
  [ MAToggleTerminal, MAOpenTerminal, MANewTerminal, MACloseTerminal, MANextTerminal, MAPrevTerminal
  , MAMaximiseTerminal, MAHideTerminal, MAClearScrollback, MATermInterrupt, MATermKill
  , MATermSendSelection, MATermOpenOutput, MATermActivity, MAHostSplit
  , MATermTerminate, MATermPause, MATermResume
  , MATermPrevCmd, MATermNextCmd, MATermOpenScrollback, MATermErrors, MATermRerun ]

-- | The coupling's actions ("Cmedit.EditorCouple.coupleAction"); the
-- Terminal menu's are also in 'termActions'.
coupleActions :: [MenuAction]
coupleActions =
  [ MATermSendSelection, MATermOpenOutput, MATermOpenScrollback, MATermErrors, MATermRerun
  , MAFilterSelection ]

-- | Should the Terminal menu offer this action now?
termEntryWanted :: Editor -> MenuAction -> Bool
termEntryWanted ed a
  | a == MAHostSplit = True
  -- runs the system shell, not a pty: offered wherever text can change
  | a == MAFilterSelection = bufferShowing ed && not (edReadOnly ed)
  | not (tpAvailable tp) = False
  | a == MATermActivity = True
  | otherwise = case a of
      MAToggleTerminal   -> True
      MAOpenTerminal     -> True
      MANewTerminal      -> True
      MACloseTerminal    -> hasTerm
      MANextTerminal     -> termCount tp > 1
      MAPrevTerminal     -> termCount tp > 1
      MAMaximiseTerminal -> tpVisible tp
      MAHideTerminal     -> tpVisible tp
      MAClearScrollback  -> hasTerm
      MATermInterrupt    -> alive
      MATermKill         -> running
      MATermTerminate    -> running
      MATermPause        -> running
      MATermResume       -> paused
      MATermPrevCmd      -> hasBlocks
      MATermNextCmd      -> hasBlocks
      MATermSendSelection -> bufferShowing ed
      MATermOpenOutput   -> hasTerm
      MATermOpenScrollback -> hasTerm
      MATermErrors       -> hasTerm || not (null (pcErrors (tpCouple tp)))
      MATermRerun        -> isJust (pcRerun (tpCouple tp))
                              || maybe False (isJust . (>>= cbCmd) . lastFinished . tmBlocks) (activeTerm tp)
      _                  -> True
  where
    tp = edTerm ed
    mt = activeTerm tp
    hasTerm = isJust mt
    alive = maybe False termAlive mt
    running = maybe False termRunningCmd mt
    paused = maybe False (\t -> termAlive t && isJust (tmPaused t)) mt
    hasBlocks = maybe False (not . Seq.null . tmBlocks) mt

-- | Is a command running in this terminal? Used to gate destructive signals
-- (Terminate, Kill, Pause) so they are never offered at an idle shell prompt.
termRunningCmd :: Terminal -> Bool
termRunningCmd t =
  termAlive t && (statsBusy st || (not (statsHasMarks st) && fgOther))
  where
    st = tmStats t
    fgOther = case statsLastSample st of
      Just sn -> case snFgPgid sn of
        Just fg -> fg /= snShellPid sn
        Nothing -> False
      Nothing -> False

-- | Driver callback: record or clear the process group the editor paused in
-- terminal @tid@.
termPaused :: Int -> Maybe Int -> Editor -> Editor
termPaused tid mp = modifyPanel (mapTermId tid (\t -> t { tmPaused = mp }))

-- | The active document shows its text buffer (not a table, picture,
-- pager, page view or reading view): there is text to send or filter.
bufferShowing :: Editor -> Bool
bufferShowing = plainTextShowing

switchTerm :: Int -> Editor -> Editor
switchTerm d ed = modifyPanel (cycleActive d) ed

clearScrollback :: Terminal -> Terminal
clearScrollback t = t { tmScreen = fst (feed "\ESC[3J" (tmScreen t)), tmScroll = 0, tmSel = Nothing, tmSyncHold = Nothing }

signalActive :: PtySignal -> Editor -> (Editor, [Effect])
signalActive sig ed = case activeTerm (edTerm ed) of
  Just t
    | not (termAlive t) -> noEff ed
    | sig `elem` [PSTerm, PSKill, PSStop], not (termRunningCmd t) ->
        noEff (setStatus "Nothing is running" ed)
    | sig == PSCont, isNothing (tmPaused t) ->
        noEff (setStatus "Nothing is paused" ed)
    | otherwise -> signalTermId (tmId t) sig ed
  Nothing -> noEff ed

-- | Signal a terminal's foreground job, remembering which command it was
-- for ('tmSigAt': without shell integration that is how the report knows
-- the command was interrupted), and sample soon so the header and the
-- report show what the signal did.
signalTermId :: Int -> PtySignal -> Editor -> (Editor, [Effect])
signalTermId tid sig ed =
  let now = statsNow (edTerm ed)
      note t = case (signalStatus sig, statsCurrent (tmStats t)) of
        (Just code, Just r) -> t { tmSigAt = Just (crId r, code, now) }
        _ -> t
  in (modifyPanel (mapTermId tid note) ed, [EffTermSignal tid sig, EffTermSample tid])

------------------------------------------------------------------------------
-- Keys while the panel has the focus

-- | A key for the active terminal (the hub has already taken the toggle,
-- Ctrl+Shift+` and F10, and routed the mouse).
handleTermKey :: Key -> Editor -> (Editor, [Effect])
handleTermKey key ed = case activeTerm (edTerm ed) of
  Nothing -> noEff (setFocusE (docFocus ed) ed)
  Just t ->
    let page = max 1 (fst (gridSize t) - 1)
        scroll n = noEff (modifyPanel (mapActive (scrollBy n)) ed)
        tid = tmId t
        modes = vtModes (tmScreen t)
        several = termCount (edTerm ed) > 1
        jumps = not (Seq.null (tmBlocks t)) && not (vtAltActive (tmScreen t))
    in case key of
      KPageUp m   | modShift m, not (modCtrl m), not (modAlt m) -> scroll page
      KPageDown m | modShift m, not (modCtrl m), not (modAlt m) -> scroll (negate page)
      KHome m     | modShift m, not (modCtrl m), not (modAlt m) -> scroll (maxScroll t)
      KEnd m      | modShift m, not (modCtrl m), not (modAlt m) -> noEff (modifyPanel (mapActive snapLive) ed)
      -- (with one terminal there is no other to show, and on the alternate
      -- screen no command to jump to: there these keys are the child's)
      KPageUp m   | modCtrl m, not (modShift m), several -> noEff (switchTerm (-1) ed)
      KPageDown m | modCtrl m, not (modShift m), several -> noEff (switchTerm 1 ed)
      KArrow DUp m   | modCtrl m, modShift m, not (modAlt m), jumps -> noEff (termJumpCmd (-1) ed)
      KArrow DDown m | modCtrl m, modShift m, not (modAlt m), jumps -> noEff (termJumpCmd 1 ed)
      KCtrlChar 'c' | Just txt <- tmSel t >>= selText (tmScreen t) -> termCopyText txt ed
      KResize   -> noEff ed
      KFocus _  -> noEff ed
      KReply _  -> noEff ed
      KUnknown _ -> noEff ed
      KMouse _  -> noEff ed
      _ | termDead t -> deadKey key ed
      KPaste txt -> sendBytes tid (encodePaste modes txt) ed
      KPasteTruncated txt -> sendBytes tid (encodePaste modes txt) ed
      _ -> case encodeKey modes key of
             Just bs -> sendBytes tid bs ed
             Nothing -> noEff ed

-- | Copy a terminal's selection: on the clipboard, and the selection goes
-- (so the next Ctrl+C is the child's interrupt again).
termCopyText :: T.Text -> Editor -> (Editor, [Effect])
termCopyText txt ed =
  ( modifyPanel (mapActive (\x -> x { tmSel = Nothing })) (setClipboard txt "Copied" ed)
  , [EffCopy txt] )

-- | Edit ▸ Copy while the panel has the keys.
termCopy :: Editor -> (Editor, [Effect])
termCopy ed = case activeTerm (edTerm ed) >>= \t -> tmSel t >>= selText (tmScreen t) of
  Just txt -> termCopyText txt ed
  Nothing  -> noEff (setStatus "Nothing is selected in the terminal" ed)

-- | The clipboard's text for the panel (Edit ▸ Paste while it has the keys;
-- the driver's answer to 'EffPaste').
termPasteText :: T.Text -> Editor -> (Editor, [Effect])
termPasteText txt ed = case activeTerm (edTerm ed) of
  Just t | termAlive t -> sendBytes (tmId t) (encodePaste (vtModes (tmScreen t)) txt) ed
  _ -> noEff ed

-- | Typing goes to the child and brings the view back to the live screen.
sendBytes :: Int -> BS.ByteString -> Editor -> (Editor, [Effect])
sendBytes tid bs ed
  | BS.null bs = noEff ed
  | otherwise = (modifyPanel (mapTermId tid snapLive) ed, [EffTermWrite tid bs])

-- | Keys on a terminal whose child has exited: Enter starts it again,
-- Ctrl+D or Ctrl+W closes it.
deadKey :: Key -> Editor -> (Editor, [Effect])
deadKey key ed = case key of
  KEnter        -> restartTerminal ed
  KCtrlChar 'd' -> maybe (noEff ed) (\t -> closeTerminalNow (tmId t) ed) (activeTerm (edTerm ed))
  KCtrlChar 'w' -> maybe (noEff ed) (\t -> closeTerminalNow (tmId t) ed) (activeTerm (edTerm ed))
  _ -> noEff (setStatus "The shell has exited \x2014 Enter starts it again, Ctrl+D closes the terminal" ed)

------------------------------------------------------------------------------
-- The mouse

-- | Is a mouse event over the panel?
inTermPanel :: Editor -> MouseEvent -> Bool
inTermPanel ed me =
  let lo = computeLayout ed
  in loPanelH lo > 0 && meRow me >= loPanelTop lo && meRow me < loPanelTop lo + loPanelH lo

-- | Does a panel gesture own the mouse?
termDragging :: Editor -> Bool
termDragging = isJust . tpDrag . edTerm

-- | Does the child want the mouse (it switched reporting on)? Shift keeps
-- the mouse for the panel's own selection, as in xterm.
childWantsMouse :: Terminal -> MouseEvent -> Bool
childWantsMouse t me = vmMouse (vtModes (tmScreen t)) /= MouseOff && not (modShift (meMods me))

-- | A mouse event over the panel (no panel gesture in progress).
termMouse :: MouseEvent -> Editor -> (Editor, [Effect])
termMouse me ed
  | meRow me == loPanelTop lo = headerMouse me ed
  | otherwise = case activeTerm (edTerm ed) of
      Nothing -> noEff ed
      Just t
        -- the scroll bar column
        | press MBLeft, Just (bc, top, h, total, _) <- termScrollBar ed, meCol me == bc ->
            let ed1 = barTo (meRow me - top) h total t ed
            in noEff (modifyPanel (\p -> p { tpDrag = Just DragBar }) ed1)
        -- the command-mark gutter: a click selects that command's output,
        -- the pointer over a mark tells what ran
        | meCol me < gut, press MBLeft ->
            noEff (focusOnly (maybe ed (`selectBlockOutput` ed) (blockOnRow t gridRow)))
        | meCol me < gut, not (mePressed me) || meDrag me, meButton me == MBNone ->
            case blockOnRow t gridRow of
              Just b | isJust (cbOutput b) -> noEff (setStatus (blockSummary 0 b) ed)
              _ -> noEff ed
        -- links in the output: the pointer over one says so, Ctrl+Click opens it
        | press MBLeft, modCtrl (meMods me), Just l <- termLinkAt t gridRow (meCol me - gut) ->
            termOpenLink t l (focusOnly ed)
        | childWantsMouse t me, Just bs <- encodeMouse (vtModes (tmScreen t)) (gridEvent me) ->
            -- (a press focuses the panel too, and the child is owed its
            -- release wherever the button comes up: 'termChildDrag')
            let isPress = mePressed me && not (meDrag me)
                owed = isPress && meButton me `elem` [MBLeft, MBMiddle, MBRight]
                ed1 = if isPress then focusOnly ed else ed
                ed2 = if owed then modifyPanel (\p -> p { tpChildPress = Just (tmId t) }) ed1 else ed1
            in (ed2, [EffTermWrite (tmId t) bs])
        | meButton me == MBNone, not (mePressed me) || meDrag me ->
            termHover t (termLinkAt t gridRow (meCol me - gut)) ed
        | meButton me == MBWheelUp   -> noEff (modifyPanel (mapActive (scrollBy 3)) ed)
        | meButton me == MBWheelDown -> noEff (modifyPanel (mapActive (scrollBy (-3))) ed)
        | press MBLeft ->
            let p = gridPoint t
                mode = case meClicks me of
                         n | n >= 3 -> SelLine
                           | n == 2 -> SelWord
                         _ -> SelChar
                sel = selStart mode p
                ed1 = modifyPanel (\tp -> (mapActive (\x -> x { tmSel = Just sel }) tp) { tpDrag = Just DragSelect }) ed
            in noEff (focusOnly ed1)
        | press MBRight, Just txt <- tmSel t >>= selText (tmScreen t) -> termCopyText txt ed
        | press MBRight -> noEff (focusOnly ed)
        | otherwise -> noEff ed
  where
    lo = computeLayout ed
    press b = mePressed me && not (meDrag me) && meButton me == b
    gut = loTermGutter lo
    gridRow = meRow me - loPanelTop lo - 1
    gridEvent e = gridPx ed (loPanelTop lo + 1, gut) e { meRow = meRow e - loPanelTop lo - 1, meCol = max 0 (meCol e - gut) }
    gridPoint t = (viewLine t (clampRow (meRow me - loPanelTop lo - 1)), max 0 (meCol me - gut))
    clampRow r = max 0 (min (loPanelH lo - 2) r)

-- | The real terminal draws the pictures in the panel in pixels: it can,
-- the cell size is known (pictures are placed by pixel), and nothing is
-- drawn over the panel that the pixels would cover (a menu, a dialog, a
-- popup). Otherwise the renderer shows them as half-block cells.
-- | Whether the panel offers pictures to its programs: the real terminal
-- draws kitty or sixel pixels. Never in the native window (@--gui@): its
-- compositor draws text and chrome only, so a picture a program sent would
-- be accepted and never shown.
termHostGraphics :: Editor -> Bool
termHostGraphics ed = edGfxCaps ed && not (edGuiWindow ed)

termGfxActive :: Editor -> Bool
termGfxActive ed =
  termHostGraphics ed && isJust (edCellPx ed) && tpVisible (edTerm ed)
    && edFocus ed `elem` [FEdit, FExplorer, FTerm]
    && not (edSearchMode ed)
    && isNothing (edDialog ed)
    && isNothing (edCtxMenu ed)
    && isNothing (edLoading ed)
    && (isNothing (edComplete ed) || edFocus ed /= FEdit)

-- | The pointer shape the program in the panel asked for (OSC 22), when
-- the pointer is over the grid.
termPointerAt :: MouseEvent -> Editor -> Maybe String
termPointerAt me ed
  | not (tpVisible (edTerm ed)) = Nothing
  | otherwise = do
      (rows, cols) <- termGridOf lo
      t <- activeTerm (edTerm ed)
      let r = meRow me - loPanelTop lo - 1
          c = meCol me - loTermGutter lo
          shape = vtPointerShape (tmScreen t)
      if r >= 0 && r < rows && c >= 0 && c < cols && not (T.null shape)
        then Just (T.unpack shape) else Nothing
  where lo = computeLayout ed

-- | The terminal showing in the panel has a program that wants mouse
-- reports in pixels (?1016): the driver then asks the real terminal for
-- pixels too, so the reports are exact rather than cell centres.
termWantsPixels :: Editor -> Bool
termWantsPixels ed
  | not (tpVisible (edTerm ed)) = False
  | otherwise = case activeTerm (edTerm ed) of
      Just t | termAlive t ->
        let m = vtModes (tmScreen t)
        in vmMouseEnc m == EncSgrPixels && vmMouse m /= MouseOff
      _ -> False

-- | The pixel position an SGR-Pixels report (?1016) gives the child, for
-- an event already moved to the grid's cells: the real terminal's pixels
-- less the grid's origin when it reported them, else the middle of the
-- cell. Without a known cell size the emulator never takes ?1016.
gridPx :: Editor -> (Int, Int) -> MouseEvent -> MouseEvent
gridPx ed (top, left) me = case edCellPx ed of
  Nothing -> me { mePx = Nothing }
  Just (cw, ch) ->
    let px = case mePx me of
          Just (x, y) -> (max 0 (x - left * cw), max 0 (y - top * ch))
          Nothing -> (meCol me * cw + cw `div` 2, max 0 (meRow me) * ch + ch `div` 2)
    in me { mePx = Just px }

-- | A mouse event while the child is owed the release of a press it was
-- sent ('tpChildPress'): drags and the release go to it with the pointer
-- clamped to the grid, wherever it is (over the header, the document, the
-- status bar), so a drag that ends outside the panel still ends for the
-- child. 'Left': nothing is owed (any more: a fresh press says the
-- release was lost, or the terminal is no longer the one showing), the
-- record is cleared and the event is to be handled as usual.
termChildDrag :: MouseEvent -> Editor -> Either Editor (Editor, [Effect])
termChildDrag me ed = case tpChildPress tp of
  Nothing -> Left ed
  Just tid
    | meButton me `elem` wheel -> Right (ed, [])
    | mePressed me && not (meDrag me) -> Left clear
    | Just t <- activeTerm tp, tmId t == tid, termAlive t, Just (rows, cols) <- termGridOf lo ->
        let ev0 = gridPx ed (loPanelTop lo + 1, loTermGutter lo)
                    me { meRow = clamp (rows - 1) (meRow me - loPanelTop lo - 1)
                       , meCol = clamp (cols - 1) (meCol me - loTermGutter lo) }
            -- pixels clamped to the grid as the cell is
            ev = case (mePx ev0, edCellPx ed) of
              (Just (x, y), Just (cw, ch)) ->
                ev0 { mePx = Just (min (cols * cw - 1) x, min (rows * ch - 1) y) }
              _ -> ev0
            released = not (mePressed me)
            ed1 = if released then clear else ed
        in Right (ed1, [ EffTermWrite tid bs | Just bs <- [encodeMouse (vtModes (tmScreen t)) ev] ])
    | otherwise -> Left clear
  where
    tp = edTerm ed
    lo = computeLayout ed
    wheel = [MBWheelUp, MBWheelDown, MBWheelLeft, MBWheelRight]
    clamp hi x = max 0 (min hi x)
    clear = modifyPanel (\p -> p { tpChildPress = Nothing }) ed

-- | A press on the header: a tab, a button, the key hint; elsewhere it
-- grabs the edge (a double click maximises).
headerMouse :: MouseEvent -> Editor -> (Editor, [Effect])
headerMouse me ed
  -- a right press: the header's menu (signals for the foreground job, the report)
  | mePressed me, not (meDrag me), meButton me == MBRight =
      let ed1 = case termHeaderHitAt ed (meCol me) of
                  Just (HTab i) -> modifyPanel (setActiveIx i) ed
                  _ -> ed
      in noEff (openTermCtxMenu (meRow me) (meCol me) ed1)
  | not (mePressed me) || meDrag me || meButton me /= MBLeft = noEff ed
  | otherwise = case termHeaderHitAt ed (meCol me) of
      Just HActivity -> openActivity ed
      Just (HTab i) -> noEff (focusOnly (modifyPanel (setActiveIx i) ed))
      Just HNew     -> newTerminal ed
      Just HMax     -> noEff (toggleMaximise ed)
      Just HHide    -> noEff (hidePanel ed)
      Just HClose   -> closeTerminalFlow ed
      Just HKey     -> termToggle ed
      Just HInfo    -> grab
      Nothing       -> grab
  where
    grab | meClicks me >= 2 = noEff (toggleMaximise ed)
         | otherwise = noEff (modifyPanel (\p -> p { tpDrag = Just (DragEdge 0) }) ed)

-- | A mouse event while a panel gesture owns the mouse.
termDragMove :: MouseEvent -> Editor -> (Editor, [Effect])
termDragMove me ed = case tpDrag (edTerm ed) of
  Nothing -> noEff ed
  Just g | not (mePressed me) -> noEff (endDrag g)
  Just (DragEdge _) ->
    -- the bottom stays; the top follows the pointer
    let bottom = loPanelTop lo + loPanelH lo
        menuH = if edShowMenu ed then 1 else 0
        top = max (menuH + minDocRows) (min (bottom - minPanelRows) (meRow me))
    in noEff (relayout (modifyPanel (\p -> p { tpHeight = Just (bottom - top), tpMax = False }) ed))
  Just DragSelect -> case activeTerm (edTerm ed) of
    Nothing -> noEff ed
    Just t ->
      let r = meRow me - loPanelTop lo - 1
          rows = loPanelH lo - 1
          -- past the top or bottom edge the view scrolls with the drag
          t1 | r < 0 = scrollBy 1 t
             | r >= rows = scrollBy (-1) t
             | otherwise = t
          p = (viewLine t1 (max 0 (min (rows - 1) r)), max 0 (meCol me - loTermGutter lo))
          t2 = t1 { tmSel = fmap (selExtend p) (tmSel t1) }
      in noEff (modifyPanel (mapActive (const t2)) ed)
  Just DragBar -> case (activeTerm (edTerm ed), termScrollBar ed) of
    (Just t, Just (_, top, h, total, _)) -> noEff (barTo (meRow me - top) h total t ed)
    _ -> noEff ed
  where
    lo = computeLayout ed
    endDrag g =
      let clearEmpty x = case tmSel x of
            Just s | g == DragSelect, isNothing (selBounds (tmScreen x) s) -> x { tmSel = Nothing }
            _ -> x
      in modifyPanel (\p -> (mapActive clearEmpty p) { tpDrag = Nothing }) ed

-- | Scroll so the bar's thumb sits at track offset @rel@.
barTo :: Int -> Int -> Int -> Terminal -> Editor -> Editor
barTo rel h total t ed =
  let win = scrollTrackTarget h total rel
      sb = maxScroll t
  in modifyPanel (mapActive (\x -> x { tmScroll = max 0 (min sb (sb - win)) })) ed

------------------------------------------------------------------------------
-- The driver's callbacks

-- | The terminal's child started: its pid, the program and directory it
-- really runs (the driver resolved @$SHELL@ and an empty directory).
-- A shell the integration knows (bash, zsh, fish, with
-- @terminal-integration@ on) marks its commands, so the panel gives it the
-- mark gutter ('loTermGutter').
termSpawned :: Int -> Int -> FilePath -> FilePath -> Editor -> Editor
termSpawned tid pid prog dir ed =
  let integ = cfgTermIntegration (edConfig ed) && isJust (shellKind prog)
  in modifyPanel (mapTermId tid (\t -> t { tmStatus = TSRunning pid, tmShell = prog, tmCwd = dir, tmInteg = integ
                                         , tmStats = statsSetCwd (T.pack dir) (tmStats t) })) ed

-- | 'termSpawned' as the driver calls it, with what it did about the shell
-- integration: the nonce the integration was started with, which the
-- emulator checks every OSC 633;E command line against ('vtSetNonce'), or
-- 'Nothing' when the shell started plain (another shell, the setting off,
-- or a private directory that could not be made safely), and then there is
-- no mark gutter either.
termStarted :: Int -> Int -> FilePath -> FilePath -> Maybe T.Text -> Editor -> Editor
termStarted tid pid prog dir mnonce ed =
  modifyPanel (mapTermId tid (\t -> t { tmInteg = isJust mnonce
                                      , tmScreen = vtSetNonce (maybe BS.empty TE.encodeUtf8 mnonce) (tmScreen t) }))
    (termSpawned tid pid prog dir ed)

-- | Text the editor types into a shell as keys (no bracketed paste around
-- it): no C0 control but those in @keep@, no DEL, no C1, so nothing in it
-- can act as Enter, an escape sequence or an editing key.
typeable :: String -> T.Text -> T.Text
typeable keep = T.filter (\c -> c `elem` keep || (c >= ' ' && c /= '\DEL' && not (c >= '\x80' && c < '\xa0')))

-- | Is terminal @t@'s shell waiting at an empty prompt (by its marks and
-- the emulator's cursor and line: 'promptEmpty')? 'False' on the alternate
-- screen or with the cursor hidden.
termPromptEmpty :: Terminal -> Bool
termPromptEmpty t =
  let s = tmScreen t
  in not (vtAltActive s) && case vtCursor s of
       Just (r, c) -> let l = liveTop s + r
                      in promptEmpty (tmBlocks t) (l, c) (maybe T.empty fst (vtLineText s l))
       Nothing -> False

termSpawnFailed :: Int -> String -> Editor -> Editor
termSpawnFailed tid why ed =
  setStatus (T.pack ("Cannot start the terminal: " ++ why))
    (modifyPanel (mapTermId tid (\t -> t { tmStatus = TSFailed (T.pack why) })) ed)

-- | Output from a terminal's child: feed the emulator; its replies go back
-- to the child, a bell rings once per batch, the rest is dropped here
-- (plan 0046 §9: none of the child's bytes reach the real terminal; its
-- pictures, cursor colour and pointer shape are re-made by the driver).
termOutput :: Int -> BS.ByteString -> Editor -> (Editor, [Effect])
termOutput tid bytes ed = let (e, effs, _) = termOutputEv 0 tid bytes ed in (e, effs)

-- | 'termOutput' with the monotonic time the output arrived: shell marks
-- become command blocks ('blockMark', which keeps their start and end
-- times), and each mark comes back with the block it left newest, for the
-- coupling ("Cmedit.EditorCouple.termOutputAt") to act on.
termOutputEv :: Double -> Int -> BS.ByteString -> Editor -> (Editor, [Effect], [(ShellMark, CmdBlock)])
termOutputEv now tid bytes ed = case termById tid (edTerm ed) of
  Nothing -> (ed, [], [])
  Just t0 ->
    let showing = termShowing ed && fmap tmId (activeTerm (edTerm ed)) == Just tid
        (t1, evs) = feedTermAt now showing bytes t0
        t2 = foldl applyEvent t1 evs
        (t3, marks) = foldl applyMark (t2, []) [ (l, m) | VtMark l m <- evs ]
        replies = BS.concat [ b | VtReply b <- evs ]
        bell = [ EffBell | any (== VtBell) evs, showing ]
        -- the statistics need the driver's clock (and a last sample of a
        -- command that is ending): 'termMarks' folds the marks in there
        rawMarks = [ (l, m) | VtMark l m <- evs ]
        -- OSC 9 / OSC 777 notifications: sanitize, cap length, and rate-limit
        -- per terminal so a hostile child cannot flood the status bar or host.
        mNote = case listToMaybe [ msg | VtNotify ttl body <- evs, Just msg <- [sanitizeNotify ttl body] ] of
                  Just msg | maybe True (\prev -> now - prev >= notifyCooldownS) (tmLastNotify t3) -> Just msg
                  _ -> Nothing
        t4 = case mNote of
               Just _  -> t3 { tmLastNotify = Just now }
               Nothing -> t3
        ed1 = modifyPanel (mapTermId tid (const t4)) ed
        (ed2, noteEff) = case mNote of
          Nothing  -> (ed1, [])
          Just msg -> if termInSight tid ed1
                        then (ed1, [EffTermNotify msg False])
                        else (setStatus msg ed1, [EffTermNotify msg True])
    in ( ed2
       , [ EffTermWrite tid replies | not (BS.null replies) ] ++ bell
         ++ [ EffTermMarks tid rawMarks | not (null rawMarks) ] ++ noteEff
       , reverse marks )
  where
    applyEvent t ev = case ev of
      VtCwd h d -> t { tmCwd = d, tmCwdOsc = True, tmCwdHost = h, tmStats = statsSetCwd (T.pack d) (tmStats t) }
      VtClipboard _ -> t   -- OSC 52 is deliberately dropped (plan 0046 §9)
      _ -> t
    -- (a mark that changed nothing, such as a D with no command running,
    -- is not reported)
    applyMark (t, acc) (l, m) =
      let bs = blockMark maxBlocks now l m (tmBlocks t)
          t' = t { tmBlocks = bs }
          newest = Seq.lookup 0 bs
      in (t', if newest == Seq.lookup 0 (tmBlocks t) then acc else maybe acc (\b -> (m, b) : acc) newest)

-- | A terminal's child exited with this status (128+n for signal n).
termExited :: Int -> Int -> Editor -> Editor
termExited tid status ed = case termById tid (edTerm ed) of
  Nothing -> ed
  Just _ ->
    -- a command still running when the shell went ends with the shell's status
    let now = statsNow (edTerm ed)
        end t = let !st = statsEnd now (Just status) (tmStats t)
                in t { tmStatus = TSExited status, tmStats = st, tmSigAt = Nothing, tmSyncHold = Nothing
                     , tmPaused = Nothing }
        unsent p = if tpFocusSent p == Just tid then p { tpFocusSent = Nothing } else p
    in modifyPanel (mapTermId tid end . unsent) ed

-- | Derived after every batch: every terminal's grid matches what the
-- layout gives the panel, and the driver resizes each pty that changed.
-- Hidden, the terminals keep their last size.
termSyncSize :: Editor -> (Editor, [Effect])
termSyncSize ed0 =
  let (ed, hostEffs) = termSyncHost ed0
      (ed', effs) = termSyncGrid ed
  in (ed', hostEffs ++ effs)

-- | What the real terminal can do, pushed into every emulator
-- ('vtSetHost'): its cell size and whether it draws pixels. A new cell
-- size is also a new pixel size for each pty ('EffTermResize' carries the
-- grid; the driver adds the pixels).
termSyncHost :: Editor -> (Editor, [Effect])
termSyncHost ed =
  let host = VtHost { vhCellPx = edCellPx ed, vhGraphics = termHostGraphics ed }
      ts = termList (edTerm ed)
      stale = [ t | t <- ts, vtHost (tmScreen t) /= host ]
      setH t = t { tmScreen = vtSetHost host (tmScreen t)
                 , tmSyncHold = fmap (\h -> h { shScreen = vtSetHost host (shScreen h) }) (tmSyncHold t) }
      pxChanged t = vhCellPx (vtHost (tmScreen t)) /= vhCellPx host
  in if null stale then noEff ed
     else ( modifyPanel (mapTerms (\t -> if vtHost (tmScreen t) == host then t else setH t)) ed
          , [ EffTermResize (tmId t) (vtSize (tmScreen t)) | t <- stale, termAlive t, pxChanged t ] )

termSyncGrid :: Editor -> (Editor, [Effect])
termSyncGrid ed = case termGridOf (computeLayout ed) of
  Just (rows, cols) | tpVisible (edTerm ed), termCount (edTerm ed) > 0 ->
    let stale = [ t | t <- termList (edTerm ed), gridSize t /= (rows, cols) ]
        fix t | gridSize t == (rows, cols) = t
              | otherwise =
                  let s' = resizeVt rows cols (tmScreen t)
                  in t { tmScreen = s'
                       , tmScroll = min (tmScroll t) (vtScrollbackLen s')
                       , tmSyncHold = Nothing }
    in if null stale then noEff ed
       else ( modifyPanel (mapTerms fix) ed
            , [ EffTermResize (tmId t) (rows, cols) | t <- stale, termAlive t ] )
  _ -> noEff ed

-- | The driver's answer to 'EffTermBusy': the live terminals running a
-- command. Nothing running goes ahead; otherwise ask.
termBusyAnswer :: TermAsk -> [Int] -> Editor -> (Editor, [Effect])
termBusyAnswer ask busy ed = case ask of
  AskQuit
    | null busy -> quit ed
    | otherwise ->
        noEff (openDialog (mkConfirm DKConfirmQuitTerm "Running Commands"
                 (T.pack (busyText busy ++ " Quit anyway?")) ["Quit", "Cancel"]) ed)
  AskClose tid
    | tid `notElem` busy -> closeTerminalNow tid ed
    | otherwise ->
        noEff (openDialog (mkConfirm DKConfirmCloseTerm "Close Terminal"
                 (T.pack (busyText [tid] ++ " Close it anyway?")) ["Close", "Cancel"])
                 (modifyPanel (\p -> p { tpPendingClose = Just tid }) ed))
  where
    busyText ids = case ids of
      [i] -> "Terminal " ++ name i ++ " is running a command."
      _   -> show (length ids) ++ " terminals are running commands."
    name i = case termIndex i (edTerm ed) of
      Just ix -> show (ix + 1)
      Nothing -> ""

-- | The quit gate: with live terminals, ask the driver what they run first.
termQuitGate :: Editor -> (Editor, [Effect])
termQuitGate ed
  | any termAlive (termList (edTerm ed)) = (ed, [EffTermBusy AskQuit])
  | otherwise = quit ed

-- | The answers of 'DKConfirmQuitTerm' and 'DKConfirmCloseTerm'.
termConfirm :: DialogKind -> Int -> Editor -> (Editor, [Effect])
termConfirm kind btn ed = case kind of
  DKConfirmQuitTerm | btn == 0 -> quit (closeDialog ed)
  DKConfirmCloseTerm | btn == 0, Just tid <- tpPendingClose (edTerm ed) -> closeTerminalNow tid (closeDialog ed)
  DKConfirmKillTerm | btn == 0, Just (tid, rid) <- tpPendingKill (edTerm ed) ->
    let ed0 = closeDialog (modifyPanel (\p -> p { tpPendingKill = Nothing }) ed)
    in case termById tid (edTerm ed0) of
         Just t | termAlive t, Just r <- statsCurrent (tmStats t), crId r == rid ->
           let (ed1, effs) = signalTermId tid PSKill ed0
           in (setStatus "Sent SIGKILL" ed1, effs)
         _ -> noEff (setStatus "That command has already ended" ed0)
  _ -> noEff (closeDialog (modifyPanel (\p -> p { tpPendingClose = Nothing, tpPendingKill = Nothing }) ed))

-- | Ids of every live terminal (the driver's exit sweep closes them all
-- anyway; this is for tests and the report).
liveTermIds :: Editor -> [Int]
liveTermIds ed = [ tmId t | t <- termList (edTerm ed), termAlive t ]

------------------------------------------------------------------------------
-- Process statistics (plan 0046 §7, phase H3)
--
-- The driver samples each terminal's process tree on a timer
-- ("Cmedit.TermDrv": never on the output path) and hands every snapshot to
-- 'termSample'; shell marks come through 'termMarks'. Both fold into the
-- terminal's 'tmStats', which the header ('liveInfo') and the Terminal
-- Activity report read.

-- | The live terminals, for the sampler's schedule. O(terminals).
termSampleWants :: Editor -> [SampWant]
termSampleWants ed =
  [ SampWant (tmId t) pid (statsHasMarks st) (statsBusy st)
  | t <- termList (edTerm ed), TSRunning pid <- [tmStatus t], let st = tmStats t ]

-- | The driver's clock, as of now.
termSetClock :: TermClock -> Editor -> Editor
termSetClock clk = modifyPanel (\p -> p { tpClock = Just clk })

-- | A command signalled from the editor counts as ended by that signal
-- when it ends within this many seconds (see 'tmSigAt').
sigGraceSecs :: Double
sigGraceSecs = 3

-- | One sample of terminal @tid@'s process tree.
termSample :: TermClock -> Int -> ProcSnapshot -> Editor -> (Editor, [Effect])
termSample clk tid sn ed0 = case termById tid (edTerm ed) of
  Nothing -> noEff ed
  Just t ->
    let st0 = tmStats t
        shellPgid = maybe (snShellPid sn) psPgid (find ((== snShellPid sn) . psPid) (snProcs sn))
        -- Without marks the command ends when the foreground group is the
        -- shell's again, and nothing says how. If the editor has just
        -- signalled it, that is how.
        ending = not (statsHasMarks st0) && snFgPgid sn == Just shellPgid
        st1 = case (tmSigAt t, statsCurrent st0) of
          (Just (rid, code, at), Just r)
            | ending, crId r == rid, snTime sn - at <= sigGraceSecs -> statsEnd (snTime sn) (Just code) st0
          _ -> st0
        !st2 = statsSample sn st1
        t' = t { tmStats = st2, tmSigAt = if statsBusy st2 then tmSigAt t else Nothing }
    in finishedNote tid st0 st2 (modifyPanel (mapTermId tid (const t')) ed)
  where ed = termSetClock clk ed0

-- | Shell marks of terminal @tid@, stamped by the driver. A command that is
-- ending gets the snapshot the driver has just taken as its last sample,
-- folded in before the mark that closes it.
termMarks :: TermClock -> Int -> Maybe ProcSnapshot -> [(Int, ShellMark)] -> Editor -> (Editor, [Effect])
termMarks clk tid msn marks ed0 = case termById tid (edTerm ed) of
  Nothing -> noEff ed
  Just t ->
    let st0 = tmStats t
        cwd = T.pack (tmCwd t)
        mark line mk = statsMark (tcMono clk) (tcWall clk) line mk cwd
        step (st, sn) (line, mk) = case (mk, sn) of
          (MarkDone _, Just s) | statsBusy st -> (mark line mk (statsSample s st), Nothing)
          _ -> (mark line mk st, sn)
        !st1 = fst (foldl' step (st0, msn) marks)
        t' = t { tmStats = st1, tmSigAt = if statsBusy st1 then tmSigAt t else Nothing }
    in finishedNote tid st0 st1 (modifyPanel (mapTermId tid (const t')) ed)
  where ed = termSetClock clk ed0

-- | Was a command of terminal @tid@ in sight when it ended: the panel
-- shows that terminal and has the keys? (The driver adds the third
-- condition, the window's focus.)
termInSight :: Int -> Editor -> Bool
termInSight tid ed =
  let tp = edTerm ed
  in termShowing ed && tpFocused tp && fmap tmId (activeTerm tp) == Just tid

-- | After a fold: if a command finished and ran long enough
-- (@terminal-notify-after@), say so. Out of sight the status bar says it
-- now; in sight the driver says it only if the window is unfocused.
finishedNote :: Int -> TermStats -> TermStats -> Editor -> (Editor, [Effect])
finishedNote tid before after ed
  | statsFinished after > statsFinished before
  , Just r <- listToMaybe (statsRuns after)
  , Just msg <- longRunNote (cfgTermNotifyAfter (edConfig ed)) r =
      if termInSight tid ed then (ed, [EffTermNotify msg False])
      else (setStatus msg ed, [EffTermNotify msg True])
  | otherwise = noEff ed

------------------------------------------------------------------------------
-- The header's menu

-- | The menu of the panel's header (a right press there, Shift+F10 while
-- the panel has the keys): signals for the foreground job, the report,
-- the tab.
openTermCtxMenu :: Int -> Int -> Editor -> Editor
openTermCtxMenu row col ed =
  let mt = activeTerm (edTerm ed)
      alive = maybe False termAlive mt
      running = maybe False termRunningCmd mt
      paused = maybe False (\t -> termAlive t && isJust (tmPaused t)) mt
      item l k a = CtxItem l k (CxAction a)
      sigGroup1 =
        [ item "Interrupt (SIGINT)" "" MATermInterrupt | alive ]
        ++ [ item "Terminate (SIGTERM)" "" MATermTerminate | running ]
        ++ [ item "Kill (SIGKILL)" "" MATermKill | running ]
      sigGroup2 =
        [ item "Pause (SIGSTOP)" "" MATermPause | running ]
        ++ [ item "Resume (SIGCONT)" "" MATermResume | paused ]
      sepIf xs = if null xs then [] else xs ++ [CtxSep]
      es = sepIf sigGroup1 ++ sepIf sigGroup2
           -- (plain F9 is the child's while the panel has the keys)
           ++ [ item "Terminal Activity" (if tpFocused (edTerm ed) then "Shift+F9" else "F9") MATermActivity, CtxSep
              , item "New Terminal" "" MANewTerminal
              , item "Close Terminal" "" MACloseTerminal ]
  in ed { edCtxMenu = Just (mkCtxMenu row col es), edStatus = "", edHoverUrl = Nothing, edOpsFromDir = False }

-- | Shift+F10 in the panel: the header's menu, under the active tab.
termCtxAtHeader :: Editor -> Editor
termCtxAtHeader ed =
  let lo = computeLayout ed
      col = case [ hsCol s | s <- termHeaderSegs ed, hsItem s == HTab (tpActive (edTerm ed)) ] of
              (c : _) -> c + 1
              [] -> 1
  in openTermCtxMenu (loPanelTop lo) col ed

------------------------------------------------------------------------------
-- The Terminal Activity report
--
-- An ordinary read-only Markdown document at 'reportPath', like the manual:
-- find, selection, copy and word wrap are the editor's own. The driver
-- regenerates it from its clock ('reportRefresh'); a regeneration is not an
-- edit (no undo step, not modified, no journal, no lint, no navigation
-- stop) and keeps the cursor on the command it was on.

-- | The status-bar hint while the report is the active document.
reportHint :: T.Text
reportHint = "Terminal Activity \x2014 live \x00b7 Enter jump \x00b7 r rerun \x00b7 c copy \x00b7 k interrupt \x00b7 e CSV"

-- | The report's CSV export, a document of the editor's own making.
reportCsvPath :: FilePath
reportCsvPath = "cmedit://terminal-activity.csv"

-- | The terminals of the report, in its order: the tabs, then the closed
-- terminals (newest first).
reportTerms :: Editor -> ([ReportRef], [ReportTerm])
reportTerms ed =
  let tp = edTerm ed
      live = [ ( RefLive (tmId t)
               , ReportTerm (T.pack ("Terminal " ++ show i)) (T.pack (tmCwd t)) (T.pack (tmShell t))
                            (termAlive t) (tmStats t) )
             | (i, t) <- zip [1 :: Int ..] (termList tp) ]
      closed = [ (RefClosed i, ReportTerm (ctName c) (T.pack (ctCwd c)) (T.pack (ctShell c)) False (ctStats c))
               | (i, c) <- zip [0 ..] (closedList tp) ]
  in unzip (live ++ closed)

-- | The report's text at this clock.
reportText :: TermClock -> [ReportTerm] -> T.Text
reportText clk terms =
  let mem = maximum (0 : [ snMemTotal sn | rt <- terms, Just sn <- [statsLastSample (rtStats rt)] ])
  in renderReportTz (tcZone clk) (tcMono clk) (tcWall clk) mem terms

-- | Open the report (Terminal ▸ Terminal Activity, View, the header's @≡@,
-- F9), or switch to it. The driver fills it in at once ('EffTermReport').
openActivity :: Editor -> (Editor, [Effect])
openActivity ed0
  | not (tpAvailable (edTerm ed0)) = noEff (setStatus termUnavailableMsg ed0)
  | otherwise = case findOpenIndex reportPath ed of
      Just k -> ((switchToFile k ed) { edStatus = reportHint, edFocus = FEdit, edSearchMode = False }, [EffTermReport])
      Nothing ->
        let ed1 | isPristine ed = ed
                | otherwise     = pushActive ed
        in ( installPseudoDoc reportPath True (fromText "# Terminal Activity\n") reportHint (freshDocId ed1)
           , [EffTermReport] )
  where ed = pushNavIfFar (Just reportPath) origin ed0

-- | How often (seconds) the active report regenerates: twice a second
-- while a command runs, once a second otherwise (its clock). 'Nothing':
-- it is not the active document.
reportInterval :: Editor -> Maybe Double
reportInterval ed
  | not (reportActive ed) = Nothing
  | any (statsBusy . tmStats) (termList (edTerm ed)) = Just 0.5
  | otherwise = Just 1

-- | Regenerate the report at the driver's clock, when it is the active
-- document (an inactive one is regenerated when it is switched to).
-- @fresh@: it has just become the active document, so the status bar gets
-- its hint.
reportRefresh :: Bool -> TermClock -> Editor -> Editor
reportRefresh fresh clk ed0
  | not (reportActive ed) = ed
  | otherwise =
      let (refs, terms) = reportTerms ed
          ed1 = installReport refs (reportText clk terms) ed
      in if fresh && (T.null (edStatus ed1) || "File " `T.isPrefixOf` edStatus ed1)
           then setStatus reportHint ed1 else ed1
  where ed = termSetClock clk ed0

-- | Replace the report's text without disturbing the reader: the cursor
-- stays on the command (or, in the running command's block, the row) it
-- was on, else on the same line number; the view scrolls by as much as
-- that line moved, so it stays where it was on the screen; a selection is
-- kept while its lines exist. Not an edit: no undo step, not modified,
-- no navigation stop; only the document's own counter moves (the
-- highlight cache is keyed on it).
{-# NOINLINE installReport #-}
installReport :: [ReportRef] -> T.Text -> Editor -> Editor
installReport refs txt ed =
  let old = edBuffer ed
      buf = fromText txt
      oldLs = toList (bufLines old)
      newLs = toList (bufLines buf)
      n = lineCount buf
      Pos l c = edCursor ed
      -- where its line went (the same number when it is nobody's), then
      -- clamped: a selection moves by as much as the line did, and goes
      -- when its other end is past the new text
      lr = relocate (tpReport (edTerm ed)) refs oldLs newLs l
      d = lr - l
      l' = max 0 (min (n - 1) lr)
      clampCol ln col = min col (T.length (getLine' ln buf))
      anchor = case edSelAnchor ed of
        Just (Pos al ac) | al + d >= 0, al + d < n -> Just (Pos (al + d) (clampCol (al + d) ac))
        _ -> Nothing
  in ed { edBuffer = buf, edSavedBuffer = buf, edModified = False
        , edCursor = Pos l' (clampCol l' c), edSelAnchor = anchor
        -- (never past the end: a report that fits shows from its top)
        , edTop = if d == 0 then min (edTop ed) (max 0 (n - 1))
                  else max 0 (min (max 0 (n - loTextHeight (computeLayout ed))) (edTop ed + d))
        , edDocSeq = edDocSeq ed + 1
        , edTerm = (edTerm ed) { tpReport = refs } }

-- Where the cursor's line went: the line of the same command of the same
-- terminal nearest to where it was; inside the running command's block,
-- the same row of the block; anything else keeps its line number.
relocate :: [ReportRef] -> [ReportRef] -> [T.Text] -> [T.Text] -> Int -> Int
relocate oldRefs newRefs oldLs newLs l = case reportLocate oldLs l of
  Just (ti, Just rid)
    | Just ti' <- newTermIx ti ->
        let own = fromMaybe False (fmap ((== Just rid) . reportRunAt) (listToMaybe (drop l oldLs)))
            cands = [ i | (i, ln) <- zip [0 ..] newLs, reportRunAt ln == Just rid
                        , reportLocate newLs i == Just (ti', Just rid) ]
            nearest = minimumBy (comparing (\i -> abs (i - l))) cands
            -- a row of the running block that has no id of its own: the
            -- same distance below the block's first line
            headOld = lastIdLine oldLs l rid
            inBlock = [ h + (l - ho) | not own, Just ho <- [headOld], h <- take 1 cands
                                     , reportLocate newLs (h + (l - ho)) == Just (ti', Just rid) ]
        in case (inBlock, cands) of
             (x : _, _) -> x
             (_, [])    -> l
             _          -> nearest
  _ -> l
  where
    newTermIx ti = case listToMaybe (drop ti oldRefs) of
      Just ref@(RefLive _) -> lookup ref (zip newRefs [0 ..])
      _ -> if ti < length newRefs then Just ti else Nothing
    lastIdLine ls from rid =
      listToMaybe [ i | i <- [from, from - 1 .. max 0 (from - 64)]
                      , fmap reportRunAt (listToMaybe (drop i ls)) == Just (Just rid) ]

-- | The terminal and the command the cursor's line is about.
data ReportAt = ReportAt
  { raRef  :: !ReportRef
  , raName :: !String          -- ^ "Terminal 2".
  , raRun  :: !(Maybe CmdRun)  -- ^ The command of the line, if it is a command's.
  }

reportAt :: Editor -> Maybe ReportAt
reportAt ed = do
  let tp = edTerm ed
  (ti, mrid) <- reportLocate (toList (bufLines (edBuffer ed))) (posLine (edCursor ed))
  ref <- listToMaybe (drop ti (tpReport tp))
  st <- case ref of
    RefLive tid -> tmStats <$> termById tid tp
    RefClosed i -> ctStats <$> Seq.lookup i (tpClosed tp)
  let name = case ref of
        RefLive tid -> maybe "The terminal" (\i -> "Terminal " ++ show (i + 1)) (termIndex tid tp)
        RefClosed _ -> "That terminal"
      run = mrid >>= \rid -> find ((== rid) . crId) (maybe id (:) (statsCurrent st) (statsRuns st))
  pure (ReportAt ref name run)

-- | The report's own keys, while it is the active document and has the
-- keys: Enter (jump to the command's output), @r@ (run it again), @c@
-- (copy its command line), @k@ / @K@ (interrupt / kill what its terminal
-- runs), @e@ (the history as a CSV table). 'Nothing': not one of them, the
-- key is the editor's (navigation, find, selection, the menus). On a line
-- that is no command's they do nothing.
reportKey :: Key -> Editor -> Maybe (Editor, [Effect])
reportKey key ed
  | not (reportActive ed) = Nothing
  | otherwise = case key of
      KEnter    -> Just (onRun reportJump)
      KChar 'r' -> Just (onRun reportRerun)
      KChar 'c' -> Just (onRun reportCopy)
      KChar 'k' -> Just (onTerm (reportSignal False))
      KChar 'K' -> Just (onTerm (reportSignal True))
      KChar 'e' -> Just (openActivityCsv ed)
      _ -> Nothing
  where
    onRun f = case reportAt ed of
      Just ra | Just r <- raRun ra -> f ra r ed
      _ -> noEff ed
    onTerm f = maybe (noEff ed) (\ra -> f ra ed) (reportAt ed)

-- Show the panel with terminal @tid@ in front and give it the keys.
revealTerm :: Int -> Editor -> Editor
revealTerm tid ed0 =
  let ed1 = if tpVisible (edTerm ed0) then ed0 else relayout (modifyPanel (\p -> p { tpVisible = True }) ed0)
      ed2 = case termIndex tid (edTerm ed1) of
              Just i  -> modifyPanel (setActiveIx i) ed1
              Nothing -> ed1
  in focusOnly ed2

-- Enter: the terminal scrolled to where the command's output starts.
reportJump :: ReportAt -> CmdRun -> Editor -> (Editor, [Effect])
reportJump ra r ed = case raRef ra of
  RefClosed _ -> noEff (setStatus "That terminal is closed \x2014 its output is gone" ed)
  RefLive tid -> case termById tid (edTerm ed) of
    Nothing -> noEff ed
    Just t ->
      let ed1 = revealTerm tid ed
          s = tmScreen t
          why msg = noEff (setStatus msg ed1)
      in if edFocus ed1 /= FTerm then noEff ed1 else case crLine r of
           Nothing -> why "Without shell integration cmedit does not know where this command's output starts"
           Just line
             | line < vtFirstAbs s -> why "That output has left the scrollback"
             | otherwise ->
                 let back = max 0 (min (maxScroll t) (liveTop s - line))
                 in noEff (modifyPanel (mapTermId tid (\x -> x { tmScroll = back, tmSel = Nothing })) ed1)

-- r: run the command again in its terminal. A command line the shell
-- reported is run; one read from the process table (no shell integration:
-- its quoting is lost) is only typed, for the user to check.
reportRerun :: ReportAt -> CmdRun -> Editor -> (Editor, [Effect])
reportRerun ra r ed = case raRef ra of
  RefClosed _ -> noEff (setStatus "That terminal is closed" ed)
  RefLive tid -> case termById tid (edTerm ed) of
    Just t
      | T.null (crCmd r) -> noEff (setStatus "The command line is not known" ed)
      | termDead t -> noEff (setStatus (T.pack (raName ra ++ "'s shell has exited")) ed)
      | statsBusy (tmStats t) -> noEff (setStatus (T.pack (raName ra ++ " is running a command")) ed)
      | otherwise ->
          let ed1 = modifyPanel (mapTermId tid snapLive) (revealTerm tid ed)
              bytes = TE.encodeUtf8 (typeable "" (crCmd r))
          in if crExact r && crTrusted r
               then if termPromptEmpty t
                      then (ed1, [EffTermWrite tid (bytes <> "\r")])
                      else noEff (setStatus "Rerun skipped: the prompt has input" ed1)
               else ( setStatus (if crExact r
                                   then "Typed, not run: the shell integration did not report this command line \x2014 check it, then Enter"
                                   else "Typed, not run: without shell integration the command line is an estimate \x2014 check it, then Enter") ed1
                    , [EffTermWrite tid bytes] )
    Nothing -> noEff ed

-- c: the command line on the clipboard.
reportCopy :: ReportAt -> CmdRun -> Editor -> (Editor, [Effect])
reportCopy _ r ed
  | T.null (crCmd r) = noEff (setStatus "The command line is not known" ed)
  | otherwise = (setClipboard (T.copy (crCmd r)) "Copied the command line" ed, [EffCopy (crCmd r)])

-- k / K: interrupt, or (after a prompt) kill, what the line's terminal runs.
reportSignal :: Bool -> ReportAt -> Editor -> (Editor, [Effect])
reportSignal kill ra ed = case raRef ra of
  RefClosed _ -> noEff (setStatus "That terminal is closed" ed)
  RefLive tid -> case termById tid (edTerm ed) of
    Just t | termAlive t, Just r <- statsCurrent (tmStats t) ->
      let cmd = if T.null (crCmd r) then "the running command" else T.take 60 (crCmd r)
      in if kill
           then noEff (openDialog (setFocus 1 (mkConfirm DKConfirmKillTerm "Kill Command"
                         ("Kill " <> cmd <> " in " <> T.pack (raName ra) <> " (SIGKILL)?\nIt cannot clean up after itself.")
                         ["Kill", "Cancel"]))
                         (modifyPanel (\p -> p { tpPendingKill = Just (tid, crId r) }) ed))
           else let (ed1, effs) = signalTermId tid PSInt ed
                in (setStatus ("Sent SIGINT to " <> cmd) ed1, effs)
    _ -> noEff (setStatus (T.pack ("Nothing is running in " ++ raName ra)) ed)

-- | e: every finished command as a CSV document in the table view (sort it,
-- filter it, Save As). It is the editor's own document until saved under a
-- name; pressing @e@ again refills it.
openActivityCsv :: Editor -> (Editor, [Effect])
openActivityCsv ed0 =
  let txt = reportCsv (snd (reportTerms ed0))
      buf = fromText txt
      rows = max 0 (lineCount buf - 1)
      ed1 = case findOpenIndex reportCsvPath ed0 of
              Just k  -> switchToFile k ed0
              Nothing -> freshDocId (pushActive ed0)
      status = T.pack (show rows ++ " finished command" ++ (if rows == 1 then "" else "s")
                       ++ " \x2014 Save As (Ctrl+Shift+S) keeps the table")
      ed2 = (installPseudoDoc reportCsvPath False buf status ed1)
              { edDocSeq = edDocSeq ed1 + 1 }
  in noEff (setStatus status (enterCsv ed2))
-- Command blocks (phase H2)

-- | Scroll the active terminal so the previous (@-1@) or next (@1@)
-- command's prompt is the top row; past the last one the view returns to
-- the live screen.
termJumpCmd :: Int -> Editor -> Editor
termJumpCmd dir ed = case activeTerm (edTerm ed) of
  Nothing -> ed
  Just t ->
    let scr = tmScreen t
        top = viewLine t 0
        prompts = [ b | b <- blockList t, cbPrompt b >= vtFirstAbs scr ]
        target | dir < 0 = listToMaybe [ b | b <- prompts, cbPrompt b < top ]
               | otherwise = listToMaybe (reverse [ b | b <- prompts, cbPrompt b > top ])
        scrollTo b x = x { tmScroll = max 0 (min (maxScroll x) (liveTop scr - cbPrompt b)) }
    in case target of
         Just b -> setStatus (blockSummary 0 b) (modifyPanel (mapActive (scrollTo b)) ed)
         Nothing | dir > 0 -> setStatus "The latest command" (modifyPanel (mapActive snapLive) ed)
                 | otherwise -> setStatus "No earlier command in the scrollback" ed

-- | The command block whose prompt is on a row of the panel's grid.
blockOnRow :: Terminal -> Int -> Maybe CmdBlock
blockOnRow t r
  | vtAltActive (tmScreen t) = Nothing   -- the rows show a full-screen program, not the blocks
  | otherwise = blockAt (viewLine t r) (tmBlocks t)

-- | A click on a block's mark selects its output (whole lines).
selectBlockOutput :: CmdBlock -> Editor -> Editor
selectBlockOutput b ed = case (cbOutput b, cbEnd b) of
  (Just o, Just e) | e > o ->
    setStatus (blockSummary 0 b <> " \x2014 output selected (Ctrl+C copies)")
      (modifyPanel (mapActive (\t -> t { tmSel = Just (TermSel (o, 0) (e - 1, 0) SelLine) })) ed)
  (Just _, Nothing) -> setStatus (blockSummary 0 b) ed
  _ -> setStatus (blockSummary 0 b <> " \x2014 no output") ed

-- | The panel's gutter marks for the rows it shows: (grid row, glyph,
-- failed?) per command block whose prompt is on screen. ✓ success, ✗
-- failure, ● running, · finished with no status.
termGutterMarks :: Terminal -> Int -> [(Int, Char, Maybe Bool)]
termGutterMarks t rows
  | vtAltActive (tmScreen t) = []   -- the alternate screen hides the blocks' rows
  | otherwise =
  let top = viewLine t 0
      bs = blocksInView top (top + rows - 1) (tmBlocks t)
      glyph b | blockRunning b = Just ('\x25cf', Nothing)
              | isNothing (cbOutput b) = Nothing
              | otherwise = case cbExit b of
                  Just 0 -> Just ('\x2713', Just False)
                  Just _ -> Just ('\x2717', Just True)
                  Nothing -> Just ('\x00b7', Just False)
  in [ (cbPrompt b - top, g, f) | b <- bs, Just (g, f) <- [glyph b] ]

-- | Rows of the panel's scroll bar that mark a failed command.
termFailMarks :: Editor -> [Int]
termFailMarks ed = case (activeTerm (edTerm ed), termScrollBar ed) of
  (Just t, Just (_, top, h, total, _)) | total > 0, not (vtAltActive (tmScreen t)) ->
    let first = vtFirstAbs (tmScreen t)
        rowOf l = top + min (h - 1) (((l - first) * h) `div` total)
    in dedupe [ rowOf (cbPrompt b) | b <- blockList t, blockFailed b, cbPrompt b >= first ]
  _ -> []
  where dedupe = foldr (\x acc -> if x `elem` take 1 acc then acc else x : acc) []

------------------------------------------------------------------------------
-- Links in output (phase H2)

-- | The link under a cell of the grid: an OSC 8 hyperlink the child drew
-- (a @file:@ or http(s) target; its cells are never sent on to the real
-- terminal), else a URL or a path-like word in the line's text
-- ('linkCandidates'). (absolute line, first cell, cell after the last,
-- target).
termLinkAt :: Terminal -> Int -> Int -> Maybe (Int, Int, Int, LinkTarget)
termLinkAt t r c
  | r < 0 || c < 0 || r >= fst (gridSize t) = Nothing
  | otherwise = case osc8 of
      Just l -> Just l
      Nothing -> textLink
  where
    scr = tmScreen t
    line = viewLine t r
    cells = vtViewCells scr (tmScroll t) r
    osc8 = do
      cell <- listToMaybe (drop c cells)
      u <- cellLink cell
      tgt <- linkFromOsc8 u
      let same x = cellLink x == Just u
          from = c - length (takeWhile same (reverse (take c cells)))
          to = c + length (takeWhile same (drop c cells))
      pure (line, from, to, tgt)
    -- on the alternate screen (less, top) the text is what it shows, not
    -- the primary screen's line behind it
    textLink = do
      txt <- if vtAltActive scr then Just (cellsText cells) else fst <$> vtLineText scr line
      lc <- linkAtCell txt c
      pure (line, charToCell txt (lcFrom lc), charToCell txt (lcTo lc), lcTarget lc)
    cellsText cs = T.concat [ T.cons (cellChar x) (cellComb x) | x <- cs, cellChar x /= '\0' ]   -- a wide glyph's continuation

-- | What the hover hint says for a link ("Ctrl+Click to open …").
linkLabel :: LinkTarget -> T.Text
linkLabel tgt = case tgt of
  LinkUrl u -> u
  LinkPath p l c -> T.pack (p ++ maybe "" (\n -> ':' : show n) l ++ maybe "" (\n -> ':' : show n) (l >> c))

-- | The pointer moved over the grid: a URL is a link at once; a path is
-- one once the driver has found the file ('termLinkResolved'), so a word
-- that only looks like a path is never underlined.
termHover :: Terminal -> Maybe (Int, Int, Int, LinkTarget) -> Editor -> (Editor, [Effect])
termHover t ml ed = case ml of
  Nothing
    | isNothing (pcHover pc) -> noEff ed
    | otherwise -> noEff (setHover Nothing (setHoverUrl Nothing ed))
  Just (line, from, to, tgt)
    | Just h <- pcHover pc, thTid h == tmId t, thLine h == line, thFrom h == from, thTo h == to -> noEff ed
    | otherwise ->
        let h = TermHover (tmId t) line from to
        in case tgt of
             LinkUrl u -> noEff (setHover (Just (h (Just (HUrl u)))) (setHoverUrl (Just u) ed))
             LinkPath{} -> ( setHover (Just (h Nothing)) (setHoverUrl Nothing ed)
                           , [EffTermLink (LinkReq LinkHover (tmId t) line from to (tmCwd t) tgt)] )
  where
    pc = tpCouple (edTerm ed)
    setHover x = modifyPanel (\p -> p { tpCouple = (tpCouple p) { pcHover = x } })

-- | Ctrl+Click on a link: a URL goes to the browser; a path to the driver,
-- which opens the file it names (through the usual open, so a PDF, a
-- picture or a table lands in its view) at the line it gives.
termOpenLink :: Terminal -> (Int, Int, Int, LinkTarget) -> Editor -> (Editor, [Effect])
termOpenLink t (line, from, to, tgt) ed0 = case tgt of
  LinkUrl u -> (setStatus ("Opening " <> u) ed, [EffOpenUrl (T.unpack u)])
  LinkPath{} -> (ed, [EffTermLink (LinkReq LinkOpen (tmId t) line from to (tmCwd t) tgt)])
  where ed = modifyPanel (\p -> p { tpCouple = (tpCouple p) { pcHover = Nothing } }) (setHoverUrl Nothing ed0)

-- | The driver's answer to a hover: the file a path names (absolute), or
-- that there is none. Dropped when the pointer has moved on.
termLinkResolved :: LinkReq -> Maybe FilePath -> Editor -> Editor
termLinkResolved req found ed = case pcHover (tpCouple (edTerm ed)) of
  Just h | thTid h == lkTid req, thLine h == lkLine req, thFrom h == lkFrom req, thTo h == lkTo req ->
    let tgt = case (found, lkTarget req) of
          (Just p, LinkPath _ l c) -> HFile p l c
          _ -> HNone
        ed1 = modifyPanel (\p -> p { tpCouple = (tpCouple p) { pcHover = Just h { thTarget = Just tgt } } }) ed
    in case tgt of
         HFile{} -> setHoverUrl (Just (linkLabel (lkTarget req))) ed1
         _ -> ed1
  _ -> ed

-- | The hovered link's cells on a grid row, when it is one (for the
-- underline): (first cell, cell after the last).
termHoverSpan :: Editor -> Terminal -> Int -> Maybe (Int, Int)
termHoverSpan ed t r = case pcHover (tpCouple (edTerm ed)) of
  Just h | thTid h == tmId t, thLine h == viewLine t r, isJust (edHoverUrl ed)
         , Just tg <- thTarget h, tg /= HNone -> Just (thFrom h, thTo h)
  _ -> Nothing
