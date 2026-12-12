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
  , MarkTotals(..)
  , noMarkTotals
  , withTotals
  , DirSearch(..)
  , newDirView
  , dirLoaded
    -- * Sorting, details and totals (plan 0050, section 4b)
  , ListItem(..)
  , dirLoadedItems
  , dvApplyPrefs
  , naturalCompare
  , sortNaturalDesc
  , dvSortWith
  , dvSortBy'
  , dvCycleSort
  , dvReverseSort
  , dvToggleDirsFirst
  , dvSetToday
  , dvSetLayout
  , dvDetails
  , sortName
  , DetailCol(..)
  , detailCols
  , detailColsFor
  , detailColAt
  , colSort
  , colTitle
  , detailCell
  , detailsHeaderRow
  , fmtModified
  , fmtModifiedFull
  , localDayOf
  , ellipsizeCells
  , dvGo
  , dvGoRestore
  , maxDirEntries
  , maxDirMultiOpen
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
  , iconFits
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
  , dvTypeAheadText
  , dvToggleHidden
  , dvZoomBy
    -- * Multi-select
  , dvIsMarked
  , dvTileSelected
  , dvMarkedEntries
  , dvMarkCount
  , dvToggleMark
  , dvSelectRange
  , dvSelectAll
  , dvClearMarks
  , dvSelectPaths
  , dvSelectionPaths
    -- * Moving files (plan 0050)
  , dvScrollTop
  , dvRetarget
    -- * Inline rename and git badges (plan 0050, section 5)
  , dvAddPhantom
  , dvDropPhantom
  , dvIsPhantom
  , indexOfPath
  , dvGitBadge
  , dvSetGit
    -- * Labels
  , labelLines
  , splitLabelBy
  , ellipsizeEndBy
  , ellipsizeStartBy
    -- * Header bar
  , Header(..)
  , headerGeom
  , HeaderHit(..)
  , headerHit
  , pathCandBox
    -- * Breadcrumbs
  , Crumb(..)
  , crumbsFor
  , crumbAt
  , crumbSeps
  , sepAt
    -- * Search
  , dvSearchStart
  , dvSearchSeed
  , dvSearchEdit
  , dvSearchFiles
  , dvSearchDone, dvSearchFinish
  , dvSearchClose
  , dvSearchPrune
  , searchHint
  ) where

