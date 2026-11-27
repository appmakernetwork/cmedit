{-# OPTIONS_GHC -fno-omit-yields #-}
-- | DrawingML, VML and cached-SmartArt drawings for the graphical page
-- view (plan 0043, workstream D): a 'Drawing' in, drawing commands out.
--
-- __'DrawParseEnv', 'VmlObject', 'DrawEnv', 'BoxLayout' and the
-- signatures of 'parseDrawing', 'parsePicture', 'parseVml' and
-- 'renderDrawing' are a frozen contract__
-- (@docs\/plans\/incomplete\/0043-contracts.md@); workstream D owns the
-- bodies and everything else in this module (with "Cmedit.DocxPreset" and
-- "Cmedit.DocxVml"). D owns both halves, the parsers and the renderer;
-- workstream A calls the parsers where it meets a drawing and supplies,
-- through 'DrawParseEnv', everything that is A's (relationships, other
-- parts, the body parser for text-box content), so this module imports
-- none of A's modules.
--
-- __Why an environment of callbacks.__ A shape may hold a text box, and a
-- text box holds paragraphs and tables: the typesetter's job. The
-- typesetter ("Cmedit.DocLayout") in turn places drawings. 'deLayout' is
-- how that circle is cut: the painter hands this module a function that
-- lays a story out in a box, so this module imports neither the layout nor
-- the painter, and the layout never imports this module (a drawing's size
-- is in the XML; only the painter calls 'renderDrawing').
module Cmedit.DocxDraw
  ( -- * Parsing
    DrawParseEnv(..)
  , nullDrawParseEnv
  , parseDrawing
  , parsePicture
  , VmlObject(..)
  , parseVml
    -- * Rendering
  , DrawEnv(..)
  , BoxSpec(..)
  , BoxLayout(..)
  , nullDrawEnv
  , renderDrawing
  ) where

import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)

import Cmedit.DocModel
import Cmedit.DocObject
import Cmedit.Image (Image)
import Cmedit.Scene (Cmd, Color, Scene)
import Cmedit.XmlNs (Element, RelLookup, RelTarget, noRels)

------------------------------------------------------------------------------
-- Parsing

-- | What the drawing parsers need from the document parser (workstream A).
-- Every function in it is pure and total.
data DrawParseEnv = DrawParseEnv
  { dpRels      :: RelLookup
      -- ^ The relationships of the part the element came from (the body, a
      -- header, a diagram drawing part): @r:embed@ on a blip, @r:id@ on a
      -- @c:chart@, @r:dm@ on a diagram.
  , dpRelsOfKind :: Text -> [RelTarget]
      -- ^ The same part's relationships of one type (the last segment of
      -- the type URI, as in 'Cmedit.XmlNs.RelPart': @"diagramDrawing"@), in
      -- the part's own order. For targets that are reached by type and not
      -- by an id in the markup; see 'parseDrawing' on SmartArt.
  , dpPart      :: Text -> Maybe (Element, RelLookup)
      -- ^ Another part of the package by canonical member name, parsed,
      -- with /its/ relationships: how SmartArt reaches its cached
      -- @word\/diagrams\/drawing*.xml@. A serves it from the parts it
      -- read under the package's byte and part budgets, so 'Nothing' is
      -- "absent, unreadable or over budget" (draw a placeholder).
  , dpTextBox   :: Maybe Color -> Element -> Seq Block
      -- ^ The blocks of a @w:txbxContent@ element, parsed by A's body
      -- parser with the document's styles: paragraphs carry 'parOrd' @-1@,
      -- and footnote references and floats are dropped. The colour is the
      -- shape's own text colour (its @wps:style@'s @a:fontRef@, resolved by
      -- this module against the theme): when given, it replaces the
      -- /automatic/ colour of the box's text, which is how a default Word
      -- shape gets white text on its accent fill. Explicitly coloured runs
      -- keep their colour. A bounds the
      -- nesting ('maxShapeNestDepth': past it the result is empty), so a
      -- text box in a text box in a text box terminates even if this module
      -- does not count.
  , dpObject    :: RelLookup -> Element -> Maybe Object
      -- ^ An @a:graphicData@ child this module does not own, met inside a
      -- group or a canvas (a @c:chart@ reference): A resolves it (calling
      -- "Cmedit.Chart") so this module imports no other object workstream.
      -- 'Nothing' draws a placeholder.
  , dpTheme     :: !Theme
      -- ^ Scheme colours for @a:schemeClr@.
  , dpThemeXml  :: !(Maybe Element)
      -- ^ The theme part's root (@a:theme@), for what 'Theme' does not
      -- carry: the format scheme's fill and line styles that a shape's
      -- @wps:style@ refers to (@a:fillRef idx@, @a:lnRef idx@).
  , dpBase      :: !RunProps
      -- ^ The document's default run properties: the starting point when
      -- DrawingML text (@a:txBody@ in a SmartArt node) is mapped onto
      -- 'Par's.
  }
