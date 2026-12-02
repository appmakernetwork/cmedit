{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns, OverloadedStrings #-}
-- | VML drawing parser for the graphical page view (plan 0043, workstream D):
-- @w:pict@, @w:object@, @v:shape@, @v:rect@, @v:roundrect@, @v:oval@,
-- @v:line@, @v:polyline@, @v:arc@, @v:group@, @v:textbox@, @v:imagedata@
-- (including OLE previews), and @v:textpath@ (WordArt watermarks).
--
-- Pure, total, and bounded: every loop and recursion is capped, every
-- retained 'Text' is 'T.copy'-detached, and external or missing image
-- relationships never become an 'ImageRef'.
module Cmedit.DocxVml
  ( VmlResult(..)
  , parseVmlWith
  , parseVmlPath
  , parseCssStyle
  , sptToPreset
  ) where

import Data.Char (digitToInt, isAlpha, isDigit, isHexDigit, isSpace, toLower)
import Data.List (foldl', sortOn)
import qualified Data.Map.Strict as M
import Data.Maybe (fromMaybe, isJust, mapMaybe)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.DocModel
import Cmedit.DocxPreset (maxPathCmds)
import Cmedit.Scene (Color(..), LineCap(..), LineJoin(..), Stop(..), black, white)
import Cmedit.XmlNs

------------------------------------------------------------------------------
-- Result & environment

-- | Parsed VML placement (mapped to @DocxDraw.VmlObject@ by "Cmedit.DocxDraw").
data VmlResult
  = VmlResInline !Twip64 !Twip64 !Object
  | VmlResFloat !FloatObj
  deriving (Eq, Show)

data VmlCtx = VmlCtx
  { vcRels      :: RelLookup
  , vcTextBox   :: Maybe Color -> Element -> Seq Block
  , vcBase      :: !RunProps
  , vcTemplates :: !(M.Map Text ShapeTemplate)
  }

data ShapeTemplate = ShapeTemplate
  { stSpt        :: !(Maybe Int)
  , stPath       :: !(Maybe Text)
  , stCoordOrig  :: !(Maybe (Int, Int))
  , stCoordSize  :: !(Maybe (Int, Int))
  , stAdj        :: !(Maybe Text)
  }

maxVmlShapes :: Int
maxVmlShapes = 512

maxCssProps :: Int
maxCssProps = 128

maxWordArtChars :: Int
maxWordArtChars = 1024

-- | VML default coordinate space is 1000×1000 (ECMA-376 Part 4 §19.1.2.19).
defaultVmlCoordSize :: Int
defaultVmlCoordSize = 1000

sanitizeCoordSize :: (Int, Int) -> (Int, Int)
sanitizeCoordSize (cw0, ch0) =
  ( if cw0 <= 0 then defaultVmlCoordSize else cw0
  , if ch0 <= 0 then defaultVmlCoordSize else ch0 )

------------------------------------------------------------------------------
-- Entry point

-- | Parse a @w:pict@, @w:object@, or standalone VML shape element.
parseVmlWith
  :: RelLookup
  -> (Maybe Color -> Element -> Seq Block)
  -> Theme
  -> RunProps
  -> Element
  -> (Maybe VmlResult, [String])
parseVmlWith rels mkTxbx _theme baseRp el
  | elIs NsW "pict" el   = parseContainer ctx False el
  | elIs NsW "object" el = parseContainer ctx True el
  | isVmlVisual el       = parseTopShape ctx el
  | otherwise            = (Nothing, [])
  where
    templates = collectTemplates el
    ctx = VmlCtx rels mkTxbx baseRp templates

collectTemplates :: Element -> M.Map Text ShapeTemplate
collectTemplates root =
  M.fromList
    [ (T.copy tid, mkTpl c)
    | c <- childElems root
    , elIs NsV "shapetype" c
    , Just tid <- [ownAttr "id" c]
    ]
  where
    mkTpl c = ShapeTemplate
      { stSpt       = attr NsO "spt" c >>= readInt
      , stPath      = ownAttr "path" c `orElse` (child NsV "path" c >>= ownAttr "v")
      , stCoordOrig = ownAttr "coordorigin" c >>= parseIntPair
      , stCoordSize = ownAttr "coordsize" c >>= parseIntPair
      , stAdj       = ownAttr "adj" c
      }

parseContainer :: VmlCtx -> Bool -> Element -> (Maybe VmlResult, [String])
parseContainer ctx isOle el =
  let visuals = [ c | c <- childElems el, isVmlVisual c ]
      multiNote = if length visuals > 1
                    then ["VML container has multiple shapes; showing first"]
                    else []
  in case visuals of
       [] ->
         if isOle
           then (Nothing, ["OLE object has no preview image"])
           else (Nothing, [])
       (v0 : rest) -> goFirst (v0 : rest) multiNote
  where
    goFirst [] notes =
      if isOle
        then (Nothing, notes ++ ["OLE object has no preview image"])
        else (Nothing, notes)
    goFirst (c : cs) notes =
      case parseTopShape ctx c of
        (Just r, ns) -> (Just r, notes ++ ns)
        (Nothing, ns) -> goFirst cs (notes ++ ns)

isVmlVisual :: Element -> Bool
isVmlVisual e =
  elNs e == NsV && elLocal e `elem`
    ["shape", "rect", "roundrect", "oval", "line", "polyline", "group", "arc"]

------------------------------------------------------------------------------
-- Top-level shape -> VmlResult (inline or float)

parseTopShape :: VmlCtx -> Element -> (Maybe VmlResult, [String])
parseTopShape ctx el =
  let css = parseCssStyle (fromMaybe T.empty (ownAttr "style" el))
  in if M.lookup "visibility" css == Just "hidden"
       then (Nothing, [])
       else
         let isFloat = M.lookup "position" css == Just "absolute"
             (mSh, bareImg, boxW, boxH, notes) = parseShapeNode ctx 0 False css el
         in case mSh of
              Nothing -> (Nothing, notes)
              Just sh ->
                let w = max 0 boxW
                    h = max 0 boxH
                    obj = case bareImg of
                            Just ref | not isFloat -> ObjImage ref
                            _ ->
                              -- Shift top-level shape to origin (0,0) inside the Drawing box
                              let xf0 = shXfrm sh
                                  sh0 = sh { shXfrm = xf0 { xfX = 0, xfY = 0 } }
                              in ObjDrawing (Drawing w h [sh0])
                in if isFloat
                     then (Just (VmlResFloat (buildVmlFloat css el w h obj)), notes)
                     else (Just (VmlResInline w h obj), notes)

buildVmlFloat :: M.Map Text Text -> Element -> Twip64 -> Twip64 -> Object -> FloatObj
buildVmlFloat css el w h obj =
  let wrapEl = child NsW10 "wrap" el
      wrapSide = case wrapEl >>= ownAttr "side" of
                   Just s -> case T.toLower (T.strip s) of
                               "left"    -> WsLeft
                               "right"   -> WsRight
                               "largest" -> WsLargest
                               _         -> WsBoth
                   Nothing -> WsBoth
      wrap = case wrapEl >>= ownAttr "type" of
               Just t -> case T.toLower (T.strip t) of
                           "square"       -> WrapSquare wrapSide
                           "tight"        -> WrapTight wrapSide
                           "through"      -> WrapThrough wrapSide
                           "topandbottom" -> WrapTopBottom
                           _              -> WrapNone
               Nothing -> WrapNone
      hRel = parseHRel (M.lookup "mso-position-horizontal-relative" css
                        `orElse` (wrapEl >>= ownAttr "anchorx"))
      vRel = parseVRel (M.lookup "mso-position-vertical-relative" css
                        `orElse` (wrapEl >>= ownAttr "anchory"))
      xOff = fromMaybe 0 (lookupCssLen "margin-left" css `orElse` lookupCssLen "left" css)
      yOff = fromMaybe 0 (lookupCssLen "margin-top" css `orElse` lookupCssLen "top" css)
      hPlace = case M.lookup "mso-position-horizontal" css of
                 Just "left"    -> FpAlign FaStart
                 Just "center"  -> FpAlign FaCenter
                 Just "right"   -> FpAlign FaEnd
                 Just "inside"  -> FpAlign FaInside
                 Just "outside" -> FpAlign FaOutside
                 _              -> FpOffset xOff
      vPlace = case M.lookup "mso-position-vertical" css of
                 Just "top"     -> FpAlign FaStart
                 Just "center"  -> FpAlign FaCenter
                 Just "bottom"  -> FpAlign FaEnd
                 Just "inside"  -> FpAlign FaInside
                 Just "outside" -> FpAlign FaOutside
                 _              -> FpOffset yOff
      zIdx = fromMaybe 0 (M.lookup "z-index" css >>= readInt)
      behind = zIdx < 0
      dL = max 0 (fromMaybe (ptsT 9) (lookupCssLen "mso-wrap-distance-left" css))
      dR = max 0 (fromMaybe (ptsT 9) (lookupCssLen "mso-wrap-distance-right" css))
      dT = max 0 (fromMaybe 0 (lookupCssLen "mso-wrap-distance-top" css))
      dB = max 0 (fromMaybe 0 (lookupCssLen "mso-wrap-distance-bottom" css))
  in FloatObj
       { foPosH = FloatPos hRel hPlace
       , foPosV = FloatPos vRel vPlace
       , foW = w, foH = h
       , foDistT = dT, foDistB = dB, foDistL = dL, foDistR = dR
       , foWrap = wrap
       , foBehind = behind
       , foZ = zIdx
       , foLayoutInCell = True
       , foAllowOverlap = True
       , foObject = obj
       }
  where
    parseHRel mt = case fmap (T.toLower . T.strip) mt of
      Just "page"             -> RelPage
      Just "margin"           -> RelMargin
      Just "column"           -> RelColumn
      Just "text"             -> RelColumn
      Just "char"             -> RelCharacter
      Just "left-margin-area" -> RelLeftMargin
      Just "right-margin-area" -> RelRightMargin
      Just "inner-margin-area" -> RelInsideMargin
      Just "outer-margin-area" -> RelOutsideMargin
      _                       -> RelColumn
    parseVRel mt = case fmap (T.toLower . T.strip) mt of
      Just "page"               -> RelPage
      Just "margin"             -> RelMargin
      Just "paragraph"          -> RelParagraph
      Just "text"               -> RelParagraph
      Just "line"               -> RelLine
      Just "top-margin-area"    -> RelTopMargin
      Just "bottom-margin-area" -> RelBottomMargin
      Just "inner-margin-area"  -> RelInsideMargin
      Just "outer-margin-area"  -> RelOutsideMargin
      _                         -> RelParagraph

------------------------------------------------------------------------------
-- Recursive shape parsing

-- Returns: (Maybe Shape, Maybe bareImageRef, boxW, boxH, notes)
parseShapeNode
  :: VmlCtx
  -> Int          -- ^ nesting depth
  -> Bool         -- ^ inside a v:group (bare CSS numbers are in parent coord units)
  -> M.Map Text Text
  -> Element
  -> (Maybe Shape, Maybe ImageRef, Twip64, Twip64, [String])
parseShapeNode ctx depth inGroup css el
  | depth >= maxShapeNestDepth =
      (Nothing, Nothing, 0, 0, ["VML shape nesting depth cap reached"])
  | elIs NsV "group" el = parseVmlGroup ctx depth inGroup css el
  | elIs NsV "line" el  = parseVmlLine ctx inGroup css el
  | elIs NsV "polyline" el = parseVmlPolyline ctx inGroup css el
  | otherwise = parseVmlStandardShape ctx inGroup css el

parseVmlGroup
  :: VmlCtx -> Int -> Bool -> M.Map Text Text -> Element
  -> (Maybe Shape, Maybe ImageRef, Twip64, Twip64, [String])
parseVmlGroup ctx depth inGroup css el =
  let (x, y, w, h) = readShapeBox inGroup css
      (rot, fh, fv) = readTransform css
      (ox, oy) = fromMaybe (0, 0) (ownAttr "coordorigin" el >>= parseIntPair)
      (cw, ch) = sanitizeCoordSize $ fromMaybe (defaultVmlCoordSize, defaultVmlCoordSize) (ownAttr "coordsize" el >>= parseIntPair)
      -- Store group child coordinate units as Twip64 (1:1 scaled by renderDrawing!)
      chXf = Xfrm (fromIntegral ox) (fromIntegral oy)
                  (fromIntegral (max 0 cw)) (fromIntegral (max 0 ch))
                  0 False False
      rawKids = take maxVmlShapes [ c | c <- childElems el, isVmlVisual c ]
      truncNote = if length [ c | c <- childElems el, isVmlVisual c ] > maxVmlShapes
                    then ["VML group child count capped"] else []
      parseKid c =
        let cCss = parseCssStyle (fromMaybe T.empty (ownAttr "style" c))
            (mSh, _, _, _, cns) = parseShapeNode ctx (depth + 1) True cCss c
        in (mSh, cns)
      kidResults = map parseKid rawKids
      kids = [ s | (Just s, _) <- kidResults ]
      kidNotes = concatMap snd kidResults
      xf = Xfrm x y w h rot fh fv
  in (Just (Shape xf (SkGroup chXf kids)), Nothing, w, h, truncNote ++ kidNotes)

parseVmlLine
  :: VmlCtx -> Bool -> M.Map Text Text -> Element
  -> (Maybe Shape, Maybe ImageRef, Twip64, Twip64, [String])
parseVmlLine ctx inGroup css el =
  let (x1, y1) = fromMaybe (0, 0) (ownAttr "from" el >>= parseCoordPair inGroup)
      (x2, y2) = fromMaybe (ptsT 72, 0) (ownAttr "to" el >>= parseCoordPair inGroup)
      bx = min x1 x2
      by = min y1 y2
      bw = abs (x2 - x1)
      bh = abs (y2 - y1)
      (rot, fh0, fv0) = readTransform css
      fh = if x2 < x1 then not fh0 else fh0
      fv = if y2 < y1 then not fv0 else fv0
      (sty, notes) = parseVmlStyle ctx True el
      xf = Xfrm bx by bw bh rot fh fv
  in (Just (Shape xf (SkGeom (GeomPreset "line" []) sty Nothing)), Nothing, bw, bh, notes)

parseVmlPolyline
  :: VmlCtx -> Bool -> M.Map Text Text -> Element
  -> (Maybe Shape, Maybe ImageRef, Twip64, Twip64, [String])
parseVmlPolyline ctx inGroup css el =
  let pts = parsePointList inGroup (fromMaybe T.empty (ownAttr "points" el))
  in case pts of
       [] -> (Nothing, Nothing, 0, 0, [])
       _  ->
         let xs = map fst pts
             ys = map snd pts
             minX = minimum xs; maxX = maximum xs
             minY = minimum ys; maxY = maximum ys
             bw = max 0 (maxX - minX)
             bh = max 0 (maxY - minY)
             -- Scale points into 21600x21600 CustPath (or literal points)
             cw = 21600 :: Int
             ch = 21600 :: Int
             toG lo span' v
               | span' <= 0 = 0
               | otherwise = fromIntegral (mulDivT (v - lo) (fromIntegral cw) span')
             gpts = [ GeomPt (GvLit (toG minX bw px)) (GvLit (toG minY bh py))
                    | (px, py) <- take maxPathCmds pts ]
             cmds = case gpts of
                      (p0 : ps) -> PcMove p0 : map PcLine ps
                      []        -> []
             (sty, notes) = parseVmlStyle ctx True el
             (rot, fh, fv) = readTransform css
             xf = Xfrm minX minY bw bh rot fh fv
             geom = GeomCustom [] [] [CustPath cw ch (styFill sty /= FillNone) (isJust (styLine sty)) cmds]
         in (Just (Shape xf (SkGeom geom sty Nothing)), Nothing, bw, bh, notes)

parseVmlStandardShape
  :: VmlCtx -> Bool -> M.Map Text Text -> Element
  -> (Maybe Shape, Maybe ImageRef, Twip64, Twip64, [String])
parseVmlStandardShape ctx inGroup css el =
  let (x, y, w, h) = readShapeBox inGroup css
      (rot, fh, fv) = readTransform css
      xf = Xfrm x y w h rot fh fv
      isOpenDefault = elIs NsV "arc" el
      (sty, styNotes) = parseVmlStyle ctx isOpenDefault el
  in case child NsV "textpath" el of
       Just tpEl ->
         let rawStr = fromMaybe T.empty (ownAttr "string" tpEl)
             (str, waNotes) =
               if T.compareLength rawStr maxWordArtChars == GT
                 then (T.copy (T.take maxWordArtChars rawStr), ["WordArt text truncated"])
                 else (T.copy rawStr, [])
             tpCss = parseCssStyle (fromMaybe T.empty (ownAttr "style" tpEl))
             rp = applyTextPathStyle (vcBase ctx) tpCss sty
         in (Just (Shape xf (SkWordArt str rp sty)), Nothing, w, h, styNotes ++ waNotes)
       Nothing ->
         case child NsV "imagedata" el of
           Just imgEl ->
             let (mRef, imgNotes) = parseVmlImageData ctx el imgEl
                 plainImg = rot == 0 && not fh && not fv && styLine sty == Nothing
                            && child NsV "textbox" el == Nothing
             in case mRef of
                  Just ref ->
                    let sh = Shape xf (SkPicture ref sty)
                    in (Just sh, if plainImg then Just ref else Nothing, w, h, styNotes ++ imgNotes)
                  Nothing ->
                    let lbl = fromMaybe "Picture" (imagePlaceholderLabel imgNotes)
                        sh = Shape xf (SkObject (ObjPlaceholder lbl))
                    in (Just sh, Nothing, w, h, styNotes ++ imgNotes)
           Nothing ->
             let (geom, gNotes) = resolveVmlGeom ctx el
                 (mTb, tbNotes) = parseVmlTextBox ctx el
                 sh = Shape xf (SkGeom geom sty mTb)
             in (Just sh, Nothing, w, h, styNotes ++ gNotes ++ tbNotes)

imagePlaceholderLabel :: [String] -> Maybe Text
imagePlaceholderLabel ns
  | any ("EMF" `isInfixOfStr`) ns = Just "EMF picture"
  | any ("WMF" `isInfixOfStr`) ns = Just "WMF picture"
  | otherwise = Nothing
  where
    isInfixOfStr needle hay = T.isInfixOf (T.pack needle) (T.pack hay)

------------------------------------------------------------------------------
-- WordArt (v:textpath) styling

applyTextPathStyle :: RunProps -> M.Map Text Text -> ShapeStyle -> RunProps
applyTextPathStyle base css sty =
  let fam = case M.lookup "font-family" css of
              Just f  -> let f' = T.copy (stripQuotes (T.strip f))
                         in if T.null f' then rpFonts base
                            else RunFonts f' f' f' f' HintDefault
              Nothing -> rpFonts base
      szHp = case M.lookup "font-size" css >>= parseCssLength of
               Just t  -> max 2 (min 3276 (fromIntegral ((t + 320) `div` 640)))
               Nothing -> rpSizeHp base
      bold = case M.lookup "font-weight" css of
               Just w -> T.toLower w == "bold" || fromMaybe 400 (readInt w) >= 600
               Nothing -> rpBold base
      ital = case M.lookup "font-style" css of
               Just s -> T.toLower s == "italic" || T.toLower s == "oblique"
               Nothing -> rpItalic base
      col = case styFill sty of
              FillSolid c -> Just c
              FillGradient _ (Stop _ c : _) -> Just c
              _ -> rpColor base
  in base { rpFonts = fam, rpSizeHp = szHp, rpBold = bold, rpItalic = ital, rpColor = col }
  where
    stripQuotes t =
      let t1 = fromMaybe t (T.stripPrefix "\"" t >>= T.stripSuffix "\"")
      in fromMaybe t1 (T.stripPrefix "'" t1 >>= T.stripSuffix "'")

------------------------------------------------------------------------------
-- v:imagedata (including OLE previews)

parseVmlImageData :: VmlCtx -> Element -> Element -> (Maybe ImageRef, [String])
parseVmlImageData ctx shapeEl imgEl =
  let mRid = attr NsR "id" imgEl `orElse` attr NsO "relid" imgEl `orElse` ownAttr "relid" imgEl
  in case mRid of
       Nothing -> (Nothing, ["VML imagedata missing relationship id"])
       Just rid ->
         case vcRels ctx rid of
           RelPart part _ ->
             let low = T.toLower part
             in if T.isSuffixOf ".emf" low
                  then (Nothing, ["EMF picture not supported"])
                  else if T.isSuffixOf ".wmf" low
                    then (Nothing, ["WMF picture not supported"])
                    else
                      let cr = Crop
                            (readVmlFrac100k (ownAttr "cropleft" imgEl))
                            (readVmlFrac100k (ownAttr "croptop" imgEl))
                            (readVmlFrac100k (ownAttr "cropright" imgEl))
                            (readVmlFrac100k (ownAttr "cropbottom" imgEl))
                          op = case child NsV "fill" shapeEl >>= ownAttr "opacity" of
                                 Just t  -> max 0 (min 100000 (readVmlFrac100k (Just t)))
                                 Nothing -> 100000
                          ref = ImageRef (T.copy part) Nothing ImgRaster cr op
                      in (Just ref, [])
           RelExternal _ -> (Nothing, ["external VML image not loaded"])
           RelMissing    -> (Nothing, ["missing VML image relationship"])

-- Parse VML fraction (e.g. "0.25", "25%", "16384f") into 100000ths.
readVmlFrac100k :: Maybe Text -> Int
readVmlFrac100k Nothing = 0
readVmlFrac100k (Just t0) =
  let t = T.strip t0
  in case T.stripSuffix "f" t of
       Just n  -> maybe 0 (\d -> clamp100k (round (d * 100000.0 / 65536.0))) (readDouble n)
       Nothing -> case T.stripSuffix "%" t of
         Just p  -> maybe 0 (\d -> clamp100k (round (d * 1000.0))) (readDouble p)
         Nothing -> maybe 0 (\d -> clamp100k (round (d * 100000.0))) (readDouble t)
  where
    clamp100k = max (-100000) . min 100000

------------------------------------------------------------------------------
-- Geometry resolution (v:rect, v:roundrect, v:oval, v:arc, v:shape + o:spt)

resolveVmlGeom :: VmlCtx -> Element -> (ShapeGeom, [String])
resolveVmlGeom ctx el
  | elIs NsV "rect" el = (GeomPreset "rect" [], [])
  | elIs NsV "oval" el = (GeomPreset "ellipse" [], [])
  | elIs NsV "roundrect" el =
      let arcFrac = case ownAttr "arcsize" el of
                      Nothing -> 0.2
                      Just t  -> fromIntegral (readVmlFrac100k (Just t)) / 100000.0
          adj = max 0 (min 50000 (round (arcFrac * 50000.0)))
      in (GeomPreset "roundRect" [("adj", adj)], [])
  | elIs NsV "arc" el =
      let sDeg = fromMaybe 0 (ownAttr "startangle" el >>= readDouble)
          eDeg = fromMaybe 90 (ownAttr "endangle" el >>= readDouble)
          -- VML angles: 0 = 12 o'clock clockwise; OOXML: 0 = 3 o'clock clockwise
          toOoxml d = let d' = d - 90.0
                          m = d' - 360.0 * fromIntegral (floor (d' / 360.0) :: Int)
                      in round (m * 60000.0) :: Int
      in (GeomPreset "arc" [("adj1", toOoxml sDeg), ("adj2", toOoxml eDeg)], [])
  | otherwise = resolveVmlShapeGeom ctx el

resolveVmlShapeGeom :: VmlCtx -> Element -> (ShapeGeom, [String])
resolveVmlShapeGeom ctx el =
  let typeRef = ownAttr "type" el >>= \t ->
                  let t' = T.strip t
                  in Just (fromMaybe t' (T.stripPrefix "#" t'))
      mTpl = typeRef >>= \tid -> M.lookup tid (vcTemplates ctx)
      mPathTxt = ownAttr "path" el
                 `orElse` (child NsV "path" el >>= ownAttr "v")
                 `orElse` (mTpl >>= stPath)
      mSpt = (attr NsO "spt" el >>= readInt)
             `orElse` (mTpl >>= stSpt)
             `orElse` (typeRef >>= extractSptFromTypeId)
      orig = fromMaybe (0, 0) ((ownAttr "coordorigin" el >>= parseIntPair) `orElse` (mTpl >>= stCoordOrig))
      csize = sanitizeCoordSize $ fromMaybe (defaultVmlCoordSize, defaultVmlCoordSize) ((ownAttr "coordsize" el >>= parseIntPair) `orElse` (mTpl >>= stCoordSize))
  in case mPathTxt of
       Just ptxt | not (T.null (T.strip ptxt)) ->
         let formulas = evalVmlFormulas el (fromMaybe T.empty (ownAttr "adj" el `orElse` (mTpl >>= stAdj)))
             paths = parseVmlPath orig csize formulas ptxt
         in if null paths
              then fallbackSpt mSpt
              else (GeomCustom [] [] paths, [])
       _ -> fallbackSpt mSpt
  where
    fallbackSpt mSpt =
      case mSpt >>= sptToPreset of
        Just prst -> (GeomPreset prst [], [])
        Nothing   -> (GeomPreset "rect" [], [])

