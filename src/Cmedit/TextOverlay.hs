{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns #-}
-- | Optional Kitty Full Graphics Mode driver (plan 0049 Phases 1 & 2):
-- renders plain-text editor rows as content-addressed per-visual-row RGBA
-- strips ("Cmedit.TextStrip") AND surrounding UI chrome + floating popups
-- in CMeDit Fine + vector icons ("Cmedit.ChromeGfx"), uploading each distinct
-- image once under its own Kitty image ID and repositioning placements with
-- 'kittyPlaceAt'.
--
-- Design invariants:
--
-- * __Built-in CMeDit Mono first.__ Starts immediately on frame 1 using the
--   embedded hand-rolled monospace font ('builtinTextFaces', zero disk scan);
--   optionally loads a configured @text-font@ family and up to 4 fallback
--   faces (CJK/symbols) asynchronously via 'FontProvider'.
-- * __Zero-upload scroll, smooth sub-cell scroll, horizontal clipping.__
--   Scrolling and smooth sub-cell pixel scrolling ('edScrollPx') emit only
--   'kittyPlaceAt' moves with @(ox, oy)@ offsets and @(x, y, w, h)@ source
--   cropping. Narrow cell-rendered occluders clip rows horizontally into
--   left/right placements with zero re-uploads.
-- * __Full-screen graphical chrome.__ Menu bar, status bar, hint bar, explorer
--   sidebar (with mini vector file icons), scrollbars, menu-bar dropdowns,
--   context menus, and autocomplete popups render in CMeDit Fine sharing one
--   bounded 'FineCache' and cached drop-shadow backdrop.
-- * __Bounded memory.__ At most 'maxTextKittyResident' (256) text strips,
--   'maxChromeKittyResident' (128) chrome pieces, and 'maxPopupKittyResident'
--   (16) popup bitmaps stay resident on the terminal; zero strip RGBA buffers
--   are retained on the host; all host caches clear on wipe or leaving mode.
module Cmedit.TextOverlay
  ( TextDrv(..)
  , newTextDrv
  , textFirstId
  , textLastId
  , chromeFirstId
  , chromeLastId
  , popupFirstId
  , popupLastId
  , textZ
  , chromeZ
  , chromeBarZ
  , popupZ
  , maxTextKittyResident
  , maxChromeKittyResident
  , maxPopupKittyResident
  , textFontWanted
  , loadTextFaces
  , prosePaletteFor
  , proseRowSelection, proseDiagnostics
  , textOverlay, textOverlayFrame
  ) where

import Control.Monad (foldM)
import Data.ByteString.Builder (Builder)
import qualified Data.ByteString as BS
import Data.Char (toLower)
import Data.IORef
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (foldl', nubBy, sortOn)
import qualified Data.Map.Strict as M
import Data.Maybe (catMaybes, fromMaybe, isJust, isNothing)
import qualified Data.Text as T
import Data.Word (Word8)

import Cmedit.Caps (TermCaps(..))
import Cmedit.ChromeGfx
  ( Modal, ModalSpec, modalFrame, renderModal, ChromeKey(..), CompletePopupSpec(..), ExplorerHdrSpec(..), ExplorerRowSpec(..), buildCompleteSpec
  , buildDropdownMenuSpec, buildExplorerSpecs, buildPanelSpecs, buildHScrollSpec
  , buildHintBarSpec, buildMenuBarSpec, buildStatusBarSpec
  , buildTextCtxMenuSpec, buildVScrollSpec, renderChromeKey
  , renderCompletePopup )
import Cmedit.ConfigFile (Config(..))
import Cmedit.DirOverlay (termRGB)
import Cmedit.Editor
  ( Editor(..), Focus(..), Layout(..), ProseVisItem(..), TextGfxGeom(..), completeGeom
  , computeLayout, ctxMenuGeom, dropdownGeom, getSelection, proseHideSyntaxFor
  , proseMetricsFor, proseViewportItems, resolvedTheme, textGfxGeom
  , chromeOverlayActive, dirPixelCtxMenu, textOverlayActive )
import Cmedit.FineFont
  ( FineCache, MenuBackdropKey, MenuSpec(..), menuBackdropKey
  , renderMenuBackdrop, renderMenuOverCached )
import Cmedit.FontProvider (FontProvider, fontFor, providerFiles)
import qualified Cmedit.FontSys as FS
import Cmedit.Gfx (KittyPayload, kittyDeleteImage, kittyDeletePlacement, kittyPlaceAt, kittyTransmit)
import Cmedit.Icons (IconKind(..), iconImage)
import Cmedit.Menu (MenuState(..))
import Cmedit.GlyphCache (blendRGB)
import Cmedit.ProseStrip
  ( ProseGlyphCache, ProseMetrics(..), ProsePalette(..), ProseStripKey(..)
  , buildProseStripKeyWith, emptyProseGlyphCache, isMarkdownPath
  , maxProseFallbacks, renderProseStripWith )
import Cmedit.Render (Screen(..), Theme(..), visibleDiags, diagOverFor, gutterStyleFor, isDarkTheme, renderGfxTextRows, themeFor)
import Cmedit.Syntax (Tok(..))
import Cmedit.TextBuffer (getLine')
import Cmedit.Types (Color(..), Pos(..), Style(..))
import Cmedit.TextStrip
  ( RowStripKey(..), StripCursor(..), TextFaceCache, TextFaceSet(..)
  , buildRowStripKey, buildRowStripKeySlice, builtinFaceKey, builtinTextFaces
  , emptyTextFaceCache, maxFallbackFaces, renderRowStrip, subtractIntervals
  , textMetrics )
import Cmedit.VecView (imageRGBA)

-- | Kitty image ID ranges for Full Graphics Mode (all within
-- @2100000000..2400000000@, disjoint from single picture, image-edit, PDF
-- strip, folder-view menu, and folder-view tiles).
textFirstId, textLastId :: Int
textFirstId = 2100000000
textLastId  = 2350000000

chromeFirstId, chromeLastId :: Int
chromeFirstId = 2350000000
chromeLastId  = 2390000000

popupFirstId, popupLastId :: Int
popupFirstId = 2390000000
popupLastId  = 2400000000

-- | Layer z-indices: text & sidebar/scrollbars at 0, menu/status/hint bars
-- at 1, floating popups (dropdowns, context menus, autocomplete) at 2.
textZ, chromeZ, chromeBarZ, popupZ :: Int
textZ      = 0
chromeZ    = 0
chromeBarZ = 1
popupZ     = 2

-- | Resident image caps on the Kitty terminal.
maxTextKittyResident, maxChromeKittyResident, maxPopupKittyResident :: Int
maxTextKittyResident   = 256
maxChromeKittyResident = 128
maxPopupKittyResident  = 16

-- | Placement geometry stored per active @(imageId, placementId)@.
data Placement = Placement
  { plRow  :: !Int
  , plCol  :: !Int
  , plOx   :: !Int
  , plOy   :: !Int
  , plSrcX :: !Int
  , plSrcY :: !Int
  , plSrcW :: !Int
  , plSrcH :: !Int
  , plZ    :: !Int
  } deriving (Eq, Show)

-- | Unified popup key for floating @z = 2@ cards.
data PopupKey
  = PkMenu !MenuSpec
  | PkComplete !CompletePopupSpec
  | PkModal !ModalSpec
  deriving (Eq, Ord)

data TextDrv = TextDrv
  { tdFaces        :: !(IORef (Maybe TextFaceSet))
    -- ^ Loaded primary + fallback faces; starts with 'builtinTextFaces'
    --   immediately when @text-font = builtin@.
  , tdFontSpec     :: !(IORef (Maybe String))
    -- ^ The @cfgTextFont@ value for which 'JTextFont' was last launched.
  , tdFontCache    :: !(IORef TextFaceCache)
  , tdProseCache   :: !(IORef ProseGlyphCache)
    -- ^ Bounded per-style + per-fallback single-phase glyph-mask cache.
  , tdFineCache    :: !(IORef (Maybe FineCache))
    -- ^ Shared bounded single-ppem CMeDit Fine glyph cache for UI chrome
    --   and popups.
  , tdMenuBackdrop :: !(IORef (Maybe (MenuBackdropKey, BS.ByteString)))
    -- ^ Cached rounded card + drop shadow while a dropdown/context menu is open.
  , tdIcons        :: !(IORef (M.Map (IconKind, Int) (Maybe BS.ByteString)))
    -- ^ Small cache of mini explorer file-type icons at the active cell size.
  , tdKitty        :: !(IORef (M.Map RowStripKey (Int, Int)))
  , tdProseKitty   :: !(IORef (M.Map ProseStripKey (Int, Int)))
    -- ^ Uploaded text strips resident on Kitty: @(imageId, lruStamp)@.
  , tdPlaced       :: !(IORef (M.Map (Int, Int) Placement))
    -- ^ Active text strip placements on screen.
  , tdChromeKitty  :: !(IORef (M.Map ChromeKey (Int, Int)))
    -- ^ Uploaded chrome strips resident on Kitty.
  , tdChromePlaced :: !(IORef (M.Map (Int, Int) Placement))
    -- ^ Active chrome placements on screen.
  , tdPopupKitty   :: !(IORef (M.Map PopupKey (Int, Int)))
    -- ^ Uploaded floating popup bitmaps resident on Kitty.
  , tdPopupPlaced  :: !(IORef (Maybe (Int, Placement)))
    -- ^ Active floating popup placement on screen (slot 1, layer 'popupZ').
  , tdNextId       :: !(IORef Int)
  , tdChromeNextId :: !(IORef Int)
  , tdPopupNextId  :: !(IORef Int)
  , tdTermBg       :: !(IORef (Maybe (Word8, Word8, Word8)))
  , tdClock        :: !(IORef Int)
  }

newTextDrv :: IO TextDrv
newTextDrv =
  TextDrv <$> newIORef builtinTextFaces
          <*> newIORef Nothing
          <*> newIORef emptyTextFaceCache
          <*> newIORef emptyProseGlyphCache
          <*> newIORef Nothing
          <*> newIORef Nothing
          <*> newIORef M.empty
          <*> newIORef M.empty
          <*> newIORef M.empty
          <*> newIORef M.empty
          <*> newIORef M.empty
          <*> newIORef M.empty
          <*> newIORef M.empty
          <*> newIORef Nothing
          <*> newIORef textFirstId
          <*> newIORef chromeFirstId
          <*> newIORef popupFirstId
          <*> newIORef Nothing
          <*> newIORef 0

-- | Should the driver kick off (or re-run) the background font lookup now?
textFontWanted :: TermCaps -> Editor -> Bool
textFontWanted caps ed =
  cfgTextRender (edConfig ed) && tcKittyGfx caps && (chromeOverlayActive ed || edGuiWindow ed || isJust (edDialog ed) || isJust (edBrowser ed))

-- | Discover and parse the configured monospace font family (or keep our
-- embedded 'CMeDit Mono' as primary when @fontSpec@ is @"builtin"@) plus up
-- to 'maxFallbackFaces' system fallback faces for missing glyphs (CJK,
-- symbols, extra Unicode) on a background job thread via 'FontProvider'.
loadTextFaces :: String -> FontProvider -> IO (Maybe TextFaceSet)
loadTextFaces fontSpec fp = do
  let specLow = map toLower fontSpec
      useBuiltin = null specLow || specLow `elem` ["builtin", "cmedit-mono", "cmedit mono"]
  mfiles <- providerFiles 10000000 fp
  case mfiles of
    Nothing -> pure builtinTextFaces
    Just files -> do
      -- Load lightweight fallback chain (CJK, symbols, sans/mono) for codepoints
      -- absent from the primary face.
      let fbReqs =
            [ FS.fontRequest "Noto Sans CJK SC"
            , (FS.fontRequest "Noto Sans Symbols 2") { FS.frSymbolic = True }
            , (FS.fontRequest "DejaVu Sans Mono") { FS.frMono = True }
            , FS.fontRequest "sans-serif"
            ]
      rawFbs <- mapM (fontFor fp files) fbReqs
      let dedupFbs primaryKeys =
            take maxFallbackFaces
              (nubBy (\a b -> fst a == fst b)
                [ kf | Just kf <- rawFbs, fst kf `notElem` primaryKeys ])
      if useBuiltin
        then pure $ fmap (\b -> b { tfsFallbacks = dedupFbs [builtinFaceKey] }) builtinTextFaces
        else do
          let famName = if specLow == "system" then "monospace" else fontSpec
              baseReq = (FS.fontRequest (T.pack famName)) { FS.frMono = True }
          mReg <- fontFor fp files baseReq
          case mReg of
            Nothing ->
              pure $ fmap (\b -> b { tfsFallbacks = dedupFbs [builtinFaceKey] }) builtinTextFaces
            Just (rk, rf) -> do
              mB  <- fontFor fp files baseReq { FS.frBold = True }
              mI  <- fontFor fp files baseReq { FS.frItalic = True }
              mBI <- fontFor fp files baseReq { FS.frBold = True, FS.frItalic = True }
              let optVariant m = case m of
                    Just (k, f) | k /= rk -> (Just k, Just f)
                    _                     -> (Nothing, Nothing)
                  (bk, bf)   = optVariant mB
                  (ik, inf)  = optVariant mI
                  (bik, bif) = case mBI of
                    Just (k, f) | k /= rk && Just k /= bk && Just k /= ik -> (Just k, Just f)
                    _ -> (Nothing, Nothing)
                  primKeys = rk : catMaybes [bk, ik, bik]
              pure (Just (TextFaceSet rk rf bk bf ik inf bik bif (dedupFbs primKeys)))

-- | Derive a theme-harmonious 'ProsePalette' for mixed-size Prose View from
-- the active 'Theme' and terminal colour resolver.
prosePaletteFor :: Theme -> (Bool -> Color -> (Word8, Word8, Word8)) -> ProsePalette
prosePaletteFor th resolveC =
  let bg   = resolveC False (styleBg (thText th))
      fg   = resolveC True  (styleFg (thText th))
      hdg  = resolveC True  (styleFg (thTokens th TkHeading))
      acc  = resolveC True  (styleFg (thTokens th TkLink))
      cFg  = resolveC True  (styleFg (thTokens th TkCode))
      sel  = resolveC False (styleBg (thSelection th))
      gFg  = resolveC True  (styleFg (thGutter th))
      gCur = resolveC True  (styleFg (thGutterCur th))
      dim  = blendRGB fg bg 48 100
      cBg  = blendRGB bg fg 9 100
      qFg  = blendRGB fg bg 78 100
      qBar = blendRGB acc bg 75 100
      rule = blendRGB fg bg 22 100
  in ProsePalette
       { ppBg        = bg
       , ppFg        = fg
       , ppHeading   = hdg
       , ppAccent    = acc
       , ppDim       = dim
       , ppCodeFg    = cFg
       , ppCodeBg    = cBg
       , ppQuoteFg   = qFg
       , ppQuoteBar  = qBar
       , ppSelBg     = sel
       , ppGutterFg  = gFg
       , ppGutterCur = gCur
       , ppRuleCol   = rule
       }

-- | Emit Kitty escape updates for Full Graphics Mode (text strips + UI chrome
-- + floating popups). Returns @(mBuilder, hasActivePlacements, cursorCovered)@.
textOverlay
  :: TextDrv
  -> TermCaps
  -> Editor
  -> Screen
  -> (Word8, Word8, Word8)   -- ^ Theme cursor colour.
  -> Bool                    -- ^ Screen wiped (full redraw or delete-all just ran).
  -> (BS.ByteString -> Int -> Int -> IO KittyPayload)
  -> IO (Maybe Builder, Bool, Bool)
textOverlay td caps ed scr rgb wiped enc = do
  loaded <- readIORef (tdFaces td)
  textOverlayFrame td caps (modalFrame (maybe builtinTextFaces Just loaded) ed scr) rgb wiped enc

textOverlayFrame :: TextDrv -> TermCaps -> (Editor,Screen,Maybe Modal) -> (Word8,Word8,Word8)
                 -> Bool -> (BS.ByteString -> Int -> Int -> IO KittyPayload)
                 -> IO (Maybe Builder,Bool,Bool)
textOverlayFrame td caps (ed,scr,modal) curRgb wiped enc = do
  kitty0        <- readIORef (tdKitty td)
  proseKitty0   <- readIORef (tdProseKitty td)
  placed0       <- readIORef (tdPlaced td)
  chromeKitty0  <- readIORef (tdChromeKitty td)
  chromePlaced0 <- readIORef (tdChromePlaced td)
  popupKitty0   <- readIORef (tdPopupKitty td)
  popupPlaced0  <- readIORef (tdPopupPlaced td)
  let hadAny0 = not (M.null kitty0 && M.null proseKitty0 && M.null chromeKitty0 && M.null popupKitty0)
      pre = if wiped
              then foldMap (kittyDeleteImage . fst) (M.elems kitty0)
                <> foldMap (kittyDeleteImage . fst) (M.elems proseKitty0)
                <> foldMap (kittyDeleteImage . fst) (M.elems chromeKitty0)
                <> foldMap (kittyDeleteImage . fst) (M.elems popupKitty0)
              else mempty
      kitty        = if wiped then M.empty else kitty0
      proseKitty   = if wiped then M.empty else proseKitty0
      placed       = if wiped then M.empty else placed0
      chromeKitty  = if wiped then M.empty else chromeKitty0
      chromePlaced = if wiped then M.empty else chromePlaced0
      popupKitty   = if wiped then M.empty else popupKitty0
      popupPlaced  = if wiped then Nothing else popupPlaced0
  whenWiped wiped td
  mFaces0 <- readIORef (tdFaces td)
  let mFaces = case mFaces0 of
        Just f  -> Just f
        Nothing -> builtinTextFaces
      enabled = cfgTextRender (edConfig ed) && tcKittyGfx caps
  case (mFaces, edCellPx ed) of
    (Just faces, Just (cw,ch)) | tcKittyGfx caps, chromeOverlayActive ed -> do
      termBg <- readIORef (tdTermBg td)
      let lo       = computeLayout ed
          geom     = textGfxGeom ed
          gCw      = maybe cw tggCw geom
          gCh      = maybe ch tggCh geom
          vpLeftPx = maybe 0 tggVpLeftPx geom
          vpTopPx  = maybe 0 tggVpTopPx geom
          vpWPx    = maybe 0 tggVpWPx geom
          vpHPx    = maybe 0 tggVpHPx geom
          spx      = max 0 (min (gCh - 1) (edScrollPx ed))
          tn       = resolvedTheme ed
          th       = themeFor tn
          dark     = isDarkTheme tn
          pal      = tcPalette caps
          resolveC = termRGB dark pal termBg
          tm       = textMetrics (tfsReg faces) gCw gCh
          isBar    = not (edOverwrite ed)

      -- 1. Floating graphical popups (z = 2). Any popup rendered graphically
      --    paints over text strips with alpha drop shadow and does NOT need to
      --    clip the text rows underneath. Any popup that falls back to cells
      --    becomes a cell occluder for horizontal source-rect clipping.
      let mCtxGfx   = if dirPixelCtxMenu ed then Nothing else buildTextCtxMenuSpec ed (cw, ch) pal termBg
          mDropGfx  = buildDropdownMenuSpec ed (cw, ch) pal termBg
          mCompGfx  = buildCompleteSpec ed (cw, ch) pal termBg
          activePopup :: Maybe ((Int, Int, Int, Int), PopupKey)
          activePopup = case modal of
            Just (box,spec) -> Just (box,PkModal spec)
            Nothing -> normalPopup
          normalPopup = case mCtxGfx of
            Just (box, ms) -> Just (box, PkMenu ms)
            Nothing -> case mDropGfx of
              Just (box, ms) -> Just (box, PkMenu ms)
              Nothing -> case mCompGfx of
                Just (box, cs) -> Just (box, PkComplete cs)
                Nothing        -> Nothing
          cellOcc = cellOccluders ed (dirPixelCtxMenu ed || isJust mCtxGfx) (isJust mDropGfx) (isJust mCompGfx)

      -- 2. Text row strips: either mixed-size proportional Prose View (Phase 3)
      --    or monospace row strips (fast Screen path at 100% zoom & 0 scrollPx;
      --    renderGfxTextRows path when zoomed, smooth-scrolled, or cell-occluded).
      fc0 <- readIORef (tdFontCache td)
      pc0 <- readIORef (tdProseCache td)
      (kitty1, proseKitty1, fc1, pc1, textUps, textPlList, cursorCovered, evictedText, textFree) <-
        case (geom, proseMetricsFor ed) of
          (Nothing, _) -> do
            -- A picture, table or reader owns the viewport. Retire any
            -- previous text strips without touching its graphics IDs.
            let ids = map fst (M.elems kitty) ++ map fst (M.elems proseKitty)
            pure (M.empty, M.empty, emptyTextFaceCache, emptyProseGlyphCache,
                  mempty, [], False, ids, foldMap kittyDeleteImage ids)
          (_, Just pm) -> do
            let ppal   = prosePaletteFor th resolveC
                buf    = edBuffer ed
                isMd   = isMarkdownPath (edPath ed)
                mSel   = getSelection ed
                Pos curL curC = edCursor ed
                showCur = isNothing modal && edFocus ed == FEdit
                fbs    = take maxProseFallbacks (tfsFallbacks faces)
                fbIds  = map fst fbs
                scrollX = if edWordWrap ed then 0 else max 0 (edLeft ed) * gCw
                vitems = proseViewportItems ed pm
                decorate = proseDiagnostics ed th resolveC vitems
                mkProse it =
                  let li   = pviLine it
                      ln   = getLine' li buf
                      lnum = if loGutter lo > 0 && pviWrapIdx it <= 0 then li + 1 else 0
                      mC   = if showCur && li == curL
                                && curC >= pviColStart it
                                && (curC < pviColEnd it || pviIsLastRow it)
                               then Just (StripCursor curC curRgb isBar)
                               else Nothing
                      hideSyn = proseHideSyntaxFor ed li
                  in case buildProseStripKeyWith pm ppal lnum (li == curL) isMd (pviInFence it)
                            hideSyn scrollX (pviWrapIdx it) (pviIsLastRow it) fbIds
                            ln (proseRowSelection mSel it) mC of
                       Nothing -> Nothing
                       Just k  -> Just (pviRelY it, pviHeight it, decorate it k, isJust mC)
                docEntries = [ e | it <- vitems, Just e <- [mkProse it] ]
                lastEnd = case reverse vitems of
                  (it : _) -> pviRelY it + pviHeight it
                  []       -> 0
                blankEntries =
                  let bh = pmBaseH pm
                      goB !y acc
                        | y >= vpHPx = reverse acc
                        | otherwise  = case buildProseStripKeyWith pm ppal 0 False False False False 0 (-1) True [] "" Nothing Nothing of
                            Just bk -> goB (y + bh) ((y, bh, bk, False) : acc)
                            Nothing -> reverse acc
                  in goB (max 0 lastEnd) []
                allEntries = docEntries ++ blankEntries
                !curCov = any (\(_, _, _, hc) -> hc) docEntries
                proseSegs (relY, lh, key, _) =
                  let !clipTop = max 0 (-relY)
                      !visTop  = max 0 relY
                      !visBot  = min vpHPx (relY + lh)
                      !visH    = visBot - visTop
                  in if visH <= 0
                       then []
                       else
                         let !absY     = vpTopPx + visTop
                             !placeRow = absY `div` ch
                             !placeOy  = absY `mod` ch
                             !horizOccs =
                               [ (oc * cw, (oc + ow) * cw)
                               | (orow, oc, ow, oh) <- cellOcc
                               , orow * ch < absY + visH && (orow + oh) * ch > absY ]
                             !visSpans = subtractIntervals (vpLeftPx, vpLeftPx + vpWPx) horizOccs
                         in [ ( key, lh
                              , Placement
                                  { plRow  = placeRow
                                  , plCol  = segX0 `div` cw
                                  , plOx   = segX0 `mod` cw
                                  , plOy   = placeOy
                                  , plSrcX = srcX
                                  , plSrcY = clipTop
                                  , plSrcW = srcW
                                  , plSrcH = visH
                                  , plZ    = textZ
                                  } )
                            | (segX0, segX1) <- visSpans
                            , let srcX = segX0 - vpLeftPx
                                  srcW = min (pmStripW pm - srcX) (segX1 - segX0)
                            , srcW > 0 ]
                desiredProse = concatMap proseSegs allEntries
            (pk1, pc1', upsP, plRevP) <- foldM
              (\(pkm, pc, accB, accPl) (key, lh, pl) -> do
                  t <- tick td
                  case M.lookup key pkm of
                    Just (iid, _) ->
                      pure (M.insert key (iid, t) pkm, pc, accB, (iid, pl) : accPl)
                    Nothing -> do
                      let (!pc', !rgba) = renderProseStripWith fbs pc key
                      pay <- enc rgba (pmStripW pm) lh
                      iid <- nextId (tdNextId td) textFirstId textLastId
                      pure ( M.insert key (iid, t) pkm
                           , pc'
                           , accB <> kittyTransmit iid (pmStripW pm, lh) pay
                           , (iid, pl) : accPl ))
              (proseKitty, pc0, mempty, [])
              desiredProse
            let plListP = reverse plRevP
                usedP = foldl' (\s (iid, _) -> IS.insert iid s) IS.empty plListP
                (pk2, evP) = evictKitty maxTextKittyResident usedP pk1
                freeP = foldMap kittyDeleteImage evP
            pure (kitty, pk2, fc0, pc1', upsP, plListP, curCov, evP, freeP)
          (Just g, Nothing) -> do
            let zoomedOrSmooth = edTextZoom ed /= 0 || spx /= 0 || not (null cellOcc)
                stripCols = tggStripCols g
                stripWPx  = stripCols * gCw
                (rowEntries, !curCov) = if not zoomedOrSmooth
                  then
                    let row0    = loTextTop lo
                        nRows   = loTextHeight lo
                        col0    = loContentLeft lo
                        mScrCur = if edFocus ed == FEdit then scrCursor scr else Nothing
                        mk k =
                          let r = row0 + k
                              mCur = case mScrCur of
                                Just (cr, cc) | cr == r && cc >= col0 && cc < col0 + stripCols ->
                                  Just (StripCursor (cc - col0) curRgb isBar)
                                _ -> Nothing
                          in case buildRowStripKey faces tm resolveC (scrCells scr) (scrW scr) r col0 stripCols mCur of
                               Nothing  -> Nothing
                               Just key -> Just (k, key, isJust mCur)
                        es = [ e | k <- [0 .. nRows - 1], Just e <- [mk k] ]
                    in (es, any (\(_, _, hc) -> hc) es)
                  else
                    let (gfxRows, mGfxCur) = renderGfxTextRows th ed lo (tggDrawRows g) stripCols (loGutter lo)
                        mk (k, rArr) =
                          let mCur = case if isJust modal then Nothing else mGfxCur of
                                Just (cr, cc) | cr == k && cc >= 0 && cc < stripCols ->
                                  Just (StripCursor cc curRgb isBar)
                                _ -> Nothing
                          in case buildRowStripKeySlice faces tm resolveC rArr stripCols mCur of
                               Nothing  -> Nothing
                               Just key -> Just (k, key, isJust mCur)
                        es = [ e | pair <- zip [0 ..] gfxRows, Just e <- [mk pair] ]
                    in (es, any (\(_, _, hc) -> hc) es)
                rowSegments (k, key, _) =
                  let !relY    = k * gCh - spx
                      !clipTop = max 0 (-relY)
                      !visTop  = max 0 relY
                      !visBot  = min vpHPx (relY + gCh)
                      !visH    = visBot - visTop
                  in if visH <= 0
                       then []
                       else
                         let !absY     = vpTopPx + visTop
                             !placeRow = absY `div` ch
                             !placeOy  = absY `mod` ch
                             !horizOccs =
                               [ (oc * cw, (oc + ow) * cw)
                               | (orow, oc, ow, oh) <- cellOcc
                               , orow * ch < absY + visH && (orow + oh) * ch > absY ]
                             !visSpans = subtractIntervals (vpLeftPx, vpLeftPx + vpWPx) horizOccs
                         in [ ( key
                              , Placement
                                  { plRow  = placeRow
                                  , plCol  = segX0 `div` cw
                                  , plOx   = segX0 `mod` cw
                                  , plOy   = placeOy
                                  , plSrcX = srcX
                                  , plSrcY = clipTop
                                  , plSrcW = srcW
                                  , plSrcH = visH
                                  , plZ    = textZ
                                  } )
                            | (segX0, segX1) <- visSpans
                            , let srcX = segX0 - vpLeftPx
                                  srcW = min (stripWPx - srcX) (segX1 - segX0)
                            , srcW > 0 ]
                desiredTextPl = concatMap rowSegments rowEntries
            (km1, fc1', upsM, plRevM) <- foldM
              (\(km, fc, accB, accPl) (key, pl) -> do
                  t <- tick td
                  case M.lookup key km of
                    Just (iid, _) ->
                      pure (M.insert key (iid, t) km, fc, accB, (iid, pl) : accPl)
                    Nothing -> do
                      let (!fc', !rgba) = renderRowStrip faces tm fc key
                      pay <- enc rgba stripWPx gCh
                      iid <- nextId (tdNextId td) textFirstId textLastId
                      pure ( M.insert key (iid, t) km
                           , fc'
                           , accB <> kittyTransmit iid (stripWPx, gCh) pay
                           , (iid, pl) : accPl ))
              (kitty, fc0, mempty, [])
              desiredTextPl
            let plListM = reverse plRevM
                usedM = foldl' (\s (iid, _) -> IS.insert iid s) IS.empty plListM
                (km2, evM) = evictKitty maxTextKittyResident usedM km1
                freeM = foldMap kittyDeleteImage evM
            pure (km2, proseKitty, fc1', pc0, upsM, plListM, curCov, evM, freeM)
      let (_, placedNow) = foldl'
            (\(cnts, pm) (iid, pl) ->
                let !pid = 1 + IM.findWithDefault 0 iid cnts
                in (IM.insert iid pid cnts, M.insert (iid, pid) pl pm))
            (IM.empty, M.empty)
            textPlList
          textUnplace = mconcat
            [ kittyDeletePlacement iid pid
            | (iid, pid) <- M.keys placed
            , M.notMember (iid, pid) placedNow ]
          textMoves = mconcat
            [ emitPlace iid pid pl
            | ((iid, pid), pl) <- M.toList placedNow
            , M.lookup (iid, pid) placed /= Just pl ]

      -- 3. Graphical UI chrome (menu bar, status bar, hint bar, explorer, scrollbars).
      let barSpecs =
            [ (box, ck, chromeBarZ)
            | Just (box, ck) <-
                [ buildMenuBarSpec ed lo (cw, ch) pal termBg
                , buildStatusBarSpec ed lo (cw, ch) pal termBg
                , buildHintBarSpec ed lo (cw, ch) pal termBg ] ]
          sideSpecs =
            [ (box, ck, chromeZ)
            | (box, ck) <- buildExplorerSpecs ed lo (cw, ch) pal termBg
                           ++ buildPanelSpecs faces ed scr (cw,ch) pal termBg
                           ++ catMaybes
                                [ buildVScrollSpec ed lo (cw, ch) pal termBg
                                , buildHScrollSpec ed lo (cw, ch) pal termBg ] ]
          covered (r,c,w,h) = any (\(y,x,bw,bh) ->
            r < y+bh && y < r+h && c < x+bw && x < c+w) cellOcc
          desiredChrome = [spec | spec@(box,_,_) <- barSpecs ++ sideSpecs, not (covered box)]

      -- Upload chrome misses on demand (sharing tdFineCache & tdIcons).
      (chromeKitty1, chromeUps, chromePlListRev) <- foldM
        (\(km, accB, accPl) ((r0, c0, wC, hC), ck, z) -> do
            t <- tick td
            let wPx = wC * cw
                hPx = hC * ch
                pl  = Placement r0 c0 0 0 0 0 wPx hPx z
            case M.lookup ck km of
              Just (iid, _) ->
                pure (M.insert ck (iid, t) km, accB, (iid, pl) : accPl)
              Nothing -> do
                mRgba <- renderChromeIO faces td ck
                case mRgba of
                  Nothing -> pure (km, accB, accPl)
                  Just rgba -> do
                    pay <- enc rgba wPx hPx
                    iid <- nextId (tdChromeNextId td) chromeFirstId chromeLastId
                    pure ( M.insert ck (iid, t) km
                         , accB <> kittyTransmit iid (wPx, hPx) pay
                         , (iid, pl) : accPl ))
        (chromeKitty, mempty, [])
        desiredChrome
      let chromePlList = reverse chromePlListRev
          (_, chromePlacedNow) = foldl'
            (\(cnts, pm) (iid, pl) ->
                let !pid = 1 + IM.findWithDefault 0 iid cnts
                in (IM.insert iid pid cnts, M.insert (iid, pid) pl pm))
            (IM.empty, M.empty)
            chromePlList
          chromeUnplace = mconcat
            [ kittyDeletePlacement iid pid
            | (iid, pid) <- M.keys chromePlaced
            , M.notMember (iid, pid) chromePlacedNow ]
          chromeMoves = mconcat
            [ emitPlace iid pid pl
            | ((iid, pid), pl) <- M.toList chromePlacedNow
            , M.lookup (iid, pid) chromePlaced /= Just pl ]
          usedChromeIids = foldl' (\s (iid, _) -> IS.insert iid s) IS.empty chromePlList
          (chromeKitty2, evictedChrome) = evictKitty maxChromeKittyResident usedChromeIids chromeKitty1
          chromeFree = foldMap kittyDeleteImage evictedChrome

      -- 4. Floating graphical popup (z = 2).
      (popupKitty1, popupUps, popupPlacedNow) <- case activePopup of
        Nothing -> do
          writeIORef (tdMenuBackdrop td) Nothing
          pure (popupKitty, mempty, Nothing)
        Just ((pr, pc, pwC, phC), pk) -> do
          t <- tick td
          let wPx = pwC * cw
              hPx = phC * ch
              pl  = Placement pr pc 0 0 0 0 wPx hPx (if isJust modal then 6 else popupZ)
          case M.lookup pk popupKitty of
            Just (iid, _) ->
              pure (M.insert pk (iid, t) popupKitty, mempty, Just (iid, pl))
            Nothing -> do
              mRgba <- renderPopupIO faces td pk
              case mRgba of
                Nothing -> pure (popupKitty, mempty, Nothing)
                Just rgba -> do
                  pay <- enc rgba wPx hPx
                  iid <- nextId (tdPopupNextId td) popupFirstId popupLastId
                  pure ( M.insert pk (iid, t) popupKitty
                       , kittyTransmit iid (wPx, hPx) pay
                       , Just (iid, pl) )
      let popupUnplace = case (popupPlaced, popupPlacedNow) of
            (Just (oldIid, _), Just (newIid, _)) | oldIid == newIid -> mempty
            (Just (oldIid, _), _) -> kittyDeletePlacement oldIid 1
            (Nothing, _) -> mempty
          popupMove = case popupPlacedNow of
            Just (iid, pl) | popupPlaced /= Just (iid, pl) -> emitPlace iid 1 pl
            _ -> mempty
          usedPopupIids = maybe IS.empty (IS.singleton . fst) popupPlacedNow
          -- A settings/browser card can fill most of the window. Retain
          -- at most two popup images while navigating these larger cards.
          limit = if isJust modal then 2 else maxPopupKittyResident
          (popupKitty2, evictedPopup) = evictKitty limit usedPopupIids popupKitty1
          popupFree = foldMap kittyDeleteImage evictedPopup

      let out = pre
             <> textUps <> textUnplace <> textMoves <> textFree
             <> chromeUps <> chromeUnplace <> chromeMoves <> chromeFree
             <> popupUps <> popupUnplace <> popupMove <> popupFree
          quiet = not wiped
               && null evictedText && null evictedChrome && null evictedPopup
               && M.size kitty1 == M.size kitty
               && M.size proseKitty1 == M.size proseKitty
               && M.size chromeKitty1 == M.size chromeKitty
               && M.size popupKitty1 == M.size popupKitty
               && placed == placedNow
               && chromePlaced == chromePlacedNow
               && popupPlaced == popupPlacedNow
          anyActive = not (M.null placedNow && M.null chromePlacedNow && isNothing popupPlacedNow)
      writeIORef (tdFontCache td)    $! fc1
      writeIORef (tdProseCache td)   $! pc1
      writeIORef (tdKitty td)        $! kitty1
      writeIORef (tdProseKitty td)   $! proseKitty1
      writeIORef (tdPlaced td)       $! placedNow
      writeIORef (tdChromeKitty td)  $! chromeKitty2
      writeIORef (tdChromePlaced td) $! chromePlacedNow
      writeIORef (tdPopupKitty td)   $! popupKitty2
      writeIORef (tdPopupPlaced td)  $! popupPlacedNow
      pure (if quiet then Nothing else Just out, anyActive, cursorCovered || isJust modal || (edFocus ed == FSearch && isJust (scrCursor scr)))

    _ | enabled && edGfxKitty ed && isJust (edCellPx ed) -> do
          -- Temporarily covered by a modal (dialog, QuickOpen, etc.): unplace
          -- active rows/chrome/popups while keeping images resident for
          -- zero-upload restore.
          writeIORef (tdMenuBackdrop td) Nothing
          let unT = mconcat [ kittyDeletePlacement iid pid | (iid, pid) <- M.keys placed ]
              unC = mconcat [ kittyDeletePlacement iid pid | (iid, pid) <- M.keys chromePlaced ]
              unP = maybe mempty (\(iid, _) -> kittyDeletePlacement iid 1) popupPlaced
              hadPlaced = not (M.null placed && M.null chromePlaced && isNothing popupPlaced)
          writeIORef (tdKitty td)        $! kitty
          writeIORef (tdProseKitty td)   $! proseKitty
          writeIORef (tdPlaced td)       M.empty
          writeIORef (tdChromeKitty td)  $! chromeKitty
          writeIORef (tdChromePlaced td) M.empty
          writeIORef (tdPopupKitty td)   $! popupKitty
          writeIORef (tdPopupPlaced td)  Nothing
          if hadPlaced || (wiped && hadAny0)
            then pure (Just (pre <> unT <> unC <> unP), False, False)
            else pure (Nothing, False, False)

      | otherwise -> do
          -- Left plain-text mode or Full Graphics Mode disabled: free
          -- everything on the terminal and drop all host caches to 0 bytes.
          let dropAll = foldMap (kittyDeleteImage . fst) (M.elems kitty)
                     <> foldMap (kittyDeleteImage . fst) (M.elems proseKitty)
                     <> foldMap (kittyDeleteImage . fst) (M.elems chromeKitty)
                     <> foldMap (kittyDeleteImage . fst) (M.elems popupKitty)
              hadAny = not (M.null kitty && M.null proseKitty && M.null chromeKitty && M.null popupKitty)
          writeIORef (tdKitty td)        M.empty
          writeIORef (tdProseKitty td)   M.empty
          writeIORef (tdPlaced td)       M.empty
          writeIORef (tdChromeKitty td)  M.empty
          writeIORef (tdChromePlaced td) M.empty
          writeIORef (tdPopupKitty td)   M.empty
          writeIORef (tdPopupPlaced td)  Nothing
          writeIORef (tdFontCache td)    emptyTextFaceCache
          writeIORef (tdProseCache td)   emptyProseGlyphCache
          writeIORef (tdFineCache td)    Nothing
          writeIORef (tdMenuBackdrop td) Nothing
          writeIORef (tdIcons td)        M.empty
          let empty = not (wiped && hadAny0) && not hadAny
          pure (if empty then Nothing else Just (pre <> dropAll), False, False)

-- Cell-rendered occluders that need horizontal source-rect clipping on the
-- text rows underneath (excludes popups already drawn graphically at z = 2).
cellOccluders :: Editor -> Bool -> Bool -> Bool -> [(Int, Int, Int, Int)]
cellOccluders ed ctxGfx dropGfx compGfx = ctxOcc ++ dropOcc ++ compOcc
  where
    (rows, cols) = edSize ed
    clip (y0, x0, w0, h0) =
      let r0 = max 0 y0; c0 = max 0 x0
          r1 = min rows (y0 + h0); c1 = min cols (x0 + w0)
      in [ (r0, c0, c1 - c0, r1 - r0) | r1 > r0 && c1 > c0 ]
    ctxOcc = case edCtxMenu ed of
      Just cm | not ctxGfx ->
        let (y0, x0, h, innerW) = ctxMenuGeom ed cm
        in clip (y0, x0, innerW + 2, h)
      _ -> []
    dropOcc
      | edFocus ed == FMenu && msOpen (edMenu ed) && not dropGfx =
          let (y0, x0, h, innerW) = dropdownGeom ed
          in clip (y0, x0, innerW + 2, h)
      | otherwise = []
    compOcc
      | edFocus ed == FEdit && not compGfx, Just cp <- edComplete ed =
          let (y, x, h, w) = completeGeom ed cp
          in clip (y, x, w, h)
      | otherwise = []

emitPlace :: Int -> Int -> Placement -> Builder
emitPlace iid pid pl =
  kittyPlaceAt iid pid (plRow pl, plCol pl) (plOx pl, plOy pl)
    (plSrcX pl, plSrcY pl, plSrcW pl, plSrcH pl) (plZ pl)

-- Render one ChromeKey using tdFineCache and a lazy mini-icon cache in tdIcons.
renderChromeIO :: TextFaceSet -> TextDrv -> ChromeKey -> IO (Maybe BS.ByteString)
renderChromeIO faces td ck = do
  icons0 <- readIORef (tdIcons td)
  let neededIcon = case ck of
        CkExpHdr s -> Just (IkFolder, max 8 (ehH s - 4))
        CkExpRow s -> Just (erIcon s, max 8 (erH s - 4))
        _          -> Nothing
  icons1 <- case neededIcon of
    Just k@(ik, sz) | M.notMember k icons0 -> do
      let !mbs = fmap imageRGBA (iconImage ik sz sz)
          !m'  = if M.size icons0 >= 64 then M.singleton k mbs else M.insert k mbs icons0
      writeIORef (tdIcons td) $! m'
      pure m'
    _ -> pure icons0
  fc0 <- readIORef (tdFineCache td)
  let getIcon ik sz = fromMaybe Nothing (M.lookup (ik, sz) icons1)
      (fc1, mbs) = renderChromeKey faces fc0 getIcon ck
  writeIORef (tdFineCache td) $! fc1
  pure mbs

-- Render one floating PopupKey (z = 2), reusing tdMenuBackdrop for menus so
-- hovering across menu items skips drop-shadow re-blurring.
renderPopupIO :: TextFaceSet -> TextDrv -> PopupKey -> IO (Maybe BS.ByteString)
renderPopupIO faces td pk = case pk of
  PkModal spec -> do
    fc <- readIORef (tdFineCache td)
    let (fc1,mbs) = renderModal faces fc spec
    writeIORef (tdFineCache td) $! fc1
    pure mbs
  PkComplete cs -> do
    fc0 <- readIORef (tdFineCache td)
    let (fc1, mbs) = renderCompletePopup fc0 cs
    writeIORef (tdFineCache td) $! fc1
    pure mbs
  PkMenu ms -> do
    let bk = menuBackdropKey ms
    cur <- readIORef (tdMenuBackdrop td)
    mb <- case cur of
      Just (k, bs) | k == bk -> pure (Just bs)
      _ -> case renderMenuBackdrop ms of
        Nothing -> pure Nothing
        Just bs -> do
          BS.length bs `seq` writeIORef (tdMenuBackdrop td) (Just (bk, bs))
          pure (Just bs)
    case mb of
      Nothing -> pure Nothing
      Just bd -> do
        fc0 <- readIORef (tdFineCache td)
        let (fc1, res) = renderMenuOverCached fc0 ms bd
        writeIORef (tdFineCache td) $! fc1
        pure res

whenWiped :: Bool -> TextDrv -> IO ()
whenWiped False _  = pure ()
whenWiped True  td = do
  writeIORef (tdFontCache td) emptyTextFaceCache
  writeIORef (tdProseCache td) emptyProseGlyphCache
  writeIORef (tdFineCache td) Nothing
  writeIORef (tdMenuBackdrop td) Nothing

tick :: TextDrv -> IO Int
tick td = atomicModifyIORef' (tdClock td) (\n -> let !n' = n + 1 in (n', n'))

nextId :: IORef Int -> Int -> Int -> IO Int
nextId ref lo hi = atomicModifyIORef' ref
  (\n -> (if n + 1 >= hi then lo else n + 1, n))

-- Evict oldest non-visible resident images when above @cap@.
evictKitty :: Ord k => Int -> IS.IntSet -> M.Map k (Int, Int)
           -> (M.Map k (Int, Int), [Int])
evictKitty cap used m
  | M.size m <= cap = (m, [])
  | otherwise =
      let dropN = M.size m - cap
          cands = sortOn (snd . snd) [ kv | kv@(_, (iid, _)) <- M.toList m, IS.notMember iid used ]
          gone  = take dropN cands
          m'    = foldl' (\acc (k, _) -> M.delete k acc) m gone
      in (m', map (fst . snd) gone)

-- Group once per viewport and resolve each marked buffer line once, even
-- when it wraps. Store only clipped columns and colours in the strip cache.
proseDiagnostics :: Editor -> Theme -> (Bool -> Color -> (Word8,Word8,Word8))
                 -> [ProseVisItem] -> ProseVisItem -> ProseStripKey -> ProseStripKey
proseDiagnostics ed th resolveC rows = decorate
  where
    byLine = M.mapWithKey prepare (visibleDiags ed (length rows))
    prepare li ds =
      let spans = diagOverFor th ds (getLine' li (edBuffer ed))
          gutter = resolveC True (styleFg (gutterStyleFor th ed ds li))
      in (gutter, foldr overlay IM.empty spans)
    -- diagOverFor puts errors first. Insert those last, restoring the
    -- previous colour at the exclusive end of each span.
    overlay (a,b,col) old
      | a >= b = old
      | otherwise =
          let !rgb = resolveC True col
              after = IM.lookupLE b old >>= snd
          in IM.insert a (Just rgb) (IM.insert b after
               (IM.union (fst (IM.split a old)) (snd (IM.split b old))))
    decorate it key = case M.lookup (pviLine it) byLine of
      Nothing -> key
      Just (gutter,marks) ->
        let start = pviColStart it
            end = pviColEnd it
            inside = fst (IM.split end (snd (IM.split start marks)))
            slice = case IM.lookupLE start marks of
              Just (_,Just rgb) | start < end -> IM.insert start (Just rgb) inside
              _ -> inside
            pal = pskPalette key
        in key { pskDiagnostics = slice
               , pskPalette = if pskLineNum key > 0 then pal { ppGutterFg = gutter } else pal }

-- | Compute the selection highlight slice @(startCol, endCol, extendToRightEdge)@
-- for one 'ProseVisItem' (unwrapped line or wrapped visual row).
proseRowSelection :: Maybe (Pos, Pos) -> ProseVisItem -> Maybe (Int, Int, Bool)
proseRowSelection Nothing _ = Nothing
proseRowSelection (Just (Pos sl sc, Pos el ec)) it
  | li < sl || li > el = Nothing
  | otherwise =
      let c0       = pviColStart it
          c1       = pviColEnd it
          isLast   = pviIsLastRow it
          lineSelS = if li == sl then sc else 0
          lineSelE = if li == el then ec else maxBound
          lineEol  = li < el
      in if lineSelS > c1 || (lineSelS == c1 && not (isLast && lineEol)) || lineSelE < c0
           then Nothing
           else
             let s'   = max c0 lineSelS
                 e'   = min c1 lineSelE
                 eol' = (lineSelE > c1) || (isLast && lineEol)
             in if s' < e' || eol'
                  then Just (s', e', eol')
                  else Nothing
  where
    li = pviLine it
