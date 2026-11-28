{-# LANGUAGE OverloadedStrings #-}
-- | Tests for DrawingML 2D charts ("Cmedit.Chart", plan 0043 workstream E):
-- geometric & data-invariant assertions, chart types, chrome/layout, number
-- formatting, synthetic corpus fixtures, and hostile inputs.
module DocxChartSpec (docxChartSpec) where

import Control.Exception (SomeException, evaluate, try)
import qualified Data.ByteString as BS
import Data.Either (isRight)
import Data.List (isInfixOf, nub)
import Data.Maybe (isJust, isNothing)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T
import System.Directory (doesFileExist)
import System.Environment (lookupEnv)
import System.FilePath ((</>))

import Cmedit.Chart
import Cmedit.DocModel
import Cmedit.DocObject
import Cmedit.Geom (Affine(..), Path, Pt(..), Rect(..), Seg(..), rectH, rectW)
import Cmedit.Scene (ClipShape(..), Cmd(..), Color(..), Paint(..), Stop(..))
import Cmedit.TextShape (docFaceNeeds)
import Cmedit.XmlNs (Element, noRels, parseTree, parseTreeText)
import qualified Cmedit.Zip as Z

docxChartSpec :: (String -> Bool -> IO ()) -> IO ()
docxChartSpec check = do
  parseAndTypesTests check
  geometryInvariantTests check
  numberFormatTests check
  hostileInputTests check
  review3FixTests check
  fixtureCorpusTests check

------------------------------------------------------------------------------
-- Helpers

chartDoc :: ChartIR -> Twip64 -> Twip64 -> DocModel
chartDoc ir w h = emptyDocModel
  { dmBlocks = Seq.singleton $ BPar Par
      { parProps   = defaultParProps
      , parOrd     = 0
      , parList    = Nothing
      , parMark    = defaultRunProps
      , parInlines = Seq.singleton (IObject (InlineObj defaultRunProps w h (ObjChart ir)))
      , parFloats  = Seq.empty
      }
  }

defaultEnv :: ChartParseEnv
defaultEnv = ChartParseEnv defaultTheme defaultRunProps noRels

wrapChart :: Text -> Text
wrapChart inner = T.concat
  [ "<c:chartSpace xmlns:c='http://schemas.openxmlformats.org/drawingml/2006/chart'"
  , " xmlns:a='http://schemas.openxmlformats.org/drawingml/2006/main'"
  , " xmlns:r='http://schemas.openxmlformats.org/officeDocument/2006/relationships'>"
  , inner
  , "</c:chartSpace>" ]

parseXmlChart :: Text -> (Maybe ChartIR, [String])
parseXmlChart xml = case parseTreeText xml of
  Just (el, _) -> parseChart defaultEnv el
  Nothing      -> (Nothing, ["failed to parse test XML"])

mustParse :: Text -> ChartIR
mustParse xml = case fst (parseXmlChart xml) of
  Just ir -> ir
  Nothing -> error "DocxChartSpec: expected chart XML to parse"

isFiniteD :: Double -> Bool
isFiniteD x = not (isNaN x || isInfinite x)

allFinitePt :: Pt -> Bool
allFinitePt (Pt x y) = isFiniteD x && isFiniteD y

allFiniteAffine :: Affine -> Bool
allFiniteAffine (Affine a b c d e f) = all isFiniteD [a, b, c, d, e, f]

allFinitePath :: Path -> Bool
allFinitePath = all segOk
  where
    segOk (MoveTo p)        = allFinitePt p
    segOk (LineTo p)        = allFinitePt p
    segOk (QuadTo p q)      = allFinitePt p && allFinitePt q
    segOk (CubicTo p q r)   = allFinitePt p && allFinitePt q && allFinitePt r
    segOk ClosePath         = True

allFinitePaint :: Paint -> Bool
allFinitePaint (PSolid (Color r g b a)) = all isFiniteD [r, g, b, a]
allFinitePaint (PLinear m p q ss _) = allFiniteAffine m && allFinitePt p && allFinitePt q && all stopOk ss
allFinitePaint (PRadial m p r1 q r2 ss _) = allFiniteAffine m && allFinitePt p && allFinitePt q && isFiniteD r1 && isFiniteD r2 && all stopOk ss
allFinitePaint _ = True

stopOk :: Stop -> Bool
stopOk (Stop o (Color r g b a)) = all isFiniteD [o, r, g, b, a]

-- | Verify every coordinate and colour in a Scene command list is finite.
allFiniteCmds :: [Cmd] -> Bool
allFiniteCmds = all ok
  where
    ok (CFill m _ p path) = allFiniteAffine m && allFinitePaint p && allFinitePath path
    ok (CStroke m _ p path) = allFiniteAffine m && allFinitePaint p && allFinitePath path
    ok (CGlyphs m p _) = allFiniteAffine m && allFinitePaint p
    ok (CClip cs kids) = all (\(ClipShape m _ path) -> allFiniteAffine m && allFinitePath path) cs && allFiniteCmds kids
    ok (CTransform m kids) = allFiniteAffine m && allFiniteCmds kids
    ok (CGroup _ kids) = allFiniteCmds kids
    ok _ = True

rectInside :: Rect -> Rect -> Bool
rectInside (Rect ix0 iy0 ix1 iy1) (Rect ox0 oy0 ox1 oy1) =
  ix0 >= ox0 - 0.5 && iy0 >= oy0 - 0.5 && ix1 <= ox1 + 0.5 && iy1 <= oy1 + 0.5

approxEq :: Double -> Double -> Double -> Bool
approxEq eps a b = abs (a - b) <= eps

strictlyMonotone :: [Double] -> Bool
strictlyMonotone xs = and (zipWith (<) xs (drop 1 xs))

strCacheXml :: [Text] -> Text
strCacheXml cats = T.concat
  [ "<c:cat><c:strRef><c:strCache><c:ptCount val='", T.pack (show (length cats)), "'/>"
  , T.concat [ T.concat ["<c:pt idx='", T.pack (show i), "'><c:v>", c, "</c:v></c:pt>"]
             | (i, c) <- zip [0 :: Int ..] cats ]
  , "</c:strCache></c:strRef></c:cat>" ]

numCacheXml :: Text -> [Double] -> Text
numCacheXml tag vals = T.concat
  [ "<c:", tag, "><c:numRef><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val='"
  , T.pack (show (length vals)), "'/>"
  , T.concat [ T.concat ["<c:pt idx='", T.pack (show i), "'><c:v>", T.pack (show v), "</c:v></c:pt>"]
             | (i, v) <- zip [0 :: Int ..] vals ]
  , "</c:numCache></c:numRef></c:", tag, ">" ]

stdAxesXml :: Text
stdAxesXml = T.concat
  [ "<c:catAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling>"
  , "<c:delete val='0'/><c:axPos val='b'/><c:crossAx val='2'/><c:crosses val='autoZero'/></c:catAx>"
  , "<c:valAx><c:axId val='2'/><c:scaling><c:orientation val='minMax'/></c:scaling>"
  , "<c:delete val='0'/><c:axPos val='l'/><c:majorGridlines/><c:crossAx val='1'/><c:crosses val='autoZero'/></c:valAx>" ]

------------------------------------------------------------------------------
-- 1. Parsing & chart type coverage

parseAndTypesTests :: (String -> Bool -> IO ()) -> IO ()
parseAndTypesTests check = do
  let w = ptsT 360; h = ptsT 240
  -- Clustered bar chart with title, axis title, legend, data labels, dPt, theme colors
  let barXml = wrapChart $ T.concat
        [ "<c:chart>"
        , "<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/>"
        , "<a:p><a:r><a:rPr sz='1400' b='1'/><a:t>Sales by Quarter</a:t></a:r></a:p>"
        , "</c:rich></c:tx><c:overlay val='0'/></c:title>"
        , "<c:plotArea><c:barChart><c:barDir val='col'/><c:grouping val='clustered'/>"
        , "<c:gapWidth val='100'/><c:overlap val='10'/>"
        , "<c:dLbls><c:showVal val='1'/><c:dLblPos val='outEnd'/></c:dLbls>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>North</c:v></c:tx>"
        , "<c:dPt><c:idx val='1'/><c:spPr><a:solidFill><a:srgbClr val='FF0000'/></a:solidFill></c:spPr></c:dPt>"
        , strCacheXml ["Q1", "Q2", "Q3", "Q4"]
        , numCacheXml "val" [10, 20, 30, 40]
        , "</c:ser>"
        , "<c:ser><c:idx val='1'/><c:order val='1'/><c:tx><c:v>South</c:v></c:tx>"
        , strCacheXml ["Q1", "Q2", "Q3", "Q4"]
        , numCacheXml "val" [15, 25, 35, 45]
        , "</c:ser>"
        , "<c:axId val='1'/><c:axId val='2'/></c:barChart>"
        , "<c:catAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:crossAx val='2'/>"
        , "<c:title><c:tx><c:v>Quarter</c:v></c:tx></c:title></c:catAx>"
        , "<c:valAx><c:axId val='2'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='l'/><c:majorGridlines/><c:crossAx val='1'/>"
        , "<c:title><c:tx><c:v>Revenue</c:v></c:tx></c:title></c:valAx>"
        , "</c:plotArea>"
        , "<c:legend><c:legendPos val='b'/><c:overlay val='0'/></c:legend>"
        , "</c:chart>" ]
      barIr = mustParse barXml
      barRes = renderChart nullTextKit barIr w h
  check "chart: clustered column parses title, 2 series, dPt, axis titles, legend"
    (isJust (chTitle barIr)
       && length (chPlots barIr) == 1
       && length (plSeries (head (chPlots barIr))) == 2
       && length (serPoints (head (plSeries (head (chPlots barIr))))) == 1
       && isJust (chLegend barIr)
       && (orW barRes, orH barRes, orBase barRes) == (w, h, h)
       && not (null (orCmds barRes))
       && allFiniteCmds (orCmds barRes))

  -- Auto-title when single named series and autoTitleDeleted=0
  let autoTitleXml = wrapChart $ T.concat
        [ "<c:chart><c:autoTitleDeleted val='0'/><c:plotArea><c:barChart><c:barDir val='col'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>Only Series</c:v></c:tx>"
        , numCacheXml "val" [10, 20], "</c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>"
        , stdAxesXml, "</c:plotArea></c:chart>" ]
      autoTitleIr = mustParse autoTitleXml
  check "chart: auto-title uses single series name when autoTitleDeleted=0"
    (fmap (map snd . ctLines) (chTitle autoTitleIr) == Just ["Only Series"])

  -- Line chart: smooth, markers, stacked, dispBlanksAs (gap/zero/span)
  let mkLine blanks = mustParse $ wrapChart $ T.concat
        [ "<c:chart><c:dispBlanksAs val='", blanks, "'/><c:plotArea><c:lineChart><c:grouping val='standard'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>Trend</c:v></c:tx>"
        , "<c:marker><c:symbol val='diamond'/><c:size val='7'/></c:marker><c:smooth val='1'/>"
        , strCacheXml ["A", "B", "C", "D"]
        , "<c:val><c:numRef><c:numCache><c:ptCount val='4'/>"
        , "<c:pt idx='0'><c:v>10</c:v></c:pt><c:pt idx='2'><c:v>30</c:v></c:pt><c:pt idx='3'><c:v>25</c:v></c:pt>"
        , "</c:numCache></c:numRef></c:val></c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>"
        , stdAxesXml, "</c:plotArea></c:chart>" ]
      lGap  = mkLine "gap"
      lZero = mkLine "zero"
      lSpan = mkLine "span"
  check "chart: line smooth + markers + dispBlanksAs gap/zero/span"
    (chDispBlanks lGap == BlanksGap
       && chDispBlanks lZero == BlanksZero
       && chDispBlanks lSpan == BlanksSpan
       && length (clPoints (layoutChart nullTextKit lGap w h)) == 3
       && length (clPoints (layoutChart nullTextKit lZero w h)) == 4
       && length (clPoints (layoutChart nullTextKit lSpan w h)) == 3
       && allFiniteCmds (orCmds (renderChart nullTextKit lGap w h))
       && allFiniteCmds (orCmds (renderChart nullTextKit lZero w h))
       && allFiniteCmds (orCmds (renderChart nullTextKit lSpan w h)))

  -- Area chart: standard, stacked, 100% stacked
  let mkArea grp = mustParse $ wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:areaChart><c:grouping val='", grp, "'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>A</c:v></c:tx>"
        , strCacheXml ["X", "Y"], numCacheXml "val" [20, 40], "</c:ser>"
        , "<c:ser><c:idx val='1'/><c:order val='1'/><c:tx><c:v>B</c:v></c:tx>"
        , strCacheXml ["X", "Y"], numCacheXml "val" [30, 60], "</c:ser>"
        , "<c:axId val='1'/><c:axId val='2'/></c:areaChart>", stdAxesXml, "</c:plotArea></c:chart>" ]
  check "chart: area standard, stacked, percentStacked render cleanly"
    (all (\g -> let r = renderChart nullTextKit (mkArea g) w h in not (null (orCmds r)) && allFiniteCmds (orCmds r))
         ["standard", "stacked", "percentStacked"])

  -- Doughnut with holeSize, firstSliceAng, and per-point explosion
  let doughXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:doughnutChart><c:varyColors val='1'/>"
        , "<c:firstSliceAng val='90'/><c:holeSize val='60'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:explosion val='5'/>"
        , "<c:dPt><c:idx val='0'/><c:explosion val='15'/></c:dPt>"
        , strCacheXml ["A", "B", "C"], numCacheXml "val" [25, 25, 50]
        , "</c:ser></c:doughnutChart></c:plotArea></c:chart>" ]
      doughIr = mustParse doughXml
      doughLay = layoutChart nullTextKit doughIr w h
  check "chart: doughnut holeSize=60, firstSliceAng=90, per-point explosion"
    (length (clSlices doughLay) == 3
       && all (\s -> psInnerR s > 0 && approxEq 0.5 (psInnerR s / psOuterR s) 0.60) (clSlices doughLay)
       && approxEq 1e-6 (psStartDeg (head (clSlices doughLay))) 90.0
       && allFiniteCmds (orCmds (renderChart nullTextKit doughIr w h)))

  -- Scatter (XY) and Bubble
  let scatXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:scatterChart><c:scatterStyle val='smoothMarker'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>XY</c:v></c:tx>"
        , numCacheXml "xVal" [1, 2.5, 4, 5.5]
        , numCacheXml "yVal" [3, 7, 5, 11]
        , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:scatterChart>"
        , "<c:valAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:crossAx val='2'/></c:valAx>"
        , "<c:valAx><c:axId val='2'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='l'/><c:crossAx val='1'/></c:valAx>"
        , "</c:plotArea></c:chart>" ]
      scatLay = layoutChart nullTextKit (mustParse scatXml) w h
      bubXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:bubbleChart><c:bubbleScale val='120'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>Bubbles</c:v></c:tx>"
        , numCacheXml "xVal" [10, 20, 30]
        , numCacheXml "yVal" [5, 15, 10]
        , numCacheXml "bubbleSize" [4, 16, 36]
        , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:bubbleChart>"
        , "<c:valAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:crossAx val='2'/></c:valAx>"
        , "<c:valAx><c:axId val='2'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='l'/><c:crossAx val='1'/></c:valAx>"
        , "</c:plotArea></c:chart>" ]
      bubIr = mustParse bubXml
      bubLay = layoutChart nullTextKit bubIr w h
      bubRads = map ppRadius (clPoints bubLay)
  check "chart: scatter smoothMarker and bubble area-proportional radii"
    (length (clPoints scatLay) == 4
       && length bubRads == 3
       && bubRads !! 0 < bubRads !! 1 && bubRads !! 1 < bubRads !! 2
       && approxEq 0.05 ((bubRads !! 1) / (bubRads !! 0)) 2.0
       && approxEq 0.05 ((bubRads !! 2) / (bubRads !! 0)) 3.0
       && allFiniteCmds (orCmds (renderChart nullTextKit bubIr w h)))

  -- Radar (standard, marker, filled)
  let mkRadar st = mustParse $ wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:radarChart><c:radarStyle val='", st, "'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>Skills</c:v></c:tx>"
        , strCacheXml ["A", "B", "C", "D", "E"]
        , numCacheXml "val" [80, 60, 90, 70, 85]
        , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:radarChart>", stdAxesXml, "</c:plotArea></c:chart>" ]
  check "chart: radar standard, marker, filled render cleanly"
    (all (\st -> let ir = mkRadar st
                     lay = layoutChart nullTextKit ir w h
                     r = renderChart nullTextKit ir w h
                 in length (clPoints lay) == 5 && not (null (orCmds r)) && allFiniteCmds (orCmds r))
         ["standard", "marker", "filled"])

  -- Combo chart: bar on primary left axis + line on secondary right axis
  let comboXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea>"
        , "<c:barChart><c:barDir val='col'/><c:grouping val='clustered'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>Volume</c:v></c:tx>"
        , strCacheXml ["Jan", "Feb", "Mar"], numCacheXml "val" [100, 200, 150]
        , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>"
        , "<c:lineChart><c:grouping val='standard'/>"
        , "<c:ser><c:idx val='1'/><c:order val='1'/><c:tx><c:v>Rate</c:v></c:tx>"
        , strCacheXml ["Jan", "Feb", "Mar"], numCacheXml "val" [0.2, 0.5, 0.8]
        , "</c:ser><c:axId val='1'/><c:axId val='3'/></c:lineChart>"
        , "<c:catAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:crossAx val='2'/></c:catAx>"
        , "<c:valAx><c:axId val='2'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='l'/><c:crossAx val='1'/></c:valAx>"
        , "<c:valAx><c:axId val='3'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='r'/><c:crossAx val='1'/></c:valAx>"
        , "</c:plotArea><c:legend><c:legendPos val='b'/></c:legend></c:chart>" ]
      comboIr = mustParse comboXml
      comboLay = layoutChart nullTextKit comboIr w h
      comboRes = renderChart nullTextKit comboIr w h
  check "chart: combo chart (bar + line) with primary left and secondary right axes"
    (length (chPlots comboIr) == 2
       && length (clBars comboLay) == 3
       && length (clPoints comboLay) == 3
       && length (clAxes comboLay) == 3
       && length (clLegend comboLay) == 2
       && allFiniteCmds (orCmds comboRes))

  -- 3D charts fall back to 2D with one note
  let mk3D tag extra = parseXmlChart $ wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:", tag, ">", extra
        , "<c:ser><c:idx val='0'/><c:order val='0'/>", strCacheXml ["A", "B"], numCacheXml "val" [10, 20]
        , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:", tag, ">", stdAxesXml, "</c:plotArea></c:chart>" ]
  check "chart: 3D variants (bar3D, pie3D, line3D, area3D) parse as 2D with chWas3D and note"
    (all (\(tag, ex) -> case mk3D tag ex of
           (Just ir, ns) -> chWas3D ir
                            && any ("3D" `isInfixOf`) ns
                            && any ("3D" `isInfixOf`) (orNotes (renderChart nullTextKit ir w h))
           _ -> False)
         [("bar3DChart", "<c:barDir val='col'/>"), ("pie3DChart", ""), ("line3DChart", ""), ("area3DChart", "")])

  -- Surface and stock charts get labelled placeholder + note
  let surfRes = parseXmlChart $ wrapChart "<c:chart><c:plotArea><c:surfaceChart><c:ser><c:idx val='0'/><c:order val='0'/></c:ser></c:surfaceChart></c:plotArea></c:chart>"
      stockRes = parseXmlChart $ wrapChart "<c:chart><c:plotArea><c:stockChart><c:ser><c:idx val='0'/><c:order val='0'/></c:ser></c:stockChart></c:plotArea></c:chart>"
  check "chart: surface and stock charts draw labelled placeholder plus note"
    (case (surfRes, stockRes) of
       ((Just sIr, sNs), (Just kIr, kNs)) ->
         let sr = renderChart nullTextKit sIr w h
             kr = renderChart nullTextKit kIr w h
         in any ("surface" `isInfixOf`) sNs && any ("stock" `isInfixOf`) kNs
            && not (null (orCmds sr)) && not (null (orNotes sr))
            && not (null (orCmds kr)) && not (null (orNotes kr))
       _ -> False)

  -- Picture fill replaced by flat solid colour (no FillImage in ChartIR) + note
  let picFillXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>"
        , "<c:spPr><a:blipFill><a:blip r:embed='rId1'/></a:blipFill></c:spPr>"
        , numCacheXml "val" [10, 20], "</c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>"
        , stdAxesXml, "</c:plotArea></c:chart>" ]
  check "chart: picture fill produces no FillImage, objectImages empty, emits note"
    (case parseXmlChart picFillXml of
       (Just pfIr, pfNotes) ->
         null (objectImages (ObjChart pfIr))
         && any ("picture fill" `isInfixOf`) pfNotes
         && forceDocModel (chartDoc pfIr (ptsT 200) (ptsT 120)) == ()
         && not (null (docFaceNeeds (chartDoc pfIr (ptsT 200) (ptsT 120))))
       _ -> False)

  -- Accent colour cycling beyond 6 produces distinct variations
  let cols18 = [ accentColor (thAccents defaultTheme) i | i <- [0 .. 17] ]
  check "chart: accentColor produces 18 distinct colours across first 3 tiers"
    (length (nub cols18) == 18)

  -- Multi-level category cache (c:multiLvlStrCache)
  let mlXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>"
        , "<c:cat><c:multiLvlStrRef><c:multiLvlStrCache><c:ptCount val='2'/>"
        , "<c:lvl><c:pt idx='0'><c:v>Q1</c:v></c:pt><c:pt idx='1'><c:v>Q2</c:v></c:pt></c:lvl>"
        , "<c:lvl><c:pt idx='0'><c:v>2025</c:v></c:pt><c:pt idx='1'><c:v>2025</c:v></c:pt></c:lvl>"
        , "</c:multiLvlStrCache></c:multiLvlStrRef></c:cat>"
        , numCacheXml "val" [10, 20], "</c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>"
        , stdAxesXml, "</c:plotArea></c:chart>" ]
      mlIr = mustParse mlXml
  check "chart: multiLvlStrCache combines outer and inner category levels"
    (serCats (head (plSeries (head (chPlots mlIr)))) == CatsText ["2025 Q1", "2025 Q2"])

  -- Date axis (c:dateAx), series axis (c:serAx), reversed orientation, crossesAt, midCat
  let dateXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:lineChart><c:grouping val='standard'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>"
        , "<c:cat><c:numLit><c:formatCode>yyyy-mm-dd</c:formatCode><c:ptCount val='3'/>"
        , "<c:pt idx='0'><c:v>45658</c:v></c:pt><c:pt idx='1'><c:v>45689</c:v></c:pt><c:pt idx='2'><c:v>45717</c:v></c:pt>"
        , "</c:numLit></c:cat>"
        , "<c:val><c:numLit><c:ptCount val='3'/><c:pt idx='0'><c:v>5</c:v></c:pt><c:pt idx='1'><c:v>15</c:v></c:pt><c:pt idx='2'><c:v>10</c:v></c:pt></c:numLit></c:val>"
        , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>"
        , "<c:dateAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:numFmt formatCode='yyyy-mm-dd' sourceLinked='0'/><c:crossAx val='2'/></c:dateAx>"
        , "<c:valAx><c:axId val='2'/><c:scaling><c:orientation val='maxMin'/></c:scaling><c:axPos val='l'/><c:crossAx val='1'/><c:crossesAt val='10'/><c:crossBetween val='midCat'/></c:valAx>"
        , "</c:plotArea></c:chart>" ]
      dateIr = mustParse dateXml
      dateLay = layoutChart nullTextKit dateIr w h
      dateRes = renderChart nullTextKit dateIr w h
      datePts = clPoints dateLay
  check "chart: dateAx + numLit + reversed valAx (maxMin) + crossesAt + midCat"
    (any (\a -> axKind a == AxDate) (chAxes dateIr)
       && any (\a -> axReversed a && axCrosses a == CrossAt 10.0 && axBetween a == OnTicks) (chAxes dateIr)
       && length datePts == 3
       && (case (ppPos (datePts !! 0), ppPos (datePts !! 1)) of (Pt _ y0, Pt _ y1) -> y1 > y0)
       && allFiniteCmds (orCmds dateRes))

  -- Negative stacked bars + 100% stacked area + 100% stacked line
  let negStackXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/><c:grouping val='stacked'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>", strCacheXml ["A"], numCacheXml "val" [20], "</c:ser>"
        , "<c:ser><c:idx val='1'/><c:order val='1'/>", strCacheXml ["A"], numCacheXml "val" [-15], "</c:ser>"
        , "<c:axId val='1'/><c:axId val='2'/></c:barChart>", stdAxesXml, "</c:plotArea></c:chart>" ]
      negLay = layoutChart nullTextKit (mustParse negStackXml) w h
      negBars = clBars negLay
  check "chart: stacked bar with positive and negative values stacks on opposite sides of zero"
    (length negBars == 2
       && let Rect _ y0a _ y1a = pbRect (negBars !! 0)
              Rect _ y0b _ y1b = pbRect (negBars !! 1)
          in approxEq 1e-4 y1a y0b && y0a < y1a && y0b < y1b)

  -- Gradient fill, dashed line, per-point outline, and outside pie labels
  let styleXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:pieChart><c:varyColors val='1'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>"
        , "<c:dPt><c:idx val='0'/><c:spPr><a:gradFill><a:gsLst><a:gs pos='0'><a:srgbClr val='FF0000'/></a:gs><a:gs pos='100000'><a:srgbClr val='0000FF'/></a:gs></a:gsLst><a:lin ang='5400000'/></a:gradFill><a:ln w='19050'><a:solidFill><a:srgbClr val='000000'/></a:solidFill><a:prstDash val='dash'/></a:ln></c:spPr></c:dPt>"
        , "<c:dLbls><c:dLblPos val='outEnd'/><c:showVal val='1'/><c:showPercent val='1'/></c:dLbls>"
        , strCacheXml ["A", "B", "C"], numCacheXml "val" [30, 50, 20]
        , "</c:ser></c:pieChart></c:plotArea></c:chart>" ]
      styleIr = mustParse styleXml
      styleLay = layoutChart nullTextKit styleIr w h
      styleRes = renderChart nullTextKit styleIr w h
  check "chart: gradFill + dashed dPt outline + outEnd pie labels stay inside plot"
    (length (clSlices styleLay) == 3
       && length (clLabels styleLay) == 3
       && all (\l -> rectInside (plbBox l) (clPlotRect styleLay)) (clLabels styleLay)
       && allFiniteCmds (orCmds styleRes))

  -- All-negative log axis guarded safely
  let allNegLogXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:lineChart><c:grouping val='standard'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>", strCacheXml ["A", "B"], numCacheXml "val" [-10, -5]
        , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>"
        , "<c:catAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:crossAx val='2'/></c:catAx>"
        , "<c:valAx><c:axId val='2'/><c:scaling><c:logBase val='10'/><c:orientation val='minMax'/></c:scaling><c:axPos val='l'/><c:crossAx val='1'/></c:valAx>"
        , "</c:plotArea></c:chart>" ]
      allNegLay = layoutChart nullTextKit (mustParse allNegLogXml) w h
      allNegRes = renderChart nullTextKit (mustParse allNegLogXml) w h
  check "hostile: all-negative log axis produces zero points, note, and finite scene"
    (null (clPoints allNegLay)
       && any ("logarithmic" `isInfixOf`) (clNotes allNegLay)
       && allFiniteCmds (orCmds allNegRes))

