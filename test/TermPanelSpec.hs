{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the terminal panel's hub (plan 0046, phase H1): the layout
-- with and without the panel (the document keeps its minimum, maximise
-- leaves it that much), the toggle and the focus moving between the panel
-- and the document, the keys a focused panel sends to its child and the
-- few it keeps, more terminals and their tabs, a drag of the top edge,
-- the header's hit-test agreeing with what is drawn, the grid drawn from
-- the emulator, selection and copy, and an exited shell.
--
-- The emulator and the pty are the phase H1 stand-ins; the driver's half
-- (a real shell) is docs/plans/bench/pty_term.py.
--
-- Spec.hs calls 'termPanelSpec' with its own @check@.
module TermPanelSpec (termPanelSpec) where

import qualified Data.Array as A
import qualified Data.ByteString as BS
import Data.Foldable (toList)
import Data.Char (toLower)
import Data.List (isInfixOf, nub)
import Data.Maybe (isJust, isNothing, listToMaybe, mapMaybe)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE

import Cmedit.ConfigFile (Config(..), ThemeName(..), defaultConfig)
import Cmedit.Editor
import Cmedit.EditorEdit (applyTheme)
import Cmedit.EditorState (Layout(..), computeLayout, Hint(..), hintItems, ImageBusy(..))
import Cmedit.Manual (manualText)
import Cmedit.Menu (MenuAction(..), MenuEntry(..), Menu(..), MenuState(..), menuBar, mnemonicItemIn)
import Cmedit.TextBuffer (fromText, bufferToText, LineEnding(..))
import Cmedit.Render (Screen(..), Theme(..), renderEditor, themeFor)
import Cmedit.TermTypes (VtEvent(..), VtHost(..))
import Cmedit.TextBuffer (lineCount)
import Cmedit.Types
import qualified Cmedit.VtScreen as Vt
import Cmedit.Width (strCells)

termPanelSpec :: (String -> Bool -> IO ()) -> IO ()
termPanelSpec check = do
  layoutTests check
  focusTests check
  keyTests check
  mouseTests check
  renderTests check
  guiHostTests check
  vtWireTests check
  uiFixTests check
  menuBarTests check

------------------------------------------------------------------------------
-- Fixtures

feed :: Editor -> [Key] -> Editor
feed = foldl (\e k -> fst (update k e))

base :: Editor
base = newEditor (24, 80) defaultConfig

toggleKey :: Key
toggleKey = KCtrlChar '`'

-- | Open the panel the way the key does and answer the spawn as the driver
-- would; then the shell prints @out@.
opened :: Editor -> BS.ByteString -> Editor
opened ed0 out =
  let (ed1, effs) = update toggleKey ed0
      tids = [ t | EffTermSpawn t _ _ _ <- effs ]
      ed2 = foldl (\e t -> termSpawned t (100 + t) "/bin/sh" "/tmp" e) ed1 tids
  in foldl (\e t -> fst (termOutput t out e)) ed2 tids

shell :: Editor
shell = opened base "hello world\r\n$ "

activeId :: Editor -> Int
activeId ed = maybe (-1) tmId (activeTerm (edTerm ed))

screenRows :: Editor -> [String]
screenRows e =
  let scr = renderEditor e
  in [ [ cellChar (scrCells scr A.! (r * scrW scr + c)) | c <- [0 .. scrW scr - 1] ] | r <- [0 .. scrH scr - 1] ]

writes :: [Effect] -> [BS.ByteString]
writes effs = [ b | EffTermWrite _ b <- effs ]

press, release, motion :: Int -> Int -> Int -> Key
press clicks row col = KMouse (MouseEvent MBLeft col row True False noMods clicks Nothing)
release row col = \_ -> KMouse (MouseEvent MBLeft col row False False noMods 1 Nothing)
motion row col = \_ -> KMouse (MouseEvent MBLeft col row True True noMods 1 Nothing)

------------------------------------------------------------------------------

layoutTests :: (String -> Bool -> IO ()) -> IO ()
layoutTests check = do
  let lo0 = computeLayout base
      lo1 = computeLayout shell
  check "term: no panel, no rows" (loPanelH lo0 == 0)
  check "term: the panel sits between the document and the status bar"
    (loPanelH lo1 > 0 && loPanelTop lo1 + loPanelH lo1 == loStatusRow lo1
     && loStatusRow lo1 == loStatusRow lo0
     && loPanelTop lo1 == loTextTop lo1 + loTextHeight lo1 + maybe 0 (const 1) (loHBarRow lo1))
  check "term: the document gives up the panel's rows"
    (loTextHeight lo0 - loTextHeight lo1 == loPanelH lo1)
  check "term: the grid is the panel under its header"
    (termGridOf lo1 == Just (loPanelH lo1 - 1, loCols lo1 - loVBarW lo1 - loTermGutter lo1))
  -- the default height is 30 % of the rows between menu and status bars
  let avail = loStatusRow lo0 - loTextTop lo0
  check "term: default height" (loPanelH lo1 == round (0.3 * fromIntegral avail :: Double))
  let lo2 = computeLayout (fst (termAction MAMaximiseTerminal shell))
  check "term: maximise leaves the document its minimum"
    (loPanelH lo2 == avail - minDocRows && loStatusRow lo2 == loStatusRow lo0)
  let lo3 = computeLayout (fst (termAction MAMaximiseTerminal (fst (termAction MAMaximiseTerminal shell))))
  check "term: restore" (loPanelH lo3 == loPanelH lo1)
  let small = opened (newEditor (10, 40) defaultConfig) "$ "
      loS = computeLayout small
  check "term: a small window keeps the document's minimum"
    (loPanelH loS >= minPanelRows
     && loTextHeight loS + maybe 0 (const 1) (loHBarRow loS) >= minDocRows)
  let tiny = opened (newEditor (8, 40) defaultConfig) "$ "
  check "term: no room, no panel, no focus"
    (loPanelH (computeLayout tiny) == 0 && edFocus tiny /= FTerm)
  let un = (base { edTerm = (edTerm base) { tpAvailable = False } })
      (unE, unEffs) = update toggleKey un
  check "term: unsupported says so and starts nothing"
    (null unEffs && edStatus unE == termUnavailableMsg && loPanelH (computeLayout unE) == 0)

focusTests :: (String -> Bool -> IO ()) -> IO ()
focusTests check = do
  let (_, effs) = update toggleKey base
  check "term: the toggle starts a shell in the panel's grid"
    (case [ g | EffTermSpawn _ _ _ g <- effs ] of
       [g] -> Just g == termGridOf (computeLayout shell)
       _ -> False)
  check "term: the toggle focuses the panel" (edFocus shell == FTerm && tpFocused (edTerm shell))
  let back = feed shell [toggleKey]
  check "term: toggled again, the document has the keys and the panel stays"
    (edFocus back == FEdit && termShowing back && not (tpFocused (edTerm back)))
  let (again, effs2) = update toggleKey back
  check "term: and back to the panel without a second shell"
    (edFocus again == FTerm && null [ () | EffTermSpawn{} <- effs2 ] && termCount (edTerm again) == 1)
  -- on a terminal without the kitty keyboard protocol Ctrl+` arrives as NUL
  check "term: NUL toggles while the panel shows"
    (edFocus (feed shell [KCtrlChar ' ']) == FEdit && edFocus (feed back [KCtrlChar ' ']) == FTerm)
  check "term: NUL is not the toggle while the panel is hidden"
    (not (isTermToggle base (KCtrlChar ' ')))
  check "term: NUL is not the toggle with the kitty protocol"
    (not (isTermToggle (shell { edKittyKeys = True }) (KCtrlChar ' ')))
  let hidden = fst (termAction MAHideTerminal shell)
  check "term: hide gives the document the keys"
    (edFocus hidden == FEdit && loPanelH (computeLayout hidden) == 0 && termCount (edTerm hidden) == 1)
  let two = fst (update (KCtrlShiftChar '`') shell)
  check "term: Ctrl+Shift+` opens a second terminal, active"
    (termCount (edTerm two) == 2 && tpActive (edTerm two) == 1 && edFocus two == FTerm)
  check "term: Ctrl+PgUp / Ctrl+PgDn cycle"
    (tpActive (edTerm (feed two [KPageUp ctrlMods])) == 0
     && tpActive (edTerm (feed two [KPageUp ctrlMods, KPageDown ctrlMods])) == 1)
  check "term: F10 opens the menu, Esc comes back to the panel"
    (edFocus (feed shell [KFn 10 noMods]) == FMenu
     && edFocus (feed shell [KFn 10 noMods, KEsc]) == FTerm)
  let viaMenu = fst (termAction MAToggleTerminal back)
  check "term: View > Terminal focuses the showing panel" (edFocus viaMenu == FTerm)
  where ctrlMods = noMods { modCtrl = True }

keyTests :: (String -> Bool -> IO ()) -> IO ()
keyTests check = do
  let (e1, effs1) = update (KChar 'a') shell
  check "term: typing goes to the child, not the document"
    (writes effs1 == ["a"] && lineCount (edBuffer e1) == lineCount (edBuffer shell)
     && not (edModified e1))
  check "term: Enter, Backspace, arrows, Ctrl+letters"
    (concatMap (writes . snd . (`update` shell)) [KEnter, KBackspace, KArrow DUp noMods, KCtrlChar 'c', KCtrlChar 'd']
       == ["\r", "\DEL", "\ESC[A", "\ETX", "\EOT"])
  check "term: a paste goes to the child" (writes (snd (update (KPaste "ls -l") shell)) == ["ls -l"])
  -- scrollback: Shift+PgUp scrolls the view; typing snaps it back
  let long = foldl (\e i -> fst (termOutput (activeId e) (BS.concat ["line ", bs (show i), "\r\n"]) e)) shell [1 .. 60 :: Int]
      up = feed long [KPageUp shiftMods]
  check "term: Shift+PgUp scrolls back" (maybe 0 tmScroll (activeTerm (edTerm up)) > 0)
  check "term: Shift+PgUp sends nothing" (null (writes (snd (update (KPageUp shiftMods) long))))
  let (typed, _) = update (KChar 'x') up
  check "term: typing snaps to the live screen" (maybe 1 tmScroll (activeTerm (edTerm typed)) == 0)
  check "term: Shift+Home / Shift+End"
    (maybe 0 tmScroll (activeTerm (edTerm (feed long [KHome shiftMods]))) == maybe (-1) maxScroll (activeTerm (edTerm long))
     && maybe 1 tmScroll (activeTerm (edTerm (feed long [KHome shiftMods, KEnd shiftMods]))) == 0)
  -- an exited shell: the badge, Enter starts it again, Ctrl+D closes it
  let dead = termExited (activeId shell) 3 shell
  check "term: an exit shows its status" (any ("[exited 3]" `isInfixOf`) (screenRows dead))
  let (restarted, rEffs) = update KEnter dead
  check "term: Enter restarts" (length [ () | EffTermSpawn{} <- rEffs ] == 1 && termCount (edTerm restarted) == 1)
  check "term: a restart closes the old pty first"
    ([ Left i | EffTermClose i <- rEffs ] ++ [ Right i | EffTermSpawn i _ _ _ <- rEffs ]
       == [Left (activeId shell), Right (activeId restarted)]
     && activeId restarted /= activeId shell
     && length (takeWhile (\e -> case e of EffTermSpawn{} -> False; _ -> True) rEffs)
          > length (takeWhile (\e -> case e of EffTermClose{} -> False; _ -> True) rEffs))
  let (closed, cEffs) = update (KCtrlChar 'd') dead
  check "term: Ctrl+D closes the last terminal and the panel"
    (termCount (edTerm closed) == 0 && length [ () | EffTermClose _ <- cEffs ] == 1
     && edFocus closed == FEdit && loPanelH (computeLayout closed) == 0)
  -- closing a live terminal asks the driver whether it is busy
  let (_, qEffs) = termAction MACloseTerminal shell
  check "term: close asks first" (length [ () | EffTermBusy (AskClose _) <- qEffs ] == 1)
  let (idle, _) = termBusyAnswer (AskClose (activeId shell)) [] shell
  check "term: an idle terminal closes" (termCount (edTerm idle) == 0)
  let (busy, _) = termBusyAnswer (AskClose (activeId shell)) [activeId shell] shell
  check "term: a busy one asks" (termCount (edTerm busy) == 1 && isJust (edDialog busy))
  let (_, exitEffs) = termQuitGate shell
  check "term: quit asks the driver with live terminals" (length [ () | EffTermBusy AskQuit <- exitEffs ] == 1)
  -- emulator replies go back to the child
  let (_, rep) = termOutput (activeId shell) "\ESC[6n" shell
  check "term: emulator replies are written back" (writes rep == ["\ESC[2;3R"])
  where
    shiftMods = noMods { modShift = True }
    bs = BS.pack . map (fromIntegral . fromEnum)

mouseTests :: (String -> Bool -> IO ()) -> IO ()
mouseTests check = do
  let lo = computeLayout shell
      top = loPanelTop lo
      segs = termHeaderSegs shell
      freeCol = listToMaybe [ c | c <- [0 .. loCols lo - 1], isNothing (termHeaderHitAt shell c) ]
  check "term: the header hit-test matches its segments"
    (and [ termHeaderHitAt shell c == (if hsItem s == HInfo then Nothing else Just (hsItem s))
         | s <- segs, c <- [hsCol s, hsCol s + length (hsText s) - 1] ])
  check "term: the header has every button"
    (all (\i -> i `elem` map hsItem segs) [HNew, HMax, HHide, HClose, HKey, HTab 0])
  case freeCol of
    Nothing -> check "term: the header has room to grab" False
    Just col -> do
      let grabbed = feed shell [press 1 top col]
      check "term: a press on the header grabs the edge" (isJust (tpDrag (edTerm grabbed)))
      let moved = feed grabbed [motion (top - 4) col 1]
          loM = computeLayout moved
      check "term: dragging the edge up makes the panel taller"
        (loPanelTop loM == top - 4 && loPanelH loM == loPanelH lo + 4 && loStatusRow loM == loStatusRow lo)
      let way = feed grabbed [motion 0 col 1]
      check "term: the drag keeps the document's minimum"
        (loPanelTop (computeLayout way) == loTextTop (computeLayout base) + minDocRows)
      let low = feed grabbed [motion (loStatusRow lo) col 1]
      check "term: the drag keeps the panel's minimum" (loPanelH (computeLayout low) == minPanelRows)
      let done = feed moved [release (top - 4) col 1]
      check "term: release ends the drag, the height stays"
        (isNothing (tpDrag (edTerm done)) && loPanelH (computeLayout done) == loPanelH lo + 4)
      check "term: a double click on the header maximises" (tpMax (edTerm (feed shell [press 2 top col])))
  let hit item = listToMaybe [ hsCol s | s <- segs, hsItem s == item ]
  case (hit HNew, hit HMax, hit HHide) of
    (Just n, Just m, Just h) -> do
      check "term: + opens a terminal" (termCount (edTerm (fst (update (press 1 top n) shell))) == 2)
      check "term: the maximise button" (tpMax (edTerm (fst (update (press 1 top m) shell))))
      check "term: the hide button" (loPanelH (computeLayout (fst (update (press 1 top h) shell))) == 0)
    _ -> check "term: header buttons placed" False
  -- a click in the document takes the keys back; one in the grid gives them
  let docClick = feed shell [press 1 (loTextTop lo + 1) 10, release (loTextTop lo + 1) 10 1]
  check "term: a click in the document focuses it" (edFocus docClick == FEdit)
  let gridClick = feed docClick [press 1 (top + 2) 1, release (top + 2) 1 1]
  check "term: a click in the grid focuses the panel" (edFocus gridClick == FTerm)
  -- a double click selects a word; Ctrl+C copies it instead of interrupting
  let word = feed shell [press 2 (top + 1) 7, release (top + 1) 7 1]
      (copied, cEffs) = update (KCtrlChar 'c') word
  check "term: a double click selects the word"
    ((activeTerm (edTerm word) >>= \t -> tmSel t >>= selText (tmScreen t)) == Just "world")
  check "term: Ctrl+C with a selection copies"
    ([ t | EffCopy t <- cEffs ] == ["world"] && null (writes cEffs)
     && isNothing (activeTerm (edTerm copied) >>= tmSel))
  let line = feed shell [press 3 (top + 1) 2, release (top + 1) 2 1]
  check "term: a triple click selects the line"
    ((activeTerm (edTerm line) >>= \t -> tmSel t >>= selText (tmScreen t)) == Just "hello world")
  let g = loTermGutter lo
      dragSel = feed shell [press 1 (top + 1) g, motion (top + 1) (4 + g) 1, release (top + 1) (4 + g) 1]
  check "term: a drag selects"
    ((activeTerm (edTerm dragSel) >>= \t -> tmSel t >>= selText (tmScreen t)) == Just "hello")
  let wheel = KMouse (MouseEvent MBWheelUp 5 (top + 2) True False noMods 1 Nothing)
      long = foldl (\e _ -> fst (termOutput (activeId e) "x\r\n" e)) shell [1 .. 40 :: Int]
  check "term: the wheel scrolls back" (maybe 0 tmScroll (activeTerm (edTerm (feed long [wheel]))) == 3)

renderTests :: (String -> Bool -> IO ()) -> IO ()
renderTests check = do
  let lo = computeLayout shell
      rows = screenRows shell
      hdr = rows !! loPanelTop lo
      g = loTermGutter lo
  check "term: the header shows the key and the buttons"
    ("^`" `isInfixOf` hdr && "\x2715" `isInfixOf` hdr && "+" `isInfixOf` hdr)
  check "term: the header names the shell" ("sh" `isInfixOf` hdr)
  check "term: the grid shows the output"
    (take 11 (drop g (rows !! (loPanelTop lo + 1))) == "hello world" && take 2 (drop g (rows !! (loPanelTop lo + 2))) == "$ ")
  check "term: the cursor is the shell's while it has the keys"
    (scrCursor (renderEditor shell) == Just (loPanelTop lo + 2, 2 + g))
  let back = feed shell [toggleKey]
  check "term: the cursor is the document's otherwise"
    (scrCursor (renderEditor back) /= Just (loPanelTop lo + 2, 2))
  check "term: the status bar stays" (loStatusRow lo < length rows)
  let two = fst (update (KCtrlShiftChar '`') shell)
  check "term: two tabs are numbered"
    (let h = screenRows two !! loPanelTop (computeLayout two) in "1:" `isInfixOf` h && "2:" `isInfixOf` h)
  check "term: the View menu lists the terminal" (MAToggleTerminal `elem` menuActionsOf shell)
  where
    menuActionsOf ed = concat [ [ a | MEItem _ _ a <- entriesFor ed i ] | i <- [0 .. length menuBar - 1] ]

------------------------------------------------------------------------------
-- Emulator-to-hub wiring (plan 0046): theme colours, ?2026 sync hold, ?1004
-- focus reporting, VtTitle sanitizing, VtNotify route/rate-limit, OSC 52 drop.

vtWireTests :: (String -> Bool -> IO ()) -> IO ()
vtWireTests check = do
  -- 1. vtSetColors from the resolved theme
  let checkThemeMatch th =
        let (fg, bg) = themeTermColors th
            Style tfg tbg _ = thText (themeFor th)
        in tfg == uncurry3 ColorRGB fg && tbg == uncurry3 ColorRGB bg
      uncurry3 f (a, b, c) = f a b c
  check "wire: themeTermColors matches Render thText for forced themes"
    (all checkThemeMatch [ThemeCherryBlossom, ThemeFlashbang, ThemeMidnight, ThemeGraphite])
  let midnightEd = opened (newEditor (24, 80) defaultConfig { cfgTheme = ThemeMidnight }) ""
      (_, mRep11) = termOutput (activeId midnightEd) "\ESC]11;?\a" midnightEd
      (_, mRep10) = termOutput (activeId midnightEd) "\ESC]10;?\a" midnightEd
  check "wire: new terminal inherits resolved theme bg (OSC 11)"
    (writes mRep11 == ["\ESC]11;rgb:0d0d/1010/2121\a"])
  check "wire: new terminal inherits resolved theme fg (OSC 10)"
    (writes mRep10 == ["\ESC]10;rgb:c0c0/caca/f0f0\a"])
  let cherryEd = applyTheme ThemeCherryBlossom shell
      (_, cRep11) = termOutput (activeId cherryEd) "\ESC]11;?\a" cherryEd
  check "wire: applyTheme updates existing terminal OSC 11 reply"
    (writes cRep11 == ["\ESC]11;rgb:ffff/f0f0/fafa\a"])
  -- auto theme resolving after OSC 11 probe reply (setDetectedDark)
  let autoEd = opened (newEditor (24, 80) defaultConfig { cfgTheme = ThemeAuto }) ""
      (_, autoDarkRep) = termOutput (activeId autoEd) "\ESC]11;?\a" autoEd
      autoLightEd = setDetectedDark False autoEd
      (_, autoLightRep) = termOutput (activeId autoLightEd) "\ESC]11;?\a" autoLightEd
  check "wire: auto theme starts dark and updates on setDetectedDark False"
    (writes autoDarkRep == ["\ESC]11;rgb:0000/0000/0000\a"]
     && writes autoLightRep == ["\ESC]11;rgb:ffff/ffff/ffff\a"])
  -- Settings row 3 live preview and revert
  let gpIx = themeIndex ThemeGraphite
      setGp = applySettingRow 3 gpIx shell
      (_, gpRep) = termOutput (activeId setGp) "\ESC]11;?\a" setGp
      setBack = applySettingRow 3 (themeIndex ThemeAuto) setGp
      (_, backRep) = termOutput (activeId setBack) "\ESC]11;?\a" setBack
  check "wire: Settings row 3 updates terminal colours live and reverts"
    (writes gpRep == ["\ESC]11;rgb:1f1f/1f1f/2121\a"]
     && writes backRep == ["\ESC]11;rgb:0000/0000/0000\a"])
  -- Theme picker (DKTheme) live preview and Esc restore
  let (pickOpen, _) = runAction MAToggleTheme shell
      -- move to a non-default button (e.g. Right moves focus to next theme button)
      pickMoved = feed pickOpen [KArrow DRight noMods, KArrow DRight noMods, KArrow DRight noMods]
      previewTh = resolvedTheme pickMoved
      (_, prevRep) = termOutput (activeId pickMoved) "\ESC]11;?\a" pickMoved
      (pFg, (pr, pg, pb)) = themeTermColors previewTh
      hex2 w = let cs = "0123456789abcdef"
                   hi = fromEnum w `div` 16; lo = fromEnum w `mod` 16
               in [cs !! hi, cs !! lo, cs !! hi, cs !! lo]
      wantOsc11 = BS.pack . map (fromIntegral . fromEnum) $
                    "\ESC]11;rgb:" ++ hex2 pr ++ "/" ++ hex2 pg ++ "/" ++ hex2 pb ++ "\a"
      pickEsc = feed pickMoved [KEsc]
      (_, escRep) = termOutput (activeId pickEsc) "\ESC]11;?\a" pickEsc
  check "wire: DKTheme live preview updates terminal OSC 11 and Esc restores"
    (pFg == pFg && previewTh /= ThemeDark && writes prevRep == [wantOsc11]
     && writes escRep == ["\ESC]11;rgb:0000/0000/0000\a"])

  -- 2. Synchronized output (?2026) with ~150 ms timeout
  let tid = activeId shell
      lo = computeLayout shell
      gridRow0 e = take 11 (drop (loTermGutter lo) (screenRows e !! (loPanelTop lo + 1)))
      (held1, _) = termOutputAt 10.0 tid "\ESC[?2026h\ESC[2J\ESC[HNEWFRAME   " shell
      (held2, _) = termOutputAt 10.10 tid "!" held1
      (released, _) = termOutputAt 10.12 tid "\ESC[?2026l" held2
  check "wire: ?2026 hold keeps rendering the pre-hold screen"
    (gridRow0 held1 == "hello world"
     && gridRow0 held2 == "hello world"
     && termSyncDue held1 == Just (10.0 + syncHoldTimeoutS)
     && termSyncDue held2 == Just (10.0 + syncHoldTimeoutS)
     && maybe False (Vt.vtSyncHeld . tmScreen) (activeTerm (edTerm held1)))
  check "wire: releasing ?2026 switches back to the live screen"
    (gridRow0 released == "NEWFRAME   "
     && isNothing (termSyncDue released))
  -- Expiry via timer callback (no further output)
  let notYet = termExpireSync 10.14 held1
      expired = termExpireSync 10.16 held1
  check "wire: ?2026 stays held before 150 ms and expires after 150 ms even while still set"
    (gridRow0 notYet == "hello world"
     && isJust (termSyncDue notYet)
     && gridRow0 expired == "NEWFRAME   "
     && isNothing (termSyncDue expired)
     && maybe False (Vt.vtSyncHeld . tmScreen) (activeTerm (edTerm expired)))
  -- Expiry via subsequent output after >150 ms does not re-freeze while still set
  let (lateOut, _) = termOutputAt 10.20 tid "\ESC[1;1HLATEFRAME  " held1
      (stillLive, _) = termOutputAt 10.25 tid "\ESC[1;1HNEWERFRAME " lateOut
  check "wire: ?2026 expires on output past 150 ms and stays live until released"
    (gridRow0 lateOut == "LATEFRAME  " && gridRow0 stillLive == "NEWERFRAME "
     && isNothing (termSyncDue stillLive))

  -- 3. Focus reporting (?1004)
  let (_, offOutEff) = update toggleKey shell
      offBack = fst (update toggleKey shell)
      (_, offInEff) = update toggleKey offBack
      (_, offWinOut) = update (KFocus False) shell
      (_, offWinIn) = update (KFocus True) shell
  check "wire: no focus reports when ?1004 is off"
    (null (writes offOutEff) && null (writes offInEff)
     && null (writes offWinOut) && null (writes offWinIn))
  let focOn = fst (termOutput tid "\ESC[?1004h" shell)
      (leftPanel, outEff) = update toggleKey focOn
      (_, inEff) = update toggleKey leftPanel
  check "wire: leaving/entering FTerm sends ESC[O / ESC[I when ?1004 is on"
    (writes outEff == ["\ESC[O"] && writes inEff == ["\ESC[I"])
  let (menuEd, menuOut) = update (KFn 10 noMods) focOn
      (_, menuIn) = update KEsc menuEd
  check "wire: F10 menu / Esc sends ESC[O / ESC[I"
    (writes menuOut == ["\ESC[O"] && writes menuIn == ["\ESC[I"])
  -- Two tabs with ?1004 on: switching tabs sends old out, new in
  let (two0, _) = update (KCtrlShiftChar '`') focOn
      tid2 = activeId two0
      twoSpawn = termSpawned tid2 102 "/bin/sh" "/tmp" two0
      twoBoth = fst (termOutput tid2 "\ESC[?1004h" twoSpawn)
      (sw1, swEff1) = update (KPageUp (noMods { modCtrl = True })) twoBoth
      (_, swEff2) = update (KPageDown (noMods { modCtrl = True })) sw1
      writesWithId effs = [ (i, b) | EffTermWrite i b <- effs ]
  check "wire: tab switch while focused sends old tab out and new tab in"
    (writesWithId swEff1 == [(tid2, "\ESC[O"), (tid, "\ESC[I")]
     && writesWithId swEff2 == [(tid, "\ESC[O"), (tid2, "\ESC[I")])
  -- Window focus (KFocus) while focused vs unfocused
  let (_, winOut) = update (KFocus False) focOn
      (_, winIn) = update (KFocus True) focOn
      (_, docWinOut) = update (KFocus False) leftPanel
      (_, docWinIn) = update (KFocus True) leftPanel
  check "wire: KFocus sends ESC[O/ESC[I only while panel has focus"
    (writes winOut == ["\ESC[O"] && writes winIn == ["\ESC[I"]
     && null (writes docWinOut) && null (writes docWinIn))

  -- 4. VtTitle into tab titles
  let (titled, titEffs) = termOutput tid "\ESC]0;hello-title\a" shell
      hdrOf e = screenRows e !! loPanelTop (computeLayout e)
  check "wire: OSC 0 title shows in tab header and never emits EffSetTitle or changes windowTitle"
    ("hello-title" `isInfixOf` hdrOf titled
     && null [ () | EffSetTitle _ <- titEffs ]
     && not ("hello-title" `isInfixOf` windowTitle titled))
  let (titled2, _) = termOutput tid "\ESC]2;second-title\a" titled
  check "wire: OSC 2 updates tab title" ("second-title" `isInfixOf` hdrOf titled2)
  let (cleared, _) = termOutput tid "\ESC]0;\a" titled2
  check "wire: empty OSC 0 restores default shell tab label"
    (maybe True (T.null . tmTitle) (activeTerm (edTerm cleared))
     && "sh" `isInfixOf` hdrOf cleared && not ("second-title" `isInfixOf` hdrOf cleared))
  -- Sanitize control characters (C0, DEL, C1, bidi override)
  let ctrlClean = sanitizeTitle "\x01\x1bhi\t\n\r\x7f\x9b\x202eok\x07"
  check "wire: sanitizeTitle strips C0/DEL/C1/bidi controls"
    (ctrlClean == "hiok" && T.null (sanitizeTitle "\x01\x02\x7f\x9b   "))
  let (ctrlEd, _) = termOutput tid "\ESC]0;\x01\x02\x7f\a" titled2
  check "wire: control-only title falls back to default shell label"
    ("sh" `isInfixOf` hdrOf ctrlEd)
  -- Long title cut by cells, wide CJK chars measured in cells, header fits
  let longAscii = T.replicate 100 "x"
      cutAscii = sanitizeTitle longAscii
      wide20 = T.replicate 20 "\x4e2d"   -- 20 CJK chars = 40 cells
      cutWide = sanitizeTitle wide20
      oddWide = sanitizeTitle ("a" <> wide20)
      (wideEd, _) = termOutput tid ("\ESC]0;" <> bsUtf8 (T.unpack wide20) <> "\a") shell
      wideSegs = termHeaderSegs wideEd
      maxCol = maximum (0 : [ hsCol s + strCells (hsText s) | s <- wideSegs ])
  check "wire: long title cut by cells and wide chars measured accurately"
    (strCells (T.unpack cutAscii) == maxTabTitleCells
     && strCells (T.unpack cutWide) == maxTabTitleCells
     && T.length cutWide == maxTabTitleCells `div` 2
     && strCells (T.unpack oddWide) == maxTabTitleCells - 1
     && maxCol <= loCols (computeLayout wideEd))

  -- 5. VtNotify (OSC 9 / OSC 777) into notification route with sanitize & rate limit
  let outOfSight = fst (update toggleKey shell)   -- panel visible, keys in document
      (n1, nEff1) = termOutputAt 100.0 tid "\ESC]9;build done\a" outOfSight
  check "wire: OSC 9 out of sight sets status bar and emits EffTermNotify True"
    (edStatus n1 == "build done" && [ (m, s) | EffTermNotify m s <- nEff1 ] == [("build done", True)])
  let (nInSight, nEffIn) = termOutputAt 100.0 tid "\ESC]9;build done\a" shell
  check "wire: OSC 9 in sight leaves status bar alone and emits EffTermNotify False"
    (edStatus nInSight == edStatus shell && [ (m, s) | EffTermNotify m s <- nEffIn ] == [("build done", False)])
  let (n777, nEff777) = termOutputAt 100.0 tid "\ESC]777;notify;Tests;All passed\a" outOfSight
  check "wire: OSC 777 combines title and body"
    (edStatus n777 == "Tests: All passed" && [ m | EffTermNotify m _ <- nEff777 ] == ["Tests: All passed"])
  -- Sanitize and cap at maxNotifyChars
  let dirtyNote = sanitizeNotify "T\x01\x7f\x9b\x202e" (T.replicate 250 "z")
  check "wire: sanitizeNotify strips controls, caps at 200 chars, drops empty"
    (fmap T.length dirtyNote == Just maxNotifyChars
     && maybe False ("T: zzz" `T.isPrefixOf`) dirtyNote
     && isNothing (sanitizeNotify "\x01\x02" "  \x7f\x9b  "))
  -- Rate limiting: second within 1s dropped, multiple in one chunk dropped, after 1s allowed
  let (rlBurst, rlBurstEff) = termOutputAt 200.0 tid "\ESC]9;first\a\ESC]9;second\a" outOfSight
      (rlSoon, rlSoonEff) = termOutputAt 200.5 tid "\ESC]9;too soon\a" rlBurst
      (rlLater, rlLaterEff) = termOutputAt 201.0 tid "\ESC]9;allowed\a" rlSoon
  check "wire: VtNotify rate-limits to at most one per terminal per second"
    ([ m | EffTermNotify m _ <- rlBurstEff ] == ["first"]
     && null [ m | EffTermNotify m _ <- rlSoonEff ]
     && edStatus rlSoon == "first"
     && [ m | EffTermNotify m _ <- rlLaterEff ] == ["allowed"]
     && edStatus rlLater == "allowed")

  -- 6. VtClipboard (OSC 52) stays dropped
  let (_, rawEvs) = Vt.feed "\ESC]52;c;aGVsbG8=\a" (Vt.newVtScreen 100 10 40)
      withClip = shell { edClipboard = "keep-me" }
      (after52, eff52) = termOutputAt 50.0 tid "\ESC]52;c;aGVsbG8=\a\ESC]52;c;?\a" withClip
  check "wire: OSC 52 emits VtClipboard in emulator but is completely dropped by hub"
    (rawEvs == [VtClipboard "hello"]
     && null eff52
     && edClipboard after52 == "keep-me"
     && not (any ("aGVsbG8" `isInfixOf`) (screenRows after52)))
  where
    bsUtf8 = BS.pack . concatMap utf8Byte
    utf8Byte c
      | n < 0x80 = [fromIntegral n]
      | n < 0x800 = [fromIntegral (0xc0 + n `div` 64), fromIntegral (0x80 + n `mod` 64)]
      | otherwise = [fromIntegral (0xe0 + n `div` 4096), fromIntegral (0x80 + (n `div` 64) `mod` 64), fromIntegral (0x80 + n `mod` 64)]
      where n = fromEnum c

------------------------------------------------------------------------------
-- The UI review's fixes (plan 0046): selection on the alternate screen and
-- after combining marks, the terminal's keys under a held document, the
-- keys the panel keeps, a forwarded press's release, the completion popup
-- over the panel, the menus' letters.

uiFixTests :: (String -> Bool -> IO ()) -> IO ()
uiFixTests check = do
  let lo = computeLayout shell
      top = loPanelTop lo
      g = loTermGutter lo
      tid = activeId shell
      outp e b = fst (termOutput (activeId e) b e)
      selOf e = activeTerm (edTerm e) >>= \t -> tmSel t >>= selText (tmScreen t)
      drag e r c0 c1 = feed e [press 1 (top + 1 + r) (g + c0), motion (top + 1 + r) (g + c1) 1, release (top + 1 + r) (g + c1) 1]
      utf8 = TE.encodeUtf8

  -- 1: the alternate screen. The shell's lines are behind it; a selection
  -- is of what shows.
  let prim = outp shell "PRIMARY-LINE-1\r\nPRIMARY-LINE-2\r\n$ "
      alt = outp prim (utf8 "\ESC[?1049h\ESC[HALT-SCREEN-ROW-0\r\nALT-ROW-1 x\r\n\x6f22\x5b57y e\x0301z")
      sel0 = drag alt 0 0 9
      (_, cEffs) = update (KCtrlChar 'c') sel0
  check "uifix: a drag on the alternate screen selects what it shows" (selOf sel0 == Just "ALT-SCREEN")
  check "uifix: and Ctrl+C copies that, not the shell's line behind it"
    ([ t | EffCopy t <- cEffs ] == ["ALT-SCREEN"] && null (writes cEffs))
  check "uifix: a double click there selects the shown word"
    (selOf (feed alt [press 2 (top + 1) (g + 6), release (top + 1) (g + 6) 1]) == Just "ALT-SCREEN-ROW-0")
  check "uifix: a triple click there selects the shown row"
    (selOf (feed alt [press 3 (top + 2) (g + 2), release (top + 2) (g + 2) 1]) == Just "ALT-ROW-1 x")
  check "uifix: rows of the alternate screen are lines"
    (selOf (feed alt [press 1 (top + 1) (g + 11), motion (top + 2) (g + 2) 1, release (top + 2) (g + 2) 1])
       == Just "ROW-0\nALT")
  check "uifix: wide glyphs once, a combining mark with its glyph"
    (selOf (drag alt 2 0 7) == Just "\x6f22\x5b57y e\x0301z")
  check "uifix: Open Selection as Document takes the shown text too"
    (bufferToText LF False (edBuffer (fst (runAction MATermOpenOutput sel0))) == "ALT-SCREEN")
  let backSel = drag (outp alt "\ESC[?1049l") 0 0 9
  check "uifix: back on the primary screen the same cells are the shell's" (selOf backSel == Just "hello worl")

  -- 6: a combining mark has no cell, so the cells after it do not drift
  let marked = outp shell (utf8 "cafe\x0301 xyz")          -- row 1: "$ café xyz"
      dbl c = selOf (feed marked [press 2 (top + 2) (g + c), release (top + 2) (g + c) 1])
  check "uifix: a double click after a combining mark selects the whole word" (dbl 7 == Just "xyz")
  check "uifix: and on its last cell" (dbl 9 == Just "xyz")
  check "uifix: the marked word keeps its mark" (dbl 3 == Just "cafe\x0301")
  let wide = outp shell (utf8 "\x6f22 abc")                -- "$ 漢 abc": 漢 is cells 2-3
  check "uifix: a wide glyph still takes two cells"
    (selOf (feed wide [press 2 (top + 2) (g + 6), release (top + 2) (g + 6) 1]) == Just "abc")

  -- 3: a load or a picture write holds the document's input, not the terminal's
  let loading = shell { edLoading = Just ("big.pdf", 0) }
      writing = shell { edImageBusy = Just (ImageBusy 1 "Saving") }
      held k e = update k e
  check "uifix: typing reaches the shell while a document loads"
    (writes (snd (held (KChar 'a') loading)) == ["a"] && writes (snd (held (KCtrlChar 'c') loading)) == ["\ETX"])
  check "uifix: and while a picture is being written"
    (writes (snd (held (KChar 'a') writing)) == ["a"] && writes (snd (held KEsc writing)) == ["\ESC"])
  let docLoading = loading { edFocus = FEdit }
      (dl1, dlEffs) = held (KChar 'a') docLoading
  check "uifix: the document's keys stay held"
    (null dlEffs && edBuffer dl1 == edBuffer docLoading && edFocus dl1 == FEdit)
  check "uifix: the toggle moves between them under the hold"
    (edFocus (fst (held toggleKey docLoading)) == FTerm && edFocus (fst (held toggleKey loading)) == FEdit)
  check "uifix: a click in the grid gives the panel the keys under the hold"
    (edFocus (fst (held (press 1 (top + 2) (g + 1)) docLoading)) == FTerm)
  check "uifix: nothing opens under the hold (F10, the report, the header's buttons)"
    (edFocus (fst (held (KFn 10 noMods) loading)) == FTerm
     && null (snd (held (KFn 9 noMods { modShift = True }) loading))
     && and [ termCount (edTerm (fst (held (press 1 top (hsCol sg)) loading))) == 1
              && loPanelH (computeLayout (fst (held (press 1 top (hsCol sg)) loading))) == loPanelH lo
            | sg <- termHeaderSegs loading, hsItem sg `elem` [HNew, HHide, HClose, HActivity] ])
  check "uifix: the wheel scrolls the terminal under the hold"
    (let long = foldl (\e _ -> outp e "x\r\n") loading [1 .. 40 :: Int]
     in maybe 0 tmScroll (activeTerm (edTerm (fst (held (KMouse (MouseEvent MBWheelUp 5 (top + 2) True False noMods 1 Nothing)) long)))) == 3)

  -- 8: the keys the panel keeps
  let ctrlM = noMods { modCtrl = True }
      csM = noMods { modCtrl = True, modShift = True }
      two = fst (termAction MANewTerminal shell)
      block = "\ESC]133;A\a$ \ESC]133;B\aecho\r\n\ESC]133;C\ahi\r\n\ESC]133;D;0\a\ESC]133;A\a$ \ESC]133;B\a"
      blocks = outp shell block
      blocksAlt = outp blocks "\ESC[?1049h\ESC[Hfull screen"
  check "uifix: with one terminal Ctrl+PgUp/PgDn are the child's"
    (writes (snd (update (KPageDown ctrlM) shell)) == ["\ESC[6;5~"]
     && writes (snd (update (KPageUp ctrlM) shell)) == ["\ESC[5;5~"])
  check "uifix: with two they switch"
    (null (writes (snd (update (KPageDown ctrlM) two))) && activeId (fst (update (KPageDown ctrlM) two)) /= activeId two)
  check "uifix: Ctrl+Shift+Up jumps to a command at the shell"
    (null (writes (snd (update (KArrow DUp csM) blocks))))
  check "uifix: and is the child's on the alternate screen"
    (writes (snd (update (KArrow DUp csM) blocksAlt)) == ["\ESC[1;6A"]
     && writes (snd (update (KArrow DDown csM) blocksAlt)) == ["\ESC[1;6B"])
  let (f10sh, f10shEffs) = update (KFn 10 noMods) shell
      (f10alt, f10altEffs) = update (KFn 10 noMods) blocksAlt
  check "uifix: F10 at the shell is the menu bar" (edFocus f10sh == FMenu && null (writes f10shEffs))
  check "uifix: F10 on the alternate screen is the child's (mc, htop)"
    (edFocus f10alt == FTerm && writes f10altEffs == ["\ESC[21~"])
  check "uifix: Shift+F10 stays the header's menu there" (isJust (edCtxMenu (fst (update (KFn 10 noMods { modShift = True }) blocksAlt))))
  let hintKeys e = [ hintKey h | h <- hintItems e ]
  check "uifix: the hint bar offers F10 only where it is the menu's"
    ("F10" `elem` hintKeys shell && "F10" `notElem` hintKeys blocksAlt)
  check "uifix: every hint of the focused panel is a key the panel takes"
    (and [ null (writes (snd (update k e))) || k == KCtrlChar 'c'
         | e <- [shell, two, blocksAlt], Hint _ _ (Just k) <- hintItems e ])
  let man = manualText
  check "uifix: the manual's config example has every terminal key"
    (all (`T.isInfixOf` man) [ "terminal-key = ", "terminal-shell = ", "terminal-height = ", "terminal-scrollback = "
                             , "terminal-integration = ", "terminal-notify-after = " ])
  check "uifix: the manual no longer says the toggle is the only key kept"
    (not ("the one key" `T.isInfixOf` man) && "Ctrl+Space" `T.isInfixOf` man)

  -- 9: a press forwarded to the child gets its release wherever it happens
  let mouseOn = outp shell "\ESC[?1002h\ESC[?1006h"
      (pressed, pEffs) = update (press 1 (top + 2) (g + 3)) mouseOn
      docRow = loTextTop lo + 1
      (dragged, dEffs) = update (motion docRow 10 1) pressed
      (released, rEffs) = update (release docRow 10 1) dragged
      sgr b c r fin = BS.concat ["\ESC[<", bsShow b, ";", bsShow c, ";", bsShow r, fin]
      bsShow = BS.pack . map (fromIntegral . fromEnum) . show
  check "uifix: the press goes to the child" (writes pEffs == [sgr (0 :: Int) (4 :: Int) (2 :: Int) "M"])
  check "uifix: the drag over the document is still the child's, clamped to the grid"
    (writes dEffs == [sgr (32 :: Int) (10 - g + 1) (1 :: Int) "M"] && edFocus dragged == FTerm)
  check "uifix: and so is the release"
    (writes rEffs == [sgr (0 :: Int) (10 - g + 1) (1 :: Int) "m"] && isNothing (tpChildPress (edTerm released))
     && edCursor released == edCursor mouseOn && edFocus released == FTerm)
  check "uifix: after it the mouse over the document is the document's again"
    (null (writes (snd (update (release docRow 10 1) released)))
     && edFocus (fst (update (press 1 docRow 10) released)) == FEdit)
  check "uifix: a press with no child listening is not owed a release"
    (isNothing (tpChildPress (edTerm (fst (update (press 1 (top + 2) (g + 3)) shell)))))
  let below = fst (update (release (loStatusRow lo) 200 1) pressed)
  check "uifix: a release far outside is clamped too" (isNothing (tpChildPress (edTerm below)))
  check "uifix: a terminal that went away is owed nothing"
    (null (writes (snd (update (release docRow 10 1) (termExited tid 0 pressed)))))

  -- 10: the completion popup drawn over a maximised panel takes its clicks
  let buf = fromText "alpha alphabet alphabetic alpine alps alto altitude\nal"
      doc0 = (toggleMaximiseT shell) { edBuffer = buf, edSavedBuffer = buf, edCursor = Pos 1 2
                                      , edFocus = FEdit, edKittyKeys = True }
      popped = fst (update (KCtrlChar ' ') doc0)
  case edComplete popped of
    Nothing -> check "uifix: the completion popup opens" False
    Just cp -> do
      let (y, x, h, _) = completeGeom popped cp
          loP = computeLayout popped
          row = y + h - 1
          picked = fst (update (press 1 row (x + 1)) popped)
          want = listToMaybe (drop (cpTop cp + h - 1) (cpItems cp))
      check "uifix: the popup reaches over the maximised panel" (row >= loPanelTop loP && h >= 2)
      check "uifix: a click on a row over the panel picks that word"
        (isNothing (edComplete picked) && edFocus picked == FEdit
         && fmap (\w -> "alpha alphabet alphabetic alpine alps alto altitude\n" <> w) want
              == Just (bufferToText LF False (edBuffer picked)))

  -- 7: every entry of a menu has its own letter, in every state
  let sel = feed shell [press 2 (top + 1) (g + 7), release (top + 1) (g + 7) 1]
      running = outp shell "\ESC]133;A\a$ \ESC]133;B\asleep 9\r\n\ESC]633;E;sleep 9\a\ESC]133;C\a"
      states = [ ("no panel", base), ("panel", shell), ("document", shell { edFocus = FEdit })
               , ("maximised", toggleMaximiseT shell), ("selection", sel), ("two", two)
               , ("blocks", blocks), ("running", running), ("alt", blocksAlt)
               , ("hidden", fst (termAction MAHideTerminal two))
               , ("maximised selection", toggleMaximiseT sel), ("kitty", two { edKittyKeys = True }) ]
      letter lbl = case T.breakOn "&" lbl of
        (_, r) | T.length r >= 2 -> Just (toLower (T.index r 1))
        _ -> Nothing
      dups es = let ls = mapMaybe letter [ l | MEItem l _ _ <- es ] in length ls - length (nub ls)
      -- every entry is reached by its own letter
      reach es = and [ mnemonicItemIn es c == Just i | (i, MEItem l _ _) <- zip [0 ..] es, Just c <- [letter l] ]
      menus = [0 .. length menuBar - 1]
  check "uifix: the menus plan 0046 added to are there"
    (all (`elem` map menuTitle menuBar) ["Te&rminal", "F&ind", "&View", "&Edit"])
  mapM_ (\(name, e) ->
           check ("uifix: unique menu letters, " ++ name)
             (and [ dups (entriesFor e i) == 0 && reach (entriesFor e i) | i <- menus ]))
        states
  let termMenu e = concat [ entriesFor e i | (i, m) <- zip [0 :: Int ..] menuBar, menuTitle m == "Te&rminal" ]
      accel e a = listToMaybe [ k | MEItem _ k a' <- termMenu e, a' == a ]
  check "uifix: the report's key as it works where the menu was opened"
    (accel shell MATermActivity == Just "Shift+F9" && accel (shell { edFocus = FEdit, edTerm = (edTerm shell) { tpFocused = False } }) MATermActivity == Just "F9")
  check "uifix: tab and command keys are shown only where the panel takes them"
    (accel two MANextTerminal == Just "Ctrl+PgDn"
     && accel (two { edFocus = FEdit, edTerm = (edTerm two) { tpFocused = False } }) MANextTerminal == Just ""
     && accel blocks MATermPrevCmd == Just "Ctrl+Shift+\x2191"
     && accel (blocks { edFocus = FEdit, edTerm = (edTerm blocks) { tpFocused = False } }) MATermPrevCmd == Just "")
  where
    toggleMaximiseT e = fst (termAction MAMaximiseTerminal e)

------------------------------------------------------------------------------
-- File > Open Terminal Panel, and the Terminal menu off the bar until a
-- terminal of ours exists.

menuBarTests :: (String -> Bool -> IO ()) -> IO ()
menuBarTests check = do
  let ixOf t = head [ i | (i, m) <- zip [0 ..] menuBar, menuTitle m == t ]
      termIx = ixOf "Te&rminal"
      winIx = ixOf "&Window"
      helpIx = ixOf "&Help"
      fileIx = ixOf "&File"
      barRow e = head (screenRows e)
      onBar e = [ i | (i, _, _) <- menuBarSlots e ]
      fileActs e = [ a | MEItem _ _ a <- entriesFor e fileIx ]
      menuAt' e i = e { edFocus = FMenu, edMenu = MenuState i True 0 }
  check "menubar: no Terminal menu before a terminal exists"
    (not (menuShown base termIx) && termIx `notElem` onBar base
     && not ("Terminal" `isInfixOf` barRow base) && "Help" `isInfixOf` barRow base)
  check "menubar: the Terminal menu appears with a terminal"
    (menuShown shell termIx && "Terminal" `isInfixOf` barRow shell)
  check "menubar: Alt+R opens nothing without a terminal, the Terminal menu with one"
    (edFocus (feed base [KAltChar 'r']) /= FMenu
     -- (from the document: in a focused panel Alt+R is the child's)
     && msMenuIx (edMenu (feed shell [toggleKey, KAltChar 'r'])) == termIx)
  check "menubar: Right from Window skips the hidden menu"
    (msMenuIx (edMenu (feed (menuAt' base winIx) [KArrow DRight noMods])) == helpIx
     && msMenuIx (edMenu (feed (menuAt' shell winIx) [KArrow DRight noMods])) == termIx
     && msMenuIx (edMenu (feed (menuAt' base helpIx) [KArrow DLeft noMods])) == winIx)
  let helpCol = head [ c | (i, c, _) <- menuBarSlots base, i == helpIx ]
      clicked = feed base [press 1 0 (helpCol + 1)]
  check "menubar: a click where Help is drawn opens Help"
    (edFocus clicked == FMenu && msMenuIx (edMenu clicked) == helpIx
     && "Help" `isInfixOf` drop helpCol (barRow base))
  check "menubar: File offers Open Terminal Panel with the terminal key"
    (MAOpenTerminal `elem` fileActs base
     && not (null [ () | MEItem _ k MAOpenTerminal <- entriesFor base fileIx, k == "Ctrl+`" ]))
  let (opn, opnEffs) = termAction MAOpenTerminal base
  check "menubar: Open Terminal Panel shows the panel and starts a shell"
    (tpVisible (edTerm opn) && termCount (edTerm opn) == 1
     && not (null [ () | EffTermSpawn{} <- opnEffs ]))
  check "menubar: Open Terminal Panel keeps the keys in a focused panel"
    (edFocus (fst (termAction MAOpenTerminal shell)) == FTerm)
  let back = feed shell [toggleKey]
  check "menubar: Open Terminal Panel focuses a showing panel"
    (edFocus back /= FTerm && edFocus (fst (termAction MAOpenTerminal back)) == FTerm)
  let hiddenP = fst (termAction MAHideTerminal shell)
  check "menubar: Open Terminal Panel brings a hidden panel back"
    (let e = fst (termAction MAOpenTerminal hiddenP)
     in tpVisible (edTerm e) && edFocus e == FTerm && termCount (edTerm e) == 1)
  check "menubar: a hidden panel's terminal keeps the menu on the bar"
    (menuShown hiddenP termIx)
  let noPty = base { edTerm = (edTerm base) { tpAvailable = False } }
  check "menubar: without ptys the Terminal menu stays for the host split"
    (menuShown noPty termIx && MAOpenTerminal `notElem` fileActs noPty)

-- | The panel offers pictures to its programs only where the real terminal
-- draws them; the native window (--gui) reports kitty pixels for its own
-- chrome but never composites a panel picture, so it must not offer them.
guiHostTests :: (String -> Bool -> IO ()) -> IO ()
guiHostTests check = do
  let gfx = setCellPx (10, 20) (setGfxCaps True False False base)
      hostOf e = [ Vt.vtHost (tmScreen t) | t <- termList (edTerm e) ]
      synced e = fst (termSyncHost e)
      tty = synced (opened gfx "$ ")
      gui = synced (opened (gfx { edGuiWindow = True }) "$ ")
  check "panel offers pictures on a kitty terminal"
    (termGfxActive tty && all vhGraphics (hostOf tty) && not (null (hostOf tty)))
  check "panel never offers pictures in the --gui window"
    (not (termGfxActive gui) && not (any vhGraphics (hostOf gui)) && not (null (hostOf gui)))
  check "the --gui window still tells the panel its cell size"
    (all ((== Just (10, 20)) . vhCellPx) (hostOf gui))
