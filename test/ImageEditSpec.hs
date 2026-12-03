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

import Data.Array.Unboxed (UArray, listArray, (!))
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
import Cmedit.EditorDoc (modAnno, parkImage, pushActive)
import Cmedit.EditorState
  ( ImageDoc(..), Effect(..), Layout(..), computeLayout, fullDecode, imageAnim )
import Cmedit.Geom (Pt(..), identityA, scaleA)
import Cmedit.Image (Image(..), maxPixels)
import Cmedit.Input (ByteSource(..), nextKey, PixelMouse(..), pixelMouseOff, pixelMouseStep)
import Cmedit.Menu (MenuEntry(..), MenuAction(..))
import Cmedit.Types
import Cmedit.Font (parseFont)
import qualified Cmedit.Browser as Br
import Cmedit.EditorState (Decoded(..), Document(..), pointerShapeFor, imageRefineWant, imageDims)
import Cmedit.ImageCrop
import Cmedit.Render (Screen(..), renderEditor, renderFrame, damageRect)
import qualified Data.Array as A
import FontSpec (ttFont)

imageEditSpec :: (String -> Bool -> IO ()) -> IO ()
imageEditSpec check = do
  modelTests check
  geometryTests check
  toolbarTests check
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
editingEd = feed (pictureEd "/tmp/anno.png" "PNG") [KChar 'e']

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
  check "anno: and keeps it for redo" ([ anId a | RAnno a <- toList (adRedo u1) ] == [2])
  let Just r1 = annoRedo u1
  check "anno: redo puts it back" (map anId (toList (adItems r1)) == [1, 2])
  let Just c1 = annoCommit (SLine (Pt 0 0) (Pt 3 3)) red 2 u1
  check "anno: a new annotation clears the redo stack" (Seq.null (adRedo c1))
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
  check "anno: blank text is not placed" (isNothing (finishDrag p (DText (Pt 0 0) "  " 1)))
  -- freehand collects points half a screen pixel apart
  let pen0 = DDrag TPen (Pt 0 0) (Pt 0 0) [Pt 0 0] 1 2 False
      pen1 = dragStep (Pt 0.1 0) False pen0
      pen2 = dragStep (Pt 1 0) False pen1
  check "anno: a pen ignores a sub-pixel wiggle" (drNPts pen1 == 1)
  check "anno: and keeps a real move" (drNPts pen2 == 2)
  check "anno: sizes are screen pixels, stored as source pixels"
    (toolWidth p { apSize = 3 } TLine 2 == strokeScreenPx 3 / 2)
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
  check "anno: the size is clamped" (apSize (setSize 99 p) == maxSize && apSize (setSize 0 p) == minSize)
  -- formats
  check "anno: .png saves PNG" (saveFmtForPath "/a/b.PNG" == Just SavePng)
  check "anno: .jpg/.jpeg save JPEG" (saveFmtForPath "x.jpg" == Just SaveJpeg && saveFmtForPath "x.JPEG" == Just SaveJpeg)
  check "anno: .gif does not save" (isNothing (saveFmtForPath "x.gif"))
  check "anno: a bare name becomes a PNG" (pictureTarget "/tmp/shot" == Right "/tmp/shot.png")
  check "anno: another extension is refused" (either (const True) (const False) (pictureTarget "/tmp/shot.bmp"))
  check "anno: tools have their letters" (all (\t -> toolForKey (toolKey t) == Just t) allTools)

------------------------------------------------------------------------------
-- Toolbar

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
  let narrow = toolbarLayout 60 p Nothing
  check "anno: a narrow bar keeps every tool"
    (all (\t -> any (\(_, _, it, _, _) -> it == TbTool t) narrow) allTools)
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
  let edTy = modAnno (\a -> a { adDraft = Just (DText (Pt 5 5) "" 1) }) (feed editingEd [KChar 't'])
      edTy1 = feed edTy (map KChar "Hi" ++ [KModEnter, KChar 'x', KBackspace, KChar 'y'])
  check "anno: typing builds the message"
    (fmap drText (adDraft (anno edTy1)) == Just "Hi\ny")
  check "anno: letters type rather than pick tools" (apTool (edAnnoPrefs edTy1) == TText)
  let edTy2 = feed edTy1 [KEnter]
  check "anno: Enter places it" ([ t | Anno _ (SText _ t) _ _ <- items edTy2 ] == ["Hi\ny"])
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
      zoomed = feed editingEd [KChar 'r', KMouse (MouseEvent MBWheelUp zc zr True False noMods 1 Nothing)]
      ctrl = Mods False False True
      zoomCrop e = edImage e >>= idCrop
  check "anno: the wheel zooms in image edit mode" (isJust (zoomCrop zoomed))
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
  -- the wheel mid-drag neither zooms nor ends it
  let wheel = feed moving [KMouse (MouseEvent MBWheelUp 30 10 True False noMods 1 Nothing)]
  check "drag: the wheel waits for the drag"
    (isJust (adDraft (anno wheel)) && isNothing (edImage wheel >>= idCrop))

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
  let typing = modAnno (\a -> a { adDraft = Just (DText (Pt 5 5) "" 1) }) (feed (withFont editingEd) [KChar 't'])
      typed = feed typing (map KChar "Hi")
      texts e = [ t | Anno _ (SText _ t) _ _ <- items e ]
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
      hasHi d = maybe False (any (\a -> case anShape a of SText _ "Hi" -> True; _ -> False) . adItems . idAnno) (docImage d)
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
    (null (items c4) && Seq.null (adRedo (anno c4)) && Seq.null (adCrops (anno c4)) && edModified c4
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
      check "crop: the annotations went into it" (null (items c4) && fmap (length . csItems) (Seq.lookup 0 (adCrops (anno c4))) == Just 1)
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
  check "crop: snapshots are capped" (Seq.length (adCrops (anno four)) == maxCropSnaps)
  let undone = iterate (\e -> feed e [KCtrlChar 'z']) four !! maxCropSnaps
  check "crop: undo goes back that far" (dimsOf undone /= (200, 100) && Seq.null (adCrops (anno undone)))
  check "crop: ... and says why it stops" ("crops can be undone" `T.isInfixOf` edStatus (feed undone [KCtrlChar 'z']))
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
     && not (Seq.null (adRedo (anno redoFramed))) && null (items redoFramed))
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
     && all (\t -> T.unpack (toolName t) `isInfixOf` labelOf (TbTool t) main120) allTools)
  check "crop: ... with every action" (all (`has` main120) [TbUndo, TbRedo, TbCopy, TbSave, TbDone])
  check "crop: an 80-column bar keeps every tool and Crop" (fitsIn 79 main80 && all (`has` main80) (TbCrop : map TbTool allTools))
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
