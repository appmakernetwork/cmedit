{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Unit, real-font, and property tests for "Cmedit.TextShape" (plan 0043,
-- workstream B).
module TextShapeSpec (textShapeSpec) where

import Control.Exception (evaluate)
import Data.Bits (shiftR, xor)
import qualified Data.ByteString as BS
import Data.Char (chr, generalCategory, GeneralCategory(..), ord)
import Data.Int (Int64)
import qualified Data.IntMap.Strict as IM
import Data.List (foldl', nub)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust)
import qualified Data.Set as S
import Data.Text (Text)
import qualified Data.Text as T
import Data.Word (Word64)
import System.Directory (doesFileExist)

import Cmedit.DocModel
import Cmedit.Font (glyphAdvance, glyphForChar, glyphGposKerning, glyphKerning, parseFont)
import Cmedit.FontCore (Font(..), FontFormat(..), emptyFontWith)
import Cmedit.FontSys (SymbolFont(..), puaCandidates)
import Cmedit.Geom (Affine(..), scaleA)
import Cmedit.TextShape

textShapeSpec :: (String -> Bool -> IO ()) -> IO ()
textShapeSpec check = do
  charSlotTests check
  itemiseAndFallbackTests check
  symbolPuaTests check
  shapingAndMeasurementTests check
  faceMetricsTests check
  lineBreakTests check
  realFontTests check
  propertyTests check

------------------------------------------------------------------------------
-- Synthetic mock font & FaceTable helpers

-- | Build a synthetic TrueType 'Font' with unitsPerEm = 1000, explicit
-- char -> (gid, advanceInUnits) map, and optional legacy / GPOS kerning.
mkMockFont
  :: Text
  -> [(Char, (Int, Double))]
  -> ((Int, Int) -> Double)   -- ^ Legacy kern (glyph units)
  -> ((Int, Int) -> Double)   -- ^ GPOS kern (glyph units)
  -> Font
mkMockFont fam cmapList legKern gposKern =
  let cmap = M.fromList [ (c, g) | (c, (g, _)) <- cmapList ]
      advs = IM.fromList ((0, 500) : [ (g, a) | (_, (g, a)) <- cmapList ])
  in (emptyFontWith FmtTrueType)
       { fontFamily      = fam
       , fontUnitsPerEm  = 1000
       , fontMatrix      = scaleA 0.001 0.001
       , fontNumGlyphs   = 1 + maximum (0 : [ g | (_, (g, _)) <- cmapList ])
       , fontKerning     = \g1 g2 -> legKern (g1, g2)
       , fontGposKerning = \g1 g2 -> gposKern (g1, g2)
       , fnForChar       = (`M.lookup` cmap)
       , fnAdvance       = \g -> IM.findWithDefault 500 g advs
       }

mkDocFace :: Int -> Font -> DocFace
mkDocFace fid f = DocFace
  { dfId          = FaceId fid
  , dfFont        = f
  , dfProgram     = fid
  , dfSubstitute  = False
  , dfSynthBold   = False
  , dfSynthItalic = False
  , dfSymbols     = Nothing
  , dfBytes       = 1024
  }

mkFaceTable :: [DocFace] -> [(FaceKey, [FaceId])] -> [FaceId] -> FaceTable
mkFaceTable faces chains lastResort = FaceTable
  { ftFaces      = IM.fromList [ (i, df) | df <- faces, let FaceId i = dfId df ]
  , ftChains     = M.fromList chains
  , ftLastResort = lastResort
  , ftVersion    = 1
  , ftNotes      = []
  }

simpleFonts :: Text -> RunFonts
simpleFonts fam = RunFonts fam fam fam fam HintDefault

-- A standard mock Latin font covering printable ASCII + Latin-1 + combining acute.
latinMockFont :: Font
latinMockFont = mkMockFont "MockLatin" entries legKern gposKern
  where
    entries =
      [ (c, (ord c, widthOf c)) | c <- [' '..'~'] ]
      ++ [ ('\x00e9', (200, 444))   -- é
         , ('\x00df', (201, 500))   -- ß
         , ('\x0301', (202, 0))     -- combining acute
         , ('\x00ad', (203, 333))   -- SHY mapped to a visible glyph (must still shape as -1 / 0)
         ]
    widthOf 'i' = 278
    widthOf 'W' = 944
    widthOf 'A' = 722
    widthOf 'V' = 722
    widthOf 'T' = 611
    widthOf ' ' = 250
    widthOf _   = 500
    -- Both GPOS and legacy kern present on ('A','V'); only legacy on ('T','o'); only GPOS on ('V','A').
    gposKern (g1, g2)
      | g1 == ord 'A' && g2 == ord 'V' = -120
      | g1 == ord 'V' && g2 == ord 'A' = -100
      | otherwise                      = 0
    legKern (g1, g2)
      | g1 == ord 'A' && g2 == ord 'V' = -50
      | g1 == ord 'T' && g2 == ord 'o' = -80
      | otherwise                      = 0

------------------------------------------------------------------------------
-- 1. charSlot (ECMA-376 §17.3.2.26 / [MS-OI29500] §2.1.88)

charSlotTests :: (String -> Bool -> IO ()) -> IO ()
charSlotTests check = do
  -- Basic Latin (0x0000..0x007F) is unconditionally SlotAscii under every hint.
  check "textshape/charSlot: Basic Latin is SlotAscii under all hints"
    (all (\h -> all (\c -> charSlot h c == SlotAscii) ['\x0000', ' ', 'A', 'z', '0', '~', '\x007f'])
         [HintDefault, HintEastAsia, HintCs])

  -- Complex Script blocks (Hebrew, Arabic, Syriac, Thaana, Indic, Thai, Tibetan, Myanmar, Khmer, forms).
  let csChars = ['\x05d0', '\x0627', '\x0710', '\x0780', '\x0915', '\x0e01', '\x0f40', '\x1000', '\x1780', '\xfb1d', '\xfe8d']
  check "textshape/charSlot: CS scripts are SlotCs under all hints"
    (all (\h -> all (\c -> charSlot h c == SlotCs) csChars)
         [HintDefault, HintEastAsia, HintCs])

  -- East Asian blocks (Hangul Jamo, CJK symbols, Kana, CJK Unified, Hangul, Fullwidth, CJK Ext B).
  let eaChars = ['\x1100', '\x2e80', '\x3002', '\x3042', '\x30a2', '\x4e2d', '\xac00', '\xf900', '\xfe30', '\xff01', '\x20000']
  check "textshape/charSlot: East Asian blocks are SlotEastAsia under all hints"
    (all (\h -> all (\c -> charSlot h c == SlotEastAsia) eaChars)
         [HintDefault, HintEastAsia, HintCs])

  -- Non-ambiguous Latin-1 accented letters stay SlotHAnsi regardless of hint.
  let latin1Letters = ['\x00c0', '\x00df', '\x00e9', '\x00ff', '\x0100', '\x1f600']
  check "textshape/charSlot: non-ambiguous Latin-1/extended/emoji stay SlotHAnsi"
    (all (\h -> all (\c -> charSlot h c == SlotHAnsi) latin1Letters)
         [HintDefault, HintEastAsia, HintCs])

  -- Ambiguous ranges follow FontHint: selected Latin-1 symbols, Greek, Cyrillic, combining marks,
  -- General Punctuation through Dingbats, PUA (including Symbol/Wingdings F020-F0FF), Latin pres forms.
  let ambigChars = ['\x00a1', '\x00a7', '\x00ad', '\x00b0', '\x00d7', '\x00f7', '\x0301', '\x03b1', '\x0416', '\x2014', '\x2192', '\x2713', '\xf0b7', '\xf0fc', '\xfb01']
  check "textshape/charSlot: ambiguous ranges map to SlotHAnsi under HintDefault"
    (all (\c -> charSlot HintDefault c == SlotHAnsi) ambigChars)
  check "textshape/charSlot: ambiguous ranges map to SlotEastAsia under HintEastAsia"
    (all (\c -> charSlot HintEastAsia c == SlotEastAsia) ambigChars)
  check "textshape/charSlot: ambiguous ranges map to SlotCs under HintCs"
    (all (\c -> charSlot HintCs c == SlotCs) ambigChars)

  -- Lone surrogate code points never crash.
  check "textshape/charSlot: lone surrogates do not throw"
    (charSlot HintDefault (chr 0xd800) == SlotHAnsi
     && charSlot HintEastAsia (chr 0xdfff) == SlotHAnsi)

------------------------------------------------------------------------------
-- 2. Itemisation & fallback chains

itemiseAndFallbackTests :: (String -> Bool -> IO ()) -> IO ()
itemiseAndFallbackTests check = do
  let fAscii = mkDocFace 1 (mkMockFont "FAscii" [('a', (1, 500)), ('b', (2, 500)), ('\x0301', (3, 0))] (const 0) (const 0))
      fHAnsi = mkDocFace 2 (mkMockFont "FHAnsi" [('\x00e9', (1, 500)), ('\x0308', (2, 0))] (const 0) (const 0))
      fEA    = mkDocFace 3 (mkMockFont "FEA"    [('\x4e2d', (1, 1000))] (const 0) (const 0))
      fCs    = mkDocFace 4 (mkMockFont "FCs"    [('\x05d0', (1, 600))] (const 0) (const 0))
      fFb    = mkDocFace 5 (mkMockFont "FFb"    [('z', (9, 500)), ('\x0302', (10, 0)), ('\xfe0f', (11, 0))] (const 0) (const 0))
      ft = mkFaceTable
        [fAscii, fHAnsi, fEA, fCs, fFb]
        [ (mkFaceKey "FAscii" False False, [FaceId 1, FaceId 5])
        , (mkFaceKey "FHAnsi" False False, [FaceId 2, FaceId 5])
        , (mkFaceKey "FEA"    False False, [FaceId 3, FaceId 5])
        , (mkFaceKey "FCs"    False False, [FaceId 4, FaceId 5])
        ]
        []
      rp = defaultRunProps { rpFonts = RunFonts "FAscii" "FHAnsi" "FEA" "FCs" HintDefault }

  check "textshape/itemise: empty text produces []"
    (null (itemise ft rp ""))

  check "textshape/itemise: routes each of the 4 slots to its own face"
    (itemise ft rp "a\x00e9\x4e2d\x05d0" ==
      [ FaceItem (FaceId 1) 0 1
      , FaceItem (FaceId 2) 1 1
      , FaceItem (FaceId 3) 2 1
      , FaceItem (FaceId 4) 3 1 ])

  check "textshape/itemise: missing char in primary falls through to fallback face"
    (itemise ft rp "azb" ==
      [ FaceItem (FaceId 1) 0 1
      , FaceItem (FaceId 5) 1 1
      , FaceItem (FaceId 1) 2 1 ])

  check "textshape/itemise: char missing in all faces stays on primary head (draws .notdef)"
    (let its = itemise ft rp "aqb"
         runs = shapeRun ft rp "aqb"
     in its == [FaceItem (FaceId 1) 0 3]
        && length runs == 1
        && map sgGid (grGlyphs (head runs)) == [1, 0, 2])

  check "textshape/itemise: empty FaceTable yields noFace and half-em fallback advance"
    (let its = itemise emptyFaceTable rp "ab"
         runs = shapeRun emptyFaceTable rp "ab"
         em = emSize rp
     in its == [FaceItem noFace 0 2]
        && length runs == 1
        && grFace (head runs) == noFace
        && map sgAdv (grGlyphs (head runs)) == [quantEm 0.5 em, quantEm 0.5 em])

  -- Combining marks & variation selectors:
  -- U+0301 has SlotHAnsi under HintDefault, NOT SlotAscii, yet FAscii carries U+0301,
  -- so after 'a' (FAscii) it must stay attached to FAscii instead of jumping to FHAnsi!
  check "textshape/itemise: combining mark attaches to preceding base face when base carries it"
    (itemise ft rp "a\x0301" == [FaceItem (FaceId 1) 0 2])

  -- U+0303 is in NO face: stays attached to preceding base face (FAscii) rather than switching to FHAnsi.
  check "textshape/itemise: combining mark absent everywhere stays attached to preceding base face"
    (itemise ft rp "a\x0303" == [FaceItem (FaceId 1) 0 2])

  -- U+0302 is NOT in FAscii, IS in fallback FFb (which is in FHAnsi's chain): falls back to FFb.
  check "textshape/itemise: combining mark absent from base face falls back to face that has it"
    (itemise ft rp "a\x0302" == [FaceItem (FaceId 1) 0 1, FaceItem (FaceId 5) 1 1])

  -- Variation selector U+FE0F follows the same cluster-extend rule.
  check "textshape/itemise: variation selector attaches when base has it, falls back when not"
    (itemise ft rp "a\xfe0f" == [FaceItem (FaceId 1) 0 1, FaceItem (FaceId 5) 1 1]
     && itemise ft rp "z\xfe0f" == [FaceItem (FaceId 5) 0 2])

  -- Leading combining mark has no preceding base -> resolved by its own slot (SlotHAnsi -> FFb for U+0302).
  check "textshape/itemise: leading combining mark resolves normally via its slot"
    (itemise ft rp "\x0302" == [FaceItem (FaceId 5) 0 1])

------------------------------------------------------------------------------
-- 3. Symbol & Wingdings PUA handling

symbolPuaTests :: (String -> Bool -> IO ()) -> IO ()
symbolPuaTests check = do
  -- (a) Real Symbol font (dfSymbols = Nothing) that carries PUA U+F0B7 directly:
  -- must draw GID 77 directly without remapping to U+2022.
  let fRealSym = mkDocFace 10 (mkMockFont "Symbol" [('\xf0b7', (77, 460))] (const 0) (const 0))
      fFallback = mkDocFace 11 (mkMockFont "Fallback" [('\x2022', (88, 350))] (const 0) (const 0))
      ftReal = mkFaceTable [fRealSym, fFallback]
        [(mkFaceKey "Symbol" False False, [FaceId 10, FaceId 11])] []
      rpSym = defaultRunProps { rpFonts = simpleFonts "Symbol" }
      runsReal = shapeRun ftReal rpSym "\xf0b7"
  check "textshape/symbol: real Symbol font draws its own PUA glyph directly"
    (length runsReal == 1
     && grFace (head runsReal) == FaceId 10
     && map sgGid (grGlyphs (head runsReal)) == [77])

  -- (b) Substitute Symbol font (dfSymbols = Just SymSymbol) lacking PUA:
  -- maps U+F0B7 -> U+2022 (bullet) and U+F061 -> U+03B1 (Greek alpha), AND
  -- maps legacy ASCII 'a' (0x61) -> U+03B1 rather than Latin 'a'.
  let fSubSym = (mkDocFace 20 (mkMockFont "SubSym" [('a', (5, 500)), ('\x03b1', (61, 631)), ('\x2022', (88, 350))] (const 0) (const 0)))
        { dfSubstitute = True, dfSymbols = Just SymSymbol }
      ftSub = mkFaceTable [fSubSym]
        [(mkFaceKey "Symbol" False False, [FaceId 20])] []
      runsSubPua = shapeRun ftSub rpSym "\xf061\xf0b7"
      runsSubAsc = shapeRun ftSub rpSym "a"
  check "textshape/symbol: substitute Symbol maps PUA U+F061/U+F0B7 via puaCandidates"
    (length runsSubPua == 1
     && map sgGid (grGlyphs (head runsSubPua)) == [61, 88])
  check "textshape/symbol: substitute Symbol maps legacy 0x20..0xFF ('a' -> alpha)"
    (length runsSubAsc == 1
     && map sgGid (grGlyphs (head runsSubAsc)) == [61])

  -- (c) puaCandidates preference order across fallback chain:
  -- Wingdings U+F0FC has puaCandidates = ['\x2714', '\x2713'] (heavy check first, plain check second).
  -- Face 1 has ONLY '\x2713' (second candidate); Face 2 has '\x2714' (first candidate).
  -- Candidate-outer / chain-inner search must pick Face 2 with '\x2714'!
  let candsFC = puaCandidates SymWingdings '\xf0fc'
      fWd1 = (mkDocFace 30 (mkMockFont "WdSub1" [('\x2713', (13, 700))] (const 0) (const 0)))
        { dfSubstitute = True, dfSymbols = Just SymWingdings }
      fWd2 = mkDocFace 31 (mkMockFont "WdSub2" [('\x2714', (14, 750))] (const 0) (const 0))
      ftWd = mkFaceTable [fWd1, fWd2]
        [(mkFaceKey "Wingdings" False False, [FaceId 30, FaceId 31])] []
      rpWd = defaultRunProps { rpFonts = simpleFonts "Wingdings" }
      runsWd = shapeRun ftWd rpWd "\xf0fc"
  check "textshape/symbol: puaCandidates tried in preference order across fallback chain"
    (candsFC == ['\x2714', '\x2713']
     && length runsWd == 1
     && grFace (head runsWd) == FaceId 31
     && map sgGid (grGlyphs (head runsWd)) == [14])

  -- If Face 2 lacks '\x2714', falls back to second candidate '\x2713' in Face 1.
  let ftWd2 = mkFaceTable [fWd1]
        [(mkFaceKey "Wingdings" False False, [FaceId 30])] []
      runsWd2 = shapeRun ftWd2 rpWd "\xf0fc"
  check "textshape/symbol: falls back to second puaCandidate when first is absent everywhere"
    (length runsWd2 == 1
     && grFace (head runsWd2) == FaceId 30
     && map sgGid (grGlyphs (head runsWd2)) == [13])

------------------------------------------------------------------------------
-- 4. Shaping & measurement

shapingAndMeasurementTests :: (String -> Bool -> IO ()) -> IO ()
shapingAndMeasurementTests check = do
  let fPlain = mkDocFace 1 latinMockFont
      fSynth = (mkDocFace 2 latinMockFont) { dfSynthBold = True, dfSynthItalic = True }
      fHuge  = mkDocFace 3 (mkMockFont "Huge" [('X', (1, 5.0e8))] (const 0) (const 0))
      ft = mkFaceTable [fPlain, fSynth, fHuge]
        [ (mkFaceKey "MockLatin" False False, [FaceId 1])
        , (mkFaceKey "MockLatin" True  True,  [FaceId 2])
        , (mkFaceKey "Huge"      False False, [FaceId 3])
        ]
        []
      rp0 = defaultRunProps { rpFonts = simpleFonts "MockLatin", rpSizeHp = 22, rpKernHp = 0 }
      em  = emSize rp0 -- 11 pt = 14080 Twip64

  -- GID lookup and single quantEm per glyph (no kerning).
  let runsAV = shapeRun ft rp0 "AV"
      expectedA = quantEm 0.722 em
      expectedV = quantEm 0.722 em
  check "textshape/shape: GIDs and single quantEm advances with kerning off"
    (length runsAV == 1
     && map sgGid (grGlyphs (head runsAV)) == [ord 'A', ord 'V']
     && map sgAdv (grGlyphs (head runsAV)) == [expectedA, expectedV]
     && grWidth (head runsAV) == expectedA + expectedV
     && measureRun ft rp0 "AV" == expectedA + expectedV)

  -- Kerning threshold gating: rpKernHp == 0 (off), rpKernHp > rpSizeHp (off), rpKernHp <= rpSizeHp (on).
  let rpKernHigh = rp0 { rpKernHp = 24 } -- threshold 12pt > size 11pt -> off
      rpKernOn   = rp0 { rpKernHp = 22 } -- threshold 11pt <= size 11pt -> on
      runsHigh   = shapeRun ft rpKernHigh "AV"
      runsOn     = shapeRun ft rpKernOn "AV"
      gposAV     = quantEm (-0.120) em   -- GPOS (-120) preferred over legacy (-50)
  check "textshape/kern: rpKernHp > rpSizeHp keeps kerning off"
    (map sgAdv (grGlyphs (head runsHigh)) == [expectedA, expectedV])
  check "textshape/kern: GPOS preferred over legacy kern and attached to left glyph"
    (map sgAdv (grGlyphs (head runsOn)) == [expectedA + gposAV, expectedV])

  -- Legacy kern used when GPOS returns 0 ('T','o' has legacy -80, GPOS 0).
  let runsTo = shapeRun ft rpKernOn "To"
      expT = quantEm 0.611 em
      expO = quantEm 0.500 em
      legTo = quantEm (-0.080) em
  check "textshape/kern: falls back to legacy kern when GPOS returns 0"
    (map sgAdv (grGlyphs (head runsTo)) == [expT + legTo, expO])

  -- Letter spacing (positive, negative, clamped to maxRunSpacing, skipped on marks & zero-width).
  let sp = ptsT 2 -- +2 pt
      rpSp = rp0 { rpSpacing = sp }
      runsSp = shapeRun ft rpSp "a\x0301\&b"
      advA = quantEm 0.500 em
  check "textshape/spacing: positive rpSpacing added to bases, skipped on non-spacing combining marks"
    (map sgAdv (grGlyphs (head runsSp)) == [advA + sp, 0, advA + sp]
     && map sgChar (grGlyphs (head runsSp)) == [0, 0, 2]
     && map sgChars (grGlyphs (head runsSp)) == [2, 0, 1])

  let rpNegSp = rp0 { rpSpacing = negate (ptsT 50) }
  check "textshape/spacing: large negative spacing clamps sgAdv to 0 (non-negative)"
    (all ((== 0) . sgAdv) (concatMap grGlyphs (shapeRun ft rpNegSp "abc")))

  let rpHugeSp = rp0 { rpSpacing = maxRunSpacing * 10 }
      advHugeSp = map sgAdv (grGlyphs (head (shapeRun ft rpHugeSp "a")))
  check "textshape/spacing: rpSpacing is clamped to maxRunSpacing"
    (advHugeSp == [min maxAdvance (advA + maxRunSpacing)])

  -- Horizontal scaling (rpScale): scales (baseAdv + kernAdv) then adds spacing; clamped to 1..600.
  let rpScale150 = rpKernOn { rpScale = 150, rpSpacing = ptsT 1 }
      runsScale  = shapeRun ft rpScale150 "AV"
      expA150    = mulDivT (expectedA + gposAV) 150 100 + ptsT 1
      expV150    = mulDivT expectedV 150 100 + ptsT 1
  check "textshape/scale: rpScale scales (base + kern) before adding rpSpacing"
    (grHScale (head runsScale) == 150
     && map sgAdv (grGlyphs (head runsScale)) == [expA150, expV150])

  let runsScaleLo = shapeRun ft (rp0 { rpScale = 0 }) "a"
      runsScaleHi = shapeRun ft (rp0 { rpScale = 999 }) "a"
  check "textshape/scale: rpScale is clamped to 1..600"
    (grHScale (head runsScaleLo) == 1 && grHScale (head runsScaleHi) == 600)

  -- CapsAll (including 'ß' -> "SS" expansion staying in one cluster with sgChars = 1, 0).
  let runsCapsAll = shapeRun ft (rp0 { rpCaps = CapsAll }) "a\x00df\&b"
      gsCapsAll   = grGlyphs (head runsCapsAll)
  check "textshape/caps: CapsAll maps lowercase to uppercase and expands 'ß' -> \"SS\" as one cluster"
    (length runsCapsAll == 1
     && map sgGid gsCapsAll == [ord 'A', ord 'S', ord 'S', ord 'B']
     && map sgChar gsCapsAll == [0, 1, 1, 2]
     && map sgChars gsCapsAll == [1, 1, 0, 1])

  -- CapsSmall: uppercase at runEm, lowercase mapped to uppercase at 80% em, grMetrics stays at runEm.
  let runsSmall = shapeRun ft (rp0 { rpCaps = CapsSmall }) "Ab"
      smallEm   = max 1 (quantEm 0.8 em)
      runMetric = faceMetrics fPlain em
  check "textshape/caps: CapsSmall splits uppercase (runEm) and lowercase (80% em) with runEm grMetrics"
    (length runsSmall == 2
     && grEm (runsSmall !! 0) == em
     && grEm (runsSmall !! 1) == smallEm
     && map sgGid (grGlyphs (runsSmall !! 0)) == [ord 'A']
     && map sgGid (grGlyphs (runsSmall !! 1)) == [ord 'B']
     && grMetrics (runsSmall !! 0) == runMetric
     && grMetrics (runsSmall !! 1) == runMetric)

  -- VertSuper & VertSub + rpPosition.
  let rpSup = rp0 { rpVertAlign = VertSuper, rpPosition = ptsT 1 }
      rpSub = rp0 { rpVertAlign = VertSub,   rpPosition = negate (ptsT 1) }
      rSup  = head (shapeRun ft rpSup "2")
      rSub  = head (shapeRun ft rpSub "2")
      expSubEm = max 1 (quantEm 0.58 em)
  check "textshape/vertAlign: VertSuper/VertSub scale em to 58%, shift grRise, keep grMetrics at runEm"
    (grEm rSup == expSubEm && grEm rSub == expSubEm
     && grRise rSup == quantEm 0.35 em + ptsT 1
     && grRise rSub == negate (quantEm 0.14 em) - ptsT 1
     && grMetrics rSup == runMetric && grMetrics rSub == runMetric)

  -- Zero-width characters: sgGid = -1, sgAdv = 0 even with positive spacing and even when cmap has U+00AD.
  let zwText = "\x00ad\x200b\x200c\x200d\x2060\xfeff"
      gsZw   = concatMap grGlyphs (shapeRun ft (rp0 { rpSpacing = ptsT 5, rpScale = 200 }) zwText)
  check "textshape/zeroWidth: every zeroWidthChar gets sgGid = -1 and sgAdv = 0 regardless of cmap/spacing"
    (length gsZw == 6
     && all (\g -> sgGid g == -1 && sgAdv g == 0) gsZw)

  -- Kerning does not cross a zero-width char (e.g. A + SHY + V).
  let gsAZwV = concatMap grGlyphs (shapeRun ft rpKernOn "A\x00adV")
  check "textshape/zeroWidth: kerning does not cross a zeroWidthChar"
    (map sgAdv gsAZwV == [expectedA, 0, expectedV])

  -- Synthetic bold & italic do not widen advances.
  let rpSynth = rp0 { rpBold = True, rpItalic = True }
  check "textshape/synth: synthetic bold/italic do not widen advances"
    (measureRun ft rpSynth "AVATAR" == measureRun ft rp0 "AVATAR"
     && grFace (head (shapeRun ft rpSynth "A")) == FaceId 2)

  -- Clamping to maxAdvance on absurdly huge glyph advance.
  let rpHuge = defaultRunProps { rpFonts = simpleFonts "Huge", rpSizeHp = 22 }
  check "textshape/clamp: glyph advance is clamped to maxAdvance"
    (measureRun ft rpHuge "X" == maxAdvance)

------------------------------------------------------------------------------
-- 5. Vertical metrics (faceMetrics & runMetrics)

faceMetricsTests :: (String -> Bool -> IO ()) -> IO ()
faceMetricsTests check = do
  let em = halfPtsT 22 -- 11 pt = 14080 Twip64

  -- Case 1: USE_TYPO_METRICS set with valid sTypo* -> uses sTypo*.
  let fTypo = mkDocFace 1 $ (emptyFontWith FmtTrueType)
        { fontUseTypoMetrics = True
        , fontTypoAscent     = 0.85
        , fontTypoDescent    = -0.25
        , fontTypoLineGap    = 0.10
        , fontAscent         = 1.10
        , fontDescent        = -0.40
        , fontLineGap        = 0.20
        , fontWinAscent      = 1.20
        , fontWinDescent     = -0.45
        , fontUnderlinePos   = -0.12
        , fontUnderlineThick = 0.06
        , fontStrikePos      = 0.28
        , fontStrikeThick    = 0.05
        }
      mTypo = faceMetrics fTypo em
  check "textshape/metrics: USE_TYPO_METRICS uses sTypoAscender/Descender/LineGap"
    (lmAscent mTypo == quantEm 0.85 em
     && lmDescent mTypo == quantEm 0.25 em
     && lmLineGap mTypo == quantEm 0.10 em
     && lmUlPos mTypo == quantEm 0.12 em
     && lmUlThick mTypo == quantEm 0.06 em
     && lmStPos mTypo == quantEm 0.28 em
     && lmStThick mTypo == quantEm 0.05 em)

  -- Case 2: USE_TYPO_METRICS set, but sTypo* are degenerate (both 0) -> falls back to hhea/win.
  let fBadTypo = mkDocFace 2 $ (emptyFontWith FmtTrueType)
        { fontUseTypoMetrics = True
        , fontTypoAscent     = 0
        , fontTypoDescent    = 0
        , fontAscent         = 0.80
        , fontDescent        = -0.20
        , fontLineGap        = 0.05
        , fontWinAscent      = 0.80
        , fontWinDescent     = -0.20
        }
      mBadTypo = faceMetrics fBadTypo em
  check "textshape/metrics: degenerate sTypo* with USE_TYPO_METRICS falls back to hhea/win"
    (lmAscent mBadTypo == quantEm 0.80 em
     && lmDescent mBadTypo == quantEm 0.20 em
     && lmLineGap mBadTypo == quantEm 0.05 em)

  -- Case 3: USE_TYPO_METRICS False -> starts from hhea, expands to win, absorbs expansion out of hhea.LineGap.
  -- Example: hhea=(0.80, -0.20, gap=0.15), win=(0.88, -0.22): expansion = 0.08 + 0.02 = 0.10, remaining gap = 0.05.
  let fWin = mkDocFace 3 $ (emptyFontWith FmtTrueType)
        { fontUseTypoMetrics = False
        , fontAscent         = 0.80
        , fontDescent        = -0.20
        , fontLineGap        = 0.15
        , fontWinAscent      = 0.88
        , fontWinDescent     = -0.22
        }
      mWin = faceMetrics fWin em
  check "textshape/metrics: non-USE_TYPO_METRICS expands hhea to win and absorbs expansion from LineGap"
    (lmAscent mWin == quantEm 0.88 em
     && lmDescent mWin == quantEm 0.22 em
     && lmLineGap mWin == quantEm 0.05 em)

  -- Case 4: Malformed zero-height font falls back to 0.8 / 0.2 em.
  let fZero = mkDocFace 4 $ (emptyFontWith FmtTrueType)
        { fontAscent = 0, fontDescent = 0, fontLineGap = 0
        , fontWinAscent = 0, fontWinDescent = 0
        , fontTypoAscent = 0, fontTypoDescent = 0, fontTypoLineGap = 0
        , fontUnderlineThick = 0, fontStrikeThick = 0
        }
      mZero = faceMetrics fZero em
  check "textshape/metrics: malformed zero-height font falls back to 0.8/0.2 em and min thickness 1"
    (lmAscent mZero == quantEm 0.8 em
     && lmDescent mZero == quantEm 0.2 em
     && lmLineGap mZero == 0
     && lmUlThick mZero >= 1
     && lmStThick mZero >= 1)

  -- Case 5: em <= 0 returns safe non-negative metrics with thickness 1.
  let mNeg = faceMetrics fTypo (-100)
      mZ   = faceMetrics fTypo 0
  check "textshape/metrics: em <= 0 returns zero metrics with thickness 1"
    (mNeg == LineMetrics 0 0 0 0 1 0 1 && mZ == LineMetrics 0 0 0 0 1 0 1)

  -- Case 6: runMetrics uses SlotAscii head or fallbackMetrics when empty.
  let ft = mkFaceTable [fTypo] [(mkFaceKey "Typo" False False, [FaceId 1])] []
      rp = defaultRunProps { rpFonts = simpleFonts "Typo", rpSizeHp = 22 }
  check "textshape/metrics: runMetrics uses SlotAscii head and falls back when table empty"
    (runMetrics ft rp == mTypo
     && lmAscent (runMetrics emptyFaceTable rp) == quantEm 0.8 em
     && lmDescent (runMetrics emptyFaceTable rp) == quantEm 0.2 em)

------------------------------------------------------------------------------
-- 6. Line-break opportunities (UAX #14 subset + CJK + kinsoku + suffix)

lineBreakTests :: (String -> Bool -> IO ()) -> IO ()
lineBreakTests check = do
  let br = lineBreaks defaultBreakRules
      opps rules t = [ breakBefore (lineBreaks rules t) i | i <- [0 .. T.length t] ]
      allowedAt rules t = [ i | i <- [1 .. T.length t - 1], breakBefore (lineBreaks rules t) i == BreakAllowed ]
      mandAt rules t    = [ i | i <- [1 .. T.length t - 1], breakBefore (lineBreaks rules t) i == BreakMandatory ]

  -- Empty text & bounds.
  check "textshape/breaks: empty text has length 0, offset 0 BreakMandatory, out-of-bounds NoBreak"
    (let b = br ""
     in breaksLength b == 0
        && breakBefore b 0 == BreakMandatory
        && breakBefore b (-1) == NoBreak
        && breakBefore b 1 == NoBreak)

  -- Basic spaces (single, multiple, trailing).
  check "textshape/breaks: basic space breaks after space(s), never before space"
    (allowedAt defaultBreakRules "hello world" == [6]
     && allowedAt defaultBreakRules "a  b" == [3]
     && allowedAt defaultBreakRules "word " == []
     && breakBefore (br "word ") 5 == BreakMandatory)

  -- Hard breaks: LF, CR, CRLF, U+2028, U+2029, VT, FF, NEL.
  check "textshape/breaks: mandatory breaks after LF, CR, CRLF (not between CR and LF), U+2028, U+2029"
    (mandAt defaultBreakRules "a\nb" == [2]
     && mandAt defaultBreakRules "a\rb" == [2]
     && mandAt defaultBreakRules "a\r\nb" == [3]
     && breakBefore (br "a\r\nb") 2 == NoBreak
     && mandAt defaultBreakRules "a\x2028\&b\x2029\&c" == [2, 4]
     && mandAt defaultBreakRules "a\x000b\&b\x000c\&c\x0085\&d" == [2, 4, 6])

  -- Hyphens & soft hyphens.
  check "textshape/breaks: hyphen breaks words (foo-bar), not numbers (-5, 1-2) or double hyphens (a--b)"
    (allowedAt defaultBreakRules "foo-bar" == [4]
     && allowedAt defaultBreakRules "-5" == []
     && allowedAt defaultBreakRules "1-2" == []
     && allowedAt defaultBreakRules "a--b" == [3])

  check "textshape/breaks: soft hyphen U+00AD allows break after (even before digit), never before"
    (allowedAt defaultBreakRules "co\x00adop" == [3]
     && allowedAt defaultBreakRules "a\x00ad\&5" == [2])

  -- Slashes: words break after '/', fractions/dates do not.
  check "textshape/breaks: slash breaks between words (foo/bar), not before digits (1/2, 2026/11/28)"
    (allowedAt defaultBreakRules "foo/bar" == [4]
     && allowedAt defaultBreakRules "1/2" == []
     && allowedAt defaultBreakRules "2026/11/28" == [])

  -- Numbers, prefixes, postfixes, grouping separators.
  check "textshape/breaks: numbers with prefixes/postfixes/separators stay together"
    (allowedAt defaultBreakRules "$1,234.56" == []
     && allowedAt defaultBreakRules "100%" == []
     && allowedAt defaultBreakRules "(100)%" == []
     && allowedAt defaultBreakRules "\x20ac\&99.95" == []
     && allowedAt defaultBreakRules "20\x00b0\&C" == [])

  -- Opening and closing punctuation (even across spaces).
  check "textshape/breaks: never break before closing punctuation or after opening punctuation (even with spaces)"
    (allowedAt defaultBreakRules "a ) b" == [4]
     && allowedAt defaultBreakRules "( a ) b" == [6]
     && allowedAt defaultBreakRules "hello, world!" == [7]
     && allowedAt defaultBreakRules "wait\x2026now" == [])

  -- Non-breaking spaces & word joiners: U+00A0, U+2011, U+2060, U+202F, U+FEFF.
  check "textshape/breaks: never break before or after NBSP, U+2011, U+2060, U+202F, U+FEFF"
    (all (\ch -> allowedAt defaultBreakRules (T.pack ['a', ch, 'b']) == []
              && allowedAt defaultBreakRules (T.pack ['a', ' ', ch, 'b']) == []
              && allowedAt defaultBreakRules (T.pack ['a', ch, '\x0301', 'b']) == [])
         ['\x00a0', '\x2011', '\x2060', '\x202f', '\xfeff'])

  -- Zero-width space U+200B allows break after, never before.
  check "textshape/breaks: ZWSP U+200B allows break after, never before"
    (allowedAt defaultBreakRules "foo\x200b\&bar" == [4])

  -- Em-dash U+2014 (B2: break before and after, except —— or after ( or before )) and en-dash U+2013 (break after).
  check "textshape/breaks: em-dash breaks before and after except paired or adjacent to parens; en-dash breaks after"
    (allowedAt defaultBreakRules "a\x2014\&b" == [1, 2]
     && allowedAt defaultBreakRules "a\x2014\x2014\&b" == [1, 3]
     && allowedAt defaultBreakRules "(\x2014\&a\x2014)" == [2, 3]
     && allowedAt defaultBreakRules "a\x2013\&b" == [2])

  -- Combining marks & ZWJ: never break before them (even after spaces or CJK).
  check "textshape/breaks: never break before combining marks or ZWJ"
    (breakBefore (br "a \x0301\&b") 2 == NoBreak
     && breakBefore (br "\x4e2d\x0301\x6587") 1 == NoBreak
     && breakBefore (br "\x4e2d\x200d\x6587") 1 == NoBreak)

  -- objectChar (U+FFFC) & inlineLetter ('x').
  check "textshape/breaks: objectChar allows break on both sides; inlineLetter sticks to words"
    (allowedAt defaultBreakRules (T.pack ['a', objectChar, 'b']) == [1, 2]
     && allowedAt defaultBreakRules (T.pack ['a', inlineLetter, 'b']) == [])

  -- CJK character-level breaks & kinsoku (default, disabled, custom).
  check "textshape/breaks: CJK allows character-level breaks between ideographs"
    (allowedAt defaultBreakRules "\x4e2d\x6587\x6f22\x5b57" == [1, 2, 3])

  check "textshape/breaks: default kinsoku forbids breaking before '。'/'っ' and after '「'"
    (allowedAt defaultBreakRules "\x6587\x3002" == []
     && allowedAt defaultBreakRules "\x300c\x6587\x300d" == []
     && allowedAt defaultBreakRules "\x3042\x3063\x305f" == [2])

  let noKinsoku = breakRulesFor (defaultSettings { setNoteNoKinsoku = True })
      customK   = breakRulesFor (defaultSettings { setNoBreakBefore = "\x6587", setNoBreakAfter = "\x4e2d" })
  check "textshape/breaks: setNoteNoKinsoku disables kinsoku; custom sets are respected"
    (allowedAt noKinsoku "\x6587\x3002" == [1]
     && allowedAt noKinsoku "\x300c\x6587" == [1]
     && allowedAt customK "\x4e2d\x6587\x6f22" == [2])

  -- Explicit suffix property checks on tricky strings.
  let tricky =
        [ "foo - bar"
        , "$1,234.56 per unit"
        , "\x300c\x65e5\x672c\x8a9e\x3002\x300d\x6b21\x306e\x6587"
        , "(a) b  c"
        , "a\r\nb\x2028\&c"
        , "foo/bar 1/2 a\x2014\&b"
        ]
      suffixHolds t =
        let full = br t
            n = T.length t
            cuts = [ k | k <- [1 .. n - 1], breakBefore full k /= NoBreak ]
        in all (\k ->
             let sub = br (T.drop k t)
                 m = n - k
             in all (\i -> breakBefore sub i == breakBefore full (k + i)) [1 .. m]) cuts
  check "textshape/breaks: suffix property holds on tricky prose/CJK/newline cases"
    (all suffixHolds tricky && length (opps defaultBreakRules "hi") == 3)

------------------------------------------------------------------------------
-- 7. Real-font tests (skip gracefully if system font files are absent)

realFontTests :: (String -> Bool -> IO ()) -> IO ()
realFontTests check = do
  let tryLoad fid path = do
        ex <- doesFileExist path
        if not ex
          then pure Nothing
          else do
            bs <- BS.readFile path
            case parseFont bs of
              Left _  -> pure Nothing
              Right f -> pure (Just (DocFace (FaceId fid) f fid False False False Nothing (BS.length bs)))

  mSerif <- tryLoad 101 "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf"
  mSans  <- tryLoad 102 "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"
  mMono  <- tryLoad 103 "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"
  mDeja  <- tryLoad 104 "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
  mStix  <- tryLoad 105 "/usr/share/fonts/opentype/stix/STIXTwoMath-Regular.otf"
  mSym2  <- tryLoad 106 "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf"

  case mSerif of
    Nothing -> pure ()
    Just fSerif -> do
      let ft = mkFaceTable [fSerif] [(mkFaceKey "Liberation Serif" False False, [FaceId 101])] []
          rp0 = defaultRunProps { rpFonts = simpleFonts "Liberation Serif", rpSizeHp = 36, rpKernHp = 0 }
          rp2 = rp0 { rpKernHp = 2 }
          w0 = measureRun ft rp0 "AVATAR"
          w2 = measureRun ft rp2 "AVATAR"
          -- Exact TrueType hmtx check for "WAVE" at 18pt (W=1933, A=1479, V=1479, E=1251; upem=2048).
          wWave = twip64ToPt (measureRun ft rp0 "WAVE")
          -- Vertical metrics at 11pt: Liberation Serif matches LibreOffice 12.65pt within 0.02pt.
          m11 = faceMetrics fSerif (halfPtsT 22)
          lh11 = twip64ToPt (lmAscent m11 + lmDescent m11 + lmLineGap m11)
      check "textshape/realfont: Liberation Serif 18pt WAVE width matches TrueType hmtx within 0.005pt"
        (abs (wWave - 53.98242) < 0.005)
      check "textshape/realfont: Liberation Serif 18pt GPOS kerning tightens AVATAR significantly"
        (w2 < w0 && twip64ToPt (w0 - w2) > 5.0)
      check "textshape/realfont: Liberation Serif 11pt single line height matches LO (~12.65pt)"
        (abs (lh11 - 12.65) < 0.02 && lmUlThick m11 >= 1 && lmStThick m11 >= 1)
      -- Verify U+00AD in Liberation Serif (whose cmap maps it to visible hyphen GID 111) still shapes as -1 / 0.
      let gsShy = concatMap grGlyphs (shapeRun ft rp0 "a\x00ad\&b")
      check "textshape/realfont: Liberation Serif U+00AD shapes as sgGid = -1, sgAdv = 0 despite cmap entry"
        (isJust (glyphForChar (dfFont fSerif) '\x00ad')
         && length gsShy == 3
         && sgGid (gsShy !! 1) == -1
         && sgAdv (gsShy !! 1) == 0)

  case mSans of
    Nothing -> pure ()
    Just fSans -> do
      let ft = mkFaceTable [fSans] [(mkFaceKey "Liberation Sans" False False, [FaceId 102])] []
          rp0 = defaultRunProps { rpFonts = simpleFonts "Liberation Sans", rpSizeHp = 36, rpKernHp = 0 }
          rp2 = rp0 { rpKernHp = 2 }
      check "textshape/realfont: Liberation Sans 18pt GPOS kerning tightens AVATAR"
        (measureRun ft rp2 "AVATAR" < measureRun ft rp0 "AVATAR")

  case mMono of
    Nothing -> pure ()
    Just fMono -> do
      let ft = mkFaceTable [fMono] [(mkFaceKey "Liberation Mono" False False, [FaceId 103])] []
          rp = defaultRunProps { rpFonts = simpleFonts "Liberation Mono", rpSizeHp = 22 }
          advs = map sgAdv (concatMap grGlyphs (shapeRun ft rp "iWm01."))
      check "textshape/realfont: Liberation Mono has uniform glyph advances across ASCII"
        (length (nub advs) == 1 && head advs > 0)

  case (mSerif, mDeja) of
    (Just fSerif, Just fDeja) -> do
      -- DejaVu Sans has Greek/mathematical symbols or checkmarks that Liberation Serif lacks (e.g. U+2713 '✓' or U+2605 '★').
      let probe = '\x2605'
      case (glyphForChar (dfFont fSerif) probe, glyphForChar (dfFont fDeja) probe) of
        (Nothing, Just _) -> do
          let ft = mkFaceTable [fSerif, fDeja]
                [(mkFaceKey "Liberation Serif" False False, [FaceId 101, FaceId 104])] []
              rp = defaultRunProps { rpFonts = simpleFonts "Liberation Serif", rpSizeHp = 22 }
              its = itemise ft rp (T.pack ['A', probe, 'B'])
          check "textshape/realfont: real-font fallback switches from Liberation Serif to DejaVu Sans"
            (its == [FaceItem (FaceId 101) 0 1, FaceItem (FaceId 104) 1 1, FaceItem (FaceId 101) 2 1])
        _ -> pure ()
    _ -> pure ()

  case mStix of
    Nothing -> pure ()
    Just fStix -> do
      let m = faceMetrics fStix (halfPtsT 22)
      check "textshape/realfont: STIX Two Math (USE_TYPO_METRICS) yields positive metrics"
        (fontUseTypoMetrics (dfFont fStix)
         && lmAscent m > 0 && lmDescent m > 0)

  case (mSerif, mSym2) of
    (Just fSerif, Just fSym2) -> do
      -- Substitute Wingdings: Liberation Serif + Noto Sans Symbols 2 resolves U+F0D8 (3D right arrowhead).
      let fSub = fSerif { dfId = FaceId 201, dfSubstitute = True, dfSymbols = Just SymWingdings }
          ft = mkFaceTable [fSub, fSym2]
            [(mkFaceKey "Wingdings" False False, [FaceId 201, FaceId 106])] []
          rp = defaultRunProps { rpFonts = simpleFonts "Wingdings", rpSizeHp = 22 }
          gs = concatMap grGlyphs (shapeRun ft rp "\xf0d8")
      check "textshape/realfont: Wingdings PUA U+F0D8 resolves to non-zero GID via Noto Sans Symbols 2"
        (length gs == 1 && sgGid (head gs) > 0)
    _ -> pure ()

------------------------------------------------------------------------------
-- 8. Deterministic PRNG property tests (boot libraries only)

-- SplitMix64-style deterministic PRNG.
stepRng :: Word64 -> (Word64, Word64)
stepRng s =
  let !s' = s + 0x9e3779b97f4a7c15
      !z1 = (s' `xor` (s' `shiftR` 30)) * 0xbf58476d1ce4e5b9
      !z2 = (z1 `xor` (z1 `shiftR` 27)) * 0x94d049bb133111eb
      !z3 = z2 `xor` (z2 `shiftR` 31)
  in (s', z3)

-- Generate a random Text drawn from a rich alphabet covering ASCII, kerning pairs,
-- Latin-1, 'ß', combining marks, zero-width chars, punctuation, numbers, CJK,
-- kinsoku, NBSP/NBHY/WJ, newlines, objectChar, and missing characters.
genText :: Word64 -> Int -> (Word64, Text)
genText s0 len = go s0 len []
  where
    alphabet =
      "AaVvTtOo0123456789 -/\n\r()[]{}.,:;!?"
      ++ "$%\"'\x00df\x00e9\x0301\x0302\x00ad\x00a0\x200b\x200d\x2011\x2014\x2028\x2060"
      ++ "\x4e2d\x6587\x3002\x300c\x300d\x3042\x3063\x05d0\xf0b7\xfffc\x2605"
    !alen = fromIntegral (length alphabet) :: Word64
    go !s 0 acc = (s, T.pack (reverse acc))
    go !s k acc =
      let (s', r) = stepRng s
          c = alphabet !! fromIntegral (r `mod` alen)
      in go s' (k - 1) (c : acc)

genCases :: Word64 -> Int -> Int -> [Text]
genCases s0 count maxLen = go s0 count []
  where
    go _ 0 acc = reverse acc
    go !s k acc =
      let (s1, r1) = stepRng s
          len = fromIntegral (r1 `mod` fromIntegral (maxLen + 1))
          (s2, t) = genText s1 len
      in go s2 (k - 1) (t : acc)

propertyTests :: (String -> Bool -> IO ()) -> IO ()
propertyTests check = do
  let f1 = mkDocFace 1 latinMockFont
      f2 = mkDocFace 2 (mkMockFont "MockEA"
             [ ('\x4e2d', (1, 1000)), ('\x6587', (2, 1000)), ('\x3002', (3, 1000))
             , ('\x300c', (4, 1000)), ('\x300d', (5, 1000)), ('\x3042', (6, 1000))
             , ('\x3063', (7, 1000)), ('\x0302', (8, 0)) ] (const 0) (const 0))
      f3 = mkDocFace 3 (mkMockFont "MockCs" [('\x05d0', (1, 600)), ('\x2605', (2, 800))] (const 0) (const 0))
      ft = mkFaceTable [f1, f2, f3]
        [ (mkFaceKey "MockLatin" False False, [FaceId 1, FaceId 3])
        , (mkFaceKey "MockEA"    False False, [FaceId 2, FaceId 1])
        , (mkFaceKey "MockCs"    False False, [FaceId 3, FaceId 1])
        ]
        [FaceId 1]
      rf = RunFonts "MockLatin" "MockLatin" "MockEA" "MockCs" HintDefault
      rpNoKern = defaultRunProps { rpFonts = rf, rpSizeHp = 22, rpKernHp = 0 }
      rpKern   = rpNoKern { rpKernHp = 2 }
      rpSmall  = rpKern { rpCaps = CapsSmall }
      rpAllCap = rpKern { rpCaps = CapsAll, rpVertAlign = VertSuper, rpSpacing = ptsT 1, rpScale = 125 }
      cases    = "" : "A" : "AV" : "a\x0301\x0302" : "a\x00df\&b" : genCases 0x123456789abcdef0 120 45

  -- Property 1: Every character belongs to exactly one FaceItem and one GlyphRun;
  -- sgChars sums to grLen; sgChar is non-decreasing; grWidth == sum sgAdv; measureRun == sum grWidth.
  let itemCovers t its =
        let n = T.length t
        in if n == 0
             then null its
             else not (null its)
               && itStart (head its) == 0
               && all (\it -> itLen it >= 1) its
               && and (zipWith (\a b -> itStart a + itLen a == itStart b && itFace a /= itFace b) its (drop 1 its))
               && itStart (last its) + itLen (last its) == n
      runsCover t rs =
        let n = T.length t
            nonDec xs = and (zipWith (<=) xs (drop 1 xs))
            runOk r =
              grLen r >= 1
              && sum (map sgChars (grGlyphs r)) == grLen r
              && nonDec (map sgChar (grGlyphs r))
              && all (\g -> sgChar g >= grStart r && sgChar g < grStart r + grLen r) (grGlyphs r)
              && all (\g -> sgAdv g >= 0 && sgAdv g <= maxAdvance) (grGlyphs r)
              && grWidth r == sum (map sgAdv (grGlyphs r))
        in if n == 0
             then null rs
             else not (null rs)
               && grStart (head rs) == 0
               && all runOk rs
               && and (zipWith (\a b -> grStart a + grLen a == grStart b) rs (drop 1 rs))
               && grStart (last rs) + grLen (last rs) == n

  check "textshape/prop: every character belongs to exactly one FaceItem (125 cases)"
    (all (\t -> itemCovers t (itemise ft rpNoKern t)) cases)
  check "textshape/prop: GlyphRuns partition [0..n-1] and match measureRun across all caps/kern modes"
    (all (\rp -> all (\t ->
            let rs = shapeRun ft rp t
            in runsCover t rs && measureRun ft rp t == sum (map grWidth rs)) cases)
         [rpNoKern, rpKern, rpSmall, rpAllCap])

  -- Property 2: Additive widths across break opportunities.
  -- (a) With kerning OFF: exact additivity measureRun s == measureRun pre + measureRun suf.
  let addNoKern rp t =
        let br = lineBreaks defaultBreakRules t
            n  = T.length t
            w  = measureRun ft rp t
            cuts = [ k | k <- [1 .. n - 1], breakBefore br k /= NoBreak ]
        in all (\k ->
             let (pre, suf) = T.splitAt k t
             in measureRun ft rp pre + measureRun ft rp suf == w) cuts
  check "textshape/prop: widths are exactly additive across break splits when kerning is off"
    (all (\rp -> all (addNoKern rp) cases) [rpNoKern, rpNoKern { rpCaps = CapsSmall }, rpNoKern { rpCaps = CapsAll, rpSpacing = ptsT 1, rpScale = 115 }])

  -- (b) With kerning ON: the ONLY possible difference across a break split is the
  -- kerning pair straddling the cut (left glyph's kerning against right glyph when
  -- both are in the same GlyphRun and non-zero-width).
  let addWithKern rp t =
        let br = lineBreaks defaultBreakRules t
            n  = T.length t
            rs = shapeRun ft rp t
            w  = sum (map grWidth rs)
            cuts = [ k | k <- [1 .. n - 1], breakBefore br k /= NoBreak ]
            -- Expected boundary kern delta (full - (pre + suf)) at cut k:
            -- only non-zero when k lands strictly inside a single GlyphRun.
            expectedDelta k =
              case [ r | r <- rs, grStart r < k && k < grStart r + grLen r ] of
                [r] ->
                  let (leftGs, rightGs) = span (\g -> sgChar g < k) (grGlyphs r)
                  in case (reverse leftGs, rightGs, lookupFace ft (grFace r)) of
                       (gL : _, gR : _, Just df)
                         | sgGid gL >= 0 && sgGid gR >= 0 ->
                             let fnt = dfFont df
                                 Affine a _ _ _ _ _ = fontMatrix fnt
                                 gp = glyphGposKerning fnt (sgGid gL) (sgGid gR)
                                 kVal = (if gp /= 0 then gp else glyphKerning fnt (sgGid gL) (sgGid gR)) * a
                                 -- Compare left glyph's adv with vs without kVal.
                                 baseAdv = quantEm (glyphAdvance fnt (sgGid gL) * a) (grEm r)
                                 kAdv = quantEm kVal (grEm r)
                                 hs = fromIntegral (grHScale r) :: Int64
                                 sp = max (negate maxRunSpacing) (min maxRunSpacing (rpSpacing rp))
                                 isNoSp = case T.uncons (T.drop (sgChar gL) t) of
                                   Just (ch, _) -> zeroWidthChar ch || generalCategory ch `elem` [NonSpacingMark, EnclosingMark]
                                   Nothing      -> False
                                 spEff = if isNoSp then 0 else sp
                                 kEff = if isNoSp then 0 else kAdv
                                 calc kv =
                                   let sc = if grHScale r == 100 then baseAdv + kv else mulDivT (baseAdv + kv) hs 100
                                   in max 0 (min maxAdvance (sc + spEff))
                             in calc kEff - calc 0
                       _ -> 0
                _ -> 0
        in all (\k ->
             let (pre, suf) = T.splitAt k t
                 actualDelta = w - (measureRun ft rp pre + measureRun ft rp suf)
             in actualDelta == expectedDelta k) cuts
  check "textshape/prop: with kerning on, split width diff equals exact boundary kerning pair"
    (all (\rp -> all (addWithKern rp) cases) [rpKern, rpSmall, rpAllCap])

  -- Property 3: Tail re-shaping property at every cluster boundary (sgChars > 0).
  let tailReshapeOk rp t =
        let full = shapeRun ft rp t
            -- Extract every (grFace, grEm, grHScale, grRise, grMetrics, sgGid, sgAdv, sgChar, sgChars).
            flat rs =
              [ (grFace r, grEm r, grHScale r, grRise r, grMetrics r, sgGid g, sgAdv g, sgChar g, sgChars g)
              | r <- rs, g <- grGlyphs r ]
            fAll = flat full
            boundaries = [ c | (_, _, _, _, _, _, _, c, cs) <- fAll, cs > 0, c > 0 ]
        in all (\k ->
             let expect = [ (fid, em', hs, ri, mt, gid, adv, c - k, cs)
                          | (fid, em', hs, ri, mt, gid, adv, c, cs) <- fAll, c >= k ]
                 actual = flat (shapeRun ft rp (T.drop k t))
             in actual == expect) boundaries
  check "textshape/prop: tail re-shapes identically at every cluster boundary (all modes)"
    (all (\rp -> all (tailReshapeOk rp) cases) [rpNoKern, rpKern, rpSmall, rpAllCap])

  -- Property 4: lineBreaks suffix property across all 125 random strings.
  let suffixProp rules t =
        let full = lineBreaks rules t
            n = T.length t
            cuts = [ k | k <- [1 .. n - 1], breakBefore full k /= NoBreak ]
        in all (\k ->
             let sub = lineBreaks rules (T.drop k t)
                 m = n - k
             in breaksLength sub == m
                && all (\i -> breakBefore sub i == breakBefore full (k + i)) [1 .. m]) cuts
  check "textshape/prop: lineBreaks suffix property holds across 125 randomized texts"
    (all (suffixProp defaultBreakRules) cases
     && all (suffixProp (BreakRules S.empty S.empty)) cases)

  -- Property 5: Totality on hostile inputs (lone surrogates, 250-mark combining chains,
  -- NULs, long 10,000-char run, extreme RunProps).
  let hostileTexts =
        [ ""
        , T.pack [chr 0, chr 1, chr 0x7f, chr 0xd800, chr 0xdfff, chr 0xffff, chr 0x10ffff]
        , T.cons 'a' (T.replicate 250 "\x0301")
        , T.replicate 250 "\x0301"
        , T.replicate 10000 "AV\x4e2d\x00ad\x0301 "
        ]
      hostileProps =
        [ rpNoKern
        , rpNoKern { rpSizeHp = 0, rpKernHp = -5, rpSpacing = minBound `div` 4, rpScale = -10, rpPosition = maxBound `div` 4 }
        , rpNoKern { rpSizeHp = -20, rpKernHp = 1, rpSpacing = maxBound `div` 4, rpScale = 99999, rpCaps = CapsSmall, rpVertAlign = VertSub }
        , rpAllCap { rpSizeHp = 100000, rpKernHp = 2 }
        ]
      forceTotal = foldl' (\ !acc (rp, t) ->
        let !its = itemise ft rp t
            !rs  = shapeRun ft rp t
            !w   = measureRun ft rp t
            !br  = lineBreaks defaultBreakRules t
            !m   = runMetrics ft rp
        in acc + length its + length rs + fromIntegral w + breaksLength br + fromIntegral (lmAscent m))
        (0 :: Int)
        [ (rp, t) | rp <- hostileProps, t <- hostileTexts ]
  !totalChk <- evaluate forceTotal
  check "textshape/prop: never throws on lone surrogates, 250-mark chains, 10k-char runs, extreme RunProps"
    (totalChk >= 0)
