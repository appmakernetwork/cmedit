{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | A laid-out page to a scene (plan 0043, workstream C): the last step
-- before the rasteriser.
--
-- __The signatures of 'paintPage' and 'faceGlyphKey' are a frozen
-- contract__ (@docs\/plans\/completed\/0043-contracts.md@); workstream C
-- owns the body of 'paintPage' and everything behind it.
--
-- __Scene space__ is the vector stack's: one unit per point, y-down, origin
-- at the page's top-left, bounds @Rect 0 0 w h@ in points. Layout units
-- become points by 'twip64ToPt' and nowhere else.
--
-- The painter decides nothing about layout: every position, colour and
-- decoration geometry is already in the 'PageLayout'. What it adds is the
-- drawing: glyph outlines from the layout's faces (synthetic bold and
-- italic as the face table says), rules in their border styles, pictures
-- cropped and faded as their references say, and the object renderers'
-- commands each wrapped in one @CTransform@ placing the object's local
-- space on its box. Alongside the scene it produces the page's characters
-- as 'PageGlyph's for the select tool, in reading order (header, body,
-- footnotes, footer).
module Cmedit.DocPaint
  ( paintPage
  , faceGlyphKey
  , itemCmds
  , objectText
  , pageTextFlow
  ) where

import Data.List (foldl')
import qualified Data.Map.Strict as M
import qualified Data.Text as T
import Data.Sequence (Seq)

import Cmedit.Chart (renderChart)
import Cmedit.DocLayout (autoColor, docTextKit, glyphRunCmds, layoutBox)
import Cmedit.DocLayoutTypes
import Cmedit.DocModel
import Cmedit.DocObject (ObjResult(..), TextKit, placeholderObj)
import Cmedit.DocxDraw (BoxLayout(..), BoxSpec(..), DrawEnv(..), TextBoxFrame(..), drawingTextBoxesWith, renderDrawing)
import Cmedit.Geom (Affine(..), Pt(..), Rect(..), Seg(..), composeA, identityA, rectPath, scaleA, translateA)
import Cmedit.Image (Image(..))
import Cmedit.MathLayout (layoutMath)
import Cmedit.PageGlyph (PageGlyph(..))
import Cmedit.PdfRenderFont (glyphKey)
import Cmedit.Scene
import Cmedit.TextShape (FaceId(..), FaceTable(..), GlyphRun(..), ShapedGlyph(..), shapeRun)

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
--   from the run's line band, numbered by @pgSeq@ in that order.
-- * @NUMPAGES@ and @SECTIONPAGES@ placeholders are filled from the
--   environment, or drawn as \"…\" while it does not know the totals.
-- * Objects are drawn by their renderers and embedded with one
--   @CTransform@ each; an 'ObjImage' is drawn here, with its crop and
--   opacity applied here.
-- * Notes from the layout, the object renderers and the face table are
--   gathered into the scene's notes, deduplicated.
paintPage :: PaintEnv -> DocModel -> PageLayout -> (Scene, [PageGlyph])
paintPage pe dm pl =
  let w = twip64ToPt (max 0 (layW pl))
      h = twip64ToPt (max 0 (layH pl))
      paper = CFill identityA NonZero (PSolid white) (rectPath 0 0 w h)
      layers = [layBehind pl, layHeader pl, layFooter pl, layBody pl, layFootnotes pl, layFront pl]
      cache = boxCache pe dm (pageItems pl)
      (cmdss, notess) = unzip (map (itemCmdsC cache pe dm 0) (concat layers))
      cmds = cmdss
      notes = concat notess
      allNotes = dedup (layNotes pl ++ notes ++ ftNotes (leFaces (peEnv pe)))
      glyphs = pageGlyphs pe (pageTextFlowC cache pe dm pl)
  in ( Scene { scBounds = Rect 0 0 w h, scCmds = paper : concat cmds, scNotes = allNotes }, glyphs )

dedup :: [String] -> [String]
dedup = go M.empty
  where go _ [] = []
        go seen (x : xs) | M.member x seen = go seen xs
                         | otherwise = x : go (M.insert x () seen) xs

pt :: Twip64 -> Double
pt = twip64ToPt

-- | One item's commands (and notes), at a text-box nesting depth.
itemCmds :: PaintEnv -> DocModel -> Int -> Item -> ([Cmd], [String])
itemCmds = itemCmdsC M.empty

itemCmdsC :: BoxCache -> PaintEnv -> DocModel -> Int -> Item -> ([Cmd], [String])
itemCmdsC cache pe dm depth it = case it of
  ItGlyphs pr -> (runCmds ft pr, [ missingGlyphNote | any ((== 0) . lgGid) (prGlyphs pr) ])
  ItRect b c
    | bxW b > 0 && bxH b > 0 -> ([CFill identityA NonZero (PSolid c) (rectPath (pt (bxX b)) (pt (bxY b)) (pt (bxW b)) (pt (bxH b)))], [])
    | otherwise -> ([], [])
  ItRule r -> (ruleCmds r, [])
  ItObject o -> objectCmds cache pe dm depth o
  ItField f -> (fieldCmds pe ft f, [])
  ItFrame fr kids ->
    let (css, nss) = unzip (map (itemCmdsC cache pe dm depth) kids)
        cs = concat css
        ns = concat nss
        m = composeA (translateA (pt (frX fr)) (pt (frY fr))) (turnA (frTurn fr))
        clipped = case frClip fr of
          Just b -> [CClip [ClipShape identityA NonZero (rectPath (pt (bxX b)) (pt (bxY b)) (pt (bxW b)) (pt (bxH b)))] cs]
          Nothing -> cs
    in ([CTransform m clipped | not (null cs)], ns)
  where
    ft = leFaces (peEnv pe)

-- Said once per page (notes are deduplicated) when a character was drawn
-- as glyph 0: no face in its chain has it.
missingGlyphNote :: String
missingGlyphNote = "some characters have no glyph in an installed font"

-- Quarter turns clockwise on the y-down page.
turnA :: Int -> Affine
turnA t = case t `mod` 4 of
  1 -> Affine 0 1 (-1) 0 0 0
  2 -> Affine (-1) 0 0 (-1) 0 0
  3 -> Affine 0 (-1) 1 0 0 0
  _ -> identityA

-- A placed run: its glyphs and its decorations.
runCmds :: FaceTable -> PlacedRun -> [Cmd]
runCmds ft pr =
  let x0 = pt (prX pr)
      base = pt (prBase pr)
      pos = [ (lgGid g, x0 + pt (lgX g), base) | g <- prGlyphs pr, lgGid g >= 0 ]
      glyphs = glyphRunCmds faceGlyphKey ft (prFace pr) (pt (prEm pr)) (prHScale pr) (prColor pr) pos
  in glyphs ++ decorCmds (prDecor pr) (prColor pr) x0 (pt (prW pr))

decorCmds :: Decor -> Color -> Double -> Double -> [Cmd]
decorCmds d col x w
  | w <= 0 = []
  | otherwise = under ++ strike
  where
    th t = max 0.25 (pt t)
    bar c y t = CFill identityA NonZero (PSolid c) (rectPath x (y - t / 2) w t)
    stroke c y t dash = CStroke identityA defaultStroke { ssWidth = t, ssDash = dash } (PSolid c) [MoveTo (Pt x y), LineTo (Pt (x + w) y)]
    uy = pt (dcUlY d); ut = th (dcUlThick d); uc = dcUlColor d
    under = case dcUnder d of
      UlNone -> []
      UlSingle -> [bar uc uy ut]
      UlWords -> [bar uc uy ut]
      UlDouble -> [bar uc (uy - ut) ut, bar uc (uy + ut) ut]
      UlThick -> [bar uc uy (2 * ut)]
      UlDotted -> [stroke uc uy ut [ut, ut]]
      UlDash -> [stroke uc uy ut [4 * ut, 2 * ut]]
      UlDotDash -> [stroke uc uy ut [4 * ut, 2 * ut, ut, 2 * ut]]
      UlDotDotDash -> [stroke uc uy ut [4 * ut, 2 * ut, ut, 2 * ut, ut, 2 * ut]]
      UlWave -> [wave uc uy ut]
    wave c y t =
      let step = max 1 (3 * t)
          n = max 1 (min 4000 (floor (w / step) :: Int))
          pts = [ Pt (x + fromIntegral k * w / fromIntegral n) (y + (if even k then (-t) else t)) | k <- [0 .. n] ]
      in CStroke identityA defaultStroke { ssWidth = t, ssJoin = JoinRound } (PSolid c)
                 (case pts of
                    (p0 : ps) -> MoveTo p0 : map LineTo ps
                    [] -> [])
    sy = pt (dcStY d); st = th (dcStThick d)
    strike = case dcStrike d of
      StrikeNone -> []
      StrikeSingle -> [bar col sy st]
      StrikeDouble -> [bar col (sy - st) st, bar col (sy + st) st]

-- A border rule in its style.
ruleCmds :: Rule -> [Cmd]
ruleCmds r =
  let b = ruBorder r
      w = max 0.25 (pt (bdWidth b))
      p0 = Pt (pt (ruX0 r)) (pt (ruY0 r)); p1 = Pt (pt (ruX1 r)) (pt (ruY1 r))
      Pt ax ay = p0; Pt bx by = p1
      len = sqrt ((bx - ax) ^ (2 :: Int) + (by - ay) ^ (2 :: Int))
      (nx, ny) = if len > 0 then (-(by - ay) / len, (bx - ax) / len) else (0, 0)
      line off wd dash = CStroke identityA defaultStroke { ssWidth = wd, ssDash = dash, ssAdjust = True } (PSolid (bdColor b))
                           [MoveTo (Pt (ax + nx * off) (ay + ny * off)), LineTo (Pt (bx + nx * off) (by + ny * off))]
  in if not (borderVisible b) || len <= 0 then [] else case bdStyle b of
       BsDouble -> [line (-w) w [], line w w []]
       BsTriple -> [line (-2 * w) w [], line 0 w [], line (2 * w) w []]
       BsDotted -> [line 0 w [w, w]]
       BsDashed -> [line 0 w [6 * w, 4 * w]]
       BsDotDash -> [line 0 w [3 * w, w, w, w]]
       BsDotDotDash -> [line 0 w [3 * w, w, w, w, w, w]]
       _ -> [line 0 w []]

-- A NUMPAGES / SECTIONPAGES placeholder filled in.
fieldCmds :: PaintEnv -> FaceTable -> PlacedField -> [Cmd]
fieldCmds pe ft f =
  let txt = fieldText pe f
      runs = shapeRun ft (pfProps f) txt
      go _ [] = []
      go !x (gr : rest) =
        let xs = scanl (\gx g -> gx + sgAdv g) x (grGlyphs gr)
            pos = [ (sgGid g, pt gx, pt (pfBase f) - pt (grRise gr)) | (g, gx) <- zip (grGlyphs gr) xs ]
            x' = last xs
        in glyphRunCmds faceGlyphKey ft (grFace gr) (pt (grEm gr)) (grHScale gr) (pfColor f) [ p | p@(g, _, _) <- pos, g >= 0 ] ++ go x' rest
  in go (pfX f) runs

fieldText :: PaintEnv -> PlacedField -> T.Text
fieldText pe f =
  let n = case pfKind f of
        FldNumPages -> peTotalPages pe
        FldSectionPages -> peSectPages pe (pfSect f)
        FldPage -> Nothing
  in maybe "\x2026" (formatNumber (pfFmt f)) n

------------------------------------------------------------------------------
-- Objects

kitOf :: PaintEnv -> TextKit
kitOf pe = docTextKit faceGlyphKey (leFaces (peEnv pe))

-- An object in its box.
objectCmds :: BoxCache -> PaintEnv -> DocModel -> Int -> PlacedObj -> ([Cmd], [String])
objectCmds cache pe dm depth po =
  let b = poBox po
      bw = max 0 (bxW b); bh = max 0 (bxH b)
      place r = ([CTransform (translateA (pt (bxX b)) (pt (bxY b))) (orCmds r) | not (null (orCmds r))], orNotes r)
  in case poObject po of
       ObjImage r -> imageCmds pe po r
       -- A page-level drawing reuses the text-box layouts its selection
       -- text was made from (each box is laid out once per page).
       ObjDrawing d | depth == 0 ->
         let laid = [ (tfSpec f, tfBlocks f, l) | (f, l) <- cachedBoxes cache pe dm po ]
         in place (renderDrawing (drawEnvWith laid pe dm depth) d bw bh)
       other -> place (renderObject pe dm depth (poProps po) (poAvail po) other bw bh)

-- Render a non-picture object (or a picture, for a drawing's nested
-- object) into a box of a size, in object-local points.
renderObject :: PaintEnv -> DocModel -> Int -> RunProps -> Twip64 -> Object -> Twip64 -> Twip64 -> ObjResult
renderObject pe dm depth rp avail o bw bh = case o of
  ObjDrawing d -> renderDrawing (drawEnv pe dm depth) d bw bh
  ObjChart c -> renderChart kit c bw bh
  ObjMath m -> layoutMath kit m (if avail > 0 then avail else bw)
  ObjPlaceholder label -> placeholderObj kit rp bw bh label
  ObjImage r ->
    let (cs, ns) = imageCmds pe (PlacedObj (Box 0 0 bw bh) o 0 rp) r
    in ObjResult bw bh bh cs ns
  where kit = kitOf pe

drawEnv :: PaintEnv -> DocModel -> Int -> DrawEnv
drawEnv = drawEnvWith []

-- A drawing environment whose block layout first looks among layouts
-- already made for this drawing (by spec and blocks).
drawEnvWith :: [(BoxSpec, Seq Block, (Twip64, [Item], [String]))] -> PaintEnv -> DocModel -> Int -> DrawEnv
drawEnvWith laid pe dm depth = DrawEnv
  { deKit = kitOf pe
  , deLayout = \spec blocks ->
      let (h, items, notes) = case [ l | (sp, bs, l) <- laid, sp == spec, bs == blocks ] of
            (l : _) -> l
            [] -> let (is, hh, ns) = layoutBox (peEnv pe) dm (depth + 1) (bsWidth spec) (bsWrap spec) (bsBackground spec) blocks
                  in (hh, is, ns)
          (css, nss) = unzip (map (itemCmds pe dm (depth + 1)) items)
          cs = concat css
          ns = concat nss
      in BoxLayout { blHeight = h, blCmds = cs, blNotes = notes ++ ns }
  , deImage = peImage pe
  , deSvg = peSvg pe
  , deObject = \o w h -> renderObject pe dm (depth + 1) (dmDefaultRun dm) 0 o w h
  , deBase = dmDefaultRun dm }

-- A picture: an SVG scene or a decoded image, cropped and faded as its
-- reference says, clipped to its box.
imageCmds :: PaintEnv -> PlacedObj -> ImageRef -> ([Cmd], [String])
imageCmds pe po r =
  let b = poBox po
      x = pt (bxX b); y = pt (bxY b); w = pt (bxW b); h = pt (bxH b)
      Crop cl ct cr cb = imCrop r
      fr v = fromIntegral (max (-100000) (min 100000 v)) / 100000 :: Double
      (l, t, rr, bb) = (fr cl, fr ct, fr cr, fr cb)
      sw = max 1e-6 (1 - l - rr); sh = max 1e-6 (1 - t - bb)
      opacity = max 0 (min 1 (fromIntegral (imAlpha r) / 100000))
      clip cs = [CClip [ClipShape identityA NonZero (rectPath x y w h)] cs]
      fade cs | opacity >= 0.999 = cs
              | otherwise = [CGroup defaultGroup { goOpacity = opacity } cs]
      svg = case (imKind r, imSvgPart r) of
        (ImgSvg, Just _) -> peSvg pe r
        _ -> Nothing
      placeholder = let res = placeholderObj (kitOf pe) (poProps po) (bxW b) (bxH b) "Picture"
                    in [CTransform (translateA x y) (orCmds res)]
  in if w <= 0 || h <= 0 then ([], []) else case svg of
       Just sc ->
         let Rect sx0 sy0 sx1 sy1 = scBounds sc
             scW = max 1e-6 (sx1 - sx0); scH = max 1e-6 (sy1 - sy0)
             fullW = w / sw; fullH = h / sh
             m = composeA (translateA (x - l * fullW) (y - t * fullH))
                          (composeA (scaleA (fullW / scW) (fullH / scH)) (translateA (-sx0) (-sy0)))
         in (clip (fade [CTransform m (scCmds sc)]), [])
       Nothing -> case peImage pe r of
         Just img | imgW img > 0 && imgH img > 0 ->
           let fullW = w / sw; fullH = h / sh
               m = Affine fullW 0 0 fullH (x - l * fullW) (y - t * fullH)
           in (clip [CImage m img defaultImageOpts { ioOpacity = opacity }], [])
         _ -> (placeholder, ["some pictures could not be shown"])

------------------------------------------------------------------------------
-- Glyphs for selection

-- | The text of a page in reading order (header, body, footnotes, footer),
-- with the text of each drawing's text boxes following the drawing: the
-- box text is set by this workstream's layout ('layoutBox', the drawing's
-- 'deLayout'), so it is selectable like any other. Box text comes as a
-- transformed frame ('Left' with the matrix from box-layout points to page
-- points).
pageTextFlow :: PaintEnv -> DocModel -> PageLayout -> [Either (Affine, [Item]) Item]
pageTextFlow pe dm pl = pageTextFlowC (boxCache pe dm (pageItems pl)) pe dm pl

