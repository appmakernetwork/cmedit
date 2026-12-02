{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
-- | Floating objects for the graphical page view's typesetter (plan 0043,
-- workstream C), and the page-space geometry the layout modules share.
--
-- A float (@wp:anchor@) is positioned relative to a reference box (the
-- page, the margins, the column, the anchoring paragraph, …) and, unless it
-- is set behind or in front of the text, cuts an /exclusion/ out of the
-- lines beside it. This module turns a 'FloatObj' plus the reference boxes
-- of the page it lands on into a page-space 'Box', and answers "where on
-- this line may text go" for a set of exclusions.
--
-- Two simplifications, both noted on the page by the layout when they
-- apply: a tight or through wrap is the bounding box ('WrapTight' and
-- 'WrapThrough' wrap like 'WrapSquare'), and text runs on /one/ side of a
-- float, never both (for 'WsBoth' and 'WsLargest' the wider side).
--
-- Everything here is pure, total and integer.
module Cmedit.DocLayoutFloat
  ( -- * Moving laid-out items
    translateItems
  , translateItem
  , borderSpan
    -- * Placing a float
  , FloatRefs(..)
  , resolveFloat
    -- * Exclusions
  , Excl(..)
  , ExclKind(..)
  , exclusionOf
  , lineInterval
  , lineIntervals
  , clearBelow
  , minWrapWidth
  ) where

