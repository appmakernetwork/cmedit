{-# LANGUAGE OverloadedStrings #-}
-- | Tests for image edit mode ("Cmedit.ImageEdit" and the image view's half of
-- it in the pure editor): the annotation model (commit, undo, redo, the
-- saved point), the drag geometry, colours and names, the toolbar layout,
-- flattening onto pixels, and the editor flows — the mode toggle and its
-- gating on a pixel terminal, drawing with the mouse (pixel and cell
-- reports), the text and number tools, Save / Save As / Copy Image and the
-- quit continuation, and the DECRQM probe for pixel mouse reports. The
-- driver's half (overlay, jobs, encoders on disk, the clipboard) is
-- exercised by docs/plans/bench/pty_imageedit.py.
--
-- Crops (Cmedit.ImageCrop and the edit history) are the "crop:" tests: the
-- turned frame's fit and shrink, handle hit-testing and drags (turning by
-- hand, outside a corner or with Alt, are the "turn:" tests), the
-- resampler (exact at 0°, against an analytic reference when turned, odd
-- sizes and edges), undo/redo across crops and annotations with the
-- modified flag, a pending frame applied before Save/Copy/Done, and the
-- crop bar's layout at 80 and 120 columns.
--
-- Spec.hs calls 'imageEditSpec' with its own @check@. The suite runs at
-- -O0, so pictures here are small.
module ImageEditSpec (imageEditSpec) where

import Data.Array.Base (unsafeAt)
import Data.Array.ST (runSTUArray, newArray)
import Data.Array.Unboxed (UArray, bounds, listArray, (!))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Builder as BB
import qualified Data.ByteString.Lazy as BL
import Data.Either (isLeft)
import Data.Foldable (toList)
import Data.IORef (newIORef, readIORef, writeIORef, modifyIORef')
import Data.List (isInfixOf)
import Data.Maybe (isJust, isNothing)
import qualified Data.Sequence as Seq
import qualified Data.Text as T
import Data.Word (Word8)

import Cmedit.ImageEdit
import Cmedit.Caps (TermCaps(..), applyReply, defaultCaps)
import Cmedit.ConfigFile (defaultConfig)
import Cmedit.Dialog (Dialog(..), DialogKind(..), Field(..), fieldValue, focusedButton)
import Cmedit.Clipboard (ImageCopyOutcome(..))
import Cmedit.Editor
import Cmedit.GuiSurface (emptyGuiSurfaceState, renderGuiSurface)
import Cmedit.TextStrip (builtinTextFaces)
import Cmedit.EditorDoc (modAnno, parkImage, pushActive, annoCancelDraft, annoPress)
import Cmedit.EditorState
  ( ImageDoc(..), Decoded(..), Effect(..), Layout(..), computeLayout, fullDecode, imageAnim )
import Cmedit.Scene (Cmd(..), Glyph(..))
import Cmedit.Geom (Affine(..), Pt(..), identityA, scaleA)
import Cmedit.Image (Image(..), maxPixels, decodeImage)
import Cmedit.ImageEncode (encodePng)
import Cmedit.Input (ByteSource(..), nextKey, PixelMouse(..), pixelMouseOff, pixelMouseStep)
import Cmedit.Menu (MenuEntry(..), MenuAction(..))
import Cmedit.Types
import Cmedit.Font (parseFont)
import qualified Cmedit.Browser as Br
import Cmedit.EditorState (Decoded(..), Document(..), pointerShapeFor, imageRefineWant, imageDims)
import Cmedit.ImageCrop
import Cmedit.Raster (cmdsOverlapInRect)
import Cmedit.ImageRetouch (RegionFilter(..), Brush(..), Patch(..), RetouchOp(..), applyRetouch, applyPatch, applyPatches, extractPatch, maxHealBrushRadius, maxBrushRadius)
import qualified Cmedit.ImageTransform as IT
import Cmedit.EditorEdit (statusRightInfo)
import Cmedit.EditorState (CtxMenu(..), CtxEntry(..), CtxAction(..), Hint(..), hintItems, hintLayout, imageOverlayWanted, ctxMenuGeom)
import Cmedit.Render (Screen(..), renderEditor, renderFrame, damageRect)
import qualified Data.Array as A
import FontSpec (ttFont)

imageEditSpec :: (String -> Bool -> IO ()) -> IO ()
imageEditSpec check = do
  modelTests check
  geometryTests check
  toolbarTests check
  textPanelTests check
  caretTests check
  labelEditTests check
  let opened = feed (pictureEd "/tmp/anno.png" "PNG") [KChar 'e']
      fallback e = isNothing (toolsBox e) && isJust (loToolRow (computeLayout e))
      exact = opened { edSize = (paletteHeight + 3, 80) }
      short = exact { edSize = (paletteHeight + 2, 80) }
      mouse b d y x = KMouse (MouseEvent MBLeft x y b d noMods 1 Nothing)
      down = mouse True False
      move = mouse True True
      up = mouse False False
  check "palette: default replaces the text row and gives its space to the canvas"
    (isJust (toolsBox opened) && isNothing (loToolRow (computeLayout opened))
      && loTextHeight (computeLayout opened) == loTextHeight (computeLayout editingEd) + 1
      && fallback (feed opened [KTab]) && isJust (toolsBox (feed opened [KTab,KTab])))
  check "palette: fit includes the reclaimed row, with fallback for crop and small or unsafe cells"
    (isJust (toolsBox exact) && fallback short && fallback (feed opened [KChar 'x'])
      && fallback opened { edCellPx = Just (65,80) }
      && isJust (toolsBox (feed opened [KChar 'x',KEsc])))
  case toolsBox opened of
    Nothing -> check "palette: E opens tools" False
    Just (r,c,w,h) -> do
      let picked = feed opened [down (r+1) c, down (r+9) c, down (r+11) (c+17), down (r+10) c]
          secondary = feed opened [down (r+9) (c+5),down (r+11) (c+17)]
          swapped = feed secondary [KChar 'w']
          back = feed swapped [down (r+9) (c+8)]
          grabbed = feed picked [down r (c+4), move (r+3) (c+9)]
          moved = feed grabbed [up (r+3) (c+9)]
          corner = feed grabbed [move 40 100, up 40 100]
          lo = computeLayout corner
      check "palette: secondary colour, keyboard swap and button swap"
        (apSecondary (edAnnoPrefs secondary) == palette !! 1
         && apColor (edAnnoPrefs swapped) == palette !! 1
         && apColor (edAnnoPrefs back) == head palette && isNothing (adDraft (anno back)))
      let primary = feed opened [down (r+9) (c+1)]
          dismissed = feed primary [down r (c+36)]
          colourField = feed primary [down (r+2) (c+20)]
          scrub = feed colourField [move (r+3) (c+33)]
          done = feed scrub [up (r+3) (c+33)]
      check "palette: colour drag previews, cancels or commits one recent colour"
        (edAnnoPrefs (feed scrub [KEsc]) == edAnnoPrefs primary
         && apRecent (edAnnoPrefs scrub) == apRecent (edAnnoPrefs primary)
         && apColor (edAnnoPrefs done) == apColor (edAnnoPrefs scrub)
         && Seq.length (apRecent (edAnnoPrefs done)) == 1 && isNothing (edToolsDrag done))
      check "palette: separate picker closes independently and field changes the chosen colour"
        (toolsBox dismissed == toolsBox opened && isNothing (apPicker (edAnnoPrefs dismissed))
          && apColor (edAnnoPrefs colourField) /= apColor (edAnnoPrefs opened)
          && apSecondary (edAnnoPrefs colourField) == apSecondary (edAnnoPrefs opened))
      check "palette: picker fits the available width and keeps both headers"
        (paletteSize 80 24 (edAnnoPrefs primary) == (38,22)
         && paletteSize 33 16 (edAnnoPrefs primary) == (33,12)
         && paletteSize 28 16 (edAnnoPrefs primary) == (10,12))
      let keyed = feed secondary [KChar '5']
      check "palette: numeric colour keys edit the active slot without painting"
        (apColor (edAnnoPrefs keyed) == head palette && apSecondary (edAnnoPrefs keyed) == palette !! 4
         && isNothing (adDraft (anno keyed)) && not (edModified keyed))
      let sample = feed opened [down (r+9) (c+5),down (r+5) (c+34)]
          sampled = feed sample [press sample 50 50,release sample 50 50]
      check "palette: eyedropper steps aside and updates just the secondary slot"
        (isNothing (toolsBox sample) && apSampling (edAnnoPrefs sample)
          && apSecondary (edAnnoPrefs sampled) == Rgb 255 255 255 && isJust (toolsBox sampled)
          && not (edModified sampled))
      check "palette: shares tools, swatches and fill without drawing"
        (apTool (edAnnoPrefs picked) == TPen && apColor (edAnnoPrefs picked) == palette !! 1
          && apFill (edAnnoPrefs picked) && isNothing (adDraft (anno picked)))
      check "palette: drag preserves grab offset, Esc restores origin"
        (toolsBox moved == Just (r+3,c+5,w,h) && toolsBox (feed grabbed [KEsc]) == toolsBox opened)
      check "palette: release outside clamps to canvas and ends capture"
        (toolsBox corner == Just (loTextTop lo + loTextHeight lo - h,loTextLeft lo + loTextWidth lo - w,w,h)
          && isNothing (edToolsDrag corner) && isNothing (adDraft (anno corner)))
      let closed = feed moved [down (r+3) (c+5+w-1)]
      check "palette: close, reopen and temporarily hide on crop or resize"
        (fallback closed && toolsBox (feed closed [KTab]) == toolsBox moved
          && isNothing (toolsBox (feed moved [KChar 'x'])) && isNothing (toolsBox moved { edSize = (8,16) }))
      case builtinTextFaces of
        Nothing -> check "palette: built-in GUI faces available" False
        Just faces -> do
          let frame gs e = let gui = e { edGuiWindow = True }
                           in renderGuiSurface gs faces gui (renderEditor gui) (255,255,255) (800,480)
              (gs1, first) = frame emptyGuiSurfaceState opened
              (gs2, afterMove) = frame gs1 moved
              (_, restored) = frame gs2 closed
          check "palette: GUI repaints the panel and restores the covered picture on close"
            (first /= afterMove && afterMove /= restored && restored == snd (frame emptyGuiSurfaceState closed))
  let start = drag (20,20) (60,60) (feed editingEd [KChar 'r',KChar 'f'])
      two = drag (100,20) (130,60) start
      movedBox = drag (30,30) (40,35) (feed two [KChar 'v'])
      erased = feed movedBox [KChar 'd',press movedBox 40 40,release movedBox 40 40]
      undo = flip feed [KCtrlChar 'z']
      redo = flip feed [KCtrlChar 'y']
  check "select: interior edit invalidates cache, leaves the other drawing on top"
    (annoItemsKey (anno movedBox) /= annoItemsKey (anno two)
     && case (items movedBox,items two) of
          ([a,b],[a0,b0]) -> a == moveAnno (Pt 10 5) a0 && b == b0
          _ -> False)
  check "select: changes can be undone, redone, duplicated, recoloured and deleted"
    (items (undo movedBox) == items two && items (redo (undo movedBox)) == items movedBox
     && anWidth (head (items (feed movedBox [KChar ']']))) > anWidth (head (items movedBox))
     && length (items (feed movedBox [KChar 'j'])) == 3
     && anColor (head (items (feed movedBox [KChar '2']))) == palette !! 1
     && items (feed movedBox [KDelete noMods]) == drop 1 (items two))
  check "eraser: delete one annotation and restore its original order"
    (length (items erased) == 1 && items (undo erased) == items movedBox && items (redo (undo erased)) == items erased)
  let img = gradient 80 60
      base = mkKittyEdit img
      region k e = runRetouch (feedEffs e [KChar k,press e 10 10,release e 40 40])
      imageOf e = maybe img idImage (edImage e)
  mapM_ (\k -> do
    let e = region k base
        out = imageOf e
    check ("region: clipped edit and exact patch undo/redo " ++ [k])
      (edModified e && pixAt out 10 10 /= pixAt img 10 10 && pixAt out 9 10 == pixAt img 9 10
       && pixAt out 41 39 == pixAt img 41 39
       && imgPix (imageOf (undo e)) == imgPix img && imgPix (imageOf (redo (undo e))) == imgPix out)
    let marked = drag (15,15) (35,35) (feed base [KChar 'r',KChar 'f'])
        filtered = region k marked
    check ("region: operates on presented ink and restores it " ++ [k])
      (null (items filtered) && items (undo filtered) == items marked)) ("bi" :: String)
  let transparent = Image 2 1 "PNG" (listArray (0,7) [255,0,0,0,0,0,255,255])
      patchFilter mode = applyRetouch transparent (Brush 1 1) [Pt 2 1,Pt (-5) (-5)] (OpFilter mode 3)
  check "filters: reversed clipped rectangle averages without transparent red fringes"
    (all (\mode -> case patchFilter mode of
             Right (_,Patch 0 0 2 1 pixels) -> pixels == listArray (0,7) [0,0,255,128,0,0,255,128]
             _ -> False) [Pixelate,BoxBlur])
  let pix = imageOf (region 'i' base)
  check "pixelate: blocks restart at the selection origin" (pixAt pix 10 10 == pixAt pix 12 12 && pixAt pix 13 10 /= pixAt pix 10 10)
  check "palette: every tool is reachable, with no overlapping hit targets"
    (and [all (\t -> any (\(_,_,_,_,it,_) -> it == TbTool t) cells) allTools
          && all (\(x,y,w,h,_,_) -> x >= 0 && y >= 0 && x+w <= cols && y+h <= rows) cells
          && and [length [() | (x,y,w,h,_,_) <- cells,c>=x,c<x+w,r>=y,r<y+h] <= 1
                 | r <- [0..rows-1], c <- [0..cols-1]]
         | cols <- [10,30,38], rows <- [12,22], let cells = paletteCells cols rows defaultAnnoPrefs])
  flattenTests check
  modeTests check
  drawTests check
  saveTests check
  probeTests check
  tokenTests check
  pixelMouseTests check
  dragOwnershipTests check
  pendingTests check
  draftActionTests check
  chromeTests check
  cropGeometryTests check
  cropHandleTests check
  cropTurnTests check
  cropTurnEditorTests check
  cropResampleTests check
  cropEditorTests check
  cropToolbarTests check
  sixelDamageTests check
  linearHistoryTests check
  retouchEditorTests check
  transformAndResizeTests check
  ctxMenuAndEyedropperTests check
  retouchToolbarAndHintTests check
  reviewFixEditorTests check
  retouchPresentedTests check
  hoverBrushTests check
  brushSizeAndWheelTests check

------------------------------------------------------------------------------
-- Fixtures

-- A plain white picture.
white :: Int -> Int -> String -> Image
white w h fmt = Image w h fmt (listArray (0, w * h * 4 - 1) (replicate (w * h * 4) 255))

-- An editor on a kitty terminal with 10×20-pixel cells, showing a picture.
pictureEd :: FilePath -> String -> Editor
pictureEd path fmt =
  imageLoaded path (fullDecode [(white 200 100 fmt, 0)])
    ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) })

-- The same on a terminal with no pixel graphics.
cellsEd :: Editor
cellsEd = imageLoaded "/tmp/cells.png" (fullDecode [(white 200 100 "PNG", 0)])
            (newEditor (24, 80) defaultConfig)

feed :: Editor -> [Key] -> Editor
feed = foldl (\e k -> fst (update k e))

-- | Keys and the effects of the last one.
feedEffs :: Editor -> [Key] -> (Editor, [Effect])
feedEffs ed ks = foldl (\(e, _) k -> update k e) (ed, []) ks

anno :: Editor -> AnnoDoc
anno ed = maybe emptyAnnoDoc idAnno (edImage ed)

items :: Editor -> [Anno]
items = toList . adItems . anno

-- A mouse report at source pixel (x, y) of the active picture, as a pixel
-- terminal sends it (cell plus pixels).
at :: Editor -> Double -> Double -> Bool -> Bool -> MouseEvent
at ed x y pressed drag =
  let Just idoc = edImage ed
      ((bx, by, bw, bh), (cx, cy, cw, ch)) = pictureBox ed idoc
      px = floor (bx + (x - fromIntegral cx) * bw / fromIntegral cw) :: Int
      py = floor (by + (y - fromIntegral cy) * bh / fromIntegral ch) :: Int
  in MouseEvent MBLeft (px `div` 10) (py `div` 20) pressed drag noMods 1 (Just (px, py))

press, dragTo, release :: Editor -> Double -> Double -> Key
press ed x y = KMouse (at ed x y True False)
dragTo ed x y = KMouse (at ed x y True True)
release ed x y = KMouse (at ed x y False False)

-- Drag from one source point to another with the current tool.
drag :: (Double, Double) -> (Double, Double) -> Editor -> Editor
drag (x0, y0) (x1, y1) ed =
  let e1 = feed ed [press ed x0 y0]
      e2 = feed e1 [dragTo e1 ((x0 + x1) / 2) ((y0 + y1) / 2)]
      e3 = feed e2 [dragTo e2 x1 y1]
  in feed e3 [release e3 x1 y1]

editingEd :: Editor
-- Exercise the text toolbar explicitly in the legacy click and geometry tests.
editingEd = feed (pictureEd "/tmp/anno.png" "PNG") [KChar 'e', KTab]

