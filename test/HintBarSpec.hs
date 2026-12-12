{-# LANGUAGE OverloadedStrings #-}
-- | Tests for how a picture shows (@a@: pixels, ASCII, colour) and for the
-- clickable hint bar.
--
-- The picture's view: the cycle on a pixel terminal and on one without
-- pixel graphics, the overlay predicates following it (so the driver drops
-- and re-places the placement), the cells painted in a cell view, the
-- status line, Edit Image from a cell view, and animation (a kitty native
-- animation stops when the cells take over). Page views and SVG pictures
-- are covered in PdfViewSpec, PageStripSpec and SvgViewSpec; the driver's
-- half (the kitty delete, the sixel repaint) by
-- docs/plans/bench/pty_hints.py.
--
-- The hint bar: 'hintLayout' measured in cells, the hit-test agreeing with
-- what is drawn, a click doing what the key does (and nothing for the inert
-- hints), drags released over the bar, menus over it, the pointer shape,
-- and a narrow terminal cutting the bar.
--
-- Spec.hs calls 'hintBarSpec' with its own @check@.
module HintBarSpec (hintBarSpec) where

import qualified Data.Array as A
import Data.Bits ((.&.))
import Data.Array.Unboxed (listArray)
import Data.Foldable (toList)
import Data.List (isInfixOf, isPrefixOf)
import Data.Maybe (isJust, isNothing)

import Cmedit.ConfigFile (defaultConfig)
import Cmedit.Editor
import Cmedit.EditorState (ImageDoc(..), Layout(..), computeLayout, fullDecode)
import Cmedit.Image (Image(..), ImgMode(..))
import Cmedit.ImageEdit (AnnoDoc(..), AnnoPrefs(..))
import Cmedit.Menu (MenuEntry(..), MenuAction(..), MenuState(..))
import Cmedit.TextBuffer (bufferToText, LineEnding(..))
import Cmedit.Width (strCells)
import Cmedit.Render (Screen(..), renderEditor)
import Cmedit.Types

hintBarSpec :: (String -> Bool -> IO ()) -> IO ()
hintBarSpec check = do
  viewTests check
  layoutTests check
  clickTests check
  ownershipTests check

------------------------------------------------------------------------------
-- Fixtures

-- A picture with something in it (a cell picture of white would be hard to
-- tell from blank).
redPic :: Int -> Int -> Image
redPic w h = Image w h "PNG" (listArray (0, w * h * 4 - 1) (concat (replicate (w * h) [200, 30, 30, 255])))

-- A picture on a kitty terminal with known 10×20 cells.
kittyEd :: Editor
kittyEd = imageLoaded "/tmp/hb.png" (fullDecode [(redPic 200 100, 0)])
            ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edGfxKitty = True, edCellPx = Just (10, 20) })

-- The same on sixel.
sixelEd :: Editor
sixelEd = imageLoaded "/tmp/hb.png" (fullDecode [(redPic 200 100, 0)])
            ((newEditor (24, 80) defaultConfig) { edGfxCaps = True, edCellPx = Just (10, 20) })

-- The same on a terminal with no pixel graphics.
cellsEd :: Editor
cellsEd = imageLoaded "/tmp/hb.png" (fullDecode [(redPic 200 100, 0)]) (newEditor (24, 80) defaultConfig)

-- A two-frame animation on real kitty (native animation whitelisted).
animEd :: Editor
animEd = imageLoaded "/tmp/hb.gif" (fullDecode [(redPic 40 20, 100), (redPic 40 20, 100)])
           ((newEditor (24, 80) defaultConfig)
              { edGfxCaps = True, edGfxKitty = True, edGfxKittyAnim = True, edCellPx = Just (10, 20) })

-- A text file.
textEd :: Editor
textEd = (newEditor (24, 80) defaultConfig) { edPath = Just "/tmp/hb.txt" }

feed :: Editor -> [Key] -> Editor
feed = foldl (\e k -> fst (update k e))

pic :: Editor -> ImageDoc
pic ed = maybe (error "no picture") id (activePicture ed)

viewOf :: Editor -> PicView
viewOf ed = picView ed (pic ed)

screenRows :: Editor -> [String]
screenRows e =
  let scr = renderEditor e
  in [ [ cellChar (scrCells scr A.! (r * scrW scr + c)) | c <- [0 .. scrW scr - 1] ] | r <- [0 .. scrH scr - 1] ]

