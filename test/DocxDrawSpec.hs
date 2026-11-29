{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE LambdaCase #-}
module DocxDrawSpec (docxDrawSpec) where

import Control.Exception (evaluate)
import Data.Array.Unboxed ((!))
import qualified Data.Array.Unboxed as UA
import Data.List (foldl', isInfixOf)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust, isNothing)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T
import Data.Word (Word8)

import Cmedit.DocModel
import Cmedit.DocObject
import Cmedit.DocxDraw
import Cmedit.DocxPreset
import Cmedit.DocxVml
import Cmedit.Geom
import Cmedit.Image (Image(..))
import Cmedit.Raster (RenderOpts(..), defaultRenderOpts, renderScene)
import Cmedit.Scene
import Cmedit.XmlNs (Element(..), Ns(..), QName(..), RelTarget(..), parseTreeText)

------------------------------------------------------------------------------
-- Helpers

nsHeader :: Text
nsHeader = T.concat
  [ " xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'"
  , " xmlns:r='http://schemas.openxmlformats.org/officeDocument/2006/relationships'"
  , " xmlns:a='http://schemas.openxmlformats.org/drawingml/2006/main'"
  , " xmlns:pic='http://schemas.openxmlformats.org/drawingml/2006/picture'"
  , " xmlns:wp='http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'"
  , " xmlns:wps='http://schemas.microsoft.com/office/word/2010/wordprocessingShape'"
  , " xmlns:wpg='http://schemas.microsoft.com/office/word/2010/wordprocessingGroup'"
  , " xmlns:wpc='http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas'"
  , " xmlns:lc='http://schemas.openxmlformats.org/drawingml/2006/lockedCanvas'"
  , " xmlns:dgm='http://schemas.openxmlformats.org/drawingml/2006/diagram'"
  , " xmlns:dsp='http://schemas.microsoft.com/office/drawing/2008/diagram'"
  , " xmlns:asvg='http://schemas.microsoft.com/office/drawing/2016/SVG/main'"
  , " xmlns:v='urn:schemas-microsoft-com:vml'"
  , " xmlns:o='urn:schemas-microsoft-com:office:office'"
  , " xmlns:w10='urn:schemas-microsoft-com:office:word'"
  ]

parseEl :: Text -> Element
parseEl xml = case parseTreeText xml of
  Just (el, _) -> el
  Nothing -> error ("DocxDrawSpec: failed to parse test XML: " ++ T.unpack (T.take 120 xml))

wrapRoot :: Text -> Text -> Element
wrapRoot tag inner = parseEl (T.concat ["<", tag, nsHeader, ">", inner, "</", tag, ">"])

-- | Extract all vertices (points) referenced by a Path.
ptX, ptY :: Pt -> Double
ptX (Pt x _) = x
ptY (Pt _ y) = y

pathPoints :: Path -> [Pt]
pathPoints = concatMap segPts
  where
    segPts (MoveTo p) = [p]
    segPts (LineTo p) = [p]
    segPts (QuadTo p1 p2) = [p1, p2]
    segPts (CubicTo p1 p2 p3) = [p1, p2, p3]
    segPts ClosePath = []

-- | Sample points lying ON a Path (move/line endpoints and curve t=0.5 midpoints).
pathSamplePoints :: Path -> [Pt]
pathSamplePoints = go (Pt 0 0) (Pt 0 0)
  where
    go _ _ [] = []
    go _ _ (MoveTo p : rest) = p : go p p rest
    go _ start (LineTo p : rest) = p : go p start rest
    go cur start (QuadTo p1 p2 : rest) =
      let mid = Pt (0.25 * ptX cur + 0.5 * ptX p1 + 0.25 * ptX p2)
                   (0.25 * ptY cur + 0.5 * ptY p1 + 0.25 * ptY p2)
      in mid : p2 : go p2 start rest
    go cur start (CubicTo p1 p2 p3 : rest) =
      let mid = Pt (0.125 * ptX cur + 0.375 * ptX p1 + 0.375 * ptX p2 + 0.125 * ptX p3)
                   (0.125 * ptY cur + 0.375 * ptY p1 + 0.375 * ptY p2 + 0.125 * ptY p3)
      in mid : p3 : go p3 start rest
    go _ start (ClosePath : rest) = start : go start start rest

allFinitePt :: Pt -> Bool
allFinitePt (Pt x y) = not (isNaN x || isInfinite x || isNaN y || isInfinite y)

allFinitePath :: Path -> Bool
allFinitePath = all allFinitePt . pathPoints

allFiniteCmds :: [Cmd] -> Bool
allFiniteCmds = all ok
  where
    ok (CFill m _ _ p) = okA m && allFinitePath p
    ok (CStroke m _ _ p) = okA m && allFinitePath p
    ok (CClip cs kids) = all okClip cs && allFiniteCmds kids
    ok (CTransform m kids) = okA m && allFiniteCmds kids
    ok (CGroup _ kids) = allFiniteCmds kids
    ok (CImage m _ _) = okA m
    ok (CGlyphs m _ gs) = okA m && all (\(Glyph gm _ gp) -> okA gm && allFinitePath gp) gs
    ok (CStencil m _ _ _) = okA m
    ok (CGouraud m _) = okA m
    ok (CGouraudRamp m _ _) = okA m
    okClip (ClipShape m _ p) = okA m && allFinitePath p
    okA (Affine a b c d e f) = all (\v -> not (isNaN v || isInfinite v)) [a, b, c, d, e, f]

pathBBox :: Path -> Maybe Rect
pathBBox p = case pathPoints p of
  [] -> Nothing
  (Pt x0 y0 : ps) ->
    let step (Rect l t r b) (Pt x y) = Rect (min l x) (min t y) (max r x) (max b y)
    in Just (foldl' step (Rect x0 y0 x0 y0) ps)

approx :: Double -> Double -> Double -> Bool
approx eps a b = abs (a - b) <= eps

-- | Collect all leaf Cmds with their accumulated transform matrix.
flattenCmds :: Affine -> [Cmd] -> [(Affine, Cmd)]
flattenCmds m = concatMap go
  where
    go (CTransform m2 kids) = flattenCmds (m `composeA` m2) kids
    go (CClip _ kids)       = flattenCmds m kids
    go (CGroup _ kids)      = flattenCmds m kids
    go c                    = [(m, c)]

hasClipCmd :: [Cmd] -> Bool
hasClipCmd = any go
  where
    go (CClip _ _) = True
    go (CTransform _ ks) = hasClipCmd ks
    go (CGroup _ ks) = hasClipCmd ks
    go _ = False

-- | Solid 4x4 RGBA test image.
solidTestImage :: Word8 -> Word8 -> Word8 -> Word8 -> Image
solidTestImage r g b a =
  let px = concat (replicate 16 [r, g, b, a])
  in Image 4 4 "png" (UA.listArray (0, length px - 1) px)

-- | Count pixels in an Image that differ from white (255,255,255,255).
countNonWhitePixels :: Image -> Int
countNonWhitePixels img =
  let n = imgW img * imgH img
      arr = imgPix img
      isInk i =
        let o = i * 4
        in arr ! o < 250 || arr ! (o + 1) < 250 || arr ! (o + 2) < 250
  in length (filter isInk [0 .. n - 1])

-- | Build a simple TextKit stub for testing WordArt and placeholders.
stubTextKit :: TextKit
stubTextKit = nullTextKit
  { tkMeasure = \_ txt ->
      let n = fromIntegral (T.length txt)
      in TextExtent (ptToTwip64 (n * 6.0)) (ptsT 8) (ptsT 2)
  , tkDraw = \_ (Pt x y) txt ->
      let w = fromIntegral (T.length txt) * 6.0
      in [CFill identityA NonZero (PSolid black) (rectPath x (y - 8.0) w 10.0)]
  }

-- | Theme with explicit accent colours and a fmtScheme for wps:style testing.
sampleTheme :: Theme
sampleTheme = defaultTheme
  { thDk1 = Color 0 0 0 1
  , thLt1 = Color 1 1 1 1
  , thAccents =
      [ Color 0.2667 0.4471 0.7686 1  -- accent1 #4472C4
      , Color 0.9294 0.4902 0.1922 1  -- accent2 #ED7D31
      , Color 0.6471 0.6471 0.6471 1  -- accent3 #A5A5A5
      , Color 1.0 0.7529 0.0 1
      , Color 0.3569 0.6078 0.8353 1
      , Color 0.4392 0.6784 0.2784 1
      ]
  }

sampleThemeXml :: Element
sampleThemeXml = parseEl $ T.concat
  [ "<a:theme", nsHeader, ">"
  , "  <a:themeElements>"
  , "    <a:fmtScheme name='Office'>"
  , "      <a:fillStyleLst>"
  , "        <a:solidFill><a:schemeClr val='phClr'/></a:solidFill>"
  , "        <a:gradFill><a:gsLst>"
  , "          <a:gs pos='0'><a:schemeClr val='phClr'><a:tint val='50000'/></a:schemeClr></a:gs>"
  , "          <a:gs pos='100000'><a:schemeClr val='phClr'><a:shade val='50000'/></a:schemeClr></a:gs>"
  , "        </a:gsLst><a:lin ang='5400000'/></a:gradFill>"
  , "      </a:fillStyleLst>"
  , "      <a:lnStyleLst>"
  , "        <a:ln w='12700' cap='flat'><a:solidFill><a:schemeClr val='phClr'/></a:solidFill><a:prstDash val='solid'/></a:ln>"
  , "        <a:ln w='25400' cap='rnd'><a:solidFill><a:schemeClr val='phClr'><a:shade val='75000'/></a:schemeClr></a:solidFill><a:prstDash val='dash'/></a:ln>"
  , "      </a:lnStyleLst>"
  , "    </a:fmtScheme>"
  , "  </a:themeElements>"
  , "</a:theme>"
  ]

------------------------------------------------------------------------------
-- Test suite

docxDrawSpec :: (String -> Bool -> IO ()) -> IO ()
docxDrawSpec check = do
  ----------------------------------------------------------------------------
  -- 1. Preset catalog & evaluator tests
  ----------------------------------------------------------------------------
  let requiredPresets =
        [ "rect", "roundRect"
        , "snip1Rect", "snip2SameRect", "snip2DiagRect", "snipRoundRect"
        , "round1Rect", "round2SameRect", "round2DiagRect"
        , "ellipse", "triangle", "rtTriangle", "diamond", "parallelogram", "trapezoid"
        , "pentagon", "hexagon", "octagon", "plus"
        , "star4", "star5", "star6", "star8", "star12", "star24"
        , "rightArrow", "leftArrow", "upArrow", "downArrow"
        , "leftRightArrow", "upDownArrow", "bentArrow", "curvedRightArrow"
        , "chevron", "homePlate", "notchedRightArrow", "stripedRightArrow"
        , "wedgeRectCallout", "wedgeRoundRectCallout", "wedgeEllipseCallout"
        , "cloudCallout", "borderCallout1", "borderCallout2"
        , "flowChartProcess", "flowChartDecision", "flowChartTerminator"
        , "flowChartInputOutput", "flowChartDocument", "flowChartMultidocument"
        , "flowChartPredefinedProcess", "flowChartManualInput", "flowChartConnector"
        , "flowChartOffpageConnector", "flowChartPreparation", "flowChartPunchedCard"
        , "flowChartDelay", "flowChartDisplay", "flowChartMagneticDisk"
        , "flowChartSort", "flowChartMerge", "flowChartExtract"
        , "flowChartOr", "flowChartSummingJunction"
        , "leftBrace", "rightBrace", "leftBracket", "rightBracket", "bracePair", "bracketPair"
        , "line", "straightConnector1", "bentConnector2", "bentConnector3", "curvedConnector3"
        , "can", "cube", "donut", "noSmoking", "blockArc", "arc", "chord", "pie"
        , "frame", "halfFrame", "heart", "lightningBolt", "sun", "moon", "smileyFace"
        , "foldedCorner", "bevel", "plaque", "cloud", "wave"
        ]

  check "preset: all requested presets are defined"
    (all isKnownPreset requiredPresets && length presetNames >= 60)

  check "preset: every preset evaluates to finite non-empty paths at defaults"
    (all (\nm ->
            let r = evalPreset nm [] 120 80
            in grKnown r && not (null (grPaths r))
               && all (\ep -> not (null (epPath ep)) && allFinitePath (epPath ep)) (grPaths r))
         presetNames)

  check "preset: every preset stays finite at extreme adjust values"
    (let extremes = [-10000000, -1, 0, 50000, 100000, 10000000]
         avsFor v = [("adj", v), ("adj1", v), ("adj2", v), ("adj3", v), ("adj4", v)]
     in all (\nm ->
              all (\v ->
                    let r = evalPreset nm (avsFor v) 120 80
                    in all (allFinitePath . epPath) (grPaths r))
                  extremes)
            presetNames)

  check "preset: unknown preset falls back to rect with grKnown=False and note"
    (let r = evalPreset "definitelyNotAPreset" [] 100 50
     in not (grKnown r) && not (null (grNotes r))
        && case grPaths r of
             [ep] -> pathBBox (epPath ep) == Just (Rect 0 0 100 50)
             _    -> False)

  -- All 17 ECMA-376 guide formula operations
  let gEnv = M.fromList [("a", 100), ("b", 50), ("c", 25), ("neg", -40), ("zero", 0), ("ang90", 5400000), ("ang45", 2700000)]
  check "preset: all 17 guide formula ops evaluate accurately"
    (and
      [ approx 1e-6 (evalGuideExpr gEnv "*/ a b c") 200
      , approx 1e-6 (evalGuideExpr gEnv "+- a b c") 125
      , approx 1e-6 (evalGuideExpr gEnv "+/ a b c") 6
      , approx 1e-6 (evalGuideExpr gEnv "?: a b c") 50
      , approx 1e-6 (evalGuideExpr gEnv "?: neg b c") 25
      , approx 1e-6 (evalGuideExpr gEnv "?: zero b c") 25
      , approx 1e-6 (evalGuideExpr gEnv "abs neg") 40
      , approx 1e-2 (evalGuideExpr gEnv "at2 0 100") 5400000
      , approx 1e-6 (evalGuideExpr gEnv "cat2 100 0 100") 0
      , approx 1e-6 (evalGuideExpr gEnv "sat2 100 0 100") 100
      , approx 1e-6 (evalGuideExpr gEnv "cos 100 ang90") 0
      , approx 1e-6 (evalGuideExpr gEnv "sin 100 ang90") 100
      , approx 1e-4 (evalGuideExpr gEnv "tan 100 ang45") 100
      , approx 1e-6 (evalGuideExpr gEnv "max a b") 100
      , approx 1e-6 (evalGuideExpr gEnv "min a b") 50
      , approx 1e-6 (evalGuideExpr gEnv "mod 3 4 0") 5
      , approx 1e-6 (evalGuideExpr gEnv "pin 10 25 20") 20
      , approx 1e-6 (evalGuideExpr gEnv "pin 10 5 20") 10
      , approx 1e-6 (evalGuideExpr gEnv "sqrt 144") 12
      , approx 1e-6 (evalGuideExpr gEnv "val a") 100
      ])

  -- custGeom evaluation
  check "preset: custGeom evaluates guides, bezier/arc/close, fill/stroke flags"
    (let avs = [Guide "adj" "val 50000"]
         gds = [Guide "mx" "*/ w adj 100000"]
         cp1 = CustPath 0 0 True True
                 [ PcMove (GeomPt (GvLit 0) (GvLit 0))
                 , PcLine (GeomPt (GvRef "mx") (GvLit 0))
                 , PcQuad (GeomPt (GvRef "w") (GvLit 0)) (GeomPt (GvRef "w") (GvRef "h"))
                 , PcCubic (GeomPt (GvRef "mx") (GvRef "h")) (GeomPt (GvLit 0) (GvRef "h")) (GeomPt (GvLit 0) (GvLit 0))
                 , PcClose ]
         cp2 = CustPath 100 100 False True
                 [ PcMove (GeomPt (GvLit 0) (GvLit 50))
                 , PcArc (GvLit 50) (GvLit 50) (GvLit 10800000) (GvLit 10800000) ]
         r = evalCustom avs gds [cp1, cp2] 200 100
     in length (grPaths r) == 2
        && epFillMode (head (grPaths r)) == FmNorm
        && epFillMode (grPaths r !! 1) == FmNone
        && epStroked (grPaths r !! 1)
        && all (allFinitePath . epPath) (grPaths r))

  ----------------------------------------------------------------------------
  -- 2. Geometric checks
  ----------------------------------------------------------------------------
  check "geom: rect bounding box equals its extent"
    (let r = evalPreset "rect" [] 137.5 82.25
     in case grPaths r of
          [ep] -> case pathBBox (epPath ep) of
                    Just (Rect l t ri b) ->
                      approx 1e-6 l 0 && approx 1e-6 t 0
                      && approx 1e-6 ri 137.5 && approx 1e-6 b 82.25
                    Nothing -> False
          _ -> False)

  check "geom: ellipse sample points lie on the ellipse equation"
    (let w = 160.0; h = 90.0
         cx = w / 2; cy = h / 2; rx = w / 2; ry = h / 2
         r = evalPreset "ellipse" [] w h
         onEllipse (Pt x y) =
           let v = ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2
           in abs (v - 1.0) < 0.01
     in case grPaths r of
          [ep] -> let pts = pathSamplePoints (epPath ep)
                  in length pts >= 8 && all onEllipse pts
          _ -> False)

  check "geom: 90-degree rotation maps corners correctly"
    (let wPt = 100.0; hPt = 100.0
         xf = Xfrm 0 0 (ptToTwip64 wPt) (ptToTwip64 hPt) 5400000 False False -- 90 deg CW in y-down
         dr = Drawing (ptToTwip64 wPt) (ptToTwip64 hPt)
                [Shape xf (SkGeom (GeomPreset "rect" []) (ShapeStyle (FillSolid black) Nothing) Nothing)]
         res = renderDrawing nullDrawEnv dr (ptToTwip64 wPt) (ptToTwip64 hPt)
         leaves = flattenCmds identityA (orCmds res)
     in case leaves of
          [(mat, CFill m2 _ _ path)] ->
            let m = mat `composeA` m2
                pts = map (applyA m) (take 4 (pathPoints path))
                -- (0,0)->(100,0), (100,0)->(100,100), (100,100)->(0,100), (0,100)->(0,0)
                expected = [Pt 100 0, Pt 100 100, Pt 0 100, Pt 0 0]
            in length pts == 4
               && and [ approx 1e-4 (ptX p) (ptX e) && approx 1e-4 (ptY p) (ptY e)
                      | (p, e) <- zip pts expected ]
          _ -> False)

  check "geom: flipH mirrors x coordinates about box centre"
    (let wPt = 120.0; hPt = 60.0
         xf = Xfrm 0 0 (ptToTwip64 wPt) (ptToTwip64 hPt) 0 True False
         -- Asymmetric shape: rtTriangle has vertices (0,0), (w,h), (0,h)
         dr = Drawing (ptToTwip64 wPt) (ptToTwip64 hPt)
                [Shape xf (SkGeom (GeomPreset "rtTriangle" []) (ShapeStyle (FillSolid black) Nothing) Nothing)]
         res = renderDrawing nullDrawEnv dr (ptToTwip64 wPt) (ptToTwip64 hPt)
         leaves = flattenCmds identityA (orCmds res)
     in case leaves of
          [(mat, CFill m2 _ _ path)] ->
            let m = mat `composeA` m2
                rawPts = pathPoints path
                flippedPts = map (applyA m) rawPts
            in not (null rawPts)
               && and [ approx 1e-4 (ptX fp) (wPt - ptX rp) && approx 1e-4 (ptY fp) (ptY rp)
                      | (rp, fp) <- zip rawPts flippedPts ]
          _ -> False)

  check "geom: flipV mirrors y coordinates about box centre"
    (let wPt = 120.0; hPt = 60.0
         xf = Xfrm 0 0 (ptToTwip64 wPt) (ptToTwip64 hPt) 0 False True
         dr = Drawing (ptToTwip64 wPt) (ptToTwip64 hPt)
                [Shape xf (SkGeom (GeomPreset "rtTriangle" []) (ShapeStyle (FillSolid black) Nothing) Nothing)]
         res = renderDrawing nullDrawEnv dr (ptToTwip64 wPt) (ptToTwip64 hPt)
         leaves = flattenCmds identityA (orCmds res)
     in case leaves of
          [(mat, CFill m2 _ _ path)] ->
            let m = mat `composeA` m2
                rawPts = pathPoints path
                flippedPts = map (applyA m) rawPts
            in not (null rawPts)
               && and [ approx 1e-4 (ptX fp) (ptX rp) && approx 1e-4 (ptY fp) (hPt - ptY rp)
                      | (rp, fp) <- zip rawPts flippedPts ]
          _ -> False)

  ----------------------------------------------------------------------------
  -- 3. DrawingML parsing & rendering unit tests
  ----------------------------------------------------------------------------
  -- Basic wps:wsp with solidFill, line dash/cap/join/arrowheads
  check "dml: parses wps:wsp fill, line dash/cap/join, and arrowheads"
    (let el = wrapRoot "wps:wsp" $ T.concat
                [ "<wps:spPr>"
                , "  <a:xfrm rot='1800000' flipH='1'><a:off x='0' y='0'/><a:ext cx='1270000' cy='635000'/></a:xfrm>"
                , "  <a:prstGeom prst='roundRect'><a:avLst><a:gd name='adj' fmla='val 25000'/></a:avLst></a:prstGeom>"
                , "  <a:solidFill><a:srgbClr val='FF0000'><a:alpha val='50000'/></a:srgbClr></a:solidFill>"
                , "  <a:ln w='25400' cap='rnd'>"
                , "    <a:solidFill><a:srgbClr val='0000FF'/></a:solidFill>"
                , "    <a:prstDash val='dashDot'/>"
                , "    <a:bevel/>"
                , "    <a:headEnd type='oval' w='sm' len='sm'/>"
                , "    <a:tailEnd type='triangle' w='lg' len='lg'/>"
                , "  </a:ln>"
                , "</wps:spPr>"
                ]
         (mDr, _) = parseDrawing nullDrawParseEnv (ptsT 100) (ptsT 50) el
     in case mDr of
          Just dr@(Drawing _ _ [Shape xf (SkGeom (GeomPreset "roundRect" [("adj", 25000)]) (ShapeStyle (FillSolid (Color r _ _ a)) (Just ls)) Nothing)]) ->
            xfRot xf == 1800000 && xfFlipH xf && not (xfFlipV xf)
            && approx 1e-3 r 1.0 && approx 1e-3 a 0.5
            && lnDash ls == DashDashDot && lnCap ls == CapRound && lnJoin ls == JoinBevel
            && lnHead ls == Just (ArrowEnd ArrowOval ArrowSm ArrowSm)
            && lnTail ls == Just (ArrowEnd ArrowTriangle ArrowLg ArrowLg)
            && let res = renderDrawing nullDrawEnv dr (ptsT 100) (ptsT 50)
                   -- Open line with headEnd + tailEnd renders stroke + 2 arrowheads
                   lineDr = Drawing (ptsT 100) (ptsT 50)
                              [Shape (Xfrm 0 0 (ptsT 100) (ptsT 50) 0 False False)
                                 (SkGeom (GeomPreset "line" []) (ShapeStyle FillNone (Just ls)) Nothing)]
                   lineRes = renderDrawing nullDrawEnv lineDr (ptsT 100) (ptsT 50)
               in (orW res, orH res, orBase res) == (ptsT 100, ptsT 50, ptsT 50)
                  && allFiniteCmds (orCmds res)
                  && length (flattenCmds identityA (orCmds res)) == 2     -- closed shape: fill + stroke
                  && allFiniteCmds (orCmds lineRes)
                  && length (flattenCmds identityA (orCmds lineRes)) >= 3 -- open line: stroke + head + tail
          _ -> False)

  -- Custom dash
  check "dml: parses custom a:custDash"
    (let el = wrapRoot "wps:wsp" $ T.concat
                [ "<wps:spPr>"
                , "  <a:prstGeom prst='line'/>"
                , "  <a:ln w='12700'><a:solidFill><a:srgbClr val='000000'/></a:solidFill>"
                , "    <a:custDash><a:ds d='400000' sp='200000'/><a:ds d='100000' sp='200000'/></a:custDash>"
                , "  </a:ln>"
                , "</wps:spPr>" ]
         (mDr, _) = parseDrawing nullDrawParseEnv (ptsT 100) 0 el
     in case mDr of
          Just dr@(Drawing _ _ [Shape _ (SkGeom _ (ShapeStyle _ (Just ls)) _)]) ->
            lnDash ls == DashCustom [400000, 200000, 100000, 200000]
            && let res = renderDrawing nullDrawEnv dr (ptsT 100) 0
               in not (null (orCmds res)) && allFiniteCmds (orCmds res) -- horizontal line still renders!
          _ -> False)

  -- Gradients (linear and radial) and pattern fill note
  check "dml: parses linear and radial gradients and pattern fill note"
    (let elLin = wrapRoot "wps:wsp" $ T.concat
                   [ "<wps:spPr><a:prstGeom prst='rect'/>"
                   , "<a:gradFill><a:gsLst>"
                   , "  <a:gs pos='0'><a:srgbClr val='FF0000'/></a:gs>"
                   , "  <a:gs pos='100000'><a:srgbClr val='0000FF'/></a:gs>"
                   , "</a:gsLst><a:lin ang='2700000'/></a:gradFill></wps:spPr>" ]
         elRad = wrapRoot "wps:wsp" $ T.concat
                   [ "<wps:spPr><a:prstGeom prst='ellipse'/>"
                   , "<a:gradFill><a:gsLst>"
                   , "  <a:gs pos='0'><a:srgbClr val='FFFFFF'/></a:gs>"
                   , "  <a:gs pos='100000'><a:srgbClr val='000000'/></a:gs>"
                   , "</a:gsLst><a:path path='circle'/></a:gradFill></wps:spPr>" ]
         elPat = wrapRoot "wps:wsp" $ T.concat
                   [ "<wps:spPr><a:prstGeom prst='rect'/>"
                   , "<a:pattFill prst='pct20'><a:fgClr><a:srgbClr val='224466'/></a:fgClr></a:pattFill></wps:spPr>" ]
         (mLin, _) = parseDrawing nullDrawParseEnv (ptsT 80) (ptsT 40) elLin
         (mRad, _) = parseDrawing nullDrawParseEnv (ptsT 80) (ptsT 40) elRad
         (mPat, patNotes) = parseDrawing nullDrawParseEnv (ptsT 80) (ptsT 40) elPat
         okLin = case mLin of
           Just dr@(Drawing _ _ [Shape _ (SkGeom _ (ShapeStyle (FillGradient (GradLinear 2700000) stops) _) _)]) ->
             length stops == 2 && not (null (orCmds (renderDrawing nullDrawEnv dr (ptsT 80) (ptsT 40))))
           _ -> False
         okRad = case mRad of
           Just dr@(Drawing _ _ [Shape _ (SkGeom _ (ShapeStyle (FillGradient GradRadial stops) _) _)]) ->
             length stops == 2 && not (null (orCmds (renderDrawing nullDrawEnv dr (ptsT 80) (ptsT 40))))
           _ -> False
         okPat = case mPat of
           Just (Drawing _ _ [Shape _ (SkGeom _ (ShapeStyle (FillSolid _) _) _)]) ->
             any ("pattern" `isInfixOf`) patNotes
           _ -> False
     in okLin && okRad && okPat)

  -- wps:style resolution against theme & fmtScheme (phClr) + colour transforms
  check "dml: resolves wps:style fillRef/lnRef/fontRef via theme fmtScheme & colour transforms"
    (let pEnv = nullDrawParseEnv
           { dpTheme = sampleTheme
           , dpThemeXml = Just sampleThemeXml
           , dpTextBox = \c _ -> Seq.singleton (BPar (Par defaultParProps (-1) Nothing defaultRunProps { rpColor = c } Seq.empty Seq.empty))
           }
         el = wrapRoot "wps:wsp" $ T.concat
                [ "<wps:spPr><a:prstGeom prst='rect'/></wps:spPr>"
                , "<wps:style>"
                , "  <a:lnRef idx='2'><a:schemeClr val='accent1'/></a:lnRef>"
                , "  <a:fillRef idx='2'><a:schemeClr val='accent2'/></a:fillRef>"
                , "  <a:fontRef idx='minor'><a:schemeClr val='lt1'><a:lumMod val='80000'/></a:schemeClr></a:fontRef>"
                , "</wps:style>"
                , "<wps:txbx><w:txbxContent><w:p/></w:txbxContent></wps:txbx>"
                ]
         (mDr, _) = parseDrawing pEnv (ptsT 100) (ptsT 50) el
     in case mDr of
          Just (Drawing _ _ [Shape _ (SkGeom _ (ShapeStyle (FillGradient _ stops) (Just ls)) (Just tb))]) ->
            length stops == 2
            && lnDash ls == DashDash && lnCap ls == CapRound
            && case Seq.viewl (tbBlocks tb) of
                 BPar p Seq.:< _ -> case rpColor (parMark p) of
                   Just (Color r g b _) -> approx 0.05 r 0.8 && approx 0.05 g 0.8 && approx 0.05 b 0.8
                   Nothing -> False
                 _ -> False
          _ -> False)

  -- Colour transforms: tint, shade, lumMod/lumOff, satMod
  check "dml: colour transforms tint/shade/lumMod/lumOff/satMod"
    (let mkShape mods = wrapRoot "wps:wsp" $ T.concat
           [ "<wps:spPr><a:prstGeom prst='rect'/>"
           , "<a:solidFill><a:srgbClr val='804020'>", mods, "</a:srgbClr></a:solidFill></wps:spPr>" ]
         getCol mods = case parseDrawing nullDrawParseEnv (ptsT 10) (ptsT 10) (mkShape mods) of
           (Just (Drawing _ _ [Shape _ (SkGeom _ (ShapeStyle (FillSolid c) _) _)]), _) -> Just c
           _ -> Nothing
         okTint = case getCol "<a:tint val='50000'/>" of
           Just (Color r _ _ _) -> r > 0.7 && r < 0.8 -- 0.502*0.5 + 0.5 = 0.751
           _ -> False
         okShade = case getCol "<a:shade val='50000'/>" of
           Just (Color r _ _ _) -> r > 0.2 && r < 0.3 -- 0.502*0.5 = 0.251
           _ -> False
         okLum = case getCol "<a:lumMod val='50000'/><a:lumOff val='25000'/>" of
           Just (Color r g b _) -> r > g && g > b && r < 0.75
           _ -> False
         okSat0 = case getCol "<a:satMod val='0'/>" of
           Just (Color r g b _) -> approx 0.02 r g && approx 0.02 g b
           _ -> False
     in okTint && okShade && okLum && okSat0)

  -- Group wpg:wgp with child offset and extent scaling
  check "dml: wpg:wgp group scales chOff/chExt into ext via CTransform"
    (let el = wrapRoot "wpg:wgp" $ T.concat
                [ "<wpg:grpSpPr><a:xfrm>"
                , "  <a:off x='0' y='0'/><a:ext cx='2540000' cy='1270000'/>"      -- 200 x 100 pt
                , "  <a:chOff x='127000' y='127000'/><a:chExt cx='1270000' cy='635000'/>" -- off (10,10), ext 100x50 pt => 2x scale
                , "</a:xfrm></wpg:grpSpPr>"
                , "<wps:wsp><wps:spPr>"
                , "  <a:xfrm><a:off x='127000' y='127000'/><a:ext cx='635000' cy='317500'/></a:xfrm>" -- local (10,10), 50x25 => mapped to (0,0), 100x50
                , "  <a:prstGeom prst='rect'/>"
                , "  <a:solidFill><a:srgbClr val='00FF00'/></a:solidFill>"
                , "</wps:spPr></wps:wsp>"
                ]
         (mDr, _) = parseDrawing nullDrawParseEnv (ptsT 200) (ptsT 100) el
     in case mDr of
          Just dr ->
            let res = renderDrawing nullDrawEnv dr (ptsT 200) (ptsT 100)
                leaves = flattenCmds identityA (orCmds res)
            in case leaves of
                 [(mat, CFill m2 _ _ p)] ->
                   let pts = map (applyA (mat `composeA` m2)) (pathPoints p)
                       xs = map ptX pts; ys = map ptY pts
                   in approx 1e-3 (minimum xs) 0 && approx 1e-3 (maximum xs) 100
                      && approx 1e-3 (minimum ys) 0 && approx 1e-3 (maximum ys) 50
                 _ -> False
          Nothing -> False)

  ----------------------------------------------------------------------------
  -- 4. pic:pic and parsePicture contract tests
  ----------------------------------------------------------------------------
  let picRels = \case
        "rImg" -> RelPart "word/media/photo.png" "image"
        "rSvg" -> RelPart "word/media/vec.svg" "image"
        "rEmf" -> RelPart "word/media/clip.emf" "image"
        "rWmf" -> RelPart "word/media/clip.wmf" "image"
        "rExt" -> RelExternal "https://example.com/x.png"
        _      -> RelMissing
      picEnv = nullDrawParseEnv { dpRels = picRels }
      mkPic rid extraBlip spPr = wrapRoot "pic:pic" $ T.concat
        [ "<pic:blipFill>"
        , "  <a:blip r:embed='", rid, "'>", extraBlip, "</a:blip>"
        , "  <a:srcRect l='10000' t='20000' r='10000' b='0'/>"
        , "</pic:blipFill>"
        , "<pic:spPr>", spPr, "</pic:spPr>"
        ]

  check "pic: parsePicture returns Just for plain rect with crop, alpha & svgBlip"
    (let el = mkPic "rImg"
                "<a:alphaModFix amt='75000'/><a:extLst><a:ext><asvg:svgBlip r:embed='rSvg'/></a:ext></a:extLst>"
                "<a:xfrm><a:off x='0' y='0'/><a:ext cx='1270000' cy='1270000'/></a:xfrm><a:prstGeom prst='rect'/>"
     in case parsePicture picEnv el of
          Just ref ->
            imPart ref == "word/media/photo.png"
            && imSvgPart ref == Just "word/media/vec.svg"
            && imCrop ref == Crop 10000 20000 10000 0
            && imAlpha ref == 75000
          Nothing -> False)

  check "pic: parsePicture returns Nothing for rot, flip, outline, non-rect, effects, EMF/WMF, external/missing"
    (and
      [ isNothing (parsePicture picEnv (mkPic "rImg" "" "<a:xfrm rot='900000'/>"))
      , isNothing (parsePicture picEnv (mkPic "rImg" "" "<a:xfrm flipH='1'/>"))
      , isNothing (parsePicture picEnv (mkPic "rImg" "" "<a:xfrm flipV='1'/>"))
      , isNothing (parsePicture picEnv (mkPic "rImg" "" "<a:prstGeom prst='rect'/><a:ln w='12700'><a:solidFill><a:srgbClr val='000000'/></a:solidFill></a:ln>"))
      , isNothing (parsePicture picEnv (mkPic "rImg" "" "<a:prstGeom prst='ellipse'/>"))
      , isNothing (parsePicture picEnv (mkPic "rImg" "" "<a:prstGeom prst='rect'/><a:effectLst><a:outerShdw/></a:effectLst>"))
      , isNothing (parsePicture picEnv (mkPic "rEmf" "" "<a:prstGeom prst='rect'/>"))
      , isNothing (parsePicture picEnv (mkPic "rWmf" "" "<a:prstGeom prst='rect'/>"))
      , isNothing (parsePicture picEnv (mkPic "rExt" "" "<a:prstGeom prst='rect'/>"))
      , isNothing (parsePicture picEnv (mkPic "rMissing" "" "<a:prstGeom prst='rect'/>"))
      ])

  check "pic: parseDrawing handles clipped/outlined pic and placeholders for EMF/external"
    (let elEll = mkPic "rImg" "" "<a:prstGeom prst='ellipse'/><a:ln w='12700'><a:solidFill><a:srgbClr val='112233'/></a:solidFill></a:ln>"
         elEmf = mkPic "rEmf" "" "<a:prstGeom prst='rect'/>"
         elExt = mkPic "rExt" "" "<a:prstGeom prst='rect'/>"
         (mEll, _) = parseDrawing picEnv (ptsT 80) (ptsT 60) elEll
         (mEmf, emfNotes) = parseDrawing picEnv (ptsT 80) (ptsT 60) elEmf
         (mExt, extNotes) = parseDrawing picEnv (ptsT 80) (ptsT 60) elExt
         imgEnv = nullDrawEnv { deImage = \_ -> Just (solidTestImage 10 20 30 255) }
         okEll = case mEll of
           Just dr ->
             let res = renderDrawing imgEnv dr (ptsT 80) (ptsT 60)
             in hasClipCmd (orCmds res) && allFiniteCmds (orCmds res)
           Nothing -> False
         okEmf = case mEmf of
           Just (Drawing _ _ [Shape _ (SkObject (ObjPlaceholder _))]) -> not (null emfNotes)
           _ -> False
         okExt = case mExt of
           Just (Drawing _ _ [Shape _ (SkObject (ObjPlaceholder _))]) -> not (null extNotes)
           _ -> False
     in okEll && okEmf && okExt)

  check "pic: renderDrawing prefers deSvg over deImage and applies imCrop and imAlpha"
    (let ref = ImageRef "word/media/p.png" (Just "word/media/v.svg") ImgRaster (Crop 25000 0 25000 0) 50000
         dr = Drawing (ptsT 100) (ptsT 50) [Shape (Xfrm 0 0 (ptsT 100) (ptsT 50) 0 False False) (SkPicture ref (ShapeStyle FillNone Nothing))]
         svgScene = Scene (Rect 0 0 20 10) [CFill identityA NonZero (PSolid red) (rectPath 0 0 20 10)] []
         red = Color 1 0 0 1
         -- When deSvg is present, it is used instead of deImage
         envSvg = nullDrawEnv { deSvg = \_ -> Just svgScene, deImage = \_ -> Just (solidTestImage 0 0 255 255) }
         resSvg = renderDrawing envSvg dr (ptsT 100) (ptsT 50)
         hasFill = any (\case (_, CFill _ _ _ _) -> True; _ -> False) (flattenCmds identityA (orCmds resSvg))
         -- When deSvg is Nothing, deImage is drawn with crop clip + group opacity
         envImg = nullDrawEnv { deImage = \_ -> Just (solidTestImage 0 0 255 255) }
         resImg = renderDrawing envImg dr (ptsT 100) (ptsT 50)
         hasImg = any (\case (_, CImage _ _ _) -> True; _ -> False) (flattenCmds identityA (orCmds resImg))
     in hasFill && hasClipCmd (orCmds resSvg) && hasImg && hasClipCmd (orCmds resImg))

  ----------------------------------------------------------------------------
  -- 5. Locked canvas & SmartArt
  ----------------------------------------------------------------------------
  check "dml: lc:lockedCanvas parses and renders children"
    (let el = wrapRoot "lc:lockedCanvas" $ T.concat
                [ "<a:sp><a:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='635000' cy='635000'/></a:xfrm>"
                , "<a:prstGeom prst='star5'/><a:solidFill><a:srgbClr val='FFCC00'/></a:solidFill></a:spPr></a:sp>" ]
         (mDr, _) = parseDrawing nullDrawParseEnv (ptsT 100) (ptsT 100) el
     in case mDr of
          Just dr -> not (null (orCmds (renderDrawing nullDrawEnv dr (ptsT 100) (ptsT 100))))
          Nothing -> False)

  check "dml: SmartArt two-hop via dataModelExt uses cached drawing's own rels"
    (let dataXml = parseEl $ T.concat
           [ "<dgm:dataModel", nsHeader, "><dgm:extLst>"
           , "  <a:ext uri='{...}'><dsp:dataModelExt relId='rDiagDraw'/></a:ext>"
           , "</dgm:extLst></dgm:dataModel>" ]
         dspXml = parseEl $ T.concat
           [ "<dsp:drawing", nsHeader, "><dsp:spTree><dsp:grpSpPr/>"
           , "  <dsp:sp><dsp:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='1270000' cy='635000'/></a:xfrm>"
           , "    <a:prstGeom prst='roundRect'/><a:blipFill><a:blip r:embed='rPicInDsp'/></a:blipFill></dsp:spPr>"
           , "    <dsp:txBody><a:bodyPr/><a:p><a:r><a:t>Node 1</a:t></a:r></a:p></dsp:txBody>"
           , "  </dsp:sp>"
           , "</dsp:spTree></dsp:drawing>" ]
         dspRels "rPicInDsp" = RelPart "word/media/smartart_img.png" "image"
         dspRels _ = RelMissing
         bodyRels "rDm" = RelPart "word/diagrams/data1.xml" "diagramData"
         bodyRels "rDiagDraw" = RelPart "word/diagrams/drawing1.xml" "diagramDrawing"
         bodyRels _ = RelMissing
         pEnv = nullDrawParseEnv
           { dpRels = bodyRels
           , dpPart = \case
               "word/diagrams/data1.xml" -> Just (dataXml, const RelMissing)
               "word/diagrams/drawing1.xml" -> Just (dspXml, dspRels)
               _ -> Nothing
           }
         relIds = parseEl $ T.concat ["<dgm:relIds", nsHeader, " r:dm='rDm' r:lo='rLo' r:qs='rQs' r:cs='rCs'/>"]
         (mDr, _) = parseDrawing pEnv (ptsT 200) (ptsT 100) relIds
     in case mDr of
          Just dr ->
            let imgs = objectImages (ObjDrawing dr)
            in any (\ref -> imPart ref == "word/media/smartart_img.png") imgs
               && case drShapes dr of
                    [Shape _ (SkGeom _ _ (Just tb))] -> not (Seq.null (tbBlocks tb))
                    _ -> False
          Nothing -> False)

  check "dml: SmartArt fallback via dpRelsOfKind and placeholder when missing"
    (let dspXml = parseEl $ T.concat
           [ "<dsp:drawing", nsHeader, "><dsp:spTree><dsp:grpSpPr/>"
           , "<dsp:sp><dsp:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='635000' cy='635000'/></a:xfrm>"
           , "<a:prstGeom prst='rect'/><a:solidFill><a:srgbClr val='123456'/></a:solidFill></dsp:spPr></dsp:sp>"
           , "</dsp:spTree></dsp:drawing>" ]
         pEnvFallback = nullDrawParseEnv
           { dpRelsOfKind = \k -> if k == "diagramDrawing" then [RelPart "word/diagrams/drawing1.xml" k] else []
           , dpPart = \p -> if p == "word/diagrams/drawing1.xml" then Just (dspXml, const RelMissing) else Nothing
           }
         relIds = parseEl $ T.concat ["<dgm:relIds", nsHeader, " r:dm='rMissing'/>"]
         (mFb, _) = parseDrawing pEnvFallback (ptsT 100) (ptsT 50) relIds
         (mMiss, missNotes) = parseDrawing nullDrawParseEnv (ptsT 100) (ptsT 50) relIds
         okFb = case mFb of
           Just (Drawing _ _ [Shape _ (SkGeom (GeomPreset "rect" []) _ _)]) -> True
           _ -> False
         okMiss = case mMiss of
           Just (Drawing _ _ [Shape _ (SkObject (ObjPlaceholder "SmartArt"))]) -> not (null missNotes)
           _ -> False
     in okFb && okMiss)

  ----------------------------------------------------------------------------
  -- 6. Text boxes (insets, wrap, anchor, background, clipping, vertical note, spAutoFit ignored)
  ----------------------------------------------------------------------------
  check "dml: text box passes BoxSpec, clips layout, notes vertical text, ignores spAutoFit"
    (let pEnv = nullDrawParseEnv
           { dpTextBox = \_ _ -> Seq.singleton (BPar (Par defaultParProps (-1) Nothing defaultRunProps Seq.empty Seq.empty)) }
         el = wrapRoot "wps:wsp" $ T.concat
                [ "<wps:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='1270000' cy='635000'/></a:xfrm>"
                , "  <a:prstGeom prst='rect'/>"
                , "  <a:solidFill><a:srgbClr val='102030'/></a:solidFill>"
                , "</wps:spPr>"
                , "<wps:txbx><w:txbxContent><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:txbxContent></wps:txbx>"
                , "<wps:bodyPr lIns='127000' rIns='127000' tIns='63500' bIns='63500' wrap='none' anchor='ctr' vert='vert'>"
                , "  <a:spAutoFit/>"
                , "</wps:bodyPr>"
                ]
         (mDr, pNotes) = parseDrawing pEnv (ptsT 100) (ptsT 50) el
         -- Record BoxSpec received by deLayout inside renderDrawing
         dEnv = nullDrawEnv
           { deLayout = \spec _ ->
               let okSpec = bsWidth spec == ptsT 40 -- vert='vert' swaps w/h: box height 50pt - (5+5)pt = 40pt? Wait: insets are 10pt L/R, 5pt T/B => 50 - 10 = 40pt!
                            && not (bsWrap spec)
                            && isJust (bsBackground spec)
               in BoxLayout (ptsT 20)
                    [CFill identityA NonZero (PSolid (if okSpec then black else Color 1 0 0 1)) (rectPath 0 0 10 10)]
                    (if okSpec then ["spec-ok"] else ["spec-bad:" ++ show spec])
           }
     in case mDr of
          Just dr ->
            let res = renderDrawing dEnv dr (ptsT 100) (ptsT 50)
            in any ("vertical" `isInfixOf`) pNotes
               && "spec-ok" `elem` orNotes res
               && hasClipCmd (orCmds res)
               && (orW res, orH res) == (ptsT 100, ptsT 50)
          Nothing -> False)

  ----------------------------------------------------------------------------
  -- 7. VML parsing & rendering tests
  ----------------------------------------------------------------------------
  check "vml: v:shape resolves o:spt across separate w:pict and parses path commands"
    (let -- Note: NO v:shapetype element in this w:pict (cross-pict reference!)
         el = wrapRoot "w:pict" $ T.concat
                [ "<v:shape type='#_x0000_t202' o:spt='202' style='width:100pt;height:50pt' fillcolor='#DDEEFF' strokecolor='#112233' strokeweight='1.5pt'>"
                , "  <v:textbox><w:txbxContent><w:p><w:r><w:t>Box</w:t></w:r></w:p></w:txbxContent></v:textbox>"
                , "</v:shape>" ]
         pEnv = nullDrawParseEnv
           { dpTextBox = \_ _ -> Seq.singleton (BPar (Par defaultParProps (-1) Nothing defaultRunProps Seq.empty Seq.empty)) }
         (mVml, _) = parseVml pEnv el
         -- Also test explicit VML path syntax
         elPath = wrapRoot "w:pict"
                    "<v:shape coordsize='100,100' style='width:80pt;height:80pt' path='m 0,0 l 100,0 c 100,50 50,100 0,100 x e' fillcolor='red'/>"
         (mPath, _) = parseVml nullDrawParseEnv elPath
         okSpt = case mVml of
           Just (VmlInline w h (ObjDrawing dr)) ->
             w == ptsT 100 && h == ptsT 50
             && case drShapes dr of
                  [Shape _ (SkGeom (GeomPreset "rect" []) _ (Just tb))] -> not (Seq.null (tbBlocks tb))
                  _ -> False
           _ -> False
         okPath = case mPath of
           Just (VmlInline w h (ObjDrawing dr)) ->
             w == ptsT 80 && h == ptsT 80
             && not (null (orCmds (renderDrawing nullDrawEnv dr w h)))
           _ -> False
     in okSpt && okPath)

  check "vml: v:rect, v:roundrect, v:oval, v:line, v:group, v:imagedata (OLE preview)"
    (let vEnv = nullDrawParseEnv { dpRels = \r -> if r == "rOle" then RelPart "word/media/ole.png" "image" else RelMissing }
         elRect = wrapRoot "w:pict" "<v:rect style='width:60pt;height:40pt' fillcolor='blue'/>"
         elRRect = wrapRoot "w:pict" "<v:roundrect style='width:60pt;height:40pt' arcsize='0.2' fillcolor='green'/>"
         elOval = wrapRoot "w:pict" "<v:oval style='width:60pt;height:40pt' fillcolor='yellow'/>"
         elLine = wrapRoot "w:pict" "<v:line from='0,0' to='80pt,20pt' strokecolor='black' strokeweight='2pt'><v:stroke dashstyle='dash' endarrow='classic'/></v:line>"
         elGrp = wrapRoot "w:pict" $ T.concat
                   [ "<v:group style='width:100pt;height:50pt' coordorigin='0,0' coordsize='1000,500'>"
                   , "  <v:rect style='left:0;top:0;width:500;height:500' fillcolor='red'/>"
                   , "  <v:oval style='left:500;top:0;width:500;height:500' fillcolor='blue'/>"
                   , "</v:group>" ]
         elOle = wrapRoot "w:object" $ T.concat
                   [ "<v:shape style='width:90pt;height:30pt'><v:imagedata r:id='rOle'/></v:shape>" ]
         isDraw (Just (VmlInline _ _ (ObjDrawing dr)), _) = not (null (orCmds (renderDrawing nullDrawEnv dr (drW dr) (drH dr))))
         isDraw _ = False
         okOle = case parseVml vEnv elOle of
           (Just (VmlInline w h (ObjImage ref)), _) ->
             w == ptsT 90 && h == ptsT 30 && imPart ref == "word/media/ole.png"
           _ -> False
     in isDraw (parseVml vEnv elRect)
        && isDraw (parseVml vEnv elRRect)
        && isDraw (parseVml vEnv elOval)
        && isDraw (parseVml vEnv elLine)
        && isDraw (parseVml vEnv elGrp)
        && okOle)

  check "vml: rotated v:textpath watermark floats with CSS style and renders glyph outlines"
    (let el = wrapRoot "w:pict" $ T.concat
                [ "<v:shape style='position:absolute;width:400pt;height:100pt;rotation:315;z-index:-251658240;"
                , "mso-position-horizontal:center;mso-position-horizontal-relative:margin;"
                , "mso-position-vertical:center;mso-position-vertical-relative:margin' fillcolor='silver' stroked='f'>"
                , "  <v:fill opacity='.5'/>"
                , "  <v:textpath style='font-family:\"Arial\";font-size:1pt' string='CONFIDENTIAL'/>"
                , "</v:shape>" ]
         (mVml, _) = parseVml nullDrawParseEnv el
         dEnv = nullDrawEnv { deKit = stubTextKit }
     in case mVml of
          Just (VmlFloat fo) ->
            foBehind fo
            && foWrap fo == WrapNone
            && case foObject fo of
                 ObjDrawing dr@(Drawing _ _ [Shape xf (SkWordArt "CONFIDENTIAL" _ _)]) ->
                   xfRot xf == 315 * 60000
                   && let res = renderDrawing dEnv dr (foW fo) (foH fo)
                      in not (null (orCmds res)) && allFiniteCmds (orCmds res)
                 _ -> False
          _ -> False)

  check "vml: multiple shapes in w:pict returns first showable with note"
    (let el = wrapRoot "w:pict"
                "<v:rect style='width:50pt;height:50pt' fillcolor='red'/><v:oval style='width:50pt;height:50pt' fillcolor='blue'/>"
         (mVml, ns) = parseVml nullDrawParseEnv el
     in isJust mVml && any ("multiple" `isInfixOf`) ns)

  ----------------------------------------------------------------------------
  -- 8. Hostile cases (all total, bounded, finite, never throwing)
  ----------------------------------------------------------------------------
  check "hostile: chExt of zero in group produces finite empty result without throwing"
    (let el = wrapRoot "wpg:wgp" $ T.concat
                [ "<wpg:grpSpPr><a:xfrm>"
                , "  <a:off x='0' y='0'/><a:ext cx='1270000' cy='1270000'/>"
                , "  <a:chOff x='0' y='0'/><a:chExt cx='0' cy='0'/>"
                , "</a:xfrm></wpg:grpSpPr>"
                , "<wps:wsp><wps:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='100' cy='100'/></a:xfrm>"
                , "<a:prstGeom prst='rect'/><a:solidFill><a:srgbClr val='FF0000'/></a:solidFill></wps:spPr></wps:wsp>" ]
         (mDr, _) = parseDrawing nullDrawParseEnv (ptsT 100) (ptsT 100) el
     in case mDr of
          Just dr ->
            let res = renderDrawing nullDrawEnv dr (ptsT 100) (ptsT 100)
            in allFiniteCmds (orCmds res) && null (orCmds res)
          Nothing -> False)

  check "hostile: deep group nesting bounded by maxShapeNestDepth in parser and renderer"
    (let leafXml = "<wps:wsp><wps:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='127000' cy='127000'/></a:xfrm><a:prstGeom prst='rect'/><a:solidFill><a:srgbClr val='000000'/></a:solidFill></wps:spPr></wps:wsp>"
         wrapGrp inner = T.concat
           [ "<wpg:wgp><wpg:grpSpPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='127000' cy='127000'/><a:chOff x='0' y='0'/><a:chExt cx='127000' cy='127000'/></a:xfrm></wpg:grpSpPr>"
           , inner, "</wpg:wgp>" ]
         deepXml = iterate wrapGrp leafXml !! 40
         el = parseEl (T.replace "<wpg:wgp>" (T.concat ["<wpg:wgp", nsHeader, ">"]) deepXml)
         (mDr, pNotes) = parseDrawing nullDrawParseEnv (ptsT 50) (ptsT 50) el
         -- Also test renderer directly with a 50-deep hand-built Drawing
         xf = Xfrm 0 0 (ptsT 50) (ptsT 50) 0 False False
         leafSh = Shape xf (SkGeom (GeomPreset "rect" []) (ShapeStyle (FillSolid black) Nothing) Nothing)
         deepSh = iterate (\s -> Shape xf (SkGroup xf [s])) leafSh !! 50
         rRes = renderDrawing nullDrawEnv (Drawing (ptsT 50) (ptsT 50) [deepSh]) (ptsT 50) (ptsT 50)
     in isJust mDr && not (null pNotes)
        && allFiniteCmds (orCmds rRes)
        && any ("depth" `isInfixOf`) (orNotes rRes))

  check "hostile: NaN/Inf/div0/sqrt-neg/cyclic guide formulas stay finite"
    (let gds =
           [ Guide "g1" "*/ 1 1 0"
           , Guide "g2" "+/ 1 1 0"
           , Guide "g3" "sqrt -100"
           , Guide "g4" "tan 1000000 5400000"
           , Guide "g5" "mod 1e308 1e308 1e308"
           , Guide "g6" "*/ g6 g6 g6"
           , Guide "g7" "unknownOp a b c"
           ]
         cp = CustPath 0 0 True True
                [ PcMove (GeomPt (GvRef "g1") (GvRef "g2"))
                , PcLine (GeomPt (GvRef "g3") (GvRef "g4"))
                , PcArc (GvRef "g5") (GvRef "g6") (GvRef "g1") (GvRef "g2")
                , PcClose ]
         r = evalCustom [] gds [cp] 100 100
     in all (allFinitePath . epPath) (grPaths r))

  check "hostile: huge path command count and huge shape count are bounded"
    (let hugeCmds = PcMove (GeomPt (GvLit 0) (GvLit 0)) : replicate 20000 (PcLine (GeomPt (GvLit 100) (GvLit 100)))
         r = evalCustom [] [] [CustPath 100 100 True True hugeCmds] 100 100
         nSegs = sum (map (length . epPath) (grPaths r))
         xf = Xfrm 0 0 (ptsT 10) (ptsT 10) 0 False False
         sh = Shape xf (SkGeom (GeomPreset "rect" []) (ShapeStyle (FillSolid black) Nothing) Nothing)
         drHuge = Drawing (ptsT 100) (ptsT 100) (replicate 5000 sh)
         rRes = renderDrawing nullDrawEnv drHuge (ptsT 100) (ptsT 100)
     in nSegs <= maxPathCmds + 16
        && any ("capped" `isInfixOf`) (orNotes rRes)
        && allFiniteCmds (orCmds rRes))

  check "hostile: negative and zero extents clamp cleanly to non-negative box"
    (let dr = Drawing (-100) (-200)
                [Shape (Xfrm 0 0 (-50) (-50) 0 False False) (SkGeom (GeomPreset "rect" []) (ShapeStyle (FillSolid black) Nothing) Nothing)]
         r = renderDrawing nullDrawEnv dr (-30) (-40)
     in (orW r, orH r, orBase r) == (0, 0, 0) && null (orCmds r))

  -- Verify forceDocModel / Eq / Show on a rich Drawing
  let richDr = Drawing (ptsT 100) (ptsT 80)
        [ Shape (Xfrm 0 0 (ptsT 100) (ptsT 80) 0 False False)
            (SkGeom (GeomPreset "star5" []) (ShapeStyle (FillSolid black) (Just (LineStyle (FillSolid black) (ptsT 1) DashSolid CapButt JoinMiter Nothing Nothing))) Nothing) ]
  _ <- evaluate (forceDocModel (emptyDocModel { dmBlocks = Seq.singleton (BPar (Par defaultParProps 0 Nothing defaultRunProps (Seq.singleton (IObject (InlineObj defaultRunProps (ptsT 100) (ptsT 80) (ObjDrawing richDr)))) Seq.empty)) }))
  check "model: forceDocModel, Eq and Show work on rich Drawing"
    (richDr == richDr && not (null (show richDr)))

  ----------------------------------------------------------------------------
  -- 9. Rasterisation smoke test across EVERY preset
  ----------------------------------------------------------------------------
  let rasterOk nm =
        let wPt = 48.0; hPt = 36.0
            fill = FillSolid (Color 0.2 0.45 0.8 1.0)
            ln = Just (LineStyle (FillSolid (Color 0.1 0.1 0.15 1.0)) (ptToTwip64 1.5) DashSolid CapRound JoinRound Nothing Nothing)
            sh = Shape (Xfrm 0 0 (ptToTwip64 wPt) (ptToTwip64 hPt) 0 False False)
                   (SkGeom (GeomPreset nm []) (ShapeStyle fill ln) Nothing)
            dr = Drawing (ptToTwip64 wPt) (ptToTwip64 hPt) [sh]
            res = renderDrawing nullDrawEnv dr (ptToTwip64 wPt) (ptToTwip64 hPt)
            sc = Scene (Rect 0 0 wPt hPt) (orCmds res) []
            opts = (defaultRenderOpts 48 36 identityA) { roBackground = Color 1 1 1 1 }
            (img, _) = renderScene opts sc
        in countNonWhitePixels img > 0
      failedPresets = filter (not . rasterOk) presetNames

  check ("raster: every preset (" ++ show (length presetNames) ++ " presets) lands ink inside its extent"
         ++ if null failedPresets then "" else " FAILED=" ++ show (take 5 failedPresets))
    (null failedPresets)

  ----------------------------------------------------------------------------
  -- 10. Preset fidelity regression tests (ECMA-376 audit)
  ----------------------------------------------------------------------------
  let nearPt (Pt x1 y1) (Pt x2 y2) tol = abs (x1 - x2) <= tol && abs (y1 - y2) <= tol
      hasPtNear target tol pts = any (\q -> nearPt q target tol) pts

  check "audit: pieWedge has corner at bottom-right (w,h) and arc from (0,h) to (w,0)"
    (let r = evalPreset "pieWedge" [] 100 100
         pts = concatMap (pathSamplePoints . epPath) (grPaths r)
     in case grPaths r of
          [ep] ->
            case epPath ep of
              (MoveTo p0 : _) ->
                nearPt p0 (Pt 0 100) 1e-3
                && hasPtNear (Pt 100 0) 0.5 pts
                && hasPtNear (Pt 100 100) 1e-3 pts
                && not (hasPtNear (Pt 0 0) 5.0 pts)
              _ -> False
          _ -> False)

  check "audit: brackets and braces emit separate fill (no-stroke) and stroke (no-fill) paths"
    (let names = ["leftBracket", "rightBracket", "bracketPair", "leftBrace", "rightBrace", "bracePair"]
         okNm nm =
           case grPaths (evalPreset nm [] 100 100) of
             [pFill, pStroke] ->
               epFillMode pFill == FmNorm && not (epStroked pFill)
               && epFillMode pStroke == FmNone && epStroked pStroke
             _ -> False
     in all okNm names)

  check "audit: curvedConnector2..5 use cubic Beziers matching ECMA-376 control points"
    (let r2 = evalPreset "curvedConnector2" [] 100 100
         r3 = evalPreset "curvedConnector3" [] 100 100
         r4 = evalPreset "curvedConnector4" [] 100 100
         r5 = evalPreset "curvedConnector5" [] 100 100
         isCubicPath p = any (\case CubicTo {} -> True; _ -> False) p
                         && not (any (\case QuadTo {} -> True; _ -> False) p)
         ok2 = case map epPath (grPaths r2) of
                 [[MoveTo p0, CubicTo c1 c2 p3]] ->
                   nearPt p0 (Pt 0 0) 1e-3 && nearPt c1 (Pt 50 0) 1e-3
                   && nearPt c2 (Pt 100 50) 1e-3 && nearPt p3 (Pt 100 100) 1e-3
                 _ -> False
     in ok2 && all (all (isCubicPath . epPath) . grPaths) [r3, r4, r5])

  check "audit: star5/star6/star7/star10 and heptagon/decagon/dodecagon touch full extent box"
    (let touchesAll nm =
           case grPaths (evalPreset nm [] 100 100) of
             [ep] -> case pathBBox (epPath ep) of
                       Just (Rect x0 y0 x1 y1) ->
                         abs x0 <= 0.1 && abs y0 <= 0.1
                         && abs (x1 - 100) <= 0.1 && abs (y1 - 100) <= 0.1
                       Nothing -> False
             _ -> False
     in all touchesAll ["star5", "star6", "star7", "star10", "heptagon", "decagon", "dodecagon"])

  check "audit: mathPlus/mathMinus/mathEqual use ECMA-376 73490/100000 span"
    (let spanOk nm =
           case grPaths (evalPreset nm [] 100 100) of
             [ep] -> case pathBBox (epPath ep) of
                       Just (Rect x0 _ x1 _) ->
                         abs (x0 - 13.255) < 0.05 && abs (x1 - 86.745) < 0.05
                       Nothing -> False
             _ -> False
     in all spanOk ["mathPlus", "mathMinus", "mathEqual"])

  check "audit: noSmoking uses single path with outer ellipse and two D-shaped holes"
    (let r = evalPreset "noSmoking" [] 100 100
     in case grPaths r of
          [ep] -> length (filter (\case ClosePath -> True; _ -> False) (epPath ep)) == 3
          _ -> False)

  check "audit: sun uses ECMA-376 pin 46875 and 8 rays + center circle in one path"
    (let rDef = evalPreset "sun" [] 100 100
         rMax = evalPreset "sun" [("adj", 46875)] 100 100
     in case (grPaths rDef, grPaths rMax) of
          ([epDef], [epMax]) ->
            length (filter (\case ClosePath -> True; _ -> False) (epPath epDef)) == 9
            && hasPtNear (Pt 25 50) 1e-2 (pathPoints (epPath epDef))
            && hasPtNear (Pt 46.875 50) 1e-2 (pathPoints (epPath epMax))
          _ -> False)

  check "audit: curvedRightArrow/Left/Up/Down emit 3 paths (norm, darkenLess, stroke) with arcs"
    (let okCurved nm =
           case grPaths (evalPreset nm [] 100 100) of
             [p1, p2, p3] ->
               epFillMode p1 == FmNorm && not (epStroked p1)
               && epFillMode p2 == FmDarkenLess && not (epStroked p2)
               && epFillMode p3 == FmNone && epStroked p3
               && any (\case CubicTo {} -> True; _ -> False) (epPath p1)
             _ -> False
         rRight = evalPreset "curvedRightArrow" [] 100 100
         ptsRight = concatMap (pathPoints . epPath) (grPaths rRight)
     in all okCurved ["curvedRightArrow", "curvedLeftArrow", "curvedUpArrow", "curvedDownArrow"]
        && hasPtNear (Pt 100 75) 1e-2 ptsRight)

  check "audit: bentArrow, bentUpArrow, and uturnArrow match ECMA-376 head and tip coordinates"
    (let rBent = evalPreset "bentArrow" [] 100 100
         rBUp  = evalPreset "bentUpArrow" [] 100 100
         rUt   = evalPreset "uturnArrow" [] 100 100
         ptsBent = concatMap (pathPoints . epPath) (grPaths rBent)
         ptsBUp  = concatMap (pathPoints . epPath) (grPaths rBUp)
         ptsUt   = concatMap (pathPoints . epPath) (grPaths rUt)
     in hasPtNear (Pt 100 25) 1e-2 ptsBent      -- bentArrow tip at (r, hh=25)
        && hasPtNear (Pt 75 0) 1e-2 ptsBUp      -- bentUpArrow tip at (r-hh=75, 0)
        && hasPtNear (Pt 50 25) 1e-2 ptsBUp     -- bentUpArrow left head wing at (r-2*hh=50, hw=25)
        && hasPtNear (Pt 75 75) 1e-2 ptsUt)     -- uturnArrow tip at (r-hh=75, h*adj5=75)

  check "audit: quadArrow, halfFrame, and notchedRightArrow honor adjusted handle formulas"
    (let rQuad = evalPreset "quadArrow" [("adj1", 15000), ("adj2", 30000), ("adj3", 30000)] 100 100
         ptsQuad = concatMap (pathPoints . epPath) (grPaths rQuad)
         rHalf = evalPreset "halfFrame" [("adj1", 20000), ("adj2", 45000)] 100 100
         ptsHalf = concatMap (pathPoints . epPath) (grPaths rHalf)
         rNotch = evalPreset "notchedRightArrow" [("adj1", 30000), ("adj2", 35000)] 100 100
         ptsNotch = concatMap (pathPoints . epPath) (grPaths rNotch)
     in hasPtNear (Pt 20 20) 1e-2 ptsQuad       -- maxA3 = (100000 - 2*30000)/2 = 20000
        && hasPtNear (Pt 80 20) 1e-2 ptsHalf    -- x2 = r - y1*w/h = 80 at y1 = 20
        && hasPtNear (Pt 45 55) 1e-2 ptsHalf    -- y2 = b - x1*h/w = 55 at x1 = 45
        && hasPtNear (Pt 10.5 50) 1e-2 ptsNotch) -- notch = dy1 * dx1 / hd2 = 15*35/50 = 10.5

  check "audit: moon uses ECMA-376 eccentric inner arc passing through (w,0), (x1,vc), (w,h)"
    (let r = evalPreset "moon" [] 100 100
         pts = concatMap (pathSamplePoints . epPath) (grPaths r)
     in case grPaths r of
          [_] ->
            hasPtNear (Pt 100 0) 0.2 pts
            && hasPtNear (Pt 100 100) 0.2 pts
            && hasPtNear (Pt 0 50) 0.2 pts
            && hasPtNear (Pt 50 50) 0.5 pts
            -- Exact quarter points of eccentric inner ellipse (cx=175, cy=50, rx=125, ry=62.5)
            && hasPtNear (Pt 63.20 22.05) 0.5 pts
            && hasPtNear (Pt 63.20 77.95) 0.5 pts
          _ -> False)

  check "audit: cloud and cloudCallout use 43200-space arc lobes and crease path"
    (let rc  = evalPreset "cloud" [] 100 100
         rcc = evalPreset "cloudCallout" [] 100 100
     in length (grPaths rc) == 2
        && length (grPaths rcc) == 5
        && epFillMode (grPaths rc !! 1) == FmNone
        && epStroked (grPaths rc !! 1))

  check "audit: heart, lightningBolt, flowChartDocument, and flowChartMultidocument match ECMA-376 coords"
    (let rH  = evalPreset "heart" [] 100 100
         rL  = evalPreset "lightningBolt" [] 100 100
         rD  = evalPreset "flowChartDocument" [] 100 100
         rMD = evalPreset "flowChartMultidocument" [] 100 100
         ptsH  = concatMap (pathPoints . epPath) (grPaths rH)
         ptsL  = concatMap (pathPoints . epPath) (grPaths rL)
         ptsD  = concatMap (pathPoints . epPath) (grPaths rD)
     in hasPtNear (Pt 50 25) 1e-2 ptsH           -- heart top cusp at (hc, hd4)
        && hasPtNear (Pt 50 100) 1e-2 ptsH       -- heart bottom tip at (hc, b)
        && hasPtNear (Pt (8472 / 216.0) 0) 1e-2 ptsL
        && hasPtNear (Pt 100 (17322 / 216.0)) 1e-2 ptsD
        && length (grPaths rMD) == 2)

  check "audit: wave and doubleWave use cubic amplitude 10/3*dy and adj2 shear"
    (let rW  = evalPreset "wave" [("adj1", 18000), ("adj2", 10000)] 100 100
         rDW = evalPreset "doubleWave" [("adj1", 10000), ("adj2", 10000)] 100 100
         ptsW  = concatMap (pathPoints . epPath) (grPaths rW)
         ptsDW = concatMap (pathPoints . epPath) (grPaths rDW)
     in hasPtNear (Pt 80 18) 1e-2 ptsW           -- xtR = r - 2*adj2*w = 80, y1 = 18
        && hasPtNear (Pt 20 82) 1e-2 ptsW        -- xbL = 2*adj2*w = 20, y2 = 82
        && hasPtNear (Pt 80 10) 1e-2 ptsDW
        && hasPtNear (Pt 20 90) 1e-2 ptsDW)

  check "audit: ribbon and ribbon2 emit 3 paths (norm, darkenLess folds, stroke)"
    (let okRib nm =
           case grPaths (evalPreset nm [] 100 100) of
             [p1, p2, p3] ->
               epFillMode p1 == FmNorm && not (epStroked p1)
               && epFillMode p2 == FmDarkenLess && not (epStroked p2)
               && epFillMode p3 == FmNone && epStroked p3
             _ -> False
     in okRib "ribbon" && okRib "ribbon2")

  check "audit: wedgeRectCallout, wedgeRoundRectCallout, and teardrop match adjusted ECMA-376 geometry"
    (let rWR  = evalPreset "wedgeRectCallout" [("adj1", 20000), ("adj2", 70000)] 100 100
         rWRR = evalPreset "wedgeRoundRectCallout" [("adj1", 20000), ("adj2", 70000), ("adj3", 30000)] 100 100
         rTD  = evalPreset "teardrop" [("adj", 40000)] 100 100
         ptsWR  = concatMap (pathPoints . epPath) (grPaths rWR)
         ptsWRR = concatMap (pathPoints . epPath) (grPaths rWRR)
     in -- With dxPos > 0 (20 > 0), bottom wedge attaches at x1 = 7/12*w and x2 = 10/12*w
        hasPtNear (Pt (700 / 12.0) 100) 1e-2 ptsWR
        && hasPtNear (Pt (1000 / 12.0) 100) 1e-2 ptsWR
        && hasPtNear (Pt 70 120) 1e-2 ptsWR
        && hasPtNear (Pt 70 120) 1e-2 ptsWRR
        && any (\case QuadTo {} -> True; _ -> False) (concatMap epPath (grPaths rTD)))

  check "audit: arcTo near 2*pi avoids full-turn wraparound"
    (let cp = CustPath 100 100 False True
                [ PcMove (GeomPt (GvLit 100) (GvLit 50))
                , PcArc (GvLit 50) (GvLit 50) (GvLit 21599999) (GvLit 5400000) ]
         r = evalCustom [] [] [cp] 100 100
         pts = concatMap (pathSamplePoints . epPath) (grPaths r)
     in case grPaths r of
          [ep] ->
            allFinitePath (epPath ep)
            && hasPtNear (Pt 100 50) 0.2 pts
            && hasPtNear (Pt 50 100) 0.2 pts
            -- Must stay in lower-right quadrant (x >= 49, y >= 49), not sweep backwards
            && all (\(Pt x y) -> x >= 49 && y >= 49) pts
          _ -> False)

  ----------------------------------------------------------------------------
  -- 10. Fable Review #3 fixes (S5, S4, S3, NITs a-d)
  ----------------------------------------------------------------------------

  check "r3 S5: missing, zero, negative, or garbage VML coordsize defaults to 1000,1000"
    (let mkShape csAttr =
           let el = wrapRoot "w:pict" $ T.concat
                      [ "<v:shape ", csAttr, " style='width:80pt;height:40pt'"
                      , " path='m 0,0 l 1000,0 1000,1000 0,1000 x e' fillcolor='red'/>" ]
           in case parseVml nullDrawParseEnv el of
                (Just (VmlInline w h (ObjDrawing dr)), _) ->
                  case drShapes dr of
                    [Shape _ (SkGeom (GeomCustom avs gds paths) _ _)] ->
                      case grPaths (evalCustom avs gds paths (twip64ToPt w) (twip64ToPt h)) of
                        [ep] -> pathBBox (epPath ep) == Just (Rect 0 0 80 40)
                        _ -> False
                    _ -> False
                _ -> False
     in mkShape ""
        && mkShape "coordsize='0,0'"
        && mkShape "coordsize='-5,-10'"
        && mkShape "coordsize='garbage'")

  check "r3 S5: extreme VML and custom path coordinates are clamped to +/-64x shape box"
    (let el = wrapRoot "w:pict"
                "<v:shape coordsize='1,1' style='width:10pt;height:5pt' path='m 0,0 l 999999,999999 ae 0,0,100000,100000,0,23592960 e' fillcolor='blue'/>"
         okVml = case parseVml nullDrawParseEnv el of
           (Just (VmlInline w h (ObjDrawing dr)), _) ->
             case drShapes dr of
               [Shape _ (SkGeom (GeomCustom avs gds paths) _ _)] ->
                 let pts = concatMap (pathPoints . epPath) (grPaths (evalCustom avs gds paths (twip64ToPt w) (twip64ToPt h)))
                 in not (null pts)
                    && all (\(Pt x y) -> abs x <= 64 * 10 + 1e-6 && abs y <= 64 * 5 + 1e-6) pts
               _ -> False
           _ -> False
         cpBig = CustPath 1 1 True True
                   [ PcMove (GeomPt (GvLit (-500000)) (GvLit 500000))
                   , PcLine (GeomPt (GvLit 500000) (GvLit (-500000))) ]
         rBig = evalCustom [] [] [cpBig] 2 1
         ptsBig = concatMap (pathPoints . epPath) (grPaths rBig)
         okBig = not (null ptsBig)
                 && all (\(Pt x y) -> abs x <= 64 * 2 + 1e-6 && abs y <= 64 * 1 + 1e-6) ptsBig
     in okVml && okBig)

  check "r3 S4: unknown preset note is constant, deduplicated via Set, and notes capped per object"
    (let r1 = evalPreset "attackerBogus1" [] 100 50
         r2 = evalPreset "attackerBogus2" [] 100 50
         okConst = grNotes r1 == ["unknown preset shape drawn as a rectangle"]
                   && grNotes r2 == ["unknown preset shape drawn as a rectangle"]
         (_, unsupNotes) = parseDrawing nullDrawParseEnv (ptsT 50) (ptsT 50)
                             (parseEl (T.concat ["<wps:attackerTag", nsHeader, "/>"]))
         okUnsup = unsupNotes == ["unsupported drawing element"]
         -- 500 shapes with distinct bogus preset names must collapse to 1 note
         bogusShapes =
           [ Shape (Xfrm 0 0 (ptsT 20) (ptsT 20) 0 False False)
                   (SkGeom (GeomPreset (T.pack ("bogus_" ++ show i)) []) (ShapeStyle (FillSolid (Color 1 0 0 1)) Nothing) Nothing)
           | i <- [1 .. 500 :: Int] ]
         drBogus = Drawing (ptsT 100) (ptsT 100) bogusShapes
         resBogus = renderDrawing nullDrawEnv drBogus (ptsT 100) (ptsT 100)
         okCollapse = orNotes resBogus == ["unknown preset shape drawn as a rectangle"]
         -- Distinct notes from text box layouts are capped per object (<= 32)
         tb1 = TextBox (Seq.singleton (BPar (Par defaultParProps (-1) Nothing defaultRunProps Seq.empty Seq.empty)))
                       0 0 0 0 VaTop TdLrTb True
         shCap = Shape (Xfrm 0 0 (ptsT 50) (ptsT 50) 0 False False)
                       (SkGeom (GeomPreset "rect" []) (ShapeStyle FillNone Nothing) (Just tb1))
         capEnv = nullDrawEnv
           { deLayout = \_ _ -> BoxLayout (ptsT 10) [] [ "distinct note #" ++ show i | i <- [1 .. 100 :: Int] ] }
         resCap = renderDrawing capEnv (Drawing (ptsT 50) (ptsT 50) [shCap]) (ptsT 50) (ptsT 50)
         okCap = length (orNotes resCap) == 32
     in okConst && okUnsup && okCollapse && okCap)

  check "r3 S3: VML textpath and SkWordArt truncate long text at 1024 chars with note"
    (let huge = T.replicate 5000 "W"
         el = wrapRoot "w:pict" $ T.concat
                [ "<v:shape style='width:200pt;height:50pt' fillcolor='silver'>"
                , "  <v:textpath string='", huge, "'/>"
                , "</v:shape>" ]
         okParse = case parseVml nullDrawParseEnv el of
           (Just (VmlInline _ _ (ObjDrawing (Drawing _ _ [Shape _ (SkWordArt txt _ _)]))), ns) ->
             T.length txt == 1024 && any ("truncated" `isInfixOf`) ns
           _ -> False
         -- Direct IR with > 1024 chars must also be capped on render
         shDirect = Shape (Xfrm 0 0 (ptsT 200) (ptsT 50) 0 False False)
                          (SkWordArt huge defaultRunProps (ShapeStyle (FillSolid black) Nothing))
         chkKit = stubTextKit
           { tkMeasure = \rp t -> if T.length t > 1024
                                     then error "WordArt text exceeded 1024-char cap"
                                     else tkMeasure stubTextKit rp t
           , tkDraw = \rp p t -> if T.length t > 1024
                                    then error "WordArt text exceeded 1024-char cap"
                                    else tkDraw stubTextKit rp p t }
         resDirect = renderDrawing (nullDrawEnv { deKit = chkKit }) (Drawing (ptsT 200) (ptsT 50) [shDirect]) (ptsT 200) (ptsT 50)
         okRender = not (null (orCmds resDirect)) && any ("truncated" `isInfixOf`) (orNotes resDirect)
     in okParse && okRender)

  check "r3 S3: renderTextBox and drawingTextBoxes pass wrap=False through BoxSpec without bypassing layout"
    (let p = BPar (Par defaultParProps (-1) Nothing defaultRunProps (Seq.singleton (IRun defaultRunProps "hello")) Seq.empty)
         tb = TextBox (Seq.singleton p) 0 0 0 0 VaTop TdLrTb False
         sh = Shape (Xfrm 0 0 (ptsT 100) (ptsT 40) 0 False False)
                    (SkGeom (GeomPreset "rect" []) (ShapeStyle FillNone Nothing) (Just tb))
         dr = Drawing (ptsT 100) (ptsT 40) [sh]
         frames = drawingTextBoxes (\_ _ -> ptsT 12) dr (ptsT 100) (ptsT 40)
         okFrames = case frames of
           [f] -> not (bsWrap (tfSpec f)) && bsWidth (tfSpec f) == ptsT 100
           _   -> False
         layEnv = nullDrawEnv
           { deLayout = \spec _ ->
               if not (bsWrap spec) && bsWidth spec == ptsT 100
                 then BoxLayout (ptsT 12) [CFill identityA NonZero (PSolid black) (rectPath 0 0 10 10)] []
                 else BoxLayout 0 [] ["wrong BoxSpec"] }
         res = renderDrawing layEnv dr (ptsT 100) (ptsT 40)
     in okFrames && not (null (orCmds res)) && null (orNotes res))

  check "r3 NIT(a): VML ae draws line to arc start; al implies move to arc start"
    (let evalVmlPath pStr =
           case parseVmlPath (0, 0) (1000, 1000) M.empty pStr of
             [cp] -> case grPaths (evalCustom [] [] [cp] 100 100) of
                       [ep] -> epPath ep
                       _    -> []
             _ -> []
         pAe = evalVmlPath "m 0,0 ae 500,500,200,200,0,5898240 e"
         pAl = evalVmlPath "m 0,0 al 500,500,200,200,0,5898240 e"
         okAe = case pAe of
           (MoveTo (Pt 0 0) : LineTo (Pt sx sy) : CubicTo {} : _) ->
             approx 0.5 sx 70 && approx 0.5 sy 50
           _ -> False
         okAl = case pAl of
           (MoveTo (Pt 0 0) : MoveTo (Pt sx sy) : CubicTo {} : _) ->
             approx 0.5 sx 70 && approx 0.5 sy 50
           _ -> False
     in okAe && okAl)

  check "r3 NIT(b): VML qb emits quadratic Bezier chain with implied TrueType midpoints"
    (let evalVmlPath pStr =
           case parseVmlPath (0, 0) (1000, 1000) M.empty pStr of
             [cp] -> case grPaths (evalCustom [] [] [cp] 100 100) of
                       [ep] -> epPath ep
                       _    -> []
             _ -> []
         -- 2 control points + end point: implied midpoint at (50, 100)
         pChain = evalVmlPath "m 0,0 qb 0,1000 1000,1000 1000,0 e"
         okChain = case pChain of
           [MoveTo (Pt 0 0), QuadTo (Pt 0 100) (Pt 50 100), QuadTo (Pt 100 100) (Pt 100 0)] -> True
           _ -> False
         -- 1 control point + end point
         pSingle = evalVmlPath "m 0,0 qb 500,1000 1000,0 e"
         okSingle = case pSingle of
           [MoveTo (Pt 0 0), QuadTo (Pt 50 100) (Pt 100 0)] -> True
           _ -> False
         -- Unstarted subpath: starts at last point and auto-closes
         pUnstarted = evalVmlPath "qb 0,1000 1000,1000 1000,0 e"
         okUnstarted = case pUnstarted of
           [MoveTo (Pt 100 0), QuadTo (Pt 0 100) (Pt 50 100), QuadTo (Pt 100 100) (Pt 100 0), ClosePath] -> True
           _ -> False
     in okChain && okSingle && okUnstarted)

  check "r3 NIT(c): SmartArt fallback returns placeholder with note when multiple diagramDrawing rels exist"
    (let dspXml = parseEl $ T.concat
           [ "<dsp:drawing", nsHeader, "><dsp:spTree>"
           , "<dsp:sp><dsp:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='1270000' cy='635000'/></a:xfrm>"
           , "<a:prstGeom prst='rect'/></dsp:spPr></dsp:sp>"
           , "</dsp:spTree></dsp:drawing>" ]
         pEnvAmbig = nullDrawParseEnv
           { dpRelsOfKind = \k -> if k == "diagramDrawing"
                                    then [ RelPart "word/diagrams/drawing1.xml" k
                                         , RelPart "word/diagrams/drawing2.xml" k ]
                                    else []
           , dpPart = \p -> if p `elem` ["word/diagrams/drawing1.xml", "word/diagrams/drawing2.xml"]
                              then Just (dspXml, const RelMissing) else Nothing
           }
         relIds = parseEl $ T.concat ["<dgm:relIds", nsHeader, " r:dm='rMissing'/>"]
         (mRes, ns) = parseDrawing pEnvAmbig (ptsT 100) (ptsT 50) relIds
     in case mRes of
          Just (Drawing _ _ [Shape _ (SkObject (ObjPlaceholder "SmartArt"))]) ->
            any ("ambiguous" `isInfixOf`) ns
          _ -> False)

  check "r3 NIT(d): flipped shape text keeps flipH upright and rotates flipV / flipH+flipV by 180 deg"
    (let p = BPar (Par defaultParProps (-1) Nothing defaultRunProps (Seq.singleton (IRun defaultRunProps "Hi")) Seq.empty)
         tb = TextBox (Seq.singleton p) 0 0 0 0 VaTop TdLrTb True
         matFor fh fv =
           let sh = Shape (Xfrm 0 0 (ptsT 100) (ptsT 50) 0 fh fv)
                          (SkGeom (GeomPreset "rect" []) (ShapeStyle FillNone Nothing) (Just tb))
               dr = Drawing (ptsT 100) (ptsT 50) [sh]
           in case drawingTextBoxes (\_ _ -> ptsT 10) dr (ptsT 100) (ptsT 50) of
                [f] -> tfMatrix f
                _   -> error "expected single text box frame"
         hasLinear (Affine a b c d _ _) ea eb ec ed =
           approx 1e-6 a ea && approx 1e-6 b eb && approx 1e-6 c ec && approx 1e-6 d ed
         m00 = matFor False False
         m10 = matFor True  False   -- flipH only: upright (+1, 0, 0, +1)
         m01 = matFor False True    -- flipV only: 180 deg (-1, 0, 0, -1)
         m11 = matFor True  True    -- flipH + flipV: 180 deg (-1, 0, 0, -1)
     in hasLinear m00 1 0 0 1
        && hasLinear m10 1 0 0 1
        && hasLinear m01 (-1) 0 0 (-1)
        && hasLinear m11 (-1) 0 0 (-1))

  check "r3 S5: stroke widths are clamped to 1584 pt and arc bombs stay within maxPathCmds segments"
    (let elVml = wrapRoot "w:pict"
                   "<v:rect style='width:50pt;height:50pt' strokeweight='1e9pt' strokecolor='black'/>"
         okVmlW = case parseVml nullDrawParseEnv elVml of
           (Just (VmlInline _ _ (ObjDrawing (Drawing _ _ [Shape _ (SkGeom _ st _)]))), _) ->
             maybe False (\ls -> lnWidth ls <= ptToTwip64 1584) (styLine st)
           _ -> False
         elDml = wrapRoot "wps:wsp" $ T.concat
                   [ "<wps:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='635000' cy='635000'/></a:xfrm>"
                   , "<a:prstGeom prst='rect'/><a:ln w='999999999999'><a:solidFill><a:srgbClr val='000000'/></a:solidFill></a:ln></wps:spPr>" ]
         okDmlW = case parseDrawing nullDrawParseEnv (ptsT 50) (ptsT 50) elDml of
           (Just (Drawing _ _ [Shape _ (SkGeom _ st _)]), _) ->
             maybe False (\ls -> lnWidth ls <= ptToTwip64 1584) (styLine st)
           _ -> False
         arcBomb = CustPath 100 100 True True
                     (PcMove (GeomPt (GvLit 50) (GvLit 0))
                      : replicate maxPathCmds (PcArc (GvLit 50) (GvLit 50) (GvLit 0) (GvLit 21600000)))
         rBomb = evalCustom [] [] [arcBomb] 100 100
         totalSegs = sum (map (length . epPath) (grPaths rBomb))
     in okVmlW && okDmlW && totalSegs <= maxPathCmds)