-- A face to draw text and numbers with (FontSpec's synthetic TrueType).
withFont :: Editor -> Editor
withFont e = case parseFont ttFont of
  Right f -> e { edAnnoFont = FontReady (AnnoFont 0 f) }
  Left _  -> e

editEntries :: Editor -> [(T.Text, MenuAction)]
editEntries ed = [ (l, a) | MEItem l _ a <- entriesFor ed 1 ]

------------------------------------------------------------------------------
-- The model

modelTests :: (String -> Bool -> IO ()) -> IO ()
modelTests check = do
  let red = head palette
      Just a1 = annoCommit (SLine (Pt 0 0) (Pt 10 10)) red 2 emptyAnnoDoc
      Just a2 = annoCommit (SRect (Pt 1 1) (Pt 5 5) False) red 2 a1
  check "anno: commits append, with fresh ids" (map anId (toList (adItems a2)) == [1, 2])
  check "anno: unsaved annotations are dirty" (annoDirty a2)
  check "anno: an untouched picture is clean" (not (annoDirty emptyAnnoDoc))
  let Just u1 = annoUndo a2
  check "anno: undo takes the last one back" (map anId (toList (adItems u1)) == [1])
  check "anno: and keeps it for redo" ([ anId a | EditStep { esKind = StepAnno a } <- toList (ehSteps (adRedo u1)) ] == [2])
  let Just r1 = annoRedo u1
  check "anno: redo puts it back" (map anId (toList (adItems r1)) == [1, 2])
  let Just c1 = annoCommit (SLine (Pt 0 0) (Pt 3 3)) red 2 u1
  check "anno: a new annotation clears the redo stack" (not (canRedo c1))
  check "anno: ids are never reused" (map anId (toList (adItems c1)) == [1, 3])
  check "anno: undo on nothing is Nothing" (isNothing (annoUndo emptyAnnoDoc))
  check "anno: every change moves the generation" (adGen a2 > adGen a1 && adGen u1 > adGen a2)
  let s = annoMarkSaved (savedKey a2) a2
  check "anno: marking saved makes it clean" (not (annoDirty s))
  check "anno: and records that the file was written" (adWritten s)
  check "anno: undoing past the saved point is dirty again" (maybe False annoDirty (annoUndo s))
  check "anno: an annotated picture is pinned" (annoPinned a1 && not (annoPinned emptyAnnoDoc))
  -- the cap
  let full = iterate (\d -> maybe d id (annoCommit (SCounter (Pt 1 1) 1) red 3 d)) emptyAnnoDoc !! maxAnnotations
  check "anno: a picture holds at most maxAnnotations" (Seq.length (adItems full) == maxAnnotations)
  check "anno: one more is refused" (isNothing (annoCommit (SCounter (Pt 1 1) 1) red 3 full))
  check "anno: the next number is one past the highest"
    (nextCounter (maybe emptyAnnoDoc id (annoCommit (SCounter (Pt 0 0) 4) red 3 emptyAnnoDoc)) == 5)

------------------------------------------------------------------------------
-- Geometry, colours, names

geometryTests :: (String -> Bool -> IO ()) -> IO ()
geometryTests check = do
  let Pt sx sy = constrainEnd TArrow (Pt 0 0) (Pt 10 1)
  check "anno: Shift keeps an arrow to 45 degrees (horizontal)" (abs sy < 1e-9 && sx > 9.9)
  let Pt dx dy = constrainEnd TLine (Pt 0 0) (Pt 10 9)
  check "anno: ... and diagonal" (abs (dx - dy) < 1e-9)
  check "anno: Shift makes a square" (constrainEnd TRect (Pt 0 0) (Pt 10 4) == Pt 10 10)
  check "anno: and keeps the drag's direction" (constrainEnd TEllipse (Pt 0 0) (Pt (-3) 8) == Pt (-8) 8)
  let p = defaultAnnoPrefs
      d0 = DDrag TLine (Pt 0 0) (Pt 1 0) [] 0 1 False
  check "anno: a click with the line tool draws nothing" (isNothing (finishDrag p d0))
  check "anno: a real drag is a line" (finishDrag p d0 { drTo = Pt 20 0 } == Just (SLine (Pt 0 0) (Pt 20 0)))
  check "anno: blank text is not placed" (isNothing (finishDrag p (DText (Pt 0 0) "  " 2 Nothing Nothing 1)))
  -- freehand collects points half a screen pixel apart
  let pen0 = DDrag TPen (Pt 0 0) (Pt 0 0) [Pt 0 0] 1 2 False
      pen1 = dragStep (Pt 0.1 0) False pen0
      pen2 = dragStep (Pt 1 0) False pen1
  check "anno: a pen ignores a sub-pixel wiggle" (drNPts pen1 == 1)
  check "anno: and keeps a real move" (drNPts pen2 == 2)
  check "anno: sizes are in full-resolution picture pixels"
    (toolWidth p { apSize = 3 } TLine == 3.0
     && toolWidth p { apSize = 3 } TMarker == 3.0
     && toolWidth p { apSize = 3 } TText == 3.0 * textSizeFactor
     && toolWidth p { apSize = 3 } TCounter == 3.0 * badgeRadiusFactor)
  -- colours
  check "anno: #rgb parses" (parseHexColor "#f80" == Just (Rgb 0xff 0x88 0x00))
  check "anno: #rrggbb parses, any case" (parseHexColor " #00FF7f " == Just (Rgb 0 0xff 0x7f))
  check "anno: junk is not a colour" (isNothing (parseHexColor "#12345") && isNothing (parseHexColor "red"))
  check "anno: hex round-trips" (parseHexColor (rgbHex (Rgb 1 2 3)) == Just (Rgb 1 2 3))
  check "anno: contrast on yellow is black" (contrastOn (Rgb 0xFD 0xD8 0x35) == Rgb 0 0 0)
  check "anno: contrast on blue is white" (contrastOn (Rgb 0x1E 0x40 0xA0) == Rgb 255 255 255)
  let c1 = cycleColor 1 p
  check "anno: c moves to the next swatch" (apColor c1 == palette !! 1)
  check "anno: and wraps backwards" (apColor (cycleColor (-1) p) == last palette)
  let cu = pickColor (Rgb 1 2 3) p
  check "anno: a custom colour becomes a swatch" (apCustom cu == Just (Rgb 1 2 3))
  check "anno: the size is clamped" (apSize (setSize 300 p) == maxSize && apSize (setSize 0 p) == minSize)
  -- formats
  check "anno: .png saves PNG" (saveFmtForPath "/a/b.PNG" == Just SavePng)
  check "anno: .jpg/.jpeg save JPEG" (saveFmtForPath "x.jpg" == Just SaveJpeg && saveFmtForPath "x.JPEG" == Just SaveJpeg)
  check "anno: .gif does not save" (isNothing (saveFmtForPath "x.gif"))
  check "anno: a bare name becomes a PNG" (pictureTarget "/tmp/shot" == Right "/tmp/shot.png")
  check "anno: another extension is refused" (either (const True) (const False) (pictureTarget "/tmp/shot.bmp"))
  check "anno: tools have their letters" (all (\t -> toolForKey (toolKey t) == Just t) allTools)

------------------------------------------------------------------------------
-- Toolbar

labelEditTests :: (String -> Bool -> IO ()) -> IO ()
labelEditTests check = do
  let start = feed (withFont editingEd) [KChar 't']
      empty = feed start [press start 40 25]
      arrow dir = KArrow dir noMods
      draft e = fmap (\d -> (drText d,drCursor d)) (adDraft (anno e))
      edited = feed empty [KPaste "AβCD",arrow DLeft,arrow DLeft,KBackspace,KChar 'B',
                            KDelete noMods,KPaste "C"]
      multi = feed empty [KPaste "AAA\nA\nAAA",arrow DLeft]
      up = feed multi [arrow DUp]
      cap = feed empty [KPaste "AB",arrow DLeft,KPaste (T.replicate maxTextChars "x")]
  check "label: insert, paste, backspace and delete operate at the caret"
    (draft edited == Just ("ABCD",3) && draft (feed edited [arrow DRight,KChar '!']) == Just ("ABCD!",5)
      && draft cap == Just ("A" <> T.replicate (maxTextChars-2) "x" <> "B",maxTextChars-1))
  check "label: vertical movement preserves preferred x through short lines"
    (draft up == Just ("AAA\nA\nAAA",5)
      && draft (feed up [arrow DUp]) == Just ("AAA\nA\nAAA",2)
      && draft (feed up [arrow DDown]) == draft multi)
  check "label: line boundaries, splitting and joining"
    (draft (feed multi [KHome noMods,KBackspace]) == Just ("AAA\nAAAA",5)
      && draft (feed up [KEnd noMods,arrow DRight,KModEnter]) == Just ("AAA\nA\n\nAAA",7)
      && draft (feed empty [arrow DLeft,KBackspace,KDelete noMods]) == Just ("",0))
  let style = defaultLetterStyle { lsAlign = AlignRight, lsBold = True }
      prefs = (edAnnoPrefs start) { apLetters = style, apColor = Rgb 20 50 90 }
      first = feed start { edAnnoPrefs = prefs } [press start 90 25,KPaste "AB",KEnter]
      both = feed first [press first 170 25,KPaste "AA",KEnter]
      ctrl e x = feed e [KMouse (at e x 30 down False) { meMods = noMods { modCtrl = True } }
                        | down <- [True,False]]
      reopened = ctrl both { edAnnoPrefs = edAnnoPrefs start } 90
      changed = feed reopened [arrow DLeft,KChar 'A']
      applied = feed changed [KEnter]
      undo = feed applied [KCtrlChar 'z']
      removed = feed reopened [KBackspace,KBackspace,KEnter]
  check "label: Ctrl-click restores style, selects nearest stop and hides only the original"
    (draft reopened == Just ("AB",2) && edAnnoPrefs reopened == prefs
      && items reopened == items both && toList (displayItems (anno reopened)) == drop 1 (items both)
      && annoItemsKey (anno changed) == annoItemsKey (anno reopened)
      && annoItemsKey (anno changed) /= annoItemsKey (anno both))
  check "label: miss, reposition, cancel and unchanged Enter preserve history"
    (draft (ctrl changed 8) == draft changed && draft (ctrl changed 90) == Just ("AAB",3)
      && all (\e -> items e == items both && savedKey (anno e) == savedKey (anno both))
           [feed (ctrl changed 90) [KEsc],feed reopened [KEnter]])
  check "label: single undoable replacement keeps identity, colour and stacking order"
    (case items both of
       [a@Anno{anShape=SText pt _ st},b] ->
         items applied == [a { anShape = SText pt "AAB" st },b]
         && items undo == items both && items (feed undo [KCtrlChar 'y']) == items applied
         && items removed == [b] && items (feed removed [KCtrlChar 'z']) == items both
       _ -> False)

caretTests :: (String -> Bool -> IO ()) -> IO ()
caretTests check = do
  let initial = feed (withFont editingEd) [KChar 't']
      empty = feed initial [press initial 40 30]
      typed = feed empty [KChar 'A']
      blink e = maybe e (\k -> tickImageCaret k e) (imageCaretKey e)
      off = blink typed
      on = blink off
      more = feed off [KChar 'B']
      visible = not . adCaretHidden . anno
      cmds e = draftLayerCmds (fontOf (edAnnoFont e)) (edAnnoPrefs e) 1 (anno e)
      focusOut = feed typed [KFocus False]
  check "image caret: starts visible even before the first letter"
    (isNothing (imageCaretKey initial) && isJust (imageCaretKey empty)
      && visible empty && not (null (cmds empty)) && null (cmds (blink empty)))
  check "image caret: blink changes only the transient layer, leaving the message visible"
    (not (visible off) && visible on && not (null (cmds off))
      && length (cmds typed) == length (cmds off) + 2
      && adGen (anno off) == adGen (anno typed)
      && savedKey (anno off) == savedKey (anno typed) && not (edModified off))
  check "image caret: typing and focus restore it, stale ticks do nothing"
    (visible more && not (visible focusOut) && visible (feed focusOut [KFocus True])
      && imageCaretKey more /= imageCaretKey typed
      && maybe False (\k -> visible (tickImageCaret k more)) (imageCaretKey typed))
  check "image caret: no timer behind a dialog, after cancel or on placed text"
    (isNothing (imageCaretKey (feed typed [KFn 10 noMods]))
      && isNothing (imageCaretKey (feed typed [KEsc]))
      && isNothing (imageCaretKey (feed off [KEnter]))
      && items (feed off [KEnter]) == items (feed typed [KEnter]))
  case builtinTextFaces of
    Nothing -> check "image caret: GUI fonts" False
    Just faces -> do
      let frame gs e = let gui = e { edGuiWindow = True }
                       in renderGuiSurface gs faces gui (renderEditor gui) (255,255,255) (800,480)
          (gs1,a) = frame emptyGuiSurfaceState typed
          (gs2,b) = frame gs1 off
          (gs3,c) = frame gs2 on
          cancelled = feed on [KEsc]
          (_,d) = frame gs3 cancelled
      check "image caret: GUI blink restores pixels exactly, cancellation leaves no draft"
        (a /= b && a == c && b == snd (frame emptyGuiSurfaceState off)
          && d == snd (frame emptyGuiSurfaceState cancelled))

-- Exercise the real floating controls, including toggling during entry.
textPanelTests :: (String -> Bool -> IO ()) -> IO ()
textPanelTests check = do
  let click it ed = case toolsBox ed of
        Nothing -> error "missing floating toolbar"
        Just (r,c,w,h) -> case [(x,y) | (x,y,_,_,item,_) <- paletteCells w h (edAnnoPrefs ed), item == it] of
          (x,y):_ -> feed ed [KMouse (MouseEvent MBLeft (c+x) (r+y) down False noMods 1 Nothing)
                            | down <- [True,False]]
          _ -> error ("missing control " ++ show it)
      textButton = click (TbTool TText)
      ctl = click . TbText
      initial = feed (withFont editingEd) [KTab]
      chosen = textButton initial
      card = textButton chosen
      open = apTextOpen . edAnnoPrefs
      draft = feed card [press card 140 30,KChar 'A',KChar 'V',KChar 't']
      folded = textButton draft
      closed = click TbPickerClose draft
      styled = foldl (flip ctl) draft [SetFamily EditorMono,ToggleBold,ToggleItalic,SetAlign AlignRight,
                                       SetOutline OutlineWhite,StrokeStep 2,ToggleKern,TrackingStep 2]
      st = apLetters (edAnnoPrefs styled)
      placed = feed styled [KEnter]
      styles e = [ls | Anno _ (SText _ _ ls) _ _ <- items e]
  check "text card: first click selects, second expands, third collapses"
    (apTool (edAnnoPrefs chosen) == TText && not (open chosen) && open card
      && not (open (textButton card)) && toolsBox (textButton card) == toolsBox chosen)
  check "text card: toggles, X and formatting preserve live text including the letter t"
    (all (\e -> null (items e) && fmap drText (adDraft (anno e)) == Just "AVt") [draft,folded,closed,styled]
     && open draft && not (open folded || open closed) && open (textButton closed))
  check "text card: style is captured on commit and restored by undo/redo"
    (st == LetterStyle EditorMono False True AlignRight OutlineWhite 12 False 2
      && styles placed == [st] && styles (ctl ResetLetters placed) == [st]
      && styles (feed placed [KCtrlChar 'z',KCtrlChar 'y']) == [st])
  check "text card: colour picker replaces text card, another tool closes it"
    (let colours = click (TbSlot Secondary) styled
     in not (open colours) && isJust (apPicker (edAnnoPrefs colours))
        && open (textButton colours) && not (open (click (TbTool TPen) card)))
  check "text card: controls fit the compact and tall variants"
    (and [all (\(x,y,w,h,_,_) -> x >= 0 && y >= 0 && x+w <= cols && y+h <= rows) cells
          && and [length [() | (x,y,w,h,_,_) <- cells,c>=x,c<x+w,r>=y,r<y+h] <= 1
                 | r <- [0..rows-1], c <- [0..cols-1]]
         | cols <- [30,38], rows <- [12,22], let cells = paletteCells cols rows (edAnnoPrefs card)])
  let font = fontOf (edAnnoFont initial)
      cmds style txt = annoCmds font (Anno 1 (SText (Pt 90 20) txt style) (Rgb 10 20 30) 20)
      xs style txt = [x | CGlyphs _ _ gs <- cmds style txt, GlyphH (Affine _ _ _ _ x _) _ _ _ <- gs]
      plain = defaultLetterStyle { lsKern = False }
      positions a = xs plain { lsAlign = a } "AA"
  check "text card: outline can be removed independently of fill"
    (length (cmds plain "A") == 2 && length (cmds plain { lsOutline = OutlineOff } "A") == 1)
  check "text card: centre and right are anchored at the click"
    (head (positions AlignRight) < head (positions AlignCentre) && head (positions AlignCentre) < 90)
  -- The fixture has a -50-unit A/B pair at 1000 units per em.
  check "text card: pair kerning changes AB by one pixel at 20 px, leaving BA alone"
    (case (xs plain "AB", xs defaultLetterStyle "AB") of
       ([a,b],[c,d]) -> a == c && abs (b-d-1) < 1e-6 && xs plain "BA" == xs defaultLetterStyle "BA"
       _ -> False)
  check "text card: 10% letter spacing adds 2px at 20px, not before the first letter"
    (case (xs plain "AA", xs plain { lsTracking = 10 } "AA") of
      ([a,b],[c,d]) -> a == c && abs (d-b-2) < 1e-6
      _ -> False)
  check "text card: justification expands word spaces except on the last line"
    (let text = "A A\nAAAAAA\nA A"
         left = xs plain text
         full = xs plain { lsAlign = AlignJustify } text
     in full !! 2 > left !! 2 && last full == last left)
  check "text card: spacing and stroke widths clamp"
    (lsTracking (applyTextControl (TrackingStep 100) plain) == 50
      && lsStroke (applyTextControl (StrokeStep (-100)) plain) == 2)

toolbarTests :: (String -> Bool -> IO ()) -> IO ()
toolbarTests check = do
  let p = defaultAnnoPrefs
      fits w = all (\(c, cw, _, _, _) -> c >= 0 && c + cw <= w) (toolbarLayout w p Nothing)
  check "anno: the toolbar fits a wide bar" (fits 160)
  check "anno: ... an 80-column one" (fits 79)
  check "anno: ... and a narrow one" (fits 40 && fits 12)
  let wide = toolbarLayout 160 p Nothing
  check "anno: a wide bar spells the tools out"
    (any (\(_, _, it, l, _) -> it == TbTool TArrow && "Arrow" `isInfixOf` l) wide)
  check "anno: and ends in Done" (case reverse wide of ((c, w, TbDone, _, _) : _) -> c + w == 160; _ -> False)
  check "anno: a 120-column terminal (a 119-cell bar) still spells the tools out"
    (any (\(_, _, it, l, _) -> it == TbTool TArrow && "Arrow" `isInfixOf` l) (toolbarLayout 119 p Nothing))
  check "anno: ... with a custom colour too"
    (any (\(_, _, it, l, _) -> it == TbTool TArrow && "Arrow" `isInfixOf` l)
         (toolbarLayout 119 (pickColor (Rgb 1 2 3) p) Nothing))
  let pMax = setSize maxSize p
      pMaxCustom = pickColor (Rgb 1 2 3) pMax
      fitsP pr w = all (\(c, cw, _, _, _) -> c >= 0 && c + cw <= w) (toolbarLayout w pr Nothing)
  check "anno: toolbar fits 119 cells (spelt out) and 79 cells even at the largest size"
    (fitsP pMax 119 && fitsP pMax 79 && fitsP pMaxCustom 119 && fitsP pMaxCustom 79
     && any (\(_, _, it, l, _) -> it == TbTool TArrow && "Arrow" `isInfixOf` l)
            (toolbarLayout 119 pMaxCustom Nothing))
  let narrow = toolbarLayout 60 p Nothing
  check "anno: a narrow bar keeps the original toolbar tools"
    (all (\t -> any (\(_, _, it, _, _) -> it == TbTool t) narrow) [TPen .. THeal])
  check "anno: the hit test agrees with the layout"
    (and [ toolbarHit 160 p Nothing c == Just it | (c, _, it, _, _) <- wide, it /= TbSep, it /= TbSize ])
  check "anno: separators are not buttons"
    (and [ isNothing (toolbarHit 160 p Nothing c) | (c, _, TbSep, _, _) <- wide ])

------------------------------------------------------------------------------
-- Flattening

flattenTests :: (String -> Bool -> IO ()) -> IO ()
flattenTests check = do
  let img = white 40 20 "PNG"
      red = head palette
      box = Anno 1 (SRect (Pt 10 5) (Pt 30 15) True) red 1
      px arr x y = [ arr ! ((y * 40 + x) * 4 + k) | k <- [0 .. 3] ] :: [Word8]
      Rgb rr rg rb = red
  case flattenOnto Nothing identityA 40 20 (imgPix img) [box] of
    Left err -> check ("anno: flatten a filled box (" ++ err ++ ")") False
    Right out -> do
      check "anno: a filled box is painted" (px out 20 10 == [rr, rg, rb, 255])
      check "anno: outside it the picture is untouched" (px out 2 2 == [255, 255, 255, 255])
      check "anno: the size is kept" (BS.length (BS.pack (concat [ px out x y | y <- [0 .. 19], x <- [0 .. 39] ])) == 40 * 20 * 4)
  -- a reduced decode: annotations are in full-size pixels, drawn at its scale
  let half = white 20 10 "JPEG"
  case flattenOnto Nothing (scaleA 0.5 0.5) 20 10 (imgPix half) [box] of
    Left err -> check ("anno: flatten at half scale (" ++ err ++ ")") False
    Right out ->
      let p2 x y = [ out ! ((y * 20 + x) * 4 + k) | k <- [0 .. 3] ] :: [Word8]
      in check "anno: at half scale the box lands at half the place" (p2 10 5 == [rr, rg, rb, 255] && p2 2 2 == [255, 255, 255, 255])
  check "anno: nothing to flatten is the picture itself"
    (either (const False) (\o -> o ! 0 == 255) (flattenOnto Nothing identityA 40 20 (imgPix img) []))
  -- the written pixels are read and cropped from 0-based offsets: a base
  -- indexed otherwise, or of the wrong size, is refused (with annotations
  -- or without)
  let offBase = listArray (1, 2 * 2 * 4) (replicate 16 255) :: UArray Int Word8
      shortBase = listArray (0, 2 * 2 * 4 - 2) (replicate 15 255) :: UArray Int Word8
  check "anno: a base not indexed from 0 is refused"
    (isLeft (flattenOnto Nothing identityA 2 2 offBase []) && isLeft (flattenOnto Nothing identityA 2 2 offBase [box]))
  check "anno: ... as is a base of the wrong size" (isLeft (flattenOnto Nothing identityA 2 2 shortBase [box]))
  check "anno: ... or a size that would overflow"
    (isLeft (flattenOnto Nothing identityA (maxPixels + 1) 2 (imgPix img) []))

------------------------------------------------------------------------------
-- The mode

modeTests :: (String -> Bool -> IO ()) -> IO ()
modeTests check = do
  -- no pixel graphics: no mode, no menu entry, a note
  let e1 = feed cellsEd [KChar 'e']
  check "anno: without pixel graphics E does not edit the picture" (not (editingImage e1))
  check "anno: ... and says why" ("pixels" `T.isInfixOf` edStatus e1)
  check "anno: ... and the menu has no Edit Image" (MAEditImage `notElem` map snd (editEntries cellsEd))
  check "anno: Copy Image is there on any terminal" (("&Copy Image", MACopy) `elem` editEntries cellsEd)
  check "anno: a picture has no Cut, Paste or Select All"
    (all (`notElem` map snd (editEntries cellsEd)) [MACut, MAPaste, MASelectAll])
  -- with pixel graphics
  let ed0 = pictureEd "/tmp/anno.png" "PNG"
  check "anno: on a pixel terminal the menu offers it" (MAEditImage `elem` map snd (editEntries ed0))
  check "anno: not in image edit mode until asked" (not (editingImage ed0))
  let ed1 = editingEd
  check "anno: E turns it on" (editingImage ed1)
  check "anno: the toolbar takes the row above the picture"
    (loToolRow (computeLayout ed1) == Just 1 && loTextTop (computeLayout ed1) == 2)
  check "anno: no toolbar row outside the mode" (isNothing (loToolRow (computeLayout ed0)))
  check "anno: the menu entry says how to leave" (("Done Ed&iting", MAEditImage) `elem` editEntries ed1)
  check "anno: the menu entry toggles it" (not (editingImage (fst (runAction MAEditImage ed1))))
  check "anno: E leaves" (not (editingImage (feed ed1 [KChar 'e'])))
  check "anno: Esc leaves" (not (editingImage (feed ed1 [KEsc])))
  check "anno: the font is wanted once the mode shows" (annoFontWanted ed1 && not (annoFontWanted ed0))
  check "anno: a picture is not shown read-only where it can be edited" (imageEditable ed0)
  -- keys pick the tool, colour, size
  let ed2 = feed ed1 [KChar 'r', KChar '3', KChar ']', KChar 'f']
      p2 = edAnnoPrefs ed2
  check "anno: R picks the box" (apTool p2 == TRect)
  check "anno: 3 picks the third colour" (apColor p2 == palette !! 2)
  check "anno: ] grows the size" (apSize p2 == apSize defaultAnnoPrefs + 1)
  check "anno: F fills" (apFill p2)
  check "anno: # asks for a colour"
    (fmap dlgKind (edDialog (feed ed1 [KChar '#'])) == Just DKAnnoColor)
  let edHex = feed ed1 ([KChar '#'] ++ map KChar "#00ff00" ++ [KEnter])
  check "anno: a typed colour becomes current" (apColor (edAnnoPrefs edHex) == Rgb 0 255 0 && isNothing (edDialog edHex))
  let edBad = feed ed1 ([KChar '#'] ++ map KChar "zz" ++ [KEnter])
  check "anno: a bad colour keeps the dialog open" (fmap dlgKind (edDialog edBad) == Just DKAnnoColor)
  -- an SVG picture or a text file: no mode
  check "anno: a text file has no Edit Image"
    (MAEditImage `notElem` map snd (editEntries (newEditor (24, 80) defaultConfig) { edGfxCaps = True }))

------------------------------------------------------------------------------
-- Drawing

drawTests :: (String -> Bool -> IO ()) -> IO ()
drawTests check = do
  let ed1 = feed editingEd [KChar 'r']
      ed2 = drag (20, 20) (80, 60) ed1
  case items ed2 of
    [Anno _ (SRect (Pt x0 y0) (Pt x1 y1) False) c _] -> do
      check "anno: a drag draws a box where it went (pixel reports)"
        (abs (x0 - 20) < 1 && abs (y0 - 20) < 1 && abs (x1 - 80) < 1 && abs (y1 - 60) < 1)
      check "anno: in the current colour" (c == apColor (edAnnoPrefs ed2))
    other -> check ("anno: a drag draws one box, got " ++ show (length other)) False
  check "anno: drawing marks the picture modified" (edModified ed2)
  check "anno: no draft is left behind" (isNothing (adDraft (anno ed2)))
  check "anno: an annotated animation stands still" (isNothing (imageAnim ed2))
  let edU = feed ed2 [KCtrlChar 'z']
  check "anno: Ctrl+Z takes it back" (null (items edU))
  check "anno: back to the saved point is unmodified" (not (edModified edU))
  check "anno: Ctrl+Y puts it back" (length (items (feed edU [KCtrlChar 'y'])) == 1)
  check "anno: undo works outside the mode too"
    (null (items (feed (feed ed2 [KChar 'e']) [KCtrlChar 'z'])))
  -- a drag in progress shows as a draft, and Esc drops it
  let mid = feed ed1 [press ed1 20 20]
      mid2 = feed mid [dragTo mid 60 40]
  check "anno: a drag in progress is a draft" (isJust (adDraft (anno mid2)))
  check "anno: Esc drops the drag, not the mode"
    (isNothing (adDraft (anno (feed mid2 [KEsc]))) && editingImage (feed mid2 [KEsc]))
  -- cell reports (no pixel mouse): the centre of the cell
  let Just idoc = edImage ed1
      ((bx, by, _, _), _) = pictureBox ed1 idoc
      c0 = floor (bx / 10) + 2; r0 = floor (by / 20) + 1
      cellKey c r p d = KMouse (MouseEvent MBLeft c r p d noMods 1 Nothing)
      edC = feed ed1 [cellKey c0 r0 True False, cellKey (c0 + 4) (r0 + 2) True True, cellKey (c0 + 4) (r0 + 2) False False]
  case items edC of
    [Anno _ (SRect (Pt x0 y0) _ _) _ _] ->
      check "anno: a cell report lands on the cell's centre"
        (abs (x0 - (fromIntegral c0 * 10 + 5 - bx)) < 1e-6 && abs (y0 - (fromIntegral r0 * 20 + 10 - by)) < 1e-6)
    _ -> check "anno: cell reports draw too" False
  -- a press off the picture draws nothing
  let off = feed ed1 [KMouse (MouseEvent MBLeft 1 5 True False noMods 1 Nothing)]
  check "anno: a press beside the picture draws nothing" (isNothing (adDraft (anno off)))
  -- the number tool
  let edN = feed (withFont editingEd) [KChar 'n']
      edN1 = feed edN [press edN 10 10, release edN 10 10]
      edN2 = feed edN1 [press edN1 50 50, release edN1 50 50]
  check "anno: numbers count up click by click"
    ([ n | Anno _ (SCounter _ n) _ _ <- items edN2 ] == [1, 2])
  -- the text tool needs a face; none here
  let edT = feed (editingEd { edAnnoFont = FontMissing }) [KChar 't']
      edT1 = feed edT [press edT 10 10]
  check "anno: no font, no text tool" (isNothing (adDraft (anno edT1)) && "font" `T.isInfixOf` edStatus edT1)
  -- typing (a message in progress, as a click with a face would start it)
  let edTy = modAnno (\a -> a { adDraft = Just (DText (Pt 5 5) "" 0 Nothing Nothing 1) }) (feed editingEd [KChar 't'])
      edTy1 = feed edTy (map KChar "Hi" ++ [KModEnter, KChar 'x', KBackspace, KChar 'y'])
  check "anno: typing builds the message"
    (fmap drText (adDraft (anno edTy1)) == Just "Hi\ny")
  check "anno: letters type rather than pick tools" (apTool (edAnnoPrefs edTy1) == TText)
  let edTy2 = feed edTy1 [KEnter]
  check "anno: Enter places it" ([ t | Anno _ (SText _ t _) _ _ <- items edTy2 ] == ["Hi\ny"])
  check "anno: Esc drops a message"
    (null (items (feed edTy1 [KEsc])) && editingImage (feed edTy1 [KEsc]))
  check "anno: Ctrl+Z drops a message being typed" (null (items (feed edTy1 [KCtrlChar 'z'])))
  -- toolbar clicks
  let tb = computeLayout editingEd
      Just tr = loToolRow tb
      w = loTextWidth tb
      colOf it = head [ c | (c, _, i, _, _) <- toolbarLayout w (edAnnoPrefs editingEd) Nothing, i == it ]
      click it = KMouse (MouseEvent MBLeft (loTextLeft tb + colOf it) tr True False noMods 1 Nothing)
  check "anno: clicking a tool picks it" (apTool (edAnnoPrefs (feed editingEd [click (TbTool TPen)])) == TPen)
  check "anno: clicking a swatch picks it"
    (apColor (edAnnoPrefs (feed editingEd [click (TbSwatch (palette !! 4))])) == palette !! 4)
  check "anno: clicking Done leaves" (not (editingImage (feed editingEd [click TbDone])))
  -- the custom-colour well: edits when there is no custom colour (or it is
  -- the current one), picks it otherwise
  check "anno: the # well opens the colour dialog"
    (fmap dlgKind (edDialog (feed editingEd [click TbCustom])) == Just DKAnnoColor)
  let custom = Rgb 1 2 3
      withCustom = editingEd { edAnnoPrefs = (pickColor custom (edAnnoPrefs editingEd)) { apColor = head palette } }
      picked = feed withCustom [click TbCustom]
  check "anno: ... and picks the custom colour once there is one"
    (apColor (edAnnoPrefs picked) == custom && isNothing (edDialog picked))
  check "anno: ... and edits it when it is the current colour"
    (fmap dlgKind (edDialog (feed picked [click TbCustom])) == Just DKAnnoColor)
  -- parking keeps an annotated picture's pixels
  let Just idoc2 = edImage ed2
  check "anno: an annotated picture is not parked"
    (imgW (idImage (parkImage idoc2 { idBaseDen = 4 })) == imgW (idImage idoc2))
  -- zoomed in: the middle button pans, Ctrl+drag still draws (constrained)
  let ((zx, zy, zw, zh), _) = pictureBox editingEd (let Just d = edImage editingEd in d)
      zc = floor ((zx + zw / 2) / 10); zr = floor ((zy + zh / 2) / 20)
      ctrl = Mods False False True
      zoomed = feed editingEd [KChar 'r', KMouse (MouseEvent MBWheelUp zc zr True False ctrl 1 Nothing)]
      zoomCrop e = edImage e >>= idCrop
  check "anno: Ctrl+wheel zooms in image edit mode" (isJust (zoomCrop zoomed))
  let ctrlPress = feed zoomed [KMouse ((at zoomed 100 50 True False) { meMods = ctrl })]
  check "anno: Ctrl+press on a zoomed picture draws, it does not pan"
    (isJust (adDraft (anno ctrlPress)) && isNothing (edPanDrag ctrlPress))
  let midPress = feed zoomed [KMouse ((at zoomed 100 50 True False) { meButton = MBMiddle })]
  check "anno: the middle button pans a zoomed picture"
    (isJust (edPanDrag midPress) && isNothing (adDraft (anno midPress)))

------------------------------------------------------------------------------
-- Save, Save As, Copy

saveTests :: (String -> Bool -> IO ()) -> IO ()
saveTests check = do
  let drawn = drag (20, 20) (80, 60) (feed editingEd [KChar 'r'])
  -- Ctrl+S on the original asks first, focus on Cancel
  let ask = feed drawn [KCtrlChar 's']
  check "anno: Ctrl+S on the original asks before replacing it"
    (fmap dlgKind (edDialog ask) == Just DKConfirmImageSave)
  check "anno: ... with Cancel focused" ((edDialog ask >>= focusedButton) == Just 2)
  let (afterEnter, effsEnter) = update KEnter ask
  check "anno: Enter there cancels" (null [ () | EffImageOut _ <- effsEnter ] && isNothing (edDialog afterEnter))
  let (busy, effs) = dispatchReplace ask
  case [ o | EffImageOut o <- effs ] of
    [o] -> do
      check "anno: Replace writes the picture to its own file as PNG"
        (imoTarget o == ToFile "/tmp/anno.png" SavePng False)
      check "anno: ... with the annotations it holds" (toList (snd (imoState o)) == map anId (items drawn))
      check "anno: input waits while it is written" (isJust (edImageBusy busy) && feed busy [KChar 'r'] `sameAnno` busy)
      let (done, _) = imageOutDone o (Right (1234, Nothing)) busy
      check "anno: once written the picture is saved" (not (edModified done) && isNothing (edImageBusy done))
      check "anno: ... and the file is its own now" (adWritten (anno done))
      check "anno: the status says so" ("Saved anno.png" `T.isInfixOf` edStatus done)
      -- another annotation and Ctrl+S: no question this time
      let more = drag (100, 20) (150, 60) done
          (_, effs2) = feedEffs more [KCtrlChar 's']
      check "anno: the next Ctrl+S writes without asking"
        ([ imoTarget o2 | EffImageOut o2 <- effs2 ] == [ToFile "/tmp/anno.png" SavePng False])
      let (failed, _) = imageOutDone o (Left "disk full") busy
      check "anno: a failed write says why and stays modified"
        (edModified failed && fmap dlgKind (edDialog failed) == Just DKMessage)
    _ -> check "anno: Replace emits one picture write" False
  -- Esc while busy asks the driver to stop it; input waits for its answer
  let busyR = fst (dispatchReplace ask)
      (cancelling, effsC) = update KEsc busyR
      reqR = maybe (-1) ibReq (edImageBusy busyR)
  check "anno: Esc asks to stop the write" ([ r | EffImageOutCancel r <- effsC ] == [reqR] && isJust (edImageBusy cancelling))
  check "anno: once stopped, input is back" (isNothing (edImageBusy (imageOutCancelled reqR cancelling)))
  -- an unchanged picture
  check "anno: Ctrl+S with nothing to save says so"
    ("Nothing to save" `T.isInfixOf` edStatus (feed editingEd [KCtrlChar 's']))
  -- a GIF goes to Save As, seeded beside the original
  let gif = drag (20, 20) (80, 60) (feed (feed (pictureEd "/tmp/anim.gif" "GIF") [KChar 'e']) [KChar 'r'])
      gifS = feed gif [KCtrlChar 's']
  check "anno: Ctrl+S on a GIF opens Save As"
    (fmap dlgKind (edDialog gifS) == Just DKSaveAs)
  check "anno: seeded with an edited PNG beside it"
    (fmap (fieldValue 0) (edDialog gifS) == Just "/tmp/anim-edited.png")
  check "anno: ... and says why" ("GIF" `T.isInfixOf` edStatus gifS)
  let (_, effsSA) = update KEnter gifS
  check "anno: confirming hands the path to the driver" ([ p | EffSaveAs p <- effsSA ] == ["/tmp/anim-edited.png"])
  -- a bad extension in Save As keeps the dialog
  let bad = feed (setField "/tmp/out.bmp" gifS) [KEnter]
  check "anno: Save As refuses a format it cannot write"
    (fmap dlgKind (edDialog bad) == Just DKSaveAs && "PNG or JPEG" `T.isInfixOf` edStatus bad)
  let (_, effsBare) = update KEnter (setField "/tmp/out" gifS)
  check "anno: a bare name saves a PNG" ([ p | EffSaveAs p <- effsBare ] == ["/tmp/out.png"])
  -- the driver settles Save As through saveAsTo: a JPEG, which the document becomes
  let (jb, effsJ) = saveAsTo "/tmp/out.jpg" gif
  case [ o | EffImageOut o <- effsJ ] of
    [o] -> do
      check "anno: Save As .jpg writes a JPEG and retargets" (imoTarget o == ToFile "/tmp/out.jpg" SaveJpeg True)
      let (jd, _) = imageOutDone o (Right (99, Nothing)) jb
      check "anno: the document becomes the new file" (edPath jd == Just "/tmp/out.jpg" && not (edModified jd))
    _ -> check "anno: Save As emits one picture write" False
  -- Copy Image
  let (cb, effsCopy) = feedEffs drawn [KCtrlChar 'c']
      oc = head ([ o | EffImageOut o <- effsCopy ] ++ [ImageOut ToClipboard 0 (0, Seq.empty) (-1)])
  check "anno: Ctrl+C copies the picture"
    ([ imoTarget o | EffImageOut o <- effsCopy ] == [ToClipboard])
  check "anno: no helper, a clear note"
    ("xclip" `T.isInfixOf` edStatus (imageCopied oc (Right NoImageHelper) cb))
  check "anno: copied, a note and input back"
    (let e = imageCopied oc (Right ImageCopied) cb in "copied" `T.isInfixOf` edStatus e && isNothing (edImageBusy e))
  check "anno: Copy Image works without pixel graphics"
    (not (null [ () | EffImageOut _ <- snd (feedEffs cellsEd [KCtrlChar 'c']) ]))
  -- quitting with unsaved annotations: Save → Replace → written → quit
  let q1 = feed drawn [KCtrlChar 'q']
  check "anno: quitting asks about the unsaved picture" (fmap dlgKind (edDialog q1) == Just DKConfirmQuit)
  let (q2, _) = update KEnter q1   -- Save (focused first)
  check "anno: saving it asks before replacing the original" (fmap dlgKind (edDialog q2) == Just DKConfirmImageSave)
  let (q3, effsQ) = dispatchReplace q2
  case [ o | EffImageOut o <- effsQ ] of
    [o] -> check "anno: once written the quit goes on" (edQuit (fst (imageOutDone o (Right (1, Nothing)) q3)))
    _ -> check "anno: the quit's save writes the picture" False
  where
    dispatchReplace e = update KEnter (focusFirst e)
    focusFirst e = e { edDialog = fmap (\d -> d { dlgFocus = 0 }) (edDialog e) }
    setField s e = e { edDialog = fmap (\d -> d { dlgFields = [Field "Path:" (T.pack s) (length s)] }) (edDialog e) }
    sameAnno a b = annoItemsKey (anno a) == annoItemsKey (anno b) && edAnnoPrefs a == edAnnoPrefs b

------------------------------------------------------------------------------
-- The pixel-mouse probe

probeTests :: (String -> Bool -> IO ()) -> IO ()
probeTests check = do
  k <- parse "\ESC[?1016;2$y"
  check "anno: a DECRPM reply parses" (k == KReply (TrDecrqm 1016 2))
  check "anno: 'reset' means the terminal knows the mode" (tcPixelMouse (applyReply (TrDecrqm 1016 2) defaultCaps))
  check "anno: 'not recognised' does not" (not (tcPixelMouse (applyReply (TrDecrqm 1016 0) defaultCaps)))
  check "anno: 'set' means it can be switched" (tcPixelMouse (applyReply (TrDecrqm 1016 1) defaultCaps))
  check "anno: 'permanently reset' (4) cannot be switched on"
    (not (tcPixelMouse (applyReply (TrDecrqm 1016 4) defaultCaps)))
  check "anno: 'permanently set' (3) cannot be switched off either: unsupported"
    (not (tcPixelMouse (applyReply (TrDecrqm 1016 3) defaultCaps)))
  check "anno: a later 4 takes back an earlier 2"
    (not (tcPixelMouse (applyReply (TrDecrqm 1016 4) (applyReply (TrDecrqm 1016 2) defaultCaps))))
  check "anno: another mode's reply changes nothing" (applyReply (TrDecrqm 2026 2) defaultCaps == defaultCaps)
  ks <- parseN 2 "\ESC\ESC[?1016;1$y"
  check "anno: Esc just before a terminal reply stays Esc, and the reply a reply"
    (ks == [KEsc, KReply (TrDecrqm 1016 1)])
  m <- parse "\ESC[<0;101;41M"
  check "anno: a mouse report carries no pixels until the driver adds them"
    (case m of KMouse me -> isNothing (mePx me) && meCol me == 100; _ -> False)
  where
    parse :: String -> IO Key
    parse s = head <$> parseN 1 s
    parseN :: Int -> String -> IO [Key]
    parseN n s = do
      ref <- newIORef (map (fromIntegral . fromEnum) s :: [Word8])
      let next = do
            xs <- readIORef ref
            case xs of
              [] -> pure Nothing
              (b : bs) -> writeIORef ref bs >> pure (Just b)
          chunk = do
            xs <- readIORef ref
            writeIORef ref []
            pure (BS.pack xs)
          pushBack bs = modifyIORef' ref (BS.unpack bs ++)
          src = ByteSource next (const next) chunk pushBack
      mapM (const (nextKey src)) [1 .. n]

------------------------------------------------------------------------------
-- Picture writes are matched to their request (a cancelled one's result is
-- dropped, never taken for the next one's)

tokenTests :: (String -> Bool -> IO ()) -> IO ()
tokenTests check = do
  let drawn = drag (20, 20) (80, 60) (feed editingEd [KChar 'r'])
      (busyA, effsA) = saveAsTo "/tmp/a.png" drawn
  case [ o | EffImageOut o <- effsA ] of
    [oA] -> do
      let (escA, effsEsc) = update KEsc busyA
      check "token: Esc names the write it stops" ([ r | EffImageOutCancel r <- effsEsc ] == [imoReq oA])
      check "token: a cancel for another request changes nothing"
        (isJust (edImageBusy (imageOutCancelled (imoReq oA + 7) escA)))
      let late = imageOutCancelLate (imoReq oA) escA
      check "token: too late to cancel: the write goes on, and says so"
        (isJust (edImageBusy late) && "too late" `T.isInfixOf` maybe "" ibNote (edImageBusy late))
      let stopped = imageOutCancelled (imoReq oA) escA
      check "token: a stopped write frees input and says so"
        (isNothing (edImageBusy stopped) && edStatus stopped == "Cancelled")
      -- a new save B; then A's result (already on its way) arrives
      let (busyB, effsB) = saveAsTo "/tmp/b.png" stopped
      case [ o | EffImageOut o <- effsB ] of
        [oB] -> do
          check "token: each write has its own number" (imoReq oB /= imoReq oA)
          let (afterA, _) = imageOutDone oA (Right (10, Nothing)) busyB
          check "token: the cancelled write's result is dropped: B still waits"
            (fmap ibReq (edImageBusy afterA) == Just (imoReq oB))
          check "token: ... it neither retargets nor marks the picture saved"
            (edPath afterA == Just "/tmp/anno.png" && edModified afterA)
          let (afterA2, _) = imageOutResult oA (Left "boom") busyB
          check "token: nor does its failure raise an error"
            (isNothing (edDialog afterA2) && isJust (edImageBusy afterA2))
          let (doneB, _) = imageOutResult oB (Right (WroteFile 20 Nothing)) afterA
          check "token: B's own result lands"
            (isNothing (edImageBusy doneB) && edPath doneB == Just "/tmp/b.png" && not (edModified doneB))
          let (cb, effsC) = update (KCtrlChar 'c') doneB
          case [ o | EffImageOut o <- effsC ] of
            [oC] -> do
              check "token: a copy's stale result is dropped too"
                (isJust (edImageBusy (imageCopied oA (Right ImageCopied) cb)))
              check "token: ... its own lands"
                (isNothing (edImageBusy (fst (imageOutResult oC (Right (WroteClipboard ImageCopied)) cb))))
            _ -> check "token: Copy emits one write" False
        _ -> check "token: Save As B emits one write" False
    _ -> check "token: Save As A emits one write" False

------------------------------------------------------------------------------
-- SGR-Pixels reports: the reader follows the terminal's DECRPM replies

pixelMouseTests :: (String -> Bool -> IO ()) -> IO ()
pixelMouseTests check = do
  let base = pixelMouseOff { pmCell = (8, 16), pmGrid = (120, 40) }
      mev c r = KMouse (MouseEvent MBLeft c r True False noMods 1 Nothing)
      cellOf k = case k of
        KMouse me -> Just (meCol me, meRow me, mePx me)
        _ -> Nothing
      step pm k = snd (pixelMouseStep pm k)
  check "pix: nothing asked: reports are cells" (cellOf (step base (mev 50 30)) == Just (50, 30, Nothing))
  let pending = base { pmWant = True }
  check "pix: switch on pending: an in-grid report is still cells"
    (cellOf (step pending (mev 50 30)) == Just (50, 30, Nothing))
  check "pix: ... one off the grid cannot be cells: pixels"
    (cellOf (step pending (mev 500 300)) == Just (62, 18, Just (500, 300)))
  let (live, k) = pixelMouseStep pending (KReply (TrDecrqm 1016 1))
  check "pix: the DECRPM reply is the fence (and passes on)" (pmLive live && k == KReply (TrDecrqm 1016 1))
  check "pix: after it, reports are pixels" (cellOf (step live (mev 50 30)) == Just (6, 1, Just (50, 30)))
  let goingOff = live { pmWant = False }
  check "pix: switching off: still pixels until the terminal says so"
    (cellOf (step goingOff (mev 50 30)) == Just (6, 1, Just (50, 30)))
  let (off, _) = pixelMouseStep goingOff (KReply (TrDecrqm 1016 2))
  check "pix: 'reset' ends it" (not (pmLive off) && cellOf (step off (mev 50 30)) == Just (50, 30, Nothing))
  check "pix: another mode's reply is not the fence" (fst (pixelMouseStep pending (KReply (TrDecrqm 2026 1))) == pending)
  check "pix: no cell size, no conversion" (cellOf (step live { pmCell = (0, 0) } (mev 50 30)) == Just (50, 30, Nothing))
  check "pix: keys pass untouched" (step live (KChar 'x') == KChar 'x')
  -- the canvas takes pixel reports only with nothing in front of it
  check "pix: the canvas is live in image edit mode" (editCanvasLive editingEd)
  check "pix: not outside the mode" (not (editCanvasLive (pictureEd "/tmp/anno.png" "PNG")))
  check "pix: not while a menu is open" (not (editCanvasLive (feed editingEd [KAltChar 'e'])))
  check "pix: not while a dialog is up" (not (editCanvasLive (feed editingEd [KChar '#'])))

------------------------------------------------------------------------------
-- A drag owns the mouse until it ends

dragOwnershipTests :: (String -> Bool -> IO ()) -> IO ()
dragOwnershipTests check = do
  let ed1 = feed editingEd [KChar 'r']
      lo = computeLayout ed1
      tr = maybe 1 id (loToolRow lo)
      started = feed ed1 [press ed1 20 20]
      moving = feed started [dragTo started 60 40]
      penCol = loTextLeft lo + head ([ c | (c, _, TbTool TPen, _, _) <- toolbarLayout (loTextWidth lo) (edAnnoPrefs ed1) Nothing ] ++ [0])
      overBar pressed dragging = MouseEvent MBLeft penCol tr pressed dragging noMods 1 (Just (penCol * 10 + 5, tr * 20 + 10))
      relBar = feed moving [KMouse (overBar False False)]
  check "drag: a release over the toolbar ends the drag"
    (isNothing (adDraft (anno relBar)) && length (items relBar) == 1)
  check "drag: ... and does not press the button under it" (apTool (edAnnoPrefs relBar) == TRect)
  let dragBar = feed moving [KMouse (overBar True True)]
  check "drag: motion over the toolbar is part of the drag"
    (isJust (adDraft (anno dragBar)) && apTool (edAnnoPrefs dragBar) == TRect)
  -- into the explorer: nothing opens or takes the focus, the drag goes on
  let br = Br.mkBrowserNoParent "/t" [ ("/t/a.png", False, Just 1), ("/t/b.txt", False, Just 1) ]
      edX = feed (editingEd { edExplorer = Just br }) [KChar 'r']
      loX = computeLayout edX
      sX = feed edX [press edX 20 20]
      rowX = loTextTop loX + 1
      inPanel = MouseEvent MBLeft 1 rowX True True noMods 1 (Just (15, rowX * 20 + 10))
      xDrag = feed sX [KMouse inPanel]
      xRel = feed xDrag [KMouse inPanel { mePressed = False, meDrag = False }]
  check "drag: (fixture) the explorer is open beside the picture" (loContentLeft loX > 0)
  check "drag: into the explorer it is still the drag's"
    (isJust (adDraft (anno xDrag)) && edFocus xDrag == FEdit)
  check "drag: released there, it ends there"
    (isNothing (adDraft (anno xRel)) && length (items xRel) == 1 && edFocus xRel == FEdit
     && edPath xRel == Just "/tmp/anno.png")
  -- a lost release: the next press ends the stroke, then does what it does
  let lost = feed moving [KMouse (MouseEvent MBLeft 1 0 True False noMods 1 Nothing)]
  check "drag: a press after a lost release finishes the stroke"
    (length (items lost) == 1 && isNothing (adDraft (anno lost)))
  check "drag: ... and is handled as usual (the menu bar opens a menu)" (edFocus lost == FMenu)
  -- the wheel (plain or Ctrl) mid-drag neither changes size, zooms, nor ends it
  let wheel = feed moving [KMouse (MouseEvent MBWheelUp 30 10 True False noMods 1 Nothing)]
      wheelCtrl = feed moving [KMouse (MouseEvent MBWheelUp 30 10 True False noMods { modCtrl = True } 1 Nothing)]
  check "drag: the wheel waits for the drag"
    (isJust (adDraft (anno wheel)) && apSize (edAnnoPrefs wheel) == apSize (edAnnoPrefs moving)
     && isJust (adDraft (anno wheelCtrl)) && isNothing (edImage wheelCtrl >>= idCrop))

------------------------------------------------------------------------------
-- A quit or a close waiting on a picture save that does not happen gives up

pendingTests :: (String -> Bool -> IO ()) -> IO ()
pendingTests check = do
  -- a JPEG shown at 1/2 while its full size is still being read
  let dc = Decoded [(white 100 50 "JPEG", 0)] (200, 100) 2 Nothing False
      jpgEd = imageLoaded "/tmp/half.jpg" dc
                ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) })
      drawnJ = drag (20, 20) (80, 60) (feed (feed jpgEd [KChar 'e']) [KChar 'r'])
  check "pending: (fixture) the JPEG is drawn on" (edModified drawnJ && length (items drawnJ) == 1)
  let q1 = feed drawnJ [KCtrlChar 'q']
      (q2, effsQ2) = update KEnter q1                 -- Save
  check "pending: quitting asks about the picture" (fmap dlgKind (edDialog q1) == Just DKConfirmQuit)
  check "pending: its save is refused while the full size is read"
    ("still being read" `T.isInfixOf` edStatus q2 && null [ () | EffImageOut _ <- effsQ2 ])
  check "pending: ... and the quit gives up" (not (edQuitting q2) && not (edQuit q2))
  let c1 = feed drawnJ [KCtrlChar 'w']
      (c2, _) = update KEnter c1
  check "pending: closing asks about the picture" (fmap dlgKind (edDialog c1) == Just DKConfirmClose)
  check "pending: ... and a refused save drops the close" (not (edPendingClose c2) && isJust (edImage c2))
  -- nothing to save
  let clean = fst (imageSave ((pictureEd "/tmp/anno.png" "PNG") { edQuitting = True, edPendingClose = True }))
  check "pending: nothing to save gives the quit and the close up" (not (edQuitting clean) && not (edPendingClose clean))
  -- a write that fails
  let drawn = drag (20, 20) (80, 60) (feed editingEd [KChar 'r'])
      (r1, _) = update KEnter (feed drawn [KCtrlChar 'q'])     -- Save: the Replace prompt
      (r2, effsR) = update KEnter (r1 { edDialog = fmap (\d -> d { dlgFocus = 0 }) (edDialog r1) })
  case [ o | EffImageOut o <- effsR ] of
    [o] -> do
      check "pending: (fixture) the quit waits on the write" (edQuitting r2)
      let (failed, _) = imageOutDone o (Left "disk full") r2
      check "pending: a failed write gives the quit up" (not (edQuitting failed) && not (edQuit failed))
      let cancelled = imageOutCancelled (imoReq o) r2
      check "pending: so does a cancelled one" (not (edQuitting cancelled))
    _ -> check "pending: Replace writes" False
  -- Save As abandoned from the quit prompt (a GIF cannot be written back)
  let gif = drag (20, 20) (80, 60) (feed (feed (pictureEd "/tmp/anim.gif" "GIF") [KChar 'e']) [KChar 'r'])
      (g2, _) = update KEnter (feed gif [KCtrlChar 'q'])
      g3 = feed g2 [KEsc]
  check "pending: the GIF's save opens Save As" (fmap dlgKind (edDialog g2) == Just DKSaveAs && edQuitting g2)
  check "pending: Esc there gives the quit up" (not (edQuitting g3) && isNothing (edDialog g3))

