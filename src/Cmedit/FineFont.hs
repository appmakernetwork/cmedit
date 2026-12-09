-- | CMeDit Fine, the editor's own reading face (plan 0048), carried in the
-- binary ("Cmedit.FontFineData") and drawn with "Cmedit.Raster": the folder
-- view's labels are pictures of text set in it ("Cmedit.DirOverlay").
--
-- Decisions that carry weight here:
--
-- * __Parsed once, hinted once per size.__ 'fineFont' is a top-level value;
--   the hinted outlines for a pixel size are a lazy table per size and per
--   glyph ('fineHinted'), so a screenful of labels runs the font's setup
--   program once and each glyph's program once, however many labels are
--   drawn. Sizes are bounded ('maxLabelPpem'), so the tables are too.
--
-- * __Layout is the caller's, measuring is here.__ A label is split and
--   shortened by "Cmedit.DirView"'s 'Cmedit.DirView.splitLabelBy' with
--   'labelWidth' as the measure, so the rules for where a name breaks are
--   the same in cells and in pixels.
--
-- * __A label the face cannot set is not drawn here.__ 'fineCovers' says
--   whether every character has a glyph; the folder view keeps such a name
--   as terminal text (the terminal's fonts and fallbacks cover far more).
module Cmedit.FineFont
  ( fineFont
  , fineCovers
  , fineHinted
  , labelPpem
  , labelWidth
  , maxLabelPpem
  , LabelLine(..)
  , LabelSpec(..)
  , renderLabel
  ) where

import qualified Data.ByteString as BS
import qualified Data.IntMap.Strict as IM
import Data.Array (Array, listArray, (!))
import Data.Maybe (fromMaybe, isJust)
import Data.Word (Word8)

import Cmedit.Font
import Cmedit.FontFineData (fineTTF)
import Cmedit.Geom (Affine(..), Path, Rect(..), composeA, scaleA, translateA)
import Cmedit.Image (Image(..))
import Cmedit.Raster (RenderOpts(..), defaultRenderOpts, renderScene)
import Cmedit.Scene
import Cmedit.VecView (imageRGBA)

-- | The face, or 'Nothing' if the embedded file did not parse (it always
-- does; the test suite checks).
fineFont :: Maybe Font
fineFont = either (const Nothing) Just (parseFont fineTTF)
{-# NOINLINE fineFont #-}

-- | Every character of the string has a glyph in Fine.
fineCovers :: String -> Bool
fineCovers s = case fineFont of
  Nothing -> False
  Just f -> all (\c -> c >= ' ' && isJust (glyphForChar f c)) s

-- | Label sizes drawn hinted from the per-size tables.
maxLabelPpem :: Int
maxLabelPpem = 64

-- Per size: the hinter, and each glyph's hinted outline, lazily.
hintTables :: IM.IntMap (Maybe (Array Int (Maybe Path)))
hintTables = IM.fromList [ (p, table p) | p <- [6 .. maxLabelPpem] ]
  where
    table p = do
      f <- fineFont
      let s = fromIntegral p / fontUnitsPerEm f
      h <- glyphHinter f s s
      pure (listArray (0, fontNumGlyphs f - 1) [ h g | g <- [0 .. fontNumGlyphs f - 1] ])
{-# NOINLINE hintTables #-}

-- | Fine's hinting ('glyphHinter'), through the shared tables at a whole
-- pixel size and directly at any other.
fineHinted :: Double -> Double -> Maybe (Int -> Maybe Path)
fineHinted sx sy = case fineFont of
  Nothing -> Nothing
  Just f ->
    let ppem = sy * fontUnitsPerEm f
        p = round ppem :: Int
    in if sx == sy && abs (ppem - fromIntegral p) < 1e-6 && p >= 6 && p <= maxLabelPpem
         then case IM.lookup p hintTables of
                Just (Just arr) -> Just (\g -> if g >= 0 && g < fontNumGlyphs f then arr ! g else Nothing)
                _ -> Nothing
         else glyphHinter f sx sy

-- | The pixel size for labels on a terminal cell @ch@ pixels tall: two
-- lines of text sit in two rows with a little air, as the terminal's own
-- font would (Fine's line is 1.23 em).
labelPpem :: Int -> Int
labelPpem ch = max 8 (min maxLabelPpem (round (fromIntegral ch * 0.8 :: Double)))

-- | A string's width in pixels at a size, kerned.
labelWidth :: Int -> String -> Double
labelWidth ppem s = case fineFont of
  Nothing -> 0
  Just f -> runWidth f ppem s

-- Glyphs and their pen positions (pixels) along a run, and its width.
placeRun :: Font -> Int -> String -> [(Int, Double)]
placeRun f ppem s = go 0 Nothing s
  where
    k = fromIntegral ppem / fontUnitsPerEm f
    go _ _ [] = []
    go x prev (c : cs) =
      let g = fromMaybe 0 (glyphForChar f c)
          kern = maybe 0 (\p -> glyphKerning f p g * k) prev
          x' = x + kern
      in (g, x') : go (x' + glyphAdvance f g * k) (Just g) cs

runWidth :: Font -> Int -> String -> Double
runWidth f ppem s = case reverse (placeRun f ppem s) of
  [] -> 0
  ((g, x) : _) -> x + glyphAdvance f g * fromIntegral ppem / fontUnitsPerEm f

-- | One line of a label: its text, colour and weight.
data LabelLine = LabelLine
  { llText  :: !String
  , llColor :: !(Word8, Word8, Word8)
  , llBold  :: !Bool
  } deriving (Eq, Ord, Show)

-- | A label picture: its size in pixels, the pitch of its lines (a cell's
-- height), the type size, the background (opaque, or 'Nothing' for a
-- transparent picture the terminal lays over the cells) and the lines,
-- each centred across the width. Also the picture's cache key.
data LabelSpec = LabelSpec
  { lsW     :: !Int
  , lsH     :: !Int
  , lsLineH :: !Int
  , lsPpem  :: !Int
  , lsBg    :: !(Maybe (Word8, Word8, Word8))
  , lsLines :: [LabelLine]
  } deriving (Eq, Ord, Show)

-- | The label as @lsW x lsH@ straight-alpha RGBA, hinted, or 'Nothing'
-- when it cannot be drawn (no face, an empty or oversized box).
renderLabel :: LabelSpec -> Maybe BS.ByteString
renderLabel ls = case fineFont of
  Just f | lsW ls > 0, lsH ls > 0, lsW ls * lsH ls <= 4 * 1024 * 1024 ->
    let ppem = lsPpem ls
        pp = fromIntegral ppem :: Double
        asc = fontAscent f; desc = fontDescent f
        -- each line's baseline: the text's height centred in its row
        baseline i = fromIntegral (i * lsLineH ls)
                   + (fromIntegral (lsLineH ls) - (asc - desc) * pp) / 2 + asc * pp
        cmd (i, LabelLine t (r, g, b) bold) =
          let w = runWidth f ppem t
              x0 = fromIntegral (round ((fromIntegral (lsW ls) - w) / 2 :: Double) :: Int)
              by = baseline i
              m x = translateA x by `composeA` scaleA pp (-pp) `composeA` fontMatrix f
              copies = if bold then [0, max 0.5 (0.045 * pp)] else [0]
              gl = [ GlyphH (m (x0 + x + dx)) gid (glyphPath f gid) (HintBy 1 fineHinted gid)
                   | dx <- copies, (gid, x) <- placeRun f ppem t, gid > 0, not (null (glyphPath f gid)) ]
              col = Color (c8 r) (c8 g) (c8 b) 1
          in [ CGlyphs (Affine 1 0 0 1 0 0) (PSolid col) gl | not (null gl) ]
        cmds = concatMap cmd (zip [0 :: Int ..] (lsLines ls))
        bg = maybe transparent (\(r, g, b) -> Color (c8 r) (c8 g) (c8 b) 1) (lsBg ls)
        opts = (defaultRenderOpts (lsW ls) (lsH ls) (Affine 1 0 0 1 0 0)) { roBackground = bg }
        (img, _) = renderScene opts (Scene (rectOf ls) cmds [])
    in if imgW img == lsW ls && imgH img == lsH ls then Just (imageRGBA img) else Nothing
  _ -> Nothing
  where
    c8 v = fromIntegral v / 255
    rectOf l = Rect 0 0 (fromIntegral (lsW l)) (fromIntegral (lsH l))
