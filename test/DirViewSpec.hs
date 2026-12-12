{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the graphical folder view (plan 0047): the pure model and its
-- geometry ("Cmedit.DirView"), the document lifecycle and keys through the
-- hub, the read-only guards, the context menu and file-op routing, the
-- search over the Ctrl+P walk, the startup fence, the renderer's cells and
-- the thumbnail padding.
--
-- Spec.hs calls 'dirViewSpec' with its own @check@.
module DirViewSpec (dirViewSpec) where

import qualified Data.Array as A
import qualified Data.ByteString as BS
import qualified Data.ByteString.Builder as B
import qualified Data.ByteString.Lazy as BL
import Data.IORef (readIORef)
import qualified Data.IntMap.Strict as IM
import Data.List (isInfixOf)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust, isNothing)
import qualified Data.Sequence as Seq
import qualified Data.Set as S
import qualified Data.Text as T

import Control.Exception (SomeException, finally, try)
import System.Directory (createDirectoryIfMissing, createDirectoryLink, createFileLink, doesDirectoryExist, doesFileExist, getHomeDirectory, pathIsSymbolicLink, removePathForcibly)
import System.FilePath ((</>))

import Cmedit.App (DeleteOutcome(..), deleteOnePath, formatDeleteReport, dirListGenCurrent, shouldRevealAfterList)
import Cmedit.Browser (FileNode(..), selectedNode)
import qualified Cmedit.Browser as Br
import Cmedit.Caps (TermCaps(..), defaultCaps)
import Cmedit.Dialog (Dialog(..), DialogKind(..))
import Cmedit.ConfigFile (defaultConfig, Config(..), ThemeName(..))
import Cmedit.DirOverlay (DirDrv(..), newDirDrv, dirOverlay, padCentre, ctxMenuSpec, termRGB)
import Cmedit.FineFont (LabelLine(..), LabelSpec(..), MenuRow(..), MenuSpec(..), fineCacheSize, fitsPixelCap, labelWidth, labelWidthW, maxFineCacheGlyphs, menuBackdropKey, renderLabel, renderLabelCached, renderMenu, renderMenuBackdrop, renderMenuOver)
import Cmedit.DirView (Grid(..), Crumb(..), Header(..))
import qualified Cmedit.DirView as DV
import Cmedit.InlineEdit (InlineEdit(..), InlineCommit(..), ieText)
import qualified Cmedit.InlineEdit as IE
import Cmedit.Editor
import Cmedit.EditorState (CtxMenu(..), CtxEntry(..), CtxAction(..), Layout(..), computeLayout)
import Cmedit.EditorTerm (openTermCtxMenu)
import Cmedit.Gfx (KittyPayload(..))
import Cmedit.Icons (IconKind(..))
import Cmedit.Menu (MenuEntry(..), MenuAction(..))
import Cmedit.Render (Screen(..), renderEditor, rectChanged, splitLabel, dirPixelLabel)
import Cmedit.Types

dirViewSpec :: (String -> Bool -> IO ()) -> IO ()
dirViewSpec check = do
  modelTests check
  geometryTests check
  crumbTests check
  lifecycleTests check
  keyTests check
  guardTests check
  searchTests check
  ctxTests check
  fenceTests check
  renderTests check
  padTests check
  gfxCtxMenuTests check
  occlusionTests check
  syncTests check
  multiSelectTests check
  deleteSnapshotTests check
  marksInvariantTests check
  listingOrderAndRevealTests check
  multiOpenTests check
  pathHelperTests check
  symlinkDeleteFsTests check

-- A small folder: two directories, four files, one hidden.
listing :: [(FilePath, Bool, Maybe Integer)]
listing =
  [ ("/w/proj/src", True, Nothing)
  , ("/w/proj/README.md", False, Just 120)
  , ("/w/proj/docs", True, Nothing)
  , ("/w/proj/main.hs", False, Just 4000)
  , ("/w/proj/.hidden", False, Just 1)
  , ("/w/proj/photo.JPG", False, Just 900000)
  ]

loaded :: DV.DirView
loaded = DV.dirLoaded "/w/proj" listing (DV.newDirView "/w/proj" False)

names :: DV.DirView -> [String]
names dv = [ T.unpack (deName e) | e <- foldr (:) [] (DV.dvShown dv) ]

-- An editor on a pixel terminal with a known cell size.
gfxEd :: Editor
gfxEd = setCellPx (10, 20) (setGfxCaps True False False (newEditor (40, 120) defaultConfig))

-- The same with the folder view open and listed.
withView :: Editor
withView =
  let (ed1, _) = openFolderView "/w/proj" gfxEd
  in dirViewLoaded "/w/proj" listing ed1

press :: Key -> Editor -> (Editor, [Effect])
press = update

pressE :: Key -> Editor -> Editor
pressE k = fst . update k

selName :: Editor -> Maybe String
selName ed = edDirView ed >>= DV.dvSelected >>= Just . T.unpack . deName

modelTests :: (String -> Bool -> IO ()) -> IO ()
modelTests check = do
  check "dirview: parent tile first, folders before files, names case-folded"
    (names loaded == ["..", "docs", "src", "main.hs", "photo.JPG", "README.md"])
  check "dirview: hidden files are listed but not shown until asked for"
    (Seq.length (dvEntries loaded) == 7 && notElem ".hidden" (names loaded)
     && elem ".hidden" (names (DV.dvToggleHidden loaded)))
  check "dirview: kinds come from the icon classifier"
    (map deKind (foldr (:) [] (DV.dvShown loaded))
       == [IkFolderUp, IkFolder, IkFolder, IkHaskell, IkImage, IkMarkdown])
  check "dirview: no parent tile at the filesystem root"
    (names (DV.dirLoaded "/" [("/etc", True, Nothing)] (DV.newDirView "/" False)) == ["etc"])
  check "dirview: a listing for another folder is dropped"
    (not (dvLoaded (DV.dirLoaded "/elsewhere" listing (DV.newDirView "/w/proj" False))))
  let sel = DV.dvSetSel 3 loaded
      relisted = DV.dirLoaded "/w/proj" (("/w/proj/aaa", False, Just 1) : listing) sel
  check "dirview: a refresh keeps the selection on the same file"
    (fmap deName (DV.dvSelected relisted) == Just "main.hs")
  let back = DV.dirLoaded "/w/proj" listing (DV.dvGo "/w/proj" (Just "/w/proj/src") loaded)
  check "dirview: coming up from a folder selects it"
    (fmap deName (DV.dvSelected back) == Just "src")
  check "dirview: type-ahead jumps to the next name with that letter (wrapping)"
    (fmap deName (DV.dvSelected (DV.dvTypeAhead 'r' loaded)) == Just "README.md"
     && fmap deName (DV.dvSelected (DV.dvTypeAhead 'D' (DV.dvSetSel 1 loaded))) == Just "docs")
  check "dirview: zoom is clamped to the steps"
    (dvZoom (iterate (DV.dvZoomBy 1) loaded !! 20) == length DV.zoomSizes - 1
     && dvZoom (iterate (DV.dvZoomBy (-1)) loaded !! 20) == 0)
  check "dirview: a huge folder is capped and says so"
    (let big = [ ("/b/f" ++ show i, False, Just 1) | i <- [1 .. DV.maxDirEntries + 5 :: Int] ]
         dv = DV.dirLoaded "/b" big (DV.newDirView "/b" False)
     in dvTruncated dv && Seq.length (dvEntries dv) == DV.maxDirEntries + 1)

geometryTests :: (String -> Bool -> IO ()) -> IO ()
geometryTests check = do
  let g = DV.gridFor loaded (1, 0, 100, 30) (Just (10, 20))
  check "grid: tiles share the width evenly and fit whole rows"
    (grCols g * grTileW g <= 100 && grCols g >= 2 && grTop g == 1 + DV.headerRows
     && grTop g + grRows g * grTileH g <= 31)
  check "grid: the picture box covers the icon size at the cell size"
    (grIconW g * 10 >= DV.iconPxFor loaded && grIconH g * 20 >= DV.iconPxFor loaded)
  check "grid: hit-testing finds the tile whose box holds the cell"
    (and [ DV.tileAt g 0 100 (r + 1, c + 1) == Just i
         | i <- [0 .. grCols g * grRows g - 1], Just (r, c, _, _) <- [DV.tileRect g 0 i] ])
  check "grid: no tile past the last entry or above the grid"
    (DV.tileAt g 0 1 (grTop g, grLeft g + grTileW g + 1) == Nothing
     && DV.tileAt g 0 100 (grTop g - 1, 3) == Nothing)
  check "grid: scrolling into view keeps the selection on screen"
    (let dv = DV.dvScrollInto g (DV.dvSetSel 99 (bigView 100))
     in dvTop dv * grCols g <= 99 && 99 < (dvTop dv + grRows g) * grCols g)
  check "grid: an unknown cell size still lays out"
    (grCols (DV.gridFor loaded (0, 0, 80, 24) Nothing) >= 1)
  let hd = DV.headerGeom 5 100
  check "header: crumbs, then the search field, then the zoom buttons"
    (hdCrumbCol hd < hdSearchCol hd && hdSearchCol hd + hdSearchW hd < hdZoomCol hd
     && hdZoomCol hd + hdZoomW hd == 105)
  check "header: a narrow window drops the zoom buttons and the field"
    (hdZoomW (DV.headerGeom 0 32) == 0 && hdSearchW (DV.headerGeom 0 20) == 0)
  where
    bigView n = DV.dirLoaded "/b" [ ("/b/f" ++ show i, False, Just 1) | i <- [1 .. n :: Int] ]
                  (DV.newDirView "/b" False)

crumbTests :: (String -> Bool -> IO ()) -> IO ()
crumbTests check = do
  let cs = DV.crumbsFor (Just "/home/ben") "/home/ben/work/cmedit" 80
  check "crumbs: home is ~ and each crumb goes to its folder"
    (map crLabel cs == ["~", "work", "cmedit"]
     && map crPath cs == ["/home/ben", "/home/ben/work", "/home/ben/work/cmedit"])
  check "crumbs: from the root outside home"
    (map crLabel (DV.crumbsFor (Just "/home/ben") "/usr/share" 80) == ["/", "usr", "share"])
  let deep = "/a/bbbbbbbbbb/cccccccccc/dddddddddd/eeeeeeeeee/ffff"
      cut = DV.crumbsFor Nothing deep 30
  check "crumbs: a long path collapses its middle and keeps where you are"
    (last (map crLabel cut) == "ffff" && "\x2026" `elem` map crLabel cut
     && sum (map crW cut) + 3 * (length cut - 1) <= 30)
  check "crumbs: the ellipsis goes to the deepest folder it hides"
    (case [ crPath c | c <- cut, crLabel c == "\x2026" ] of
       (p : _) -> p `isInfixOf` deep && length p > 2
       [] -> False)
  check "crumbs: hit-testing by column"
    (fmap crLabel (DV.crumbAt cs 0) == Just "~" && fmap crLabel (DV.crumbAt cs 4) == Just "work"
     && DV.crumbAt cs 2 == Nothing)