-- Extract trailing integer from VML built-in shapetype IDs like "_x0000_t202".
extractSptFromTypeId :: Text -> Maybe Int
extractSptFromTypeId tid =
  case T.breakOn "_t" tid of
    (_, rest) | Just num <- T.stripPrefix "_t" rest -> readInt num
    _ -> Nothing

-- | Built-in VML / Escher @o:spt@ shape-type number to DrawingML preset name.
sptToPreset :: Int -> Maybe Text
sptToPreset n = M.lookup n sptTable

sptTable :: M.Map Int Text
sptTable = M.fromList
  [ (1,   "rect")
  , (2,   "roundRect")
  , (3,   "ellipse")
  , (4,   "diamond")
  , (5,   "triangle")
  , (6,   "rtTriangle")
  , (7,   "parallelogram")
  , (8,   "trapezoid")
  , (9,   "hexagon")
  , (10,  "octagon")
  , (11,  "plus")
  , (12,  "star5")
  , (13,  "rightArrow")
  , (15,  "homePlate")
  , (16,  "cube")
  , (19,  "arc")
  , (20,  "line")
  , (21,  "plaque")
  , (22,  "can")
  , (23,  "donut")
  , (32,  "straightConnector1")
  , (33,  "bentConnector2")
  , (34,  "bentConnector3")
  , (35,  "bentConnector4")
  , (36,  "bentConnector5")
  , (37,  "curvedConnector2")
  , (38,  "curvedConnector3")
  , (39,  "curvedConnector4")
  , (40,  "curvedConnector5")
  , (55,  "chevron")
  , (56,  "pentagon")
  , (57,  "noSmoking")
  , (58,  "star8")
  , (59,  "star16")
  , (60,  "star32")
  , (61,  "wedgeRectCallout")
  , (62,  "wedgeRoundRectCallout")
  , (63,  "wedgeEllipseCallout")
  , (64,  "wave")
  , (65,  "foldedCorner")
  , (66,  "leftArrow")
  , (67,  "downArrow")
  , (68,  "upArrow")
  , (69,  "leftRightArrow")
  , (70,  "upDownArrow")
  , (73,  "lightningBolt")
  , (74,  "heart")
  , (75,  "rect")              -- PictureFrame
  , (76,  "quadArrow")
  , (84,  "bevel")
  , (87,  "leftBracket")
  , (88,  "rightBracket")
  , (89,  "leftBrace")
  , (90,  "rightBrace")
  , (91,  "bentArrow")
  , (92,  "star24")
  , (93,  "stripedRightArrow")
  , (94,  "notchedRightArrow")
  , (95,  "blockArc")
  , (96,  "smileyFace")
  , (102, "curvedRightArrow")
  , (103, "curvedLeftArrow")
  , (104, "curvedUpArrow")
  , (105, "curvedDownArrow")
  , (106, "cloudCallout")
  , (107, "ribbon")
  , (108, "ribbon2")
  , (109, "flowChartProcess")
  , (110, "flowChartDecision")
  , (111, "flowChartInputOutput")
  , (112, "flowChartPredefinedProcess")
  , (113, "flowChartInternalStorage")
  , (114, "flowChartDocument")
  , (115, "flowChartMultidocument")
  , (116, "flowChartTerminator")
  , (117, "flowChartPreparation")
  , (118, "flowChartManualInput")
  , (119, "flowChartManualOperation")
  , (120, "flowChartConnector")
  , (121, "flowChartPunchedCard")
  , (123, "flowChartSummingJunction")
  , (124, "flowChartOr")
  , (125, "flowChartCollate")
  , (126, "flowChartSort")
  , (127, "flowChartExtract")
  , (128, "flowChartMerge")
  , (130, "flowChartDelay")
  , (132, "flowChartMagneticDisk")
  , (134, "flowChartDisplay")
  , (136, "rect")              -- TextPlainText (WordArt)
  , (176, "flowChartOffpageConnector")
  , (177, "flowChartAlternateProcess")
  , (183, "sun")
  , (184, "moon")
  , (185, "bracketPair")
  , (186, "bracePair")
  , (187, "star4")
  , (188, "doubleWave")
  , (189, "borderCallout1")
  , (190, "borderCallout2")
  , (191, "borderCallout3")
  , (192, "callout1")
  , (193, "callout2")
  , (202, "rect")              -- TextBox
  ]

