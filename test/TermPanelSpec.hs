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
import Data.List (isInfixOf)
import Data.Maybe (isJust, isNothing, listToMaybe)
import qualified Data.Text as T

import Cmedit.ConfigFile (defaultConfig)
import Cmedit.Editor
import Cmedit.EditorState (Layout(..), computeLayout)
import Cmedit.Menu (MenuAction(..), MenuEntry(..), menuBar)
import Cmedit.TextBuffer (lineCount)
import Cmedit.Render (Screen(..), renderEditor)
import Cmedit.Types

termPanelSpec :: (String -> Bool -> IO ()) -> IO ()
termPanelSpec check = do
  layoutTests check
  focusTests check
  keyTests check
  mouseTests check
  renderTests check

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
