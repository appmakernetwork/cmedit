{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | One positioned character of a rendered page: the format-neutral unit the
-- page view's select tool works on. A page source (PDF today, through
-- 'Cmedit.Pdf.pdfPageGlyphs') produces these in the same scene space its
-- page 'Cmedit.Scene.Scene' is drawn in, so a selection rectangle drawn over
-- the rendered page and the glyphs it covers are in one coordinate system.
--
-- A leaf on purpose: nothing that emits or consumes glyphs needs to depend on
-- any one page format's reader.
module Cmedit.PageGlyph
  ( PageGlyph(..)
  ) where

import Data.Text (Text)

-- | One extracted character of a page, in the page's scene coordinates
-- (points, origin at the top-left of the page box, y growing down, any page
-- rotation applied clockwise).
--
-- The box runs along the baseline from the glyph's pen position to the next
-- glyph's (character and word spacing included, so a word's boxes abut), and
-- across it from about 0.8 em above the baseline to 0.2 em below, moved by the
-- text rise.
-- A glyph standing for several characters (a ligature, a multi-character
-- Unicode mapping) is split into that many glyphs of equal advance, so a
-- selection over half of an "ffi" takes half of it; a combining mark stays
-- with the character before it.
--
-- The box is always the glyph's axis-aligned bounding box on the scene, so it
-- is what a highlight should cover and what a hit test should use, whichever
-- way the text runs. Text that does not run left to right on the displayed
-- page (a label set sideways, a landscape table printed on a portrait page)
-- says which way it runs in 'pgDir', and its baseline is then the coordinate
-- /across/ the line: an x for text running up or down the page.
data PageGlyph = PageGlyph
  { pgX0, pgX1   :: !Double   -- ^ Horizontal extent, @pgX0 <= pgX1@ (along the line, for 'pgDir' 0).
  , pgTop, pgBot :: !Double   -- ^ Vertical extent, @pgTop <= pgBot@.
  , pgBase       :: !Double
      -- ^ The baseline, without the text rise (as the reflow clusters lines):
      -- its y for 'pgDir' 0 and 2, its x for 1 and 3.
  , pgSize       :: !Double   -- ^ Effective font size (points).
  , pgText       :: !Text     -- ^ What the glyph stands for; never empty.
  , pgSeq        :: !Int      -- ^ Content order, for stable tie-breaking.
  , pgDir        :: !Int
      -- ^ Which way the text advances on the displayed page, to the nearest
      -- quarter turn: 0 rightward (ordinary text), 1 downward (turned a
      -- quarter clockwise), 2 leftward (upside down), 3 upward.
  } deriving (Eq, Show)