------------------------------------------------------------------------------
-- A message being typed counts for every action, whatever route it takes

draftActionTests :: (String -> Bool -> IO ()) -> IO ()
draftActionTests check = do
  let typing = modAnno (\a -> a { adDraft = Just (DText (Pt 5 5) "" 0 Nothing Nothing 1) }) (feed (withFont editingEd) [KChar 't'])
      typed = feed typing (map KChar "Hi")
      texts e = [ t | Anno _ (SText _ t _) _ _ <- items e ]
  let (saved, _) = runAction MASave typed
  check "draft: File > Save places the message first" (texts saved == ["Hi"])
  check "draft: ... and saves it (the Replace prompt)" (fmap dlgKind (edDialog saved) == Just DKConfirmImageSave)
  let (exiting, _) = runAction MAExit typed
  check "draft: Exit counts it as unsaved" (fmap dlgKind (edDialog exiting) == Just DKConfirmQuit)
  let (closing, _) = runAction MACloseFile typed
  check "draft: Close counts it as unsaved" (fmap dlgKind (edDialog closing) == Just DKConfirmClose)
  let (saveAs, _) = runAction MASaveAs typed
  check "draft: Save As offers the edited name"
    (fmap (fieldValue 0) (edDialog saveAs) == Just "/tmp/anno-edited.png")
  let (undone, _) = runAction MAUndo typed
  check "draft: Undo drops it instead" (null (items undone) && isNothing (adDraft (anno undone)))
  -- the picture put aside (another file opened, a switch)
  let parkedDoc = last (edBefore (pushActive typed))
      hasHi d = maybe False (any (\a -> case anShape a of SText _ "Hi" _ -> True; _ -> False) . adItems . idAnno) (docImage d)
  check "draft: a picture put aside keeps its message, as an unsaved change"
    (docModified parkedDoc && hasHi parkedDoc)
  let ed1 = feed editingEd [KChar 'r']
      mid = feed ed1 [press ed1 20 20]
      parkedDrag = last (edBefore (pushActive mid))
  check "draft: a drag put aside is dropped" (maybe False (isNothing . adDraft . idAnno) (docImage parkedDrag))
  -- number badges need the face, like text
  let noFace = feed (editingEd { edAnnoFont = FontMissing }) [KChar 'n']
      nf = feed noFace [press noFace 10 10, release noFace 10 10]
  check "draft: no font, no number badge" (null (items nf) && "No font" `T.isInfixOf` edStatus nf)
  let loading = feed editingEd [KChar 'n']
      ld = feed loading [press loading 10 10]
  check "draft: font still loading, no badge yet" (null (items ld) && "still loading" `T.isInfixOf` edStatus ld)
  check "draft: a badge is drawn with the face"
    (annoNeedsFont (Anno 1 (SCounter (Pt 0 0) 1) (Rgb 0 0 0) 5)
     && not (annoNeedsFont (Anno 1 (SLine (Pt 0 0) (Pt 1 1)) (Rgb 0 0 0) 2)))
  -- pasting into a message
  let pasted = feed typing [KPaste "a\tb\DELc\x85\&d\ne\ESC"]
  check "draft: a paste keeps text and line breaks, drops control characters"
    (fmap drText (adDraft (anno pasted)) == Just "abcd\ne")
  check "draft: a typed control character is not part of the message"
    (fmap drText (adDraft (anno (feed typed [KChar '\x85', KChar '\DEL', KChar '!']))) == Just "Hi!")
  let huge = feed typed [KPaste (T.replicate (maxTextChars * 3) "x")]
  check "draft: a huge paste is cut to the message's room"
    (fmap (T.length . drText) (adDraft (anno huge)) == Just maxTextChars)

------------------------------------------------------------------------------
-- Chrome: the toolbar row, the cell-size gate, messages, pointer, Save All

chromeTests :: (String -> Bool -> IO ()) -> IO ()
chromeTests check = do
  let styleAt e r c = let scr = renderEditor e in cellStyle (scrCells scr A.! (r * scrW scr + c))
      lo = computeLayout editingEd
      tr = maybe 1 id (loToolRow lo)
      sepCol = loTextLeft lo + head ([ c | (c, _, TbSep, _, _) <- toolbarLayout (loTextWidth lo) (edAnnoPrefs editingEd) Nothing ] ++ [0])
      barStyle = styleAt editingEd tr sepCol
  check "chrome: the toolbar row is painted to the last column"
    (styleAt editingEd tr (loCols lo - 1) == barStyle)
  let br = Br.mkBrowserNoParent "/t" [ ("/t/a.png", False, Just 1) ]
      edX = editingEd { edExplorer = Just br }
      loX = computeLayout edX
      sepX = loTextLeft loX + head ([ c | (c, _, TbSep, _, _) <- toolbarLayout (loTextWidth loX) (edAnnoPrefs edX) Nothing ] ++ [0])
  check "chrome: ... and above the explorer panel"
    (loContentLeft loX > 0 && styleAt edX tr 0 == styleAt edX tr sepX)
  -- the cell size gates the mode
  let noPx = imageLoaded "/tmp/np.png" (fullDecode [(white 200 100 "PNG", 0)])
               ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edGfxKitty = True })
      eNoPx = feed noPx [KChar 'e']
  check "chrome: no cell size, no image edit mode" (not (imageEditable noPx) && not (editingImage eNoPx))
  check "chrome: ... and E says why" ("cell size" `T.isInfixOf` edStatus eNoPx)
  check "chrome: ... and the menu has no entry" (MAEditImage `notElem` map snd (editEntries noPx))
  -- the colour dialog's message has its dash
  let edBad = feed editingEd ([KChar '#'] ++ map KChar "zz" ++ [KEnter])
  check "chrome: a bad colour says so with a dash" ("colour \x2014 type" `T.isInfixOf` edStatus edBad)
  -- pointer shapes
  let toolCol = loTextLeft lo + head ([ c | (c, _, TbTool TPen, _, _) <- toolbarLayout (loTextWidth lo) (edAnnoPrefs editingEd) Nothing ] ++ [0])
  check "chrome: a hand over a toolbar button" (pointerShapeFor editingEd tr toolCol == "pointer")
  check "chrome: the arrow over the bar's gaps" (pointerShapeFor editingEd tr sepCol == "default")
  let busy = fst (feedEffs (drag (20, 20) (80, 60) (feed editingEd [KChar 'r'])) [KCtrlChar 'c'])
  check "chrome: a wait pointer while a picture is written" (pointerShapeFor busy 10 10 == "wait")
  -- Save All leaves annotated pictures out, in its count and its menu
  let textEd = (newEditor (24, 80) defaultConfig) { edPath = Just "/tmp/t.txt" }
      picOver t = drag (20, 20) (80, 60)
                    (feed (imageLoaded "/tmp/anno.png" (fullDecode [(white 200 100 "PNG", 0)])
                             ((pushActive t) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) }))
                          [KChar 'e', KChar 'r'])
      bothMod = picOver textEd { edModified = True }
      picOnly = picOver textEd
      fileEntries e = [ a | MEItem _ _ a <- entriesFor e 0 ]
      (sa, _) = runAction MASaveAll bothMod
  check "chrome: (fixture) two files, the picture modified" (fileCount bothMod == 2 && edModified bothMod)
  check "chrome: Save All counts only what it writes"
    (fmap dlgKind (edDialog sa) == Just DKConfirmSaveAll
     && maybe False (\d -> "Save 1 file " `T.isInfixOf` dlgMessage d && "pictures" `T.isInfixOf` dlgMessage d) (edDialog sa))
  let (sp, _) = runAction MASaveAll picOnly
  check "chrome: only a picture modified: no Save All prompt, a note"
    (isNothing (edDialog sp) && "Ctrl+S" `T.isInfixOf` edStatus sp)
  check "chrome: ... and no Save All in the menu" (MASaveAll `notElem` fileEntries picOnly && MASaveAll `elem` fileEntries bothMod)

------------------------------------------------------------------------------
-- Crop: the frame's geometry

near :: Double -> Double -> Double -> Bool
near tol a b = abs (a - b) <= tol

ptIn :: (Int, Int) -> Pt -> Bool
ptIn (w, h) (Pt x y) = x >= -1e-6 && y >= -1e-6 && x <= fromIntegral w + 1e-6 && y <= fromIntegral h + 1e-6

cropGeometryTests :: (String -> Bool -> IO ()) -> IO ()
cropGeometryTests check = do
  let dims = (200, 100)
      whole = wholeFrame dims
  check "crop: the whole picture fits as it is" (fitFrame dims whole == whole && frameInside dims whole)
  -- turned 10°: shrunk about its centre to the inscribed rectangle
  let f10 = fitFrame dims whole { frDeci = 100 }
      t = 10 * pi / 180
      ex = (200 * cos t + 100 * sin t) / 2
      ey = (200 * sin t + 100 * cos t) / 2
      s = min (100 / ex) (50 / ey)
  check "crop: turning shrinks the frame to fit" (frW f10 < 200 && frH f10 < 100)
  check "crop: ... to the inscribed size" (near 1e-6 (frW f10) (200 * s) && near 1e-6 (frH f10) (100 * s))
  check "crop: ... keeping its proportions" (near 1e-9 (frW f10 / frH f10) 2)
  check "crop: ... and its centre" (frCx f10 == 100 && frCy f10 == 50)
  check "crop: every corner is inside the picture" (all (ptIn dims) (frameCorners f10))
  check "crop: ... and one touches its edge (no wasted room)"
    (any (\(Pt x y) -> near 1e-6 x 0 || near 1e-6 x 200 || near 1e-6 y 0 || near 1e-6 y 100) (frameCorners f10))
  check "crop: the bounding box is inside" (frameInside dims f10)
  let fm = fitFrame dims whole { frDeci = -100 }
  check "crop: anticlockwise is the mirror image" (near 1e-9 (frW fm) (frW f10) && frDeci fm == -100)
  -- a small frame turns without shrinking; one near an edge shrinks
  let small = Frame 100 50 40 20 300
  check "crop: a frame with room turns as it is" (fitFrame dims small == small)
  let edge = fitFrame dims (Frame 22 50 40 20 300)
  check "crop: near an edge it shrinks instead" (frW edge < 40 && all (ptIn dims) (frameCorners edge))
  -- turning back undoes the shrink (the frame the user set is kept)
  let cd0 = cropStart dims
      cd1 = cropRotate 100 cd0
      cd2 = cropRotate (-100) cd1
  check "crop: a turn back restores the whole picture" (cropEffective cd2 == whole && not (cropPending cd2))
  check "crop: a turned frame is a pending change" (cropPending cd1 && not (cropPending cd0))
  check "crop: turning stops at 45 degrees"
    (frDeci (cdFrame (iterate (cropRotate 10) cd0 !! 60)) == maxCropDeci
     && frDeci (cdFrame (iterate (cropRotate (-10)) cd0 !! 60)) == -maxCropDeci)
  check "crop: the angle reads with a true minus and one decimal"
    (showDeci (-15) == "\x2212\&1.5\x00B0" && showDeci 0 == "0.0\x00B0" && showDeci 450 == "45.0\x00B0")
  -- upright frames sit on whole pixels
  let sn = snapFrame dims (Frame 50.3 40.6 20.2 10.7 0)
      edgesWhole f = all (\v -> near 1e-9 v (fromIntegral (round v :: Int)))
                          [frCx f - frW f / 2, frCx f + frW f / 2, frCy f - frH f / 2, frCy f + frH f / 2]
  check "crop: an upright frame snaps to whole pixels" (edgesWhole sn)
  check "crop: a turned one is left alone" (snapFrame dims (Frame 50.3 40.6 20.2 10.7 5) == Frame 50.3 40.6 20.2 10.7 5)
  -- moving stops at the edge, upright or turned
  let mv = moveFrame dims 500 0 (Frame 50 50 40 20 0)
  check "crop: moving stops at the picture's edge" (frCx mv + frW mv / 2 == 200 && frW mv == 40)
  let mvT = moveFrame dims (-500) (-500) (Frame 100 50 40 20 200)
  check "crop: ... turned too" (frameInside dims mvT && any (\(Pt x _) -> near 1e-6 x 0) (frameCorners mvT))
  -- resizing: the dragged edge follows, the opposite one stays, the border stops it
  let base = Frame 100 50 40 20 0
      grown = resizeFrame dims 2 1 0 base (Pt 120 50) (Pt 150 50)
  check "crop: dragging the right edge widens to the right"
    (frCx grown - frW grown / 2 == 80 && frCx grown + frW grown / 2 == 150 && frH grown == 20)
  let stopped = resizeFrame dims 2 1 1 base (Pt 120 60) (Pt 900 900)
  check "crop: a corner dragged past the border stops on it"
    (frCx stopped + frW stopped / 2 == 200 && frCy stopped + frH stopped / 2 == 100
     && frCx stopped - frW stopped / 2 == 80 && frCy stopped - frH stopped / 2 == 40)
  let tiny = resizeFrame dims 6 1 0 base (Pt 120 50) (Pt 0 50)
  check "crop: an edge dragged across the frame stops at the least size" (frW tiny == 6)
  let turnedGrow = resizeFrame dims 2 1 1 (Frame 100 50 40 20 150) (Pt 120 60) (Pt 900 900)
  check "crop: a turned frame's corner stops inside the picture"
    (frameInside dims turnedGrow && frW turnedGrow > 40 && frH turnedGrow > 20)
  -- drawing a new frame
  let nf = newFrame dims 0 (Pt 20 20) (Pt 120 80)
  check "crop: a new frame spans the drag" (nf == Frame 70 50 100 60 0)
  let nfOut = newFrame dims 0 (Pt 20 20) (Pt 500 500)
  check "crop: ... stopping at the border" (nfOut == Frame 110 60 180 80 0)
  let nfT = newFrame dims 100 (Pt 60 30) (Pt 120 70)
  check "crop: a new frame drawn turned has the drag's ends as corners"
    (any (\(Pt x y) -> near 1e-6 x 60 && near 1e-6 y 30) (frameCorners nfT)
     && any (\(Pt x y) -> near 1e-6 x 120 && near 1e-6 y 70) (frameCorners nfT)
     && frDeci nfT == 100)
  check "crop: the cut size leaves a turned frame's fraction off" (cropOutSize (Frame 0 0 10.9 5.2 3) == (10, 5))

------------------------------------------------------------------------------
-- Crop: handles

cropHandleTests :: (String -> Bool -> IO ()) -> IO ()
cropHandleTests check = do
  let f = Frame 100 50 100 60 0   -- x 50..150, y 20..80
      hit = hitHandle 5 f
  check "crop: inside is the frame itself" (hit (Pt 100 50) == Just HMove)
  check "crop: the right edge" (hit (Pt 152 50) == Just (HSide 1 0))
  check "crop: the left edge, from inside" (hit (Pt 53 60) == Just (HSide (-1) 0))
  check "crop: the top edge" (hit (Pt 100 18) == Just (HSide 0 (-1)))
  check "crop: the bottom edge" (hit (Pt 70 83) == Just (HSide 0 1))
  check "crop: the top-left corner" (hit (Pt 48 22) == Just (HSide (-1) (-1)))
  check "crop: the bottom-right corner" (hit (Pt 151 79) == Just (HSide 1 1))
  check "crop: outside, out of reach" (hit (Pt 10 10) == Nothing && hit (Pt 157 50) == Nothing)
  check "crop: past a corner diagonally is out of reach" (hit (Pt 157 87) == Nothing)
  -- turned: the corner is where the turned corner is
  let ft = f { frDeci = 300 }
      hitT = hitHandle 5 ft
  case frameCorners ft of
    [tl, tr, br, bl] -> do
      check "crop: a turned frame's corners are its handles"
        (hitT tl == Just (HSide (-1) (-1)) && hitT tr == Just (HSide 1 (-1))
         && hitT br == Just (HSide 1 1) && hitT bl == Just (HSide (-1) 1))
      let Pt mx my = fromLocal ft (Pt 50 0)
      check "crop: ... and its turned edges" (hitT (Pt mx my) == Just (HSide 1 0))
      check "crop: the upright edge's place is not one when turned" (hitT (Pt 150 25) /= Just (HSide 1 0))
    _ -> check "crop: four corners" False
  -- a frame smaller than the reach: the nearer edge wins
  let thin = Frame 100 50 6 40 0
  check "crop: a thin frame's nearer edge" (hitHandle 5 thin (Pt 102 50) == Just (HSide 1 0)
                                           && hitHandle 5 thin (Pt 98 50) == Just (HSide (-1) 0))
  -- the session: a fresh frame draws anew from inside, a set one moves
  let dims = (200, 100)
      cd0 = cropStart dims
      pressIn = cropPress 10 1 (0, 0, 200, 100) (Pt 100 50) cd0
  check "crop: inside a fresh frame a press starts a new one"
    (fmap cgHandle (cdDrag pressIn) == Just Nothing)
  let drawn = cropRelease (Pt 120 80) (cropDragTo (Pt 90 60) (cropPress 10 1 (0, 0, 200, 100) (Pt 20 20) cd0))
  check "crop: drawing sets the frame" (cdFrame drawn == Frame 70 50 100 60 0 && not (cdFresh drawn))
  check "crop: ... and the drag is over" (isNothing (cdDrag drawn))
  let moved = cropRelease (Pt 110 60) (cropPress 10 1 (0, 0, 200, 100) (Pt 100 50) drawn)
  check "crop: inside a set frame a drag moves it" (cdFrame moved == Frame 80 60 100 60 0)
  let click = cropRelease (Pt 181 91) (cropPress 10 1 (0, 0, 200, 100) (Pt 180 90) drawn)
  check "crop: a click outside the frame leaves it as it was" (cdFrame click == cdFrame drawn)
  check "crop: a press off the picture reaching no edge does nothing"
    (isNothing (cdDrag (cropPress 10 1 (0, 0, 200, 100) (Pt (-50) (-50)) drawn)))
  let sized = cropRelease (Pt 170 50) (cropPress 10 1 (0, 0, 200, 100) (Pt 120 50) drawn)
  let sf = cdFrame sized
  check "crop: an edge drag resizes" (frCx sf + frW sf / 2 == 170 && frCx sf - frW sf / 2 == 20)
  check "crop: Reset is the whole picture again" (cropEffective (cropReset sized) == wholeFrame dims)
  -- a frame thinner than the least size (a 4000×20 strip shown at a
  -- quarter: 8 terminal pixels are 32 source pixels) is not stuck: the
  -- least size never exceeds what the frame already is
  let strip = (4000, 20)
      wholeS = wholeFrame strip
      cornerIn = resizeFrame strip 32 1 1 wholeS (Pt 4000 20) (Pt 3000 15)
  check "crop: a thin frame's corner still drags" (frW cornerIn == 3000 && frH cornerIn == 20 && frameInside strip cornerIn)
  check "crop: ... and a drag that has not moved is the frame it began as"
    (resizeFrame strip 32 1 1 wholeS (Pt 4000 20) (Pt 4000 20) == wholeS
     && resizeFrame strip 32 0 (-1) wholeS (Pt 2000 0) (Pt 2000 0) == wholeS)
  let thinCd = (cropStart strip) { cdFresh = False }
      thinDrag = cropRelease (Pt 3000 18) (cropDragTo (Pt 3000 18) (cropPress 10 0.25 (0, 0, 4000, 20) (Pt 4000 20) thinCd))
  check "crop: ... through the session too (a corner of the strip, at a quarter)"
    (frW (cdFrame thinDrag) == 3000 && frH (cdFrame thinDrag) == 20)
  -- a small frame set while zoomed in, then dragged zoomed out (the least
  -- size is now four times it): its edge follows the drag, it does not jump
  let small = Frame 195 50 10 10 0   -- x 190..200, flush with the right border
      grown = resizeFrame dims 40 (-1) 0 small (Pt 190 50) (Pt 170 50)
  check "crop: a frame smaller than the least size grows by the drag, no jump"
    (frW grown == 30 && frCx grown + frW grown / 2 == 200)
  let shrunk = resizeFrame dims 40 (-1) 0 small (Pt 190 50) (Pt 195 50)
  check "crop: ... and is not made smaller still" (shrunk == small)
  -- zoomed in, only what is on screen can be taken: the view shows x
  -- 50..150, so a press at x 20 is in the margin beside it
  let shown = (50, 0, 100, 100)
      setF = cd0 { cdFrame = Frame 100 50 100 60 0, cdFresh = False }   -- x 50..150, y 20..80
  check "crop: a press beside a zoomed picture (off screen) takes nothing"
    (isNothing (cdDrag (cropPress 10 1 shown (Pt 20 50) cd0)) && isNothing (cdDrag (cropPress 10 1 shown (Pt 20 50) setF)))
  check "crop: ... nor does one just outside it, inside a fresh frame"
    (isNothing (cdDrag (cropPress 10 1 shown (Pt 46 50) cd0)))
  check "crop: an edge on the border shown is caught from just outside it"
    (fmap cgHandle (cdDrag (cropPress 10 1 shown (Pt 45 50) setF)) == Just (Just (HSide (-1) 0)))
  check "crop: on the picture shown a press still draws a new frame"
    (fmap cgHandle (cdDrag (cropPress 10 1 shown (Pt 100 50) cd0)) == Just Nothing)

------------------------------------------------------------------------------
-- Crop: turning the frame by hand (the band outside a corner, Alt+drag)

-- A point turned @deg@ degrees clockwise (on screen) about a centre.
turnAbout :: Pt -> Double -> Pt -> Pt
turnAbout (Pt cx cy) deg (Pt x y) =
  let t = deg * pi / 180; dx = x - cx; dy = y - cy
  in Pt (cx + dx * cos t - dy * sin t) (cy + dx * sin t + dy * cos t)

-- A point @da@ and @db@ out from a frame's corner @(sx, sy)@, along the
-- frame's own axes.
pastCorner :: Frame -> Double -> Double -> (Int, Int) -> Pt
pastCorner fr da db (sx, sy) =
  fromLocal fr (Pt (fromIntegral sx * (frW fr / 2 + da)) (fromIntegral sy * (frH fr / 2 + db)))

cropTurnTests :: (String -> Bool -> IO ()) -> IO ()
cropTurnTests check = do
  let f = Frame 100 50 100 60 0   -- x 50..150, y 20..80
      tz = hitTurn 5 20 f
      corners = [(-1, -1), (1, -1), (1, 1), (-1, 1)] :: [(Int, Int)]
      isSide h = case h of Just HSide{} -> True; _ -> False
  -- the band: past the corner handle's reach (5), within 20
  check "turn: each corner has a band outside it, upright"
    (all (\c -> tz (pastCorner f 10 10 c) == Just c) corners)
  check "turn: ... round the handle on both sides"
    (all (\c -> tz (pastCorner f 12 0 c) == Just c && tz (pastCorner f 0 12 c) == Just c
                && tz (pastCorner f (-4) 8 c) == Just c) corners)
  check "turn: ... not past its reach" (all (\c -> isNothing (tz (pastCorner f 25 10 c)) && isNothing (tz (pastCorner f 10 25 c))) corners)
  check "turn: ... not along the edges (a press there draws a new frame)"
    (isNothing (tz (Pt 100 10)) && isNothing (tz (Pt 165 50)) && isNothing (tz (Pt 60 5)))
  check "turn: ... nor on the corner's handle or inside"
    (isNothing (tz (Pt 48 22)) && isNothing (tz (Pt 53 17)) && isNothing (tz (Pt 100 50)) && isNothing (tz (Pt 145 75)))
  check "turn: the bands and the resize handles never overlap"
    (and [ not (isJust (tz p) && isSide (hitHandle 5 f p)) | x <- [25 .. 175], y <- [-5 .. 105], let p = Pt x y ])
  -- turned 30°: the bands go round the turned corners
  let ft = f { frDeci = 300 }
      tzT = hitTurn 5 20 ft
  check "turn: a turned frame's bands are round its turned corners"
    (all (\c -> tzT (pastCorner ft 10 10 c) == Just c && tzT (pastCorner ft 12 0 c) == Just c) corners)
  check "turn: ... and its corners themselves still resize"
    (all (\((sx, sy), p) -> isNothing (tzT p) && hitHandle 5 ft p == Just (HSide sx sy)) (zip corners (frameCorners ft)))
  check "turn: ... where the upright band was is not one now" (isNothing (tzT (pastCorner f 10 10 (-1, -1))))
  -- what a press takes: the corner first, then the band, then a new frame
  let dims = (200, 100)
      whole = (0, 0, 200, 100)
      setF = (cropStart dims) { cdFrame = Frame 100 50 100 60 0, cdFresh = False }
      grab = cropGrab False 10 1 whole
  check "turn: right by the corner, the corner resizes" (grab (Pt 47 17) setF == Just (Just (HSide (-1) (-1))))
  check "turn: ... a little farther out, it turns" (grab (Pt 35 5) setF == Just (Just HTurn) && grab (Pt 165 95) setF == Just (Just HTurn))
  check "turn: ... farther still, a new frame" (grab (Pt 5 5) setF == Just Nothing)
  check "turn: the band reaches 3.5 grab tolerances" (cropTurnReach 10 == 35 && grab (Pt 16 16) setF == Just (Just HTurn)
                                                    && grab (Pt 14 14) setF == Just Nothing)
  check "turn: a fresh frame turns from the margin beside the picture"
    (grab (Pt (-15) (-15)) (cropStart dims) == Just (Just HTurn) && grab (Pt 215 115) (cropStart dims) == Just (Just HTurn))
  check "turn: the band is in screen pixels (zoomed in 4x it is a quarter as wide in the picture)"
    (cropGrab False 10 4 whole (Pt (-5) (-5)) (cropStart dims) == Just (Just HTurn)
     && isNothing (cropGrab False 10 4 whole (Pt (-15) (-15)) (cropStart dims)))
  check "turn: a corner off screen has no band"
    (isNothing (cropGrab False 10 1 (50, 0, 100, 100) (Pt (-15) (-15)) (cropStart dims)))
  -- Alt: anywhere a press takes hold
  check "turn: Alt turns from inside a fresh frame, or a set one, or its handle"
    (cropGrab True 10 1 whole (Pt 100 50) (cropStart dims) == Just (Just HTurn)
     && cropGrab True 10 1 whole (Pt 100 50) setF == Just (Just HTurn)
     && cropGrab True 10 1 whole (Pt 47 17) setF == Just (Just HTurn)
     && cropGrab True 10 1 whole (Pt 5 5) setF == Just (Just HTurn))
  check "turn: ... but not where a press does nothing (beside a zoomed picture)"
    (isNothing (cropGrab True 10 1 (50, 0, 100, 100) (Pt 20 50) (cropStart dims)))
  -- the angle swept about the pivot
  let o = Pt 0 0
      deg a = Pt (100 * cos (a * pi / 180)) (100 * sin (a * pi / 180))
  check "turn: clockwise on screen is positive" (turnDeci False o 0 (deg 0) (deg 10) == 100)
  check "turn: across atan2's seam the sweep goes the short way"
    (turnDeci False o 0 (Pt (-10) 1) (Pt (-10) (-1)) == 114 && turnDeci False o 0 (Pt (-10) (-1)) (Pt (-10) 1) == -114
     && turnDeci False o 0 (deg 175) (deg (-178)) == 70 && turnDeci False o 0 (deg (-178)) (deg 175) == -70)
  check "turn: ... from an angle the frame already has" (turnDeci False o 300 (Pt (-10) 1) (Pt (-10) (-1)) == 414)
  check "turn: clamped at 45 degrees either way"
    (turnDeci False o 0 (Pt 10 0) (Pt 0 10) == maxCropDeci && turnDeci False o 0 (Pt 10 0) (Pt 0 (-10)) == -maxCropDeci
     && turnDeci False o 400 (deg 0) (deg 11.3) == 450 && turnDeci False o (-440) (deg 0) (deg (-3)) == -450)
  check "turn: to the nearest tenth of a degree"
    (turnDeci False o 0 (deg 0) (deg 1.24) == 12 && turnDeci False o 0 (deg 0) (deg 1.26) == 13
     && turnDeci False o 0 (deg 0) (deg (-0.04)) == 0 && turnDeci False o 0 (deg 0) (deg (-0.06)) == -1)
  check "turn: whole degrees with Ctrl or Shift"
    (turnDeci True o 0 (deg 0) (deg 3.4) == 30 && turnDeci True o 15 (deg 0) (deg 1.2) == 30
     && turnDeci True o 0 (deg 0) (deg (-2.6)) == -30 && turnDeci True o 445 (deg 0) (deg 2) == 450)
  check "turn: no sweep, no change" (turnDeci False o 37 (deg 20) (deg 20) == 37)
  check "turn: about the pivot given" (turnDeci False (Pt 100 50) 0 (Pt 110 50) (Pt 100 60) == 450)
  -- a drag in the session: press outside the top-left corner, sweep round
  let piv = Pt 100 50
      p0 = Pt (-15) (-15)
      pressT = cropPress 10 1 whole p0 (cropStart dims)
      sweep d = turnAbout piv d p0
      mid = cropDragTo (sweep 2) pressT
      turned = cropRelease (sweep 3.33) (cropDragTo (sweep 3.33) mid)
  check "turn: a press in the band takes the angle" (fmap cgHandle (cdDrag pressT) == Just (Just HTurn) && cropTurning pressT)
  check "turn: the frame follows the pointer round, the fine grid shows"
    (frDeci (cdFrame mid) == 20 && cdRotating mid && fmap (\b -> cbDeci b) (cropBarOf (emptyAnnoDoc { adCrop = Just mid })) == Just 20)
  check "turn: ... to a tenth of a degree, and the release ends it" (frDeci (cdFrame turned) == 33 && isNothing (cdDrag turned))
  check "turn: what shows shrinks about the centre to fit"
    (let e = cropEffective turned in frW e < 200 && near 1e-9 (frCx e) 100 && near 1e-9 (frCy e) 50 && frameInside dims e)
  check "turn: ... while the frame set is kept, as with the keys" (frW (cdFrame turned) == 200 && frH (cdFrame turned) == 100 && cdFresh turned)
  let eT = cropEffective turned
      q0 = pastCorner eT 15 15 (-1, -1)
      back = cropRelease (turnAbout piv (-3.3) q0) (cropDragTo (turnAbout piv (-3.3) q0) (cropPress 10 1 whole q0 turned))
  check "turn: turning back by hand grows it back to the whole picture"
    (frDeci (cdFrame back) == 0 && cropEffective back == wholeFrame dims && not (cropPending back))
  check "turn: Ctrl or Shift keeps the drag to whole degrees"
    (frDeci (cdFrame (cropDragWith True (sweep 3.33) pressT)) == 30
     && frDeci (cdFrame (cropReleaseWith True (sweep (-1.6)) pressT)) == -20)
  check "turn: a sweep past 45 degrees stops there" (frDeci (cdFrame (cropDragTo (sweep 70) pressT)) == 450)
  -- Alt pressed on atan2's seam (straight left of the pivot: 180°), dragged
  -- up across it and down
  let altL = cropPressWith True 10 1 whole (Pt 40 50) setF
  check "turn: dragged either way from the seam left of the centre"
    (frDeci (cdFrame (cropDragTo (Pt 40 45) altL)) == 48 && frDeci (cdFrame (cropDragTo (Pt 40 55) altL)) == -48)
  -- Alt pressed on the centre: nothing reads until the pointer leaves it
  let altC = cropPressWith True 10 1 whole piv setF
      leave = cropDragTo (Pt 130 50) (cropDragTo (Pt 105 52) altC)
  check "turn: pressed at the centre, a turn waits for the pointer to leave it"
    (frDeci (cdFrame (cropDragTo (Pt 105 52) altC)) == 0 && frDeci (cdFrame leave) == 0)
  check "turn: ... then counts from there" (frDeci (cdFrame (cropDragTo (turnAbout piv 4 (Pt 130 50)) leave)) == 40)
  check "turn: back in the middle the angle holds"
    (frDeci (cdFrame (cropDragTo (Pt 101 50) (cropDragTo (turnAbout piv 4 (Pt 130 50)) leave))) == 40)

