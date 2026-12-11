{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the folder view's sort orders, details list and status
-- totals (plan 0050, section 4b): natural order, every key and direction,
-- folders first, the selection and marks across a re-sort, the details
-- geometry (rows, columns at several widths, header hits, wide names), the
-- keys, menus and header clicks through the hub, the status line and the
-- config keys.
--
-- Spec.hs calls 'dirSortSpec' with its own @check@.
module DirSortSpec (dirSortSpec) where

import qualified Data.Array as A
import Data.List (isInfixOf, nub, sortBy)
import Data.Maybe (isJust, mapMaybe)
import qualified Data.Sequence as Seq
import qualified Data.Set as S
import qualified Data.Text as T
import Data.Time.Calendar (fromGregorian)
import Data.Time.Clock (UTCTime(..), secondsToDiffTime)

import Cmedit.ConfigFile (Config(..), FolderLayout(..), FolderSort(..), defaultConfig, parseConfigText, updateConfigText)
import Cmedit.DirView (DetailCol(..), Grid(..), ListItem(..))
import qualified Cmedit.DirView as DV
import Cmedit.Editor
import Cmedit.EditorEdit (dirViewStatus, settingsSpec)
import Cmedit.EditorState (CtxEntry(..), CtxAction(..), nEditingSettings, hintItems, Hint(..), scrollBarInfo)
import Cmedit.Menu (MenuEntry(..), MenuAction(..), MenuState(..), mnemonicChar)
import Cmedit.Render (Screen(..), renderEditor, dirPixelLabel)
import Cmedit.FineFont (fineCovers)
import Cmedit.Search (SField(..))
import Cmedit.Types

takeFileName' :: FilePath -> FilePath
takeFileName' = reverse . takeWhile (/= '/') . reverse

dirSortSpec :: (String -> Bool -> IO ()) -> IO ()
dirSortSpec check = do
  naturalTests check
  sortTests check
  geometryTests check
  hubTests check
  statusTests check
  configTests check

-- 2026-12-10 at the given hour (UTC).
at :: Integer -> Int -> UTCTime
at day h = UTCTime (fromGregorian 2026 12 (fromIntegral day)) (secondsToDiffTime (fromIntegral (h * 3600)))

-- proj: two folders, five files with sizes and dates.
items :: [ListItem]
items =
  [ ListItem "/w/proj/src" True Nothing (Just (at 1 9)) 0
  , ListItem "/w/proj/Docs" True Nothing (Just (at 9 9)) 0
  , ListItem "/w/proj/file10.txt" False (Just 300) (Just (at 5 9)) 0
  , ListItem "/w/proj/file2.txt" False (Just 50) (Just (at 10 8)) 0
  , ListItem "/w/proj/b.md" False (Just 7000) (Just (at 3 9)) 0
  , ListItem "/w/proj/a.png" False (Just 900000) (Just (at 2 9)) 0
  , ListItem "/w/proj/.hidden" False (Just 1) (Just (at 4 9)) 0
  ]

loadedWith :: (DV.DirView -> DV.DirView) -> DV.DirView
loadedWith f = DV.dirLoadedItems "/w/proj" (Just (fromGregorian 2026 12 10)) items (f (DV.newDirView "/w/proj" False))

names :: DV.DirView -> [String]
names dv = [ T.unpack (deName e) | e <- foldr (:) [] (DV.dvShown dv) ]

naturalTests :: (String -> Bool -> IO ()) -> IO ()
naturalTests check = do
  let nc = DV.naturalCompare
  check "natural: file2 before file10" (nc "file2" "file10" == LT)
  check "natural: case-insensitive" (nc "Apple" "banana" == LT && nc "apple" "Banana" == LT)
  check "natural: equal-valued runs fall back to the exact name (total order)"
    (nc "a01" "a1" /= EQ && nc "a1" "a01" == compare EQ (nc "a01" "a1"))
  check "natural: a name is its own equal only" (nc "x" "x" == EQ && nc "X" "x" /= EQ)
  check "natural: long digit runs compare by value, not overflow"
    (nc "v99999999999999999999" "v100000000000000000000" == LT)
  check "natural: digits before letters" (nc "a1" "ab" == LT)
  let ws = ["img12", "img1", "IMG3", "img02", "img2", "readme"]
      sorted = sortBy nc ws
  check "natural: a list" (sorted == ["img1", "img02", "img2", "IMG3", "img12", "readme"])

sortTests :: (String -> Bool -> IO ()) -> IO ()
sortTests check = do
  let byName = loadedWith id
  check "sort: name, natural, folders first, parent first"
    (names byName == ["..", "Docs", "src", "a.png", "b.md", "file2.txt", "file10.txt"])
  check "sort: name descending keeps folders first and the parent first"
    (names (DV.dvSortWith FolderSortName True byName) == ["..", "src", "Docs", "file10.txt", "file2.txt", "b.md", "a.png"])
  check "sort: folders mixed in when folders-first is off"
    (names (DV.dvToggleDirsFirst byName) == ["..", "a.png", "b.md", "Docs", "file2.txt", "file10.txt", "src"])
  check "sort: date ascending (oldest first)"
    (names (DV.dvSortWith FolderSortDate False byName) == ["..", "src", "Docs", "a.png", "b.md", "file10.txt", "file2.txt"])
  check "sort: date descending (newest first)"
    (names (DV.dvSortWith FolderSortDate True byName) == ["..", "Docs", "src", "file2.txt", "file10.txt", "b.md", "a.png"])
  check "sort: size descending (largest first), folders first"
    (names (DV.dvSortWith FolderSortSize True byName) == ["..", "src", "Docs", "a.png", "b.md", "file10.txt", "file2.txt"])
  check "sort: size ascending, folders mixed in count as smallest"
    (names (DV.dvSortWith FolderSortSize False (DV.dvToggleDirsFirst byName))
       == ["..", "Docs", "src", "file2.txt", "file10.txt", "b.md", "a.png"])
  check "sort: type is the kind (Image, Markdown, Text), then the name"
    (names (DV.dvSortWith FolderSortType False byName) == ["..", "Docs", "src", "a.png", "b.md", "file2.txt", "file10.txt"])
  check "sort: type descending"
    (names (DV.dvSortWith FolderSortType True byName) == ["..", "src", "Docs", "file10.txt", "file2.txt", "b.md", "a.png"])
  -- the Type column's order: the kind's label, then the extension, then the
  -- name (by extension alone .log would come before .png and .txt, and
  -- z.jpg would sort after a.png by name)
  let typed = DV.dirLoadedItems "/w/t" Nothing
                [ ListItem ("/w/t/" ++ n) False (Just 1) Nothing 0
                | n <- ["notes.txt", "run.log", "a.png", "z.jpg", "b.jpg", "Makefile"] ]
                (DV.dvSortWith FolderSortType False (DV.newDirView "/w/t" False))
  check "sort: type groups by kind label, then extension, then name"
    (names typed == ["..", "Makefile", "b.jpg", "z.jpg", "a.png", "run.log", "notes.txt"])
  check "sort: a listing lands in the view's order"
    (names (loadedWith (DV.dvSortWith FolderSortSize True)) == names (DV.dvSortWith FolderSortSize True byName))
  check "sort: picking another order starts in its natural direction"
    (dvSortDesc (DV.dvSortBy' FolderSortDate byName) && dvSortDesc (DV.dvSortBy' FolderSortSize byName)
     && not (dvSortDesc (DV.dvSortBy' FolderSortType byName)))
  check "sort: picking the order in use reverses it"
    (dvSortDesc (DV.dvSortBy' FolderSortName byName)
     && not (dvSortDesc (DV.dvSortBy' FolderSortDate (DV.dvSortBy' FolderSortDate byName))))
  check "sort: Alt+S cycles name, date, size, type, name"
    (map dvSortBy (take 5 (iterate DV.dvCycleSort byName))
       == [FolderSortName, FolderSortDate, FolderSortSize, FolderSortType, FolderSortName])
  check "sort: reverse flips only the direction"
    (let d = DV.dvReverseSort (DV.dvSortWith FolderSortDate True byName) in dvSortBy d == FolderSortDate && not (dvSortDesc d))
  -- the selection and the marks stay on their entries
  let sel = DV.dvSelectPath "/w/proj/b.md" byName
      resorted = DV.dvSortWith FolderSortDate True sel
  check "sort: the selection stays on its entry"
    (fmap deName (DV.dvSelected resorted) == Just "b.md" && dvSel resorted /= dvSel sel)
  let marked = DV.dvToggleMark 6 (DV.dvToggleMark 3 byName)
      remarked = DV.dvSortWith FolderSortDate True marked
  check "sort: marks are kept by path"
    (S.size (dvMarks marked) == 2 && dvMarks remarked == dvMarks marked
     && map deName (DV.dvMarkedEntries remarked) == ["file10.txt", "a.png"])
  check "sort: the range anchor follows its entry"
    (let a0 = dvAnchor marked >>= \a -> fmap dePath (Seq.lookup a (DV.dvShown marked))
         a1 = dvAnchor remarked >>= \a -> fmap dePath (Seq.lookup a (DV.dvShown remarked))
     in isJust a0 && a0 == a1)
  check "sort: hidden files sort with the rest when shown"
    (take 3 (drop 3 (names (DV.dvToggleHidden (DV.dvSortWith FolderSortDate True byName)))) == ["file2.txt", "file10.txt", ".hidden"])
  -- a refresh with new dates re-sorts and keeps the selection
  let sel2 = DV.dvSelectPath "/w/proj/a.png" (DV.dvSortWith FolderSortDate True byName)
      newer = [ if liPath i == "/w/proj/a.png" then i { liMtime = Just (at 10 12) } else i | i <- items ]
      refreshed = DV.dirLoadedItems "/w/proj" Nothing newer sel2
  check "sort: a refresh puts a touched file first by date and keeps it selected"
    (take 4 (names refreshed) == ["..", "Docs", "src", "a.png"] && fmap deName (DV.dvSelected refreshed) == Just "a.png")
  -- a folder too big keeps its first entries by name, then sorts them
  let big = [ ListItem ("/b/f" ++ show k) False (Just (fromIntegral k)) Nothing 0 | k <- [1 .. DV.maxDirEntries + 5 :: Int] ]
      bdv = DV.dirLoadedItems "/b" Nothing big (DV.dvSortWith FolderSortSize True (DV.newDirView "/b" False))
  check "sort: a truncated folder keeps the same entries in any order"
    (dvTruncated bdv && Seq.length (dvEntries bdv) == DV.maxDirEntries + 1)
  -- search hits keep their relevance order
  let srch = DV.dvSearchFiles 1 ["zeta.txt", "alpha.txt"] (DV.dvSearchEdit (const (mkFieldT "a")) (DV.dvSearchStart 1 byName))
      srch' = DV.dvSortWith FolderSortName True srch
  check "sort: search hits are not re-sorted" (names srch' == names srch && not (null (names srch)))

mkFieldT :: T.Text -> SField
mkFieldT t = SField t (T.length t)

geometryTests :: (String -> Bool -> IO ()) -> IO ()
geometryTests check = do
  let dv = DV.dvSetLayout FolderDetails (loadedWith id)
      g = DV.gridFor dv (1, 30, 90, 30) (Just (10, 20))
  check "details: one column, one row per entry, under a header row"
    (grCols g == 1 && grTileH g == 1 && grTop g == 1 + DV.headerRows + 1 && grRows g == 30 - DV.headerRows - 1
     && grDetails g && DV.detailsHeaderRow g == grTop g - 1)
  check "details: a row is the whole width and its icon two cells by one"
    (DV.tileRect g 0 2 == Just (grTop g + 2, 30, 90, 1) && DV.iconRect g (grTop g + 2, 30, 90, 1) == (grTop g + 2, 31, 2, 1))
  check "details: hit-testing by row"
    (DV.tileAt g 0 7 (grTop g + 3, 60) == Just 3 && DV.tileAt g 2 7 (grTop g + 3, 60) == Just 5
     && DV.tileAt g 0 7 (grTop g - 1, 60) == Nothing && DV.tileAt g 0 7 (grTop g + 9, 60) == Nothing)
  check "details: zoom does nothing" (DV.dvZoomBy 1 dv == dv)
  check "details: the grid's zoom still applies there" (dvZoom (DV.dvZoomBy 1 (loadedWith id)) == dvZoom (loadedWith id) + 1)
  let cols w = [ c | (c, _, _) <- DV.detailCols False 0 w ]
  check "details: wide rows show every column" (cols 120 == [ColName, ColSize, ColDate, ColType])
  check "details: narrower rows drop type, then modified, then size"
    (cols 50 == [ColName, ColSize, ColDate] && cols 40 == [ColName, ColSize] && cols 25 == [ColName] && cols 6 == [ColName])
  check "details: the name keeps at least 14 cells while other columns show"
    (all (\w -> case DV.detailCols False 0 w of
                   ((ColName, _, nw) : rest) -> null rest || nw >= 14
                   _ -> False) [10 .. 200])
  check "details: columns never overlap and stay inside the row"
    (all (\w -> let cs = DV.detailCols False 0 w
                    ends = [ c + cw | (_, c, cw) <- cs ]
                in and (zipWith (\(_, _, _) (e, (_, c', _)) -> e + 2 <= c') cs (zip ends (drop 1 cs)))
                   && (w < 6 || all (<= w) ends)) [6 .. 200])
  check "details: a sliver of an area has no columns; every column stays inside it"
    (all (\w -> null (DV.detailCols False 0 w)) [0 .. 5]
     && all (\(srch, w) -> all (\(_, c, cw) -> c >= 7 && cw >= 1 && c + cw <= 7 + w) (DV.detailCols srch 7 w))
            [ (srch, w) | srch <- [False, True], w <- [0 .. 60] ])
  check "details: the icon stays inside a narrow row and has no picture there"
    (let gn w = DV.gridFor dv (1, 30, w, 30) (Just (10, 20))
         inside w = let g' = gn w; box = (grTop g', 30, grTileW g', 1); (_, ic, iw, _) = DV.iconRect g' box
                    in ic >= 30 && ic + iw <= 30 + max 1 w
     in all inside [1 .. 8] && not (DV.iconFits (gn 2) (grTop (gn 2), 30, 2, 1)) && DV.iconFits (gn 3) (grTop (gn 3), 30, 3, 1))
  check "details: search hits show their folder and type, no size or date"
    ([ c | (c, _, _) <- DV.detailCols True 0 120 ] == [ColName, ColFolder, ColType])
  let cs = DV.detailCols False 0 120
      colAt k = head [ c | (k', c, _) <- cs, k' == k ]
  check "details: a header click finds its column (and the cells around it)"
    (DV.detailColAt cs (colAt ColSize) == Just ColSize && DV.detailColAt cs (colAt ColDate - 1) == Just ColDate
     && DV.detailColAt cs 4 == Just ColName && DV.detailColAt cs 0 == Nothing)
  check "details: column headers sort by their order; the folder column does not"
    (mapMaybe DV.colSort [ColName, ColSize, ColDate, ColType, ColFolder] == [FolderSortName, FolderSortSize, FolderSortDate, FolderSortType])
  -- cells
  let e name = head [ x | x <- foldr (:) [] (DV.dvShown dv), deName x == name ]
  check "details: size is human-readable, a folder's blank"
    (DV.detailCell dv ColSize (e "b.md") == "6.8 KB" && DV.detailCell dv ColSize (e "src") == "" && DV.detailCell dv ColSize (e "..") == "")
  check "details: today shows the time, older the date"
    (DV.detailCell dv ColDate (e "file2.txt") == "08:00" && DV.detailCell dv ColDate (e "b.md") == "2026-12-03")
  check "details: the date is the local one at the entry's offset"
    (DV.fmtModified Nothing 600 (at 3 20) == "2026-12-04" && DV.fmtModifiedFull (-60) (at 3 0) == "2026-12-02 23:00")
  check "details: type is the kind" (DV.detailCell dv ColType (e "a.png") == "Image" && DV.detailCell dv ColType (e "..") == "")
  check "details: wide names are cut in cells with an ellipsis"
    (DV.ellipsizeCells 7 "日本語のファイル.txt" == "日本語\x2026" && DV.ellipsizeCells 20 "short" == "short"
     && DV.ellipsizeCells 1 "abc" == "\x2026" && DV.ellipsizeCells 0 "abc" == "")

-- An editor on a pixel terminal with a known cell size, the folder view open.
-- (a terminal that answered the kitty keyboard query, so Ctrl+1 and Ctrl+2
-- arrive and their hints and menu labels show)
gfxEd :: Editor
gfxEd = (setCellPx (10, 20) (setGfxCaps True False False (newEditor (40, 120) defaultConfig))) { edKittyKeys = True }

withView :: Editor
withView = let (ed1, _) = openFolderView "/w/proj" gfxEd in dirViewListed "/w/proj" (Just (fromGregorian 2026 12 10)) items ed1

press :: Key -> Editor -> Editor
press k = fst . update k

dvOf :: Editor -> DV.DirView
dvOf ed = maybe (error "no folder view") id (edDirView ed)

selName :: Editor -> Maybe T.Text
selName = fmap deName . DV.dvSelected . dvOf

screenText :: Editor -> [String]
screenText ed = let sc = renderEditor ed in [ [ cellChar (scrCells sc A.! (r * scrW sc + c)) | c <- [0 .. scrW sc - 1] ] | r <- [0 .. scrH sc - 1] ]

hubTests :: (String -> Bool -> IO ()) -> IO ()
hubTests check = do
  let det = press (KCtrlChar '2') withView
  check "keys: Ctrl+2 shows the details list, Ctrl+1 the grid"
    (DV.dvDetails (dvOf det) && not (DV.dvDetails (dvOf (press (KCtrlChar '1') det))))
  check "keys: Down moves one row in the details list" (dvSel (dvOf (press (KArrow DDown noMods) det)) == 1)
  let g = dirGrid det (dvOf det)
  check "keys: PgDn moves a page of rows"
    (dvSel (dvOf (press (KPageDown noMods) det)) == min 6 (grRows g))
  check "keys: End and Home" (dvSel (dvOf (press (KEnd noMods) det)) == 6 && dvSel (dvOf (press (KHome noMods) (press (KEnd noMods) det))) == 0)
  check "keys: type-ahead in the details list" (selName (press (KChar 'f') det) == Just "file2.txt")
  check "keys: Shift+Down marks a range"
    (DV.dvMarkCount (dvOf (press (KArrow DDown shiftOnly') (press (KArrow DDown shiftOnly') (press (KArrow DDown noMods) det)))) == 3)
  check "keys: Alt+S is the next order and says so"
    (let e = press (KAltChar 's') withView in dvSortBy (dvOf e) == FolderSortDate && "Sorted by date modified, newest first" `T.isPrefixOf` edStatus e)
  check "keys: Alt+Shift+S reverses"
    (dvSortDesc (dvOf (press (KAltChar 'S') withView)))
  check "keys: zoom keys leave the details list alone" (dvZoom (dvOf (press (KChar '+') det)) == dvZoom (dvOf det))
  -- the header row
  let hr = DV.detailsHeaderRow g
      cs = DV.detailColsFor (dvOf det) g
      colAt k = head [ c | (k', c, _) <- cs, k' == k ]
      clickAt (r, c) = press (KMouse (MouseEvent MBLeft c r False False noMods 1 Nothing))
                     . press (KMouse (MouseEvent MBLeft c r True False noMods 1 Nothing))
      bySize = clickAt (hr, colAt ColSize + 1) det
  check "mouse: a header click sorts by its column, in its natural direction"
    (dvSortBy (dvOf bySize) == FolderSortSize && dvSortDesc (dvOf bySize))
  check "mouse: a second click reverses" (not (dvSortDesc (dvOf (clickAt (hr, colAt ColSize + 1) bySize))))
  check "mouse: a row click selects its entry" (selName (clickAt (grTop g + 3, colAt ColName + 1) det) == Just "a.png")
  check "mouse: a double click on a folder row goes in"
    (let r = grTop g + 1; c = colAt ColName + 1
         ed1 = clickAt (r, c) det
         (ed2, effs) = update (KMouse (MouseEvent MBLeft c r True False noMods 2 Nothing)) ed1
     in fmap dvPath (edDirView ed2) == Just "/w/proj/Docs" && any (\case EffDirViewList {} -> True; _ -> False) effs)
  check "mouse: Ctrl+click marks rows"
    (let c = colAt ColName + 1
         ctrl = noMods { modCtrl = True }
         ed1 = clickAt (grTop g + 4, c) det
         ed2 = press (KMouse (MouseEvent MBLeft c (grTop g + 5) False False ctrl 1 Nothing))
                 (press (KMouse (MouseEvent MBLeft c (grTop g + 5) True False ctrl 1 Nothing)) ed1)
     in DV.dvMarkCount (dvOf ed2) == 2)
  check "render: the header row names the columns, the order's arrow on its own"
    (let row = screenText det !! hr in "Name \x2191" `isInfixOf` row && "Size" `isInfixOf` row && "Modified" `isInfixOf` row && "Type" `isInfixOf` row)
  check "render: a row shows its size, date and type"
    (any (\r -> "b.md" `isInfixOf` r && "6.8 KB" `isInfixOf` r && "2026-12-03" `isInfixOf` r && "Markdown" `isInfixOf` r) (screenText det))
  check "render: details names are terminal text, never Fine pictures"
    (all (\e -> not (dirPixelLabel det (dvOf det) e)) (foldr (:) [] (DV.dvShown (dvOf det))))
  check "scroll bar: a long details list has a bar"
    (let many = [ ListItem ("/w/proj/f" ++ show k) False (Just 1) Nothing 0 | k <- [1 .. 200 :: Int] ]
         e = dirViewListed "/w/proj" Nothing many det
     in isJust (scrollBarInfo e))
  -- menus
  let labels es = [ (T.unpack l, T.unpack h) | CtxItem l h _ <- es ]
  check "menus: the folder's context menu offers the layout and the orders"
    (let ls = labels (dirCtxEntries det (dvOf det) False)
     in ("Grid View", "Ctrl+1") `elem` ls && ("Sort by Name", "\x2191") `elem` ls && ("Sort by Size", "") `elem` ls
        && ("Folders First", "on") `elem` ls)
  check "menus: the grid's context menu offers Details View"
    (("Details View", "Ctrl+2") `elem` labels (dirCtxEntries withView (dvOf withView) False))
  check "menus: a sort row of the context menu sorts"
    (let rows = [ a | CtxItem l _ (CxAction a) <- dirCtxEntries det (dvOf det) False, l == "Sort by Size" ]
         e = fst (runAction (head rows) det)
     in rows == [MAFolderSortSize] && dvSortBy (dvOf e) == FolderSortSize)
  let viewMenu e = entriesFor e 3
      viewActs e = [ a | MEItem _ _ a <- viewMenu e ]
  check "menus: the View menu has the folder view's rows only with one in front"
    (MAFolderLayout `elem` viewActs withView && MAFolderSortDate `elem` viewActs withView
     && MAFolderLayout `notElem` viewActs gfxEd && MAFolderSortReverse `notElem` viewActs gfxEd)
  check "menus: the View menu's mnemonics stay unique in the folder view"
    (let ms = [ c | MEItem l _ _ <- viewMenu withView, Just c <- [mnemonicChar l] ] in length ms == length (nub ms))
  check "menus: the order in use shows its direction; the layout row what it switches to"
    (let es = viewMenu det
     in [ h | MEItem _ h MAFolderSortName <- es ] == ["\x2191"] && [ h | MEItem _ h MAFolderSortDate <- es ] == [""]
        && [ h | MEItem _ h MAFolderLayout <- es ] == ["Ctrl+1"])
  check "menus: View > Sort by Date sorts newest first"
    (let e = fst (runAction MAFolderSortDate withView) in dvSortBy (dvOf e) == FolderSortDate && dvSortDesc (dvOf e))
  check "menus: the Fine face sets the sort arrows, so the empty-area menu stays a picture"
    (fineCovers "\x2191\x2193")
  check "menus: Folders First toggles"
    (not (dvDirsFirst (dvOf (fst (runAction MAFolderDirsFirst withView)))))
  check "menus: the layout row switches" (DV.dvDetails (dvOf (fst (runAction MAFolderLayout withView))))
  -- Ctrl+1 / Ctrl+2 only arrive under the kitty keyboard protocol: without
  -- it the hints and menu labels leave them out (review of section 4).
  let legacy = withView { edKittyKeys = False }
      legacyDet = det { edKittyKeys = False }
  check "hints: no ^1 / ^2 on a terminal that cannot send them"
    (let ks e = [ hintKey h | h <- hintItems e ] in "^2" `notElem` ks legacy && "^1" `notElem` ks legacyDet && "A+S" `elem` ks legacy)
  -- there the switch is a button for the mouse whose key still works
  let hintPressFor e lbl = [ p | h <- hintItems e, hintLabel h == lbl, Just p <- [hintPress h] ]
  check "hints: without the protocol, a Details button whose press switches to details"
    (case hintPressFor legacy "Details" of
       [p] -> DV.dvDetails (dvOf (fst (update p legacy)))
       _ -> False)
  check "hints: and a Grid button in details whose press switches back"
    (case hintPressFor legacyDet "Grid" of
       [p] -> not (DV.dvDetails (dvOf (fst (update p legacyDet))))
       _ -> False)
  check "menus: no Ctrl+1 / Ctrl+2 labels on such a terminal"
    (("Details View", "") `elem` labels (dirCtxEntries legacy (dvOf legacy) False)
     && [ h | MEItem _ h MAFolderLayout <- viewMenu legacyDet ] == [""])
  check "hints: A+S Sort hides while searching"
    (let typed = press (KChar 'a') (press (KChar '/') withView)
         unfocus v = v { dvSearch = fmap (\d -> d { DV.dsFocus = False }) (dvSearch v) }
         srch = typed { edDirView = fmap unfocus (edDirView typed) }
     in DV.dvSearching (dvOf srch) && "A+S" `notElem` [ hintKey h | h <- hintItems srch ])
  -- Alt+Shift+letter arrives as the capital on every terminal (legacy ESC +
  -- capital; kitty since 4b): the capital does what the letter does, except
  -- the folder view's own Alt+Shift+S.
  let txt = fst (update (KChar 'x') (newEditor (30, 100) defaultConfig))
      wrapOf = edWordWrap
  check "keys: Alt+Shift+Z toggles word wrap, as Alt+Z does"
    (wrapOf (press (KAltChar 'Z') txt) == wrapOf (press (KAltChar 'z') txt) && wrapOf (press (KAltChar 'Z') txt) /= wrapOf txt)
  check "keys: Alt+Shift+F opens the File menu, as Alt+F does"
    (let m = press (KAltChar 'F') txt in edFocus m == FMenu && msMenuIx (edMenu m) == msMenuIx (edMenu (press (KAltChar 'f') txt)))
  check "keys: Alt+Shift+S still reverses in the folder view; Alt+Shift+D is Alt+D"
    (dvSortDesc (dvOf (press (KAltChar 'S') withView)) /= dvSortDesc (dvOf withView)
     && edFocus (press (KAltChar 'V') withView) == edFocus (press (KAltChar 'v') withView))
  check "hints: the details list has Sort and Grid, no zoom"
    (let ks = [ hintKey h | h <- hintItems det ] in "A+S" `elem` ks && "^1" `elem` ks && "+" `notElem` ks)
  check "hints: the grid has Details and zoom"
    (let ks = [ hintKey h | h <- hintItems withView ] in "^2" `elem` ks && "+" `elem` ks)
  check "layout: switching keeps the first entry that showed on screen"
    (let many = [ ListItem ("/w/proj/f" ++ show k) False (Just 1) Nothing 0 | k <- [1 .. 300 :: Int] ]
         e0 = dirViewListed "/w/proj" Nothing many withView
         e1 = press (KEnd noMods) e0
         e2 = press (KCtrlChar '2') e1
         g2 = dirGrid e2 (dvOf e2)
     in dvSel (dvOf e2) >= dvTop (dvOf e2) && dvSel (dvOf e2) < dvTop (dvOf e2) + grRows g2)
  where
    shiftOnly' = noMods { modShift = True }

statusTests :: (String -> Bool -> IO ()) -> IO ()
statusTests check = do
  let dv = loadedWith id
      st = dirViewStatus
      one = DV.dvSelectPath "/w/proj/b.md" dv
  check "status: one file: kind, size, modified"
    ("Markdown document \xb7 6.8 KB \xb7 2026-12-03 09:00" `isInfixOf` st one)
  check "status: a folder: kind and date" ("Folder \xb7 2026-12-09 09:00" `isInfixOf` st (DV.dvSelectPath "/w/proj/Docs" dv))
  check "status: the parent tile: the folder's counts and bytes"
    ("2 folders, 4 files \xb7 886.0 KB" `isInfixOf` st dv)
  let files = DV.dvSelectRange 6 (DV.dvSetSel 5 dv)
  check "status: files marked: their count and total"
    ("2 selected \xb7 350 B" `isInfixOf` st files)
  let mixed = DV.dvSelectRange 4 (DV.dvSetSel 1 dv)
  check "status: folders counted, not walked"
    ("4 selected \xb7 885.7 KB + 2 folders" `isInfixOf` st mixed)
  check "status: only folders" ("2 folders selected" `isInfixOf` st (DV.dvSelectRange 2 (DV.dvSetSel 1 dv)))
  -- The totals are kept with the marks (review of section 4), never walked
  -- per frame: every way of marking leaves them equal to a fresh count.
  let fresh v = DV.dvMarkTotals (DV.withTotals v) == DV.dvMarkTotals v
      allM = DV.dvSelectAll dv
      ranged = DV.dvSelectRange 2 (DV.dvSetSel 6 dv)
      toggled = DV.dvToggleMark 5 (DV.dvToggleMark 3 (DV.dvToggleMark 6 dv))
      bigger = [ if liPath i == "/w/proj/a.png" then i { liSize = Just 1000 } else i | i <- items ]
      relisted = DV.dirLoadedItems "/w/proj" Nothing bigger allM
      gone = DV.dirLoadedItems "/w/proj" Nothing [ i | i <- items, liPath i /= "/w/proj/b.md" ] allM
  check "totals: kept with the marks (all, a range, toggles, clearing)"
    (all fresh [allM, ranged, toggled, DV.dvClearMarks allM, DV.dvToggleMark 5 toggled]
     && DV.mtCount (DV.dvMarkTotals allM) == 6 && DV.mtDirs (DV.dvMarkTotals allM) == 2
     && DV.mtBytes (DV.dvMarkTotals allM) == 300 + 50 + 7000 + 900000)
  check "totals: a re-list with new sizes or a file gone updates them"
    (fresh relisted && DV.mtBytes (DV.dvMarkTotals relisted) == 300 + 50 + 7000 + 1000
     && fresh gone && DV.mtCount (DV.dvMarkTotals gone) == 5)
  check "totals: a search clears them with the marks"
    (DV.dvMarkTotals (DV.dvSearchStart 1 allM) == DV.noMarkTotals)
  check "totals: the status line reads the kept totals"
    ("6 selected \xb7 886.0 KB + 2 folders" `isInfixOf` st allM)
  -- The range anchor is a path across re-lists (as across a re-sort).
  let anchored = DV.dvSelectRange 4 (DV.dvSetSel 3 dv)      -- anchor on row 3
      ancPath v = dvAnchor v >>= \a -> fmap dePath (Seq.lookup a (DV.dvShown v))
      withNew = DV.dirLoadedItems "/w/proj" Nothing (ListItem "/w/proj/0first.txt" False (Just 1) Nothing 0 : items) anchored
  check "anchor: a re-list that adds an entry before it keeps it on its entry"
    (isJust (ancPath anchored) && ancPath withNew == ancPath anchored)
  check "anchor: extending after the re-list runs from the same entry"
    (let ext = DV.dvSelectRange (dvSel withNew + 1) withNew
         markedNames = map deName (DV.dvMarkedEntries ext)
     in fmap (T.pack . takeFileName') (ancPath anchored) `elem` map Just markedNames && length markedNames == 3)
  check "status: still says FOLDER and the position" ("FOLDER" `isInfixOf` st dv && "1/7" `isInfixOf` st dv)
  let onB = withView { edDirView = Just (DV.dvSelectPath "/w/proj/b.md" (dvOf withView)) }
      rightOf e = fst (statusRightInfo e)
  check "status bar: the date shows beside a short message"
    ("2026-12-03 09:00" `isInfixOf` rightOf onB { edStatus = "Copied" })
  let longMsg = T.pack ("Copying \x201chuge.bin\x201d: 1.2 GB of 4.0 GB" ++ replicate 30 ' ' ++ "Esc to cancel")
  check "status bar: a long message (a copy's progress) keeps its room; the date goes"
    (let r = rightOf onB { edStatus = longMsg }
     in not ("2026-12-03" `isInfixOf` r) && "6.8 KB" `isInfixOf` r && "FOLDER" `isInfixOf` r)
  check "status bar: the view's own Folder note repeats the breadcrumbs: it is cut, the date stays"
    (let narrow = onB { edSize = (40, 70) }
     in "2026-12-03 09:00" `isInfixOf` rightOf narrow { edStatus = "Folder /w/proj" }
        && "2026-12-03 09:00" `isInfixOf` rightOf narrow { edStatus = "Folder /w/proj/" }
        && not ("2026-12-03" `isInfixOf` rightOf narrow { edStatus = "Folder /w/other" }))
  check "status: a sort says what it is now"
    (dirSortStatus (DV.dvSortWith FolderSortSize True dv) == "Sorted by size, largest first (folders first)"
     && dirSortStatus (DV.dvToggleDirsFirst (DV.dvSortWith FolderSortType False dv)) == "Sorted by type, A to Z")

configTests :: (String -> Bool -> IO ()) -> IO ()
configTests check = do
  let parse t = parseConfigText t defaultConfig
      (c1, w1) = parse "folder-layout = details\nfolder-sort = date\nfolder-sort-descending = on\nfolder-folders-first = off\n"
  check "config: defaults are the grid, by name, ascending, folders first"
    (cfgFolderLayout defaultConfig == FolderGrid && cfgFolderSort defaultConfig == FolderSortName
     && not (cfgFolderSortDesc defaultConfig) && cfgFolderDirsFirst defaultConfig)
  check "config: the four keys parse"
    (null w1 && cfgFolderLayout c1 == FolderDetails && cfgFolderSort c1 == FolderSortDate
     && cfgFolderSortDesc c1 && not (cfgFolderDirsFirst c1))
  check "config: size, type and bad values"
    (cfgFolderSort (fst (parse "folder-sort = size\n")) == FolderSortSize
     && cfgFolderSort (fst (parse "folder-sort = type\n")) == FolderSortType
     && not (null (snd (parse "folder-sort = colour\n"))) && not (null (snd (parse "folder-layout = tiles\n"))))
  check "config: written back and read again"
    (let c2 = fst (parse (updateConfigText c1 ""))
     in cfgFolderLayout c2 == FolderDetails && cfgFolderSort c2 == FolderSortDate
        && cfgFolderSortDesc c2 && not (cfgFolderDirsFirst c2))
  check "config: a new folder view takes them"
    (let ed = (newEditor (40, 120) defaultConfig) { edConfig = c1 }
         dv = newDirViewFor ed "/w/proj" False
     in DV.dvDetails dv && dvSortBy dv == FolderSortDate && dvSortDesc dv && not (dvDirsFirst dv))
  check "settings: four rows after Follow Terminal and git status, the lint rows after them"
    (nEditingSettings == 28 && [ l | (_, l, _, _, _) <- take 4 (drop 24 settingsSpec) ]
       == ["Folder view layout", "Folder view sort", "Folder view sort descending", "Folder view folders first"])
  let e0 = newEditor (40, 120) defaultConfig
  check "settings: the rows set the keys"
    (cfgFolderLayout (edConfig (applySettingRow 24 1 e0)) == FolderDetails
     && cfgFolderSort (edConfig (applySettingRow 25 2 e0)) == FolderSortSize
     && cfgFolderSortDesc (edConfig (applySettingRow 26 1 e0))
     && not (cfgFolderDirsFirst (edConfig (applySettingRow 27 0 e0))))
  check "settings: the rows read the config"
    (and [ ix c1 == v | ((_, _, _, ix, _), v) <- zip (take 4 (drop 24 settingsSpec)) [1, 1, 1, 0] ])
