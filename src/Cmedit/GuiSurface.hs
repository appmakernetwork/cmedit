{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns #-}
-- | Direct pixel-surface compositor for the optional native GUI window backend
-- (plan 0049 Phase 3).
--
-- Shares "Cmedit.GlyphCache", "Cmedit.TextStrip", "Cmedit.ProseStrip",
-- "Cmedit.ChromeGfx", "Cmedit.FineFont", and "Cmedit.Icons" directly over a
-- single persistent @winW × winH × 4@ RGBA backbuffer with zero Kitty
-- base64/zlib encoding overhead.
--
-- Design invariants:
--
-- * __Incremental persistent backbuffer & dirty rectangles.__
--   'renderGuiSurfaceIO' retains one mutable RGBA backbuffer across frames
--   along with previous-frame strip/chrome/popup keys and bounded strip LRU
--   caches ('maxGuiTextStripCache' = 96, 'maxGuiChromeCache' = 96). Unchanged
--   frames skip all rasterisation and blitting and return @Nothing@ for the
--   dirty rectangle. Typing, cursor movement, smooth scrolling, and menu hover
--   only rasterise genuinely new strips, blit opaque strips via C @memcpy@
--   ('blitOpaqueSubRgba'), cleanly restore any exposed popup backdrop without
--   double-blending shadows, and return the tight bounding dirty rectangle
--   @(dx, dy, dw, dh)@ for partial-rect presentation.
-- * __Pure offscreen testing API.__ 'renderGuiSurface' wraps
--   'renderGuiSurfaceIO' with an independent 'BS.copy' snapshot so pure tests
--   can hold and compare multiple frames simultaneously with zero aliasing.
-- * __100% view & dialog coverage.__ Plain-text views composite 'ProseStrip'
--   (when Prose View is on: mixed-size headings, proportional word-wrap,
--   horizontal pan, live-preview syntax hiding, fallback faces) or 'TextStrip'
--   (monospace + zoom + smooth scroll) plus 'ChromeGfx' UI chrome and floating
--   popups. Folder tiles and previews, workspace search rows and modal
--   cards use dedicated graphical layers. Other views retain the full
--   'Screen' grid as a backing surface.
module Cmedit.GuiSurface
  ( GuiSurfaceState(..)
  , emptyGuiSurfaceState
  , invalidateGuiSurface
  , maxGuiSurfacePixels
  , maxGuiTextStripCache
  , maxGuiChromeCache
  , renderGuiSurface
  , renderGuiSurfaceIO, renderGuiWithRaster, GuiRaster(..), RasterKey(..)
  , guiEventToKey
  ) where

import Control.Monad (forM_, when)
import Data.Bits ((.&.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import Data.Char (chr, toLower)
import Data.Foldable (toList)
import Data.List (foldl', sortOn)
import qualified Data.IntMap.Strict as IM
import qualified Data.Map.Strict as M
import Data.Maybe (catMaybes, fromMaybe, isJust)
import Data.Word (Word8)
import Foreign.ForeignPtr (ForeignPtr, withForeignPtr)
import System.IO.Unsafe (unsafePerformIO)

import Cmedit.ChromeGfx
  ( Modal, ModalSpec, modalFrame, renderModal, ChromeKey(..), CompletePopupSpec(..), ExplorerHdrSpec(..), ExplorerRowSpec(..)
  , buildCompleteSpec, buildDropdownMenuSpec, buildExplorerSpecs, buildPanelSpecs
  , buildHScrollSpec, buildHintBarSpec, buildMenuBarSpec, buildStatusBarSpec
  , buildTextCtxMenuSpec, buildVScrollSpec, renderChromeKey
  , renderCompletePopup, renderTools )
import Cmedit.Image (imgW, imgH, scaleRGBA)
import Cmedit.PageStrip (Piece, TileKey, HlRect)
import Cmedit.ImageEdit
  ( AnnoPrefs, AnnoDoc(..), displayItems, annoItemsKey, annosCmds, compositeBS
  , hasDraftLayerFor, hoverLayerCmdGroups, cropView, fontOf, renderLayers, staticDraftLayerCmds, textCaretCmds )
import Cmedit.DirOverlay (DirDrv, FolderPixels, nativeFolder, newDirDrv, ctxMenuSpec, termRGB)
import Cmedit.Editor
  ( Editor(..), Focus(..), Layout(..), ProseVisItem(..), TextGfxGeom(..)
  , ImageDoc(..), chromeOverlayActive, imageOverlayActive, pictureSample, pictureBox
  , computeLayout, getSelection, proseHideSyntaxFor, proseMetricsFor
  , proseViewportItems, resolvedTheme, textGfxGeom, textOverlayActive, toolsBox )
import Cmedit.FineFont
  ( FineCache, MenuBackdropKey, MenuSpec(..), menuBackdropKey
  , renderMenuBackdrop, renderMenuOverCached )
import Cmedit.GlyphCache
  ( blitOpaqueSubRgba, blitRgbaClipped, fillRGBA, fillRectRGBA, fitsPixelCap )
import Cmedit.GuiPlatform (GuiRawEvent(..))
import Cmedit.Icons (IconKind(..), iconImage)
import Cmedit.ProseStrip
  ( ProseGlyphCache, ProseMetrics(..), ProseStripKey(..), buildProseStripKeyWith
  , emptyProseGlyphCache, isMarkdownPath, maxProseFallbacks, renderProseStripWith )
import Cmedit.Render (Screen(..), Theme(..), isDarkTheme, renderGfxTextRows, themeFor)
import Cmedit.TextBuffer (getLine')
import Cmedit.TextOverlay (prosePaletteFor, proseRowSelection, proseDiagnostics)
import Cmedit.TextStrip
  ( RowStripKey(..), StripCursor(..), TextFaceCache, TextFaceSet(..)
  , buildSurfaceRowStripKey, buildRowStripKeySlice, emptyTextFaceCache
  , renderRowStrip, textMetrics )
import Cmedit.Types
  ( Dir(..), Key(..), Mods(..), MouseButton(..), MouseEvent(..), Pos(..), Style(..) )
import Cmedit.VecView (VecKey, imageRGBA)

-- | Safety cap on a single native GUI framebuffer (up to 4K 4096 × 2160).
maxGuiSurfacePixels :: Int
maxGuiSurfacePixels = 4096 * 2160

-- | Maximum cached opaque text/prose RGBA strips retained in 'GuiSurfaceState'
-- (makes smooth scrolling and popup backdrop restoration pure @memcpy@).
maxGuiTextStripCache :: Int
maxGuiTextStripCache = 96

-- | Maximum cached opaque chrome RGBA pieces retained in 'GuiSurfaceState'.
maxGuiChromeCache :: Int
maxGuiChromeCache = 96

type GuiRect = (Int, Int, Int, Int)  -- (x, y, w, h)

-- Keep one viewport-sized, opaque backing picture. The source bytes are
-- lazy so a warm frame never rescales or walks the picture. Only the
-- detached cache key and composited bytes survive the frame.
data RasterKey
  = Bitmap !Int !Int !Int !GuiRect !(Int,Int) !Bool
  | Vector !VecKey ![HlRect]
  | Pages !Int !Int ![Piece] ![TileKey] ![HlRect]
  deriving (Eq)

data GuiRaster = GuiRaster !RasterKey !GuiRect BS.ByteString

rasterId :: GuiRaster -> (RasterKey,GuiRect)
rasterId (GuiRaster k r _) = (k,r)

bitmapRaster :: Editor -> Maybe GuiRaster
bitmapRaster ed = do
  doc <- edImage ed
  if not (imageOverlayActive ed) || isJust (idVec doc) then Nothing else do
    let ((bx,by,bw,bh),crop) = pictureBox ed doc
        rect@(_,_,w,h) = (round bx,round by,round bw,round bh)
        ad = idAnno doc
        font = fontOf (edAnnoFont ed)
        key = Bitmap (idEpoch doc) (idDen doc) (idFrame doc) crop (annoItemsKey ad) (isJust font)
        (img,sample) = pictureSample doc crop
        base = scaleRGBA img sample w h
        items = toList (displayItems ad)
        tiles = fst (renderLayers (cropView crop w h) w h (annosCmds font items))
    pure (GuiRaster key rect (if null items then base else compositeBS w h base tiles))

-- Rasterise the live drawing above the cached picture and below the tools.
data CaptionTile = CaptionTile !GuiRect !BS.ByteString
data Caption = Caption !((Int,Int,Int),GuiRect,GuiRect) !Bool ![CaptionTile] ![CaptionTile]

captionTiles :: Maybe Caption -> [CaptionTile]
captionTiles Nothing = []
captionTiles (Just (Caption _ hidden body caret)) = if hidden then body else body ++ caret

imageCaption :: Editor -> Maybe Caption -> Maybe Caption
imageCaption ed old = do
  doc <- edImage ed
  let draft = idAnno doc
  if imageOverlayActive ed && adOn draft && hasDraftLayerFor (edAnnoPrefs ed) draft
    then Just () else Nothing
  let token = (idEpoch doc, adGen draft, if isJust (adDraft draft) then 0 else adHoverGen draft)
  let ((bx,by,bw,bh),crop@(_,_,srcW,_)) = pictureBox ed doc
      (x,y,w,h) = (round bx,round by,round bw,round bh)
      key = (token,(x,y,w,h),crop)
      ad = idAnno doc
      hidden = adCaretHidden ad
      font = fontOf (edAnnoFont ed)
      p = edAnnoPrefs ed
      scale = bw / fromIntegral (max 1 srcW)
      tiles cmds = [CaptionTile (x+dx,y+dy,imgW im,imgH im) (imageRGBA im)
                   | (dx,dy,im) <- fst (renderLayers (cropView crop w h) w h cmds)]
  case old of
    Just (Caption prev _ body caret) | key == prev -> Just (Caption key hidden body caret)
    _ | fitsPixelCap maxGuiSurfacePixels w h ->
          let body = tiles (staticDraftLayerCmds font p scale (adSrc ad) ad)
                     ++ concatMap tiles (hoverLayerCmdGroups p (idDen doc) scale (adSrc ad) ad)
              caret = tiles (textCaretCmds font p scale ad)
              forceTiles = foldl' (\() t -> t `seq` ()) ()
          in forceTiles body `seq` forceTiles caret `seq` Just (Caption key hidden body caret)
      | otherwise -> Nothing

data GuiTextKey
  = GtkMono  !RowStripKey
  | GtkProse !ProseStripKey
  deriving (Eq, Ord)

data GuiPopupKey
  = GpkMenu     !MenuSpec
  | GpkComplete !CompletePopupSpec
  | GpkModal !ModalSpec
  | GpkTools !Int !Int !AnnoPrefs
  deriving (Eq)

-- | Bounded host-side glyph/chrome/backdrop caches plus persistent RGBA
-- backbuffer and previous-frame placement diff state for the native GUI
-- surface compositor.
data GuiSurfaceState = GuiSurfaceState
  { gsFontCache    :: !TextFaceCache
  , gsProseCache   :: !ProseGlyphCache
  , gsFineCache    :: !(Maybe FineCache)
  , gsMenuBackdrop :: !(Maybe (MenuBackdropKey, BS.ByteString))
  , gsIcons        :: !(M.Map (IconKind, Int) (Maybe BS.ByteString))
  , gsBackbuf      :: !(Maybe (Int, Int, ForeignPtr Word8))
  , gsBackBg       :: !(Maybe (Word8, Word8, Word8))
  , gsPrevMode     :: !Int
  , gsPrevText     :: !(M.Map GuiRect (GuiTextKey, Int, Int, Int))
  , gsPrevChrome   :: !(M.Map GuiRect ChromeKey)
  , gsFolder       :: !FolderPixels
  , gsPicture      :: !(Maybe GuiRaster)
  , gsCaption      :: !(Maybe Caption)
  , gsPrevPopup    :: !(Maybe (GuiRect, GuiPopupKey))
  , gsTextLru      :: !(M.Map GuiTextKey (Int, Int, BS.ByteString))  -- (stamp, srcW, rgba)
  , gsChromeLru    :: !(M.Map ChromeKey (Int, BS.ByteString))        -- (stamp, rgba)
  , gsLruTick      :: !Int
  }

emptyGuiSurfaceState :: GuiSurfaceState
emptyGuiSurfaceState = GuiSurfaceState
  { gsFontCache    = emptyTextFaceCache
  , gsProseCache   = emptyProseGlyphCache
  , gsFineCache    = Nothing
  , gsMenuBackdrop = Nothing
  , gsIcons        = M.empty
  , gsBackbuf      = Nothing
  , gsBackBg       = Nothing
  , gsPrevMode     = -1
  , gsPrevText     = M.empty
  , gsPrevChrome   = M.empty
  , gsFolder       = M.empty
  , gsPicture      = Nothing
  , gsCaption      = Nothing
  , gsPrevPopup    = Nothing
  , gsTextLru      = M.empty
  , gsChromeLru    = M.empty
  , gsLruTick      = 0
  }

-- | Force a full backbuffer repaint on the next frame while keeping glyph,
-- strip, chrome, and backdrop caches warm.
invalidateGuiSurface :: GuiSurfaceState -> GuiSurfaceState
invalidateGuiSurface gs = gs
  { gsBackBg     = Nothing
  , gsPrevMode   = -1
  , gsPrevText   = M.empty
  , gsPrevChrome = M.empty
  , gsFolder     = M.empty
  , gsPicture    = Nothing
  , gsCaption    = Nothing
  , gsPrevPopup  = Nothing
  }

rectsIntersect :: GuiRect -> GuiRect -> Bool
rectsIntersect (x1, y1, w1, h1) (x2, y2, w2, h2) =
  w1 > 0 && h1 > 0 && w2 > 0 && h2 > 0
    && x1 < x2 + w2 && x2 < x1 + w1
    && y1 < y2 + h2 && y2 < y1 + h1
{-# INLINE rectsIntersect #-}

unionDirty :: Maybe GuiRect -> GuiRect -> Maybe GuiRect
unionDirty acc r@(_, _, rw, rh)
  | rw <= 0 || rh <= 0 = acc
  | otherwise = case acc of
      Nothing -> Just r
      Just (ax, ay, aw, ah) ->
        let !x0 = min ax rx
            !y0 = min ay ry
            !x1 = max (ax + aw) (rx + rw)
            !y1 = max (ay + ah) (ry + rh)
        in Just (x0, y0, x1 - x0, y1 - y0)
  where
    (rx, ry, _, _) = r
{-# INLINE unionDirty #-}

clampDirty :: Int -> Int -> Maybe GuiRect -> Maybe GuiRect
clampDirty _ _ Nothing = Nothing
clampDirty !winW !winH (Just (x, y, w, h)) =
  let !x0 = max 0 x
      !y0 = max 0 y
      !x1 = min winW (x + w)
      !y1 = min winH (y + h)
      !dw = x1 - x0
      !dh = y1 - y0
  in if dw > 0 && dh > 0 then Just (x0, y0, dw, dh) else Nothing

evictTextLru :: M.Map GuiTextKey (Int, Int, BS.ByteString) -> M.Map GuiTextKey (Int, Int, BS.ByteString)
evictTextLru m
  | M.size m <= maxGuiTextStripCache = m
  | otherwise =
      let ordered = sortOn (\(_, (st, _, _)) -> st) (M.toList m)
          dropN   = M.size m - maxGuiTextStripCache
      in foldl' (\acc (k, _) -> M.delete k acc) m (take dropN ordered)

evictChromeLru :: M.Map ChromeKey (Int, BS.ByteString) -> M.Map ChromeKey (Int, BS.ByteString)
evictChromeLru m
  | M.size m <= maxGuiChromeCache = m
  | otherwise =
      let ordered = sortOn (\(_, (st, _)) -> st) (M.toList m)
          dropN   = M.size m - maxGuiChromeCache
      in foldl' (\acc (k, _) -> M.delete k acc) m (take dropN ordered)

-- | Pure offscreen wrapper over 'renderGuiSurfaceIO': composites one complete
-- @winW × winH@ RGBA frame and returns an independent copy of the pixel bytes
-- so callers/tests can retain and compare multiple frames without aliasing.
renderGuiSurface
  :: GuiSurfaceState
  -> TextFaceSet
  -> Editor
  -> Screen
  -> (Word8, Word8, Word8)   -- ^ Cursor RGB colour.
  -> (Int, Int)              -- ^ Window size @(winW, winH)@ in pixels.
  -> (GuiSurfaceState, BS.ByteString)
renderGuiSurface gs0 faces ed scr curRgb winPx = unsafePerformIO $ do
  (gs1, frame, _) <- renderGuiSurfaceIO gs0 faces ed scr curRgb winPx
  let !snap = BS.copy frame
  pure (gs1, snap)

-- | Incremental zero-copy GUI surface compositor.
--
-- Mutates the persistent RGBA backbuffer in @gs0@ in place for only the
-- strips/chrome/popups that changed since the previous frame, returning:
--
-- * the updated 'GuiSurfaceState',
-- * a zero-copy 'BS.ByteString' view of the @winW × winH × 4@ RGBA backbuffer
--   (valid until the next 'renderGuiSurfaceIO' call on the returned state), and
-- * @Just (dx, dy, dw, dh)@ giving the tight dirty rectangle to present, or
--   @Nothing@ when the frame is pixel-identical to the previous frame.
renderGuiSurfaceIO
  :: GuiSurfaceState
  -> TextFaceSet
  -> Editor
  -> Screen
  -> (Word8, Word8, Word8)   -- ^ Cursor RGB colour.
  -> (Int, Int)              -- ^ Window size @(winW, winH)@ in pixels.
  -> IO (GuiSurfaceState, BS.ByteString, Maybe (Int, Int, Int, Int))
renderGuiSurfaceIO gs faces ed scr = renderGuiWithRaster Nothing Nothing gs faces (modalFrame (Just faces) ed scr)

-- Vector and page rasters come from the driver's existing background jobs.
renderGuiWithRaster :: Maybe DirDrv -> Maybe GuiRaster -> GuiSurfaceState -> TextFaceSet -> (Editor,Screen,Maybe Modal)
                    -> (Word8, Word8, Word8) -> (Int, Int)
                    -> IO (GuiSurfaceState, BS.ByteString, Maybe GuiRect)
renderGuiWithRaster mDir supplied gs0 faces (ed,scr,modal) curRgb (!winW, !winH)
  | not (fitsPixelCap maxGuiSurfacePixels winW winH) =
      pure (gs0, BS.empty, Nothing)
  | otherwise = do
      folder <- case edDirView ed of
        Nothing -> pure M.empty
        Just _ -> do
          dd <- maybe newDirDrv pure mDir
          nativeFolder dd ed (gsFolder gs0)
      let tn       = resolvedTheme ed
          th       = themeFor tn
          dark     = isDarkTheme tn
          pal      = IM.empty
          termBg   = Just (if dark then (24, 26, 32) else (246, 246, 248))
          resolveC = termRGB dark pal termBg
          bgCol    = resolveC False (styleBg (thText th))
          (cw, ch) = fromMaybe (10, 20) (edCellPx ed)
          lo       = computeLayout ed
          isBar    = not (edOverwrite ed)
          fullTm   = textMetrics (tfsReg faces) cw ch
          scrRows  = scrH scr
          scrCols  = scrW scr
          mScrCur  = scrCursor scr
          fbs      = take maxProseFallbacks (tfsFallbacks faces)
          fbIds    = map fst fbs

          -- Helper to resolve/cache mini explorer icons.
          ensureIcons ks im0 = foldl' addIcon im0 ks
            where
              addIcon im k = case k of
                CkExpHdr s -> ins (IkFolder, max 8 (ehH s - 4)) im
                CkExpRow s -> ins (erIcon s, max 8 (erH s - 4)) im
                _          -> im
              ins key im
                | M.member key im = im
                | otherwise =
                    let (ik, sz) = key
                        mImg = imageRGBA <$> iconImage ik sz sz
                    in M.insert key mImg (if M.size im >= 64 then M.empty else im)

          -- 1. Build lightweight content-addressed keys & destination rects for
          --    text/prose strips (NO rasterisation yet!).
          (curMode, activeTm, curTextEntries) = case (textOverlayActive ed, textGfxGeom ed) of
            (True, Just g) ->
              let vpLeft = tggVpLeftPx g
                  vpTop  = tggVpTopPx g
                  vpW    = tggVpWPx g
                  vpH    = tggVpHPx g
                  gCw    = tggCw g
                  gCh    = tggCh g
                  spx    = max 0 (min (gCh - 1) (edScrollPx ed))
              in case proseMetricsFor ed of
                   Just pm ->
                     let ppal    = prosePaletteFor th resolveC
                         buf     = edBuffer ed
                         isMd    = isMarkdownPath (edPath ed)
                         mSel    = getSelection ed
                         Pos curL curC = edCursor ed
                         showCur = not (isJust modal) && edFocus ed == FEdit
                         scrollX = if edWordWrap ed then 0 else max 0 (edLeft ed) * gCw
                         vitems  = proseViewportItems ed pm
                         decorate = proseDiagnostics ed th resolveC vitems
                         mkEntry it =
                           let li      = pviLine it
                               ln      = getLine' li buf
                               lnum    = if loGutter lo > 0 && pviWrapIdx it <= 0 then li + 1 else 0
                               mC      = if showCur && li == curL
                                           && curC >= pviColStart it
                                           && (curC < pviColEnd it || pviIsLastRow it)
                                           then Just (StripCursor curC curRgb isBar)
                                           else Nothing
                               relY    = pviRelY it
                               lh      = pviHeight it
                               clipTop = max 0 (-relY)
                               visTop  = max 0 relY
                               visBot  = min vpH (relY + lh)
                               visH    = visBot - visTop
                               bw      = min (pmStripW pm) vpW
                               hideSyn = proseHideSyntaxFor ed li
                           in if visH <= 0 || bw <= 0
                                then Nothing
                                else case buildProseStripKeyWith pm ppal lnum (li == curL) isMd (pviInFence it)
                                           hideSyn scrollX (pviWrapIdx it) (pviIsLastRow it) fbIds
                                           ln (proseRowSelection mSel it) mC of
                                       Nothing -> Nothing
                                       Just k  -> Just ((vpLeft, vpTop + visTop, bw, visH), (GtkProse (decorate it k), 0, clipTop, pmStripW pm))
                     in (2, fullTm, catMaybes (map mkEntry vitems))
                   Nothing ->
                     let tm = textMetrics (tfsReg faces) gCw gCh
                         stripCols = tggStripCols g
                         stripWPx  = stripCols * gCw
                         (gfxRows, mGfxCur) = renderGfxTextRows th ed lo (tggDrawRows g) stripCols (loGutter lo)
                         mkEntry (k, rArr) =
                           let relY    = k * gCh - spx
                               clipTop = max 0 (-relY)
                               visTop  = max 0 relY
                               visBot  = min vpH (relY + gCh)
                               visH    = visBot - visTop
                               bw      = min stripWPx vpW
                               mC = case if isJust modal then Nothing else mGfxCur of
                                 Just (cr, cc) | cr == k && cc >= 0 && cc < stripCols ->
                                   Just (StripCursor cc curRgb isBar)
                                 _ -> Nothing
                           in if visH <= 0 || bw <= 0
                                then Nothing
                                else case buildRowStripKeySlice faces tm resolveC rArr stripCols mC of
                                       Nothing  -> Nothing
                                       Just key -> Just ((vpLeft, vpTop + visTop, bw, visH), (GtkMono key, 0, clipTop, stripWPx))
                     in (1, tm, catMaybes (map mkEntry (zip [0 ..] gfxRows)))
            _ ->
              let mkEntry r =
                    let mC = case mScrCur of
                          Just (cr, cc) | cr == r && cc >= 0 && cc < scrCols ->
                            Just (StripCursor cc curRgb isBar)
                          _ -> Nothing
                        sw = scrCols * cw
                        bw = min sw winW
                        bh = min ch (winH - r * ch)
                    in if bw <= 0 || bh <= 0
                         then Nothing
                         else case buildSurfaceRowStripKey faces fullTm resolveC (scrCells scr) scrCols r 0 scrCols mC of
                                Nothing  -> Nothing
                                Just key -> Just ((0, r * ch, bw, bh), (GtkMono key, 0, 0, sw))
              in (0, fullTm, catMaybes (map mkEntry [0 .. scrRows - 1]))

          -- 2. Build chrome keys & destination rects (NO rasterisation yet!).
          chromeSpecs = if chromeOverlayActive ed
            then catMaybes
                   [ buildMenuBarSpec ed lo (cw, ch) pal termBg
                   , buildStatusBarSpec ed lo (cw, ch) pal termBg
                   , buildHintBarSpec ed lo (cw, ch) pal termBg
                   , buildVScrollSpec ed lo (cw, ch) pal termBg
                   , buildHScrollSpec ed lo (cw, ch) pal termBg
                   ]
                 ++ buildExplorerSpecs ed lo (cw, ch) pal termBg
                 ++ buildPanelSpecs faces ed scr (cw,ch) pal termBg
            else []
          curChromeEntries =
            [ ((c0 * cw, r0 * ch, wC * cw, hC * ch), ck)
            | ((r0, c0, wC, hC), ck) <- chromeSpecs
            , wC > 0 && hC > 0 ]

          -- 3. Build floating z = 2 popup key & destination rect (NO rasterisation yet!).
          curPopupEntry = case modal of
            Just ((r,c,w,h),spec) -> Just ((c*cw,r*ch,w*cw,h*ch),GpkModal spec)
            Nothing -> normalPopup
          normalPopup = if isJust (toolsBox ed) || not (chromeOverlayActive ed)
            then do
              (r,c,w,h) <- toolsBox ed
              pure ((c*cw,r*ch,w*cw,h*ch), GpkTools w h (edAnnoPrefs ed))
            else
              let mCtx = case ctxMenuSpec ed True pal termBg of
                    Just spec -> Just spec
                    Nothing -> buildTextCtxMenuSpec ed (cw, ch) pal termBg
                  mDrop = buildDropdownMenuSpec ed (cw, ch) pal termBg
                  mComp = buildCompleteSpec ed (cw, ch) pal termBg
              in case mCtx of
                   Just ((r0, c0, wC, hC), ms) -> Just ((c0 * cw, r0 * ch, wC * cw, hC * ch), GpkMenu ms)
                   Nothing -> case mDrop of
                     Just ((r0, c0, wC, hC), ms) -> Just ((c0 * cw, r0 * ch, wC * cw, hC * ch), GpkMenu ms)
                     Nothing -> case mComp of
                       Just ((r0, c0, wC, hC), cs) -> Just ((c0 * cw, r0 * ch, wC * cw, hC * ch), GpkComplete cs)
                       Nothing -> Nothing

      -- 4. Reuse or allocate persistent RGBA backbuffer.
      (fp, resized) <- case gsBackbuf gs0 of
        Just (bw, bh, oldFp) | bw == winW && bh == winH -> pure (oldFp, False)
        _ -> do
          newFp <- BI.mallocByteString (winW * winH * 4)
          pure (newFp, True)

      let source = case supplied of
            Just raster -> Just raster
            Nothing -> bitmapRaster ed
          prevPic = gsPicture gs0
      picture <- case source of
        Just (GuiRaster key rect@(_,_,w,h) rgba)
          | fmap rasterId prevPic == Just (key,rect), gsBackBg gs0 == Just bgCol -> pure prevPic
          | fitsPixelCap maxGuiSurfacePixels w h -> do
              opaque <- BI.create (4*w*h) $ \dst -> do
                fillRGBA dst w h (Just bgCol)
                blitRgbaClipped dst w h 0 0 w h rgba
              pure (Just (GuiRaster key rect opaque))
        _ -> pure Nothing
      let pictureChanged = fmap rasterId picture /= fmap rasterId prevPic
          pictureDamage = [r | pictureChanged, Just (GuiRaster _ r _) <- [prevPic,picture]]
          !fullRepaint = resized || gsBackBg gs0 /= Just bgCol || gsPrevMode gs0 /= curMode
          !curTextMap   = M.fromList curTextEntries
          !curChromeMap = M.fromList curChromeEntries
          !prevTextMap  = gsPrevText gs0
          !prevChromeMap = gsPrevChrome gs0
          !prevPopup    = gsPrevPopup gs0
          !popupChanged = prevPopup /= curPopupEntry
          previous = gsCaption gs0
          caption = imageCaption ed previous
          -- Alpha-blend once, after restoring all covered strips. Also
          -- handle an exposed popup or changed background under the text.
          repaintCaption = case (previous,caption) of
            (Nothing,Nothing) -> False
            (Just (Caption k v _ _),Just (Caption k' v' _ _)) ->
              fullRepaint || pictureChanged || k /= k' || v /= v' || popupChanged || curTextMap /= prevTextMap
            _ -> True
          captionDamage = [rect | layer <- [previous,caption], repaintCaption, not fullRepaint,
                                  CaptionTile rect _ <- captionTiles layer]

          -- Rectangles where previously painted content disappeared or moved.
          vacatedText   = if fullRepaint then [] else [ r | r <- M.keys prevTextMap,   not (M.member r curTextMap) ]
          vacatedChrome = if fullRepaint then [] else [ r | r <- M.keys prevChromeMap, not (M.member r curChromeMap) ]
          vacatedPopup  = case (fullRepaint, popupChanged, prevPopup) of
                            (False, True, Just (r, _)) -> [r]
                            _                          -> []
          -- A thumbnail can arrive without changing a single backing cell.
          -- Always restore those rows before alpha-blending their tiles.
          folderDamage =
            [ (c*cw,r*ch,w*cw,h*ch)
            | not fullRepaint
            , (a,b) <- [(folder,gsFolder gs0),(gsFolder gs0,folder)]
            , (box@(r,c,w,h),(k,_)) <- M.toList a, fmap fst (M.lookup box b) /= Just k ]
          exposed0      = folderDamage ++ pictureDamage ++ captionDamage ++ vacatedPopup ++ vacatedText ++ vacatedChrome

          -- First pass: find changed text & chrome rects (excluding popup restore).
          changedText0   = [ r | (r, sl) <- curTextEntries,   fullRepaint || M.lookup r prevTextMap   /= Just sl || any (rectsIntersect r) exposed0 ]
          changedChrome0 = [ r | (r, ck) <- curChromeEntries, fullRepaint || M.lookup r prevChromeMap /= Just ck || any (rectsIntersect r) exposed0 || any (rectsIntersect r) changedText0 ]

          -- Does the active alpha-blended popup need repainting? If so, include
          -- its rect in restoreRects so every underlying strip/chrome is cleanly
          -- repainted once BEFORE alpha-blending the popup (zero double-shadow!).
          needsPopupPaint = case curPopupEntry of
            Nothing -> False
            Just (pRect, _) ->
              fullRepaint || popupChanged
                || any (rectsIntersect pRect) exposed0
                || any (rectsIntersect pRect) changedText0
                || any (rectsIntersect pRect) changedChrome0

          restoreRects = case (fullRepaint, needsPopupPaint, curPopupEntry) of
            (False, True, Just (pRect, _)) -> pRect : exposed0
            (False, _, _)                  -> exposed0
            (True, _, _)                   -> []

          textToPaint =
            [ e
            | e@(r, sl) <- curTextEntries
            , fullRepaint || M.lookup r prevTextMap /= Just sl || any (rectsIntersect r) restoreRects ]

          paintedTextRects = map fst textToPaint

          chromeToPaint =
            [ e
            | e@(r, ck) <- curChromeEntries
            , fullRepaint
                || M.lookup r prevChromeMap /= Just ck
                || any (rectsIntersect r) restoreRects
                || any (rectsIntersect r) paintedTextRects ]

          paintedChromeRects = map fst chromeToPaint

      -- Fast exit when 100% unchanged!
      if not fullRepaint && null restoreRects && null textToPaint && null chromeToPaint && not needsPopupPaint
        then
          let !frame = BI.fromForeignPtr0 fp (winW * winH * 4)
          in pure (gs0 { gsBackbuf = Just (winW, winH, fp), gsCaption = caption }, frame, Nothing)
        else do
          -- 5. Resolve/rasterise ONLY the strips, chrome pieces, and popup to paint.
          let resolveText (!fc, !pc, !tlru, !tick, acc) (r, (tk, sx, sy, srcW)) =
                let !tick' = tick + 1
                in case M.lookup tk tlru of
                     Just (_, sw, rgba) ->
                       (fc, pc, M.insert tk (tick', sw, rgba) tlru, tick', (r, sx, sy, sw, rgba) : acc)
                     Nothing -> case tk of
                       GtkMono rk ->
                         let (!fc', !rgba) = renderRowStrip faces activeTm fc rk
                         in (fc', pc, M.insert tk (tick', srcW, rgba) tlru, tick', (r, sx, sy, srcW, rgba) : acc)
                       GtkProse pk ->
                         let (!pc', !rgba) = renderProseStripWith fbs pc pk
                         in (fc, pc', M.insert tk (tick', srcW, rgba) tlru, tick', (r, sx, sy, srcW, rgba) : acc)

              (!fc1, !pc1, !tlru0, !tick1, textDrawsRev) =
                foldl' resolveText (gsFontCache gs0, gsProseCache gs0, gsTextLru gs0, gsLruTick gs0, []) textToPaint
              !tlru1 = evictTextLru tlru0
              textDraws = reverse textDrawsRev

              icons1 = ensureIcons (map snd chromeToPaint) (gsIcons gs0)
              getIcon ik sz = fromMaybe Nothing (M.lookup (ik, sz) icons1)

              resolveChrome (!mfc, !clru, !tick, acc) (r, ck) =
                let !tick' = tick + 1
                in case M.lookup ck clru of
                     Just (_, rgba) ->
                       (mfc, M.insert ck (tick', rgba) clru, tick', (r, rgba) : acc)
                     Nothing ->
                       let (!mfc', mRgba) = renderChromeKey faces mfc getIcon ck
                       in case mRgba of
                            Nothing   -> (mfc', clru, tick', acc)
                            Just rgba -> (mfc', M.insert ck (tick', rgba) clru, tick', (r, rgba) : acc)

              (!fine1, !clru0, !tick2, chromeDrawsRev) =
                foldl' resolveChrome (gsFineCache gs0, gsChromeLru gs0, tick1, []) chromeToPaint
              !clru1 = evictChromeLru clru0
              chromeDraws = reverse chromeDrawsRev

              (!fine2, !bd1, popupDraw) = case (needsPopupPaint, curPopupEntry) of
                (True, Just (pRect, GpkModal spec)) ->
                  let (!mfc', mRgba) = renderModal faces fine1 spec
                  in (mfc', gsMenuBackdrop gs0, fmap (pRect,) mRgba)
                (True, Just (pRect, GpkMenu ms)) ->
                  renderMenuPop fine1 (gsMenuBackdrop gs0) pRect ms
                (True, Just (pRect, GpkTools cols rows prefs)) ->
                  (fine1, gsMenuBackdrop gs0, fmap (pRect,) (renderTools cols rows cw ch prefs))
                (True, Just (pRect, GpkComplete cs)) ->
                  let (!mfc', mRgba) = renderCompletePopup fine1 cs
                  in (mfc', gsMenuBackdrop gs0, fmap (\bs -> (pRect, bs)) mRgba)
                _ -> (fine1, gsMenuBackdrop gs0, Nothing)

          -- 6. Mutate persistent backbuffer in place: opaque strips use memcpy!
          withForeignPtr fp $ \dst -> do
            if fullRepaint
              then fillRGBA dst winW winH (Just bgCol)
              else forM_ restoreRects $ \(rx, ry, rw, rh) ->
                     fillRectRGBA dst winW winH rx ry rw rh bgCol
            forM_ textDraws $ \((dx, dy, bw, bh), sx, sy, sw, rgba) ->
              blitOpaqueSubRgba dst winW winH dx dy sx sy bw bh sw rgba
            -- Restore only the part overwritten by dirty rows (including
            -- a cursor blink) or exposed by a popup moving out of the way.
            forM_ picture $ \(GuiRaster _ rect@(x,y,w,h) rgba) ->
              forM_ (if fullRepaint || pictureChanged then [rect] else paintedTextRects ++ restoreRects) $
                \(rx,ry,rw,rh) -> do
                  let u = max x rx; v = max y ry
                      bw = min (x+w) (rx+rw) - u
                      bh = min (y+h) (ry+rh) - v
                  when (bw > 0 && bh > 0) $
                    blitOpaqueSubRgba dst winW winH u v (u-x) (v-y) bw bh w rgba
            -- The grid uses full-width cell strips. Blend only the rows
            -- actually restored, never over a previous translucent label.
            let rowsPainted = IM.fromList [(y,()) | (_,y,_,_) <- paintedTextRects]
            forM_ (M.toList folder) $ \((r,c,w,h),(_,bytes)) -> do
              let pitch = w*cw*ch*4
              forM_ [0..h-1] $ \i -> do
                let y = (r+i)*ch
                when (fullRepaint || IM.member y rowsPainted) $
                  blitRgbaClipped dst winW winH (c*cw) y (w*cw) ch (BS.drop (pitch*i) bytes)
            forM_ chromeDraws $ \((dx, dy, wPx, hPx), rgba) ->
              blitOpaqueSubRgba dst winW winH dx dy 0 0 wPx hPx wPx rgba
            when repaintCaption $
              forM_ (captionTiles caption) $ \(CaptionTile (dx,dy,tw,th) rgba) ->
                blitRgbaClipped dst winW winH dx dy tw th rgba
            case popupDraw of
              Just ((dx, dy, wPx, hPx), rgba) ->
                blitRgbaClipped dst winW winH dx dy wPx hPx rgba
              Nothing -> pure ()

          let !dirty0 = if fullRepaint
                then Just (0, 0, winW, winH)
                else
                  let d1 = foldl' unionDirty Nothing restoreRects
                      d2 = foldl' unionDirty d1 paintedTextRects
                      d3 = foldl' unionDirty d2 paintedChromeRects
                  in case popupDraw of
                       Just (pr, _) -> unionDirty d3 pr
                       Nothing      -> d3
              !dirtyRect = clampDirty winW winH dirty0
              !frame     = BI.fromForeignPtr0 fp (winW * winH * 4)
              !gsOut     = GuiSurfaceState
                { gsFontCache    = fc1
                , gsProseCache   = pc1
                , gsFineCache    = fine2
                , gsMenuBackdrop = bd1
                , gsIcons        = icons1
                , gsBackbuf      = Just (winW, winH, fp)
                , gsBackBg       = Just bgCol
                , gsPrevMode     = curMode
                , gsPrevText     = curTextMap
                , gsPrevChrome   = curChromeMap
                , gsFolder       = folder
                , gsPicture      = picture
                , gsCaption      = caption
                , gsPrevPopup    = curPopupEntry
                , gsTextLru      = tlru1
                , gsChromeLru    = clru1
                , gsLruTick      = tick2
                }
          pure (gsOut, frame, dirtyRect)

renderMenuPop
  :: Maybe FineCache -> Maybe (MenuBackdropKey, BS.ByteString)
  -> GuiRect -> MenuSpec
  -> (Maybe FineCache, Maybe (MenuBackdropKey, BS.ByteString), Maybe (GuiRect, BS.ByteString))
renderMenuPop mfc0 mbd0 rect ms =
  let bKey = menuBackdropKey ms
      (mbd1, mBackdrop) = case mbd0 of
        Just (k, bs) | k == bKey -> (mbd0, Just bs)
        _ -> case renderMenuBackdrop ms of
               Just bs -> (Just (bKey, bs), Just bs)
               Nothing -> (Nothing, Nothing)
  in case mBackdrop of
       Nothing -> (mfc0, mbd1, Nothing)
       Just bd ->
         let (!mfc', !mRgba) = renderMenuOverCached mfc0 ms bd
         in (mfc', mbd1, fmap (\rgba -> (rect, rgba)) mRgba)

------------------------------------------------------------------------------
-- Native GUI event -> CMeDit Key translation

-- | Translate a platform 'GuiRawEvent' into CMeDit's 'Key' (preserving exact
-- pixel mouse coordinates in 'mePx' for zoomed / proportional hit-testing).
guiEventToKey :: (Int, Int) -> GuiRawEvent -> Maybe Key
guiEventToKey (cw, ch) = \case
  GeKey code mm ->
    let !sh = (mm .&. 1) /= 0
        !al = (mm .&. 2) /= 0
        !ct = (mm .&. 4) /= 0
        !mods = Mods sh al ct
    in case code of
         0x110001 -> Just (if sh || al || ct then KModEnter else KEnter)
         0x110002 -> Just KEsc
         0x110003 -> Just (if ct then KCtrlChar 'h' else KBackspace)
         0x110004 -> Just (if sh then KBackTab else if ct && not al then KCtrlTab else KTab)
         0x110005 -> Just (KArrow DUp mods)
         0x110006 -> Just (KArrow DDown mods)
         0x110007 -> Just (KArrow DLeft mods)
         0x110008 -> Just (KArrow DRight mods)
         0x110009 -> Just (KHome mods)
         0x11000A -> Just (KEnd mods)
         0x11000B -> Just (KPageUp mods)
         0x11000C -> Just (KPageDown mods)
         0x11000D -> Just (KDelete mods)
         0x11000E -> Just (KInsert mods)
         k | k >= 0x110011 && k <= 0x11001C -> Just (KFn (k - 0x110010) mods)
         k | k >= 0x20 && k <= 0x10FFFF ->
             let c = chr k
             in if ct && sh && ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z'))
                  then Just (KCtrlShiftChar (toLower c))
                  else if ct
                    then Just (KCtrlChar (toLower c))
                    else if al
                      then Just (KAltChar (toLower c))
                      else Just (KChar c)
         _ -> Nothing
  GeMouseBtn btn pressed px py mm ->
    let !mods = Mods ((mm .&. 1) /= 0) ((mm .&. 2) /= 0) ((mm .&. 4) /= 0)
        !mb = case btn of { 1 -> MBLeft; 2 -> MBMiddle; _ -> MBRight }
        !col = max 0 (px `div` max 1 cw)
        !row = max 0 (py `div` max 1 ch)
    in Just (KMouse (MouseEvent mb col row pressed False mods 1 (Just (px, py))))
  GeMouseMove btn px py mm ->
    let !mods = Mods ((mm .&. 1) /= 0) ((mm .&. 2) /= 0) ((mm .&. 4) /= 0)
        !mb = case btn of { 1 -> MBLeft; 2 -> MBMiddle; 3 -> MBRight; _ -> MBNone }
        !col = max 0 (px `div` max 1 cw)
        !row = max 0 (py `div` max 1 ch)
    in Just (KMouse (MouseEvent mb col row (btn /= 0) True mods 1 (Just (px, py))))
  GeMouseWhl delta px py mm ->
    let !mods = Mods ((mm .&. 1) /= 0) ((mm .&. 2) /= 0) ((mm .&. 4) /= 0)
        !mb = case delta of
          1    -> MBWheelUp
          (-1) -> MBWheelDown
          2    -> MBWheelLeft
          _    -> MBWheelRight
        !col = max 0 (px `div` max 1 cw)
        !row = max 0 (py `div` max 1 ch)
    in Just (KMouse (MouseEvent mb col row True False mods 1 (Just (px, py))))
  GeFocus f -> Just (KFocus f)
  _ -> Nothing
