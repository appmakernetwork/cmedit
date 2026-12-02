{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns, OverloadedStrings #-}
-- | DrawingML, VML and cached-SmartArt drawings for the graphical page
-- view (plan 0043, workstream D): a 'Drawing' in, drawing commands out.
--
-- __'DrawParseEnv', 'VmlObject', 'DrawEnv', 'BoxLayout' and the
-- signatures of 'parseDrawing', 'parsePicture', 'parseVml' and
-- 'renderDrawing' are a frozen contract__
-- (@docs\/plans\/completed\/0043-contracts.md@); workstream D owns the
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
    -- * Helpers
  , resolveColorEl
  , xfrmToAffine
  , TextBoxFrame(..)
  , drawingTextBoxes
  , drawingTextBoxesWith
  ) where

import Data.List (foldl', sortOn)
import qualified Data.Map.Strict as M
import qualified Data.Set as S
import Data.Maybe (fromMaybe, isJust, isNothing, mapMaybe)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.DocModel
import Cmedit.DocObject
import Cmedit.DocxPreset
  ( EvalPath(..), FillMod(..), GeomResult(..), evalCustom, evalPreset
  , maxCustomPaths, maxGuideSteps, maxPathCmds )
import Cmedit.DocxVml (VmlResult(..), parseVmlWith)
import Cmedit.Geom
  ( Affine(..), Path, Pt(..), Rect(..), Seg(..), composeA, identityA
  , rectPath, rotateA, scaleA, translateA )
import Cmedit.Image (Image)
import Cmedit.Scene
  ( ClipShape(..), Cmd(..), Color(..), FillRule(..), GroupOpts(..)
  , ImageOpts(..), LineCap(..), LineJoin(..), Paint(..), Scene(..), Spread(..)
  , Stop(..), StrokeStyle(..), black, defaultGroup, defaultImageOpts
  , defaultStroke, white )
import Cmedit.XmlNs

------------------------------------------------------------------------------
-- Bounds

maxShapesPerDrawing :: Int
maxShapesPerDrawing = 1024

maxGradStops :: Int
maxGradStops = 64

maxDashEntries :: Int
maxDashEntries = 64

maxTxBodyPars :: Int
maxTxBodyPars = 256

maxWordArtChars :: Int
maxWordArtChars = 1024

maxNotesPerObject :: Int
maxNotesPerObject = 32

-- | Deduplicate notes in first-seen order in O(n log k) time and cap count.
dedupNotes :: [String] -> [String]
dedupNotes = go S.empty 0
  where
    go _ _ [] = []
    go !seen !k (x : xs)
      | k >= maxNotesPerObject = []
      | S.member x seen        = go seen k xs
      | otherwise              = x : go (S.insert x seen) (k + 1) xs

------------------------------------------------------------------------------
-- Parsing (frozen types & signatures)

-- | What the drawing parsers need from the document parser (workstream A).
-- Every function in it is pure and total.
data DrawParseEnv = DrawParseEnv
  { dpRels       :: RelLookup
      -- ^ The relationships of the part the element came from (the body, a
      -- header, a diagram drawing part): @r:embed@ on a blip, @r:id@ on a
      -- @c:chart@, @r:dm@ on a diagram.
  , dpRelsOfKind :: Text -> [RelTarget]
      -- ^ The same part's relationships of one type (the last segment of
      -- the type URI, as in 'Cmedit.XmlNs.RelPart': @"diagramDrawing"@), in
      -- the part's own order. For targets that are reached by type and not
      -- by an id in the markup; see 'parseDrawing' on SmartArt.
  , dpPart       :: Text -> Maybe (Element, RelLookup)
      -- ^ Another part of the package by canonical member name, parsed,
      -- with /its/ relationships: how SmartArt reaches its cached
      -- @word\/diagrams\/drawing*.xml@. A serves it from the parts it
      -- read under the package's byte and part budgets, so 'Nothing' is
      -- "absent, unreadable or over budget" (draw a placeholder).
  , dpTextBox    :: Maybe Color -> Element -> Seq Block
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
  , dpObject     :: RelLookup -> Element -> Maybe Object
      -- ^ An @a:graphicData@ child this module does not own, met inside a
      -- group or a canvas (a @c:chart@ reference): A resolves it (calling
      -- "Cmedit.Chart") so this module imports no other object workstream.
      -- 'Nothing' draws a placeholder.
  , dpTheme      :: !Theme
      -- ^ Scheme colours for @a:schemeClr@.
  , dpThemeXml   :: !(Maybe Element)
      -- ^ The theme part's root (@a:theme@), for what 'Theme' does not
      -- carry: the format scheme's fill and line styles that a shape's
      -- @wps:style@ refers to (@a:fillRef idx@, @a:lnRef idx@).
  , dpBase       :: !RunProps
      -- ^ The document's default run properties: the starting point when
      -- DrawingML text (@a:txBody@ in a SmartArt node) is mapped onto
      -- 'Par's.
  }

-- | An environment with no package behind it (tests).
nullDrawParseEnv :: DrawParseEnv
nullDrawParseEnv = DrawParseEnv
  { dpRels = noRels, dpRelsOfKind = const [], dpPart = const Nothing
  , dpTextBox = \_ _ -> Seq.empty
  , dpObject = \_ _ -> Nothing, dpTheme = defaultTheme, dpThemeXml = Nothing
  , dpBase = defaultRunProps }

-- | Read a DrawingML drawing into the placement's extent (the two
-- 'Twip64's: @wp:extent@, which becomes 'drW' and 'drH').
parseDrawing :: DrawParseEnv -> Twip64 -> Twip64 -> Element -> (Maybe Drawing, [String])
parseDrawing env w0 h0 el
  | elIs NsWps "wsp" el || elIs NsDsp "sp" el || elIs NsA "sp" el =
      let (sh, ns) = parseShapeEl env True w h el
      in (Just (Drawing (effW sh) (effH sh) [sh]), dedupNotes ns)
  | elIs NsWpg "wgp" el || elIs NsA "grpSp" el || elIs NsDsp "grpSp" el =
      let (sh, ns) = parseGroupEl env 0 True w h el
      in (Just (Drawing (effW sh) (effH sh) [sh]), dedupNotes ns)
  | elIs NsWpc "wpc" el || elIs NsLc "lockedCanvas" el =
      let (shapes, ns) = parseCanvasKids env 0 w h el
      in (Just (Drawing w h shapes), dedupNotes ns)
  | elIs NsPic "pic" el || elIs NsA "pic" el =
      let (sh, ns) = parsePicShape env True w h el
      in (Just (Drawing (effW sh) (effH sh) [sh]), dedupNotes ns)
  | elIs NsDgm "relIds" el =
      parseSmartArtRelIds env w h el
  | elIs NsDsp "drawing" el =
      parseDspDrawing env w h el
  | otherwise =
      (Nothing, ["unsupported drawing element"])
  where
    w = max 0 w0
    h = max 0 h0
    effW sh = if w > 0 then w else max 0 (xfW (shXfrm sh))
    effH sh = if h > 0 then h else max 0 (xfH (shXfrm sh))

-- | Read a @pic:pic@ element as a plain picture, or 'Nothing' when there is
-- no usable internal blip or when the picture has rotation, flip, outline,
-- non-rectangular geometry, or effects.
parsePicture :: DrawParseEnv -> Element -> Maybe ImageRef
parsePicture env el
  | not (elIs NsPic "pic" el || elIs NsA "pic" el) = Nothing
  | otherwise = do
      blipFill <- child NsPic "blipFill" el `orElse` child NsA "blipFill" el
      let (mRef, _) = parseBlipFill env blipFill
      ref <- mRef
      let mSpPr = child NsPic "spPr" el `orElse` child NsA "spPr" el
      case mSpPr of
        Nothing -> Just ref
        Just spPr ->
          if isPlainPicSpPr spPr then Just ref else Nothing

isPlainPicSpPr :: Element -> Bool
isPlainPicSpPr spPr =
  let xfrmOk = case child NsA "xfrm" spPr of
                 Nothing -> True
                 Just xf ->
                   let rot = fromMaybe 0 (ownAttr "rot" xf >>= readInt) `mod` 21600000
                       fh = maybe False (readOnOff . Just) (ownAttr "flipH" xf)
                       fv = maybe False (readOnOff . Just) (ownAttr "flipV" xf)
                   in rot == 0 && not fh && not fv
      geomOk = isNothing (child NsA "custGeom" spPr)
               && case child NsA "prstGeom" spPr of
                    Nothing -> True
                    Just pg -> ownAttr "prst" pg == Just "rect"
      lnOk = case child NsA "ln" spPr of
               Nothing -> True
               Just ln -> isJust (child NsA "noFill" ln) || not (hasVisibleFill ln)
      fxOk = case child NsA "effectLst" spPr of
               Just e | not (null (childElems e)) -> False
               _ -> case child NsA "effectDag" spPr of
                      Just e | not (null (childElems e)) -> False
                      _ -> True
      fillOk = not (hasVisibleFill spPr)
  in xfrmOk && geomOk && lnOk && fxOk && fillOk

hasVisibleFill :: Element -> Bool
hasVisibleFill el =
  isJust (child NsA "solidFill" el)
  || isJust (child NsA "gradFill" el)
  || isJust (child NsA "blipFill" el)
  || isJust (child NsA "pattFill" el)

-- | What a VML element turned out to be.
data VmlObject
  = VmlInline !Twip64 !Twip64 !Object
  | VmlFloat !FloatObj
  deriving (Eq, Show)

-- | Read a VML object (@w:pict@, @w:object@, or a VML shape element).
parseVml :: DrawParseEnv -> Element -> (Maybe VmlObject, [String])
parseVml env el =
  let (mRes, ns0) = parseVmlWith (dpRels env) (dpTextBox env) (dpTheme env) (dpBase env) el
      ns = dedupNotes ns0
  in case mRes of
       Just (VmlResInline w h o) -> (Just (VmlInline w h o), ns)
       Just (VmlResFloat f)      -> (Just (VmlFloat f), ns)
       Nothing                   ->
         (Nothing, if null ns then ["unsupported VML element"] else ns)

------------------------------------------------------------------------------
-- SmartArt hop (dgm:relIds -> data part -> dsp:dataModelExt -> dsp:drawing)

parseSmartArtRelIds :: DrawParseEnv -> Twip64 -> Twip64 -> Element -> (Maybe Drawing, [String])
parseSmartArtRelIds env w h relIdsEl =
  case findSmartArtDrawingPart env relIdsEl of
    Right partName ->
      case dpPart env partName of
        Just (dspRoot, dspRels) ->
          parseDspDrawing (env { dpRels = dspRels }) w h dspRoot
        Nothing ->
          smartArtPlaceholder w h ["SmartArt cached drawing part unavailable"]
    Left note ->
      smartArtPlaceholder w h [note]

