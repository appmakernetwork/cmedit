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
import qualified Data.IntMap.Strict as IM
import Data.List (isInfixOf)
import Data.Maybe (isJust, isNothing)
import qualified Data.Sequence as Seq
import qualified Data.Text as T

import Cmedit.Caps (TermCaps(..), defaultCaps)
import Cmedit.ConfigFile (defaultConfig, Config(..), ThemeName(..))
import Cmedit.DirOverlay (DirDrv(..), newDirDrv, dirOverlay, padCentre, ctxMenuSpec, termRGB)
import Cmedit.FineFont (LabelLine(..), LabelSpec(..), MenuRow(..), MenuSpec(..), fitsPixelCap, renderLabel, renderMenu)
import Cmedit.DirView (Grid(..), Crumb(..), Header(..))
import qualified Cmedit.DirView as DV
import Cmedit.Editor
import Cmedit.EditorState (CtxMenu(..), CtxEntry(..), CtxAction(..), Layout(..), computeLayout)
import Cmedit.EditorTerm (openTermCtxMenu)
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
      crumbClick = pressE (KMouse (click MBLeft (loTextTop lo, loTextLeft lo + 1))) withView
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

guardTests :: (String -> Bool -> IO ()) -> IO ()
guardTests check = do
  let refused a = let (ed, effs) = runAction a withView
                  in null [ () | EffSaveTo {} <- effs ] && null [ () | EffSaveAs {} <- effs ] && isJust (edDirView ed)
  check "guards: save, undo, paste, line ops are refused (shortcuts too)"
    (all refused [MASave, MASaveAs, MAUndo, MAPaste, MASelectAll, MADuplicateLine]
     && not (edModified (pressE (KCtrlChar 'v') withView)))
  check "guards: the menus leave out what the view refuses"
    (let acts = [ a | mi <- [0 .. 6], MEItem _ _ a <- entriesFor withView mi ]
     in all (`notElem` acts) [MASave, MAUndo, MAPaste, MAReplace, MAGoToLine])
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
  check "ctx: Rename prompts for the tile's name"
    (maybe False (\d -> "main.hs" `T.isInfixOf` T.pack (show d)) (edDialog ed2))
  let (ed3, _) = runCtxActionFor CxDelete ed1
      (_, effs3) = update KEnter (pressE (KArrow DLeft noMods) ed3)
  check "ctx: Delete confirms and deletes the tile's file (not the explorer's)"
    (any (\case EffDeletePath "/w/proj/main.hs" -> True; _ -> False) effs3)
  let lo = computeLayout withView
      empty = pressE (KMouse (click MBRight (loTextTop lo + loTextHeight lo - 1, loTextLeft lo + 3))) withView
      labelsE = maybe [] (\cm -> [ l | CtxItem l _ _ <- cxEntries cm ]) (edCtxMenu empty)
  check "ctx: a right-click on the empty grid offers the folder's own menu"
    ("Refresh" `elem` labelsE && "Show Hidden Files" `elem` labelsE)
  let (ed4, _) = runCtxActionFor CxNew empty
      (_, effs4) = update KEnter (foldl (flip pressE) ed4 (map KChar "new.txt"))
  check "ctx: New in the folder's menu creates in the folder showing"
    (any (\case EffCreatePath "/w/proj/new.txt" -> True; _ -> False) effs4)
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
  check "render: under a menu the labels go back to cell text"
    ("main.hs" `isInfixOf` screenText (renderEditor (pressE (KFn 10 noMods) withView)))
  check "render: the counts line"
    ("2 folders, 3 files" `isInfixOf` txt)
  check "render: picture boxes are blank cells while pixels cover them"
    (dirOverlayActive withView && not (any (`elem` txt) ("\x25b0\x25a0" :: String)))
  let menuOpen = pressE (KFn 10 noMods) withView
  check "render: under a menu the pictures fall back to glyphs"
    (not (dirOverlayActive menuOpen) && any (`elem` screenText (renderEditor menuOpen)) ("\x25b0\x25a0\x25b2" :: String))
  check "render: a sixel terminal with no cell size shows glyphs (it could not place pixels)"
    (not (dirOverlayActive ((withView { edCellPx = Nothing }) { edGfxKitty = False })))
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
  check "ctx-gfx: folder-font = terminal falls back to cell context menu"
    (not (dirOverlayActive termFont) && not (dirPixelCtxMenu termFont)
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
  check "ctx-gfx: huge cell size falls back to cell menu"
    (not (dirPixelCtxMenu hugeCell) && not (dirOverlayActive hugeCell)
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
  check "ctx-gfx: explorer context menu next to folder view is not graphical"
    (isJust (edCtxMenu expCtx)
     && not (dirPixelCtxMenu expCtx)
     && not (dirOverlayActive expCtx)
     && isNothing (ctxMenuSpec expCtx True IM.empty Nothing)
     && '\9484' `elem` screenText (renderEditor expCtx))
  check "ctx-gfx: terminal panel context menu after folder menu is not graphical"
    (isJust (edCtxMenu termCtx)
     && not (dirPixelCtxMenu termCtx)
     && not (dirOverlayActive termCtx)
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
    let leftView = sixOk { edDirView = Nothing, edCtxMenu = Nothing }
    (outWipe, dmgWipe) <- dirOverlay dd sixCaps leftView True (const False) noEnc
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
      check "ctx-gfx: moving highlighted row changes MenuSpec"
        (sp1 /= sp2 && msRows sp1 /= msRows sp2)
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
