{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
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
  , maxLabelPixels
  , renderLabel
  , MenuRow(..)
  , MenuSpec(..)
  , maxMenuPixels
  , fitsPixelCap
  , blendRGB
  , renderMenu
    -- * Text thumbnails (plan 0049, section 4a)
  , renderMiniPage
  , miniPageRows
  ) where

import qualified Data.ByteString as BS
import qualified Data.IntMap.Strict as IM
import Data.Array (Array, listArray, (!))
import Data.Maybe (fromMaybe, isJust)
import Data.Word (Word8)

import Cmedit.Font
import Cmedit.FontFineData (fineTTF)
import Cmedit.Geom (Path, Pt(..), Rect(..), Seg(..), composeA, identityA, rectPath, scaleA, translateA)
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

-- | Baseline y-coordinate that vertically centres text at @ppem@ inside a
-- row of height @rowH@ starting at @rowTop@.
rowBaseline :: Font -> Int -> Double -> Double -> Double
rowBaseline f ppem rowTop rowH =
  let pp = fromIntegral ppem
      asc = fontAscent f
      desc = fontDescent f
  in rowTop + (rowH - (asc - desc) * pp) / 2 + asc * pp

-- | Set a run of text in hinted Fine at @(x0, baseline)@ in @col@, with an
-- optional synthetic-bold second pass. Shared by 'renderLabel' and
-- 'renderMenu'.
fineTextCmd :: Font -> Int -> Double -> Double -> Color -> Bool -> String -> [Cmd]
fineTextCmd f ppem x0 by col bold t =
  let pp = fromIntegral ppem
      m x = translateA x by `composeA` scaleA pp (-pp) `composeA` fontMatrix f
      copies = if bold then [0, max 0.5 (0.045 * pp)] else [0]
      gl = [ GlyphH (m (x0 + x + dx)) gid (glyphPath f gid) (HintBy 1 fineHinted gid)
           | dx <- copies, (gid, x) <- placeRun f ppem t, gid > 0, not (null (glyphPath f gid)) ]
  in [ CGlyphs identityA (PSolid col) gl | not (null gl) ]

rgbColor :: (Word8, Word8, Word8) -> Double -> Color
rgbColor (r, g, b) a = Color (c8 r) (c8 g) (c8 b) a
  where c8 v = fromIntegral v / 255

blendRGB :: (Word8, Word8, Word8) -> (Word8, Word8, Word8) -> Int -> Int -> (Word8, Word8, Word8)
blendRGB (r1, g1, b1) (r2, g2, b2) num den =
  (mix r1 r2, mix g1 g2, mix b1 b2)
  where
    mix a b = fromIntegral ((fromIntegral a * (den - num) + fromIntegral b * num + den `div` 2) `div` den :: Int)

-- | A rounded rectangle path (cubic Bézier quarter-circles).
roundedRectPath :: Double -> Double -> Double -> Double -> Double -> Path
roundedRectPath x y w h r0 =
  let r = max 0 (min r0 (min (w / 2) (h / 2)))
      k = 0.5522847498 * r
      x1 = x + w
      y1 = y + h
  in if r <= 0
       then rectPath x y w h
       else
         [ MoveTo (Pt (x + r) y)
         , LineTo (Pt (x1 - r) y)
         , CubicTo (Pt (x1 - r + k) y) (Pt x1 (y + r - k)) (Pt x1 (y + r))
         , LineTo (Pt x1 (y1 - r))
         , CubicTo (Pt x1 (y1 - r + k)) (Pt (x1 - r + k) y1) (Pt (x1 - r) y1)
         , LineTo (Pt (x + r) y1)
         , CubicTo (Pt (x + r - k) y1) (Pt x (y1 - r + k)) (Pt x (y1 - r))
         , LineTo (Pt x (y + r))
         , CubicTo (Pt x (y + r - k)) (Pt (x + r - k) y) (Pt (x + r) y)
         , ClosePath
         ]

-- | Maximum pixel area of a rendered label picture (4 MP).
maxLabelPixels :: Int
maxLabelPixels = 4 * 1024 * 1024

-- | Overflow-safe pixel-area check: @w > 0 && h > 0 && w * h <= cap@.
fitsPixelCap :: Int -> Int -> Int -> Bool
fitsPixelCap cap w h = w > 0 && h > 0 && w <= cap && h <= cap `div` w

