{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE OverloadedStrings #-}
-- | What the object renderers of the graphical page view share (plan 0043):
-- the result every one of them returns, and the text callback they draw
-- labels and symbols through.
--
-- __Frozen contract__ (@docs\/plans\/completed\/0043-contracts.md@). It is
-- a module of its own, rather than part of any one renderer, so that
-- "Cmedit.Chart" (workstream E), "Cmedit.MathLayout" (F), "Cmedit.DocxDraw"
-- (D) and the painter (C) can each import it without importing each other.
--
-- __Object-local space.__ An object's commands are in /points/ (one
-- "Cmedit.Scene" unit per point, 1280 layout units), y-down, with the
-- origin at the top-left corner of the object's box. The painter places
-- the object by wrapping the commands in one @CTransform@ (translation,
-- plus a scale when a placement's extent differs from the object's own),
-- so an object never needs to know where on the page it is, and never
-- takes part in pagination.
module Cmedit.DocObject
  ( -- * Results
    ObjResult(..)
  , emptyObj
  , placeholderObj
    -- * Text
  , TextKit(..)
  , TextExtent(..)
  , nullTextKit
  ) where

import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.DocModel
import Cmedit.Geom (Pt(..), Rect(..), identityA, rectPath)
import Cmedit.Scene (Cmd(..), Color(..), FillRule(..), Paint(..), defaultStroke, StrokeStyle(..))

-- | What an object renderer returns: the plan's
-- @(width, height, baseline, commands, notes)@.
data ObjResult = ObjResult
  { orW     :: !Twip64
      -- ^ The object's width. For a chart or a drawing it is the extent it
      -- was given; for an equation it is what was measured.
  , orH     :: !Twip64    -- ^ Its height.
  , orBase  :: !Twip64
      -- ^ Distance from the box's top /down/ to the baseline the object
      -- sits on when set in a line. An equation's is its math axis-derived
      -- baseline; a chart's or a drawing's is 'orH' (the box sits on the
      -- line).
  , orCmds  :: [Cmd]      -- ^ In object-local space (see the module header), confined to the box unless the object says otherwise in a note.
  , orNotes :: [String]   -- ^ For the page's status notes ("3D chart shown flat"); short, no trailing period, deduplicated by the painter.
  } deriving (Show)

-- | A box of a size that draws nothing.
emptyObj :: Twip64 -> Twip64 -> ObjResult
emptyObj w h = ObjResult (max 0 w) (max 0 h) (max 0 h) [] []

-- | A labelled grey box: what every renderer draws for something it cannot
-- show, so a missing object keeps its place on the page and says what it
-- was. The label is set with the kit at 8 pt and dropped if the box is too
-- small for it.
placeholderObj :: TextKit -> RunProps -> Twip64 -> Twip64 -> Text -> ObjResult
placeholderObj kit base w0 h0 label =
  let w = max 0 w0; h = max 0 h0
      wp = twip64ToPt w; hp = twip64ToPt h
      grey = Color 0.93 0.93 0.93 1
      edge = Color 0.6 0.6 0.6 1
      box = rectPath 0 0 wp hp
      rp = base { rpSizeHp = 16, rpBold = False, rpItalic = False
                , rpColor = Just (Color 0.35 0.35 0.35 1), rpUnderline = UlNone
                , rpStrike = StrikeNone, rpCaps = CapsNone, rpVertAlign = VertBaseline
                , rpPosition = 0, rpSpacing = 0, rpScale = 100 }
      ext = tkMeasure kit rp label
      fits = not (T.null label) && teW ext + ptsT 4 <= w && teAsc ext + teDesc ext + ptsT 4 <= h
      text | fits = tkDraw kit rp (Pt (twip64ToPt ((w - teW ext) `div` 2))
                                      (twip64ToPt ((h + teAsc ext - teDesc ext) `div` 2))) label
           | otherwise = []
      cmds | w <= 0 || h <= 0 = []
           | otherwise = CFill identityA NonZero (PSolid grey) box
                       : CStroke identityA defaultStroke { ssWidth = 0.5 } (PSolid edge) box
                       : text
  in ObjResult w h h cmds []

-- | The size of a piece of text set on one line.
data TextExtent = TextExtent
  { teW    :: !Twip64   -- ^ Advance width.
  , teAsc  :: !Twip64   -- ^ The face's ascent at the run's size (positive).
  , teDesc :: !Twip64   -- ^ Its descent (positive).
  } deriving (Eq, Show)

-- | The pure measure-and-draw callback charts, equations and drawings
-- receive. The painter builds it from the document's face table
-- ("Cmedit.TextShape") and its glyph-key scheme, so an object's text is
-- measured by the same quantised advances as body text, uses the same
-- fallback chains, and shares the rasteriser's glyph cache. An object
-- renderer never sees a @Font@.
--
-- Laws the builder keeps, and the renderers may rely on:
--
-- * 'tkMeasure' and 'tkDraw' agree: the glyphs 'tkDraw' emits advance by
--   exactly 'teW'.
-- * 'tkDraw' draws on one line, left to right from the point given (the
--   baseline's left end, in object-local points), in the run's colour
--   ('rpColor', black when automatic), honouring its font slots, size, bold,
--   italic, underline and strikeout. It never wraps and never draws a
--   background.
-- * Both are total for any text, the empty one included (zero width, the
--   face's ascent and descent, no commands).
data TextKit = TextKit
  { tkMeasure  :: RunProps -> Text -> TextExtent
  , tkDraw     :: RunProps -> Pt -> Text -> [Cmd]
  , tkGlyphBox :: RunProps -> Char -> Maybe Rect
      -- ^ The ink bounds of one character's glyph, in points relative to
      -- its origin on the baseline (y-down, so above the baseline is
      -- negative); 'Nothing' when no face has it. Equation layout uses it
      -- to seat accents, to size radicals and delimiters to their content
      -- and to find a symbol's visual centre.
  }

-- | A kit with no fonts: every character is half an em wide with a 0.8 em
-- ascent and a 0.2 em descent, and nothing is drawn. For tests, and for a
-- measurement made before any face has loaded.
nullTextKit :: TextKit
nullTextKit = TextKit
  { tkMeasure = \rp t ->
      let em = halfPtsT (max 2 (min 3276 (rpSizeHp rp)))
      in TextExtent (fromIntegral (T.length t) * (em `div` 2)) (em * 4 `div` 5) (em `div` 5)
  , tkDraw = \_ _ _ -> []
  , tkGlyphBox = \_ _ -> Nothing }