-- (There is no alternate-content predicate here: an 'Element' never
-- contains an @mc:AlternateContent@, 'Cmedit.XmlNs.takeElement' having
-- already replaced each with its selected branch.)

-- | An environment with no package behind it (tests).
nullDrawParseEnv :: DrawParseEnv
nullDrawParseEnv = DrawParseEnv
  { dpRels = noRels, dpRelsOfKind = const [], dpPart = const Nothing
  , dpTextBox = \_ _ -> Seq.empty
  , dpObject = \_ _ -> Nothing, dpTheme = defaultTheme, dpThemeXml = Nothing
  , dpBase = defaultRunProps }

-- | Read a DrawingML drawing into the placement's extent (the two
-- 'Twip64's: @wp:extent@, which becomes 'drW' and 'drH').
--
-- The element is the content of an @a:graphicData@, or a cached SmartArt
-- root: one of @wps:wsp@ (a shape), @wpg:wgp@ (a group), @wpc:wpc@ (a
-- canvas), @lc:lockedCanvas@ (a drawing pasted from PowerPoint or Excel),
-- @pic:pic@ (a picture, when the caller wants it as a drawing),
-- @dgm:relIds@ (SmartArt) or @dsp:drawing@ (SmartArt's cached drawing
-- itself).
--
-- __The SmartArt hop.__ @dgm:relIds@ names four parts by id, none of them
-- the cached drawing. That one is reached in two steps: resolve @r:dm@
-- through 'dpRels' to the diagram /data/ part and fetch it with 'dpPart';
-- in it, @dgm:dataModel\/dgm:extLst\/a:ext\/dsp:dataModelExt@ carries a
-- @relId@, which is resolved through the /body/ part's 'dpRels' again (the
-- relationship belongs to the part that holds the drawing, not to the data
-- part). When the extension is missing, take the first target of
-- @dpRelsOfKind "diagramDrawing"@. Fetch that part with 'dpPart' (its
-- root is @dsp:drawing@) and parse it with /its own/ relationships for the
-- pictures inside it. No cached drawing at all is a placeholder shape and a
-- note; the live layout is never computed. A parses the @wp:inline@ \/ @wp:anchor@ wrapper itself
-- (position, wrap, extent: those are layout's) and calls this for what is
-- inside.
--
-- The contract: total for any element; groups and text boxes are cut at
-- 'maxShapeNestDepth'; a blip whose relationship is external or missing
-- becomes a placeholder, never an 'ImageRef'; every 'Text' is detached.
-- 'Nothing' means the element is none of the above: the caller places an
-- 'ObjPlaceholder'. The strings are notes for 'dmNotes'.
--
-- PLACEHOLDER (WS D): reads nothing.
parseDrawing :: DrawParseEnv -> Twip64 -> Twip64 -> Element -> (Maybe Drawing, [String])
parseDrawing _ _ _ _ = (Nothing, ["drawings are not read yet"])

-- | Read a @pic:pic@ element as a plain picture: its blip's member
-- (@a:blip r:embed@, resolved through 'dpRels'), an @asvg:svgBlip@ beside
-- it, the crop (@a:srcRect@) and opacity. What A calls for the common case
-- of an inline photograph, so that it becomes a cheap 'ObjImage' rather
-- than a one-shape 'Drawing', and what this module uses for pictures inside
-- groups.
--
-- 'Nothing' when there is no usable internal blip (EMF and WMF members
-- included: they cannot be decoded), __and also for any picture that is
-- more than a plain rectangle of pixels__: one with a rotation or a flip
-- in its @a:xfrm@, an outline (@a:ln@ with a fill), a geometry other than
-- @prstGeom "rect"@, or effects. For those A falls through to
-- 'parseDrawing', which yields an 'SkPicture' shape that can express them.
--
-- PLACEHOLDER (WS D): reads nothing.
parsePicture :: DrawParseEnv -> Element -> Maybe ImageRef
parsePicture _ _ = Nothing

-- | What a VML element turned out to be. VML carries its own geometry and
-- positioning in a CSS @style@ attribute, so unlike DrawingML the placement
-- comes from this module too.
data VmlObject
  = VmlInline !Twip64 !Twip64 !Object
      -- ^ Set in the line: width, height, the object ('ObjDrawing', or
      -- 'ObjImage' for a bare @v:imagedata@ such as an OLE preview).
  | VmlFloat !FloatObj
      -- ^ Absolutely positioned (@position:absolute@, the
      -- @mso-position-*@ properties, @w10:wrap@): a header watermark.
  deriving (Eq, Show)

-- | Read a VML object: the element is a @w:pict@ or @w:object@ (its
-- @v:shape@, @v:rect@, @v:roundrect@, @v:oval@, @v:line@, @v:group@
-- children, with @v:textbox@, @v:imagedata@ and @v:textpath@), or one such
-- shape itself. Same contract as 'parseDrawing'; 'Nothing' when nothing in
-- it can be shown. A shape's type is resolved by its @o:spt@ number (the
-- built-in shape type table), not by finding its @v:shapetype@ element: the
-- definition a @type="#_x0000_t202"@ refers to may sit in a different
-- @w:pict@, which this function is never shown. A @w:pict@ holding several
-- shapes yields the first that can be shown, with a note.
--
-- PLACEHOLDER (WS D): reads nothing.
parseVml :: DrawParseEnv -> Element -> (Maybe VmlObject, [String])
parseVml _ _ = (Nothing, ["VML drawings are not read yet"])