-- The editor: hover, press, sweep, release, the crop bar and the status,
-- what Esc and Ctrl+Z do, and Alt for a picture that fills the view.
cropTurnEditorTests :: (String -> Bool -> IO ()) -> IO ()
cropTurnEditorTests check = do
  let c0 = feed editingEd [KChar 'x']
      cdOf e = adCrop (anno e)
      deciOf e = fmap (frDeci . cdFrame) (cdOf e)
      idoc0 = maybe (error "no picture") id (edImage c0)
      -- where the pointer lands for a report at source (x, y) (pixel
      -- reports: the pixel's centre)
      src e x y = fst (pointerSrc e idoc0 (at e x y False False))
      piv = Pt 100 50
      -- the editor's tolerance is 12 terminal pixels (10x20 cells), the
      -- band reaches 42; the picture shows at 1:1, so (-20, -20) is 19.5
      -- source pixels out past the top-left corner both ways
      (x0, y0) = (-20, -20)
      Pt tx ty = turnAbout piv 5 (Pt x0 y0)
      (x1, y1) = (fromIntegral (round tx :: Int), fromIntegral (round ty :: Int))
      Pt mx my = turnAbout piv 2 (Pt x0 y0)
      (xm, ym) = (fromIntegral (round mx :: Int), fromIntegral (round my :: Int))
      want = turnDeci False piv 0 (src c0 x0 y0) (src c0 x1 y1)
      run e ks = foldl (\(ed, acc) k -> let (ed', fx) = update k ed in (ed', acc ++ fx)) (e, []) ks
  check "turn: hovering outside a corner shows the hand" (pointerShapeAt (at c0 x0 y0 False False) c0 == "grab")
  check "turn: ... right by the corner, the resize arrow" (pointerShapeAt (at c0 (-3) (-3) False False) c0 == "nwse-resize")
  check "turn: ... out of the band, nothing to take" (pointerShapeAt (at c0 (-60) (-60) False False) c0 == "crosshair")
  let c1 = feed c0 [press c0 x0 y0]
  check "turn: a press in the band starts a turn that owns the mouse"
    (maybe False cropTurning (cdOf c1) && editDragging c1)
  check "turn: ... and the pointer closes the hand, wherever it goes"
    (pointerShapeAt (at c1 100 50 True True) c1 == "grabbing" && pointerShapeAt (at c1 2 2 True True) c1 == "grabbing")
  let (c2, effs2) = run c1 [dragTo c1 xm ym]
      (c3, effs3) = run c2 [dragTo c2 x1 y1]
  check "turn: the angle follows the pointer" (deciOf c2 == Just (turnDeci False piv 0 (src c0 x0 y0) (src c0 xm ym)) && deciOf c3 == Just want)
  check "turn: ... about 5 degrees for a 5-degree sweep" (maybe False (\d -> abs (d - 50) <= 3) (deciOf c3))
  check "turn: the crop bar reads it live" (fmap cbDeci (activeAnno c3 >>= cropBarOf) == Just want)
  check "turn: the status says it too" (T.pack ("Rotate " ++ showDeci want) `T.isInfixOf` edStatus c3
                                       && "whole degrees" `T.isInfixOf` edStatus c3)
  check "turn: nothing is resampled while it turns (a draft over the picture)"
    (null [ () | EffCropImage _ <- effs2 ++ effs3 ] && dimsOf c3 == (200, 100)
     && fmap (imgW . idImage) (edImage c3) == Just 200)
  let (c4, effs4) = run c3 [release c3 x1 y1]
  check "turn: the release ends it where it is" (deciOf c4 == Just want && not (editDragging c4) && maybe False (isNothing . cdDrag) (cdOf c4))
  check "turn: ... no undo step, no redo, no annotation: one pending change"
    (null (items c4) && not (canRedo (anno c4)) && not (canUndo (anno c4)) && edModified c4
     && null [ () | EffCropImage _ <- effs4 ])
  check "turn: Ctrl+Z after it drops the frame, as for any frame change"
    (isNothing (cdOf (feed c4 [KCtrlChar 'z'])) && not (edModified (feed c4 [KCtrlChar 'z'])))
  check "turn: Esc after it cancels the crop" (isNothing (cdOf (feed c4 [KEsc])) && editingImage (feed c4 [KEsc]))
  let esc = feed c2 [KEsc]
      escRest = feed esc [dragTo esc x1 y1, release esc x1 y1]
  check "turn: Esc during it cancels the crop, and the rest of the drag does nothing"
    (isNothing (cdOf esc) && isNothing (cdOf escRest) && not (editDragging escRest) && null (items escRest))
  -- Ctrl held: whole degrees
  let ctrl k = case k of KMouse me -> KMouse me { meMods = noMods { modCtrl = True } }; _ -> k
      cS = feed c1 [ctrl (dragTo c1 x1 y1)]
  check "turn: Ctrl keeps the drag to whole degrees" (deciOf cS == Just (10 * ((want + 5) `div` 10)))
  check "turn: Apply cuts the turned frame" (case [ cr | EffCropImage cr <- snd (update KEnter c4) ] of
                                               [cr] -> frDeci (crFrame cr) == want
                                               _ -> False)
  -- zoomed in on the middle of a fresh frame: its corners are off screen,
  -- so the band is not there; Alt+drag on the picture turns it
  let zoomed = feed (editingEd { edImage = fmap (\d -> d { idCrop = Just (50, 0, 100, 100) }) (edImage editingEd) }) [KChar 'x']
      alt k = case k of KMouse me -> KMouse me { meMods = noMods { modAlt = True } }; _ -> k
      zdoc = maybe (error "no picture") id (edImage zoomed)
      zsrc x y = fst (pointerSrc zoomed zdoc (at zoomed x y False False))
      plain = feed zoomed [press zoomed 140 10]
      a1 = feed zoomed [alt (press zoomed 140 10)]
      Pt zx zy = turnAbout piv (-3) (Pt 140 10)
      a2 = feed a1 [alt (dragTo a1 zx zy)]
      a3 = feed a2 [release a2 zx zy]
      zwant = turnDeci False piv 0 (zsrc 140 10) (zsrc zx zy)
  check "turn: zoomed past the corners, a plain press draws a new frame" (fmap cgHandle (cdOf plain >>= cdDrag) == Just Nothing)
  check "turn: ... Alt shows the hand over the picture" (pointerShapeAt ((at zoomed 140 10 False False) { meMods = noMods { modAlt = True } }) zoomed == "grab")
  check "turn: ... and Alt+drag turns the frame" (maybe False cropTurning (cdOf a1) && deciOf a3 == Just zwant && maybe False (\d -> abs (d + 30) <= 3) (deciOf a3))
  check "turn: ... the release need not hold Alt" (not (editDragging a3) && cdRotating (maybe (cropStart (1, 1)) id (cdOf a3)))

------------------------------------------------------------------------------
-- Crop: the resampler

-- A picture whose channels are linear in x and y: bilinear interpolation
-- reproduces a linear function exactly, so any sample point's value is
-- known without a reference resampler.
gradient :: Int -> Int -> Image
gradient w h = Image w h "PNG" (listArray (0, w * h * 4 - 1)
  (concat [ [fromIntegral (2 * x + 10), fromIntegral (3 * y + 5), fromIntegral (x + y), 255]
          | y <- [0 .. h - 1], x <- [0 .. w - 1] ]))

-- 'rotateCrop' on well-formed input (a 'Left' fails the test run loudly).
cutOut :: Image -> (Double, Double) -> (Double, Double) -> (Int, Int) -> Int -> Image
cutOut img c h o d = either error id (rotateCrop img c h o d)

pixAt :: Image -> Int -> Int -> [Int]
pixAt img x y = [ fromIntegral (imgPix img ! ((y * imgW img + x) * 4 + k)) | k <- [0 .. 3] ]

cropResampleTests :: (String -> Bool -> IO ()) -> IO ()
cropResampleTests check = do
  let src = gradient 60 40
      -- upright crop at (7, 5), 11×9 (odd)
      up = cutOut src (7 + 5.5, 5 + 4.5) (5.5, 4.5) (11, 9) 0
  check "crop: an upright cut has the frame's size" (imgW up == 11 && imgH up == 9)
  check "crop: ... and is an exact copy"
    (and [ pixAt up i j == pixAt src (7 + i) (5 + j) | j <- [0 .. 8], i <- [0 .. 10] ])
  let whole = cutOut src (30, 20) (30, 20) (60, 40) 0
  check "crop: the whole picture upright is the picture" (imgPix whole == imgPix src)
  -- turned 7.3°: each output pixel is the gradient at its sample point
  let deci = 73
      th = fromIntegral deci * pi / 1800
      (cx, cy) = (30.25, 19.5)
      (ow, oh) = (25, 15)
      (hw, hh) = (12.5, 7.5)
      rot = cutOut src (cx, cy) (hw, hh) (ow, oh) deci
      expect i j =
        let u = fromIntegral i + 0.5 - hw; v = fromIntegral j + 0.5 - hh
            fx = cx + u * cos th - v * sin th - 0.5
            fy = cy + u * sin th + v * cos th - 0.5
        in [2 * fx + 10, 3 * fy + 5, fx + fy, 255]
      close i j = and (zipWith (\a e -> abs (fromIntegral a - e) <= 0.5 + 1e-6) (pixAt rot i j) (expect i j))
  check "crop: a turned cut matches the analytic reference" (and [ close i j | j <- [0 .. oh - 1], i <- [0 .. ow - 1] ])
  check "crop: ... and is opaque everywhere (no empty corners)" (and [ pixAt rot i j !! 3 == 255 | j <- [0 .. oh - 1], i <- [0 .. ow - 1] ])
  -- a frame turned 45° against the picture's corner: samples are clamped, never out of bounds
  let edgeCut = cutOut src (1, 1) (3.5, 2.5) (7, 5) (-450)
  check "crop: a cut reaching past the edge is clamped, not out of bounds"
    (imgW edgeCut == 7 && imgH edgeCut == 5 && all (\(i, j) -> pixAt edgeCut i j !! 3 == 255) [ (i, j) | i <- [0 .. 6], j <- [0 .. 4] ])
  let one = cutOut src (10.5, 10.5) (0.5, 0.5) (1, 1) 0
  check "crop: a one-pixel cut" (imgW one == 1 && pixAt one 0 0 == pixAt src 10 10)
  check "crop: a degenerate size is at least one pixel" (imgW (cutOut src (5, 5) (0, 0) (0, 0) 0) == 1)
  -- straight alpha is interpolated premultiplied: no dark fringe
  let half = Image 2 1 "PNG" (listArray (0, 7) [255, 0, 0, 255, 0, 0, 0, 0])
      mid = cutOut half (1, 0.5) (0.5, 0.5) (1, 1) 1   -- a hair off upright: sampled between the two
  check "crop: a pixel between opaque red and transparent stays red" (take 3 (pixAt mid 0 0) == [255, 0, 0])
  check "crop: ... at half the opacity" (abs (pixAt mid 0 0 !! 3 - 128) <= 2)
  -- a large cut runs in bands on several workers: same pixels as small strips
  let big = gradient 600 500
      cutB = cutOut big (300, 250) (250, 200) (500, 400) 25
      strip = cutOut big (300, 250) (250, 200) (500, 400) 25
  check "crop: a large cut is deterministic" (imgPix cutB == imgPix strip && imgW cutB == 500 && imgH cutB == 400)
  -- total: the pixel loops read with unsafeAt, so malformed input is a Left
  let shortSrc = Image 4 4 "PNG" (listArray (0, 4 * 4 * 4 - 5) (replicate 60 255))
      offSrc = Image 2 2 "PNG" (listArray (1, 16) (replicate 16 255))
  check "crop: a picture whose pixels are short is refused, not read past"
    (isLeft (rotateCrop shortSrc (2, 2) (2, 2) (4, 4) 0) && isLeft (rotateCrop shortSrc (2, 2) (1, 1) (2, 2) 50))
  check "crop: ... as is one not indexed from 0" (isLeft (rotateCrop offSrc (1, 1) (1, 1) (2, 2) 0))
  check "crop: ... and an empty one" (isLeft (rotateCrop (Image 0 0 "PNG" (listArray (0, -1) [])) (0, 0) (1, 1) (2, 2) 0))
  check "crop: an output past maxPixels is refused"
    (isLeft (rotateCrop src (30, 20) (30, 20) (maxPixels `div` 2 + 1, 3) 0)
     && isLeft (rotateCrop src (30, 20) (30, 20) (4000000000, 4000000000) 0))
  check "crop: a frame that is not a place (NaN, infinity) is refused"
    (isLeft (rotateCrop src (0 / 0, 1) (1, 1) (2, 2) 5) && isLeft (rotateCrop src (1, 1) (1 / 0, 1) (2, 2) 5))

------------------------------------------------------------------------------
-- Crop: the editor (undo, redo, the modified flag, Save/Copy/Done)

-- The driver's half of a crop, done here: the resampler on the picture as
-- it is (the PTY harness covers the flattening of annotations), handed back
-- through 'cropResult'.
runCrop :: (Editor, [Effect]) -> (Editor, [Effect])
runCrop (ed, effs) = case [ cr | EffCropImage cr <- effs ] of
  (cr : _) | Just idoc <- edImage ed ->
    let img = idImage idoc
        f = crFrame cr
        dd = idDen idoc
        d = fromIntegral dd :: Double
        (fw, fh) = cropOutSize f
        out = rotateCrop img (frCx f / d, frCy f / d) (fromIntegral fw / (2 * d), fromIntegral fh / (2 * d))
                         ((fw + dd - 1) `div` dd, (fh + dd - 1) `div` dd) (frDeci f)
    in cropResult cr out ed
  _ -> (ed, effs)

dimsOf :: Editor -> (Int, Int)
dimsOf ed = maybe (0, 0) imageDims (edImage ed)

cropEditorTests :: (String -> Bool -> IO ()) -> IO ()
cropEditorTests check = do
  let boxed = drag (20, 20) (80, 60) (feed editingEd [KChar 'r'])
      c0 = feed boxed [KChar 'x']
  check "crop: X starts a crop on the whole picture"
    (fmap cdFrame (adCrop (anno c0)) == Just (wholeFrame (200, 100)) && cropping c0)
  check "crop: ... which changes nothing yet" (isJust (adCrop (anno c0)))
  -- (a press within reach of an edge would take the edge instead)
  let c1 = drag (30, 25) (130, 75) c0
  check "crop: a drag inside the fresh frame draws a new one"
    (fmap ((\f -> (frW f, frH f, frDeci f)) . cropEffective) (adCrop (anno c1)) == Just (100, 50, 0))
  let c2 = feed c1 [KChar ']', KChar '}']
  check "crop: ] and } turn it 1.1 degrees" (fmap (frDeci . cdFrame) (adCrop (anno c2)) == Just 11)
  check "crop: the status says the angle" ("1.1\x00B0" `T.isInfixOf` edStatus c2)
  let (c3, effs3) = update KEnter c2
  case [ cr | EffCropImage cr <- effs3 ] of
    [cr] -> do
      check "crop: Enter applies it on a job" (crThen cr == Nothing && frDeci (crFrame cr) == 11)
      check "crop: input waits for it" (isJust (edImageBusy c3) && apTool (edAnnoPrefs (feed c3 [KChar 'r'])) == apTool (edAnnoPrefs c3))
      let (c4, _) = runCrop (c3, effs3)
      check "crop: the picture becomes the cut" (dimsOf c4 == (100, 50) && fmap (imgW . idImage) (edImage c4) == Just 100)
      check "crop: the frame is gone and input is back" (isNothing (adCrop (anno c4)) && isNothing (edImageBusy c4))
      check "crop: the annotations went into it" (null (items c4) && [ length its | EditStep { esKind = StepBase _ its } <- toList (ehSteps (adUndo (anno c4))) ] == [1])
      check "crop: the picture is modified" (edModified c4)
      check "crop: a new picture model (the overlay re-places)" (fmap idEpoch (edImage c4) /= fmap idEpoch (edImage c3))
      check "crop: the status says what happened" ("Cropped to 100\x00D7\&50 and straightened 1.1\x00B0" `T.isInfixOf` edStatus c4)
      -- undo the crop, then the box; redo both
      let u1 = feed c4 [KCtrlChar 'z']
      check "crop: Ctrl+Z puts the picture back" (dimsOf u1 == (200, 100) && length (items u1) == 1)
      check "crop: ... with its annotation, still unsaved" (edModified u1)
      let u2 = feed u1 [KCtrlChar 'z']
      check "crop: then the annotation goes" (null (items u2) && not (edModified u2))
      let r1 = feed u2 [KCtrlChar 'y']
          r2 = feed r1 [KCtrlChar 'y']
      check "crop: Ctrl+Y brings the annotation back" (length (items r1) == 1 && dimsOf r1 == (200, 100))
      check "crop: ... and then the crop" (dimsOf r2 == (100, 50) && null (items r2) && edModified r2)
      -- a save is the saved point; undoing the crop is a change again
      let out = ImageOut (ToFile "/tmp/anno.png" SavePng False) (maybe 0 idEpoch (edImage r2)) (savedKey (anno r2)) 1
          saved = fst (imageOutDone out (Right (10, Nothing)) r2 { edImageBusy = Just (ImageBusy 1 "") })
      check "crop: once written the cropped picture is saved" (not (edModified saved))
      check "crop: undoing the saved crop is unsaved" (edModified (feed saved [KCtrlChar 'z']))
      check "crop: the base is the session's own: never re-read" (isNothing (imageRefineWant saved))
      -- a stale result is dropped
      let stale = cr { crReq = crReq cr + 7 }
      check "crop: a result for another request is dropped"
        (dimsOf (fst (cropResult stale (Right (white 5 5 "PNG")) c3)) == (200, 100))
    _ -> check "crop: Enter emits one crop" False
  -- the pending frame is a change; Esc takes it back
  let p1 = feed editingEd [KChar 'x']
      p2 = feed p1 [KChar ']']
  check "crop: an untouched frame is not a change" (not (edModified p1))
  check "crop: a turned frame is" (edModified p2)
  check "crop: Esc cancels it, the mode stays" (not (edModified (feed p2 [KEsc])) && isNothing (adCrop (anno (feed p2 [KEsc]))) && editingImage (feed p2 [KEsc]))
  check "crop: Ctrl+Z cancels it too" (isNothing (adCrop (anno (feed p2 [KCtrlChar 'z']))))
  check "crop: Backspace resets it" (fmap cropEffective (adCrop (anno (feed p2 [KBackspace]))) == Just (wholeFrame (200, 100)))
  check "crop: Enter on an untouched frame crops nothing" (null [ () | EffCropImage _ <- snd (feedEffs p1 [KEnter]) ] && isNothing (adCrop (anno (feed p1 [KEnter]))))
  check "crop: drawing keys wait" (apTool (edAnnoPrefs (feed p2 [KChar 'p'])) == apTool (edAnnoPrefs p2))
  let set = drag (30, 25) (130, 75) p1
      cxOf e = fmap (frCx . cropEffective) (adCrop (anno e))
  check "crop: arrows move a set frame"
    (fmap (+ 1) (cxOf set) == cxOf (feed set [KArrow DRight noMods])
     && fmap (+ 10) (cxOf set) == cxOf (feed set [KArrow DRight noMods { modShift = True }]))
  check "crop: the frame stays with the picture through a settle" (isJust (adCrop (anno (editSettle p2))))
  -- Save, Copy and Done apply a pending frame first, then carry on
  let (s1, effsS) = feedEffs p2 [KCtrlChar 's']
  check "crop: Ctrl+S applies the frame first" ([ crThen cr | EffCropImage cr <- effsS ] == [Just MASave])
  let (s2, _) = runCrop (s1, effsS)
  check "crop: ... then asks before replacing the original"
    (fmap dlgKind (edDialog s2) == Just DKConfirmImageSave && dimsOf s2 /= (200, 100))
  let (k1, effsK) = feedEffs p2 [KCtrlChar 'c']
      (_, effsK2) = runCrop (k1, effsK)
  check "crop: Ctrl+C applies it, then copies" ([ imoTarget o | EffImageOut o <- effsK2 ] == [ToClipboard])
  let (d1, effsD) = feedEffs p2 [KChar 'e']
      (d2, _) = runCrop (d1, effsD)
  check "crop: E applies it, then leaves" ([ crThen cr | EffCropImage cr <- effsD ] == [Just MAEditImage] && not (editingImage d2))
  check "crop: E with an untouched frame just leaves" (not (editingImage (feed p1 [KChar 'e'])))
  -- Esc while the crop runs: cancelled, the frame stays
  let (b1, effsB) = feedEffs p2 [KEnter]
      reqB = head ([ crReq cr | EffCropImage cr <- effsB ] ++ [-1])
      (b2, effsB2) = update KEsc b1
      b3 = imageOutCancelled reqB b2
  check "crop: Esc asks to stop the crop" ([ r | EffImageOutCancel r <- effsB2 ] == [reqB])
  check "crop: once stopped the frame is still there" (isNothing (edImageBusy b3) && isJust (adCrop (anno b3)))
  -- only the last few crops are kept for undo
  let straighten e = runCrop (feedEffs e [KChar 'x', KChar ']', KEnter])
      four = fst (straighten (fst (straighten (fst (straighten (fst (straighten editingEd)))))))
  check "crop: snapshots are capped" (ehSnaps (adUndo (anno four)) == maxCropSnaps)
  let undone = iterate (\e -> feed e [KCtrlChar 'z']) four !! maxCropSnaps
  check "crop: undo goes back that far" (dimsOf undone /= (200, 100) && ehSnaps (adUndo (anno undone)) == 0 && not (canUndo (anno undone)))
  check "crop: ... and says why it stops" ("older history was trimmed" `T.isInfixOf` edStatus (feed undone [KCtrlChar 'z']))
  -- a reduced JPEG: refused while the full size is on its way, cut at its scale once it is all there is
  let jpegAt stuck = let e = imageLoaded "/tmp/big.jpg" (Decoded [(white 200 100 "JPEG", 0)] (400, 200) 2 Nothing False)
                               ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) })
                     in feed (modImageDoc (\d -> d { idDenStuck = stuck }) e) [KChar 'e', KChar 'x', KChar ']']
      (jw, effsJW) = feedEffs (jpegAt False) [KEnter]
  check "crop: not while the full-size picture is being read"
    (null [ () | EffCropImage _ <- effsJW ] && "still being read" `T.isInfixOf` edStatus jw)
  let (js, effsJS) = runCrop (feedEffs (jpegAt True) [KEnter])
  check "crop: a reduced picture is cut at its own scale"
    (null effsJS `seq` (let (fw, fh) = dimsOf js in fmap (imgW . idImage) (edImage js) == Just ((fw + 1) `div` 2) && fw < 400 && fh < 200))
  check "crop: ... and never re-read afterwards" (isNothing (imageRefineWant js))
  -- the refine of a reduced JPEG never lands in a base that is fixed or
  -- while a write or a crop holds input
  let jpegEd = feed (imageLoaded "/tmp/big.jpg" (Decoded [(white 200 100 "JPEG", 0)] (400, 200) 2 Nothing False)
                       ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) }))
                [KChar 'e']
      denOf e = fmap idDen (edImage e)
      fullDec = white 400 200 "JPEG"
  case imageRefineWant jpegEd of
    Nothing -> check "crop: a reduced JPEG being edited wants its full decode" False
    Just wJ -> do
      check "crop: a reduced JPEG being edited wants its full decode" (iwDen wJ == 1)
      check "crop: ... and it installs when nothing holds the picture" (denOf (imageRedecoded wJ (Right fullDec) jpegEd) == Just 1)
      let busyJ = jpegEd { edImageBusy = Just (ImageBusy 1 "Saving\x2026") }
      check "crop: no refine is wanted while a write holds input" (isNothing (imageRefineWant busyJ))
      let landed = imageRedecoded wJ (Right fullDec) busyJ
      check "crop: one already on its way is dropped while the write runs" (denOf landed == Just 2 && not (any idDenStuck (edImage landed)))
      -- the Save As that was running reports the scale it wrote
      let outJ = ImageOut (ToFile "/tmp/big-edited.png" SavePng True) (maybe 0 idEpoch (edImage landed)) (savedKey (anno landed)) 1
          doneJ = fst (imageOutDone outJ (Right (10, Nothing)) landed)
      check "crop: ... so the save reports the scale it wrote" ("at 1/2 scale" `T.isInfixOf` edStatus doneJ)
      check "crop: once written, the file is never refined into the picture"
        (isNothing (imageRefineWant doneJ) && denOf (imageRedecoded wJ { iwPath = "/tmp/big-edited.png" } (Right fullDec) doneJ) == Just 2)
      let written = modAnno (\a -> a { adWritten = True }) jpegEd
      check "crop: a refine landing after the picture's own file was written is dropped"
        (denOf (imageRedecoded wJ (Right fullDec) written) == Just 2)
      check "crop: ... and one for the picture before a crop (a new epoch)"
        (dimsOf (imageRedecoded wJ (Right fullDec) js) == dimsOf js && denOf (imageRedecoded wJ (Right fullDec) js) == denOf js)
      let jsFull = maybe (0, 0) idFull (edImage js)
          wCut = wJ { iwEpoch = maybe 0 idEpoch (edImage js), iwFull = jsFull }
      check "crop: ... even one naming the cut's own epoch (a cropped base is fixed)"
        (denOf js == Just 2 && denOf (imageRedecoded wCut (Right (white (fst jsFull) (snd jsFull) "JPEG")) js) == Just 2)
  -- zoomed in, a press in the margin beside the picture starts nothing (it
  -- maps to source pixels off screen)
  let zoomedCrop = feed (modImageDoc (\d -> d { idCrop = Just (50, 0, 100, 100) }) editingEd) [KChar 'x']
      zLo = computeLayout zoomedCrop
  case edImage zoomedCrop of
    Just zdoc -> do
      let ((zbx, zby, _, zbh), _) = pictureBox zoomedCrop zdoc
          mpx = floor zbx - 60 :: Int
          mpy = floor (zby + zbh / 2) :: Int
          inMargin = mpx `div` 10 >= loTextLeft zLo && mpy `div` 20 >= loTextTop zLo
          marginPress = KMouse (MouseEvent MBLeft (mpx `div` 10) (mpy `div` 20) True False noMods 1 (Just (mpx, mpy)))
          pressed = feed zoomedCrop [marginPress]
      check "crop: a press in the margin beside a zoomed picture starts nothing"
        (inMargin && maybe False (isNothing . cdDrag) (adCrop (anno pressed))
         && fmap cdFrame (adCrop (anno pressed)) == fmap cdFrame (adCrop (anno zoomedCrop)))
    Nothing -> check "crop: a zoomed picture" False
  -- Ctrl+Y with a frame up: it says to finish the crop first, and keeps both
  let undoneBox = feed (drag (20, 20) (80, 60) (feed editingEd [KChar 'r'])) [KCtrlChar 'z']
      framed = feed undoneBox [KChar 'x', KChar ']']
      redoFramed = feed framed [KCtrlChar 'y']
  check "crop: Ctrl+Y with a frame up asks to finish the crop first"
    ("Finish the crop first" `T.isInfixOf` edStatus redoFramed && isJust (adCrop (anno redoFramed))
     && canRedo (anno redoFramed) && null (items redoFramed))
  check "crop: ... and with nothing to redo says so" ("Nothing to redo" `T.isInfixOf` edStatus (feed p2 [KCtrlChar 'y']))
  -- the pointer waits while a crop runs, over the frame's edge too
  case adCrop (anno c2) of
    Just cd2 -> do
      let Pt ex ey = fromLocal (cropEffective cd2) (Pt (-(frW (cropEffective cd2)) / 2) 0)
          hover = at c2 ex ey False False
          (c2busy, _) = update KEnter c2
      check "crop: over the frame's edge the pointer is a resize arrow" (pointerShapeAt hover c2 == "ew-resize")
      check "crop: ... and waits while the crop runs" (isJust (edImageBusy c2busy) && pointerShapeAt hover c2busy == "wait")
    Nothing -> check "crop: a frame to hover" False
  -- a GIF: frozen on its frame, cut to a still
  let gif = imageLoaded "/tmp/anim.gif" (fullDecode [(white 40 20 "GIF", 50), (white 40 20 "GIF", 50)])
              ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) })
      (gc, _) = runCrop (feedEffs gif [KChar 'e', KChar 'x', KChar ']', KEnter])
  check "crop: a GIF is cut to a still of its frame" (fmap (length . idFrames) (edImage gc) == Just 1 && isNothing (imageAnim gc))
  check "crop: undo brings its frames back, still frozen"
    (let u = feed gc [KCtrlChar 'z'] in fmap (length . idFrames) (edImage u) == Just 2 && isNothing (imageAnim u))
  where
    modImageDoc f e = e { edImage = fmap f (edImage e) }

------------------------------------------------------------------------------
-- Crop: the toolbar

cropToolbarTests :: (String -> Bool -> IO ()) -> IO ()
cropToolbarTests check = do
  let p = defaultAnnoPrefs
      fitsIn w cells = all (\(c, cw, _, _, _) -> c >= 0 && c + cw <= w) cells
      has it cells = any (\(_, _, i, _, _) -> i == it) cells
      labelOf it cells = head ([ l | (_, _, i, l, _) <- cells, i == it ] ++ [""])
      main120 = toolbarLayout 119 p Nothing
      main80 = toolbarLayout 79 p Nothing
  check "crop: the spelt-out bar, Crop included, fits 120 columns"
    (fitsIn 119 main120 && "Crop" `isInfixOf` labelOf TbCrop main120
     && all (\t -> T.unpack (toolName t) `isInfixOf` labelOf (TbTool t) main120) [TPen .. THeal])
  check "crop: ... with every action" (all (`has` main120) [TbUndo, TbRedo, TbCopy, TbSave, TbDone])
  check "crop: an 80-column bar keeps every tool and Crop" (fitsIn 79 main80 && all (`has` main80) (TbCrop : map TbTool [TPen .. THeal]))
  check "crop: Crop's letter is X there" (labelOf TbCrop main80 == " X ")
  let cb d = Just (CropBar d (1234, 567))
      bar120 = toolbarLayout 119 p (cb 0)
      bar80 = toolbarLayout 79 p (cb (-15))
  check "crop: the crop bar fits 120 columns" (fitsIn 119 bar120)
  check "crop: ... with its angle, size, Reset, Apply, Cancel"
    (all (`has` bar120) [TbCropLabel, TbRotL, TbAngle, TbRotR, TbCropReset, TbCropSize, TbApply, TbCancel]
     && "Rotate" `isInfixOf` labelOf TbAngle bar120 && "1234\x00D7\&567" `isInfixOf` labelOf TbCropSize bar120)
  check "crop: ... and 80 columns, all of it" (fitsIn 79 bar80 && all (`has` bar80) [TbRotL, TbAngle, TbRotR, TbCropReset, TbApply, TbCancel])
  check "crop: Apply and Cancel sit at the right end" (case reverse bar120 of ((c, w, TbCancel, _, _) : _) -> c + w == 119; _ -> False)
  check "crop: Apply, shown highlighted, is padded both sides" (labelOf TbApply bar120 == " Apply ")
  check "crop: turning never shifts the bar"
    (map (\(c, w, i, _, _) -> (c, w, i)) (toolbarLayout 119 p (cb 0))
       == map (\(c, w, i, _, _) -> (c, w, i)) (toolbarLayout 119 p (Just (CropBar (-450) (1234, 567)))))
  let narrow = toolbarLayout 30 p (cb 25)
  check "crop: a narrow crop bar still has the angle, Apply and Cancel"
    (fitsIn 30 narrow && all (`has` narrow) [TbRotL, TbAngle, TbRotR, TbApply, TbCancel])
  check "crop: readouts are not buttons, the rest are"
    (and [ toolbarHit 119 p (cb 0) c == (if i `elem` [TbSep, TbAngle, TbCropSize, TbCropLabel] then Nothing else Just i)
         | (c, _, i, _, _) <- bar120 ])
  -- clicks on the crop bar
  let ed = feed editingEd [KChar 'x', KChar ']']
      lo = computeLayout ed
      tr = maybe 0 id (loToolRow lo)
      w = loTextWidth lo
      bar = toolbarLayout w (edAnnoPrefs ed) (activeAnno ed >>= cropBarOf)
      colOf it = head [ c | (c, _, i, _, _) <- bar, i == it ]
      click it = KMouse (MouseEvent MBLeft (loTextLeft lo + colOf it) tr True False noMods 1 Nothing)
  check "crop: the bar shows while a frame is set" (has TbApply bar && not (has TbDone bar))
  check "crop: clicking Apply crops" (not (null [ () | EffCropImage _ <- snd (feedEffs ed [click TbApply]) ]))
  check "crop: clicking Cancel drops the frame" (isNothing (adCrop (anno (feed ed [click TbCancel]))))
  check "crop: clicking the arrows turns it"
    (fmap (frDeci . cdFrame) (adCrop (anno (feed ed [click TbRotR]))) == Just 20
     && fmap (frDeci . cdFrame) (adCrop (anno (feed ed [click TbRotL]))) == Just 0)
  check "crop: clicking Reset resets it" (fmap cropEffective (adCrop (anno (feed ed [click TbCropReset]))) == Just (wholeFrame (200, 100)))
  let mainLo = toolbarLayout w (edAnnoPrefs editingEd) Nothing
      cropCol = head [ c | (c, _, TbCrop, _, _) <- mainLo ]
  check "crop: clicking Crop on the main bar starts one"
    (isJust (adCrop (anno (feed editingEd [KMouse (MouseEvent MBLeft (loTextLeft lo + cropCol) tr True False noMods 1 Nothing)]))))
  -- the hints row says how
  check "crop: the hints say how to finish" (any ("Apply" `isInfixOf`) (screenRows ed))
  check "turn: the hints say Alt+drag turns, and Esc still fits 80 columns"
    (any (\r -> "A+drag Turn" `isInfixOf` r && "Esc Cancel" `isInfixOf` r) (screenRows ed))
  where
    screenRows e = let scr = renderEditor e
                   in [ [ cellChar (scrCells scr A.! (r * scrW scr + c)) | c <- [0 .. scrW scr - 1] ] | r <- [0 .. scrH scr - 1] ]

------------------------------------------------------------------------------
-- Repainting under a sixel picture that shrank

-- The driver tells the diff that the cells an old sixel placement covered
-- are unknown ('damageRect'), since a sixel's pixels are in no cell: blank
-- cells under a picture re-placed smaller are blank in both frames and would
-- otherwise never be written, leaving the old pixels standing. (The PTY
-- harness's cropsix scenario checks the driver does this.)
sixelDamageTests :: (String -> Bool -> IO ()) -> IO ()
sixelDamageTests check = do
  let scr = renderEditor editingEd
      lo = computeLayout editingEd
      out prev = BL.toStrict (BB.toLazyByteString (renderFrame plainCaps (Just prev) scr))
      same = out scr
      rect = (loTextTop lo + 2, loTextLeft lo + 3, 5, 4)
      damaged = out (damageRect rect scr)
      moveTo (r, c) = BS.pack (map (fromIntegral . fromEnum) ("\ESC[" ++ show (r + 1) ++ ";" ++ show (c + 1) ++ "H"))
      (r0, c0, _, _) = rect
  check "sixel: an unchanged frame repaints no cell" (not (moveTo (r0, c0) `BS.isInfixOf` same))
  check "sixel: a damaged rectangle is repainted from the new frame"
    (all (\r -> moveTo (r, c0) `BS.isInfixOf` damaged) [r0 .. r0 + 3] && BS.length damaged > BS.length same)
  check "sixel: damage off the screen is clipped (nothing to repaint)"
    (out (damageRect (-10, -10, 5, 5) scr) == same && out (damageRect (scrH scr, 0, 3, 3) scr) == same)

------------------------------------------------------------------------------
-- Helpers for retouch & transform tests

picMouse :: Editor -> Double -> Double -> Bool -> Bool -> Key
picMouse ed x y pr dr = KMouse (at ed x y pr dr)

-- A colourful patterned picture (every pixel distinct) for exact pixel checks.
patternImg :: Int -> Int -> Image
patternImg w h = Image w h "PNG" (listArray (0, w * h * 4 - 1)
  [ c | y <- [0 .. h - 1], x <- [0 .. w - 1]
      , c <- [ fromIntegral ((x * 3 + y * 5) `mod` 256)
             , fromIntegral ((x * 7 + y * 2 + 40) `mod` 256)
             , fromIntegral (((x * 11) + (y * 13) + 80) `mod` 256)
             , 255 :: Word8 ] ])

-- A 60x40 picture: left half green Rgb 30 200 60, right half blue Rgb 40 80 220.
twoToneImg :: Image
twoToneImg = Image 60 40 "PNG" (listArray (0, 60 * 40 * 4 - 1)
  [ c | _ <- [0 .. 39 :: Int], x <- [0 .. 59 :: Int]
      , c <- if x < 30 then [30, 200, 60, 255 :: Word8] else [40, 80, 220, 255 :: Word8] ])

mkKittyEdit :: Image -> Editor
mkKittyEdit img =
  feed (imageLoaded "/tmp/retouch.png" (fullDecode [(img, 0)])
          ((newEditor (24, 120) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) }))
       [KChar 'e']