------------------------------------------------------------------------------
-- VML formulas (<v:formulas><v:f eqn="..."/></v:formulas>)

evalVmlFormulas :: Element -> Text -> M.Map Int Int
evalVmlFormulas el adjTxt =
  let adjs = mapMaybe readInt (T.split (== ',') adjTxt)
      adjMap = M.fromList (zip [0 ..] adjs)
      fEls = case child NsV "formulas" el of
               Nothing -> []
               Just fs -> take 128 [ f | f <- childElems fs, elIs NsV "f" f ]
      step (!m, !idx) fEl =
        let eqn = fromMaybe T.empty (ownAttr "eqn" fEl)
            val = evalOneEqn adjMap m eqn
        in (M.insert idx val m, idx + 1)
  in fst (foldl' step (M.empty, 0) fEls)

evalOneEqn :: M.Map Int Int -> M.Map Int Int -> Text -> Int
evalOneEqn adjs fs eqn =
  case T.words eqn of
    ("val"  : a : _)         -> arg a
    ("sum"  : a : b : c : _) -> arg a + arg b - arg c
    ("prod" : a : b : c : _) -> sdiv (fromIntegral (arg a) * fromIntegral (arg b)) (fromIntegral (arg c))
    ("mid"  : a : b : _)     -> (arg a + arg b) `div` 2
    ("abs"  : a : _)         -> abs (arg a)
    ("min"  : a : b : _)     -> min (arg a) (arg b)
    ("max"  : a : b : _)     -> max (arg a) (arg b)
    ("if"   : a : b : c : _) -> if arg a > 0 then arg b else arg c
    ("sqrt" : a : _)         -> let x = arg a in if x <= 0 then 0 else round (sqrt (fromIntegral x :: Double))
    _                        -> 0
  where
    arg t = case T.uncons t of
      Just ('@', r) -> maybe 0 (\i -> M.findWithDefault 0 i fs) (readInt r)
      Just ('#', r) -> maybe 0 (\i -> M.findWithDefault 0 i adjs) (readInt r)
      _             -> fromMaybe 0 (readInt t)
    sdiv :: Integer -> Integer -> Int
    sdiv _ 0 = 0
    sdiv n d = fromIntegral (max (-1000000000) (min 1000000000 (n `div` d)))

------------------------------------------------------------------------------
-- VML path syntax parser

-- | Parse a VML path string (@m0,0 l21600,0 21600,21600 0,21600 x e@)
-- into 'CustPath's normalised to @[0..cw] × [0..ch]@.
parseVmlPath :: (Int, Int) -> (Int, Int) -> M.Map Int Int -> Text -> [CustPath]
parseVmlPath (ox, oy) csize0 formulas ptxt =
  let (cw, ch) = sanitizeCoordSize csize0
      toks = tokenizeVmlPath formulas ptxt
  in runVmlTokens ox oy cw ch toks

data VmlTok = VtCmd !Text | VtNum !Int
  deriving (Eq, Show)

tokenizeVmlPath :: M.Map Int Int -> Text -> [VmlTok]
tokenizeVmlPath formulas = go 0
  where
    go !n t
      | n >= maxPathCmds * 4 = []
      | T.null t = []
      | otherwise =
          let t1 = T.dropWhile (\c -> isSpace c || c == ',') t
          in case T.uncons t1 of
               Nothing -> []
               Just ('@', r) ->
                 let (digs, rest) = T.span isDigit r
                     v = maybe 0 (\i -> M.findWithDefault 0 i formulas) (readInt digs)
                 in VtNum v : go (n + 1) rest
               Just (c, r)
                 | c == '-' || c == '+' || isDigit c ->
                     let (digs, rest) = T.span isDigit r
                         numTxt = T.cons c digs
                         v = fromMaybe 0 (readInt numTxt)
                     in VtNum v : go (n + 1) rest
                 | isAlpha c ->
                     -- VML commands are 1 or 2 letters: ae, al, at, ar, wa, wr, qb, qx, qy, nf, ns, m, l, c, x, e, t, r, v
                     let two = T.take 2 t1
                         isTwo = two `elem` ["ae","al","at","ar","wa","wr","qb","qx","qy","nf","ns","ha","hb"]
                     in if isTwo
                          then VtCmd two : go (n + 1) (T.drop 2 t1)
                          else VtCmd (T.singleton c) : go (n + 1) r
                 | otherwise -> go (n + 1) r

runVmlTokens :: Int -> Int -> Int -> Int -> [VmlTok] -> [CustPath]
runVmlTokens ox oy cw ch = finish . go (0, 0) (0, 0) True True [] [] 0
  where
    mkPt x y = GeomPt (GvLit (x - ox)) (GvLit (y - oy))

    finish (_, _, filled, stroked, cur, acc) =
      let acc' = if null cur then acc else CustPath cw ch filled stroked (reverse cur) : acc
      in reverse acc'

    takeNums :: Int -> [VmlTok] -> Maybe ([Int], [VmlTok])
    takeNums 0 ts = Just ([], ts)
    takeNums k (VtNum v : ts) = fmap (\(vs, r) -> (v : vs, r)) (takeNums (k - 1) ts)
    takeNums _ _ = Nothing

    go !curPt !stPt !filled !stroked !cmds !acc _ [] =
      (curPt, stPt, filled, stroked, cmds, acc)
    go !curPt !stPt !filled !stroked !cmds !acc !cnt (tok : rest)
      | cnt >= maxPathCmds = (curPt, stPt, filled, stroked, cmds, acc)
      | otherwise = case tok of
          VtNum _ -> go curPt stPt filled stroked cmds acc cnt rest
          VtCmd cmd -> case cmd of
            "m" -> case takeNums 2 rest of
              Just ([x, y], r) ->
                go (x, y) (x, y) filled stroked (PcMove (mkPt x y) : cmds) acc (cnt + 1) r
              _ -> go curPt stPt filled stroked cmds acc (cnt + 1) rest
            "t" -> case takeNums 2 rest of
              Just ([dx, dy], r) ->
                let (cx, cy) = curPt; nx = cx + dx; ny = cy + dy
                in go (nx, ny) (nx, ny) filled stroked (PcMove (mkPt nx ny) : cmds) acc (cnt + 1) r
              _ -> go curPt stPt filled stroked cmds acc (cnt + 1) rest
            "l" -> consumePairs False curPt stPt filled stroked cmds acc cnt rest
            "r" -> consumePairs True  curPt stPt filled stroked cmds acc cnt rest
            "c" -> consumeCubics False curPt stPt filled stroked cmds acc cnt rest
            "v" -> consumeCubics True  curPt stPt filled stroked cmds acc cnt rest
            "qb" -> consumeQuadBezier curPt stPt filled stroked cmds acc cnt rest
            "qx" -> case takeNums 2 rest of
              Just ([x, y], r) ->
                let (_, cy) = curPt
                    c1 = mkPt x cy
                    end = mkPt x y
                in go (x, y) stPt filled stroked (PcQuad c1 end : cmds) acc (cnt + 1) r
              _ -> go curPt stPt filled stroked cmds acc (cnt + 1) rest
            "qy" -> case takeNums 2 rest of
              Just ([x, y], r) ->
                let (cx, _) = curPt
                    c1 = mkPt cx y
                    end = mkPt x y
                in go (x, y) stPt filled stroked (PcQuad c1 end : cmds) acc (cnt + 1) r
              _ -> go curPt stPt filled stroked cmds acc (cnt + 1) rest
            "ae" -> consumeAngleEllipse False curPt stPt filled stroked cmds acc cnt rest
            "al" -> consumeAngleEllipse True  curPt stPt filled stroked cmds acc cnt rest
            "at" -> consumeBoxArc False False curPt stPt filled stroked cmds acc cnt rest
            "ar" -> consumeBoxArc True  False curPt stPt filled stroked cmds acc cnt rest
            "wa" -> consumeBoxArc False True  curPt stPt filled stroked cmds acc cnt rest
            "wr" -> consumeBoxArc True  True  curPt stPt filled stroked cmds acc cnt rest
            "x" -> go stPt stPt filled stroked (PcClose : cmds) acc (cnt + 1) rest
            "e" ->
              let acc' = if null cmds then acc else CustPath cw ch filled stroked (reverse cmds) : acc
              in go curPt stPt True True [] acc' (cnt + 1) rest
            "nf" -> go curPt stPt False stroked cmds acc (cnt + 1) rest
            "ns" -> go curPt stPt filled False cmds acc (cnt + 1) rest
            _ -> go curPt stPt filled stroked cmds acc (cnt + 1) rest

    consumePairs rel !curPt !stPt !filled !stroked !cmds !acc !cnt ts
      | cnt >= maxPathCmds = (curPt, stPt, filled, stroked, cmds, acc)
      | otherwise = case takeNums 2 ts of
          Just ([a, b], r) ->
            let (cx, cy) = curPt
                (nx, ny) = if rel then (cx + a, cy + b) else (a, b)
            in consumePairs rel (nx, ny) stPt filled stroked (PcLine (mkPt nx ny) : cmds) acc (cnt + 1) r
          _ -> go curPt stPt filled stroked cmds acc cnt ts

    -- VML qb (quadraticbezier): chain of quadratic Béziers with implied
    -- on-curve midpoints between consecutive control points (TrueType rule).
    -- An unstarted subpath begins at the final point and closes automatically.
    consumeQuadBezier !curPt !stPt !filled !stroked !cmds !acc !cnt ts =
      let (accPts, rest, cnt') = collectPairs cnt [] ts
          started = case cmds of
                      []          -> False
                      PcClose : _ -> False
                      _           -> True
      in case accPts of
           [] -> go curPt stPt filled stroked cmds acc cnt' rest
           endPt@(ex, ey) : more ->
             let pts = reverse accPts
             in if not started
                  then case more of
                         [] ->
                           go endPt endPt filled stroked (PcMove (mkPt ex ey) : cmds) acc cnt' rest
                         _ ->
                           let cmds1 = PcMove (mkPt ex ey) : cmds
                               cmds2 = emitQbChain pts cmds1
                               cmds3 = PcClose : cmds2
                           in go endPt endPt filled stroked cmds3 acc cnt' rest
                  else
                    let cmds' = emitQbChain pts cmds
                    in go endPt stPt filled stroked cmds' acc cnt' rest

    collectPairs !cnt accPts ts
      | cnt >= maxPathCmds = (accPts, ts, cnt)
      | otherwise = case takeNums 2 ts of
          Just ([x, y], r) -> collectPairs (cnt + 1) ((x, y) : accPts) r
          _                -> (accPts, ts, cnt)

    emitQbChain :: [(Int, Int)] -> [PathCmd] -> [PathCmd]
    emitQbChain [] acc = acc
    emitQbChain [(ex, ey)] acc = PcLine (mkPt ex ey) : acc
    emitQbChain [(cx, cy), (ex, ey)] acc = PcQuad (mkPt cx cy) (mkPt ex ey) : acc
    emitQbChain ((x1, y1) : rest@((x2, y2) : _)) acc =
      let mx = (x1 + x2) `div` 2
          my = (y1 + y2) `div` 2
      in emitQbChain rest (PcQuad (mkPt x1 y1) (mkPt mx my) : acc)

    consumeCubics rel !curPt !stPt !filled !stroked !cmds !acc !cnt ts
      | cnt >= maxPathCmds = (curPt, stPt, filled, stroked, cmds, acc)
      | otherwise = case takeNums 6 ts of
          Just ([a, b, c, d, e, f], r) ->
            let (cx, cy) = curPt
                (x1, y1, x2, y2, x3, y3) =
                  if rel then (cx + a, cy + b, cx + c, cy + d, cx + e, cy + f)
                         else (a, b, c, d, e, f)
            in consumeCubics rel (x3, y3) stPt filled stroked
                 (PcCubic (mkPt x1 y1) (mkPt x2 y2) (mkPt x3 y3) : cmds) acc (cnt + 1) r
          _ -> go curPt stPt filled stroked cmds acc cnt ts

    consumeAngleEllipse moveFirst !curPt !stPt !filled !stroked !cmds !acc !cnt ts
      | cnt >= maxPathCmds = (curPt, stPt, filled, stroked, cmds, acc)
      | otherwise = case takeNums 6 ts of
          Just ([cx, cy, rx, ry, st65, sw65], r) ->
            -- VML angle-ellipse: angles in 1/65536 degrees, CCW from +x in y-up -> invert for y-down CW
            let stDeg = -(fromIntegral st65 / 65536.0 :: Double)
                swDeg = -(fromIntegral sw65 / 65536.0 :: Double)
                stRad = stDeg * pi / 180.0
                enRad = (stDeg + swDeg) * pi / 180.0
                sx = clampRound (fromIntegral cx + fromIntegral rx * cos stRad)
                sy = clampRound (fromIntegral cy + fromIntegral ry * sin stRad)
                ex = clampRound (fromIntegral cx + fromIntegral rx * cos enRad)
                ey = clampRound (fromIntegral cy + fromIntegral ry * sin enRad)
                stOoxml = clampRound (stDeg * 60000.0)
                swOoxml = clampRound (swDeg * 60000.0)
                lead = if moveFirst then PcMove (mkPt sx sy) else PcLine (mkPt sx sy)
                arcCmd = PcArc (GvLit (abs rx)) (GvLit (abs ry)) (GvLit stOoxml) (GvLit swOoxml)
                stPt' = if moveFirst then (sx, sy) else stPt
            in consumeAngleEllipse False (ex, ey) stPt' filled stroked
                 (arcCmd : lead : cmds) acc (cnt + 1) r
          _ -> go curPt stPt filled stroked cmds acc cnt ts

    consumeBoxArc cwDir lineFirst !curPt !stPt !filled !stroked !cmds !acc !cnt ts
      | cnt >= maxPathCmds = (curPt, stPt, filled, stroked, cmds, acc)
      | otherwise = case takeNums 8 ts of
          Just ([l, t, r, b, sx, sy, ex, ey], rest) ->
            let cx = fromIntegral (l + r) / 2.0 :: Double
                cy = fromIntegral (t + b) / 2.0 :: Double
                rx = abs (fromIntegral (r - l) / 2.0) :: Double
                ry = abs (fromIntegral (b - t) / 2.0) :: Double
                a1 = atan2 (fromIntegral sy - cy) (fromIntegral sx - cx)
                a2 = atan2 (fromIntegral ey - cy) (fromIntegral ex - cx)
                sw0 = a2 - a1
                sw | cwDir && sw0 < 0     = sw0 + 2 * pi
                   | not cwDir && sw0 > 0 = sw0 - 2 * pi
                   | otherwise            = sw0
                pStartX = clampRound (cx + rx * cos a1)
                pStartY = clampRound (cy + ry * sin a1)
                pEndX   = clampRound (cx + rx * cos (a1 + sw))
                pEndY   = clampRound (cy + ry * sin (a1 + sw))
                stOoxml = clampRound (a1 * 10800000.0 / pi)
                swOoxml = clampRound (sw * 10800000.0 / pi)
                lead = if lineFirst then PcLine (mkPt pStartX pStartY) else PcMove (mkPt pStartX pStartY)
                arcCmd = PcArc (GvLit (clampRound rx)) (GvLit (clampRound ry)) (GvLit stOoxml) (GvLit swOoxml)
                stPt' = if lineFirst then stPt else (pStartX, pStartY)
            in consumeBoxArc cwDir True (pEndX, pEndY) stPt' filled stroked
                 (arcCmd : lead : cmds) acc (cnt + 1) rest
          _ -> go curPt stPt filled stroked cmds acc cnt ts

------------------------------------------------------------------------------
-- VML fill, stroke, and textbox

parseVmlStyle :: VmlCtx -> Bool -> Element -> (ShapeStyle, [String])
parseVmlStyle ctx isOpenDefault el =
  let isBareImage = isJust (child NsV "imagedata" el)
      (fill, fNotes) = parseVmlFill ctx (isOpenDefault || isBareImage) el
      mLn = parseVmlStroke isBareImage el
  in (ShapeStyle fill mLn, fNotes)

parseVmlFill :: VmlCtx -> Bool -> Element -> (Fill, [String])
parseVmlFill ctx isOpenDefault el =
  let filledAttr = fmap (T.toLower . T.strip) (ownAttr "filled" el)
      vFill = child NsV "fill" el
      fillOn = case vFill >>= ownAttr "on" of
                 Just v  -> not (isVmlFalse v)
                 Nothing -> case filledAttr of
                              Just v  -> not (isVmlFalse v)
                              Nothing -> not isOpenDefault
  in if not fillOn
       then (FillNone, [])
       else
         let op = case vFill >>= ownAttr "opacity" of
                    Just t  -> max 0 (min 1 (fromIntegral (readVmlFrac100k (Just t)) / 100000.0))
                    Nothing -> 1.0
             baseCol = withAlpha op (fromMaybe white (
                         (vFill >>= ownAttr "color" >>= parseVmlColor)
                         `orElse` (ownAttr "fillcolor" el >>= parseVmlColor)))
             col2 = withAlpha op (fromMaybe baseCol (vFill >>= ownAttr "color2" >>= parseVmlColor))
             ftype = fmap (T.toLower . T.strip) (vFill >>= ownAttr "type")
         in case ftype of
              Just "gradient" ->
                let angDeg = fromMaybe 0 (vFill >>= ownAttr "angle" >>= readDouble)
                    -- VML gradient angle: 0 = bottom-to-top -> OOXML 270°, clockwise
                    ooxmlAng = round ((270.0 - angDeg) * 60000.0) :: Int
                    stops = parseVmlGradStops baseCol col2 op (vFill >>= ownAttr "colors")
                in (FillGradient (GradLinear ooxmlAng) stops, [])
              Just "gradientradial" ->
                let stops = parseVmlGradStops baseCol col2 op (vFill >>= ownAttr "colors")
                in (FillGradient GradRadial stops, [])
              Just "pattern" ->
                (FillSolid baseCol, ["VML pattern fill approximated as solid"])
              Just ft | ft == "frame" || ft == "tile" ->
                case vFill >>= (\vf -> attr NsR "id" vf `orElse` attr NsO "relid" vf) of
                  Just rid -> case vcRels ctx rid of
                    RelPart p _ | not (T.isSuffixOf ".emf" (T.toLower p) || T.isSuffixOf ".wmf" (T.toLower p)) ->
                      (FillImage (ImageRef (T.copy p) Nothing ImgRaster noCrop (round (op * 100000))), [])
                    _ -> (FillSolid baseCol, ["VML image fill unresolved"])
                  Nothing -> (FillSolid baseCol, [])
              _ -> (FillSolid baseCol, [])

parseVmlGradStops :: Color -> Color -> Double -> Maybe Text -> [Stop]
parseVmlGradStops c1 c2 op mColors =
  case mColors of
    Nothing -> [Stop 0 c1, Stop 1 c2]
    Just txt ->
      let pairs = mapMaybe parseOne (T.split (== ';') txt)
      in if null pairs then [Stop 0 c1, Stop 1 c2]
         else sortOn (\(Stop pos _) -> pos) pairs
  where
    parseOne s = case T.words (T.strip s) of
      (posT : colT : _) -> do
        let p = max 0 (min 1 (fromIntegral (readVmlFrac100k (Just posT)) / 100000.0))
        c <- parseVmlColor colT
        Just (Stop p (withAlpha op c))
      _ -> Nothing

parseVmlStroke :: Bool -> Element -> Maybe LineStyle
parseVmlStroke isBareImage el =
  let strokedAttr = fmap (T.toLower . T.strip) (ownAttr "stroked" el)
      vSt = child NsV "stroke" el
      hasExplicitStroke = isJust vSt || isJust (ownAttr "strokecolor" el) || isJust (ownAttr "strokeweight" el)
      strokeOn = case vSt >>= ownAttr "on" of
                   Just v  -> not (isVmlFalse v)
                   Nothing -> case strokedAttr of
                                Just v  -> not (isVmlFalse v)
                                Nothing -> not isBareImage || hasExplicitStroke
  in if not strokeOn
       then Nothing
       else
         let op = case vSt >>= ownAttr "opacity" of
                    Just t  -> max 0 (min 1 (fromIntegral (readVmlFrac100k (Just t)) / 100000.0))
                    Nothing -> 1.0
             col = withAlpha op (fromMaybe black (
                     (vSt >>= ownAttr "color" >>= parseVmlColor)
                     `orElse` (ownAttr "strokecolor" el >>= parseVmlColor)))
             w = max 0 (min (ptToTwip64 1584) (fromMaybe (ptToTwip64 0.75) (
                   (vSt >>= ownAttr "weight" >>= parseCssLength)
                   `orElse` (ownAttr "strokeweight" el >>= parseCssLength))))
             dash = parseVmlDash (vSt >>= ownAttr "dashstyle")
             cap = case fmap (T.toLower . T.strip) (vSt >>= ownAttr "endcap") of
                     Just "round"  -> CapRound
                     Just "square" -> CapSquare
                     _             -> CapButt
             join' = case fmap (T.toLower . T.strip) (vSt >>= ownAttr "joinstyle") of
                       Just "round" -> JoinRound
                       Just "bevel" -> JoinBevel
                       _            -> JoinMiter
             hd = parseVmlArrow (vSt >>= ownAttr "startarrow")
                                (vSt >>= ownAttr "startarrowwidth")
                                (vSt >>= ownAttr "startarrowlength")
             tl = parseVmlArrow (vSt >>= ownAttr "endarrow")
                                (vSt >>= ownAttr "endarrowwidth")
                                (vSt >>= ownAttr "endarrowlength")
         in Just (LineStyle (FillSolid col) w dash cap join' hd tl)

parseVmlDash :: Maybe Text -> DashKind
parseVmlDash Nothing = DashSolid
parseVmlDash (Just t) = case T.toLower (T.strip t) of
  "solid"           -> DashSolid
  "shortdash"       -> DashSysDash
  "shortdot"        -> DashSysDot
  "shortdashdot"    -> DashDashDot
  "shortdashdotdot" -> DashLgDashDotDot
  "dot"             -> DashDot
  "dash"            -> DashDash
  "longdash"        -> DashLgDash
  "dashdot"         -> DashDashDot
  "longdashdot"     -> DashLgDashDot
  "longdashdotdot"  -> DashLgDashDotDot
  _                 -> DashSolid

parseVmlArrow :: Maybe Text -> Maybe Text -> Maybe Text -> Maybe ArrowEnd
parseVmlArrow Nothing _ _ = Nothing
parseVmlArrow (Just ty) mw ml = do
  at <- case T.toLower (T.strip ty) of
          "block"   -> Just ArrowTriangle
          "classic" -> Just ArrowStealth
          "diamond" -> Just ArrowDiamond
          "oval"    -> Just ArrowOval
          "open"    -> Just ArrowOpen
          _         -> Nothing
  Just (ArrowEnd at (sz mw) (sz ml))
  where
    sz Nothing = ArrowMed
    sz (Just s) = case T.toLower (T.strip s) of
      "narrow" -> ArrowSm
      "short"  -> ArrowSm
      "wide"   -> ArrowLg
      "long"   -> ArrowLg
      _        -> ArrowMed

parseVmlTextBox :: VmlCtx -> Element -> (Maybe TextBox, [String])
parseVmlTextBox ctx el =
  case child NsV "textbox" el of
    Nothing -> (Nothing, [])
    Just tbEl ->
      case child NsW "txbxContent" tbEl of
        Nothing -> (Nothing, [])
        Just content ->
          let blocks = vcTextBox ctx Nothing content
              (iL, iT, iR, iB) = parseVmlInset (ownAttr "inset" tbEl)
              tbCss = parseCssStyle (fromMaybe T.empty (ownAttr "style" tbEl))
              vAlign = case M.lookup "v-text-anchor" tbCss of
                         Just "middle" -> VaCenter
                         Just "bottom" -> VaBottom
                         _             -> VaTop
              (dir, dNotes) = case M.lookup "layout-flow" tbCss of
                                Just "vertical-ideographic" -> (TdTbRl, ["VML vertical text box"])
                                Just "vertical"             -> (TdTbRl, ["VML vertical text box"])
                                _                           -> (TdLrTb, [])
              wrap = M.lookup "mso-wrap-style" tbCss /= Just "none"
          in (Just (TextBox blocks iL iT iR iB vAlign dir wrap), dNotes)

parseVmlInset :: Maybe Text -> (Twip64, Twip64, Twip64, Twip64)
parseVmlInset Nothing = (ptToTwip64 7.2, ptToTwip64 3.6, ptToTwip64 7.2, ptToTwip64 3.6)
parseVmlInset (Just t) =
  let parts = map (fromMaybe 0 . parseCssLength) (T.split (== ',') t)
  in case parts of
       (a : b : c : d : _) -> (max 0 a, max 0 b, max 0 c, max 0 d)
       _                   -> (ptToTwip64 7.2, ptToTwip64 3.6, ptToTwip64 7.2, ptToTwip64 3.6)

------------------------------------------------------------------------------
-- CSS style & units

-- | Parse a VML @style="..."@ CSS declaration list into a lowercase key map.
parseCssStyle :: Text -> M.Map Text Text
parseCssStyle = foldl' step M.empty . take maxCssProps . T.split (== ';')
  where
    step !m decl =
      case T.breakOn ":" decl of
        (k, v) | Just v' <- T.stripPrefix ":" v ->
          let k' = T.toLower (T.strip k)
              val = T.strip v'
          in if T.null k' then m else M.insert k' val m
        _ -> m

readShapeBox :: Bool -> M.Map Text Text -> (Twip64, Twip64, Twip64, Twip64)
readShapeBox inGroup css =
  let rd k = M.lookup k css >>= parseBoxLen inGroup
      x = fromMaybe 0 (rd "left" `orElse` rd "margin-left")
      y = fromMaybe 0 (rd "top"  `orElse` rd "margin-top")
      w = max 0 (fromMaybe (if inGroup then 100 else ptsT 72) (rd "width"))
      h = max 0 (fromMaybe (if inGroup then 100 else ptsT 72) (rd "height"))
  in (x, y, w, h)

parseBoxLen :: Bool -> Text -> Maybe Twip64
parseBoxLen inGroup t =
  case parseCssLength t of
    Just v  -> Just v
    Nothing -> if inGroup
                 then fmap (fromIntegral . (round :: Double -> Int)) (readDouble t)
                 else fmap ptToTwip64 (readDouble t)

parseCssLength :: Text -> Maybe Twip64
parseCssLength t0 =
  let t = T.strip t0
  in case readUniversal t of
       Just v -> Just v
       Nothing ->
         case T.stripSuffix "emu" (T.toLower t) of
           Just n -> fmap emuToTwip64 (readInt n)
           Nothing -> Nothing

readTransform :: M.Map Text Text -> (Int, Bool, Bool)
readTransform css =
  let rot = case M.lookup "rotation" css of
              Nothing -> 0
              Just r0 ->
                let r = T.toLower (T.strip r0)
                    deg = case T.stripSuffix "fd" r of
                            Just n  -> maybe 0 (/ 65536.0) (readDouble n)
                            Nothing -> case T.stripSuffix "deg" r of
                              Just n  -> fromMaybe 0 (readDouble n)
                              Nothing -> fromMaybe 0 (readDouble r)
                in round (deg * 60000.0)
      (fh, fv) = case fmap (T.toLower . T.strip) (M.lookup "flip" css) of
                   Just "x"  -> (True, False)
                   Just "y"  -> (False, True)
                   Just "xy" -> (True, True)
                   Just "yx" -> (True, True)
                   _         -> (False, False)
  in (rot, fh, fv)

parseCoordPair :: Bool -> Text -> Maybe (Twip64, Twip64)
parseCoordPair inGroup t =
  case T.split (== ',') t of
    [a, b] -> (,) <$> parseBoxLen inGroup a <*> parseBoxLen inGroup b
    _      -> Nothing

parsePointList :: Bool -> Text -> [(Twip64, Twip64)]
parsePointList inGroup t =
  let toks = T.words (T.map (\c -> if c == ',' then ' ' else c) t)
      pairs (a : b : rest) = case (parseBoxLen inGroup a, parseBoxLen inGroup b) of
                               (Just x, Just y) -> (x, y) : pairs rest
                               _                -> pairs rest
      pairs _ = []
  in take maxPathCmds (pairs toks)

parseIntPair :: Text -> Maybe (Int, Int)
parseIntPair t =
  case T.split (== ',') t of
    [a, b] -> (,) <$> readInt a <*> readInt b
    _      -> Nothing

------------------------------------------------------------------------------
-- VML colours

parseVmlColor :: Text -> Maybe Color
parseVmlColor t0 =
  -- Strip VML palette index suffix like "#ff0000 [3201]"
  let t1 = T.toLower (T.strip (fst (T.breakOn "[" t0)))
  in case readHexColor t1 of
       Just c -> Just c
       Nothing ->
         case T.stripPrefix "#" t1 of
           Just h | T.length h == 3 && T.all isHexDigit h ->
             let d i = fromIntegral (digitToInt (T.index h i) * 17) / 255.0
             in Just (Color (d 0) (d 1) (d 2) 1)
           _ -> M.lookup t1 vmlNamedColors

vmlNamedColors :: M.Map Text Color
vmlNamedColors = M.fromList
  [ ("black",   rgb 0x00 0x00 0x00)
  , ("white",   rgb 0xff 0xff 0xff)
  , ("red",     rgb 0xff 0x00 0x00)
  , ("green",   rgb 0x00 0x80 0x00)
  , ("blue",    rgb 0x00 0x00 0xff)
  , ("yellow",  rgb 0xff 0xff 0x00)
  , ("cyan",    rgb 0x00 0xff 0xff)
  , ("aqua",    rgb 0x00 0xff 0xff)
  , ("magenta", rgb 0xff 0x00 0xff)
  , ("fuchsia", rgb 0xff 0x00 0xff)
  , ("silver",  rgb 0xc0 0xc0 0xc0)
  , ("gray",    rgb 0x80 0x80 0x80)
  , ("grey",    rgb 0x80 0x80 0x80)
  , ("maroon",  rgb 0x80 0x00 0x00)
  , ("olive",   rgb 0x80 0x80 0x00)
  , ("lime",    rgb 0x00 0xff 0x00)
  , ("teal",    rgb 0x00 0x80 0x80)
  , ("navy",    rgb 0x00 0x00 0x80)
  , ("purple",  rgb 0x80 0x00 0x80)
  , ("orange",  rgb 0xff 0xa5 0x00)
  , ("brown",   rgb 0xa5 0x2a 0x2a)
  , ("pink",    rgb 0xff 0xc0 0xcb)
  , ("gold",    rgb 0xff 0xd7 0x00)
  , ("none",    Color 0 0 0 0)
  ]
  where
    rgb :: Int -> Int -> Int -> Color
    rgb r g b = Color (fromIntegral r / 255) (fromIntegral g / 255) (fromIntegral b / 255) 1

withAlpha :: Double -> Color -> Color
withAlpha a (Color r g b _) = Color r g b (max 0 (min 1 a))

isVmlFalse :: Text -> Bool
isVmlFalse t = let s = T.toLower (T.strip t) in s == "f" || s == "false" || s == "0"

lookupCssLen :: Text -> M.Map Text Text -> Maybe Twip64
lookupCssLen k m = M.lookup k m >>= parseCssLength

clampRound :: Double -> Int
clampRound d
  | isNaN d || isInfinite d = 0
  | otherwise = round (max (-1e15) (min 1e15 d))

orElse :: Maybe a -> Maybe a -> Maybe a
orElse (Just x) _ = Just x
orElse Nothing  y = y