pageTextFlowC :: BoxCache -> PaintEnv -> DocModel -> PageLayout -> [Either (Affine, [Item]) Item]
pageTextFlowC cache pe dm pl = concatMap expand (concat [layHeader pl, layBody pl, layFootnotes pl, layFooter pl])
  ++ concatMap boxesOnly (layBehind pl ++ layFront pl)
  where
    expand it = Right it : boxesOnly it
    boxesOnly it = case it of
      ItObject po -> map Left (boxText po (cachedBoxes cache pe dm po))
      _ -> []

-- The page's drawings' text boxes, each laid out once, keyed by where the
-- drawing is placed (the object itself settles a tie).
type BoxCache = M.Map (Twip64, Twip64, Twip64, Twip64) [(Object, [(TextBoxFrame, (Twip64, [Item], [String]))])]

boxCache :: PaintEnv -> DocModel -> [Item] -> BoxCache
boxCache pe dm items = M.fromListWith (++)
  [ (boxKey (poBox po), [(poObject po, objectBoxes pe dm po)]) | ItObject po <- items, isDrawing (poObject po) ]
  where isDrawing o = case o of
          ObjDrawing _ -> True
          _ -> False

boxKey :: Box -> (Twip64, Twip64, Twip64, Twip64)
boxKey b = (bxX b, bxY b, bxW b, bxH b)