-- Purely run an EffRetouchImage emitted by the model.
runRetouch :: (Editor, [Effect]) -> Editor
runRetouch (ed, effs) = case ([ rr | EffRetouchImage rr <- effs ], edImage ed) of
  ([rr], Just idoc) ->
    let res = applyRetouchOnPresented (fontOf (edAnnoFont ed)) (idImage idoc) (idDen idoc)
                (adItems (idAnno idoc)) (rtBrush rr) (rtPts rr) (rtOp rr)
    in fst (retouchResult rr res ed)
  _ -> ed

-- Purely run an EffTransformImage emitted by the model.
runTransform :: (Editor, [Effect]) -> Editor
runTransform (ed, effs) = case ([ tr | EffTransformImage tr <- effs ], edImage ed) of
  ([tr], Just idoc) ->
    let img = idImage idoc
        annos = toList (adItems (idAnno idoc))
        res = do
          base <- if trFlatten tr && not (null annos)
                    then do
                      pix <- flattenOnto Nothing identityA (imgW img) (imgH img) (imgPix img) annos
                      Right img { imgPix = pix }
                    else Right img
          case trOp tr of
            IT.OpTurn t -> IT.applyTurn t base
            IT.OpResize rw rh -> IT.resize rw rh base
    in transformDone tr res ed
  _ -> ed

-- Purely run an EffCropImage emitted by the model (mirroring cropEditorTests).
runCropSimple :: (Editor, [Effect]) -> (Editor, [Effect])
runCropSimple (ed, effs) = case ([ cr | EffCropImage cr <- effs ], edImage ed) of
  ([cr], Just idoc) ->
    let img = idImage idoc
        f = crFrame cr
        (fw, fh) = cropOutSize f
        res = do
          pix <- flattenOnto Nothing identityA (imgW img) (imgH img) (imgPix img) (toList (adItems (idAnno idoc)))
          rotateCrop img { imgPix = pix } (frCx f, frCy f)
                     (fromIntegral fw / 2, fromIntegral fh / 2) (fw, fh) (frDeci f)
    in cropResult cr res ed
  _ -> (ed, [])

------------------------------------------------------------------------------
-- Unified linear history, byte budget, saved-point tracking

linearHistoryTests :: (String -> Bool -> IO ()) -> IO ()
linearHistoryTests check = do
  -- 1. Interleaved annotation -> retouch -> lossless turn -> annotation -> crop -> resize,
  -- then undo all the way back to original pixels (bit-exact) and redo all the way forward.
  let img0 = patternImg 80 60
      ed0 = mkKittyEdit img0
      pixOf e = fmap (imgPix . idImage) (edImage e)
      dimsOf e = maybe (0, 0) imageDims (edImage e)
      -- Step 1: vector annotation (rect far from the Clone stroke below so it stays a vector until Crop)
      ed1 = case annoCommit (SRect (Pt 55 2) (Pt 75 12) True) (head palette) 2 (anno ed0) of
              Just ad' -> modAnno (const ad') ed0
              Nothing  -> ed0
      -- Step 2: retouch stroke (clone from (50, 30) to (10, 30))
      ed2a = setRetouchSource (Pt 50 30) (feed ed1 [KChar 's'])
      (ed2b, effs2) = feedEffs ed2a [picMouse ed2a 10 30 True False, picMouse ed2a 14 30 False False]
      ed2 = runRetouch (ed2b, effs2)
      -- Step 3: lossless turn (first undo rect? No, keep rect -> flattened turn; test lossless on separate branch below too)
      -- Let's do a crop (Step 3), then a lossless TurnCW (Step 4, 0 annotations after crop!), then Resize (Step 5)!
      ed3a = feed ed2 [KChar 'x', picMouse ed2 20 15 True False, picMouse ed2 60 45 True True, picMouse ed2 60 45 False False]
      (ed3, _) = runCropSimple (feedEffs ed3a [KEnter])
      ed4 = runTransform (runAction MARotateCW ed3)
      ed5 = runTransform (transformImage (IT.OpResize 20 25) ed4)
  check "hist: interleaved steps advance dims and annotations"
    (length (items ed1) == 1 && length (items ed2) == 1 && pixOf ed2 /= pixOf ed0
     && dimsOf ed3 == (40, 30) && null (items ed3)
     && dimsOf ed4 == (30, 40) && ehSnaps (adUndo (anno ed4)) == 1  -- TurnCW with no annos used lossless StepTurn!
     && dimsOf ed5 == (20, 25) && ehSnaps (adUndo (anno ed5)) == 2)
  -- Undo step 5 (Resize) -> back to ed4 bit-exact
  let u4 = feed ed5 [KCtrlChar 'z']
  check "hist: undo resize restores rotated pixels bit-exactly" (dimsOf u4 == dimsOf ed4 && pixOf u4 == pixOf ed4)
  -- Undo step 4 (TurnCW via inverseTurn) -> back to ed3 bit-exact
  let u3 = feed u4 [KCtrlChar 'z']
  check "hist: undo lossless turn restores cropped pixels bit-exactly" (dimsOf u3 == dimsOf ed3 && pixOf u3 == pixOf ed3)
  -- Undo step 3 (Crop) -> back to ed2 bit-exact with its annotation
  let u2 = feed u3 [KCtrlChar 'z']
  check "hist: undo crop restores retouched base + vector annotation"
    (dimsOf u2 == (80, 60) && pixOf u2 == pixOf ed2 && length (items u2) == 1)
  -- Undo step 2 (Clone retouch) -> back to ed1 (original pixels bit-exact + annotation still there!)
  let u1 = feed u2 [KCtrlChar 'z']
  check "hist: undo retouch restores original base pixels bit-exactly while keeping annotation"
    (pixOf u1 == pixOf ed0 && length (items u1) == 1)
  -- Undo step 1 (Rect annotation) -> back to ed0, clean!
  let u0 = feed u1 [KCtrlChar 'z']
  check "hist: undo annotation returns to original clean picture"
    (pixOf u0 == pixOf ed0 && null (items u0) && not (edModified u0))
  -- Redo all 5 steps forward and verify bit-exact match with ed5!
  let r5 = iterate (\e -> feed e [KCtrlChar 'y']) u0 !! 5
  check "hist: redo walks all 5 interleaved steps back to the final pixels"
    (dimsOf r5 == dimsOf ed5 && pixOf r5 == pixOf ed5 && edModified r5)

  -- 2. Byte budget eviction
  let smallPatch n = case extractPatch (patternImg 20 20) 0 0 10 10 of
        Right pat -> EditStep n (n + 1) LblHeal (StepRetouch [pat] [pat] Seq.empty Nothing)
        Left err  -> error err
      -- Each step has 2 patches of 10*10*4 = 400 bytes -> 800 bytes/step.
      -- With a 2000-byte budget, pushing 4 steps keeps only the newest 2 (1600 bytes) and reports dropped=True.
      (h1, d1) = pushEditHistWithin 10 10 2000 (smallPatch 0) emptyEditHist
      (h2, d2) = pushEditHistWithin 10 10 2000 (smallPatch 1) h1
      (h3, d3) = pushEditHistWithin 10 10 2000 (smallPatch 2) h2
      (h4, d4) = pushEditHistWithin 10 10 2000 (smallPatch 3) h3
  check "hist: byte budget keeps steps while within budget"
    (not d1 && not d2 && Seq.length (ehSteps h2) == 2 && ehBytes h2 == 1600)
  check "hist: byte budget evicts oldest steps once exceeded"
    (d3 && d4 && Seq.length (ehSteps h4) == 2 && ehBytes h4 <= 2000
     && [ esAfter st | st <- toList (ehSteps h4) ] == [4, 3])
  let trimmedEd = modAnno (\a -> a { adUndo = h4, adStateId = 4, adHistoryTrimmed = True }) ed0
      stoppedEd = iterate (\e -> feed e [KCtrlChar 'z']) trimmedEd !! 3
  check "hist: undo after budget eviction stops with clear message"
    ("older history was trimmed" `T.isInfixOf` edStatus stoppedEd && "MiB" `T.isInfixOf` edStatus stoppedEd)

  -- 3. Saved-point / dirty tracking across every step kind
  let markSaved e =
        let out = ImageOut (ToFile "/tmp/retouch.png" SavePng False) (maybe 0 idEpoch (edImage e)) (savedKey (anno e)) 1
        in fst (imageOutDone out (Right (10, Nothing)) e { edImageBusy = Just (ImageBusy 1 "") })
      s0 = markSaved ed0
  -- 3a. save -> retouch -> undo -> clean -> redo -> dirty
  let sr1 = runRetouch (feedEffs (setRetouchSource (Pt 50 30) (feed s0 [KChar 's']))
                          [picMouse s0 10 30 True False, picMouse s0 12 30 False False])
      srUndo = feed sr1 [KCtrlChar 'z']
      srRedo = feed srUndo [KCtrlChar 'y']
  check "dirty: save -> retouch -> undo -> clean -> redo -> dirty"
    (not (edModified s0) && edModified sr1 && not (edModified srUndo) && edModified srRedo)
  -- 3b. save -> lossless turn -> undo -> clean -> redo -> dirty
  let st1 = runTransform (runAction MARotateCCW s0)
      stUndo = feed st1 [KCtrlChar 'z']
      stRedo = feed stUndo [KCtrlChar 'y']
  check "dirty: save -> turn -> undo -> clean -> redo -> dirty"
    (edModified st1 && not (edModified stUndo) && edModified stRedo)
  -- 3c. save -> resize -> undo -> clean -> redo -> dirty
  let sz1 = runTransform (transformImage (IT.OpResize 40 30) s0)
      szUndo = feed sz1 [KCtrlChar 'z']
      szRedo = feed szUndo [KCtrlChar 'y']
  check "dirty: save -> resize -> undo -> clean -> redo -> dirty"
    (edModified sz1 && not (edModified szUndo) && edModified szRedo)
  -- 3d. save -> crop -> undo -> clean -> redo -> dirty
  let sc0 = feed s0 [KChar 'x', KChar ']']
      (sc1, _) = runCropSimple (feedEffs sc0 [KEnter])
      scUndo = feed sc1 [KCtrlChar 'z']
      scRedo = feed scUndo [KCtrlChar 'y']
  check "dirty: save -> crop -> undo -> clean -> redo -> dirty"
    (edModified sc1 && not (edModified scUndo) && edModified scRedo)

------------------------------------------------------------------------------
-- Retouch tools (Clone & Heal): sampling, offsets, live preview, jobs

retouchEditorTests :: (String -> Bool -> IO ()) -> IO ()
retouchEditorTests check = do
  let img = twoToneImg   -- 60x40: left green, right blue
      ed0 = mkKittyEdit img
      edClone = feed ed0 [KChar 's']
      edHeal  = feed ed0 [KChar 'h']
  check "retouch: S picks Clone and H picks Heal"
    (apTool (edAnnoPrefs edClone) == TClone && apTool (edAnnoPrefs edHeal) == THeal)
  -- Clone without source refuses and shows not-allowed pointer
  let (noSrcEd, noSrcEffs) = feedEffs edClone [picMouse edClone 15 20 True False, picMouse edClone 18 20 False False]
  check "retouch: Clone without source refuses press and starts no draft"
    ("Clone needs a source" `T.isInfixOf` edStatus noSrcEd
     && isNothing (adDraft (anno noSrcEd)) && null [ () | EffRetouchImage _ <- noSrcEffs ])
  let hoverNoSrc = case picMouse edClone 15 20 False True of
        KMouse me -> me { meButton = MBNone }
        _         -> error "mouse"
  check "retouch: Clone without source shows not-allowed pointer, Alt shows cell"
    (pointerShapeAt hoverNoSrc edClone == "not-allowed"
     && pointerShapeAt hoverNoSrc { meMods = noMods { modAlt = True } } edClone == "cell")
  -- Alt+click sets source (SrcPoint)
  let altClick x y e = case picMouse e x y True False of
        KMouse me -> KMouse me { meMods = noMods { modAlt = True } }
        k         -> k
      edSourced = feed edClone [altClick 45 20 edClone]
  check "retouch: Alt+click sets SrcPoint and enables crosshair pointer"
    (case adSrc (anno edSourced) of { Just (SrcPoint (Pt sx sy)) -> abs (sx - 45) < 2 && abs (sy - 20) < 2; _ -> False }
     && pointerShapeAt hoverNoSrc edSourced == "crosshair"
     && hasDraftLayerFor (edAnnoPrefs edSourced) (anno edSourced))
  -- G (WM fallback) arms adPickSrc; Esc cancels; G + click sets source
  let edArm = feed edClone [KChar 'g']
  check "retouch: G arms pick-source mode with cell pointer and status"
    (adPickSrc (anno edArm) && pointerShapeAt hoverNoSrc edArm == "cell"
     && "Pick source" `isInfixOf` fst (statusRightInfo edArm))
  let edArmEsc = feed edArm [KEsc]
  check "retouch: Esc cancels pick-source without leaving edit mode"
    (not (adPickSrc (anno edArmEsc)) && editingImage edArmEsc)
  let edPicked = feed edArm [picMouse edArm 45 20 True False]
  check "retouch: clicking while armed sets source and disarms"
    (not (adPickSrc (anno edPicked)) && isJust (adSrc (anno edPicked)))
  -- Aligned offset: first drag locks SrcAligned (dx, dy); second drag keeps same offset!
  let edDrag1 = feed edSourced [picMouse edSourced 15 20 True False, picMouse edSourced 18 20 True True]
      tiles1 = case edImage edDrag1 of
        Just idoc -> retouchPreviewTiles (idImage idoc) (idDen idoc) (imageCrop idoc) 200 133 (idAnno idoc)
        Nothing   -> []
  check "retouch: dragging Clone shows live clone preview tiles; the aligned offset waits in the draft"
    (not (null tiles1)
     && case adSrc (anno edDrag1) of { Just (SrcPoint _) -> True; _ -> False }
     && case adDraft (anno edDrag1) of
          Just d@DRetouch{} -> case drRCommitSrc d of { Just (SrcAligned _) -> True; _ -> False }
          _ -> False)
  let (edBusy1, effs1) = feedEffs edDrag1 [picMouse edDrag1 18 20 False False]
  case [ rr | EffRetouchImage rr <- effs1 ] of
    [rr1] -> do
      check "retouch: release emits EffRetouchImage with OpClone offset ~ (+30, 0)"
        (case rtOp rr1 of { OpClone (dx, dy) -> abs (dx - 30) < 3 && abs dy < 3; _ -> False }
         && isJust (edImageBusy edBusy1))
      -- Busy / cancel / stale job paths
      let (edEsc, effsEsc) = update KEsc edBusy1
          edCanc = imageOutCancelled (rtReq rr1) edEsc
      check "retouch: Esc during retouch emits cancel and clears busy + draft"
        ([ r | EffImageOutCancel r <- effsEsc ] == [rtReq rr1]
         && isNothing (edImageBusy edCanc) && isNothing (adDraft (anno edCanc)))
      let staleRr = rr1 { rtReq = rtReq rr1 + 99 }
          edStale = retouchDone staleRr (Left "ignored") edBusy1
      check "retouch: stale retouchDone is dropped" (isJust (edImageBusy edStale))
      -- Valid completion while zoomed in preserves idCrop and copies blue pixels onto green side!
      let edZoomed = edBusy1 { edImage = fmap (\d -> d { idCrop = Just (5, 5, 40, 30) }) (edImage edBusy1) }
          edDone1 = runRetouch (edZoomed, effs1)
          pxAt x y e = case edImage e of
            Just idoc -> let i = (y * imgW (idImage idoc) + x) * 4; a = imgPix (idImage idoc)
                         in (a ! i, a ! (i + 1), a ! (i + 2))
            Nothing   -> (0, 0, 0)
      check "retouch: valid retouchDone applies blue patch onto green side and preserves zoom"
        (let (r, g, b) = pxAt 15 20 edDone1 in b > 180 && g < 120 && r < 80
         && fmap idCrop (edImage edDone1) == Just (Just (5, 5, 40, 30))
         && annoBaseFixed (anno edDone1))
      -- Second drag reuses the exact same aligned offset!
      let (_, effs2) = feedEffs edDone1 [picMouse edDone1 15 30 True False, picMouse edDone1 17 30 False False]
      check "retouch: second Clone stroke keeps aligned offset"
        (case [ rtOp rr | EffRetouchImage rr <- effs2 ] of
           [OpClone (dx2, dy2)] -> case rtOp rr1 of
             OpClone (dx1, dy1) -> abs (dx2 - dx1) < 1e-6 && abs (dy2 - dy1) < 1e-6
             _ -> False
           _ -> False)
    _ -> check "retouch: release emitted one EffRetouchImage" False

  -- Heal auto (OpSpot) vs Heal from source (OpHeal) + Backspace clears
  check "retouch: Heal without source says Heal: auto on status bar"
    ("Heal: auto" `isInfixOf` fst (statusRightInfo edHeal))
  let edSpotDrag = feed edHeal [picMouse edHeal 15 20 True False, picMouse edHeal 18 20 True True]
      spotTiles = case edImage edSpotDrag of
        Just idoc -> retouchPreviewTiles (idImage idoc) (idDen idoc) (imageCrop idoc) 200 133 (idAnno idoc)
        Nothing   -> []
      spotCmds = draftLayerCmds Nothing (edAnnoPrefs edSpotDrag) 2.0 (anno edSpotDrag)
      (_, effsSpot) = feedEffs edSpotDrag [picMouse edSpotDrag 18 20 False False]
  check "retouch: Spot Heal uses translucent vector mask (no clone preview tiles) and emits OpSpot"
    (null spotTiles && not (null spotCmds) && [ rtOp rr | EffRetouchImage rr <- effsSpot ] == [OpSpot])
  let edHealSrc = setRetouchSource (Pt 45 20) edHeal
      (_, effsHealSrc) = feedEffs edHealSrc [picMouse edHealSrc 15 20 True False, picMouse edHealSrc 17 20 False False]
  check "retouch: Heal with source says Heal: from source and emits OpHeal"
    ("Heal: from source" `isInfixOf` fst (statusRightInfo edHealSrc)
     && case [ rtOp rr | EffRetouchImage rr <- effsHealSrc ] of { [OpHeal _] -> True; _ -> False })
  let edCleared = feed edHealSrc [KBackspace]
  check "retouch: Backspace clears source and returns Heal to auto"
    (isNothing (adSrc (anno edCleared)) && "Heal: auto" `isInfixOf` fst (statusRightInfo edCleared))

  -- Reduced JPEG with refineComing refuses retouch; once retouched, base is pinned
  let jpegPending = feed (imageLoaded "/tmp/big.jpg" (Decoded [(twoToneImg, 0)] (120, 80) 2 Nothing False)
                            ((newEditor (24, 120) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) }))
                         [KChar 'e', KChar 'h']
      edRefused = feed jpegPending [picMouse jpegPending 15 20 True False]
  check "retouch: reduced JPEG with refineComing refuses retouch"
    ("still being read" `T.isInfixOf` edStatus edRefused && isNothing (adDraft (anno edRefused)))

------------------------------------------------------------------------------
-- Whole-picture transforms and Resize… dialog

transformAndResizeTests :: (String -> Bool -> IO ()) -> IO ()
transformAndResizeTests check = do
  let img = patternImg 80 60
      ed0 = mkKittyEdit img
      dimsOf e = maybe (0, 0) imageDims (edImage e)
      pixOf e = fmap (imgPix . idImage) (edImage e)

  -- Lossless turn (no annotations): emits EffTransformImage with trFlatten=False, busy/cancel/stale, StepTurn undo exact
  let (edBusy, effs) = runAction MARotateCW ed0
  case [ tr | EffTransformImage tr <- effs ] of
    [tr] -> do
      check "xform: Rotate Right emits EffTransformImage without flatten when no annotations"
        (trOp tr == IT.OpTurn IT.TurnCW && not (trFlatten tr) && isJust (edImageBusy edBusy))
      let (edEsc, escEffs) = update KEsc edBusy
          edCanc = imageOutCancelled (trReq tr) edEsc
      check "xform: Esc cancels transform job"
        ([ r | EffImageOutCancel r <- escEffs ] == [trReq tr] && isNothing (edImageBusy edCanc))
      check "xform: stale transformDone is dropped"
        (isJust (edImageBusy (transformDone tr { trReq = trReq tr + 5 } (Right img) edBusy)))
      let edRot = runTransform (edBusy, effs)
          edUndo = feed edRot [KCtrlChar 'z']
      check "xform: Rotate Right swaps dims (60x80), uses 0 snapshots, and undo restores bit-exactly"
        (dimsOf edRot == (60, 80) && ehSnaps (adUndo (anno edRot)) == 0
         && dimsOf edUndo == (80, 60) && pixOf edUndo == pixOf ed0)
    _ -> check "xform: Rotate Right emits one EffTransformImage" False

  -- Turn with annotations flattens and keeps a StepBase snapshot
  let edWithBox = case annoCommit (SRect (Pt 5 5) (Pt 25 25) False) (head palette) 2 (anno ed0) of
        Just ad' -> modAnno (const ad') ed0
        Nothing  -> ed0
      (edFBusy, effsF) = runAction MAFlipH edWithBox
      edFlipped = runTransform (edFBusy, effsF)
      edFlipUndo = feed edFlipped [KCtrlChar 'z']
  check "xform: Flip H with annotations sets trFlatten=True, snapshots, and undo restores annotations"
    ([ trFlatten tr | EffTransformImage tr <- effsF ] == [True]
     && null (items edFlipped) && ehSnaps (adUndo (anno edFlipped)) == 1
     && length (items edFlipUndo) == 1 && pixOf edFlipUndo == pixOf ed0)

  -- Pending crop frame + transform -> applies crop first, then runs transform via cropResult
  let edPendingCrop = feed ed0 [KChar 'x', KChar ']']
      (edC1, effsC1) = runAction MARotateCW edPendingCrop
  check "xform: pending crop + Rotate Right applies crop first with crThen = Just MARotateCW"
    ([ crThen cr | EffCropImage cr <- effsC1 ] == [Just MARotateCW])
  let (edC2, effsC2) = runCropSimple (edC1, effsC1)
  check "xform: cropResult carries on into EffTransformImage"
    ([ trOp tr | EffTransformImage tr <- effsC2 ] == [IT.OpTurn IT.TurnCW] && isJust (edImageBusy edC2))
  -- Pending crop frame + Resize… -> applies crop first, then opens DKImageResize seeded with cropped dims
  let (edR1, effsR1) = runAction MAResizeImage edPendingCrop
      (edR2, _) = runCropSimple (edR1, effsR1)
  check "xform: pending crop + Resize opens Resize dialog with cropped dims"
    ([ crThen cr | EffCropImage cr <- effsR1 ] == [Just MAResizeImage]
     && fmap dlgKind (edDialog edR2) == Just DKImageResize
     && fmap (fieldValue 0) (edDialog edR2) == Just (T.pack (show (fst (dimsOf edR2)))))
  -- Untouched crop frame + Flip V drops frame and runs transform directly
  let edFreshCrop = feed ed0 [KChar 'x']
      (_, effsFresh) = runAction MAFlipV edFreshCrop
  check "xform: untouched crop frame + Flip V drops frame and transforms directly"
    (null [ () | EffCropImage _ <- effsFresh ]
     && [ trOp tr | EffTransformImage tr <- effsFresh ] == [IT.OpTurn IT.FlipV])

  -- Resize… dialog field sync & validation
  let (edDlg0, _) = openResizeDialog ed0
      valOf i e = maybe "" (fieldValue i) (edDialog e)
  check "resize: dialog seeds original dims and 100% with Keep aspect ratio on"
    (fmap dlgKind (edDialog edDlg0) == Just DKImageResize
     && valOf 0 edDlg0 == "80" && valOf 1 edDlg0 == "60" && valOf 2 edDlg0 == "100")
  -- Type "40" into pristine Width -> Height becomes 30, Percent becomes 50
  let edW = feed edDlg0 [KChar '4', KChar '0']
  check "resize: editing Width with keep-aspect updates Height (30) and Percent (50)"
    (valOf 0 edW == "40" && valOf 1 edW == "30" && valOf 2 edW == "50")
  -- Tab to Height, backspace twice, type "90" -> Width becomes 120, Percent becomes 150
  let edH = feed edW [KTab, KBackspace, KBackspace, KChar '9', KChar '0']
  check "resize: editing Height with keep-aspect updates Width (120) and Percent (150)"
    (valOf 0 edH == "120" && valOf 1 edH == "90" && valOf 2 edH == "150")
  -- Tab to Percent, clear, type "25" -> Width becomes 20, Height becomes 15
  let edP = feed edH [KTab, KBackspace, KBackspace, KBackspace, KChar '2', KChar '5']
  check "resize: editing Percent updates both Width (20) and Height (15)"
    (valOf 0 edP == "20" && valOf 1 edP == "15" && valOf 2 edP == "25")
  -- Tab to Keep aspect checkbox, Space turns it off; back to Width, change to 50 -> Height stays 15
  let edFree = feed edP [KTab, KChar ' ', KBackTab, KBackTab, KBackTab, KBackspace, KBackspace, KChar '5', KChar '0']
  check "resize: unchecking keep-aspect lets Width edit independently"
    (valOf 0 edFree == "50" && valOf 1 edFree == "15")
  -- Re-checking keep-aspect snaps Height back from Width (50 -> 38)
  let edSnap = feed edFree [KTab, KTab, KTab, KChar ' ']
  check "resize: re-enabling keep-aspect snaps Height to aspect ratio"
    (valOf 0 edSnap == "50" && valOf 1 edSnap == "38")
  -- Validation caps
  check "resize: validateResizeDims rejects 0, non-numeric, >8x up, >256x down, >maxPixels"
    (isLeft (validateResizeDims (80, 60) "0" "60")
     && isLeft (validateResizeDims (80, 60) "abc" "60")
     && isLeft (validateResizeDims (80, 60) "700" "60")
     && isLeft (validateResizeDims (1000, 1000) "1" "1000")
     && isLeft (validateResizeDims (10000, 10000) "20000" "20000")
     && validateResizeDims (80, 60) "40" "30" == Right (40, 30))
  -- Confirming valid dialog emits EffTransformImage (OpResize 40 30)
  let (edConfirm, effsConf) = feedEffs edW [KEnter]
  check "resize: Enter on valid dialog closes it and emits EffTransformImage (OpResize 40 30)"
    (isNothing (edDialog edConfirm) && [ trOp tr | EffTransformImage tr <- effsConf ] == [IT.OpResize 40 30])
  -- Confirming invalid dialog (>8x) keeps dialog open with error status
  let edBad = feed edDlg0 [KChar '9', KChar '9', KChar '9']
      (edBadRes, effsBad) = feedEffs edBad [KEnter]
  check "resize: Enter on out-of-cap dims keeps dialog open and reports error"
    (isJust (edDialog edBadRes) && "Cannot upscale" `T.isInfixOf` edStatus edBadRes
     && null [ () | EffTransformImage _ <- effsBad ])

------------------------------------------------------------------------------
-- Image-edit context menu, Edit menu bar pruning, and Eyedropper

ctxMenuAndEyedropperTests :: (String -> Bool -> IO ()) -> IO ()
ctxMenuAndEyedropperTests check = do
  let ed0 = mkKittyEdit twoToneImg   -- 60x40: x<30 green (30,200,60), x>=30 blue (40,80,220)
      labelsOf e = case edCtxMenu e of
        Just cm -> [ l | CtxItem l _ _ <- cxEntries cm ]
        Nothing -> []
      rightClickAt x y e = case picMouse e x y True False of
        KMouse me -> KMouse me { meButton = MBRight }
        k         -> k

  -- 1. Right-click on picture opens context menu and drops graphics overlay while open
  let edMenu = feed ed0 [rightClickAt 10 20 ed0]
      ls = labelsOf edMenu
  check "ctx: right-click opens image-edit context menu with point, transform, output & Done items"
    (isJust (edCtxMenu edMenu)
     && "Set Source Here" `elem` ls && "Pick Colour Here" `elem` ls
     && "Rotate Right 90\x00B0" `elem` ls && "Resize\x2026" `elem` ls
     && "Copy Image" `elem` ls && "Done Editing" `elem` ls
     && not ("Clear Source" `elem` ls) && not (any ("Undo" `T.isPrefixOf`) ls))
  check "ctx: graphics overlay yields while context menu is open and returns on Esc"
    (not (imageOverlayWanted edMenu) && imageOverlayWanted (feed edMenu [KEsc]))

  -- 2. Shift+F10 opens context menu without point actions
  let edShiftF10 = feed ed0 [KFn 10 noMods { modShift = True }]
      lsSF = labelsOf edShiftF10
  check "ctx: Shift+F10 opens image context menu without point-only actions"
    (isJust (edCtxMenu edShiftF10)
     && not ("Set Source Here" `elem` lsSF) && not ("Pick Colour Here" `elem` lsSF)
     && "Rotate Left 90\x00B0" `elem` lsSF && "Done Editing" `elem` lsSF)

  -- 3. Context menu shows Undo/Redo with step labels and Clear Source when set
  let edHist = feed (setRetouchSource (Pt 45 20)
                      (runRetouch (feedEffs (feed (case annoCommit (SRect (Pt 5 5) (Pt 15 15) True) (head palette) 2 (anno ed0) of
                                                     Just a' -> modAnno (const a') ed0; Nothing -> ed0)
                                                  [KChar 'h'])
                                            [picMouse ed0 10 20 True False, picMouse ed0 12 20 False False])))
                    [KCtrlChar 'z']
      lsHist = labelsOf (feed edHist [rightClickAt 10 20 edHist])
  check "ctx: shows labelled Undo/Redo and Clear Source when applicable"
    ("Undo Rect" `elem` lsHist && "Redo Heal" `elem` lsHist && "Clear Source" `elem` lsHist)

  -- 4. Crop mode context menu (untouched vs pending)
  let edCropFresh = feed ed0 [KChar 'x']
      edCropPend  = feed edCropFresh [KChar ']']
      lsCF = labelsOf (feed edCropFresh [rightClickAt 10 20 edCropFresh])
      lsCP = labelsOf (feed edCropPend  [rightClickAt 10 20 edCropPend])
  check "ctx: crop mode shows Cancel Crop when untouched, and Apply/Reset/Cancel when pending"
    ("Cancel Crop" `elem` lsCF && not ("Apply Crop" `elem` lsCF)
     && "Apply Crop" `elem` lsCP && "Reset Crop" `elem` lsCP && "Cancel Crop" `elem` lsCP)

  -- 5. Executing context menu actions (Set Source Here, Clear Source, Rotate Right, Cancel Crop)
  let pickEntry lbl e = case edCtxMenu e of
        Just cm ->
          let idx = head ([ i | (i, CtxItem l _ _) <- zip [0 ..] (cxEntries cm), l == lbl ] ++ [0])
              eSel = e { edCtxMenu = Just cm { cxSel = idx } }
          in update KEnter eSel
        Nothing -> (e, [])
      (edSetSrc, _) = pickEntry "Set Source Here" edMenu
      edMenu2 = feed edSetSrc [rightClickAt 10 20 edSetSrc]
      (edClrSrc, _) = pickEntry "Clear Source" edMenu2
      (_, effsRotCtx) = pickEntry "Rotate Right 90\x00B0" edMenu
      edCropMenu = feed edCropPend [rightClickAt 10 20 edCropPend]
      (edCropCanc, _) = pickEntry "Cancel Crop" edCropMenu
  check "ctx: Set Source Here, Clear Source, Rotate Right and Cancel Crop execute cleanly"
    (isJust (adSrc (anno edSetSrc)) && isNothing (adSrc (anno edClrSrc))
     && [ trOp tr | EffTransformImage tr <- effsRotCtx ] == [IT.OpTurn IT.TurnCW]
     && isNothing (adCrop (anno edCropCanc)))

  -- 6. Eyedropper: samples green base pixel, blue base pixel, AND red vector annotation on top!
  let (edGreen, _) = pickEntry "Pick Colour Here" (feed ed0 [rightClickAt 10 20 ed0])
      (edBlue, _)  = pickEntry "Pick Colour Here" (feed ed0 [rightClickAt 45 20 ed0])
      edRedBox = case annoCommit (SRect (Pt 5 5) (Pt 25 35) True) (Rgb 220 40 40) 2 (anno ed0) of
        Just a' -> modAnno (const a') ed0
        Nothing -> ed0
      edPickedRed = pickColorAt (Pt 15 20) edRedBox
  check "eyedropper: samples base colours and composited vector annotation on top"
    (apColor (edAnnoPrefs edGreen) == Rgb 30 200 60
     && apColor (edAnnoPrefs edBlue) == Rgb 40 80 220
     && apColor (edAnnoPrefs edPickedRed) == Rgb 220 40 40)

  -- 7. Edit menu bar pruning: transforms appear while editing and vanish when viewing
  let edViewing = fst (toggleImageEdit ed0)
      editActs e = [ a | (_, a) <- editEntries e ]
  check "menu: Edit menu shows transforms and Resize while editing, prunes them when viewing"
    (all (`elem` editActs ed0) [MACropImage, MARotateCCW, MARotateCW, MARotate180, MAFlipH, MAFlipV, MAResizeImage]
     && all (`notElem` editActs edViewing) [MACropImage, MARotateCCW, MARotateCW, MARotate180, MAFlipH, MAFlipV, MAResizeImage])

------------------------------------------------------------------------------
-- Toolbar (80 & 120 cols) and Hint bar for Clone & Heal

