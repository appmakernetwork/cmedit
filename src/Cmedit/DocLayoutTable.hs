{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
-- | Tables for the graphical page view's typesetter (plan 0043, workstream
-- C): column widths, rows, cells, borders and splitting a table across
-- pages.
--
-- A cell's content is a story like any other, so this module does not lay
-- text out itself: "Cmedit.DocLayout" hands it a callback ('teCell') that
-- sets a cell's blocks in a column of a width, with a height limit, from a
-- resume position. That keeps the dependency one way (the block layout
-- imports this module, not the reverse) and means a cell, a nested table in
-- a cell, a header and a footnote are all set by the same code.
--
-- __Widths.__ A fixed-layout table uses its grid, scaled to its declared
-- width when it has one. An auto-fit table starts from the grid too (Word
-- writes the widths it last computed there) and then makes every column at
-- least as wide as its widest unbreakable content, shrinking the columns
-- that have slack when the table outgrows its column. The per-column
-- content measures come from the environment's memo for a top-level table
-- ('Cmedit.DocLayoutTypes.leTables'), so a table spanning a hundred pages
-- is measured once.
--
-- __Rows.__ A row is as tall as its tallest cell (an exact height clips,
-- an at-least height is a floor). A vertically merged cell is laid out in
-- the frame of all the rows it spans, and only its last row grows to fit
-- it. A row that does not fit is moved to the next page when it may not be
-- split and fits on an empty page, and split otherwise, every cell keeping
-- its own resume cursor ('BCTable'); a merged cell that continues past the
-- break keeps its cursor too. Leading header rows repeat on every page the
-- table continues on unless they would take more than half of it.
--
-- __Borders__ are collapsed: where two cells meet, 'strongerBorder' picks
-- the edge, and a row split across a page closes with the cell's own
-- border. With cell spacing the cells keep their own borders and the
-- table's frame is drawn around them.
module Cmedit.DocLayoutTable
  ( TEnv(..)
  , CellReq(..)
  , CellOut(..)
  , TableOut(..)
  , layoutTable
  , measureTable
  , columnWidths
  ) where

import Data.Foldable (toList)
import qualified Data.Array as A
import qualified Data.IntMap.Strict as IM
import Data.List (foldl')
import Data.Maybe (fromMaybe, isJust)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq

import Cmedit.DocLayoutFloat (borderSpan, translateItems)
import Cmedit.DocLayoutTypes
import Cmedit.DocModel
import Cmedit.Scene (Color)

-- | What the table layout asks of the block layout.
data TEnv = TEnv
  { teCell   :: CellReq -> CellOut
  , teMinMax :: Twip64 -> Seq Block -> (Twip64, Twip64)
      -- ^ A story's minimum (widest unbreakable stretch) and maximum (set on
      -- one line) content widths.
  , teForce  :: !Bool      -- ^ The table starts an empty column: its first row slice must be placed.
  , teDepth  :: !Int
  , tePageH  :: !Twip64    -- ^ The height of an empty column (what a row must fit to be moved rather than split).
  , teMemo   :: !(Maybe [(Twip64, Twip64)])
  }

-- | One cell's content to set: items come back relative to the content
-- box's top-left.
data CellReq = CellReq
  { crBlocks  :: Seq Block
  , crStart   :: !(Int, BlockCursor)
  , crW       :: !Twip64
  , crAvail   :: !Twip64
  , crForce   :: !Bool
  , crBg      :: !(Maybe Color)
  , crCounter :: !Int
  , crMarB    :: !Twip64    -- ^ The cell's bottom margin (the last paragraph's space after may use it).
  }

data CellOut = CellOut
  { coItems   :: [Item]
  , coH       :: !Twip64
  , coResume  :: !(Maybe (Int, BlockCursor))
  , coCounter :: !Int
  , coRefs    :: [(Int, Int)]
  }

data TableOut = TableOut
  { toItems     :: [Item]
  , toBottom    :: !Twip64
  , toResume    :: !(Maybe BlockCursor)   -- ^ 'Nothing': the table is complete.
  , toCounter   :: !Int
  , toRefs      :: [(Int, Int)]
  , toPlacedAny :: !Bool                  -- ^ Some row (or row slice) was placed.
  , toRows      :: !Int
  , toNotes     :: [String]
  }