import Data.Char (isDigit, toLower)
import Data.List (foldl', sortBy)
import Data.Ord (comparing)
import Data.Maybe (fromMaybe, isNothing)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Set (Set)
import qualified Data.Set as S
import Data.Foldable (toList)
import Data.Text (Text)
import qualified Data.Text as T
import System.FilePath (takeDirectory, takeExtension, takeFileName, (</>), splitDirectories, joinPath, isPathSeparator)
import Data.Time.Calendar (Day)
import Data.Time.Clock (UTCTime)
import Data.Time.Format (defaultTimeLocale, formatTime)
import Data.Time.LocalTime (LocalTime(..), minutesToTimeZone, utcToLocalTime)

import Cmedit.ConfigFile (FolderLayout(..), FolderSort(..))
import Cmedit.DirNav (PathField(..), pathCandRows)
import Cmedit.GitStatus (GitMarks, GitBadge, badgeIn)
import Cmedit.InlineEdit (phantomPath)
import Cmedit.FileOps (humanSize)
import Cmedit.Icons (IconKind, iconKindFor, iconLabel, iconParentKind)
import Cmedit.QuickOpen (QuickOpen(..), newQuickOpen, qoAddFiles, qoEditField, qoQuery, qoRemovePaths)
import Cmedit.Search (SField(..))
import Cmedit.Width (strCells, takeCells)

-- | One tile: a directory entry, the synthetic parent entry, or a search hit.
data DirEntry = DirEntry
  { deName   :: !Text           -- ^ What the tile's label says.
  , dePath   :: !FilePath       -- ^ Absolute path.
  , deIsDir  :: !Bool
  , deParent :: !Bool           -- ^ The synthetic ".." tile.
  , deSize   :: !(Maybe Integer)
  , deKind   :: !IconKind
  , deRel    :: !Text           -- ^ A search hit's path relative to the folder (shown in the status line); the name otherwise.
  , deMtime  :: !(Maybe UTCTime) -- ^ When it was last modified, if the listing could say (never for a search hit or the parent tile).
  , deTzMin  :: !Int            -- ^ The local UTC offset at that time, in minutes (so a date shows as it was there, across daylight saving).
  } deriving (Eq, Show)

-- | One entry of a folder listing as the driver reads it (one @stat@, links
-- followed): what the tiles, the details rows and the sort orders need.
data ListItem = ListItem
  { liPath  :: !FilePath
  , liDir   :: !Bool
  , liSize  :: !(Maybe Integer)
  , liMtime :: !(Maybe UTCTime)
  , liTzMin :: !Int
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
  , dvVisible    :: !(Seq DirEntry)     -- ^ Same order with dotfiles filtered once per listing change.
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
  , dvMarks      :: !(Set FilePath)     -- ^ Marked entry paths for multi-select (never contains the parent ".." tile).
  , dvAnchor     :: !(Maybe Int)        -- ^ Anchor tile index for Shift+arrow / Shift+click range selection.
  , dvKeepTop    :: !(Maybe Int)        -- ^ The tile row to scroll to when the pending listing lands (Back and Forward restore it).
  , dvPathField  :: !(Maybe PathField)  -- ^ The typed path (Ctrl+L), showing in place of the breadcrumbs (plan 0050, section 3).
  , dvPhantom    :: !(Maybe DirEntry)   -- ^ A new file or folder being named in place: a tile for something not created yet (plan 0050, section 5).
  , dvGit        :: !(Maybe GitMarks)   -- ^ The folder's git status badges, when it is in a work tree (plan 0050, section 5).
  , dvSortBy     :: !FolderSort         -- ^ The listing's order (plan 0050, section 4b); search hits keep their relevance order.
  , dvSortDesc   :: !Bool               -- ^ Reversed: Z to A, newest, largest first.
  , dvDirsFirst  :: !Bool               -- ^ Folders before files, in either direction.
  , dvLayout     :: !FolderLayout       -- ^ The grid of tiles or the details list.
  , dvToday      :: !(Maybe Day)        -- ^ The local date when last listed (or polled): a details row from today shows its time, an older one its date.
  , dvMarkTotals :: !MarkTotals         -- ^ What the marks add up to, kept with them ('withTotals'): the status bar reads it every frame.
  } deriving (Eq, Show)

-- | The marked entries' totals (plan 0050, section 4b), maintained by every
-- update of the marks or of what is shown ('withTotals', from
-- 'collapseMarks' and 'normalizeMarks'), never walked per frame: with
-- 20 000 files marked that walk cost 65 ms a frame.
data MarkTotals = MarkTotals
  { mtCount :: !Int       -- ^ Marked entries (equal to the marks' size).
  , mtDirs  :: !Int       -- ^ Of them, folders.
  , mtBytes :: !Integer   -- ^ The files' sizes, where known.
  , mtSized :: !Int       -- ^ Files whose size is known (search hits have none).
  } deriving (Eq, Show)

noMarkTotals :: MarkTotals
noMarkTotals = MarkTotals 0 0 0 0

-- | Recompute 'dvMarkTotals' for the current marks and entries: O(shown)
-- with marks, O(1) without.
withTotals :: DirView -> DirView
withTotals dv
  | S.null (dvMarks dv) = if dvMarkTotals dv == noMarkTotals then dv else dv { dvMarkTotals = noMarkTotals }
  | otherwise =
      let !t = totalsOf (dvMarkedEntries dv) in dv { dvMarkTotals = t }

-- | The totals of these (marked) entries, in one pass.
totalsOf :: [DirEntry] -> MarkTotals
totalsOf = foldl' add noMarkTotals
  where
    add (MarkTotals n d b k) e
      | deIsDir e = MarkTotals (n + 1) (d + 1) b k
      | Just z <- deSize e = MarkTotals (n + 1) d (b + z) (k + 1)
      | otherwise = MarkTotals (n + 1) d b k

-- | Most entries one listing keeps: a folder with more shows the first ones
-- (sorted) and says so.
maxDirEntries :: Int
maxDirEntries = 20000

-- | Maximum number of marked files opened in one multi-open action.
maxDirMultiOpen :: Int
maxDirMultiOpen = 20

-- | Icon edge in pixels at each zoom step.
zoomSizes :: [Int]
zoomSizes = [48, 64, 96, 128, 192]

iconPxFor :: DirView -> Int
iconPxFor dv = zoomSizes !! max 0 (min (length zoomSizes - 1) (dvZoom dv))

newDirView :: FilePath -> Bool -> DirView
newDirView path hidden = DirView
  { dvPath = path, dvEntries = Seq.empty, dvVisible = Seq.empty, dvLoaded = False, dvTruncated = False
  , dvSel = 0, dvTop = 0, dvShowHidden = hidden, dvZoom = 2, dvSearch = Nothing, dvSeq = 0
  , dvKeep = Nothing, dvMarks = S.empty, dvAnchor = Nothing, dvKeepTop = Nothing, dvPathField = Nothing
  , dvPhantom = Nothing, dvGit = Nothing
  , dvSortBy = FolderSortName, dvSortDesc = False, dvDirsFirst = True, dvLayout = FolderGrid, dvToday = Nothing
  , dvMarkTotals = noMarkTotals }

-- | A new view's order and layout (from the config: @folder-sort@,
-- @folder-sort-descending@, @folder-folders-first@, @folder-layout@).
dvApplyPrefs :: FolderSort -> Bool -> Bool -> FolderLayout -> DirView -> DirView
dvApplyPrefs k desc dirsFirst lay dv =
  dvResort dv dv { dvSortBy = k, dvSortDesc = desc, dvDirsFirst = dirsFirst, dvLayout = lay }

-- | Move the view to another folder: its listing is asked for by the caller;
-- until it lands the grid is empty. @keep@ is the tile to select then.
dvGo :: FilePath -> Maybe FilePath -> DirView -> DirView
dvGo path keep = dvGoRestore path keep Nothing

-- | 'dvGo', also scrolling to tile row @top@ once the listing lands (the
-- caller keeps the selection on screen): Back and Forward put a folder back
-- the way it was left. The path field closes.
dvGoRestore :: FilePath -> Maybe FilePath -> Maybe Int -> DirView -> DirView
dvGoRestore path keep top dv =
  dv { dvPath = path, dvEntries = Seq.empty, dvVisible = Seq.empty, dvLoaded = False, dvTruncated = False
     , dvSel = 0, dvTop = 0, dvSearch = Nothing, dvSeq = dvSeq dv + 1, dvKeep = keep
     , dvMarks = S.empty, dvMarkTotals = noMarkTotals, dvAnchor = Nothing, dvKeepTop = top, dvPathField = Nothing
     , dvPhantom = Nothing, dvGit = if path == dvPath dv then dvGit dv else Nothing }

-- | A listing for @path@ arrived: @(path, isDir, size)@ triples. A listing for
-- another folder (the view moved on) is dropped. The selection stays on the
-- same path when it is still there (a refresh), else on 'dvKeep' when given
-- (coming back up from a child folder), else the first tile.
dirLoaded :: FilePath -> [(FilePath, Bool, Maybe Integer)] -> DirView -> DirView
dirLoaded path raw = dirLoadedItems path Nothing [ ListItem p d sz Nothing 0 | (p, d, sz) <- raw ]

-- | 'dirLoaded' with each entry's date (the driver's listing, plan 0050
-- section 4b) and the local date it was read on. Which entries a folder too
-- big to show keeps is decided in name order, so a re-sort never changes
-- what is listed; they are then put in the view's order ('dvSortBy').
dirLoadedItems :: FilePath -> Maybe Day -> [ListItem] -> DirView -> DirView
dirLoadedItems path today raw dv
  | path /= dvPath dv = dv
  | otherwise =
      let prevSel = dePath <$> dvSelected dv
          -- the range anchor stays on its entry, like the selection (an
          -- index would land on whatever moved into its place)
          prevAnc = dvAnchor dv >>= \a -> dePath <$> Seq.lookup a (dvShown dv)
          sorted = sortBy (comparing (\li -> let n = takeFileName (liPath li) in (not (liDir li), map toLower n, n))) raw
          kept = take maxDirEntries sorted
          parent = [ DirEntry ".." up True True Nothing iconParentKind ".." Nothing 0
                   | let up = takeDirectory path, up /= path ]
          ents = parent ++ sortEntries dv
                   [ DirEntry (T.pack n) p d False sz (iconKindFor p d) (T.pack n) mt tz
                   | ListItem p d sz mt tz <- kept, let n = takeFileName p ]
          !seqEnts = Seq.fromList ents
          !today' = maybe (dvToday dv) Just today
          dv1 = dv { dvEntries = seqEnts, dvVisible = visibleEntries seqEnts, dvLoaded = True, dvKeep = Nothing, dvKeepTop = Nothing
                   , dvTruncated = length sorted > maxDirEntries, dvSeq = dvSeq dv + 1, dvToday = today' }
          target = case (dvLoaded dv, prevSel) of
                     (True, Just p) -> Just p
                     _              -> dvKeep dv
          dv2 = case target of
                  Just p | Just i <- indexOfPath p dv1 -> dv1 { dvSel = i, dvTop = maybe (dvTop dv1) (max 0) (dvKeepTop dv) }
                  _ -> dv1 { dvSel = 0, dvTop = maybe 0 (max 0) (dvKeepTop dv) }
          dv3 = case dvAnchor dv of
                  Nothing -> dv2
                  Just _ -> dv2 { dvAnchor = prevAnc >>= (`indexOfPath` dv2) }
      in normalizeMarks dv3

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
    in Seq.fromList [ DirEntry (T.pack (takeFileName r)) p False False Nothing (iconKindFor p False) rel Nothing 0
                    | (_, rel, _) <- qoMatches (dsQO ds), let r = T.unpack rel, let p = root </> r ]
  _ -> withPhantom dv (dvPhantom dv) $
         if dvShowHidden dv then dvEntries dv
         else dvVisible dv

visibleEntries :: Seq DirEntry -> Seq DirEntry
visibleEntries = Seq.filter (\e -> deParent e || not ("." `T.isPrefixOf` deName e))

-- A new item being named sits where it will land: after the parent tile,
-- in the view's order ('sortKey': name, date, size or type, either way
-- round, folders first or not; by date it is the newest, by size an empty
-- file). Plan 0050, sections 4b and 5 together.
--
-- The listing is always in the view's order (listed sorted, 'dvResort'
-- on a change of order; the hidden-files filter keeps the order), so the
-- place is a binary search: O(log n) sort keys per 'dvShown', not one per
-- entry (in a 20 000-entry folder the linear scan doubled a keystroke's
-- cost). It is not stored: nothing has to keep it right across re-listings,
-- a new order or hidden files shown. The placeholder keeps that place while
-- its name is typed; the item it becomes lands where its real name sorts.
withPhantom :: DirView -> Maybe DirEntry -> Seq DirEntry -> Seq DirEntry
withPhantom _ Nothing es = es
withPhantom dv (Just ph) es = Seq.insertAt (phantomAt dv ph es) ph es