lifecycleTests :: (String -> Bool -> IO ()) -> IO ()
lifecycleTests check = do
  let (ed1, effs) = openFolderView "/w/proj" gfxEd
  check "open: the folder view replaces a pristine buffer and asks for the listing"
    (isJust (edDirView ed1) && fileCount ed1 == 1 && isNothing (edPath ed1)
     && any (\case EffDirViewList "/w/proj" False -> True; _ -> False) effs)
  check "open: the document is named after the folder"
    (activeDocName withView == "proj/")
  let (ed2, _) = openFolderView "/w/proj" (pushOther withView)
  check "open: opening the same folder again switches to its view"
    (fileCount ed2 == 2 && isJust (edDirView ed2))
  let (ed3, effs3) = press KEnter (pressE (KArrow DRight noMods) withView)
  check "enter: a folder tile moves the view there and asks for its listing"
    (fmap dvPath (edDirView ed3) == Just "/w/proj/docs"
     && any (\case EffDirViewList "/w/proj/docs" _ -> True; _ -> False) effs3)
  check "enter: the explorer follows only when it is open"
    (any (\case EffDirViewList _ False -> True; _ -> False) effs3)
  let onFile = iterate (pressE (KArrow DRight noMods)) withView !! 3
      (_, effs4) = press KEnter onFile
  check "enter: a file tile opens the file"
    (selName onFile == Just "main.hs"
     && any (\case EffOpen "/w/proj/main.hs" -> True; _ -> False) effs4)
  let (ed5, effs5) = press KBackspace withView
  check "backspace: up to the parent, selecting the folder we left"
    (fmap dvPath (edDirView ed5) == Just "/w"
     && fmap dvKeep (edDirView ed5) == Just (Just "/w/proj")
     && any (\case EffDirViewList "/w" _ -> True; _ -> False) effs5)
  let switched = switchToFile 0 (pushOther withView)
  check "zipper: the view survives being switched away from and back"
    (fmap dvPath (edDirView switched) == Just "/w/proj" && selName switched == Just "..")
  check "zipper: a listing reaches a folder view that is not active"
    (let ed = dirViewLoaded "/w/proj" (take 1 listing) (pushOther withView)
         back = switchToFile 0 ed
     in names' back == ["..", "src"])
  check "paths: the poll watches every open folder view"
    (dirViewPaths (pushOther withView) == ["/w/proj"])
  where
    names' ed = maybe [] names (edDirView ed)

-- Another (text) document opened after the folder view.
pushOther :: Editor -> Editor
pushOther ed = fst (update (KCtrlChar 'n') ed)

keyTests :: (String -> Bool -> IO ()) -> IO ()
keyTests check = do
  let g = dirGrid withView (maybe (error "view") id (edDirView withView))
      down = pressE (KArrow DDown noMods) withView
  check "keys: arrows move by one tile, Up/Down by a row"
    (selName (pressE (KArrow DRight noMods) withView) == Just "docs"
     && maybe 0 dvSel (edDirView down) == min 5 (grCols g))
  check "keys: End and Home"
    (selName (pressE (KEnd noMods) withView) == Just "README.md"
     && selName (pressE (KHome noMods) (pressE (KEnd noMods) withView)) == Just "..")
  check "keys: '.' shows the hidden files"
    (maybe False dvShowHidden (edDirView (pressE (KChar '.') withView)))
  check "keys: + and - zoom"
    (fmap dvZoom (edDirView (pressE (KChar '+') withView)) == Just 3
     && fmap dvZoom (edDirView (pressE (KChar '-') withView)) == Just 1)
  check "keys: letters jump by name (type-ahead)"
    (selName (pressE (KChar 'm') withView) == Just "main.hs")
  check "keys: typing never reaches the hidden buffer"
    (not (edModified (foldr pressE withView (map KChar "hello" ++ [KTab, KEnter, KDelete noMods]))))
  let (ed1, effs1) = press (KMouse (click MBLeft (tileCell 1))) withView
  check "mouse: a single click on a folder tile only selects it"
    (fmap dvPath (edDirView ed1) == fmap dvPath (edDirView withView)
     && fmap dvSel (edDirView ed1) == Just 1 && null effs1)
  let (ed, effs) = press (KMouse ((click MBLeft (tileCell 1)) { meClicks = 2 })) ed1
  check "mouse: a double click on the selected folder tile opens it"
    (fmap dvPath (edDirView ed) == Just "/w/proj/docs" && not (null effs))
  let wheel = pressE (KMouse (MouseEvent MBWheelDown 10 10 True False noMods 1 Nothing)) withView
  check "mouse: the wheel scrolls (nothing to scroll in a small folder)"
    (fmap dvTop (edDirView wheel) == Just 0)
  let lo = computeLayout withView
      crumbClick = pressE (KMouse (click MBLeft (loTextTop lo, hdCrumbCol (DV.headerGeom (loTextLeft lo) (loTextWidth lo))))) withView
  check "mouse: a breadcrumb moves the view up, selecting the folder we came from"
    (fmap dvPath (edDirView crumbClick) == Just "/"
     && fmap dvKeep (edDirView crumbClick) == Just (Just "/w"))
  check "cursor: no caret in the grid"
    (scrCursor (renderEditor withView) == Nothing)
  where
    tileCell i =
      let dv = maybe (error "view") id (edDirView withView)
          g = dirGrid withView dv
      in case DV.tileRect g 0 i of
           Just (r, c, _, _) -> (r + 1, c + 2)
           Nothing -> (0, 0)

click :: MouseButton -> (Int, Int) -> MouseEvent
click b (r, c) = MouseEvent b c r True False noMods 1 Nothing

-- | A whole click: the press and its release at the same cell (what a tile
-- does with the marks may wait for the release: plan 0050's drags).
clickFull :: MouseEvent -> Editor -> Editor
clickFull me = pressE (KMouse me { mePressed = False }) . pressE (KMouse me)

guardTests :: (String -> Bool -> IO ()) -> IO ()
guardTests check = do
  let refused a = let (ed, effs) = runAction a withView
                  in null [ () | EffSaveTo {} <- effs ] && null [ () | EffSaveAs {} <- effs ] && isJust (edDirView ed)
  check "guards: save, undo, paste, line ops are refused (shortcuts too)"
    (all refused [MASave, MASaveAs, MAUndo, MAPaste, MASelectAll, MADuplicateLine]
     && not (edModified (pressE (KCtrlChar 'v') withView)))
  check "guards: the menus leave out what the view refuses"
    (let acts = [ a | mi <- [0 .. 6], MEItem _ _ a <- entriesFor withView mi ]
     in all (`notElem` acts) [MASave, MAUndo, MAReplace, MAGoToDef]
        -- (Go to Line is the folder view's Go to Folder: plan 0050, section 3)
        && MAGoToLine `elem` acts)
  check "guards: View > Folder View only where pixels can be drawn"
    (let acts ed = [ a | mi <- [0 .. 6], MEItem _ _ a <- entriesFor ed mi ]
     in MAFolderView `elem` acts gfxEd && MAFolderView `notElem` acts (newEditor (40, 120) defaultConfig))
  let (_, effs) = runAction MACopy withView
  check "guards: Copy copies the selected tile's path"
    (any (\case EffCopy "/w/proj" -> True; _ -> False) effs)

searchTests :: (String -> Bool -> IO ()) -> IO ()
searchTests check = do
  let (ed1, effs1) = press (KChar '/') withView
      gen = edQuickGen ed1
  check "search: '/' opens the field and starts the walk at the folder"
    (any (\case EffQuickOpen g "/w/proj" -> g == gen; _ -> False) effs1
     && maybe False (isJust . dvSearch) (edDirView ed1))
  let ed2 = quickFilesFound gen ["src/Main.hs", "docs/manual.md", "src/Util.hs"] (quickOpenSeed gen "/w/proj" ed1)
      ed3 = foldl (flip pressE) ed2 (map KChar "util")
  check "search: typing ranks the walked files with the Ctrl+P matcher"
    (maybe [] names (edDirView ed3) == ["Util.hs"])
  let (_, effs4) = press KEnter ed3
  check "search: Enter opens the best hit"
    (any (\case EffOpen "/w/proj/src/Util.hs" -> True; _ -> False) effs4)
  let ed5 = quickFilesFound gen ["lib/UtilX.hs"] ed3
  check "search: files streaming in join the hits"
    (length (maybe [] names (edDirView ed5)) == 2)
  check "search: a stale walk's files are ignored"
    (maybe [] names (edDirView (quickFilesFound (gen - 1) ["zzz/util.c"] ed3)) == ["Util.hs"])
  let ed6 = pressE KEsc ed3
  check "search: Esc closes it and the folder shows again"
    (maybe False (isNothing . dvSearch) (edDirView ed6) && maybe [] names (edDirView ed6) == names loaded)
  check "search: Ctrl+F opens the same field"
    (maybe False (isJust . dvSearch) (edDirView (pressE (KCtrlChar 'f') withView)))

ctxTests :: (String -> Bool -> IO ()) -> IO ()
ctxTests check = do
  let onFile = iterate (pressE (KArrow DRight noMods)) withView !! 3
      g = dirGrid onFile (maybe (error "v") id (edDirView onFile))
      (r, c, _, _) = maybe (0, 0, 0, 0) id (DV.tileRect g 0 3)
      ed1 = pressE (KMouse (click MBRight (r + 1, c + 2))) onFile
      labels = maybe [] (\cm -> [ l | CtxItem l _ _ <- cxEntries cm ]) (edCtxMenu ed1)
  check "ctx: a right-click on a tile offers the explorer's file entries"
    (all (`elem` labels) ["Open", "Rename\x2026", "Duplicate", "Delete\x2026", "Copy Path"])
  let (ed2, _) = runCtxActionFor CxRename ed1
  check "ctx: Rename edits the tile's name in place, the stem selected"
    (maybe False (\ie -> ieText ie == "main.hs" && IE.ieSelectedText (ieField ie) == "main") (edInline ed2)
      && isNothing (edDialog ed2))
  let (ed3, _) = runCtxActionFor CxDelete ed1
      (_, effs3) = update KEnter (pressE (KArrow DLeft noMods) ed3)
  check "ctx: Delete confirms and deletes the tile's file (not the explorer's)"
    (any (\case EffDeletePath "/w/proj/main.hs" -> True; _ -> False) effs3)
  let lo = computeLayout withView
      empty = pressE (KMouse (click MBRight (loTextTop lo + loTextHeight lo - 1, loTextLeft lo + 3))) withView
      labelsE = maybe [] (\cm -> [ l | CtxItem l _ _ <- cxEntries cm ]) (edCtxMenu empty)
  check "ctx: a right-click on the empty grid offers the folder's own menu"
    ("Refresh" `elem` labelsE && "Show Hidden Files" `elem` labelsE)
  let (ed4, _) = runCtxActionFor CxNewFile empty
      (_, effs4) = update KEnter (foldl (flip pressE) ed4 (map KChar "new"))
  check "ctx: New File in the folder's menu names it in place and creates it on Enter"
    (any (\case EffInlineCommit (ICCreate "/w/proj/new.txt" False) -> True; _ -> False) effs4)
  where
    -- Run a context-menu row by selecting it with the keys.
    runCtxActionFor act ed = case edCtxMenu ed of
      Just cm -> case [ i | (i, CtxItem _ _ a) <- zip [0 :: Int ..] (cxEntries cm), a == act ] of
        (i : _) -> update KEnter ed { edCtxMenu = Just cm { cxSel = i } }
        [] -> (ed, [])
      Nothing -> (ed, [])

fenceTests :: (String -> Bool -> IO ()) -> IO ()
fenceTests check = do
  let pending = (newEditor (40, 120) defaultConfig) { edDirPending = Just "/w/proj" }
      (edA, effsA) = dirPendingResolved (setGfxCaps True False False pending)
      (edB, effsB) = dirPendingResolved pending
  check "fence: a pixel terminal gets the folder view of the startup folder"
    (isJust (edDirView edA) && isNothing (edDirPending edA) && not (null effsA))
  check "fence: a terminal without pixels just drops the request"
    (isNothing (edDirView edB) && isNothing (edDirPending edB) && null effsB)
  -- --gui resolves the request at startup with the window's capabilities
  -- (App.runGui: setGfxCaps True, edGuiWindow), so `cmedit --gui DIR`
  -- starts on the (cell) folder view
  let (edG, effsG) = dirPendingResolved ((setGfxCaps True False False pending) { edGuiWindow = True })
  check "fence: --gui DIR opens the folder view (drawn in cells there)"
    (isJust (edDirView edG) && not (null effsG) && not (dirOverlayActive edG))
  let off = (setGfxCaps True False False pending) { edConfig = defaultConfig { cfgFolderView = False } }
  check "fence: folder-view = off keeps it closed"
    (isNothing (edDirView (fst (dirPendingResolved off))))
  -- (a typed character: the buffer is no longer pristine, as a file would not be)
  let withFile = pressE (KChar 'x') (setGfxCaps True False False pending)
      (edC, _) = dirPendingResolved withFile
  check "fence: with files open the folder view is added first, the file stays in front"
    (isNothing (edDirView edC) && fileCount edC == 2 && edModified edC
     && fmap dvPath (edDirView (switchToFile 0 edC)) == Just "/w/proj")

renderTests :: (String -> Bool -> IO ()) -> IO ()
renderTests check = do
  let scr = renderEditor withView
      txt = screenText scr
  check "render: the header shows the crumbs and the search field"
    ("proj" `isInfixOf` txt && "Search" `isInfixOf` txt)
  let termFont = withView { edConfig = (edConfig withView) { cfgFolderFont = False } }
      termTxt = screenText (renderEditor termFont)
  check "render: with folder-font = terminal the labels are cell text"
    (all (`isInfixOf` termTxt) ["docs", "main.hs", "README.md"])
  check "render: with folder-font = fine the labels are pictures, not cell text"
    (let dv = maybe (error "view") id (edDirView withView)
     in all (dirPixelLabel withView dv) (filter ((/= "..") . deName) (foldr (:) [] (DV.dvEntries dv)))
        && not ("main.hs" `isInfixOf` txt))
  let menuBar  = pressE (KFn 10 noMods) withView
      menuOpen = pressE (KArrow DDown noMods) menuBar
      menuTxt  = screenText (renderEditor menuOpen)
      qoOpen   = pressE (KCtrlChar 'p') withView
      qoTxt    = screenText (renderEditor qoOpen)
  check "render: F10 alone (menu bar focused, no dropdown) leaves all tiles as pixels"
    (dirOverlayActive menuBar && null (dirOccluders menuBar))
  let dvM = maybe (error "view") id (edDirView menuOpen)
      tsM = DV.visibleTiles (dirGrid menuOpen dvM) dvM
      hasCovM = any (\(_, _, b) -> not (dirTilePixels menuOpen b)) tsM
      hasUncovM = any (\(_, _, b) -> dirTilePixels menuOpen b) tsM
  check "render: under a menu dropdown covered tiles fall back while uncovered stay pixel labels"
    (dirOverlayActive menuOpen && hasCovM && hasUncovM && not ("README.md" `isInfixOf` menuTxt))
  check "render: under a picker all labels go back to cell text"
    (not (dirOverlayActive qoOpen) && "main.hs" `isInfixOf` qoTxt)
  check "render: the counts line"
    ("2 folders, 3 files" `isInfixOf` txt)
  check "render: picture boxes are blank cells while pixels cover them"
    (dirOverlayActive withView && not (any (`elem` txt) ("\x25b0\x25a0" :: String)))
  check "render: under a menu dropdown covered tiles fall back to glyphs; picker falls back whole grid"
    (dirOverlayActive menuOpen && any (`elem` menuTxt) ("\x25b0\x25a0\x25b2" :: String)
     && not (dirOverlayActive qoOpen) && any (`elem` qoTxt) ("\x25b0\x25a0\x25b2" :: String))
  check "render: a sixel terminal with no cell size shows glyphs (it could not place pixels)"
    (not (dirOverlayActive ((withView { edCellPx = Nothing }) { edGfxKitty = False })))
  -- the --gui window (plan 0049) composites no terminal-graphics overlay:
  -- the folder view is the cell folder view there (merge with plan 0050)
  let guiEd = withView { edGuiWindow = True }
      guiTxt = screenText (renderEditor guiEd)
      guiDv = maybe (error "view") id (edDirView guiEd)
  check "gui: the folder view draws as cells (glyphs and text labels), no pixel overlay"
    (not (dirOverlayActive guiEd)
     && all (`isInfixOf` guiTxt) ["docs", "main.hs", "README.md"]
     && any (`elem` guiTxt) ("\x25b0\x25a0\x25b2" :: String)
     && not (any (dirPixelLabel guiEd guiDv) (foldr (:) [] (DV.dvEntries guiDv)))
     && all (\(_, _, b) -> not (dirTilePixels guiEd b)) (DV.visibleTiles (dirGrid guiEd guiDv) guiDv))
  check "gui: Ctrl+F still searches in the cell folder view"
    (let edS = pressE (KCtrlChar 'f') guiEd
     in maybe False (isJust . dvSearch) (edDirView edS))
  check "labels: a folder's name is measured in the Bold face it is set in"
    (labelWidthW True 16 "Documents" > labelWidthW False 16 "Documents"
     && labelWidthW False 16 "Documents" == labelWidth 16 "Documents")
  let st = fst (statusRightInfo withView)
  check "status: the folder view shows the tile and FOLDER, not Ln/Col"
    ("FOLDER" `isInfixOf` st && not ("Ln " `isInfixOf` st) && not ("UTF-8" `isInfixOf` st))
  check "status: a file tile shows its kind and position"
    (let ed' = pressE (KChar 'm') withView
         s = fst (statusRightInfo ed')
     in "Haskell" `isInfixOf` s && "/" `isInfixOf` s)
  check "label: breaks after a hyphen, not mid-word"
    (splitLabel 13 "dist-ghc-test-o0" == ("dist-ghc-", "test-o0"))
  check "label: breaks before the extension's dot"
    (splitLabel 13 "CONTRIBUTING.md" == ("CONTRIBUTING", ".md"))
  check "label: no boundary in the second half falls back to cells"
    (splitLabel 6 "abcdefghij" == ("abcdef", "ghij"))
  check "label: a name that fits is one row"
    (splitLabel 13 "notes.md" == ("notes.md", ""))
  where
    screenText scr = [ cellChar c | c <- A.elems (scrCells scr) ]

padTests :: (String -> Bool -> IO ()) -> IO ()
padTests check = do
  let src = BS.replicate (2 * 2 * 4) 255
      out = padCentre 2 2 4 4 src
      px x y = BS.index out ((y * 4 + x) * 4 + 3)
  check "pad: centred in a transparent box"
    (BS.length out == 64 && px 1 1 == 255 && px 2 2 == 255 && px 0 0 == 0 && px 3 3 == 0)
  check "pad: a picture already the box's size is returned as is"
    (padCentre 4 4 4 4 (BS.replicate 64 7) == BS.replicate 64 7)
  check "pad: a larger picture is cropped to the box"
    (BS.length (padCentre 6 6 4 4 (BS.replicate 144 9)) == 64)

gfxCtxMenuTests :: (String -> Bool -> IO ()) -> IO ()
gfxCtxMenuTests check = do
  let onFile = iterate (pressE (KArrow DRight noMods)) withView !! 3
      dv = maybe (error "view") id (edDirView onFile)
      g = dirGrid onFile dv
      (r, c, _, _) = maybe (0, 0, 0, 0) id (DV.tileRect g 0 3)
      edOpen = pressE (KMouse (click MBRight (r + 1, c + 2))) onFile
      edDown = pressE (KArrow DDown noMods) edOpen
      screenText scr = [ cellChar ch | ch <- A.elems (scrCells scr) ]
      txtOpen = screenText (renderEditor edOpen)
  check "ctx-gfx: inactive with no context menu open"
    (not (dirPixelCtxMenu withView) && isNothing (ctxMenuSpec withView True IM.empty Nothing))
  check "ctx-gfx: pixel terminal keeps dirOverlayActive on while context menu is open"
    (dirOverlayActive edOpen && dirPixelCtxMenu edOpen)
  check "ctx-gfx: tile boxes stay blank and cell menu is suppressed under graphical menu"
    (not (any (`elem` txtOpen) ("\x25b0\x25a0" :: String))
     && not ("main.hs" `isInfixOf` txtOpen)
     && not ("Duplicate" `isInfixOf` txtOpen)
     && not ('\9484' `elem` txtOpen))
  let noPix = edOpen { edGfxCaps = False, edGfxKitty = False }
  check "ctx-gfx: non-pixel terminal turns overlay off and draws cell context menu"
    (not (dirOverlayActive noPix) && not (dirPixelCtxMenu noPix)
     && isNothing (ctxMenuSpec noPix False IM.empty Nothing)
     && "Duplicate" `isInfixOf` screenText (renderEditor noPix))
  let termFont = edOpen { edConfig = (edConfig edOpen) { cfgFolderFont = False } }
  check "ctx-gfx: folder-font = terminal falls back to cell context menu with partial occlusion"
    (dirOverlayActive termFont && not (dirPixelCtxMenu termFont)
     && not (null (dirOccluders termFont))
     && isNothing (ctxMenuSpec termFont True IM.empty Nothing)
     && "Duplicate" `isInfixOf` screenText (renderEditor termFont))
  let sixOk = edOpen { edGfxKitty = False }
      sixNoPx = sixOk { edCellPx = Nothing }
  check "ctx-gfx: sixel with cell size keeps overlay on; without cell size turns off"
    (dirOverlayActive sixOk && dirPixelCtxMenu sixOk
     && not (dirOverlayActive sixNoPx) && not (dirPixelCtxMenu sixNoPx))
  -- Finding 2 & 6: huge cell sizes fall back to the cell menu (never an
  -- invisible menu that swallows input, and never Int overflow).
  let hugeCell = setCellPx (2000, 2000) edOpen
      overflowCell = setCellPx (maxBound, maxBound) edOpen
  check "ctx-gfx: huge cell size falls back to cell menu with partial occlusion"
    (not (dirPixelCtxMenu hugeCell) && dirOverlayActive hugeCell
     && not (null (dirOccluders hugeCell))
     && isNothing (ctxMenuSpec hugeCell True IM.empty Nothing)
     && "Duplicate" `isInfixOf` screenText (renderEditor hugeCell))
  check "ctx-gfx: overflow-sized cell px falls back cleanly without wrapping"
    (not (dirPixelCtxMenu overflowCell)
     && isNothing (ctxMenuSpec overflowCell True IM.empty Nothing)
     && not (fitsPixelCap (4 * 1024 * 1024) (maxBound `div` 2) 4)
     && isNothing (renderLabel (LabelSpec (maxBound `div` 2) 4 2 12 Nothing [LabelLine "a" (0, 0, 0) False])))
  -- Finding 3(a): explorer and terminal context menus next to the folder view
  -- stay cell menus and turn dirOverlayActive off; folder-view menus are graphical.
  let withExp = explorerStart "/w/proj" listing withView
      expCtx = pressE (KMouse (click MBRight (3, 4))) withExp
      afterDirEsc = pressE KEsc edOpen
      termCtx = openTermCtxMenu 10 10 afterDirEsc
  check "ctx-gfx: explorer context menu next to folder view is cell-mode and keeps dirOverlayActive on"
    (isJust (edCtxMenu expCtx)
     && not (dirPixelCtxMenu expCtx)
     && dirOverlayActive expCtx
     && not (null (dirOccluders expCtx))
     && isNothing (ctxMenuSpec expCtx True IM.empty Nothing)
     && '\9484' `elem` screenText (renderEditor expCtx))
  check "ctx-gfx: terminal panel context menu after folder menu is cell-mode and keeps dirOverlayActive on"
    (isJust (edCtxMenu termCtx)
     && not (dirPixelCtxMenu termCtx)
     && dirOverlayActive termCtx
     && not (null (dirOccluders termCtx))
     && isNothing (ctxMenuSpec termCtx True IM.empty Nothing)
     && "New Terminal" `isInfixOf` screenText (renderEditor termCtx))
  -- Finding 4: OSC 4 palette overrides ANSI indices in termRGB & ctxMenuSpec,
  -- falling back per index to xterm's table when an index got no reply.
  let pal4 = IM.singleton 4 (0x81, 0xa2, 0xbe)
  check "ctx-gfx: termRGB uses OSC 4 palette and falls back per index"
    (termRGB True pal4 Nothing False Blue == (0x81, 0xa2, 0xbe)
     && termRGB True pal4 Nothing False (Color256 4) == (0x81, 0xa2, 0xbe)
     && termRGB True IM.empty Nothing False Blue == (0, 0, 238)
     && termRGB True pal4 Nothing False White == (229, 229, 229))
  check "ctx-gfx: ctxMenuSpec selection background follows OSC 4 ANSI blue"
    (fmap (msSelBg . snd) (ctxMenuSpec edOpen True pal4 Nothing) == Just (0x81, 0xa2, 0xbe)
     && fmap (msSelBg . snd) (ctxMenuSpec edOpen True IM.empty Nothing) == Just (0, 0, 238))
  -- Finding 3(b): rectChanged detects underlying cell edits for sixel menus.
  let scrA = renderEditor edOpen
      scrB = renderEditor (edOpen { edStatus = "changed status" })
      stRow = fst (edSize edOpen) - 2
  check "ctx-gfx: rectChanged distinguishes untouched and repainted rects"
    (not (rectChanged (2, 2, 10, 5) (Just scrA) scrB)
     && rectChanged (stRow, 0, 20, 1) (Just scrA) scrB
     && rectChanged (2, 2, 10, 5) Nothing scrA)
  -- Finding 1 & 10: sixel dirOverlay returns damage for previous menu + tiles
  -- even when wiped, emits Nothing (not Just mempty) on teardown, and re-sends
  -- the sixel menu when underlying cells inside its rect change.
  do
    dd <- newDirDrv
    let sixCaps = defaultCaps { tcSixel = True }
        noEnc _ _ _ = error "kitty encoder should not run on sixel"
    (out1, _) <- dirOverlay dd sixCaps sixOk False (const False) noEnc
    check "ctx-gfx: sixel dirOverlay emits tiles and graphical menu" (isJust out1)
    (outQuiet, _) <- dirOverlay dd sixCaps sixOk False (const False) noEnc
    check "ctx-gfx: sixel dirOverlay is quiet when nothing changed" (isNothing outQuiet)
    (outDirty, _) <- dirOverlay dd sixCaps sixOk False (const True) noEnc
    check "ctx-gfx: sixel dirOverlay re-sends menu when cells under it changed" (isJust outDirty)
    bdOpen <- readIORef (ddMenuBackdrop dd)
    fcOpen <- readIORef (ddFontCache dd)
    check "ctx-gfx: ddMenuBackdrop and ddFontCache populate while folder view/menu are open"
      (isJust bdOpen && maybe False (\fc -> fineCacheSize fc > 0 && fineCacheSize fc <= maxFineCacheGlyphs) fcOpen)
    let leftView = sixOk { edDirView = Nothing, edCtxMenu = Nothing }
    (outWipe, dmgWipe) <- dirOverlay dd sixCaps leftView True (const False) noEnc
    bdClosed <- readIORef (ddMenuBackdrop dd)
    fcClosed <- readIORef (ddFontCache dd)
    check "ctx-gfx: ddMenuBackdrop and ddFontCache clear on menu close/wipe"
      (isNothing bdClosed && isNothing fcClosed)
    let ls13 = LabelSpec 128 16 16 13 Nothing [LabelLine "EditorState.hs" (216,216,216) False]
        ls19 = LabelSpec 192 24 24 19 Nothing [LabelLine "Makefile" (216,216,216) False]
        (fc13, b13a) = renderLabelCached Nothing ls13
        (fc13b, b13b) = renderLabelCached fc13 ls13
        (fc19, b19) = renderLabelCached fc13b ls19
    check "fine-cache: renderLabelCached matches renderLabel and replaces cache on ppem change"
      (b13a == renderLabel ls13 && b13b == b13a && b19 == renderLabel ls19
       && maybe 0 fineCacheSize fc13 > 0
       && fmap fineCacheSize fc13b == fmap fineCacheSize fc13
       && maybe 0 fineCacheSize fc19 > 0
       && maybe 0 fineCacheSize fc19 < maybe 0 fineCacheSize fc13)
    let mRect = fmap fst (ctxMenuSpec sixOk False IM.empty Nothing)
    check "ctx-gfx: sixel wiped teardown returns Nothing (no cursorFix) and damages old menu + tiles"
      (isNothing outWipe
       && length dmgWipe >= 2
       && maybe False (`elem` dmgWipe) mRect)
  case (edCtxMenu edOpen, ctxMenuSpec edOpen True IM.empty Nothing, ctxMenuSpec edDown True IM.empty Nothing) of
    (Just cm, Just (rect, sp1), Just (_, sp2)) -> do
      let (y0, x0, h, innerW) = ctxMenuGeom edOpen cm
          (cw, ch) = grCellPx g
      check "ctx-gfx: menu spec geometry matches ctxMenuGeom cell rectangle"
        (rect == (y0, x0, innerW + 2, h)
         && msW sp1 == (innerW + 2) * cw && msH sp1 == h * ch
         && isNothing (msBg sp1))
      check "ctx-gfx: moving highlighted row changes MenuSpec but keeps MenuBackdropKey"
        (sp1 /= sp2 && msRows sp1 /= msRows sp2
         && menuBackdropKey sp1 == menuBackdropKey sp2
         && (renderMenuBackdrop sp1 >>= renderMenuOver sp2) == renderMenu sp2)
      let edLight = edOpen { edConfig = (edConfig edOpen) { cfgTheme = ThemeFlashbang } }
          edDark  = edOpen { edConfig = (edConfig edOpen) { cfgTheme = ThemeMidnight } }
      check "ctx-gfx: theme colours follow resolvedTheme"
        (fmap (msCardBg . snd) (ctxMenuSpec edLight True IM.empty Nothing)
         /= fmap (msCardBg . snd) (ctxMenuSpec edDark True IM.empty Nothing))
      let mSixSp = ctxMenuSpec sixOk False IM.empty (Just (12, 34, 56))
      check "ctx-gfx: sixel menu spec carries opaque panel background from termBg"
        (fmap (msBg . snd) mSixSp == Just (Just (12, 34, 56)))
      case (renderMenu sp1, renderMenu sp2, mSixSp >>= renderMenu . snd) of
        (Just bs1, Just bs2, Just bsSix) -> do
          let mid = ((msH sp1 `div` 2) * msW sp1 + (msW sp1 `div` 2)) * 4 + 3
          check "ctx-gfx: renderMenu produces w*h*4 RGBA bytes and responds to selection"
            (BS.length bs1 == msW sp1 * msH sp1 * 4
             && BS.length bs2 == msW sp2 * msH sp2 * 4
             && bs1 /= bs2)
          check "ctx-gfx: kitty menu has transparent outer corner and opaque interior"
            (BS.index bs1 3 < 255 && BS.index bs1 mid == 255)
          check "ctx-gfx: sixel menu has opaque outer corner"
            (BS.length bsSix == msW sp1 * msH sp1 * 4 && BS.index bsSix 3 == 255)
        _ -> check "ctx-gfx: renderMenu returns RGBA bytes" False
      check "ctx-gfx: renderMenu rejects empty, oversized and overflow specs"
        (isNothing (renderMenu sp1 { msW = 0 })
         && isNothing (renderMenu sp1 { msW = 4096, msH = 4096 })
         && isNothing (renderMenu sp1 { msW = maxBound `div` 2, msH = 4 }))
    _ -> check "ctx-gfx: ctxMenuSpec returns Just for open menu" False


occlusionTests :: (String -> Bool -> IO ()) -> IO ()
occlusionTests check = do
  -- Explorer right-click near the right edge of the explorer panel on row 6
  -- (already selected) so its cell context menu spills over the bottom of the
  -- first column(s) of the folder-view grid without changing selection.
  let withExp0 = (explorerStart "/w/proj" listing withView) { edFocus = FEdit }
      withExp  = pressE (KMouse (click MBLeft (6, 4))) withExp0
      expCtx   = pressE (KMouse (click MBRight (6, 18))) withExp
      dv      = maybe (error "view") id (edDirView expCtx)
      g       = dirGrid expCtx dv
      tiles   = DV.visibleTiles g dv
      cov     = [ (slot, i, e, box) | (slot, (i, e, box)) <- zip [1 :: Int ..] tiles
                                    , not (dirTilePixels expCtx box) ]
      uncov   = [ (slot, i, e, box) | (slot, (i, e, box)) <- zip [1 :: Int ..] tiles
                                    , dirTilePixels expCtx box ]
      scr     = renderEditor expCtx
      rectChars (r0, c0, w0, h0) =
        [ cellChar (scrCells scr A.! (r * snd (edSize expCtx) + c))
        | r <- [r0 .. r0 + h0 - 1], c <- [c0 .. c0 + w0 - 1]
        , r >= 0, r < fst (edSize expCtx), c >= 0, c < snd (edSize expCtx) ]
      glyphs  = "\x25b0\x25a0\x25b2" :: String
  check "occlusion: explorer ctx menu spilling onto grid occludes some tiles and leaves others pixels"
    (dirOverlayActive expCtx && not (dirPixelCtxMenu expCtx)
     && not (null cov) && not (null uncov))
  check "occlusion: Render leaves uncovered tile icon boxes blank and draws glyphs on covered ones"
    (all (\(_, _, _, box) -> not (any (`elem` glyphs) (rectChars (DV.iconRect g box)))) uncov
     && all (\(_, _, e, box) -> not (any (`elem` glyphs) (rectChars (DV.iconRect g box)))
                                 && not (T.unpack (deName e) `isInfixOf` rectChars box)) uncov
     && any (\(_, _, _, box) -> any (`elem` glyphs) (rectChars (DV.iconRect g box))) cov)
  -- Kitty DirOverlay agrees with dirTilePixels: deletes only covered slots,
  -- keeps uploads and uncovered placements, and Esc re-places without re-uploading.
  do
    dd <- newDirDrv
    let kitCaps = defaultCaps { tcKittyGfx = True }
        dummyEnc _ _ _ = pure (KpRaw BS.empty)
        toBS = maybe BS.empty (BL.toStrict . B.toLazyByteString)
    (out0, _) <- dirOverlay dd kitCaps withExp False (const False) dummyEnc
    pl0 <- readIORef (ddPlaced dd)
    up0 <- readIORef (ddKitty dd)
    check "occlusion: kitty places all visible tiles before menu opens"
      (isJust out0 && all (\(slot, _, _, _) -> M.member slot pl0) (cov ++ uncov))
    (out1, _) <- dirOverlay dd kitCaps expCtx False (const False) dummyEnc
    pl1 <- readIORef (ddPlaced dd)
    up1 <- readIORef (ddKitty dd)
    let bs1 = toBS out1
        covSlots = [ s | (s, _, _, _) <- cov ]
        uncovSlots = [ s | (s, _, _, _) <- uncov ]
    check "occlusion: kitty deletes only covered tile/label placements and keeps uncovered + uploads"
      (isJust out1
       && all (\s -> not (M.member s pl1) && not (M.member (s + 100000) pl1)) covSlots
       && all (\s -> M.member s pl1) uncovSlots
       && M.keysSet up1 == M.keysSet up0
       && not ("a=t," `BS.isInfixOf` bs1))
    let expEsc = pressE KEsc expCtx
    (out2, _) <- dirOverlay dd kitCaps expEsc False (const False) dummyEnc
    pl2 <- readIORef (ddPlaced dd)
    up2 <- readIORef (ddKitty dd)
    check "occlusion: kitty Esc re-places covered tiles without re-uploading"
      (isJust out2
       && all (\s -> M.member s pl2) (covSlots ++ uncovSlots)
       && M.keysSet up2 == M.keysSet up0
       && not ("a=t," `BS.isInfixOf` toBS out2))
  -- Sixel DirOverlay agrees with dirTilePixels: drops only covered tiles on
  -- open (returning their damage) and re-sends them on Esc.
  do
    dd <- newDirDrv
    let sixCaps = defaultCaps { tcSixel = True }
        sixExp  = withExp { edGfxKitty = False }
        sixCtx  = expCtx { edGfxKitty = False }
        sixEsc  = (pressE KEsc expCtx) { edGfxKitty = False }
        noEnc _ _ _ = error "kitty encoder should not run on sixel"
    (_, _) <- dirOverlay dd sixCaps sixExp False (const False) noEnc
    sx0 <- readIORef (ddSixel dd)
    (_, dmg1) <- dirOverlay dd sixCaps sixCtx False (const False) noEnc
    sx1 <- readIORef (ddSixel dd)
    let covSlots = [ s | (s, _, _, _) <- cov ]
        uncovSlots = [ s | (s, _, _, _) <- uncov ]
    check "occlusion: sixel removes only covered tiles and returns damage for them"
      (all (\s -> M.member s sx0) (covSlots ++ uncovSlots)
       && all (\s -> not (M.member s sx1)) covSlots
       && all (\s -> M.member s sx1) uncovSlots
       && not (null dmg1))
    (out2, _) <- dirOverlay dd sixCaps sixEsc False (const False) noEnc
    sx2 <- readIORef (ddSixel dd)
    check "occlusion: sixel Esc re-sends the uncovered tiles"
      (isJust out2 && all (\s -> M.member s sx2) (covSlots ++ uncovSlots))
  -- Menu-bar dropdown overlapping the grid: partial occlusion in Render & DirOverlay.
  do
    let dropEd = pressE (KArrow DDown noMods) (pressE (KFn 10 noMods) withView)
        dvD    = maybe (error "view") id (edDirView dropEd)
        gD     = dirGrid dropEd dvD
        tsD    = DV.visibleTiles gD dvD
        covD   = [ s | (s, (_, _, box)) <- zip [1 :: Int ..] tsD, not (dirTilePixels dropEd box) ]
        uncovD = [ s | (s, (_, _, box)) <- zip [1 :: Int ..] tsD, dirTilePixels dropEd box ]
    dd <- newDirDrv
    let kitCaps = defaultCaps { tcKittyGfx = True }
        dummyEnc _ _ _ = pure (KpRaw BS.empty)
    _ <- dirOverlay dd kitCaps withView False (const False) dummyEnc
    _ <- dirOverlay dd kitCaps dropEd False (const False) dummyEnc
    plD <- readIORef (ddPlaced dd)
    check "occlusion: menu-bar dropdown partially occludes only overlapping tiles"
      (dirOverlayActive dropEd && not (null (dirOccluders dropEd))
       && not (null covD) && not (null uncovD)
       && all (\s -> not (M.member s plD)) covD
       && all (\s -> M.member s plD) uncovD)
    let afterEsc = pressE KEsc dropEd
    _ <- dirOverlay dd kitCaps afterEsc False (const False) dummyEnc
    plRestored <- readIORef (ddPlaced dd)
    check "occlusion: closing menu-bar dropdown restores occluded placements"
      (all (\s -> M.member s plRestored) (covD ++ uncovD))

syncTests :: (String -> Bool -> IO ()) -> IO ()
syncTests check = do
  let withExp0 = (explorerStart "/w/proj" listing withView) { edFocus = FEdit }
      docsSub  = [("/w/proj/docs/guide.md", False, Just 50), ("/w/proj/docs/ref.md", False, Just 60)]
      expSelPath ed = fnPath <$> (edExplorer ed >>= selectedNode)
      tileCell ed i =
        let dv = maybe (error "view") id (edDirView ed)
            g  = dirGrid ed dv
        in case DV.tileRect g 0 i of
             Just (r, c, _, _) -> (r + 1, c + 2)
             Nothing           -> (0, 0)
      listEffs effs   = [ (p, rev) | EffDirViewList p rev <- effs ]
      revealEffs effs = [ p | EffExplorerReveal p <- effs ]
  -- Folder view -> explorer on single click (no focus steal, no ping-pong).
  let (edClick, effClick) = press (KMouse (click MBLeft (tileCell withExp0 3))) withExp0
  check "sync: folder-view single click selects entry in explorer without stealing focus"
    (selName edClick == Just "main.hs"
     && expSelPath edClick == Just "/w/proj/main.hs"
     && edFocus edClick == FEdit
     && null (listEffs effClick))
  -- Folder view -> explorer on arrow keys, End, Home, type-ahead.
  let (edArrow, effArrow) = press (KArrow DRight noMods) withExp0
  check "sync: folder-view arrow selection selects entry in explorer without ping-pong"
    (selName edArrow == Just "docs"
     && expSelPath edArrow == Just "/w/proj/docs"
     && edFocus edArrow == FEdit
     && null (listEffs effArrow))
  let (edType, effType) = press (KChar 'p') withExp0
  check "sync: folder-view type-ahead selects entry in explorer"
    (selName edType == Just "photo.JPG"
     && expSelPath edType == Just "/w/proj/photo.JPG"
     && edFocus edType == FEdit
     && null (listEffs effType))
  let (edEnd, _) = press (KEnd noMods) withExp0
  check "sync: folder-view End selects last entry in explorer"
    (selName edEnd == Just "README.md" && expSelPath edEnd == Just "/w/proj/README.md")
  -- Folder view search result -> explorer reveals hit's real path via EffExplorerReveal
  -- when its ancestor folder is not yet loaded in the explorer.
  let (edS0, _) = press (KChar '/') withExp0
      gen = edQuickGen edS0
      edS1 = foldl (flip pressE) (quickFilesFound gen ["src/deep/inner.hs"] (quickOpenSeed gen "/w/proj" edS0)) (map KChar "inner")
      (edS2, effS2) = press (KArrow DDown noMods) edS1
  check "sync: search result selection emits EffExplorerReveal for unloaded ancestor"
    (edFocus edS2 == FEdit
     && "/w/proj/src/deep/inner.hs" `elem` revealEffs effS2
     && null (listEffs effS2))
  -- Explorer -> folder view: focus explorer (Ctrl+B), move within same folder.
  let edExpFoc = pressE (KCtrlChar 'b') withExp0
      -- Move down in explorer until we land on a file in /w/proj (e.g. main.hs or README.md)
      stepDown = press (KArrow DDown noMods)
      (edE1, effE1) = stepDown edExpFoc
      (edE2, effE2) = stepDown edE1
      (edE3, effE3) = stepDown edE2
  check "sync: explorer arrow within same folder selects tile in folder view with zero listing effects"
    (edFocus edE3 == FExplorer
     && maybe False (\p -> fmap dePath (edDirView edE3 >>= DV.dvSelected) == Just p) (expSelPath edE3)
     && null (listEffs effE1) && null (listEffs effE2) && null (listEffs effE3)
     && null (revealEffs effE1) && null (revealEffs effE2) && null (revealEffs effE3))
  -- Explorer -> folder view: selecting a folder row selects its tile in parent,
  -- does NOT enter the folder.
  let edOnSrc = pressE (KArrow DDown noMods) (pressE (KHome noMods) edExpFoc)
      (edDocsRow, effDocsRow) = press (KArrow DUp noMods) edOnSrc
  check "sync: explorer folder row selects folder tile in parent without entering it"
    (edFocus edDocsRow == FExplorer
     && expSelPath edDocsRow == Just "/w/proj/docs"
     && fmap dvPath (edDirView edDocsRow) == Just "/w/proj"
     && selName edDocsRow == Just "docs"
     && null (listEffs effDocsRow))
  -- Explorer -> folder view: entry in another folder emits ONE EffDirViewList
  -- with reveal=False and dvKeep set, without stealing focus.
  let edDocsExpanded = explorerLoaded "/w/proj/docs" docsSub (pressE (KArrow DRight noMods) edDocsRow)
      (edChild1, effChild1) = stepDown edDocsExpanded
  check "sync: explorer entry in another folder triggers async listing with dvKeep and reveal=False"
    (edFocus edChild1 == FExplorer
     && expSelPath edChild1 == Just "/w/proj/docs/guide.md"
     && fmap dvPath (edDirView edChild1) == Just "/w/proj/docs"
     && fmap dvKeep (edDirView edChild1) == Just (Just "/w/proj/docs/guide.md")
     && listEffs effChild1 == [("/w/proj/docs", False)]
     && null (revealEffs effChild1))
  -- Burst of moves in the same unloaded folder updates dvKeep without queueing
  -- a second listing effect.
  let (edChild2, effChild2) = stepDown edChild1
  check "sync: rapid explorer move in already-loading folder updates dvKeep without extra listing"
    (expSelPath edChild2 == Just "/w/proj/docs/ref.md"
     && fmap dvKeep (edDirView edChild2) == Just (Just "/w/proj/docs/ref.md")
     && null (listEffs effChild2))
  let edLoaded = dirViewLoaded "/w/proj/docs" docsSub edChild2
  check "sync: listing arrival selects latest target from dvKeep"
    (selName edLoaded == Just "ref.md" && edFocus edLoaded == FExplorer)
  -- Only the active document's folder view follows: if a text doc is active,
  -- explorer navigation leaves the background folder view untouched.
  let edBg = pressE (KCtrlChar 'b') (pushOther withExp0)
      (_, effBg) = stepDown (explorerLoaded "/w/proj/docs" docsSub (pressE (KArrow DRight noMods) (pressE (KHome noMods) edBg)))
  check "sync: explorer does not drive a non-active folder view"
    (null (listEffs effBg))

multiSelectTests :: (String -> Bool -> IO ()) -> IO ()
multiSelectTests check = do
  let tileCell ed i =
        let dv = maybe (error "view") id (edDirView ed)
            g  = dirGrid ed dv
        in case DV.tileRect g 0 i of
             Just (r, c, _, _) -> (r + 1, c + 2)
             Nothing           -> (0, 0)
      clickMod b mods pos = MouseEvent b (snd pos) (fst pos) True False mods 1 Nothing
      ctrlM  = noMods { modCtrl = True }
      shiftM = noMods { modShift = True }
      marksOf ed = maybe S.empty dvMarks (edDirView ed)
      -- Tiles in withView: 0="..", 1="docs", 2="src", 3="main.hs", 4="photo.JPG", 5="README.md"
      -- Click main.hs (3), then Ctrl+click photo.JPG (4) -> 2 marked.
      ed1 = clickFull (click MBLeft (tileCell withView 3)) withView
      ed2 = clickFull (clickMod MBLeft ctrlM (tileCell ed1 4)) ed1
  check "multiselect: Ctrl+click toggles marks and seeds from prior selection"
    (marksOf ed2 == S.fromList ["/w/proj/main.hs", "/w/proj/photo.JPG"])
  -- Ctrl+click toggling down from 2 marks to 1 collapses marks, focuses the
  -- remaining tile, and resets the range anchor (invariant: 0 or >= 2 marks).
  let edUnmark = clickFull (clickMod MBLeft ctrlM (tileCell ed2 3)) ed2
  check "multiselect: Ctrl+click toggling down to 1 collapses marks and focuses remaining tile"
    (S.null (marksOf edUnmark) && selName edUnmark == Just "photo.JPG"
     && isNothing (edDirView edUnmark >>= dvAnchor))
  -- Ctrl+click on ".." while marks exist is a complete no-op.
  let edParent = clickFull (clickMod MBLeft ctrlM (tileCell ed2 0)) ed2
  check "multiselect: Ctrl+click on '..' while marks exist is a no-op"
    (edDirView edParent == edDirView ed2)
  -- Shift+arrows extend and shrink range from anchor, never including "..".
  let edSh1 = pressE (KArrow DRight shiftM) ed1 -- 3..4: main.hs, photo.JPG
      edSh2 = pressE (KArrow DRight shiftM) edSh1 -- 3..5: main.hs, photo.JPG, README.md
      edSh3 = pressE (KArrow DLeft shiftM) edSh2  -- 3..4: main.hs, photo.JPG
      edShParent = pressE (KHome shiftM) ed1      -- 3..0 excludes ".." -> docs, src, main.hs
  check "multiselect: Shift+arrows extend and shrink contiguous range"
    (marksOf edSh1 == S.fromList ["/w/proj/main.hs", "/w/proj/photo.JPG"]
     && marksOf edSh2 == S.fromList ["/w/proj/main.hs", "/w/proj/photo.JPG", "/w/proj/README.md"]
     && marksOf edSh3 == S.fromList ["/w/proj/main.hs", "/w/proj/photo.JPG"]
     && marksOf edShParent == S.fromList ["/w/proj/docs", "/w/proj/src", "/w/proj/main.hs"])
  -- Shift+click selects contiguous range from anchor.
  let edShClick = clickFull (clickMod MBLeft shiftM (tileCell ed1 5)) ed1
  check "multiselect: Shift+click selects range from anchor"
    (marksOf edShClick == S.fromList ["/w/proj/main.hs", "/w/proj/photo.JPG", "/w/proj/README.md"])
  -- Ctrl+A selects all files and folders, excludes "..", never touches hidden buffer.
  let edAll = pressE (KCtrlChar 'a') withView
      (edAllAct, _) = runAction MASelectAll withView
      allNonParent = S.fromList ["/w/proj/docs", "/w/proj/src", "/w/proj/main.hs", "/w/proj/photo.JPG", "/w/proj/README.md"]
  check "multiselect: Ctrl+A (key and MASelectAll) selects all except '..' and never touches hidden buffer"
    (marksOf edAll == allNonParent
     && marksOf edAllAct == allNonParent
     && isNothing (edSelAnchor edAll) && isNothing (edSelAnchor edAllAct)
     && not (edModified edAll))
  -- Esc clears marks first before closing search.
  let (edSrch0, _) = press (KChar '/') withView
      gen = edQuickGen edSrch0
      edSrch1 = quickFilesFound gen ["main.hs", "README.md"] (quickOpenSeed gen "/w/proj" edSrch0)
      edSrchMarked = pressE (KCtrlChar 'a') (pressE (KArrow DDown noMods) edSrch1)
      edEsc1 = pressE KEsc edSrchMarked
      edEsc2 = pressE KEsc edEsc1
  check "multiselect: Esc clears marks first before closing search"
    (not (S.null (marksOf edSrchMarked))
     && S.null (marksOf edEsc1) && maybe False (isJust . dvSearch) (edDirView edEsc1)
     && maybe False (isNothing . dvSearch) (edDirView edEsc2))
  -- Plain click clears marks and selects one tile.
  let edPlain = clickFull (click MBLeft (tileCell ed2 5)) ed2
  check "multiselect: plain click resets marks and selects clicked tile"
    (S.null (marksOf edPlain) && selName edPlain == Just "README.md")
  -- Marks survive a re-list when >= 2 remain; when dropping a gone file leaves
  -- only 1 mark it collapses onto that surviving tile.
  let ed3 = clickFull (clickMod MBLeft ctrlM (tileCell ed2 5)) ed2 -- main.hs, photo.JPG, README.md
      listingMinusPhoto = filter (\(p, _, _) -> p /= "/w/proj/photo.JPG") listing
      edRelist3 = dirViewLoaded "/w/proj" (("/w/proj/extra.txt", False, Just 10) : listingMinusPhoto) ed3
      edRelist2 = dirViewLoaded "/w/proj" (("/w/proj/extra.txt", False, Just 10) : listingMinusPhoto) ed2
  check "multiselect: marks survive re-list when >= 2 remain and collapse when 1 remains"
    (marksOf edRelist3 == S.fromList ["/w/proj/main.hs", "/w/proj/README.md"]
     && S.null (marksOf edRelist2) && selName edRelist2 == Just "main.hs")
  -- Status bar text shows "N selected" when N > 1.
  check "multiselect: status bar shows 'N selected' when N > 1 and normal status otherwise"
    ("2 selected" `isInfixOf` fst (statusRightInfo ed2)
     && "3 selected" `isInfixOf` fst (statusRightInfo edSh2)
     && not ("selected" `isInfixOf` fst (statusRightInfo ed1))
     && not ("selected" `isInfixOf` fst (statusRightInfo edUnmark)))
  -- Right-click on a marked tile keeps the marked set; right-click on an unmarked
  -- tile replaces the set with that tile.
  let edRMarked   = pressE (KMouse (click MBRight (tileCell ed2 3))) ed2
      edRUnmarked = pressE (KMouse (click MBRight (tileCell ed2 5))) ed2
      menuLabels ed = [ T.unpack lbl | Just cm <- [edCtxMenu ed], CtxItem lbl _ _ <- cxEntries cm ]
  check "multiselect: right-click on marked tile keeps set; unmarked replaces it"
    (marksOf edRMarked == marksOf ed2
     && S.null (marksOf edRUnmarked) && selName edRUnmarked == Just "README.md")
  -- Multi context menu contents: Open, Delete…, Copy Path, Copy Relative Path;
  -- no Rename or Duplicate; graphical MenuSpec matches.
  let multiLbls = menuLabels edRMarked
      mSpecLbls = fmap (\(_, sp) -> [ miLabel m | m@MenuItem {} <- msRows sp ])
                       (ctxMenuSpec edRMarked True IM.empty Nothing)
  check "multiselect: multi ctx menu has Open/Delete/Copy Path/Copy Relative Path and hides Rename/Duplicate"
    ("Open" `elem` multiLbls && "Delete\8230" `elem` multiLbls
     && "Copy Path" `elem` multiLbls && "Copy Relative Path" `elem` multiLbls
     && not ("Rename" `elem` multiLbls) && not ("Duplicate" `elem` multiLbls)
     && mSpecLbls == Just multiLbls)
  -- Multi Copy Path and Copy Relative Path are newline-separated.
  let (_, effCp) = runAction MACopy ed2
      selAct e = case edCtxMenu e of
        Just cm | (CtxItem _ _ x : _) <- drop (cxSel cm) (cxEntries cm) -> Just x
        _ -> Nothing
      edRCpRel = head ([ e | e <- take 20 (iterate (pressE (KArrow DDown noMods)) edRMarked)
                           , selAct e == Just CxCopyRelPath ] ++ [edRMarked])
      (_, effCpRel) = press KEnter edRCpRel
  check "multiselect: Copy Path emits newline-separated paths"
    (any (\case EffCopy t -> t == "/w/proj/main.hs\n/w/proj/photo.JPG"; _ -> False) effCp)
  check "multiselect: Copy Relative Path emits newline-separated relative paths"
    (any (\case EffCopy t -> t == "main.hs\nphoto.JPG"; _ -> False) effCpRel)
  -- Multi Open emits EffOpenMany with all marked files and skips marked folders.
  let edMix = clickFull (clickMod MBLeft ctrlM (tileCell ed2 1)) ed2 -- docs (dir) + main.hs + photo.JPG
      edRMix = pressE (KMouse (click MBRight (tileCell edMix 3))) edMix
      (_, effOpen) = press KEnter edRMix
      opened = [ ps | EffOpenMany ps <- effOpen ]
  check "multiselect: Open emits EffOpenMany for marked files and skips marked folders"
    (opened == [["/w/proj/main.hs", "/w/proj/photo.JPG"]])
  -- Multi Delete produces ONE confirmation dialog with count + names, and on
  -- confirm clears marks and emits ONE EffDeletePaths with all marked paths.
  let edDelDlg = pressE (KDelete noMods) ed2
  case edDialog edDelDlg of
    Just dlg -> do
      let msg = T.unpack (dlgMessage dlg)
      check "multiselect: Delete opens one confirmation dialog stating count and names"
        (dlgKind dlg == DKConfirmDelete && "2" `isInfixOf` msg
         && "main.hs" `isInfixOf` msg && "photo.JPG" `isInfixOf` msg)
      -- Focus is on Cancel (button 1) by default; Left moves to Delete (button 0), Enter confirms.
      let (edConfirmed, effDel) = press KEnter (pressE (KArrow DLeft noMods) edDelDlg)
      check "multiselect: confirming Delete clears marks and emits EffDeletePaths for all marked paths"
        (S.null (marksOf edConfirmed)
         && any (\case EffDeletePaths ps -> ps == ["/w/proj/main.hs", "/w/proj/photo.JPG"]; _ -> False) effDel)
    Nothing -> check "multiselect: Delete opens confirmation dialog" False

-- | Open a folder view at @path@ with @entries@ loaded, on a pixel terminal.
openAt :: FilePath -> [(FilePath, Bool, Maybe Integer)] -> Editor -> Editor
openAt path entries ed0 =
  let (ed1, _) = openFolderView path ed0
  in dirViewLoaded path entries ed1

-- | Item 1 & Item 9(b),(c),(d): delete target snapshot, wording, search prune,
-- partial error reporting.
deleteSnapshotTests :: (String -> Bool -> IO ()) -> IO ()
deleteSnapshotTests check = do
  let ed0 = openAt "/w/proj" listing gfxEd
      -- Tiles: 0="..", 1="docs", 2="src", 3="main.hs", 4="photo.JPG", 5="README.md"
      tileCell ed i = case edDirView ed of
        Just dv -> case DV.tileRect (dirGrid ed dv) (dvTop dv) i of
                     Just (r, c, _, _) -> (r + 1, c + 2)
                     Nothing -> (0, 0)
        Nothing -> (0, 0)
      clickMod b mods pos = MouseEvent b (snd pos) (fst pos) True False mods 1 Nothing
      ctrlM = noMods { modCtrl = True }
      edSelMain = clickFull (clickMod MBLeft noMods (tileCell ed0 3)) ed0
      edMarked2 = clickFull (clickMod MBLeft ctrlM (tileCell edSelMain 4)) edSelMain -- main.hs + photo.JPG
      confirm dlgEd = press KEnter (pressE (KArrow DLeft noMods) dlgEd)
  -- Marks change between prompt and confirm: only the snapshot is deleted.
  let edPrompt = pressE (KDelete noMods) edMarked2
      edMutated = case edDirView edPrompt of
        Just dv -> edPrompt { edDirView = Just dv { dvMarks = S.fromList ["/w/proj/README.md", "/w/proj/docs"] } }
        Nothing -> edPrompt
      (edAfterMut, effMut) = confirm edMutated
  check "delete snapshot: marks change between prompt and confirm -> only snapshot deleted"
    (any (\case EffDeletePaths ps -> ps == ["/w/proj/main.hs", "/w/proj/photo.JPG"]; _ -> False) effMut
     && null (edDeleteTargets edAfterMut))
  -- Marks vanish between prompt and confirm (re-list drops them, dvSel lands on README.md):
  -- nothing unlisted is deleted; only the snapshot paths are emitted.
  let edVanished = dirViewLoaded "/w/proj" [("/w/proj/README.md", False, Just 120)] edPrompt
      (edAfterVan, effVan) = confirm edVanished
  check "delete snapshot: marks vanish -> unlisted dvSel is never deleted, snapshot used"
    (any (\case EffDeletePaths ps -> ps == ["/w/proj/main.hs", "/w/proj/photo.JPG"]; _ -> False) effVan
     && not (any (\case EffDeletePath "/w/proj/README.md" -> True; EffDeletePaths ps -> "/w/proj/README.md" `elem` ps; _ -> False) effVan)
     && null (edDeleteTargets edAfterVan))
  -- Cancel clears snapshot.
  let edCancel = pressE KEsc edPrompt
  check "delete snapshot: cancelling dialog clears edDeleteTargets"
    (isNothing (edDialog edCancel) && null (edDeleteTargets edCancel))
  -- Single delete in folder view uses snapshot even if dvSel changes before confirm.
  let edSinglePrompt = pressE (KDelete noMods) edSelMain
      edSingleMoved = case edDirView edSinglePrompt of
        Just dv -> edSinglePrompt { edDirView = Just (DV.dvSetSel 5 dv) }
        Nothing -> edSinglePrompt
      (edAfterSingle, effSingle) = confirm edSingleMoved
  check "delete snapshot: single delete in folder view uses snapshot"
    (any (\case EffDeletePath "/w/proj/main.hs" -> True; _ -> False) effSingle
     && null (edDeleteTargets edAfterSingle))
  -- Single delete in explorer uses snapshot even if explorer selection moves before confirm.
  let edExp0 = explorerStart "/w/proj" listing (newEditor (30, 100) defaultConfig)
      -- Explorer rows: 0=docs, 1=src, 2=main.hs, 3=photo.JPG, 4=README.md
      edExp1 = pressE (KArrow DDown noMods) (pressE (KArrow DDown noMods) edExp0 { edFocus = FExplorer }) -- main.hs
      edExpPrompt = pressE (KDelete noMods) edExp1
      edExpMoved = case edExplorer edExpPrompt of
        Just br -> edExpPrompt { edExplorer = Just (Br.moveSel 1 br) }
        Nothing -> edExpPrompt
      (edAfterExp, effExp) = confirm edExpMoved
  check "delete snapshot: single delete in explorer uses snapshot"
    (any (\case EffDeletePath "/w/proj/main.hs" -> True; _ -> False) effExp
     && null (edDeleteTargets edAfterExp))
  -- Confirmation wording for folders (Item 9b).
  let edSelDir = clickFull (clickMod MBLeft noMods (tileCell ed0 1)) ed0 -- docs (folder)
      msgSingleDir = maybe "" (T.unpack . dlgMessage) (edDialog (pressE (KDelete noMods) edSelDir))
      edOneDir = clickFull (clickMod MBLeft ctrlM (tileCell edSelDir 3)) edSelDir -- docs + main.hs
      msgOneDir = maybe "" (T.unpack . dlgMessage) (edDialog (pressE (KDelete noMods) edOneDir))
      edTwoDirs = clickFull (clickMod MBLeft ctrlM (tileCell edOneDir 2)) edOneDir -- docs + src + main.hs
      msgTwoDirs = maybe "" (T.unpack . dlgMessage) (edDialog (pressE (KDelete noMods) edTwoDirs))
      msgNoDirs = maybe "" (T.unpack . dlgMessage) (edDialog edPrompt)
  check "delete wording: single folder says 'and everything in it'"
    ("and everything in it" `isInfixOf` msgSingleDir)
  check "delete wording: multi with 1 folder says 'including 1 folder and everything in it'"
    ("Delete 2 items, including 1 folder and everything in it?" `isInfixOf` msgOneDir)
  check "delete wording: multi with 2 folders says 'including 2 folders and everything in them'"
    ("Delete 3 items, including 2 folders and everything in them?" `isInfixOf` msgTwoDirs)
  check "delete wording: multi with 0 folders has no folder recursion clause"
    ("Delete 2 items?" `isInfixOf` msgNoDirs && not ("folder" `isInfixOf` msgNoDirs))
  -- Pruning deleted paths from search results (Item 9c).
  let (edSrch0, _) = press (KChar '/') ed0
      gen = edQuickGen edSrch0
      edSrch1 = quickFilesFound gen ["main.hs", "sub/a.hs", "sub/b.hs", "sub2/c.hs"]
                  (quickOpenSeed gen "/w/proj" edSrch0)
      edSrchQ = pressE (KChar 's') edSrch1 -- matches main.hs, sub/a.hs, sub/b.hs, sub2/c.hs
      edPruned = pruneDirSearchPaths ["/w/proj/main.hs", "/w/proj/sub"] edSrchQ
      shownPaths ed = maybe [] (map dePath . toList . DV.dvShown) (edDirView ed)
  check "delete search prune: removes deleted file and files under deleted dir, keeps sibling prefix"
    (shownPaths edPruned == ["/w/proj/sub2/c.hs"])
  -- Report formatting for partial failures and missing snapshot paths (Item 1 & 9d).
  check "delete report: single ok"
    (formatDeleteReport [("/w/a.txt", DelOk)] == Right "Deleted a.txt")
  check "delete report: multi ok"
    (formatDeleteReport [("/w/a.txt", DelOk), ("/w/b.txt", DelOk)] == Right "Deleted 2 items")
  check "delete report: partial failure reports N of M and failing name/reason"
    (formatDeleteReport [("/w/a.txt", DelOk), ("/w/b.txt", DelErr "permission denied"), ("/w/c.txt", DelOk)]
      == Left "Deleted 2 of 3; could not delete b.txt: permission denied")
  check "delete report: missing snapshot path is reported as no longer exists"
    (formatDeleteReport [("/w/a.txt", DelOk), ("/w/gone.txt", DelMissing)]
      == Left "Deleted 1 of 2; could not delete gone.txt: no longer exists")
  where
    toList = foldr (:) []

-- | Item 2 & Item 5 & Item 8: marks always subset of dvShown, single-mark
-- collapse, F2/Duplicate refusal with >= 2 marks, O(1) dvMarkCount.
marksInvariantTests :: (String -> Bool -> IO ()) -> IO ()
marksInvariantTests check = do
  let ed0 = openAt "/w/proj" listing gfxEd
      marksOf ed = maybe S.empty dvMarks (edDirView ed)
      tileCell ed i = case edDirView ed of
        Just dv -> case DV.tileRect (dirGrid ed dv) (dvTop dv) i of
                     Just (r, c, _, _) -> (r + 1, c + 2)
                     Nothing -> (0, 0)
        Nothing -> (0, 0)
      clickMod b mods pos = MouseEvent b (snd pos) (fst pos) True False mods 1 Nothing
      shiftM = noMods { modShift = True }
  -- 1. dirLoaded in search mode must NOT drop marks on subdirectory search hits.
  let (edS0, _) = press (KChar '/') ed0
      gen = edQuickGen edS0
      edS1 = quickFilesFound gen ["sub/one.hs", "sub/two.hs", "sub/three.hs"]
               (quickOpenSeed gen "/w/proj" edS0)
      edS2 = pressE (KArrow DDown noMods) (pressE (KChar 's') edS1)
      edSMarked = pressE (KCtrlChar 'a') edS2
      edSReload = dirViewLoaded "/w/proj" listing edSMarked
  let selectedPath e = DV.dePath <$> (edDirView e >>= DV.dvSelected)
      moreHits = quickFilesFound gen ["s"] edS2
      (resumed, restart) = reconcileWalk (gen+1) edS2 { edQuickGen = gen+1 }
  check "folder search follows the selected hit when better matches arrive"
    (selectedPath moreHits == selectedPath edS2 && selectedPath edS2 /= Nothing)
  check "interrupted search restarts once with the same query"
    (edQuickGen resumed == gen+2 && fmap DV.dvQuery (edDirView resumed) == Just "s"
      && length restart == 1 && null (snd (reconcileWalk (gen+2) resumed)))
  check "marks invariant: dirLoaded in search mode keeps subdirectory search marks"
    (marksOf edSReload == S.fromList ["/w/proj/sub/one.hs", "/w/proj/sub/two.hs", "/w/proj/sub/three.hs"]
     && maybe 0 DV.dvMarkCount (edDirView edSReload) == 3)
  -- 2. dvSearchFiles pushing a marked hit out of the 256-result cap drops it.
  let (edCap0, _) = press (KChar '/') ed0
      gCap = edQuickGen edCap0
      -- Seed 2 low-scoring deep hits first, query "a", mark both.
      edCap1 = quickFilesFound gCap ["zzzz/yyyy/xxxx/a1.txt", "zzzz/yyyy/xxxx/a2.txt"]
                 (quickOpenSeed gCap "/w/proj" edCap0)
      edCap2 = pressE (KCtrlChar 'a') (pressE (KArrow DDown noMods) (pressE (KChar 'a') edCap1))
      -- Now stream 260 short top-scoring hits ("a1000" .. "a1259") that displace both old hits past 256.
      better = [ T.pack ("a" ++ show (1000 + k)) | k <- [0 :: Int .. 259] ]
      edCap3 = quickFilesFound gCap better edCap2
  check "marks invariant: search batch pushing marked hits past 256 drops invisible marks"
    (S.size (marksOf edCap2) == 2 && S.null (marksOf edCap3))
  -- 3. Toggling hidden files drops marks on hidden files (and collapses if 1 left).
  let edHid = pressE (KChar '.') ed0 -- now .hidden is visible
      edHidAll = pressE (KCtrlChar 'a') edHid
      edHidOff = pressE (KChar '.') edHidAll
  check "marks invariant: toggling hidden files off drops hidden mark and keeps visible marks"
    (S.member "/w/proj/.hidden" (marksOf edHidAll)
     && not (S.member "/w/proj/.hidden" (marksOf edHidOff))
     && S.size (marksOf edHidOff) == 5)
  -- When only 1 visible + 1 hidden are marked, hiding collapses onto the 1 visible file.
  let dvHid = case edDirView edHid of Just dv -> dv; Nothing -> DV.newDirView "/w/proj" True
      idxHidden = maybe 0 id (Seq.findIndexL ((== "/w/proj/.hidden") . dePath) (DV.dvShown dvHid))
      idxMain   = maybe 0 id (Seq.findIndexL ((== "/w/proj/main.hs") . dePath) (DV.dvShown dvHid))
      dvTwo = DV.dvToggleMark idxHidden (DV.dvSetSel idxMain dvHid)
      dvCollapsed = DV.dvToggleHidden dvTwo
  check "marks invariant: hiding collapses 1 hidden + 1 visible mark onto the visible tile"
    (S.size (dvMarks dvTwo) == 2
     && S.null (dvMarks dvCollapsed)
     && fmap (T.unpack . deName) (DV.dvSelected dvCollapsed) == Just "main.hs"
     && isNothing (dvAnchor dvCollapsed))
  -- 4. Opening search clears marks; closing search clears marks; navigation clears marks.
  let edAll = pressE (KCtrlChar 'a') ed0
      (edOpenSrch, _) = press (KChar '/') edAll
      (edNavUp, _) = press KBackspace edAll
  check "marks invariant: opening search clears marks"
    (not (S.null (marksOf edAll)) && S.null (marksOf edOpenSrch))
  check "marks invariant: navigating to another folder clears marks"
    (S.null (marksOf edNavUp))
  -- 5. Single-mark collapse on Shift+arrow shrinking back to 1 and Ctrl+A on 1-file folder.
  let edSelMain = clickFull (clickMod MBLeft noMods (tileCell ed0 3)) ed0
      edShift2 = pressE (KArrow DRight shiftM) edSelMain -- main.hs, photo.JPG
      edShift1 = pressE (KArrow DLeft shiftM) edShift2   -- back to just main.hs
  check "marks invariant: Shift+arrow shrinking to 1 collapses marks and resets anchor"
    (S.size (marksOf edShift2) == 2
     && S.null (marksOf edShift1) && selName edShift1 == Just "main.hs"
     && isNothing (edDirView edShift1 >>= dvAnchor))
  let edOneFile = openAt "/w/one" [("/w/one/solo.txt", False, Just 5)] gfxEd
      edOneAll = pressE (KCtrlChar 'a') edOneFile
  check "marks invariant: Ctrl+A on 1-item folder collapses marks and focuses that item"
    (S.null (marksOf edOneAll) && selName edOneAll == Just "solo.txt")
  -- 6. F2 Rename refused with >= 2 marked.
  let edF2 = pressE (KFn 2 noMods) edShift2
  check "marks invariant: F2 Rename refused with >= 2 marked"
    (isNothing (edDialog edF2) && "single" `isInfixOf` T.unpack (edStatus edF2))

-- | Item 4(a),(b),(c): generation counter, guarded reveal, reload unloaded folder view on switch.
listingOrderAndRevealTests :: (String -> Bool -> IO ()) -> IO ()
listingOrderAndRevealTests check = do
  -- 4(a): generation counter per path.
  let gm1 = M.fromList [("/w/a", 3), ("/w/b", 2)]
  check "listing gen: latest generation accepted, older stale generation dropped"
    (dirListGenCurrent "/w/a" 3 gm1
     && not (dirListGenCurrent "/w/a" 2 gm1)
     && not (dirListGenCurrent "/w/a" 1 gm1)
     && dirListGenCurrent "/w/b" 2 gm1
     && not (dirListGenCurrent "/w/c" 1 gm1))
  -- Sync refresh bumps gen for /w/a to 4, invalidating in-flight gen 3.
  let gm2 = M.insert "/w/a" 4 gm1
  check "listing gen: sync refresh invalidates older in-flight generation"
    (not (dirListGenCurrent "/w/a" 3 gm2) && dirListGenCurrent "/w/a" 4 gm2)
  -- 4(b): reveal guarded by explorer selection at request time.
  let edExp0 = explorerStart "/w/proj" listing gfxEd
      (edV0, _) = openFolderView "/w/proj/docs" edExp0
      expSel0 = edExplorer edV0 >>= fmap fnPath . selectedNode
      edExpMoved = case edExplorer edV0 of
        Just br -> edV0 { edExplorer = Just (Br.moveSel 2 br) }
        Nothing -> edV0
      (edVOther, _) = dirViewGo "/w/proj/src" Nothing edV0
  check "listing reveal: reveals when explorer selection unchanged and dir active"
    (shouldRevealAfterList (Just expSel0) "/w/proj/docs" edV0)
  check "listing reveal: skips reveal when user moved explorer selection"
    (not (shouldRevealAfterList (Just expSel0) "/w/proj/docs" edExpMoved))
  check "listing reveal: skips reveal when reveal was False (Nothing)"
    (not (shouldRevealAfterList Nothing "/w/proj/docs" edV0))
  check "listing reveal: skips reveal when folder view moved to another folder"
    (not (shouldRevealAfterList (Just expSel0) "/w/proj/docs" edVOther))
  -- 4(c): switching to an unloaded folder view (dvLoaded == False) re-emits EffDirViewList.
  let (edA, _) = openFolderView "/w/a" gfxEd -- dvLoaded == False
      (edB, _) = openFolderView "/w/b" edA   -- A is now parked in edBefore with dvLoaded == False
      (_, effSwitchOpen) = openFolderView "/w/a" edB
      (_, effSwitchWin)  = runAction (MASwitchFile 0) edB
      (_, effSwitchPrev) = runAction MAPrevFile edB
      (_, effCloseB)     = runAction MACloseFile edB
      edALoaded = dirViewLoaded "/w/a" [("/w/a/x.txt", False, Just 1)] edB
      (_, effAlreadyLoaded) = runAction (MASwitchFile 0) edALoaded
  let isListA effs = case effs of [EffDirViewList "/w/a" False] -> True; _ -> False
  check "listing reload-on-switch: switching to unloaded folder view emits EffDirViewList"
    (isListA effSwitchOpen && isListA effSwitchWin && isListA effSwitchPrev && isListA effCloseB)
  check "listing reload-on-switch: switching to already-loaded folder view emits nothing"
    (null effAlreadyLoaded)

-- | Item 7: multi-open cap (maxDirMultiOpen = 20), EffOpenMany, Esc cancels queue.
multiOpenTests :: (String -> Bool -> IO ()) -> IO ()
multiOpenTests check = do
  let mkFiles n = [ ("/w/many/f" ++ show (100 + k) ++ ".txt", False, Just 10) | k <- [1 .. n] ]
      ed20 = pressE (KCtrlChar 'a') (openAt "/w/many" (mkFiles 20) gfxEd)
      ed21 = pressE (KCtrlChar 'a') (openAt "/w/many" (mkFiles 21) gfxEd)
      (_, eff20) = press KEnter ed20
      (ed21After, eff21) = press KEnter ed21
      st21 = T.unpack (edStatus ed21After)
  check "multi-open: 20 files emits EffOpenMany with all 20 paths"
    (case eff20 of
       [EffOpenMany ps] -> length ps == 20 && head ps == "/w/many/f101.txt" && last ps == "/w/many/f120.txt"
       _ -> False)
  check "multi-open: > 20 files refused with count and limit in status, no effects"
    (null eff21 && "21" `isInfixOf` st21 && show maxDirMultiOpen `isInfixOf` st21)
  let edLoad = beginLoading "big.png" gfxEd
      (_, effEsc) = update KEsc edLoad
  check "multi-open: Esc while loading emits EffCancelOpenQueue"
    (case effEsc of [EffCancelOpenQueue] -> True; _ -> False)

-- | Item 10 & 11: cross-platform path prefix helper and ancestorDirs.
pathHelperTests :: (String -> Bool -> IO ()) -> IO ()
pathHelperTests check = do
  check "path helpers: isUnderDir checks strict containment without sibling false positives"
    (Br.isUnderDir "/w/proj" "/w/proj/a.hs"
     && Br.isUnderDir "/w/proj/" "/w/proj/sub/a.hs"
     && not (Br.isUnderDir "/w/proj" "/w/proj")
     && not (Br.isUnderDir "/w/proj" "/w/proj/")
     && not (Br.isUnderDir "/w/proj" "/w/proj2/a.hs")
     && Br.isUnderDir "/" "/tmp"
     && not (Br.isUnderDir "/" "/"))
  check "path helpers: ancestorDirs lists strict ancestors shallowest first"
    (Br.ancestorDirs "/w/proj" "/w/proj/a.hs" == []
     && Br.ancestorDirs "/w/proj" "/w/proj/sub/deep/a.hs" == ["/w/proj/sub", "/w/proj/sub/deep"])

-- | Item 9(a): real filesystem test for symlink-safe deleteOnePath under
-- ~/.cache/cmedit-work/dirview3/.
symlinkDeleteFsTests :: (String -> Bool -> IO ()) -> IO ()
symlinkDeleteFsTests check = do
  home <- getHomeDirectory
  let scratch = home </> ".cache" </> "cmedit-work" </> "dirview3" </> "test-sym-delete"
  removePathForcibly scratch
  createDirectoryIfMissing True scratch
  (do
    let targetDir  = scratch </> "target_dir"
        keepFile   = targetDir </> "keep.txt"
        linkToDir  = scratch </> "link_to_dir"
        targetFile = scratch </> "target_file.txt"
        linkToFile = scratch </> "link_to_file"
        brokenLink = scratch </> "broken_link"
        plainFile  = scratch </> "plain.txt"
        plainDir   = scratch </> "plain_dir"
    createDirectoryIfMissing True targetDir
    writeFile keepFile "must survive"
    createDirectoryLink targetDir linkToDir
    writeFile targetFile "must survive too"
    createFileLink targetFile linkToFile
    createFileLink (scratch </> "does_not_exist") brokenLink
    writeFile plainFile "delete me"
    createDirectoryIfMissing True plainDir
    writeFile (plainDir </> "inside.txt") "delete me too"

    rDirLink <- deleteOnePath linkToDir
    dirLinkGone <- not <$> catchFalse (pathIsSymbolicLink linkToDir)
    targetDirOk <- doesDirectoryExist targetDir
    keepFileOk  <- doesFileExist keepFile
    check "delete symlink: symlink to dir is unlinked without touching target dir or contents"
      (rDirLink == DelOk && dirLinkGone && targetDirOk && keepFileOk)

    rFileLink <- deleteOnePath linkToFile
    fileLinkGone <- not <$> catchFalse (pathIsSymbolicLink linkToFile)
    targetFileOk <- doesFileExist targetFile
    check "delete symlink: symlink to file is unlinked without touching target file"
      (rFileLink == DelOk && fileLinkGone && targetFileOk)

    rBroken <- deleteOnePath brokenLink
    brokenGone <- not <$> catchFalse (pathIsSymbolicLink brokenLink)
    check "delete symlink: broken symlink is unlinked cleanly"
      (rBroken == DelOk && brokenGone)

    rMissing <- deleteOnePath (scratch </> "never_existed")
    check "delete missing: nonexistent path returns DelMissing"
      (rMissing == DelMissing)

    rPlain <- deleteOnePath plainFile
    plainGone <- not <$> doesFileExist plainFile
    rPlainDir <- deleteOnePath plainDir
    plainDirGone <- not <$> doesDirectoryExist plainDir
    check "delete regular: regular file and real directory are removed"
      (rPlain == DelOk && plainGone && rPlainDir == DelOk && plainDirGone)
   ) `finally` removePathForcibly scratch
  where
    catchFalse act = fmap (either (\(_ :: SomeException) -> False) id) (try act)
