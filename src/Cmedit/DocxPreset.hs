{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns, OverloadedStrings #-}
-- | DrawingML preset-geometry and custom-geometry guide evaluator
-- (ECMA-376 Part 1 §20.1.9 & §20.1.10, plan 0043 workstream D).
--
-- Pure, total, and bounded: division by zero, negative @sqrt@, huge @tan@,
-- cyclic or undefined guide names, NaN and infinity are clamped; guide count
-- and path command count are hard-capped.
module Cmedit.DocxPreset
  ( FillMod(..)
  , EvalPath(..)
  , GeomResult(..)
  , evalPreset
  , evalCustom
  , presetNames
  , isKnownPreset
  , evalGuideExpr
  , maxGuideSteps
  , maxPathCmds
  , maxCustomPaths
  ) where

import Data.Char (isDigit)
import Data.List (foldl')
import qualified Data.Map.Strict as M
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.DocModel
import Cmedit.Geom (Path, Pt(..), Rect(..), Seg(..), rectPath)

------------------------------------------------------------------------------
-- Bounds

-- | Maximum number of guide formulas evaluated for a single geometry.
maxGuideSteps :: Int
maxGuideSteps = 512

-- | Maximum number of path commands evaluated across one path.
maxPathCmds :: Int
maxPathCmds = 4096

-- | Maximum number of subpaths evaluated in one custom geometry.
maxCustomPaths :: Int
maxCustomPaths = 128

-- | Maximum number of cubic segments emitted by a single arcTo.
maxArcSegs :: Int
maxArcSegs = 16

-- | Maximum evaluated path coordinate as a multiple of the shape box extent.
maxPathCoordFactor :: Double
maxPathCoordFactor = 64.0

------------------------------------------------------------------------------
-- Result types

-- | Per-path fill luminance modulation (ECMA-376 @ST_PathFillMode@).
data FillMod
  = FmNone
  | FmNorm
  | FmLighten
  | FmLightenLess
  | FmDarken
  | FmDarkenLess
  deriving (Eq, Show)

-- | One evaluated subpath in object-local points @[0..wPt] × [0..hPt]@.
data EvalPath = EvalPath
  { epPath     :: !Path
  , epFillMode :: !FillMod
  , epStroked  :: !Bool
  } deriving (Eq, Show)

-- | Result of evaluating a preset or custom geometry.
data GeomResult = GeomResult
  { grPaths    :: ![EvalPath]
  , grTextRect :: !(Maybe Rect)
  , grKnown    :: !Bool
  , grNotes    :: ![String]
  } deriving (Eq, Show)

------------------------------------------------------------------------------
-- Internal preset definition

data PresetPath = PresetPath
  { ppW      :: !Int       -- ^ 0 = use shape EMU extent
  , ppH      :: !Int       -- ^ 0 = use shape EMU extent
  , ppFill   :: !FillMod
  , ppStroke :: !Bool
  , ppCmds   :: ![PathCmd]
  }

data PresetDef = PresetDef
  { pdAvLst    :: ![(Text, Int)]
  , pdGdLst    :: ![Guide]
  , pdPaths    :: ![PresetPath]
  , pdTextRect :: !(Maybe (GeomVal, GeomVal, GeomVal, GeomVal))
  }

------------------------------------------------------------------------------
-- Public API

-- | All supported preset names (sorted).
presetNames :: [Text]
presetNames = M.keys presetTable

-- | Whether a preset name is in the built-in table.
isKnownPreset :: Text -> Bool
isKnownPreset name = M.member name presetTable

-- | Evaluate a DrawingML @a:prstGeom@ preset into paths and text rect
-- in points within @[0..wPt] × [0..hPt]@.
-- An unknown preset name falls back to a rectangle with 'grKnown = False'
-- and a note.
evalPreset :: Text -> [(Text, Int)] -> Double -> Double -> GeomResult
evalPreset name avOverrides wPt0 hPt0 =
  let wPt = sanitizeNonNeg wPt0
      hPt = sanitizeNonNeg hPt0
  in case M.lookup name presetTable of
       Just def -> evalPresetDef def avOverrides wPt hPt True []
       Nothing  ->
         let fallback = EvalPath (rectPath 0 0 wPt hPt) FmNorm True
         in GeomResult [fallback] (Just (Rect 0 0 wPt hPt)) False
              ["unknown preset shape drawn as a rectangle"]

-- | Evaluate a DrawingML @a:custGeom@ into paths in points within
-- @[0..wPt] × [0..hPt]@.
evalCustom :: [Guide] -> [Guide] -> [CustPath] -> Double -> Double -> GeomResult
evalCustom avLst gdLst paths wPt0 hPt0 =
  let wPt = sanitizeNonNeg wPt0
      hPt = sanitizeNonNeg hPt0
      wEmu = wPt * emuPerPt
      hEmu = hPt * emuPerPt
      cappedPaths = take maxCustomPaths paths
      truncated = length paths > maxCustomPaths
      evalOne !budget cp =
        let cw = cpW cp
            ch = cpH cp
            (envW, scaleX) = if cw > 0
                               then (fromIntegral cw, wPt / fromIntegral cw)
                               else (wEmu, 1.0 / emuPerPt)
            (envH, scaleY) = if ch > 0
                               then (fromIntegral ch, hPt / fromIntegral ch)
                               else (hEmu, 1.0 / emuPerPt)
            env0 = baseGuides envW envH
            env1 = evalGuideList env0 (take maxGuideSteps (avLst ++ gdLst))
            (seg, used) = evalPathCmdsBudget budget wPt hPt env1 scaleX scaleY (cpCmds cp)
            fm = if cpFilled cp then FmNorm else FmNone
        in (EvalPath seg fm (cpStroked cp), budget - used)
      goPaths _ [] = []
      goPaths !budget (cp : rest)
        | budget <= 0 = []
        | otherwise =
            let (ep, budget') = evalOne budget cp
            in ep : goPaths budget' rest
      res = goPaths maxPathCmds cappedPaths
      notes = if truncated then ["custom geometry path count capped"] else []
  in GeomResult res (Just (Rect 0 0 wPt hPt)) True notes

emuPerPt :: Double
emuPerPt = 12700.0

evalPresetDef :: PresetDef -> [(Text, Int)] -> Double -> Double -> Bool -> [String] -> GeomResult
evalPresetDef def avOverrides wPt hPt known notes0 =
  let wEmu = wPt * emuPerPt
      hEmu = hPt * emuPerPt
      ovMap = M.fromList (take maxGuideSteps avOverrides)
      avGuides = [ Guide k (T.pack (show (M.findWithDefault v k ovMap))) | (k, v) <- pdAvLst def ]
      -- Also include any override names not in pdAvLst (harmless, matches ECMA-376)
      extraOvs = [ Guide k (T.pack (show v)) | (k, v) <- take maxGuideSteps avOverrides, k `notElem` map fst (pdAvLst def) ]
      allGuides = take maxGuideSteps (avGuides ++ extraOvs ++ pdGdLst def)
      envMain = evalGuideList (baseGuides wEmu hEmu) allGuides
      evalOne pp =
        let cw = ppW pp
            ch = ppH pp
            (env, scaleX, scaleY)
              | cw > 0 && ch > 0 =
                  let e = evalGuideList (baseGuides (fromIntegral cw) (fromIntegral ch)) allGuides
                  in (e, wPt / fromIntegral cw, hPt / fromIntegral ch)
              | cw > 0 =
                  let e = evalGuideList (baseGuides (fromIntegral cw) hEmu) allGuides
                  in (e, wPt / fromIntegral cw, 1.0 / emuPerPt)
              | ch > 0 =
                  let e = evalGuideList (baseGuides wEmu (fromIntegral ch)) allGuides
                  in (e, 1.0 / emuPerPt, hPt / fromIntegral ch)
              | otherwise = (envMain, 1.0 / emuPerPt, 1.0 / emuPerPt)
            seg = evalPathCmds wPt hPt env scaleX scaleY (ppCmds pp)
        in EvalPath seg (ppFill pp) (ppStroke pp)
      boundX = maxPathCoordFactor * max 1.0 wPt
      boundY = maxPathCoordFactor * max 1.0 hPt
      clampX x = max (-boundX) (min boundX (sanitize x))
      clampY y = max (-boundY) (min boundY (sanitize y))
      tr = case pdTextRect def of
             Nothing -> Just (Rect 0 0 wPt hPt)
             Just (vl, vt, vr, vb) ->
               let xl = clampX (evalVal envMain vl / emuPerPt)
                   yt = clampY (evalVal envMain vt / emuPerPt)
                   xr = clampX (evalVal envMain vr / emuPerPt)
                   yb = clampY (evalVal envMain vb / emuPerPt)
               in Just (Rect (min xl xr) (min yt yb) (max xl xr) (max yt yb))
  in GeomResult (map evalOne (pdPaths def)) tr known notes0

------------------------------------------------------------------------------
-- Guide evaluator

type GuideEnv = M.Map Text Double

baseGuides :: Double -> Double -> GuideEnv
baseGuides w h =
  let ss = min w h
      ls = max w h
  in M.fromList
       [ ("l", 0), ("t", 0), ("r", w), ("b", h)
       , ("w", w), ("h", h)
       , ("hc", w / 2), ("vc", h / 2)
       , ("ss", ss), ("ls", ls)
       , ("wd2", w / 2), ("wd3", w / 3), ("wd4", w / 4), ("wd5", w / 5)
       , ("wd6", w / 6), ("wd8", w / 8), ("wd10", w / 10), ("wd12", w / 12), ("wd32", w / 32)
       , ("hd2", h / 2), ("hd3", h / 3), ("hd4", h / 4), ("hd5", h / 5)
       , ("hd6", h / 6), ("hd8", h / 8), ("hd10", h / 10), ("hd12", h / 12), ("hd32", h / 32)
       , ("ssd2", ss / 2), ("ssd4", ss / 4), ("ssd6", ss / 6), ("ssd8", ss / 8)
       , ("ssd16", ss / 16), ("ssd32", ss / 32)
       , ("cd2", 10800000), ("cd4", 5400000), ("cd8", 2700000)
       , ("3cd4", 16200000), ("3cd8", 8100000), ("5cd8", 13500000), ("7cd8", 18900000)
       ]

evalGuideList :: GuideEnv -> [Guide] -> GuideEnv
evalGuideList = foldl' step
  where
    step !env (Guide name fmla) =
      let !v = evalGuideExpr env fmla
      in M.insert name v env

-- | Evaluate a single ECMA-376 guide formula against an environment.
-- Total: returns a finite clamped 'Double' for any input.
evalGuideExpr :: M.Map Text Double -> Text -> Double
evalGuideExpr env fmla =
  case T.words fmla of
    ("*/"   : a : b : c : _) -> safeDiv (arg a * arg b) (arg c)
    ("+-"   : a : b : c : _) -> sanitize (arg a + arg b - arg c)
    ("+/"   : a : b : c : _) -> safeDiv (arg a + arg b) (arg c)
    ("?:"   : a : b : c : _) -> sanitize (if arg a > 0 then arg b else arg c)
    ("abs"  : a : _)         -> sanitize (abs (arg a))
    ("at2"  : a : b : _)     -> sanitize (radToAng (atan2 (arg b) (arg a)))
    ("cat2" : a : b : c : _) -> sanitize (arg a * cos (atan2 (arg c) (arg b)))
    ("sat2" : a : b : c : _) -> sanitize (arg a * sin (atan2 (arg c) (arg b)))
    ("cos"  : a : b : _)     -> sanitize (arg a * cos (angToRad (arg b)))
    ("sin"  : a : b : _)     -> sanitize (arg a * sin (angToRad (arg b)))
    ("tan"  : a : b : _)     -> sanitize (arg a * tan (angToRad (arg b)))
    ("max"  : a : b : _)     -> sanitize (max (arg a) (arg b))
    ("min"  : a : b : _)     -> sanitize (min (arg a) (arg b))
    ("mod"  : a : b : c : _) ->
      let x = arg a; y = arg b; z = arg c
      in sanitize (sqrt (x * x + y * y + z * z))
    ("pin"  : a : b : c : _) ->
      let lo = arg a; v = arg b; hi = arg c
      in sanitize (if v < lo then lo else if v > hi then hi else v)
    ("sqrt" : a : _)         -> let x = arg a in if x <= 0 then 0 else sanitize (sqrt x)
    ("val"  : a : _)         -> sanitize (arg a)
    (a : _)                  -> sanitize (arg a)
    []                       -> 0
  where
    arg t = case M.lookup t env of
              Just v  -> v
              Nothing -> parseNum t

angToRad :: Double -> Double
angToRad a = a * pi / 10800000.0

radToAng :: Double -> Double
radToAng r = r * 10800000.0 / pi

safeDiv :: Double -> Double -> Double
safeDiv num den
  | abs den < 1e-18 || isNaN num || isNaN den || isInfinite den = 0
  | otherwise = sanitize (num / den)

sanitize :: Double -> Double
sanitize x
  | isNaN x || isInfinite x = 0
  | x > 1e15 = 1e15
  | x < (-1e15) = -1e15
  | otherwise = x

sanitizeNonNeg :: Double -> Double
sanitizeNonNeg x = max 0 (sanitize x)

parseNum :: Text -> Double
parseNum t0 =
  let t = T.strip t0
      (neg, r0) = case T.uncons t of
                    Just ('-', r) -> (True, r)
                    Just ('+', r) -> (False, r)
                    _             -> (False, t)
      (ip, r1) = T.span isDigit r0
      (fp, r2) = case T.uncons r1 of
                   Just ('.', r) -> T.span isDigit r
                   _             -> (T.empty, r1)
  in if (T.null ip && T.null fp) || not (T.null r2)
       then 0
       else let dig = T.take 18 ip
                fdig = T.take 12 fp
                iv = T.foldl' (\a c -> a * 10 + fromIntegral (fromEnum c - fromEnum '0')) (0 :: Double) dig
                fv = T.foldl' (\a c -> a * 10 + fromIntegral (fromEnum c - fromEnum '0')) (0 :: Double) fdig
                v = iv + fv / (10 ^^ T.length fdig)
            in sanitize (if neg then negate v else v)

evalVal :: GuideEnv -> GeomVal -> Double
evalVal _   (GvLit n) = sanitize (fromIntegral n)
evalVal env (GvRef r) = case M.lookup r env of
                          Just v  -> sanitize v
                          Nothing -> parseNum r

------------------------------------------------------------------------------
-- Path command evaluation

evalPathCmds :: Double -> Double -> GuideEnv -> Double -> Double -> [PathCmd] -> Path
evalPathCmds wPt hPt env sx sy cmds0 =
  fst (evalPathCmdsBudget maxPathCmds wPt hPt env sx sy cmds0)

evalPathCmdsBudget :: Int -> Double -> Double -> GuideEnv -> Double -> Double -> [PathCmd] -> (Path, Int)
evalPathCmdsBudget budget0 wPt hPt env sx sy cmds0 =
  let (revSegs, used) = go 0 [] Nothing Nothing (take maxPathCmds cmds0)
  in (reverse revSegs, used)
  where
    boundX = maxPathCoordFactor * max 1.0 wPt
    boundY = maxPathCoordFactor * max 1.0 hPt
    clampX x = max (-boundX) (min boundX (sanitize x))
    clampY y = max (-boundY) (min boundY (sanitize y))
    pt (GeomPt vx vy) =
      Pt (clampX (evalVal env vx * sx))
         (clampY (evalVal env vy * sy))

    go !used acc _ _ [] = (acc, used)
    go !used acc _ _ _ | used >= budget0 = (acc, used)
    go !used acc _ _ (PcMove p : rest) =
      let !q = pt p
      in go (used + 1) (MoveTo q : acc) (Just q) (Just q) rest
    go !used acc cur st (PcLine p : rest) =
      let !q = pt p
      in case cur of
           Nothing -> go (used + 1) (MoveTo q : acc) (Just q) (Just q) rest
           Just _  -> go (used + 1) (LineTo q : acc) (Just q) st rest
    go !used acc cur st (PcQuad p1 p2 : rest) =
      let !q1 = pt p1; !q2 = pt p2
      in case cur of
           Nothing -> go (used + 1) (MoveTo q2 : acc) (Just q2) (Just q2) rest
           Just _  -> go (used + 1) (QuadTo q1 q2 : acc) (Just q2) st rest
    go !used acc cur st (PcCubic p1 p2 p3 : rest) =
      let !q1 = pt p1; !q2 = pt p2; !q3 = pt p3
      in case cur of
           Nothing -> go (used + 1) (MoveTo q3 : acc) (Just q3) (Just q3) rest
           Just _  -> go (used + 1) (CubicTo q1 q2 q3 : acc) (Just q3) st rest
    go !used acc cur st (PcArc vrX vrY vst vsw : rest) =
      let rx = min boundX (abs (sanitize (evalVal env vrX * sx)))
          ry = min boundY (abs (sanitize (evalVal env vrY * sy)))
          stRad = angToRad (evalVal env vst)
          swRad = angToRad (evalVal env vsw)
      in case cur of
           Nothing -> go used acc cur st rest
           Just curPt ->
             let (segs0, endPt) = evalArc clampX clampY curPt rx ry stRad swRad
                 remB = budget0 - used
                 segs = take remB segs0
                 !n = length segs
             in go (used + n) (reverse segs ++ acc) (Just endPt) st rest
    go !used acc _ st (PcClose : rest) =
      go (used + 1) (ClosePath : acc) st st rest

-- | Convert an ECMA-376 @arcTo@ (geometric start and swing angles in radians,
-- clockwise in y-down space) into cubic Bézier segments starting at @curPt@.
evalArc :: (Double -> Double) -> (Double -> Double) -> Pt -> Double -> Double -> Double -> Double -> ([Seg], Pt)
evalArc clampX clampY curPt@(Pt curX curY) rx ry stRad swRad
  | rx < 1e-4 || ry < 1e-4 || abs swRad < 1e-9 = ([], curPt)
  | otherwise =
      let swClamped = max (-2 * pi) (min (2 * pi) swRad)
          t1 = geoToParam rx ry stRad
          t2 = geoToParam rx ry (stRad + swClamped)
          dt = max (-2 * pi) (min (2 * pi) (t2 - t1))
          cx = curX - rx * cos t1
          cy = curY - ry * sin t1
          nseg = max 1 (min maxArcSegs (ceiling (abs dt / (pi / 2) - 1e-9) :: Int))
          step = dt / fromIntegral nseg
          k = (4.0 / 3.0) * tan (step / 4.0)
          onE t =
            let ct = cos t; st' = sin t
            in ( Pt (clampX (cx + rx * ct)) (clampY (cy + ry * st'))
               , Pt (sanitize (-rx * st'))  (sanitize (ry * ct)) )
          mkSeg i =
            let ta = t1 + fromIntegral i * step
                tb = ta + step
                (pa, da) = onE ta
                (pb, db) = onE tb
                c1 = Pt (clampX (ptX pa + k * ptX da)) (clampY (ptY pa + k * ptY da))
                c2 = Pt (clampX (ptX pb - k * ptX db)) (clampY (ptY pb - k * ptY db))
            in CubicTo c1 c2 pb
          segs = map mkSeg [0 .. nseg - 1]
          endPt = fst (onE (t1 + dt))
      in if abs dt < 1e-9 then ([], curPt) else (segs, endPt)
  where
    ptX (Pt x _) = x
    ptY (Pt _ y) = y

-- | Map geometric angle @theta@ (radians) on an ellipse with semi-axes
-- @(rx, ry)@ continuously to its parametric angle @t@.
geoToParam :: Double -> Double -> Double -> Double
geoToParam rx ry theta =
  let twoPi = 2 * pi
      q = floor (theta / twoPi) :: Int
      r = theta - fromIntegral q * twoPi
      -- atan2(rx * sin r, ry * cos r) preserves quadrant continuously
      a0 = atan2 (rx * sin r) (ry * cos r)
      a | r < 1e-12              = 0
        | twoPi - r < 1e-12      = twoPi
        | abs (r - pi) < 1e-12   = pi
        | a0 < 0                 = a0 + twoPi
        | otherwise              = a0
  in fromIntegral q * twoPi + a

------------------------------------------------------------------------------
-- DSL helpers for compact, readable preset definitions

g :: Text -> Text -> Guide
g = Guide

v :: Text -> GeomVal
v = GvRef

lit :: Int -> GeomVal
lit = GvLit

p :: Text -> Text -> GeomPt
p x y = GeomPt (GvRef x) (GvRef y)

pl :: Int -> Int -> GeomPt
pl x y = GeomPt (GvLit x) (GvLit y)

mv :: GeomPt -> PathCmd
mv = PcMove

ln :: GeomPt -> PathCmd
ln = PcLine

qd :: GeomPt -> GeomPt -> PathCmd
qd = PcQuad

cb :: GeomPt -> GeomPt -> GeomPt -> PathCmd
cb = PcCubic

arc :: GeomVal -> GeomVal -> GeomVal -> GeomVal -> PathCmd
arc = PcArc

cl :: PathCmd
cl = PcClose

pathN :: [PathCmd] -> PresetPath
pathN cs = PresetPath 0 0 FmNorm True cs

pathNoFill :: [PathCmd] -> PresetPath
pathNoFill cs = PresetPath 0 0 FmNone True cs

pathNoStroke :: FillMod -> [PathCmd] -> PresetPath
pathNoStroke fm cs = PresetPath 0 0 fm False cs

path21600 :: [PathCmd] -> PresetPath
path21600 cs = PresetPath 21600 21600 FmNorm True cs

trFull :: Maybe (GeomVal, GeomVal, GeomVal, GeomVal)
trFull = Just (v "l", v "t", v "r", v "b")

trBox :: Text -> Text -> Text -> Text -> Maybe (GeomVal, GeomVal, GeomVal, GeomVal)
trBox a b c d = Just (v a, v b, v c, v d)

-- Parameterized n-pointed star matching ECMA-376 starN semantics:
-- adj in [0..50000] controls inner radius; hf/vf scale the outer bounding
-- ellipse so odd/non-4k stars touch all four sides of the shape extent box.
starDef :: Int -> Int -> Int -> Int -> Bool -> PresetDef
starDef n defAdj hf vf shiftVc =
  let avs = [("adj", defAdj)]
         ++ [("hf", hf) | hf /= 100000]
         ++ [("vf", vf) | vf /= 100000]
      swd2Expr = if hf /= 100000 then "*/ wd2 hf 100000" else "val wd2"
      shd2Expr = if vf /= 100000 then "*/ hd2 vf 100000" else "val hd2"
      ycExpr   = if shiftVc      then "val shd2"          else "val vc"
      gds0 = [ g "a"    "pin 0 adj 50000"
             , g "swd2" swd2Expr
             , g "shd2" shd2Expr
             , g "syc"  ycExpr
             , g "iwd2" "*/ swd2 a 50000"
             , g "ihd2" "*/ shd2 a 50000"
             , g "il"   "+- hc 0 iwd2"
             , g "ir"   "+- hc iwd2 0"
             , g "it"   "+- syc 0 ihd2"
             , g "ib"   "+- syc ihd2 0"
             ]
      stepAng = 21600000.0 / fromIntegral (2 * n)
      mkVert i =
        let ang = round (16200000.0 + fromIntegral i * stepAng) `mod` 21600000 :: Int
            rx = if even i then "swd2" else "iwd2"
            ry = if even i then "shd2" else "ihd2"
            si = T.pack (show i)
            dx = "dx" <> si
            dy = "dy" <> si
            px = "x" <> si
            py = "y" <> si
            angT = T.pack (show ang)
        in ( [ g dx ("cos " <> rx <> " " <> angT)
             , g dy ("sin " <> ry <> " " <> angT)
             , g px ("+- hc " <> dx <> " 0")
             , g py ("+- syc " <> dy <> " 0")
             ]
           , p px py )
      verts = map mkVert [0 .. 2 * n - 1]
      gds = gds0 ++ concatMap fst verts
      cmds = case map snd verts of
               (p0 : ps) -> mv p0 : map ln ps ++ [cl]
               [] -> []
  in PresetDef avs gds [pathN cmds] (trBox "il" "it" "ir" "ib")

------------------------------------------------------------------------------
-- Built-in ECMA-376 preset table

presetTable :: M.Map Text PresetDef
presetTable = M.fromList
  [ -- =====================================================================
    -- Rectangles & corner variants
    -- =====================================================================
    ("rect", PresetDef [] []
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl] ]
      trFull)

  , ("roundRect", PresetDef [("adj", 16667)]
      [ g "a"  "pin 0 adj 50000"
      , g "x1" "*/ ss a 100000"
      , g "x2" "+- r 0 x1"
      , g "y2" "+- b 0 x1"
      , g "il" "*/ x1 29289 100000"
      , g "ir" "+- r 0 il"
      , g "ib" "+- b 0 il"
      ]
      [ pathN
        [ mv (p "l" "x1")
        , arc (v "x1") (v "x1") (v "cd2") (v "cd4")
        , ln (p "x2" "t")
        , arc (v "x1") (v "x1") (v "3cd4") (v "cd4")
        , ln (p "r" "y2")
        , arc (v "x1") (v "x1") (lit 0) (v "cd4")
        , ln (p "x1" "b")
        , arc (v "x1") (v "x1") (v "cd4") (v "cd4")
        , cl
        ] ]
      (trBox "il" "il" "ir" "ib"))

  , ("snip1Rect", PresetDef [("adj", 16667)]
      [ g "a"  "pin 0 adj 50000"
      , g "dx" "*/ ss a 100000"
      , g "x2" "+- r 0 dx"
      ]
      [ pathN [mv (p "l" "t"), ln (p "x2" "t"), ln (p "r" "dx"), ln (p "r" "b"), ln (p "l" "b"), cl] ]
      trFull)

  , ("snip2SameRect", PresetDef [("adj1", 16667), ("adj2", 0)]
      [ g "a1"  "pin 0 adj1 50000"
      , g "a2"  "pin 0 adj2 50000"
      , g "dx1" "*/ ss a1 100000"
      , g "dx2" "*/ ss a2 100000"
      , g "x2"  "+- r 0 dx1"
      , g "x3"  "+- r 0 dx2"
      , g "y2"  "+- b 0 dx2"
      ]
      [ pathN
        [ mv (p "l" "dx1"), ln (p "dx1" "t"), ln (p "x2" "t"), ln (p "r" "dx1")
        , ln (p "r" "y2"), ln (p "x3" "b"), ln (p "dx2" "b"), ln (p "l" "y2"), cl ] ]
      trFull)

  , ("snip2DiagRect", PresetDef [("adj1", 0), ("adj2", 16667)]
      [ g "a1"  "pin 0 adj1 50000"
      , g "a2"  "pin 0 adj2 50000"
      , g "dx1" "*/ ss a1 100000"
      , g "dx2" "*/ ss a2 100000"
      , g "x2"  "+- r 0 dx2"
      , g "x3"  "+- r 0 dx1"
      , g "y2"  "+- b 0 dx1"
      , g "y3"  "+- b 0 dx2"
      ]
      [ pathN
        [ mv (p "l" "dx1"), ln (p "dx1" "t"), ln (p "x2" "t"), ln (p "r" "dx2")
        , ln (p "r" "y2"), ln (p "x3" "b"), ln (p "dx2" "b"), ln (p "l" "y3"), cl ] ]
      trFull)

  , ("snipRoundRect", PresetDef [("adj1", 16667), ("adj2", 16667)]
      [ g "a1"  "pin 0 adj1 50000"
      , g "a2"  "pin 0 adj2 50000"
      , g "dx1" "*/ ss a1 100000"
      , g "dx2" "*/ ss a2 100000"
      , g "x2"  "+- r 0 dx2"
      ]
      [ pathN
        [ mv (p "l" "dx1")
        , arc (v "dx1") (v "dx1") (v "cd2") (v "cd4")
        , ln (p "x2" "t"), ln (p "r" "dx2"), ln (p "r" "b"), ln (p "l" "b"), cl ] ]
      trFull)

  , ("round1Rect", PresetDef [("adj", 16667)]
      [ g "a"  "pin 0 adj 50000"
      , g "dx" "*/ ss a 100000"
      , g "x2" "+- r 0 dx"
      ]
      [ pathN
        [ mv (p "l" "t"), ln (p "x2" "t")
        , arc (v "dx") (v "dx") (v "3cd4") (v "cd4")
        , ln (p "r" "b"), ln (p "l" "b"), cl ] ]
      trFull)

  , ("round2SameRect", PresetDef [("adj1", 16667), ("adj2", 0)]
      [ g "a1"  "pin 0 adj1 50000"
      , g "a2"  "pin 0 adj2 50000"
      , g "dx1" "*/ ss a1 100000"
      , g "dx2" "*/ ss a2 100000"
      , g "x2"  "+- r 0 dx1"
      , g "x3"  "+- r 0 dx2"
      , g "y2"  "+- b 0 dx2"
      ]
      [ pathN
        [ mv (p "l" "dx1")
        , arc (v "dx1") (v "dx1") (v "cd2") (v "cd4")
        , ln (p "x2" "t")
        , arc (v "dx1") (v "dx1") (v "3cd4") (v "cd4")
        , ln (p "r" "y2")
        , arc (v "dx2") (v "dx2") (lit 0) (v "cd4")
        , ln (p "dx2" "b")
        , arc (v "dx2") (v "dx2") (v "cd4") (v "cd4")
        , cl ] ]
      trFull)

  , ("round2DiagRect", PresetDef [("adj1", 16667), ("adj2", 0)]
      [ g "a1"  "pin 0 adj1 50000"
      , g "a2"  "pin 0 adj2 50000"
      , g "dx1" "*/ ss a1 100000"
      , g "dx2" "*/ ss a2 100000"
      , g "x2"  "+- r 0 dx2"
      , g "x3"  "+- r 0 dx1"
      , g "y2"  "+- b 0 dx1"
      , g "y3"  "+- b 0 dx2"
      ]
      [ pathN
        [ mv (p "l" "dx1")
        , arc (v "dx1") (v "dx1") (v "cd2") (v "cd4")
        , ln (p "x2" "t")
        , arc (v "dx2") (v "dx2") (v "3cd4") (v "cd4")
        , ln (p "r" "y2")
        , arc (v "dx1") (v "dx1") (lit 0) (v "cd4")
        , ln (p "dx2" "b")
        , arc (v "dx2") (v "dx2") (v "cd4") (v "cd4")
        , cl ] ]
      trFull)

    -- =====================================================================
    -- Basic geometric shapes
    -- =====================================================================
  , ("ellipse", PresetDef []
      [ g "idx" "cos wd2 2700000"
      , g "idy" "sin hd2 2700000"
      , g "il"  "+- hc 0 idx"
      , g "ir"  "+- hc idx 0"
      , g "it"  "+- vc 0 idy"
      , g "ib"  "+- vc idy 0"
      ]
      [ pathN
        [ mv (p "l" "vc")
        , arc (v "wd2") (v "hd2") (v "cd2") (v "cd4")
        , arc (v "wd2") (v "hd2") (v "3cd4") (v "cd4")
        , arc (v "wd2") (v "hd2") (lit 0) (v "cd4")
        , arc (v "wd2") (v "hd2") (v "cd4") (v "cd4")
        , cl ] ]
      (trBox "il" "it" "ir" "ib"))

  , ("triangle", PresetDef [("adj", 50000)]
      [ g "a"  "pin 0 adj 100000"
      , g "x1" "*/ w a 100000"
      , g "il" "*/ w 1 4"
      , g "ir" "*/ w 3 4"
      ]
      [ pathN [mv (p "l" "b"), ln (p "x1" "t"), ln (p "r" "b"), cl] ]
      (trBox "il" "vc" "ir" "b"))

  , ("rtTriangle", PresetDef []
      [ g "ir" "*/ w 7 12"
      , g "il" "*/ w 1 12"
      ]
      [ pathN [mv (p "l" "t"), ln (p "r" "b"), ln (p "l" "b"), cl] ]
      (trBox "il" "vc" "ir" "b"))

  , ("diamond", PresetDef []
      [ g "il" "val wd4"
      , g "ir" "+- r 0 wd4"
      , g "it" "val hd4"
      , g "ib" "+- b 0 hd4"
      ]
      [ pathN [mv (p "l" "vc"), ln (p "hc" "t"), ln (p "r" "vc"), ln (p "hc" "b"), cl] ]
      (trBox "il" "it" "ir" "ib"))

  , ("parallelogram", PresetDef [("adj", 25000)]
      [ g "maxAdj" "*/ 100000 w ss"
      , g "a"  "pin 0 adj maxAdj"
      , g "x1" "*/ ss a 100000"
      , g "x2" "+- r 0 x1"
      , g "il" "*/ x1 1 2"
      , g "ir" "+- r 0 il"
      ]
      [ pathN [mv (p "l" "b"), ln (p "x1" "t"), ln (p "r" "t"), ln (p "x2" "b"), cl] ]
      (trBox "il" "t" "ir" "b"))

  , ("trapezoid", PresetDef [("adj", 25000)]
      [ g "maxAdj" "*/ 50000 w ss"
      , g "a"  "pin 0 adj maxAdj"
      , g "x1" "*/ ss a 100000"
      , g "x2" "+- r 0 x1"
      , g "il" "*/ x1 1 2"
      , g "ir" "+- r 0 il"
      ]
      [ pathN [mv (p "l" "b"), ln (p "x1" "t"), ln (p "x2" "t"), ln (p "r" "b"), cl] ]
      (trBox "il" "t" "ir" "b"))

  , ("pentagon", PresetDef []
      [ g "x1" "*/ w 19098 100000"
      , g "x2" "+- r 0 x1"
      , g "y1" "*/ h 38197 100000"
      ]
      [ pathN [mv (p "hc" "t"), ln (p "r" "y1"), ln (p "x2" "b"), ln (p "x1" "b"), ln (p "l" "y1"), cl] ]
      (trBox "x1" "y1" "x2" "b"))

  , ("hexagon", PresetDef [("adj", 25000)]
      [ g "maxAdj" "*/ 50000 w ss"
      , g "a"  "pin 0 adj maxAdj"
      , g "x1" "*/ ss a 100000"
      , g "x2" "+- r 0 x1"
      ]
      [ pathN
        [ mv (p "l" "vc"), ln (p "x1" "t"), ln (p "x2" "t")
        , ln (p "r" "vc"), ln (p "x2" "b"), ln (p "x1" "b"), cl ] ]
      (trBox "x1" "t" "x2" "b"))

  , ("heptagon", PresetDef [("hf", 102572), ("vf", 105210)]
      [ g "swd2" "*/ wd2 hf 100000"
      , g "shd2" "*/ hd2 vf 100000"
      , g "dx1"  "*/ swd2 97493 100000"
      , g "dx2"  "*/ swd2 78183 100000"
      , g "dx3"  "*/ swd2 43388 100000"
      , g "dy1"  "*/ shd2 62349 100000"
      , g "dy2"  "*/ shd2 22252 100000"
      , g "dy3"  "*/ shd2 90097 100000"
      , g "x1"   "+- hc 0 dx1", g "x2" "+- hc 0 dx2", g "x3" "+- hc 0 dx3"
      , g "x4"   "+- hc dx3 0", g "x5" "+- hc dx2 0", g "x6" "+- hc dx1 0"
      , g "y1"   "+- shd2 0 dy1", g "y2" "+- shd2 dy2 0", g "y3" "+- shd2 dy3 0"
      ]
      [ pathN
        [ mv (p "x1" "y2"), ln (p "x2" "y1"), ln (p "hc" "t")
        , ln (p "x5" "y1"), ln (p "x6" "y2"), ln (p "x4" "y3")
        , ln (p "x3" "y3"), cl ] ]
      (trBox "x2" "y1" "x5" "y3"))

  , ("octagon", PresetDef [("adj", 29289)]
      [ g "a"  "pin 0 adj 50000"
      , g "dx" "*/ ss a 100000"
      , g "x2" "+- r 0 dx"
      , g "y2" "+- b 0 dx"
      , g "il" "*/ dx 1 2"
      , g "ir" "+- r 0 il"
      , g "ib" "+- b 0 il"
      ]
      [ pathN
        [ mv (p "l" "dx"), ln (p "dx" "t"), ln (p "x2" "t"), ln (p "r" "dx")
        , ln (p "r" "y2"), ln (p "x2" "b"), ln (p "dx" "b"), ln (p "l" "y2"), cl ] ]
      (trBox "il" "il" "ir" "ib"))

  , ("decagon", PresetDef [("vf", 105146)]
      [ g "shd2" "*/ hd2 vf 100000"
      , g "dx1"  "cos wd2 2160000"
      , g "dx2"  "cos wd2 4320000"
      , g "x1"   "+- hc 0 dx1", g "x2" "+- hc 0 dx2"
      , g "x3"   "+- hc dx2 0", g "x4" "+- hc dx1 0"
      , g "dy1"  "sin shd2 4320000"
      , g "dy2"  "sin shd2 2160000"
      , g "y1"   "+- vc 0 dy1", g "y2" "+- vc 0 dy2"
      , g "y3"   "+- vc dy2 0", g "y4" "+- vc dy1 0"
      ]
      [ pathN
        [ mv (p "l" "vc"), ln (p "x1" "y2"), ln (p "x2" "y1")
        , ln (p "x3" "y1"), ln (p "x4" "y2"), ln (p "r" "vc")
        , ln (p "x4" "y3"), ln (p "x3" "y4"), ln (p "x2" "y4")
        , ln (p "x1" "y3"), cl ] ]
      (trBox "x1" "y2" "x4" "y3"))

  , ("dodecagon", PresetDef []
      [ g "x1" "*/ w 2894 21600",  g "x2" "*/ w 7906 21600"
      , g "x3" "*/ w 13694 21600", g "x4" "*/ w 18706 21600"
      , g "y1" "*/ h 2894 21600",  g "y2" "*/ h 7906 21600"
      , g "y3" "*/ h 13694 21600", g "y4" "*/ h 18706 21600"
      ]
      [ pathN
        [ mv (p "l" "y2"), ln (p "x1" "y1"), ln (p "x2" "t"), ln (p "x3" "t")
        , ln (p "x4" "y1"), ln (p "r" "y2"), ln (p "r" "y3"), ln (p "x4" "y4")
        , ln (p "x3" "b"), ln (p "x2" "b"), ln (p "x1" "y4"), ln (p "l" "y3"), cl ] ]
      (trBox "x1" "y1" "x4" "y4"))

  , ("plus", PresetDef [("adj", 25000)]
      [ g "a"  "pin 0 adj 50000"
      , g "d"  "*/ ss a 100000"
      , g "x2" "+- r 0 d"
      , g "y2" "+- b 0 d"
      ]
      [ pathN
        [ mv (p "l" "d"), ln (p "d" "d"), ln (p "d" "t"), ln (p "x2" "t")
        , ln (p "x2" "d"), ln (p "r" "d"), ln (p "r" "y2"), ln (p "x2" "y2")
        , ln (p "x2" "b"), ln (p "d" "b"), ln (p "d" "y2"), ln (p "l" "y2"), cl ] ]
      (trBox "d" "d" "x2" "y2"))

    -- =====================================================================
    -- Stars
    -- =====================================================================
  , ("star4",  starDef 4  12500 100000 100000 False)
  , ("star5",  starDef 5  19098 105146 110557 True)
  , ("star6",  starDef 6  28868 115470 100000 False)
  , ("star7",  starDef 7  34601 102572 105210 True)
  , ("star8",  starDef 8  37500 100000 100000 False)
  , ("star10", starDef 10 42533 105146 100000 False)
  , ("star12", starDef 12 37500 100000 100000 False)
  , ("star16", starDef 16 37500 100000 100000 False)
  , ("star24", starDef 24 37500 100000 100000 False)
  , ("star32", starDef 32 37500 100000 100000 False)

    -- =====================================================================
    -- Block Arrows
    -- =====================================================================
  , ("rightArrow", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "maxAdj2" "*/ 100000 w ss"
      , g "a1" "pin 0 adj1 100000"
      , g "a2" "pin 0 adj2 maxAdj2"
      , g "dx1" "*/ ss a2 100000"
      , g "x1" "+- r 0 dx1"
      , g "dy1" "*/ h a1 200000"
      , g "y1" "+- vc 0 dy1"
      , g "y2" "+- vc dy1 0"
      , g "ir" "+- r 0 dx1"
      ]
      [ pathN
        [ mv (p "l" "y1"), ln (p "x1" "y1"), ln (p "x1" "t")
        , ln (p "r" "vc"), ln (p "x1" "b"), ln (p "x1" "y2")
        , ln (p "l" "y2"), cl ] ]
      (trBox "l" "y1" "ir" "y2"))

  , ("leftArrow", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "maxAdj2" "*/ 100000 w ss"
      , g "a1" "pin 0 adj1 100000"
      , g "a2" "pin 0 adj2 maxAdj2"
      , g "x1" "*/ ss a2 100000"
      , g "dy1" "*/ h a1 200000"
      , g "y1" "+- vc 0 dy1"
      , g "y2" "+- vc dy1 0"
      ]
      [ pathN
        [ mv (p "l" "vc"), ln (p "x1" "t"), ln (p "x1" "y1")
        , ln (p "r" "y1"), ln (p "r" "y2"), ln (p "x1" "y2")
        , ln (p "x1" "b"), cl ] ]
      (trBox "x1" "y1" "r" "y2"))

  , ("upArrow", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "maxAdj2" "*/ 100000 h ss"
      , g "a1" "pin 0 adj1 100000"
      , g "a2" "pin 0 adj2 maxAdj2"
      , g "y1" "*/ ss a2 100000"
      , g "dx1" "*/ w a1 200000"
      , g "x1" "+- hc 0 dx1"
      , g "x2" "+- hc dx1 0"
      ]
      [ pathN
        [ mv (p "l" "y1"), ln (p "hc" "t"), ln (p "r" "y1")
        , ln (p "x2" "y1"), ln (p "x2" "b"), ln (p "x1" "b")
        , ln (p "x1" "y1"), cl ] ]
      (trBox "x1" "y1" "x2" "b"))

  , ("downArrow", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "maxAdj2" "*/ 100000 h ss"
      , g "a1" "pin 0 adj1 100000"
      , g "a2" "pin 0 adj2 maxAdj2"
      , g "dy1" "*/ ss a2 100000"
      , g "y1" "+- b 0 dy1"
      , g "dx1" "*/ w a1 200000"
      , g "x1" "+- hc 0 dx1"
      , g "x2" "+- hc dx1 0"
      ]
      [ pathN
        [ mv (p "l" "y1"), ln (p "x1" "y1"), ln (p "x1" "t")
        , ln (p "x2" "t"), ln (p "x2" "y1"), ln (p "r" "y1")
        , ln (p "hc" "b"), cl ] ]
      (trBox "x1" "t" "x2" "y1"))

  , ("leftRightArrow", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "maxAdj2" "*/ 50000 w ss"
      , g "a1" "pin 0 adj1 100000"
      , g "a2" "pin 0 adj2 maxAdj2"
      , g "x1" "*/ ss a2 100000"
      , g "x2" "+- r 0 x1"
      , g "dy1" "*/ h a1 200000"
      , g "y1" "+- vc 0 dy1"
      , g "y2" "+- vc dy1 0"
      ]
      [ pathN
        [ mv (p "l" "vc"), ln (p "x1" "t"), ln (p "x1" "y1")
        , ln (p "x2" "y1"), ln (p "x2" "t"), ln (p "r" "vc")
        , ln (p "x2" "b"), ln (p "x2" "y2"), ln (p "x1" "y2")
        , ln (p "x1" "b"), cl ] ]
      (trBox "x1" "y1" "x2" "y2"))

  , ("upDownArrow", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "maxAdj2" "*/ 50000 h ss"
      , g "a1" "pin 0 adj1 100000"
      , g "a2" "pin 0 adj2 maxAdj2"
      , g "y1" "*/ ss a2 100000"
      , g "y2" "+- b 0 y1"
      , g "dx1" "*/ w a1 200000"
      , g "x1" "+- hc 0 dx1"
      , g "x2" "+- hc dx1 0"
      ]
      [ pathN
        [ mv (p "l" "y1"), ln (p "hc" "t"), ln (p "r" "y1")
        , ln (p "x2" "y1"), ln (p "x2" "y2"), ln (p "r" "y2")
        , ln (p "hc" "b"), ln (p "l" "y2"), ln (p "x1" "y2")
        , ln (p "x1" "y1"), cl ] ]
      (trBox "x1" "y1" "x2" "y2"))

  , ("quadArrow", PresetDef [("adj1", 22500), ("adj2", 22500), ("adj3", 22500)]
      [ g "a2"    "pin 0 adj2 50000"
      , g "maxA1" "*/ a2 2 1"
      , g "a1"    "pin 0 adj1 maxA1"
      , g "q1"    "+- 100000 0 maxA1"
      , g "maxA3" "*/ q1 1 2"
      , g "a3"    "pin 0 adj3 maxA3"
      , g "dx"    "*/ ss a3 100000"
      , g "hh"    "*/ ss a2 100000"
      , g "hs"    "*/ ss a1 200000"
      , g "x1"    "val dx"
      , g "x2"    "+- hc 0 hh"
      , g "x3"    "+- hc 0 hs"
      , g "x4"    "+- hc hs 0"
      , g "x5"    "+- hc hh 0"
      , g "x6"    "+- r 0 dx"
      , g "y1"    "val dx"
      , g "y2"    "+- vc 0 hh"
      , g "y3"    "+- vc 0 hs"
      , g "y4"    "+- vc hs 0"
      , g "y5"    "+- vc hh 0"
      , g "y6"    "+- b 0 dx"
      ]
      [ pathN
        [ mv (p "l" "vc"), ln (p "x1" "y2"), ln (p "x1" "y3")
        , ln (p "x3" "y3"), ln (p "x3" "y1"), ln (p "x2" "y1")
        , ln (p "hc" "t"),  ln (p "x5" "y1"), ln (p "x4" "y1")
        , ln (p "x4" "y3"), ln (p "x6" "y3"), ln (p "x6" "y2")
        , ln (p "r" "vc"),  ln (p "x6" "y5"), ln (p "x6" "y4")
        , ln (p "x4" "y4"), ln (p "x4" "y6"), ln (p "x5" "y6")
        , ln (p "hc" "b"),  ln (p "x2" "y6"), ln (p "x3" "y6")
        , ln (p "x3" "y4"), ln (p "x1" "y4"), ln (p "x1" "y5"), cl ] ]
      (trBox "x3" "y3" "x4" "y4"))

  , ("bentArrow", PresetDef [("adj1", 25000), ("adj2", 25000), ("adj3", 25000), ("adj4", 43750)]
      [ g "a2"    "pin 0 adj2 50000"
      , g "maxA1" "*/ a2 2 1"
      , g "a1"    "pin 0 adj1 maxA1"
      , g "a3"    "pin 0 adj3 50000"
      , g "sw"    "*/ ss a1 100000"
      , g "hh"    "*/ ss a2 100000"
      , g "sw2"   "*/ sw 1 2"
      , g "y1"    "+- hh 0 sw2"
      , g "hw"    "*/ ss a3 100000"
      , g "x2"    "+- r 0 hw"
      , g "q1"    "+- b 0 y1"
      , g "q2"    "min x2 q1"
      , g "maxA4" "*/ 100000 q2 ss"
      , g "a4"    "pin 0 adj4 maxA4"
      , g "rOut"  "*/ ss a4 100000"
      , g "rIn0"  "+- rOut 0 sw"
      , g "rIn"   "max rIn0 0"
      , g "x1"    "+- sw rIn 0"
      , g "y2"    "+- y1 sw 0"
      , g "y3"    "+- y2 y1 0"
      , g "y4"    "+- y1 rOut 0"
      ]
      [ pathN
        [ mv (p "l" "b")
        , ln (p "l" "y4")
        , arc (v "rOut") (v "rOut") (v "cd2") (v "cd4")
        , ln (p "x2" "y1")
        , ln (p "x2" "t")
        , ln (p "r" "hh")
        , ln (p "x2" "y3")
        , ln (p "x2" "y2")
        , ln (p "x1" "y2")
        , arc (v "rIn") (v "rIn") (v "3cd4") (lit (-5400000))
        , ln (p "sw" "b")
        , cl ] ]
      (trBox "l" "y4" "sw" "b"))

  , ("bentUpArrow", PresetDef [("adj1", 25000), ("adj2", 25000), ("adj3", 25000)]
      [ g "a1"   "pin 0 adj1 50000"
      , g "a2"   "pin 0 adj2 50000"
      , g "a3"   "pin 0 adj3 50000"
      , g "y1"   "*/ ss a3 100000"
      , g "hw2"  "*/ ss a2 50000"
      , g "x1"   "+- r 0 hw2"
      , g "hh"   "*/ ss a2 100000"
      , g "xmid" "+- r 0 hh"
      , g "sw2"  "*/ ss a1 200000"
      , g "x2"   "+- xmid 0 sw2"
      , g "x3"   "+- xmid sw2 0"
      , g "sw"   "*/ ss a1 100000"
      , g "y2"   "+- b 0 sw"
      ]
      [ pathN
        [ mv (p "l" "y2"), ln (p "x2" "y2"), ln (p "x2" "y1")
        , ln (p "x1" "y1"), ln (p "xmid" "t"), ln (p "r" "y1")
        , ln (p "x3" "y1"), ln (p "x3" "b"), ln (p "l" "b"), cl ] ]
      (trBox "l" "y2" "x3" "b"))

  , ("uturnArrow", PresetDef [("adj1", 25000), ("adj2", 25000), ("adj3", 25000), ("adj4", 43750), ("adj5", 75000)]
      [ g "a2"    "pin 0 adj2 25000"
      , g "maxA1" "*/ a2 2 1"
      , g "a1"    "pin 0 adj1 maxA1"
      , g "q1"    "*/ a1 ss h"
      , g "q2"    "+- 100000 0 q1"
      , g "maxA3" "*/ q2 h ss"
      , g "a3"    "pin 0 adj3 maxA3"
      , g "q3"    "+- a3 a1 0"
      , g "minA5" "*/ q3 ss h"
      , g "a5"    "pin minA5 adj5 100000"
      , g "sw"    "*/ ss a1 100000"
      , g "hh"    "*/ ss a2 100000"
      , g "sw2"   "*/ sw 1 2"
      , g "hg"    "+- hh 0 sw2"
      , g "yTip"  "*/ h a5 100000"
      , g "ah"    "*/ ss a3 100000"
      , g "yHead" "+- yTip 0 ah"
      , g "x4"    "+- r 0 hg"
      , g "q4"    "*/ x4 1 2"
      , g "q5"    "min q4 yHead"
      , g "maxA4" "*/ q5 100000 ss"
      , g "a4"    "pin 0 adj4 maxA4"
      , g "rOut"  "*/ ss a4 100000"
      , g "rIn0"  "+- rOut 0 sw"
      , g "rIn"   "max rIn0 0"
      , g "x1"    "+- sw rIn 0"
      , g "xm"    "+- r 0 hh"
      , g "x2"    "+- xm 0 hh"
      , g "x3"    "+- x2 hg 0"
      , g "x5"    "+- x4 0 rOut"
      , g "x6"    "+- x3 0 rIn"
      ]
      [ pathN
        [ mv (p "l" "b")
        , ln (p "l" "rOut")
        , arc (v "rOut") (v "rOut") (v "cd2") (v "cd4")
        , ln (p "x5" "t")
        , arc (v "rOut") (v "rOut") (v "3cd4") (v "cd4")
        , ln (p "x4" "yHead")
        , ln (p "r" "yHead")
        , ln (p "xm" "yTip")
        , ln (p "x2" "yHead")
        , ln (p "x3" "yHead")
        , ln (p "x3" "x1")
        , arc (v "rIn") (v "rIn") (lit 0) (lit (-5400000))
        , ln (p "x1" "sw")
        , arc (v "rIn") (v "rIn") (v "3cd4") (lit (-5400000))
        , ln (p "sw" "b")
        , cl ] ]
      (trBox "l" "rOut" "sw" "b"))

  , ("curvedRightArrow", PresetDef [("adj1", 25000), ("adj2", 50000), ("adj3", 25000)]
      [ g "maxA2" "*/ 50000 h ss"
      , g "a2"    "pin 0 adj2 maxA2"
      , g "a1"    "pin 0 adj1 a2"
      , g "th"    "*/ ss a1 100000"
      , g "hh"    "*/ ss a2 100000"
      , g "q1"    "+/ th hh 4"
      , g "ry"    "+- hd2 0 q1"
      , g "d2"    "*/ ry 2 1"
      , g "s1"    "*/ d2 d2 1", g "s2" "*/ th th 1", g "s3" "+- s1 0 s2", g "s4" "sqrt s3"
      , g "dxMax" "*/ s4 w d2"
      , g "maxA3" "*/ 100000 dxMax ss"
      , g "a3"    "pin 0 adj3 maxA3"
      , g "hw"    "*/ ss a3 100000"
      , g "y1"    "+- ry th 0"
      , g "w2"    "*/ w w 1", g "hw2" "*/ hw hw 1", g "s5" "+- w2 0 hw2", g "s6" "sqrt s5"
      , g "dy"    "*/ s6 ry w"
      , g "y2"    "+- ry dy 0"
      , g "y3"    "+- y1 dy 0"
      , g "dh"    "+- hh 0 th", g "dh2" "*/ dh 1 2"
      , g "y4"    "+- y2 0 dh2"
      , g "y5"    "+- y3 dh2 0"
      , g "hh2"   "*/ hh 1 2"
      , g "yTip"  "+- b 0 hh2"
      , g "x1"    "+- r 0 hw"
      , g "ang1"  "at2 hw dy"
      , g "st2"   "+- cd2 0 ang1"
      , g "sw1"   "+- 0 0 ang1"
      , g "th2"   "*/ th 1 2"
      , g "ang2"  "at2 dxMax th2"
      , g "sw3"   "+- ang2 0 cd4"
      , g "sw4"   "+- cd4 ang2 0"
      , g "st4"   "+- cd2 0 ang2"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "ry")
        , arc (v "w") (v "ry") (v "cd2") (v "sw1")
        , ln (p "x1" "y4"), ln (p "r" "yTip"), ln (p "x1" "y5"), ln (p "x1" "y3")
        , arc (v "w") (v "ry") (v "st2") (v "ang1"), cl ]
      , pathNoStroke FmDarkenLess
        [ mv (p "r" "th")
        , arc (v "w") (v "ry") (v "3cd4") (v "sw3")
        , arc (v "w") (v "ry") (v "st4") (v "sw4"), cl ]
      , pathNoFill
        [ mv (p "l" "ry")
        , arc (v "w") (v "ry") (v "cd2") (v "sw1")
        , ln (p "x1" "y4"), ln (p "r" "yTip"), ln (p "x1" "y5"), ln (p "x1" "y3")
        , arc (v "w") (v "ry") (v "st2") (v "ang1")
        , ln (p "l" "ry")
        , arc (v "w") (v "ry") (v "cd2") (v "cd4")
        , ln (p "r" "th")
        , arc (v "w") (v "ry") (v "3cd4") (v "sw3") ]
      ]
      (trBox "l" "ry" "x1" "y3"))

  , ("curvedLeftArrow", PresetDef [("adj1", 25000), ("adj2", 50000), ("adj3", 25000)]
      [ g "maxA2" "*/ 50000 h ss"
      , g "a2"    "pin 0 adj2 maxA2"
      , g "a1"    "pin 0 adj1 a2"
      , g "th"    "*/ ss a1 100000"
      , g "hh"    "*/ ss a2 100000"
      , g "q1"    "+/ th hh 4"
      , g "ry"    "+- hd2 0 q1"
      , g "d2"    "*/ ry 2 1"
      , g "s1"    "*/ d2 d2 1", g "s2" "*/ th th 1", g "s3" "+- s1 0 s2", g "s4" "sqrt s3"
      , g "dxMax" "*/ s4 w d2"
      , g "maxA3" "*/ 100000 dxMax ss"
      , g "a3"    "pin 0 adj3 maxA3"
      , g "hw"    "*/ ss a3 100000"
      , g "y1"    "+- ry th 0"
      , g "w2"    "*/ w w 1", g "hw2" "*/ hw hw 1", g "s5" "+- w2 0 hw2", g "s6" "sqrt s5"
      , g "dy"    "*/ s6 ry w"
      , g "y2"    "+- ry dy 0"
      , g "y3"    "+- y1 dy 0"
      , g "dh"    "+- hh 0 th", g "dh2" "*/ dh 1 2"
      , g "y4"    "+- y2 0 dh2"
      , g "y5"    "+- y3 dh2 0"
      , g "hh2"   "*/ hh 1 2"
      , g "yTip"  "+- b 0 hh2"
      , g "ang1"  "at2 hw dy"
      , g "th2"   "*/ th 1 2"
      , g "ang2"  "at2 dxMax th2"
      , g "sw1"   "+- ang2 0 ang1"
      , g "sw2"   "+- ang1 ang2 0"
      , g "st2"   "+- 0 0 ang2"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "yTip"), ln (p "hw" "y4"), ln (p "hw" "y2")
        , arc (v "w") (v "ry") (v "ang1") (v "sw1")
        , arc (v "w") (v "ry") (v "st2") (v "sw2")
        , ln (p "hw" "y5"), cl ]
      , pathNoStroke FmDarkenLess
        [ mv (p "r" "y1")
        , arc (v "w") (v "ry") (lit 0) (lit (-5400000))
        , ln (p "l" "t")
        , arc (v "w") (v "ry") (v "3cd4") (v "cd4"), cl ]
      , pathNoFill
        [ mv (p "r" "y1")
        , arc (v "w") (v "ry") (lit 0) (lit (-5400000))
        , ln (p "l" "t")
        , arc (v "w") (v "ry") (v "3cd4") (v "cd4")
        , ln (p "r" "y1")
        , arc (v "w") (v "ry") (lit 0) (v "ang1")
        , ln (p "hw" "y5"), ln (p "l" "yTip"), ln (p "hw" "y4"), ln (p "hw" "y2")
        , arc (v "w") (v "ry") (v "ang1") (v "sw1") ]
      ]
      (trBox "hw" "ry" "r" "y3"))

  , ("curvedUpArrow", PresetDef [("adj1", 25000), ("adj2", 50000), ("adj3", 25000)]
      [ g "maxA2" "*/ 50000 w ss"
      , g "a2"    "pin 0 adj2 maxA2"
      , g "a1"    "pin 0 adj1 a2"
      , g "th"    "*/ ss a1 100000"
      , g "hh"    "*/ ss a2 100000"
      , g "q1"    "+/ th hh 4"
      , g "rx"    "+- wd2 0 q1"
      , g "d2"    "*/ rx 2 1"
      , g "s1"    "*/ d2 d2 1", g "s2" "*/ th th 1", g "s3" "+- s1 0 s2", g "s4" "sqrt s3"
      , g "dyMax" "*/ s4 h d2"
      , g "maxA3" "*/ 100000 dyMax ss"
      , g "a3"    "pin 0 adj3 maxA3"
      , g "hw"    "*/ ss a3 100000"
      , g "x1"    "+- rx th 0"
      , g "h2"    "*/ h h 1", g "hw2" "*/ hw hw 1", g "s5" "+- h2 0 hw2", g "s6" "sqrt s5"
      , g "dx"    "*/ s6 rx h"
      , g "x2"    "+- rx dx 0"
      , g "x3"    "+- x1 dx 0"
      , g "dh"    "+- hh 0 th", g "dh2" "*/ dh 1 2"
      , g "x4"    "+- x2 0 dh2"
      , g "x5"    "+- x3 dh2 0"
      , g "hh2"   "*/ hh 1 2"
      , g "xTip"  "+- r 0 hh2"
      , g "ang1"  "at2 hw dx"
      , g "th2"   "*/ th 1 2"
      , g "ang2"  "at2 dyMax th2"
      , g "sw2"   "+- ang2 0 ang1"
      , g "st1"   "+- cd4 0 ang1"
      , g "sw1"   "+- ang1 ang2 0"
      , g "st2"   "+- cd4 0 ang2"
      , g "xm"    "+/ rx x1 2"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "xTip" "t"), ln (p "x5" "hw"), ln (p "x3" "hw")
        , arc (v "rx") (v "h") (v "st1") (v "sw1")
        , arc (v "rx") (v "h") (v "st2") (v "sw2")
        , ln (p "x4" "hw"), cl ]
      , pathNoStroke FmDarkenLess
        [ mv (p "rx" "b")
        , arc (v "rx") (v "h") (v "cd4") (v "cd4")
        , ln (p "th" "t")
        , arc (v "rx") (v "h") (v "cd2") (lit (-5400000)), cl ]
      , pathNoFill
        [ mv (p "xm" "dyMax")
        , arc (v "rx") (v "h") (v "st2") (v "sw2")
        , ln (p "x4" "hw"), ln (p "xTip" "t"), ln (p "x5" "hw"), ln (p "x3" "hw")
        , arc (v "rx") (v "h") (v "st1") (v "ang1")
        , ln (p "rx" "b")
        , arc (v "rx") (v "h") (v "cd4") (v "cd4")
        , ln (p "th" "t")
        , arc (v "rx") (v "h") (v "cd2") (lit (-5400000)) ]
      ]
      (trBox "rx" "hw" "x3" "b"))

  , ("curvedDownArrow", PresetDef [("adj1", 25000), ("adj2", 50000), ("adj3", 25000)]
      [ g "maxA2" "*/ 50000 w ss"
      , g "a2"    "pin 0 adj2 maxA2"
      , g "a1"    "pin 0 adj1 a2"
      , g "th"    "*/ ss a1 100000"
      , g "hh"    "*/ ss a2 100000"
      , g "q1"    "+/ th hh 4"
      , g "rx"    "+- wd2 0 q1"
      , g "d2"    "*/ rx 2 1"
      , g "s1"    "*/ d2 d2 1", g "s2" "*/ th th 1", g "s3" "+- s1 0 s2", g "s4" "sqrt s3"
      , g "dyMax" "*/ s4 h d2"
      , g "maxA3" "*/ 100000 dyMax ss"
      , g "a3"    "pin 0 adj3 maxA3"
      , g "hw"    "*/ ss a3 100000"
      , g "x1"    "+- rx th 0"
      , g "h2"    "*/ h h 1", g "hw2" "*/ hw hw 1", g "s5" "+- h2 0 hw2", g "s6" "sqrt s5"
      , g "dx"    "*/ s6 rx h"
      , g "x2"    "+- rx dx 0"
      , g "x3"    "+- x1 dx 0"
      , g "dh"    "+- hh 0 th", g "dh2" "*/ dh 1 2"
      , g "x4"    "+- x2 0 dh2"
      , g "x5"    "+- x3 dh2 0"
      , g "hh2"   "*/ hh 1 2"
      , g "xTip"  "+- r 0 hh2"
      , g "y1"    "+- b 0 hw"
      , g "ang1"  "at2 hw dx"
      , g "sw1"   "+- 0 0 ang1"
      , g "y2"    "+- b 0 dyMax"
      , g "xm"    "+/ rx x1 2"
      , g "th2"   "*/ th 1 2"
      , g "ang2"  "at2 dyMax th2"
      , g "st1"   "+- 3cd4 ang1 0"
      , g "st3"   "+- 3cd4 0 ang2"
      , g "sw3"   "+- ang2 0 cd4"
      , g "sw4"   "+- cd4 ang2 0"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "xTip" "b"), ln (p "x4" "y1"), ln (p "x2" "y1")
        , arc (v "rx") (v "h") (v "st1") (v "sw1")
        , ln (p "x1" "t")
        , arc (v "rx") (v "h") (v "3cd4") (v "ang1")
        , ln (p "x5" "y1"), cl ]
      , pathNoStroke FmDarkenLess
        [ mv (p "xm" "y2")
        , arc (v "rx") (v "h") (v "st3") (v "sw3")
        , ln (p "l" "b")
        , arc (v "rx") (v "h") (v "cd2") (v "sw4"), cl ]
      , pathNoFill
        [ mv (p "xm" "y2")
        , arc (v "rx") (v "h") (v "st3") (v "sw3")
        , ln (p "l" "b")
        , arc (v "rx") (v "h") (v "cd2") (v "cd4")
        , ln (p "x1" "t")
        , arc (v "rx") (v "h") (v "3cd4") (v "ang1")
        , ln (p "x5" "y1"), ln (p "xTip" "b"), ln (p "x4" "y1"), ln (p "x2" "y1")
        , arc (v "rx") (v "h") (v "st1") (v "sw1") ]
      ]
      (trBox "rx" "t" "x3" "y1"))

  , ("chevron", PresetDef [("adj", 50000)]
      [ g "maxAdj" "*/ 100000 w ss"
      , g "a"  "pin 0 adj maxAdj"
      , g "dx" "*/ ss a 100000"
      , g "x1" "+- r 0 dx"
      , g "il" "*/ dx 1 2"
      , g "ir" "+- r 0 il"
      ]
      [ pathN
        [ mv (p "l" "t"), ln (p "x1" "t"), ln (p "r" "vc")
        , ln (p "x1" "b"), ln (p "l" "b"), ln (p "dx" "vc"), cl ] ]
      (trBox "il" "t" "ir" "b"))

  , ("homePlate", PresetDef [("adj", 50000)]
      [ g "maxAdj" "*/ 100000 w ss"
      , g "a"  "pin 0 adj maxAdj"
      , g "dx" "*/ ss a 100000"
      , g "x1" "+- r 0 dx"
      , g "dx2" "*/ dx 1 2"
      , g "ir" "+- r 0 dx2"
      ]
      [ pathN
        [ mv (p "l" "t"), ln (p "x1" "t"), ln (p "r" "vc")
        , ln (p "x1" "b"), ln (p "l" "b"), cl ] ]
      (trBox "l" "t" "x1" "b"))

  , ("notchedRightArrow", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "maxAdj2" "*/ 100000 w ss"
      , g "a1" "pin 0 adj1 100000"
      , g "a2" "pin 0 adj2 maxAdj2"
      , g "dx1" "*/ ss a2 100000"
      , g "x1" "+- r 0 dx1"
      , g "dy1" "*/ h a1 200000"
      , g "y1" "+- vc 0 dy1"
      , g "y2" "+- vc dy1 0"
      , g "x0" "*/ dy1 dx1 hd2"
      ]
      [ pathN
        [ mv (p "l" "y1"), ln (p "x1" "y1"), ln (p "x1" "t")
        , ln (p "r" "vc"), ln (p "x1" "b"), ln (p "x1" "y2")
        , ln (p "l" "y2"), ln (p "x0" "vc"), cl ] ]
      (trBox "x0" "y1" "x1" "y2"))

  , ("stripedRightArrow", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "maxAdj2" "*/ 100000 w ss"
      , g "a1" "pin 0 adj1 100000"
      , g "a2" "pin 0 adj2 maxAdj2"
      , g "dx1" "*/ ss a2 100000"
      , g "x5" "+- r 0 dx1"
      , g "dy1" "*/ h a1 200000"
      , g "y1" "+- vc 0 dy1"
      , g "y2" "+- vc dy1 0"
      , g "x1" "*/ w 1 32"
      , g "x2" "*/ w 2 32"
      , g "x3" "*/ w 4 32"
      , g "x4" "*/ w 5 32"
      , g "x6" "max x4 x5"
      ]
      [ pathN [mv (p "l" "y1"), ln (p "x1" "y1"), ln (p "x1" "y2"), ln (p "l" "y2"), cl]
      , pathN [mv (p "x2" "y1"), ln (p "x3" "y1"), ln (p "x3" "y2"), ln (p "x2" "y2"), cl]
      , pathN
        [ mv (p "x4" "y1"), ln (p "x6" "y1"), ln (p "x6" "t")
        , ln (p "r" "vc"), ln (p "x6" "b"), ln (p "x6" "y2")
        , ln (p "x4" "y2"), cl ]
      ]
      (trBox "x4" "y1" "x6" "y2"))

    -- =====================================================================
    -- Callouts
    -- =====================================================================
  , ("wedgeRectCallout", PresetDef [("adj1", -20833), ("adj2", 62500)]
      [ g "dxPos" "*/ w adj1 100000"
      , g "dyPos" "*/ h adj2 100000"
      , g "xPos"  "+- hc dxPos 0"
      , g "yPos"  "+- vc dyPos 0"
      , g "dq"    "*/ dxPos h w"
      , g "ady"   "abs dyPos"
      , g "adq"   "abs dq"
      , g "dz"    "+- ady 0 adq"
      , g "xg1"   "?: dxPos 7 2"
      , g "xg2"   "?: dxPos 10 5"
      , g "x1"    "*/ w xg1 12"
      , g "x2"    "*/ w xg2 12"
      , g "yg1"   "?: dyPos 7 2"
      , g "yg2"   "?: dyPos 10 5"
      , g "y1"    "*/ h yg1 12"
      , g "y2"    "*/ h yg2 12"
      , g "xl0"   "?: dxPos 0 xPos"
      , g "xl"    "?: dz 0 xl0"
      , g "xt0"   "?: dyPos x1 xPos"
      , g "xt"    "?: dz xt0 x1"
      , g "xr0"   "?: dxPos xPos r"
      , g "xr"    "?: dz r xr0"
      , g "xb0"   "?: dyPos xPos x1"
      , g "xb"    "?: dz xb0 x1"
      , g "yl0"   "?: dxPos y1 yPos"
      , g "yl"    "?: dz y1 yl0"
      , g "yt0"   "?: dyPos 0 yPos"
      , g "yt"    "?: dz yt0 0"
      , g "yr0"   "?: dxPos yPos y1"
      , g "yr"    "?: dz y1 yr0"
      , g "yb0"   "?: dyPos yPos b"
      , g "yb"    "?: dz yb0 b"
      ]
      [ pathN
        [ mv (p "l" "t"), ln (p "x1" "t"), ln (p "xt" "yt"), ln (p "x2" "t")
        , ln (p "r" "t"), ln (p "r" "y1"), ln (p "xr" "yr"), ln (p "r" "y2")
        , ln (p "r" "b"), ln (p "x2" "b"), ln (p "xb" "yb"), ln (p "x1" "b")
        , ln (p "l" "b"), ln (p "l" "y2"), ln (p "xl" "yl"), ln (p "l" "y1")
        , cl ] ]
      trFull)

  , ("wedgeRoundRectCallout", PresetDef [("adj1", -20833), ("adj2", 62500), ("adj3", 16667)]
      [ g "dxPos" "*/ w adj1 100000"
      , g "dyPos" "*/ h adj2 100000"
      , g "xPos"  "+- hc dxPos 0"
      , g "yPos"  "+- vc dyPos 0"
      , g "dq"    "*/ dxPos h w"
      , g "ady"   "abs dyPos"
      , g "adq"   "abs dq"
      , g "dz"    "+- ady 0 adq"
      , g "xg1"   "?: dxPos 7 2"
      , g "xg2"   "?: dxPos 10 5"
      , g "x1"    "*/ w xg1 12"
      , g "x2"    "*/ w xg2 12"
      , g "yg1"   "?: dyPos 7 2"
      , g "yg2"   "?: dyPos 10 5"
      , g "y1"    "*/ h yg1 12"
      , g "y2"    "*/ h yg2 12"
      , g "xl0"   "?: dxPos 0 xPos"
      , g "xl"    "?: dz 0 xl0"
      , g "xt0"   "?: dyPos x1 xPos"
      , g "xt"    "?: dz xt0 x1"
      , g "xr0"   "?: dxPos xPos r"
      , g "xr"    "?: dz r xr0"
      , g "xb0"   "?: dyPos xPos x1"
      , g "xb"    "?: dz xb0 x1"
      , g "yl0"   "?: dxPos y1 yPos"
      , g "yl"    "?: dz y1 yl0"
      , g "yt0"   "?: dyPos 0 yPos"
      , g "yt"    "?: dz yt0 0"
      , g "yr0"   "?: dxPos yPos y1"
      , g "yr"    "?: dz y1 yr0"
      , g "yb0"   "?: dyPos yPos b"
      , g "yb"    "?: dz yb0 b"
      , g "a3"    "pin 0 adj3 50000"
      , g "rx"    "*/ ss a3 100000"
      , g "rx2"   "+- r 0 rx"
      , g "ry2"   "+- b 0 rx"
      , g "il"    "*/ rx 29289 100000"
      , g "ir"    "+- r 0 il"
      , g "ib"    "+- b 0 il"
      ]
      [ pathN
        [ mv (p "l" "rx")
        , arc (v "rx") (v "rx") (v "cd2") (v "cd4")
        , ln (p "x1" "t"), ln (p "xt" "yt"), ln (p "x2" "t"), ln (p "rx2" "t")
        , arc (v "rx") (v "rx") (v "3cd4") (v "cd4")
        , ln (p "r" "y1"), ln (p "xr" "yr"), ln (p "r" "y2"), ln (p "r" "ry2")
        , arc (v "rx") (v "rx") (lit 0) (v "cd4")
        , ln (p "x2" "b"), ln (p "xb" "yb"), ln (p "x1" "b"), ln (p "rx" "b")
        , arc (v "rx") (v "rx") (v "cd4") (v "cd4")
        , ln (p "l" "y2"), ln (p "xl" "yl"), ln (p "l" "y1")
        , cl ] ]
      (trBox "il" "il" "ir" "ib"))

  , ("wedgeEllipseCallout", PresetDef [("adj1", -20833), ("adj2", 62500)]
      [ g "dxPos" "*/ w adj1 100000"
      , g "dyPos" "*/ h adj2 100000"
      , g "xPos"  "+- hc dxPos 0"
      , g "yPos"  "+- vc dyPos 0"
      , g "ang"   "at2 dxPos dyPos"
      , g "stAng" "+- ang 600000 0"
      , g "swAng" "val 20400000"
      , g "wt1"   "sin wd2 stAng"
      , g "ht1"   "cos hd2 stAng"
      , g "dx1"   "cat2 wd2 ht1 wt1"
      , g "dy1"   "sat2 hd2 ht1 wt1"
      , g "x1"    "+- hc dx1 0"
      , g "y1"    "+- vc dy1 0"
      , g "idx"   "cos wd2 2700000"
      , g "idy"   "sin hd2 2700000"
      , g "il"    "+- hc 0 idx"
      , g "ir"    "+- hc idx 0"
      , g "it"    "+- vc 0 idy"
      , g "ib"    "+- vc idy 0"
      ]
      [ pathN
        [ mv (p "xPos" "yPos")
        , ln (p "x1" "y1")
        , arc (v "wd2") (v "hd2") (v "stAng") (v "swAng")
        , cl ] ]
      (trBox "il" "it" "ir" "ib"))

  , ("cloudCallout", PresetDef [("adj1", -20833), ("adj2", 62500)]
      [ g "dxPos" "*/ w adj1 100000"
      , g "dyPos" "*/ h adj2 100000"
      , g "xPos"  "+- hc dxPos 0"
      , g "yPos"  "+- vc dyPos 0"
      , g "ht1"   "cat2 hd2 dxPos dyPos"
      , g "wt1"   "sat2 wd2 dxPos dyPos"
      , g "ex0"   "cat2 wd2 ht1 wt1"
      , g "ey0"   "sat2 hd2 ht1 wt1"
      , g "ex"    "+- hc ex0 0"
      , g "ey"    "+- vc ey0 0"
      , g "vx"    "+- ex 0 xPos"
      , g "vy"    "+- ey 0 yPos"
      , g "dist"  "mod vx vy 0"
      , g "d0"    "*/ ss 6600 21600"
      , g "d1"    "+- dist 0 d0"
      , g "d13"   "*/ d1 1 3"
      , g "r1"    "*/ ss 1800 21600"
      , g "r2"    "*/ ss 1200 21600"
      , g "r3"    "*/ ss 600 21600"
      , g "m1"    "+- d13 r1 0"
      , g "bx2"   "*/ m1 vx dist", g "by2" "*/ m1 vy dist"
      , g "cx2"   "+- bx2 xPos 0", g "cy2" "+- by2 yPos 0"
      , g "d48"   "*/ ss 4800 21600"
      , g "d23"   "*/ d13 2 1"
      , g "m2"    "+- d48 d23 0"
      , g "bx1"   "*/ m2 vx dist", g "by1" "*/ m2 vy dist"
      , g "cx1"   "+- bx1 xPos 0", g "cy1" "+- by1 yPos 0"
      , g "xPosR" "+- xPos r3 0"
      , g "cx2R"  "+- cx2 r2 0"
      , g "cx1R"  "+- cx1 r1 0"
      , g "il"    "*/ w 2977 21600", g "it" "*/ h 3262 21600"
      , g "ir"    "*/ w 17087 21600", g "ib" "*/ h 17337 21600"
      ]
      [ cloudOutline43200
      , pathN [mv (p "xPosR" "yPos"), arc (v "r3") (v "r3") (lit 0) (lit 21600000), cl]
      , pathN [mv (p "cx2R" "cy2"),   arc (v "r2") (v "r2") (lit 0) (lit 21600000), cl]
      , pathN [mv (p "cx1R" "cy1"),   arc (v "r1") (v "r1") (lit 0) (lit 21600000), cl]
      , cloudCreases43200
      ]
      (trBox "il" "it" "ir" "ib"))

  , ("borderCallout1", PresetDef [("adj1", 18750), ("adj2", -8333), ("adj3", 112500), ("adj4", -38333)]
      [ g "y1" "*/ h adj1 100000"
      , g "x1" "*/ w adj2 100000"
      , g "y2" "*/ h adj3 100000"
      , g "x2" "*/ w adj4 100000"
      ]
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl]
      , pathNoFill [mv (p "x1" "y1"), ln (p "x2" "y2")]
      ]
      trFull)

  , ("borderCallout2", PresetDef [("adj1", 18750), ("adj2", -8333), ("adj3", 18750), ("adj4", -16667), ("adj5", 112500), ("adj6", -46667)]
      [ g "y1" "*/ h adj1 100000"
      , g "x1" "*/ w adj2 100000"
      , g "y2" "*/ h adj3 100000"
      , g "x2" "*/ w adj4 100000"
      , g "y3" "*/ h adj5 100000"
      , g "x3" "*/ w adj6 100000"
      ]
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl]
      , pathNoFill [mv (p "x1" "y1"), ln (p "x2" "y2"), ln (p "x3" "y3")]
      ]
      trFull)

  , ("borderCallout3", PresetDef [("adj1", 18750), ("adj2", -8333), ("adj3", 18750), ("adj4", -16667), ("adj5", 100000), ("adj6", -16667), ("adj7", 112500), ("adj8", -64583)]
      [ g "y1" "*/ h adj1 100000", g "x1" "*/ w adj2 100000"
      , g "y2" "*/ h adj3 100000", g "x2" "*/ w adj4 100000"
      , g "y3" "*/ h adj5 100000", g "x3" "*/ w adj6 100000"
      , g "y4" "*/ h adj7 100000", g "x4" "*/ w adj8 100000"
      ]
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl]
      , pathNoFill [mv (p "x1" "y1"), ln (p "x2" "y2"), ln (p "x3" "y3"), ln (p "x4" "y4")]
      ]
      trFull)

  , ("callout1", PresetDef [("adj1", 18750), ("adj2", -8333), ("adj3", 112500), ("adj4", -38333)]
      [ g "y1" "*/ h adj1 100000", g "x1" "*/ w adj2 100000"
      , g "y2" "*/ h adj3 100000", g "x2" "*/ w adj4 100000"
      ]
      [ pathNoStroke FmNorm [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl]
      , pathNoFill [mv (p "x1" "y1"), ln (p "x2" "y2")]
      ]
      trFull)

  , ("callout2", PresetDef [("adj1", 18750), ("adj2", -8333), ("adj3", 18750), ("adj4", -16667), ("adj5", 112500), ("adj6", -46667)]
      [ g "y1" "*/ h adj1 100000", g "x1" "*/ w adj2 100000"
      , g "y2" "*/ h adj3 100000", g "x2" "*/ w adj4 100000"
      , g "y3" "*/ h adj5 100000", g "x3" "*/ w adj6 100000"
      ]
      [ pathNoStroke FmNorm [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl]
      , pathNoFill [mv (p "x1" "y1"), ln (p "x2" "y2"), ln (p "x3" "y3")]
      ]
      trFull)

    -- =====================================================================
    -- Flowchart shapes (all 20 requested + standard extras)
    -- =====================================================================
  , ("flowChartProcess", PresetDef [] []
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl] ]
      trFull)

  , ("flowChartAlternateProcess", PresetDef []
      [ g "x1" "val ssd6", g "x2" "+- r 0 x1", g "y2" "+- b 0 x1" ]
      [ pathN
        [ mv (p "l" "x1"), arc (v "x1") (v "x1") (v "cd2") (v "cd4")
        , ln (p "x2" "t"), arc (v "x1") (v "x1") (v "3cd4") (v "cd4")
        , ln (p "r" "y2"), arc (v "x1") (v "x1") (lit 0) (v "cd4")
        , ln (p "x1" "b"), arc (v "x1") (v "x1") (v "cd4") (v "cd4"), cl ] ]
      trFull)

  , ("flowChartDecision", PresetDef []
      [ g "il" "val wd4", g "ir" "+- r 0 wd4", g "it" "val hd4", g "ib" "+- b 0 hd4" ]
      [ pathN [mv (p "l" "vc"), ln (p "hc" "t"), ln (p "r" "vc"), ln (p "hc" "b"), cl] ]
      (trBox "il" "it" "ir" "ib"))

  , ("flowChartTerminator", PresetDef []
      [ g "x1" "val wd6", g "x2" "+- r 0 wd6" ]
      [ pathN
        [ mv (p "x1" "t"), ln (p "x2" "t")
        , arc (v "x1") (v "hd2") (v "3cd4") (v "cd2")
        , ln (p "x1" "b")
        , arc (v "x1") (v "hd2") (v "cd4") (v "cd2"), cl ] ]
      (trBox "x1" "t" "x2" "b"))

  , ("flowChartInputOutput", PresetDef []
      [ g "x1" "val wd5", g "x2" "+- r 0 wd5" ]
      [ pathN [mv (p "l" "b"), ln (p "x1" "t"), ln (p "r" "t"), ln (p "x2" "b"), cl] ]
      (trBox "x1" "t" "x2" "b"))

  , ("flowChartDocument", PresetDef []
      [ g "ib" "*/ h 17322 21600" ]
      [ path21600
        [ mv (pl 0 0), ln (pl 21600 0), ln (pl 21600 17322)
        , cb (pl 10800 17322) (pl 10800 23922) (pl 0 20172)
        , cl ] ]
      (trBox "l" "t" "r" "ib"))

  , ("flowChartMultidocument", PresetDef []
      [ g "it" "*/ h 3675 21600", g "ir" "*/ w 18595 21600", g "ib" "*/ h 18022 21600" ]
      [ PresetPath 21600 21600 FmNorm False
        [ mv (pl 0 20782)
        , cb (pl 9298 23542) (pl 9298 18022) (pl 18595 18022)
        , ln (pl 18595 3675), ln (pl 0 3675), cl
        , mv (pl 1532 3675), ln (pl 1532 1815), ln (pl 20000 1815), ln (pl 20000 16252)
        , cb (pl 19298 16252) (pl 18595 16352) (pl 18595 16352)
        , ln (pl 18595 3675), cl
        , mv (pl 2972 1815), ln (pl 2972 0), ln (pl 21600 0), ln (pl 21600 14392)
        , cb (pl 20800 14392) (pl 20000 14467) (pl 20000 14467)
        , ln (pl 20000 1815), cl ]
      , PresetPath 21600 21600 FmNone True
        [ mv (pl 0 3675), ln (pl 18595 3675), ln (pl 18595 18022)
        , cb (pl 9298 18022) (pl 9298 23542) (pl 0 20782), cl
        , mv (pl 1532 3675), ln (pl 1532 1815), ln (pl 20000 1815), ln (pl 20000 16252)
        , cb (pl 19298 16252) (pl 18595 16352) (pl 18595 16352)
        , mv (pl 2972 1815), ln (pl 2972 0), ln (pl 21600 0), ln (pl 21600 14392)
        , cb (pl 20800 14392) (pl 20000 14467) (pl 20000 14467) ]
      ]
      (trBox "l" "it" "ir" "ib"))

  , ("flowChartPredefinedProcess", PresetDef []
      [ g "x1" "val wd8", g "x2" "+- r 0 wd8" ]
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl]
      , pathNoFill [mv (p "x1" "t"), ln (p "x1" "b"), mv (p "x2" "t"), ln (p "x2" "b")]
      ]
      (trBox "x1" "t" "x2" "b"))

  , ("flowChartManualInput", PresetDef []
      [ g "y1" "val hd5" ]
      [ pathN [mv (p "l" "y1"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl] ]
      (trBox "l" "y1" "r" "b"))

  , ("flowChartManualOperation", PresetDef []
      [ g "x1" "val wd5", g "x2" "+- r 0 wd5" ]
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "x2" "b"), ln (p "x1" "b"), cl] ]
      (trBox "x1" "t" "x2" "b"))

  , ("flowChartConnector", PresetDef []
      [ g "idx" "cos wd2 2700000", g "idy" "sin hd2 2700000"
      , g "il" "+- hc 0 idx", g "ir" "+- hc idx 0", g "it" "+- vc 0 idy", g "ib" "+- vc idy 0" ]
      [ pathN
        [ mv (p "l" "vc")
        , arc (v "wd2") (v "hd2") (v "cd2") (v "cd4")
        , arc (v "wd2") (v "hd2") (v "3cd4") (v "cd4")
        , arc (v "wd2") (v "hd2") (lit 0) (v "cd4")
        , arc (v "wd2") (v "hd2") (v "cd4") (v "cd4"), cl ] ]
      (trBox "il" "it" "ir" "ib"))

  , ("flowChartOffpageConnector", PresetDef []
      [ g "y1" "*/ h 4 5" ]
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "y1"), ln (p "hc" "b"), ln (p "l" "y1"), cl] ]
      (trBox "l" "t" "r" "y1"))

  , ("flowChartPreparation", PresetDef []
      [ g "x1" "val wd5", g "x2" "+- r 0 wd5" ]
      [ pathN [mv (p "l" "vc"), ln (p "x1" "t"), ln (p "x2" "t"), ln (p "r" "vc"), ln (p "x2" "b"), ln (p "x1" "b"), cl] ]
      (trBox "x1" "t" "x2" "b"))

  , ("flowChartPunchedCard", PresetDef []
      [ g "x1" "val wd5", g "y1" "val hd5" ]
      [ pathN [mv (p "l" "y1"), ln (p "x1" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl] ]
      (trBox "l" "y1" "r" "b"))

  , ("flowChartDelay", PresetDef []
      [ g "x1" "val hc" ]
      [ pathN
        [ mv (p "l" "t"), ln (p "hc" "t")
        , arc (v "wd2") (v "hd2") (v "3cd4") (v "cd2")
        , ln (p "l" "b"), cl ] ]
      (trBox "l" "t" "hc" "b"))

  , ("flowChartDisplay", PresetDef []
      [ g "x1" "val wd6", g "x2" "+- r 0 wd6" ]
      [ pathN
        [ mv (p "l" "vc"), ln (p "x1" "t"), ln (p "x2" "t")
        , arc (v "x1") (v "hd2") (v "3cd4") (v "cd2")
        , ln (p "x1" "b"), cl ] ]
      (trBox "x1" "t" "x2" "b"))

  , ("flowChartMagneticDisk", PresetDef []
      [ g "y1" "val hd6", g "y2" "+- b 0 hd6" ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "y1")
        , arc (v "wd2") (v "y1") (v "cd2") (v "cd2")
        , ln (p "r" "y2")
        , arc (v "wd2") (v "y1") (lit 0) (v "cd2"), cl ]
      , pathNoFill
        [ mv (p "r" "y1")
        , arc (v "wd2") (v "y1") (lit 0) (v "cd2")
        , mv (p "l" "y1")
        , arc (v "wd2") (v "y1") (v "cd2") (v "cd2")
        , ln (p "r" "y2")
        , arc (v "wd2") (v "y1") (lit 0) (v "cd2"), cl ]
      ]
      (trBox "l" "y1" "r" "y2"))

  , ("flowChartSort", PresetDef []
      [ g "il" "val wd4", g "ir" "+- r 0 wd4", g "it" "val hd4", g "ib" "+- b 0 hd4" ]
      [ pathN [mv (p "l" "vc"), ln (p "hc" "t"), ln (p "r" "vc"), ln (p "hc" "b"), cl]
      , pathNoFill [mv (p "l" "vc"), ln (p "r" "vc")]
      ]
      (trBox "il" "it" "ir" "ib"))

  , ("flowChartMerge", PresetDef []
      [ g "il" "val wd4", g "ir" "+- r 0 wd4" ]
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "hc" "b"), cl] ]
      (trBox "il" "t" "ir" "vc"))

  , ("flowChartExtract", PresetDef []
      [ g "il" "val wd4", g "ir" "+- r 0 wd4" ]
      [ pathN [mv (p "l" "b"), ln (p "hc" "t"), ln (p "r" "b"), cl] ]
      (trBox "il" "vc" "ir" "b"))

  , ("flowChartOr", PresetDef []
      [ g "idx" "cos wd2 2700000", g "idy" "sin hd2 2700000"
      , g "il" "+- hc 0 idx", g "ir" "+- hc idx 0", g "it" "+- vc 0 idy", g "ib" "+- vc idy 0" ]
      [ pathN
        [ mv (p "l" "vc")
        , arc (v "wd2") (v "hd2") (v "cd2") (v "cd4")
        , arc (v "wd2") (v "hd2") (v "3cd4") (v "cd4")
        , arc (v "wd2") (v "hd2") (lit 0) (v "cd4")
        , arc (v "wd2") (v "hd2") (v "cd4") (v "cd4"), cl ]
      , pathNoFill [mv (p "hc" "t"), ln (p "hc" "b"), mv (p "l" "vc"), ln (p "r" "vc")]
      ]
      (trBox "il" "it" "ir" "ib"))

  , ("flowChartSummingJunction", PresetDef []
      [ g "idx" "cos wd2 2700000", g "idy" "sin hd2 2700000"
      , g "il" "+- hc 0 idx", g "ir" "+- hc idx 0", g "it" "+- vc 0 idy", g "ib" "+- vc idy 0" ]
      [ pathN
        [ mv (p "l" "vc")
        , arc (v "wd2") (v "hd2") (v "cd2") (v "cd4")
        , arc (v "wd2") (v "hd2") (v "3cd4") (v "cd4")
        , arc (v "wd2") (v "hd2") (lit 0) (v "cd4")
        , arc (v "wd2") (v "hd2") (v "cd4") (v "cd4"), cl ]
      , pathNoFill [mv (p "il" "it"), ln (p "ir" "ib"), mv (p "ir" "it"), ln (p "il" "ib")]
      ]
      (trBox "il" "it" "ir" "ib"))

  , ("flowChartInternalStorage", PresetDef []
      [ g "x1" "val wd8", g "y1" "val hd8" ]
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl]
      , pathNoFill [mv (p "x1" "t"), ln (p "x1" "b"), mv (p "l" "y1"), ln (p "r" "y1")]
      ]
      (trBox "x1" "y1" "r" "b"))

  , ("flowChartCollate", PresetDef [] []
      [ pathN [mv (p "l" "t"), ln (p "r" "t"), ln (p "l" "b"), ln (p "r" "b"), cl] ]
      trFull)

    -- =====================================================================
    -- Braces and brackets
    -- =====================================================================
  , ("leftBrace", PresetDef [("adj1", 8333), ("adj2", 50000)]
      [ g "a2"  "pin 0 adj2 100000"
      , g "q1"  "+- 100000 0 a2"
      , g "q2"  "min q1 a2"
      , g "q3"  "*/ q2 1 2"
      , g "maxAdj1" "*/ q3 h ss"
      , g "a1"  "pin 0 adj1 maxAdj1"
      , g "y1"  "*/ ss a1 100000"
      , g "y3"  "*/ h a2 100000"
      , g "y4"  "+- y3 y1 0"
      , g "dx1" "cos wd2 2700000"
      , g "dy1" "sin y1 2700000"
      , g "il"  "+- r 0 dx1"
      , g "it"  "+- y1 0 dy1"
      , g "ib"  "+- b dy1 y1"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "r" "b")
        , arc (v "wd2") (v "y1") (v "cd4") (v "cd4")
        , ln (p "hc" "y4")
        , arc (v "wd2") (v "y1") (lit 0) (lit (-5400000))
        , arc (v "wd2") (v "y1") (v "cd4") (lit (-5400000))
        , ln (p "hc" "y1")
        , arc (v "wd2") (v "y1") (v "cd2") (v "cd4")
        , cl
        ]
      , pathNoFill
        [ mv (p "r" "b")
        , arc (v "wd2") (v "y1") (v "cd4") (v "cd4")
        , ln (p "hc" "y4")
        , arc (v "wd2") (v "y1") (lit 0) (lit (-5400000))
        , arc (v "wd2") (v "y1") (v "cd4") (lit (-5400000))
        , ln (p "hc" "y1")
        , arc (v "wd2") (v "y1") (v "cd2") (v "cd4")
        ] ]
      (trBox "il" "it" "r" "ib"))

  , ("rightBrace", PresetDef [("adj1", 8333), ("adj2", 50000)]
      [ g "a2"  "pin 0 adj2 100000"
      , g "q1"  "+- 100000 0 a2"
      , g "q2"  "min q1 a2"
      , g "q3"  "*/ q2 1 2"
      , g "maxAdj1" "*/ q3 h ss"
      , g "a1"  "pin 0 adj1 maxAdj1"
      , g "y1"  "*/ ss a1 100000"
      , g "y3"  "*/ h a2 100000"
      , g "y2"  "+- y3 0 y1"
      , g "y4"  "+- b 0 y1"
      , g "dx1" "cos wd2 2700000"
      , g "dy1" "sin y1 2700000"
      , g "ir"  "+- l dx1 0"
      , g "it"  "+- y1 0 dy1"
      , g "ib"  "+- b dy1 y1"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "t")
        , arc (v "wd2") (v "y1") (v "3cd4") (v "cd4")
        , ln (p "hc" "y2")
        , arc (v "wd2") (v "y1") (v "cd2") (lit (-5400000))
        , arc (v "wd2") (v "y1") (v "3cd4") (lit (-5400000))
        , ln (p "hc" "y4")
        , arc (v "wd2") (v "y1") (lit 0) (v "cd4")
        , cl
        ]
      , pathNoFill
        [ mv (p "l" "t")
        , arc (v "wd2") (v "y1") (v "3cd4") (v "cd4")
        , ln (p "hc" "y2")
        , arc (v "wd2") (v "y1") (v "cd2") (lit (-5400000))
        , arc (v "wd2") (v "y1") (v "3cd4") (lit (-5400000))
        , ln (p "hc" "y4")
        , arc (v "wd2") (v "y1") (lit 0) (v "cd4")
        ] ]
      (trBox "l" "it" "ir" "ib"))

  , ("bracePair", PresetDef [("adj", 8333)]
      [ g "a"  "pin 0 adj 25000"
      , g "y1" "*/ ss a 100000"
      , g "x2" "*/ ss a 50000"
      , g "x3" "+- r 0 x2"
      , g "x4" "+- r 0 y1"
      , g "y2" "+- vc 0 y1"
      , g "y3" "+- vc y1 0"
      , g "y4" "+- b 0 y1"
      , g "il0" "*/ y1 29289 100000"
      , g "il" "+- y1 il0 0"
      , g "ir" "+- r 0 il"
      , g "ib" "+- b 0 il0"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "x2" "b")
        , arc (v "y1") (v "y1") (v "cd4") (v "cd4")
        , ln (p "y1" "y3")
        , arc (v "y1") (v "y1") (lit 0) (lit (-5400000))
        , arc (v "y1") (v "y1") (v "cd4") (lit (-5400000))
        , ln (p "y1" "y1")
        , arc (v "y1") (v "y1") (v "cd2") (v "cd4")
        , ln (p "x3" "t")
        , arc (v "y1") (v "y1") (v "3cd4") (v "cd4")
        , ln (p "x4" "y2")
        , arc (v "y1") (v "y1") (v "cd2") (lit (-5400000))
        , arc (v "y1") (v "y1") (v "3cd4") (lit (-5400000))
        , ln (p "x4" "y4")
        , arc (v "y1") (v "y1") (lit 0) (v "cd4")
        , cl
        ]
      , pathNoFill
        [ mv (p "x2" "b")
        , arc (v "y1") (v "y1") (v "cd4") (v "cd4")
        , ln (p "y1" "y3")
        , arc (v "y1") (v "y1") (lit 0) (lit (-5400000))
        , arc (v "y1") (v "y1") (v "cd4") (lit (-5400000))
        , ln (p "y1" "y1")
        , arc (v "y1") (v "y1") (v "cd2") (v "cd4")
        , mv (p "x3" "t")
        , arc (v "y1") (v "y1") (v "3cd4") (v "cd4")
        , ln (p "x4" "y2")
        , arc (v "y1") (v "y1") (v "cd2") (lit (-5400000))
        , arc (v "y1") (v "y1") (v "3cd4") (lit (-5400000))
        , ln (p "x4" "y4")
        , arc (v "y1") (v "y1") (lit 0) (v "cd4")
        ] ]
      (trBox "il" "il0" "ir" "ib"))

  , ("leftBracket", PresetDef [("adj", 8333)]
      [ g "maxAdj" "*/ 50000 h ss"
      , g "a"   "pin 0 adj maxAdj"
      , g "y1"  "*/ ss a 100000"
      , g "y2"  "+- b 0 y1"
      , g "dx1" "cos w 2700000"
      , g "dy1" "sin y1 2700000"
      , g "il"  "+- r 0 dx1"
      , g "it"  "+- y1 0 dy1"
      , g "ib"  "+- b dy1 y1"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "r" "b")
        , arc (v "w") (v "y1") (v "cd4") (v "cd4")
        , ln (p "l" "y1")
        , arc (v "w") (v "y1") (v "cd2") (v "cd4")
        , cl
        ]
      , pathNoFill
        [ mv (p "r" "b")
        , arc (v "w") (v "y1") (v "cd4") (v "cd4")
        , ln (p "l" "y1")
        , arc (v "w") (v "y1") (v "cd2") (v "cd4")
        ] ]
      (trBox "il" "it" "r" "ib"))

  , ("rightBracket", PresetDef [("adj", 8333)]
      [ g "maxAdj" "*/ 50000 h ss"
      , g "a"   "pin 0 adj maxAdj"
      , g "y1"  "*/ ss a 100000"
      , g "y2"  "+- b 0 y1"
      , g "dx1" "cos w 2700000"
      , g "dy1" "sin y1 2700000"
      , g "ir"  "+- l dx1 0"
      , g "it"  "+- y1 0 dy1"
      , g "ib"  "+- b dy1 y1"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "t")
        , arc (v "w") (v "y1") (v "3cd4") (v "cd4")
        , ln (p "r" "y2")
        , arc (v "w") (v "y1") (lit 0) (v "cd4")
        , cl
        ]
      , pathNoFill
        [ mv (p "l" "t")
        , arc (v "w") (v "y1") (v "3cd4") (v "cd4")
        , ln (p "r" "y2")
        , arc (v "w") (v "y1") (lit 0) (v "cd4")
        ] ]
      (trBox "l" "it" "ir" "ib"))

  , ("bracketPair", PresetDef [("adj", 16667)]
      [ g "a"  "pin 0 adj 50000"
      , g "d"  "*/ ss a 100000"
      , g "x2" "+- r 0 d"
      , g "y2" "+- b 0 d"
      , g "il" "*/ d 29289 100000"
      , g "ir" "+- r 0 il"
      , g "ib" "+- b 0 il"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "d")
        , arc (v "d") (v "d") (v "cd2") (v "cd4")
        , ln (p "x2" "t")
        , arc (v "d") (v "d") (v "3cd4") (v "cd4")
        , ln (p "r" "y2")
        , arc (v "d") (v "d") (lit 0) (v "cd4")
        , ln (p "d" "b")
        , arc (v "d") (v "d") (v "cd4") (v "cd4")
        , cl
        ]
      , pathNoFill
        [ mv (p "d" "b")
        , arc (v "d") (v "d") (v "cd4") (v "cd4")
        , ln (p "l" "d")
        , arc (v "d") (v "d") (v "cd2") (v "cd4")
        , mv (p "x2" "t")
        , arc (v "d") (v "d") (v "3cd4") (v "cd4")
        , ln (p "r" "y2")
        , arc (v "d") (v "d") (lit 0) (v "cd4")
        ] ]
      (trBox "il" "il" "ir" "ib"))

    -- =====================================================================
    -- Lines and connectors
    -- =====================================================================
  , ("line", PresetDef [] []
      [ pathNoFill [mv (p "l" "t"), ln (p "r" "b")] ]
      trFull)

  , ("lineInv", PresetDef [] []
      [ pathNoFill [mv (p "l" "b"), ln (p "r" "t")] ]
      trFull)

  , ("straightConnector1", PresetDef [] []
      [ pathNoFill [mv (p "l" "t"), ln (p "r" "b")] ]
      trFull)

  , ("bentConnector2", PresetDef [] []
      [ pathNoFill [mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b")] ]
      trFull)

  , ("bentConnector3", PresetDef [("adj1", 50000)]
      [ g "x1" "*/ w adj1 100000" ]
      [ pathNoFill [mv (p "l" "t"), ln (p "x1" "t"), ln (p "x1" "b"), ln (p "r" "b")] ]
      trFull)

  , ("bentConnector4", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "x1" "*/ w adj1 100000", g "y2" "*/ h adj2 100000" ]
      [ pathNoFill [mv (p "l" "t"), ln (p "x1" "t"), ln (p "x1" "y2"), ln (p "r" "y2"), ln (p "r" "b")] ]
      trFull)

  , ("bentConnector5", PresetDef [("adj1", 50000), ("adj2", 50000), ("adj3", 50000)]
      [ g "x1" "*/ w adj1 100000", g "y2" "*/ h adj2 100000", g "x3" "*/ w adj3 100000" ]
      [ pathNoFill
        [ mv (p "l" "t"), ln (p "x1" "t"), ln (p "x1" "y2")
        , ln (p "x3" "y2"), ln (p "x3" "b"), ln (p "r" "b") ] ]
      trFull)

  , ("curvedConnector2", PresetDef [] []
      [ pathNoFill [mv (p "l" "t"), cb (p "hc" "t") (p "r" "vc") (p "r" "b")] ]
      trFull)

  , ("curvedConnector3", PresetDef [("adj1", 50000)]
      [ g "x1" "*/ w adj1 100000"
      , g "x2" "+/ l x1 2"
      , g "x3" "+/ r x1 2"
      , g "y3" "*/ h 3 4"
      ]
      [ pathNoFill
        [ mv (p "l" "t")
        , cb (p "x2" "t") (p "x1" "hd4") (p "x1" "vc")
        , cb (p "x1" "y3") (p "x3" "b") (p "r" "b")
        ] ]
      trFull)

  , ("curvedConnector4", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "x1" "*/ w adj1 100000"
      , g "x2" "+/ l x1 2"
      , g "x3" "+/ r x1 2"
      , g "x4" "+/ x1 x3 2"
      , g "x5" "+/ x3 r 2"
      , g "y2" "*/ h adj2 100000"
      , g "y1" "+/ t y2 2"
      , g "y3" "+/ t y1 2"
      , g "y4" "+/ y1 y2 2"
      , g "y5" "+/ b y2 2"
      ]
      [ pathNoFill
        [ mv (p "l" "t")
        , cb (p "x2" "t") (p "x1" "y3") (p "x1" "y1")
        , cb (p "x1" "y4") (p "x4" "y2") (p "x3" "y2")
        , cb (p "x5" "y2") (p "r" "y5") (p "r" "b")
        ] ]
      trFull)

  , ("curvedConnector5", PresetDef [("adj1", 50000), ("adj2", 50000), ("adj3", 50000)]
      [ g "x1" "*/ w adj1 100000"
      , g "x2" "*/ w adj3 100000"
      , g "x3" "+/ x1 x2 2"
      , g "x4" "+/ l x1 2"
      , g "x5" "+/ x1 x3 2"
      , g "x6" "+/ x2 x3 2"
      , g "x7" "+/ x2 r 2"
      , g "y2" "*/ h adj2 100000"
      , g "y1" "+/ t y2 2"
      , g "y3" "+/ t y1 2"
      , g "y4" "+/ y1 y2 2"
      , g "y5" "+/ b y2 2"
      , g "y6" "+/ y5 y2 2"
      , g "y7" "+/ y5 b 2"
      ]
      [ pathNoFill
        [ mv (p "l" "t")
        , cb (p "x4" "t") (p "x1" "y3") (p "x1" "y1")
        , cb (p "x1" "y4") (p "x5" "y2") (p "x3" "y2")
        , cb (p "x6" "y2") (p "x2" "y6") (p "x2" "y5")
        , cb (p "x2" "y7") (p "x7" "b") (p "r" "b")
        ] ]
      trFull)

    -- =====================================================================
    -- 3D-like, circular, and decorative shapes
    -- =====================================================================
  , ("can", PresetDef [("adj", 25000)]
      [ g "maxAdj" "*/ 50000 h ss"
      , g "a"  "pin 0 adj maxAdj"
      , g "y1" "*/ ss a 200000"
      , g "y2" "+- b 0 y1"
      , g "y3" "*/ y1 2 1"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "y1")
        , arc (v "wd2") (v "y1") (v "cd2") (v "cd2")
        , ln (p "r" "y2")
        , arc (v "wd2") (v "y1") (lit 0) (v "cd2"), cl ]
      , pathNoStroke FmLightenLess
        [ mv (p "l" "y1")
        , arc (v "wd2") (v "y1") (v "cd2") (v "cd2")
        , arc (v "wd2") (v "y1") (lit 0) (v "cd2"), cl ]
      , pathNoFill
        [ mv (p "r" "y1")
        , arc (v "wd2") (v "y1") (lit 0) (v "cd2")
        , mv (p "l" "y1")
        , arc (v "wd2") (v "y1") (v "cd2") (v "cd2")
        , ln (p "r" "y2")
        , arc (v "wd2") (v "y1") (lit 0) (v "cd2"), cl ]
      ]
      (trBox "l" "y3" "r" "y2"))

  , ("cube", PresetDef [("adj", 25000)]
      [ g "a"  "pin 0 adj 100000"
      , g "d"  "*/ ss a 100000"
      , g "x1" "+- r 0 d"
      , g "y2" "+- b 0 d"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "d"), ln (p "x1" "d"), ln (p "x1" "b"), ln (p "l" "b"), cl ]
      , pathNoStroke FmDarkenLess
        [ mv (p "x1" "d"), ln (p "r" "t"), ln (p "r" "y2"), ln (p "x1" "b"), cl ]
      , pathNoStroke FmLightenLess
        [ mv (p "l" "d"), ln (p "d" "t"), ln (p "r" "t"), ln (p "x1" "d"), cl ]
      , pathNoFill
        [ mv (p "l" "d"), ln (p "d" "t"), ln (p "r" "t"), ln (p "r" "y2")
        , ln (p "x1" "b"), ln (p "l" "b"), cl
        , mv (p "l" "d"), ln (p "x1" "d"), ln (p "r" "t")
        , mv (p "x1" "d"), ln (p "x1" "b") ]
      ]
      (trBox "l" "d" "x1" "b"))

  , ("donut", PresetDef [("adj", 25000)]
      [ g "a"   "pin 0 adj 50000"
      , g "dr"  "*/ ss a 100000"
      , g "iwd20" "+- wd2 0 dr"
      , g "ihd20" "+- hd2 0 dr"
      , g "iwd2" "max 0 iwd20"
      , g "ihd2" "max 0 ihd20"
      , g "x1"  "+- hc 0 iwd2"
      , g "x2"  "+- hc iwd2 0"
      , g "idx" "cos wd2 2700000"
      , g "idy" "sin hd2 2700000"
      , g "il"  "+- hc 0 idx", g "ir" "+- hc idx 0"
      , g "it"  "+- vc 0 idy", g "ib" "+- vc idy 0"
      ]
      [ pathN
        [ mv (p "l" "vc")
        , arc (v "wd2") (v "hd2") (v "cd2") (v "cd4")
        , arc (v "wd2") (v "hd2") (v "3cd4") (v "cd4")
        , arc (v "wd2") (v "hd2") (lit 0) (v "cd4")
        , arc (v "wd2") (v "hd2") (v "cd4") (v "cd4"), cl
        -- Inner hole wound opposite (CCW) so NonZero fill punches hole!
        , mv (p "x1" "vc")
        , arc (v "iwd2") (v "ihd2") (v "cd2") (lit (-5400000))
        , arc (v "iwd2") (v "ihd2") (v "cd4") (lit (-5400000))
        , arc (v "iwd2") (v "ihd2") (lit 0) (lit (-5400000))
        , arc (v "iwd2") (v "ihd2") (v "3cd4") (lit (-5400000)), cl
        ] ]
      (trBox "il" "it" "ir" "ib"))

  , ("noSmoking", PresetDef [("adj", 18750)]
      [ g "a"    "pin 0 adj 50000"
      , g "dr"   "*/ ss a 100000"
      , g "rx0"  "+- wd2 0 dr", g "ry0" "+- hd2 0 dr"
      , g "rx"   "max 0 rx0",   g "ry"  "max 0 ry0"
      , g "ang"  "at2 w h"
      , g "cx1"  "cos ry ang",  g "cy1" "sin rx ang"
      , g "m1"   "mod cx1 cy1 0"
      , g "r1"   "*/ rx ry m1"
      , g "dr2"  "*/ dr 1 2"
      , g "dang" "at2 r1 dr2"
      , g "d2"   "*/ dang 2 1"
      , g "sw"   "+- -10800000 d2 0"
      , g "st1"  "+- ang 0 dang"
      , g "st2"  "+- st1 0 10800000"
      , g "cx2"  "cos ry st1",  g "cy2" "sin rx st1"
      , g "m2"   "mod cx2 cy2 0"
      , g "r2"   "*/ rx ry m2"
      , g "dx"   "cos r2 st1",  g "dy"  "sin r2 st1"
      , g "x1"   "+- hc dx 0",  g "y1"  "+- vc dy 0"
      , g "x2"   "+- hc 0 dx",  g "y2"  "+- vc 0 dy"
      , g "idx"  "cos wd2 2700000", g "idy" "sin hd2 2700000"
      , g "il"   "+- hc 0 idx", g "ir" "+- hc idx 0"
      , g "it"   "+- vc 0 idy", g "ib" "+- vc idy 0"
      ]
      [ pathN
        [ mv (p "l" "vc")
        , arc (v "wd2") (v "hd2") (v "cd2") (v "cd4")
        , arc (v "wd2") (v "hd2") (v "3cd4") (v "cd4")
        , arc (v "wd2") (v "hd2") (lit 0) (v "cd4")
        , arc (v "wd2") (v "hd2") (v "cd4") (v "cd4"), cl
        , mv (p "x1" "y1")
        , arc (v "rx") (v "ry") (v "st1") (v "sw"), cl
        , mv (p "x2" "y2")
        , arc (v "rx") (v "ry") (v "st2") (v "sw"), cl
        ] ]
      (trBox "il" "it" "ir" "ib"))

  , ("blockArc", PresetDef [("adj1", 10800000), ("adj2", 0), ("adj3", 25000)]
      [ g "stAng" "pin 0 adj1 21599999"
      , g "enAng" "pin 0 adj2 21599999"
      , g "sw0"   "+- enAng 0 stAng"
      , g "swPos" "+- sw0 21600000 0"
      , g "swAng" "?: sw0 sw0 swPos"
      , g "swNeg" "+- 0 0 swAng"
      , g "a3"    "pin 0 adj3 50000"
      , g "dr"    "*/ ss a3 100000"
      , g "iwd20" "+- wd2 0 dr"
      , g "ihd20" "+- hd2 0 dr"
      , g "iwd2"  "max 0 iwd20"
      , g "ihd2"  "max 0 ihd20"
      , g "wt1"   "sin wd2 stAng", g "ht1" "cos hd2 stAng"
      , g "dx1"   "cat2 wd2 ht1 wt1", g "dy1" "sat2 hd2 ht1 wt1"
      , g "x1"    "+- hc dx1 0", g "y1" "+- vc dy1 0"
      , g "wt2"   "sin iwd2 enAng", g "ht2" "cos ihd2 enAng"
      , g "dx2"   "cat2 iwd2 ht2 wt2", g "dy2" "sat2 ihd2 ht2 wt2"
      , g "x2"    "+- hc dx2 0", g "y2" "+- vc dy2 0"
      ]
      [ pathN
        [ mv (p "x1" "y1")
        , arc (v "wd2") (v "hd2") (v "stAng") (v "swAng")
        , ln (p "x2" "y2")
        , arc (v "iwd2") (v "ihd2") (v "enAng") (v "swNeg")
        , cl ] ]
      trFull)

  , ("arc", PresetDef [("adj1", 16200000), ("adj2", 0)]
      [ g "stAng" "pin 0 adj1 21599999"
      , g "enAng" "pin 0 adj2 21599999"
      , g "sw0"   "+- enAng 0 stAng"
      , g "swPos" "+- sw0 21600000 0"
      , g "swAng" "?: sw0 sw0 swPos"
      , g "wt1"   "sin wd2 stAng", g "ht1" "cos hd2 stAng"
      , g "dx1"   "cat2 wd2 ht1 wt1", g "dy1" "sat2 hd2 ht1 wt1"
      , g "x1"    "+- hc dx1 0", g "y1" "+- vc dy1 0"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "hc" "vc"), ln (p "x1" "y1")
        , arc (v "wd2") (v "hd2") (v "stAng") (v "swAng"), cl ]
      , pathNoFill
        [ mv (p "x1" "y1")
        , arc (v "wd2") (v "hd2") (v "stAng") (v "swAng") ]
      ]
      trFull)

  , ("chord", PresetDef [("adj1", 2700000), ("adj2", 16200000)]
      [ g "stAng" "pin 0 adj1 21599999"
      , g "enAng" "pin 0 adj2 21599999"
      , g "sw0"   "+- enAng 0 stAng"
      , g "swPos" "+- sw0 21600000 0"
      , g "swAng" "?: sw0 sw0 swPos"
      , g "wt1"   "sin wd2 stAng", g "ht1" "cos hd2 stAng"
      , g "dx1"   "cat2 wd2 ht1 wt1", g "dy1" "sat2 hd2 ht1 wt1"
      , g "x1"    "+- hc dx1 0", g "y1" "+- vc dy1 0"
      ]
      [ pathN
        [ mv (p "x1" "y1")
        , arc (v "wd2") (v "hd2") (v "stAng") (v "swAng")
        , cl ] ]
      trFull)

  , ("pie", PresetDef [("adj1", 0), ("adj2", 16200000)]
      [ g "stAng" "pin 0 adj1 21599999"
      , g "enAng" "pin 0 adj2 21599999"
      , g "sw0"   "+- enAng 0 stAng"
      , g "swPos" "+- sw0 21600000 0"
      , g "swAng" "?: sw0 sw0 swPos"
      , g "wt1"   "sin wd2 stAng", g "ht1" "cos hd2 stAng"
      , g "dx1"   "cat2 wd2 ht1 wt1", g "dy1" "sat2 hd2 ht1 wt1"
      , g "x1"    "+- hc dx1 0", g "y1" "+- vc dy1 0"
      ]
      [ pathN
        [ mv (p "hc" "vc"), ln (p "x1" "y1")
        , arc (v "wd2") (v "hd2") (v "stAng") (v "swAng")
        , cl ] ]
      trFull)

  , ("pieWedge", PresetDef []
      [ g "dx" "cos w 13500000"
      , g "dy" "sin h 13500000"
      , g "il" "+- r dx 0"
      , g "it" "+- b dy 0"
      ]
      [ pathN
        [ mv (p "l" "b")
        , arc (v "w") (v "h") (v "cd2") (v "cd4")
        , ln (p "r" "b")
        , cl ] ]
      (trBox "il" "it" "r" "b"))

  , ("frame", PresetDef [("adj1", 12500)]
      [ g "a"  "pin 0 adj1 50000"
      , g "d"  "*/ ss a 100000"
      , g "x2" "+- r 0 d"
      , g "y2" "+- b 0 d"
      ]
      [ pathN
        [ mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl
        -- Inner hole wound CCW
        , mv (p "d" "d"), ln (p "d" "y2"), ln (p "x2" "y2"), ln (p "x2" "d"), cl ] ]
      (trBox "d" "d" "x2" "y2"))

  , ("halfFrame", PresetDef [("adj1", 33333), ("adj2", 33333)]
      [ g "maxA2" "*/ 100000 w ss"
      , g "a2"    "pin 0 adj2 maxA2"
      , g "x1"    "*/ ss a2 100000"
      , g "dy1"   "*/ h x1 w"
      , g "y2"    "+- b 0 dy1"
      , g "maxA1" "*/ 100000 y2 ss"
      , g "a1"    "pin 0 adj1 maxA1"
      , g "y1"    "*/ ss a1 100000"
      , g "dx1"   "*/ w y1 h"
      , g "x2"    "+- r 0 dx1"
      ]
      [ pathN
        [ mv (p "l" "t"), ln (p "r" "t"), ln (p "x2" "y1")
        , ln (p "x1" "y1"), ln (p "x1" "y2"), ln (p "l" "b"), cl ] ]
      (trBox "l" "t" "x2" "y1"))

  , ("corner", PresetDef [("adj1", 50000), ("adj2", 50000)]
      [ g "maxA1" "*/ 100000 h ss", g "maxA2" "*/ 100000 w ss"
      , g "a1" "pin 0 adj1 maxA1", g "a2" "pin 0 adj2 maxA2"
      , g "y1" "*/ ss a1 100000", g "x1" "*/ ss a2 100000"
      , g "y2" "+- b 0 y1" ]
      [ pathN [mv (p "l" "t"), ln (p "x1" "t"), ln (p "x1" "y2"), ln (p "r" "y2"), ln (p "r" "b"), ln (p "l" "b"), cl] ]
      (trBox "l" "y2" "r" "b"))

  , ("diagStripe", PresetDef [("adj", 50000)]
      [ g "a" "pin 0 adj 100000"
      , g "x1" "*/ w a 100000", g "y1" "*/ h a 100000" ]
      [ pathN [mv (p "l" "y1"), ln (p "x1" "t"), ln (p "r" "t"), ln (p "l" "b"), cl] ]
      trFull)

  , ("heart", PresetDef []
      [ g "dx1" "*/ w 49 48"
      , g "dx2" "*/ w 10 48"
      , g "x1"  "+- hc 0 dx1", g "x2" "+- hc 0 dx2"
      , g "x3"  "+- hc dx2 0", g "x4" "+- hc dx1 0"
      , g "yt"  "+- 0 0 hd3"
      , g "il"  "val wd6", g "ir" "*/ w 5 6", g "ib" "*/ h 2 3"
      ]
      [ pathN
        [ mv (p "hc" "hd4")
        , cb (p "x3" "yt")  (p "x4" "hd4") (p "hc" "b")
        , cb (p "x1" "hd4") (p "x2" "yt")  (p "hc" "hd4")
        , cl ] ]
      (trBox "il" "hd4" "ir" "ib"))

  , ("lightningBolt", PresetDef []
      [ g "il" "*/ w 8757 21600", g "ir" "*/ w 13917 21600"
      , g "it" "*/ h 7437 21600", g "ib" "*/ h 14277 21600" ]
      [ path21600
        [ mv (pl 8472 0),      ln (pl 12860 6080),  ln (pl 11050 6797)
        , ln (pl 16577 12007), ln (pl 14767 12877), ln (pl 21600 21600)
        , ln (pl 10012 14915), ln (pl 12222 13987), ln (pl 5022 9705)
        , ln (pl 7602 8382),   ln (pl 0 3890),      cl ] ]
      (trBox "il" "it" "ir" "ib"))

  , ("sun", PresetDef [("adj", 25000)]
      [ g "a"   "pin 12500 adj 46875"
      , g "r0"  "+- 50000 0 a"
      , g "g2"  "*/ r0 30274 32768"
      , g "g3"  "*/ r0 12540 32768"
      , g "g6"  "+- 50000 0 g2"
      , g "g7"  "+- 50000 0 g3"
      , g "g8"  "*/ r0 23170 32768"
      , g "g9"  "+- 50000 g8 0"
      , g "g10" "+- 50000 0 g8"
      , g "g11" "*/ g6 3 4"
      , g "g12" "*/ g7 3 4"
      , g "g13" "+- g11 3662 0"
      , g "g14" "+- g12 3662 0"
      , g "g15" "+- g12 12500 0"
      , g "g16" "+- 100000 0 g11"
      , g "g17" "+- 100000 0 g13"
      , g "g18" "+- 100000 0 g14"
      , g "g19" "+- 100000 0 g15"
      , g "xD2" "*/ w 18436 21600", g "yD1" "*/ h 3163 21600"
      , g "xD1" "*/ w 3163 21600",  g "yD2" "*/ h 18436 21600"
      , g "ir"  "*/ w g9 100000",   g "il"  "*/ w g10 100000"
      , g "x1"  "*/ w g11 100000",  g "x2"  "*/ w g13 100000"
      , g "x3"  "*/ w g14 100000",  g "x4"  "*/ w g15 100000"
      , g "x8"  "*/ w g16 100000",  g "x7"  "*/ w g17 100000"
      , g "x6"  "*/ w g18 100000",  g "x5"  "*/ w g19 100000"
      , g "cx0" "*/ w a 100000"
      , g "crx" "*/ w r0 100000",   g "cry" "*/ h r0 100000"
      , g "ib"  "*/ h g9 100000",   g "it"  "*/ h g10 100000"
      , g "y1"  "*/ h g11 100000",  g "y2"  "*/ h g13 100000"
      , g "y3"  "*/ h g14 100000",  g "y4"  "*/ h g15 100000"
      , g "y8"  "*/ h g16 100000",  g "y7"  "*/ h g17 100000"
      , g "y6"  "*/ h g18 100000",  g "y5"  "*/ h g19 100000"
      ]
      [ pathN
        [ mv (p "r" "vc"),   ln (p "x8" "y5"), ln (p "x8" "y4"), cl
        , mv (p "xD2" "yD1"),ln (p "x7" "y3"), ln (p "x6" "y2"), cl
        , mv (p "hc" "t"),   ln (p "x5" "y1"), ln (p "x4" "y1"), cl
        , mv (p "xD1" "yD1"),ln (p "x3" "y2"), ln (p "x2" "y3"), cl
        , mv (p "l" "vc"),   ln (p "x1" "y4"), ln (p "x1" "y5"), cl
        , mv (p "xD1" "yD2"),ln (p "x2" "y6"), ln (p "x3" "y7"), cl
        , mv (p "hc" "b"),   ln (p "x4" "y8"), ln (p "x5" "y8"), cl
        , mv (p "xD2" "yD2"),ln (p "x6" "y7"), ln (p "x7" "y6"), cl
        , mv (p "cx0" "vc")
        , arc (v "crx") (v "cry") (v "cd2") (lit 21600000), cl
        ] ]
      (trBox "il" "it" "ir" "ib"))

  , ("moon", PresetDef [("adj", 50000)]
      [ g "a"    "pin 0 adj 87500"
      , g "g0"   "*/ ss a 100000"
      , g "x1"   "*/ g0 w ss"
      , g "g1"   "+- ss 0 g0"
      , g "g2"   "*/ g0 g0 g1"
      , g "g3"   "*/ ss ss g1"
      , g "g4"   "*/ g3 2 1"
      , g "g5"   "+- g4 0 g2"
      , g "g6"   "+- g5 0 g0"
      , g "x2"   "*/ g6 w ss"
      , g "g7"   "*/ g5 1 2"
      , g "g8"   "+- g7 0 g0"
      , g "ry"   "*/ g8 hd2 ss"
      , g "g9"   "+- x2 0 x1"
      , g "rx"   "*/ g9 1 2"
      , g "dx0"  "+- x1 rx w"
      , g "ndx"  "*/ dx0 -1 1"
      , g "nhd2" "*/ hd2 -1 1"
      , g "st"   "at2 ndx nhd2"
      , g "en0"  "at2 ndx hd2"
      , g "en"   "+- en0 0 21600000"
      , g "sw"   "+- en 0 st"
      , g "il0"  "*/ g0 9598 32768"
      , g "il"   "*/ il0 w ss"
      , g "q1"   "+- ss 0 il0"
      , g "q2"   "*/ ss ss 1", g "q3" "*/ q1 q1 1", g "q4" "+- q2 0 q3", g "q5" "sqrt q4"
      , g "idy"  "*/ q5 hd2 ss"
      , g "it"   "+- vc 0 idy", g "ib" "+- vc idy 0"
      ]
      [ pathN
        [ mv (p "r" "b")
        , arc (v "w") (v "hd2") (v "cd4") (v "cd2")
        , arc (v "rx") (v "ry") (v "st") (v "sw")
        , cl ] ]
      (trBox "il" "it" "x1" "ib"))

  , ("smileyFace", PresetDef [("adj", 4653)]
      [ g "a"   "pin -4653 adj 4653"
      , g "dy"  "*/ h a 100000"
      , g "ex1" "*/ w 30 100", g "ex2" "*/ w 60 100"
      , g "ey"  "*/ h 36 100"
      , g "erx" "*/ w 5 100",  g "ery" "*/ h 5 100"
      , g "mx1" "*/ w 28 100", g "mx2" "*/ w 72 100"
      , g "my10" "*/ h 68 100"
      , g "myC0" "*/ h 76 100"
      , g "my1" "+- my10 0 dy"
      , g "myC" "+- myC0 dy 0"
      , g "idx" "cos wd2 2700000", g "idy" "sin hd2 2700000"
      , g "il"  "+- hc 0 idx", g "ir" "+- hc idx 0"
      , g "it"  "+- vc 0 idy", g "ib" "+- vc idy 0"
      ]
      [ pathN
        [ mv (p "l" "vc")
        , arc (v "wd2") (v "hd2") (v "cd2") (v "cd4")
        , arc (v "wd2") (v "hd2") (v "3cd4") (v "cd4")
        , arc (v "wd2") (v "hd2") (lit 0) (v "cd4")
        , arc (v "wd2") (v "hd2") (v "cd4") (v "cd4"), cl ]
      , pathNoStroke FmDarken
        [ mv (p "ex1" "ey")
        , arc (v "erx") (v "ery") (v "cd2") (v "cd2")
        , arc (v "erx") (v "ery") (lit 0) (v "cd2"), cl
        , mv (p "ex2" "ey")
        , arc (v "erx") (v "ery") (v "cd2") (v "cd2")
        , arc (v "erx") (v "ery") (lit 0) (v "cd2"), cl ]
      , pathNoFill
        [ mv (p "mx1" "my1"), qd (p "hc" "myC") (p "mx2" "my1") ]
      ]
      (trBox "il" "it" "ir" "ib"))

  , ("foldedCorner", PresetDef [("adj", 16667)]
      [ g "a"  "pin 0 adj 50000"
      , g "d"  "*/ ss a 100000"
      , g "x1" "+- r 0 d"
      , g "y1" "+- b 0 d"
      , g "d5" "*/ d 1 5"
      , g "x2" "+- x1 d5 0"
      , g "y2" "+- y1 d5 0"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "y1"), ln (p "x1" "b"), ln (p "l" "b"), cl ]
      , pathNoStroke FmDarkenLess
        [ mv (p "x1" "b"), ln (p "x2" "y2"), ln (p "r" "y1"), cl ]
      , pathNoFill
        [ mv (p "x1" "b"), ln (p "x2" "y2"), ln (p "r" "y1")
        , ln (p "r" "t"), ln (p "l" "t"), ln (p "l" "b"), cl ]
      ]
      (trBox "l" "t" "r" "y1"))

  , ("bevel", PresetDef [("adj", 12500)]
      [ g "a"  "pin 0 adj 50000"
      , g "d"  "*/ ss a 100000"
      , g "x2" "+- r 0 d"
      , g "y2" "+- b 0 d"
      ]
      [ pathNoStroke FmNorm       [mv (p "d" "d"), ln (p "x2" "d"), ln (p "x2" "y2"), ln (p "d" "y2"), cl]
      , pathNoStroke FmLighten    [mv (p "l" "t"), ln (p "r" "t"), ln (p "x2" "d"), ln (p "d" "d"), cl]
      , pathNoStroke FmDarken     [mv (p "r" "t"), ln (p "r" "b"), ln (p "x2" "y2"), ln (p "x2" "d"), cl]
      , pathNoStroke FmDarkenLess [mv (p "r" "b"), ln (p "l" "b"), ln (p "d" "y2"), ln (p "x2" "y2"), cl]
      , pathNoStroke FmLightenLess[mv (p "l" "b"), ln (p "l" "t"), ln (p "d" "d"), ln (p "d" "y2"), cl]
      , pathNoFill
        [ mv (p "l" "t"), ln (p "r" "t"), ln (p "r" "b"), ln (p "l" "b"), cl
        , mv (p "d" "d"), ln (p "x2" "d"), ln (p "x2" "y2"), ln (p "d" "y2"), cl
        , mv (p "l" "t"), ln (p "d" "d"), mv (p "r" "t"), ln (p "x2" "d")
        , mv (p "r" "b"), ln (p "x2" "y2"), mv (p "l" "b"), ln (p "d" "y2") ]
      ]
      (trBox "d" "d" "x2" "y2"))

  , ("plaque", PresetDef [("adj", 16667)]
      [ g "a"  "pin 0 adj 50000"
      , g "d"  "*/ ss a 100000"
      , g "x2" "+- r 0 d"
      , g "y2" "+- b 0 d"
      , g "il" "*/ d 70711 100000"
      , g "ir" "+- r 0 il"
      , g "ib" "+- b 0 il"
      ]
      [ pathN
        [ mv (p "l" "d")
        , arc (v "d") (v "d") (v "cd4") (lit (-5400000))
        , ln (p "x2" "t")
        , arc (v "d") (v "d") (v "cd2") (lit (-5400000))
        , ln (p "r" "y2")
        , arc (v "d") (v "d") (v "3cd4") (lit (-5400000))
        , ln (p "d" "b")
        , arc (v "d") (v "d") (lit 0) (lit (-5400000)), cl ] ]
      (trBox "il" "il" "ir" "ib"))

  , ("cloud", PresetDef []
      [ g "il" "*/ w 2977 21600", g "it" "*/ h 3262 21600"
      , g "ir" "*/ w 17087 21600", g "ib" "*/ h 17337 21600" ]
      [ cloudOutline43200, cloudCreases43200 ]
      (trBox "il" "it" "ir" "ib"))

  , ("wave", PresetDef [("adj1", 12500), ("adj2", 0)]
      [ g "a1"  "pin 0 adj1 20000"
      , g "a2"  "pin -10000 adj2 10000"
      , g "y1"  "*/ h a1 100000"
      , g "dy"  "*/ y1 10 3"
      , g "yt1" "+- y1 0 dy"
      , g "yt2" "+- y1 dy 0"
      , g "y2"  "+- b 0 y1"
      , g "yb1" "+- y2 0 dy"
      , g "yb2" "+- y2 dy 0"
      , g "dx2" "*/ w a2 50000"
      , g "x12" "?: dx2 0 dx2"
      , g "xtL" "+- 0 0 x12"
      , g "x14" "?: dx2 dx2 0"
      , g "xtR" "+- r 0 x14"
      , g "dxw" "+/ x12 xtR 3"
      , g "xt1" "+- xtL dxw 0"
      , g "xt2" "+/ xt1 xtR 2"
      , g "xbL" "+- 0 x14 0"
      , g "xbR" "+- r x12 0"
      , g "xb1" "+- xbL dxw 0"
      , g "xb2" "+/ xb1 xbR 2"
      , g "il"  "max xtL xbL", g "ir" "min xtR xbR"
      , g "it"  "*/ h a1 50000", g "ib" "+- b 0 it"
      ]
      [ pathN
        [ mv (p "xtL" "y1")
        , cb (p "xt1" "yt1") (p "xt2" "yt2") (p "xtR" "y1")
        , ln (p "xbR" "y2")
        , cb (p "xb2" "yb2") (p "xb1" "yb1") (p "xbL" "y2")
        , cl ] ]
      (trBox "il" "it" "ir" "ib"))

  , ("doubleWave", PresetDef [("adj1", 6250), ("adj2", 0)]
      [ g "a1"  "pin 0 adj1 12500"
      , g "a2"  "pin -10000 adj2 10000"
      , g "y1"  "*/ h a1 100000"
      , g "dy"  "*/ y1 10 3"
      , g "yt1" "+- y1 0 dy"
      , g "yt2" "+- y1 dy 0"
      , g "y2"  "+- b 0 y1"
      , g "yb1" "+- y2 0 dy"
      , g "yb2" "+- y2 dy 0"
      , g "dx2" "*/ w a2 50000"
      , g "x12" "?: dx2 0 dx2"
      , g "xtL" "+- 0 0 x12"
      , g "x14" "?: dx2 dx2 0"
      , g "xtR" "+- r 0 x14"
      , g "dx6" "+/ x12 xtR 6"
      , g "dx3" "+/ x12 xtR 3"
      , g "xt1" "+- xtL dx6 0"
      , g "xt2" "+- xtL dx3 0"
      , g "xtM" "+/ xtL xtR 2"
      , g "xt3" "+- xtM dx6 0"
      , g "xt4" "+/ xt3 xtR 2"
      , g "xbL" "+- 0 x14 0"
      , g "xbR" "+- r x12 0"
      , g "xb1" "+- xbL dx6 0"
      , g "xb2" "+- xbL dx3 0"
      , g "xbM" "+/ xbL xbR 2"
      , g "xb3" "+- xbM dx6 0"
      , g "xb4" "+/ xb3 xbR 2"
      , g "il"  "max xtL xbL", g "ir" "min xtR xbR"
      , g "it"  "*/ h a1 50000", g "ib" "+- b 0 it"
      ]
      [ pathN
        [ mv (p "xtL" "y1")
        , cb (p "xt1" "yt1") (p "xt2" "yt2") (p "xtM" "y1")
        , cb (p "xt3" "yt1") (p "xt4" "yt2") (p "xtR" "y1")
        , ln (p "xbR" "y2")
        , cb (p "xb4" "yb2") (p "xb3" "yb1") (p "xbM" "y2")
        , cb (p "xb2" "yb2") (p "xb1" "yb1") (p "xbL" "y2")
        , cl ] ]
      (trBox "il" "it" "ir" "ib"))

  , ("teardrop", PresetDef [("adj", 100000)]
      [ g "a"   "pin 0 adj 200000"
      , g "sq2" "sqrt 2"
      , g "rw"  "*/ wd2 sq2 1", g "rh" "*/ hd2 sq2 1"
      , g "dw"  "*/ rw a 100000", g "dh" "*/ rh a 100000"
      , g "dx1" "cos dw 2700000", g "dy1" "sin dh 2700000"
      , g "x1"  "+- hc dx1 0", g "y1" "+- vc 0 dy1"
      , g "x2"  "+/ hc x1 2",  g "y2" "+/ vc y1 2"
      , g "idx" "cos wd2 2700000", g "idy" "sin hd2 2700000"
      , g "il"  "+- hc 0 idx", g "ir" "+- hc idx 0"
      , g "it"  "+- vc 0 idy", g "ib" "+- vc idy 0" ]
      [ pathN
        [ mv (p "l" "vc")
        , arc (v "wd2") (v "hd2") (v "cd2") (v "cd4")
        , qd (p "x2" "t") (p "x1" "y1")
        , qd (p "r" "y2") (p "r" "vc")
        , arc (v "wd2") (v "hd2") (lit 0) (v "cd4")
        , arc (v "wd2") (v "hd2") (v "cd4") (v "cd4"), cl ] ]
      (trBox "il" "it" "ir" "ib"))

  , ("mathPlus", PresetDef [("adj1", 23520)]
      [ g "a1" "pin 0 adj1 73490"
      , g "dx" "*/ w 73490 200000"
      , g "dy" "*/ h 73490 200000"
      , g "d"  "*/ ss a1 200000"
      , g "xl" "+- hc 0 dx", g "xr" "+- hc dx 0"
      , g "x1" "+- hc 0 d",  g "x2" "+- hc d 0"
      , g "yt" "+- vc 0 dy", g "yb" "+- vc dy 0"
      , g "y1" "+- vc 0 d",  g "y2" "+- vc d 0"
      ]
      [ pathN
        [ mv (p "xl" "y1"), ln (p "x1" "y1"), ln (p "x1" "yt"), ln (p "x2" "yt")
        , ln (p "x2" "y1"), ln (p "xr" "y1"), ln (p "xr" "y2"), ln (p "x2" "y2")
        , ln (p "x2" "yb"), ln (p "x1" "yb"), ln (p "x1" "y2"), ln (p "xl" "y2"), cl ] ]
      (trBox "x1" "y1" "x2" "y2"))

  , ("mathMinus", PresetDef [("adj1", 23520)]
      [ g "a1" "pin 0 adj1 100000"
      , g "d"  "*/ h a1 200000"
      , g "dx" "*/ w 73490 200000"
      , g "y1" "+- vc 0 d",  g "y2" "+- vc d 0"
      , g "xl" "+- hc 0 dx", g "xr" "+- hc dx 0"
      ]
      [ pathN [mv (p "xl" "y1"), ln (p "xr" "y1"), ln (p "xr" "y2"), ln (p "xl" "y2"), cl] ]
      (trBox "xl" "y1" "xr" "y2"))

  , ("mathEqual", PresetDef [("adj1", 23520), ("adj2", 11760)]
      [ g "a1"    "pin 0 adj1 36745"
      , g "a12"   "*/ a1 2 1"
      , g "maxA2" "+- 100000 0 a12"
      , g "a2"    "pin 0 adj2 maxA2"
      , g "d"     "*/ h a1 100000"
      , g "g0"    "*/ h a2 200000"
      , g "dx"    "*/ w 73490 200000"
      , g "y2"    "+- vc 0 g0", g "y1" "+- y2 0 d"
      , g "y3"    "+- vc g0 0", g "y4" "+- y3 d 0"
      , g "xl"    "+- hc 0 dx", g "xr" "+- hc dx 0"
      ]
      [ pathN
        [ mv (p "xl" "y1"), ln (p "xr" "y1"), ln (p "xr" "y2"), ln (p "xl" "y2"), cl
        , mv (p "xl" "y3"), ln (p "xr" "y3"), ln (p "xr" "y4"), ln (p "xl" "y4"), cl ] ]
      (trBox "xl" "y1" "xr" "y4"))

  , ("ribbon", PresetDef [("adj1", 16667), ("adj2", 50000)]
      [ g "a1"  "pin 0 adj1 33333"
      , g "a2"  "pin 25000 adj2 75000"
      , g "x1"  "val wd8", g "x10" "+- r 0 wd8"
      , g "hw"  "*/ w a2 200000"
      , g "x2"  "+- hc 0 hw", g "x9" "+- hc hw 0"
      , g "x3"  "+- x2 wd32 0", g "x8" "+- x9 0 wd32"
      , g "x5"  "+- x2 wd8 0",  g "x6" "+- x9 0 wd8"
      , g "x4"  "+- x5 0 wd32", g "x7" "+- x6 wd32 0"
      , g "y1"  "*/ h a1 200000"
      , g "y2"  "*/ h a1 100000"
      , g "y3"  "+- b 0 y2"
      , g "ym"  "*/ y3 1 2"
      , g "ry"  "*/ h a1 400000"
      , g "y4"  "+- b 0 ry"
      , g "y5"  "+- y2 0 ry"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "t"), ln (p "x4" "t")
        , arc (v "wd32") (v "ry") (v "3cd4") (v "cd2")
        , ln (p "x3" "y1")
        , arc (v "wd32") (v "ry") (v "3cd4") (lit (-10800000))
        , ln (p "x8" "y2")
        , arc (v "wd32") (v "ry") (v "cd4") (lit (-10800000))
        , ln (p "x7" "y1")
        , arc (v "wd32") (v "ry") (v "cd4") (v "cd2")
        , ln (p "r" "t"), ln (p "x10" "ym"), ln (p "r" "y3")
        , ln (p "x9" "y3"), ln (p "x9" "y4")
        , arc (v "wd32") (v "ry") (lit 0) (v "cd4")
        , ln (p "x3" "b")
        , arc (v "wd32") (v "ry") (v "cd4") (v "cd4")
        , ln (p "x2" "y3"), ln (p "l" "y3"), ln (p "x1" "ym"), cl ]
      , pathNoStroke FmDarkenLess
        [ mv (p "x5" "ry")
        , arc (v "wd32") (v "ry") (lit 0) (v "cd4")
        , ln (p "x3" "y1")
        , arc (v "wd32") (v "ry") (v "3cd4") (lit (-10800000))
        , ln (p "x5" "y2"), cl
        , mv (p "x6" "ry")
        , arc (v "wd32") (v "ry") (v "cd2") (lit (-5400000))
        , ln (p "x8" "y1")
        , arc (v "wd32") (v "ry") (v "3cd4") (v "cd2")
        , ln (p "x6" "y2"), cl ]
      , pathNoFill
        [ mv (p "l" "t"), ln (p "x4" "t")
        , arc (v "wd32") (v "ry") (v "3cd4") (v "cd2")
        , ln (p "x3" "y1")
        , arc (v "wd32") (v "ry") (v "3cd4") (lit (-10800000))
        , ln (p "x8" "y2")
        , arc (v "wd32") (v "ry") (v "cd4") (lit (-10800000))
        , ln (p "x7" "y1")
        , arc (v "wd32") (v "ry") (v "cd4") (v "cd2")
        , ln (p "r" "t"), ln (p "x10" "ym"), ln (p "r" "y3")
        , ln (p "x9" "y3"), ln (p "x9" "y4")
        , arc (v "wd32") (v "ry") (lit 0) (v "cd4")
        , ln (p "x3" "b")
        , arc (v "wd32") (v "ry") (v "cd4") (v "cd4")
        , ln (p "x2" "y3"), ln (p "l" "y3"), ln (p "x1" "ym"), cl
        , mv (p "x5" "ry"), ln (p "x5" "y2")
        , mv (p "x6" "y2"), ln (p "x6" "ry")
        , mv (p "x2" "y3"), ln (p "x2" "y5")
        , mv (p "x9" "y5"), ln (p "x9" "y3") ]
      ]
      (trBox "x2" "y2" "x9" "b"))

  , ("ribbon2", PresetDef [("adj1", 16667), ("adj2", 50000)]
      [ g "a1"  "pin 0 adj1 33333"
      , g "a2"  "pin 25000 adj2 75000"
      , g "x1"  "val wd8", g "x10" "+- r 0 wd8"
      , g "hw"  "*/ w a2 200000"
      , g "x2"  "+- hc 0 hw", g "x9" "+- hc hw 0"
      , g "x3"  "+- x2 wd32 0", g "x8" "+- x9 0 wd32"
      , g "x5"  "+- x2 wd8 0",  g "x6" "+- x9 0 wd8"
      , g "x4"  "+- x5 0 wd32", g "x7" "+- x6 wd32 0"
      , g "q1"  "*/ h a1 200000"
      , g "y3"  "+- b 0 q1"
      , g "y1"  "*/ h a1 100000"
      , g "y2"  "+- b 0 y1"
      , g "ym"  "+/ y1 b 2"
      , g "ry"  "*/ h a1 400000"
      , g "y4"  "+- b 0 ry"
      , g "y5"  "+- y3 0 ry"
      ]
      [ pathNoStroke FmNorm
        [ mv (p "l" "b"), ln (p "x4" "b")
        , arc (v "wd32") (v "ry") (v "cd4") (lit (-10800000))
        , ln (p "x3" "y3")
        , arc (v "wd32") (v "ry") (v "cd4") (v "cd2")
        , ln (p "x8" "y2")
        , arc (v "wd32") (v "ry") (v "3cd4") (v "cd2")
        , ln (p "x7" "y3")
        , arc (v "wd32") (v "ry") (v "3cd4") (lit (-10800000))
        , ln (p "r" "b"), ln (p "x10" "ym"), ln (p "r" "y1")
        , ln (p "x9" "y1"), ln (p "x9" "ry")
        , arc (v "wd32") (v "ry") (lit 0) (lit (-5400000))
        , ln (p "x3" "t")
        , arc (v "wd32") (v "ry") (v "3cd4") (lit (-5400000))
        , ln (p "x2" "y1"), ln (p "l" "y1"), ln (p "x1" "ym"), cl ]
      , pathNoStroke FmDarkenLess
        [ mv (p "x5" "y4")
        , arc (v "wd32") (v "ry") (lit 0) (lit (-5400000))
        , ln (p "x3" "y3")
        , arc (v "wd32") (v "ry") (v "cd4") (v "cd2")
        , ln (p "x5" "y2"), cl
        , mv (p "x6" "y4")
        , arc (v "wd32") (v "ry") (v "cd2") (v "cd4")
        , ln (p "x8" "y3")
        , arc (v "wd32") (v "ry") (v "cd4") (lit (-10800000))
        , ln (p "x6" "y2"), cl ]
      , pathNoFill
        [ mv (p "l" "b"), ln (p "x1" "ym"), ln (p "l" "y1")
        , ln (p "x2" "y1"), ln (p "x2" "ry")
        , arc (v "wd32") (v "ry") (v "cd2") (v "cd4")
        , ln (p "x8" "t")
        , arc (v "wd32") (v "ry") (v "3cd4") (v "cd4")
        , ln (p "x9" "y1"), ln (p "r" "y1"), ln (p "x10" "ym"), ln (p "r" "b")
        , ln (p "x7" "b")
        , arc (v "wd32") (v "ry") (v "cd4") (v "cd2")
        , ln (p "x8" "y3")
        , arc (v "wd32") (v "ry") (v "cd4") (lit (-10800000))
        , ln (p "x3" "y2")
        , arc (v "wd32") (v "ry") (v "3cd4") (lit (-10800000))
        , ln (p "x4" "y3")
        , arc (v "wd32") (v "ry") (v "3cd4") (v "cd2"), cl
        , mv (p "x5" "y2"), ln (p "x5" "y4")
        , mv (p "x6" "y4"), ln (p "x6" "y2")
        , mv (p "x2" "y5"), ln (p "x2" "y1")
        , mv (p "x9" "y1"), ln (p "x9" "y5") ]
      ]
      (trBox "x2" "t" "x9" "y2"))
  ]