------------------------------------------------------------------------------
-- Widths

-- | Each grid column's (minimum, maximum) content width, cell margins
-- included. Cells spanning several columns spread any excess over them.
measureTable :: (Twip64 -> Seq Block -> (Twip64, Twip64)) -> Table -> [(Twip64, Twip64)]
measureTable mm t =
  let grid = tblGrid t
      n = length grid
      cells = [ c | r <- toList (Seq.take 2000 (tblRows t)), c <- toList (rowCells r), cellRowSpan c > 0 ]
      -- Strict pairs throughout: the result is kept for the document's
      -- lifetime ('leTables'), and a lazy component would hold the measured
      -- cells' shaped units alive with it.
      measured = [ (c, forceP (mm (max 1 (spanW c)) (cellBlocks c))) | c <- cells ]
      forceP (a, b) = a `seq` b `seq` (a, b)
      spanW c = sum (take (cellGridSpan c) (drop (cellGridCol c) grid))
      marg c = cmLeft (cellMar c) + cmRight (cellMar c)
      single = foldl' (\m (c, (lo, hi)) ->
                         if cellGridSpan c == 1 && cellGridCol c < n
                           then IM.insertWith (\(a, b) (x, y) -> forceP (max a x, max b y)) (cellGridCol c) (forceP (lo + marg c, hi + marg c)) m
                           else m) IM.empty measured
      base = [ IM.findWithDefault (0, 0) g single | g <- [0 .. n - 1] ]
      spread acc (c, (lo, hi)) =
        let g0 = cellGridCol c; k = max 1 (min (n - g0) (cellGridSpan c))
            cur = take k (drop g0 acc)
            needLo = lo + marg c - sum (map fst cur)
            needHi = hi + marg c - sum (map snd cur)
            addEach x = if x > 0 then x `div` fromIntegral k + 1 else 0
            upd = [ (a + addEach needLo, b + addEach needHi) | (a, b) <- cur ]
        in if cellGridSpan c > 1 && g0 < n then forcePairs (take g0 acc ++ upd ++ drop (g0 + k) acc) else acc
      forcePairs xs = foldr (\(a, b) r -> a `seq` b `seq` r) () xs `seq` xs
  in forcePairs (foldl' spread (forcePairs base) measured)

-- | The widths of a table's grid columns in a column of a width.
columnWidths :: Maybe [(Twip64, Twip64)] -> Table -> Twip64 -> [Twip64]
columnWidths mmemo t colW =
  let grid = map (max 0) (tblGrid t)
      n = max 1 (length grid)
      gsum = sum grid
      avail = max (twip64PerPt * 18) (colW - max 0 (tblIndent t))
      target = case tblWidth t of
        TwDxa w | w > 0 -> Just w
        TwPct p | p > 0 -> Just (pct50Of p colW)
        _ -> Nothing
      scaled = case target of
        Just tw | gsum > 0 -> scaleTo tw grid
        Just tw -> replicate n (tw `div` fromIntegral n)
        Nothing | gsum > 0 -> grid
                | otherwise -> replicate n (avail `div` fromIntegral n)
  in case tblLayout t of
       TblFixed -> scaled
       TblAutoFit ->
         let mins = maybe (replicate n 0) (map fst) mmemo ++ repeat 0
             w1 = zipWith max scaled mins
             total = sum w1
         in if total <= avail then w1
            else
              let minsN = take n mins
                  slackTot = sum (zipWith (\w m -> max 0 (w - m)) w1 minsN)
                  over = total - avail
              in if slackTot >= over
                   then zipWith (\w m -> let s = max 0 (w - m) in w - mulDivT s over slackTot) w1 minsN
                   else scaleTo avail minsN
  where
    scaleTo tw xs = let s = sum xs in if s <= 0 then xs else map (\x -> mulDivT x tw s) xs

------------------------------------------------------------------------------
-- Rows

-- A cell intersecting a row as the layout sees it.
data CellSlot = CellSlot
  { csCell    :: !Cell
  , csCol     :: !Int              -- ^ Grid column (the cursor key).
  , csOrigin  :: !Int              -- ^ Row its frame starts in on this page.
  , csEnd     :: !Int              -- ^ Last row it spans.
  , csStart   :: !(Int, BlockCursor)
  , csDone    :: !Bool             -- ^ All of its content was placed on earlier pages.
  }

-- A merged cell whose frame is open (started in an earlier row of this page).
data Open = Open
  { opSlot :: !CellSlot
  , opTop  :: !Twip64
  }

-- | Lay a table out from a cursor in a column whose left edge is at page x
-- @colX@, from page y @y0@ down to at most @bottom@.
layoutTable :: TEnv -> Table -> Twip64 -> Twip64 -> Twip64 -> Twip64 -> BlockCursor -> Int -> TableOut
layoutTable env t colX colW y0 bottom cur ctr0 =
  let rows = tblRows t
      nRows = Seq.length rows
      widths = columnWidths (teMemo env) t colW
      nGrid = length widths
      xs = scanl (+) 0 widths
      tableW = last xs
      shift = case tblAlign t of
        AlCenter -> max 0 ((colW - tableW) `div` 2)
        AlRight -> max 0 (colW - tableW)
        _ -> tblIndent t
      tx = colX + shift
      colXAt g = tx + xs !! max 0 (min nGrid g)
      spacing = max 0 (tblCellSpacing t)
      (startRow, cursors) = case cur of
        BCTable r m | r >= 0 && r < nRows -> (r, m)
        _ -> (0, IM.empty)
      hdrN = length (takeWhile rowHeader (toList (Seq.take 64 rows)))
      -- The slots of row i: its own cells, and merged cells continuing into
      -- it from a row above this page (only at the page's first row).
      slotsOf :: Int -> Bool -> IM.IntMap CellCursor -> [CellSlot]
      slotsOf i firstHere cm = case Seq.lookup i rows of
        Nothing -> []
        Just r -> concatMap (slot i firstHere cm) (toList (rowCells r))
      slot i firstHere cm c
        | cellRowSpan c >= 1 =
            let (st, done) = cursorFor (cellGridCol c) cm
            in [CellSlot c (cellGridCol c) i (min (nRows - 1) (i + cellRowSpan c - 1)) st done]
        | firstHere, Just cc <- IM.lookup (cellGridCol c) cm, Just (oc, oi) <- originOf i (cellGridCol c) =
            let (st, done) = cursorFor (cellGridCol c) (IM.singleton (cellGridCol c) cc)
            in [CellSlot oc (cellGridCol c) i (min (nRows - 1) (oi + cellRowSpan oc - 1)) st done]
        | otherwise = []
      cursorFor g cm = case IM.lookup g cm of
        Just (CCAt b' c') -> ((b', c'), False)
        Just CCDone -> ((0, BCStart), True)
        Nothing -> ((0, BCStart), False)
      originOf i g = go (i - 1) (256 :: Int)
        where go k lim | k < 0 || lim <= 0 = Nothing
                       | otherwise = case Seq.lookup k rows of
                           Nothing -> Nothing
                           Just r -> case [ c | c <- toList (rowCells r), cellGridCol c == g ] of
                             (c : _) | cellRowSpan c > 0 -> Just (c, k)
                             _ -> go (k - 1) (lim - 1)
      cellAt i g = case Seq.lookup i rows of
        Nothing -> Nothing
        Just r -> case [ c | c <- toList (rowCells r), cellGridCol c <= g, g < cellGridCol c + cellGridSpan c ] of
          (c : _) -> Just c
          [] -> Nothing
      leftOf i c = case Seq.lookup i rows of
        Nothing -> Nothing
        Just r -> case [ x | x <- toList (rowCells r), cellGridCol x + cellGridSpan x == cellGridCol c ] of
          (x : _) -> Just x
          [] -> Nothing
      margins c = cellMar c
      cellW c = let g = cellGridCol c in colXAt (g + cellGridSpan c) - colXAt g
      contentW c = max twip64PerPt (cellW c - cmLeft (margins c) - cmRight (margins c) - spacing)
      rotated c = cellTextDir c /= TdLrTb
      rowAt i = fromMaybe (Row Seq.empty False False RhAuto 0 0) (Seq.lookup i rows)

      -- Lay a cell's content out with a height limit.
      content :: CellSlot -> Twip64 -> Bool -> Int -> CellOut
      content s avail force ctr
        | csDone s = CellOut [] 0 Nothing ctr []
        | rotated (csCell s) =
            let c = csCell s
                spec = case rowHeight (rowAt (csOrigin s)) of
                  RhExact h -> h
                  RhAtLeast h -> h
                  RhAuto -> 0
                mt = cmTop (margins c) + cmBottom (margins c)
                natural = snd (teMinMax env (tePageH env) (cellBlocks c))
                len = if spec > mt then spec - mt else max twip64PerPt (min natural (max twip64PerPt (avail)))
                out = teCell env CellReq { crBlocks = cellBlocks c, crStart = csStart s, crW = len
                                         , crAvail = maxTwip64, crForce = True, crBg = cellShade c, crCounter = ctr
                                         , crMarB = cmBottom (margins c) }
            in out { coH = len, coResume = Nothing, coItems = [ItFrame (Frame 0 0 0 Nothing) (coItems out)]
                   , coRefs = coRefs out }
        | otherwise =
            teCell env CellReq { crBlocks = cellBlocks (csCell s), crStart = csStart s, crW = contentW (csCell s)
                               , crAvail = max 0 avail, crForce = force, crBg = cellShade (csCell s), crCounter = ctr
                               , crMarB = cmBottom (margins (csCell s)) }

      -- The frame of a slot from top to bottom: shading, content, borders.
      frameItems :: Int -> CellSlot -> Twip64 -> Twip64 -> CellOut -> Bool -> Bool -> ([Item], [Item], [Item])
      frameItems i s top bot out lastOnPage complete =
        let c = csCell s
            g = csCol s
            x0 = colXAt g + spacing `div` 2
            x1 = colXAt (g + cellGridSpan c) - spacing `div` 2
            m = margins c
            innerH = bot - top - cmTop m - cmBottom m - rowBW (csOrigin s)
            vOff | not complete = 0
                 | otherwise = case cellVAlign c of
                     VaCenter -> max 0 ((innerH - coH out) `div` 2)
                     VaBottom -> max 0 (innerH - coH out)
                     VaTop -> 0
            cx0 = x0 + cmLeft m
            cy0 = top + cmTop m + rowBW (csOrigin s)
            body = case (cellTextDir c, coItems out) of
              (TdTbRl, [ItFrame _ kids]) ->
                [ItFrame (Frame (x1 - cmRight m - vOff) cy0 1 (Just (Box 0 0 (max 0 innerH) (max 0 (x1 - x0))))) kids]
              (TdBtLr, [ItFrame _ kids]) ->
                [ItFrame (Frame (cx0 + vOff) (bot - cmBottom m) 3 (Just (Box 0 0 (max 0 innerH) (max 0 (x1 - x0))))) kids]
              _ -> translateItems cx0 (cy0 + vOff) (coItems out)
            clipped = case rowHeight (rowAt i) of
              RhExact _ -> [ItFrame (Frame 0 0 0 (Just (Box x0 top (max 0 (x1 - x0)) (max 0 (bot - top))))) body]
              _ -> body
            shade = [ ItRect (Box x0 top (max 0 (x1 - x0)) (max 0 (bot - top))) col | Just col <- [cellShade c] ]
            cb = cellBorders c
            firstOnPage = csOrigin s == firstPageRow
            topB | spacing > 0 || firstOnPage = cbTop cb
                 | otherwise = case cellAt (csOrigin s - 1) g of
                     Just a -> strongerBorder (cbTop cb) (cbBottom (cellBorders a))
                     Nothing -> cbTop cb
            leftB | spacing > 0 = cbLeft cb
                  | otherwise = case leftOf (csOrigin s) c of
                      Just a -> strongerBorder (cbLeft cb) (cbRight (cellBorders a))
                      Nothing -> cbLeft cb
            isRightmost = g + cellGridSpan c >= nGrid || spacing > 0
                          || not (isJust (cellAt (csOrigin s) (g + cellGridSpan c)))
            drawBottom = spacing > 0 || lastOnPage || csEnd s >= nRows - 1
            botB | spacing > 0 || lastOnPage = cbBottom cb
                 | otherwise = case cellAt (csEnd s + 1) g of
                     Just a -> strongerBorder (cbBottom cb) (cbTop (cellBorders a))
                     Nothing -> cbBottom cb
            rule x a y b' bd = [ ItRule (Rule x a y b' bd) | borderVisible bd ]
            borders = rule x0 top x1 top topB
                   ++ rule x0 top x0 bot leftB
                   ++ (if isRightmost then rule x1 top x1 bot (cbRight cb) else [])
                   ++ (if drawBottom then rule x0 bot x1 bot botB else [])
                   ++ rule x0 top x1 bot (cbTl2br cb) ++ rule x1 top x0 bot (cbTr2bl cb)
        in (shade, clipped, borders)
        where _ = i

      firstPageRow = startRow

      -- Place rows from i; opens are merged frames still open.
      goRows :: Int -> IM.IntMap CellCursor -> Bool -> Twip64 -> [Open] -> [[Item]] -> [[Item]] -> [[Item]] -> Int -> [(Int, Int)] -> Int -> Bool -> TableOut
      goRows i cm firstHere y opens under items over ctr refs nPlaced forceNow
        | i >= nRows || (null opens && i > startRow + 100000) =
            done Nothing y under items over ctr refs nPlaced
        | otherwise =
            let r = rowAt i
                slots = slotsOf i firstHere cm
                -- Cells whose frame ends at this row, with their content.
                ownLay = [ (s, content s (bottom - y - cellTB s) forceNow ctr) | s <- slots ]
                openEnding = [ o | o <- opens, csEnd (opSlot o) == i ]
                openLay = [ (o, content (opSlot o) (bottom - opTop o - cellTB (opSlot o)) forceNow ctr) | o <- openEnding ]
                need = maximum (0 : [ coH out + cellTB s | (s, out) <- ownLay, csEnd s == i ]
                                 ++ [ coH out + cellTB (opSlot o) - (y - opTop o) | (o, out) <- openLay ])
                minH = maximum (0 : [ cellTB s + markLine | (s, _) <- ownLay ])
                h0 = max need minH
                h = case rowHeight r of
                      RhExact x -> max twip64PerPt x
                      RhAtLeast x -> max (x + rowBW i) h0   -- the rule above the row is not part of its height (LibreOffice)
                      RhAuto -> max twip64PerPt h0
                rowBottom = y + h
                allComplete = all (\(_, out) -> not (isJust (coResume out))) ownLay
                              && all (\(_, out) -> not (isJust (coResume out))) openLay
                fits = rowBottom <= bottom && allComplete
                noSplit = rowCantSplit r || any (rotated . csCell) slots || isExactRow r
                fitsEmpty = h <= tePageH env
                rotatedRow = any (rotated . csCell) slots
            in if fits || (forceNow && rotatedRow)
                 then
                   let (u, it, ov) = placeRow i y rowBottom ownLay openLay False
                       newOpens = [ Open s y | (s, _) <- ownLay, csEnd s > i ]
                       opens' = [ o | o <- opens, csEnd (opSlot o) > i ] ++ newOpens
                       ctr' = foldl' (\c (_, out) -> max c (coCounter out)) ctr (ownLay ++ [ (opSlot o, out) | (o, out) <- openLay ])
                       refs' = refs ++ concat [ coRefs out | (s, out) <- ownLay, csEnd s == i ] ++ concat [ coRefs out | (_, out) <- openLay ]
                   in goRows (i + 1) IM.empty False rowBottom opens' (u : under) (it : items) (ov : over) ctr' refs' (nPlaced + 1) False
                 else if noSplit && fitsEmpty && not forceNow
                   then breakBefore i y opens under items over ctr refs nPlaced
                   else splitRow i r y ownLay openLay opens under items over ctr refs nPlaced forceNow

      cellTB s = cmTop (margins (csCell s)) + cmBottom (margins (csCell s)) + rowBW (csOrigin s)
      -- The width of a row's top border (the widest of its cells'), which
      -- the row's height includes: Word and LibreOffice set cell text below
      -- the border, so a ruled table grows by its rules.
      -- Memoised per row (lazily): every cell of a row asks for it.
      rowBWs = A.listArray (startRow, max startRow (nRows - 1)) [ rowBW0 i | i <- [startRow .. max startRow (nRows - 1)] ] :: A.Array Int Twip64
      rowBW i = if i >= startRow && i < nRows then rowBWs A.! i else rowBW0 i
      rowBW0 i = case Seq.lookup i rows of
        Nothing -> 0
        Just r -> maximum (0 : [ borderSpan bd | c <- toList (rowCells r), cellRowSpan c > 0
                                            , let bd = topOf i c, borderVisible bd, spacing == 0 ])
      topOf i c
        | i == firstPageRow = cbTop (cellBorders c)
        | otherwise = case cellAt (i - 1) (cellGridCol c) of
            Just a -> strongerBorder (cbTop (cellBorders c)) (cbBottom (cellBorders a))
            Nothing -> cbTop (cellBorders c)
      rowBotBW i = case Seq.lookup i rows of
        Nothing -> 0
        Just r -> maximum (0 : [ borderSpan (cbBottom (cellBorders c)) | c <- toList (rowCells r)
                                            , borderVisible (cbBottom (cellBorders c)), spacing == 0 ])
      markLine = twip64PerPt * 6
      isExactRow r = case rowHeight r of
        RhExact _ -> True
        _ -> False

      placeRow i y rowBottom ownLay openLay lastOnPage =
        let ending = [ (s, y, out) | (s, out) <- ownLay, csEnd s == i ] ++ [ (opSlot o, opTop o, out) | (o, out) <- openLay ]
            parts = [ frameItems i s top rowBottom out lastOnPage True | (s, top, out) <- ending ]
        in (concat [ a | (a, _, _) <- parts ], concat [ b' | (_, b', _) <- parts ], concat [ c | (_, _, c) <- parts ])

      -- The page ends before row i: close any merged frames at y.
      breakBefore i y opens under items over ctr refs nPlaced
        | nPlaced == 0 && null opens = TableOut [] y0 (Just cur) ctr0 [] False 0 []
        | otherwise =
            let closed = [ (o, content (opSlot o) (y - opTop o - cellTB (opSlot o)) False ctr) | o <- opens ]
                parts = [ frameItems i (opSlot o) (opTop o) y out True False | (o, out) <- closed ]
                cm = if null closed then IM.empty
                     else IM.fromList ([ (csCol (opSlot o), toCC out) | (o, out) <- closed ]
                                       ++ [ (csCol s, CCAt 0 BCStart) | s <- slotsOf i True IM.empty, csCol s `notElem` map (csCol . opSlot . fst) closed ])
                resume = mkResume i cm
            in done (Just resume) y (concat [ a | (a, _, _) <- parts ] : under) (concat [ b' | (_, b', _) <- parts ] : items)
                    (concat [ c | (_, _, c) <- parts ] : over) ctr refs nPlaced

      -- Split row i at the bottom.
      -- The cells were already laid out against the page bottom by the row
      -- that did not fit (the same arguments): reuse them, laying out only
      -- the open merged cells that do not end in this row.
      splitRow i r y ownLay openLay0 opens under items over ctr refs nPlaced forceNow =
        let avail s top = bottom - top - cellTB s
            ending = [ csCol (opSlot o) | (o, _) <- openLay0 ]
            openLay = openLay0 ++ [ (o, content (opSlot o) (avail (opSlot o) (opTop o)) forceNow ctr)
                                  | o <- opens, csCol (opSlot o) `notElem` ending ]
            advanced = any (\(s, out) -> progressed s out) ownLay || any (\(o, out) -> progressed (opSlot o) out) openLay
            exact = isExactRow r
        in if not advanced && not forceNow
             then breakBefore i y opens under items over ctr refs nPlaced
             else
               let rowBottom = if exact then min bottom (y + (case rowHeight r of RhExact x -> x; _ -> 0)) else bottom
                   parts = [ frameItems i s y rowBottom out True (not (isJust (coResume out))) | (s, out) <- ownLay ]
                        ++ [ frameItems i (opSlot o) (opTop o) rowBottom out True (not (isJust (coResume out))) | (o, out) <- openLay ]
                   entries = [ (csCol s, toCC out) | (s, out) <- ownLay, not exact || True ]
                          ++ [ (csCol (opSlot o), toCC out) | (o, out) <- openLay ]
                   cm = IM.fromList entries
                   allDone = all (\(_, v) -> case v of CCDone -> True; _ -> False) entries
                   ctr' = foldl' (\c (_, out) -> max c (coCounter out)) ctr (ownLay ++ [ (opSlot o, out) | (o, out) <- openLay ])
                   refs' = refs ++ concatMap (coRefs . snd) ownLay ++ concatMap (coRefs . snd) openLay
                   under' = concat [ a | (a, _, _) <- parts ] : under
                   items' = concat [ b' | (_, b', _) <- parts ] : items
                   over' = concat [ c | (_, _, c) <- parts ] : over
               in if exact || allDone
                    then -- the row is finished here (an exact row's overflow is clipped)
                         goRowsAfter (i + 1) rowBottom under' items' over' ctr' refs' (nPlaced + 1)
                    else done (Just (mkResume i cm)) rowBottom under' items' over' ctr' refs' (nPlaced + 1)

      lastRowOf resume = case resume of
        Nothing -> nRows - 1
        Just (BCTable r m) | IM.null m -> r - 1
                           | otherwise -> r
        Just _ -> 0

      goRowsAfter i y under items over ctr refs nPlaced
        | i >= nRows = done Nothing y under items over ctr refs nPlaced
        | otherwise = done (Just (mkResume i IM.empty)) y under items over ctr refs nPlaced

      progressed s out = not (csDone s) && (coH out > 0 || not (isJust (coResume out))) && coResume out /= Just (csStart s)

      toCC out = case coResume out of
        Nothing -> CCDone
        Just (b', c') -> CCAt b' c'

      mkResume i cm
        | i == 0 && IM.null cm = BCStart
        | otherwise = BCTable i cm

      done resume y0' under items over ctr refs nPlaced =
        let y = y0'
            lastBW = if nPlaced > 0 then rowBotBW (lastRowOf resume) else 0
            frame = if spacing > 0 && nPlaced > 0
                      then let bb = tblBorders t
                               x0 = tx; x1 = tx + tableW
                               rl a b' c d bd = [ ItRule (Rule a b' c d bd) | borderVisible bd ]
                           in rl x0 y0 x1 y0 (bbTop bb) ++ rl x0 y x1 y (bbBottom bb)
                              ++ rl x0 y0 x0 y (bbLeft bb) ++ rl x1 y0 x1 y (bbRight bb)
                      else []
        in TableOut { toItems = concat (reverse under) ++ concat (reverse items) ++ concat (reverse over) ++ frame, toBottom = y + lastBW, toResume = resume
                    , toCounter = ctr, toRefs = refs, toPlacedAny = nPlaced > 0, toRows = nPlaced, toNotes = [] }

      -- Header rows repeated at the top of a continuation page.
      repeatHdr = startRow > 0 && hdrN > 0 && startRow >= hdrN
      hdrOut = layHeaders 0 y0 [] [] [] ctr0
      layHeaders i y under items over ctr
        | i >= hdrN = Just (y, under, items, over, ctr)
        | otherwise =
            let slots = slotsOf i False IM.empty
                lay = [ (s, content s maxTwip64 True ctr) | s <- slots ]
                need = maximum (0 : [ coH out + cellTB s | (s, out) <- lay ])
                h = case rowHeight (rowAt i) of
                  RhExact x -> max twip64PerPt x
                  RhAtLeast x -> max (x + rowBW i) need
                  RhAuto -> max twip64PerPt need
                parts = [ frameItems i s y (y + h) out False True | (s, out) <- lay ]
            in layHeaders (i + 1) (y + h) (concat [ a | (a, _, _) <- parts ] : under) (concat [ b' | (_, b', _) <- parts ] : items)
                          (concat [ c | (_, _, c) <- parts ] : over) ctr
  in case (repeatHdr, hdrOut) of
       (True, Just (yH, u, it, ov, _))
         | yH - y0 <= tePageH env `div` 2 && (yH <= bottom || teForce env) ->
             let res = goRows startRow cursors True yH [] u it ov ctr0 [] 0 (teForce env)
             in if toPlacedAny res then res else res { toItems = [], toBottom = y0 }
       _ -> goRows startRow cursors True y0 [] [] [] [] ctr0 [] 0 (teForce env)
