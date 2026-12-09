{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The graphical folder view (plan 0047): a directory shown in the text area
-- as a grid of tiles, each an icon or a thumbnail over the file's name, with
-- a breadcrumb path and a search field along the top. It is a document, so it
-- rides the zipper like the other read-only views; it exists only on a
-- terminal that draws pixels (kitty graphics or sixel), and the cells under
-- the pictures carry a one-glyph fallback for the moments a menu covers them.
--
-- Pure and Editor-independent: the hub interprets keys and clicks, the
-- driver lists directories, makes thumbnails and places the pictures. All
-- geometry (tile size, the grid, hit-testing) lives here so the renderer,
-- the hub and the driver's overlay agree on every cell.
module Cmedit.DirView
  ( DirEntry(..)
  , DirView(..)
  , DirSearch(..)
  , newDirView
  , dirLoaded
  , dvGo
  , maxDirEntries
    -- * What is showing
  , dvShown
  , dvShownCount
  , dvSelected
  , dvSearching
  , dvQuery
    -- * Geometry
  , Grid(..)
  , gridFor
  , tileRect
  , iconRect
  , tileAt
  , visibleTiles
  , headerRows
  , zoomSizes
  , iconPxFor
    -- * Navigation
  , dvMove
  , dvSetSel
  , dvScrollInto
  , dvScrollBy
  , dvSelectPath
  , dvTypeAhead
  , dvToggleHidden
  , dvZoomBy
    -- * Labels
  , labelLines
  , splitLabelBy
  , ellipsizeEndBy
  , ellipsizeStartBy
    -- * Header bar
  , Header(..)
  , headerGeom
    -- * Breadcrumbs
  , Crumb(..)
  , crumbsFor
  , crumbAt
    -- * Search
  , dvSearchStart
  , dvSearchEdit
  , dvSearchFiles
  , dvSearchDone
  , dvSearchClose
  , searchHint
  ) where

import Data.Char (toLower)
import Data.List (sortBy)
import Data.Ord (comparing)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Foldable (toList)
import Data.Text (Text)
import qualified Data.Text as T
import System.FilePath (takeDirectory, takeFileName, (</>), splitDirectories, joinPath, isPathSeparator)

import Cmedit.Icons (IconKind, iconKindFor, iconParentKind)
import Cmedit.QuickOpen (QuickOpen(..), newQuickOpen, qoAddFiles, qoEditField, qoQuery)
import Cmedit.Search (SField(..))
import Cmedit.Width (strCells)

-- | One tile: a directory entry, the synthetic parent entry, or a search hit.
data DirEntry = DirEntry
  { deName   :: !Text           -- ^ What the tile's label says.
  , dePath   :: !FilePath       -- ^ Absolute path.
  , deIsDir  :: !Bool
  , deParent :: !Bool           -- ^ The synthetic ".." tile.
  , deSize   :: !(Maybe Integer)
  , deKind   :: !IconKind
  , deRel    :: !Text           -- ^ A search hit's path relative to the folder (shown in the status line); the name otherwise.
  } deriving (Eq, Show)

-- | The search field and the fuzzy picker behind it. The picker is the
-- Ctrl+P one ("Cmedit.QuickOpen"), rooted at the folder, fed by the same
-- background walk; only its matches are shown, as tiles.
data DirSearch = DirSearch
  { dsQO     :: !QuickOpen
  , dsFocus  :: !Bool           -- ^ Keys go to the field (as opposed to the grid of hits).
  } deriving (Eq, Show)

data DirView = DirView
  { dvPath       :: !FilePath           -- ^ The folder (canonical).
  , dvEntries    :: !(Seq DirEntry)     -- ^ The listing, parent tile first, folders before files; hidden entries included.
  , dvLoaded     :: !Bool               -- ^ A listing has arrived for 'dvPath'.
  , dvTruncated  :: !Bool               -- ^ The folder held more than 'maxDirEntries'.
  , dvSel        :: !Int                -- ^ Index into 'dvShown'.
  , dvTop        :: !Int                -- ^ First visible grid row.
  , dvShowHidden :: !Bool
  , dvZoom       :: !Int                -- ^ Index into 'zoomSizes'.
  , dvSearch     :: !(Maybe DirSearch)
  , dvSeq        :: !Int                -- ^ Bumped on every change to what is shown, so caches can key on it.
  , dvKeep       :: !(Maybe FilePath)   -- ^ The tile to select when the pending listing lands (the folder we came up from).
  } deriving (Eq, Show)

-- | Most entries one listing keeps: a folder with more shows the first ones
-- (sorted) and says so.
maxDirEntries :: Int
maxDirEntries = 20000

-- | Icon edge in pixels at each zoom step.
zoomSizes :: [Int]
zoomSizes = [48, 64, 96, 128, 192]

iconPxFor :: DirView -> Int
iconPxFor dv = zoomSizes !! max 0 (min (length zoomSizes - 1) (dvZoom dv))

newDirView :: FilePath -> Bool -> DirView
newDirView path hidden = DirView
  { dvPath = path, dvEntries = Seq.empty, dvLoaded = False, dvTruncated = False
  , dvSel = 0, dvTop = 0, dvShowHidden = hidden, dvZoom = 2, dvSearch = Nothing, dvSeq = 0
  , dvKeep = Nothing }

-- | Move the view to another folder: its listing is asked for by the caller;
-- until it lands the grid is empty. @keep@ is the tile to select then.
dvGo :: FilePath -> Maybe FilePath -> DirView -> DirView
dvGo path keep dv = dv { dvPath = path, dvEntries = Seq.empty, dvLoaded = False, dvTruncated = False
                       , dvSel = 0, dvTop = 0, dvSearch = Nothing, dvSeq = dvSeq dv + 1, dvKeep = keep }

-- | A listing for @path@ arrived: @(path, isDir, size)@ triples. A listing for
-- another folder (the view moved on) is dropped. The selection stays on the
-- same path when it is still there (a refresh), else on 'dvKeep' when given
-- (coming back up from a child folder), else the first tile.
dirLoaded :: FilePath -> [(FilePath, Bool, Maybe Integer)] -> DirView -> DirView
dirLoaded path raw dv
  | path /= dvPath dv = dv
  | otherwise =
      let prevSel = dePath <$> dvSelected dv
          sorted = sortBy (comparing (\(p, d, _) -> (not d, map toLower (takeFileName p), takeFileName p))) raw
          kept = take maxDirEntries sorted
          parent = [ DirEntry ".." up True True Nothing iconParentKind ".."
                   | let up = takeDirectory path, up /= path ]
          ents = parent ++ [ DirEntry (T.pack n) p d False sz (iconKindFor p d) (T.pack n)
                           | (p, d, sz) <- kept, let n = takeFileName p ]
          dv1 = dv { dvEntries = Seq.fromList ents, dvLoaded = True, dvKeep = Nothing
                   , dvTruncated = length sorted > maxDirEntries, dvSeq = dvSeq dv + 1 }
          target = case (dvLoaded dv, prevSel) of
                     (True, Just p) -> Just p
                     _              -> dvKeep dv
      in case target of
           Just p | Just i <- indexOfPath p dv1 -> dv1 { dvSel = i }
           _ -> dv1 { dvSel = 0, dvTop = 0 }

------------------------------------------------------------------------------
-- What is showing

dvSearching :: DirView -> Bool
dvSearching dv = maybe False (not . T.null . T.strip . qoQuery . dsQO) (dvSearch dv)

dvQuery :: DirView -> Text
dvQuery = maybe "" (qoQuery . dsQO) . dvSearch

-- | The tiles in order: the search's hits while a query is typed, else the
-- listing (without dot-files unless they are asked for; the parent tile
-- always).
dvShown :: DirView -> Seq DirEntry
dvShown dv = case dvSearch dv of
  Just ds | dvSearching dv ->
    let root = qoRoot (dsQO ds)
    in Seq.fromList [ DirEntry (T.pack (takeFileName r)) p False False Nothing (iconKindFor p False) rel
                    | (_, rel, _) <- qoMatches (dsQO ds), let r = T.unpack rel, let p = root </> r ]
  _ | dvShowHidden dv -> dvEntries dv
    | otherwise -> Seq.filter (\e -> deParent e || not ("." `T.isPrefixOf` deName e)) (dvEntries dv)

dvShownCount :: DirView -> Int
dvShownCount = Seq.length . dvShown

dvSelected :: DirView -> Maybe DirEntry
dvSelected dv = Seq.lookup (dvSel dv) (dvShown dv)

indexOfPath :: FilePath -> DirView -> Maybe Int
indexOfPath p dv = Seq.findIndexL ((== p) . dePath) (dvShown dv)

------------------------------------------------------------------------------
-- Geometry
--
-- The view's area is the text area: @(top, left, width, height)@ in cells.
-- Its first 'headerRows' rows are the breadcrumb/search bar and a rule; the
-- grid fills the rest. A tile is a padding row, the picture's rows, and two
-- label rows; tiles stretch to share the width evenly. Only whole tile rows
-- are shown, so a picture is never cut by the bottom edge.

headerRows :: Int
headerRows = 2

data Grid = Grid
  { grTop      :: !Int    -- ^ Screen row of the first tile row.
  , grLeft     :: !Int
  , grCols     :: !Int    -- ^ Tiles per row.
  , grRows     :: !Int    -- ^ Whole tile rows that fit.
  , grTileW    :: !Int    -- ^ Cells.
  , grTileH    :: !Int
  , grIconW    :: !Int    -- ^ The picture's box, cells.
  , grIconH    :: !Int
  , grCellPx   :: !(Int, Int)
  } deriving (Eq, Show)

-- | The grid for a view in an area, given the cell size in pixels (a guess
-- of 8x16 when the terminal did not say).
gridFor :: DirView -> (Int, Int, Int, Int) -> Maybe (Int, Int) -> Grid
gridFor dv (top, left, w, h) mpx =
  let (cw, ch) = maybe (8, 16) (\(a, b) -> (max 1 a, max 1 b)) mpx
      px = iconPxFor dv
      iw = max 2 ((px + cw - 1) `div` cw)
      ih = max 1 ((px + ch - 1) `div` ch)
      minTileW = max 12 (iw + 2)
      th = ih + 3
      cols = max 1 (w `div` minTileW)
      tw = max 1 (w `div` cols)
      gTop = top + headerRows
      rows = max 1 ((h - headerRows) `div` th)
  in Grid gTop left cols rows tw th iw ih (cw, ch)

-- | The cell box of tile @i@ (row, col, width, height), when it is on screen.
tileRect :: Grid -> Int -> Int -> Maybe (Int, Int, Int, Int)
tileRect g top i
  | i < 0 = Nothing
  | otherwise =
      let (r, c) = i `divMod` grCols g
          vr = r - top
      in if vr < 0 || vr >= grRows g then Nothing
         else Just (grTop g + vr * grTileH g, grLeft g + c * grTileW g, grTileW g, grTileH g)

-- | The picture's cell box inside a tile box.
iconRect :: Grid -> (Int, Int, Int, Int) -> (Int, Int, Int, Int)
iconRect g (r, c, w, _) = (r + 1, c + (w - grIconW g) `div` 2, grIconW g, grIconH g)

-- | Which tile index a screen cell falls on, if any.
tileAt :: Grid -> Int -> Int -> (Int, Int) -> Maybe Int
tileAt g top count (row, col)
  | row < grTop g || col < grLeft g = Nothing
  | otherwise =
      let vr = (row - grTop g) `div` grTileH g
          c = (col - grLeft g) `div` grTileW g
          i = (top + vr) * grCols g + c
      in if vr < grRows g && c < grCols g && i < count then Just i else Nothing

-- | The tiles on screen: (index, entry, tile box).
visibleTiles :: Grid -> DirView -> [(Int, DirEntry, (Int, Int, Int, Int))]
visibleTiles g dv =
  let shown = dvShown dv
      first = dvTop dv * grCols g
      n = grCols g * grRows g
  in [ (i, e, b) | (k, e) <- zip [0 ..] (toList (Seq.take n (Seq.drop first shown)))
                 , let i = first + k, Just b <- [tileRect g (dvTop dv) i] ]

------------------------------------------------------------------------------
-- Navigation

dvSetSel :: Int -> DirView -> DirView
dvSetSel i dv = dv { dvSel = max 0 (min (dvShownCount dv - 1) i) }

-- | Move the selection by @d@ tiles (the caller passes ±1, ±columns, ±page).
dvMove :: Int -> DirView -> DirView
dvMove d dv = dvSetSel (dvSel dv + d) dv

-- | Scroll so the selected tile's row is on screen.
dvScrollInto :: Grid -> DirView -> DirView
dvScrollInto g dv =
  let r = dvSel dv `div` grCols g
      top | r < dvTop dv = r
          | r >= dvTop dv + grRows g = r - grRows g + 1
          | otherwise = dvTop dv
  in dv { dvTop = max 0 (min (maxTop g dv) top) }

maxTop :: Grid -> DirView -> Int
maxTop g dv =
  let rowsAll = (dvShownCount dv + grCols g - 1) `div` grCols g
  in max 0 (rowsAll - grRows g)

-- | Scroll by @d@ tile rows (the wheel), keeping the selection on screen.
dvScrollBy :: Grid -> Int -> DirView -> DirView
dvScrollBy g d dv =
  let top = max 0 (min (maxTop g dv) (dvTop dv + d))
      r = dvSel dv `div` grCols g
      r' = max top (min (top + grRows g - 1) r)
      sel = min (dvShownCount dv - 1) (r' * grCols g + dvSel dv `mod` grCols g)
  in dv { dvTop = top, dvSel = max 0 sel }

dvSelectPath :: FilePath -> DirView -> DirView
dvSelectPath p dv = maybe dv (\i -> dv { dvSel = i }) (indexOfPath p dv)

-- | Jump to the next tile whose name starts with @c@ (after the selection,
-- wrapping), as the explorer's type-ahead does.
dvTypeAhead :: Char -> DirView -> DirView
dvTypeAhead c dv =
  let shown = toList (dvShown dv)
      n = length shown
      lc = toLower c
      starts e = not (deParent e) && fmap toLower (fmap fst (T.uncons (deName e))) == Just lc
      order = [ (dvSel dv + k) `mod` n | k <- [1 .. n] ]
  in case [ i | i <- order, starts (shown !! i) ] of
       (i : _) | n > 0 -> dv { dvSel = i }
       _ -> dv

dvToggleHidden :: DirView -> DirView
dvToggleHidden dv =
  let cur = dePath <$> dvSelected dv
      dv1 = dv { dvShowHidden = not (dvShowHidden dv), dvSeq = dvSeq dv + 1 }
  in case cur >>= \p -> indexOfPath p dv1 of
       Just i -> dv1 { dvSel = i }
       Nothing -> dv1 { dvSel = 0, dvTop = 0 }

dvZoomBy :: Int -> DirView -> DirView
dvZoomBy d dv =
  let z = max 0 (min (length zoomSizes - 1) (dvZoom dv + d))
  in if z == dvZoom dv then dv else dv { dvZoom = z, dvSeq = dvSeq dv + 1 }

------------------------------------------------------------------------------
-- Header bar: breadcrumbs on the left, the search field, the zoom buttons
-- on the right. Absolute columns, for an area starting at @left@ that is @w@
-- cells wide.

data Header = Header
  { hdCrumbCol  :: !Int
  , hdCrumbW    :: !Int
  , hdSearchCol :: !Int     -- ^ The field's first cell (its icon), when it shows.
  , hdSearchW   :: !Int     -- ^ 0: no room for it.
  , hdZoomCol   :: !Int     -- ^ The @[-]@ button; @[+]@ follows it.
  , hdZoomW     :: !Int     -- ^ 0 or 6.
  } deriving (Eq, Show)

headerGeom :: Int -> Int -> Header
headerGeom left w =
  let zoomW = if w >= 40 then 6 else 0
      searchW | w >= 30 = max 12 (min 32 (w `div` 3))
              | otherwise = 0
      zoomCol = left + w - zoomW
      searchCol = zoomCol - searchW - (if zoomW > 0 then 1 else 0)
      crumbCol = left + 1
      crumbW = max 1 (searchCol - crumbCol - 2)
  in Header crumbCol crumbW searchCol searchW zoomCol zoomW

------------------------------------------------------------------------------
-- Breadcrumbs

-- | One clickable segment of the path bar: its label, the folder it goes to,
-- and its columns relative to the bar's start.
data Crumb = Crumb { crLabel :: !Text, crPath :: !FilePath, crCol :: !Int, crW :: !Int }
  deriving (Eq, Show)

-- | The breadcrumbs for a folder, fitted to @w@ cells: @/ › home › ben ›
-- work@. When they do not fit, leading segments collapse into one @…@ crumb
-- (which goes to the deepest folder it hides), so the end of the path, where
-- you are, always shows. @home@ is shown as @~@.
crumbsFor :: Maybe FilePath -> FilePath -> Int -> [Crumb]
crumbsFor mhome path w =
  let parts = splitDirectories path
      prefixes = [ joinPath (take k parts) | k <- [1 .. length parts] ]
      segs0 = zip (map label parts) prefixes
      segs = case mhome of
        Just home | let hp = splitDirectories home
                  , not (null hp), hp == take (length hp) parts ->
                      ("~", home) : drop (length hp) segs0
        _ -> segs0
      label p | all isPathSeparator p = "/"
              | otherwise = T.pack p
      sep = 3                                   -- " › "
      widthOf ss = sum (map (strCells . T.unpack . fst) ss) + sep * max 0 (length ss - 1)
      fitted = go segs
        where
          go ss | widthOf ss <= w || length ss <= 1 = ss
                | otherwise = collapse ss
          collapse ss =
            -- keep the first, an ellipsis, and as many trailing as fit
            let firstS = take 1 ss
                rest = drop 1 ss
                tryK k = let tailS = drop (length rest - k) rest
                             hidden = take (length rest - k) rest
                             ell = ("\x2026", maybe (snd (head ss)) snd (lastMay hidden))
                         in firstS ++ [ell] ++ tailS
                cands = [ tryK k | k <- [length rest - 1, length rest - 2 .. 1] ]
            in case [ c | c <- cands, widthOf c <= w ] of
                 (c : _) -> c
                 [] -> [ ("\x2026", snd (last (init' ss))), last ss ]
      lastMay xs = if null xs then Nothing else Just (last xs)
      init' xs = if length xs > 1 then init xs else xs
      place _ [] = []
      place col ((l, p) : rest) =
        let lw = strCells (T.unpack l)
        in Crumb l p col lw : place (col + lw + sep) rest
  in place 0 fitted

-- | The crumb under a column offset into the bar.
crumbAt :: [Crumb] -> Int -> Maybe Crumb
crumbAt cs x = case [ c | c <- cs, x >= crCol c, x < crCol c + crW c ] of
  (c : _) -> Just c
  [] -> Nothing

------------------------------------------------------------------------------
-- Search

-- | Open the search field (a fresh picker rooted at the folder, with the
-- walk's generation @gen@; the driver starts the walk).
dvSearchStart :: Int -> DirView -> DirView
dvSearchStart gen dv = dv { dvSearch = Just (DirSearch (newQuickOpen gen (dvPath dv) [] []) True)
                          , dvSeq = dvSeq dv + 1 }

-- | Edit the query; the hits re-rank and the selection goes to the best one.
dvSearchEdit :: (SField -> SField) -> DirView -> DirView
dvSearchEdit f dv = case dvSearch dv of
  Nothing -> dv
  Just ds ->
    -- (a leading '>' is the palette's command mode; here it means nothing)
    let strip fld = if ">" `T.isPrefixOf` sfText fld then fld { sfText = T.drop 1 (sfText fld), sfCur = max 0 (sfCur fld - 1) } else fld
    in dv { dvSearch = Just ds { dsQO = qoEditField (strip . f) (dsQO ds) }
          , dvSel = 0, dvTop = 0, dvSeq = dvSeq dv + 1 }

-- | A batch of walked files for the search with generation @gen@.
dvSearchFiles :: Int -> [Text] -> DirView -> DirView
dvSearchFiles gen paths dv = case dvSearch dv of
  Just ds | qoGen (dsQO ds) == gen ->
    let qo' = qoAddFiles paths (dsQO ds)
    in if qoMatches qo' == qoMatches (dsQO ds)
         then dv { dvSearch = Just ds { dsQO = qo' } }
         else dv { dvSearch = Just ds { dsQO = qo' }, dvSeq = dvSeq dv + 1
                 , dvSel = if dsFocus ds then 0 else dvSel dv }
  _ -> dv

-- | The walk for generation @gen@ finished (with its canonical root).
dvSearchDone :: Int -> DirView -> DirView
dvSearchDone gen dv = case dvSearch dv of
  Just ds | qoGen (dsQO ds) == gen -> dv { dvSearch = Just ds { dsQO = (dsQO ds) { qoRunning = False } } }
  _ -> dv

dvSearchClose :: DirView -> DirView
dvSearchClose dv = case dvSearch dv of
  Nothing -> dv
  Just _ -> dv { dvSearch = Nothing, dvSel = 0, dvTop = 0, dvSeq = dvSeq dv + 1 }

-- | The line under the bar while searching: how many hits, and whether the
-- walk is still going or hit its cap.
searchHint :: DirView -> Text
searchHint dv = case dvSearch dv of
  Nothing -> ""
  Just ds ->
    let qo = dsQO ds
        n = qoTotal qo
        walking = if qoRunning qo then " (searching\x2026)" else ""
        capped = if qoTrunc qo then " (first " <> T.pack (show (Seq.length (qoFiles qo))) <> " files)" else ""
    in if T.null (T.strip (qoQuery qo))
         then "Type to search files under this folder" <> walking
         else T.pack (show n) <> (if n == 1 then " match" else " matches") <> walking <> capped

------------------------------------------------------------------------------
-- Labels

-- | A tile's two label lines, at most @w@ wide by the measure @m@ (cells
-- for terminal text, pixels for a label set in a font): the name over two
-- lines ('splitLabelBy'), or for a search hit the name and the folder it
-- is in.
labelLines :: (String -> Int) -> Int -> DirView -> DirEntry -> (String, String)
labelLines m w dv e
  | dvSearching dv =
      let d = takeDirectory (T.unpack (deRel e))
      in (ellipsizeEndBy m w name, if d == "." then "" else ellipsizeStartBy m w d)
  | otherwise = splitLabelBy m w name
  where name = T.unpack (deName e)

-- | A file name over two label rows @w@ wide by the measure @m@: whole when
-- it fits, else broken across the rows, the second ending in the name's last
-- characters behind an ellipsis so the extension still shows.
--
-- The break goes at a word boundary in the second half of the first row
-- when there is one: after a space, @-@ or @_@, or before a @.@, so
-- "dist-ghc-test" is "dist-ghc-" over "test", not "dist-ghc-te" over "st".
splitLabelBy :: (String -> Int) -> Int -> String -> (String, String)
splitLabelBy m w s
  | m s <= w = (s, "")
  | otherwise =
      let full = takeBy m w s
          n = length full
          cuts = [ i | (i, c) <- zip [1 ..] full, c `elem` (" -_" :: String) ]
                 ++ [ i | (i, c) <- zip [0 ..] (full ++ take 1 (drop n s)), c == '.', i > 0 ]
          good = [ i | i <- cuts, i <= n, 2 * m (take i s) >= w ]
          k = if null good then n else maximum good
          a = take k s
          rest = drop k s
      in (a, if m rest <= w then rest else ellipsizeStartBy m w rest)

-- | The string cut to @w@ with an ellipsis at the end when it is longer.
ellipsizeEndBy :: (String -> Int) -> Int -> String -> String
ellipsizeEndBy m w s
  | m s <= w = s
  | otherwise = takeBy m (max 0 (w - m "\x2026")) s ++ "\x2026"

-- | The string's end, behind an ellipsis when it is longer than @w@.
ellipsizeStartBy :: (String -> Int) -> Int -> String -> String
ellipsizeStartBy m w s
  | m s <= w = s
  | otherwise = "\x2026" ++ reverse (takeBy (m . reverse) (max 0 (w - m "\x2026")) (reverse s))

-- The longest prefix at most @w@ wide.
takeBy :: (String -> Int) -> Int -> String -> String
takeBy m w s = go 1
  where
    n = length s
    go k | k > n || m (take k s) > w = take (k - 1) s
         | otherwise = go (k + 1)
