{-# LANGUAGE OverloadedStrings #-}
-- | Unit tests for optional Kitty Full Graphics Mode (plan 0049 Phases 1 & 2):
-- embedded hand-rolled @CMeDit Mono@ font, shared glyph-mask cache
-- ("Cmedit.GlyphCache"), per-row RGBA strip rasteriser ("Cmedit.TextStrip"),
-- full-screen graphical UI chrome ("Cmedit.ChromeGfx"), Kitty strip + chrome +
-- popup overlay driver ("Cmedit.TextOverlay"), View menu toggle, smooth
-- sub-cell scrolling, font zoom, SGR-Pixels mouse hit-testing, multi-font
-- fallback chains, 2-cell wide glyphs, and horizontal source-rect clipping.
module TextOverlaySpec (textOverlaySpec) where

import qualified Data.Array as A
import qualified Data.Array.Unboxed as UA
import Data.Bits ((.|.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Builder as B
import qualified Data.ByteString.Lazy as BL
import Data.IORef (readIORef, writeIORef)
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (isInfixOf)
import qualified Data.Map.Strict as M
import Data.Maybe (fromJust, isJust, isNothing)
import qualified Data.Text as T
import Data.Word (Word8)

import Cmedit.Caps (TermCaps(..), defaultCaps)
import Cmedit.ConfigFile (Config(..), defaultConfig, parseConfigText, updateConfigText)
import Cmedit.DirOverlay (termRGB, newDirDrv, dirThumbWants, dirThumbArrived)
import qualified Cmedit.DirView as DV
import Cmedit.Image (Image(..))
import Cmedit.Editor
import qualified Cmedit.Dialog as D
import qualified Cmedit.Definition as Def
import qualified Cmedit.DirNav as Nav
import Cmedit.EditorEdit (ensureVisible)
import Cmedit.Browser (mkBrowser)
import Cmedit.FineFont (FineCache(..), LabelLine(..), LabelSpec(..), fineBoldFont, fineBoldItalicFont, fineFont, fineItalicFont, renderLabelCached)
import Cmedit.FontCore (Font(..))
import Cmedit.Font (glyphForChar, glyphPath)
import Cmedit.Gfx (KittyPayload(..))
import Cmedit.GlyphCache
  ( fitsPixelCap, maxSingleCacheGlyphs, populateSingleMissing
  , singleCacheFor, singleCacheForOblique, singleCacheSize )
import Cmedit.Menu (MenuAction(..), MenuEntry(..), MenuState(..))
import Cmedit.Render (Screen(..), renderEditor, themeFor)
import Cmedit.TextOverlay
  ( TextDrv(..), chromeFirstId, chromeLastId, maxTextKittyResident, newTextDrv
  , popupFirstId, popupLastId, textFirstId, textLastId, textOverlay )
import Cmedit.TextStrip
  ( RowStripKey(..), StripCursor(..), TextFaceCache(..), TextFaceSet(..)
  , TextMetrics(..), buildRowStripKey, builtinBoldFaceKey, builtinBoldItalicFaceKey
  , builtinFaceKey, builtinItalicFaceKey, builtinTextFaces, emptyTextFaceCache
  , monoBoldFont, monoBoldItalicFont, monoFont, monoItalicFont, renderRowStrip
  , subtractIntervals, textFaceCacheGlyphs, textMetrics )
import Cmedit.TextBuffer (LoadResult(..), emptyLoadResult, fromText)
import Cmedit.Types
import Cmedit.ChromeGfx (ChromeKey(..), ScrollBarSpec(..), buildVScrollSpec, withPixelMenu, modalFrame, buildPanelSpecs, renderModal)
import Cmedit.ProseStrip
  ( ProseLayout(..), ProseLineKind(..), ProseMetrics(..), ProsePalette(..), ProseSpan(..)
  , ProseStripKey(..), ProseVisualRow(..), ShapedProseGlyph(..), buildProseStripKey
  , buildProseStripKeyWith, emptyProseGlyphCache, fineBoldCacheKey, fineBoldItalicCacheKey
  , fineCacheKey, fineItalicCacheKey, inFenceAt, isMarkdownPath
  , layoutProseLine, layoutProseLineWith, maxProseCacheGlyphs, maxProseCacheSlots
  , parseProseSpans, proseColToX, proseFaceTableWith, proseGlyphCacheSize
  , proseLineHeight, proseLineKind, proseMetrics, proseVisualColToX
  , proseVisualRowForCol, proseVisualXToCol, proseXToCol, renderProseStrip
  , renderProseStripWith, wrapProseLayout )
import Cmedit.TextShape (FaceTable(..))
import Cmedit.GuiPlatform (GuiRawEvent(..))
import Cmedit.GuiSurface
  ( GuiSurfaceState(..), emptyGuiSurfaceState, guiEventToKey, invalidateGuiSurface
  , renderGuiSurface, renderGuiSurfaceIO, renderGuiWithRaster )
import Cmedit.TextOverlay (prosePaletteFor, proseRowSelection, proseDiagnostics)
import Cmedit.Lint (Diag(..), Severity(..), LinterId(..))

-- Count non-overlapping occurrences of needle in haystack.
countSub :: BS.ByteString -> BS.ByteString -> Int
countSub needle hay
  | BS.null needle = 0
  | otherwise = go hay 0
  where
    !n = BS.length needle
    go bs !acc =
      let (_, rest) = BS.breakSubstring needle bs
      in if BS.null rest then acc else go (BS.drop n rest) (acc + 1)

-- Check if a ByteString has any pixel matching RGB (checking all pixels).
hasPixelRGB :: BS.ByteString -> (Word8, Word8, Word8) -> Bool
hasPixelRGB bs (r, g, b) = go 0
  where
    !n = BS.length bs
    go !i
      | i + 3 >= n = False
      | BS.index bs i == r && BS.index bs (i + 1) == g && BS.index bs (i + 2) == b = True
      | otherwise = go (i + 4)

-- Check if any pixel differs from a solid background RGB.
hasNonBgPixel :: BS.ByteString -> (Word8, Word8, Word8) -> Bool
hasNonBgPixel bs (r, g, b) = go 0
  where
    !n = BS.length bs
    go !i
      | i + 3 >= n = False
      | BS.index bs i /= r || BS.index bs (i + 1) /= g || BS.index bs (i + 2) /= b = True
      | otherwise = go (i + 4)

-- Check all pixels have alpha == 255.
allOpaque :: BS.ByteString -> Bool
allOpaque bs = go 3
  where
    !n = BS.length bs
    go !i
      | i >= n = True
      | BS.index bs i /= 255 = False
      | otherwise = go (i + 4)

textOverlaySpec :: (String -> Bool -> IO ()) -> IO ()
textOverlaySpec check = do
  -- 1. ConfigFile parsing & round-trip for text-render and text-font.
  check "cfgTextRender defaults to False" (not (cfgTextRender defaultConfig))
  check "cfgTextFont defaults to builtin" (cfgTextFont defaultConfig == "builtin")
  let (cfgK, wK) = parseConfigText "text-render = kitty\n" defaultConfig
      (cfgG, wG) = parseConfigText "text-render = graphics\n" defaultConfig
      (cfgT, wT) = parseConfigText "text-render = terminal\n" defaultConfig
      (_,    wE) = parseConfigText "text-render = sixel\n" defaultConfig
      (cfgF, wF) = parseConfigText "text-font = JetBrains Mono\n" defaultConfig
      (cfgS, wS) = parseConfigText "text-font = system\n" defaultConfig
  check "text-render = kitty parses cleanly" (cfgTextRender cfgK && null wK)
  check "text-render = graphics alias parses cleanly" (cfgTextRender cfgG && null wG)
  check "text-render = terminal parses cleanly" (not (cfgTextRender cfgT) && null wT)
  check "text-render = invalid warns" (not (null wE))
  check "text-font custom family parses cleanly" (cfgTextFont cfgF == "JetBrains Mono" && null wF)
  check "text-font = system parses cleanly" (cfgTextFont cfgS == "system" && null wS)
  let cfgBoth = cfgK { cfgTextFont = "JetBrains Mono" }
      (cfgRT, wRT) = parseConfigText (updateConfigText cfgBoth "") defaultConfig
  check "text-render + text-font round-trip through renderConfig"
    (cfgTextRender cfgRT && cfgTextFont cfgRT == "JetBrains Mono" && null wRT)

  -- 2. Embedded hand-rolled CMeDit Mono font & GlyphCache (including synthetic oblique).
  check "embedded monoFont parses cleanly" (isJust monoFont)
  check "builtinTextFaces is ready immediately" (isJust builtinTextFaces)
  let mf = fromJust monoFont
      btfs = fromJust builtinTextFaces
      sc0 = singleCacheFor 1 mf 16 Nothing
      gids = IS.fromList [ g | c <- ['A'..'Z'], Just g <- [glyphForChar mf c], g > 0 ]
      sc1 = populateSingleMissing mf sc0 gids
      scSame = singleCacheFor 1 mf 16 (Just sc1)
      scDiffPpem = singleCacheFor 1 mf 20 (Just sc1)
      scDiffFace = singleCacheFor 2 mf 16 (Just sc1)
      scObl0 = singleCacheForOblique 1 mf 16 True Nothing
      scObl1 = populateSingleMissing mf scObl0 gids
      scOblFlip = singleCacheForOblique 1 mf 16 False (Just scObl1)
  check "SingleMaskCache populates missing glyphs from CMeDit Mono"
    (singleCacheSize sc1 == IS.size gids && singleCacheSize sc1 == 26)
  check "SingleMaskCache retains entries for same (face, ppem)" (singleCacheSize scSame == singleCacheSize sc1)
  check "SingleMaskCache drops entries on ppem change" (singleCacheSize scDiffPpem == 0)
  check "SingleMaskCache drops entries on faceKey change" (singleCacheSize scDiffFace == 0)
  check "SingleMaskCache oblique populates and invalidates on flag change"
    (singleCacheSize scObl1 == 26 && singleCacheSize scOblFlip == 0)
  check "fitsPixelCap guards overflow safely"
    (fitsPixelCap 1000 10 100 && not (fitsPixelCap 1000 10 101) && not (fitsPixelCap 1000 0 10)
     && not (fitsPixelCap 1000 maxBound 2))
  check "maxSingleCacheGlyphs is bounded" (maxSingleCacheGlyphs == 256)
  check "CMeDit Mono covers ASCII, box drawing, arrows, and built-in 2-cell emoji"
    (all (\c -> maybe False (> 0) (glyphForChar mf c)) ['A', 'z', '0', '\x2500', '\x2192', '\x1F525', '\x1F642'])

  -- 2b. Embedded hand-rolled Bold, Italic, and Bold Italic variations for both
  --     CMeDit Fine and CMeDit Mono (DEFLATE-compressed bundles, lazy decode).
  let allStyleFonts = [fineFont, fineBoldFont, fineItalicFont, fineBoldItalicFont
                      , monoFont, monoBoldFont, monoItalicFont, monoBoldItalicFont]
      sampleChars = ['A', 'a', 'f', 'v', 'w', 'y', 'z', '0', '\x00E9', '\x00DF', '\x2500', '\x2192', '\x1F525']
  check "all 8 embedded Fine + Mono style fonts parse cleanly and cover full glyph set"
    (all isJust allStyleFonts
     && all (\mf0 -> let f0 = fromJust mf0
                      in all (\c -> maybe False (> 0) (glyphForChar f0 c)) sampleChars)
            allStyleFonts)
  let controls = "⇅∕⊞⌕□▦▪▰▴▸▾◆◩☰⚠⚡✕✦❏⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏" :: String
  check "all embedded faces draw the editor's controls and every spinner frame"
    (all (\f -> all (\c -> maybe False (> 0) (glyphForChar f c)) controls)
         (map fromJust allStyleFonts))
  let wideSample = ("unhmwbpdHMNUWO" :: String)
      diffOutline fA fB ch = case (glyphForChar fA ch, glyphForChar fB ch) of
        (Just gA, Just gB) -> glyphPath fA gA /= glyphPath fB gB
        _                  -> False
  check "Fine Italic and Fine Bold Italic slant wide proportional glyphs (u, n, h, m, w, H, M, N, U, W, O)"
    (all (diffOutline (fromJust fineFont) (fromJust fineItalicFont)) wideSample
     && all (diffOutline (fromJust fineBoldFont) (fromJust fineBoldItalicFont)) wideSample)
  check "builtinTextFaces wires real Mono Bold, Italic, and BoldItalic faces with distinct keys"
    (tfsRegKey btfs == builtinFaceKey
     && tfsBoldKey btfs == Just builtinBoldFaceKey && isJust (tfsBold btfs)
     && tfsItalicKey btfs == Just builtinItalicFaceKey && isJust (tfsItalic btfs)
     && tfsBoldItalicKey btfs == Just builtinBoldItalicFaceKey && isJust (tfsBoldItalic btfs))
  let lsRegLbl  = LabelSpec 160 22 22 15 (Just (20, 20, 20)) [LabelLine "Hamburgefonstiv" (240, 240, 240) False]
      lsBoldLbl = LabelSpec 160 22 22 15 (Just (20, 20, 20)) [LabelLine "Hamburgefonstiv" (240, 240, 240) True]
      (mFcReg,  bsRegLbl)  = renderLabelCached Nothing lsRegLbl
      (mFcBold, bsBoldLbl) = renderLabelCached mFcReg  lsBoldLbl
  check "FineFont renderLabelCached uses real fineBoldFont and populates fcBoldMasks"
    (isJust bsRegLbl && isJust bsBoldLbl && bsRegLbl /= bsBoldLbl
     && maybe False (not . IM.null . fcBoldMasks) mFcBold)

  -- 3. TextStrip metrics, keying, coverage, wide glyphs, synthetic bold/italic,
  --    multi-font fallback chains, and subtractIntervals horizontal clipping.
  let tm1x = textMetrics mf 8 16
      tmHi = textMetrics mf 12 24
  check "textMetrics 1x sensible"
    (tmPpem tm1x >= 6 && tmPpem tm1x <= 16 && tmBaselineY tm1x > 0 && tmBaselineY tm1x < 16)
  check "textMetrics HiDPI sensible"
    (tmPpem tmHi >= 10 && tmPpem tmHi <= 24 && tmBaselineY tmHi > 0 && tmBaselineY tmHi < 24 && tmStrokePx tmHi >= 1)

  let mkRowArr :: Int -> [Cell] -> A.Array Int Cell
      mkRowArr cols cs = A.listArray (0, cols - 1) (take cols (cs ++ repeat blankCell))
      bgCol = (20, 24, 32)
      sty = Style BrightWhite (ColorRGB 20 24 32) attrNone
      styBI = Style BrightWhite (ColorRGB 20 24 32) (attrBold .|. attrItalic)
      resC = termRGB True IM.empty (Just bgCol)
      rowA = mkRowArr 10 [ Cell c sty | c <- "hello_1234" ]
      rowB = mkRowArr 10 [ Cell c sty | c <- "hello_1235" ]
      rowBI = mkRowArr 10 [ Cell c styBI | c <- "hello_1234" ]
      rowWideOk = mkRowArr 10
        (Cell '\x1F525' sty : Cell '\0' sty : [ Cell c sty | c <- "fire_ok!" ])
      rowMissing = mkRowArr 10 (Cell '\x1F600' sty : Cell '\0' sty : [ Cell ' ' sty | _ <- [1..8 :: Int] ])
      rowComb  = mkRowArr 10 (CellC 'e' sty Nothing (T.singleton '\x0301') : [ Cell ' ' sty | _ <- [1..9 :: Int] ])
      kA1 = buildRowStripKey btfs tmHi resC rowA 10 0 0 10 Nothing
      kA2 = buildRowStripKey btfs tmHi resC rowA 10 0 0 10 Nothing
      kB  = buildRowStripKey btfs tmHi resC rowB 10 0 0 10 Nothing
      kBI = buildRowStripKey btfs tmHi resC rowBI 10 0 0 10 Nothing
      kAC = buildRowStripKey btfs tmHi resC rowA 10 0 0 10 (Just (StripCursor 2 (0xFF, 0x00, 0x80) True))
      kWide = buildRowStripKey btfs tmHi resC rowWideOk 10 0 0 10 Nothing
      kMiss = buildRowStripKey btfs tmHi resC rowMissing 10 0 0 10 Nothing
      kCb = buildRowStripKey btfs tmHi resC rowComb 10 0 0 10 Nothing
  check "buildRowStripKey covers ASCII row with CMeDit Mono" (isJust kA1)
  check "buildRowStripKey is deterministic" (kA1 == kA2)
  check "buildRowStripKey distinguishes 1-char diff" (kA1 /= kB && fmap rskHash kA1 /= fmap rskHash kB)
  check "buildRowStripKey distinguishes cursor" (kA1 /= kAC)
  check "buildRowStripKey covers 2-cell wide emoji in CMeDit Mono" (isJust kWide)
  check "buildRowStripKey falls back (Nothing) on uncovered emoji" (isNothing kMiss)
  check "buildRowStripKey falls back (Nothing) on combining mark" (isNothing kCb)

  let (tfc1, rgbaA) = renderRowStrip btfs tmHi emptyTextFaceCache (fromJust kA1)
      (tfc2, rgbaA2) = renderRowStrip btfs tmHi tfc1 (fromJust kA1)
      (tfc3, rgbaBI) = renderRowStrip btfs tmHi tfc2 (fromJust kBI)
      (_, rgbaWide)  = renderRowStrip btfs tmHi tfc3 (fromJust kWide)
  check "renderRowStrip exact byte size" (BS.length rgbaA == 10 * 12 * 24 * 4)
  check "renderRowStrip output is fully opaque" (allOpaque rgbaA)
  check "renderRowStrip warm matches cold bit-for-bit" (rgbaA == rgbaA2)
  check "renderRowStrip caches glyphs on cold and reuses on warm"
    (textFaceCacheGlyphs tfc1 > 0 && textFaceCacheGlyphs tfc2 == textFaceCacheGlyphs tfc1)
  check "renderRowStrip draws background RGB" (hasPixelRGB rgbaA bgCol)
  check "renderRowStrip synthetic Bold+Italic differs from Regular" (rgbaBI /= rgbaA && allOpaque rgbaBI)
  check "renderRowStrip renders 2-cell wide emoji with non-bg pixels"
    (BS.length rgbaWide == 10 * 12 * 24 * 4 && allOpaque rgbaWide && hasNonBgPixel rgbaWide bgCol)

  -- Multi-font fallback chain: primary face stripped of 0x1F525 + full mf as fallback!
  let mfNoFire = mf { fnForChar = \c -> if c == '\x1F525' then Nothing else fnForChar mf c, fnByName = \_ -> Nothing }
      tfsNoFb = TextFaceSet 1 mfNoFire Nothing Nothing Nothing Nothing Nothing Nothing []
      tfsWithFb = tfsNoFb { tfsFallbacks = [(2, mf)] }
      kNoFb = buildRowStripKey tfsNoFb tmHi resC rowWideOk 10 0 0 10 Nothing
      kWithFb = buildRowStripKey tfsWithFb tmHi resC rowWideOk 10 0 0 10 Nothing
      (_, rgbaFb) = renderRowStrip tfsWithFb tmHi emptyTextFaceCache (fromJust kWithFb)
  check "multi-font fallback resolves glyph absent from primary face"
    (isNothing kNoFb && isJust kWithFb && hasNonBgPixel rgbaFb bgCol)

  -- Bar cursor, block cursor, and diagnostic undercurl pixel checks.
  let (_, rgbaBar) = renderRowStrip btfs tmHi tfc2 (fromJust kAC)
      kBlk = fromJust (buildRowStripKey btfs tmHi resC rowA 10 0 0 10 (Just (StripCursor 2 (0xFF, 0x88, 0x00) False)))
      (_, rgbaBlk) = renderRowStrip btfs tmHi tfc2 kBlk
      styCurl = StyleU BrightWhite (ColorRGB 20 24 32) attrUndercurl (ColorRGB 0xE0 0x20 0x30)
      rowCurl = mkRowArr 10 [ Cell c styCurl | c <- "error_here" ]
      kCurl = fromJust (buildRowStripKey btfs tmHi resC rowCurl 10 0 0 10 Nothing)
      (_, rgbaCurl) = renderRowStrip btfs tmHi tfc2 kCurl
  check "renderRowStrip paints bar cursor colour" (hasPixelRGB rgbaBar (0xFF, 0x00, 0x80))
  check "renderRowStrip paints block cursor colour" (hasPixelRGB rgbaBlk (0xFF, 0x88, 0x00))
  check "renderRowStrip paints undercurl colour" (hasPixelRGB rgbaCurl (0xE0, 0x20, 0x30))

  -- subtractIntervals horizontal source-rect clipping tests.
  check "subtractIntervals with no occluders returns full span"
    (subtractIntervals (0, 800) [] == [(0, 800)])
  check "subtractIntervals splits cleanly around narrow middle occluder"
    (subtractIntervals (0, 800) [(200, 500)] == [(0, 200), (500, 800)])
  check "subtractIntervals handles multiple and overlapping occluders"
    (subtractIntervals (0, 800) [(100, 250), (200, 300), (600, 900)] == [(0, 100), (300, 600)])
  check "subtractIntervals returns empty on full occlusion"
    (subtractIntervals (100, 500) [(0, 600)] == [])

  -- 4. View menu toggle, font zoom, smooth sub-cell scroll, SGR-Pixels hit-testing.
  let sampleLines = T.unlines
        [ "line 01 alpha"
        , "line 02 beta"
        , ""
        , "line 04 gamma"
        , ""
        , "line 06 delta"
        , "line 07 epsilon"
        , "line 08 zeta"
        , "line 09 eta"
        , "line 10 theta"
        , "line 11 iota"
        , "line 12 kappa"
        , "line 13 lambda"
        , "line 14 mu"
        , "line 15 nu"
        ]
      cfgOn = defaultConfig { cfgTextRender = True, cfgLineNumbers = True }
      edKittyOff = setLoaded "/tmp/test.hs" (emptyLoadResult { lrBuffer = fromText sampleLines })
                     (setCellPx (10, 20) (setGfxCaps True False False (newEditor (12, 50) defaultConfig)))
      edBase0 = setCellPx (10, 20)
                  (setGfxCaps True False False
                    (newEditor (12, 50) cfgOn))
      edBase = setLoaded "/tmp/test.hs" (emptyLoadResult { lrBuffer = fromText sampleLines }) edBase0
      edOff  = edBase { edConfig = (edConfig edBase) { cfgTextRender = False } }
      edNoPx = edBase { edCellPx = Nothing }
      edNoKitty = edBase { edGfxKitty = False }
      capsK  = defaultCaps { tcKittyGfx = True }
      capsNo = defaultCaps { tcKittyGfx = False }

  let viewHasGfxToggle e = any (\case MEItem _ _ MAToggleGraphicsMode -> True; _ -> False) (entriesFor e 3)
      viewGfxLabel e = [ lbl | MEItem lbl _ MAToggleGraphicsMode <- entriesFor e 3 ]
  check "View menu shows Full Graphics Mode toggle (off) in Kitty"
    (viewHasGfxToggle edKittyOff && viewGfxLabel edKittyOff == ["Full &Graphics Mode: off"])
  check "View menu shows Full Graphics Mode toggle (on) when enabled"
    (viewHasGfxToggle edBase && viewGfxLabel edBase == ["Full &Graphics Mode: on"])
  check "View menu prunes Full Graphics Mode on non-Kitty terminal"
    (not (viewHasGfxToggle edNoKitty))
  check "View menu prunes Full Graphics Mode when cellPx unknown"
    (not (viewHasGfxToggle edNoPx))

  -- Toggle ON via menu action (simulating pressing Alt+V then G in View menu).
  let (edMenuV, _) = update (KAltChar 'v') edKittyOff
      (edToggledOn, _) = update (KChar 'g') edMenuV
  check "View menu -> Full Graphics Mode toggles cfgTextRender ON live"
    (cfgTextRender (edConfig edToggledOn) && textOverlayActive edToggledOn)
  -- Zoom & smooth scroll, then toggle OFF via View menu -> resets zoom & scrollPx!
  let edZoomedScrolled = scrollTextPx 7 (textZoomBy 2 edToggledOn)
      (edMenuV2, _) = update (KAltChar 'v') edZoomedScrolled
      (edToggledOff, _) = update (KChar 'g') edMenuV2
  check "Toggling Full Graphics Mode OFF resets edTextZoom and edScrollPx"
    (not (cfgTextRender (edConfig edToggledOff))
     && edTextZoom edToggledOff == 0 && edScrollPx edToggledOff == 0)

  -- Font zoom & status bar badge & Ctrl+=/Ctrl+-/Ctrl+0 keys.
  let g0 = fromJust (textGfxGeom edBase)
      (edZ1, _) = update (KCtrlChar '=') edBase
      g1 = fromJust (textGfxGeom edZ1)
      (edZ2, _) = update (KCtrlChar '=') edZ1
      g2 = fromJust (textGfxGeom edZ2)
      (edZBack, _) = update (KCtrlChar '-') edZ2
      (edZReset, _) = update (KCtrlChar '0') edZ2
  check "Ctrl+= zooms graphical cell size up monotonically"
    (edTextZoom edZ1 == 1 && edTextZoom edZ2 == 2
     && tggCw g1 > tggCw g0 && tggCh g1 > tggCh g0
     && tggCw g2 > tggCw g1 && tggCh g2 > tggCh g1)
  check "Ctrl+- and Ctrl+0 zoom out and reset"
    (edTextZoom edZBack == 1 && edTextZoom edZReset == 0)
  check "statusRightInfo shows zoom badge only when zoomed"
    (not ("%" `isInfixOf` fst (statusRightInfo edBase))
     && "115%" `isInfixOf` fst (statusRightInfo edZ1))
  check "textPixelMouseWanted True when graphics mode active and False when off"
    (textPixelMouseWanted edBase && not (textPixelMouseWanted edOff))

  -- Smooth sub-cell scrolling rollover and clamping.
  let edSm1 = scrollTextPx 7 edBase
      edSm2 = scrollTextPx 15 edSm1   -- 7 + 15 = 22 -> edTop + 1, edScrollPx = 2 (ch=20)
      edSm3 = scrollTextPx (-5) edSm2 -- 2 - 5 = -3 -> edTop = 0, edScrollPx = 17
      edSmTop = scrollTextPx (-1000) edSm3
  check "scrollTextPx updates sub-cell offset and rolls over edTop accurately"
    (edTop edSm1 == 0 && edScrollPx edSm1 == 7
     && edTop edSm2 == 1 && edScrollPx edSm2 == 2
     && edTop edSm3 == 0 && edScrollPx edSm3 == 17
     && edTop edSmTop == 0 && edScrollPx edSmTop == 0)

  -- SGR-Pixels mouse hit-testing at zoom + smooth scroll.
  -- At edZ1 (125% zoom on 10x20 -> 13x25 px glyph cells), click at pixel
  -- inside row 2 (line index 2) col 4 of text area (accounting for gutter + edScrollPx=10).
  let edHit = scrollTextPx 10 edZ1
      gHit  = fromJust (textGfxGeom edHit)
      gutW  = tggStripCols gHit - tggTextCols gHit
      targetLine = 3
      targetCol  = 4
      pxX = tggVpLeftPx gHit + (gutW + targetCol) * tggCw gHit + tggCw gHit `div` 2
      pxY = tggVpTopPx gHit + targetLine * tggCh gHit - edScrollPx edHit + tggCh gHit `div` 2
      meClick = MouseEvent MBLeft (pxX `div` 10) (pxY `div` 20) True False noMods 1 (Just (pxX, pxY))
      (edClicked, _) = update (KMouse meClick) edHit
  check "SGR-Pixels click maps accurately to buffer (line, col) under zoom + smooth scroll"
    (edCursor edClicked == Pos targetLine targetCol)

  -- 5. TextOverlay driver: built-in CMeDit Mono frame-1 ready, full-screen chrome,
  --    steady-state 0 bytes, 1-line edit, zero-upload scroll & smooth scroll,
  --    graphical z=2 menu popup, horizontal clipping around cell-rendered occluder,
  --    teardown, and LRU bound.
  check "textOverlayActive True when opted in + kitty + cellPx" (textOverlayActive edBase)
  check "textOverlayActive False when cfgTextRender = False" (not (textOverlayActive edOff))
  check "textOverlayActive False when edCellPx = Nothing" (not (textOverlayActive edNoPx))

  td <- newTextDrv
  faces0 <- readIORef (tdFaces td)
  check "newTextDrv starts immediately with embedded CMeDit Mono (frame-1 ready)"
    (isJust faces0)

  let rawEnc bs _ _ = pure (KpRaw bs)
      runOv caps ed wiped = do
        let scr = renderEditor ed
        (mb, act, cur) <- textOverlay td caps ed scr (0xE8, 0xE8, 0xE8) wiped rawEnc
        let bs = maybe BS.empty (BL.toStrict . B.toLazyByteString) mb
        pure (mb, bs, act, cur)

  -- Cold frame: uploads text strips AND chrome bars/scrollbars.
  (mb1, bs1, act1, cur1) <- runOv capsK edBase False
  kCount1 <- M.size <$> readIORef (tdKitty td)
  cCount1 <- M.size <$> readIORef (tdChromeKitty td)
  pCount1 <- M.size <$> readIORef (tdPlaced td)
  let ups1 = countSub "Ga=t," bs1
  check "cold frame emits Kitty text strips + UI chrome in active state with cursor covered"
    (isJust mb1 && act1 && cur1 && kCount1 > 0 && cCount1 > 0 && pCount1 > 0
     && ups1 == kCount1 + cCount1)
  kElems1 <- M.elems <$> readIORef (tdKitty td)
  cElems1 <- M.elems <$> readIORef (tdChromeKitty td)
  gCount1 <- textFaceCacheGlyphs <$> readIORef (tdFontCache td)
  check "text IDs in textFirstId..textLastId and chrome IDs in chromeFirstId..chromeLastId"
    (all (\(iid, _) -> iid >= textFirstId && iid < textLastId) kElems1
     && all (\(iid, _) -> iid >= chromeFirstId && iid < chromeLastId) cElems1)
  check "cold frame populates tdFontCache and tdFineCache"
    (gCount1 > 0)

  -- Steady-state frame: 0 bytes!
  (mb2, bs2, act2, cur2) <- runOv capsK edBase False
  check "steady-state frame emits Nothing (0 wire bytes)" (isNothing mb2 && BS.null bs2 && act2 && cur2)

  -- Typing 1 character on line 1: exactly 1 new text strip upload!
  let (edTyped, _) = update (KChar '!') edBase
  kBeforeType <- M.size <$> readIORef (tdKitty td)
  (mb3, _, act3, cur3) <- runOv capsK edTyped False
  kAfterType <- M.size <$> readIORef (tdKitty td)
  check "typing 1 character uploads exactly 1 new text strip"
    (isJust mb3 && act3 && cur3 && kAfterType - kBeforeType == 1)

  -- Vertical scroll down 1 line and back up: return scroll emits 0 text uploads!
  let edScrolled = edTyped { edTop = edTop edTyped + 1 }
  (mb4, bs4, act4, _) <- runOv capsK edScrolled False
  let pls4 = countSub "Ga=p," bs4
  check "scrolling down 1 line moves placements"
    (isJust mb4 && act4 && pls4 >= 4)

  kBeforeBack <- M.size <$> readIORef (tdKitty td)
  (mb5, bs5, act5, _) <- runOv capsK edTyped False
  kAfterBack <- M.size <$> readIORef (tdKitty td)
  let pls5 = countSub "Ga=p," bs5
  check "scrolling back to previously seen lines emits 0 new text uploads and moves placements"
    (isJust mb5 && act5 && kAfterBack == kBeforeBack && pls5 >= 4)

  -- Smooth sub-cell scroll: emits Y= non-zero offset and y=/h= vertical crop,
  -- and returning to edTyped emits 0 new text uploads!
  let edSmooth = scrollTextPx 8 edTyped
  (mbSm, bsSm, actSm, _) <- runOv capsK edSmooth False
  check "smooth sub-cell scroll emits sub-cell Y= offset and vertical source crop"
    (isJust mbSm && actSm && countSub ",Y=12," bsSm > 0 && countSub ",y=8,w=" bsSm > 0)
  kBeforeSmBack <- M.size <$> readIORef (tdKitty td)
  (mbSmB, _, actSmB, _) <- runOv capsK edTyped False
  kAfterSmBack <- M.size <$> readIORef (tdKitty td)
  check "smooth scroll back to 0 offset emits 0 new text uploads"
    (isJust mbSmB && actSmB && kAfterSmBack == kBeforeSmBack)

  -- Graphical menu dropdown (z=2 popup): uploads popup ID in popupFirstId..popupLastId,
  -- leaves text strips intact, and Esc dismisses with 0 uploads!
  let edMenuOpen = edTyped { edFocus = FMenu, edMenu = (edMenu edTyped) { msOpen = True } }
  (mbDrop, bsDrop, _, _) <- runOv capsK edMenuOpen False
  popElems <- M.elems <$> readIORef (tdPopupKitty td)
  popPlaced <- readIORef (tdPopupPlaced td)
  check "opening menu dropdown renders graphical z=2 popup without unplacing text strips"
    (isJust mbDrop && not (null popElems) && isJust popPlaced
     && all (\(iid, _) -> iid >= popupFirstId && iid < popupLastId) popElems
     && countSub ",z=2" bsDrop > 0)
  (mbDropEsc, bsDropEsc, _, _) <- runOv capsK edTyped False
  popPlacedAfter <- readIORef (tdPopupPlaced td)
  check "closing graphical menu dropdown unplaces popup with 0 uploads"
    (isJust mbDropEsc && isNothing popPlacedAfter && countSub "Ga=t," bsDropEsc == 0)

  -- Cell-rendered occluder (autocomplete with CJK item outside CMeDit Fine):
  -- clips text rows horizontally into left/right kittyPlaceAt slices with 0 re-uploads!
  let cjkComp = Complete "l" (Pos 1 12) ["\x4E2D\x6587_alpha", "\x4E2D\x6587_beta"] 0 0
      edCellOcc = edTyped { edCursor = Pos 1 13, edComplete = Just cjkComp }
  check "textOccluders non-empty when cell-rendered autocomplete popup open"
    (not (null (textOccluders edCellOcc)))
  (mbOcc, bsOcc, _, _) <- runOv capsK edCellOcc False
  pCountOcc <- M.size <$> readIORef (tdPlaced td)
  check "narrow cell-rendered occluder horizontally clips text rows into left/right slices"
    (isJust mbOcc && pCountOcc > pCount1 && countSub "Ga=p," bsOcc > 0)
  (mbRest, bsRest, _, _) <- runOv capsK edTyped False
  pCountRest <- M.size <$> readIORef (tdPlaced td)
  check "closing cell-rendered occluder restores all text placements with 0 new text uploads"
    (isJust mbRest && pCountRest == pCount1 && countSub "Ga=t," bsRest == 0)

  -- Explorer sidebar visible: uploads explorer header + tree row chrome strips!
  let br = mkBrowser "/tmp/proj" [("/tmp/proj/Main.hs", False, Just 512), ("/tmp/proj/src", True, Nothing)]
      edExp = edTyped { edExplorer = Just br }
  (mbExp, _, actExp, _) <- runOv capsK edExp False
  cCountExp <- M.size <$> readIORef (tdChromeKitty td)
  check "explorer sidebar renders graphical chrome strips"
    (isJust mbExp && actExp && cCountExp > cCount1)

  -- Switch from a warm text frame. A specialised renderer owns the content
  -- and the surrounding bars stay graphical, even after a graphics wipe.
  let pixel = [21,142,199,255]
      bitmap = Image 200 100 "PNG" (UA.listArray (0,200*100*4-1) (cycle pixel))
      photo = imageLoaded "/tmp/picture.png" (fullDecode [(bitmap,0)]) (resize (24,100) edBase0)
      photoMenu = withPixelMenu (fst (update (KAltChar 'f') photo))
      folder = edBase0 { edDirView = Just (DV.newDirView "/tmp" False) }
  (_,_,photoOn,photoCursor) <- runOv capsK photo False
  photoStrips <- readIORef (tdPlaced td)
  photoChrome <- readIORef (tdChromePlaced td)
  (idlePhoto,_,_,_) <- runOv capsK photo False
  check "Full Graphics: image keeps bars but owns its pixels, cursor and zoom"
    (photoOn && not photoCursor && M.null photoStrips && M.size photoChrome >= 3
      && imageOverlayActive photo && isNothing (textGfxGeom photo) && isNothing idlePhoto)
  (_,_,_,_) <- runOv capsK photoMenu False
  photoPop <- readIORef (tdPopupPlaced td)
  check "Full Graphics: supported dropdown keeps the original image in place"
    (isJust photoPop && imageOverlayActive photoMenu && isNothing (toolsBox photoMenu))
  (_,_,folderOn,_) <- runOv capsK folder True
  folderStrips <- readIORef (tdPlaced td)
  folderChrome <- readIORef (tdChromePlaced td)
  check "Full Graphics: folder view gets shared chrome after a wipe without text strips"
    (folderOn && M.null folderStrips && not (M.null folderChrome) && not (textOverlayActive folder))
  (_,_,backOn,_) <- runOv capsK edBase False
  backStrips <- readIORef (tdPlaced td)
  check "Full Graphics: returning from folder view restores text strips"
    (backOn && not (M.null backStrips))

  -- Leaving / disabling text-render frees ALL Kitty images (text + chrome + popup)
  -- and clears all host caches.
  (mbOff, bsOff, actOff, curOff) <- runOv capsK edOff False
  kOff <- M.size <$> readIORef (tdKitty td)
  cOff <- M.size <$> readIORef (tdChromeKitty td)
  popOff <- M.size <$> readIORef (tdPopupKitty td)
  pOff <- M.size <$> readIORef (tdPlaced td)
  gOff <- textFaceCacheGlyphs <$> readIORef (tdFontCache td)
  fcOff <- readIORef (tdFineCache td)
  bdOff <- readIORef (tdMenuBackdrop td)
  icOff <- readIORef (tdIcons td)
  check "disabling text-render frees all Kitty images and clears all host caches"
    (isJust mbOff && not actOff && not curOff && countSub "Ga=d,d=I," bsOff > 0
     && kOff == 0 && cOff == 0 && popOff == 0 && pOff == 0 && gOff == 0
     && isNothing fcOff && isNothing bdOff && M.null icOff)

  -- Non-Kitty terminal never emits anything even if cfgTextRender = True.
  (mbNo, bsNo, actNo, curNo) <- runOv capsNo edBase False
  check "non-Kitty terminal emits Nothing" (isNothing mbNo && BS.null bsNo && not actNo && not curNo)

  -- Resident LRU cap check: cycle > maxTextKittyResident unique rows, verify M.size tdKitty <= cap.
  let cycleMany !n
        | n > maxTextKittyResident + 25 = pure ()
        | otherwise = do
            let txt = T.pack ("unique_row_" ++ show n ++ "\n")
                edN = setLoaded "/tmp/lru.txt" (emptyLoadResult { lrBuffer = fromText txt }) edBase0
            _ <- runOv capsK edN False
            cycleMany (n + 1)
  cycleMany (1 :: Int)
  kCap <- M.size <$> readIORef (tdKitty td)
  check "tdKitty respects maxTextKittyResident LRU bound" (kCap <= maxTextKittyResident && kCap > 0)

  ----------------------------------------------------------------------------
  -- Phase 3: Mixed-size proportional Prose View & Native GUI Window Surface
  ----------------------------------------------------------------------------

  -- 1. Config parsing & round-trip for prose-mode
  let (cfgProseOn, wProseOn) = parseConfigText "prose-mode = on\n" defaultConfig
      (cfgProseOff, wProseOff) = parseConfigText "prose-mode = off\n" defaultConfig
  check "defaultConfig has cfgProseMode = False" (not (cfgProseMode defaultConfig))
  check "config parses prose-mode = on" (cfgProseMode cfgProseOn && null wProseOn)
  check "config parses prose-mode = off" (not (cfgProseMode cfgProseOff) && null wProseOff)
  let updatedProse = updateConfigText (defaultConfig { cfgProseMode = True }) "prose-mode = off\n"
      (cfgProseRT, wProseRT) = parseConfigText updatedProse defaultConfig
  check "prose-mode round-trips via updateConfigText" (cfgProseMode cfgProseRT && null wProseRT)

  -- 2. Markdown classification & fenced code block scan
  check "isMarkdownPath detects .md/.markdown/.mdx"
    (isMarkdownPath (Just "README.md") && isMarkdownPath (Just "/a/b/doc.MARKDOWN")
     && not (isMarkdownPath (Just "Main.hs")) && not (isMarkdownPath Nothing))
  check "proseLineKind classifies H1..H4, blockquote, bullet, rule, fence"
    (proseLineKind True False "# Heading 1" == PlH1
     && proseLineKind True False "## Heading 2" == PlH2
     && proseLineKind True False "### Heading 3" == PlH3
     && proseLineKind True False "#### Heading 4" == PlH4
     && proseLineKind True False "> quoted" == PlBlockquote
     && proseLineKind True False "- item" == PlBullet
     && proseLineKind True False "1. ordered" == PlBullet
     && proseLineKind True False "---" == PlRule
     && proseLineKind True False "```haskell" == PlFenceDelim
     && proseLineKind True True "let x = 1" == PlCodeBlock
     && proseLineKind False False "# not markdown" == PlNormal)

  let mdText = T.unlines
        [ "# Phase Three Title"
        , "## Section Two"
        , "### Subsection Three"
        , "Normal **bold** and *italic* with `code` and ~~strike~~ and [link](https://example.com)."
        , "> Blockquote line"
        , "- Bullet point"
        , "---"
        , "```haskell"
        , "main = putStrLn \"hi\""
        , "```"
        , "After fence."
        ]
      mdBuf = fromText mdText
  check "inFenceAt detects lines inside fenced code block only"
    (not (inFenceAt mdBuf 0) && not (inFenceAt mdBuf 7)
     && inFenceAt mdBuf 8 && not (inFenceAt mdBuf 10))

  -- 3. Lossless Markdown inline span parsing
  let richLine = "Normal **bold** and *italic* with `code` and ~~strike~~ and [link](https://example.com)."
      richSpans = parseProseSpans True PlNormal richLine
  check "parseProseSpans preserves every single character losslessly"
    (T.concat (map psText richSpans) == richLine)
  check "parseProseSpans tags bold, italic, code pill, strike, and link spans"
    (any (\sp -> psBold sp && psText sp == "bold") richSpans
     && any (\sp -> psItalic sp && psText sp == "italic") richSpans
     && any (\sp -> psMono sp && psCodePill sp && psText sp == "code") richSpans
     && any (\sp -> psStrike sp && psText sp == "strike") richSpans
     && any (\sp -> psAccent sp && psUnderline sp && psText sp == "link") richSpans
     && any (\sp -> psDim sp && psText sp == "**") richSpans)

  -- 4. Mixed-size proportional layout & pixel-exact col <-> X round-trip
  let pm = proseMetrics 10 20 5 800
      h1H = proseLineHeight pm PlH1
      h2H = proseLineHeight pm PlH2
      h3H = proseLineHeight pm PlH3
      nmH = proseLineHeight pm PlNormal
  check "proseLineHeight scales H1 > H2 > H3 > Normal"
    (h1H > h2H && h2H > h3H && h3H > nmH && nmH >= 20)

  let h1Line = "# Hello World"
      plH1   = layoutProseLine pm True False h1Line
      plRich = layoutProseLine pm True False richLine
      h1PpemMax = maximum (0 : map spgPpem (plGlyphs plH1))
      nmPpemMax = maximum (0 : map spgPpem (plGlyphs plRich))
  check "H1 shaped glyphs use larger ppem than Normal prose"
    (h1PpemMax > nmPpemMax && not (null (plGlyphs plH1)) && not (null (plGlyphs plRich)))

  let colsH1 = [0 .. T.length h1Line]
      xsH1   = map (proseColToX plH1) colsH1
      monoH1 = and (zipWith (<=) xsH1 (drop 1 xsH1))
      rtH1   = all (\c -> proseXToCol plH1 (proseColToX plH1 c + 0.05) == c) [0 .. T.length h1Line - 1]
      rtRich = all (\c -> proseXToCol plRich (proseColToX plRich c + 0.05) == c) [0 .. T.length richLine - 1]
  check "proseColToX is monotonic and round-trips with proseXToCol on H1 and mixed inline prose"
    (monoH1 && rtH1 && rtRich)

  -- 5. Prose strip rasterisation, selection, cursor, and bounded ProseGlyphCache
  let palP = prosePaletteFor (themeFor (resolvedTheme edBase)) (termRGB True IM.empty Nothing)
      mKeyH1 = buildProseStripKey pm palP 1 True True False h1Line
                 (Just (2, 7, False)) (Just (StripCursor 4 (240, 200, 60) True))
      mKeyRich = buildProseStripKey pm palP 4 False True False richLine Nothing Nothing
  check "buildProseStripKey succeeds for H1 and rich prose" (isJust mKeyH1 && isJust mKeyRich)
  let keyH1   = fromJust mKeyH1
      keyRich = fromJust mKeyRich
      (pgc1, rgbaH1)   = renderProseStrip emptyProseGlyphCache keyH1
      (pgc2, rgbaH1b)  = renderProseStrip pgc1 keyH1
      (pgc3, rgbaRich) = renderProseStrip pgc2 keyRich
      glyphs1 = proseGlyphCacheSize pgc1
      glyphs2 = proseGlyphCacheSize pgc2
      glyphs3 = proseGlyphCacheSize pgc3
      allOpaque bs = all (\i -> BS.index bs (i * 4 + 3) == 255)
                         [0, 37 .. (BS.length bs `div` 4) - 1]
      hasInk bg bs =
        let (br, bgc, bb) = bg
        in any (\i -> BS.index bs (i * 4) /= br
                       || BS.index bs (i * 4 + 1) /= bgc
                       || BS.index bs (i * 4 + 2) /= bb)
               [0 .. (BS.length bs `div` 4) - 1]
  check "renderProseStrip produces exact W*H*4 opaque RGBA with visible ink"
    (BS.length rgbaH1 == pmStripW pm * h1H * 4
     && BS.length rgbaRich == pmStripW pm * nmH * 4
     && allOpaque rgbaH1 && allOpaque rgbaRich
     && hasInk (ppBg palP) rgbaH1 && hasInk (ppBg palP) rgbaRich
     && rgbaH1 == rgbaH1b)
  check "ProseGlyphCache reuses cached phases on repeat render and stays bounded"
    (glyphs1 > 0 && glyphs2 == glyphs1
     && glyphs3 <= maxProseCacheSlots * maxProseCacheGlyphs)

  -- 6. Editor View menu MAToggleProseMode (Alt+V -> V), status badge, and proseHitTest
  let edMd0 = setLoaded "/tmp/notes.md" (emptyLoadResult { lrBuffer = mdBuf }) edBase0
      edMdOff = edMd0 { edConfig = (edConfig edMd0) { cfgTextRender = False, cfgProseMode = False } }
      edMdNoKitty = setGfxCaps False False False edMdOff
      viewProseItems e = [ lbl | MEItem lbl _ MAToggleProseMode <- entriesFor e 3 ]
      (edMdMenu, _) = update (KAltChar 'v') edMdOff
      (edMdToggled, _) = update (KChar 'v') edMdMenu
  check "View menu exposes Prose View in Kitty plain-text and prunes it on non-Kitty"
    (viewProseItems edMdOff == ["Prose &View: off"]
     && null (viewProseItems edMdNoKitty))
  check "View menu -> Prose View enables cfgProseMode + cfgTextRender, relabels item, shows Prose badge"
    (cfgProseMode (edConfig edMdToggled)
     && cfgTextRender (edConfig edMdToggled)
     && proseModeActive edMdToggled
     && viewProseItems edMdToggled == ["Prose &View: on"]
     && "Prose" `isInfixOf` fst (statusRightInfo edMdToggled))
  let mPmMd = proseMetricsFor edMdToggled
      mGeomMd = textGfxGeom edMdToggled
  check "proseHitTest maps clicks inside H1 heading and normal paragraph to exact Pos"
    (case (mPmMd, mGeomMd) of
       (Just pmMd, Just gMd) ->
         let pl0 = layoutProseLine pmMd True False "# Phase Three Title"
             xCol5 = tggVpLeftPx gMd + round (proseColToX pl0 5) + 1
             yLine0 = tggVpTopPx gMd + 4
             hit0 = proseHitTest edMdToggled xCol5 yLine0
             rows = proseViewportRows edMdToggled pmMd
             yLine3 = case [ y0 | (3, y0, _, _, _) <- rows ] of
                        (y : _) -> tggVpTopPx gMd + y + 4
                        []      -> -1
             hit3 = proseHitTest edMdToggled (tggVpLeftPx gMd + pmGutterW pmMd + pmPadX pmMd + 2) yLine3
         in hit0 == Just (Pos 0 5) && fmap posLine hit3 == Just 3
       _ -> False)

  -- 7. TextOverlay Prose View upload, zero-upload scrollback, and teardown
  tdProse <- newTextDrv
  let runProseOv e w = do
        let scr = renderEditor e
        (mb, act, cur) <- textOverlay tdProse capsK e scr (232, 232, 232) w rawEnc
        pure (mb, maybe BS.empty (BL.toStrict . B.toLazyByteString) mb, act, cur)
  (mbP1, bsP1, actP1, curP1) <- runProseOv edMdToggled False
  pk1 <- M.size <$> readIORef (tdProseKitty tdProse)
  check "TextOverlay in Prose View uploads mixed-size strips and covers cursor"
    (isJust mbP1 && actP1 && curP1 && pk1 >= 4 && countSub "Ga=t," bsP1 >= 4)
  (mbP2, bsP2, _, _) <- runProseOv edMdToggled False
  check "TextOverlay in Prose View emits zero uploads on unchanged frame"
    (isNothing mbP2 && BS.null bsP2)
  let edMdScrolled = edMdToggled { edTop = 1 }
  (_, _, _, _) <- runProseOv edMdScrolled False
  (_, bsPBack, _, _) <- runProseOv edMdToggled False
  check "TextOverlay in Prose View reuses cached strips on scrollback (0 new uploads)"
    (countSub "Ga=t," bsPBack == 0)
  (_, _, actPOff, _) <- runProseOv edMdOff False
  pkOff <- M.size <$> readIORef (tdProseKitty tdProse)
  pgOff <- proseGlyphCacheSize <$> readIORef (tdProseCache tdProse)
  check "leaving Prose View frees tdProseKitty and clears tdProseCache"
    (not actPOff && pkOff == 0 && pgOff == 0)

  -- A late lint reply changes an already cached proportional row without
  -- changing its text, selection, layout or cursor.
  let pyPath = "/tmp/example.py"
      pyLine = "Wi = missing_name + 1"
      py = lintersDetected [(LRuff,Just ("/usr/bin/ruff",""))] $
           setLoaded pyPath (emptyLoadResult { lrBuffer = fromText ("# sample\n" <> pyLine) })
             (resize (20,64) edMdToggled)
      issue col sev = Diag 1 col sev "F821" "Undefined name" LRuff
      bad = lintResults pyPath [issue 5 SevError] py
      cleared = lintResults pyPath [] bad
      markedKeys = filter (not . IM.null . pskDiagnostics) . M.keys <$> readIORef (tdProseKitty tdProse)
  check "Prose View still requests Python linting and reports the diagnostic"
    (proseModeActive py && isJust (lintRequest False py) && diagCounts bad == (1,0))
  _ <- runProseOv py True
  keysBefore <- readIORef (tdProseKitty tdProse)
  _ <- runProseOv bad False
  keysAfter <- readIORef (tdProseKitty tdProse)
  marked <- markedKeys
  (unchanged,_,_,_) <- runProseOv bad False
  _ <- runProseOv cleared False
  keysCleared <- readIORef (tdProseKitty tdProse)
  check "Prose lint: one changed Kitty strip, stable repeats and zero new strips to clear"
    (M.size keysAfter == M.size keysBefore + 1 && M.size keysCleared == M.size keysAfter
     && isNothing unchanged && case marked of
       [k] -> pskText k == pyLine && IM.keys (pskDiagnostics k) == [5,17]
       _ -> False)
  let lineItem = head [it | it <- proseViewportItems py (fromJust (proseMetricsFor py)), pviLine it == 1]
      key0 = fromJust (buildProseStripKey pm palP 2 False False False pyLine Nothing Nothing)
      decorated e it = proseDiagnostics e (themeFor (resolvedTheme e)) (termRGB True IM.empty Nothing) [lineItem,it] it key0
      errorKey = decorated bad lineItem
      warnKey = decorated (lintResults pyPath [issue 5 SevWarning] py) lineItem
      overlap = decorated (lintResults pyPath [issue 5 SevWarning,issue 8 SevError] py) lineItem
      colourAt k c = IM.lookupLE c (pskDiagnostics k) >>= snd
      rgb k = snd (renderProseStrip emptyProseGlyphCache k)
      bare k = k { pskPalette = palP }
  check "Prose lint: severity controls squiggle and gutter, error wins overlaps"
    (rgb (bare errorKey) /= rgb key0 && rgb (bare errorKey) /= rgb (bare warnKey)
      && ppGutterFg (pskPalette errorKey) /= ppGutterFg (pskPalette warnKey)
      && colourAt overlap 6 == colourAt warnKey 6 && colourAt overlap 9 == colourAt errorKey 9
      && isNothing (colourAt overlap 17))
  check "Prose lint: diagnostic clips to wrapped rows and scrolls off the left edge"
    (isNothing (colourAt (decorated bad lineItem { pviColEnd = 5 }) 4)
      && isJust (colourAt (decorated bad lineItem { pviColStart = 9 }) 9)
      && rgb (bare errorKey) { pskScrollX = 500 } == rgb key0 { pskScrollX = 500 })

  -- 8. Native GUI Window surface compositor (GuiSurface) & event translation
  let facesGui = fromJust builtinTextFaces
      guiSz@(guiW, guiH) = (640, 400)
      edGuiMono = setCellPx (10, 20) (resize (20, 64) edBase)
      scrGuiMono = renderEditor edGuiMono
      (gs1, rgbaGuiMono) = renderGuiSurface emptyGuiSurfaceState facesGui edGuiMono scrGuiMono (232, 232, 232) guiSz
  check "renderGuiSurface (monospace) composites exact W*H*4 opaque RGBA with visible content"
    (BS.length rgbaGuiMono == guiW * guiH * 4
     && allOpaque rgbaGuiMono && hasInk (0, 0, 0) rgbaGuiMono)

  let guiPy state e = renderGuiSurface state facesGui e (renderEditor e) (232,232,232) guiSz
      (pyState,pyFrame) = guiPy emptyGuiSurfaceState py
      (badState,badFrame) = guiPy pyState bad
      (_,cleanFrame) = guiPy badState cleared
      (_,pyY,pyH,_,_) = head [row | row@(li,_,_,_,_) <- proseViewportRows py (fromJust (proseMetricsFor py)), li == 1]
      codePixels frame = BS.concat [BS.take (4*(guiW-60)) (BS.drop (4*(y*guiW+60)) frame)
                                   | y <- [20+pyY .. 20+pyY+pyH-1]]
  check "GUI prose lint: delayed results change the code pixels and clearing restores the original"
    (codePixels pyFrame /= codePixels badFrame && cleanFrame == pyFrame)

  let edGuiProse = setCellPx (10, 20) (resize (20, 64) edMdToggled)
      scrGuiProse = renderEditor edGuiProse
      (gs2, rgbaGuiProse) = renderGuiSurface gs1 facesGui edGuiProse scrGuiProse (232, 232, 232) guiSz
  check "renderGuiSurface (Prose View Markdown) composites mixed-size headings & differs from monospace"
    (BS.length rgbaGuiProse == guiW * guiH * 4
     && allOpaque rgbaGuiProse
     && rgbaGuiProse /= rgbaGuiMono)

  let (edGuiMenu, _) = update (KAltChar 'f') edGuiProse
      scrGuiMenu = renderEditor edGuiMenu
      (gs3, rgbaGuiMenu) = renderGuiSurface gs2 facesGui edGuiMenu scrGuiMenu (232, 232, 232) guiSz
  check "renderGuiSurface (dropdown menu open) composites z=2 popup & populates backdrop cache"
    (BS.length rgbaGuiMenu == guiW * guiH * 4
     && isJust (gsMenuBackdrop gs3)
     && rgbaGuiMenu /= rgbaGuiProse)

  let (edGuiDlg, _) = update (KCtrlChar 'f') edGuiMono
      scrGuiDlg = renderEditor edGuiDlg
      (dlgSurface, rgbaGuiDlg) = renderGuiSurface gs3 facesGui edGuiDlg scrGuiDlg (232, 232, 232) guiSz
  check "renderGuiSurface (graphical dialog) composites exact W*H*4 opaque RGBA"
    (BS.length rgbaGuiDlg == guiW * guiH * 4 && allOpaque rgbaGuiDlg && rgbaGuiDlg /= rgbaGuiMono
      && isJust (gsPrevPopup dlgSurface) && not (M.null (gsPrevChrome dlgSurface)))

  let guiPhoto = (resize (20,64) photo) { edGuiWindow = True }
      guiFrame gs e = renderGuiSurface gs facesGui e (renderEditor e) (232,232,232) guiSz
      (gsPhoto, pixels) = guiFrame emptyGuiSurfaceState guiPhoto
      (gsEdit, editing) = guiFrame gsPhoto (fst (update (KChar 'e') guiPhoto))
      (_, restored) = guiFrame gsEdit guiPhoto
      ((px,py,pw,ph),_) = pictureBox guiPhoto (fromJust (edImage guiPhoto))
      middle = 4 * (floor (py+ph/2) * guiW + floor (px+pw/2))
  check "GUI: actual bitmap pixels, graphical bars, palette and clean restoration"
    (BS.take 4 (BS.drop middle pixels) == BS.pack pixel && M.size (gsPrevChrome gsPhoto) >= 3
      && isJust (gsPrevPopup gsEdit) && editing /= pixels && restored == pixels)
  (_,_,stablePhoto) <- renderGuiSurfaceIO gsPhoto facesGui guiPhoto (renderEditor guiPhoto) (232,232,232) guiSz
  check "GUI: unchanged image needs no repaint" (isNothing stablePhoto)

  -- Overlays keep the document renderer alive, including when the
  -- old cell-only behaviour would have switched Prose View off.
  let browser = startBrowser "/tmp" [("/tmp/Design",True,Nothing),("/tmp/test.py",False,Just 4)]
                  (fst (runAction MAOpenFolder edGuiProse))
      message = setError "sample.mkv: too large to open (829.6 MB, limit 100.0 MB)" edGuiProse
      dialogOf e = let (_,_,m) = modalFrame (Just facesGui) e (renderEditor e) in m
      movedBrowser = fst (update (KArrow DDown noMods) browser)
      asBox (y,x,h,w) = (y,x,w,h)
  check "graphical browser matches hit testing and changes with selection"
    (fmap fst (dialogOf browser) == Just (asBox (browserBox browser))
      && dialogOf browser /= dialogOf movedBrowser)
  check "graphical dialogs: error, find, replace, settings and help, with explicit fallback"
    (all (isJust . dialogOf) [message, edGuiDlg, fst (runAction MAReplace edGuiMono),
                              fst (runAction MASettings edGuiMono), fst (runAction MAHelp edGuiMono)]
      && isNothing (dialogOf message { edGfxKitty = False })
      && isNothing (dialogOf message { edCellPx = Nothing })
      && isNothing (dialogOf message { edConfig = defaultConfig }))
  let screenRows e = buildPanelSpecs facesGui e (renderEditor e) (10,20) IM.empty Nothing
      workspace = fst (runAction MAReplaceInFiles edGuiMono)
      confirm = workspace { edFocus = FDialog, edDialog = Just (D.mkConfirm D.DKConfirmReplaceAll
                            "Replace in Files" "Replace across 30 files?" ["Replace All","Cancel"]) }
      (backSearch,_,overlay) = modalFrame (Just facesGui) confirm (renderEditor confirm)
      loading = beginLoading "sample.csv" edGuiProse
      oddName = setError "file-🪐.png" edGuiMono
      defs = edGuiMono { edFocus = FDefPick, edDefPick = Just (Def.DefPick 1 "foo" "/tmp"
                   [Def.DefItem "/tmp/file.hs" 1 1 3 "foo = 1"] 0 0 False) }
      settings = fst (runAction MASettings edGuiMono)
      press k = fst . update k
      expanded = press (KArrow DDown noMods {modAlt=True}) settings
      moved = press (KArrow DDown noMods) expanded
      picked = press KEnter moved
      choice e = D.chIx . head . D.dlgChoices <$> edDialog e
  check "graphical search: header and result rows with a confirmation above the search, never document text"
    (chromeOverlayActive workspace && not (textOverlayActive workspace)
      && length (screenRows workspace) == loTextHeight (computeLayout workspace)
      && screenRows workspace /= screenRows (press (KChar 'z') workspace)
      && isJust overlay && edFocus backSearch == FSearch && edSearchMode backSearch)
  (_,_,searchActive,coveredSearch) <- runOv capsK workspace True
  (repeatSearch,_,_,_) <- runOv capsK workspace False
  check "Kitty graphical search owns the caret and repeats without uploads"
    (searchActive && coveredSearch && isNothing repeatSearch)
  check "loading animates and non-Fine filenames keep graphical cards"
    (isJust (dialogOf loading) && dialogOf loading /= dialogOf (tickLoading loading)
      && all (isJust . dialogOf) [oddName,defs,fst (runAction MAAbout edGuiMono),fst (runAction MAQuickOpen edGuiMono)])
  let substitute = mf { fnForChar = \c -> fnForChar mf (if c == '🪐' then 'Z' else c) }
      altFaces = tfsNoFb { tfsFallbacks = [(77,substitute)] }
      pixels fs = do
        let (_,_,cardSpec) = modalFrame (Just fs) oddName (renderEditor oddName)
        (_,spec) <- cardSpec
        snd (renderModal fs Nothing spec)
  check "dialog labels use an available fallback glyph instead of a missing-character marker"
    (isJust (pixels tfsNoFb) && isJust (pixels altFaces) && pixels tfsNoFb /= pixels altFaces)
  check "settings dropdown: browse without applying, Escape dismisses just the list, Enter applies"
    (isJust (edChoiceDrop expanded) && dialogOf expanded /= dialogOf moved
      && choice settings == choice moved && choice settings /= choice picked
      && isNothing (edChoiceDrop picked) && dialogOf (press KEsc moved) == dialogOf settings)
  case (edDialog expanded,edChoiceDrop expanded) of
    (Just d,Just ix) | Just (y,x,_,_,start) <- choiceDropdown expanded d ix -> do
      let click = KMouse (MouseEvent MBLeft (x+2) y True False noMods 1 Nothing)
          viaMouse = press click expanded
      check "graphical settings: click selects the visible value"
        (choice viaMouse == Just start && isNothing (edChoiceDrop viaMouse))
    _ -> check "graphical settings: visible dropdown geometry" False
  (_,_,_,_) <- runOv capsK edGuiProse True
  (_,card,active,_) <- runOv capsK message False
  retained <- readIORef (tdPlaced td)
  (repeatCard,_,_,_) <- runOv capsK message False
  _ <- runOv capsK edGuiProse False
  popped <- readIORef (tdPopupPlaced td)
  check "Kitty: error card above proportional rows, quiet on repeat and gone on close"
    (active && countSub ",z=6" card == 1 && not (M.null retained)
      && isNothing repeatCard && isNothing popped)

  let entries = [("/tmp/Design",True,Nothing),("/tmp/test.png",False,Just 500)]
      grid = dirViewLoaded "/tmp" entries (fst (openFolderView "/tmp" edGuiMono { edGuiWindow = True }))
      drawDir driver state e = renderGuiWithRaster (Just driver) Nothing state facesGui
                                  (modalFrame (Just facesGui) e (renderEditor e)) (232,232,232) guiSz
      candidates i = grid { edDirView = fmap (\dv -> dv { DV.dvPathField = Just
                ((Nav.newPathField "/tmp/") { Nav.pfCands = [("Design",True),("test.png",False)], Nav.pfCandSel = i }) }) (edDirView grid) }
  check "graphical path completions track selection and disappear with the field"
    (length (screenRows (candidates 0)) == 2 && screenRows (candidates 0) /= screenRows (candidates 1)
      && null (screenRows grid))
  driver <- newDirDrv
  wants <- dirThumbWants driver grid
  (gsGrid,gridPixels,_) <- drawDir driver emptyGuiSurfaceState grid
  check "GUI: native folder requests thumbnails and paints visible icons and labels"
    (not (M.null (gsFolder gsGrid)) && not (null wants))
  case wants of
    ((thumb@(_,_,w,h),_):_) -> do
      let !before = BS.copy gridPixels
      dirThumbArrived driver thumb (Just (BS.replicate (w*h*4) 255))
      (gsThumb,thumbPixels,damage) <- drawDir driver gsGrid grid
      let !after = BS.copy thumbPixels
      (gsQuiet,_,stable) <- drawDir driver gsThumb grid
      (gsCard,_,_) <- drawDir driver gsQuiet (setError "Error opening file" grid)
      (_,closed,_) <- drawDir driver gsCard grid
      check "GUI: thumbnail arrival invalidates backing cells once, dialog dismissal restores them"
        (isJust damage && before /= after && isNothing stable && isJust (gsPrevPopup gsCard)
          && after == closed)
    [] -> pure ()

  -- guiEventToKey translation checks
  check "guiEventToKey maps special keys, modifiers, mouse pixels, wheel, and focus"
    (guiEventToKey (10, 20) (GeKey 0x110001 0) == Just KEnter
     && guiEventToKey (10, 20) (GeKey 0x110001 1) == Just KModEnter
     && guiEventToKey (10, 20) (GeKey 0x110002 0) == Just KEsc
     && guiEventToKey (10, 20) (GeKey 0x110004 1) == Just KBackTab
     && guiEventToKey (10, 20) (GeKey 0x110005 4) == Just (KArrow DUp (Mods False False True))
     && guiEventToKey (10, 20) (GeKey 0x110015 0) == Just (KFn 5 noMods)
     && guiEventToKey (10, 20) (GeKey (fromEnum 's') 4) == Just (KCtrlChar 's')
     && guiEventToKey (10, 20) (GeKey (fromEnum 'Z') 5) == Just (KCtrlShiftChar 'z')
     && guiEventToKey (10, 20) (GeKey (fromEnum 'v') 2) == Just (KAltChar 'v')
     && guiEventToKey (10, 20) (GeMouseBtn 1 True 125 65 0)
          == Just (KMouse (MouseEvent MBLeft 12 3 True False noMods 1 (Just (125, 65))))
     && guiEventToKey (10, 20) (GeMouseWhl 1 50 80 4)
          == Just (KMouse (MouseEvent MBWheelUp 5 4 True False (Mods False False True) 1 (Just (50, 80))))
     && guiEventToKey (10, 20) (GeFocus True) == Just (KFocus True)
     && guiEventToKey (10, 20) (GeFocus False) == Just (KFocus False))

  ----------------------------------------------------------------------------
  -- Phase 3.5: Prose View Refinements (wrap, pan, live-preview, fallbacks,
  -- variable-height scroll/visibility) & 60+ FPS Incremental GuiSurface
  ----------------------------------------------------------------------------

  -- 9. Config key prose-live-preview
  let (cfgLpOff, wLpOff) = parseConfigText "prose-live-preview = off\n" defaultConfig
      (cfgLpOn,  wLpOn)  = parseConfigText "prose-live-preview = on\n" cfgLpOff
      updatedLp = updateConfigText (defaultConfig { cfgProseLivePreview = False }) "prose-live-preview = on\n"
      (cfgLpRT, wLpRT) = parseConfigText updatedLp defaultConfig
  check "defaultConfig has cfgProseLivePreview = True and config round-trips on/off"
    (cfgProseLivePreview defaultConfig
     && not (cfgProseLivePreview cfgLpOff) && null wLpOff
     && cfgProseLivePreview cfgLpOn && null wLpOn
     && not (cfgProseLivePreview cfgLpRT) && null wLpRT)

  -- 10. Live-preview syntax hiding: collapses delimiters on non-cursor lines,
  --     reveals them on cursor line, preserves click-to-column accuracy.
  let lpSpansH1   = parseProseSpans True PlH1 "# Live Title"
      lpSpansRich = parseProseSpans True PlNormal "Normal **bold** and [site](https://x.test)"
      lpSpansBul  = parseProseSpans True PlBullet "- Bullet stays visible"
      plH1Vis     = layoutProseLineWith pm [] False True False "# Live Title"
      plH1Hid     = layoutProseLineWith pm [] True  True False "# Live Title"
      plRichVis   = layoutProseLineWith pm [] False True False "Normal **bold** and [site](https://x.test)"
      plRichHid   = layoutProseLineWith pm [] True  True False "Normal **bold** and [site](https://x.test)"
  check "parseProseSpans tags Markdown delimiters with psSyntax while keeping bullets visible"
    (any (\sp -> psSyntax sp && psText sp == "# ") lpSpansH1
     && any (\sp -> psSyntax sp && psText sp == "**") lpSpansRich
     && any (\sp -> psSyntax sp && psText sp == "](https://x.test)") lpSpansRich
     && all (not . psSyntax) lpSpansBul)
  check "live-preview hideSyntax shrinks width, shifts heading flush-left, and preserves click-to-column"
    (plEndX plH1Hid < plEndX plH1Vis
     && plEndX plRichHid < plEndX plRichVis
     && proseColToX plH1Hid 2 == plOriginX plH1Hid
     && proseXToCol plH1Hid (plOriginX plH1Hid + 1.0) == 2
     -- Clicking on 'b' of **bold** (col 9) hits col 9 even though ** (cols 7..8) are hidden
     && proseXToCol plRichHid (proseColToX plRichHid 9 + 1.0) == 9)
  check "proseHideSyntaxFor reveals raw syntax on cursor line and hides it on other lines"
    (not (proseHideSyntaxFor edMdToggled (posLine (edCursor edMdToggled)))
     && proseHideSyntaxFor edMdToggled (posLine (edCursor edMdToggled) + 1)
     && not (proseHideSyntaxFor (edMdToggled { edConfig = (edConfig edMdToggled) { cfgProseLivePreview = False } }) 1))

  -- 11. Proportional word-wrap: layout, hit-testing, selection slicing, Up/Down visual stepping
  let longPara = "This is a long proportional Markdown paragraph with **bold words** and `inlineCode` that must wrap cleanly across multiple visual rows without breaking words."
      pmNarrow = proseMetrics 10 20 4 280
      plLong   = layoutProseLineWith pmNarrow [] False True False longPara
      vrowsLong = wrapProseLayout pmNarrow plLong longPara
      rowPartitions =
        not (null vrowsLong)
        && pvrColStart (head vrowsLong) == 0
        && pvrColEnd (last vrowsLong) == T.length longPara
        && and (zipWith (\a b -> pvrColEnd a == pvrColStart b) vrowsLong (drop 1 vrowsLong))
      row2 = vrowsLong !! 1
      midCol2 = pvrColStart row2 + min 3 (max 0 (pvrColEnd row2 - pvrColStart row2 - 1))
  check "wrapProseLayout splits long prose paragraph cleanly into contiguous visual rows"
    (length vrowsLong >= 3 && rowPartitions
     && proseVisualRowForCol vrowsLong 0 == 0
     && proseVisualRowForCol vrowsLong midCol2 == 1
     && proseVisualXToCol row2 (proseVisualColToX row2 midCol2 + 0.5) == midCol2)

  let edWrapProse = (setCellPx (10, 20) (resize (18, 32) edMdToggled))
        { edBuffer = fromText (T.unlines [ "# Title", longPara, "After paragraph." ])
        , edWordWrap = True
        , edCursor = Pos 1 0
        }
      mPmW = proseMetricsFor edWrapProse
      mGW  = textGfxGeom edWrapProse
      vitemsW = maybe [] (proseViewportItems edWrapProse) mPmW
      line1Items = filter (\it -> pviLine it == 1) vitemsW
  check "proseViewportItems emits multiple wrapped ProseVisItems and proseHitTest hits continuation row"
    (length line1Items >= 2
     && pviWrapIdx (head line1Items) == 0
     && not (pviIsLastRow (head line1Items))
     && pviIsLastRow (last line1Items)
     && case (mPmW, mGW) of
          (Just pmW, Just gW) ->
            let it1 = line1Items !! 1
                hitY = tggVpTopPx gW + pviRelY it1 + 4
                hitX = tggVpLeftPx gW + pmGutterW pmW + pmPadX pmW + 12
                mHit = proseHitTest edWrapProse hitX hitY
            in case mHit of
                 Just (Pos hl hc) -> hl == 1 && hc >= pviColStart it1 && hc <= pviColEnd it1
                 Nothing          -> False
          _ -> False)

  let (edWrapDown, _) = update (KArrow DDown noMods) edWrapProse
  check "Down arrow in wrapped Prose View steps to wrapped continuation row of same buffer line"
    (posLine (edCursor edWrapDown) == 1 && posCol (edCursor edWrapDown) > 0)

  let wrapSel = Just (Pos 1 5, Pos 1 (T.length longPara - 5))
      selRow0 = proseRowSelection wrapSel (head line1Items)
      selRowLast = proseRowSelection wrapSel (last line1Items)
  check "proseRowSelection splits intra-line wrapped selection across visual rows"
    (case (selRow0, selRowLast) of
       (Just (s0, _, True), Just (sL, eL, False)) -> s0 == 5 && sL == pviColStart (last line1Items) && eL == T.length longPara - 5
       _ -> False)

  -- 12. Unwrapped horizontal scroll (edLeft) + ensureVisible + renderProseStripWith scrollX
  let edPanProse = (setCellPx (10, 20) (resize (18, 32) edMdToggled))
        { edBuffer = fromText (T.unlines [longPara])
        , edWordWrap = False
        , edCursor = Pos 0 0
        , edLeft = 0
        }
      (edPanEnd, _)  = update (KEnd noMods) edPanProse
      (edPanHome, _) = update (KHome noMods) edPanEnd
      mKeyPan0 = buildProseStripKeyWith pmNarrow palP 1 True True False False 0 (-1) True [] longPara Nothing Nothing
      mKeyPan80 = buildProseStripKeyWith pmNarrow palP 1 True True False False 80 (-1) True [] longPara Nothing Nothing
      (_, bsPan0) = renderProseStrip emptyProseGlyphCache (fromJust mKeyPan0)
      (_, bsPan80) = renderProseStrip emptyProseGlyphCache (fromJust mKeyPan80)
  check "Unwrapped Prose View honors horizontal scroll via ensureVisible, hit-test, and strip render"
    (edLeft edPanEnd > 0 && edLeft edPanHome == 0
     && BS.length bsPan80 == BS.length bsPan0 && bsPan80 /= bsPan0
     && case (proseMetricsFor edPanEnd, textGfxGeom edPanEnd) of
          (Just pmP, Just gP) ->
            let xLeft = tggVpLeftPx gP + pmGutterW pmP + pmPadX pmP + 4
                yTop  = tggVpTopPx gP + 4
            in case proseHitTest edPanEnd xLeft yTop of
                 Just (Pos 0 colP) -> colP > 5
                 _                 -> False
          _ -> False)

  -- 13. Variable-height smooth scroll (scrollTextPx), ensureVisible across tall H1s, and buildVScrollSpec
  let tallMdBuf = fromText (T.unlines [ "# Heading " <> T.pack (show i) | i <- [1 :: Int .. 30] ])
      edTallProse = (setCellPx (10, 20) (resize (12, 60) edMdToggled))
        { edBuffer = tallMdBuf
        , edWordWrap = False
        , edTop = 0
        , edScrollPx = 0
        , edCursor = Pos 0 0
        }
      pmTall = fromJust (proseMetricsFor edTallProse)
      h1TallH = proseLineHeight pmTall PlH1
      edTallMid  = scrollTextPx (h1TallH - 4) edTallProse
      edTallNext = scrollTextPx h1TallH edTallProse
      edTallBack = scrollTextPx (-h1TallH) edTallNext
      -- Jump cursor to line 8 (which would fit in 12 monospace rows, but overflows 9*20=180px of H1s!)
      edTallJump = ensureVisible (edTallProse { edCursor = Pos 8 0 })
      vScroll0 = buildVScrollSpec edTallProse (computeLayout edTallProse) (10, 20) IM.empty Nothing
      vScroll1 = buildVScrollSpec (scrollTextPx (h1TallH * 5) edTallProse) (computeLayout edTallProse) (10, 20) IM.empty Nothing
  check "Prose scrollTextPx steps cleanly by actual H1 pixel height and scrolls back symmetrically"
    (edTop edTallMid == 0 && edScrollPx edTallMid == h1TallH - 4
     && edTop edTallNext == 1 && edScrollPx edTallNext == 0
     && edTop edTallBack == 0 && edScrollPx edTallBack == 0)
  check "Prose ensureVisible advances edTop when tall H1 headings push cursor below viewport"
    (edTop edTallJump > 0
     && any (\it -> pviLine it == 8 && pviRelY it + pviHeight it <= tggVpHPx (fromJust (textGfxGeom edTallJump)))
            (proseViewportItems edTallJump pmTall))
  check "buildVScrollSpec tracks variable-height Prose View smooth scroll"
    (case (vScroll0, vScroll1) of
       (Just (_, CkScrollBar sb0), Just (_, CkScrollBar sb1)) -> scThumbStart sb1 > scThumbStart sb0
       _ -> False)

  -- 14. Fallback font chain in Prose View
  let fbFont = fromJust monoFont
      ftWithFb = proseFaceTableWith [(42, fbFont)]
      mKeyFb = buildProseStripKeyWith pm palP 1 False True False False 0 (-1) True [42] "Fallback check" Nothing Nothing
      (pgcFb, bsFb) = renderProseStripWith [(42, fbFont)] emptyProseGlyphCache (fromJust mKeyFb)
  -- 14b. Real Fine Bold, Italic, and Bold Italic routing in Prose View
  let plStyles = layoutProseLine pm True False "Reg **Bold** *Ital* ***Both***"
      gsStyles = plGlyphs plStyles
      glyphAt col = case filter (\g -> spgCol g == col) gsStyles of { (g : _) -> Just g; [] -> Nothing }
      gReg  = glyphAt 0   -- 'R'
      gBld  = glyphAt 6   -- 'B' inside **Bold**
      gItl  = glyphAt 14  -- 'I' inside *Ital*
      gBoth = glyphAt 23  -- 'B' inside ***Both***
      plH1Real = layoutProseLine pm True False "# Real Bold Heading"
      gH1      = case filter (\g -> spgCol g == 2) (plGlyphs plH1Real) of { (g : _) -> Just g; [] -> Nothing }
  check "ProseStrip routes Regular, Bold, Italic, and Bold Italic to real embedded faces (no synthetic fallbacks)"
    (fmap spgFaceKey gReg  == Just fineCacheKey
     && fmap spgFaceKey gBld  == Just fineBoldCacheKey && fmap spgBold gBld == Just False
     && fmap spgFaceKey gItl  == Just fineItalicCacheKey && fmap spgItalic gItl == Just False
     && fmap spgFaceKey gBoth == Just fineBoldItalicCacheKey
     && fmap spgBold gBoth == Just False && fmap spgItalic gBoth == Just False
     && fmap spgFaceKey gH1 == Just fineBoldCacheKey && fmap spgBold gH1 == Just False
     && proseXToCol plStyles (proseColToX plStyles 23 + 1.0) == 23)

  check "proseFaceTableWith & renderProseStripWith wire fallback faces cleanly"
    (IM.member 8 (ftFaces ftWithFb)
     && pskFallbackIds (fromJust mKeyFb) == [42]
     && BS.length bsFb == pmStripW pm * nmH * 4
     && proseGlyphCacheSize pgcFb > 0)

  -- 15. 60+ FPS Incremental GuiSurface (renderGuiSurfaceIO) pixel-exactness & dirty rects
  (gsIo0, fIo0, dIo0) <- renderGuiSurfaceIO emptyGuiSurfaceState facesGui edGuiProse scrGuiProse (232, 232, 232) guiSz
  let !fIo0Copy = BS.copy fIo0
  (gsIo1, fIo1, dIo1) <- renderGuiSurfaceIO gsIo0 facesGui edGuiProse scrGuiProse (232, 232, 232) guiSz
  let !fIo1Copy = BS.copy fIo1
  check "renderGuiSurfaceIO returns full dirty rect on cold frame and Nothing on unchanged frame"
    (dIo0 == Just (0, 0, guiW, guiH) && isNothing dIo1 && fIo1Copy == fIo0Copy)

  -- Typing 1 char: incremental render MUST be byte-for-byte identical to cold full render
  let (edGuiTyped, _) = update (KChar 'Z') edGuiProse
      scrGuiTyped = renderEditor edGuiTyped
  (gsIo2, fIo2, dIo2) <- renderGuiSurfaceIO gsIo1 facesGui edGuiTyped scrGuiTyped (232, 232, 232) guiSz
  let !fIo2Copy = BS.copy fIo2
      (_, fColdTyped) = renderGuiSurface emptyGuiSurfaceState facesGui edGuiTyped scrGuiTyped (232, 232, 232) guiSz
  check "Incremental 1-char typing produces non-empty dirty rect and matches cold render byte-for-byte"
    (isJust dIo2 && fIo2Copy == fColdTyped && fIo2Copy /= fIo0Copy)

  -- Smooth scroll 4px: incremental render MUST match cold render byte-for-byte
  let edGuiScrolled = scrollTextPx 4 edGuiTyped
      scrGuiScrolled = renderEditor edGuiScrolled
  (gsIo3, fIo3, dIo3) <- renderGuiSurfaceIO gsIo2 facesGui edGuiScrolled scrGuiScrolled (232, 232, 232) guiSz
  let !fIo3Copy = BS.copy fIo3
      (_, fColdScrolled) = renderGuiSurface emptyGuiSurfaceState facesGui edGuiScrolled scrGuiScrolled (232, 232, 232) guiSz
  check "Incremental smooth scroll matches cold render byte-for-byte"
    (isJust dIo3 && fIo3Copy == fColdScrolled)

  -- Dropdown menu open -> hover down -> close: EVERY frame matches cold render (zero double shadow!)
  let (edGuiM0, _) = update (KAltChar 'f') edGuiScrolled
      (edGuiM1, _) = update (KArrow DDown noMods) edGuiM0
      (edGuiMClosed, _) = update KEsc edGuiM1
      scrGuiM0 = renderEditor edGuiM0
      scrGuiM1 = renderEditor edGuiM1
      scrGuiMC = renderEditor edGuiMClosed
  (gsIo4, fIo4, dIo4) <- renderGuiSurfaceIO gsIo3 facesGui edGuiM0 scrGuiM0 (232, 232, 232) guiSz
  let !fIo4Copy = BS.copy fIo4
      (_, fColdM0) = renderGuiSurface emptyGuiSurfaceState facesGui edGuiM0 scrGuiM0 (232, 232, 232) guiSz
  (gsIo5, fIo5, dIo5) <- renderGuiSurfaceIO gsIo4 facesGui edGuiM1 scrGuiM1 (232, 232, 232) guiSz
  let !fIo5Copy = BS.copy fIo5
      (_, fColdM1) = renderGuiSurface emptyGuiSurfaceState facesGui edGuiM1 scrGuiM1 (232, 232, 232) guiSz
  (_, fIo6, dIo6) <- renderGuiSurfaceIO gsIo5 facesGui edGuiMClosed scrGuiMC (232, 232, 232) guiSz
  let !fIo6Copy = BS.copy fIo6
      (_, fColdMC) = renderGuiSurface emptyGuiSurfaceState facesGui edGuiMClosed scrGuiMC (232, 232, 232) guiSz
  check "Incremental menu open matches cold render byte-for-byte"
    (isJust dIo4 && fIo4Copy == fColdM0)
  check "Incremental menu hover matches cold render byte-for-byte (zero double-shadow)"
    (isJust dIo5 && fIo5Copy == fColdM1)
  check "Incremental menu close matches cold render byte-for-byte (zero shadow ghosting)"
    (isJust dIo6 && fIo6Copy == fColdMC)
  check "Incremental menu close restores exact pre-menu surface"
    (fIo6Copy == fIo3Copy)
