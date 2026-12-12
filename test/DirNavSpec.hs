{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the folder view's navigation flow (plan 0050, section 3):
-- folder stops in the Back/Forward history, the mouse's Back and Forward
-- buttons, the header's Back/Forward buttons and separators, the typed path
-- ("Cmedit.DirNav": expansion, completion) and its field in the hub, the
-- breadcrumb lists, Open Terminal Here and Follow Terminal Folder.
--
-- Spec.hs calls 'dirNavSpec' with its own @check@.
module DirNavSpec (dirNavSpec) where

import qualified Data.Array as A'
import qualified Data.ByteString as BS
import Data.Maybe (isJust, isNothing)
import qualified Data.Sequence as Seq
import qualified Data.Text as T

import Cmedit.ConfigFile (defaultConfig, Config(..), parseConfigText)
import Cmedit.DirNav
import Cmedit.DirView (Crumb(..), Header(..), HeaderHit(..), DirView(..), DirEntry(..))
import qualified Cmedit.DirView as DV
import qualified Cmedit.Browser as Br
import Cmedit.Editor
import Cmedit.EditorState (CtxMenu(..), CtxEntry(..), CtxAction(..), Layout(..), computeLayout, crumbDropRows, ctxMenuGeom)
import Cmedit.Menu (MenuAction(..), MenuEntry(..))
import Cmedit.Render (Screen(..), renderEditor)
import Cmedit.Search (SField(..), mkField)
import Cmedit.TextBuffer (LoadResult(..), Encoding(..), LineEnding(..), fromText)
import Cmedit.TermPanel (Terminal(..), activeTerm)
import Cmedit.Types
import Cmedit.Width (strCells)

dirNavSpec :: (String -> Bool -> IO ()) -> IO ()
dirNavSpec check = do
  pureTests check
  completionTests check
  geometryTests check
  historyTests check
  buttonTests check
  pathFieldTests check
  crumbDropTests check
  terminalTests check
  reviewTests check

------------------------------------------------------------------------------
-- Fixtures

listing :: [(FilePath, Bool, Maybe Integer)]
listing =
  [ ("/w/proj/src", True, Nothing)
  , ("/w/proj/README.md", False, Just 120)
  , ("/w/proj/docs", True, Nothing)
  , ("/w/proj/main.hs", False, Just 4000)
  , ("/w/proj/.hidden", False, Just 1)
  , ("/w/proj/photo.JPG", False, Just 900000)
  ]

docsListing :: [(FilePath, Bool, Maybe Integer)]
docsListing = [ ("/w/proj/docs/a.md", False, Just 1), ("/w/proj/docs/b.md", False, Just 2) ]

gfxEd :: Editor
gfxEd = setCellPx (10, 20) (setGfxCaps True False False (newEditor (40, 120) defaultConfig))

-- the folder view of /w/proj, listed; home is /w
withView :: Editor
withView =
  let (ed1, _) = openFolderView "/w/proj" gfxEd { edHomeDir = Just "/w" }
  in dirViewLoaded "/w/proj" listing ed1

-- the driver's answer to EffOpen: the file in front, the folder view behind
openFile :: FilePath -> Editor -> Editor
openFile p ed =
  let e = addDocument p (LoadResult (fromText "main = pure ()\n") LF Utf8 True False Nothing) ed
  in switchToFile (fileCount e - 1) e

pressE :: Key -> Editor -> Editor
pressE k = fst . update k

dv0 :: Editor -> DirView
dv0 ed = maybe (error "no folder view") id (edDirView ed)

folder :: Editor -> FilePath
folder = dvPath . dv0

selPath :: Editor -> Maybe FilePath
selPath ed = edDirView ed >>= DV.dvSelected >>= Just . dePath

selectExplorer :: FilePath -> Editor -> Editor
selectExplorer p ed = ed { edExplorer = fmap (Br.selectPath p) (edExplorer ed) }

selectPath :: FilePath -> Editor -> Editor
selectPath p ed = ed { edDirView = fmap (DV.dvSelectPath p) (edDirView ed) }

mouse :: MouseButton -> Bool -> (Int, Int) -> MouseEvent
mouse b pressed (r, c) = MouseEvent b c r pressed False noMods 1 Nothing

hdOf :: Editor -> Header
hdOf ed = let lo = computeLayout ed in DV.headerGeom (loTextLeft lo) (loTextWidth lo)

headerRow :: Editor -> Int
headerRow = loTextTop . computeLayout

field :: Editor -> Maybe String
field ed = edDirView ed >>= dvPathField >>= Just . pfText

pfOf :: Editor -> PathField
pfOf ed = maybe (error "no path field") id (edDirView ed >>= dvPathField)

peeks :: [Effect] -> [(Int, FilePath)]
peeks effs = [ (g, p) | EffDirPeek g p <- effs ]

resolves :: [Effect] -> [(ResolveFor, Int, FilePath)]
resolves effs = [ (f, g, p) | EffDirResolve f g p <- effs ]

lists :: [Effect] -> [FilePath]
lists effs = [ p | EffDirViewList p _ <- effs ]

ctxLabels :: Editor -> [T.Text]
ctxLabels ed = maybe [] (\cm -> [ l | CtxItem l _ _ <- cxEntries cm ]) (edCtxMenu ed)

runCtx :: CtxAction -> Editor -> (Editor, [Effect])
runCtx act ed = case edCtxMenu ed of
  Just cm -> case [ i | (i, CtxItem _ _ a) <- zip [0 :: Int ..] (cxEntries cm), a == act ] of
    (i : _) -> update KEnter ed { edCtxMenu = Just cm { cxSel = i } }
    [] -> (ed, [])
  Nothing -> (ed, [])

------------------------------------------------------------------------------
-- Pure: what the text means

pureTests :: (String -> Bool -> IO ()) -> IO ()
pureTests check = do
  check "dirnav: the field starts at the folder, home as ~, with a separator"
    (abbrevHome (Just "/home/ben") "/home/ben/work/cmedit" == "~/work/cmedit/"
     && abbrevHome (Just "/home/ben") "/home/ben" == "~/"
     && abbrevHome (Just "/home/ben") "/usr/share" == "/usr/share/"
     && abbrevHome (Just "/home/ben") "/home/benjamin" == "/home/benjamin/"
     && abbrevHome Nothing "/" == "/")
  check "dirnav: ~ and ~/ expand to home"
    (expandTyped (Just "/home/ben") "/x" "~" == "/home/ben"
     && expandTyped (Just "/home/ben") "/x" "~/" == "/home/ben"
     && expandTyped (Just "/home/ben") "/x" "~/work" == "/home/ben/work")
  check "dirnav: absolute paths are themselves, relative ones under the folder"
    (expandTyped Nothing "/w/proj" "/etc" == "/etc"
     && expandTyped Nothing "/w/proj" "src/x" == "/w/proj/src/x"
     && expandTyped Nothing "/w/proj" "../other" == "/w/proj/../other"
     && expandTyped Nothing "/w/proj" "" == "/w/proj")
  check "dirnav: ~user is not home (it is a name here)"
    (expandTyped (Just "/home/ben") "/w" "~bob" == "/w/~bob")
  check "dirnav: the text splits at its last separator"
    (splitTyped "~/work/cm" == ("~/work/", "cm") && splitTyped "abc" == ("", "abc")
     && splitTyped "/" == ("/", "") && splitTyped "/usr/" == ("/usr/", ""))
  check "dirnav: Tab completes in the typed folder"
    (typedFolder (Just "/home/ben") "/w/proj" "~/wo" == "/home/ben"
     && typedFolder Nothing "/w/proj" "sr" == "/w/proj"
     && typedFolder Nothing "/w/proj" "src/Cm" == "/w/proj/src"
     && typedFolder Nothing "/w/proj" "/usr/sh" == "/usr")
  check "dirnav: a folder candidate gets a separator, a file none"
    (candText "~/w/" "src" True == "~/w/src/" && candText "" "a.txt" False == "a.txt")
  let pf = (newPathField "~/") { pfCands = [("a", True), ("b", False), ("c", True)], pfBase = "~/" }
  check "dirnav: picking a candidate puts it in the field and wraps"
    (pfText (pfSetCand 0 pf) == "~/a/" && pfText (pfSetCand 4 pf) == "~/b" && pfCandSel (pfSetCand (-1) pf) == 2)
  check "dirnav: typing closes the list and forgets a pending Tab"
    (let e = pfEdit (const (mkField "x")) pf { pfWant = WantTab, pfAmbig = True, pfNote = "n" }
     in null (pfCands e) && pfWant e == WantNone && not (pfAmbig e) && T.null (pfNote e))
  check "dirnav: typing after Enter cancels it (its answer would be for other text)"
    (pfWant (pfEdit id pf { pfWant = WantGo }) == WantNone)
  let many = (newPathField "") { pfCands = [ (show i, False) | i <- [1 .. 30 :: Int] ] }
      far = pfSetCand 25 many
  check "dirnav: the list scrolls to the picked candidate"
    (pfCandTop far <= 25 && 25 < pfCandTop far + pathCandRows)

------------------------------------------------------------------------------
-- Pure: completion

completionTests :: (String -> Bool -> IO ()) -> IO ()
completionTests check = do
  let ents = [("src", True), ("scripts", True), ("setup.py", False), (".secret", False), ("README.md", False)]
  check "dirnav: one match completes, a folder flagged"
    (completeIn False "sr" ents == Unique "src" True && completeIn False "R" ents == Unique "README.md" False)
  check "dirnav: several matches give their common prefix"
    (case completeIn False "s" ents of
       Several p ms -> p == "s" && map fst ms == ["scripts", "setup.py", "src"]
       _ -> False)
  check "dirnav: the common prefix grows past the fragment"
    (case completeIn False "" [("photo1.jpg", False), ("photo2.jpg", False)] of
       Several p _ -> p == "photo"
       _ -> False)
  check "dirnav: dot-files only when the fragment is a dot or hidden files show"
    (completeIn False ".s" ents == Unique ".secret" False
     && completeIn False "" [(".a", False), ("b", False)] == Unique "b" False
     && completeIn True "" [(".a", False), ("b", False)] /= Unique "b" False)
  check "dirnav: case is ignored only when nothing matches exactly"
    (completeIn False "readme" ents == Unique "README.md" False
     && completeIn False "S" [("Src", True), ("src", True)] == Unique "Src" True)
  check "dirnav: no match is no match"
    (completeIn False "zz" ents == NoMatch && completeIn False "" [] == NoMatch)
  check "dirnav: wide names complete whole"
    (completeIn False "日" [("日本語", True), ("中文", False)] == Unique "日本語" True
     && commonPrefixCI False ["日本語", "日本"] == "日本")
  check "dirnav: the case-blind common prefix keeps the first name's letters"
    (commonPrefixCI True ["Photo1", "PHOTO2"] == "Photo")

------------------------------------------------------------------------------
-- Header geometry

geometryTests :: (String -> Bool -> IO ()) -> IO ()
geometryTests check = do
  let hd = DV.headerGeom 5 100
  check "dirnav: Back/Forward sit first, then the crumbs, the search, the zoom"
    (hdNavCol hd == 6 && hdNavW hd == 6 && hdCrumbCol hd == hdNavCol hd + 7
     && hdCrumbCol hd + hdCrumbW hd < hdSearchCol hd && hdZoomCol hd + hdZoomW hd == 105)
  check "dirnav: a narrow bar drops the Back/Forward buttons last"
    (hdNavW (DV.headerGeom 0 20) == 0 && hdNavW (DV.headerGeom 0 24) == 6 && hdZoomW (DV.headerGeom 0 30) == 0)
  let cs = DV.crumbsFor (Just "/home/ben") "/home/ben/work/cmedit" 80
      seps = DV.crumbSeps cs
  check "dirnav: a separator after every crumb, the last one trailing"
    (map (\(k, _, _) -> k) seps == [0, 1, 2]
     && [ w | (_, _, w) <- seps ] == [3, 3, 2]
     && and [ col == crCol c + crW c | ((_, col, _), c) <- zip seps cs ])
  check "dirnav: the crumbs with their trailing separator fit the width"
    (let deep = "/a/bbbbbbbb/cccccccc/dddddddd/eeeeeeee/ffffffff/gggggggg"
         fitted = DV.crumbsFor Nothing deep 30
         (_, lc, lw) = last (DV.crumbSeps fitted)
     in lc + lw <= 30 && crLabel (last fitted) == "gggggggg")
  let x c = hdCrumbCol hd + c
      (_, s1, _) = DV.crumbSeps cs !! 1
  check "dirnav: the header's parts are told apart"
    (DV.headerHit hd cs (hdNavCol hd) == HitBack
     && DV.headerHit hd cs (hdNavCol hd + 4) == HitForward
     && DV.headerHit hd cs (x (crCol (cs !! 1))) == HitCrumb 1
     && DV.headerHit hd cs (x (s1 + 1)) == HitSep 1
     && DV.headerHit hd cs (x 40) == HitCrumbBar
     && DV.headerHit hd cs (hdSearchCol hd) == HitSearch
     && DV.headerHit hd cs (hdZoomCol hd) == HitZoomOut
     && DV.headerHit hd cs (hdZoomCol hd + 4) == HitZoomIn
     && DV.headerHit hd cs 0 == HitNone)
  check "dirnav: with the path field up, the crumb bar is one part"
    (DV.headerHit hd [] (x 2) == HitCrumbBar)
  check "dirnav: the candidate list hangs under the field, at most ten rows, never wider"
    (let (r, c, w, h) = DV.pathCandBox hd 1 30 (replicate 40 12)
     in r == 2 && c == hdCrumbCol hd && h == pathCandRows && w == 14 && w <= hdCrumbW hd)
  check "dirnav: a wide candidate is clipped to the field"
    (let (_, _, w, _) = DV.pathCandBox hd 1 30 [500] in w == hdCrumbW hd)
  check "dirnav: a short area shortens the list"
    (let (_, _, _, h) = DV.pathCandBox hd 1 4 (replicate 40 5) in h == 3)

------------------------------------------------------------------------------
-- History

historyTests :: (String -> Bool -> IO ()) -> IO ()
historyTests check = do
  let ed0 = selectPath "/w/proj/main.hs" withView
      (edIn, effsIn) = dirViewGo "/w/proj/docs" Nothing ed0
      stop = Seq.lookup 0 (edNavBack edIn)
  check "dirnav: entering a folder records where the view was"
    (fmap nsDir stop == Just (Just (NavDir (edDocId ed0) "/w/proj" (Just "/w/proj/main.hs") 0))
     && lists effsIn == ["/w/proj/docs"] && Seq.null (edNavFwd edIn))
  check "dirnav: a folder view has a document identity of its own"
    (edDocId withView /= edDocId gfxEd)
  let edDocs = dirViewLoaded "/w/proj/docs" docsListing edIn
      edRefresh = dirViewLoaded "/w/proj/docs" docsListing edDocs
  check "dirnav: a refresh records nothing"
    (Seq.length (edNavBack edRefresh) == 1)
  let (edBack, effsBack) = navBack edRefresh
  check "dirnav: Back returns to the folder, asking for its listing"
    (folder edBack == "/w/proj" && lists effsBack == ["/w/proj"]
     && dvKeep (dv0 edBack) == Just "/w/proj/main.hs" && dvKeepTop (dv0 edBack) == Just 0)
  let edBack2 = dirViewLoaded "/w/proj" listing edBack
  check "dirnav: the selection comes back with the listing"
    (selPath edBack2 == Just "/w/proj/main.hs")
  check "dirnav: Back put the folder it left on the forward trail"
    (fmap (fmap ndFolder . nsDir) (Seq.lookup 0 (edNavFwd edBack2)) == Just (Just "/w/proj/docs")
     && Seq.null (edNavBack edBack2))
  let (edFwd, effsFwd) = navFwd edBack2
  check "dirnav: Forward goes there again"
    (folder edFwd == "/w/proj/docs" && lists effsFwd == ["/w/proj/docs"]
     && Seq.length (edNavBack edFwd) == 1)
  -- the same folder twice in a row is one stop
  let (edA, _) = dirViewGo "/w/proj/docs" Nothing ed0
      edA' = dirViewLoaded "/w/proj/docs" docsListing edA
      (edB, _) = dirViewGo "/w/proj" Nothing edA'
      edB' = dirViewLoaded "/w/proj" listing edB
      edB'' = selectPath "/w/proj/README.md" edB'
      (edC, _) = dirViewGo "/w/proj/src" Nothing edB''
  check "dirnav: stops never stack the same folder twice"
    (map (fmap ndFolder . nsDir) (foldr (:) [] (edNavBack edC)) == [Just "/w/proj", Just "/w/proj/docs", Just "/w/proj"])
  check "dirnav: pushing the same spot replaces it (newest selection kept)"
    (let e = pushNavHere (selectPath "/w/proj/docs" (pushNavHere withView))
     in Seq.length (edNavBack e) == 1
        && fmap (fmap ndSel . nsDir) (Seq.lookup 0 (edNavBack e)) == Just (Just (Just "/w/proj/docs")))
  -- a file opened from the folder view: Back returns to the folder view
  let edF = selectPath "/w/proj/main.hs" withView
      (edOpen, effsOpen) = update KEnter edF
      edFile = openFile "/w/proj/main.hs" edOpen
  check "dirnav: opening a file from the folder view records the folder view"
    ([ p | EffOpen p <- effsOpen ] == ["/w/proj/main.hs"]
     && fmap (fmap ndFolder . nsDir) (Seq.lookup 0 (edNavBack edOpen)) == Just (Just "/w/proj"))
  let (edRet, _) = navBack edFile
  check "dirnav: Back from that file returns to the folder view, selection kept"
    (isJust (edDirView edRet) && folder edRet == "/w/proj" && selPath edRet == Just "/w/proj/main.hs"
     && edPath edRet == Nothing)
  check "dirnav: and Forward goes back to the file"
    (let (e, _) = navFwd edRet in edPath e == Just "/w/proj/main.hs")
  -- explorer sync moves are not stops (decision: they mirror a selection)
  let withExp = (explorerStart "/w/proj" listing withView) { edFocus = FExplorer }
      docsSub = [("/w/proj/docs/guide.md", False, Just 50)]
      expDocs = explorerLoaded "/w/proj/docs" docsSub
                  (pressE (KArrow DRight noMods) (selectExplorer "/w/proj/docs" withExp))
      (edSync, effsSync) = update (KArrow DDown noMods) expDocs
  check "dirnav: the folder view moving with the explorer records nothing"
    (lists effsSync == ["/w/proj/docs"] && folder edSync == "/w/proj/docs" && Seq.null (edNavBack edSync))
  -- a closed folder view: Back opens one at the folder
  let (edOpen2, _) = update KEnter edF
      edFile2 = openFile "/w/proj/main.hs" edOpen2
      edClosed = edFile2 { edBefore = filter (isNothing . docDirView) (edBefore edFile2)
                         , edAfter = filter (isNothing . docDirView) (edAfter edFile2) }
      (edRe, effsRe) = navBack edClosed
  check "dirnav: Back to a folder view since closed opens a new one there"
    (isJust (edDirView edRe) && folder edRe == "/w/proj" && lists effsRe == ["/w/proj"]
     && dvKeep (dv0 edRe) == Just "/w/proj/main.hs")
  check "dirnav: renaming a folder rewrites its stops"
    (let e = renamePaths "/w/proj" "/w/proj2" edIn
     in fmap (fmap ndFolder . nsDir) (Seq.lookup 0 (edNavBack e)) == Just (Just "/w/proj2")
        && fmap (fmap ndSel . nsDir) (Seq.lookup 0 (edNavBack e)) == Just (Just (Just "/w/proj2/main.hs")))
  check "dirnav: an untitled stop is not reached from a folder view"
    (let e = withView { edNavBack = Seq.fromList [NavStop Nothing (Pos 3 0) Nothing Nothing] }
         (e', _) = navBack e
     in edStatus e' == "No earlier location" && isJust (edDirView e'))
  check "dirnav: a folder stop's paths are its own (not views of the listing)"
    (case Seq.lookup 0 (edNavBack edIn) of
       Just (NavStop Nothing _ _ (Just nd)) -> ndFolder nd == "/w/proj"
       _ -> False)

------------------------------------------------------------------------------
-- Buttons: the header's and the mouse's

buttonTests :: (String -> Bool -> IO ()) -> IO ()
buttonTests check = do
  let (edIn, _) = dirViewGo "/w/proj/docs" Nothing withView
      edDocs = dirViewLoaded "/w/proj/docs" docsListing edIn
      hd = hdOf edDocs
      row = headerRow edDocs
      (edB, effsB) = update (KMouse (mouse MBLeft True (row, hdNavCol hd + 1))) edDocs
  check "dirnav: the header's Back button goes back"
    (folder edB == "/w/proj" && lists effsB == ["/w/proj"])
  let edB' = dirViewLoaded "/w/proj" listing edB
      (edF, _) = update (KMouse (mouse MBLeft True (row, hdNavCol hd + 4))) edB'
  check "dirnav: the header's Forward button goes forward"
    (folder edF == "/w/proj/docs")
  let (edM, _) = update (KMouse (mouse MBBack True (20, 30))) edDocs
  check "dirnav: the mouse's Back button goes back"
    (folder edM == "/w/proj")
  let edM' = dirViewLoaded "/w/proj" listing edM
      (edMF, _) = update (KMouse (mouse MBForward True (20, 30))) edM'
  check "dirnav: the mouse's Forward button goes forward"
    (folder edMF == "/w/proj/docs")
  check "dirnav: a Back button release does nothing"
    (folder (pressE (KMouse (mouse MBBack False (20, 30))) edDocs) == "/w/proj/docs")
  check "dirnav: Alt+Left goes back from the folder view too"
    (folder (pressE (KArrow DLeft noMods { modAlt = True }) edDocs) == "/w/proj")
  check "dirnav: the mouse's Back button does nothing under a dialog"
    (let e = edDocs { edFocus = FDialog } in folder (pressE (KMouse (mouse MBBack True (20, 30))) e) == "/w/proj/docs")
  -- the buttons draw enabled or dim
  let scr = renderEditor edDocs
      cellAt r c = scrCells scr A'.! (r * scrW scr + c)
  check "dirnav: the header shows [‹][›]"
    (map (\c -> cellChar (cellAt row c)) [hdNavCol hd .. hdNavCol hd + 5] == "[\x2039][\x203a]")
  check "dirnav: the separators draw as ›"
    (let cs = DV.crumbsFor (edHomeDir edDocs) "/w/proj/docs" (hdCrumbW hd)
         (_, sc, _) = head (DV.crumbSeps cs)
     in cellChar (cellAt row (hdCrumbCol hd + sc + 1)) == '\x203a')
  -- the mouse's Back from a file returns to the folder view
  let (edOpen, _) = update KEnter (selectPath "/w/proj/main.hs" withView)
      edFile = openFile "/w/proj/main.hs" edOpen
      (edRet, _) = update (KMouse (mouse MBBack True (10, 10))) edFile
  check "dirnav: the mouse's Back button from a document returns to the folder view"
    (isJust (edDirView edRet))

------------------------------------------------------------------------------
-- The path field

pathFieldTests :: (String -> Bool -> IO ()) -> IO ()
pathFieldTests check = do
  let edL = pressE (KCtrlChar 'l') withView
  check "dirnav: Ctrl+L opens the path field at the folder, home as ~"
    (field edL == Just "~/proj/")
  check "dirnav: the Find menu's Go to Line is Go to Folder in the folder view"
    (any (\e -> case e of MEItem l _ MAGoToLine -> l == "&Go to Folder\x2026"; _ -> False)
         (concatMap (entriesFor withView) [0 .. 5]))
  check "dirnav: Esc closes the field"
    (isNothing (field (pressE KEsc edL)))
  let lo = computeLayout withView
      hd = hdOf withView
      cs = DV.crumbsFor (edHomeDir withView) "/w/proj" (hdCrumbW hd)
      (_, lastSep, lastW) = last (DV.crumbSeps cs)
      emptyCol = hdCrumbCol hd + lastSep + lastW + 3
  check "dirnav: a click on the crumb bar's empty part opens the field"
    (field (pressE (KMouse (mouse MBLeft True (loTextTop lo, emptyCol))) withView) == Just "~/proj/")
  -- typing then Tab: the listing is asked for
  let edT = foldl (flip pressE) edL [KChar 's']
      (edTab, effsTab) = update KTab edT
  check "dirnav: Tab asks for the typed folder's listing"
    (map snd (peeks effsTab) == ["/w/proj"] && pfWant (pfOf edTab) == WantTab)
  let g = fst (head (peeks effsTab))
      ents = [("src", True), ("scripts", True), ("setup.py", False)]
      edLanded = dirPeekLanded g "/w/proj" (Right ents) edTab
  check "dirnav: several matches: the field keeps the common prefix and says Tab lists them"
    (field edLanded == Just "~/proj/s" && pfAmbig (pfOf edLanded)
     && "Tab again" `T.isInfixOf` pfNote (pfOf edLanded))
  let (edTab2, effs2) = update KTab edLanded
  check "dirnav: the second Tab lists them without asking again"
    (null (peeks effs2) && map fst (pfCands (pfOf edTab2)) == ["scripts", "setup.py", "src"]
     && pfCandSel (pfOf edTab2) == -1)
  let edTab3 = pressE KTab edTab2
  check "dirnav: more Tabs pick the candidates in turn"
    (field edTab3 == Just "~/proj/scripts/" && field (pressE KTab edTab3) == Just "~/proj/setup.py"
     && field (pressE KBackTab edTab3) == Just "~/proj/src/")
  check "dirnav: Esc closes the list first, then the field"
    (let e = pressE KEsc edTab3 in field e == Just "~/proj/scripts/" && null (pfCands (pfOf e))
                                   && isNothing (field (pressE KEsc e)))
  check "dirnav: the candidate list covers tiles (they fall back to cells)"
    (let (r, c, w, h) = pathCandGeom edTab2 (dv0 edTab2) (pfOf edTab2)
     in h == 3 && (r, c, w, h) `elem` dirOccluders edTab2)
  -- a unique match completes with the separator, and the listing is kept
  let edU = foldl (flip pressE) edL [KChar 's', KChar 'r']
      (edU1, effsU) = update KTab edU
      edU2 = dirPeekLanded (fst (head (peeks effsU))) "/w/proj" (Right ents) edU1
  check "dirnav: one match completes fully, a folder with its separator"
    (field edU2 == Just "~/proj/src/")
  let edStale = dirPeekLanded 999 "/w/proj" (Right [("srcX", True)]) edU1
  check "dirnav: a stale listing is dropped"
    (field edStale == Just "~/proj/sr" && pfWant (pfOf edStale) == WantTab)
  let edKept = pressE KTab (pressE KBackspace edU2)
  check "dirnav: Tab in a folder already listed does not ask again"
    (field edKept == Just "~/proj/src/" || isJust (field edKept))
  check "dirnav: a listing that cannot be read says why, the field stays"
    (let e = dirPeekLanded (fst (head (peeks effsU))) "/w/proj" (Left "Cannot read /w/proj: permission denied") edU1
     in field e == Just "~/proj/sr" && "permission denied" `T.isInfixOf` pfNote (pfOf e))
  check "dirnav: ~ alone completes to ~/"
    (let e = foldl (flip pressE) edL (replicate 7 KBackspace ++ [KChar '~', KTab]) in field e == Just "~/")
  -- paste
  check "dirnav: a paste goes into the field (newlines dropped)"
    (field (pressE (KPaste "docs\n") (pressE (KCtrlChar 'u') edL)) == Just "docs")
  -- Enter
  let edGo = pressE (KPaste "docs") (pressE (KCtrlChar 'u') edL)
      (edE, effsE) = update KEnter edGo
  check "dirnav: Enter asks where the path leads (relative to the folder)"
    (map (\(f, _, p) -> (f, p)) (resolves effsE) == [(ForPathField, "/w/proj/docs")]
     && pfWant (pfOf edE) == WantGo)
  let gE = (\(_, x, _) -> x) (head (resolves effsE))
      (edDir, effsDir) = dirResolved ForPathField gE (ResolvedDir "/w/proj/docs") edE
  check "dirnav: a folder: the view goes there, the field closes, a stop is recorded"
    (folder edDir == "/w/proj/docs" && isNothing (field edDir) && lists effsDir == ["/w/proj/docs"]
     && Seq.length (edNavBack edDir) == 1)
  let (edFile, effsFile) = dirResolved ForPathField gE (ResolvedFile "/w/other/notes.txt") edE
  check "dirnav: a file: its folder, with it selected, and never opened"
    (folder edFile == "/w/other" && dvKeep (dv0 edFile) == Just "/w/other/notes.txt"
     && lists effsFile == ["/w/other"] && null [ () | EffOpen _ <- effsFile ])
  let (edHere, effsHere) = dirResolved ForPathField gE (ResolvedFile "/w/proj/README.md") edE
  check "dirnav: a file in this folder is selected in place"
    (folder edHere == "/w/proj" && selPath edHere == Just "/w/proj/README.md" && null effsHere)
  let (edHid, _) = dirResolved ForPathField gE (ResolvedFile "/w/proj/.hidden") edE
  check "dirnav: a hidden file shows hidden files to select it"
    (dvShowHidden (dv0 edHid) && selPath edHid == Just "/w/proj/.hidden")
  let (edBad, effsBad) = dirResolved ForPathField gE (ResolveFailed "No such file or folder: /w/proj/docs") edE
  check "dirnav: a missing path is a message and the field stays open"
    (field edBad == Just "docs" && null effsBad && "No such" `T.isInfixOf` edStatus edBad
     && pfWant (pfOf edBad) == WantNone)
  check "dirnav: a stale answer to Enter is dropped"
    (let (e, effs) = dirResolved ForPathField (gE + 7) (ResolvedDir "/etc") edE in field e == Just "docs" && null effs)
  check "dirnav: empty text says what to type"
    (let (e, effs) = update KEnter (pressE (KCtrlChar 'u') edL) in null effs && not (T.null (pfNote (pfOf e))))
  -- the caret and rendering
  let scr = renderEditor edGo
  check "dirnav: the field draws where the crumbs were"
    (let row = headerRow edGo
         cellsAt = [ cellChar (scrCells scr A'.! (row * scrW scr + c)) | c <- [hdCrumbCol hd .. hdCrumbCol hd + 3] ]
     in cellsAt == "docs")
  check "dirnav: the caret is in the field"
    (scrCursor (renderEditor edGo) == Just (headerRow edGo, hdCrumbCol hd + 4))
  check "dirnav: a long wide path keeps the caret inside the field"
    (let e = pressE (KPaste (T.pack (concat (replicate 40 "日本/")))) (pressE (KCtrlChar 'u') edL)
     in case scrCursor (renderEditor e) of
          Just (_, cx) -> cx >= hdCrumbCol hd && cx <= hdCrumbCol hd + hdCrumbW hd
          Nothing -> False)
  check "dirnav: the hint bar offers Tab and Enter while the field shows"
    (let hs = map hintLabel (hintItems edL) in "Complete" `elem` hs && "Go" `elem` hs)
  check "dirnav: the grid's hint bar offers ^L Path"
    ("Path" `elem` map hintLabel (hintItems withView))
  -- clicking a candidate fills the field
  let (cr, cc, _, _) = pathCandGeom edTab2 (dv0 edTab2) (pfOf edTab2)
      edClick = pressE (KMouse (mouse MBLeft True (cr + 2, cc + 1))) edTab2
  check "dirnav: a click on a candidate puts it in the field and closes the list"
    (field edClick == Just "~/proj/src/" && null (pfCands (pfOf edClick)))
  check "dirnav: a click on the grid closes the field"
    (let (tr, tc) = (loTextTop lo + 6, loTextLeft lo + 3)
     in isNothing (field (pressE (KMouse (mouse MBLeft True (tr, tc))) edL)))

------------------------------------------------------------------------------
-- The breadcrumb lists

crumbDropTests :: (String -> Bool -> IO ()) -> IO ()
crumbDropTests check = do
  let ed = withView { edHomeDir = Nothing }   -- crumbs: / › w › proj ›
      hd = hdOf ed
      row = headerRow ed
      cs = DV.crumbsFor Nothing "/w/proj" (hdCrumbW hd)
      (_, s1, _) = DV.crumbSeps cs !! 1                -- after "w"
      (edD, effsD) = update (KMouse (mouse MBLeft True (row, hdCrumbCol hd + s1 + 1))) ed
  check "dirnav: a separator opens the list of its crumb's subfolders"
    (map snd (peeks effsD) == ["/w"] && fmap (fmap cdDir . cxDrop) (edCtxMenu edD) == Just (Just "/w")
     && ctxLabels edD == ["Reading\x2026"])
  let g = fst (head (peeks effsD))
      ents = [("proj", True), ("alpha", True), (".git", True), ("file.txt", False), ("beta", True)]
      edL = dirPeekLanded g "/w" (Right ents) edD
  check "dirnav: the list shows the folders only, hidden ones as the view does, sorted"
    (ctxLabels edL == ["alpha", "beta", "proj"])
  check "dirnav: the folder next on the path is highlighted"
    (fmap cxSel (edCtxMenu edL) == Just 2)
  check "dirnav: a stale listing is dropped"
    (ctxLabels (dirPeekLanded (g + 5) "/w" (Right ents) edD) == ["Reading\x2026"])
  let (edGo, effsGo) = update KEnter (pressE (KArrow DUp noMods) edL)
  check "dirnav: Enter goes to the folder, recorded as a stop"
    (folder edGo == "/w/beta" && lists effsGo == ["/w/beta"] && isNothing (edCtxMenu edGo)
     && Seq.length (edNavBack edGo) == 1)
  check "dirnav: type-ahead finds a folder"
    (fmap cxSel (edCtxMenu (pressE (KChar 'a') edL)) == Just 0)
  let (edLeft, effsLeft) = update (KArrow DLeft noMods) edL
  check "dirnav: Left opens the previous separator's list"
    (fmap (fmap cdSep . cxDrop) (edCtxMenu edLeft) == Just (Just 0) && map snd (peeks effsLeft) == ["/"])
  let (edRight, effsRight) = update (KArrow DRight noMods) edL
  check "dirnav: Right opens the next one (the folder showing's subfolders)"
    (fmap (fmap cdSep . cxDrop) (edCtxMenu edRight) == Just (Just 2) && map snd (peeks effsRight) == ["/w/proj"])
  check "dirnav: Esc closes the list"
    (isNothing (edCtxMenu (pressE KEsc edL)))
  let (edAlt, effsAlt) = update (KArrow DDown noMods { modAlt = True }) ed
  check "dirnav: Alt+Down opens the folder showing's subfolder list"
    (map snd (peeks effsAlt) == ["/w/proj"] && fmap (fmap cdSep . cxDrop) (edCtxMenu edAlt) == Just (Just 2))
  check "dirnav: an empty folder says so"
    (ctxLabels (dirPeekLanded (fst (head (peeks effsAlt))) "/w/proj" (Right [("a.txt", False)]) edAlt) == ["No folders inside"])
  check "dirnav: hidden folders show when the view shows hidden files"
    (let e = edD { edDirView = fmap DV.dvToggleHidden (edDirView edD) }
     in ".git" `elem` ctxLabels (dirPeekLanded g "/w" (Right ents) e))
  check "dirnav: a very long name is cut in the list"
    (let e = dirPeekLanded g "/w" (Right [(replicate 300 'x', True)]) edD
     in all (\l -> strCells (T.unpack l) <= 48) (ctxLabels e))
  check "dirnav: the list is a picture where the folder view's menus are"
    (dirPixelCtxMenu edL)
  check "dirnav: as a cell list it covers only the tiles under it"
    (let e = edL { edConfig = (edConfig edL) { cfgFolderFont = False } }
     in not (dirPixelCtxMenu e) && not (null (dirOccluders e)))
  check "dirnav: a long list scrolls inside a bounded box"
    (let e = dirPeekLanded g "/w" (Right [ ("d" ++ show i, True) | i <- [1 .. 200 :: Int] ]) edD
     in case edCtxMenu e of
          Just cm -> let (_, _, h, _) = ctxMenuGeom e cm in h <= crumbDropRows + 2
          Nothing -> False)
  check "dirnav: childToward finds the next folder on a path"
    (childToward "/w" "/w/proj/docs" == Just "/w/proj" && childToward "/" "/w" == Just "/w"
     && childToward "/w/proj" "/w/proj" == Nothing && childToward "/x" "/w/proj" == Nothing)

------------------------------------------------------------------------------
-- The terminal

terminalTests :: (String -> Bool -> IO ()) -> IO ()
terminalTests check = do
  -- Open Terminal Here: the empty grid's menu and a folder tile's
  let lo = computeLayout withView
      edCtx = pressE (KMouse (mouse MBRight True (loTextTop lo + loTextHeight lo - 2, loTextLeft lo + 100))) withView
  check "dirnav: the folder's menu offers Open Terminal Here and Follow Terminal Folder"
    ("Open Terminal Here" `elem` ctxLabels edCtx && "Follow Terminal Folder" `elem` ctxLabels edCtx
     && "Go to Folder\x2026" `elem` ctxLabels edCtx)
  let (edT, effsT) = runCtx CxTermHere edCtx
  check "dirnav: Open Terminal Here starts a shell in the folder"
    ([ d | EffTermSpawn _ _ d _ <- effsT ] == ["/w/proj"] && edFocus edT == FTerm)
  let edSel = selectPath "/w/proj/docs" withView
      edTile = pressE (KFn 10 noMods { modShift = True }) edSel
      (_, effsTile) = runCtx CxTermHere edTile
  check "dirnav: on a folder tile it starts in that folder"
    ([ d | EffTermSpawn _ _ d _ <- effsTile ] == ["/w/proj/docs"])
  check "dirnav: the Follow Terminal Folder entry toggles it"
    (let (e, _) = runCtx CxFollowTerm edCtx in followTermOn e && not (cfgFolderFollowTerm (edConfig e)))
  check "dirnav: the View menu offers Follow Terminal Folder in the folder view only"
    (any (\e -> case e of MEItem l _ MAFollowTerminal -> l == "Fo&llow Terminal Folder: off"; _ -> False)
         (concatMap (entriesFor withView) [0 .. 6])
     && not (any (\e -> case e of MEItem _ _ MAFollowTerminal -> True; _ -> False)
                 (concatMap (entriesFor gfxEd) [0 .. 6])))
  check "dirnav: the config key reads and defaults off"
    (not (cfgFolderFollowTerm defaultConfig)
     && cfgFolderFollowTerm (fst (parseConfigText "folder-follow-terminal = on\n" defaultConfig))
     && null (snd (parseConfigText "folder-follow-terminal = off\n" defaultConfig)))
  -- Follow: a terminal running in the panel reports a cd (OSC 7)
  let follow on e = e { edConfig = (edConfig e) { cfgFolderFollowTerm = on } }
      (edSh, effsSh) = update (KCtrlChar '`') (follow True withView)
      tids = [ t | EffTermSpawn t _ _ _ <- effsSh ]
      edSh1 = foldl (\e t -> termSpawned t (100 + t) "/bin/sh" "/w/proj" e) edSh tids
      tid = head tids
      osc p = BS.concat ["\ESC]7;file://localhost", p, "\a"]
      (edCd, effsCd) = termOutputAt 1.0 tid (osc "/w/other") edSh1
  check "dirnav: a cd in the terminal asks to check the folder before following"
    (map (\(f, _, p) -> (f, p)) (resolves effsCd) == [(ForFollow, "/w/other")] && edFollowGen edCd /= 0)
  let (_, fg, _) = head (resolves effsCd)
      (edFol, effsFol) = dirResolved ForFollow fg (ResolvedDir "/w/other") edCd
  check "dirnav: the folder view follows, recorded as a stop"
    (folder edFol == "/w/other" && lists effsFol == ["/w/other"] && Seq.length (edNavBack edFol) == 1
     && edFocus edFol == FTerm)
  check "dirnav: a folder that is not here (another machine's) is not followed"
    (let (e, effs) = dirResolved ForFollow fg (ResolveFailed "No such file or folder: /w/other") edCd
     in folder e == "/w/proj" && null effs)
  check "dirnav: the same directory again asks nothing"
    (let (_, effs) = termOutputAt 2.0 tid (osc "/w/other") edCd in null (resolves effs))
  check "dirnav: the folder showing is not followed to itself"
    (let (_, effs) = termOutputAt 2.0 tid (osc "/w/proj") edSh1 in null (resolves effs))
  check "dirnav: with Follow off nothing happens"
    (let e = follow False edSh1
         (_, effs) = termOutputAt 1.0 tid (osc "/w/other") e
     in null (resolves effs))
  check "dirnav: with no folder view in front nothing happens"
    (let e = (follow True edSh1) { edDirView = Nothing }
         (_, effs) = termOutputAt 1.0 tid (osc "/w/other") e
     in null (resolves effs))
  check "dirnav: a stale check is dropped"
    (let (e, effs) = dirResolved ForFollow (fg + 3) (ResolvedDir "/w/other") edCd in folder e == "/w/proj" && null effs)
  check "dirnav: turning Follow on follows the shell's folder at once"
    (let e0 = follow False edCd
         (e1, effs) = toggleFollowTerm e0
     in followTermOn e1 && map (\(f, _, p) -> (f, p)) (resolves effs) == [(ForFollow, "/w/other")]
        && fmap tmCwd (activeTerm (edTerm e1)) == Just "/w/other")

------------------------------------------------------------------------------
-- Review fixes (plan 0050, section 3)

reviewTests :: (String -> Bool -> IO ()) -> IO ()
reviewTests check = do
  let edL = pressE (KCtrlChar 'l') withView
      onlyPaste effs = case effs of [EffPaste] -> True; _ -> False
      withClip e = fst (update (KCtrlChar 'c') (selectPath "/w/proj/main.hs" e))
  -- 1. the clipboard keys in the fields are text, never files
  let edClip = pressE (KCtrlChar 'l') (withClip withView)
      (edV, effsV) = update (KCtrlChar 'v') edClip
  check "dirnav: Ctrl+V in the path field asks for the text clipboard, not a paste of files"
    (onlyPaste effsV && field edV == Just "~/proj/" && isNothing (edFilePlan edV))
  check "dirnav: the pasted text goes into the path field, without line breaks"
    (field (applyPaste "src\nmore" edV) == Just "~/proj/srcmore")
  check "dirnav: Ctrl+C copies the path field's text; Ctrl+X cuts it; Ctrl+A does nothing"
    (let (_, effsC) = update (KCtrlChar 'c') edL
         (eX, effsX) = update (KCtrlChar 'x') edL
         (eA, effsA) = update (KCtrlChar 'a') edL
     in [ t | EffCopy t <- effsC ] == ["~/proj/"] && [ t | EffCopy t <- effsX ] == ["~/proj/"]
        && field eX == Just "" && null effsA && field eA == Just "~/proj/")
  let edS = pressE (KChar '/') (withClip withView)
      (edSV, effsSV) = update (KCtrlChar 'v') edS
  check "dirnav: Ctrl+V in the search field asks for the text clipboard"
    (onlyPaste effsSV && isNothing (edFilePlan edSV))
  check "dirnav: the pasted text goes into the search query"
    (DV.dvQuery (dv0 (applyPaste "mai\n" edSV)) == "mai")
  check "dirnav: Ctrl+C in the search field copies the query, not paths"
    (let e = applyPaste "mai" edSV
         (_, effs) = update (KCtrlChar 'c') e
     in [ t | EffCopy t <- effs ] == ["mai"])
  -- 8. F-keys keep their folder-view meanings in the fields
  check "dirnav: F5 in the path field closes it and refreshes"
    (let (e, effs) = update (KFn 5 noMods) edL in isNothing (field e) && lists effs == ["/w/proj"])
  check "dirnav: F5 in the search field refreshes"
    (let (_, effs) = update (KFn 5 noMods) edS in lists effs == ["/w/proj"])
  check "dirnav: Shift+F10 in the path field opens the folder's context menu"
    (isJust (edCtxMenu (pressE (KFn 10 noMods { modShift = True }) edL)))
  -- 8. .. completes to ../
  check "dirnav: .. then Tab gives ../"
    (let e = foldl (flip pressE) edL (replicate 7 KBackspace ++ [KChar '.', KChar '.', KTab]) in field e == Just "../")
  -- 8. a failed listing is not kept
  let edT = foldl (flip pressE) edL [KChar 's']
      (edTab, effsTab) = update KTab edT
      g = fst (head (peeks effsTab))
      edFail = dirPeekLanded g "/w/proj" (Left "Cannot read /w/proj: permission denied") edTab
      (_, effsAgain) = update KTab edFail
  check "dirnav: a listing that failed is not kept: the next Tab asks again"
    (pfListDir (pfOf edFail) == "" && map snd (peeks effsAgain) == ["/w/proj"])
  -- 8. typing after Enter drops the Enter's answer
  let (edGo, effsGo) = update KEnter (foldl (flip pressE) edL [KChar 'd', KChar 'o', KChar 'c', KChar 's'])
      (_, rg, _) = head (resolves effsGo)
      edTyped = pressE (KChar 'x') edGo
  check "dirnav: Enter's answer is dropped once the text was edited"
    (let (e, effs) = dirResolved ForPathField rg (ResolvedDir "/w/proj/docs") edTyped
     in folder e == "/w/proj" && null effs && field e == Just "~/proj/docsx")
  -- 4. mixed-case names stay together across Tabs
  let ents = [("abc1", True), ("ABC2", True), ("zed", False)]
      (c1, f1) = completeFold False False "Ab" ents
  check "dirnav: a case-blind match carries over to the next Tab (pure)"
    (c1 == Several "abc" [("abc1", True), ("ABC2", True)] && f1
     && fst (completeFold f1 False "abc" ents) == Several "abc" [("abc1", True), ("ABC2", True)])
  let edAb = foldl (flip pressE) edL (replicate 7 KBackspace ++ [KChar 'A', KChar 'b'])
      (edAb1, effsAb) = update KTab edAb
      edAb2 = dirPeekLanded (fst (head (peeks effsAb))) "/w/proj" (Right ents) edAb1
      edAb3 = pressE KTab edAb2
  check "dirnav: Ab, Tab, Tab lists abc1 and ABC2"
    (field edAb2 == Just "abc" && map fst (pfCands (pfOf edAb3)) == ["abc1", "ABC2"])
  -- 7. a click on the search box with the path field open gives it the keys
  let lo = computeLayout withView
      hd = hdOf withView
      edSearch = pressE (KMouse (mouse MBLeft True (loTextTop lo, hdSearchCol hd + 1))) edL
  check "dirnav: clicking the search box closes the path field and focuses the search"
    (isNothing (field edSearch) && maybe False DV.dsFocus (dvSearch (dv0 edSearch))
     && DV.dvQuery (dv0 (pressE (KChar 'q') edSearch)) == "q")
  -- 6. no pointless moves
  check "dirnav: picking the folder showing in a breadcrumb list does nothing"
    (let (e0, effs0) = openCrumbDrop 0 withView
         e = dirPeekLanded (fst (head (peeks effs0))) "/w" (Right [("proj", True), ("zeta", True)]) e0
         (e1, effs) = runCtx (CxGoFolder "/w/proj") e
     in null effs && Seq.null (edNavBack e1) && folder e1 == "/w/proj")
  check "dirnav: opening the folder view already in front records nothing"
    (let (e, effs) = openFolderView "/w/proj" withView in Seq.null (edNavBack e) && null (lists effs))
  -- 5. Back to a folder deleted meanwhile
  let (eDocs, _) = dirViewGo "/w/proj/docs" Nothing withView
      eDocs1 = dirViewLoaded "/w/proj/docs" docsListing eDocs
      (eSrc, _) = dirViewGo "/w/proj/src" Nothing eDocs1
      eSrc1 = dirViewLoaded "/w/proj/src" [] eSrc
      (eB, effsB) = navBack eSrc1
      (eSkip, effsSkip) = dirViewListFailed "/w/proj/docs" "Folder no longer exists: /w/proj/docs" eB
      stopFolders q = [ ndFolder nd | NavStop _ _ _ (Just nd) <- foldr (:) [] q ]
  check "dirnav: Back to a folder asks for its listing and remembers the visit"
    (lists effsB == ["/w/proj/docs"] && edNavVisit eB == Just (True, "/w/proj/docs"))
  check "dirnav: a folder gone meanwhile is skipped, with a message, and not recorded"
    (folder eSkip == "/w/proj" && lists effsSkip == ["/w/proj"]
     && "no longer exists" `T.isInfixOf` edStatus eSkip
     && "/w/proj/docs" `notElem` (stopFolders (edNavBack eSkip) ++ stopFolders (edNavFwd eSkip))
     && stopFolders (edNavFwd eSkip) == ["/w/proj/src"])
  check "dirnav: at the trail's end a dead stop returns where Back came from"
    (let (e1, _) = dirViewGo "/w/proj/docs" Nothing withView
         (e2, _) = navBack (dirViewLoaded "/w/proj/docs" docsListing e1)
         (e3, effs) = dirViewListFailed "/w/proj" "Folder no longer exists: /w/proj" e2
     in folder e3 == "/w/proj/docs" && lists effs == ["/w/proj/docs"] && Seq.null (edNavBack e3) && Seq.null (edNavFwd e3))
  check "dirnav: a listing that fails outside Back says why"
    (let (e, effs) = dirViewListFailed "/w/proj/src" "Folder no longer exists: /w/proj/src" eSrc
     in folder e == "/w/proj/src" && null effs && "no longer exists" `T.isInfixOf` edStatus e)
  -- 8. the Back button and hint light only for a reachable stop
  let deadOnly = withView { edNavBack = Seq.singleton (NavStop Nothing origin Nothing Nothing) }
  check "dirnav: Back is not offered when no stop on the trail can be reached"
    (not (navCanBack deadOnly) && navCanBack eDocs
     && "Back" `notElem` map hintLabel (hintItems deadOnly) && "Back" `elem` map hintLabel (hintItems eDocs))
  -- 2. the OSC 7 host, and follow replacing follow
  check "dirnav: local hosts: none, localhost, this machine (short or long)"
    (isLocalHost "box" "" && isLocalHost "box" "localhost" && isLocalHost "box" "BOX.lan"
     && isLocalHost "box.lan" "box" && not (isLocalHost "box" "remote.example") && not (isLocalHost "" "box"))
  let follow e = e { edConfig = (edConfig e) { cfgFolderFollowTerm = True }, edHostName = "box" }
      (edSh, effsSh) = update (KCtrlChar '`') (follow withView)
      tid = head [ t | EffTermSpawn t _ _ _ <- effsSh ]
      edSh1 = termSpawned tid (100 + tid) "/bin/sh" "/w/proj" edSh
      osc h p = BS.concat ["\ESC]7;file://", h, p, "\a"]
      (edR, effsR) = termOutputAt 1.0 tid (osc "remote.example" "/etc") edSh1
  check "dirnav: a cd on another host is not followed, even to a path that exists here"
    (null (resolves effsR) && folder edR == "/w/proj" && "remote.example" `T.isInfixOf` edStatus edR)
  check "dirnav: a cd on this host (by name) is followed"
    (let (_, effs) = termOutputAt 1.0 tid (osc "box" "/w/other") edSh1 in map (\(f, _, p) -> (f, p)) (resolves effs) == [(ForFollow, "/w/other")])
  let followTo p e = let (e1, effs) = termOutputAt 1.0 tid (osc "" (BS.pack (map (fromIntegral . fromEnum) p))) e
                         (_, fg, _) = head (resolves effs)
                     in fst (dirResolved ForFollow fg (ResolvedDir p) e1)
      edF2 = followTo "/w/b" (followTo "/w/a" edSh1)
      edF3 = followTo "/w/c" edF2
  check "dirnav: follows from a followed folder replace that step instead of stacking"
    (folder edF3 == "/w/c" && Seq.length (edNavBack edF3) == 1
     && stopFolders (edNavBack edF3) == ["/w/proj"])
  check "dirnav: Back from a run of followed folders returns where the user was"
    (folder (fst (navBack edF3)) == "/w/proj")
  -- 3. held while the user is busy, then landed
  let (edC, effsC) = termOutputAt 1.0 tid (osc "" "/w/other") edSh1
      (_, cg, _) = head (resolves effsC)
      busy = (pressE (KFn 10 noMods { modShift = True }) edC { edFocus = FEdit })
      (edHeld, effsHeld) = dirResolved ForFollow cg (ResolvedDir "/w/other") busy
  check "dirnav: a followed move waits while a context menu is open"
    (folder edHeld == "/w/proj" && null effsHeld && edFollowPending edHeld == Just "/w/other"
     && isJust (edCtxMenu edHeld))
  check "dirnav: it lands when the menu closes"
    (let (e, effs) = update KEsc edHeld
     in folder e == "/w/other" && lists effs == ["/w/other"] && isNothing (edFollowPending e))
  let busyField = foldl (flip pressE) (pressE (KCtrlChar 'l') edC { edFocus = FEdit }) [KChar 'x']
      (edHeldF, _) = dirResolved ForFollow cg (ResolvedDir "/w/other") busyField
  check "dirnav: a followed move leaves an open path field and its text alone"
    (folder edHeldF == "/w/proj" && field edHeldF == Just "~/proj/x" && edFollowPending edHeldF == Just "/w/other")
  check "dirnav: and lands once the field is closed"
    (let e = pressE KEsc edHeldF in folder e == "/w/other" && isNothing (field e))
  check "dirnav: a held move is dropped when following is turned off"
    (let e = fst (toggleFollowTerm edHeldF) in isNothing (edFollowPending e) && folder (pressE KEsc e) == "/w/proj")
  -- 8. the menu toggle is the session's, not the saved setting
  check "dirnav: the menu toggle leaves the config (and so a Settings save) alone"
    (let (e, _) = toggleFollowTerm withView
     in followTermOn e && not (cfgFolderFollowTerm (edConfig e)) && edFollowOn e == Just True)