------------------------------------------------------------------------------
-- 2. Geometric & data-invariant assertions (plan 9.1 item 5)

geometryInvariantTests :: (String -> Bool -> IO ()) -> IO ()
geometryInvariantTests check = do
  let w = ptsT 400; h = ptsT 260

  -- 2a. Bar heights strictly proportional to values
  let barXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/><c:grouping val='clustered'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>S1</c:v></c:tx>"
        , strCacheXml ["A", "B", "C", "D"], numCacheXml "val" [10, 20, 40, 80]
        , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>"
        , stdAxesXml, "</c:plotArea></c:chart>" ]
      barLay = layoutChart nullTextKit (mustParse barXml) w h
      hs = map (rectH . pbRect) (clBars barLay)
  check "invariant: vertical bar heights are proportional to values"
    (length hs == 4
       && hs !! 0 > 0
       && approxEq 1e-4 ((hs !! 1) / (hs !! 0)) 2.0
       && approxEq 1e-4 ((hs !! 2) / (hs !! 0)) 4.0
       && approxEq 1e-4 ((hs !! 3) / (hs !! 0)) 8.0)

  -- Horizontal bar widths strictly proportional to values
  let hBarXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:barChart><c:barDir val='bar'/><c:grouping val='clustered'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>H</c:v></c:tx>"
        , strCacheXml ["A", "B", "C"], numCacheXml "val" [15, 30, 45]
        , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>"
        , "<c:catAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='l'/><c:crossAx val='2'/></c:catAx>"
        , "<c:valAx><c:axId val='2'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:crossAx val='1'/></c:valAx>"
        , "</c:plotArea></c:chart>" ]
      hBarLay = layoutChart nullTextKit (mustParse hBarXml) w h
      ws = map (rectW . pbRect) (clBars hBarLay)
  check "invariant: horizontal bar widths are proportional to values"
    (length ws == 3
       && ws !! 0 > 0
       && approxEq 1e-4 ((ws !! 1) / (ws !! 0)) 2.0
       && approxEq 1e-4 ((ws !! 2) / (ws !! 0)) 3.0)

  -- 2b. Stacked bars sum, and 100% stacked bars fill the plot height
  let stackedXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/><c:grouping val='stacked'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>A</c:v></c:tx>"
        , strCacheXml ["C1", "C2"], numCacheXml "val" [20, 30], "</c:ser>"
        , "<c:ser><c:idx val='1'/><c:order val='1'/><c:tx><c:v>B</c:v></c:tx>"
        , strCacheXml ["C1", "C2"], numCacheXml "val" [40, 10], "</c:ser>"
        , "<c:axId val='1'/><c:axId val='2'/></c:barChart>", stdAxesXml, "</c:plotArea></c:chart>" ]
      stLay = layoutChart nullTextKit (mustParse stackedXml) w h
      cat0Bars = [ b | b <- clBars stLay, pbCatIdx b == 0 ]
      cat1Bars = [ b | b <- clBars stLay, pbCatIdx b == 1 ]
      sumH bs = sum (map (rectH . pbRect) bs)
      -- Cat 0 totals 60, Cat 1 totals 40 -> ratio 1.5; segments touch seamlessly
      b0a = pbRect (cat0Bars !! 0); b0b = pbRect (cat0Bars !! 1)
      Rect _ yTopA _ _ = b0a; Rect _ _ _ yBotB = b0b
  check "invariant: stacked bar segments stack seamlessly and sum proportionally"
    (length cat0Bars == 2 && length cat1Bars == 2
       && approxEq 1e-3 yTopA yBotB
       && approxEq 1e-3 (sumH cat0Bars / sumH cat1Bars) (60.0 / 40.0))

  let pctXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/><c:grouping val='percentStacked'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>A</c:v></c:tx>"
        , strCacheXml ["C1", "C2"], numCacheXml "val" [25, 10], "</c:ser>"
        , "<c:ser><c:idx val='1'/><c:order val='1'/><c:tx><c:v>B</c:v></c:tx>"
        , strCacheXml ["C1", "C2"], numCacheXml "val" [75, 90], "</c:ser>"
        , "<c:axId val='1'/><c:axId val='2'/></c:barChart>", stdAxesXml, "</c:plotArea></c:chart>" ]
      pctLay = layoutChart nullTextKit (mustParse pctXml) w h
      plotH = rectH (clPlotRect pctLay)
      pCat0 = sum [ rectH (pbRect b) | b <- clBars pctLay, pbCatIdx b == 0 ]
      pCat1 = sum [ rectH (pbRect b) | b <- clBars pctLay, pbCatIdx b == 1 ]
  check "invariant: 100% stacked bars fill 100% of plot height"
    (plotH > 0 && approxEq 1e-3 pCat0 plotH && approxEq 1e-3 pCat1 plotH)

  -- 2c. Pie angles proportional to values and sum to 360 degrees
  let pieXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:pieChart><c:varyColors val='1'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>"
        , "<c:dLbls><c:showVal val='1'/><c:showPercent val='1'/><c:dLblPos val='bestFit'/></c:dLbls>"
        , strCacheXml ["A", "B", "C", "D"], numCacheXml "val" [10, 20, 30, 40]
        , "</c:ser></c:pieChart></c:plotArea><c:legend><c:legendPos val='r'/></c:legend></c:chart>" ]
      pieLay = layoutChart nullTextKit (mustParse pieXml) w h
      sweeps = map psSweepDeg (clSlices pieLay)
  check "invariant: pie slice angles are proportional to values and sum to 360 deg"
    (length sweeps == 4
       && approxEq 1e-6 (sum sweeps) 360.0
       && approxEq 1e-6 (sweeps !! 0) 36.0
       && approxEq 1e-6 (sweeps !! 1) 72.0
       && approxEq 1e-6 (sweeps !! 2) 108.0
       && approxEq 1e-6 (sweeps !! 3) 144.0)

  -- 2d. Axis bounds contain all data, ticks are monotone and <= maxChartTicks
  let negData = [-37.5, -12.0, 5.2, 83.4, 142.8]
      negXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:lineChart><c:grouping val='standard'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>", numCacheXml "val" negData
        , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>", stdAxesXml, "</c:plotArea></c:chart>" ]
      negLay = layoutChart nullTextKit (mustParse negXml) w h
      valAxs = [ ra | ra <- clAxes negLay, axKind (raAxis ra) == AxValue ]
  check "invariant: value axis bounds contain all data, ticks monotone and <= maxChartTicks"
    (case valAxs of
       [va] -> raMin va <= minimum negData
               && raMax va >= maximum negData
               && not (null (raMajorTicks va))
               && length (raMajorTicks va) <= maxChartTicks
               && strictlyMonotone (raMajorTicks va)
       _ -> False)

  -- 2e. Series count matches input; legend entries match series (respecting deleted entries)
  let legXml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/>"
        , "<c:dLbls><c:showVal val='1'/><c:showCatName val='1'/><c:dLblPos val='outEnd'/></c:dLbls>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>Alpha</c:v></c:tx>"
        , strCacheXml ["X", "Y"], numCacheXml "val" [10, 50], "</c:ser>"
        , "<c:ser><c:idx val='1'/><c:order val='1'/><c:tx><c:v>Beta</c:v></c:tx>"
        , strCacheXml ["X", "Y"], numCacheXml "val" [20, 40], "</c:ser>"
        , "<c:ser><c:idx val='2'/><c:order val='2'/><c:tx><c:v>Gamma</c:v></c:tx>"
        , strCacheXml ["X", "Y"], numCacheXml "val" [30, 30], "</c:ser>"
        , "<c:axId val='1'/><c:axId val='2'/></c:barChart>", stdAxesXml, "</c:plotArea>"
        , "<c:legend><c:legendPos val='r'/>"
        , "<c:legendEntry><c:idx val='1'/><c:delete val='1'/></c:legendEntry></c:legend></c:chart>" ]
      legIr = mustParse legXml
      legLay = layoutChart nullTextKit legIr w h
  check "invariant: series count matches input, legend respects deleted entry"
    (length (plSeries (head (chPlots legIr))) == 3
       && map leText (clLegend legLay) == ["Alpha", "Gamma"])

  -- 2f. Data label positions are inside the plot area (for bar and pie)
  check "invariant: data label boxes lie inside the plot area"
    (length (clLabels legLay) == 6
       && all (\l -> rectInside (plbBox l) (clPlotRect legLay)) (clLabels legLay)
       && length (clLabels pieLay) == 4
       && all (\l -> rectInside (plbBox l) (clPlotRect pieLay)) (clLabels pieLay))

  -- 2g. Legend positions top/bottom/left/right all lay out inside chart box
  check "invariant: legend positions t/b/l/r/tr all stay within chart box"
    (all (\pos ->
      let xml = wrapChart $ T.concat
            [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/>"
            , "<c:ser><c:idx val='0'/><c:order val='0'/><c:tx><c:v>One</c:v></c:tx>"
            , numCacheXml "val" [10, 20], "</c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>"
            , stdAxesXml, "</c:plotArea><c:legend><c:legendPos val='", pos, "'/></c:legend></c:chart>" ]
          lay = layoutChart nullTextKit (mustParse xml) w h
          box = Rect 0 0 (clW lay) (clH lay)
      in maybe False (`rectInside` box) (clLegBox lay)
         && rectInside (clPlotRect lay) box)
         ["t", "b", "l", "r", "tr"])

