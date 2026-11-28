{-# LANGUAGE OverloadedStrings #-}
-- | Tests for Workstream F: OMML math parsing ("Cmedit.MathLayout.parseMath")
-- and TeX-style box layout ("Cmedit.MathLayout.layoutMath"), plan 0043 §3.1
-- Tier 2.5 and §9.1 item 5.
module DocxMathSpec (docxMathSpec) where

import Data.Char (chr, ord)
import Data.Maybe (fromMaybe, isJust, isNothing)
import qualified Data.Sequence as Seq
import qualified Data.Text as T

import Cmedit.DocModel
import Cmedit.DocObject
import Cmedit.Geom (Affine(..), Path, Pt(..), Rect(..), Seg(..), applyA, pathBounds, transformPath)
import Cmedit.MathLayout
import Cmedit.Scene (Cmd(..), Color(..), Glyph(..), Paint(..), black)
import Cmedit.TextShape (FaceKey(..), docFaceNeeds, hasNeed, needLatin, needMath)
import Cmedit.XmlNs (Element, Ns(..), child, childElems, childVal, children, elIs, ownAttr, parseTreeText, readHexColor)

docxMathSpec :: (String -> Bool -> IO ()) -> IO ()
docxMathSpec check = do
  parseConstructTests check
  fixtureRoundTripTests check
  boxMetricTests check
  boundsAndModelTests check

------------------------------------------------------------------------------
-- Helpers: XML parsing, probe TextKit, command inspection

ommlNs :: T.Text
ommlNs = "xmlns:m='http://schemas.openxmlformats.org/officeDocument/2006/math' "
      <> "xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'"

parseEl :: T.Text -> Element
parseEl xml = case parseTreeText xml of
  Just (el, _) -> el
  Nothing      -> error "DocxMathSpec: invalid test XML"

mathEl :: T.Text -> Element
mathEl inner = parseEl ("<m:oMath " <> ommlNs <> ">" <> inner <> "</m:oMath>")

mathParaEl :: T.Text -> Element
mathParaEl inner = parseEl ("<m:oMathPara " <> ommlNs <> ">" <> inner <> "</m:oMathPara>")

testEnv :: MathParseEnv
testEnv = MathParseEnv
  { meBase     = defaultRunProps { rpSizeHp = 24 } -- 12 pt
  , meMathFont = "Cambria Math"
  , meRunProps = mockRunProps
  }

-- | Minimal w:rPr resolver for tests: resolves w:rFonts, w:color, w:b, w:i.
mockRunProps :: RunProps -> Element -> RunProps
mockRunProps base wrPr =
  let col = case childVal NsW "color" wrPr >>= readHexColor of
              Just c  -> Just c
              Nothing -> rpColor base
      fonts = case child NsW "rFonts" wrPr of
                Nothing -> rpFonts base
                Just rf ->
                  let a = fromMaybe (rfAscii (rpFonts base)) (ownAttr "ascii" rf)
                  in RunFonts a a a a HintDefault
      b = isJust (child NsW "b" wrPr) || rpBold base
      i = isJust (child NsW "i" wrPr) || rpItalic base
  in base { rpFonts = fonts, rpColor = col, rpBold = b, rpItalic = i }

-- | Recording TextKit with deterministic, realistic glyph ink boxes and
-- exact glyph baseline placement encoded into 'CGlyphs' commands:
-- each drawn character emits a 'Glyph' with @Affine emPt 0 0 emPt x y@ and
-- outline key @ord c@, plus a 2-point baseline segment from @x@ to @x + w@.
probeKit :: TextKit
probeKit = TextKit
  { tkMeasure = \rp t ->
      let em = halfPtsT (max 2 (min 3276 (rpSizeHp rp)))
          w  = sum [ charAdv em c | c <- T.unpack t ]
      in TextExtent w ((em * 4) `div` 5) (em `div` 5)
  , tkDraw = \rp (Pt x0 y0) t ->
      let em = halfPtsT (max 2 (min 3276 (rpSizeHp rp)))
          emPt = twip64ToPt em
          col = fromMaybe black (rpColor rp)
          go _ [] = []
          go x (c : cs) =
            let wPt = twip64ToPt (charAdv em c)
                g = Glyph (Affine emPt 0 0 emPt x y0) (ord c)
                          [MoveTo (Pt 0 0), LineTo (Pt (wPt / max 0.01 emPt) 0)]
            in g : go (x + wPt) cs
      in if T.null t then [] else [CGlyphs (Affine 1 0 0 1 0 0) (PSolid col) (go x0 (T.unpack t))]
  , tkGlyphBox = \rp c ->
      let emPt = twip64ToPt (halfPtsT (max 2 (min 3276 (rpSizeHp rp))))
          wPt  = twip64ToPt (charAdv (halfPtsT (max 2 (min 3276 (rpSizeHp rp)))) c)
      in Just (probeGlyphRect emPt wPt c)
  }

charAdv :: Twip64 -> Char -> Twip64
charAdv em c
  | c == 'w' || c == 'm' || c == 'W' || c == 'M' = (em * 75) `div` 100
  | c == 'i' || c == 'l' || c == '1' || c == '\x1d456' = (em * 35) `div` 100
  | c == '∑' || c == '∫' || c == '∏' = (em * 72) `div` 100
  | otherwise = (em * 55) `div` 100

probeGlyphRect :: Double -> Double -> Char -> Rect
probeGlyphRect emPt wPt c
  | c == '\x2212' || c == '-' = Rect (0.08 * emPt) (-0.30 * emPt) (wPt - 0.08 * emPt) (-0.22 * emPt)
  | c == 'g' || c == 'p' || c == 'q' || c == 'y'
    || c == '\x1d454' || c == '\x1d45d' || c == '\x1d466' =
      Rect 0 (-0.45 * emPt) wPt (0.20 * emPt)
  | c == 'x' || c == 'a' || c == 'c' || c == 'e' || c == 'n'
    || c == '\x1d465' || c == '\x1d44e' || c == '\x1d450' || c == '\x1d452' || c == '\x1d45b' =
      Rect 0 (-0.45 * emPt) wPt 0
  | c == '∑' || c == '∫' || c == '∏' =
      Rect 0 (-0.75 * emPt) wPt (0.25 * emPt)
  | otherwise =
      Rect 0 (-0.70 * emPt) wPt 0

-- | A recorded glyph placement extracted from 'probeKit' commands.
data DrawnGlyph = DrawnGlyph
  { dgChar :: !Char
  , dgX    :: !Double
  , dgY    :: !Double   -- ^ Baseline y in object-local points.
  , dgSize :: !Double   -- ^ Font em size in points.
  , dgW    :: !Double   -- ^ Advance width in points.
  } deriving (Show)

extractGlyphs :: [Cmd] -> [DrawnGlyph]
extractGlyphs = concatMap go
  where
    go (CGlyphs _ _ gs) =
      [ DrawnGlyph (chr k) x y sz (twip64ToPt (charAdv (ptToTwip64 sz) (chr k)))
      | Glyph (Affine sz _ _ _ x y) k _ <- gs ]
    go (CTransform _ kids) = extractGlyphs kids
    go _ = []

-- | Extract bounding boxes of all vector fill/stroke commands (excluding glyphs).
extractVectorBoxes :: [Cmd] -> [Rect]
extractVectorBoxes = concatMap go
  where
    go (CFill m _ _ p) = maybe [] (:[]) (pathBounds (transformPath m p))
    go (CStroke m _ _ p) = maybe [] (:[]) (pathBounds (transformPath m p))
    go (CTransform m kids) = map (transformR m) (extractVectorBoxes kids)
    go _ = []
    transformR m (Rect x0 y0 x1 y1) =
      let ps = map (applyA m) [Pt x0 y0, Pt x1 y0, Pt x0 y1, Pt x1 y1]
      in Rect (minimum [x | Pt x _ <- ps]) (minimum [y | Pt _ y <- ps])
              (maximum [x | Pt x _ <- ps]) (maximum [y | Pt _ y <- ps])

-- | Verify every floating-point number in every command is finite.
allCmdsFinite :: [Cmd] -> Bool
allCmdsFinite = all cmdOk
  where
    fin x = not (isNaN x || isInfinite x)
    affOk (Affine a b c d e f) = all fin [a, b, c, d, e, f]
    ptOk (Pt x y) = fin x && fin y
    segOk s = case s of
      MoveTo p        -> ptOk p
      LineTo p        -> ptOk p
      QuadTo p q      -> ptOk p && ptOk q
      CubicTo p q r   -> ptOk p && ptOk q && ptOk r
      ClosePath       -> True
    pathOk = all segOk
    cmdOk c = case c of
      CFill m _ _ p      -> affOk m && pathOk p
      CStroke m _ _ p    -> affOk m && pathOk p
      CGlyphs m _ gs     -> affOk m && all (\(Glyph gm _ p) -> affOk gm && pathOk p) gs
      CTransform m kids  -> affOk m && allCmdsFinite kids
      CClip _ kids       -> allCmdsFinite kids
      CGroup _ kids      -> allCmdsFinite kids
      _                  -> True

approx :: Double -> Double -> Double -> Bool
approx eps a b = abs (a - b) <= eps

withParsed :: Element -> (MathIR -> Bool) -> Bool
withParsed el f = case parseMath testEnv el of
  (Just ir, _) -> f ir
  (Nothing, _) -> False

mkIR :: Bool -> [MathNode] -> MathIR
mkIR disp body = MathIR disp MjCenter (defaultRunProps { rpSizeHp = 24 }) body

------------------------------------------------------------------------------
-- 1. Parsing tests (every OMML construct)

parseConstructTests :: (String -> Bool -> IO ()) -> IO ()
parseConstructTests check = do
  check "math-parse: non-math element returns Nothing with no notes"
    (let (r, ns) = parseMath testEnv (parseEl "<w:p xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'/>")
     in isNothing r && null ns)

  check "math-parse: oMath vs oMathPara and justification"
    (withParsed (mathEl "<m:r><m:t>x</m:t></m:r>") (\im ->
       withParsed (mathParaEl "<m:oMathParaPr><m:jc m:val='right'/></m:oMathParaPr><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>") (\dm ->
         withParsed (mathParaEl "<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>") (\dmDef ->
           not (maDisplay im) && maDisplay dm && maJc dm == MjRight && maJc dmDef == MjCenter
           && rfAscii (rpFonts (maProps im)) == "Cambria Math"))))

  check "math-parse: multi-oMath inside oMathPara becomes MEqArr"
    (withParsed (mathParaEl
           "<m:oMath><m:r><m:t>a&amp;=1</m:t></m:r></m:oMath><m:oMath><m:r><m:t>b&amp;=2</m:t></m:r></m:oMath>") $ \dm ->
     case maBody dm of
          [MEqArr [r1, r2]] -> MAlign `elem` r1 && MAlign `elem` r2
          _                 -> False)

  check "math-parse: m:rPr sty/scr/nor/lit and w:rPr resolver"
    (let el = mathEl $ T.concat
           [ "<m:r><m:rPr><m:sty m:val='b'/><m:scr m:val='double-struck'/></m:rPr><w:rPr><w:color w:val='FF0000'/></w:rPr><m:t>R</m:t></m:r>"
           , "<m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:rFonts w:ascii='Liberation Serif'/><w:b/></w:rPr><m:t>text</m:t></m:r>"
           , "<m:r><m:rPr><m:lit/></m:rPr><m:t>a+b</m:t></m:r>"
           , "<m:r><m:rPr><m:sty m:val='bi'/></m:rPr><m:t>v</m:t></m:r>"
           , "<m:r><m:rPr><m:sty m:val='p'/></m:rPr><m:t>d</m:t></m:r>" ]
     in withParsed el $ \ir -> case maBody ir of
          [ MRun s1 "R", MRun s2 "text", MRun s3 "a+b", MRun s4 "v", MRun s5 "d" ] ->
            msScript s1 == MsDoubleStruck && msBold s1 && not (msItalic s1) && msExplicit s1
              && msColor s1 == Just (Color 1 0 0 1) && isNothing (msProps s1)
            && msNormal s2 && isJust (msProps s2)
              && fmap (rfAscii . rpFonts) (msProps s2) == Just "Liberation Serif"
              && fmap rpBold (msProps s2) == Just True
            && msLit s3
            && msBold s4 && msItalic s4 && msExplicit s4
            && not (msBold s5) && not (msItalic s5) && msExplicit s5
          _ -> False)

  check "math-parse: fraction types bar, skw, lin, noBar"
    (let mkF t = "<m:f><m:fPr><m:type m:val='" <> t <> "'/></m:fPr><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f>"
     in withParsed (mathEl (T.concat [mkF "bar", mkF "skw", mkF "lin", mkF "noBar"])) $ \ir ->
          [ ft | MFrac ft _ _ <- maBody ir ] == [FracBar, FracSkewed, FracLinear, FracNoBar])

  check "math-parse: rad, sSup, sSub, sSubSup, sPre"
    (let el = mathEl $ T.concat
           [ "<m:rad><m:radPr><m:degHide m:val='1'/></m:radPr><m:deg/><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad>"
           , "<m:rad><m:deg><m:r><m:t>3</m:t></m:r></m:deg><m:e><m:r><m:t>y</m:t></m:r></m:e></m:rad>"
           , "<m:sSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>"
           , "<m:sSub><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sub><m:r><m:t>k</m:t></m:r></m:sub></m:sSub>"
           , "<m:sSubSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup><m:r><m:t>j</m:t></m:r></m:sup></m:sSubSup>"
           , "<m:sPre><m:sub><m:r><m:t>n</m:t></m:r></m:sub><m:sup><m:r><m:t>m</m:t></m:r></m:sup><m:e><m:r><m:t>C</m:t></m:r></m:e></m:sPre>" ]
     in withParsed el $ \ir -> case maBody ir of
          [MRad True [] [_], MRad False [_] [_], MSup [_] [_], MSub [_] [_], MSubSup [_] [_] [_], MPre [_] [_] [_]] -> True
          _ -> False)

  check "math-parse: nary defaults and properties"
    (let el = mathEl $ T.concat
           [ "<m:nary><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary>"
           , "<m:nary><m:naryPr><m:chr m:val='∑'/><m:limLoc m:val='undOvr'/><m:grow m:val='1'/><m:subHide m:val='1'/></m:naryPr><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:r><m:t>k</m:t></m:r></m:e></m:nary>" ]
     in withParsed el $ \ir -> case maBody ir of
          [ MNary '\x222b' LimSubSup False False False [] [] [_]
            , MNary '\x2211' LimUndOvr True False True [] [_] [_] ] -> True
          _ -> False)

  check "math-parse: delimiters begChr/sepChr/endChr, empty val, grow, shp"
    (let el = mathEl $ T.concat
           [ "<m:d><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d>"
           , "<m:d><m:dPr><m:begChr m:val='{'/><m:endChr m:val=''/><m:sepChr m:val=','/><m:shp m:val='match'/></m:dPr><m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:d>" ]
     in withParsed el $ \ir -> case maBody ir of
          [ MDelim (Just '(') (Just '|') (Just ')') True [[_]]
            , MDelimShp (Just '{') (Just ',') Nothing True True [[_], [_]] ] -> True
          _ -> False)

  check "math-parse: matrix mcs/mcJc and row/col gaps"
    (let el = mathEl $ T.concat
           [ "<m:m><m:mPr>"
           , "<m:mcs><m:mc><m:mcPr><m:count m:val='1'/><m:mcJc m:val='left'/></m:mcPr></m:mc>"
           , "<m:mc><m:mcPr><m:count m:val='2'/><m:mcJc m:val='right'/></m:mcPr></m:mc></m:mcs>"
           , "<m:rSpRule m:val='3'/><m:rSp m:val='120'/>"
           , "<m:cGpRule m:val='3'/><m:cGp m:val='240'/>"
           , "</m:mPr><m:mr><m:e><m:r><m:t>1</m:t></m:r></m:e><m:e><m:r><m:t>2</m:t></m:r></m:e><m:e><m:r><m:t>3</m:t></m:r></m:e></m:mr></m:m>" ]
     in withParsed el $ \ir -> case maBody ir of
          [MMatrixSp [AlLeft, AlRight, AlRight] False rg cg [[[_], [_], [_]]]] ->
            rg == twipsT 120 && cg == twipsT 240
          _ -> False)

  check "math-parse: eqArr alignment via & and m:aln"
    (let el = mathEl $ T.concat
           [ "<m:eqArr>"
           , "<m:e><m:r><m:t>x&amp;=1</m:t></m:r></m:e>"
           , "<m:e><m:r><m:t>y</m:t></m:r><m:r><m:rPr><m:aln/></m:rPr><m:t>=2</m:t></m:r></m:e>"
           , "</m:eqArr>" ]
     in withParsed el $ \ir -> case maBody ir of
          [MEqArr [r1, r2]] -> MAlign `elem` r1 && MAlign `elem` r2
          _                 -> False)

  check "math-parse: acc, bar, borderBox, box, func, limLow, limUpp, groupChr, phant"
    (let el = mathEl $ T.concat
           [ "<m:acc><m:e><m:r><m:t>x</m:t></m:r></m:e></m:acc>"
           , "<m:bar><m:barPr><m:pos m:val='bot'/></m:barPr><m:e><m:r><m:t>y</m:t></m:r></m:e></m:bar>"
           , "<m:borderBox><m:borderBoxPr><m:hideTop m:val='1'/><m:strikeH m:val='1'/></m:borderBoxPr><m:e><m:r><m:t>z</m:t></m:r></m:e></m:borderBox>"
           , "<m:box><m:e><m:r><m:t>w</m:t></m:r></m:e></m:box>"
           , "<m:func><m:fName><m:r><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>x</m:t></m:r></m:e></m:func>"
           , "<m:limLow><m:e><m:r><m:t>lim</m:t></m:r></m:e><m:lim><m:r><m:t>n</m:t></m:r></m:lim></m:limLow>"
           , "<m:limUpp><m:e><m:r><m:t>A</m:t></m:r></m:e><m:lim><m:r><m:t>def</m:t></m:r></m:lim></m:limUpp>"
           , "<m:groupChr><m:groupChrPr><m:pos m:val='top'/><m:vertJc m:val='top'/></m:groupChrPr><m:e><m:r><m:t>a+b</m:t></m:r></m:e></m:groupChr>"
           , "<m:phant><m:phantPr><m:show m:val='0'/><m:zeroWid m:val='1'/><m:zeroAsc m:val='1'/></m:phantPr><m:e><m:r><m:t>p</m:t></m:r></m:e></m:phant>" ]
     in withParsed el $ \ir -> case maBody ir of
          [ MAcc '\x0302' [_]
            , MBar MvBottom [_]
            , MBorderBox bp [_]
            , MBox [_]
            , MFunc [_] [_]
            , MLimLow [_] [_]
            , MLimUpp [_] [_]
            , MGroupChrJc '\x23de' MvTop MvTop [_]
            , MPhantomEx False True True False [_] ] ->
            mbxHideTop bp && not (mbxHideBottom bp) && mbxStrikeH bp && not (mbxStrikeV bp)
          _ -> False)

  check "math-parse: parseMathPr extracts mathFont and notes dispDef/brkBin"
    (let el = parseEl $ "<m:mathPr " <> ommlNs <> "><m:mathFont m:val='STIX Two Math'/><m:dispDef m:val='0'/><m:brkBin m:val='after'/></m:mathPr>"
         (mf, notes) = parseMathPr el
     in mf == Just "STIX Two Math" && length notes == 2)

  check "math-parse: mathAlphaChar handles Unicode BMP holes"
    (mathAlphaChar MsRoman False True 'h' == Just '\x210e'
     && mathAlphaChar MsDoubleStruck False False 'R' == Just '\x211d'
     && mathAlphaChar MsScript False False 'L' == Just '\x2112'
     && mathAlphaChar MsFraktur False False 'C' == Just '\x212d'
     && mathAlphaChar MsRoman False True '\x03c0' == Just '\x1d70b')

------------------------------------------------------------------------------
-- 2. Synthetic fixture t25_math_omml.docx round-trip

fixtureRoundTripTests :: (String -> Bool -> IO ()) -> IO ()
fixtureRoundTripTests check = do
  -- Exact XML from t25_math_omml.docx word/document.xml
  let docEl = parseEl fixtureMathDocXml
      bodyEl = fromMaybe docEl (child NsW "body" docEl)
      eqEls = [ c | p <- children NsW "p" bodyEl
                  , c <- childElems p
                  , elIs NsM "oMathPara" c || elIs NsM "oMath" c ]
      parsed = map (parseMath testEnv) eqEls
      irs = [ ir | (Just ir, _) <- parsed ]
      allOk = length eqEls == 4 && length irs == 4 && all (null . snd) parsed

  check "math-fixture: all 4 t25_math_omml equations parse cleanly without notes" allOk

  check "math-fixture: eq 1 quadratic formula has fraction, hidden-deg radical, and superscript"
    (case irs of
       (eq1 : _) ->
         maDisplay eq1
         && case maBody eq1 of
              [MRun _ "x=", MFrac FracBar [MRun _ "-b\x00b1", MRad True [] [MSup [MRun _ "b"] [MRun _ "2"], MRun _ "-4ac"]] [MRun _ "2a"]] -> True
              _ -> False
       _ -> False)

  check "math-fixture: eq 2 summation (undOvr), sSubSup, and integral (subSup)"
    (case drop 1 irs of
       (eq2 : _) ->
         maDisplay eq2
         && case maBody eq2 of
              [ MNary '\x2211' LimUndOvr False False False [MRun _ "k=1"] [MRun _ "n"] [MSubSup [MRun _ "a"] [MRun _ "k"] [MRun _ "2"]]
                , MRun _ " = "
                , MNary '\x222b' LimSubSup False False False [MRun _ "0"] [MRun _ "1"] [MRun _ "f(x)dx"] ] -> True
              _ -> False
       _ -> False)

  check "math-fixture: eq 3 bracketed 2x2 matrix and cube root"
    (case drop 2 irs of
       (eq3 : _) ->
         maDisplay eq3
         && case maBody eq3 of
              [ MRun _ "A = "
                , MDelim (Just '[') (Just '|') (Just ']') True [[MMatrix [] False [[[MRun _ "a"], [MRun _ "b"]], [[MRun _ "c"], [MRun _ "d"]]]]]
                , MRun _ " , "
                , MRad False [MRun _ "3"] [MRun _ "x+1"] ] -> True
              _ -> False
       _ -> False)

  check "math-fixture: eq 4 inline Euler identity e^(i*pi)+1=0"
    (case drop 3 irs of
       (eq4 : _) ->
         not (maDisplay eq4)
         && case maBody eq4 of
              [MSup [MRun _ "e"] [MRun _ "i\x03c0"], MRun _ "+1=0"] -> True
              _ -> False
       _ -> False)

  check "math-fixture: all 4 equations lay out with valid boxes and finite coordinates"
    (all (\ir ->
            let r = layoutMath probeKit ir (ptsT 468)
            in orW r > 0 && orH r > 0 && orBase r >= 0 && orBase r <= orH r
               && not (null (orCmds r)) && allCmdsFinite (orCmds r))
         irs)

fixtureMathDocXml :: T.Text
fixtureMathDocXml = T.concat
  [ "<w:document ", ommlNs, "><w:body>"
  , "<w:p><m:oMathPara><m:oMath>"
  , "<m:r><w:rPr><w:rFonts w:ascii='DejaVu Serif' w:hAnsi='DejaVu Serif'/></w:rPr><m:t>x=</m:t></m:r>"
  , "<m:f><m:num><m:r><w:rPr><w:rFonts w:ascii='DejaVu Serif'/></w:rPr><m:t>-b\x00b1</m:t></m:r>"
  , "<m:rad><m:radPr><m:degHide m:val='1'/></m:radPr><m:deg/><m:e>"
  , "<m:sSup><m:e><m:r><m:t>b</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup><m:r><m:t>-4ac</m:t></m:r>"
  , "</m:e></m:rad></m:num><m:den><m:r><m:t>2a</m:t></m:r></m:den></m:f>"
  , "</m:oMath></m:oMathPara></w:p>"
  , "<w:p><m:oMathPara><m:oMath>"
  , "<m:nary><m:naryPr><m:chr m:val='\x2211'/><m:limLoc m:val='undOvr'/></m:naryPr>"
  , "<m:sub><m:r><m:t>k=1</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup>"
  , "<m:e><m:sSubSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sub><m:r><m:t>k</m:t></m:r></m:sub><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSubSup></m:e></m:nary>"
  , "<m:r><m:t> = </m:t></m:r>"
  , "<m:nary><m:naryPr><m:chr m:val='\x222b'/><m:limLoc m:val='subSup'/></m:naryPr>"
  , "<m:sub><m:r><m:t>0</m:t></m:r></m:sub><m:sup><m:r><m:t>1</m:t></m:r></m:sup>"
  , "<m:e><m:r><m:t>f(x)dx</m:t></m:r></m:e></m:nary>"
  , "</m:oMath></m:oMathPara></w:p>"
  , "<w:p><m:oMathPara><m:oMath>"
  , "<m:r><m:t>A = </m:t></m:r>"
  , "<m:d><m:dPr><m:begChr m:val='['/><m:endChr m:val=']'/></m:dPr><m:e><m:m>"
  , "<m:mr><m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:mr>"
  , "<m:mr><m:e><m:r><m:t>c</m:t></m:r></m:e><m:e><m:r><m:t>d</m:t></m:r></m:e></m:mr>"
  , "</m:m></m:e></m:d>"
  , "<m:r><m:t> , </m:t></m:r>"
  , "<m:rad><m:deg><m:r><m:t>3</m:t></m:r></m:deg><m:e><m:r><m:t>x+1</m:t></m:r></m:e></m:rad>"
  , "</m:oMath></m:oMathPara></w:p>"
  , "<w:p><m:oMath><m:sSup><m:e><m:r><m:t>e</m:t></m:r></m:e><m:sup><m:r><m:t>i\x03c0</m:t></m:r></m:sup></m:sSup><m:r><m:t>+1=0</m:t></m:r></m:oMath></w:p>"
  , "</w:body></w:document>" ]

------------------------------------------------------------------------------
-- 3. Box-metric assertions (plan §9.1 item 5)

boxMetricTests :: (String -> Bool -> IO ()) -> IO ()
boxMetricTests check = do
  let baseRp = defaultRunProps { rpSizeHp = 24 } -- 12 pt
      mmD = mathMetrics probeKit baseRp StDisplay
      mmT = mathMetrics probeKit baseRp StText
      mmNull = mathMetrics nullTextKit baseRp StDisplay

  -- Axis height from minus sign glyph box
  check "math-metrics: axis height derived from minus glyph box (0.26 em) with 0.25 em fallback"
    (approx 0.01 (twip64ToPt (mmAxis mmD)) (0.26 * 12)
     && approx 0.01 (twip64ToPt (mmAxis mmNull)) (0.25 * 12))

  -- Baseline alignment across a row
  check "math-layout: baseline alignment across a row with mixed constructs"
    (let ir = mkIR True
                [ MRun defaultMathStyle "a+b="
                , MFrac FracBar [MRun defaultMathStyle "1"] [MRun defaultMathStyle "2"]
                , MRun defaultMathStyle "+c" ]
         r = layoutMath probeKit ir (ptsT 400)
         baseY = twip64ToPt (orBase r)
         gs = extractGlyphs (orCmds r)
         -- Main-row glyphs are those not inside the fraction (i.e. not '1' or '2').
         mainGs = [ g | g <- gs, dgChar g /= '1' && dgChar g /= '2' ]
     in length mainGs >= 6 && all (\g -> approx 1e-4 baseY (dgY g)) mainGs)

  -- Fraction bar centering and minimum numerator/denominator gaps
  check "math-layout: fraction bar centred on axis; numerator above and denominator below with min gaps"
    (let ir = mkIR True [MFrac FracBar [MRun defaultMathStyle "g"] [MRun defaultMathStyle "b"]]
         r = layoutMath probeKit ir (ptsT 400)
         baseY = twip64ToPt (orBase r)
         axisPt = twip64ToPt (mmAxis mmD)
         numGapMinPt = twip64ToPt (mmNumGapMin mmD)
         denGapMinPt = twip64ToPt (mmDenGapMin mmD)
         vecs = extractVectorBoxes (orCmds r)
         gs = extractGlyphs (orCmds r)
     in case (vecs, gs) of
          ([Rect _ by0 _ by1], [gNum, gDen]) ->
            let barMid = (by0 + by1) / 2
                numBottom = dgY gNum + 0.20 * dgSize gNum  -- 'g' has 0.20 em descender
                denTop = dgY gDen - 0.70 * dgSize gDen     -- 'b' has 0.70 em ascender
            in approx 0.01 barMid (baseY - axisPt)
               && (by0 - numBottom) >= numGapMinPt - 0.02
               && (denTop - by1) >= denGapMinPt - 0.02
          _ -> False)

  check "math-layout: display fraction is taller than inline fraction"
    (let dFrac = layoutMath probeKit (mkIR True [MFrac FracBar [MRun defaultMathStyle "a"] [MRun defaultMathStyle "b"]]) (ptsT 400)
         tFrac = layoutMath probeKit (mkIR False [MFrac FracBar [MRun defaultMathStyle "a"] [MRun defaultMathStyle "b"]]) (ptsT 400)
     in orH dFrac > orH tFrac)

  -- Script clearance & script sizes (S ~70%, SS ~50%)
  check "math-layout: script clearance (sup bottom above x-height/4, sub top below 4*x-height/5, no overlap)"
    (let ir = mkIR True [MSubSup [MRun defaultMathStyle "a"] [MRun defaultMathStyle "b"] [MRun defaultMathStyle "g"]]
         r = layoutMath probeKit ir (ptsT 400)
         baseY = twip64ToPt (orBase r)
         xhPt = twip64ToPt (mmXHeight mmD)
         gs = extractGlyphs (orCmds r)
     in case gs of
          [_gBase, gSup, gSub] ->
            let supBotAboveBase = baseY - (dgY gSup + 0.20 * dgSize gSup) -- 'g' descender
                subTopAboveBase = baseY - (dgY gSub - 0.70 * dgSize gSub) -- 'b' ascender
                gapBetween = supBotAboveBase - subTopAboveBase
                minGapPt = twip64ToPt (mmRuleThick mmD * 4)
            in supBotAboveBase >= 0.25 * xhPt - 0.02
               && subTopAboveBase <= 0.80 * xhPt + 0.02
               && gapBetween >= minGapPt - 0.02
               && approx 0.6 (dgSize gSup) (12 * 0.7)
               && approx 0.6 (dgSize gSub) (12 * 0.7)
          _ -> False)

  check "math-layout: nested superscript shrinks to SS (~50%) and cramped sup shifts less"
    (let irNested = mkIR True [MSup [MRun defaultMathStyle "x"] [MSup [MRun defaultMathStyle "y"] [MRun defaultMathStyle "z"]]]
         gs = extractGlyphs (orCmds (layoutMath probeKit irNested (ptsT 400)))
         irUncramped = mkIR True [MSup [MRun defaultMathStyle "x"] [MRun defaultMathStyle "2"]]
         irCramped = mkIR True [MRad True [] [MSup [MRun defaultMathStyle "x"] [MRun defaultMathStyle "2"]]]
         rU = layoutMath probeKit irUncramped (ptsT 400)
         rC = layoutMath probeKit irCramped (ptsT 400)
         supRaise r = case extractGlyphs (orCmds r) of
                        [gB, gS] -> dgY gB - dgY gS
                        _        -> -1
     in length gs == 3 && approx 0.6 (dgSize (gs !! 2)) (12 * 0.5)
        && supRaise rU > supRaise rC && supRaise rC > 0)

  -- Matrix column alignment
  check "math-layout: matrix columns align left, center, and right"
    (let m = MMatrix [AlLeft, AlCenter, AlRight] False
               [ [[MRun defaultMathStyle "a"], [MRun defaultMathStyle "b"], [MRun defaultMathStyle "c"]]
               , [[MRun defaultMathStyle "www"], [MRun defaultMathStyle "mmm"], [MRun defaultMathStyle "www"]] ]
         r = layoutMath probeKit (mkIR True [m]) (ptsT 400)
         gs = extractGlyphs (orCmds r)
         -- Row 0: a, b, c (1 glyph each); Row 1: www (3), mmm (3), www (3)
         gA = gs !! 0; gB = gs !! 1; gC = gs !! 2
         r1c0Start = dgX (gs !! 3)
         r1c1Start = dgX (gs !! 6); r1c1End = dgX (gs !! 8) + dgW (gs !! 8)
         r1c2End   = dgX (gs !! 11) + dgW (gs !! 11)
     in length gs == 12
        -- Col 0 left aligned
        && approx 0.05 (dgX gA) r1c0Start
        -- Col 1 centered
        && approx 0.05 (dgX gB + dgW gB / 2) ((r1c1Start + r1c1End) / 2)
        -- Col 2 right aligned
        && approx 0.05 (dgX gC + dgW gC) r1c2End)

  -- Delimiters grow to cover content and stay symmetric about the math axis
  check "math-layout: stretchy delimiters grow to cover tall content and stay symmetric about axis"
    (let smallD = layoutMath probeKit (mkIR True [MDelim (Just '(') Nothing (Just ')') True [[MRun defaultMathStyle "x"]]]) (ptsT 400)
         tallFrac = MFrac FracBar [MRun defaultMathStyle "a"] [MFrac FracBar [MRun defaultMathStyle "b"] [MRun defaultMathStyle "c"]]
         tallD = layoutMath probeKit (mkIR True [MDelim (Just '(') Nothing (Just ')') True [[tallFrac]]]) (ptsT 400)
         baseY = twip64ToPt (orBase tallD)
         axisPt = twip64ToPt (mmAxis mmD)
         vecs = extractVectorBoxes (orCmds tallD)
         -- First and last vector boxes are the left and right crescents
         delBoxes = [ b | b@(Rect _ y0 _ y1) <- vecs, (y1 - y0) > 15 ]
         gs = extractGlyphs (orCmds tallD)
         contentTop = minimum [ dgY g - 0.45 * dgSize g | g <- gs ]
         contentBot = maximum [ dgY g | g <- gs ]
     in orH tallD > orH smallD
        && length delBoxes == 2
        && all (\(Rect _ y0 _ y1) ->
                  y0 <= contentTop && y1 >= contentBot
                  && approx 0.15 ((y0 + y1) / 2) (baseY - axisPt))
               delBoxes)

  check "math-layout: all 14 procedural delimiters and scaled-glyph fallback produce finite geometry"
    (let pairs = [ ('(', ')'), ('[', ']'), ('{', '}'), ('|', '|'), ('\x2016', '\x2016')
                 , ('\x2308', '\x2309'), ('\x230a', '\x230b'), ('\x27e8', '\x27e9'), ('/', '\\') ]
         tall = MFrac FracBar [MRun defaultMathStyle "a"] [MRun defaultMathStyle "b"]
         runPair (o, c) =
           let r = layoutMath probeKit (mkIR True [MDelim (Just o) (Just '|') (Just c) True [[tall], [tall]]]) (ptsT 400)
           in orW r > 0 && orH r > 0 && orBase r <= orH r && not (null (orCmds r)) && allCmdsFinite (orCmds r)
     in all runPair pairs)

  -- Radical covers its radicand and places its degree
  check "math-layout: radical covers radicand vertically and horizontally and places degree"
    (let ir = mkIR True [MRad False [MRun defaultMathStyle "3"] [MSup [MRun defaultMathStyle "x"] [MRun defaultMathStyle "2"]]]
         r = layoutMath probeKit ir (ptsT 400)
         vecs = extractVectorBoxes (orCmds r)
         gs = extractGlyphs (orCmds r)
     in case (vecs, gs) of
          ([Rect _sx0 sy0 sx1 sy1], [gDeg, gX, g2]) ->
            let radTop = min (dgY gX - 0.45 * dgSize gX) (dgY g2 - 0.70 * dgSize g2)
                radRight = dgX g2 + dgW g2
            in sy0 < radTop && sy1 >= dgY gX && sx1 > radRight
               && dgX gDeg < dgX gX && dgY gDeg < sy1
               && dgSize gDeg < dgSize gX
          _ -> False)

  -- N-ary limits placed per limLoc
  check "math-layout: n-ary limits placed under/over for LimUndOvr and right-side for LimSubSup"
    (let mkN loc = layoutMath probeKit (mkIR True
                     [MNary '\x2211' loc False False False [MRun defaultMathStyle "k"] [MRun defaultMathStyle "n"] [MRun defaultMathStyle "a"]]) (ptsT 400)
         rUO = mkN LimUndOvr
         rSS = mkN LimSubSup
         gsUO = extractGlyphs (orCmds rUO)
         gsSS = extractGlyphs (orCmds rSS)
     in case (gsUO, gsSS) of
          ([op1, sup1, sub1, _a1], [op2, sup2, sub2, _a2]) ->
            -- UndOvr: upper limit above op, lower limit below op, horizontally aligned with op center
            dgY sup1 < dgY op1 && dgY sub1 > dgY op1
            && approx 0.1 (dgX sup1 + dgW sup1 / 2) (dgX op1 + dgW op1 / 2)
            && approx 0.1 (dgX sub1 + dgW sub1 / 2) (dgX op1 + dgW op1 / 2)
            -- SubSup: both limits strictly to the right of op, sup above sub
            && dgX sup2 >= dgX op2 + dgW op2
            && dgX sub2 >= dgX op2 + dgW op2
            && dgY sup2 < dgY sub2
            -- UndOvr is taller than SubSup
            && orH rUO > orH rSS
          _ -> False)

  -- Equation array alignment at '&'
  check "math-layout: eqArr aligns '=' points across rows at identical x"
    (let ir = mkIR True
                [ MEqArr [ [MRun defaultMathStyle "x", MAlign, MRun defaultMathStyle "=1"]
                         , [MRun defaultMathStyle "www", MAlign, MRun defaultMathStyle "=2"] ] ]
         r = layoutMath probeKit ir (ptsT 400)
         eqXs = [ dgX g | g <- extractGlyphs (orCmds r), dgChar g == '=' ]
     in case eqXs of
          [x1, x2] -> approx 0.01 x1 x2
          _        -> False)

  -- Operator spacing: binary > none, relation > binary, unary minus has no binary gap, script collapses med/thick
  check "math-layout: TeX operator spacing table (rel > bin > ord, unary minus, script collapse)"
    (let wOf disp nodes = orW (layoutMath probeKit (mkIR disp nodes) (ptsT 400))
         wOrd  = wOf True [MRun defaultMathStyle "ab"]
         wBin  = wOf True [MRun defaultMathStyle "a+b"]
         wRel  = wOf True [MRun defaultMathStyle "a=b"]
         wPlus = wOf True [MRun defaultMathStyle "+"]
         wEq   = wOf True [MRun defaultMathStyle "="]
         -- Subtract operator widths to compare pure inter-atom spacing
         spBin = wBin - wOrd - wPlus
         spRel = wRel - wOrd - wEq
         -- Unary -b vs binary a-b
         wUnary = wOf True [MRun defaultMathStyle "-b"]
         wMinus = wOf True [MRun defaultMathStyle "-"]
         wB     = wOf True [MRun defaultMathStyle "b"]
         -- Script style collapses medium spacing
         rSup = layoutMath probeKit (mkIR True [MSup [MRun defaultMathStyle "x"] [MRun defaultMathStyle "a+b"]]) (ptsT 400)
         gsSup = extractGlyphs (orCmds rSup)
         supPlusGap = case gsSup of
                        [_x, ga, gp, _gb] -> dgX gp - (dgX ga + dgW ga)
                        _                 -> 999
     in spBin > 0 && spRel > spBin
        && wUnary == wMinus + wB
        && approx 0.01 supPlusGap 0
        && mmMedMu mmT > 0)

  -- Accents, bar, groupChr, borderBox, func, limLow/limUpp, pre-scripts, phantom
  check "math-layout: wide accents, over/underbar, over/underbrace, borderBox, func, lim, pre, phantom"
    (let rAcc  = layoutMath probeKit (mkIR True [MAcc '\x0302' [MRun defaultMathStyle "abc"], MAcc '\x0303' [MRun defaultMathStyle "xyz"], MAcc '\x20d7' [MRun defaultMathStyle "v"], MAcc '\x0308' [MRun defaultMathStyle "x"]]) (ptsT 400)
         rBar  = layoutMath probeKit (mkIR True [MBar MvTop [MRun defaultMathStyle "x"], MBar MvBottom [MRun defaultMathStyle "y"]]) (ptsT 400)
         rGrp  = layoutMath probeKit (mkIR True [MLimUpp [MGroupChr '\x23de' MvTop [MRun defaultMathStyle "a+b"]] [MRun defaultMathStyle "n"], MLimLow [MGroupChr '\x23df' MvBottom [MRun defaultMathStyle "c+d"]] [MRun defaultMathStyle "m"]]) (ptsT 400)
         rBox1 = layoutMath probeKit (mkIR True [MBorderBox plainBorderBox [MRun defaultMathStyle "x"]]) (ptsT 400)
         rBox2 = layoutMath probeKit (mkIR True [MBorderBox plainBorderBox { mbxHideTop = True, mbxHideBottom = True, mbxStrikeBLTR = True } [MRun defaultMathStyle "x"]]) (ptsT 400)
         rFunc = layoutMath probeKit (mkIR True [MFunc [MRun defaultMathStyle "sin"] [MRun defaultMathStyle "x"]]) (ptsT 400)
         rPre  = layoutMath probeKit (mkIR True [MPre [MRun defaultMathStyle "n"] [MRun defaultMathStyle "m"] [MRun defaultMathStyle "C"]]) (ptsT 400)
         rPhS  = layoutMath probeKit (mkIR True [MPhantom False False [MRun defaultMathStyle "xyz"]]) (ptsT 400)
         rPhZ  = layoutMath probeKit (mkIR True [MPhantom False True [MRun defaultMathStyle "xyz"]]) (ptsT 400)
         rRef  = layoutMath probeKit (mkIR True [MRun defaultMathStyle "xyz"]) (ptsT 400)
         -- Function name 'sin' is set upright ASCII 's','i','n' (not math-italic U+1D460)
         funcChars = map dgChar (extractGlyphs (orCmds rFunc))
         -- Pre-scripts lie strictly to the left of base 'C'
         preOk = case extractGlyphs (orCmds rPre) of
                   [gSup, gSub, gBase] -> dgX gSup < dgX gBase && dgX gSub < dgX gBase
                   _                   -> False
     in all (\r -> orW r > 0 && orH r > 0 && orBase r <= orH r && allCmdsFinite (orCmds r))
            [rAcc, rBar, rGrp, rBox1, rBox2, rFunc, rPre]
        && length (extractVectorBoxes (orCmds rBox1)) == 4
        && length (extractVectorBoxes (orCmds rBox2)) == 3
        && take 3 funcChars == "sin"
        && preOk
        && orW rPhS == orW rRef && null (orCmds rPhS)
        && orW rPhZ == 0 && null (orCmds rPhZ))

  -- Long display equation line breaking and overflow note
  check "math-layout: display equation breaks at top-level operators when wider than avail, or notes overflow"
    (let longBody = [MRun defaultMathStyle "a+b+c+d=e+f+g+h"]
         rWide = layoutMath probeKit (mkIR True longBody) (ptsT 500)
         rBrk  = layoutMath probeKit (mkIR True longBody) (orW rWide `div` 2)
         unbreakable = [MRun defaultMathStyle "abcdefghijklmnop"]
         rOv = layoutMath probeKit (mkIR True unbreakable) (ptsT 20)
     in orH rBrk > orH rWide && orW rBrk < orW rWide
        && not (null (orNotes rOv)) && orW rOv > ptsT 20)


  -- Additional construct coverage: FracSkewed/FracLinear/FracNoBar, MDelimShp match, MPhantomEx, w:del/w:ins
  check "math-layout: skewed, linear, and noBar fractions produce distinct valid geometry"
    (let rSkw = layoutMath probeKit (mkIR True [MFrac FracSkewed [MRun defaultMathStyle "a"] [MRun defaultMathStyle "b"]]) (ptsT 400)
         rLin = layoutMath probeKit (mkIR True [MFrac FracLinear [MRun defaultMathStyle "a"] [MRun defaultMathStyle "b"]]) (ptsT 400)
         rNoB = layoutMath probeKit (mkIR True [MFrac FracNoBar  [MRun defaultMathStyle "n"] [MRun defaultMathStyle "k"]]) (ptsT 400)
     in all (\r -> orW r > 0 && orH r > 0 && orBase r <= orH r && allCmdsFinite (orCmds r)) [rSkw, rLin, rNoB]
        && length (extractVectorBoxes (orCmds rSkw)) == 1
        && null (extractVectorBoxes (orCmds rNoB))
        && orH rNoB > orH rLin)

  check "math-layout: MDelimShp match follows asymmetric content bounds instead of forcing symmetry"
    (let asym = MSup [MRun defaultMathStyle "x"] [MSup [MRun defaultMathStyle "a"] [MRun defaultMathStyle "b"]]
         rCen = layoutMath probeKit (mkIR True [MDelim (Just '(') Nothing (Just ')') True [[asym]]]) (ptsT 400)
         rMat = layoutMath probeKit (mkIR True [MDelimShp (Just '(') Nothing (Just ')') True True [[asym]]]) (ptsT 400)
     in orH rMat < orH rCen && orH rMat > 0 && orBase rMat <= orH rMat && allCmdsFinite (orCmds rMat))

  check "math-layout: MPhantomEx zeroAsc and zeroDesc suppress vertical extent"
    (let rFull = layoutMath probeKit (mkIR True [MPhantomEx False False False False [MRun defaultMathStyle "g"]]) (ptsT 400)
         rZero = layoutMath probeKit (mkIR True [MPhantomEx False False True True [MRun defaultMathStyle "g"]]) (ptsT 400)
     in orW rZero == orW rFull && orH rZero == 0 && orBase rZero == 0 && null (orCmds rZero))

  check "math-parse: tracked deletion w:del is ignored and w:ins is unwrapped"
    (withParsed (mathEl "<w:del><m:r><m:t>old</m:t></m:r></w:del><w:ins><m:r><m:t>new</m:t></m:r></w:ins>") $ \ir ->
       case maBody ir of
         [MRun _ "new"] -> True
         _              -> False)

------------------------------------------------------------------------------
-- 4. Bounds, hostile inputs, docFaceNeeds, forceDocModel

boundsAndModelTests :: (String -> Bool -> IO ()) -> IO ()
boundsAndModelTests check = do
  -- 48-deep nesting in BOTH parseMath and layoutMath
  check "math-bounds: 48-deep nesting is capped in parseMath and layoutMath without throwing"
    (let openTags = T.replicate 48 "<m:box><m:e>"
         closeTags = T.replicate 48 "</m:e></m:box>"
         (mIr, pNotes) = parseMath testEnv (mathEl (openTags <> "<m:r><m:t>x</m:t></m:r>" <> closeTags))
         deepNode = iterate (\n -> MBox [n]) (MRun defaultMathStyle "x") !! 48
         rDeep = layoutMath probeKit (mkIR False [deepNode]) (ptsT 400)
     in isJust mIr && not (null pNotes)
        && orW rDeep == 0 && orH rDeep == 0 && orBase rDeep == 0)

  -- Exponential depth-32 binary tree bounded by node budget
  check "math-bounds: depth-32 binary tree is bounded by layout node budget"
    (let tree 0 = MRun defaultMathStyle "x"
         tree n = let sub = tree (n - 1) in MFrac FracBar [sub] [sub]
         r = layoutMath nullTextKit (mkIR True [tree 30]) (ptsT 400)
     in orW r >= 0 && orH r >= 0 && orBase r <= orH r && not (null (orNotes r)))

  -- Giant declared m:mc count is capped
  check "math-bounds: giant m:mc count is capped to maxMatrixCols"
    (let el = mathEl "<m:m><m:mPr><m:mcs><m:mc><m:mcPr><m:count m:val='1000000000'/><m:mcJc m:val='left'/></m:mcPr></m:mc></m:mcs></m:mPr><m:mr><m:e><m:r><m:t>1</m:t></m:r></m:e></m:mr></m:m>"
     in withParsed el $ \ir -> case maBody ir of
          [MMatrix aligns _ _] -> length aligns == 64
          _                    -> False)

  -- Empty equation
  check "math-bounds: empty equation gives 0x0 box with base 0"
    (let r = layoutMath probeKit (mkIR True []) (ptsT 400)
     in orW r == 0 && orH r == 0 && orBase r == 0 && null (orCmds r))

  -- SHOULD S3: single oversized m:t run is truncated at maxMathRunChars with a note
  check "math-bounds: single oversized m:t run is truncated at maxMathRunChars with note"
    (let big = T.replicate (2 * maxMathRunChars + 100) "x"
         (mIr, pNotes) = parseMath testEnv (mathEl ("<m:r><m:t>" <> big <> "</m:t></m:r>"))
         -- Also verify multiple m:t children inside one m:r obey maxMathRunChars
         multiChunk = T.concat (replicate (maxMathRunChars `div` 100 + 5) ("<m:t>" <> T.replicate 100 "y" <> "</m:t>"))
         (mIr2, pNotes2) = parseMath testEnv (mathEl ("<m:r>" <> multiChunk <> "</m:r>"))
     in case (mIr, mIr2) of
          (Just ir1, Just ir2) ->
            let r1 = layoutMath probeKit ir1 (ptsT 400)
            in countMathChars (maBody ir1) == maxMathRunChars
               && "math run text capped" `elem` pNotes
               && length (extractGlyphs (orCmds r1)) == maxMathRunChars
               && allCmdsFinite (orCmds r1)
               && countMathChars (maBody ir2) == maxMathRunChars
               && "math run text capped" `elem` pNotes2
          _ -> False)

  -- SHOULD S3: sum over many m:r runs in one equation is capped at maxMathChars
  check "math-bounds: many short m:r runs in one equation are capped at maxMathChars with note"
    (let -- 8-character runs, so the run count stays under maxMathNodes
         manyRuns = T.concat (replicate (maxMathChars `div` 8 + 100) "<m:r><m:t>abcdefgh</m:t></m:r>")
         (mIr, pNotes) = parseMath testEnv (mathEl manyRuns)
     in case mIr of
          Just ir ->
            let r = layoutMath probeKit ir (ptsT 400)
            in countMathChars (maBody ir) == maxMathChars
               && "equation text capped" `elem` pNotes
               && length (extractGlyphs (orCmds r)) <= maxMathGlyphs
               && allCmdsFinite (orCmds r)
          Nothing -> False)

  -- SHOULD S3: multi-oMath oMathPara shares the equation character cap across rows
  check "math-bounds: multi-oMath oMathPara shares equation text cap across rows"
    (let row = "<m:oMath><m:r><m:t>" <> T.replicate 500 "z" <> "</m:t></m:r></m:oMath>"
         (mIr, pNotes) = parseMath testEnv (mathParaEl (T.concat (replicate (maxMathChars `div` 500 + 2) row)))
     in case mIr of
          Just ir ->
            countMathChars (maBody ir) == maxMathChars
            && "equation text capped" `elem` pNotes
          Nothing -> False)

  -- SHOULD S3: plain w:r inside OMML obeys run and equation character caps
  check "math-bounds: plain w:r inside OMML obeys maxMathRunChars cap"
    (let (mIr, pNotes) = parseMath testEnv (mathEl ("<w:r><w:t>" <> T.replicate (maxMathRunChars + 500) "a" <> "</w:t></w:r>"))
     in case mIr of
          Just ir ->
            countMathChars (maBody ir) == maxMathRunChars
            && "math run text capped" `elem` pNotes
          Nothing -> False)

  -- SHOULD S3: exact boundary run at maxMathRunChars is not truncated and adds no cap note
  check "math-bounds: run of exactly maxMathRunChars is not truncated"
    (let exact = T.replicate maxMathRunChars "x"
         (mIr, pNotes) = parseMath testEnv (mathEl ("<m:r><m:t>" <> exact <> "</m:t></m:r>"))
     in case mIr of
          Just ir ->
            let r = layoutMath probeKit ir (ptsT 400)
            in countMathChars (maBody ir) == maxMathRunChars
               && null pNotes
               && length (extractGlyphs (orCmds r)) == maxMathRunChars
               && not ("math run text capped" `elem` orNotes r)
               && not ("equation glyph budget reached" `elem` orNotes r)
          Nothing -> False)

  -- SHOULD S3: layoutMath enforces maxMathRunChars directly on raw MathIR (math, m:nor, m:lit)
  check "math-bounds: layoutMath caps oversized direct-IR runs (math, normal, literal)"
    (let big = T.replicate (maxMathRunChars + 5000) "x"
         stNor = defaultMathStyle { msNormal = True }
         stLit = defaultMathStyle { msLit = True }
         rMath = layoutMath probeKit (mkIR False [MRun defaultMathStyle big]) (ptsT 400)
         rNor  = layoutMath probeKit (mkIR False [MRun stNor big]) (ptsT 400)
         rLit  = layoutMath probeKit (mkIR False [MRun stLit big]) (ptsT 400)
         ok r = length (extractGlyphs (orCmds r)) == maxMathRunChars
                && "math run text capped" `elem` orNotes r
                && orW r > 0 && orH r > 0 && orBase r <= orH r
                && allCmdsFinite (orCmds r)
     in ok rMath && ok rNor && ok rLit)

  -- SHOULD S3: layoutMath enforces per-equation glyph budget across many runs and operators
  check "math-bounds: layoutMath enforces maxMathGlyphs across many runs and n-ary operators"
    (let manyRuns = replicate (maxMathGlyphs `div` 8 + 100) (MRun defaultMathStyle "abcdefgh")
         rRuns = layoutMath probeKit (mkIR False manyRuns) (ptsT 400)
         r8 = MRun defaultMathStyle "abcdefgh"
         -- 9 glyphs each (operator plus an 8-character body; the hidden
         -- limits draw nothing), so the element count stays under maxMathNodes
         manyOps = replicate (maxMathGlyphs `div` 9 + 100) (MNary '\x2211' LimSubSup True True False [] [] [r8])
         rOps = layoutMath probeKit (mkIR False manyOps) (ptsT 400)
         manyDelims = [MDelim (Just '(') (Just ',') (Just ')') False (replicate 1000 [])]
         rDel = layoutMath probeKit (mkIR False manyDelims) (ptsT 400)
     in length (extractGlyphs (orCmds rRuns)) == maxMathGlyphs
        && "equation glyph budget reached" `elem` orNotes rRuns
        && allCmdsFinite (orCmds rRuns)
        && length (extractGlyphs (orCmds rOps)) == maxMathGlyphs
        && "equation glyph budget reached" `elem` orNotes rOps
        && allCmdsFinite (orCmds rOps)
        && "delimiter elements capped" `elem` orNotes rDel
        && allCmdsFinite (orCmds rDel))

  -- docFaceNeeds reports math runs AND m:nor runs' own faces
  check "math-model: docFaceNeeds reports math faces (upright/italic/bold) and m:nor faces"
    (let norRp = defaultRunProps { rpFonts = RunFonts "Liberation Serif" "Liberation Serif" "Liberation Serif" "Liberation Serif" HintDefault }
         mathRp = defaultRunProps { rpFonts = RunFonts "Cambria Math" "Cambria Math" "Cambria Math" "Cambria Math" HintDefault }
         eq = MathIR True MjCenter mathRp
                [ MRun defaultMathStyle "2x"
                , MRun (defaultMathStyle { msBold = True, msItalic = False, msExplicit = True }) "A"
                , MRun (defaultMathStyle { msNormal = True, msProps = Just norRp }) "where" ]
         p = Par defaultParProps 0 Nothing defaultRunProps
               (Seq.singleton (IObject (InlineObj defaultRunProps 0 0 (ObjMath eq)))) Seq.empty
         dm = emptyDocModel { dmBlocks = Seq.singleton (BPar p) }
         needs = docFaceNeeds dm
     in fmap (`hasNeed` (needMath <> needLatin)) (lookup (FaceKey "cambria math" False False) needs) == Just True
        && fmap (`hasNeed` (needMath <> needLatin)) (lookup (FaceKey "cambria math" False True) needs) == Just True
        && fmap (`hasNeed` (needMath <> needLatin)) (lookup (FaceKey "cambria math" True False) needs) == Just True
        && isJust (lookup (FaceKey "liberation serif" False False) needs))

  -- forceDocModel and mathArgs completeness on extended constructors
  check "math-model: forceDocModel and mathArgs cover all MathNode constructors"
    (let nodes =
           [ MDelimShp (Just '(') (Just '|') (Just ')') True True [[MRun defaultMathStyle "a"], [MRun defaultMathStyle "b"]]
           , MMatrixSp [AlLeft, AlRight] False (ptsT 4) (ptsT 8) [[[MRun defaultMathStyle "1"], [MRun defaultMathStyle "2"]]]
           , MGroupChrJc '\x23de' MvTop MvTop [MRun defaultMathStyle "x"]
           , MPhantomEx False True True True [MRun defaultMathStyle "p"] ]
         p = Par defaultParProps 0 Nothing defaultRunProps
               (Seq.singleton (IObject (InlineObj defaultRunProps 0 0 (ObjMath (mkIR True nodes))))) Seq.empty
         dm = emptyDocModel { dmBlocks = Seq.singleton (BPar p) }
     in map (length . mathArgs) nodes == [2, 2, 1, 1]
        && forceDocModel dm == ())

countMathChars :: [MathNode] -> Int
countMathChars = sum . map go
  where
    go (MRun _ t) = T.length t
    go node       = sum (map countMathChars (mathArgs node))