-- Text-area cells that are not blank.
paintedCells :: Editor -> Int
paintedCells e =
  let lo = computeLayout e
      rows = screenRows e
  in length [ () | r <- [loTextTop lo .. loTextTop lo + loTextHeight lo - 1]
                 , ch <- take (loTextWidth lo) (drop (loTextLeft lo) (rows !! r)), ch /= ' ' ]

hintRow :: Editor -> String
hintRow e = screenRows e !! loHintRow (computeLayout e)

-- A mouse report at source pixel (x, y) of the active picture, as a pixel
-- terminal with 10×20 cells sends it (cell plus pixels).
at :: Editor -> Double -> Double -> Bool -> Bool -> MouseEvent
at ed x y pressed drag =
  let ((bx, by, bw, bh), (cx, cy, cw, ch)) = pictureBox ed (pic ed)
      px = floor (bx + (x - fromIntegral cx) * bw / fromIntegral cw) :: Int
      py = floor (by + (y - fromIntegral cy) * bh / fromIntegral ch) :: Int
  in MouseEvent MBLeft (px `div` 10) (py `div` 20) pressed drag noMods 1 (Just (px, py))

-- A left press (or release) at a cell.
pressAt, releaseAt :: Int -> Int -> Key
pressAt row col = KMouse (MouseEvent MBLeft col row True False noMods 1 Nothing)
releaseAt row col = KMouse (MouseEvent MBLeft col row False False noMods 1 Nothing)

