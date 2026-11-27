{-# OPTIONS_GHC -fno-omit-yields #-}
-- | DrawingML 2D charts for the graphical page view (plan 0043, workstream
-- E): a 'ChartIR' and a box in, drawing commands out.
--
-- __'ChartParseEnv' and the signatures of 'parseChart' and 'renderChart'
-- are a frozen contract__ (@docs\/plans\/incomplete\/0043-contracts.md@);
-- workstream E owns the bodies and everything else in this module. E owns
-- both halves, the parser and the renderer, so 'ChartIR' is produced and
-- consumed by one pair of hands; workstream A only calls 'parseChart' on the
-- chart part it resolved.
--
-- A chart is a non-paginating object: its box comes from the XML
-- (@wp:extent@), it is drawn only by the page job that paints its page, and
-- it knows nothing about where on the page it sits ("Cmedit.DocObject"'s
-- object-local space).
module Cmedit.Chart
  ( -- * Parsing
    ChartParseEnv(..)
  , parseChart
    -- * Rendering
  , renderChart
  ) where

import Cmedit.DocModel
import Cmedit.DocObject
import Cmedit.XmlNs (Element, RelLookup)

-- | What 'parseChart' needs from the document parser.
data ChartParseEnv = ChartParseEnv
  { ceTheme :: !Theme
      -- ^ For scheme colours (@a:schemeClr@) and the accent cycle
      -- ('chAccents').
  , ceBase  :: !RunProps
      -- ^ The document's default run properties: the starting point of
      -- 'chText' (the parser then applies the chart's own @c:txPr@; with
      -- none, Word's chart default of 10 pt).
  , ceRels  :: RelLookup
      -- ^ The /chart part's/ relationships. A 'ChartIR' holds no pictures
      -- (a picture fill becomes a flat colour and a note), so today this
      -- only tells the parser that a fill /was/ a picture; it is here so
      -- that E can lift that limit without a signature change.
  }

-- | Read a chart part: the element is its root, @c:chartSpace@.
--
-- The contract: total for any element (the wrong root, an empty one, a
-- tree cut by a node budget) and bounded by 'maxChartPoints' per series
-- whatever @c:ptCount@ claims (only the @c:pt@ elements present are read);
-- every number in the result is finite; every 'Text' is detached (an
-- 'Element''s already are). 'Nothing' means "not a chart this module can
-- show": the caller places an 'ObjPlaceholder'. The strings are notes for
-- 'dmNotes' ("3D chart shown flat"), short and without a trailing period.
--
-- PLACEHOLDER (WS E): reads nothing.
parseChart :: ChartParseEnv -> Element -> (Maybe ChartIR, [String])
parseChart _ _ = (Nothing, ["charts are not read yet"])

-- | Draw a chart into a box of the given width and height.
--
-- The contract: the result's 'orW' and 'orH' are exactly the width and
-- height given (clamped at 0) and 'orBase' equals 'orH'; the commands stay
-- inside the box; the function is total for every 'ChartIR' (empty series,
-- all-zero pies, non-positive values on a logarithmic axis, a zero-sized
-- box) and its work is bounded by 'maxChartPoints' per series and
-- 'maxChartTicks' per axis whatever the IR says. Text goes through the
-- 'TextKit' only.
--
-- PLACEHOLDER (WS E): a labelled placeholder box and a note.
renderChart :: TextKit -> ChartIR -> Twip64 -> Twip64 -> ObjResult
renderChart kit ch w h =
  (placeholderObj kit (chText ch) w h "Chart") { orNotes = ["charts are not drawn yet"] }