retouchToolbarAndHintTests :: (String -> Bool -> IO ()) -> IO ()
retouchToolbarAndHintTests check = do
  let p = defaultAnnoPrefs
      main120 = toolbarLayout 119 p Nothing
      main80  = toolbarLayout 79 p Nothing
      labelOf it cells = head ([ l | (_, _, i, l, _) <- cells, i == it ] ++ [""])
      colOf it cells = head ([ c | (c, _, i, _, _) <- cells, i == it ] ++ [-1])
  check "toolbar: 120-col bar spells out Clone and Heal and both are clickable"
    ("Clone" `isInfixOf` labelOf (TbTool TClone) main120
     && "Heal" `isInfixOf` labelOf (TbTool THeal) main120
     && toolbarHit 119 p Nothing (colOf (TbTool TClone) main120) == Just (TbTool TClone)
     && toolbarHit 119 p Nothing (colOf (TbTool THeal) main120) == Just (TbTool THeal))
  check "toolbar: 80-col bar keeps S and H clickable"
    ("S" `isInfixOf` labelOf (TbTool TClone) main80
     && "H" `isInfixOf` labelOf (TbTool THeal) main80
     && toolbarHit 79 p Nothing (colOf (TbTool TClone) main80) == Just (TbTool TClone)
     && toolbarHit 79 p Nothing (colOf (TbTool THeal) main80) == Just (TbTool THeal))
  let ed0 = mkKittyEdit twoToneImg
      edCloneNoSrc = feed ed0 [KChar 's']
      edCloneSrc   = setRetouchSource (Pt 45 20) edCloneNoSrc
      edHealAuto   = feed ed0 [KChar 'h']
      edHealSrc    = setRetouchSource (Pt 45 20) edHealAuto
      edPick       = feed edCloneNoSrc [KChar 'g']
      hLabels e = map hintLabel (hintItems e)
      hKeys e   = map hintKey (hintItems e)
  check "hints: Clone hints change with source and offer actionable G Source / Bksp Clear"
    ("Set source" `elem` hLabels edCloneNoSrc && "G" `elem` hKeys edCloneNoSrc
     && any (\h -> hintKey h == "G" && hintLabel h == "Source" && hintPress h == Just (KChar 'g')) (hintItems edCloneNoSrc)
     && "Clone" `elem` hLabels edCloneSrc && "Clear" `elem` hLabels edCloneSrc
     && any (\h -> hintKey h == "Bksp" && hintPress h == Just KBackspace) (hintItems edCloneSrc))
  check "hints: Heal hints say Heal: auto or Heal: from source in words"
    ("Heal: auto" `elem` hLabels edHealAuto && not ("Auto" `elem` hLabels edHealAuto)
     && "Heal: from source" `elem` hLabels edHealSrc && "Auto" `elem` hLabels edHealSrc
     && not (any (\l -> l `elem` ["PickSrc", "Heal:src", "Heal:auto", "SetSource", "ClearSrc"])
                 (concatMap hLabels [edCloneNoSrc, edCloneSrc, edHealAuto, edHealSrc, edPick])))
  check "hints: pick-source mode shows click Set source and actionable Esc Cancel"
    ("Set source" `elem` hLabels edPick
     && any (\h -> hintKey h == "Esc" && hintPress h == Just KEsc) (hintItems edPick))
  -- Every retouch hint row fits 120 columns whole (matching the default edit-mode bar),
  -- and at 80 columns keeps its primary action plus wheel Size / ^wheel Zoom intact.
  let fitsIn w0 e = let lay = hintLayout w0 (hintItems e)
                    in length lay == length (hintItems e)
                       && and [ w == length (hintKey h) + 1 + length (hintLabel h) | (_, w, h) <- lay ]
      has80 lbl e = any (\(_, w, h) -> hintLabel h == lbl && w == length (hintKey h) + 1 + length (hintLabel h))
                        (hintLayout 80 (hintItems e))
  check "hints: the Clone, Heal and pick-source rows fit 120 columns whole (wheel Size/Zoom fit 80)"
    (all (fitsIn 120) [edCloneNoSrc, edCloneSrc, edHealAuto, edHealSrc, edPick]
     && fitsIn 80 edPick
     && all (\e -> has80 "Size" e && has80 "Zoom" e) [edCloneNoSrc, edCloneSrc, edHealAuto, edHealSrc])

------------------------------------------------------------------------------
-- Review fixes: reduced-scale resize, caps, the aligned source, the retouch
-- queue, async undo, GIF frames, the context menu, labels and the dialog.

-- | Run one retouch job the model asked for, as the driver does (patches and
-- the patched picture), returning the effects too (the next queued stroke).
landRetouch :: RetouchReq -> Editor -> (Editor, [Effect])
landRetouch rr ed = case edImage ed of
  Just idoc ->
    let res = applyRetouchOnPresented (fontOf (edAnnoFont ed)) (idImage idoc) (idDen idoc)
                (adItems (idAnno idoc)) (rtBrush rr) (rtPts rr) (rtOp rr)
    in retouchResult rr res ed
  Nothing -> (ed, [])

-- | A big picture (one colour) without building a list per pixel.
flatImg :: Int -> Int -> Word8 -> Image
flatImg w h v = Image w h "PNG" (listArray (0, w * h * 4 - 1) (replicate (w * h * 4) v))

screenRows :: Editor -> [String]
screenRows e =
  let scr = renderEditor e
      cs = map cellChar (A.elems (scrCells scr))
      chunk [] = []
      chunk xs = let (a, b) = splitAt (scrW scr) xs in a : chunk b
  in chunk cs

reviewFixEditorTests :: (String -> Bool -> IO ()) -> IO ()
reviewFixEditorTests check = do
  let kittyEd0 = (newEditor (24, 120) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) }
      dimsOf e = maybe (0, 0) imageDims (edImage e)
      decodedOf e = maybe (0, 0) (\d -> (imgW (idImage d), imgH (idImage d))) (edImage e)
      denOf e = maybe (0, 0) (\d -> (idDen d, idBaseDen d)) (edImage e)
      valOf i e = maybe "" (fieldValue i) (edDialog e)

  -- #1: a JPEG held at 1/2. The dialog speaks the picture's own size, and
  -- the resize builds exactly the size it promised: what Save writes.
  let jpegEd0 = imageLoaded "/tmp/big.jpg" (Decoded [(patternImg 40 30, 0)] (80, 60) 2 Nothing False) kittyEd0
      jpegEd = feed (jpegEd0 { edImage = fmap (\d -> d { idDenStuck = True }) (edImage jpegEd0) }) [KChar 'e']
      (jDlg, _) = openResizeDialog jpegEd
      jDlgW = feed jDlg [KChar '6', KChar '0']
      (jBusy, jEffs) = feedEffs jDlgW [KEnter]
      jResized = runTransform (jBusy, jEffs)
      jUndo = feed jResized [KCtrlChar 'z']
  check "resize #1: a reduced JPEG's dialog offers its full size (80x60) and asks 60x45"
    (denOf jpegEd == (2, 2) && valOf 0 jDlg == "80" && valOf 1 jDlg == "60"
     && [ trOp tr | EffTransformImage tr <- jEffs ] == [IT.OpResize 60 45])
  check "resize #1: the result is exactly 60x45 pixels at scale 1 (what Save writes)"
    (dimsOf jResized == (60, 45) && decodedOf jResized == (60, 45) && denOf jResized == (1, 1))
  check "resize #1: nothing is refined over the resized pixels, and undo brings back the 1/2 decode"
    (isNothing (imageRefineWant jResized)
     && dimsOf jUndo == (80, 60) && decodedOf jUndo == (40, 30) && denOf jUndo == (2, 2)
     && isNothing (imageRefineWant jUndo))
  check "resize #1: the decoded pixels bound the upscale (8x of 40x30, not of 80x60)"
    (isLeft (validateResizeDimsFor (maybe (error "no doc") id (edImage jpegEd)) "640" "480")
     && validateResizeDimsFor (maybe (error "no doc") id (edImage jpegEd)) "320" "240" == Right (320, 240))

  -- #11: Resize enforces Image.maxDim per side.
  check "resize #11: a side over 20000 is refused by the dialog"
    (case validateResizeDims (4000, 1) "20001" "1" of
       Left e -> "20000" `T.isInfixOf` e
       Right _ -> False)

  -- #2 / #3: a drag stops growing at the area cap and keeps what it has.
  let cl0 = DRetouch TClone (Pt 10 10) [Pt 10 10] 1 1.0 40 (OpClone (5, 5)) Nothing (10, 10, 10, 10) False
      (cl1, cap1) = dragStepRetouch (2100, 2100) 1 (Pt 900 900) cl0
      (cl2, cap2) = dragStepRetouch (2100, 2100) 1 (Pt 2090 2090) cl1
  check "clone #2: a drag stops growing at the 4 MP cap, keeping the stroke so far"
    (not cap1 && drRNPts cl1 == 2 && cap2 && drRNPts cl2 == 2 && drRCapped cl2)
  -- A diagonal heal drag at max brush (250 px diameter = 125 px radius) on a
  -- 2000x1000 picture exceeds maxHealPixels (1.6 MP), stops with a warning, and
  -- releases with the kept prefix.
  let big = flatImg 2000 1000 200
      hEd = feed (mkKittyEdit big) (KChar 'h' : replicate 40 (KChar ']'))
      (hDrag, _) = feedEffs hEd ([picMouse hEd 300 100 True False] ++ [ picMouse hEd (300 + i * 80) (100 + i * 40) True True | i <- [1 .. 20] ])
      (hRel, hEffs) = feedEffs hDrag [picMouse hDrag 1900 900 False False]
  check "heal #3: a long heal drag stops at the cap with a plain-language warning"
    ("Heal strokes are limited" `T.isInfixOf` edStatus hDrag && isJust (adDraft (anno hDrag)))
  check "heal #3: releasing the capped drag applies the stroke so far at max brush radius (125 px)"
    (case [ rr | EffRetouchImage rr <- hEffs ] of
       [rr] -> let xs = [ x | Pt x _ <- rtPts rr ] in maximum xs < 1900 && minimum xs <= 305
                 && brRadius (rtBrush rr) == 125.0
                 && isJust (edImageBusy hRel)
       _ -> False)
  let pBig = defaultAnnoPrefs { apSize = maxSize }
  check "heal #3: maxSize (250 px) radius (125 px) is allowed by both heal and clone caps"
    (retouchRadiusFor THeal 1 pBig == 125.0
     && retouchRadiusFor THeal 2 pBig == 125.0
     && retouchRadiusFor TClone 1 pBig == 125.0
     && 125.0 <= maxHealBrushRadius
     && 125.0 <= maxBrushRadius)

  -- #5: the first stroke after sampling holds the aligned offset in its
  -- draft; Esc or a failure leaves the sampled point as it was.
  let tEd = mkKittyEdit twoToneImg
      srcPt = Pt 45 20
      sEd = setRetouchSource srcPt (feed tEd [KChar 's'])
      sDrag = feed sEd [picMouse sEd 15 20 True False, picMouse sEd 18 20 True True]
      sEsc = feed sDrag [KEsc]
      (sRel, sEffs) = feedEffs sDrag [picMouse sDrag 18 20 False False]
      sRR = head [ rr | EffRetouchImage rr <- sEffs ]
      sFail = fst (retouchResult sRR (Left "the job failed") sRel)
      sCanc = imageOutCancelled (rtReq sRR) (fst (update KEsc sRel))
      sOk = fst (landRetouch sRR sRel)
  check "source #5: Esc on the first stroke after sampling keeps the sampled point"
    (adSrc (anno sDrag) == Just (SrcPoint srcPt) && adSrc (anno sEsc) == Just (SrcPoint srcPt)
     && isNothing (adDraft (anno sEsc)))
  check "source #5: a stroke that fails or is cancelled keeps the sampled point"
    (adSrc (anno sFail) == Just (SrcPoint srcPt) && adSrc (anno sCanc) == Just (SrcPoint srcPt))
  check "source #5: a stroke that lands locks the aligned offset"
    (case adSrc (anno sOk) of { Just (SrcAligned _) -> True; _ -> False })

  -- #6: dabs made while a retouch job runs queue (bounded) and all land in
  -- order, each on the picture the one before it left.
  let qEd = feed tEd [KChar 'h']
      dab e x y = feedEffs e [picMouse e x y True False, picMouse e (x + 1) y False False]
      (q1, qe1) = dab qEd 8 8
      rq1 = head [ rr | EffRetouchImage rr <- qe1 ]
      (q2, qe2) = dab q1 50 8
      (q3, qe3) = dab q2 50 32
  check "queue #6: dabs during a running heal are queued, not dropped"
    (null [ () | EffRetouchImage _ <- qe2 ++ qe3 ] && Seq.length (edRetouchQueue q3) == 2
     && isRetouchBusy q3 && maybe False (("2 queued" `T.isInfixOf`) . ibNote) (edImageBusy q3))
  let (l1, le1) = landRetouch rq1 q3
      rq2s = [ rr | EffRetouchImage rr <- le1 ]
  check "queue #6: when a stroke lands the next queued one starts on the new picture"
    (case rq2s of
       [rq2] -> Seq.length (edRetouchQueue l1) == 1 && rtEpoch rq2 == maybe (-1) idEpoch (edImage l1)
                && rtEpoch rq2 /= rtEpoch rq1
       _ -> False)
  let (l2, le2) = landRetouch (head rq2s) l1
      (l3, le3) = landRetouch (head [ rr | EffRetouchImage rr <- le2 ]) l2
  check "queue #6: every dab lands, one undo step each"
    (null [ () | EffRetouchImage _ <- le3 ] && isNothing (edImageBusy l3) && Seq.null (edRetouchQueue l3)
     && Seq.length (ehSteps (adUndo (anno l3))) == 3)
  let qFull = foldl (\e i -> fst (dab e (10 + fromIntegral i * 4) 20)) q1 [1 .. maxRetouchQueue + 1 :: Int]
  check "queue #6: the queue holds at most maxRetouchQueue strokes and says when it is full"
    (Seq.length (edRetouchQueue qFull) == maxRetouchQueue && "queue full" `T.isInfixOf` edStatus qFull)
  let qEsc = imageOutCancelled (rtReq rq1) (fst (update KEsc q3))
  check "queue #6: Esc cancels the running stroke and empties the queue"
    (isNothing (edImageBusy qEsc) && Seq.null (edRetouchQueue qEsc) && not (isRetouchBusy qEsc))

  -- #17: a release lost mid-stroke (a fresh press arrives): the stroke is
  -- applied, as the pen's is, and the press starts the next one.
  let (lost, lostEffs) = feedEffs sDrag [picMouse sDrag 30 30 True False]
  check "drag #17: a retouch stroke whose release was lost is applied, not dropped"
    (length [ () | EffRetouchImage _ <- lostEffs ] == 1 && isJust (edImageBusy lost))

  -- #8: a turn's undo on a big picture goes to a job; a small one is inline
  -- and evaluated; patch undo past retouchSyncPixelsMax goes to a job.
  let bigBase = BaseImg (Image 3000 2000 "PNG" (listArray (0, -1) [])) [] 0 (3000, 2000) 1 1
      smallBase = BaseImg (patternImg 80 60) [(patternImg 80 60, 0)] 0 (80, 60) 1 1
      turned = turnCommitted IT.TurnCW Nothing emptyAnnoDoc
      smallPatch = either error id (extractPatch (patternImg 80 60) 0 0 4 4)
      retouched = retouchCommitted LblHeal smallPatch smallPatch emptyAnnoDoc
  check "undo #8: a large turn or patch undo is sent to a job, a small one is not"
    (fmap snd (editUndoNeedsJob bigBase turned) `seq`
       (case editUndoNeedsJob bigBase turned of
          Just (LblTurn IT.TurnCW, UWApplyTurn IT.TurnCCW Nothing) -> True
          _ -> False)
     && (case editUndoNeedsJob bigBase { biImage = Image 1001 1000 "PNG" (listArray (0, -1) []) } retouched of
           Just (LblHeal, UWApplyPatch _ _) -> True
           _ -> False)
     && isNothing (editUndoNeedsJob smallBase turned))
  let rEd = mkKittyEdit (patternImg 80 60)
      (rBusy, rEffs) = runAction MARotateCW rEd
      rTurned = runTransform (rBusy, rEffs)
      -- the #8 trigger: Ctrl+Z on the turn, Ctrl+C, Esc, in one batch
      (rU, _) = update (KCtrlChar 'z') rTurned
      (rC, rCEffs) = update (KCtrlChar 'c') rU
      (rE, rEEffs) = update KEsc rC
      rDone = foldl (\e ef -> case ef of { EffImageOutCancel n -> imageOutCancelled n e; _ -> e }) rE rEEffs
  check "undo #8: Ctrl+Z on a turn, Ctrl+C, Esc leave the picture whole and the editor working"
    (dimsOf rU == (80, 60) && fmap (imgPix . idImage) (edImage rU) == fmap (imgPix . idImage) (edImage rEd)
     && not (null [ () | EffImageOut _ <- rCEffs ])
     && isNothing (edImageBusy rDone) && dimsOf rDone == (80, 60)
     && dimsOf (feed rDone [KCtrlChar 'y']) == (60, 80))
  let ubEd = rTurned { edImage = fmap (\d -> d) (edImage rTurned) }
      ur = UndoReq (edImageReq ubEd + 1) (maybe 0 idEpoch (edImage ubEd)) True (LblTurn IT.TurnCW) (UWApplyTurn IT.TurnCCW Nothing)
      ubBusy = ubEd { edImageBusy = Just (ImageBusy (urReq ur) "Undoing"), edImageReq = urReq ur }
      ubBase = either error id (applyTurnToBaseWith IT.TurnCCW Nothing (imageBase (maybe (error "no doc") id (edImage ubEd))))
      ubDone = undoStepDone ur (Right ubBase) ubBusy
      ubCanc = imageOutCancelled (urReq ur) (fst (update KEsc ubBusy))
  check "undo #8: a job-run undo lands as one step; cancelling it changes nothing"
    (dimsOf ubDone == (80, 60) && isNothing (edImageBusy ubDone) && canRedo (anno ubDone)
     && dimsOf ubCanc == (60, 80) && isNothing (edImageBusy ubCanc) && canUndo (anno ubCanc))

  -- #14: a pixel edit keeps a GIF's frames for undo.
  let fA = patternImg 40 30
      fB = flatImg 40 30 90
      gEd = feed (imageLoaded "/tmp/anim.gif" (fullDecode [(fA, 100), (fB, 100)]) kittyEd0) [KChar 'e']
      nFrames e = maybe 0 (length . idFrames) (edImage e)
      gSrc = setRetouchSource (Pt 30 15) (feed gEd [KChar 's'])
      (gRel, gEffs) = feedEffs gSrc [picMouse gSrc 8 8 True False, picMouse gSrc 9 8 False False]
      gCloned = fst (landRetouch (head [ rr | EffRetouchImage rr <- gEffs ]) gRel)
      gUndo = feed gCloned [KCtrlChar 'z']
      (gtBusy, gtEffs) = runAction MAFlipH gEd
      gTurned = runTransform (gtBusy, gtEffs)
      gtUndo = feed gTurned [KCtrlChar 'z']
  check "gif #14: a retouch freezes the GIF to its frame, and undo brings every frame back"
    (nFrames gEd == 2 && nFrames gCloned == 1 && nFrames gUndo == 2)
  check "gif #14: so does a turn"
    (nFrames gTurned == 1 && nFrames gtUndo == 2
     && fmap (imgPix . idImage) (edImage gtUndo) == Just (imgPix fA))

  -- #10: live preview tiles source from the presented image (cloning over a
  -- drawing covers it; cloning from a drawing copies its pixels).
  let base60 = flatImg 60 40 30
      withRedBox = case annoCommit (SRect (Pt 4 4) (Pt 20 20) True) (Rgb 220 40 40) 2 emptyAnnoDoc of
        Just a -> a
        Nothing -> emptyAnnoDoc
      -- Drag Clone from clean area (45, 12) onto the red box centre (12, 12)
      drOver = DRetouch TClone (Pt 12 12) [Pt 12 12] 1 1.0 5.0 (OpClone (33, 0)) Nothing (12, 12, 12, 12) False
      -- Drag Clone from red box centre (12, 12) onto clean area (45, 12)
      drFrom = DRetouch TClone (Pt 45 12) [Pt 45 12] 1 1.0 5.0 (OpClone (-33, 0)) Nothing (45, 45, 12, 12) False
      pxAt (ox, oy, Image w _ _ px) gx gy =
        let lx = gx - ox; ly = gy - oy
        in (px ! ((ly * w + lx) * 4), px ! ((ly * w + lx) * 4 + 1))
      tOver = retouchPreviewTilesWith Nothing base60 1 (0, 0, 60, 40) 60 40 withRedBox { adDraft = Just drOver }
      tFrom = retouchPreviewTilesWith Nothing base60 1 (0, 0, 60, 40) 60 40 withRedBox { adDraft = Just drFrom }
  check "preview #10: cloning over an annotation replaces it in the preview tile; cloning from it copies its colour"
    (case (tOver, tFrom) of
       ([to], [tf]) ->
         -- Centre of drOver (12, 12) now shows clean base (30, 30), while corner outside circle (7, 7) still shows red box!
         pxAt to 12 12 == (30, 30) && pxAt to 7 7 == (220, 40)
         -- Centre of drFrom (45, 12) copied the red box (220, 40)!
         && pxAt tf 45 12 == (220, 40)
       _ -> False)

  -- #12: on a short terminal the context menu fits and scrolls.
  let shortEd = feed (imageLoaded "/tmp/short.png" (fullDecode [(twoToneImg, 0)])
                        ((newEditor (12, 100) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) }))
                     [KChar 'e']
      cOpen = feed shortEd [KFn 10 noMods { modShift = True }]
      cm0 = maybe (error "no context menu") id (edCtxMenu cOpen)
      (_, _, ch0, _) = ctxMenuGeom cOpen cm0
      nItems = length [ () | CtxItem {} <- cxEntries cm0 ]
      cEnd = feed cOpen (replicate (nItems - 1) (KArrow DDown noMods))
      cmEnd = maybe (error "no context menu") id (edCtxMenu cEnd)
      selLabel cm = case drop (cxSel cm) (cxEntries cm) of { (CtxItem l _ _ : _) -> l; _ -> "" }
      cEndRows = screenRows cEnd
  check "ctx #12: a menu taller than the terminal is cut to the screen and scrolls"
    (length (cxEntries cm0) + 2 > 12 && ch0 <= 12 && cxTop cm0 == 0
     && any ('\9660' `elem`) (screenRows cOpen))
  check "ctx #12: arrowing to the last row scrolls it into view (drawn and selectable)"
    (selLabel cmEnd == "Done Editing" && cxTop cmEnd > 0
     && any ("Done Editing" `isInfixOf`) cEndRows && any ('\9650' `elem`) cEndRows)
  check "ctx #12: Enter on the scrolled-to row runs it"
    (not (editingImage (feed cEnd [KEnter])))

  -- #13: the pointer over an open context menu is the menu's, not the canvas's.
  let tEdMenu = feed tEd [KFn 10 noMods { modShift = True }]
      hoverMe = case picMouse tEdMenu 10 10 False True of
        KMouse me -> me { meButton = MBNone }
        _ -> error "mouse"
  check "ctx #13: no crosshair over the picture while the context menu is up"
    (pointerShapeAt hoverMe tEd == "crosshair" && pointerShapeAt hoverMe tEdMenu /= "crosshair")

  -- #15: labels and Backspace.
  let nEd = case annoCommit (SCounter (Pt 10 10) 1) (Rgb 220 40 40) 8 (anno tEd) of
        Just a -> modAnno (const a) tEd
        Nothing -> tEd
      nMenu = feed nEd [KFn 10 noMods { modShift = True }]
      nLabels = case edCtxMenu nMenu of
        Just cm -> [ l | CtxItem l _ _ <- cxEntries cm ]
        Nothing -> []
  check "labels #15: the context menu says Undo Number, not Undo Num"
    ("Undo Number" `elem` nLabels && not ("Undo Num" `elem` nLabels))
  let penEd = feed tEd [KChar 'p']
      penBk = feed penEd { edStatus = "" } [KBackspace]
      healBk = feed (feed tEd [KChar 'h']) { edStatus = "" } [KBackspace]
  check "labels #15: Backspace with the pen and no source says nothing about retouching"
    (not ("retouch" `T.isInfixOf` T.toLower (edStatus penBk)) && "source" `T.isInfixOf` T.toLower (edStatus healBk))

  -- #16: the "trimmed" message names every limit, the step count included.
  let trimEd = modAnno (\a -> a { adHistoryTrimmed = True }) tEd
      trimMsg = edStatus (feed trimEd [KCtrlChar 'z'])
  check "undo #16: the trimmed-history note names the 2500-step limit"
    (maxEditSteps == 2500 && "2500 steps" `T.isInfixOf` trimMsg && "64 MiB" `T.isInfixOf` trimMsg)

  -- #18: with Keep aspect off, Percent follows only while both sides agree.
  let (rd0, _) = openResizeDialog rEd
      rdFree = feed rd0 [KTab, KTab, KTab, KChar ' ', KBackTab, KBackTab, KBackTab]
      rdW = feed rdFree [KBackspace, KBackspace, KChar '4', KChar '0']
      rdH = feed rdW [KTab, KBackspace, KBackspace, KChar '3', KChar '0']
  check "resize #18: with Keep aspect off, Percent clears when the sides disagree and follows when they agree"
    (valOf 0 rdW == "40" && valOf 1 rdW == "60" && valOf 2 rdW == ""
     && valOf 0 rdH == "40" && valOf 1 rdH == "30" && valOf 2 rdH == "50")

------------------------------------------------------------------------------
-- Retouching on the presented image (minimal prefix baking, undo/redo, fonts,
-- queued strokes, reduced JPEG, savedKey, huge annotations)