-- | The first index past the parent tile whose entry sorts after @ph@.
phantomAt :: DirView -> DirEntry -> Seq DirEntry -> Int
phantomAt dv ph es = go lo0 (Seq.length es)
  where
    !k = sortKey dv True ph
    lo0 = case Seq.lookup 0 es of
      Just e | deParent e -> 1
      _ -> 0
    after i = keyCompare dv (sortKey dv False (Seq.index es i)) k == GT
    go lo hi
      | lo >= hi = lo
      | otherwise = let mid = (lo + hi) `div` 2
                    in if after mid then go lo mid else go (mid + 1) hi

dvShownCount :: DirView -> Int
dvShownCount = Seq.length . dvShown

dvSelected :: DirView -> Maybe DirEntry
dvSelected dv = Seq.lookup (dvSel dv) (dvShown dv)

-- | Where a path's tile is. The selection is looked at first: the tile
-- asked about is usually the selected one (the name being edited, a new
-- item's placeholder), and a scan compares whole paths, which in a 20 000
-- entry folder made a keystroke twice as dear when the tile was last.
indexOfPath :: FilePath -> DirView -> Maybe Int
indexOfPath p dv =
  let sh = dvShown dv
  in case Seq.lookup (dvSel dv) sh of
       Just e | dePath e == p -> Just (dvSel dv)
       _ -> Seq.findIndexL ((== p) . dePath) sh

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
  , grDetails  :: !Bool   -- ^ The details list (plan 0050, section 4b): one entry per row, a single column.
  } deriving (Eq, Show)

-- | The grid for a view in an area, given the cell size in pixels (a guess
-- of 8x16 when the terminal did not say).
--
-- The details list is the same 'Grid' with one column of one-row "tiles" as
-- wide as the area, under a row of column headers ('detailsHeaderRow'), so
-- selection, scrolling, the scroll bar, hit-testing, drops and the overlay
-- all work on it unchanged. Its picture box is two cells by one (the icon).
gridFor :: DirView -> (Int, Int, Int, Int) -> Maybe (Int, Int) -> Grid
gridFor dv (top, left, w, h) mpx
  | dvLayout dv == FolderDetails =
      let (cw, ch) = maybe (8, 16) (\(a, b) -> (max 1 a, max 1 b)) mpx
      in Grid (top + headerRows + 1) left 1 (max 1 (h - headerRows - 1)) (max 1 w) 1 2 1 (cw, ch) True
  | otherwise =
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
  in Grid gTop left cols rows tw th iw ih (cw, ch) False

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
iconRect g (r, c, w, _)
  | grDetails g = (r, c + 1, max 0 (min (grIconW g) (w - 1)), grIconH g)
  | otherwise = (r + 1, c + (w - grIconW g) `div` 2, grIconW g, grIconH g)

-- | Does a tile's picture box fit inside the tile? Not in a sliver of an
-- area narrower than the box: that tile shows its glyph, clipped.
iconFits :: Grid -> (Int, Int, Int, Int) -> Bool
iconFits g (_, _, w, _)
  | grDetails g = w >= grIconW g + 1
  | otherwise = w >= grIconW g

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

-- | Type-ahead with what has been typed so far (plan 0050, section 5): the
-- first tile, from the selection on (wrapping), whose name starts with it,
-- ignoring case. The same letter typed again and again steps through the
-- names starting with it, as one letter does. 'Nothing' when no name
-- matches (the selection stays).
dvTypeAheadText :: Text -> DirView -> Maybe DirView
dvTypeAheadText typed dv
  | T.null typed = Nothing
  | n == 0 = Nothing
  | T.length typed > 1, T.all (== T.head lt) lt =
      -- "aaa": the third name starting with a, not one starting with "aaa"
      case pick (T.take 1 lt) [ (dvSel dv + k) `mod` n | k <- [1 .. n] ] of
        Just i -> Just dv { dvSel = i }
        Nothing -> Nothing
  | otherwise =
      let from = if T.length typed == 1 then 1 else 0
      in case pick lt [ (dvSel dv + k) `mod` n | k <- [from .. from + n - 1] ] of
           Just i -> Just dv { dvSel = i }
           Nothing -> Nothing
  where
    shown = dvShown dv
    n = Seq.length shown
    lt = T.toLower typed
    pick pre order = case [ i | i <- order, Just e <- [Seq.lookup i shown], not (deParent e)
                              , pre `T.isPrefixOf` T.toLower (deName e) ] of
                       (i : _) -> Just i
                       [] -> Nothing

dvToggleHidden :: DirView -> DirView
dvToggleHidden dv =
  let cur = dePath <$> dvSelected dv
      dv0 = dv { dvShowHidden = not (dvShowHidden dv), dvSeq = dvSeq dv + 1, dvAnchor = Nothing }
      dv1 = case cur >>= \p -> indexOfPath p dv0 of
              Just i -> dv0 { dvSel = i }
              Nothing -> dv0 { dvSel = 0, dvTop = 0 }
  in normalizeMarks dv1

-- | Zoom the grid's pictures (the details list has one size: zoom does
-- nothing there).
dvZoomBy :: Int -> DirView -> DirView
dvZoomBy d dv
  | dvLayout dv == FolderDetails = dv
  | otherwise =
  let z = max 0 (min (length zoomSizes - 1) (dvZoom dv + d))
  in if z == dvZoom dv then dv else dv { dvZoom = z, dvSeq = dvSeq dv + 1 }