-- ECMA-376 cloud outer silhouette and interior crease arcs in 43200×43200 space.
cloudOutline43200 :: PresetPath
cloudOutline43200 = PresetPath 43200 43200 FmNorm True
  [ mv (pl 3900 14370)
  , arc (lit 6753) (lit 9190)  (lit (-11429249)) (lit 7426832)
  , arc (lit 5333) (lit 7267)  (lit (-8646143))  (lit 5396714)
  , arc (lit 4365) (lit 5945)  (lit (-8748475))  (lit 5983381)
  , arc (lit 4857) (lit 6595)  (lit (-7859164))  (lit 7034504)
  , arc (lit 5333) (lit 7273)  (lit (-4722533))  (lit 6541615)
  , arc (lit 6775) (lit 9220)  (lit (-2776035))  (lit 7816140)
  , arc (lit 5785) (lit 7867)  (lit 37501)       (lit 6842000)
  , arc (lit 6752) (lit 9215)  (lit 1347096)     (lit 6910353)
  , arc (lit 7720) (lit 10543) (lit 3974558)     (lit 4542661)
  , arc (lit 4360) (lit 5918)  (lit (-16496525)) (lit 8804134)
  , arc (lit 4345) (lit 5945)  (lit (-14809710)) (lit 9151131)
  , cl
  ]