-- | The label as @lsW x lsH@ straight-alpha RGBA, hinted, or 'Nothing'
-- when it cannot be drawn (no face, an empty or oversized box).
renderLabel :: LabelSpec -> Maybe BS.ByteString
renderLabel ls = case fineFont of
  Just f | fitsPixelCap maxLabelPixels (lsW ls) (lsH ls) ->
    let ppem = lsPpem ls
        lh = fromIntegral (lsLineH ls)
        cmd (i, LabelLine t rgb bold) =
          let w = runWidth f ppem t
              x0 = fromIntegral (round ((fromIntegral (lsW ls) - w) / 2 :: Double) :: Int)
              by = rowBaseline f ppem (fromIntegral i * lh) lh
          in fineTextCmd f ppem x0 by (rgbColor rgb 1) bold t
        cmds = concatMap cmd (zip [0 :: Int ..] (lsLines ls))
        bg = maybe transparent (`rgbColor` 1) (lsBg ls)
        opts = (defaultRenderOpts (lsW ls) (lsH ls) identityA) { roBackground = bg }
        (img, _) = renderScene opts (Scene (rectOf ls) cmds [])
    in if imgW img == lsW ls && imgH img == lsH ls then Just (imageRGBA img) else Nothing
  _ -> Nothing
  where
    rectOf l = Rect 0 0 (fromIntegral (lsW l)) (fromIntegral (lsH l))

------------------------------------------------------------------------------
-- Text thumbnails (plan 0049, section 4a)

-- | Lines a text file's thumbnail sets (the page is divided into this many
-- rows whatever the box, so every thumbnail of a folder reads alike).
miniPageRows :: Int
miniPageRows = 20

-- | A text file's thumbnail: a portrait page (A4's proportions) fitted to
-- the @w x h@ box and centred in it, page-coloured with a thin border, its
-- first lines set small in Fine, left-aligned (each cut at the page's
-- right margin). Straight-alpha RGBA of exactly @w x h@ (transparent
-- around the page), or 'Nothing' when it cannot be drawn.
renderMiniPage :: Int -> Int -> [String] -> Maybe BS.ByteString
renderMiniPage w h ls = case fineFont of
  Just f | w >= 8, h >= 8, fitsPixelCap maxLabelPixels w h ->
    let wf = fromIntegral w :: Double
        hf = fromIntegral h :: Double
        ph = min hf (wf * sqrt 2)
        pw = ph / sqrt 2
        px = fromIntegral (floor ((wf - pw) / 2) :: Int)
        py = fromIntegral (floor ((hf - ph) / 2) :: Int)
        margin = max 2 (pw * 0.09)
        lh = (ph - 2 * margin) / fromIntegral miniPageRows
        ppem = max 2 (round (lh * 0.9))
        paper = rgbColor (0xfc, 0xfb, 0xf7) 1
        edge = rgbColor (0xa8, 0xa8, 0xa4) 1
        ink = rgbColor (0x3c, 0x3c, 0x3c) 1
        pageCmd = CFill identityA NonZero (PSolid paper) (rectPath px py pw ph)
        edgeCmd = CStroke identityA (defaultStroke { ssWidth = 1 }) (PSolid edge)
                    (rectPath (px + 0.5) (py + 0.5) (max 1 (pw - 1)) (max 1 (ph - 1)))
        maxW = pw - 2 * margin
        fitLine s = takeWhileFits (\t -> runWidth f ppem t <= maxW) s
        lineCmd (i, t) =
          let by = rowBaseline f ppem (py + margin + fromIntegral i * lh) lh
          in fineTextCmd f ppem (fromIntegral (round (px + margin) :: Int)) by ink False (fitLine t)
        textCmds = concatMap lineCmd (zip [0 :: Int ..] (take miniPageRows ls))
        clip = CClip [ClipShape identityA NonZero (rectPath px py pw ph)] textCmds
        opts = defaultRenderOpts w h identityA
        (img, _) = renderScene opts (Scene (Rect 0 0 wf hf) [pageCmd, clip, edgeCmd] [])
    in if imgW img == w && imgH img == h then Just (imageRGBA img) else Nothing
  _ -> Nothing
  where
    -- the longest prefix that fits (lines are short: a linear walk)
    takeWhileFits ok s = go 0
      where
        n = length s
        go k | k >= n = s
             | ok (take (k + 1) s) = go (k + 1)
             | otherwise = take k s

