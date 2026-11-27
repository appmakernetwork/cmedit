{-# OPTIONS_GHC -fno-omit-yields #-}
-- | DrawingML 2D charts for the graphical page view (plan 0043, workstream
-- E): a 'ChartIR' and a box in, drawing commands out.
--
-- __The signature of 'renderChart' is a frozen contract__
-- (@docs\/plans\/incomplete\/0043-contracts.md@); workstream E owns the body
-- and everything else in this module.
--
-- A chart is a non-paginating object: its box comes from the XML
-- (@wp:extent@), it is drawn only by the page job that paints its page, and
-- it knows nothing about where on the page it sits ("Cmedit.DocObject"'s
-- object-local space).
module Cmedit.Chart
  ( renderChart
  ) where

import Cmedit.DocModel
import Cmedit.DocObject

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