-- The column of the hint whose label is @lbl@ (its key's first cell).
hintCol :: Editor -> String -> Int
hintCol e lbl = case [ c | (c, _, h) <- hintLayout (loCols (computeLayout e)) (hintItems e), hintLabel h == lbl ] of
  (c : _) -> c
  [] -> error ("no hint " ++ lbl)

-- Click a hint by its label: press and release on its label's last cell.
clickHint :: String -> Editor -> (Editor, String)
clickHint lbl e =
  let lo = computeLayout e
      (c, w, _) = case [ x | x@(_, _, h) <- hintLayout (loCols lo) (hintItems e), hintLabel h == lbl ] of
        (x : _) -> x
        [] -> error ("no hint " ++ lbl ++ " in " ++ show (map hintLabel (hintItems e)))
      col = c + w - 1
      (e1, effs) = update (pressAt (loHintRow lo) col) e
      (e2, effs2) = update (releaseAt (loHintRow lo) col) e1
  in (e2, show (effs ++ effs2))

-- What the key does.
pressKey :: Key -> Editor -> (Editor, String)
pressKey k e = let (e1, effs) = update k e in (e1, show effs)

-- The parts of the editor a hint's action can move, for comparing a click
-- with its key.
fingerprint :: Editor -> String
fingerprint e = show
  ( edFocus e, edStatus e, edPath e, fileCount e, edModified e
  , fmap (\d -> (idMode d, idPixels d, idCrop d, adOn (idAnno d), length (toList (adItems (idAnno d))))) (edImage e)
  , msOpen (edMenu e), msMenuIx (edMenu e), isJust (edDialog e), edCursor e )

------------------------------------------------------------------------------
-- The picture's view

viewTests :: (String -> Bool -> IO ()) -> IO ()
viewTests check = do
  -- On a pixel terminal: pixels, then ASCII, colour, and back.
  check "view: a picture opens in pixels on a pixel terminal"
    (viewOf kittyEd == ViewPixels && imageOverlayActive kittyEd)
  let k1 = feed kittyEd [KChar 'a']
      k2 = feed k1 [KChar 'a']
      k3 = feed k2 [KChar 'a']
  check "view: a turns pixels into ASCII" (viewOf k1 == ViewAscii && idMode (pic k1) == Ascii)
  check "view: ... which the status line names" (edStatus k1 == "Image view: ASCII")
  check "view: ... and the overlay is neither wanted nor active"
    (not (imageOverlayWanted k1) && not (imageOverlayActive k1))
  check "view: a again is colour half-blocks, still no overlay"
    (viewOf k2 == ViewColour && idMode (pic k2) == HalfBlock && not (imageOverlayWanted k2)
       && edStatus k2 == "Image view: colour (half-block)")
  check "view: a a third time is pixels again, the overlay back"
    (viewOf k3 == ViewPixels && imageOverlayActive k3 && edStatus k3 == "Image view: pixels")
  check "view: the status bar says which (IMAGE/pixels, IMAGE/ASCII, IMAGE/colour)"
    (and [ any (("IMAGE/" ++ w) `isInfixOf`) (screenRows e) | (e, w) <- [(kittyEd, "pixels"), (k1, "ASCII"), (k2, "colour")] ])
  check "view: sixel cycles the same way"
    (map viewOf (scanl (\e k -> feed e [k]) sixelEd (replicate 3 (KChar 'a'))) == [ViewPixels, ViewAscii, ViewColour, ViewPixels]
       && not (imageOverlayActive (feed sixelEd [KChar 'a'])))
  -- The cells are the picture once the pixels are not.
  check "view: under pixels the cells are blank" (paintedCells kittyEd == 0)
  check "view: in ASCII the cells paint the picture" (paintedCells k1 > 0)
  check "view: in colour the cells paint the picture (half-blocks)"
    (paintedCells k2 > 0 && any ('\x2580' `elem`) (screenRows k2))
  -- A zoom drag's rubber band: a layer over the pixels (the driver's), the
  -- reversed cell border when the cells are the picture.
  let reversed e = let lo = computeLayout e; scr = renderEditor e
                   in length [ () | r <- [loTextTop lo .. loTextTop lo + loTextHeight lo - 1]
                                  , c <- [loTextLeft lo .. loTextLeft lo + loTextWidth lo - 1]
                                  , styleAttr (cellStyle (scrCells scr A.! (r * scrW scr + c))) .&. attrReverse /= 0 ]
      zoomDrag e = let lo = computeLayout e; t = loTextTop lo
                   in feed e [ KMouse (MouseEvent MBLeft 30 (t + 2) True False noMods 1 Nothing)
                             , KMouse (MouseEvent MBLeft 50 (t + 6) True True noMods 1 Nothing) ]
  check "view: a zoom drag over pixels draws no band in the cells" (reversed (zoomDrag kittyEd) == 0)
  check "view: ... in ASCII the cells draw it" (reversed (zoomDrag k1) > 0)
  -- Without pixel graphics: the two-way toggle it always was.
  let c1 = feed cellsEd [KChar 'a']
      c2 = feed c1 [KChar 'a']
  check "view: without pixels a picture opens as colour" (viewOf cellsEd == ViewColour)
  check "view: ... a toggles ASCII and colour, never pixels"
    (viewOf c1 == ViewAscii && viewOf c2 == ViewColour && viewOf (feed c2 [KChar 'a']) == ViewAscii
       && edStatus c1 == "Image view: ASCII" && edStatus c2 == "Image view: colour (half-block)")
  check "view: the cycle on its own" (nextPicView True ViewColour == ViewPixels && nextPicView False ViewColour == ViewAscii
                                        && nextPicView True ViewPixels == ViewAscii && nextPicView True ViewAscii == ViewColour)
  check "view: the hint names what a turns it into (pixel terminal)"
    (map (\e -> picViewHint e (pic e)) [kittyEd, k1, k2] == ["ASCII", "Colour", "Pixels"])
  check "view: ... and stays ASCII/Colour without pixels" (picViewHint cellsEd (pic cellsEd) == "ASCII/Colour")
  -- Edit Image needs the pixels: E from a cell view goes back to them.
  let e1 = feed k1 [KChar 'e']
  check "view: E is still offered in a cell view" (imageEditable k1
                                                    && MAEditImage `elem` [ a | MEItem _ _ a <- entriesFor k1 1 ])
  check "view: E from ASCII enters the mode in pixels"
    (editingImage e1 && viewOf e1 == ViewPixels && imageOverlayActive e1)
  check "view: ... with colour cells under a menu again, as when it opened" (idMode (pic e1) == HalfBlock)
  check "view: ... and the picture stays in pixels after it" (viewOf (feed e1 [KChar 'e']) == ViewPixels)
  check "view: the edit mode shows pixels whatever idPixels says"
    (picPixels ((pic e1) { idPixels = False }))
  -- A picture switched to and back keeps its view (it rides the zipper).
  let two = feed (imageLoadedNew "/tmp/hb2.png" (fullDecode [(redPic 50 50, 0)]) k1) []
      back = feed two [KPageUp noMods { modCtrl = True }]
  check "view: a newly opened picture starts in pixels" (viewOf two == ViewPixels)
  check "view: switching back finds the first still in ASCII"
    (edPath back == Just "/tmp/hb.png" && viewOf back == ViewAscii && not (imageOverlayActive back))
  -- Animation: a kitty native animation loops on the terminal; cells are
  -- stepped by the editor.
  check "view: native kitty animation needs no tick" (isNothing (imageTickUs animEd))
  let a1 = feed animEd [KChar 'a']
  check "view: in ASCII the editor steps the animation" (isJust (imageTickUs a1))
  check "view: back in pixels the terminal loops it again" (isNothing (imageTickUs (feed a1 [KChar 'a', KChar 'a'])))