findSmartArtDrawingPart :: DrawParseEnv -> Element -> Either String Text
findSmartArtDrawingPart env relIdsEl =
  let viaData = do
        dmId <- attr NsR "dm" relIdsEl
        dataPart <- case dpRels env dmId of
                      RelPart p _ -> Just p
                      _           -> Nothing
        (dataEl, _) <- dpPart env dataPart
        extLst <- child NsDgm "extLst" dataEl `orElse` child NsA "extLst" dataEl
        dme <- firstJust (\ext -> child NsDsp "dataModelExt" ext) (children NsA "ext" extLst)
        relId <- ownAttr "relId" dme `orElse` attr NsR "id" dme
        case dpRels env relId of
          RelPart p _ -> Just p
          _           -> Nothing
      candidates = [ p | RelPart p _ <- dpRelsOfKind env "diagramDrawing" ]
  in case viaData of
       Just p -> Right p
       Nothing -> case candidates of
         [p] -> Right p
         []  -> Left "SmartArt cached drawing missing"
         _   -> Left "SmartArt cached drawing ambiguous"

smartArtPlaceholder :: Twip64 -> Twip64 -> [String] -> (Maybe Drawing, [String])
smartArtPlaceholder w h notes =
  let sh = Shape (Xfrm 0 0 w h 0 False False) (SkObject (ObjPlaceholder "SmartArt"))
  in (Just (Drawing w h [sh]), notes)

parseDspDrawing :: DrawParseEnv -> Twip64 -> Twip64 -> Element -> (Maybe Drawing, [String])
parseDspDrawing env w h el =
  case child NsDsp "spTree" el of
    Nothing -> smartArtPlaceholder w h ["SmartArt drawing missing spTree"]
    Just tree ->
      let mGrpPr = child NsDsp "grpSpPr" tree `orElse` child NsA "grpSpPr" tree
          mXfEl = mGrpPr >>= child NsA "xfrm"
          (kids, ns) = parseGroupChildren env 0 (childElems tree)
      in case mXfEl of
           Just xfEl ->
             let (xf0, chXf) = parseGroupXfrm xfEl
                 xf = if xfW xf0 > 0 && xfH xf0 > 0
                        then xf0 { xfX = 0, xfY = 0, xfW = if w > 0 then w else xfW xf0
                                 , xfH = if h > 0 then h else xfH xf0 }
                        else Xfrm 0 0 w h 0 False False
             in if xfW chXf > 0 && xfH chXf > 0
                  then (Just (Drawing (xfW xf) (xfH xf) [Shape xf (SkGroup chXf kids)]), dedupNotes ns)
                  else (Just (Drawing w h kids), dedupNotes ns)
           Nothing ->
             (Just (Drawing w h kids), dedupNotes ns)

------------------------------------------------------------------------------
-- Shapes, groups, locked canvas, pictures

parseShapeEl :: DrawParseEnv -> Bool -> Twip64 -> Twip64 -> Element -> (Shape, [String])
parseShapeEl env isTop topW topH el =
  let mSpPr = child NsWps "spPr" el `orElse` child NsDsp "spPr" el `orElse` child NsA "spPr" el
      mStyleEl = child NsWps "style" el `orElse` child NsDsp "style" el `orElse` child NsA "style" el
      xf0 = maybe identityXfrm parseXfrm (mSpPr >>= child NsA "xfrm")
      xf = if isTop
             then xf0 { xfX = 0, xfY = 0
                      , xfW = if topW > 0 then topW else xfW xf0
                      , xfH = if topH > 0 then topH else xfH xf0 }
             else xf0
      (baseStyle, fontClr, stNotes) = maybe (ShapeStyle FillNone Nothing, Nothing, [])
                                            (parseShapeStyleRef env) mStyleEl
      (style, spNotes) = maybe (baseStyle, []) (parseSpPrStyle env baseStyle) mSpPr
      (geom, gNotes) = maybe (defaultGeom style, []) (parseSpPrGeom style) mSpPr
      (mTb, tbNotes) = parseShapeTextBox env fontClr el
      fxNotes = maybe [] checkEffectsNote mSpPr
  in (Shape xf (SkGeom geom style mTb), stNotes ++ spNotes ++ gNotes ++ tbNotes ++ fxNotes)
  where
    defaultGeom st =
      if styFill st /= FillNone || isJust (styLine st)
        then GeomPreset "rect" []
        else GeomNone