------------------------------------------------------------------------------
-- 3. Number & date formatting

numberFormatTests :: (String -> Bool -> IO ()) -> IO ()
numberFormatTests check = do
  check "numfmt: General formats integers, decimals, zero"
    (formatChartNumber "General" 42.0 == "42"
       && formatChartNumber "General" 0.0 == "0"
       && formatChartNumber "General" 3.25 == "3.25"
       && formatChartNumber "General" (-12.5) == "-12.5")
  check "numfmt: fixed decimals"
    (formatChartNumber "0.00" 3.5 == "3.50"
       && formatChartNumber "0.0" 12.34 == "12.3"
       && formatChartNumber "0.000" 0.0 == "0.000")
  check "numfmt: percent"
    (formatChartNumber "0%" 0.25 == "25%"
       && formatChartNumber "0.0%" 0.1234 == "12.3%"
       && formatChartNumber "0.00%" 1.0 == "100.00%")
  check "numfmt: currency and thousands separators"
    (formatChartNumber "$#,##0.00" 1234.5 == "$1,234.50"
       && formatChartNumber "$#,##0.00" (-1234.5) == "-$1,234.50"
       && formatChartNumber "#,##0" 1234567 == "1,234,567"
       && formatChartNumber "[$€-407]#,##0.00" 9876.5 == "€9,876.50")
  check "numfmt: multi-section negative parentheses and literal zero"
    (formatChartNumber "$#,##0;($#,##0);\"-\"" 500 == "$500"
       && formatChartNumber "$#,##0;($#,##0);\"-\"" (-500) == "($500)"
       && formatChartNumber "$#,##0;($#,##0);\"-\"" 0 == "-")
  check "numfmt: thousands scaling trailing comma"
    (formatChartNumber "#,##0,\"K\"" 25000 == "25K")
  -- Excel serial 45292 = 2024-01-01
  check "numfmt: Excel serial date formatting"
    (formatChartNumber "yyyy-mm-dd" 45292 == "2024-01-01"
       && formatChartNumber "mmm yyyy" 45292 == "Jan 2024"
       && formatChartNumber "dd/mm/yy" 45292 == "01/01/24"
       && formatChartNumber "mmmm d, yyyy" 45292 == "January 1, 2024")
  check "numfmt: non-finite values return empty text"
    (formatChartNumber "0.00" (0 / 0) == ""
       && formatChartNumber "General" (1 / 0) == ""
       && formatChartNumber "0%" (-1 / 0) == "")