------------------------------------------------------------------------------
-- Multi-select
--
-- Invariants maintained by every update to 'DirView':
--   1. @dvMarks@ is always a subset of the non-parent paths in @dvShown@.
--   2. Either @dvMarks@ is empty (and @dvAnchor@ is Nothing), or it contains
--      at least two entries (single marks collapse into plain @dvSel@).

-- | Strictly clamp a range anchor index into @[0 .. n - 1]@ (never leaving a
-- thunk inside @Just@ that could retain an old entry list at @-O0@).
clampAnchor :: Int -> Maybe Int -> Maybe Int
clampAnchor _ Nothing = Nothing
clampAnchor n (Just a)
  | n <= 0    = Nothing
  | otherwise = let !a' = max 0 (min (n - 1) a) in Just a'

-- | Collapse a mark set of size <= 1 into plain single-tile focus, clearing
-- @dvMarks@ and resetting @dvAnchor@ (and moving @dvSel@ to the sole remaining
-- mark when one existed). Precondition: @dvMarks@ is already a subset of
-- non-parent paths in @dvShown@.
collapseMarks :: Seq DirEntry -> DirView -> DirView
collapseMarks shown dv = withTotals (collapseOnly shown dv)

-- | 'collapseMarks' when the caller already knows the marked entries
-- (a range, Ctrl+A): their totals without looking each one up again.
collapseMarksWith :: [DirEntry] -> Seq DirEntry -> DirView -> DirView
collapseMarksWith es shown dv =
  let dv' = collapseOnly shown dv
  in if S.size (dvMarks dv') >= 2 then dv' { dvMarkTotals = totalsOf es } else withTotals dv'

collapseOnly :: Seq DirEntry -> DirView -> DirView
collapseOnly shown dv = case S.size (dvMarks dv) of
  0 -> if isNothing (dvAnchor dv) then dv else dv { dvAnchor = Nothing }
  1 -> let !p = S.findMin (dvMarks dv)
           !n = Seq.length shown
           !sel' = fromMaybe (max 0 (min (max 0 (n - 1)) (dvSel dv)))
                             (Seq.findIndexL ((== p) . dePath) shown)
       in dv { dvMarks = S.empty, dvAnchor = Nothing, dvSel = sel' }
  _ -> let !anc' = clampAnchor (Seq.length shown) (dvAnchor dv)
       in if anc' == dvAnchor dv then dv else dv { dvAnchor = anc' }

-- | Enforce both multi-select invariants after any update that may change
-- @dvShown@: intersect @dvMarks@ with currently visible non-parent entries,
-- collapse if <= 1 mark remains, and strictly clamp @dvAnchor@.
normalizeMarks :: DirView -> DirView
normalizeMarks dv
  | S.null (dvMarks dv) =
      withTotals (if isNothing (dvAnchor dv) then dv else dv { dvAnchor = Nothing })
  | otherwise =
      let shown = dvShown dv
          vis = S.fromList [ dePath e | e <- toList shown, not (deParent e) ]
          !marks' = S.intersection (dvMarks dv) vis
          dv1 = if marks' == dvMarks dv
                  then dv
                  else dv { dvMarks = marks', dvSeq = dvSeq dv + 1 }
      in collapseMarks shown dv1

-- | Is this entry marked (never true for the synthetic ".." parent tile)?
dvIsMarked :: DirEntry -> DirView -> Bool
dvIsMarked e dv = not (deParent e) && S.member (dePath e) (dvMarks dv)

-- | Should tile @i@ (@e@) draw with the selection highlight? When marks are
-- active (>= 2 marked), exactly the marked tiles are highlighted; otherwise
-- the focused tile @dvSel@.
dvTileSelected :: Int -> DirEntry -> DirView -> Bool
dvTileSelected i e dv
  | S.null (dvMarks dv) = i == dvSel dv
  | otherwise           = dvIsMarked e dv

-- | Currently visible marked entries, in grid order.
dvMarkedEntries :: DirView -> [DirEntry]
dvMarkedEntries dv
  | S.null (dvMarks dv) = []
  | otherwise = [ e | e <- toList (dvShown dv), dvIsMarked e dv ]

-- | Number of currently visible marked entries (O(1) by invariant).
dvMarkCount :: DirView -> Int
dvMarkCount = S.size . dvMarks

-- | Clear all multi-select marks and the range anchor.
dvClearMarks :: DirView -> DirView
dvClearMarks dv
  | S.null (dvMarks dv) && isNothing (dvAnchor dv) = dv
  | otherwise = dv { dvMarks = S.empty, dvMarkTotals = noMarkTotals, dvAnchor = Nothing, dvSeq = dvSeq dv + 1 }

-- | Ctrl+click on tile @i@: toggle its mark (the ".." parent tile is never
-- marked, and Ctrl+clicking ".." while marks exist is a no-op). If no marks
-- exist yet and another non-parent tile is already focused, include that
-- focused tile so "click A, Ctrl+click B" marks both while "Ctrl+click A,
-- Ctrl+click B" also marks both. Toggling down to <= 1 mark collapses back to
-- single-tile selection on the remaining tile.
dvToggleMark :: Int -> DirView -> DirView
dvToggleMark i dv =
  let shown = dvShown dv
  in case Seq.lookup i shown of
       Nothing -> dv
       Just e
         | deParent e ->
             if S.null (dvMarks dv)
               then dv { dvSel = i, dvAnchor = Nothing }
               else dv
         | otherwise ->
             let !p = dePath e
                 seed = if S.null (dvMarks dv) && i /= dvSel dv
                          then case dvSelected dv of
                                 Just cur | not (deParent cur) -> S.singleton (dePath cur)
                                 _ -> S.empty
                          else dvMarks dv
                 !marks' = if S.member p seed then S.delete p seed else S.insert p seed
                 !i' = i
             in collapseMarks shown
                  dv { dvSel = i', dvMarks = marks', dvAnchor = Just i', dvSeq = dvSeq dv + 1 }

-- | Shift+click / Shift+arrow to tile @i@: mark every non-parent entry in the
-- contiguous range between the anchor (falling back to @dvSel@) and @i@,
-- collapsing back to plain focus when <= 1 non-parent entry is in range.
dvSelectRange :: Int -> DirView -> DirView
dvSelectRange i dv =
  let shown = dvShown dv
      !n = Seq.length shown
  in if n == 0 then dv else
       let !target = max 0 (min (n - 1) i)
           !anc = max 0 (min (n - 1) (fromMaybe (dvSel dv) (dvAnchor dv)))
           !lo = min anc target
           !hi = max anc target
           es = [ e | e <- toList (Seq.take (hi - lo + 1) (Seq.drop lo shown)), not (deParent e) ]
           !marks = S.fromList (map dePath es)
       in collapseMarksWith es shown
            dv { dvSel = target, dvAnchor = Just anc, dvMarks = marks, dvSeq = dvSeq dv + 1 }

-- | Ctrl+A: mark every visible file and folder, never the ".." parent tile.
-- Collapses to single-tile selection if at most one non-parent tile is visible.
dvSelectAll :: DirView -> DirView
dvSelectAll dv =
  let shown = dvShown dv
      es = [ e | e <- toList shown, not (deParent e) ]
      !marks = S.fromList (map dePath es)
  in collapseMarksWith es shown dv { dvMarks = marks, dvAnchor = Nothing, dvSeq = dvSeq dv + 1 }

-- | Select these paths (the items a paste or a drop just put here): one is
-- the selection; two or more are marked, the selection on the first. Paths
-- not showing are ignored; none showing leaves the view as it was.
dvSelectPaths :: [FilePath] -> DirView -> DirView
dvSelectPaths ps dv =
  let shown = dvShown dv
      want = S.fromList ps
      hits = [ (i, dePath e) | (i, e) <- zip [0 ..] (toList shown), not (deParent e), S.member (dePath e) want ]
  in case hits of
       [] -> dv
       [(i, _)] -> dv { dvSel = i, dvMarks = S.empty, dvMarkTotals = noMarkTotals, dvAnchor = Nothing, dvSeq = dvSeq dv + 1 }
       ((i, _) : _) -> let !m = S.fromList (map snd hits)
                       in withTotals dv { dvSel = i, dvMarks = m, dvAnchor = Nothing, dvSeq = dvSeq dv + 1 }

-- | What Cut, Copy and a drag act on: the marked tiles, else the selected
-- one; never the parent tile.
dvSelectionPaths :: DirView -> [FilePath]
dvSelectionPaths dv = case dvMarkedEntries dv of
  es@(_ : _) -> map dePath es
  [] -> [ dePath e | Just e <- [dvSelected dv], not (deParent e) ]

------------------------------------------------------------------------------
-- Moving files (plan 0050)

-- | Scroll by @d@ tile rows without moving the selection (a drag's
-- auto-scroll: the dragged tile stays selected wherever it scrolls to).
dvScrollTop :: Grid -> Int -> DirView -> DirView
dvScrollTop g d dv =
  let !top = max 0 (min (maxTop g dv) (dvTop dv + d))
  in if top == dvTop dv then dv else dv { dvTop = top }

-- | The folder (or one above it) was renamed or moved from @old@ to @new@:
-- the view follows it (its listing is re-read by the caller).
dvRetarget :: FilePath -> FilePath -> DirView -> DirView
dvRetarget old new dv =
  let rew p | p == old = new
            | let pfx = old ++ "/", pfx `isPrefixOfS` p = new ++ drop (length old) p
            | otherwise = p
      isPrefixOfS a b = take (length a) b == a
      !path' = rew (dvPath dv)
  in if path' == dvPath dv then dv
     else let !ents = fmap (\e -> e { dePath = rew (dePath e) }) (dvEntries dv)
          in dv { dvPath = path', dvEntries = ents, dvVisible = visibleEntries ents, dvMarks = S.map rew (dvMarks dv), dvSeq = dvSeq dv + 1 }

------------------------------------------------------------------------------
-- Inline rename and git badges (plan 0050, section 5)

-- | Show a placeholder tile for a new file or folder named @name@ (not
-- created yet: committing its name creates it), selected, marks cleared.
dvAddPhantom :: String -> Bool -> DirView -> DirView
dvAddPhantom name isDir dv =
  let real = dvPath dv </> name
      !p = phantomPath real
      !ph = DirEntry (T.pack name) p isDir False Nothing (iconKindFor real isDir) (T.pack name) Nothing 0
      dv1 = dv { dvPhantom = Just ph, dvMarks = S.empty, dvMarkTotals = noMarkTotals, dvAnchor = Nothing, dvSeq = dvSeq dv + 1 }
  in maybe dv1 (\i -> dv1 { dvSel = i }) (indexOfPath p dv1)

-- | Take the placeholder away; the selection stays on the same path when it
-- is still there, else on @restore@, else where it was.
dvDropPhantom :: Maybe FilePath -> DirView -> DirView
dvDropPhantom restore dv = case dvPhantom dv of
  Nothing -> dv
  Just ph ->
    let cur = dePath <$> dvSelected dv
        dv1 = dv { dvPhantom = Nothing, dvSeq = dvSeq dv + 1 }
        want = if cur == Just (dePath ph) then restore else cur
        n = dvShownCount dv1
    in case want >>= \p -> indexOfPath p dv1 of
         Just i -> dv1 { dvSel = i }
         Nothing -> dv1 { dvSel = max 0 (min (n - 1) (dvSel dv1)) }

-- | Is this tile the placeholder of a new item?
dvIsPhantom :: DirEntry -> DirView -> Bool
dvIsPhantom e dv = maybe False ((== dePath e) . dePath) (dvPhantom dv)

-- | A tile's git badge: its own state, or what changed inside a folder.
-- None for the parent tile, a placeholder or a search hit (hits lie in
-- other folders).
dvGitBadge :: DirEntry -> DirView -> Maybe GitBadge
dvGitBadge e dv
  | deParent e || dvSearching dv || dvIsPhantom e dv = Nothing
  | otherwise = dvGit dv >>= \gm -> badgeIn gm (takeFileName (dePath e))

-- | A git status landed for @path@: kept when the view still shows it.
dvSetGit :: FilePath -> Maybe GitMarks -> DirView -> DirView
dvSetGit path gm dv
  | path /= dvPath dv || dvGit dv == gm = dv
  | otherwise = dv { dvGit = gm, dvSeq = dvSeq dv + 1 }

------------------------------------------------------------------------------
-- Header bar: breadcrumbs on the left, the search field, the zoom buttons
-- on the right. Absolute columns, for an area starting at @left@ that is @w@
-- cells wide.

data Header = Header
  { hdNavCol    :: !Int     -- ^ The @[‹]@ (Back) button; @[›]@ (Forward) follows it.
  , hdNavW      :: !Int     -- ^ 0 or 6.
  , hdCrumbCol  :: !Int     -- ^ The breadcrumbs, or the path field in their place.
  , hdCrumbW    :: !Int
  , hdSearchCol :: !Int     -- ^ The field's first cell (its icon), when it shows.
  , hdSearchW   :: !Int     -- ^ 0: no room for it.
  , hdZoomCol   :: !Int     -- ^ The @[-]@ button; @[+]@ follows it.
  , hdZoomW     :: !Int     -- ^ 0 or 6.
  } deriving (Eq, Show)

-- | The header bar for an area starting at @left@, @w@ cells wide: the
-- Back/Forward buttons, the breadcrumbs, the search field, the zoom buttons.
-- Narrow bars drop the zoom buttons first, then the search field, then the
-- Back/Forward buttons (the keys and the mouse's own buttons still work).
headerGeom :: Int -> Int -> Header
headerGeom left w =
  let zoomW = if w >= 40 then 6 else 0
      navW = if w >= 24 then 6 else 0
      searchW | w >= 30 = max 12 (min 32 (w `div` 3))
              | otherwise = 0
      zoomCol = left + w - zoomW
      searchCol = zoomCol - searchW - (if zoomW > 0 then 1 else 0)
      navCol = left + 1
      crumbCol = navCol + navW + (if navW > 0 then 1 else 0)
      crumbW = max 1 (searchCol - crumbCol - 2)
  in Header navCol navW crumbCol crumbW searchCol searchW zoomCol zoomW

-- | What a column of the header bar is: shared by the renderer's highlight
-- and the hub's clicks.
data HeaderHit
  = HitBack | HitForward
  | HitCrumb !Int            -- ^ Crumb @k@ (a folder to go to).
  | HitSep !Int              -- ^ The separator after crumb @k@: the list of its subfolders.
  | HitCrumbBar              -- ^ The breadcrumb bar's empty part (or the path field).
  | HitSearch
  | HitZoomOut | HitZoomIn
  | HitNone
  deriving (Eq, Show)

-- | Which part of the header bar column @col@ is, given its crumbs (the
-- path field, while it shows, covers the crumbs: pass none).
headerHit :: Header -> [Crumb] -> Int -> HeaderHit
headerHit hd crumbs col
  | hdNavW hd > 0, col >= hdNavCol hd, col < hdNavCol hd + 3 = HitBack
  | hdNavW hd > 0, col >= hdNavCol hd + 3, col < hdNavCol hd + 6 = HitForward
  | hdSearchW hd > 0, col >= hdSearchCol hd, col < hdSearchCol hd + hdSearchW hd = HitSearch
  | hdZoomW hd > 0, col >= hdZoomCol hd, col < hdZoomCol hd + 3 = HitZoomOut
  | hdZoomW hd > 0, col >= hdZoomCol hd + 3, col < hdZoomCol hd + 6 = HitZoomIn
  | col >= hdCrumbCol hd, col < hdCrumbCol hd + hdCrumbW hd + 2 =
      let x = col - hdCrumbCol hd
      in case [ k | (k, c) <- zip [0 ..] crumbs, x >= crCol c, x < crCol c + crW c ] of
           (k : _) -> HitCrumb k
           [] -> case sepAt crumbs x of
                   Just k -> HitSep k
                   Nothing | col < hdCrumbCol hd + hdCrumbW hd -> HitCrumbBar
                           | otherwise -> HitNone
  | otherwise = HitNone

-- | The path field's candidate list: @(row, col, width, height)@ under the
-- header bar at @top@, inside a text area @areaH@ rows tall, for labels of
-- the given cell widths (a blank cell either side). At most 'pathCandRows'
-- rows; never wider than the field.
pathCandBox :: Header -> Int -> Int -> [Int] -> (Int, Int, Int, Int)
pathCandBox hd top areaH widths =
  let n = length widths
      h = max 0 (min (min n pathCandRows) (areaH - 1))
      w = max 1 (min (hdCrumbW hd) (maximum (8 : widths) + 2))
  in (top + 1, hdCrumbCol hd, w, h)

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
      -- (and a trailing " ›": the button listing the folder's subfolders)
      widthOf ss = sum (map (strCells . T.unpack . fst) ss) + sep * max 0 (length ss - 1) + 2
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

-- | The separators, each a button listing the subfolders of the crumb to
-- its left: @(k, col, width)@ relative to the bar, @ › @ between crumbs
-- and a trailing @ ›@ after the last one (the folder showing).
crumbSeps :: [Crumb] -> [(Int, Int, Int)]
crumbSeps cs =
  let n = length cs
  in [ (k, crCol c + crW c, if k == n - 1 then 2 else 3) | (k, c) <- zip [0 ..] cs ]

-- | The separator under a column offset into the bar.
sepAt :: [Crumb] -> Int -> Maybe Int
sepAt cs x = case [ k | (k, col, w) <- crumbSeps cs, x >= col, x < col + w ] of
  (k : _) -> Just k
  [] -> Nothing

------------------------------------------------------------------------------
-- Search

-- | Open the search field (a fresh picker rooted at the folder, with the
-- walk's generation @gen@; the driver starts the walk). Clears any marks.
dvSearchStart :: Int -> DirView -> DirView
dvSearchStart gen dv =
  let !ds' = DirSearch (newQuickOpen gen (dvPath dv) [] []) True
  in dv { dvSearch = Just ds', dvMarks = S.empty, dvMarkTotals = noMarkTotals, dvAnchor = Nothing, dvSeq = dvSeq dv + 1 }

-- | Seed the search walk's canonical root for generation @gen@.
dvSearchSeed :: Int -> FilePath -> DirView -> DirView
dvSearchSeed gen root dv = case dvSearch dv of
  Just ds | qoGen (dsQO ds) == gen ->
    let !qo' = (dsQO ds) { qoRoot = root }
        !ds' = ds { dsQO = qo' }
    in normalizeMarks dv { dvSearch = Just ds' }
  _ -> dv

-- | Edit the query; the hits re-rank and the selection goes to the best one.
dvSearchEdit :: (SField -> SField) -> DirView -> DirView
dvSearchEdit f dv = case dvSearch dv of
  Nothing -> dv
  Just ds ->
    -- (a leading '>' is the palette's command mode; here it means nothing)
    let strip fld = if ">" `T.isPrefixOf` sfText fld then fld { sfText = T.drop 1 (sfText fld), sfCur = max 0 (sfCur fld - 1) } else fld
        !qo' = qoEditField (strip . f) (dsQO ds)
        !ds' = ds { dsQO = qo' }
    in dv { dvSearch = Just ds'
          , dvSel = 0, dvTop = 0, dvMarks = S.empty, dvMarkTotals = noMarkTotals, dvAnchor = Nothing, dvSeq = dvSeq dv + 1 }

-- | A batch of walked files for the search with generation @gen@.
dvSearchFiles :: Int -> [Text] -> DirView -> DirView
dvSearchFiles gen paths dv = case dvSearch dv of
  Just ds | qoGen (dsQO ds) == gen ->
    let !qo' = qoAddFiles paths (dsQO ds)
        !ds' = ds { dsQO = qo' }
    in if qoMatches qo' == qoMatches (dsQO ds)
         then dv { dvSearch = Just ds' }
         else let dv1 = dv { dvSearch = Just ds', dvSeq = dvSeq dv + 1 }
                  !n = dvShownCount dv1
                  !sel' = if dsFocus ds then 0 else max 0 (min (max 0 (n - 1)) (dvSel dv))
                  pinned = case dvSelected dv of
                    Just e | not (dsFocus ds) -> dvSelectPath (dePath e) fallback
                    _ -> fallback
                  fallback = dv1 { dvSel = sel' }
              in normalizeMarks pinned
  _ -> dv

-- | The walk for generation @gen@ finished (with its canonical root).
dvSearchDone :: Int -> DirView -> DirView
dvSearchDone gen = dvSearchFinish gen False

dvSearchFinish :: Int -> Bool -> DirView -> DirView
dvSearchFinish gen capped dv = case dvSearch dv of
  Just ds | qoGen (dsQO ds) == gen ->
    let !qo' = (dsQO ds) { qoRunning = False, qoTrunc = capped || qoTrunc (dsQO ds) }
        !ds' = ds { dsQO = qo' }
    in dv { dvSearch = Just ds' }
  _ -> dv

dvSearchClose :: DirView -> DirView
dvSearchClose dv = case dvSearch dv of
  Nothing -> dv
  Just _ -> dv { dvSearch = Nothing, dvSel = 0, dvTop = 0, dvMarks = S.empty, dvMarkTotals = noMarkTotals, dvAnchor = Nothing, dvSeq = dvSeq dv + 1 }

-- | Prune deleted paths (and any files under deleted directories) from active
-- search results, keeping selection valid and marks normalized.
dvSearchPrune :: [FilePath] -> DirView -> DirView
dvSearchPrune [] dv = dv
dvSearchPrune deleted dv = case dvSearch dv of
  Nothing -> dv
  Just ds ->
    let !qo' = qoRemovePaths deleted (dsQO ds)
    in if qo' == dsQO ds
         then dv
         else let prevSel = dePath <$> dvSelected dv
                  !ds' = ds { dsQO = qo' }
                  dv1 = dv { dvSearch = Just ds', dvSeq = dvSeq dv + 1 }
                  !n = dvShownCount dv1
                  !sel' = case prevSel >>= (`indexOfPath` dv1) of
                            Just i  -> i
                            Nothing -> max 0 (min (max 0 (n - 1)) (dvSel dv1))
              in normalizeMarks dv1 { dvSel = sel' }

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

------------------------------------------------------------------------------
-- Sorting, the details list and totals (plan 0050, section 4b)

-- | Natural, case-insensitive order: runs of ASCII digits compare by value
-- ("file2" before "file10", "a01" beside "a1"), everything else by the
-- lower-cased character; names equal that way fall back to the exact
-- characters, so the order is total.
naturalCompare :: Text -> Text -> Ordering
naturalCompare a b = natCompare (lowerS a) (lowerS b) <> compare a b

lowerS :: Text -> String
lowerS = map toLower . T.unpack

natCompare :: String -> String -> Ordering
natCompare [] [] = EQ
natCompare [] _ = LT
natCompare _ [] = GT
natCompare xs@(a : as) ys@(b : bs)
  | isDigit a && isDigit b =
      let (da, ra) = span isDigit xs
          (db, rb) = span isDigit ys
          za = dropWhile (== '0') da
          zb = dropWhile (== '0') db
      in compare (length za) (length zb) <> compare za zb <> natCompare ra rb
  | otherwise = compare a b <> natCompare as bs

-- | The direction an order starts in when it is picked: names and types A
-- to Z, dates newest first, sizes largest first. Picking it again reverses.
sortNaturalDesc :: FolderSort -> Bool
sortNaturalDesc k = k == FolderSortDate || k == FolderSortSize

-- | An order's name, for the status line and the menus.
sortName :: FolderSort -> String
sortName k = case k of
  FolderSortName -> "name"
  FolderSortDate -> "date modified"
  FolderSortSize -> "size"
  FolderSortType -> "type"

-- The primary key of one order (the name always breaks ties).
-- (A date's 'Bool' is the placeholder of a new item, which is newer than
-- anything listed: it lands where the file will once created.)
data Prim = PNone | PTime !Bool !(Maybe UTCTime) | PSize !Integer | PType !String !String
  deriving (Eq, Ord)

-- | The listing's entries (never the parent tile) in the view's order:
-- folders first when asked (in either direction), then the order's key,
-- then the natural name, then the exact name. Descending reverses all but
-- the folders-first split.
sortEntries :: DirView -> [DirEntry] -> [DirEntry]
sortEntries dv es =
  let keyed = [ (sortKey dv False e, e) | e <- es ]
  in [ e | (_, e) <- sortBy (\(a, _) (b, _) -> keyCompare dv a b) keyed ]

-- | An entry's place in the view's order ('sortEntries'); @new@ for the
-- placeholder of an item being named ('withPhantom').
type SortKey = (Int, (Prim, String, Text))

sortKey :: DirView -> Bool -> DirEntry -> SortKey
sortKey dv new e = (grp, (prim, lowerS (deName e), deName e))
  where
    grp = if dvDirsFirst dv && not (deIsDir e) then 1 else 0
    prim = case dvSortBy dv of
      FolderSortName -> PNone
      FolderSortDate -> PTime new (deMtime e)
      FolderSortSize -> PSize (if deIsDir e then -1 else fromMaybe 0 (deSize e))
      -- the Type column's label first, so rows of one kind are together
      -- (".jpg" and ".jpeg" are both "Image"), then the extension
      FolderSortType -> PType (map toLower (iconLabel (deKind e)))
                              (if deIsDir e then "" else map toLower (takeExtension (T.unpack (deName e))))

keyCompare :: DirView -> SortKey -> SortKey -> Ordering
keyCompare dv (ga, ra) (gb, rb) = compare ga gb <> (if dvSortDesc dv then rest rb ra else rest ra rb)
  where rest (pa, la, na) (pb, lb, nb) = compare pa pb <> natCompare la lb <> compare na nb

-- | Put the listing in the view's order again, keeping the selection, the
-- marks and the range anchor on the same entries (by path). Search hits are
-- not touched: they keep their relevance order.
--
-- @old@ is the view before its order changed: what was selected is read
-- from what it showed (a placeholder of a new item sits by the view's
-- order, so the new order would put it, and the index, somewhere else).
dvResort :: DirView -> DirView -> DirView
dvResort old dv =
  let shown0 = dvShown old
      prevSel = dePath <$> Seq.lookup (dvSel dv) shown0
      prevAnc = dvAnchor dv >>= \a -> dePath <$> Seq.lookup a shown0
      (par, rest) = Seq.spanl deParent (dvEntries dv)
      !ents = par Seq.>< Seq.fromList (sortEntries dv (toList rest))
      dv1 = dv { dvEntries = ents, dvVisible = visibleEntries ents, dvSeq = dvSeq dv + 1 }
      !sel' = fromMaybe (dvSel dv1) (prevSel >>= (`indexOfPath` dv1))
      !anc' = prevAnc >>= (`indexOfPath` dv1)
  in normalizeMarks dv1 { dvSel = sel', dvAnchor = if isNothing (dvAnchor dv) then Nothing else anc' }

-- | Sort by @k@, descending or not.
dvSortWith :: FolderSort -> Bool -> DirView -> DirView
dvSortWith k desc dv
  | k == dvSortBy dv && desc == dvSortDesc dv = dv
  | otherwise = dvResort dv dv { dvSortBy = k, dvSortDesc = desc }

-- | Pick an order (a menu row, a column header): another order starts in
-- its natural direction ('sortNaturalDesc'); the one in use reverses.
dvSortBy' :: FolderSort -> DirView -> DirView
dvSortBy' k dv
  | k == dvSortBy dv = dvSortWith k (not (dvSortDesc dv)) dv
  | otherwise = dvSortWith k (sortNaturalDesc k) dv

-- | Alt+S: the next order (name, date, size, type, name, ...), in its
-- natural direction.
dvCycleSort :: DirView -> DirView
dvCycleSort dv =
  let k = if dvSortBy dv == maxBound then minBound else succ (dvSortBy dv)
  in dvSortWith k (sortNaturalDesc k) dv

-- | Alt+Shift+S: the same order the other way round.
dvReverseSort :: DirView -> DirView
dvReverseSort dv = dvSortWith (dvSortBy dv) (not (dvSortDesc dv)) dv

dvToggleDirsFirst :: DirView -> DirView
dvToggleDirsFirst dv = dvResort dv dv { dvDirsFirst = not (dvDirsFirst dv) }

-- | The local date moved on (the driver's poll): rows from what is now
-- yesterday show their date rather than their time.
dvSetToday :: Day -> DirView -> DirView
dvSetToday d dv
  | dvToday dv == Just d = dv
  | otherwise = dv { dvToday = Just d, dvSeq = dvSeq dv + 1 }

-- | The grid or the details list. The caller keeps the first visible entry
-- on screen (the rows mean something else in each).
dvSetLayout :: FolderLayout -> DirView -> DirView
dvSetLayout l dv
  | l == dvLayout dv = dv
  | otherwise = dv { dvLayout = l, dvSeq = dvSeq dv + 1 }

dvDetails :: DirView -> Bool
dvDetails dv = dvLayout dv == FolderDetails

-- | A column of the details list.
data DetailCol = ColName | ColFolder | ColSize | ColDate | ColType
  deriving (Eq, Show)

-- | The details list's columns for rows @w@ cells wide from @left@:
-- @(column, first cell, width)@. The icon takes cells 1 and 2, the name
-- starts at cell 4 and takes what the others leave; two blank cells part
-- the columns, one is left at the right. Narrow rows drop Type, then
-- Modified, then Size, keeping the name at least 14 cells; rows narrower
-- than six cells have no columns at all. Search hits
-- show the folder they are in (sharing the name's room) and their type:
-- the walk does not read sizes or dates.
detailCols :: Bool -> Int -> Int -> [(DetailCol, Int, Int)]
detailCols searching left w
  -- too narrow for a name after the icon: no columns (every column stays
  -- inside @left .. left + w - 1@; the widest ends at @left + w - 2@)
  | w < 6 = []
  | otherwise =
  let room = w - 5
      fixedOrder = if searching then [(ColType, 17)] else [(ColSize, 9), (ColDate, 10), (ColType, 17)]
      minFlex = if searching then 24 else 14
      used cs = sum [ cw + 2 | (_, cw) <- cs ]
      keep = case [ take k fixedOrder | k <- [length fixedOrder, length fixedOrder - 1 .. 0]
                                      , room - used (take k fixedOrder) >= minFlex ] of
               (cs : _) -> cs
               [] -> []
      flex = max 1 (room - used keep)
      flexCols
        | searching && flex >= 24 = let nw = (flex * 3) `div` 5 in [(ColName, nw), (ColFolder, flex - nw - 2)]
        | otherwise = [(ColName, flex)]
      place _ [] = []
      place c ((k, cw) : more) = (k, c, cw) : place (c + cw + 2) more
  in place (left + 4) (flexCols ++ keep)

-- | The columns of a view's details list on its grid (the renderer's and
-- the header clicks').
detailColsFor :: DirView -> Grid -> [(DetailCol, Int, Int)]
detailColsFor dv g = detailCols (dvSearching dv) (grLeft g) (grTileW g)

-- | The column under screen column @col@ (a header click): a column owns
-- the blank cell either side of it.
detailColAt :: [(DetailCol, Int, Int)] -> Int -> Maybe DetailCol
detailColAt cols col = case [ k | (k, c, w) <- cols, col >= c - 1, col <= c + w ] of
  (k : _) -> Just k
  [] -> Nothing

-- | The order a column's header sorts by (the folder column: none).
colSort :: DetailCol -> Maybe FolderSort
colSort c = case c of
  ColName -> Just FolderSortName
  ColFolder -> Nothing
  ColSize -> Just FolderSortSize
  ColDate -> Just FolderSortDate
  ColType -> Just FolderSortType

colTitle :: DetailCol -> String
colTitle c = case c of
  ColName -> "Name"
  ColFolder -> "Folder"
  ColSize -> "Size"
  ColDate -> "Modified"
  ColType -> "Type"

-- | The screen row of the details list's column headers.
detailsHeaderRow :: Grid -> Int
detailsHeaderRow g = grTop g - 1

-- | What a details row shows in a column (not yet fitted to it). A folder's
-- size is blank: counting its entries would read every subfolder.
detailCell :: DirView -> DetailCol -> DirEntry -> String
detailCell dv c e = case c of
  ColName -> T.unpack (deName e)
  ColFolder -> let d = takeDirectory (T.unpack (deRel e)) in if d == "." then "" else d
  ColSize | deIsDir e || deParent e -> ""
          | otherwise -> maybe "" humanSize (deSize e)
  ColDate -> maybe "" (fmtModified (dvToday dv) (deTzMin e)) (deMtime e)
  ColType | deParent e -> ""
          | otherwise -> iconLabel (deKind e)

-- | A modification time in a details row, locale-neutral and compact: the
-- time (@14:05@) when it is from today, else the date (@2025-03-14@).
fmtModified :: Maybe Day -> Int -> UTCTime -> String
fmtModified today tz t =
  let lt = utcToLocalTime (minutesToTimeZone tz) t
  in if Just (localDay lt) == today
       then formatTime defaultTimeLocale "%H:%M" lt
       else formatTime defaultTimeLocale "%Y-%m-%d" lt

-- | The full time for the status line: @2025-03-14 09:12@.
fmtModifiedFull :: Int -> UTCTime -> String
fmtModifiedFull tz t = formatTime defaultTimeLocale "%Y-%m-%d %H:%M" (utcToLocalTime (minutesToTimeZone tz) t)

-- | The local date of a time, at a UTC offset in minutes.
localDayOf :: Int -> UTCTime -> Day
localDayOf tz t = localDay (utcToLocalTime (minutesToTimeZone tz) t)

-- | The string cut to @w@ cells with an ellipsis when it is longer (wide
-- characters are never split; linear, unlike 'ellipsizeEndBy').
ellipsizeCells :: Int -> String -> String
ellipsizeCells w s
  | strCells s <= w = s
  | w <= 0 = ""
  | otherwise = takeCells (w - 1) s ++ "\x2026"
