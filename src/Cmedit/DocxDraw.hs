{-# OPTIONS_GHC -fno-omit-yields #-}
-- | DrawingML, VML and cached-SmartArt drawings for the graphical page
-- view (plan 0043, workstream D): a 'Drawing' in, drawing commands out.
--
-- __'DrawEnv', 'BoxLayout' and the signature of 'renderDrawing' are a
-- frozen contract__ (@docs\/plans\/incomplete\/0043-contracts.md@);
-- workstream D owns the body and everything else in this module (with
-- "Cmedit.DocxPreset" and "Cmedit.DocxVml").
--
-- __Why an environment of callbacks.__ A shape may hold a text box, and a
-- text box holds paragraphs and tables: the typesetter's job. The
-- typesetter ("Cmedit.DocLayout") in turn places drawings. 'deLayout' is
-- how that circle is cut: the painter hands this module a function that
-- lays a story out in a box, so this module imports neither the layout nor
-- the painter, and the layout never imports this module (a drawing's size
-- is in the XML; only the painter calls 'renderDrawing').
module Cmedit.DocxDraw
  ( DrawEnv(..)
  , BoxLayout(..)
  , nullDrawEnv
  , renderDrawing
  ) where

import Data.Sequence (Seq)

import Cmedit.DocModel
import Cmedit.DocObject
import Cmedit.Image (Image)
import Cmedit.Scene (Cmd, Scene)

-- | A story laid out in a column: what the block-layout callback returns.
data BoxLayout = BoxLayout
  { blHeight :: !Twip64   -- ^ The height the content needs (it may exceed the box; the caller clips).
  , blCmds   :: [Cmd]
      -- ^ In points, y-down, origin at the top-left of the column the
      -- content was laid out in.
  , blNotes  :: [String]
  } deriving (Show)

-- | What 'renderDrawing' needs from the painter.
data DrawEnv = DrawEnv
  { deKit    :: TextKit
      -- ^ For WordArt and placeholder labels.
  , deLayout :: Twip64 -> Seq Block -> BoxLayout
      -- ^ Lay a text box's blocks out in a column of the given width,
      -- unpaginated (one tall column, no floats, no footnotes). The
      -- callback already carries the nesting depth: called from inside a
      -- text box that is itself 'maxShapeNestDepth' deep it returns an
      -- empty layout with a note, so recursion through
      -- text-box-in-text-box is bounded even if this module forgets to
      -- count.
  , deImage  :: ImageRef -> Maybe Image
      -- ^ A decoded raster picture, cropped and scaled as the page job saw
      -- fit; 'Nothing' when the member was missing, undecodable or past the
      -- page's image budget (draw a placeholder).
  , deSvg    :: ImageRef -> Maybe Scene
      -- ^ A parsed SVG picture (@asvg:svgBlip@), preferred over 'deImage'
      -- when present.
  , deObject :: Object -> Twip64 -> Twip64 -> ObjResult
      -- ^ Render an object nested in a group ('SkObject': a chart or an
      -- equation in a canvas) into a box of the given size. Provided by the
      -- painter so this module does not import "Cmedit.Chart" or
      -- "Cmedit.MathLayout".
  , deBase   :: RunProps
      -- ^ The document's default run properties, for placeholder labels.
  }

-- | An environment that lays out nothing and has no pictures (tests).
nullDrawEnv :: DrawEnv
nullDrawEnv = DrawEnv
  { deKit = nullTextKit
  , deLayout = \_ _ -> BoxLayout 0 [] []
  , deImage = const Nothing
  , deSvg = const Nothing
  , deObject = \_ w h -> emptyObj w h
  , deBase = defaultRunProps }

-- | Draw a drawing into a box of the given width and height (the
-- placement's extent; the drawing's own 'drW' × 'drH' space is scaled onto
-- it).
--
-- The contract: 'orW' and 'orH' are the size given (clamped at 0) and
-- 'orBase' equals 'orH'; commands are in object-local points; text-box
-- content is clipped to its shape's box; a rotated shape may draw outside
-- the placement box (as Word does). Total for every 'Drawing': a zero
-- extent, a zero child extent in a group, an unknown preset, a guide that
-- divides by zero or refers to itself all draw something sensible or
-- nothing, never an exception; nesting is bounded by 'maxShapeNestDepth'.
--
-- PLACEHOLDER (WS D): a labelled placeholder box and a note.
renderDrawing :: DrawEnv -> Drawing -> Twip64 -> Twip64 -> ObjResult
renderDrawing env _dr w h =
  (placeholderObj (deKit env) (deBase env) w h "Drawing") { orNotes = ["drawings are not drawn yet"] }