cachedBoxes :: BoxCache -> PaintEnv -> DocModel -> PlacedObj -> [(TextBoxFrame, (Twip64, [Item], [String]))]
cachedBoxes cache pe dm po = case M.lookup (boxKey (poBox po)) cache of
  Just cands | Just bs <- lookup (poObject po) cands -> bs
  _ -> objectBoxes pe dm po

-- Every text box of a placed drawing, laid out once (at text-box depth 1).
objectBoxes :: PaintEnv -> DocModel -> PlacedObj -> [(TextBoxFrame, (Twip64, [Item], [String]))]
objectBoxes pe dm po = case poObject po of
  ObjDrawing d ->
    let b = poBox po
        lay spec blocks = let (items, h, notes) = layoutBox (peEnv pe) dm 1 (bsWidth spec) (bsWrap spec) (bsBackground spec) blocks
                          in (h, (h, items, notes))
    in drawingTextBoxesWith lay d (bxW b) (bxH b)
  _ -> []

boxText :: PlacedObj -> [(TextBoxFrame, (Twip64, [Item], [String]))] -> [(Affine, [Item])]
boxText po bs =
  let b = poBox po
      place = translateA (pt (bxX b)) (pt (bxY b))
  in [ (composeA place (tfMatrix f), items) | (f, (_, items, _)) <- bs ]

