{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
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
--    Ctrl+Shift+` (a new terminal) and F10 (the menu bar), handled by
--    the hub before 'handleTermKey';
--  * Shift+PgUp\/PgDn\/Home\/End (scroll back), Ctrl+PgUp\/PgDn (the
--    previous\/next terminal), and Ctrl+C while text is selected (copy);
--  * on a terminal whose child has exited, Enter (restart) and Ctrl+D or
--    Ctrl+W (close).
module Cmedit.EditorTerm where

import qualified Data.ByteString as BS
import Data.Foldable (toList)
import Data.Maybe (fromMaybe, isJust, isNothing)
import qualified Data.Text as T
import System.FilePath (isAbsolute, takeDirectory)

import Cmedit.ConfigFile (Config(..))
import Cmedit.Dialog
import Cmedit.Menu (MenuAction(..))
import Cmedit.TermPanel
import Cmedit.TermTypes
import Cmedit.Types
import Cmedit.VtKeys (encodeKey, encodeMouse, encodePaste)
import Cmedit.VtScreen

import Cmedit.EditorState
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

-- | The focus the panel hands back to: the search view or the document.
docFocus :: Editor -> Focus
docFocus = contentFocus

-- | Keep 'tpFocused' in step with where the keys went: set by 'FTerm',
-- cleared by the document, the search view and the explorer, kept across
-- menus, dialogs and pickers (so closing them returns to the panel). A
-- panel that stopped showing gives the focus back.
syncTermFocus :: Editor -> Editor
syncTermFocus ed
  | edFocus ed == FTerm, not (termShowing ed) = setTF False ed { edFocus = docFocus ed }
  | edFocus ed == FTerm = setTF True ed
  | edFocus ed `elem` [FEdit, FSearch, FExplorer] = setTF False ed
  | otherwise = ed
  where setTF b e | tpFocused (edTerm e) == b = e
                  | otherwise = e { edTerm = (edTerm e) { tpFocused = b } }

-- | The panel's scroll bar: @(column, top row, height, total lines, window
-- start)@, like 'scrollBarInfo', while the active terminal has scrollback.
termScrollBar :: Editor -> Maybe (Int, Int, Int, Int, Int)
termScrollBar ed = do
  let lo = computeLayout ed
  t <- activeTerm (edTerm ed)
  (rows, _) <- termGridOf lo
  let sb = maxScroll t
  if loVBarW lo == 0 || sb <= 0 then Nothing else
    Just (loCols lo - 1, loPanelTop lo + 1, rows, sb + rows, sb - min sb (tmScroll t))

------------------------------------------------------------------------------
-- Showing, hiding, focusing

modifyPanel :: (TermPanel -> TermPanel) -> Editor -> Editor
modifyPanel f ed = ed { edTerm = f (edTerm ed) }

-- | The toggle key (and View ▸ Terminal): hidden → show and focus (starting
-- a shell the first time); focused → back to the document, the panel
-- stays; showing but not focused → focus it.
termToggle :: Editor -> (Editor, [Effect])
termToggle ed
  | not (tpAvailable tp) = noEff (setStatus termUnavailableMsg ed)
  | not (tpVisible tp) = showPanel ed
  | edFocus ed == FTerm = noEff ed { edFocus = docFocus ed }
  | otherwise = focusPanel ed
  where tp = edTerm ed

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
focusOnly ed = ed { edFocus = if termShowing ed then FTerm else edFocus ed
                  , edComplete = Nothing
                  , edTerm = (edTerm ed) { tpFocused = termShowing ed } }

-- | Hide the panel (its terminals keep running).
hidePanel :: Editor -> Editor
hidePanel ed =
  let ed1 = modifyPanel (\p -> p { tpVisible = False, tpFocused = False, tpDrag = Nothing }) ed
  in relayout ed1 { edFocus = if edFocus ed == FTerm then docFocus ed else edFocus ed }

toggleMaximise :: Editor -> Editor
toggleMaximise ed
  | not (tpVisible (edTerm ed)) = ed
  | otherwise = relayout (modifyPanel (\p -> p { tpMax = not (tpMax p) }) ed)

------------------------------------------------------------------------------
-- Terminals

-- | Start another terminal and show it (focused).
newTerminal :: Editor -> (Editor, [Effect])
newTerminal ed0
  | not (tpAvailable (edTerm ed0)) = noEff (setStatus termUnavailableMsg ed0)
  | termCount (edTerm ed0) >= maxTerminals =
      noEff (setStatus (T.pack ("At most " ++ show maxTerminals ++ " terminals can be open")) ed0)
  | otherwise =
      let ed = if tpVisible (edTerm ed0) then ed0 else relayout (modifyPanel (\p -> p { tpVisible = True }) ed0)
          cfg = edConfig ed
          tid = tpNextId (edTerm ed)
          dir = termStartDir ed
          grid = fromMaybe (24, 80) (termGridOf (computeLayout ed))
          t = mkTerminal tid (cfgTermScrollback cfg) (cfgTermShell cfg) dir grid
      in case addTerminal t (edTerm ed) of
           Nothing -> noEff ed
           Just tp -> (focusOnly ed { edTerm = tp }, [EffTermSpawn tid (cfgTermShell cfg) dir grid])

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
  let tp = removeTerminalId tid (edTerm ed0)
      ed = ed0 { edTerm = tp { tpPendingClose = Nothing } }
      ed' = if termCount tp == 0 then hidePanel ed else ed
  in (ed', [EffTermClose tid])

-- | Start the active (exited) terminal's shell again in its tab.
restartTerminal :: Editor -> (Editor, [Effect])
restartTerminal ed = case activeTerm (edTerm ed) of
  Just t | termDead t ->
    let tp = edTerm ed
        tid = tpNextId tp
        cfg = edConfig ed
        grid = fromMaybe (gridSize t) (termGridOf (computeLayout ed))
        t' = mkTerminal tid (cfgTermScrollback cfg) (cfgTermShell cfg) (tmCwd t) grid
        tp' = (mapActive (const t') tp) { tpNextId = tid + 1 }
    in (ed { edTerm = tp' }, [EffTermSpawn tid (cfgTermShell cfg) (tmCwd t) grid])
  _ -> noEff ed

-- | The Terminal menu's actions (and View ▸ Terminal).
termAction :: MenuAction -> Editor -> (Editor, [Effect])
termAction a ed = case a of
  MAToggleTerminal   -> termToggle ed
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
  _ | a `elem` termPendingActions -> noEff (setStatus "Not available yet" ed)
  _ -> noEff ed

-- | Terminal actions that keep (or give) the panel the focus when run from
-- the menu; every other action brings the keys back to the document.
termFocusActions :: [MenuAction]
termFocusActions =
  [ MANewTerminal, MANextTerminal, MAPrevTerminal, MAMaximiseTerminal, MAClearScrollback
  , MATermInterrupt, MATermKill ]

-- | Every terminal action ('runAction' sends these to 'termAction').
termActions :: [MenuAction]
termActions =
  [ MAToggleTerminal, MANewTerminal, MACloseTerminal, MANextTerminal, MAPrevTerminal
  , MAMaximiseTerminal, MAHideTerminal, MAClearScrollback, MATermInterrupt, MATermKill
  , MATermSendSelection, MATermOpenOutput, MATermActivity, MAHostSplit ]

-- | Menu slots for phases H2 and H3, pruned until they are wired.
termPendingActions :: [MenuAction]
termPendingActions = [MATermSendSelection, MATermOpenOutput, MATermActivity]

-- | Should the Terminal menu offer this action now?
termEntryWanted :: Editor -> MenuAction -> Bool
termEntryWanted ed a
  | a `elem` termPendingActions = False
  | a == MAHostSplit = True
  | not (tpAvailable tp) = False
  | otherwise = case a of
      MAToggleTerminal   -> True
      MANewTerminal      -> True
      MACloseTerminal    -> hasTerm
      MANextTerminal     -> termCount tp > 1
      MAPrevTerminal     -> termCount tp > 1
      MAMaximiseTerminal -> tpVisible tp
      MAHideTerminal     -> tpVisible tp
      MAClearScrollback  -> hasTerm
      MATermInterrupt    -> alive
      MATermKill         -> alive
      _                  -> True
  where
    tp = edTerm ed
    hasTerm = isJust (activeTerm tp)
    alive = maybe False termAlive (activeTerm tp)

switchTerm :: Int -> Editor -> Editor
switchTerm d ed = modifyPanel (cycleActive d) ed

clearScrollback :: Terminal -> Terminal
clearScrollback t = t { tmScreen = fst (feed "\ESC[3J" (tmScreen t)), tmScroll = 0, tmSel = Nothing }

signalActive :: PtySignal -> Editor -> (Editor, [Effect])
signalActive sig ed = case activeTerm (edTerm ed) of
  Just t | termAlive t -> (ed, [EffTermSignal (tmId t) sig])
  _ -> noEff ed

------------------------------------------------------------------------------
-- Keys while the panel has the focus

-- | A key for the active terminal (the hub has already taken the toggle,
-- Ctrl+Shift+` and F10, and routed the mouse).
handleTermKey :: Key -> Editor -> (Editor, [Effect])
handleTermKey key ed = case activeTerm (edTerm ed) of
  Nothing -> noEff ed { edFocus = docFocus ed }
  Just t ->
    let page = max 1 (fst (gridSize t) - 1)
        scroll n = noEff (modifyPanel (mapActive (scrollBy n)) ed)
        tid = tmId t
        modes = vtModes (tmScreen t)
    in case key of
      KPageUp m   | modShift m, not (modCtrl m), not (modAlt m) -> scroll page
      KPageDown m | modShift m, not (modCtrl m), not (modAlt m) -> scroll (negate page)
      KHome m     | modShift m, not (modCtrl m), not (modAlt m) -> scroll (maxScroll t)
      KEnd m      | modShift m, not (modCtrl m), not (modAlt m) -> noEff (modifyPanel (mapActive snapLive) ed)
      KPageUp m   | modCtrl m, not (modShift m) -> noEff (switchTerm (-1) ed)
      KPageDown m | modCtrl m, not (modShift m) -> noEff (switchTerm 1 ed)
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
  ( modifyPanel (mapActive (\x -> x { tmSel = Nothing })) ed { edClipboard = txt, edStatus = "Copied" }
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
        | childWantsMouse t me, Just bs <- encodeMouse (vtModes (tmScreen t)) (gridEvent me) ->
            -- (a press focuses the panel too)
            let ed1 = if mePressed me && not (meDrag me) then focusOnly ed else ed
            in (ed1, [EffTermWrite (tmId t) bs])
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
    gridEvent e = e { meRow = meRow e - loPanelTop lo - 1 }
    gridPoint t = (viewLine t (clampRow (meRow me - loPanelTop lo - 1)), max 0 (meCol me))
    clampRow r = max 0 (min (loPanelH lo - 2) r)

-- | A press on the header: a tab, a button, the key hint; elsewhere it
-- grabs the edge (a double click maximises).
headerMouse :: MouseEvent -> Editor -> (Editor, [Effect])
headerMouse me ed
  | not (mePressed me) || meDrag me || meButton me /= MBLeft = noEff ed
  | otherwise = case termHeaderHitAt ed (meCol me) of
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
          p = (viewLine t1 (max 0 (min (rows - 1) r)), max 0 (meCol me))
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
termSpawned :: Int -> Int -> FilePath -> FilePath -> Editor -> Editor
termSpawned tid pid prog dir =
  modifyPanel (mapTermId tid (\t -> t { tmStatus = TSRunning pid, tmShell = prog, tmCwd = dir }))

termSpawnFailed :: Int -> String -> Editor -> Editor
termSpawnFailed tid why ed =
  setStatus (T.pack ("Cannot start the terminal: " ++ why))
    (modifyPanel (mapTermId tid (\t -> t { tmStatus = TSFailed (T.pack why) })) ed)

-- | Output from a terminal's child: feed the emulator; its replies go back
-- to the child, a bell rings once per batch, the rest is dropped here
-- (plan 0046 §9: nothing the child sends reaches the real terminal).
termOutput :: Int -> BS.ByteString -> Editor -> (Editor, [Effect])
termOutput tid bytes ed = case termById tid (edTerm ed) of
  Nothing -> noEff ed
  Just t0 ->
    let showing = termShowing ed && fmap tmId (activeTerm (edTerm ed)) == Just tid
        (t1, evs) = feedTerm showing bytes t0
        t2 = foldl applyEvent t1 evs
        replies = BS.concat [ b | VtReply b <- evs ]
        bell = [ EffBell | any (== VtBell) evs, showing ]
    in ( modifyPanel (mapTermId tid (const t2)) ed
       , [ EffTermWrite tid replies | not (BS.null replies) ] ++ bell )
  where
    applyEvent t ev = case ev of
      VtCwd d -> t { tmCwd = d }
      _ -> t

-- | A terminal's child exited with this status (128+n for signal n).
termExited :: Int -> Int -> Editor -> Editor
termExited tid status ed = case termById tid (edTerm ed) of
  Nothing -> ed
  Just _ -> modifyPanel (mapTermId tid (\t -> t { tmStatus = TSExited status })) ed

-- | Derived after every batch: every terminal's grid matches what the
-- layout gives the panel, and the driver resizes each pty that changed.
-- Hidden, the terminals keep their last size.
termSyncSize :: Editor -> (Editor, [Effect])
termSyncSize ed = case termGridOf (computeLayout ed) of
  Just (rows, cols) | tpVisible (edTerm ed), termCount (edTerm ed) > 0 ->
    let ts = tpTerms (edTerm ed)
        stale = [ t | t <- toList ts, gridSize t /= (rows, cols) ]
        fix t | gridSize t == (rows, cols) = t
              | otherwise = t { tmScreen = resizeVt rows cols (tmScreen t)
                              , tmScroll = min (tmScroll t) (vtScrollbackLen (resizeVt rows cols (tmScreen t))) }
    in if null stale then noEff ed
       else ( ed { edTerm = (edTerm ed) { tpTerms = fmap fix ts } }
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
  | any termAlive (toList (tpTerms (edTerm ed))) = (ed, [EffTermBusy AskQuit])
  | otherwise = quit ed

-- | The answers of 'DKConfirmQuitTerm' and 'DKConfirmCloseTerm'.
termConfirm :: DialogKind -> Int -> Editor -> (Editor, [Effect])
termConfirm kind btn ed = case kind of
  DKConfirmQuitTerm | btn == 0 -> quit (closeDialog ed)
  DKConfirmCloseTerm | btn == 0, Just tid <- tpPendingClose (edTerm ed) -> closeTerminalNow tid (closeDialog ed)
  _ -> noEff (closeDialog (modifyPanel (\p -> p { tpPendingClose = Nothing }) ed))

-- | Ids of every live terminal (the driver's exit sweep closes them all
-- anyway; this is for tests and the report).
liveTermIds :: Editor -> [Int]
liveTermIds ed = [ tmId t | t <- toList (tpTerms (edTerm ed)), termAlive t ]