------------------------------------------------------------------------------
-- The layout

layoutTests :: (String -> Bool -> IO ()) -> IO ()
layoutTests check = do
  let hs = [ Hint "\x21b5" "Open" (Just KEnter), Hint "\x6f22" "Wide" (Just KTab), Hint "\x2191\x2193" "Move" Nothing ]
      lay = hintLayout 80 hs
  check "layout: entries start at column 1, key, space, label, two spaces"
    (map (\(c, w, _) -> (c, w)) lay == [(1, 6), (9, 7), (18, 7)])
  check "layout: a wide key counts two cells, the arrows one" (strCells "\x6f22" == 2 && strCells "\x2191\x2193" == 2)
  check "layout: the row cuts the last entry to what shows"
    (map (\(c, w, _) -> (c, w)) (hintLayout 12 hs) == [(1, 6), (9, 3)])
  check "layout: an entry starting past the edge is left out" (length (hintLayout 9 hs) == 1)
  check "layout: a click inside an entry presses its key"
    (hintHit 80 hs 1 == Just KEnter && hintHit 80 hs 6 == Just KEnter && hintHit 80 hs 9 == Just KTab)
  check "layout: the gaps, the inert entry and past the end press nothing"
    (all (isNothing . hintHit 80 hs) [0, 7, 8, 16, 18, 22, 79])
  check "layout: a cut key presses nothing (F1 of F10 would be the wrong key)"
    (isNothing (hintHit 2 [Hint "F10" "Menu" (Just (KFn 10 noMods))] 1)
       && hintHit 4 [Hint "F10" "Menu" (Just (KFn 10 noMods))] 1 == Just (KFn 10 noMods))
  check "layout: nothing past the drawn part of a cut entry"
    (isNothing (hintHit 12 hs 12) && hintHit 12 hs 11 == Just KTab)
  -- The drawn row and the layout agree, entry by entry, in every view
  -- tried, and so does the hit-test, cell by cell.
  let views = [kittyEd, feed kittyEd [KChar 'e'], cellsEd, textEd, textEd { edSize = (24, 30) }, kittyEd { edSize = (24, 40) }]
      agrees e =
        let lo = computeLayout e
            row = hintRow e
            lay' = hintLayout (loCols lo) (hintItems e)
            drawn (c, w, h) = take w (drop c row) == take w (hintKey h ++ " " ++ hintLabel h)
            hitOk col = case [ h | (c, w, h) <- lay', col >= c, col < c + w ] of
              (h : _) | Just p <- hintPress h, c0 <- head [ c | (c, _, h') <- lay', h' == h ]
                      , c0 + strCells (hintKey h) <= loCols lo -> hintHit (loCols lo) (hintItems e) col == Just p
              _ -> isNothing (hintHit (loCols lo) (hintItems e) col)
        in all drawn lay' && all hitOk [0 .. loCols lo - 1]
  check "layout: what is drawn is what the layout says, and what is pressed" (all agrees views)
  check "layout: the image view's bar as drawn"
    ("E Edit  a ASCII  ^C CopyImage  ^O Open  ^W Close  ^Q Quit  F10 Menu" `isPrefixOf` drop 1 (hintRow kittyEd))
  let narrow = kittyEd { edSize = (24, 36) }
      nlo = computeLayout narrow
  check "layout: a narrow bar is cut at the edge, as before"
    (hintRow narrow == " E Edit  a ASCII  ^C CopyImage  ^O O")
  check "layout: ... the cut hint presses its key where it shows, nothing past the edge"
    (hintPressAt narrow (MouseEvent MBLeft 35 (loHintRow nlo) True False noMods 1 Nothing) == Just (KCtrlChar 'o')
       && isNothing (hintPressAt narrow (MouseEvent MBLeft 36 (loHintRow nlo) True False noMods 1 Nothing)))

------------------------------------------------------------------------------
-- Clicking hints

clickTests :: (String -> Bool -> IO ()) -> IO ()
clickTests check = do
  -- A click is the key: same editor, same effects.
  let same lbl k e = let (a, ea) = clickHint lbl e; (b, eb) = pressKey k e
                     in fingerprint a == fingerprint b && ea == eb
  check "click: a (the view) does what a does" (same "ASCII" (KChar 'a') kittyEd)
  check "click: ... and turns the picture to ASCII" (viewOf (fst (clickHint "ASCII" kittyEd)) == ViewAscii)
  check "click: ^W Close closes the picture as Ctrl+W does"
    (same "Close" (KCtrlChar 'w') kittyEd && isNothing (edImage (fst (clickHint "Close" kittyEd))))
  check "click: E Edit enters image edit mode as E does"
    (same "Edit" (KChar 'e') kittyEd && editingImage (fst (clickHint "Edit" kittyEd)))
  check "click: F10 Menu opens the menu bar as F10 does"
    (same "Menu" (KFn 10 noMods) kittyEd && edFocus (fst (clickHint "Menu" kittyEd)) == FMenu)
  check "click: ^O Open asks for the browser as Ctrl+O does" (same "Open" (KCtrlChar 'o') kittyEd)
  check "click: ^C CopyImage copies as Ctrl+C does" (same "CopyImage" (KCtrlChar 'c') kittyEd)
  check "click: in a text file, ^G Go To opens the dialog"
    (same "Go To" (KCtrlChar 'g') textEd && isJust (edDialog (fst (clickHint "Go To" textEd))))
  check "click: ^Q Quit is Ctrl+Q" (same "Quit" (KCtrlChar 'q') textEd)
  -- In the edit mode: the done key, a tool-less key and the inert hints.
  -- (120 columns: at 80 the edit mode's bar is cut before ^S Save)
  let editing = feed (resize (30, 120) kittyEd) [KChar 'e']
  check "click: E Done leaves the mode" (same "Done" (KChar 'e') editing && not (editingImage (fst (clickHint "Done" editing))))
  check "click: X Crop starts a frame as x does"
    (same "Crop" (KChar 'x') editing && isJust (adCrop (idAnno (pic (fst (clickHint "Crop" editing))))))
  let inertSame lbl e = fingerprint (fst (clickHint lbl e)) == fingerprint e
                          && isNothing (adDraft (idAnno (pic (fst (clickHint lbl e)))))
  check "click: drag Draw does nothing" (inertSame "Draw" editing)
  check "click: PMLAROTN Tool does nothing (no tool is picked)"
    (inertSame "Tool" editing && apTool (edAnnoPrefs (fst (clickHint "Tool" editing))) == apTool (edAnnoPrefs editing))
  check "click: [] Size does nothing" (inertSame "Size" editing && apSize (edAnnoPrefs (fst (clickHint "Size" editing))) == apSize (edAnnoPrefs editing))
  -- A blank part of the row presses nothing either.
  let wide = kittyEd { edSize = (24,160) }
      wideLo = computeLayout wide
      blank = loCols wideLo - 1
      lo = computeLayout kittyEd
  check "click: a wide reader bar offers a working bookmark button"
    (edStatus (fst (clickHint "Mark" wide)) == "Bookmark added")
  check "click: the empty end of the row presses nothing"
    (last (hintRow wide) == ' '
       && isNothing (hintPressAt wide (MouseEvent MBLeft blank (loHintRow wideLo) True False noMods 1 Nothing))
       && fingerprint (feed wide [pressAt (loHintRow wideLo) blank, releaseAt (loHintRow wideLo) blank]) == fingerprint wide)
  check "click: a right press or a release presses nothing"
    (isNothing (hintPressAt kittyEd (MouseEvent MBRight (hintCol kittyEd "Close") (loHintRow lo) True False noMods 1 Nothing))
       && isNothing (hintPressAt kittyEd (MouseEvent MBLeft (hintCol kittyEd "Close") (loHintRow lo) False False noMods 1 Nothing)))
  -- The search view's bar.
  let searching = feed (resize (30, 120) textEd) [KFn 4 noMods]
  check "click: the search view's Esc Editor goes back to the editor"
    (edFocus searching == FSearch && edFocus (fst (clickHint "Editor" searching)) == edFocus (fst (pressKey KEsc searching))
       && edFocus (fst (clickHint "Editor" searching)) /= FSearch)
  check "click: ... A+C Case toggles the option as Alt+C does"
    (fmap show (edSearch (fst (clickHint "Case" searching))) == fmap show (edSearch (fst (pressKey (KAltChar 'c') searching))))
  -- The pointer says which parts press something.
  let shapeAt e col = pointerShapeAt (MouseEvent MBNone col (loHintRow (computeLayout e)) False True noMods 0 Nothing) e
  check "click: a hand over a hint, the arrow between and over inert ones"
    (shapeAt kittyEd (hintCol kittyEd "Close") == "pointer"
       && shapeAt kittyEd (hintCol kittyEd "Close" - 1) == "default"
       && shapeAt editing (hintCol editing "Draw") == "default"
       && shapeAt editing (hintCol editing "Undo") == "pointer")
  -- Over a menu or a dialog the bar is somewhere else to click.
  let menuOpen = feed kittyEd [KFn 10 noMods]
      (closedMenu, _) = clickHint "Close" menuOpen
  check "click: with a menu open the bar takes no press" (not (hintsTakeMouse menuOpen))
  check "click: ... a click on it closes the menu, as elsewhere, and closes no file"
    (edFocus closedMenu == FEdit && edPath closedMenu == Just "/tmp/hb.png")
  check "click: ... and the pointer is the arrow" (shapeAt menuOpen (hintCol menuOpen "Close") == "default")
  let dlg = feed textEd [KCtrlChar 'g']
  check "click: with a dialog up the bar presses nothing"
    (isJust (edDialog dlg) && not (hintsTakeMouse dlg)
       && isNothing (hintPressAt dlg (MouseEvent MBLeft (hintCol dlg "Save") (loHintRow (computeLayout dlg)) True False noMods 1 Nothing)))

------------------------------------------------------------------------------
-- Drags that own the mouse

ownershipTests :: (String -> Bool -> IO ()) -> IO ()
ownershipTests check = do
  -- An image edit stroke released over the bar ends there; the hint under
  -- the release (Done, Undo) is not pressed.
  let editing = feed (resize (30, 120) kittyEd) [KChar 'e', KChar 'r']
      lo = computeLayout editing
      hr = loHintRow lo
      started = feed editing [KMouse (at editing 20 20 True False)]
      moving = feed started [KMouse (at started 150 80 True True)]
      overDone = hintCol editing "Done"
      overUndo = hintCol editing "Undo"
      relDone = feed moving [KMouse (MouseEvent MBLeft overDone hr True True noMods 1 Nothing)
                            , KMouse (MouseEvent MBLeft overDone hr False False noMods 1 Nothing)]
      relUndo = feed moving [releaseAt hr overUndo]
      itemsOf e = length (toList (adItems (idAnno (pic e))))
  check "drag: an edit stroke is under way" (editDragging moving && not (hintsTakeMouse moving))
  check "drag: released over E Done, the stroke ends and the mode stays"
    (not (editDragging relDone) && editingImage relDone && itemsOf relDone == 1)
  check "drag: released over ^Z Undo, the stroke is kept (no undo pressed)"
    (itemsOf relUndo == 1 && editingImage relUndo)
  check "drag: the pointer over the bar mid-stroke is not a hand"
    (pointerShapeAt (MouseEvent MBLeft overDone hr True True noMods 0 Nothing) moving /= "pointer")
  -- A zoom drag over the picture released on the bar zooms, and presses
  -- nothing.
  let cellPic = feed cellsEd []
      lo2 = computeLayout cellPic
      top = loTextTop lo2
      zs = feed cellPic [KMouse (MouseEvent MBLeft 5 (top + 1) True False noMods 1 Nothing)
                        , KMouse (MouseEvent MBLeft 30 (top + 8) True True noMods 1 Nothing)]
      zr = feed zs [releaseAt (loHintRow lo2) (hintCol cellPic "Close")]
  check "drag: a zoom box released over ^W Close zooms and closes nothing"
    (isJust (idCrop (pic zr)) && edPath zr == Just "/tmp/hb.png")
  -- A text selection dragged onto the bar ends there.
  let txt = feed textEd (map KChar "hello world")
      txtLo = computeLayout txt
      sel0 = feed txt [ KMouse (MouseEvent MBLeft (loTextLeft txtLo) (loTextTop txtLo) True False noMods 1 Nothing)
                      , KMouse (MouseEvent MBLeft (loTextLeft txtLo + 4) (loTextTop txtLo) True True noMods 1 Nothing) ]
      selRel = feed sel0 [releaseAt (loHintRow txtLo) (hintCol txt "Paste")]
  check "drag: a text selection released over ^V Paste ends, pasting nothing"
    (edMouseSelecting sel0 && not (edMouseSelecting selRel)
       && bufferToText LF False (edBuffer selRel) == bufferToText LF False (edBuffer txt))