-- | The laid-out text of a placed object's text boxes, each with the matrix
-- from its box-layout space (points) to page points. Empty for anything but
-- a drawing.
objectText :: PaintEnv -> DocModel -> PlacedObj -> [(Affine, [Item])]
objectText pe dm po = boxText po (objectBoxes pe dm po)

pageGlyphs :: PaintEnv -> [Either (Affine, [Item]) Item] -> [PageGlyph]
pageGlyphs pe flow = zipWith (\k g -> g { pgSeq = k }) [0 ..] (concatMap one flow)
  where
    one x = case x of
      Right it -> go identityA 0 it
      Left (m, items) -> concatMap (go m (dirOf m)) items
    dirOf (Affine a b _ _ _ _)
      | abs b > abs a = if b > 0 then 1 else 3
      | a < 0 = 2
      | otherwise = 0
    go :: Affine -> Int -> Item -> [PageGlyph]
    go m dir it = case it of
      ItGlyphs pr -> runGlyphs m dir pr
      ItField f ->
        let txt = fieldText pe f
            n = T.length txt
            adv = if n > 0 then pfW f `div` fromIntegral n else 0
        in [ box m dir (pfX f + fromIntegral k * adv) adv (pfTop f) (pfBottom f) (pfBase f)
                     (pt (pfBottom f - pfTop f) * 0.8) (T.singleton c)
           | (k, c) <- zip [0 :: Int ..] (T.unpack txt), n > 0 ]
      ItFrame fr kids ->
        let m' = composeA m (composeA (translateA (pt (frX fr)) (pt (frY fr))) (turnA (frTurn fr)))
        in concatMap (go m' ((dir + frTurn fr) `mod` 4)) kids
      _ -> []
    runGlyphs m dir pr = concat
      [ [ box m dir (prX pr + lgX g + fromIntegral k * part) part (prTop pr) (prBottom pr) (prBase pr) (pt (prEm pr)) (T.singleton c)
        | (k, c) <- zip [0 :: Int ..] cs ]
      | g <- prGlyphs pr, let cs = T.unpack (lgSrc g), not (null cs)
      , let part = lgAdv g `div` fromIntegral (length cs) ]
    box m dir x0 adv top bot base size txt =
      let ps = [ apply m (Pt (pt x) (pt y)) | x <- [x0, x0 + adv], y <- [top, bot] ]
          xs = [ a | Pt a _ <- ps ]; ys = [ c | Pt _ c <- ps ]
          Pt bx by = apply m (Pt (pt x0) (pt base))
      in PageGlyph { pgX0 = minimum xs, pgX1 = maximum xs, pgTop = minimum ys, pgBot = maximum ys
                   , pgBase = if odd dir then bx else by, pgSize = size, pgText = txt, pgSeq = 0, pgDir = dir }
    apply (Affine a b c d e f) (Pt x y) = Pt (a * x + c * y + e) (b * x + d * y + f)