import Data.List (foldl')

import Cmedit.DocLayoutTypes
import Cmedit.DocModel

------------------------------------------------------------------------------
-- Moving items

-- | Shift laid-out items by a page-space offset. A frame's children stay in
-- the frame's own coordinates; only its origin moves.
translateItems :: Twip64 -> Twip64 -> [Item] -> [Item]
translateItems 0 0 = id
translateItems dx dy = map (translateItem dx dy)

translateItem :: Twip64 -> Twip64 -> Item -> Item
translateItem dx dy it = case it of
  ItGlyphs pr -> ItGlyphs pr { prX = prX pr + dx, prBase = prBase pr + dy
                             , prTop = prTop pr + dy, prBottom = prBottom pr + dy
                             , prDecor = decor (prDecor pr) }
  ItRect b c -> ItRect (box b) c
  ItRule r -> ItRule r { ruX0 = ruX0 r + dx, ruX1 = ruX1 r + dx, ruY0 = ruY0 r + dy, ruY1 = ruY1 r + dy }
  ItObject o -> ItObject o { poBox = box (poBox o) }
  ItField f -> ItField f { pfX = pfX f + dx, pfBase = pfBase f + dy, pfTop = pfTop f + dy
                         , pfBottom = pfBottom f + dy, pfDecor = decor (pfDecor f) }
  ItFrame fr kids -> ItFrame fr { frX = frX fr + dx, frY = frY fr + dy } kids
  where
    box b = b { bxX = bxX b + dx, bxY = bxY b + dy }
    decor d = d { dcUlY = dcUlY d + dy, dcStY = dcStY d + dy }

-- | How much room a border takes across its line: its width, three widths
-- for a double rule (line, gap, line) and five for a triple, as Word and
-- LibreOffice reserve it (a double 1.5 pt table rule moves the text 4.5 pt).
borderSpan :: Border -> Twip64
borderSpan b
  | not (borderVisible b) = 0
  | otherwise = case bdStyle b of
      BsDouble -> 3 * bdWidth b
      BsTriple -> 5 * bdWidth b
      _ -> bdWidth b

------------------------------------------------------------------------------
-- Positioning

-- | The reference boxes a float on this page can be positioned against,
-- in page space.
data FloatRefs = FloatRefs
  { rfPage   :: !Box      -- ^ The whole page.
  , rfMargin :: !Box      -- ^ Inside the page margins.
  , rfColumn :: !Box      -- ^ The column the anchor is in (its full height is the margin box's).
  , rfParaY  :: !Twip64   -- ^ Top of the anchoring paragraph on this page.
  , rfLineY  :: !Twip64   -- ^ Top of the anchor's line (the paragraph's first line here).
  , rfCharX  :: !Twip64   -- ^ Where the anchoring character is (the paragraph's left edge here).
  , rfEvenPage :: !Bool   -- ^ For inside\/outside alignment.
  } deriving (Eq, Show)

-- | Where a float goes on the page: its box in page space, kept on the
-- page (a float is moved, never cut, when its offset would put it off an
-- edge; one larger than the page is pinned to the top-left corner).
resolveFloat :: FloatRefs -> FloatObj -> Box
resolveFloat rf fo =
  let w = max 0 (foW fo); h = max 0 (foH fo)
      pg = rfPage rf
      (hx0, hx1) = hRef (fpRel (foPosH fo))
      (vy0, vy1) = vRef (fpRel (foPosV fo))
      x = place (fpPlace (foPosH fo)) hx0 hx1 w
      y = place (fpPlace (foPosV fo)) vy0 vy1 h
      x' = clampInto (bxX pg) (boxRight pg) w x
      y' = clampInto (bxY pg) (boxBottom pg) h y
  in Box x' y' w h
  where
    hRef rel = let pg = rfPage rf; mg = rfMargin rf; col = rfColumn rf in case rel of
      RelPage -> (bxX pg, boxRight pg)
      RelMargin -> (bxX mg, boxRight mg)
      RelColumn -> (bxX col, boxRight col)
      RelParagraph -> (bxX col, boxRight col)
      RelCharacter -> (rfCharX rf, rfCharX rf)
      RelLine -> (bxX col, boxRight col)
      RelLeftMargin -> (bxX pg, bxX mg)
      RelRightMargin -> (boxRight mg, boxRight pg)
      RelInsideMargin -> if rfEvenPage rf then (boxRight mg, boxRight pg) else (bxX pg, bxX mg)
      RelOutsideMargin -> if rfEvenPage rf then (bxX pg, bxX mg) else (boxRight mg, boxRight pg)
      RelTopMargin -> (bxX mg, boxRight mg)
      RelBottomMargin -> (bxX mg, boxRight mg)
    vRef rel = let pg = rfPage rf; mg = rfMargin rf in case rel of
      RelPage -> (bxY pg, boxBottom pg)
      RelMargin -> (bxY mg, boxBottom mg)
      RelColumn -> (bxY mg, boxBottom mg)
      RelParagraph -> (rfParaY rf, rfParaY rf)
      RelLine -> (rfLineY rf, rfLineY rf)
      RelCharacter -> (rfLineY rf, rfLineY rf)
      RelTopMargin -> (bxY pg, bxY mg)
      RelBottomMargin -> (boxBottom mg, boxBottom pg)
      RelInsideMargin -> (bxY pg, bxY mg)
      RelOutsideMargin -> (boxBottom mg, boxBottom pg)
      RelLeftMargin -> (bxY mg, boxBottom mg)
      RelRightMargin -> (bxY mg, boxBottom mg)
    place pl a b size = case pl of
      FpOffset o -> a + clampTwip64 o
      FpAlign al -> case al of
        FaStart -> a
        FaCenter -> a + ((b - a) - size) `div` 2
        FaEnd -> b - size
        -- Inside and outside follow the binding: across, inside is the
        -- left on an odd page and the right on an even one; down (Word's
        -- top-bound reading), inside is the top on an odd page and the
        -- bottom on an even one. Outside is the mirror of each. (LibreOffice
        -- puts both at the top vertically; Word does not.)
        FaInside -> if rfEvenPage rf then b - size else a
        FaOutside -> if rfEvenPage rf then a else b - size
    clampInto lo hi size v
      | size >= hi - lo = lo
      | v < lo = lo
      | v + size > hi = hi - size
      | otherwise = v

------------------------------------------------------------------------------
-- Exclusions

data ExclKind
  = ExTopBottom          -- ^ No text beside it at all.
  | ExSide !WrapSide     -- ^ Text on one side of it.
  deriving (Eq, Show)

-- | The area a wrapped float keeps text out of: its box grown by its
-- distances from text.
data Excl = Excl
  { exBox  :: !Box
  , exKind :: !ExclKind
  } deriving (Eq, Show)

-- | The exclusion of a float placed at a box, or 'Nothing' for a float the
-- text ignores (no wrap: behind or in front).
exclusionOf :: FloatObj -> Box -> Maybe Excl
exclusionOf fo b =
  let grow = Box (bxX b - max 0 (foDistL fo)) (bxY b - max 0 (foDistT fo))
                 (bxW b + max 0 (foDistL fo) + max 0 (foDistR fo))
                 (bxH b + max 0 (foDistT fo) + max 0 (foDistB fo))
  in case foWrap fo of
       WrapNone -> Nothing
       WrapTopBottom -> Just (Excl grow ExTopBottom)
       WrapSquare s -> Just (Excl grow (ExSide s))
       WrapTight s -> Just (Excl grow (ExSide s))
       WrapThrough s -> Just (Excl grow (ExSide s))

-- | The narrowest stretch of a line worth putting text in beside a float
-- (Word leaves a gap narrower than about this empty).
minWrapWidth :: Twip64
minWrapWidth = 18 * twip64PerPt

-- | Where text may go on a line occupying @[y, y + h)@ whose unobstructed
-- extent is @[l, r)@ (page x): @Right (l', r')@, or @Left y'@ when no
-- usable stretch is left and the line must move down to @y'@ (strictly
-- below @y@).
lineInterval :: [Excl] -> Twip64 -> Twip64 -> (Twip64, Twip64) -> Either Twip64 (Twip64, Twip64)
lineInterval exs y h (l0, r0) = go exs (l0, r0) Nothing
  where
    hh = max 1 h
    go [] (l, r) blocked = case blocked of
      Just y' -> Left y'
      Nothing | r - l >= min minWrapWidth (r0 - l0) -> Right (l, r)
              | otherwise -> Left (nextBottom y)
    go (e : es) (l, r) blocked
      | not (overlapV e) || not (overlapH e l r) = go es (l, r) blocked
      | otherwise = case exKind e of
          ExTopBottom -> go es (l, r) (Just (maxJ blocked (boxBottom (exBox e))))
          ExSide side ->
            let b = exBox e
                left = (l, min r (bxX b))
                right = (max l (boxRight b), r)
                wl = snd left - fst left
                wr = snd right - fst right
                pick = case side of
                  WsLeft -> left
                  WsRight -> right
                  _ -> if wl >= wr then left else right
                (pl, pr) = pick
            in if pr - pl < min minWrapWidth (r0 - l0)
                 then go es (l, r) (Just (maxJ blocked (boxBottom b)))
                 else go es (pl, pr) blocked
    overlapV e = let b = exBox e in bxY b < y + hh && boxBottom b > y
    overlapH e l r = let b = exBox e in bxX b < r && boxRight b > l
    maxJ m v = maybe v (max v) m
    nextBottom yy = let bs = [ boxBottom (exBox e) | e <- exs, boxBottom (exBox e) > yy ]
                    in if null bs then yy + hh else foldl' min (head bs) bs

-- | Like 'lineInterval', but a float that lets text run on both of its
-- sides ('WsBoth') splits the line into two stretches, left to right (at
-- most four in all): Word and LibreOffice set a line on both sides of a
-- float in the middle of a column.
lineIntervals :: [Excl] -> Twip64 -> Twip64 -> (Twip64, Twip64) -> Either Twip64 [(Twip64, Twip64)]
lineIntervals exs y h (l0, r0) =
  let hh = max 1 h
      minW = min minWrapWidth (r0 - l0)
      overlapV e = let b = exBox e in bxY b < y + hh && boxBottom b > y
      relevant = [ e | e <- exs, overlapV e ]
      cut ivs e = concatMap (cutOne e) ivs
      cutOne e (l, r)
        | not (bxX b < r && boxRight b > l) = [(l, r)]
        | otherwise = case exKind e of
            ExTopBottom -> []
            ExSide side ->
              let left = (l, min r (bxX b)); right = (max l (boxRight b), r)
                  ok (a, c) = c - a >= minW
                  w (a, c) = c - a
              in case side of
                   WsLeft -> filter ok [left]
                   WsRight -> filter ok [right]
                   WsLargest -> filter ok [if w left >= w right then left else right]
                   WsBoth -> filter ok [left, right]
        where b = exBox e
      ivs = take 4 (foldl' cut [(l0, r0)] relevant)
      bottoms = [ boxBottom (exBox e) | e <- relevant, boxBottom (exBox e) > y ]
  in if null ivs
       then Left (if null bottoms then y + hh else foldl' min (head bottoms) bottoms)
       else Right ivs

-- | Below which y a line break that clears floats on a side may start a
-- line (the bottom of the lowest exclusion on that side overlapping @y@).
clearBelow :: BreakClear -> [Excl] -> Twip64 -> Twip64 -> Twip64 -> Twip64
clearBelow clr exs mid y _ =
  let relevant e = case clr of
        ClearNone -> False
        ClearAll -> True
        ClearLeft -> bxX (exBox e) < mid
        ClearRight -> boxRight (exBox e) > mid
      bs = [ boxBottom (exBox e) | e <- exs, relevant e, boxBottom (exBox e) > y, bxY (exBox e) <= y ]
  in foldl' max y bs
