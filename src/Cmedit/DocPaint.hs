{-# OPTIONS_GHC -fno-omit-yields #-}
-- | A laid-out page to a scene (plan 0043, workstream C): the last step
-- before the rasteriser.
--
-- __The signatures of 'paintPage' and 'faceGlyphKey' are a frozen
-- contract__ (@docs\/plans\/incomplete\/0043-contracts.md@); workstream C
-- owns the body of 'paintPage' and everything behind it.
--
-- __Scene space__ is the vector stack's: one unit per point, y-down, origin
-- at the page's top-left, bounds @Rect 0 0 w h@ in points. Layout units
-- become points by 'twip64ToPt' and nowhere else.
module Cmedit.DocPaint
  ( paintPage
  , faceGlyphKey
  ) where

import Cmedit.DocLayoutTypes
import Cmedit.DocModel
import Cmedit.Geom (Rect(..), identityA, rectPath)
import Cmedit.PageGlyph (PageGlyph)
import Cmedit.PdfRenderFont (glyphKey)
import Cmedit.Scene (Cmd(..), FillRule(..), Paint(..), Scene(..), white)
import Cmedit.TextShape (FaceId(..))

-- | The scene glyph-cache key of a glyph of a face:
-- "Cmedit.PdfRenderFont"'s 'glyphKey' on its provider-key half, so a page
-- view glyph can never collide with a PDF's embedded fonts or with another
-- face (and, a 'FaceId' being one way of drawing with a font program, a
-- synthesised bold never shares a key with the plain outline). Negative
-- (\"do not cache\") for 'Cmedit.TextShape.noFace'.
faceGlyphKey :: FaceId -> Int -> Int
faceGlyphKey (FaceId k) gid
  | k < 0 = -1
  | otherwise = glyphKey 0 True k gid

-- | Paint a page: the scene, and the page's characters as positioned boxes
-- for the select tool.
--
-- The contract:
--
-- * __Pure and total__ for any 'PageLayout' (a face id the environment
--   does not have, an object with no decoded picture, a placement of zero
--   size: each draws nothing or a placeholder, never an exception).
-- * The scene's first command is the paper (opaque white over the whole
--   page) and its bounds are the page.
-- * The layers are painted in 'PageLayout''s order; within one, in list
--   order.
-- * The glyphs are in reading order (header, body, footnotes, footer),
--   one per character of every 'lgSrc' (a glyph standing for several
--   characters is split into that many boxes of equal advance), with boxes
--   from the run's line band ('prTop', 'prBottom'), numbered by
--   @pgSeq@ in that order.
-- * @NUMPAGES@ and @SECTIONPAGES@ placeholders are filled from the
--   environment, or drawn as \"…\" while it does not know the totals.
-- * Objects are drawn by their renderers ("Cmedit.Chart",
--   "Cmedit.MathLayout" with the placement's 'poAvail',
--   "Cmedit.DocxDraw") and embedded with one @CTransform@ each; an
--   'ObjImage' is drawn here, with its crop and opacity applied here.
-- * Notes from the layout, the object renderers and the face table are
--   gathered into the scene's notes, deduplicated.
--
-- PLACEHOLDER (WS C): the paper and nothing on it.
paintPage :: PaintEnv -> DocModel -> PageLayout -> (Scene, [PageGlyph])
paintPage _ _ pl =
  let w = twip64ToPt (max 0 (layW pl))
      h = twip64ToPt (max 0 (layH pl))
  in ( Scene { scBounds = Rect 0 0 w h
             , scCmds = [CFill identityA NonZero (PSolid white) (rectPath 0 0 w h)]
             , scNotes = layNotes pl }
     , [] )