parseGroupEl :: DrawParseEnv -> Int -> Bool -> Twip64 -> Twip64 -> Element -> (Shape, [String])
parseGroupEl env depth isTop topW topH el
  | depth >= maxShapeNestDepth =
      (Shape (Xfrm 0 0 topW topH 0 False False) (SkGroup identityXfrm []),
       ["shape nesting depth cap reached"])
  | otherwise =
      let mGrpPr = child NsWpg "grpSpPr" el `orElse` child NsDsp "grpSpPr" el `orElse` child NsA "grpSpPr" el
          (xf0, chXf0) = maybe (identityXfrm, identityXfrm) parseGroupXfrm (mGrpPr >>= child NsA "xfrm")
          xf = if isTop
                 then xf0 { xfX = 0, xfY = 0
                          , xfW = if topW > 0 then topW else xfW xf0
                          , xfH = if topH > 0 then topH else xfH xf0 }
                 else xf0
          -- If a group has no explicit chExt, leave chXf0 as-is (zero chExt guards div-by-0,
          -- unless a:chExt element was omitted completely, in which case default to group's own ext).
          hasChExt = isJust (mGrpPr >>= child NsA "xfrm" >>= child NsA "chExt")
          chXf = if hasChExt then chXf0 else Xfrm 0 0 (xfW xf) (xfH xf) 0 False False
          (kids, ns) = parseGroupChildren env (depth + 1) (childElems el)
      in (Shape xf (SkGroup chXf kids), ns)

parseCanvasKids :: DrawParseEnv -> Int -> Twip64 -> Twip64 -> Element -> ([Shape], [String])
parseCanvasKids env depth _w _h el =
  parseGroupChildren env depth (childElems el)

parseGroupChildren :: DrawParseEnv -> Int -> [Element] -> ([Shape], [String])
parseGroupChildren env depth els0
  | depth >= maxShapeNestDepth = ([], ["shape nesting depth cap reached"])
  | otherwise =
      let relevant = filter isDrawableChild els0
          capped = take maxShapesPerDrawing relevant
          capNote = if length relevant > maxShapesPerDrawing
                      then ["drawing shape count capped"] else []
          results = map (parseChildShape env depth) capped
          kids = [ sh | (Just sh, _) <- results ]
          childNotes = concatMap snd results
      in (kids, dedupNotes (capNote ++ childNotes))

isDrawableChild :: Element -> Bool
isDrawableChild e =
  elIs NsWps "wsp" e || elIs NsDsp "sp" e || elIs NsA "sp" e
  || elIs NsA "cxnSp" e || elIs NsDsp "cxnSp" e
  || elIs NsWpg "wgp" e || elIs NsDsp "grpSp" e || elIs NsA "grpSp" e
  || elIs NsPic "pic" e || elIs NsA "pic" e
  || elIs NsWpg "graphicFrame" e || elIs NsA "graphicFrame" e || elIs NsDsp "graphicFrame" e
  || elIs NsLc "lockedCanvas" e

parseChildShape :: DrawParseEnv -> Int -> Element -> (Maybe Shape, [String])
parseChildShape env depth c
  | elIs NsWps "wsp" c || elIs NsDsp "sp" c || elIs NsA "sp" c
    || elIs NsA "cxnSp" c || elIs NsDsp "cxnSp" c =
      let (sh, ns) = parseShapeEl env False 0 0 c in (Just sh, ns)
  | elIs NsWpg "wgp" c || elIs NsDsp "grpSp" c || elIs NsA "grpSp" c =
      let (sh, ns) = parseGroupEl env depth False 0 0 c in (Just sh, ns)
  | elIs NsPic "pic" c || elIs NsA "pic" c =
      let (sh, ns) = parsePicShape env False 0 0 c in (Just sh, ns)
  | elIs NsWpg "graphicFrame" c || elIs NsA "graphicFrame" c || elIs NsDsp "graphicFrame" c =
      parseGraphicFrame env depth c
  | elIs NsLc "lockedCanvas" c =
      let (kids, ns) = parseGroupChildren env (depth + 1) (childElems c)
          unitXf = Xfrm 0 0 1440 1440 0 False False
      in (Just (Shape unitXf (SkGroup unitXf kids)), ns)
  | otherwise = (Nothing, [])

parseGraphicFrame :: DrawParseEnv -> Int -> Element -> (Maybe Shape, [String])
parseGraphicFrame env depth gf =
  let mXfEl = child NsWpg "xfrm" gf `orElse` child NsA "xfrm" gf `orElse` child NsDsp "xfrm" gf
      xf = maybe identityXfrm parseXfrm mXfEl
      mGd = child NsA "graphic" gf >>= child NsA "graphicData"
  in case mGd >>= firstChildElem of
       Nothing -> (Nothing, [])
       Just inner
         | elIs NsDgm "relIds" inner || elIs NsWps "wsp" inner || elIs NsWpg "wgp" inner
           || elIs NsPic "pic" inner || elIs NsLc "lockedCanvas" inner ->
             if depth >= maxShapeNestDepth
               then (Nothing, ["shape nesting depth cap reached"])
               else case parseDrawing env (xfW xf) (xfH xf) inner of
                      (Just dr, ns) -> (Just (Shape xf (SkObject (ObjDrawing dr))), ns)
                      (Nothing, ns) -> (Just (Shape xf (SkObject (ObjPlaceholder "Object"))), ns)
         | otherwise ->
             case dpObject env (dpRels env) inner of
               Just obj -> (Just (Shape xf (SkObject obj)), [])
               Nothing  -> (Just (Shape xf (SkObject (ObjPlaceholder "Object"))),
                            ["unsupported nested graphicFrame object"])

parsePicShape :: DrawParseEnv -> Bool -> Twip64 -> Twip64 -> Element -> (Shape, [String])
parsePicShape env isTop topW topH el =
  let mSpPr = child NsPic "spPr" el `orElse` child NsA "spPr" el
      xf0 = maybe identityXfrm parseXfrm (mSpPr >>= child NsA "xfrm")
      xf = if isTop
             then xf0 { xfX = 0, xfY = 0
                      , xfW = if topW > 0 then topW else xfW xf0
                      , xfH = if topH > 0 then topH else xfH xf0 }
             else xf0
      mBlipFill = child NsPic "blipFill" el `orElse` child NsA "blipFill" el
      (mRef, bNotes) = maybe (Nothing, ["picture missing blipFill"]) (parseBlipFill env) mBlipFill
      (mLn, lnNotes) = case mSpPr >>= child NsA "ln" of
                         Nothing   -> (Nothing, [])
                         Just lnEl -> parseLineEl env Nothing Nothing lnEl
      (geom, gNotes) = maybe (GeomPreset "rect" [], []) (parseSpPrGeom (ShapeStyle FillNone mLn)) mSpPr
      fxNotes = maybe [] checkEffectsNote mSpPr
      allNotes = bNotes ++ lnNotes ++ gNotes ++ fxNotes
  in case mRef of
       Nothing ->
         let lbl = if any (T.isInfixOf "EMF" . T.pack) bNotes then "EMF picture"
                   else if any (T.isInfixOf "WMF" . T.pack) bNotes then "WMF picture"
                   else "Picture"
         in (Shape xf (SkObject (ObjPlaceholder lbl)), allNotes)
       Just ref ->
         case geom of
           GeomPreset "rect" [] ->
             (Shape xf (SkPicture ref (ShapeStyle FillNone mLn)), allNotes)
           GeomNone ->
             (Shape xf (SkPicture ref (ShapeStyle FillNone mLn)), allNotes)
           _ ->
             (Shape xf (SkGeom geom (ShapeStyle (FillImage ref) mLn) Nothing), allNotes)

checkEffectsNote :: Element -> [String]
checkEffectsNote spPr =
  let hasFx = case child NsA "effectLst" spPr of
                Just e | not (null (childElems e)) -> True
                _ -> case child NsA "effectDag" spPr of
                       Just e | not (null (childElems e)) -> True
                       _ -> False
  in if hasFx then ["shape effects not shown"] else []

------------------------------------------------------------------------------
-- a:xfrm

parseXfrm :: Element -> Xfrm
parseXfrm el =
  let (x, y) = case child NsA "off" el of
                 Nothing -> (0, 0)
                 Just o  -> ( fromMaybe 0 (ownAttr "x" o >>= readEmu)
                            , fromMaybe 0 (ownAttr "y" o >>= readEmu) )
      (w, h) = case child NsA "ext" el of
                 Nothing -> (0, 0)
                 Just e  -> ( max 0 (fromMaybe 0 (ownAttr "cx" e >>= readEmu))
                            , max 0 (fromMaybe 0 (ownAttr "cy" e >>= readEmu)) )
      rot = fromMaybe 0 (ownAttr "rot" el >>= readInt)
      fh = maybe False (readOnOff . Just) (ownAttr "flipH" el)
      fv = maybe False (readOnOff . Just) (ownAttr "flipV" el)
  in Xfrm x y w h rot fh fv

parseGroupXfrm :: Element -> (Xfrm, Xfrm)
parseGroupXfrm el =
  let outer = parseXfrm el
      (cx, cy) = case child NsA "chOff" el of
                   Nothing -> (0, 0)
                   Just o  -> ( fromMaybe 0 (ownAttr "x" o >>= readEmu)
                              , fromMaybe 0 (ownAttr "y" o >>= readEmu) )
      (cw, ch) = case child NsA "chExt" el of
                   Nothing -> (0, 0)
                   Just e  -> ( max 0 (fromMaybe 0 (ownAttr "cx" e >>= readEmu))
                              , max 0 (fromMaybe 0 (ownAttr "cy" e >>= readEmu)) )
  in (outer, Xfrm cx cy cw ch 0 False False)

------------------------------------------------------------------------------
-- Geometry parsing (a:prstGeom, a:custGeom)

parseSpPrGeom :: ShapeStyle -> Element -> (ShapeGeom, [String])
parseSpPrGeom sty spPr
  | Just pg <- child NsA "prstGeom" spPr =
      let name = T.copy (fromMaybe "rect" (ownAttr "prst" pg))
          avs = case child NsA "avLst" pg of
                  Nothing -> []
                  Just al -> mapMaybe parseAvGuide (take maxGuideSteps (children NsA "gd" al))
      in (GeomPreset name avs, [])
  | Just cg <- child NsA "custGeom" spPr =
      let avs = case child NsA "avLst" cg of
                  Nothing -> []
                  Just al -> map parseGuideEl (take maxGuideSteps (children NsA "gd" al))
          gds = case child NsA "gdLst" cg of
                  Nothing -> []
                  Just gl -> map parseGuideEl (take maxGuideSteps (children NsA "gd" gl))
          paths = case child NsA "pathLst" cg of
                    Nothing -> []
                    Just pl -> map parseCustPath (take maxCustomPaths (children NsA "path" pl))
          truncNotes = [ "custom geometry paths capped"
                       | Just pl <- [child NsA "pathLst" cg]
                       , length (children NsA "path" pl) > maxCustomPaths ]
      in (GeomCustom avs gds paths, truncNotes)
  | otherwise =
      if styFill sty /= FillNone || isJust (styLine sty)
        then (GeomPreset "rect" [], [])
        else (GeomNone, [])

parseAvGuide :: Element -> Maybe (Text, Int)
parseAvGuide el = do
  n <- ownAttr "name" el
  f <- ownAttr "fmla" el
  v <- case T.words f of
         ("val" : x : _) -> readInt x
         (x : _)         -> readInt x
         []              -> Nothing
  Just (T.copy n, v)

parseGuideEl :: Element -> Guide
parseGuideEl el =
  Guide (T.copy (fromMaybe T.empty (ownAttr "name" el)))
        (T.copy (fromMaybe T.empty (ownAttr "fmla" el)))

parseCustPath :: Element -> CustPath
parseCustPath el =
  let w = max 0 (fromMaybe 0 (ownAttr "w" el >>= readInt))
      h = max 0 (fromMaybe 0 (ownAttr "h" el >>= readInt))
      filled = ownAttr "fill" el /= Just "none"
      stroked = case ownAttr "stroke" el of
                  Nothing -> True
                  Just s  -> readOnOff (Just s)
      cmds = mapMaybe parsePathCmd (take maxPathCmds (childElems el))
  in CustPath w h filled stroked cmds

parsePathCmd :: Element -> Maybe PathCmd
parsePathCmd el
  | elIs NsA "moveTo" el = fmap PcMove (child NsA "pt" el >>= parseGeomPt)
  | elIs NsA "lnTo" el   = fmap PcLine (child NsA "pt" el >>= parseGeomPt)
  | elIs NsA "quadBezTo" el =
      case mapMaybe parseGeomPt (children NsA "pt" el) of
        (p1 : p2 : _) -> Just (PcQuad p1 p2)
        _             -> Nothing
  | elIs NsA "cubicBezTo" el =
      case mapMaybe parseGeomPt (children NsA "pt" el) of
        (p1 : p2 : p3 : _) -> Just (PcCubic p1 p2 p3)
        _                  -> Nothing
  | elIs NsA "arcTo" el =
      Just (PcArc (readGv "wR") (readGv "hR") (readGv "stAng") (readGv "swAng"))
  | elIs NsA "close" el = Just PcClose
  | otherwise = Nothing
  where
    readGv k = maybe (GvLit 0) parseGeomVal (ownAttr k el)

parseGeomPt :: Element -> Maybe GeomPt
parseGeomPt el =
  Just (GeomPt (maybe (GvLit 0) parseGeomVal (ownAttr "x" el))
               (maybe (GvLit 0) parseGeomVal (ownAttr "y" el)))

parseGeomVal :: Text -> GeomVal
parseGeomVal t = case readInt t of
  Just n  -> GvLit n
  Nothing -> GvRef (T.copy (T.strip t))

------------------------------------------------------------------------------
-- Style resolution (wps:style + theme format scheme + spPr overrides)

parseShapeStyleRef :: DrawParseEnv -> Element -> (ShapeStyle, Maybe Color, [String])
parseShapeStyleRef env styleEl =
  let mFmt = dpThemeXml env >>= child NsA "themeElements" >>= child NsA "fmtScheme"
      -- Fill ref
      (fill, fNotes) = case child NsA "fillRef" styleEl of
        Nothing -> (FillNone, [])
        Just refEl ->
          let idx = fromMaybe 0 (ownAttr "idx" refEl >>= readInt)
              phClr = resolveColorEl (dpTheme env) Nothing refEl
          in if idx <= 0
               then (FillNone, [])
               else case lookupFmtFill mFmt idx of
                      Just fillEl -> parseFillEl env phClr fillEl
                      Nothing     -> (maybe FillNone FillSolid phClr, [])
      -- Line ref
      (mLn, lNotes) = case child NsA "lnRef" styleEl of
        Nothing -> (Nothing, [])
        Just refEl ->
          let idx = fromMaybe 0 (ownAttr "idx" refEl >>= readInt)
              phClr = resolveColorEl (dpTheme env) Nothing refEl
          in if idx <= 0
               then (Nothing, [])
               else case lookupFmtLine mFmt idx of
                      Just lnEl -> parseLineEl env phClr Nothing lnEl
                      Nothing   ->
                        ( fmap (\c -> LineStyle (FillSolid c) (ptToTwip64 0.75)
                                        DashSolid CapButt JoinMiter Nothing Nothing) phClr
                        , [] )
      -- Font ref (shape text colour)
      fontClr = child NsA "fontRef" styleEl >>= resolveColorEl (dpTheme env) Nothing
  in (ShapeStyle fill mLn, fontClr, fNotes ++ lNotes)

lookupFmtFill :: Maybe Element -> Int -> Maybe Element
lookupFmtFill Nothing _ = Nothing
lookupFmtFill (Just fmt) idx
  | idx >= 1001 = do
      lst <- child NsA "bgFillStyleLst" fmt
      safeIdx (idx - 1001) (childElems lst)
  | idx >= 1 = do
      lst <- child NsA "fillStyleLst" fmt
      safeIdx (idx - 1) (childElems lst)
  | otherwise = Nothing

lookupFmtLine :: Maybe Element -> Int -> Maybe Element
lookupFmtLine Nothing _ = Nothing
lookupFmtLine (Just fmt) idx
  | idx >= 1 = do
      lst <- child NsA "lnStyleLst" fmt
      safeIdx (idx - 1) (childElems lst)
  | otherwise = Nothing

safeIdx :: Int -> [a] -> Maybe a
safeIdx i xs
  | i < 0 = Nothing
  | otherwise = case drop i xs of
                  (x : _) -> Just x
                  []      -> Nothing

parseSpPrStyle :: DrawParseEnv -> ShapeStyle -> Element -> (ShapeStyle, [String])
parseSpPrStyle env base spPr =
  let (fill, fNotes) = case findFillChild spPr of
                         Nothing     -> (styFill base, [])
                         Just fillEl -> parseFillEl env Nothing fillEl
      (mLn, lNotes) = case child NsA "ln" spPr of
                        Nothing   -> (styLine base, [])
                        Just lnEl -> parseLineEl env Nothing (styLine base) lnEl
  in (ShapeStyle fill mLn, fNotes ++ lNotes)

findFillChild :: Element -> Maybe Element
findFillChild el =
  child NsA "noFill" el
  `orElse` child NsA "solidFill" el
  `orElse` child NsA "gradFill" el
  `orElse` child NsA "blipFill" el
  `orElse` child NsA "pattFill" el

parseFillEl :: DrawParseEnv -> Maybe Color -> Element -> (Fill, [String])
parseFillEl env phClr el
  | elIs NsA "noFill" el = (FillNone, [])
  | elIs NsA "solidFill" el =
      case resolveColorEl (dpTheme env) phClr el of
        Just c  -> (FillSolid c, [])
        Nothing -> (FillNone, [])
  | elIs NsA "gradFill" el =
      let stops0 = case child NsA "gsLst" el of
                     Nothing -> []
                     Just gl -> mapMaybe (parseGradStop (dpTheme env) phClr)
                                         (take maxGradStops (children NsA "gs" gl))
          stops = sortOn (\(Stop pos _) -> pos) stops0
          kind = case child NsA "lin" el of
                   Just lin -> GradLinear (fromMaybe 0 (ownAttr "ang" lin >>= readInt))
                   Nothing -> case child NsA "path" el of
                     Just _  -> GradRadial
                     Nothing -> GradLinear 0
      in if null stops then (FillNone, []) else (FillGradient kind stops, [])
  | elIs NsA "pattFill" el =
      let fg = child NsA "fgClr" el >>= resolveColorEl (dpTheme env) phClr
          bg = child NsA "bgClr" el >>= resolveColorEl (dpTheme env) phClr
          col = case (fg, bg) of
                  (Just (Color r1 g1 b1 a1), Just (Color r2 g2 b2 a2)) ->
                    Just (Color ((r1 + r2) / 2) ((g1 + g2) / 2) ((b1 + b2) / 2) ((a1 + a2) / 2))
                  (Just c, Nothing) -> Just c
                  (Nothing, Just c) -> Just c
                  (Nothing, Nothing) -> Nothing
      in (maybe FillNone FillSolid col, ["pattern fill approximated as solid"])
  | elIs NsA "blipFill" el =
      let (mRef, ns) = parseBlipFill env el
      in case mRef of
           Just ref -> (FillImage ref, ns)
           Nothing  -> (FillNone, ns)
  | otherwise = (FillNone, [])

parseGradStop :: Theme -> Maybe Color -> Element -> Maybe Stop
parseGradStop theme phClr gs = do
  pos100k <- ownAttr "pos" gs >>= readPct100k
  col <- resolveColorEl theme phClr gs
  let pos = max 0 (min 1 (fromIntegral pos100k / 100000.0))
  Just (Stop pos col)

parseBlipFill :: DrawParseEnv -> Element -> (Maybe ImageRef, [String])
parseBlipFill env bf =
  case child NsA "blip" bf of
    Nothing -> (Nothing, ["blipFill missing blip"])
    Just blip ->
      let mSvgPart = findSvgBlip env blip
          mRasterRes = case attr NsR "embed" blip of
                         Nothing -> Nothing
                         Just rid -> Just (dpRels env rid)
          crop = case child NsA "srcRect" bf of
                   Nothing -> noCrop
                   Just sr -> Crop (clampCrop (ownAttr "l" sr >>= readPct100k))
                                   (clampCrop (ownAttr "t" sr >>= readPct100k))
                                   (clampCrop (ownAttr "r" sr >>= readPct100k))
                                   (clampCrop (ownAttr "b" sr >>= readPct100k))
          alpha = case child NsA "alphaModFix" blip >>= ownAttr "amt" >>= readPct100k of
                    Just a  -> max 0 (min 100000 a)
                    Nothing -> 100000
      in case mRasterRes of
           Just (RelPart p _) ->
             let low = T.toLower p
             in if T.isSuffixOf ".emf" low || T.isSuffixOf ".wmf" low
                  then case mSvgPart of
                         Just svgP -> (Just (ImageRef T.empty (Just svgP) ImgSvg crop alpha), [])
                         Nothing ->
                           let tag = if T.isSuffixOf ".emf" low then "EMF picture not supported"
                                     else "WMF picture not supported"
                           in (Nothing, [tag])
                  else
                    let kind = if isJust mSvgPart then ImgSvg else ImgRaster
                    in (Just (ImageRef (T.copy p) mSvgPart kind crop alpha), [])
           Just (RelExternal _) ->
             case mSvgPart of
               Just svgP -> (Just (ImageRef T.empty (Just svgP) ImgSvg crop alpha), [])
               Nothing   -> (Nothing, ["external image not loaded"])
           _ ->
             case mSvgPart of
               Just svgP -> (Just (ImageRef T.empty (Just svgP) ImgSvg crop alpha), [])
               Nothing   -> (Nothing, ["missing image relationship"])
  where
    clampCrop Nothing  = 0
    clampCrop (Just x) = max (-100000) (min 100000 x)

findSvgBlip :: DrawParseEnv -> Element -> Maybe Text
findSvgBlip env blip = do
  extLst <- child NsA "extLst" blip
  svgEl <- firstJust (child NsAsvg "svgBlip") (children NsA "ext" extLst)
  rid <- attr NsR "embed" svgEl
  case dpRels env rid of
    RelPart p _ -> Just (T.copy p)
    _           -> Nothing

parseLineEl :: DrawParseEnv -> Maybe Color -> Maybe LineStyle -> Element -> (Maybe LineStyle, [String])
parseLineEl env phClr mBase lnEl
  | isJust (child NsA "noFill" lnEl) = (Nothing, [])
  | otherwise =
      let (mFill, fNotes) = case findFillChild lnEl of
                              Just fEl ->
                                let (f, ns) = parseFillEl env phClr fEl
                                in (if f == FillNone then Nothing else Just f, ns)
                              Nothing -> (fmap lnFill mBase, [])
      in case mFill of
           Nothing -> (Nothing, fNotes)
           Just fill ->
             let w = max 0 (min (ptToTwip64 1584) (fromMaybe (maybe (emuToTwip64 9525) lnWidth mBase)
                                      (ownAttr "w" lnEl >>= readEmu)))
                 dash = parseDashEl (maybe DashSolid lnDash mBase) lnEl
                 cap = case ownAttr "cap" lnEl of
                         Just "rnd"  -> CapRound
                         Just "sq"   -> CapSquare
                         Just "flat" -> CapButt
                         _           -> maybe CapButt lnCap mBase
                 join' | isJust (child NsA "round" lnEl) = JoinRound
                       | isJust (child NsA "bevel" lnEl) = JoinBevel
                       | isJust (child NsA "miter" lnEl) = JoinMiter
                       | otherwise                       = maybe JoinMiter lnJoin mBase
                 hd = case child NsA "headEnd" lnEl of
                        Just ae -> parseArrowEnd ae
                        Nothing -> mBase >>= lnHead
                 tl = case child NsA "tailEnd" lnEl of
                        Just ae -> parseArrowEnd ae
                        Nothing -> mBase >>= lnTail
             in (Just (LineStyle fill w dash cap join' hd tl), fNotes)

parseDashEl :: DashKind -> Element -> DashKind
parseDashEl def lnEl
  | Just pd <- child NsA "prstDash" lnEl =
      case valOf pd of
        Just "solid"          -> DashSolid
        Just "dot"            -> DashDot
        Just "dash"           -> DashDash
        Just "lgDash"         -> DashLgDash
        Just "dashDot"        -> DashDashDot
        Just "lgDashDot"      -> DashLgDashDot
        Just "lgDashDotDot"   -> DashLgDashDotDot
        Just "sysDot"         -> DashSysDot
        Just "sysDash"        -> DashSysDash
        Just "sysDashDot"     -> DashDashDot
        Just "sysDashDotDot"  -> DashLgDashDotDot
        _                     -> def
  | Just cd <- child NsA "custDash" lnEl =
      let ds = concatMap (\e ->
                 let d = max 0 (fromMaybe 100000 (ownAttr "d" e >>= readPct100k))
                     s = max 0 (fromMaybe 100000 (ownAttr "sp" e >>= readPct100k))
                 in [d, s])
               (take (maxDashEntries `div` 2) (children NsA "ds" cd))
      in if null ds then def else DashCustom ds
  | otherwise = def

parseArrowEnd :: Element -> Maybe ArrowEnd
parseArrowEnd el = do
  ty <- ownAttr "type" el >>= \case
          "triangle" -> Just ArrowTriangle
          "stealth"  -> Just ArrowStealth
          "diamond"  -> Just ArrowDiamond
          "oval"     -> Just ArrowOval
          "arrow"    -> Just ArrowOpen
          _          -> Nothing
  let sz a = case ownAttr a el of
               Just "sm" -> ArrowSm
               Just "lg" -> ArrowLg
               _         -> ArrowMed
  Just (ArrowEnd ty (sz "w") (sz "len"))

------------------------------------------------------------------------------
-- Colour parsing and ECMA-376 colour transforms

-- | Resolve the first DrawingML colour child of an element against a 'Theme'
-- and optional placeholder colour (@phClr@), applying all child colour
-- transforms (@lumMod@, @lumOff@, @tint@, @shade@, @alpha@, @satMod@, etc.).
resolveColorEl :: Theme -> Maybe Color -> Element -> Maybe Color
resolveColorEl theme phClr parent =
  firstJust resolveOne (childElems parent)
  where
    resolveOne c
      | elIs NsA "srgbClr" c =
          fmap (applyColorMods c) (valOf c >>= readHexColor)
      | elIs NsA "scrgbClr" c =
          let r = fromMaybe 0 (ownAttr "r" c >>= readPct100k)
              g = fromMaybe 0 (ownAttr "g" c >>= readPct100k)
              b = fromMaybe 0 (ownAttr "b" c >>= readPct100k)
              col = Color (clamp01 (fromIntegral r / 100000.0))
                          (clamp01 (fromIntegral g / 100000.0))
                          (clamp01 (fromIntegral b / 100000.0)) 1
          in Just (applyColorMods c col)
      | elIs NsA "schemeClr" c =
          fmap (applyColorMods c) (valOf c >>= lookupSchemeColor theme phClr)
      | elIs NsA "prstClr" c =
          fmap (applyColorMods c) (valOf c >>= lookupPresetColor)
      | elIs NsA "sysClr" c =
          let col = (ownAttr "lastClr" c >>= readHexColor)
                    `orElse` (valOf c >>= lookupSysColor)
          in fmap (applyColorMods c) col
      | elIs NsA "hslClr" c =
          let h = fromMaybe 0 (ownAttr "hue" c >>= readInt)
              s = fromMaybe 0 (ownAttr "sat" c >>= readPct100k)
              l = fromMaybe 0 (ownAttr "lum" c >>= readPct100k)
              col = hslToRgb (fromIntegral h / 21600000.0)
                             (clamp01 (fromIntegral s / 100000.0))
                             (clamp01 (fromIntegral l / 100000.0)) 1
          in Just (applyColorMods c col)
      | otherwise = Nothing

lookupSchemeColor :: Theme -> Maybe Color -> Text -> Maybe Color
lookupSchemeColor th phClr name = case name of
  "dk1"      -> Just (thDk1 th)
  "tx1"      -> Just (thDk1 th)
  "lt1"      -> Just (thLt1 th)
  "bg1"      -> Just (thLt1 th)
  "dk2"      -> Just (thDk2 th)
  "tx2"      -> Just (thDk2 th)
  "lt2"      -> Just (thLt2 th)
  "bg2"      -> Just (thLt2 th)
  "accent1"  -> safeIdx 0 (thAccents th)
  "accent2"  -> safeIdx 1 (thAccents th)
  "accent3"  -> safeIdx 2 (thAccents th)
  "accent4"  -> safeIdx 3 (thAccents th)
  "accent5"  -> safeIdx 4 (thAccents th)
  "accent6"  -> safeIdx 5 (thAccents th)
  "hlink"    -> Just (thHlink th)
  "folHlink" -> Just (thFolHlink th)
  "phClr"    -> phClr
  _          -> Nothing

lookupSysColor :: Text -> Maybe Color
lookupSysColor v = case v of
  "windowText" -> Just black
  "window"     -> Just white
  "btnFace"    -> Just (Color 0.94 0.94 0.94 1)
  "btnText"    -> Just black
  "highlight"  -> Just (Color 0.0 0.47 0.84 1)
  _            -> Just black

lookupPresetColor :: Text -> Maybe Color
lookupPresetColor name = M.lookup (T.toLower (T.strip name)) presetColors

presetColors :: M.Map Text Color
presetColors = M.fromList
  [ ("black", rgb 0 0 0), ("white", rgb 255 255 255)
  , ("red", rgb 255 0 0), ("green", rgb 0 128 0), ("blue", rgb 0 0 255)
  , ("yellow", rgb 255 255 0), ("cyan", rgb 0 255 255), ("magenta", rgb 255 0 255)
  , ("aqua", rgb 0 255 255), ("fuchsia", rgb 255 0 255), ("lime", rgb 0 255 0)
  , ("gray", rgb 128 128 128), ("grey", rgb 128 128 128)
  , ("dkgray", rgb 169 169 169), ("darkgray", rgb 169 169 169)
  , ("ltgray", rgb 211 211 211), ("lightgray", rgb 211 211 211)
  , ("silver", rgb 192 192 192), ("maroon", rgb 128 0 0), ("olive", rgb 128 128 0)
  , ("navy", rgb 0 0 128), ("purple", rgb 128 0 128), ("teal", rgb 0 128 128)
  , ("orange", rgb 255 165 0), ("brown", rgb 165 42 42), ("pink", rgb 255 192 203)
  , ("gold", rgb 255 215 0), ("coral", rgb 255 127 80), ("crimson", rgb 220 20 60)
  , ("dkblue", rgb 0 0 139), ("darkblue", rgb 0 0 139)
  , ("dkgreen", rgb 0 100 0), ("darkgreen", rgb 0 100 0)
  , ("dkred", rgb 139 0 0), ("darkred", rgb 139 0 0)
  , ("ltblue", rgb 173 216 230), ("lightblue", rgb 173 216 230)
  , ("ltgreen", rgb 144 238 144), ("lightgreen", rgb 144 238 144)
  , ("indigo", rgb 75 0 130), ("violet", rgb 238 130 238), ("turquoise", rgb 64 224 208)
  , ("beige", rgb 245 245 220), ("ivory", rgb 255 255 240), ("khaki", rgb 240 230 140)
  , ("salmon", rgb 250 128 114), ("tan", rgb 210 180 140), ("wheat", rgb 245 222 179)
  , ("skyblue", rgb 135 206 235), ("steelblue", rgb 70 130 180), ("slategray", rgb 112 128 144)
  ]
  where
    rgb :: Int -> Int -> Int -> Color
    rgb r g b = Color (fromIntegral r / 255) (fromIntegral g / 255) (fromIntegral b / 255) 1

applyColorMods :: Element -> Color -> Color
applyColorMods clrEl col0 = foldl' step col0 (take 32 (childElems clrEl))
  where
    pct e = fmap (\n -> fromIntegral n / 100000.0) (valOf e >>= readPct100k)
    step c@(Color r g b a) e =
      case elLocal e of
        "alpha"    -> maybe c (\v -> Color r g b (clamp01 v)) (pct e)
        "alphaMod" -> maybe c (\v -> Color r g b (clamp01 (a * v))) (pct e)
        "alphaOff" -> maybe c (\v -> Color r g b (clamp01 (a + v))) (pct e)
        "tint"     -> maybe c (\v -> let f = clamp01 v
                                     in Color (clamp01 (r * f + (1 - f)))
                                              (clamp01 (g * f + (1 - f)))
                                              (clamp01 (b * f + (1 - f))) a) (pct e)
        "shade"    -> maybe c (\v -> let f = clamp01 v
                                     in Color (clamp01 (r * f)) (clamp01 (g * f)) (clamp01 (b * f)) a) (pct e)
        "lum"      -> maybe c (\v -> modHsl c (\h s _ -> (h, s, clamp01 v))) (pct e)
        "lumMod"   -> maybe c (\v -> modHsl c (\h s l -> (h, s, clamp01 (l * v)))) (pct e)
        "lumOff"   -> maybe c (\v -> modHsl c (\h s l -> (h, s, clamp01 (l + v)))) (pct e)
        "sat"      -> maybe c (\v -> modHsl c (\h _ l -> (h, clamp01 v, l))) (pct e)
        "satMod"   -> maybe c (\v -> modHsl c (\h s l -> (h, clamp01 (s * v), l))) (pct e)
        "satOff"   -> maybe c (\v -> modHsl c (\h s l -> (h, clamp01 (s + v), l))) (pct e)
        "hue"      -> maybe c (\v -> modHsl c (\_ s l -> (wrap01 (fromIntegral v / 21600000.0), s, l)))
                            (valOf e >>= readInt)
        "hueMod"   -> maybe c (\v -> modHsl c (\h s l -> (wrap01 (h * v), s, l))) (pct e)
        "hueOff"   -> maybe c (\v -> modHsl c (\h s l -> (wrap01 (h + fromIntegral v / 21600000.0), s, l)))
                            (valOf e >>= readInt)
        "red"      -> maybe c (\v -> Color (clamp01 v) g b a) (pct e)
        "redMod"   -> maybe c (\v -> Color (clamp01 (r * v)) g b a) (pct e)
        "redOff"   -> maybe c (\v -> Color (clamp01 (r + v)) g b a) (pct e)
        "green"    -> maybe c (\v -> Color r (clamp01 v) b a) (pct e)
        "greenMod" -> maybe c (\v -> Color r (clamp01 (g * v)) b a) (pct e)
        "greenOff" -> maybe c (\v -> Color r (clamp01 (g + v)) b a) (pct e)
        "blue"     -> maybe c (\v -> Color r g (clamp01 v) a) (pct e)
        "blueMod"  -> maybe c (\v -> Color r g (clamp01 (b * v)) a) (pct e)
        "blueOff"  -> maybe c (\v -> Color r g (clamp01 (b + v)) a) (pct e)
        "comp"     -> modHsl c (\h s l -> (wrap01 (h + 0.5), s, l))
        "inv"      -> Color (1 - r) (1 - g) (1 - b) a
        "gray"     -> let y = clamp01 (0.2126 * r + 0.7152 * g + 0.0722 * b)
                      in Color y y y a
        "gamma"    -> Color (clamp01 (r ** (1 / 2.2))) (clamp01 (g ** (1 / 2.2))) (clamp01 (b ** (1 / 2.2))) a
        "invGamma" -> Color (clamp01 (r ** 2.2)) (clamp01 (g ** 2.2)) (clamp01 (b ** 2.2)) a
        _          -> c

modHsl :: Color -> (Double -> Double -> Double -> (Double, Double, Double)) -> Color
modHsl (Color r g b a) f =
  let (h, s, l) = rgbToHsl r g b
      (h', s', l') = f h s l
  in hslToRgb h' s' l' a

rgbToHsl :: Double -> Double -> Double -> (Double, Double, Double)
rgbToHsl r g b =
  let mx = max r (max g b)
      mn = min r (min g b)
      l = (mx + mn) / 2
      d = mx - mn
  in if d < 1e-12
       then (0, 0, l)
       else
         let s = if l > 0.5 then d / (2 - mx - mn) else d / (mx + mn)
             h0 | mx == r   = (g - b) / d + (if g < b then 6 else 0)
                | mx == g   = (b - r) / d + 2
                | otherwise = (r - g) / d + 4
         in (wrap01 (h0 / 6), clamp01 s, clamp01 l)

hslToRgb :: Double -> Double -> Double -> Double -> Color
hslToRgb h0 s l a
  | s <= 1e-12 = Color l l l a
  | otherwise =
      let h = wrap01 h0
          q = if l < 0.5 then l * (1 + s) else l + s - l * s
          p = 2 * l - q
          hue2rgb t0 =
            let t = wrap01 t0
            in if t < 1 / 6 then p + (q - p) * 6 * t
               else if t < 1 / 2 then q
               else if t < 2 / 3 then p + (q - p) * (2 / 3 - t) * 6
               else p
      in Color (clamp01 (hue2rgb (h + 1 / 3)))
               (clamp01 (hue2rgb h))
               (clamp01 (hue2rgb (h - 1 / 3)))
               (clamp01 a)

clamp01 :: Double -> Double
clamp01 x
  | isNaN x || x <= 0 = 0
  | x >= 1            = 1
  | otherwise         = x

wrap01 :: Double -> Double
wrap01 x
  | isNaN x || isInfinite x = 0
  | otherwise = x - fromIntegral (floor x :: Int)

------------------------------------------------------------------------------
-- Text boxes (wps:txbx / w:txbxContent and SmartArt dsp:txBody / a:txBody)

parseShapeTextBox :: DrawParseEnv -> Maybe Color -> Element -> (Maybe TextBox, [String])
parseShapeTextBox env fontClr el
  | Just txbx <- child NsWps "txbx" el
  , Just content <- child NsW "txbxContent" txbx =
      let blocks = dpTextBox env fontClr content
          mBodyPr = child NsWps "bodyPr" el `orElse` child NsA "bodyPr" el
          (iL, iT, iR, iB, va, dir, wrp, bNotes) = parseBodyPr mBodyPr
      in (Just (TextBox blocks iL iT iR iB va dir wrp), bNotes)
  | Just txBody <- child NsDsp "txBody" el `orElse` child NsA "txBody" el =
      let blocks = parseDmlTxBody env fontClr txBody
          mBodyPr = child NsA "bodyPr" txBody
          (iL, iT, iR, iB, va, dir, wrp, bNotes) = parseBodyPr mBodyPr
      in if Seq.null blocks
           then (Nothing, bNotes)
           else (Just (TextBox blocks iL iT iR iB va dir wrp), bNotes)
  | otherwise = (Nothing, [])

parseBodyPr :: Maybe Element -> (Twip64, Twip64, Twip64, Twip64, VAlign, TextDir, Bool, [String])
parseBodyPr Nothing =
  (emuToTwip64 91440, emuToTwip64 45720, emuToTwip64 91440, emuToTwip64 45720, VaTop, TdLrTb, True, [])
parseBodyPr (Just bp) =
  let iL = max 0 (fromMaybe (emuToTwip64 91440) (ownAttr "lIns" bp >>= readEmu))
      iT = max 0 (fromMaybe (emuToTwip64 45720) (ownAttr "tIns" bp >>= readEmu))
      iR = max 0 (fromMaybe (emuToTwip64 91440) (ownAttr "rIns" bp >>= readEmu))
      iB = max 0 (fromMaybe (emuToTwip64 45720) (ownAttr "bIns" bp >>= readEmu))
      va = case ownAttr "anchor" bp of
             Just "ctr" -> VaCenter
             Just "b"   -> VaBottom
             _          -> VaTop
      wrp = ownAttr "wrap" bp /= Just "none"
      (dir, notes) = case ownAttr "vert" bp of
                       Just "vert"        -> (TdTbRl, ["vertical text box"])
                       Just "eaVert"      -> (TdTbRl, ["vertical text box"])
                       Just "wordArtVert" -> (TdTbRl, ["vertical text box"])
                       Just "vert270"     -> (TdBtLr, ["vertical text box"])
                       Just "mongolianVert" -> (TdTbRl, ["vertical text box"])
                       _                  -> (TdLrTb, [])
      -- a:spAutoFit is explicitly ignored per contract (a:ext is authoritative)
  in (iL, iT, iR, iB, va, dir, wrp, notes)

-- Map DrawingML <a:txBody> (used in SmartArt nodes) to Seq Block.
parseDmlTxBody :: DrawParseEnv -> Maybe Color -> Element -> Seq Block
parseDmlTxBody env fontClr txBody =
  let baseRp0 = dpBase env
      baseRp = case fontClr of
                 Just c  -> baseRp0 { rpColor = Just c }
                 Nothing -> baseRp0
      pars = take maxTxBodyPars (children NsA "p" txBody)
  in Seq.fromList [ BPar (parseDmlPar env baseRp pEl) | pEl <- pars ]

parseDmlPar :: DrawParseEnv -> RunProps -> Element -> Par
parseDmlPar env baseRp pEl =
  let mPPr = child NsA "pPr" pEl
      align = case mPPr >>= ownAttr "algn" of
                Just "ctr"  -> AlCenter
                Just "r"    -> AlRight
                Just "just" -> AlBoth
                Just "dist" -> AlDistribute
                _           -> AlLeft
      defRp = maybe baseRp (applyDmlRPr env baseRp) (mPPr >>= child NsA "defRPr")
      pp = defaultParProps { ppAlign = align }
      inlines = concatMap (parseDmlInline env defRp) (childElems pEl)
  in Par pp (-1) Nothing defRp (Seq.fromList inlines) Seq.empty

parseDmlInline :: DrawParseEnv -> RunProps -> Element -> [Inline]
parseDmlInline env defRp el
  | elIs NsA "r" el =
      let rp = maybe defRp (applyDmlRPr env defRp) (child NsA "rPr" el)
          txt = maybe T.empty textOf (child NsA "t" el)
      in if T.null txt then [] else splitRun rp txt
  | elIs NsA "fld" el =
      let rp = maybe defRp (applyDmlRPr env defRp) (child NsA "rPr" el)
          txt = maybe T.empty textOf (child NsA "t" el)
      in if T.null txt then [] else splitRun rp txt
  | elIs NsA "br" el =
      let rp = maybe defRp (applyDmlRPr env defRp) (child NsA "rPr" el)
      in [IBreak rp (BrLine ClearNone)]
  | otherwise = []
  where
    splitRun rp t
      | T.null t = []
      | otherwise =
          let (h, r) = T.splitAt maxRunChars t
          in IRun rp (T.copy h) : splitRun rp r

applyDmlRPr :: DrawParseEnv -> RunProps -> Element -> RunProps
applyDmlRPr env rp rPr =
  let szHp = case ownAttr "sz" rPr >>= readInt of
               Just s100 -> max 2 (min 3276 (s100 `div` 50))
               Nothing   -> rpSizeHp rp
      bold = maybe (rpBold rp) (readOnOff . Just) (ownAttr "b" rPr)
      ital = maybe (rpItalic rp) (readOnOff . Just) (ownAttr "i" rPr)
      ul = case ownAttr "u" rPr of
             Just "none" -> UlNone
             Just "dbl"  -> UlDouble
             Just "sng"  -> UlSingle
             Just _      -> UlSingle
             Nothing     -> rpUnderline rp
      strike = case ownAttr "strike" rPr of
                 Just "noStrike"  -> StrikeNone
                 Just "dblStrike" -> StrikeDouble
                 Just "sngStrike" -> StrikeSingle
                 _                -> rpStrike rp
      col = case child NsA "solidFill" rPr >>= resolveColorEl (dpTheme env) Nothing of
              Just c  -> Just c
              Nothing -> rpColor rp
      fonts = case child NsA "latin" rPr >>= ownAttr "typeface" of
                Just tf | not (T.null tf) ->
                  let fam = T.copy (resolveThemeFont (dpTheme env) tf)
                  in (rpFonts rp) { rfAscii = fam, rfHAnsi = fam }
                _ -> rpFonts rp
  in rp { rpFonts = fonts, rpSizeHp = szHp, rpBold = bold, rpItalic = ital
        , rpUnderline = ul, rpStrike = strike, rpColor = col }

resolveThemeFont :: Theme -> Text -> Text
resolveThemeFont th tf
  | tf == "+mj-lt" = thMajorLatin th
  | tf == "+mn-lt" = thMinorLatin th
  | tf == "+mj-ea" = if T.null (thMajorEA th) then thMajorLatin th else thMajorEA th
  | tf == "+mn-ea" = if T.null (thMinorEA th) then thMinorLatin th else thMinorEA th
  | tf == "+mj-cs" = if T.null (thMajorCs th) then thMajorLatin th else thMajorCs th
  | tf == "+mn-cs" = if T.null (thMinorCs th) then thMinorLatin th else thMinorCs th
  | otherwise      = tf

------------------------------------------------------------------------------
-- Rendering (frozen types & signature)

-- | What a text box asks of the block-layout callback.
data BoxSpec = BoxSpec
  { bsWidth      :: !Twip64
  , bsWrap       :: !Bool
  , bsBackground :: !(Maybe Color)
  } deriving (Eq, Show)

-- | A story laid out in a column: what the block-layout callback returns.
data BoxLayout = BoxLayout
  { blHeight :: !Twip64
  , blCmds   :: [Cmd]
  , blNotes  :: [String]
  } deriving (Show)

-- | What 'renderDrawing' needs from the painter.
data DrawEnv = DrawEnv
  { deKit    :: TextKit
  , deLayout :: BoxSpec -> Seq Block -> BoxLayout
  , deImage  :: ImageRef -> Maybe Image
  , deSvg    :: ImageRef -> Maybe Scene
  , deObject :: Object -> Twip64 -> Twip64 -> ObjResult
  , deBase   :: RunProps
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

-- | Draw a drawing into a box of the given width and height.
-- 'orW' and 'orH' are the size given (clamped at 0), 'orBase' equals 'orH',
-- commands are in object-local points, nesting is bounded by
-- 'maxShapeNestDepth', and degenerate inputs never throw.
renderDrawing :: DrawEnv -> Drawing -> Twip64 -> Twip64 -> ObjResult
renderDrawing env dr w0 h0 =
  let w = max 0 w0
      h = max 0 h0
  in if w <= 0 && h <= 0
       then emptyObj w h
       else
         let shapes = take maxShapesPerDrawing (drShapes dr)
             capNote = if length (drShapes dr) > maxShapesPerDrawing
                         then ["drawing shape count capped"] else []
             (rawCmds, rawNotes) = renderShapeList env 0 shapes
             dw = drW dr
             dh = drH dr
             sx = if dw > 0 && w > 0 then twip64ToPt w / twip64ToPt dw else 1
             sy = if dh > 0 && h > 0 then twip64ToPt h / twip64ToPt dh else 1
             cmds
               | null rawCmds = []
               | (sx /= 1 || sy /= 1) && isFinite sx && isFinite sy && sx > 0 && sy > 0 =
                   [CTransform (scaleA sx sy) rawCmds]
               | otherwise = rawCmds
         in ObjResult w h h cmds (dedupNotes (capNote ++ rawNotes))

renderShapeList :: DrawEnv -> Int -> [Shape] -> ([Cmd], [String])
renderShapeList env depth shapes =
  let (css, nss) = unzip (map (renderShape env depth) shapes)
  in (concat css, dedupNotes (concat nss))

renderShape :: DrawEnv -> Int -> Shape -> ([Cmd], [String])
renderShape env depth (Shape xf kind)
  | depth >= maxShapeNestDepth = ([], ["shape nesting depth cap reached"])
  | otherwise =
      let bw = max 0 (twip64ToPt (xfW xf))
          bh = max 0 (twip64ToPt (xfH xf))
          mat = xfrmToAffine xf
      in case kind of
           SkGroup chXf kids ->
             if xfW chXf <= 0 || xfH chXf <= 0 || bw <= 0 || bh <= 0
               then ([], [])
               else
                 let sx = bw / twip64ToPt (xfW chXf)
                     sy = bh / twip64ToPt (xfH chXf)
                     chMat = scaleA sx sy
                             `composeA` translateA (-twip64ToPt (xfX chXf)) (-twip64ToPt (xfY chXf))
                     grpMat = mat `composeA` chMat
                     (kCmds, kNotes) = renderShapeList env (depth + 1) (take maxShapesPerDrawing kids)
                 in if null kCmds
                      then ([], kNotes)
                      else ([CTransform grpMat kCmds], kNotes)

           SkGeom geom style mTb ->
             let (gCmds, gNotes, mTr) = renderGeom env geom style bw bh
                 (tCmds, tNotes) = case mTb of
                   Nothing -> ([], [])
                   Just tb -> renderTextBox env xf style mTr tb bw bh
                 allCmds = gCmds ++ tCmds
             in if null allCmds
                  then ([], gNotes ++ tNotes)
                  else ([CTransform mat allCmds], gNotes ++ tNotes)

           SkPicture imgRef style ->
             if bw <= 0 || bh <= 0
               then ([], [])
               else
                 let (pCmds, pNotes) = drawImageRef env imgRef bw bh
                     lnCmds = case styLine style of
                                Nothing -> []
                                Just ls -> strokeEvalPath (rectPath 0 0 bw bh) ls bw bh
                 in ([CTransform mat (pCmds ++ lnCmds)], pNotes)

           SkWordArt txt rp style ->
             if T.null txt || bw <= 0 || bh <= 0
               then ([], [])
               else
                 let (waCmds, waNotes) = renderWordArt env txt rp style bw bh
                 in if null waCmds then ([], waNotes) else ([CTransform mat waCmds], waNotes)

           SkObject obj ->
             let ow = max 0 (xfW xf)
                 oh = max 0 (xfH xf)
             in if ow <= 0 || oh <= 0
                  then ([], [])
                  else
                    let res = case obj of
                                ObjPlaceholder lbl ->
                                  placeholderObj (deKit env) (deBase env) ow oh lbl
                                ObjDrawing subDr ->
                                  renderDrawing env subDr ow oh
                                ObjImage imgRef ->
                                  let (cs, ns) = drawImageRef env imgRef bw bh
                                  in ObjResult ow oh oh cs ns
                                _ ->
                                  deObject env obj ow oh
                    in if null (orCmds res)
                         then ([], orNotes res)
                         else ([CTransform mat (orCmds res)], orNotes res)

-- | Convert a shape's 'Xfrm' (position, extent, flips before rotation about
-- the box centre) to an 'Affine' mapping @[0..bw] × [0..bh]@ into parent space.
xfrmToAffine :: Xfrm -> Affine
xfrmToAffine xf =
  let x = twip64ToPt (xfX xf)
      y = twip64ToPt (xfY xf)
      bw = max 0 (twip64ToPt (xfW xf))
      bh = max 0 (twip64ToPt (xfH xf))
      cx = bw / 2
      cy = bh / 2
      sx = if xfFlipH xf then -1 else 1
      sy = if xfFlipV xf then -1 else 1
      rad = angleRad (xfRot xf)
  in translateA (x + cx) (y + cy)
     `composeA` rotateA rad
     `composeA` scaleA sx sy
     `composeA` translateA (-cx) (-cy)

------------------------------------------------------------------------------
-- Geometry, fills, strokes, arrowheads

renderGeom :: DrawEnv -> ShapeGeom -> ShapeStyle -> Double -> Double -> ([Cmd], [String], Maybe Rect)
renderGeom env geom style bw bh =
  case geom of
    GeomNone -> ([], [], Just (Rect 0 0 bw bh))
    GeomPreset name avs ->
      let gr = evalPreset name avs bw bh
          (cs, ns) = renderEvalPaths env (grPaths gr) style bw bh
      in (cs, grNotes gr ++ ns, grTextRect gr)
    GeomCustom avs gds paths ->
      let gr = evalCustom avs gds paths bw bh
          (cs, ns) = renderEvalPaths env (grPaths gr) style bw bh
      in (cs, grNotes gr ++ ns, grTextRect gr)

renderEvalPaths :: DrawEnv -> [EvalPath] -> ShapeStyle -> Double -> Double -> ([Cmd], [String])
renderEvalPaths env eps style bw bh =
  let one ep =
        let (fcs, fns) = case epFillMode ep of
                           FmNone -> ([], [])
                           fm     -> fillEvalPath env (epPath ep) (styFill style) fm bw bh
            scs = if epStroked ep
                    then maybe [] (\ls -> strokeEvalPath (epPath ep) ls bw bh) (styLine style)
                    else []
        in (fcs ++ scs, fns)
      (css, nss) = unzip (map one eps)
  in (concat css, dedupNotes (concat nss))

fillEvalPath :: DrawEnv -> Path -> Fill -> FillMod -> Double -> Double -> ([Cmd], [String])
fillEvalPath env path fill fm bw bh
  | null path = ([], [])
  | otherwise = case fill of
      FillNone -> ([], [])
      FillSolid col ->
        ([CFill identityA NonZero (PSolid (applyFillMod fm col)) path], [])
      FillGradient kind stops ->
        case makeGradientPaint kind stops fm bw bh of
          Nothing -> ([], [])
          Just pt -> ([CFill identityA NonZero pt path], [])
      FillImage imgRef ->
        if bw <= 0 || bh <= 0
          then ([], [])
          else
            let (ics, ins) = drawImageRef env imgRef bw bh
            in if null ics
                 then ([], ins)
                 else ([CClip [ClipShape identityA NonZero path] ics], ins)

applyFillMod :: FillMod -> Color -> Color
applyFillMod fm c@(Color r g b a) = case fm of
  FmNone        -> c
  FmNorm        -> c
  FmLighten     -> Color (clamp01 (r * 0.6 + 0.4)) (clamp01 (g * 0.6 + 0.4)) (clamp01 (b * 0.6 + 0.4)) a
  FmLightenLess -> Color (clamp01 (r * 0.8 + 0.2)) (clamp01 (g * 0.8 + 0.2)) (clamp01 (b * 0.8 + 0.2)) a
  FmDarken      -> Color (clamp01 (r * 0.6)) (clamp01 (g * 0.6)) (clamp01 (b * 0.6)) a
  FmDarkenLess  -> Color (clamp01 (r * 0.8)) (clamp01 (g * 0.8)) (clamp01 (b * 0.8)) a

makeGradientPaint :: GradKind -> [Stop] -> FillMod -> Double -> Double -> Maybe Paint
makeGradientPaint _ [] _ _ _ = Nothing
makeGradientPaint _ [Stop _ c] fm _ _ = Just (PSolid (applyFillMod fm c))
makeGradientPaint kind stops0 fm bw bh =
  let stops = [ Stop (clamp01 pos) (applyFillMod fm c) | Stop pos c <- stops0 ]
      cx = bw / 2
      cy = bh / 2
  in case kind of
       GradLinear ang ->
         let rad = angleRad ang
             dx = cos rad
             dy = sin rad
             proj = max 1e-6 (abs (dx * cx) + abs (dy * cy))
             p0 = Pt (cx - dx * proj) (cy - dy * proj)
             p1 = Pt (cx + dx * proj) (cy + dy * proj)
         in Just (PLinear identityA p0 p1 stops SpreadPad)
       GradRadial ->
         let rad = max 1e-6 (sqrt (cx * cx + cy * cy))
         in Just (PRadial identityA (Pt cx cy) 0 (Pt cx cy) rad stops SpreadPad)

strokeEvalPath :: Path -> LineStyle -> Double -> Double -> [Cmd]
strokeEvalPath path ls bw bh
  | null path = []
  | otherwise =
      let mPaint = case lnFill ls of
                     FillNone -> Nothing
                     FillSolid c -> Just (PSolid c)
                     FillGradient k ss -> makeGradientPaint k ss FmNorm bw bh
                     FillImage _ -> Just (PSolid black)
      in case mPaint of
           Nothing -> []
           Just paint ->
             let lw = max 0 (min 1584.0 (twip64ToPt (lnWidth ls)))
                 dashes = dashArray (lnDash ls) (max 0.5 lw)
                 ss = StrokeStyle lw (lnCap ls) (lnJoin ls) 8 dashes 0 False
                 mainStroke = CStroke identityA ss paint path
                 arrows = renderArrowheads path ls paint lw
             in mainStroke : arrows

dashArray :: DashKind -> Double -> [Double]
dashArray dk du = case dk of
  DashSolid        -> []
  DashDot          -> [du, 3 * du]
  DashDash         -> [4 * du, 3 * du]
  DashLgDash       -> [8 * du, 3 * du]
  DashDashDot      -> [4 * du, 3 * du, du, 3 * du]
  DashLgDashDot    -> [8 * du, 3 * du, du, 3 * du]
  DashLgDashDotDot -> [8 * du, 3 * du, du, 3 * du, du, 3 * du]
  DashSysDot       -> [du, du]
  DashSysDash      -> [3 * du, du]
  DashCustom xs    -> [ max 0.1 (fromIntegral x / 100000.0 * du) | x <- take maxDashEntries xs ]

renderArrowheads :: Path -> LineStyle -> Paint -> Double -> [Cmd]
renderArrowheads path ls paint lw
  | isNothing (lnHead ls) && isNothing (lnTail ls) = []
  | hasClose path = []
  | otherwise =
      let mStart = pathStartTangent path
          mEnd   = pathEndTangent path
          headCmds = case (lnHead ls, mStart) of
                       (Just ae, Just (pt, Pt dx dy)) ->
                         drawArrowEnd ae paint lw pt (atan2 (-dy) (-dx))
                       _ -> []
          tailCmds = case (lnTail ls, mEnd) of
                       (Just ae, Just (pt, Pt dx dy)) ->
                         drawArrowEnd ae paint lw pt (atan2 dy dx)
                       _ -> []
      in headCmds ++ tailCmds

hasClose :: Path -> Bool
hasClose = any (\case ClosePath -> True; _ -> False)

pathStartTangent :: Path -> Maybe (Pt, Pt)
pathStartTangent (MoveTo p0 : rest) = go rest
  where
    go (LineTo p1 : _)       | notSame p0 p1 = Just (p0, ptDiff p1 p0)
    go (QuadTo c p1 : _)     | notSame p0 c  = Just (p0, ptDiff c p0)
                             | notSame p0 p1 = Just (p0, ptDiff p1 p0)
    go (CubicTo c1 c2 p1 : _)
                             | notSame p0 c1 = Just (p0, ptDiff c1 p0)
                             | notSame p0 c2 = Just (p0, ptDiff c2 p0)
                             | notSame p0 p1 = Just (p0, ptDiff p1 p0)
    go (_ : xs) = go xs
    go []       = Nothing
pathStartTangent _ = Nothing

pathEndTangent :: Path -> Maybe (Pt, Pt)
pathEndTangent = go Nothing Nothing
  where
    go _ lastTan [] = lastTan
    go _ lastTan (MoveTo p : rs) = go (Just p) lastTan rs
    go cur lastTan (LineTo p : rs) =
      let t = case cur of
                Just c | notSame c p -> Just (p, ptDiff p c)
                _                    -> lastTan
      in go (Just p) t rs
    go cur lastTan (QuadTo c p : rs) =
      let t | notSame c p = Just (p, ptDiff p c)
            | Just p0 <- cur, notSame p0 p = Just (p, ptDiff p p0)
            | otherwise = lastTan
      in go (Just p) t rs
    go cur lastTan (CubicTo c1 c2 p : rs) =
      let t | notSame c2 p = Just (p, ptDiff p c2)
            | notSame c1 p = Just (p, ptDiff p c1)
            | Just p0 <- cur, notSame p0 p = Just (p, ptDiff p p0)
            | otherwise = lastTan
      in go (Just p) t rs
    go cur lastTan (ClosePath : rs) = go cur lastTan rs

notSame :: Pt -> Pt -> Bool
notSame (Pt x1 y1) (Pt x2 y2) = abs (x2 - x1) + abs (y2 - y1) > 1e-6

ptDiff :: Pt -> Pt -> Pt
ptDiff (Pt x2 y2) (Pt x1 y1) = Pt (x2 - x1) (y2 - y1)

drawArrowEnd :: ArrowEnd -> Paint -> Double -> Pt -> Double -> [Cmd]
drawArrowEnd (ArrowEnd ty sw sl) paint lw (Pt tx ty') ang =
  let wEff = max 1.0 lw
      mult ArrowSm  = 2.0
      mult ArrowMed = 3.0
      mult ArrowLg  = 5.0
      aw = mult sw * wEff
      al = mult sl * wEff
      m = translateA tx ty' `composeA` rotateA ang
  in case ty of
       ArrowTriangle ->
         let p = [MoveTo (Pt 0 0), LineTo (Pt (-al) (-aw / 2)), LineTo (Pt (-al) (aw / 2)), ClosePath]
         in [CFill m NonZero paint p]
       ArrowStealth ->
         let p = [ MoveTo (Pt 0 0), LineTo (Pt (-al) (-aw / 2))
                 , LineTo (Pt (-0.65 * al) 0), LineTo (Pt (-al) (aw / 2)), ClosePath ]
         in [CFill m NonZero paint p]
       ArrowDiamond ->
         let p = [ MoveTo (Pt (al / 2) 0), LineTo (Pt 0 (-aw / 2))
                 , LineTo (Pt (-al / 2) 0), LineTo (Pt 0 (aw / 2)), ClosePath ]
         in [CFill m NonZero paint p]
       ArrowOval ->
         let rx = al / 2; ry = aw / 2
             k = 0.5522847498
             p = [ MoveTo (Pt rx 0)
                 , CubicTo (Pt rx (k * ry)) (Pt (k * rx) ry) (Pt 0 ry)
                 , CubicTo (Pt (-k * rx) ry) (Pt (-rx) (k * ry)) (Pt (-rx) 0)
                 , CubicTo (Pt (-rx) (-k * ry)) (Pt (-k * rx) (-ry)) (Pt 0 (-ry))
                 , CubicTo (Pt (k * rx) (-ry)) (Pt rx (-k * ry)) (Pt rx 0)
                 , ClosePath ]
         in [CFill m NonZero paint p]
       ArrowOpen ->
         let p = [MoveTo (Pt (-al) (-aw / 2)), LineTo (Pt 0 0), LineTo (Pt (-al) (aw / 2))]
             ss = defaultStroke { ssWidth = wEff, ssCap = CapRound, ssJoin = JoinMiter }
         in [CStroke m ss paint p]

------------------------------------------------------------------------------
-- Pictures (crop + opacity + SVG preference)

drawImageRef :: DrawEnv -> ImageRef -> Double -> Double -> ([Cmd], [String])
drawImageRef env ref bw bh
  | bw <= 0 || bh <= 0 = ([], [])
  | otherwise =
      let Crop cl ct cr cb = imCrop ref
          fl = fromIntegral cl / 100000.0
          ft = fromIntegral ct / 100000.0
          fr = fromIntegral cr / 100000.0
          fb = fromIntegral cb / 100000.0
          vw = 1.0 - fl - fr
          vh = 1.0 - ft - fb
          op = clamp01 (fromIntegral (imAlpha ref) / 100000.0)
          cropped = cl /= 0 || ct /= 0 || cr /= 0 || cb /= 0
      in if vw <= 1e-4 || vh <= 1e-4 || op <= 0
           then ([], [])
           else
             let sx = bw / vw
                 sy = bh / vh
                 ox = -fl * sx
                 oy = -ft * sy
                 imgMat = translateA ox oy `composeA` scaleA sx sy
                 clipBox cs = if cropped
                                then [CClip [ClipShape identityA NonZero (rectPath 0 0 bw bh)] cs]
                                else cs
             in case deSvg env ref of
                  Just sc ->
                    let Rect rx0 ry0 rx1 ry1 = scBounds sc
                        sw = rx1 - rx0
                        sh = ry1 - ry0
                    in if sw <= 1e-6 || sh <= 1e-6
                         then ([], scNotes sc)
                         else
                           let svgMat = imgMat `composeA` scaleA (1 / sw) (1 / sh)
                                               `composeA` translateA (-rx0) (-ry0)
                               inner = [CTransform svgMat (scCmds sc)]
                               withOp = if op < 1 - 1e-4
                                          then [CGroup defaultGroup { goOpacity = op, goIsolated = True } inner]
                                          else inner
                           in ([CClip [ClipShape identityA NonZero (rectPath 0 0 bw bh)] withOp], scNotes sc)
                  Nothing ->
                    case deImage env ref of
                      Just img ->
                        let opts = defaultImageOpts { ioOpacity = op }
                        in (clipBox [CImage imgMat img opts], [])
                      Nothing ->
                        let ph = placeholderObj (deKit env) (deBase env)
                                                (ptToTwip64 bw) (ptToTwip64 bh) "Picture"
                        in (orCmds ph, orNotes ph)

------------------------------------------------------------------------------
-- Text box layout & clipping

renderTextBox :: DrawEnv -> Xfrm -> ShapeStyle -> Maybe Rect -> TextBox -> Double -> Double -> ([Cmd], [String])
renderTextBox env xf style mTr tb bw bh
  | Seq.null (tbBlocks tb) || bw <= 0 || bh <= 0 = ([], [])
  | otherwise =
      let spec = textBoxSpec style mTr tb bw bh
          BoxLayout blH blCmds blNotes = deLayout env spec (tbBlocks tb)
          placed = [CTransform (textBoxMatrix xf mTr tb bw bh blH) blCmds]
          clipped = [CClip [ClipShape identityA NonZero (rectPath 0 0 bw bh)] placed]
      in if null blCmds then ([], blNotes) else (clipped, blNotes)

-- The column a text box's content is laid out in.
textBoxSpec :: ShapeStyle -> Maybe Rect -> TextBox -> Double -> Double -> BoxSpec
textBoxSpec style mTr tb bw bh =
  let Rect trL trT trR trB = fromMaybe (Rect 0 0 bw bh) mTr
      innerW = max 0 ((trR - trL) - twip64ToPt (tbInsL tb) - twip64ToPt (tbInsR tb))
      innerH = max 0 ((trB - trT) - twip64ToPt (tbInsT tb) - twip64ToPt (tbInsB tb))
      bg = case styFill style of
             FillSolid c -> Just c
             _           -> Nothing
      colW = case tbDir tb of
               TdLrTb -> ptToTwip64 innerW
               _      -> ptToTwip64 innerH
  in BoxSpec colW (tbWrap tb) bg

-- Where a text box's laid-out content goes: box-layout space (points,
-- origin at the column's top-left) to the shape's own box space, given the
-- content's height (vertical anchoring).
textBoxMatrix :: Xfrm -> Maybe Rect -> TextBox -> Double -> Double -> Twip64 -> Affine
textBoxMatrix xf mTr tb bw bh blH =
  let Rect trL trT trR trB = fromMaybe (Rect 0 0 bw bh) mTr
      inL = twip64ToPt (tbInsL tb)
      inT = twip64ToPt (tbInsT tb)
      inR = twip64ToPt (tbInsR tb)
      inB = twip64ToPt (tbInsB tb)
      innerL = trL + inL
      innerT = trT + inT
      innerW = max 0 ((trR - trL) - inL - inR)
      innerH = max 0 ((trB - trT) - inT - inB)
      availH = case tbDir tb of
                 TdLrTb -> innerH
                 _      -> innerW
      blHPt = twip64ToPt blH
      dy = case tbVAlign tb of
             VaTop    -> 0
             VaCenter -> max 0 ((availH - blHPt) / 2)
             VaBottom -> max 0 (availH - blHPt)
      textMat = case tbDir tb of
                  TdLrTb -> translateA innerL (innerT + dy)
                  TdTbRl -> translateA (innerL + innerW - dy) innerT `composeA` rotateA (pi / 2)
                  TdBtLr -> translateA (innerL + dy) (innerT + innerH) `composeA` rotateA (-pi / 2)
      -- Match Word's flip behaviour for shape text: flipH keeps text upright,
      -- while flipV (or flipH+flipV) rotates text by 180 degrees.
      unflipMat
        | xfFlipH xf /= xfFlipV xf =
            let trCx = (trL + trR) / 2
            in translateA trCx 0 `composeA` scaleA (-1) 1 `composeA` translateA (-trCx) 0
        | otherwise = identityA
  in unflipMat `composeA` textMat

-- | One text box of a drawing as 'renderDrawing' places it: the matrix
-- from its box-layout space (points, the column's top-left at the origin)
-- to the drawing's object-local points, the column it is laid out in, its
-- blocks, and the shape box (in its own space) the text is clipped to.
data TextBoxFrame = TextBoxFrame
  { tfMatrix :: !Affine
  , tfSpec   :: !BoxSpec
  , tfBlocks :: Seq Block
  }

-- | Every text box of a drawing drawn into a box of the given size, with
-- the same geometry 'renderDrawing' uses (shape and group transforms, the
-- preset's text rectangle, insets, anchoring, direction): what lets the
-- painter make the text of text boxes selectable. The callback gives a
-- column's content height for a spec (the painter's block layout).
drawingTextBoxes :: (BoxSpec -> Seq Block -> Twip64) -> Drawing -> Twip64 -> Twip64 -> [TextBoxFrame]
drawingTextBoxes heightOf dr w h = map fst (drawingTextBoxesWith (\sp bs -> (heightOf sp bs, ())) dr w h)

-- | 'drawingTextBoxes' with a callback that also returns the layout it
-- made, handed back beside each frame: the painter lays each box out once
-- and uses that layout for the height, the drawing and the selection.
drawingTextBoxesWith :: (BoxSpec -> Seq Block -> (Twip64, a)) -> Drawing -> Twip64 -> Twip64 -> [(TextBoxFrame, a)]
drawingTextBoxesWith layOf dr w0 h0 =
  let w = max 0 w0
      h = max 0 h0
      dw = drW dr
      dh = drH dr
      sx = if dw > 0 && w > 0 then twip64ToPt w / twip64ToPt dw else 1
      sy = if dh > 0 && h > 0 then twip64ToPt h / twip64ToPt dh else 1
      top | isFinite sx && isFinite sy && sx > 0 && sy > 0 = scaleA sx sy
          | otherwise = identityA
  in if w <= 0 && h <= 0 then [] else go top 0 (take maxShapesPerDrawing (drShapes dr))
  where
    go m depth shapes
      | depth >= maxShapeNestDepth = []
      | otherwise = concatMap (one m depth) shapes
    one m depth (Shape xf kind) =
      let bw = max 0 (twip64ToPt (xfW xf))
          bh = max 0 (twip64ToPt (xfH xf))
          mat = m `composeA` xfrmToAffine xf
      in case kind of
           SkGroup chXf kids
             | xfW chXf <= 0 || xfH chXf <= 0 || bw <= 0 || bh <= 0 -> []
             | otherwise ->
                 let gsx = bw / twip64ToPt (xfW chXf)
                     gsy = bh / twip64ToPt (xfH chXf)
                     chMat = scaleA gsx gsy `composeA` translateA (-twip64ToPt (xfX chXf)) (-twip64ToPt (xfY chXf))
                 in go (mat `composeA` chMat) (depth + 1) (take maxShapesPerDrawing kids)
           SkGeom geom style (Just tb)
             | not (Seq.null (tbBlocks tb)) && bw > 0 && bh > 0 ->
                 let mTr = case geom of
                       GeomNone -> Just (Rect 0 0 bw bh)
                       GeomPreset name avs -> grTextRect (evalPreset name avs bw bh)
                       GeomCustom avs gds paths -> grTextRect (evalCustom avs gds paths bw bh)
                     spec = textBoxSpec style mTr tb bw bh
                     (blH, lay) = layOf spec (tbBlocks tb)
                 in [(TextBoxFrame (mat `composeA` textBoxMatrix xf mTr tb bw bh blH) spec (tbBlocks tb), lay)]
           _ -> []

------------------------------------------------------------------------------
-- WordArt (v:textpath) via TextKit

renderWordArt :: DrawEnv -> Text -> RunProps -> ShapeStyle -> Double -> Double -> ([Cmd], [String])
renderWordArt env txt0 rp style bw bh =
  let (txt, waNotes) =
        if T.compareLength txt0 maxWordArtChars == GT
          then (T.take maxWordArtChars txt0, ["WordArt text truncated"])
          else (txt0, [])
      col = case styFill style of
              FillSolid c -> Just c
              FillGradient _ (Stop _ c : _) -> Just c
              _ -> rpColor rp
      rp' = rp { rpColor = col }
      TextExtent twT ascT descT = tkMeasure (deKit env) rp' txt
      tw = twip64ToPt twT
      asc = twip64ToPt ascT
      th = max 1.0 (twip64ToPt (ascT + descT))
  in if tw <= 1e-6 || bw <= 0 || bh <= 0
       then ([], waNotes)
       else
         let glyphs = tkDraw (deKit env) rp' (Pt 0 asc) txt
             m = scaleA (bw / tw) (bh / th)
         in (if null glyphs then [] else [CTransform m glyphs], waNotes)

------------------------------------------------------------------------------
-- Small utilities

isFinite :: Double -> Bool
isFinite x = not (isNaN x || isInfinite x)

firstChildElem :: Element -> Maybe Element
firstChildElem el = case childElems el of
  (c : _) -> Just c
  []      -> Nothing

firstJust :: (a -> Maybe b) -> [a] -> Maybe b
firstJust _ [] = Nothing
firstJust f (x : xs) = case f x of
  Just y  -> Just y
  Nothing -> firstJust f xs

orElse :: Maybe a -> Maybe a -> Maybe a
orElse (Just x) _ = Just x
orElse Nothing  y = y