cloudCreases43200 :: PresetPath
cloudCreases43200 = PresetPath 43200 43200 FmNone True
  [ mv (pl 4693 26177),  arc (lit 4345) (lit 5945) (lit 5204520)    (lit 1585770)
  , mv (pl 6928 34899),  arc (lit 4360) (lit 5918) (lit 4416628)    (lit 686848)
  , mv (pl 16478 39090), arc (lit 6752) (lit 9215) (lit 8257449)    (lit 844866)
  , mv (pl 28827 34751), arc (lit 6752) (lit 9215) (lit 387196)     (lit 959901)
  , mv (pl 34129 22954), arc (lit 5785) (lit 7867) (lit (-4217541)) (lit 4255042)
  , mv (pl 41798 15354), arc (lit 5333) (lit 7273) (lit 1819082)    (lit 1665090)
  , mv (pl 38324 5426),  arc (lit 4857) (lit 6595) (lit (-824660))  (lit 891534)
  , mv (pl 29078 3952),  arc (lit 4857) (lit 6595) (lit (-8950887)) (lit 1091722)
  , mv (pl 22141 4720),  arc (lit 4365) (lit 5945) (lit (-9809656)) (lit 1061181)
  , mv (pl 14000 5192),  arc (lit 6753) (lit 9190) (lit (-4002417)) (lit 739161)
  , mv (pl 4127 15789),  arc (lit 6753) (lit 9190) (lit 9459261)    (lit 711490)
  ]