------------------------------------------------------------------------------
-- 4. Hostile inputs (never throw, strictly bounded, all finite)

hostileInputTests :: (String -> Bool -> IO ()) -> IO ()
hostileInputTests check = do
  let w = ptsT 300; h = ptsT 200
      runSafe xml = do
        r <- try (evaluate $
          let (mIr, ns) = parseXmlChart xml
          in case mIr of
               Nothing -> (Nothing, ns, Nothing)
               Just ir ->
                 let lay = layoutChart nullTextKit ir w h
                     res = renderChart nullTextKit ir w h
                     _   = forceDocModel (chartDoc ir w h)
                 in (Just lay, ns ++ orNotes res, Just res)) :: IO (Either SomeException (Maybe ChartLayout, [String], Maybe ObjResult))
        pure r

  -- 4a. ptCount of 1e9 (plus huge sparse idx)
  rBillion <- runSafe $ wrapChart $ T.concat
    [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/>"
    , "<c:ser><c:idx val='0'/><c:order val='0'/>"
    , "<c:cat><c:strRef><c:strCache><c:ptCount val='1000000000'/>"
    , "<c:pt idx='0'><c:v>A</c:v></c:pt><c:pt idx='999999999'><c:v>B</c:v></c:pt>"
    , "</c:strCache></c:strRef></c:cat>"
    , "<c:val><c:numRef><c:numCache><c:ptCount val='1000000000'/>"
    , "<c:pt idx='0'><c:v>10</c:v></c:pt><c:pt idx='999999999'><c:v>20</c:v></c:pt>"
    , "</c:numCache></c:numRef></c:val></c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>"
    , stdAxesXml, "</c:plotArea></c:chart>" ]
  check "hostile: ptCount=1e9 and huge sparse idx do not allocate and render finite"
    (case rBillion of
       Right (Just lay, _, Just res) ->
         length (clBars lay) == 2 && allFiniteCmds (orCmds res)
       _ -> False)

  -- 4b. majorUnit / minorUnit of 1e-300
  rTiny <- runSafe $ wrapChart $ T.concat
    [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/>"
    , "<c:ser><c:idx val='0'/><c:order val='0'/>"
    , strCacheXml ["A", "B"], numCacheXml "val" [1, 100]
    , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>"
    , "<c:catAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:crossAx val='2'/></c:catAx>"
    , "<c:valAx><c:axId val='2'/><c:scaling><c:orientation val='minMax'/><c:min val='0'/><c:max val='100'/></c:scaling>"
    , "<c:axPos val='l'/><c:crossAx val='1'/><c:majorUnit val='1e-300'/><c:minorUnit val='1e-300'/></c:valAx>"
    , "</c:plotArea></c:chart>" ]
  check "hostile: majorUnit=1e-300 is bounded by maxChartTicks and finite"
    (case rTiny of
       Right (Just lay, _, Just res) ->
         all (\ra -> length (raMajorTicks ra) <= maxChartTicks && length (raMinorTicks ra) <= maxChartTicks) (clAxes lay)
         && allFiniteCmds (orCmds res)
       _ -> False)

  -- 4c. Log axis with values <= 0
  rLog <- runSafe $ wrapChart $ T.concat
    [ "<c:chart><c:plotArea><c:lineChart><c:grouping val='standard'/>"
    , "<c:ser><c:idx val='0'/><c:order val='0'/>"
    , strCacheXml ["Neg", "Zero", "Pos"], numCacheXml "val" [-5, 0, 10]
    , "</c:ser><c:axId val='1'/><c:axId val='2'/></c:lineChart>"
    , "<c:catAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:crossAx val='2'/></c:catAx>"
    , "<c:valAx><c:axId val='2'/><c:scaling><c:logBase val='10'/><c:orientation val='minMax'/></c:scaling><c:axPos val='l'/><c:crossAx val='1'/></c:valAx>"
    , "</c:plotArea></c:chart>" ]
  check "hostile: log axis with values <= 0 omits non-positive points, emits note, stays finite"
    (case rLog of
       Right (Just lay, ns, Just res) ->
         length (clPoints lay) == 1
         && any ("logarithmic" `isInfixOf`) ns
         && allFiniteCmds (orCmds res)
       _ -> False)

  -- 4d. All-zero pie
  rPie0 <- runSafe $ wrapChart $ T.concat
    [ "<c:chart><c:plotArea><c:pieChart><c:varyColors val='1'/>"
    , "<c:ser><c:idx val='0'/><c:order val='0'/>"
    , strCacheXml ["A", "B", "C"], numCacheXml "val" [0, 0, 0]
    , "</c:ser></c:pieChart></c:plotArea></c:chart>" ]
  check "hostile: all-zero pie emits note and zero NaN"
    (case rPie0 of
       Right (Just lay, ns, Just res) ->
         null (clSlices lay)
         && any ("all-zero" `isInfixOf`) ns
         && allFiniteCmds (orCmds res)
       _ -> False)

  -- 4e. NaN, Inf, -Inf, #N/A in caches
  rNan <- runSafe $ wrapChart $ T.concat
    [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/>"
    , "<c:ser><c:idx val='0'/><c:order val='0'/>"
    , strCacheXml ["A", "B", "C", "D", "E"]
    , "<c:val><c:numRef><c:numCache><c:ptCount val='5'/>"
    , "<c:pt idx='0'><c:v>NaN</c:v></c:pt>"
    , "<c:pt idx='1'><c:v>Infinity</c:v></c:pt>"
    , "<c:pt idx='2'><c:v>-Infinity</c:v></c:pt>"
    , "<c:pt idx='3'><c:v>#N/A</c:v></c:pt>"
    , "<c:pt idx='4'><c:v>42</c:v></c:pt>"
    , "</c:numCache></c:numRef></c:val></c:ser><c:axId val='1'/><c:axId val='2'/></c:barChart>"
    , stdAxesXml, "</c:plotArea></c:chart>" ]
  check "hostile: NaN, Infinity, -Infinity, #N/A filtered cleanly in cache"
    (case rNan of
       Right (Just lay, _, Just res) ->
         length (clBars lay) == 1 && allFiniteCmds (orCmds res)
       _ -> False)

  -- 4f. Missing caches, wrong root, zero/negative box
  rMiss <- runSafe $ wrapChart $ T.concat
    [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/>"
    , "<c:ser><c:idx val='0'/><c:order val='0'/><c:cat><c:strRef><c:f>Sheet1!A1:A3</c:f></c:strRef></c:cat>"
    , "<c:val><c:numRef><c:f>Sheet1!B1:B3</c:f></c:numRef></c:val></c:ser>"
    , "<c:axId val='1'/><c:axId val='2'/></c:barChart>", stdAxesXml, "</c:plotArea></c:chart>" ]
  let (wrongIr, wrongNs) = parseXmlChart "<notAChart><x/></notAChart>"
      zeroRes = renderChart nullTextKit emptyChartIR (-10) 0
  check "hostile: missing caches, wrong root, zero/negative box are total and finite"
    (isRight rMiss
       && isNothing wrongIr && not (null wrongNs)
       && (orW zeroRes, orH zeroRes, orBase zeroRes) == (0, 0, 0)
       && null (orCmds zeroRes))

