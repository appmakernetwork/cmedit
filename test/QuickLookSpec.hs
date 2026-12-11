{-# LANGUAGE OverloadedStrings #-}
-- | Tests for Quick Look and document thumbnails (plan 0049, section 4a):
-- the pure model ("Cmedit.QuickLook": kinds, the request and its answer,
-- geometry, header and footer, text decoding and wrapping), the hub's
-- keys and mouse (Space, Esc before the marks, stepping, paging, Enter,
-- clicks, focus), the context-menu entry and hint bar, the renderer's
-- panel, the driver overlay's placement and its removal on close, the
-- e-book cover and package thumbnail lookups, the text mini page, and the
-- loaders ("Cmedit.Preview") on small fixtures written here.
--
-- Spec.hs calls 'quickLookSpec' with its own @check@.
module QuickLookSpec (quickLookSpec) where

import qualified Data.Array as A
import Data.Array.Unboxed (UArray, listArray)
import Data.Bits ((.&.), shiftR)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Builder as B
import qualified Data.ByteString.Char8 as BC
import qualified Data.ByteString.Lazy as BL
import Data.IORef (newIORef, readIORef)
import Data.List (isInfixOf, isPrefixOf)
import Control.Monad (forM_)
import Data.Maybe (isJust, isNothing)
import qualified Data.Set as S
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import Data.Word (Word8)
import Data.Time (UTCTime(..), fromGregorian)
import Control.Exception (SomeException, finally, try)
import System.Directory (createDirectoryIfMissing, removeDirectoryRecursive, getTemporaryDirectory)
import System.FilePath ((</>))
import System.Posix.Files (createNamedPipe)
import System.Posix.Process (getProcessID)
import System.Timeout (timeout)

import Cmedit.App (previewEnvFor)
import Cmedit.Caps (TermCaps(..), defaultCaps)
import Cmedit.ConfigFile (defaultConfig)
import Cmedit.DirOverlay (DirDrv(..), newDirDrv, dirOverlay, dirThumbWants, dirThumbArrived, qlArrived, qlCached, qlFirstId, qlSession, maxThumbCacheEntries)
import Cmedit.DirView (DirEntry(..))
import qualified Cmedit.DirView as DV
import Cmedit.Editor
import Cmedit.EditorState (CtxMenu(..), CtxEntry(..), CtxAction(..), Hint(..), hintItems)
import Cmedit.Menu (MenuAction(..))
import qualified Data.Map.Strict as M
import Cmedit.Epub (epubCoverHref, firstImageHref)
import Cmedit.FineFont (renderMiniPage, miniPageRows)
import qualified Cmedit.FontProvider as FP
import Cmedit.Gfx (KittyPayload(..))
import Cmedit.Icons (IconKind(..))
import Cmedit.ImageEncode (encodePng)
import Cmedit.Preview
import Cmedit.QuickLook
import Cmedit.Render (Screen(..), renderEditor)
import Cmedit.Thumb (Thumb(..))
import Cmedit.Types
import Cmedit.TextBuffer (LoadResult(..), emptyLoadResult, fromText)

quickLookSpec :: (String -> Bool -> IO ()) -> IO ()
quickLookSpec check = do
  kindTests check
  modelTests check
  geometryTests check
  textTests check
  hubTests check
  renderTests check
  overlayTests check
  lookupTests check
  loaderTests check
  detailsTests check

------------------------------------------------------------------------------
-- Fixtures

listing :: [(FilePath, Bool, Maybe Integer)]
listing =
  [ ("/w/proj/src", True, Nothing)
  , ("/w/proj/README.md", False, Just 120)
  , ("/w/proj/main.hs", False, Just 4000)
  , ("/w/proj/photo.JPG", False, Just 900000)
  , ("/w/proj/paper.pdf", False, Just 50000)
  ]

-- (a terminal that answered the kitty keyboard query, so Ctrl+1 and Ctrl+2
-- arrive and their hints and menu labels show)
gfxEd :: Editor
gfxEd = (setCellPx (10, 20) (setGfxCaps True False False (newEditor (40, 120) defaultConfig))) { edKittyKeys = True }

withView :: Editor
withView =
  let (ed1, _) = openFolderView "/w/proj" gfxEd
  in dirViewLoaded "/w/proj" listing ed1

pressE :: Key -> Editor -> Editor
pressE k = fst . update k

presses :: [Key] -> Editor -> Editor
presses ks ed = foldl (flip pressE) ed ks

selName :: Editor -> Maybe String
selName ed = edDirView ed >>= DV.dvSelected >>= Just . T.unpack . deName

qlName :: Editor -> Maybe String
qlName ed = fmap (T.unpack . deName . qlEntry . fst) (activeQuickLook ed)

-- Select a tile by name with the arrows (the listing is short).
selectByName :: String -> Editor -> Editor
selectByName n ed0 = go (60 :: Int) (presses [KHome noMods] ed0)
  where go 0 ed = ed
        go k ed | selName ed == Just n = ed
                | otherwise = go (k - 1) (pressE (KArrow DRight noMods) ed)

space :: Key
space = KChar ' '

click :: MouseButton -> (Int, Int) -> MouseEvent
click b (r, c) = MouseEvent b c r True False noMods 1 Nothing

entry :: FilePath -> Bool -> Maybe Integer -> IconKind -> DirEntry
entry p d s k = DirEntry (T.pack (reverse (takeWhile (/= '/') (reverse p)))) p d False s k (T.pack p) Nothing 0

------------------------------------------------------------------------------
-- Kinds

kindTests :: (String -> Bool -> IO ()) -> IO ()
kindTests check = do
  check "ql kind: pictures (any case, SVG too)"
    (all (\p -> qlKindFor p False IkImage == QKImage) ["a.png", "b.JPG", "c.webp", "d.jxl", "e.svg", "f.gif"])
  check "ql kind: documents by extension"
    (qlKindFor "a.pdf" False IkPdf == QKPdf && qlKindFor "a.docx" False IkDocument == QKDocx
     && qlKindFor "a.epub" False IkFile == QKBook && qlKindFor "a.odt" False IkDocument == QKDoc
     && qlKindFor "a.xlsx" False IkSpreadsheet == QKSheet && qlKindFor "a.odp" False IkFile == QKPackage)
  check "ql kind: text and code, and unknown names go to the bytes"
    (qlKindFor "a.hs" False IkHaskell == QKText && qlKindFor "notes" False IkFile == QKText
     && qlKindFor "a.txt" False IkText == QKText)
  check "ql kind: folders whatever their name; archives are other"
    (qlKindFor "x.pdf" True IkFolder == QKFolder && qlKindFor "a.zip" False IkArchive == QKOther)

------------------------------------------------------------------------------
-- The model

want0 :: QLWant
want0 = QLWant "/w/a.pdf" QKPdf IkPdf (Just 10) 1 1 (800, 600) (80, 30) (10, 20)

modelTests :: (String -> Bool -> IO ()) -> IO ()
modelTests check = do
  let e = entry "/w/a.pdf" False (Just 10) IkPdf
      ql = newQuickLook 1 "/w" e 1
      res w pages = QLResult w (QBPicture 400 500) ["1 page"] Nothing (Just 10) pages
      ql1 = qlLanded (Just want0) (res want0 (Just 3)) ql
  check "ql model: an answer for the current request lands"
    (isJust (qlResult ql1) && qlPagesKnown ql1 == Just 3)
  check "ql model: an answer for another request is dropped"
    (isNothing (qlResult (qlLanded (Just want0 { qwGen = 0 }) (res want0 Nothing) ql))
     && isNothing (qlResult (qlLanded Nothing (res want0 Nothing) ql)))
  check "ql model: pages turn within what the answer reported"
    (fmap qlPage (qlTurnPage 1 ql1) == Just 2
     && (fmap qlPage (qlTurnPage 5 ql1) == Just 3)
     && isNothing (qlTurnPage (-1) ql1)
     && isNothing (qlTurnPage 1 ql))
  check "ql model: shown only for the same file, generation and page, and while it fits"
    (isJust (qlShown (Just want0) ql1)
     && isNothing (qlShown (Just want0 { qwPage = 2 }) ql1)
     && isNothing (qlShown (Just want0 { qwBoxPx = (300, 600) }) ql1)
     && isJust (qlShown (Just want0 { qwBoxPx = (1000, 900) }) ql1))
  let e2 = entry "/w/b.png" False (Just 5) IkImage
      ql2 = qlRetarget e2 (ql1 { qlPage = 3 })
  check "ql model: retargeting starts from page 1 and keeps the session"
    (qlEntry ql2 == e2 && qlPage ql2 == 1 && qlGen ql2 == 1 && isNothing (qlPagesKnown ql2))
  check "ql model: the cache key leaves out the kind and the icon"
    (qlCacheKey want0 == qlCacheKey want0 { qwKind = QKOther, qwIkind = IkFile }
     && qlCacheKey want0 /= qlCacheKey want0 { qwGen = 2 })

------------------------------------------------------------------------------
-- Geometry

geometryTests :: (String -> Bool -> IO ()) -> IO ()
geometryTests check = do
  let g = qlGeom 2 (1, 0, 100, 30)
      (br, bc, bw, bh) = qgBody g
  check "ql geometry: the panel is every row under the header, a title and a footer around the body"
    (qgRow g == 3 && qgH g == 28 && br == 4 && bh == 26 && bc == 1 && bw == 98)
  check "ql geometry: the body in pixels, clamped per side and in all"
    (qlBodyPx g (10, 20) == (980, 520)
     && let (w, h) = qlBodyPx (qlGeom 0 (0, 0, 1000, 400)) (20, 40) in w <= maxQLBoxSide && h <= maxQLBoxSide && w * h <= maxQLBoxPixels)
  let rect@(rr, rc, rw, rh) = qlPicRect g (10, 20) (400, 260)
  check "ql geometry: a picture's cells are centred in the body"
    (rect == (br + (bh - 13) `div` 2, bc + (bw - 40) `div` 2, 40, 13)
     && rr >= br && rc >= bc && rr + rh <= br + bh && rc + rw <= bc + bw)
  check "ql geometry: an oversized picture never leaves the body"
    (let (r2, c2, w2, h2) = qlPicRect g (10, 20) (99999, 99999)
     in r2 >= br && c2 >= bc && w2 <= bw && h2 <= bh)
  check "ql geometry: a degenerate area is empty, not negative"
    (let g0 = qlGeom 2 (0, 0, 1, 1); (_, _, w0, h0) = qgBody g0 in w0 == 0 && h0 == 0 && qgH g0 == 0)
  check "ql geometry: a card's icon leaves room for its lines"
    (qlCardIconPxFor (98, 26) (10, 20) 4 == 192 && qlCardIconPxFor (98, 6) (10, 20) 4 == 20
     && qlCardIconPxFor (98, 3) (10, 20) 4 == 0)
  let (icon, ls) = qlCardLayout g (10, 20) (192, 192) ["Folder", "3 folders"]
  check "ql geometry: a card's lines sit under its icon, centred"
    (case (icon, ls) of
       ((ir, _, _, ih), (l1, c1, t1) : _) -> l1 == ir + ih + 1 && t1 == "Folder" && c1 > bc
       _ -> False)

------------------------------------------------------------------------------
-- Text

textTests :: (String -> Bool -> IO ()) -> IO ()
textTests check = do
  let e = entry "/w/p.jpg" False (Just 2048) IkImage
      r = QLResult want0 (QBPicture 1 1) ["JPEG \x00b7 4000 \x00d7 3000"] (Just "2026-01-02 03:04") (Just 2048) Nothing
  check "ql header: name, then size, date and facts once known"
    (qlHeader e QKImage (Just r) == ("p.jpg", "2.0 KB \x00b7 2026-01-02 03:04 \x00b7 JPEG \x00b7 4000 \x00d7 3000"))
  check "ql header: before the answer, the listed size and the kind"
    (snd (qlHeader e QKImage Nothing) == "2.0 KB \x00b7 Image")
  check "ql header: a folder has no size"
    (snd (qlHeader (entry "/w/src" True Nothing IkFolder) QKFolder Nothing) == "Folder")
  check "ql footer: position, paging only with pages, the keys"
    (let (l, rr) = qlFooter False 2 9 QKPdf (Just 4) 2
         (_, r1) = qlFooter False 0 1 QKText Nothing 1
     in l == "3 of 9" && "page 2 of 4" `T.isInfixOf` rr && "Space Close" `T.isInfixOf` rr
        && not ("PgUp" `T.isInfixOf` r1))
  -- plan 0049, 4a with 4b: the listing's date until the answer lands; the
  -- details list names the up and down arrows
  check "ql header: before the answer, the listing's date in the status bar's format"
    (let e' = e { deMtime = Just (UTCTime (fromGregorian 2026 1 2) 11040), deTzMin = 60 }
     in snd (qlHeader e' QKImage Nothing) == "2.0 KB \x00b7 2026-01-02 04:04 \x00b7 Image"
        && snd (qlHeader e' QKImage (Just r)) == "2.0 KB \x00b7 2026-01-02 03:04 \x00b7 JPEG \x00b7 4000 \x00d7 3000")
  check "ql footer: the grid names left/right, the details list up/down"
    (let (_, g) = qlFooter False 0 3 QKText Nothing 1
         (_, d) = qlFooter True 0 3 QKText Nothing 1
     in "\x2190\x2192 Previous/Next" `T.isInfixOf` g && "\x2191\x2193 Previous/Next" `T.isInfixOf` d)
  check "ql text: a NUL means binary"
    (isNothing (textPreviewLines 10 "ab\0cd"))
  check "ql text: BOM and CR go, controls show as U+FFFD, tabs stay, lines are capped"
    (textPreviewLines 2 "\xef\xbb\xbfone\r\n\ttwo\x1b\nthree" == Just ["one", "\ttwo\xfffd"])
  check "ql text: invalid UTF-8 is U+FFFD, and a long line is cut"
    (textPreviewLines 1 "a\xffz" == Just ["a\xfffdz"]
     && fmap (map T.length) (textPreviewLines 1 (BC.replicate 5000 'x')) == Just [maxQLLineChars])
  check "ql wrap: words kept whole, long words cut, blank paragraphs kept"
    (wrapPreview 10 20 ["one two three four", "", T.replicate 25 "x"]
       == ["one two", "three four", "", T.replicate 10 "x", T.replicate 10 "x", T.replicate 5 "x"])
  check "ql wrap: wide characters count two cells"
    (all (\l -> T.length l <= 3) (wrapPreview 6 10 ["\x4e2d\x6587\x5b57\x7b26\x4e32"]))
  check "ql wrap: at most n lines"
    (length (wrapPreview 5 3 (replicate 10 "a b c d e f")) == 3)
  check "ql sizes: bytes, KB, MB, GB"
    (map fmtBytes [12, 1536, 5 * 1024 * 1024, 3 * 1024 * 1024 * 1024] == ["12 B", "1.5 KB", "5.0 MB", "3.0 GB"])
  check "preview: a table's columns are aligned and cut"
    (tableLines 30 [["a", "bbb"], ["cc", "d"]] == ["a   bbb", "cc  d"]
     && tableLines 4 [["abcdef", "x"]] == ["abcd"])
  check "preview: hard wrap cuts by cells"
    (hardWrap 4 "abcdefghij" == ["abcd", "efgh", "ij"] && hardWrap 4 "" == [""])
  check "mini page: first rows, tabs as spaces, 80 characters, nothing for binary or blank"
    (miniPageLines "a\tb\nc" == Just ["a    b", "c"]
     && fmap length (miniPageLines (BC.unlines (replicate 50 "line"))) == Just miniPageRows
     && fmap (map length) (miniPageLines (BC.replicate 300 'y')) == Just [80]
     && isNothing (miniPageLines "x\0y") && isNothing (miniPageLines "  \n\t\n"))
  check "mini page: drawn at exactly the box, or not at all when tiny"
    (fmap BS.length (renderMiniPage 96 128 ["hello", "world"]) == Just (96 * 128 * 4)
     && isNothing (renderMiniPage 4 4 ["x"]))

------------------------------------------------------------------------------
-- The hub

hubTests :: (String -> Bool -> IO ()) -> IO ()
hubTests check = do
  let onMain = selectByName "main.hs" withView
      ql1 = pressE space onMain
  check "ql hub: Space on a tile opens Quick Look on it"
    (qlName ql1 == Just "main.hs" && isJust (quickLookWant ql1))
  check "ql hub: the request carries the body's cells and pixels"
    (case quickLookWant ql1 of
       Just w -> let (_, _, bw, bh) = qgBody (quickLookGeom ql1)
                 in qwCells w == (bw, bh) && qwBoxPx w == (bw * 10, bh * 20) && qwKind w == QKText && qwPage w == 1
       Nothing -> False)
  check "ql hub: Space again closes it"
    (isNothing (activeQuickLook (pressE space ql1)) && selName (pressE space ql1) == Just "main.hs")
  check "ql hub: Esc closes it"
    (isNothing (activeQuickLook (pressE KEsc ql1)))
  let stepped = pressE (KArrow DRight noMods) ql1
  check "ql hub: the arrows step the selection and the preview follows"
    (selName stepped == qlName stepped && qlName stepped /= Just "main.hs" && isJust (qlName stepped))
  check "ql hub: the wheel steps too"
    (let w = pressE (KMouse (click MBWheelDown (20, 20))) ql1
     in isJust (qlName w) && qlName w == selName w && qlName w /= Just "main.hs")
  check "ql hub: each Space starts a new session"
    (let again = presses [space, space] ql1
     in fmap (qlGen . fst) (activeQuickLook again) > fmap (qlGen . fst) (activeQuickLook ql1))
  -- F10 (and an Alt+letter menu key) opens the menus over the panel,
  -- which stays (review of section 4); Esc from the menu leaves it showing.
  let f10 = pressE (KFn 10 noMods) ql1
  check "ql hub: F10 opens the menu bar and keeps Quick Look"
    (edFocus f10 == FMenu && isJust (activeQuickLook f10) && qlName f10 == Just "main.hs")
  check "ql hub: closing the menu again finds the panel still up"
    (let back = pressE KEsc f10 in edFocus back == FEdit && isJust (activeQuickLook back))
  check "ql hub: an Alt+letter menu key keeps it too"
    (let m = pressE (KAltChar 'f') ql1 in edFocus m == FMenu && isJust (activeQuickLook m))
  check "ql hub: Shift+F10 (the context menu) still closes it"
    (isNothing (activeQuickLook (pressE (KFn 10 (noMods { modShift = True })) ql1)))
  -- Any change of the active document closes it, driver-side installs
  -- included, so it never comes back with its folder view.
  let loaded = setLoadedNew "/w/other.txt" (emptyLoadResult { lrBuffer = fromText "x" }) ql1
      back = switchToFile 0 loaded
  check "ql hub: a document installed by the driver closes Quick Look"
    (isNothing (edQuickLook loaded))
  check "ql hub: switching back to the folder view does not bring it back"
    (isJust (edDirView back) && isNothing (edQuickLook back) && isNothing (activeQuickLook back))
  check "ql hub: switching documents closes it"
    (let nw = fst (runAction MANew ql1) in isNothing (edQuickLook nw)
       && isNothing (edQuickLook (switchToFile 0 (switchToFile 1 (pressE space (switchToFile 0 nw))))))
  -- Esc order: Quick Look before the marks.
  let marked = pressE (KArrow DRight (noMods { modShift = True })) onMain
      marks ed = maybe S.empty dvMarks (edDirView ed)
      qlm = pressE space marked
      esc1 = pressE KEsc qlm
      esc2 = pressE KEsc esc1
  check "ql hub: with marks, Esc closes Quick Look first and keeps the marks"
    (S.size (marks marked) == 2 && isJust (activeQuickLook qlm)
     && isNothing (activeQuickLook esc1) && marks esc1 == marks marked
     && S.null (marks esc2))
  -- Enter opens and closes.
  let (entered, effs) = update KEnter ql1
  check "ql hub: Enter opens the file and closes Quick Look"
    (isNothing (edQuickLook entered) && not (null effs))
  -- Mouse: outside closes, the close button closes, inside does nothing.
  let g = quickLookGeom ql1
      (br, bc, _, _) = qgBody g
  check "ql hub: a click outside the panel closes it"
    (isNothing (activeQuickLook (pressE (KMouse (click MBLeft (qgRow g - 1, 5))) ql1)))
  check "ql hub: the close button closes it"
    (isNothing (activeQuickLook (pressE (KMouse (click MBLeft (qgRow g, qlCloseCol g + 1))) ql1)))
  check "ql hub: a click in the body keeps it, and the grid under it is untouched"
    (let k = pressE (KMouse (click MBLeft (br + 2, bc + 2))) ql1
     in isJust (activeQuickLook k) && selName k == Just "main.hs")
  check "ql hub: a double click in it opens the file"
    (let me = (click MBLeft (br + 2, bc + 2)) { meClicks = 2 }
         (k, es) = update (KMouse me) ql1
     in isNothing (edQuickLook k) && not (null es))
  -- Other keys close it and do what they do.
  check "ql hub: another key closes it and reaches the grid"
    (isNothing (activeQuickLook (pressE (KFn 5 noMods) ql1)))
  -- PgUp/PgDn page once the answer reports pages.
  let onPdf = pressE space (selectByName "paper.pdf" withView)
      wPdf = maybe (error "no request") id (quickLookWant onPdf)
      landed = quickLookLanded (QLResult wPdf (QBPicture 100 100) [] Nothing Nothing (Just 3)) onPdf
      pg2 = pressE (KPageDown noMods) landed
  check "ql hub: PgDn turns a PDF's page, and the request follows"
    (fmap qwPage (quickLookWant pg2) == Just 2 && isJust (activeQuickLook pg2)
     && fmap qwPage (quickLookWant (presses [KPageDown noMods, KPageDown noMods, KPageDown noMods] landed)) == Just 3)
  check "ql hub: a landed answer shows; a stale one does not"
    (isJust (quickLookShown landed)
     && isNothing (quickLookShown (quickLookLanded (QLResult wPdf { qwGen = 99 } (QBPicture 1 1) [] Nothing Nothing Nothing) onPdf)))
  -- The context menu and the hint bar.
  let dv = maybe (error "view") id (edDirView onMain)
      gr = dirGrid onMain dv
      (tr, tc, _, _) = maybe (0, 0, 0, 0) id (DV.tileRect gr 0 (DV.dvSel dv))
      ctx = pressE (KMouse (click MBRight (tr + 1, tc + 2))) onMain
      labels = maybe [] (\cm -> [ (l, a) | CtxItem l _ a <- cxEntries cm ]) (edCtxMenu ctx)
  check "ql hub: the tile's context menu offers Quick Look"
    (("Quick Look", CxQuickLook) `elem` labels)
  check "ql hub: choosing it opens Quick Look on the tile"
    (case edCtxMenu ctx of
       Just cm -> case [ i | (i, CtxItem _ _ CxQuickLook) <- zip [0 :: Int ..] (cxEntries cm) ] of
         (i : _) -> qlName (pressE KEnter ctx { edCtxMenu = Just cm { cxSel = i } }) == Just "main.hs"
         [] -> False
       Nothing -> False)
  let hints = hintItems ql1
  check "ql hub: the hint bar's buttons press Quick Look's keys"
    (any (\h -> hintPress h == Just space && hintLabel h == "Close") hints
     && any (\h -> hintPress h == Just KEnter) hints
     && not (any (\h -> hintPress h == Just (KPageDown noMods)) hints))
  check "ql hub: the grid's hints offer Quick Look"
    (any (\h -> hintPress h == Just space) (hintItems onMain))
  check "ql hub: paging hints once there are pages"
    (any (\h -> hintPress h == Just (KPageDown noMods)) (hintItems landed))
  check "ql hub: Space on .. previews the parent folder"
    (let e1 = pressE space (presses [KHome noMods] withView)
     in fmap (qwKind) (quickLookWant e1) == Just QKFolder)
  check "ql hub: opening the path field closes it"
    (isNothing (activeQuickLook (pressE (KCtrlChar 'l') ql1)))

------------------------------------------------------------------------------
-- The renderer

renderTests :: (String -> Bool -> IO ()) -> IO ()
renderTests check = do
  let ql1 = pressE space (selectByName "main.hs" withView)
      g = quickLookGeom ql1
      (br, bc, _, _) = qgBody g
      cols = snd (edSize ql1)
      rowText ed r = [ cellChar (scrCells (renderEditor ed) A.! (r * cols + c)) | c <- [0 .. cols - 1] ]
  check "ql render: the title bar names the file and has a close button"
    ("main.hs" `isInfixOf` rowText ql1 (qgRow g) && "[\x00d7]" `isInfixOf` rowText ql1 (qgRow g))
  check "ql render: Loading\x2026 until the answer"
    (any (\r -> "Loading" `isInfixOf` rowText ql1 r) [br .. br + 20])
  check "ql render: the footer has the keys"
    ("Space Close" `isInfixOf` rowText ql1 (qgRow g + qgH g - 1))
  let w = maybe (error "no request") id (quickLookWant ql1)
      txt = quickLookLanded (QLResult w (QBText [QLLine "module Main where" [], QLLine "\x4e2d\x6587 wide" []]) [] Nothing (Just 4000) Nothing) ql1
  check "ql render: text lines from the body's top left"
    ("module Main where" `isInfixOf` rowText txt br && take 2 (drop bc (rowText txt (br + 1))) == "\x4e2d\0")
  let err = quickLookLanded (QLResult w (QBError "Cannot preview: broken") [] Nothing Nothing Nothing) ql1
  check "ql render: an error says why"
    (any (\r -> "Cannot preview" `isInfixOf` rowText err r) [br .. br + 30])
  let pic = quickLookLanded (QLResult w (QBPicture 300 200) [] Nothing Nothing Nothing) ql1
  check "ql render: a picture's cells are blank on a pixel terminal"
    (case quickLookPixels pic of
       Just ((r, c, wc, hc), _, _) -> all (\rr -> all (== ' ') (take wc (drop c (rowText pic rr)))) [r .. r + hc - 1]
       Nothing -> False)
  let noGfx = setGfxCaps False False False pic
  check "ql render: without pixels the picture is named in cells"
    (isNothing (quickLookPixels noGfx) && any (\r -> "picture" `isInfixOf` rowText noGfx r) [br .. br + 30])
  check "ql render: the tiles under the panel are occluded"
    (let dv = maybe (error "v") id (edDirView ql1)
         gr = dirGrid ql1 dv
     in all (\(_, _, box) -> not (dirTilePixels ql1 box)) (DV.visibleTiles gr dv))

------------------------------------------------------------------------------
-- The driver's overlay

overlayTests :: (String -> Bool -> IO ()) -> IO ()
overlayTests check = do
  let ql1 = pressE space (selectByName "photo.JPG" withView)
      w = maybe (error "no request") id (quickLookWant ql1)
      r = QLResult w (QBPicture 40 20) [] Nothing Nothing Nothing
      pic = quickLookLanded r ql1
      px = BS.replicate (40 * 20 * 4) 200
      kit = defaultCaps { tcKittyGfx = True }
      six = defaultCaps { tcSixel = True }
      enc _ _ _ = pure (KpRaw BS.empty)
      out = maybe "" (BC.unpack . BL.toStrict . B.toLazyByteString)
  dd <- newDirDrv
  qlArrived dd w r (Just px)
  hit <- qlCached dd w
  check "ql overlay: an answer is cached under its request"
    (fmap fst hit == Just r)
  (o1, _) <- dirOverlay dd kit pic False (const False) enc
  k1 <- readIORef (ddQLKitty dd)
  let iid = maybe (-1) snd k1
  check "ql overlay: kitty uploads and places the picture once"
    (isJust k1 && iid >= qlFirstId && ("i=" ++ show iid) `isInfixOf` out o1)
  (o2, _) <- dirOverlay dd kit pic False (const False) enc
  check "ql overlay: an unchanged frame sends nothing for it"
    (not (("i=" ++ show iid) `isInfixOf` out o2))
  let closed = pressE KEsc pic
  (o3, _) <- dirOverlay dd kit closed False (const False) enc
  k3 <- readIORef (ddQLKitty dd)
  check "ql overlay: closing frees the kitty image (no stray pixels)"
    (("a=d,d=I,q=2,i=" ++ show iid) `isInfixOf` out o3 && isNothing k3)
  -- Enter opens the file: the view goes, the image is freed all the same.
  dd2 <- newDirDrv
  qlArrived dd2 w r (Just px)
  _ <- dirOverlay dd2 kit pic False (const False) enc
  k4 <- readIORef (ddQLKitty dd2)
  let (opened, _) = update KEnter pic
      offView = opened { edDirView = Nothing }
  (o5, _) <- dirOverlay dd2 kit offView False (const False) enc
  check "ql overlay: leaving the folder view with Quick Look closed frees its image"
    (maybe False (\(_, i) -> ("a=d,d=I,q=2,i=" ++ show i) `isInfixOf` out o5) k4)
  -- Failed thumbnails weigh no bytes: the cache is capped by count too.
  ddf <- newDirDrv
  forM_ [1 .. maxThumbCacheEntries + 50] $ \i ->
    dirThumbArrived ddf ("/x/f" ++ show i, 1, 10, 10) Nothing
  nf <- M.size <$> readIORef (ddThumbs ddf)
  newest <- M.member ("/x/f" ++ show (maxThumbCacheEntries + 50), 1, 10, 10) <$> readIORef (ddThumbs ddf)
  check "thumb cache: failures are evicted by count, the oldest first"
    (nf == maxThumbCacheEntries && newest)
  -- sixel: painted, then its rectangle is damage on close.
  dd3 <- newDirDrv
  qlArrived dd3 w r (Just px)
  (s1, _) <- dirOverlay dd3 six pic False (const False) enc
  sx <- readIORef (ddQLSixel dd3)
  check "ql overlay: sixel paints the picture"
    (isJust sx && "\ESCP" `isInfixOf` out s1)
  (_, dmg) <- dirOverlay dd3 six closed False (const False) enc
  sx2 <- readIORef (ddQLSixel dd3)
  check "ql overlay: closing on sixel returns its cells as damage"
    (maybe False (\(_, rect) -> rect `elem` dmg) sx && isNothing sx2)

------------------------------------------------------------------------------
-- Lookups

lookupTests :: (String -> Bool -> IO ()) -> IO ()
lookupTests check = do
  let opf items metas = TE.encodeUtf8 (T.concat
        [ "<package><metadata>", metas, "</metadata><manifest>", items, "</manifest><spine/></package>" ])
      item i h mt ps = T.concat [ "<item id=\"", i, "\" href=\"", h, "\" media-type=\"", mt, "\"", ps, "/>" ]
  check "epub cover: EPUB 3's cover-image property first"
    (epubCoverHref "OEBPS" (opf (item "a" "img/c.jpg" "image/jpeg" " properties=\"cover-image\""
                                 <> item "cover" "img/other.png" "image/png" "") "")
       == Just "OEBPS/img/c.jpg")
  check "epub cover: EPUB 2's meta name=cover"
    (epubCoverHref "" (opf (item "pic1" "p1.png" "image/png" "" <> item "x" "x.png" "image/png" "")
                           "<meta name=\"cover\" content=\"x\"/>") == Just "x.png")
  check "epub cover: an image whose id or href says cover"
    (epubCoverHref "o" (opf (item "a" "ch1.xhtml" "application/xhtml+xml" "" <> item "b" "Cover.JPG" "" "") "")
       == Just "o/Cover.JPG")
  check "epub cover: a cover page that is not a picture does not count"
    (isNothing (epubCoverHref "" (opf (item "cover" "cover.xhtml" "application/xhtml+xml" "") "")))
  check "epub cover: the first chapter's first local picture"
    (firstImageHref "OEBPS/text/ch1.xhtml"
       "<html><img src=\"data:image/png;base64,xx\"/><img src=\"http://x/y.png\"/><img src=\"../img/a.png\"/></html>"
       == Just "OEBPS/img/a.png"
     && firstImageHref "ch.xhtml" "<svg><image href=\"c.jpg\"/></svg>" == Just "c.jpg"
     && isNothing (firstImageHref "ch.xhtml" "<p>no pictures</p>"))
  check "package thumbnail: ODF's, then OOXML's, any case"
    (packageThumbMember ["content.xml", "Thumbnails/thumbnail.png"] == Just "Thumbnails/thumbnail.png"
     && packageThumbMember ["docProps/thumbnail.jpeg", "word/document.xml"] == Just "docProps/thumbnail.jpeg"
     && packageThumbMember ["docProps/thumbnail.wmf"] == Nothing
     && packageThumbMember ["THUMBNAILS/THUMBNAIL.PNG"] == Just "THUMBNAILS/THUMBNAIL.PNG")
  check "doc thumbnails: which files have one"
    (all docThumbable ["a.pdf", "b.docx", "c.epub", "d.odt", "e.odp", "f.txt", "g.md", "LICENSE"]
     && not (any docThumbable ["a.hs", "b.zip", "c.png"])
     && heavyDocThumb "a.pdf" && heavyDocThumb "a.docx" && not (heavyDocThumb "a.epub"))

------------------------------------------------------------------------------
-- Loaders on small fixtures

le16, le32 :: Int -> BS.ByteString
le16 n = BS.pack [fromIntegral (n .&. 0xff), fromIntegral ((n `shiftR` 8) .&. 0xff)]
le32 n = le16 (n .&. 0xffff) <> le16 ((n `shiftR` 16) .&. 0xffff)

-- A stored-member ZIP, as the archive tests build one.
zipOf :: [(BS.ByteString, BS.ByteString)] -> BS.ByteString
zipOf items =
  let local (nm, dat) =
        BS.concat [ le32 0x04034b50, le16 20, le16 0x800, le16 0, le16 0, le16 0
                  , le32 0, le32 (BS.length dat), le32 (BS.length dat)
                  , le16 (BS.length nm), le16 0, nm, dat ]
      locals = map local items
      offs = scanl (+) 0 (map BS.length locals)
      central (off, (nm, dat)) =
        BS.concat [ le32 0x02014b50, le16 20, le16 20, le16 0x800, le16 0
                  , le16 0, le16 0, le32 0
                  , le32 (BS.length dat), le32 (BS.length dat)
                  , le16 (BS.length nm), le16 0, le16 0, le16 0, le16 0
                  , le32 0, le32 off, nm ]
      cds = map central (zip offs items)
  in BS.concat (locals ++ cds ++
       [ BS.concat [ le32 0x06054b50, le16 0, le16 0
                   , le16 (length items), le16 (length items)
                   , le32 (sum (map BS.length cds))
                   , le32 (sum (map BS.length locals)), le16 0 ] ])

pngOf :: Int -> Int -> BS.ByteString
pngOf w h =
  let px = listArray (0, w * h * 4 - 1) (concat (replicate (w * h) [200, 30, 30, 255])) :: UArray Int Word8
  in either (const BS.empty) id (encodePng w h px)

-- A PDF of n pages, each a filled rectangle (no fonts needed).
pdfOf :: Int -> BS.ByteString
pdfOf n = pdfWith n "1 0 0 rg 100 100 300 500 re f"

-- | @n@ pages, each drawing @body@.
pdfWith :: Int -> String -> BS.ByteString
pdfWith n body = BC.pack (concat
  ([ "%PDF-1.4\n"
   , "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n"
   , "2 0 obj\n<< /Type /Pages /Kids [" ++ unwords [ show (10 + 2 * k) ++ " 0 R" | k <- [0 .. n - 1] ]
     ++ "] /Count " ++ show n ++ " >>\nendobj\n" ]
   ++ concat [ [ show (10 + 2 * k) ++ " 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents "
                 ++ show (11 + 2 * k) ++ " 0 R >>\nendobj\n"
               , show (11 + 2 * k) ++ " 0 obj\n<< /Length " ++ show (length body) ++ " >>\nstream\n" ++ body ++ "\nendstream\nendobj\n" ]
             | k <- [0 .. n - 1] ]
   ++ [ "trailer\n<< /Root 1 0 R >>\n%%EOF\n" ]))

docxOf :: BS.ByteString
docxOf = zipOf
  [ ("[Content_Types].xml", "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"xml\" ContentType=\"application/xml\"/></Types>")
  , ("_rels/.rels", "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>")
  , ("word/_rels/document.xml.rels", "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"></Relationships>")
  , ("word/document.xml", "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>Hello from a Word document.</w:t></w:r></w:p><w:p><w:r><w:t>Second paragraph.</w:t></w:r></w:p></w:body></w:document>")
  ]

epubOf :: Bool -> BS.ByteString
epubOf withCover = zipOf
  ([ ("mimetype", "application/epub+zip")
   , ("META-INF/container.xml", "<container><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>")
   , ("OEBPS/content.opf", BS.concat
       [ "<package><metadata><dc:title xmlns:dc=\"http://purl.org/dc/elements/1.1/\">A Small Book</dc:title></metadata><manifest>"
       , if withCover then "<item id=\"c\" href=\"images/cover.png\" media-type=\"image/png\" properties=\"cover-image\"/>" else ""
       , "<item id=\"ch1\" href=\"text/ch1.xhtml\" media-type=\"application/xhtml+xml\"/>"
       , "<item id=\"p\" href=\"images/in.png\" media-type=\"image/png\"/>"
       , "</manifest><spine><itemref idref=\"ch1\"/></spine></package>" ])
   , ("OEBPS/text/ch1.xhtml", "<html><body><p>Once upon a time.</p><img src=\"../images/in.png\"/></body></html>")
   , ("OEBPS/images/in.png", pngOf 30 60)
   ] ++ [ ("OEBPS/images/cover.png", pngOf 60 90) | withCover ])

odtOf :: BS.ByteString
odtOf = zipOf
  [ ("mimetype", "application/vnd.oasis.opendocument.text")
  , ("META-INF/manifest.xml", "<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\"/>")
  , ("content.xml", "<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\"><office:body><office:text><text:p>An ODF paragraph.</text:p></office:text></office:body></office:document-content>")
  , ("Thumbnails/thumbnail.png", pngOf 50 70)
  ]

loaderTests :: (String -> Bool -> IO ()) -> IO ()
loaderTests check = do
  tmp <- getTemporaryDirectory
  pid <- getProcessID
  let dir = tmp </> ("cmedit-ql-" ++ show pid)
  createDirectoryIfMissing True (dir </> "sub")
  flip finally (removeDirectoryRecursive dir) $ do
    fp <- FP.newFontProvider
    FP.startDiscoveryWith 60000000 fp (pure []) (pure ())
    let env = (previewEnvFor fp) { pePdfFonts = const (pure []) }
        write n b = BS.writeFile (dir </> n) b >> pure (dir </> n)
        bounded act = timeout 20000000 act
    txt <- write "notes.txt" "Dear diary,\n\tToday I wrote a test.\n"
    pdf <- write "two.pdf" (pdfOf 2)
    bad <- write "broken.pdf" "%PDF-1.4 this is not a PDF at all"
    docx <- write "letter.docx" docxOf
    epub <- write "book.epub" (epubOf True)
    epub2 <- write "nocover.epub" (epubOf False)
    odt <- write "report.odt" odtOf
    bin <- write "data.txt" (BS.pack [0, 1, 2, 3, 0, 255])
    _ <- write "sub/a.bin" (BS.replicate 100 7)
    _ <- write "image.png" (pngOf 64 32)
    createDirectoryIfMissing True (dir </> "sub" </> "inner")
    let fifo = dir </> "pipe.txt"
    createNamedPipe fifo 0o600
    let thumb p = bounded (docThumbnail env 96 128 p)
        okThumb r = case r of
          Just (Right t) -> thW t <= 96 && thH t <= 128 && thW t > 0 && BS.length (thRGBA t) == thW t * thH t * 4
          _ -> False
        isLeftR r = case r of Just (Left _) -> True; _ -> False
    tt <- thumb txt
    check "doc thumbnail: a text file's mini page" (okThumb tt)
    tb <- thumb bin
    check "doc thumbnail: a binary .txt keeps its icon" (isLeftR tb)
    tf <- thumb fifo
    check "doc thumbnail: a FIFO is not read (no hang)" (isLeftR tf)
    tp <- thumb pdf
    check "doc thumbnail: a PDF's first page, page-shaped" (okThumb tp && maybe False (either (const False) (\t -> thH t > thW t)) tp)
    tbad <- thumb bad
    check "doc thumbnail: a broken PDF fails soft" (isLeftR tbad)
    td <- thumb docx
    check "doc thumbnail: a Word document's first page" (okThumb td)
    te <- thumb epub
    check "doc thumbnail: an e-book's cover"
      (okThumb te && maybe False (either (const False) (\t -> (thSrcW t, thSrcH t) == (60, 90))) te)
    te2 <- thumb epub2
    check "doc thumbnail: without a cover, the first chapter's picture"
      (okThumb te2 && maybe False (either (const False) (\t -> (thSrcW t, thSrcH t) == (30, 60))) te2)
    to <- thumb odt
    check "doc thumbnail: an ODF package's own thumbnail"
      (okThumb to && maybe False (either (const False) (\t -> (thSrcW t, thSrcH t) == (50, 70))) to)
    trunc <- write "short.epub" (BS.take 40 (epubOf True))
    tt2 <- thumb trunc
    check "doc thumbnail: a truncated archive fails soft" (isLeftR tt2)
    -- Quick Look
    let wantFor p k ik = QLWant p k ik Nothing 1 1 (800, 600) (80, 30) (10, 20)
        load p k ik = bounded (quickLookLoad env (wantFor p k ik))
    lt <- load txt QKText IkText
    check "ql load: a text file's lines"
      (case lt of
         Just (r, Nothing) -> case qrBody r of
           QBText (QLLine l _ : _) -> l == "Dear diary," && qrSize r == Just 35 && isJust (qrMTime r)
           _ -> False
         _ -> False)
    lhs <- write "m.hs" "module Main where\nmain = pure ()\n" >>= \p -> load p QKText IkHaskell
    check "ql load: code is highlighted"
      (case lhs of
         Just (r, _) | QBText (QLLine _ runs : _) <- qrBody r -> not (null runs)
         _ -> False)
    lb <- load bin QKText IkText
    check "ql load: a binary file is a card, not text"
      (case lb of Just (r, _) | QBCard {} <- qrBody r -> True; _ -> False)
    lp <- load pdf QKPdf IkPdf
    check "ql load: a PDF's page as a picture with its page count"
      (case lp of
         Just (r, Just px) | QBPicture w h <- qrBody r -> qrPages r == Just 2 && BS.length px == w * h * 4 && w <= 800 && h <= 600
         _ -> False)
    lp2 <- bounded (quickLookLoad env (wantFor pdf QKPdf IkPdf) { qwPage = 2 })
    check "ql load: page 2"
      (case lp2 of Just (r, Just _) -> qrPages r == Just 2 && qwPage (qrWant r) == 2; _ -> False)
    lbad <- load bad QKPdf IkPdf
    check "ql load: a broken PDF says why"
      (case lbad of Just (r, Nothing) | QBError _ <- qrBody r -> True; _ -> False)
    limg <- load (dir </> "image.png") QKImage IkImage
    check "ql load: a picture, fitted, with its size in the facts"
      (case limg of
         Just (r, Just px) | QBPicture w h <- qrBody r ->
           BS.length px == w * h * 4 && w <= 800 && h <= 600 && any ("64 \x00d7 32" `T.isInfixOf`) (qrFacts r)
         _ -> False)
    lf <- load (dir </> "sub") QKFolder IkFolder
    check "ql load: a folder's summary"
      (case lf of
         Just (r, _) | QBCard _ _ ls <- qrBody r -> any ("1 folder" `T.isInfixOf`) ls && any ("1 file" `T.isInfixOf`) ls
         _ -> False)
    lfifo <- load fifo QKText IkText
    check "ql load: a FIFO is not read (no hang)" (isJust lfifo)
    ld <- load docx QKDocx IkDocument
    check "ql load: a Word document's first page"
      (case ld of Just (r, Just _) | QBPicture {} <- qrBody r -> True; _ -> False)
    lo <- load odt QKDoc IkDocument
    check "ql load: an ODF document's text"
      (case lo of
         Just (r, _) | QBText ls <- qrBody r -> any (\(QLLine l _) -> "An ODF paragraph." `T.isInfixOf` l) ls
         _ -> False)
    le <- load epub QKBook IkFile
    check "ql load: an e-book's cover"
      (case le of Just (r, Just _) | QBPicture {} <- qrBody r -> True; _ -> False)
    lmissing <- load (dir </> "gone.txt") QKText IkText
    check "ql load: a file that went away says so, no exception"
      (case lmissing of Just (r, _) | QBError _ <- qrBody r -> True; _ -> False)
    check "ql load: the error is friendly: no path, no raw exception"
      (case lmissing of
         Just (r, _) | QBError m0 <- qrBody r, let m = T.unpack m0 -> not (dir `isInfixOf` m) && not ("openFile" `isInfixOf` m) && not ("gone.txt" `isInfixOf` m)
         _ -> False)
    fe <- try (BS.readFile (dir </> "missing" </> "x.bin")) :: IO (Either SomeException BS.ByteString)
    check "friendlyIOError: names the trouble, never the path"
      (case fe of
         Left e -> friendlyIOError e == "the file is no longer there" && not (dir `isInfixOf` friendlyIOError e)
         Right _ -> False)
    -- Budgets (review of section 4): a thumbnail, and Quick Look, stop on
    -- a page past their command, token or byte caps and fall back.
    many <- write "many.pdf" (pdfWith 2 (concat (replicate 200000 "0 0 1 1 re f ")))
    tm <- thumb many
    check "pdf limits: a thumbnail of a page past its command cap keeps the icon" (isLeftR tm)
    let tiny = thumbPdfLimits { plCmds = 10 }
    rc <- bounded (pdfPageScene env tiny Nothing many 1)
    check "pdf limits: a page cut short by the cap is too complex, not half a picture"
      (case rc of Just (Left m) -> "too complex" `isInfixOf` m; _ -> False)
    rb <- bounded (pdfPageScene env thumbPdfLimits { plFileBytes = 100 } Nothing pdf 1)
    check "pdf limits: a file over the byte cap is not read" (case rb of Just (Left _) -> True; _ -> False)
    lmany <- load many QKPdf IkPdf
    check "pdf limits: Quick Look of a page past its cap says so"
      (case lmany of Just (r, Nothing) | QBError m <- qrBody r -> "too complex" `T.isInfixOf` m; _ -> False)
    rok <- bounded (pdfPageScene env qlPdfLimits Nothing pdf 1)
    check "pdf limits: an ordinary page is well inside them" (case rok of Just (Right (_, 2)) -> True; _ -> False)
    -- The parsed document is kept for the session, keyed by path, size and
    -- session, and let go for another.
    keep <- newIORef Nothing
    let kenv = env { pePdfKeep = Just keep }
    kp <- write "kept.pdf" (pdfOf 2)
    r1 <- bounded (pdfPageScene kenv qlPdfLimits (Just 7) kp 1)
    k1 <- fmap fst <$> readIORef keep
    check "pdf keep: the session's document is kept"
      (case r1 of Just (Right _) -> k1 == Just (kp, toInteger (BS.length (pdfOf 2)), 7); _ -> False)
    -- the same size, now unreadable: a page turn in the session does not re-read it
    _ <- write "kept.pdf" (BS.replicate (BS.length (pdfOf 2)) 32)
    r2 <- bounded (pdfPageScene kenv qlPdfLimits (Just 7) kp 2)
    check "pdf keep: a page turn in the session uses the parsed document"
      (case r2 of Just (Right (_, 2)) -> True; _ -> False)
    r3 <- bounded (pdfPageScene kenv qlPdfLimits (Just 8) kp 1)
    k3 <- readIORef keep
    check "pdf keep: another session reads the file again (and drops the old one)"
      (case r3 of Just (Left _) -> isNothing k3; _ -> False)
    -- The driver's session upkeep: answers and the document go with the panel.
    dd <- newDirDrv
    let wq g = QLWant pdf QKPdf IkPdf Nothing g 1 (800, 600) (80, 30) (10, 20)
        res g = QLResult (wq g) (QBPicture 4 4) [] Nothing Nothing Nothing
    qlArrived dd (wq 3) (res 3) (Just (BS.replicate 64 1))
    qlArrived dd (wq 4) (res 4) (Just (BS.replicate 64 1))
    _ <- bounded (pdfPageScene env { pePdfKeep = Just (ddQLPdf dd) } qlPdfLimits (Just 4) pdf 1)
    qlSession dd (Just 4)
    c4 <- readIORef (ddQLCache dd)
    p4 <- readIORef (ddQLPdf dd)
    check "ql session: the current session's answers and document stay, earlier ones go"
      (M.size c4 == 1 && isJust p4)
    qlSession dd Nothing
    c0 <- readIORef (ddQLCache dd)
    p0 <- readIORef (ddQLPdf dd)
    check "ql session: closing the panel empties the cache and drops the document"
      (M.null c0 && isNothing p0)

------------------------------------------------------------------------------
-- Quick Look with sorting and the details list (plan 0049, 4a with 4b)

ctrl :: Char -> Key
ctrl = KCtrlChar

-- The listing with dates, as the driver reads it.
datedView :: Editor
datedView =
  let (ed1, _) = openFolderView "/w/proj" gfxEd
      t d = Just (UTCTime (fromGregorian 2026 12 d) 36000)
      items = [ DV.ListItem p d sz (t (fromIntegral (5 + length p `mod` 4))) 0 | (p, d, sz) <- listing ]
  in dirViewListed "/w/proj" (Just (fromGregorian 2026 12 10)) items ed1

detailsTests :: (String -> Bool -> IO ()) -> IO ()
detailsTests check = do
  -- (the order is natural and case-insensitive: .., src, main.hs,
  -- paper.pdf, photo.JPG, README.md)
  let det = pressE (ctrl '2') (selectByName "main.hs" datedView)
      dvOf ed = maybe (error "no view") id (edDirView ed)
      isDet ed = maybe False DV.dvDetails (edDirView ed)
      ql1 = pressE space det
  check "ql details: Ctrl+2, then Space previews the selected row"
    (isDet det && qlName ql1 == Just "main.hs" && isJust (quickLookWant ql1))
  let down = pressE (KArrow DDown noMods) ql1
      up = pressE (KArrow DUp noMods) down
  check "ql details: Down and Up step one row and the preview follows"
    (isJust (activeQuickLook down) && qlName down == selName down
     && fmap dvSel (edDirView down) == fmap ((+ 1) . dvSel) (edDirView ql1)
     && qlName down == Just "paper.pdf" && qlName up == Just "main.hs")
  check "ql details: the panel covers the column headers and every row"
    (let g = quickLookGeom ql1
         gr = dirGrid ql1 (dvOf ql1)
     in qgRow g <= DV.detailsHeaderRow gr
        && all (\(_, _, box) -> not (dirTilePixels ql1 box)) (DV.visibleTiles gr (dvOf ql1)))
  check "ql details: Esc closes it and the rows are pictures again, still a list"
    (let c = pressE KEsc ql1; gr = dirGrid c (dvOf c)
     in isNothing (activeQuickLook c) && isDet c
        && all (\(_, _, box) -> dirTilePixels c box) (DV.visibleTiles gr (dvOf c)))
  check "ql details: a click on a column header under the panel does not sort"
    (let gr = dirGrid ql1 (dvOf ql1)
         hr = DV.detailsHeaderRow gr
         c = pressE (KMouse (click MBLeft (hr, DV.grLeft gr + 30))) ql1
     in fmap dvSortBy (edDirView c) == fmap dvSortBy (edDirView ql1))
  -- Esc order in the list: Quick Look, then the marks.
  let marked = pressE (KArrow DDown (noMods { modShift = True })) det
      qlm = pressE space marked
      e1 = pressE KEsc qlm
  check "ql details: Esc closes Quick Look before the marks"
    (dvMarkCount' marked == 2 && isNothing (activeQuickLook e1) && dvMarkCount' e1 == 2
     && dvMarkCount' (pressE KEsc e1) == 0)
  -- The keys that change the view close the panel and act.
  let g1 = pressE (ctrl '1') ql1
      ql2 = pressE space (selectByName "main.hs" datedView)
      d2 = pressE (ctrl '2') ql2
      sorted = pressE (KAltChar 's') ql2
      rev = pressE (KAltChar 'S') ql2
  check "ql keys: Ctrl+1 closes Quick Look and shows the grid"
    (isNothing (edQuickLook g1) && not (isDet g1))
  check "ql keys: Ctrl+2 closes Quick Look and shows the list"
    (isJust (activeQuickLook ql2) && isNothing (edQuickLook d2) && isDet d2)
  check "ql keys: Alt+S closes Quick Look and sorts, keeping the selection"
    (isNothing (edQuickLook sorted) && fmap dvSortBy (edDirView sorted) /= fmap dvSortBy (edDirView ql2)
     && selName sorted == Just "main.hs")
  check "ql keys: Alt+Shift+S closes Quick Look and reverses"
    (isNothing (edQuickLook rev) && fmap dvSortDesc (edDirView rev) /= fmap dvSortDesc (edDirView ql2)
     && selName rev == Just "main.hs")
  -- A menu acts under the panel; the preview follows the path, not the index.
  let bySize = fst (runAction MAFolderSortSize ql2)
  check "ql menus: sorting from the menu leaves Quick Look on the same file"
    (isJust (activeQuickLook bySize) && qlName bySize == Just "main.hs" && selName bySize == Just "main.hs"
     && fmap dvSel (edDirView bySize) /= fmap dvSel (edDirView ql2)
     && fmap qlGen (fst <$> activeQuickLook bySize) == fmap qlGen (fst <$> activeQuickLook ql2))
  let toList' = fst (runAction MAFolderLayout ql2)
  check "ql menus: the layout from the menu switches under the panel"
    (isDet toList' && qlName toList' == Just "main.hs")
  -- A re-list while it shows (the freshness poll, a finished copy).
  let relisted = dirViewListed "/w/proj" Nothing
                   (DV.ListItem "/w/proj/aaa.txt" False (Just 1) Nothing 0
                    : [ DV.ListItem p d sz Nothing 0 | (p, d, sz) <- listing ]) ql2
      gone = dirViewListed "/w/proj" Nothing
               [ DV.ListItem p d sz Nothing 0 | (p, d, sz) <- listing, p /= "/w/proj/main.hs" ] ql2
  check "ql re-list: a new entry before it keeps the preview on its file"
    (qlName relisted == Just "main.hs" && selName relisted == Just "main.hs"
     && fmap dvSel (edDirView relisted) /= fmap dvSel (edDirView ql2))
  check "ql re-list: when its file has gone the preview follows the selection"
    (isJust (activeQuickLook gone) && qlName gone == selName gone && qlName gone /= Just "main.hs")
  -- Hints.
  let hintsOf ed = [ (hintKey h, hintLabel h) | h <- hintItems ed ]
      shownAt w ed = [ (hintKey h, hintLabel h) | (_, _, h) <- hintLayout w (hintItems ed) ]
  check "ql hints: the details list names Up and Down, the grid Left and Right"
    (("\x2191", "Prev") `elem` hintsOf ql1 && ("\x2193", "Next") `elem` hintsOf ql1
     && ("\x2190", "Prev") `elem` hintsOf ql2 && ("\x2192", "Next") `elem` hintsOf ql2)
  check "ql hints: a 120-cell row shows Space QuickLook with A+S Sort and ^2 Details"
    (all (`elem` shownAt 120 datedView) [("Space", "QuickLook"), ("A+S", "Sort"), ("^2", "Details")]
     && all (`elem` shownAt 120 det) [("Space", "QuickLook"), ("A+S", "Sort"), ("^1", "Grid")])
  check "ql footer: over the list it names the up and down arrows"
    (let cols = snd (edSize ql1); g = quickLookGeom ql1; fr = qgRow g + qgH g - 1
         row = [ cellChar (scrCells (renderEditor ql1) A.! (fr * cols + c)) | c <- [0 .. cols - 1] ]
     in "\x2191\x2193 Previous/Next" `isInfixOf` row)
  -- The status bar is the view's own while it shows (the file's facts).
  check "ql status: the right-hand side is the same with Quick Look open"
    (fst (statusRightInfo ql1) == fst (statusRightInfo det)
     && "2026-12" `isInfixOf` fst (statusRightInfo ql1))
  check "ql header: the listing's date before the answer"
    ("2026-12-" `isInfixOf` T.unpack (snd (qlHeader (qlEntry (maybe (error "ql") fst (activeQuickLook ql1)))
                                                     QKText Nothing)))
  -- Pixels: no thumbnails in the list; switching leaves nothing behind.
  let kit = defaultCaps { tcKittyGfx = True }
      six = defaultCaps { tcSixel = True }
      enc _ _ _ = pure (KpRaw BS.empty)
      out = maybe "" (BC.unpack . BL.toStrict . B.toLazyByteString)
      grid0 = selectByName "README.md" datedView
  dd <- newDirDrv
  wantsG <- dirThumbWants dd grid0
  wantsD <- dirThumbWants dd det
  check "ql pixels: the grid asks for document thumbnails, the list for none"
    (any ((== "/w/proj/paper.pdf") . snd) wantsG && any ((== "/w/proj/README.md") . snd) wantsG && null wantsD)
  forM_ wantsG $ \(k@(_, _, bw, bh), _) -> dirThumbArrived dd k (Just (BS.replicate (bw * bh * 4) 255))
  _ <- dirOverlay dd kit grid0 False (const False) enc
  placed0 <- readIORef (ddPlaced dd)
  kit0 <- readIORef (ddKitty dd)
  (oD, _) <- dirOverlay dd kit det False (const False) enc
  placedD <- readIORef (ddPlaced dd)
  kitD <- readIORef (ddKitty dd)
  let picOf m iid = [ show pic | (pic, (i, _)) <- M.toList m, i == iid ]
  let idsD = [ iid | (iid, _, _) <- M.elems placedD ]
      idsG = [ iid | (iid, _, _) <- M.elems placed0 ]
      stale = [ (slot, iid) | (slot, (iid, _, _)) <- M.toList placed0
                            , maybe True (\(ni, _, _) -> ni /= iid) (M.lookup slot placedD) ]
  check "ql pixels (kitty): the list places only one-row icons"
    (not (M.null placedD) && all (\(_, _, wh) -> wh == (2, 1)) (M.elems placedD) && length idsG > length idsD)
  check "ql pixels (kitty): the grid shows document thumbnails, the list only icons"
    (any (any ("PicThumb" `isInfixOf`) . picOf kit0) idsG
     && all (all ("PicIcon" `isPrefixOf`) . picOf kitD) idsD)
  check "ql pixels (kitty): every grid placement the list does not reuse is deleted"
    (not (null stale) && all (\(slot, iid) -> ("a=d,d=i,q=2,i=" ++ show iid ++ ",p=" ++ show slot) `isInfixOf` out oD) stale)
  -- Quick Look over the list on kitty: the rows are unplaced, the picture placed.
  let wq = maybe (error "no request") id (quickLookWant ql1)
      rq = QLResult wq (QBPicture 40 20) [] Nothing Nothing Nothing
      qlPic = quickLookLanded rq ql1
  qlArrived dd wq rq (Just (BS.replicate (40 * 20 * 4) 200))
  (oQ, _) <- dirOverlay dd kit qlPic False (const False) enc
  placedQ <- readIORef (ddPlaced dd)
  qk <- readIORef (ddQLKitty dd)
  check "ql pixels (kitty): over the list the rows are unplaced and the preview placed"
    (M.null placedQ && isJust qk
     && all (\(slot, (iid, _, _)) -> ("a=d,d=i,q=2,i=" ++ show iid ++ ",p=" ++ show slot) `isInfixOf` out oQ) (M.toList placedD))
  (oC, _) <- dirOverlay dd kit (pressE KEsc qlPic) False (const False) enc
  placedC <- readIORef (ddPlaced dd)
  check "ql pixels (kitty): closing frees the preview and places the one-row icons again"
    (maybe False (\(_, i) -> ("a=d,d=I,q=2,i=" ++ show i) `isInfixOf` out oC) qk
     && M.keys placedC == M.keys placedD && all (\(_, _, wh) -> wh == (2, 1)) (M.elems placedC))
  -- sixel: the grid's boxes are damage when the list replaces them, and
  -- Quick Look's rect when it closes over the list.
  ds <- newDirDrv
  forM_ wantsG $ \(k@(_, _, bw, bh), _) -> dirThumbArrived ds k (Just (BS.replicate (bw * bh * 4) 255))
  _ <- dirOverlay ds six grid0 False (const False) enc
  sixG <- readIORef (ddSixel ds)
  (_, dmgD) <- dirOverlay ds six det False (const False) enc
  sixD <- readIORef (ddSixel ds)
  check "ql pixels (sixel): every grid box is damage when the list comes"
    (not (M.null sixG) && all (\(_, _, b) -> b `elem` dmgD) (M.elems sixG)
     && all (\(_, _, (_, _, w, h)) -> (w, h) == (2, 1)) (M.elems sixD))
  qlArrived ds wq rq (Just (BS.replicate (40 * 20 * 4) 200))
  (_, dmgQ) <- dirOverlay ds six qlPic False (const False) enc
  sq <- readIORef (ddQLSixel ds)
  (_, dmgC) <- dirOverlay ds six (pressE KEsc qlPic) False (const False) enc
  sixC <- readIORef (ddSixel ds)
  check "ql pixels (sixel): over the list the rows go as damage, closing returns the preview's rect"
    (all (\(_, _, b) -> b `elem` dmgQ) (M.elems sixD)
     && maybe False (\(_, r) -> r `elem` dmgC) sq && M.keys sixC == M.keys sixD)
  where
    dvMarkCount' ed = maybe 0 (S.size . dvMarks) (edDirView ed)