------------------------------------------------------------------------------
-- Rendering

-- | What a text box asks of the block-layout callback.
data BoxSpec = BoxSpec
  { bsWidth      :: !Twip64
      -- ^ The width of the box's text area (the shape's width less its
      -- insets). Lines are wrapped to it and paragraphs aligned in it.
  , bsWrap       :: !Bool
      -- ^ 'False' for a 'tbWrap' @False@ box: lines are not wrapped (each
      -- paragraph is one line however long), while alignment is still
      -- against 'bsWidth', so a centred no-wrap line overhangs both sides
      -- equally.
  , bsBackground :: !(Maybe Color)
      -- ^ The fill the text sits on, when it is a flat colour: what an
      -- automatic text colour is resolved against (white on a dark fill).
      -- 'Nothing' (no fill, a gradient, a picture) resolves it as on white
      -- paper.
  } deriving (Eq, Show)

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
  , deLayout :: BoxSpec -> Seq Block -> BoxLayout
      -- ^ Lay a text box's blocks out in one tall column as the spec says,
      -- unpaginated (no floats, no footnotes). The
      -- callback already carries the nesting depth: called from inside a
      -- text box that is itself 'maxShapeNestDepth' deep it returns an
      -- empty layout with a note, so recursion through
      -- text-box-in-text-box is bounded even if this module forgets to
      -- count.
  , deImage  :: ImageRef -> Maybe Image
      -- ^ The decoded picture of a reference's 'imPart': __the whole
      -- member, reduced__ by the page job, exactly as
      -- 'Cmedit.DocLayoutTypes.peImage' hands it over. __This module
      -- applies 'imCrop' and 'imAlpha'__ when it draws the picture (the
      -- job looks at neither, so the crop is applied once). 'Nothing' when
      -- the member was missing, undecodable or past the page's image
      -- budget (draw a placeholder).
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