------------------------------------------------------------------------------
-- Graphical context menus

-- | Maximum pixel area of a rendered menu picture (4 MP, same cap as labels).
maxMenuPixels :: Int
maxMenuPixels = 4 * 1024 * 1024

-- | One visible row of a graphical context menu.
data MenuRow
  = MenuItem
      { miLabel :: !String
      , miHint  :: !String
      , miSel   :: !Bool
      }
  | MenuSep
  deriving (Eq, Ord, Show)

-- | A graphical context menu picture: pixel dimensions matching its cell
-- rectangle, cell pitch (row @j@ aligns with cell row @j + 1@ so hit-testing
-- is unchanged), type size, theme colours, outer canvas background
-- ('Nothing' for transparent corners and soft shadow on kitty, 'Just' for an
-- opaque sixel picture on the panel ground), scroll arrows and visible rows.
-- Also the menu's cache key.
data MenuSpec = MenuSpec
  { msW          :: !Int
  , msH          :: !Int
  , msCellW      :: !Int
  , msCellH      :: !Int
  , msPpem       :: !Int
  , msBg         :: !(Maybe (Word8, Word8, Word8))
  , msCardBg     :: !(Word8, Word8, Word8)
  , msTextFg     :: !(Word8, Word8, Word8)
  , msAccelFg    :: !(Word8, Word8, Word8)
  , msSelBg      :: !(Word8, Word8, Word8)
  , msSelFg      :: !(Word8, Word8, Word8)
  , msBorder     :: !(Word8, Word8, Word8)
  , msSep        :: !(Word8, Word8, Word8)
  , msShadowA    :: !Word8
  , msScrollUp   :: !Bool
  , msScrollDown :: !Bool
  , msRows       :: ![MenuRow]
  } deriving (Eq, Ord, Show)