------------------------------------------------------------------------------
-- 4b. Fable Review #3 fixes (B2, S1, S3, S6, NIT)

review3FixTests :: (String -> Bool -> IO ()) -> IO ()
review3FixTests check = do
  let w = ptsT 360; h = ptsT 240

  -- B2a: formatCode > 255 chars at parse (numCache, dLbls, valAx) falls back to General + note
  let bigFmt = T.replicate 300 "0"
      b2Xml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:barChart><c:barDir val='col'/><c:grouping val='clustered'/>"
        , "<c:dLbls><c:numFmt formatCode='", bigFmt, "' sourceLinked='0'/><c:showVal val='1'/></c:dLbls>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>"
        , strCacheXml ["A", "B"]
        , "<c:val><c:numRef><c:numCache><c:formatCode>", bigFmt, "</c:formatCode>"
        , "<c:ptCount val='2'/><c:pt idx='0'><c:v>10</c:v></c:pt><c:pt idx='1'><c:v>25</c:v></c:pt>"
        , "</c:numCache></c:numRef></c:val></c:ser>"
        , "<c:axId val='1'/><c:axId val='2'/></c:barChart>"
        , "<c:catAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:crossAx val='2'/></c:catAx>"
        , "<c:valAx><c:axId val='2'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='l'/>"
        , "<c:numFmt formatCode='", bigFmt, "' sourceLinked='0'/><c:crossAx val='1'/></c:valAx>"
        , "</c:plotArea></c:chart>" ]
      (b2IrM, b2Notes) = parseXmlChart b2Xml
  check "B2: formatCode > 255 chars falls back to General at parse with note"
    (case b2IrM of
       Just ir ->
         let ser = head (plSeries (head (chPlots ir)))
             plLbl = plLabels (head (chPlots ir))
             vAx = head [ a | a <- chAxes ir, axKind a == AxValue ]
             res = renderChart nullTextKit ir w h
         in serFmt ser == "General"
            && dlFmt plLbl == "General"
            && axNumFmt vAx == "General"
            && elem "chart number format too long; using General" b2Notes
            && allFiniteCmds (orCmds res)
       Nothing -> False)

  -- B2b: formatChartNumber caps >255 chars, clamps digit placeholders to 30, linear multi-section split
  check "B2: formatChartNumber caps code length, clamps digit counts to 30, and splits sections linearly"
    (formatChartNumber (T.replicate 300 "0") 42 == "42"
     && formatChartNumber (T.replicate 300 ";") 42 == "42"
     && T.length (formatChartNumber (T.replicate 80 "0") 42) == 30
     && let dOut = formatChartNumber ("0." <> T.replicate 80 "0") 1.5 in T.isPrefixOf "1.5" dOut && T.length dOut <= 32
     && formatChartNumber "#,##0;(#,##0);\"zero\";@" 1234 == "1,234"
     && formatChartNumber "#,##0;(#,##0);\"zero\";@" (-56) == "(56)"
     && formatChartNumber "#,##0;(#,##0);\"zero\";@" 0 == "zero"
     && formatChartNumber "\"a;b\"0;\"c\\;d\"0" 7 == "a;b7")

  -- S1a: Multi-series linear placement accuracy across bar/line/area/pie/radar
  let mkSynChart pk nSer nPts =
        let vals s = [ Just (fromIntegral (((i + s) `mod` 50) + 1)) | i <- [0 .. nPts - 1] ]
            cats = CatsText [ T.pack ("C" ++ show i) | i <- [0 .. nPts - 1] ]
            sers = [ Series (T.pack ("S" ++ show s)) cats (vals s) [] Nothing Nothing
                            (Marker MkNone 5 Nothing Nothing) False [] [] [] 0 Nothing
                            T.empty T.empty s s
                   | s <- [0 .. nSer - 1] ]
            pl = Plot pk sers [] False 150 0 100
                      (DataLabels False False False False LpBestFit T.empty T.empty Nothing [])
        in ChartIR Nothing [pl] [] Nothing defaultRunProps (FillSolid (Color 1 1 1 1))
                   Nothing FillNone Nothing (thAccents defaultTheme) False BlanksGap
  check "S1: multi-series stacked/percent bar, line, area, and radar place accurately"
    (let cBarC = mkSynChart (PkBar BarColumn GrpClustered) 4 150
         cBarS = mkSynChart (PkBar BarColumn GrpStacked) 4 150
         cBarP = mkSynChart (PkBar BarColumn GrpPercent) 4 150
         cLinS = mkSynChart (PkLine GrpStacked) 4 150
         cLinP = mkSynChart (PkLine GrpPercent) 4 150
         cAreS = mkSynChart (PkArea GrpStacked) 4 150
         cRad  = mkSynChart (PkRadar RadarLines) 4 150
         lBarC = layoutChart nullTextKit cBarC w h
         lBarS = layoutChart nullTextKit cBarS w h
         lBarP = layoutChart nullTextKit cBarP w h
         lLinS = layoutChart nullTextKit cLinS w h
         lLinP = layoutChart nullTextKit cLinP w h
         lAreS = layoutChart nullTextKit cAreS w h
         lRad  = layoutChart nullTextKit cRad  w h
     in length (clBars lBarC) == 600
        && length (clBars lBarS) == 600
        && length (clBars lBarP) == 600
        && length (clPoints lLinS) == 600
        && length (clPoints lLinP) == 600
        && length (clPoints lAreS) == 600
        && length (clPoints lRad) == 600
        && all (\c -> allFiniteCmds (orCmds (renderChart nullTextKit c w h)))
               [cBarC, cBarS, cBarP, cLinS, cLinP, cAreS, cRad])

  -- S1b: Dense >1024-category series render via direct 0.5-pt envelope path cleanly & finitely
  check "S1: dense 8x2000 line/bar/area/radar charts render via direct dense envelope with finite Cmds"
    (let mkDense pk =
           let c0 = mkSynChart pk 8 2000
               -- Inject a gap in the middle of series 0 to exercise gap splitting
               pl0 = head (chPlots c0)
               s0 = head (plSeries pl0)
               vs' = take 500 (serVals s0) ++ [Nothing, Nothing] ++ drop 502 (serVals s0)
               pl' = pl0 { plSeries = s0 { serVals = vs' } : drop 1 (plSeries pl0) }
           in c0 { chPlots = [pl'] }
         charts = [ mkDense (PkLine GrpStandard)
                  , mkDense (PkLine GrpStacked)
                  , mkDense (PkBar BarColumn GrpClustered)
                  , mkDense (PkBar BarColumn GrpStacked)
                  , mkDense (PkArea GrpStandard)
                  , mkDense (PkArea GrpStacked)
                  , mkDense (PkRadar RadarLines) ]
     in all (\c -> let res = renderChart nullTextKit c w h
                   in not (null (orCmds res)) && allFiniteCmds (orCmds res)) charts)

  -- S3a: Oversized title, axis title, series name, categories (strCache & multiLvlStrCache), and separator
  let longStr = T.replicate 400 "A"
      longSep = T.replicate 60 "|"
      s3Xml = wrapChart $ T.concat
        [ "<c:chart>"
        , "<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>", longStr, "</a:t></a:r></a:p></c:rich></c:tx></c:title>"
        , "<c:plotArea><c:barChart><c:barDir val='col'/><c:grouping val='clustered'/>"
        , "<c:dLbls><c:separator>", longSep, "</c:separator><c:showVal val='1'/><c:showCatName val='1'/></c:dLbls>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>"
        , "<c:tx><c:v>", longStr, "</c:v></c:tx>"
        , strCacheXml [longStr, "Short"]
        , numCacheXml "val" [10, 20]
        , "</c:ser>"
        , "<c:ser><c:idx val='1'/><c:order val='1'/>"
        , "<c:tx><c:strRef><c:strCache><c:pt idx='0'><c:v>", longStr, "</c:v></c:pt></c:strCache></c:strRef></c:tx>"
        , "<c:cat><c:multiLvlStrRef><c:multiLvlStrCache><c:lvl><c:pt idx='0'><c:v>", longStr, "</c:v></c:pt></c:lvl></c:multiLvlStrCache></c:multiLvlStrRef></c:cat>"
        , numCacheXml "val" [15, 25]
        , "</c:ser>"
        , "<c:axId val='1'/><c:axId val='2'/></c:barChart>"
        , "<c:catAx><c:axId val='1'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='b'/><c:crossAx val='2'/>"
        , "<c:title><c:tx><c:v>", longStr, "</c:v></c:tx></c:title></c:catAx>"
        , "<c:valAx><c:axId val='2'/><c:scaling><c:orientation val='minMax'/></c:scaling><c:axPos val='l'/><c:crossAx val='1'/></c:valAx>"
        , "</c:plotArea></c:chart>" ]
      (s3IrM, s3Notes) = parseXmlChart s3Xml
      isTrunc256 t = T.length t == 256 && T.isSuffixOf "\x2026" t
  check "S3: oversized chart title, axis title, series name, categories, and separator truncate with ellipsis and note"
    (case s3IrM of
       Just ir -> case chPlots ir of
         (pl : _) -> case plSeries pl of
           [s0, s1] ->
             let titleTxt = case chTitle ir of Just ct -> snd (head (ctLines ct)); Nothing -> T.empty
                 cat0 = case serCats s0 of CatsText (c : _) -> c; _ -> T.empty
                 cat1 = case serCats s1 of CatsText (c : _) -> c; _ -> T.empty
                 axTitleTxt = case [ axTitle' | a <- chAxes ir, Just axTitle' <- [axTitle a] ] of
                   (ct : _) -> snd (head (ctLines ct))
                   []       -> T.empty
                 sep = dlSep (plLabels pl)
                 res = renderChart nullTextKit ir w h
             in isTrunc256 titleTxt
                && isTrunc256 axTitleTxt
                && isTrunc256 (serName s0)
                && isTrunc256 (serName s1)
                && isTrunc256 cat0
                && isTrunc256 cat1
                && T.length sep == 32 && T.isSuffixOf "\x2026" sep
                && elem "chart text truncated" s3Notes
                && allFiniteCmds (orCmds res)
           _ -> False
         [] -> False
       Nothing -> False)

  -- S3b: Per-chart data-label cap (500) and glyph budget (16384)
  let s3bSer = Series (T.replicate 200 "X") CatsNone
                      [ Just (fromIntegral i) | i <- [1 .. 600 :: Int] ]
                      [] Nothing Nothing (Marker MkNone 5 Nothing Nothing) False [] [] [] 0 Nothing
                      T.empty T.empty 0 0
      s3bPl = Plot (PkBar BarColumn GrpClustered) [s3bSer] [] False 150 0 100
                   (DataLabels True False True False LpOutsideEnd T.empty ", " Nothing [])
      s3bIr = ChartIR Nothing [s3bPl] [] Nothing defaultRunProps (FillSolid (Color 1 1 1 1))
                      Nothing FillNone Nothing (thAccents defaultTheme) False BlanksGap
      s3bLay = layoutChart nullTextKit s3bIr w h
      s3bRes = renderChart nullTextKit s3bIr w h
  check "S3: per-chart data-label cap (500) and glyph budget (16384) bound output and emit notes"
    (length (clLabels s3bLay) == 500
     && elem "chart data labels truncated" (clNotes s3bLay)
     && elem "chart data labels truncated" (orNotes s3bRes)
     && elem "chart text budget exceeded" (orNotes s3bRes)
     && allFiniteCmds (orCmds s3bRes))

  -- S6: Dropped chart features each emit one deduplicated note
  let s6Xml = wrapChart $ T.concat
        [ "<c:chart><c:plotArea><c:lineChart><c:grouping val='standard'/>"
        , "<c:ser><c:idx val='0'/><c:order val='0'/>"
        , strCacheXml ["A", "B", "C"], numCacheXml "val" [10, 20, 30]
        , "<c:trendline><c:trendlineType val='linear'/></c:trendline>"
        , "<c:errBars><c:errBarType val='both'/></c:errBars>"
        , "</c:ser>"
        , "<c:ser><c:idx val='1'/><c:order val='1'/>"
        , strCacheXml ["A", "B", "C"], numCacheXml "val" [15, 25, 35]
        , "<c:trendline><c:trendlineType val='linear'/></c:trendline>"
        , "<c:errBars><c:errBarType val='both'/></c:errBars>"
        , "</c:ser>"
        , "<c:dropLines/><c:hiLowLines/><c:upDownBars/><c:serLines/>"
        , "<c:axId val='1'/><c:axId val='2'/></c:lineChart>"
        , "<c:dTable/>"
        , stdAxesXml
        , "</c:plotArea></c:chart>" ]
      (s6IrM, s6Notes) = parseXmlChart s6Xml
      expectedS6 =
        [ "chart trendlines not shown"
        , "chart error bars not shown"
        , "chart data table not shown"
        , "chart up/down bars not shown"
        , "chart high-low lines not shown"
        , "chart drop lines not shown"
        , "chart series lines not shown"
        ]
  check "S6: dropped chart features (trendline, errBars, dTable, upDownBars, hiLowLines, dropLines, serLines) emit deduplicated notes"
    (isJust s6IrM
     && all (`elem` s6Notes) expectedS6
     && length s6Notes == length (nub s6Notes)
     && case s6IrM of Just ir -> allFiniteCmds (orCmds (renderChart nullTextKit ir w h)); Nothing -> False)

  -- NIT: Axis maximum headroom per Excel KB 214075
  let (lo1, hi1, st1, _, _, _) = autoScaleLinear True  False (Just 18)   (Just 58)    Nothing Nothing Nothing Nothing
      (lo2, hi2, st2, _, _, _) = autoScaleLinear False False (Just 18)   (Just 58)    Nothing Nothing Nothing Nothing
      (lo3, hi3, st3, _, _, _) = autoScaleLinear True  False (Just (-58)) (Just (-18)) Nothing Nothing Nothing Nothing
      (lo4, hi4, st4, _, _, _) = autoScaleLinear True  False (Just 0)    (Just 100)   Nothing Nothing Nothing Nothing
      (lo5, hi5, st5, _, _, _) = autoScaleLinear False False (Just 90)   (Just 100)   Nothing Nothing Nothing Nothing
      (lo6, hi6, st6, _, _, _) = autoScaleLinear True  True  (Just 0)    (Just 1)     Nothing Nothing Nothing Nothing
  check "NIT: autoScaleLinear adds 5% headroom per Excel KB 214075 (18..58 -> 0..70)"
    (approxEq 1e-6 lo1 0    && approxEq 1e-6 hi1 70   && approxEq 1e-6 st1 10
     && approxEq 1e-6 lo2 0 && approxEq 1e-6 hi2 70   && approxEq 1e-6 st2 10
     && approxEq 1e-6 lo3 (-70) && approxEq 1e-6 hi3 0 && approxEq 1e-6 st3 10
     && approxEq 1e-6 lo4 0 && approxEq 1e-6 hi4 120  && approxEq 1e-6 st4 20
     && approxEq 1e-6 lo5 88 && approxEq 1e-6 hi5 102 && approxEq 1e-6 st5 2
     && approxEq 1e-6 lo6 0 && approxEq 1e-6 hi6 1    && approxEq 1e-6 st6 0.2)

------------------------------------------------------------------------------
-- 5. Synthetic & hostile .docx corpus fixtures

fixtureCorpusTests :: (String -> Bool -> IO ()) -> IO ()
fixtureCorpusTests check = do
  mHome <- lookupEnv "HOME"
  let base = maybe "/nonexistent" (\h -> h </> ".cache" </> "cmedit-work" </> "p43" </> "docx") mHome
      w = ptsT 360; h = ptsT 228
      readChartFromDocx path = do
        exists <- doesFileExist path
        if not exists
          then pure Nothing
          else do
            bs <- BS.readFile path
            let res = do
                  eocd <- Z.findEocd bs 0
                  let cd = BS.take (fromIntegral (Z.ecCdSize eocd)) (BS.drop (fromIntegral (Z.ecCdOff eocd)) bs)
                  entries <- Z.parseCentral (Z.ecPrefix eocd) cd
                  ent <- maybe (Left "missing chart1.xml") Right (Z.findEntry "word/charts/chart1.xml" entries)
                  let loc = BS.drop (fromIntegral (Z.zeOffset ent)) bs
                  dOff <- Z.localDataOffset loc
                  let packed = BS.take (fromIntegral (Z.zePacked ent)) (BS.drop dOff loc)
                  Z.memberBytes ent packed
            pure (either (const Nothing) Just res)

  -- Synthetic fixtures (bar, line, pie)
  forFixture (base </> "fixtures" </> "t25_chart_bar.docx") readChartFromDocx $ \raw -> do
    let mIr = parseTree raw >>= \(el, _) -> fst (parseChart defaultEnv el)
    check "corpus: t25_chart_bar.docx parses 2 series x 4 bars, scales 0..70 (KB 214075), renders finite"
      (case mIr of
         Just ir ->
           let lay = layoutChart nullTextKit ir w h
               res = renderChart nullTextKit ir w h
               valAxes = [ ra | ra <- clAxes lay, axKind (raAxis ra) == AxValue ]
           in length (plSeries (head (chPlots ir))) == 2
              && length (clBars lay) == 8
              && length (clLegend lay) == 2
              && (case valAxes of
                    [va] -> approxEq 1e-6 (raMin va) 0 && approxEq 1e-6 (raMax va) 70 && approxEq 1e-6 (raMajorUnit va) 10
                    _    -> False)
              && allFiniteCmds (orCmds res)
         Nothing -> False)

  forFixture (base </> "fixtures" </> "t25_chart_line.docx") readChartFromDocx $ \raw -> do
    let mIr = parseTree raw >>= \(el, _) -> fst (parseChart defaultEnv el)
    check "corpus: t25_chart_line.docx parses 2 series x 4 points, scales 0..70 (KB 214075), renders finite"
      (case mIr of
         Just ir ->
           let lay = layoutChart nullTextKit ir w h
               res = renderChart nullTextKit ir w h
               valAxes = [ ra | ra <- clAxes lay, axKind (raAxis ra) == AxValue ]
           in length (plSeries (head (chPlots ir))) == 2
              && length (clPoints lay) == 8
              && all (\s -> mkSym (serMarker s) /= MkNone) (plSeries (head (chPlots ir)))
              && (case valAxes of
                    [va] -> approxEq 1e-6 (raMin va) 0 && approxEq 1e-6 (raMax va) 70 && approxEq 1e-6 (raMajorUnit va) 10
                    _    -> False)
              && allFiniteCmds (orCmds res)
         Nothing -> False)

  forFixture (base </> "fixtures" </> "t25_chart_pie.docx") readChartFromDocx $ \raw -> do
    let mIr = parseTree raw >>= \(el, _) -> fst (parseChart defaultEnv el)
    check "corpus: t25_chart_pie.docx parses 4 slices summing to 360 deg with labels inside plot"
      (case mIr of
         Just ir ->
           let lay = layoutChart nullTextKit ir w h
               res = renderChart nullTextKit ir w h
           in length (clSlices lay) == 4
              && approxEq 1e-6 (sum (map psSweepDeg (clSlices lay))) 360.0
              && length (clLabels lay) == 4
              && all (\l -> rectInside (plbBox l) (clPlotRect lay)) (clLabels lay)
              && allFiniteCmds (orCmds res)
         Nothing -> False)

  -- Hostile chart corpus fixtures
  let hostileNames =
        [ "h_chart_log_nonpos.docx"
        , "h_chart_majorunit_tiny.docx"
        , "h_chart_pie_allzero.docx"
        , "h_chart_ptcount_billion.docx" ]
  mapM_ (\nm ->
    forFixture (base </> "hostile" </> nm) readChartFromDocx $ \raw -> do
      let ok = case parseTree raw of
            Just (el, _) -> case parseChart defaultEnv el of
              (Just ir, _) ->
                let lay = layoutChart nullTextKit ir w h
                    res = renderChart nullTextKit ir w h
                in all (\ra -> length (raMajorTicks ra) <= maxChartTicks) (clAxes lay)
                   && allFiniteCmds (orCmds res)
              _ -> False
            Nothing -> False
      check ("corpus hostile: " ++ nm ++ " parses & renders safely") ok
    ) hostileNames
  where
    forFixture path loader action = do
      mRaw <- loader path
      case mRaw of
        Nothing  -> pure ()   -- Corpus absent on this host; self-contained tests above still run.
        Just raw -> action raw