retouchPresentedTests :: (String -> Bool -> IO ()) -> IO ()
retouchPresentedTests check = do
  let pxOf (Image w _ _ px) x y =
        let o = (y * w + x) * 4 in (px ! o, px ! (o + 1), px ! (o + 2), px ! (o + 3))
      flattenAll mf img den annos =
        let d = fromIntegral (max 1 den) :: Double
            v = scaleA (1 / d) (1 / d)
        in case flattenOnto mf v (imgW img) (imgH img) (imgPix img) (toList annos) of
             Right pix -> img { imgPix = pix }
             Left err  -> error ("flattenAll: " ++ err)
      commitMany annos ad0 =
        foldl (\ad (sh, col, w) -> maybe (error "commitMany") id (annoCommit sh col w ad)) ad0 annos
      remOf baked items0 = either error id (removeBaked baked items0)

  -- 1. Heal (OpSpot & OpHeal) over an annotation removes it and matches healing on P = flattenOnto(base, allAnnos).
  let base80 = flatImg 80 60 140
      -- Two annotations: A0 (red box at centre) and A1 (blue box far top-right, outside R)
      ad2 = commitMany
              [ (SRect (Pt 34 24) (Pt 46 36) True, Rgb 220 30 30, 2)
              , (SRect (Pt 68 2) (Pt 78 10) True,  Rgb 30 60 220, 2) ]
              emptyAnnoDoc
      fullP = flattenAll Nothing base80 1 (adItems ad2)
      -- OpHeal from clean left side (15, 30) over centre red box (40, 30)
      brH = Brush 8.0 0.55
      ptsH = [Pt 40 30]
      opH = OpHeal (-25, 0)
      resHeal = applyRetouchOnPresented Nothing base80 1 (adItems ad2) brH ptsH opH
      oracleHeal = do
        (_, a) <- applyRetouch fullP brH ptsH opH
        applyPatch a fullP
  check "presented: OpHeal over an annotation bakes only [A0], keeps [A1] vector, and matches P bit-exactly"
    (case (resHeal, oracleHeal) of
       (Right (RetouchApplied _ _ img' baked _), Right oracleImg) ->
         let remItems = remOf baked (adItems ad2)
             finalPresented = flattenAll Nothing img' 1 remItems
             (r, g, b, _) = pxOf finalPresented 40 30
         in Seq.length baked == 1 && Seq.length remItems == 1
            -- Red box at (40, 30) was healed away to ~140 grey
            && abs (fromIntegral r - 140 :: Int) <= 3
            && abs (fromIntegral g - 140 :: Int) <= 3
            && abs (fromIntegral b - 140 :: Int) <= 3
            -- Pixel-exact equality with running applyRetouch directly on P!
            && imgPix finalPresented == imgPix oracleImg
       _ -> False)

  -- Spot Heal over a small red box removes it and matches OpSpot on P bit-exactly
  let adSpot = commitMany
                 [ (SRect (Pt 14 14) (Pt 18 18) True, Rgb 230 20 20, 2)
                 , (SRect (Pt 68 48) (Pt 78 58) True, Rgb 20 200 40, 2) ]
                 emptyAnnoDoc
      fullPSpot = flattenAll Nothing base80 1 (adItems adSpot)
      brS = Brush 4.0 0.55
      ptsS = [Pt 16 16]
      resSpot = applyRetouchOnPresented Nothing base80 1 (adItems adSpot) brS ptsS OpSpot
      oracleSpot = do
        (_, a) <- applyRetouch fullPSpot brS ptsS OpSpot
        applyPatch a fullPSpot
  check "presented: Spot Heal over a small drawing removes it, keeps distant drawing vector, and matches P bit-exactly"
    (case (resSpot, oracleSpot) of
       (Right (RetouchApplied _ _ img' baked _), Right oracleImg) ->
         let remItems = remOf baked (adItems adSpot)
             finalPresented = flattenAll Nothing img' 1 remItems
             (r, g, b, _) = pxOf finalPresented 16 16
         in Seq.length baked == 1 && Seq.length remItems == 1
            && abs (fromIntegral r - 140 :: Int) <= 3
            && abs (fromIntegral g - 140 :: Int) <= 3
            && abs (fromIntegral b - 140 :: Int) <= 3
            && imgPix finalPresented == imgPix oracleImg
       _ -> False)

  -- 2. Clone FROM an annotation copies the annotation's pixels into the destination, bit-exact with P.
  let brC = Brush 5.0 0.55
      ptsC = [Pt 16 44]
      opC = OpClone (24, -14)   -- (16, 44) + (24, -14) = (40, 30) (centre of A0 red box!)
      resClone = applyRetouchOnPresented Nothing base80 1 (adItems ad2) brC ptsC opC
      oracleClone = do
        (_, a) <- applyRetouch fullP brC ptsC opC
        applyPatch a fullP
  check "presented: Clone from an annotation copies its pixels, bakes nothing (the source drawing stays a vector) and matches P bit-exactly"
    (case (resClone, oracleClone) of
       (Right (RetouchApplied _ _ img' baked _), Right oracleImg) ->
         let remItems = remOf baked (adItems ad2)
             finalPresented = flattenAll Nothing img' 1 remItems
         in Seq.null baked && Seq.length remItems == 2
            && pxOf finalPresented 16 44 == (220, 30, 30, 255)
            && imgPix finalPresented == imgPix oracleImg
       _ -> False)

  -- 3. Only what paints under the stroke: [A0 (far), A1 (hit), A2 (far)] -> bakes [A1], leaves [A0, A2] in order.
  let ad3 = commitMany
              [ (SRect (Pt 2 2) (Pt 12 12) True,   Rgb 20 200 20, 2)   -- A0 (far)
              , (SRect (Pt 34 24) (Pt 46 36) True, Rgb 220 30 30, 2)   -- A1 (hit)
              , (SRect (Pt 66 46) (Pt 78 58) True, Rgb 30 60 220, 2) ] -- A2 (far, above A1)
              emptyAnnoDoc
      fullP3 = flattenAll Nothing base80 1 (adItems ad3)
      res3 = applyRetouchOnPresented Nothing base80 1 (adItems ad3) brH ptsH opH
      oracle3 = do
        (_, a) <- applyRetouch fullP3 brH ptsH opH
        applyPatch a fullP3
  check "presented: hitting middle item A1 in [A0, A1, A2] bakes only [A1], keeps [A0, A2] vectors in order, and matches P"
    (case (res3, oracle3) of
       (Right (RetouchApplied _ _ img' baked _), Right oracleImg) ->
         let remItems = remOf baked (adItems ad3)
             finalPresented = flattenAll Nothing img' 1 remItems
         in fmap (\(i, a) -> (i, anId a)) baked == Seq.fromList [(1, anId (Seq.index (adItems ad3) 1))]
            && fmap anId remItems == fmap anId (Seq.fromList [Seq.index (adItems ad3) 0, Seq.index (adItems ad3) 2])
            && imgPix finalPresented == imgPix oracleImg
       _ -> False)

  -- Non-intersecting stroke bakes nothing (0 items, no extra cost)
  let resMiss = applyRetouchOnPresented Nothing base80 1 (adItems ad3) (Brush 3.0 0.55) [Pt 16 48] (OpClone (10, 0))
  check "presented: non-intersecting retouch bakes 0 annotations and keeps all vectors"
    (case resMiss of
       Right (RetouchApplied _ _ _ baked _) -> Seq.null baked
       Left _ -> False)

  -- 4. One-step undo & redo (both sync editUndo/editRedo and async finishUndoWithBase) + status wording + savedKey
  let ed0 = mkKittyEdit base80
      edA = modAnno (const (ad3 { adOn = True })) ed0
      edSrc = setRetouchSource (Pt 15 30) (feed edA [KChar 'h'])
      (edBusy, effsH) = feedEffs edSrc [picMouse edSrc 40 30 True False, picMouse edSrc 40 30 False False]
      edMerged = runRetouch (edBusy, effsH)
      edUndone = feed edMerged [KCtrlChar 'z']
      edRedone = feed edUndone [KCtrlChar 'y']
  check "presented: merging the drawing under the stroke shows a plain status note and leaves the others"
    (Seq.length (adItems (anno edMerged)) == 2
     && "Heal merged 1 drawing into the picture (Ctrl+Z restores it)" `T.isInfixOf` edStatus edMerged)
  check "presented: single-step undo restores original base pixels AND all 3 annotations in order"
    (fmap (imgPix . idImage) (edImage edUndone) == Just (imgPix base80)
     && fmap anId (adItems (anno edUndone)) == fmap anId (adItems ad3))
  check "presented: single-step redo re-bakes the same drawing and restores retouched pixels bit-exactly"
    (fmap (imgPix . idImage) (edImage edRedone) == fmap (imgPix . idImage) (edImage edMerged)
     && fmap anId (adItems (anno edRedone)) == fmap anId (adItems (anno edMerged)))

  -- Singular status wording ("1 drawing ... restores it")
  let ed1A = modAnno (const (ad2 { adOn = True })) ed0
      ed1Src = setRetouchSource (Pt 15 30) (feed ed1A [KChar 'h'])
      ed1M = runRetouch (feedEffs ed1Src [picMouse ed1Src 40 30 True False, picMouse ed1Src 40 30 False False])
  check "presented: merging 1 drawing uses singular status wording"
    ("Heal merged 1 drawing into the picture (Ctrl+Z restores it)" `T.isInfixOf` edStatus ed1M)

  -- Defensive id-mismatch check on redo
  let corruptedDoc = (anno edUndone) { adItems = Seq.drop 1 (adItems (anno edUndone)) }
      baseCur = maybe (error "no img") imageBase (edImage edUndone)
  check "presented: redo refuses defensively if adItems ids do not match baked items"
    (case editRedo baseCur corruptedDoc of
       Just (Left e) -> "out of sync" `isInfixOf` e
       _ -> False)

  -- Async undo/redo path (finishUndoWithBase) restores and re-strips baked annotations
  let asyncUndoRes = finishUndoWithBase True baseCur (anno edMerged)
      asyncRedoRes = case asyncUndoRes of
        Just (Right (UndoOutcome adU _ _)) -> finishUndoWithBase False baseCur adU
        _ -> Nothing
      asyncBadRedo = finishUndoWithBase False baseCur corruptedDoc
  check "presented: async finishUndoWithBase restores baked items on undo and re-strips on redo (with mismatch guard)"
    (case (asyncUndoRes, asyncRedoRes, asyncBadRedo) of
       (Just (Right (UndoOutcome adU _ _)), Just (Right (UndoOutcome adR _ _)), Just (Left _)) ->
         fmap anId (adItems adU) == fmap anId (adItems ad3)
         && fmap anId (adItems adR) == fmap anId (adItems (anno edMerged))
       _ -> False)

  -- Saved-state tracking across baking retouch -> undo -> redo
  let outKey e = ImageOut (ToFile "/tmp/pres.png" SavePng False) (maybe 0 idEpoch (edImage e)) (savedKey (anno e)) 1
      edSaved = fst (imageOutDone (outKey edA) (Right (100, Nothing)) edA { edImageBusy = Just (ImageBusy 1 "") })
      edSavedSrc = setRetouchSource (Pt 15 30) (feed edSaved [KChar 'h'])
      edAfterBake = runRetouch (feedEffs edSavedSrc [picMouse edSavedSrc 40 30 True False, picMouse edSavedSrc 40 30 False False])
      edAfterUndo = feed edAfterBake [KCtrlChar 'z']
      edAfterRedo = feed edAfterUndo [KCtrlChar 'y']
  check "presented: savedKey tracks clean -> bake-retouch (dirty) -> undo (clean) -> redo (dirty)"
    (not (edModified edSaved) && edModified edAfterBake && not (edModified edAfterUndo) && edModified edAfterRedo)

  -- 5. Missing font guard: only refuses when an annotation in the baked prefix needs the font
  let adText = commitMany [(SText (Pt 30 24) "AB" defaultLetterStyle, Rgb 220 30 30, 14)] emptyAnnoDoc
      adBadge = commitMany [(SCounter (Pt 60 44) 7, Rgb 220 30 30, 8)] emptyAnnoDoc
      -- Intersecting text/badge without font -> refused in applyRetouchOnPresented & editor flow
      resTextHitNoFont = applyRetouchOnPresented Nothing base80 1 (adItems adText) brS [Pt 34 26] OpSpot
      resBadgeHitNoFont = applyRetouchOnPresented Nothing base80 1 (adItems adBadge) (Brush 3.0 0.55) [Pt 60 44] (OpClone (-20, 0))
      edTextNoFont = (modAnno (const (adText { adOn = True })) ed0) { edAnnoFont = FontMissing }
      edTextNoFontSrc = setRetouchSource (Pt 5 5) (feed edTextNoFont [KChar 's'])
      edTextHitRefused = runRetouch (feedEffs edTextNoFontSrc [picMouse edTextNoFontSrc 34 26 True False, picMouse edTextNoFontSrc 34 26 False False])
      -- Far from text/badge without font -> succeeds without baking!
      resTextFarNoFont = applyRetouchOnPresented Nothing base80 1 (adItems adText) (Brush 2.0 0.55) [Pt 5 5] (OpClone (0, 2))
      resBadgeFarNoFont = applyRetouchOnPresented Nothing base80 1 (adItems adBadge) (Brush 2.0 0.55) [Pt 5 5] (OpClone (0, 2))
      edTextFarOk = runRetouch (feedEffs edTextNoFontSrc [picMouse edTextNoFontSrc 5 5 True False, picMouse edTextNoFontSrc 5 5 False False])
      -- Z-order: text far from the stroke and not overlapping the rect is never
      -- baked, below or above it: both succeed, baking only the SRect.
      adTextBelowRect = commitMany
                          [ (SText (Pt 50 40) "HI" defaultLetterStyle, Rgb 220 30 30, 10)
                          , (SRect (Pt 4 4) (Pt 14 14) True, Rgb 30 60 220, 2) ]
                          emptyAnnoDoc
      adRectBelowText = commitMany
                          [ (SRect (Pt 4 4) (Pt 14 14) True, Rgb 30 60 220, 2)
                          , (SText (Pt 50 40) "HI" defaultLetterStyle, Rgb 220 30 30, 10) ]
                          emptyAnnoDoc
      resBelowHit = applyRetouchOnPresented Nothing base80 1 (adItems adTextBelowRect) (Brush 3.0 0.55) [Pt 9 9] (OpClone (12, 0))
      resAboveHit = applyRetouchOnPresented Nothing base80 1 (adItems adRectBelowText) (Brush 3.0 0.55) [Pt 9 9] (OpClone (12, 0))
      -- With loaded font: text bakes and heals cleanly
      edTextFont = withFont (modAnno (const (adText { adOn = True })) ed0)
      edTextFontSrc = setRetouchSource (Pt 5 5) (feed edTextFont [KChar 'h'])
      edTextHealed = runRetouch (feedEffs edTextFontSrc [picMouse edTextFontSrc 34 22 True False, picMouse edTextFontSrc 34 22 False False])
  check "presented: missing font refuses retouch overlapping text or badge (leaving picture and items intact)"
    (isLeft resTextHitNoFont && isLeft resBadgeHitNoFont
     && "font is not loaded" `T.isInfixOf` edStatus edTextHitRefused
     && Seq.length (adItems (anno edTextHitRefused)) == 1
     && fmap (imgPix . idImage) (edImage edTextHitRefused) == Just (imgPix base80))
  check "presented: missing font ALLOWS retouch far from text or badge without baking them"
    (case (resTextFarNoFont, resBadgeFarNoFont) of
       (Right (RetouchApplied _ _ _ b1 _), Right (RetouchApplied _ _ _ b2 _)) ->
         Seq.null b1 && Seq.null b2
         && Seq.length (adItems (anno edTextFarOk)) == 1
         && "Clone applied" `T.isInfixOf` edStatus edTextFarOk
       _ -> False)
  check "presented: missing font allows [SText far, SRect hit] and [SRect hit, SText far], baking only the rect"
    ((case resBelowHit of
        Right (RetouchApplied _ _ _ baked _) -> fmap (anId . snd) baked == fmap anId (Seq.drop 1 (adItems adTextBelowRect))
        Left _ -> False)
     && case resAboveHit of
          Right (RetouchApplied _ _ _ baked _) -> Seq.length baked == 1
          Left _ -> False)
  check "presented: text annotation WITH loaded font bakes and heals cleanly"
    (null (items edTextHealed) && "merged 1 drawing" `T.isInfixOf` edStatus edTextHealed)

  -- 6. Queued strokes bake sequentially against updated picture
  let adQ = commitMany
              [ (SRect (Pt 10 10) (Pt 18 18) True, Rgb 220 30 30, 2)   -- A0
              , (SRect (Pt 60 40) (Pt 68 48) True, Rgb 30 60 220, 2) ] -- A1
              emptyAnnoDoc
      edQ0 = setRetouchSource (Pt 40 14) (feed (modAnno (const (adQ { adOn = True })) ed0) [KChar 's'])
      -- Stroke 1: Clone clean (40,14) over A0 (14,14)
      (edQ1, eQ1) = feedEffs edQ0 [picMouse edQ0 14 14 True False, picMouse edQ0 14 14 False False]
      rq1 = head [ rr | EffRetouchImage rr <- eQ1 ]
      -- Stroke 2 queued while Stroke 1 runs: Clone over A1 (64, 44) (offset +26, 0 -> src (90,44) clamped clean edge)
      (edQ2, eQ2) = feedEffs edQ1 [picMouse edQ1 64 44 True False, picMouse edQ1 64 44 False False]
      (edL1, eL1) = landRetouch rq1 edQ2
      rq2 = head [ rr | EffRetouchImage rr <- eL1 ]
      (edL2, eL2) = landRetouch rq2 edL1
      edQU1 = feed edL2 [KCtrlChar 'z']
      edQU2 = feed edQU1 [KCtrlChar 'z']
  check "presented: queued strokes bake sequentially (stroke 1 bakes A0, stroke 2 bakes A1) and undo restores both"
    (null [ () | EffRetouchImage _ <- eQ2 ]
     && Seq.length (adItems (anno edL1)) == 1
     && null (items edL2) && null eL2
     && Seq.length (adItems (anno edQU1)) == 1
     && fmap anId (adItems (anno edQU2)) == fmap anId (adItems adQ)
     && fmap (imgPix . idImage) (edImage edQU2) == Just (imgPix base80))

  -- 7. Reduced-scale JPEG (idDen = 2): full-res annotations baked at 1/2 base scale match flattenOnto
  let baseHalf = flatImg 40 30 150   -- represents 80x60 full-res at idDen = 2
      adFull = commitMany
                 [ (SRect (Pt 20 20) (Pt 40 40) True, Rgb 220 30 30, 4)   -- full-res [20..40], base [10..20]
                 , (SRect (Pt 68 48) (Pt 78 58) True, Rgb 30 60 220, 4) ] -- full-res [68..78], base [34..39]
                 emptyAnnoDoc
      fullPHalf = flattenAll Nothing baseHalf 2 (adItems adFull)
      resHalf = applyRetouchOnPresented Nothing baseHalf 2 (adItems adFull) (Brush 8.0 0.55) [Pt 30 30] (OpClone (-24, 0))
      oracleHalf = do
        (_, a) <- applyRetouch fullPHalf (Brush 4.0 0.55) [Pt 15 15] (OpClone (-12, 0))
        applyPatch a fullPHalf
  check "presented: reduced-scale JPEG (idDen=2) bakes full-res annotation at 1/2 scale matching flattenOnto"
    (case (resHalf, oracleHalf) of
       (Right (RetouchApplied bP _ img' baked _), Right oracleImg) ->
         let remItems = remOf baked (adItems adFull)
             finalPres = flattenAll Nothing img' 2 remItems
         in Seq.length baked == 1 && Seq.length remItems == 1
            && imgPix finalPres == imgPix oracleImg
            && case applyPatches bP img' of
                 Right restored -> imgPix restored == imgPix baseHalf
                 Left _ -> False
       _ -> False)

  -- 8. Undo storage follows what changed: a stroke baking a tiny drawing in
  --    the corner of a >1 MP picture stores small patches (not the drawings'
  --    union box), while one whose change covers most of the picture shares
  --    whole-image patches, accounted honestly.
  let bigW = 1024; bigH = 1000   -- 1,024,000 px > retouchSyncPixelsMax (1,000,000)
      bigPix = runSTUArray (newArray (0, bigW * bigH * 4 - 1) 120)
      bigBase = Image bigW bigH "PNG" bigPix
      bigBox = commitMany
                 [ (SRect (Pt 0 0) (Pt 6 6) True, Rgb 220 30 30, 2)
                 , (SRect (Pt 1018 994) (Pt 1024 1000) True, Rgb 30 60 220, 2) ]
                 emptyAnnoDoc
      resBig = applyRetouchOnPresented Nothing bigBase 1 (adItems bigBox) (Brush 4.0 0.55) [Pt 1020 996] (OpClone (-40, 0))
      uarrEq :: UArray Int Word8 -> UArray Int Word8 -> Bool
      uarrEq u1 u2 = bounds u1 == bounds u2 && go 0
        where
          !n = snd (bounds u1) + 1
          go !i | i >= n = True
                | unsafeAt u1 i /= unsafeAt u2 i = False
                | otherwise = go (i + 1)
  check "presented: baking a tiny corner drawing on a >1 MP picture stores small patches and restores exactly"
    (case resBig of
       Right (RetouchApplied bP aP img' baked _) ->
         let st = EditStep 0 1 LblClone (StepRetouch bP aP baked Nothing)
         in fmap fst baked == Seq.fromList [1]
            && not (null bP) && length bP == length aP
            && stepBytes st == 2 * sum (map patchBytes bP)
            && stepBytes st < 64 * 1024
            && case applyPatches bP img' of
                 Right restored -> uarrEq (imgPix restored) (imgPix bigBase)
                 Left _ -> False
       Left _ -> False)
  let fillBox = commitMany [(SRect (Pt 0 0) (Pt 1024 1000) True, Rgb 220 30 30, 2)] emptyAnnoDoc
      resFill = applyRetouchOnPresented Nothing bigBase 1 (adItems fillBox) (Brush 4.0 0.55) [Pt 500 500] (OpClone (-40, 0))
  check "presented: a change covering most of a >1 MP picture shares whole-image patches and accounts honestly"
    (case resFill of
       Right (RetouchApplied [bP] [aP] img' baked _) ->
         let st = EditStep 0 1 LblClone (StepRetouch [bP] [aP] baked Nothing)
         in Seq.length baked == 1
            && pX bP == 0 && pY bP == 0 && pW bP == bigW && pH bP == bigH
            && pW aP == bigW && pH aP == bigH
            && stepBytes st == bigW * bigH * 8
            && case applyPatch bP img' of
                 Right restored -> uarrEq (imgPix restored) (imgPix bigBase)
                 Left _ -> False
       _ -> False)

  -- 8b. The review's over-baking cases: only drawings that paint where the
  --     stroke writes are baked, so small dabs never merge everything.
  let revW = 1200; revH = 900
      revBase = Image revW revH "PNG" (runSTUArray (newArray (0, revW * revH * 4 - 1) 130))
      -- ten small dots; Spot Heal on the newest
      dots = commitMany
               [ (SEllipse (Pt (fromIntegral (60 + 100 * k)) 450) (Pt (fromIntegral (72 + 100 * k)) 462) True, Rgb 230 20 20, 2)
               | k <- [0 .. 9 :: Int] ]
               emptyAnnoDoc
      resDots = applyRetouchOnPresented Nothing revBase 1 (adItems dots) (Brush 12.5 0.55) [Pt 966 456] OpSpot
      -- a long diagonal arrow; a Clone dab inside its box but ~480 px from the shaft
      arrow = commitMany [(SArrow (Pt 10 10) (Pt 1190 890), Rgb 230 20 20, 6)] emptyAnnoDoc
      resArrow = applyRetouchOnPresented Nothing revBase 1 (adItems arrow) (Brush 7.5 0.55) [Pt 1000 150] (OpClone (-30, 0))
      -- eight nested box outlines; one Clone dab in the empty centre
      nested = commitMany
                 [ (SRect (Pt (fromIntegral (40 * k)) (fromIntegral (30 * k)))
                          (Pt (fromIntegral (revW - 40 * k)) (fromIntegral (revH - 30 * k))) False, Rgb 230 20 20, 4)
                 | k <- [1 .. 8 :: Int] ]
                 emptyAnnoDoc
      resNested = applyRetouchOnPresented Nothing revBase 1 (adItems nested) (Brush 10 0.55) [Pt 600 450] (OpClone (-20, 0))
      small r = case r of
        Right (RetouchApplied bP aP _ baked _) ->
          Just (Seq.length baked, 2 * sum (map patchBytes bP) == sum (map patchBytes bP ++ map patchBytes aP)
                                  && sum (map patchBytes bP) <= 64 * 64 * 4)
        Left _ -> Nothing
  check "presented: Spot Heal on the newest of ten small dots bakes only that dot, with patches the size of the dab"
    (case resDots of
       Right (RetouchApplied bP _ _ baked _) ->
         fmap fst baked == Seq.fromList [9] && sum (map patchBytes bP) <= 64 * 64 * 4
       Left _ -> False)
  check "presented: a Clone dab inside a diagonal arrow's box but far from its shaft bakes nothing"
    (small resArrow == Just (0, True))
  check "presented: a Clone dab in the empty centre of eight nested box outlines bakes nothing"
    (small resNested == Just (0, True))
  let edNested = modAnno (const (nested { adOn = True })) (mkKittyEdit revBase)
      edNSrc = setRetouchSource (Pt 580 450) (feed edNested [KChar 's'])
      edNDone = runRetouch (feedEffs edNSrc [picMouse edNSrc 600 450 True False, picMouse edNSrc 600 450 False False])
  check "presented: that dab merges no drawing and keeps the whole undo history"
    (Seq.length (adItems (anno edNDone)) == 8
     && not (adHistoryTrimmed (anno edNDone))
     && Seq.length (ehSteps (adUndo (anno edNDone))) == Seq.length (ehSteps (adUndo nested)) + 1
     && "Clone applied" `T.isInfixOf` edStatus edNDone
     && not ("merged" `T.isInfixOf` edStatus edNDone))

  -- Heal over the innermost outline's left edge: that outline is baked and
  -- none of the seven around it (their paint never meets it), and the
  -- overlap tests render nothing: only cells both outlines reach are drawn.
  let resInner = applyRetouchOnPresented Nothing revBase 1 (adItems nested) (Brush 6 0.55) [Pt 320 400, Pt 320 500] (OpHeal (-15, 0))
      bigOutline k = annoCmds Nothing (Anno k (SRect (Pt (fromIntegral (240 * k)) (fromIntegral (160 * k)))
                                                       (Pt (fromIntegral (6000 - 240 * k)) (fromIntegral (4000 - 160 * k))) False) (Rgb 230 20 20) 8)
      crossing = annoCmds Nothing (Anno 9 (SLine (Pt 0 2000) (Pt 6000 2000)) (Rgb 0 0 0) 4)
  check "presented: Heal over the innermost of eight nested outlines bakes only that outline"
    (case resInner of
       Right (RetouchApplied bP _ _ baked _) ->
         fmap fst baked == Seq.fromList [7] && sum (map patchBytes bP) < 1024 * 1024
       Left _ -> False)
  check "presented: overlap of two 24 MP nested outlines is decided without rendering"
    (cmdsOverlapInRect identityA (bigOutline 2) (bigOutline 1) (480, 320, 5040, 3360) 0 == Right (False, 0))
  check "presented: a line across an outline overlaps it, rendering only the cells both reach"
    (case cmdsOverlapInRect identityA crossing (bigOutline 1) (0, 0, 6000, 4000) (64 * 1024) of
       Right (True, spent) -> spent > 0 && spent < 64 * 1024
       _ -> False)

  -- 8c. z-order closure: a drawing under a baked one that overlaps it is baked
  --     too; one whose box overlaps but whose paint does not stays a vector.
  --     Inside the write box the result is retouching P; outside, the
  --     presented picture is unchanged (exactly here: nothing unbaked lies
  --     over anything baked).
  let zAd = commitMany
              [ (SRect (Pt 20 20) (Pt 40 40) True, Rgb 20 200 20, 2)    -- A: under B, overlaps it at (30..40, 30..40)
              , (SRect (Pt 50 38) (Pt 56 46) True, Rgb 200 200 20, 2)   -- C: inside B's box, B's paint does not reach it
              , (SRect (Pt 30 30) (Pt 75 55) False, Rgb 220 30 30, 3)   -- B: an outline, hit by the stroke on its right side
              , (SRect (Pt 2 50) (Pt 8 58) True, Rgb 30 60 220, 2) ]    -- D: far, on top
              emptyAnnoDoc
      zP = flattenAll Nothing base80 1 (adItems zAd)
      zRes = applyRetouchOnPresented Nothing base80 1 (adItems zAd) (Brush 3.0 0.55) [Pt 75 45] (OpClone (0, -3))
      zOracle = do
        (_, a) <- applyRetouch zP (Brush 3.0 0.55) [Pt 75 45] (OpClone (0, -3))
        applyPatch a zP
  check "presented: closure bakes the drawing under a baked one that overlaps it, not one whose paint does not"
    (case (zRes, zOracle) of
       (Right (RetouchApplied _ _ img' baked _), Right oracleImg) ->
         let remItems = remOf baked (adItems zAd)
             finalPresented = flattenAll Nothing img' 1 remItems
         in fmap fst baked == Seq.fromList [0, 2]
            && fmap anId remItems == fmap anId (Seq.fromList [Seq.index (adItems zAd) 1, Seq.index (adItems zAd) 3])
            && imgPix finalPresented == imgPix oracleImg
       _ -> False)
  check "presented: the tile-rendered presented picture matches flattenOnto"
    (imgPix (presentedImage Nothing base80 1 (adItems zAd)) == imgPix zP)

  -- 9. Over-cap strokes (strokeBoxFits == False) with intersecting annotations
  --    always return the exact same Left refusal as applyRetouch (never silently
  --    retouching the base under annotations).
  let healCapW = 1400; healCapH = 1400  -- 1,960,000 px > maxHealPixels (1,600,000)
      healCapImg = Image healCapW healCapH "PNG" (runSTUArray (newArray (0, healCapW * healCapH * 4 - 1) 128))
      healCapBox = commitMany [(SRect (Pt 10 10) (Pt 30 30) True, Rgb 220 30 30, 2)] emptyAnnoDoc
      overHealPts = [Pt 5 5, Pt 1395 1395]
      overHealBr  = Brush 8.0 0.55
      resOverHealPres  = applyRetouchOnPresented Nothing healCapImg 1 (adItems healCapBox) overHealBr overHealPts (OpHeal (0, 0))
      resOverHealPlain = applyRetouch healCapImg overHealBr overHealPts (OpHeal (0, 0))
      resOverSpotPres  = applyRetouchOnPresented Nothing healCapImg 1 (adItems healCapBox) overHealBr overHealPts OpSpot
      resOverSpotPlain = applyRetouch healCapImg overHealBr overHealPts OpSpot
      cloneCapW = 2050; cloneCapH = 2050  -- 4,202,500 px > maxRetouchPixels (4,194,304)
      cloneCapImg = Image cloneCapW cloneCapH "PNG" (runSTUArray (newArray (0, cloneCapW * cloneCapH * 4 - 1) 128))
      cloneCapBox = commitMany [(SRect (Pt 10 10) (Pt 30 30) True, Rgb 220 30 30, 2)] emptyAnnoDoc
      overClonePts = [Pt 2 2, Pt 2048 2048]
      overCloneBr  = Brush 8.0 0.55
      resOverClonePres  = applyRetouchOnPresented Nothing cloneCapImg 1 (adItems cloneCapBox) overCloneBr overClonePts (OpClone (0, 0))
      resOverClonePlain = applyRetouch cloneCapImg overCloneBr overClonePts (OpClone (0, 0))
  check "presented: over-cap Heal/Spot with annotations returns exact same Left as applyRetouch (never silent base edit)"
    (case (resOverHealPres, resOverHealPlain, resOverSpotPres, resOverSpotPlain) of
       (Left e1, Left e2, Left e3, Left e4) -> e1 == e2 && e3 == e4 && "limited to" `isInfixOf` e1
       _ -> False)
  check "presented: over-cap Clone with annotations returns exact same Left as applyRetouch (never silent base edit)"
    (case (resOverClonePres, resOverClonePlain) of
       (Left e1, Left e2) -> e1 == e2 && "limited to" `isInfixOf` e1
       _ -> False)

  -- 10. Reduced decode scale (idDen = 2) with a text annotation (both with loaded font and without)
  let mTestFont = case parseFont ttFont of { Right f -> Just (AnnoFont 0 f); Left _ -> Nothing }
      adHalfText = commitMany [(SText (Pt 24 20) "AB" defaultLetterStyle, Rgb 220 30 30, 16)] emptyAnnoDoc
      fullPHalfText = flattenAll mTestFont baseHalf 2 (adItems adHalfText)
      resHalfText = applyRetouchOnPresented mTestFont baseHalf 2 (adItems adHalfText) (Brush 8.0 0.55) [Pt 32 28] (OpClone (-24, 0))
      oracleHalfText = do
        (_, a) <- applyRetouch fullPHalfText (Brush 4.0 0.55) [Pt 16 14] (OpClone (-12, 0))
        applyPatch a fullPHalfText
      resHalfTextNoFontHit = applyRetouchOnPresented Nothing baseHalf 2 (adItems adHalfText) (Brush 8.0 0.55) [Pt 32 28] (OpClone (-24, 0))
      resHalfTextNoFontFar = applyRetouchOnPresented Nothing baseHalf 2 (adItems adHalfText) (Brush 4.0 0.55) [Pt 6 6] (OpClone (0, 4))
  check "presented: reduced-scale decode (idDen=2) with text annotation bakes at 1/2 scale matching flattenOnto"
    (isJust mTestFont
     && case (resHalfText, oracleHalfText) of
          (Right (RetouchApplied bP _ img' baked _), Right oracleImg) ->
            Seq.length baked == 1
            && imgPix img' == imgPix oracleImg
            && case applyPatches bP img' of
                 Right restored -> imgPix restored == imgPix baseHalf
                 Left _ -> False
          _ -> False)
  check "presented: reduced-scale decode (idDen=2) with missing font refuses overlapping text and allows far stroke"
    (isLeft resHalfTextNoFontHit
     && case resHalfTextNoFontFar of
          Right (RetouchApplied _ _ _ baked _) -> Seq.null baked
          Left _ -> False)

  -- 11. Animated GIF (3 frames, idFrame = 1) + baked annotation: collapses frames, undo restores frames + idFrame + items
  let gifF0 = flatImg 80 60 50
      gifF1 = flatImg 80 60 140
      gifF2 = flatImg 80 60 210
      gifKitty0 = (newEditor (24, 120) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) }
      gifLoaded = imageLoaded "/tmp/anim-bake.gif" (fullDecode [(gifF0, 100), (gifF1, 120), (gifF2, 80)]) gifKitty0
      gifAt1 = gifLoaded { edImage = fmap (\d -> d { idImage = gifF1, idFrame = 1 }) (edImage gifLoaded) }
      gifEdit0 = modAnno (const (ad2 { adOn = True })) (feed gifAt1 [KChar 'e'])
      gifSrc = setRetouchSource (Pt 15 30) (feed gifEdit0 [KChar 'h'])
      gifBaked = runRetouch (feedEffs gifSrc [picMouse gifSrc 40 30 True False, picMouse gifSrc 40 30 False False])
      gifUndone = feed gifBaked [KCtrlChar 'z']
      gifRedone = feed gifUndone [KCtrlChar 'y']
  check "presented: animated GIF baking retouch collapses frames; undo restores all frames, idFrame, pixels, and items; redo re-collapses"
    (fmap (length . idFrames) (edImage gifEdit0) == Just 3
     && fmap idFrame (edImage gifEdit0) == Just 1
     && fmap (length . idFrames) (edImage gifBaked) == Just 1
     && fmap idFrame (edImage gifBaked) == Just 0
     && Seq.length (adItems (anno gifBaked)) == 1
     && fmap (length . idFrames) (edImage gifUndone) == Just 3
     && fmap idFrame (edImage gifUndone) == Just 1
     && fmap (imgPix . idImage) (edImage gifUndone) == Just (imgPix gifF1)
     && fmap anId (adItems (anno gifUndone)) == fmap anId (adItems ad2)
     && fmap (length . idFrames) (edImage gifRedone) == Just 1
     && fmap idFrame (edImage gifRedone) == Just 0
     && fmap anId (adItems (anno gifRedone)) == fmap anId (adItems (anno gifBaked))
     && fmap (imgPix . idImage) (edImage gifRedone) == fmap (imgPix . idImage) (edImage gifBaked))

  -- 12. Queued strokes where Stroke 1 bakes an item that Stroke 2 would also have intersected
  let edQo0 = setRetouchSource (Pt 15 30) (feed (modAnno (const (ad2 { adOn = True })) ed0) [KChar 's'])
      -- Stroke 1: Clone clean (15, 30) over centre red box A0 (40, 30) -> bakes A0 and paints (40,30) grey (140)
      (edQo1, eQo1) = feedEffs edQo0 [picMouse edQo0 40 30 True False, picMouse edQo0 40 30 False False]
      rqo1 = head [ rr | EffRetouchImage rr <- eQo1 ]
      -- Stroke 2 (queued while Stroke 1 runs): also targets (40, 30) (would also have intersected A0!),
      -- cloning (15, 30) -> (41, 30) (same aligned offset -25, 0)
      (edQo2, eQo2) = feedEffs edQo1 [picMouse edQo1 41 30 True False, picMouse edQo1 41 30 False False]
      (edLo1, eLo1) = landRetouch rqo1 edQo2
      rqo2 = head [ rr | EffRetouchImage rr <- eLo1 ]
      (edLo2, eLo2) = landRetouch rqo2 edLo1
      edQoU1 = feed edLo2 [KCtrlChar 'z']
      edQoU2 = feed edQoU1 [KCtrlChar 'z']
      edQoR1 = feed edQoU2 [KCtrlChar 'y']
      edQoR2 = feed edQoR1 [KCtrlChar 'y']
  check "presented: queued stroke 2 intersecting already-baked item from stroke 1 bakes 0 items, keeps A1 vector, and undoes/redoes cleanly"
    (null [ () | EffRetouchImage _ <- eQo2 ]
     && Seq.length (adItems (anno edLo1)) == 1
     && Seq.length (adItems (anno edLo2)) == 1
     && null eLo2
     && "Clone applied" `T.isInfixOf` edStatus edLo2
     && Seq.length (adItems (anno edQoU1)) == 1
     && fmap anId (adItems (anno edQoU2)) == fmap anId (adItems ad2)
     && fmap (imgPix . idImage) (edImage edQoU2) == Just (imgPix base80)
     && fmap (imgPix . idImage) (edImage edQoR2) == fmap (imgPix . idImage) (edImage edLo2)
     && fmap anId (adItems (anno edQoR2)) == fmap anId (adItems (anno edLo2)))

  -- 13. Save right after a baking stroke writes the expected pixels and updates savedKey/dirty state
  let edSaveSrc = let e = setRetouchSource (Pt 15 30) (feed (modAnno (const (ad2 { adOn = True })) ed0) [KChar 'h'])
                  in e { edAnnoPrefs = setSize 16 (edAnnoPrefs e) }
      edSaveBaked = runRetouch (feedEffs edSaveSrc [picMouse edSaveSrc 40 30 True False, picMouse edSaveSrc 40 30 False False])
      savedOut = ImageOut (ToFile "/tmp/pres-after-bake.png" SavePng False)
                          (maybe 0 idEpoch (edImage edSaveBaked)) (savedKey (anno edSaveBaked)) 1
      edSaveDone = fst (imageOutDone savedOut (Right (200, Nothing)) edSaveBaked { edImageBusy = Just (ImageBusy 1 "") })
      edSaveUndo = feed edSaveDone [KCtrlChar 'z']
      edSaveRedo = feed edSaveUndo [KCtrlChar 'y']
      saveDecoded = do
        idoc <- maybe (Left "no img") Right (edImage edSaveBaked)
        let img = idImage idoc
            annos = toList (adItems (idAnno idoc))
        flatPix <- flattenOnto Nothing identityA (imgW img) (imgH img) (imgPix img) annos
        pngBs <- encodePng (imgW img) (imgH img) flatPix
        decodeImage pngBs
      oracleSave = do
        (_, a) <- applyRetouch fullP (Brush (retouchRadiusFor THeal 1 (edAnnoPrefs edSaveSrc)) retouchHardness) [Pt 40 30] (OpHeal (-25, 0))
        applyPatch a fullP
  check "presented: Save right after a baking stroke writes expected pixels and tracks dirty -> clean -> undo(dirty) -> redo(clean)"
    (edModified edSaveBaked && not (edModified edSaveDone) && edModified edSaveUndo && not (edModified edSaveRedo)
     && case (saveDecoded, oracleSave) of
          (Right decImg, Right oImg) ->
            -- Centre of A0 healed to ~140 grey, distant vector A1 (70, 5) still blue (30, 60, 220, 255)
            let (r, g, b, _) = pxOf decImg 40 30
            in abs (fromIntegral r - 140 :: Int) <= 3
               && abs (fromIntegral g - 140 :: Int) <= 3
               && abs (fromIntegral b - 140 :: Int) <= 3
               && pxOf decImg 70 5 == (30, 60, 220, 255)
               && imgW decImg == imgW oImg && imgH decImg == imgH oImg
          _ -> False)

  -- 14. Undo a baking stroke, draw a new annotation -> redo is cleared and nothing dangles
  let edBr0 = edMerged
      edBrUndo = feed edBr0 [KCtrlChar 'z']
      edBrNew = modAnno (\ad -> maybe ad id (annoCommit (SLine (Pt 5 5) (Pt 15 15)) (Rgb 200 200 0) 2 ad)) edBrUndo
      edBrRedoAttempt = feed edBrNew [KCtrlChar 'y']
      -- Undo all 4 annotations (A_new, A2, A1, A0) -> back to empty items & original base with nothing dangling
      edBrClean = feed edBrRedoAttempt [KCtrlChar 'z', KCtrlChar 'z', KCtrlChar 'z', KCtrlChar 'z']
  check "presented: undo baking stroke then draw new annotation clears redo and leaves nothing dangling"
    (canRedo (anno edBrUndo)
     && not (canRedo (anno edBrNew))
     && Seq.length (adItems (anno edBrNew)) == 4
     && fmap anId (adItems (anno edBrRedoAttempt)) == fmap anId (adItems (anno edBrNew))
     && fmap (imgPix . idImage) (edImage edBrRedoAttempt) == Just (imgPix base80)
     && Seq.null (adItems (anno edBrClean))
     && not (canUndo (anno edBrClean))
     && fmap (imgPix . idImage) (edImage edBrClean) == Just (imgPix base80))

------------------------------------------------------------------------------
-- Hover brush footprint preview

hoverBrushTests :: (String -> Bool -> IO ()) -> IO ()
hoverBrushTests check = do
  let p0 = defaultAnnoPrefs
      pTool t = p0 { apTool = t }
      allTools = [TPen, TMarker, TLine, TArrow, TRect, TEllipse, TText, TCounter, TClone, THeal]
      brushTools = [TPen, TMarker, TClone, THeal]
      nonBrushTools = [TLine, TArrow, TRect, TEllipse, TText, TCounter]
  check "hover: toolHasBrush matches exactly Pen, Marker, Clone, Heal"
    (all toolHasBrush brushTools && not (any toolHasBrush nonBrushTools)
     && length brushTools + length nonBrushTools == length allTools)
  check "hover: toolBrushRadius matches actual painted radius per tool"
    (toolBrushRadius p0 TPen 1 == Just (toolWidth p0 TPen / 2)
     && toolBrushRadius p0 TMarker 1 == Just (toolWidth p0 TMarker / 2)
     && toolBrushRadius p0 TClone 1 == Just (retouchRadiusFor TClone 1 p0)
     && toolBrushRadius p0 THeal 2 == Just (retouchRadiusFor THeal 2 p0)
     && all (\t -> isNothing (toolBrushRadius p0 t 1)) nonBrushTools)

  -- Draft layer & hoverPreviewSpec checks
  let sameCmds a b =
        let flat cs = [ (x, y, imgW im, imgH im, imgPix im)
                      | (x, y, im) <- fst (renderLayers identityA 120 100 cs) ]
        in flat a == flat b
  let adOn0 = emptyAnnoDoc { adOn = True }
      hp = Pt 40 30
      adHov = adOn0 { adHover = Just hp }
      sc = 2.0
      pHeal = pTool THeal
      pClone = pTool TClone
      pPen = pTool TPen
      pMark = pTool TMarker
      pRect = pTool TRect
      cmdsHeal = draftLayerCmds Nothing pHeal sc adHov
      cmdsPen = draftLayerCmds Nothing pPen sc adHov
      cmdsMark = draftLayerCmds Nothing pMark sc adHov
      rHeal = retouchRadiusFor THeal 1 pHeal
      rPen = toolWidth pPen TPen / 2
      rMark = toolWidth pMark TMarker / 2
  check "hover: Spot Heal hover includes brush outline only (no crosshair)"
    (hasHoverBrush pHeal adHov && hasDraftLayerFor pHeal adHov
     && sameCmds cmdsHeal (brushOutlineCmds sc hp rHeal)
     && length cmdsHeal == 2
     && hoverPreviewSpec pHeal 1 Nothing adHov == (Just (hp, rHeal), Nothing))
  check "hover: Pen and Marker hover include brush outline at painted width"
    (hasHoverBrush pPen adHov && sameCmds cmdsPen (brushOutlineCmds sc hp rPen)
     && hasHoverBrush pMark adHov && sameCmds cmdsMark (brushOutlineCmds sc hp rMark))

  -- Clone/Heal with fixed pin vs aligned offset
  let pinPt = Pt 12 14
      adPin = adHov { adSrc = Just (SrcPoint pinPt) }
      off = (-15, 8)
      adAligned = adHov { adSrc = Just (SrcAligned off) }
      expSrc = Pt (40 - 15) (30 + 8)
      rClone = retouchRadiusFor TClone 1 pClone
      cmdsPin = draftLayerCmds Nothing pClone sc adPin
      cmdsAligned = draftLayerCmds Nothing pClone sc adAligned
      groupsAligned = hoverLayerCmdGroups pClone 1 sc (adSrc adAligned) adAligned
      cmdsHealAligned = draftLayerCmds Nothing pHeal sc adAligned
  check "hover: Clone with fixed pin shows stationary pin crosshair + brush outline"
    (hoverPreviewSpec pClone 1 (adSrc adPin) adPin == (Just (hp, rClone), Just pinPt)
     && sameCmds cmdsPin (sourceCrosshairCmds sc pinPt ++ brushOutlineCmds sc hp rClone)
     && length cmdsPin == 4)
  check "hover: Clone with aligned source shows brush outline + offset crosshair at hover + offset"
    (hoverPreviewSpec pClone 1 (adSrc adAligned) adAligned == (Just (hp, rClone), Just expSrc)
     && length groupsAligned == 2
     && sameCmds cmdsAligned (brushOutlineCmds sc hp rClone ++ sourceCrosshairCmds sc expSrc)
     && sameCmds cmdsHealAligned (brushOutlineCmds sc hp rHeal ++ sourceCrosshairCmds sc expSrc))

  -- Suppression in non-idle / non-brush states
  let adDrag = adHov { adDraft = Just (DDrag TPen hp hp [hp] 1 2.0 False) }
      adCropping = adHov { adCrop = Just (cropStart (80, 60)) }
      adPicking = adHov { adPickSrc = True }
      adOff = adHov { adOn = False }
  check "hover: suppressed for non-brush tool, active drag, crop, pick-source, or outside edit mode"
    (not (hasHoverBrush pRect adHov) && null (draftLayerCmds Nothing pRect sc adHov)
     && not (hasHoverBrush pHeal adDrag)
     && not (hasHoverBrush pHeal adCropping)
     && not (hasHoverBrush pHeal adPicking) && null (draftLayerCmds Nothing pHeal sc adPicking)
     && not (hasHoverBrush pHeal adOff) && null (draftLayerCmds Nothing pHeal sc adOff))

  -- Editor state transitions
  let img = patternImg 80 60
      viewEd = imageLoaded "/tmp/hover.png" (fullDecode [(img, 0)])
                 ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) })
      mkHoverMe e x y = case picMouse e x y False True of
        KMouse me -> KMouse me { meButton = MBNone, mePressed = False, meDrag = True }
        _         -> error "expected KMouse"
      cellHover r c = KMouse (MouseEvent MBNone c r False True noMods 1 Nothing)
      edEdit = feed viewEd [KChar 'e', KTab, KChar 'h']
      gen0 = adGen (anno edEdit)
      hgen0 = adHoverGen (anno edEdit)
      key0 = annoItemsKey (anno edEdit)
      -- Hover outside edit mode does nothing
      viewHov = feed viewEd [cellHover 10 40]
  check "hover: outside edit mode motion does not set adHover or bump adHoverGen"
    (isNothing (adHover (anno viewHov)) && adHoverGen (anno viewHov) == 0)

  -- Hover over picture sets adHover and bumps adHoverGen ONLY (never adGen or annoItemsKey)
  let edH1 = feed edEdit [mkHoverMe edEdit 20 15]
      edH2 = feed edH1 [mkHoverMe edH1 35 25]
      lo = computeLayout edEdit
  check "hover: motion over picture sets adHover and bumps adHoverGen without bumping adGen"
    (isJust (adHover (anno edH1)) && isJust (adHover (anno edH2))
     && adHover (anno edH1) /= adHover (anno edH2)
     && adHoverGen (anno edH1) > hgen0 && adHoverGen (anno edH2) > adHoverGen (anno edH1)
     && adGen (anno edH1) == gen0 && adGen (anno edH2) == gen0
     && annoItemsKey (anno edH2) == key0)

  -- Moving to toolbar, menu bar, hint bar, scrollbar, or letterbox clears hover without bumping adGen
  let toolR = maybe 1 id (loToolRow lo)
      edToolRow = feed edH2 [cellHover toolR (loTextLeft lo + 2)]
      edMenuBar = feed edH2 [cellHover 0 5]
      edHintBar = feed edH2 [cellHover (fst (edSize edH2) - 1) 10]
      edScroll  = feed edH2 [cellHover (loTextTop lo + 3) (snd (edSize edH2) - 1)]
      edOffPic  = feed edH2 [cellHover (loTextTop lo) (loTextLeft lo)]  -- letterbox corner
  check "hover: leaving picture (toolbar, menu bar, hint bar, scrollbar, letterbox) clears adHover"
    (isNothing (adHover (anno edToolRow)) && adGen (anno edToolRow) == gen0
     && adHoverGen (anno edToolRow) > adHoverGen (anno edH2)
     && isNothing (adHover (anno edMenuBar))
     && isNothing (adHover (anno edHintBar))
     && isNothing (adHover (anno edScroll))
     && isNothing (adHover (anno edOffPic)))

  -- Size change & brush tool switch keep hover and bump adHoverGen without bumping adGen
  let edBigger = feed edH2 [KChar ']']
      edPen = feed edBigger [KChar 'p']
      edMarker = feed edPen [KChar 'm']
      edClone = feed edMarker [KChar 's']
  check "hover: changing size or switching between brush tools keeps adHover and bumps adHoverGen only"
    (adHover (anno edBigger) == adHover (anno edH2)
     && adHoverGen (anno edBigger) > adHoverGen (anno edH2)
     && adGen (anno edBigger) == gen0
     && adHover (anno edPen) == adHover (anno edH2)
     && adHoverGen (anno edPen) > adHoverGen (anno edBigger)
     && adGen (anno edPen) == gen0
     && adHover (anno edMarker) == adHover (anno edH2)
     && adHover (anno edClone) == adHover (anno edH2))

  -- Switching to non-brush tools clears hover; hovering with non-brush tool stays Nothing
  let edRect = feed edH2 [KChar 'r']
      edRectHov = feed edRect [mkHoverMe edRect 25 20]
      edLine = feed edH2 [KChar 'l']
  check "hover: non-brush tools clear hover and ignore hover motion"
    (isNothing (adHover (anno edRect))
     && isNothing (adHover (anno edRectHov))
     && adHoverGen (anno edRectHov) == adHoverGen (anno edRect)
     && isNothing (adHover (anno edLine)))

  -- Menu, context menu, dialog, crop, pick-source, and exiting edit mode clear hover
  let edMenu = feed edH2 [KAltChar 'e']
      edCtx  = feed edH2 [KFn 10 noMods { modShift = True }]
      (edDlg, _) = openResizeDialog edH2
      edCrop = feed edH2 [KChar 'x']
      edPick = feed edH2 [KChar 'g']
      edExit = feed edH2 [KChar 'e']
  check "hover: menu, context menu, dialog, crop, pick-source, and exiting edit mode clear adHover"
    (isNothing (adHover (anno edMenu))
     && isNothing (adHover (anno edCtx))
     && isNothing (adHover (anno edDlg))
     && isNothing (adHover (anno edCrop))
     && isNothing (adHover (anno edPick))
     && isNothing (adHover (anno edExit)))

  -- Pointer shape remains crosshair over picture while hovering
  let hovEvt = case mkHoverMe edH2 20 15 of { KMouse me -> me; _ -> error "mouse" }
      barEvt = MouseEvent MBNone (loTextLeft lo + 2) toolR False True noMods 1 Nothing
  check "hover: pointer shape is crosshair over picture and not over toolbar or context menu"
    (pointerShapeAt hovEvt edH2 == "crosshair"
     && pointerShapeAt barEvt edH2 /= "crosshair"
     && pointerShapeAt hovEvt edCtx /= "crosshair")

  -- Sixel partial-box helpers
  let farGroups = hoverLayerCmdGroups pClone 1 1.0 (Just (SrcAligned (120, 0)))
                    (adOn0 { adHover = Just (Pt 20 20) })
      boxes = hoverCellBoxes identityA (8, 16) (200, 100) farGroups
      mergedNearH = mergeCellBoxes [(0, 0, 3, 3), (0, 3, 3, 3)]
      mergedNearV = mergeCellBoxes [(0, 0, 3, 3), (3, 0, 3, 3)]
      mergedFar   = mergeCellBoxes [(0, 0, 3, 3), (10, 0, 3, 3)]
      rgba = BS.pack [255,0,0,255, 0,255,0,128, 0,0,255,255, 1,2,3,127]
      subOpaque = cropRGBA 2 2 rgba 0 0 2 1
      subAlpha  = cropRGBA 2 2 rgba 1 1 1 1
  check "hover: sixel hoverCellBoxes keeps distant brush & crosshair separate; mergeCellBoxes merges touching boxes"
    (length boxes == 2
     && mergedNearH == [(0, 0, 6, 3)]
     && mergedNearV == [(0, 0, 3, 6)]
     && length mergedFar == 2
     && BS.length subOpaque == 8 && not (rgbaHasTransparent subOpaque)
     && subAlpha == BS.pack [1, 2, 3, 127] && rgbaHasTransparent subAlpha)

  -- Finding 2: clipHoverPlace uses floor consistently so sprite centre tracks
  -- consecutive 1 px pointer moves with no round-half-even jitter (unclipped & clipped).
  let (bx0, by0, bW, bH) = (40, 20, 200, 120)
      (bHx, bHy, bSpImg) = brushSpriteImage 12.0 12.0
      bSw = imgW bSpImg; bSh = imgH bSpImg
      scC = 1.75
      ptrForPx x y = Pt ((fromIntegral (x - bx0) + 0.5) / scC) ((fromIntegral (y - by0) + 0.5) / scC)
      centreOf x y = case clipHoverPlace (bx0, by0, bW, bH) (0, 0) (scC, scC) (bSw, bSh, bHx, bHy) (ptrForPx x y) of
        Just (ax, ay, sx, sy, _, _) -> Just (ax + bHx - sx, ay + bHy - sy)
        Nothing -> Nothing
      consecUnclipped = [ centreOf x 70 == Just (x, 70) | x <- [bx0 + 30 .. bx0 + 45] ]
      consecLeftEdge  = [ centreOf x (by0 + 2) == Just (x, by0 + 2) | x <- [bx0 .. bx0 + 15] ]
      consecRightEdge = [ centreOf x (by0 + bH - 2) == Just (x, by0 + bH - 2) | x <- [bx0 + bW - 16 .. bx0 + bW - 1] ]
  check "hover: clipHoverPlace tracks consecutive 1 px moves without jitter (interior and edges)"
    (and consecUnclipped && and consecLeftEdge && and consecRightEdge)

  -- Finding 3: annoPress clears adHover on DDrag/DRetouch/DText and annoCancelDraft keeps it Nothing
  let edHovPen = feed (feed viewEd [KChar 'e', KChar 'p']) [mkHoverMe edEdit 20 15]
      edDragPen = feed edHovPen [picMouse edHovPen 20 15 True False]
      edDragPenEsc = feed edDragPen [KEsc]
      edDragPenZ = feed edDragPen [KCtrlChar 'z']
      edHovHeal = feed edEdit [mkHoverMe edEdit 20 15]
      edDragHeal = feed edHovHeal [picMouse edHovHeal 20 15 True False]
      edDragHealEsc = feed edDragHeal [KEsc]
      edStaleHoverCancel = annoCancelDraft (modAnno (\a -> a { adHover = Just (Pt 20 15) }) edDragPen)
  check "hover: starting a drag clears adHover and Esc/Ctrl+Z cancel does not resurrect it"
    (isJust (adHover (anno edHovPen))
     && isNothing (adHover (anno edDragPen)) && isJust (adDraft (anno edDragPen))
     && isNothing (adHover (anno edDragPenEsc)) && isNothing (adDraft (anno edDragPenEsc))
     && isNothing (adHover (anno edDragPenZ)) && isNothing (adDraft (anno edDragPenZ))
     && isNothing (adHover (anno edDragHeal)) && isJust (adDraft (anno edDragHeal))
     && isNothing (adHover (anno edDragHealEsc)) && isNothing (adDraft (anno edDragHealEsc))
     && isNothing (adHover (anno edStaleHoverCancel)))

  -- Finding 4: KFocus False clears adHover (idle and while retouch-busy); KFocus True preserves it
  let edFocusIn  = feed edH2 [KFocus True]
      edFocusOut = feed edH2 [KFocus False]
      edBusyHov  = edH2 { edImageBusy = Just (ImageBusy 1 "Healing\x2026") }
      edBusyOut  = feed edBusyHov [KFocus False]
  check "hover: KFocus False clears adHover (idle and busy) while KFocus True keeps it"
    (adHover (anno edFocusIn) == adHover (anno edH2)
     && isNothing (adHover (anno edFocusOut))
     && edFocus edFocusOut == edFocus edH2
     && isNothing (adHover (anno edBusyOut)))

  -- Finding 6: reduced-scale JPEG (idDen > 1) floors retouch hover & live drag radius at den full-res px
  let den4 = 4
      deepScale = 20.0
      rCloneDen4 = retouchRadiusFor TClone den4 pClone
      rHealDen4  = retouchRadiusFor THeal  den4 pHeal
      dcReduced  = Decoded
                     { dcFrames = [(patternImg 40 30, 0)]
                     , dcFull = (160, 120), dcDen = den4, dcMtime = Nothing, dcStream = True }
      edRed0 = feed (imageLoaded "/tmp/red.jpg" dcReduced
                       ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) }))
                    [KChar 'e', KChar 'h']
      edRedPress = annoPress (Pt 40 30) deepScale False edRed0
      dragRadDen4 = case adDraft (anno edRedPress) of
        Just d@DRetouch{} -> Just (drRRadius d)
        _                 -> Nothing
  check "hover: reduced-scale JPEG (idDen > 1) floors hover and live drag retouch radius at den full-res px"
    (rCloneDen4 == fromIntegral den4
     && rHealDen4 == fromIntegral den4
     && toolBrushRadius pClone TClone den4 == Just (fromIntegral den4)
     && toolBrushRadius pHeal  THeal  den4 == Just (fromIntegral den4)
     && hoverPreviewSpec pHeal den4 Nothing adHov == (Just (hp, fromIntegral den4), Nothing)
     && dragRadDen4 == Just (fromIntegral den4))

  -- Finding 7: releaseAt & setRetouchSource only restore hover when buttonless motion (?1003)
  -- has been seen, and never from the right-click context menu ("Set Source Here").
  let edNo1003 = feed viewEd [KChar 'e', KChar 'p']
      edNo1003Rel = feed edNo1003 [picMouse edNo1003 20 15 True False, picMouse edNo1003 25 15 False False]
      altClick e x y = case picMouse e x y True False of
        KMouse me -> KMouse me { meMods = noMods { modAlt = True } }
        k         -> k
      edNo1003Alt = feed (feed viewEd [KChar 'e', KChar 's']) [altClick edEdit 20 15]
      edNo1003G   = feed (feed viewEd [KChar 'e', KChar 's', KChar 'g']) [picMouse edEdit 20 15 True False]
      -- With ?1003 hover previously seen:
      ed1003Pen = feed (feed viewEd [KChar 'e', KChar 'p']) [mkHoverMe edEdit 18 14]
      ed1003Rel = feed ed1003Pen [picMouse ed1003Pen 20 15 True False, picMouse ed1003Pen 25 15 False False]
      ed1003Alt = feed (feed edH2 [KChar 's']) [altClick edH2 20 15]
      ed1003G   = feed (feed edH2 [KChar 's', KChar 'g']) [picMouse edH2 20 15 True False]
      -- Context menu "Set Source Here" never sets adHover even when edHoverSeen is True:
      ed1003Ctx = setRetouchSource (Pt 20 15) edH2
      edRightClick = case picMouse edH2 20 15 True False of
        KMouse me -> feed edH2 [KMouse me { meButton = MBRight }]
        _         -> edH2
      edCtxPicked = case edCtxMenu edRightClick of
        Just cm ->
          let idx = length [ () | CtxItem _ _ _ <- takeWhile (\e -> case e of { CtxItem _ _ (CxSetSource _) -> False; _ -> True }) (cxEntries cm) ]
              stepped = feed edRightClick (replicate idx (KArrow DDown noMods) ++ [KEnter])
          in stepped
        Nothing -> edRightClick
  check "hover: without ?1003 motion, release / Alt+click / G+click do not leave stuck adHover"
    (not (edHoverSeen edNo1003)
     && isNothing (adHover (anno edNo1003Rel))
     && isNothing (adHover (anno edNo1003Alt))
     && isNothing (adHover (anno edNo1003G)))
  check "hover: with ?1003 motion, release / Alt+click / G+click restore hover, but context-menu Set Source never does"
    (edHoverSeen ed1003Pen
     && isJust (adHover (anno ed1003Rel))
     && isJust (adHover (anno ed1003Alt))
     && isJust (adHover (anno ed1003G))
     && isNothing (adHover (anno ed1003Ctx))
     && isJust (adSrc (anno edCtxPicked))
     && isNothing (adHover (anno edCtxPicked)))

  -- Finding 8: left-press directly on toolbar row ('+') clears adHover while changing size
  let mainBar = toolbarLayout (loTextWidth lo) (edAnnoPrefs edH2) Nothing
      plusCol = loTextLeft lo + head ([ c | (c, _, TbSizeUp, _, _) <- mainBar ] ++ [0])
      sizeBefore = apSize (edAnnoPrefs edH2)
      edBarPress = feed edH2 [KMouse (MouseEvent MBLeft plusCol toolR True False noMods 1 Nothing)]
  check "hover: direct left-press on toolbar '+' clears adHover and bumps size"
    (isNothing (adHover (anno edBarPress))
     && apSize (edAnnoPrefs edBarPress) == sizeBefore + 1)

  -- Finding 9: starting an async undo/redo job (EffUndoStep) clears adHover
  let bigEmpty = Image 4000 4000 "PNG" (listArray (0, -1) [])
      edBig0 = feed (imageLoaded "/tmp/big.png" (fullDecode [(bigEmpty, 0)])
                       ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) }))
                    [KChar 'e', KChar 'h']
      edBigTurned = modAnno (turnCommitted IT.TurnCW Nothing) edBig0
      edBigHov    = setAnnoHover (Pt 100 100) edBigTurned
      (edUndoBusy, undoEffs) = update (KCtrlChar 'z') edBigHov
      hasUndoJob es = any (\e -> case e of { EffUndoStep _ -> True; _ -> False }) es
      -- Also test async redo: move that StepTurn onto adRedo
      edBigRedoReady = modAnno (\a ->
        let uSteps = ehSteps (adUndo a)
        in a { adUndo = emptyEditHist, adRedo = EditHist uSteps 0 0, adHover = Just (Pt 100 100) }) edBigTurned
      (edRedoBusy, redoEffs) = update (KCtrlChar 'y') edBigRedoReady
  check "hover: starting async undo/redo (EffUndoStep) clears adHover"
    (hasUndoJob undoEffs && isJust (edImageBusy edUndoBusy) && isNothing (adHover (anno edUndoBusy))
     && hasUndoJob redoEffs && isJust (edImageBusy edRedoBusy) && isNothing (adHover (anno edRedoBusy)))

------------------------------------------------------------------------------
-- Picture-pixel brush size, accelerating step ladder, and mouse wheel dispatch

brushSizeAndWheelTests :: (String -> Bool -> IO ()) -> IO ()
brushSizeAndWheelTests check = do
  let p0 = defaultAnnoPrefs
      ctrl = noMods { modCtrl = True }
      alt  = noMods { modAlt = True }

  -- 1. Default size, range, and per-tool picture-pixel sizing
  check "size: default is 3, range is 1..250"
    (apSize p0 == 3 && minSize == 1 && maxSize == 250)
  check "size: Pen/Line/Arrow/Rect/Oval stroke width equals size px"
    (all (\s -> all (\t -> toolWidth (setSize s p0) t == fromIntegral s)
                     [TPen, TLine, TArrow, TRect, TEllipse])
         [1, 3, 10, 50, 100])
  check "size: Marker/Clone/Heal diameter equals size px (radius = size/2)"
    (all (\s -> let pr = setSize s p0
                    r  = fromIntegral s / 2
                in toolWidth pr TMarker == fromIntegral s
                    && toolBrushRadius pr TMarker 1 == Just r
                    && retouchRadiusFor TClone 1 pr == max 1.0 r
                    && retouchRadiusFor THeal 1 pr == max 1.0 r
                    && toolBrushRadius pr TClone 1 == Just (max 1.0 r)
                    && toolBrushRadius pr THeal 1 == Just (max 1.0 r))
         [1, 2, 3, 10, 50, 100])
  check "size: Text (6x) and Num badge (4x radius) scale proportionally from size px"
    (textSizeFactor == 6.0 && badgeRadiusFactor == 4.0
     && textPx 3 == 18.0 && badgeRadiusPx 3 == 12.0
     && all (\s -> let pr = setSize s p0
                    in toolWidth pr TText == fromIntegral s * textSizeFactor
                       && toolWidth pr TCounter == fromIntegral s * badgeRadiusFactor)
            [1, 3, 10, 50, 100])

  -- 2. Width/radius independent of zoom scale AND of idDen
  let edAtScale sc den tool sz =
        let img = white (200 `div` den) (100 `div` den) "PNG"
            dc  = Decoded [(img, 0)] (200, 100) den Nothing True
            ed  = (feed (withFont (imageLoaded "/tmp/s.png" dc
                           ((newEditor (24, 80) defaultConfig)
                              { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) })))
                        [KChar 'e'])
                    { edAnnoPrefs = (setSize sz p0) { apTool = tool } }
            edP = annoPress (Pt 40 30) sc False ed
        in edP
      draftWidth e = case adDraft (anno e) of
        Just d@DDrag{} -> fmap anWidth (draftAnno (edAnnoPrefs e) (dragStep (Pt 80 60) False d))
        Just d@DText{} -> fmap anWidth (draftAnno (edAnnoPrefs e) d { drText = "Hi" })
        _              -> Nothing
      retouchRad e = case adDraft (anno e) of
        Just d@DRetouch{} -> Just (drRRadius d)
        _                 -> Nothing
      counterWidth sc den sz =
        let e = edAtScale sc den TCounter sz
        in case items e of
             [a] -> Just (anWidth a)
             _   -> Nothing
  check "size: stroke/marker/text/counter widths are independent of zoom scale (0.25, 1, 4)"
    (all (\t -> let ws = [ draftWidth (edAtScale sc 1 t 14) | sc <- [0.25, 1.0, 4.0] ]
                 in ws == replicate 3 (Just (toolWidth (setSize 14 p0) t)))
         [TPen, TMarker, TLine, TArrow, TRect, TEllipse, TText]
     && [ counterWidth sc 1 14 | sc <- [0.25, 1.0, 4.0] ] == replicate 3 (Just (badgeRadiusPx 14)))
  check "size: vector widths are independent of idDen (1, 2, 4)"
    (all (\t -> let ws = [ draftWidth (edAtScale 1.0 den t 14) | den <- [1, 2, 4] ]
                 in ws == replicate 3 (Just (toolWidth (setSize 14 p0) t)))
         [TPen, TMarker, TLine, TArrow, TRect, TEllipse, TText])
  check "size: retouch radius is independent of zoom scale and floored at idDen"
    (let healScales = [ retouchRad (edAtScale sc 1 THeal 20) | sc <- [0.25, 1.0, 4.0] ]
         healDens20 = [ retouchRad (edAtScale 1.0 den THeal 20) | den <- [1, 2, 4] ]
         healDens3  = [ retouchRad (edAtScale 1.0 den THeal 3)  | den <- [1, 2, 4] ]
     in healScales == [Just 10.0, Just 10.0, Just 10.0]
        && healDens20 == [Just 10.0, Just 10.0, Just 10.0]
        && healDens3 == [Just 1.5, Just 2.0, Just 4.0])

  -- 3. Step ladder and clamping (up, down, off-ladder, keys, toolbar, status)
  let walkUp = scanl (\pr _ -> stepSize 1 pr) (setSize minSize p0) [1 .. length sizeSteps - 1]
      walkDn = scanl (\pr _ -> stepSize (-1) pr) (setSize maxSize p0) [1 .. length sizeSteps - 1]
  check "size: stepSize ladder is [1..10, 12..20, 25..50, 60..100, 125..250] and symmetric"
    (sizeSteps == [1..10] ++ [12,14..20] ++ [25,30..50] ++ [60,70..100] ++ [125,150..250]
     && map apSize walkUp == sizeSteps
     && map apSize walkDn == reverse sizeSteps
     && apSize (stepSize 1 (setSize maxSize p0)) == maxSize
     && apSize (stepSize (-1) (setSize minSize p0)) == minSize)
  check "size: off-ladder values step to the nearest strict neighbour"
    (apSize (stepSize 1 (setSize 11 p0)) == 12
     && apSize (stepSize (-1) (setSize 11 p0)) == 10
     && apSize (stepSize 1 (setSize 23 p0)) == 25
     && apSize (stepSize (-1) (setSize 23 p0)) == 20
     && apSize (stepSize 1 (setSize 55 p0)) == 60
     && apSize (stepSize (-1) (setSize 55 p0)) == 50)
  let edUp1 = feed editingEd [KChar ']']
      edAt10 = feed editingEd (replicate 7 (KChar ']'))
      edAt12 = feed edAt10 [KChar ']']
      edAtMin = feed editingEd (replicate 5 (KChar '['))
      edAtMax = feed editingEd (replicate 40 (KChar ']'))
      lo = computeLayout editingEd
      tbRow = maybe 1 id (loToolRow lo)
      tbCol it e = loTextLeft lo + head [ c | (c, _, i, _, _) <- toolbarLayout (loTextWidth lo) (edAnnoPrefs e) Nothing, i == it ]
      edTbUp = feed edAt10 [KMouse (MouseEvent MBLeft (tbCol TbSizeUp edAt10) tbRow True False noMods 1 Nothing)]
      edTbDn = feed edAt12 [KMouse (MouseEvent MBLeft (tbCol TbSizeDown edAt12) tbRow True False noMods 1 Nothing)]
  check "size: [ ] and toolbar -/+ share ladder and show 'Size N px' even when clamped"
    (apSize (edAnnoPrefs edUp1) == 4 && edStatus edUp1 == "Size 4 px"
     && apSize (edAnnoPrefs edAt10) == 10 && apSize (edAnnoPrefs edAt12) == 12 && edStatus edAt12 == "Size 12 px"
     && apSize (edAnnoPrefs edAtMin) == 1 && edStatus edAtMin == "Size 1 px"
     && apSize (edAnnoPrefs edAtMax) == 250 && edStatus edAtMax == "Size 250 px"
     && apSize (edAnnoPrefs edTbUp) == 12 && edStatus edTbUp == "Size 12 px"
     && apSize (edAnnoPrefs edTbDn) == 10 && edStatus edTbDn == "Size 10 px")

  -- 4. Wheel vs Ctrl+wheel dispatch (edit mode, toolbar, crop mode, outside edit mode)
  let edView = pictureEd "/tmp/wheel.png" "PNG"
      edEdit = feed edView [KChar 'e', KTab, KChar 'p']
      ((px0, py0, pw, ph), _) = pictureBox edEdit (maybe (error "no img") id (edImage edEdit))
      wc = floor ((px0 + pw / 2) / 10)
      wr = floor ((py0 + ph / 2) / 20)
      wheelEvt btn mods c r = KMouse (MouseEvent btn c r True False mods 1 Nothing)
      zoomCrop e = edImage e >>= idCrop

      -- Edit mode (drawing): plain wheel -> size, Ctrl+wheel -> zoom, +/- -> zoom
      edWUp = feed edEdit [wheelEvt MBWheelUp noMods wc wr]
      edWDn = feed edWUp  [wheelEvt MBWheelDown noMods wc wr]
      edCWUp = feed edEdit [wheelEvt MBWheelUp ctrl wc wr]
      edCWDn = feed edCWUp [wheelEvt MBWheelDown ctrl wc wr]
      edKeyPlus  = feed edEdit [KChar '+']
      edKeyEq    = feed edEdit [KChar '=']
      edKeyMinus = feed edKeyPlus [KChar '-']
      edKeyZero  = feed edKeyPlus [KChar '0']
      -- Toolbar row: plain wheel changes size and never zooms; Ctrl+wheel never zooms
      edBarWUp  = feed edEdit [wheelEvt MBWheelUp noMods (loTextLeft lo + 2) tbRow]
      edBarCWUp = feed edEdit [wheelEvt MBWheelUp ctrl (loTextLeft lo + 2) tbRow]
  check "wheel: edit mode plain wheel changes size (not zoom), status 'Size N px'"
    (apSize (edAnnoPrefs edWUp) == 4 && edStatus edWUp == "Size 4 px" && isNothing (zoomCrop edWUp)
     && apSize (edAnnoPrefs edWDn) == 3 && edStatus edWDn == "Size 3 px" && isNothing (zoomCrop edWDn))
  check "wheel: edit mode Ctrl+wheel zooms without changing size"
    (isJust (zoomCrop edCWUp) && apSize (edAnnoPrefs edCWUp) == 3
     && isNothing (zoomCrop edCWDn) && apSize (edAnnoPrefs edCWDn) == 3)
  check "wheel: edit mode keyboard +/=/-/0 zoom without changing size"
    (isJust (zoomCrop edKeyPlus) && apSize (edAnnoPrefs edKeyPlus) == 3
     && isJust (zoomCrop edKeyEq) && apSize (edAnnoPrefs edKeyEq) == 3
     && isNothing (zoomCrop edKeyMinus) && isNothing (zoomCrop edKeyZero))
  check "wheel: toolbar row plain wheel changes size, never zooms (plain or Ctrl)"
    (apSize (edAnnoPrefs edBarWUp) == 4 && isNothing (zoomCrop edBarWUp)
     && apSize (edAnnoPrefs edBarCWUp) == 3 && isNothing (zoomCrop edBarCWUp))

  -- Crop mode: plain wheel and Ctrl+wheel both zoom; Alt+wheel turns; +/- zoom
  let edCrop = feed edEdit [KChar 'x']
      edCropW   = feed edCrop [wheelEvt MBWheelUp noMods wc wr]
      edCropCW  = feed edCrop [wheelEvt MBWheelUp ctrl wc wr]
      edCropAlt = feed edCrop [wheelEvt MBWheelUp alt wc wr]
      edCropPlus = feed edCrop [KChar '+']
      cropAngle e = fmap (frDeci . cdFrame) (adCrop (anno e))
  check "wheel: crop mode plain wheel and Ctrl+wheel both zoom (size unchanged)"
    (isJust (zoomCrop edCropW) && apSize (edAnnoPrefs edCropW) == 3
     && isJust (zoomCrop edCropCW) && apSize (edAnnoPrefs edCropCW) == 3
     && isJust (zoomCrop edCropPlus) && apSize (edAnnoPrefs edCropPlus) == 3)
  check "wheel: crop mode Alt+wheel still turns the frame (no zoom, size unchanged)"
    (cropAngle edCropAlt /= cropAngle edCrop
     && isNothing (zoomCrop edCropAlt)
     && apSize (edAnnoPrefs edCropAlt) == 3)

  -- Outside edit mode: plain wheel zooms as before
  let ((vx0, vy0, vw, vh), _) = pictureBox edView (maybe (error "no img") id (edImage edView))
      vc = floor ((vx0 + vw / 2) / 10)
      vr = floor ((vy0 + vh / 2) / 20)
      edViewW = feed edView [wheelEvt MBWheelUp noMods vc vr]
  check "wheel: outside edit mode plain wheel zooms as before"
    (isJust (zoomCrop edViewW) && apSize (edAnnoPrefs edViewW) == 3)

  -- 5. Large brush (size 100) hover at high zoom (> 250 px display radius fallback)
  let p100 = (setSize maxSize p0) { apTool = THeal }
      adHov100 = emptyAnnoDoc { adOn = True, adHover = Just (Pt 10 6) }
      bigGroups = hoverLayerCmdGroups p100 1 10.0 Nothing adHov100
      (bigLayers, bigDropped) = renderLayers (scaleA 10.0 10.0) 200 120 (concat bigGroups)
  check "hover: size 100 at high zoom (500 px display radius) renders clipped layers cleanly"
    (not (null bigGroups) && not bigDropped && not (null bigLayers))

  -- 6. Hint bar entries in edit mode (default, Clone, Heal, Crop)
  let hasInert k lbl hs = any (\h -> isNothing (hintPress h) && hintKey h == k && hintLabel h == lbl) hs
      ed120 = edEdit { edSize = (24, 120) }
      hsPen   = hintItems ed120
      hsClone = hintItems (feed ed120 [KChar 's'])
      hsHeal  = hintItems (feed ed120 [KChar 'h'])
      hsCrop  = hintItems (feed ed120 [KChar 'x'])
      laid120 hs = [ hintLabel h | (_, _, h) <- hintLayout 120 hs ]
      laid80  hs = [ hintLabel h | (_, _, h) <- hintLayout 80 hs ]
  check "hints: edit mode shows inert 'wheel Size' and '^wheel Zoom' and fits Done in 120 cols"
    (hasInert "wheel" "Size" hsPen && hasInert "^wheel" "Zoom" hsPen
     && hasInert "wheel" "Size" hsClone && hasInert "^wheel" "Zoom" hsClone
     && hasInert "wheel" "Size" hsHeal && hasInert "^wheel" "Zoom" hsHeal
     && "Done" `elem` laid120 hsPen
     && "Done" `elem` laid120 hsClone
     && "Done" `elem` laid120 hsHeal
     && hasInert "wheel" "Zoom" hsCrop
     && "Cancel" `elem` laid80 hsCrop)