-- | Render a graphical context menu to @msW x msH@ straight-alpha RGBA,
-- hinted in CMeDit Fine, with rounded corners, a subtle 1px border, soft
-- shadow, rounded highlight pill, right-aligned dimmer shortcut hints and
-- hairline separators. Returns 'Nothing' when the face is unavailable or the
-- dimensions are empty or exceed 'maxMenuPixels'.
renderMenu :: MenuSpec -> Maybe BS.ByteString
renderMenu ms = case fineFont of
  Just f | cw > 0, ch > 0, fitsPixelCap maxMenuPixels w h ->
    let wf = fromIntegral w :: Double
        hf = fromIntegral h :: Double
        cwf = fromIntegral cw :: Double
        chf = fromIntegral ch :: Double
        ppem = msPpem ms
        -- Outer margins leave room for the soft drop shadow (slightly larger
        -- on the right and bottom) while keeping row j strictly aligned to
        -- y = (j + 1) * ch .. (j + 2) * ch.
        padL = min (wf * 0.25) (max 3 (cwf * 0.40))
        padR = min (wf * 0.25) (max 5 (cwf * 0.65))
        cardX = padL
        cardW = max 2 (wf - padL - padR)
        inV = min (chf * 0.45) (max 4 (chf * 0.42))
        cardY = max 2 (min (hf * 0.25) (chf - inV))
        cardY2 = min (hf - 2) (max (cardY + 2) (hf - chf + inV))
        cardH = max 2 (cardY2 - cardY)
        cardR = max 4 (min 10 (chf * 0.32))
        cardPath = roundedRectPath cardX cardY cardW cardH cardR
        borderPath = roundedRectPath (cardX + 0.5) (cardY + 0.5)
                       (max 1 (cardW - 1)) (max 1 (cardH - 1)) (max 1 (cardR - 0.5))
        fullRect = Rect 0 0 wf hf
        -- Soft drop shadow behind the opaque rounded card.
        blur = min 4.0 (max 1.8 (chf * 0.13))
        sdx = blur * 0.40
        sdy = blur * 0.85
        shadowCol = Color 0 0 0 (fromIntegral (msShadowA ms) / 255)
        shadowFilter = Filter fullRect identityA
          [ FilterPrim (FeDropShadow blur blur sdx sdy shadowCol) [SourceGraphic] Nothing False 0 ]
        cardCmd = CGroup defaultGroup { goIsolated = True, goFilter = Just shadowFilter }
          [ CFill identityA NonZero (PSolid (rgbColor (msCardBg ms) 1)) cardPath ]
        -- Interior layout: highlight pills, text runs, hairline separators, scroll triangles.
        pillInset = max 4 (cwf * 0.50)
        textInset = max 8 (cwf * 1.25)
        pillR = max 3 (min 6 (chf * 0.20))
        rowPadV = max 1.0 (chf * 0.06)
        selHintCol = rgbColor (blendRGB (msSelFg ms) (msSelBg ms) 24 100) 1
        rowCmds (j, row) =
          let rowTop = fromIntegral (j + 1) * chf
          in case row of
               MenuSep ->
                 let sy = fromIntegral (floor (rowTop + chf / 2) :: Int) + 0.5
                     sx1 = cardX + pillInset + 2
                     sx2 = cardX + cardW - pillInset - 2
                 in [ CStroke identityA (defaultStroke { ssWidth = 1 }) (PSolid (rgbColor (msSep ms) 1))
                        [ MoveTo (Pt sx1 sy), LineTo (Pt sx2 sy) ]
                    | sx2 > sx1 ]
               MenuItem lbl hint sel ->
                 let pillPath = roundedRectPath (cardX + pillInset) (rowTop + rowPadV)
                                  (max 1 (cardW - 2 * pillInset)) (max 1 (chf - 2 * rowPadV)) pillR
                     pillCmd = [ CFill identityA NonZero (PSolid (rgbColor (msSelBg ms) 1)) pillPath | sel ]
                     by = rowBaseline f ppem rowTop chf
                     hintW = if null hint then 0 else runWidth f ppem hint
                     hintX = fromIntegral (round (cardX + cardW - textInset - hintW) :: Int)
                     hintCol = if sel then selHintCol else rgbColor (msAccelFg ms) 1
                     hintCmd = if null hint then [] else fineTextCmd f ppem hintX by hintCol False hint
                     lblX = fromIntegral (round (cardX + textInset) :: Int)
                     lblCol = rgbColor (if sel then msSelFg ms else msTextFg ms) 1
                     lblMaxX = if null hint then cardX + cardW - textInset else hintX - max 6 (cwf * 0.8)
                     lblRun = fineTextCmd f ppem lblX by lblCol False lbl
                     lblCmd = if lblMaxX > lblX && not (null lblRun)
                                then [ CClip [ClipShape identityA NonZero (rectPath cardX rowTop (lblMaxX - cardX) chf)] lblRun ]
                                else []
                 in pillCmd ++ lblCmd ++ hintCmd
        scrollArrows =
          let cx = cardX + cardW / 2
              tw = max 3 (chf * 0.20)
              th = max 2.5 (chf * 0.16)
              col = PSolid (rgbColor (msAccelFg ms) 1)
              upY = (cardY + 1 + chf) / 2
              dnY = (hf - chf + cardY2 - 1) / 2
              tri yTop yBot = [ MoveTo (Pt cx yTop), LineTo (Pt (cx - tw) yBot), LineTo (Pt (cx + tw) yBot), ClosePath ]
          in [ CFill identityA NonZero col (tri (upY - th / 2) (upY + th / 2)) | msScrollUp ms ]
          ++ [ CFill identityA NonZero col (tri (dnY + th / 2) (dnY - th / 2)) | msScrollDown ms ]
        interior = concatMap rowCmds (zip [0 :: Int ..] (msRows ms)) ++ scrollArrows
        borderCmd = CStroke identityA (defaultStroke { ssWidth = 1, ssJoin = JoinRound })
                      (PSolid (rgbColor (msBorder ms) 1)) borderPath
        bg = maybe transparent (`rgbColor` 1) (msBg ms)
        opts = (defaultRenderOpts w h identityA) { roBackground = bg }
        (img, _) = renderScene opts (Scene fullRect
          [ cardCmd
          , CClip [ClipShape identityA NonZero cardPath] interior
          , borderCmd
          ] [])
    in if imgW img == w && imgH img == h then Just (imageRGBA img) else Nothing
  _ -> Nothing
  where
    w = msW ms; h = msH ms; cw = msCellW ms; ch = msCellH ms
