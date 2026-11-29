{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Plan 0043 oracle harness: lay a .docx out with the page view's
-- typesetter and dump what it did, for docxcheck.sh to score against
-- LibreOffice.
--
--   DocLayoutCheck --dump OUT.json [--pages-dir DIR --dpi 96] [--timing] INPUT.docx
--
-- It does what the editor's pagination job will do: read the package
-- (docxPartsToRead, under maxDocParts and maxDocXmlBytes), parseDocx,
-- load a face for every docFaceNeeds key through Cmedit.FontProvider
-- (fontFor over faceRequests, fontForClass for CJK / symbol / math
-- fallbacks) under maxDocFaces, mkLayoutEnv, then unfold layoutPage.
-- The dump is docs/plans/bench/docx/README.md's schema v1 (points, y-down,
-- one entry per line, words split at spaces, word boxes from each face's
-- ascent and descent the way pdftotext reports them). With --pages-dir
-- each page is painted (paintPage) and rasterised (Cmedit.Raster) to
-- page-N.png, flattened on white, named as pdftocairo names them.
--
-- Timings go to stderr: "page 1 ready" (parse + faces + first layoutPage)
-- and the pagination rate over the rest (bars: page 1 <= 250 ms, >= 50
-- pages/s at -O2).
--
-- Build (from the repository root; scratch outside /tmp):
--   ghc -O2 -isrc -iplatform/posix cbits/cmedit_term.c -threaded \
--       -outputdir ~/.cache/cmedit-work/doclayoutcheck-o \
--       docs/plans/bench/docx/DocLayoutCheck.hs -o ~/.cache/cmedit-work/DocLayoutCheck
module Main (main) where

import Control.Exception (SomeException, evaluate, try)
import Control.Monad (foldM, forM, forM_, when)
import Data.Bits (shiftR, xor, (.&.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Builder as BB
import qualified Data.ByteString.Lazy as BL
import Data.Char (isSpace)
import Data.Foldable (toList)
import qualified Data.IntMap.Strict as IM
import Data.IORef
import Data.List (foldl', intercalate, sortOn)
import qualified Data.Map.Strict as M
import Data.Maybe (fromMaybe, isJust)
import qualified Data.Text as T
import Data.Array.Unboxed (UArray, listArray, (!))
import Data.Word (Word32, Word8)
import GHC.Clock (getMonotonicTime)
import Numeric (showFFloat)
import System.Directory (createDirectoryIfMissing)
import System.Environment (getArgs)
import System.Exit (exitFailure)
import System.FilePath ((</>), takeBaseName)
import System.IO
import System.Mem (performMajorGC)
import GHC.Stats (getRTSStats, RTSStats(..), GCDetails(..))

import Cmedit.Deflate (zlibCompress)
import Cmedit.DocLayout
import Cmedit.DocLayoutTypes
import qualified Cmedit.DocModel as DM
import Cmedit.DocModel (Box(..), DocModel, Twip64, ptToTwip64, twip64ToPt)
import Cmedit.DocPaint (pageTextFlow, paintPage)
import Cmedit.DocxParse (Package(..), docxPartsToRead, parseDocx)
import Cmedit.Font (Font, fontAscent, fontBold, fontDescent, fontItalic, fontFamily, glyphForChar)
import Cmedit.FontProvider
import Cmedit.FontSys (FontClass(..), FontRequest(..), symbolFontOf)
import Cmedit.Geom (Affine(..), composeA, identityA, scaleA, translateA)
import Cmedit.Image (Image(..), decodeImage)
import Cmedit.Raster (RenderOpts(..), defaultRenderOpts, renderScene)
import Cmedit.Scene (Scene(..), white)
import Cmedit.TextShape
import qualified Cmedit.Zip as Z

data Opts = Opts
  { oHeap  :: Bool
  , oShift :: Double
  , oDump  :: Maybe FilePath
  , oPages :: Maybe FilePath
  , oDpi   :: Double
  , oIn    :: Maybe FilePath
  , oRss   :: Maybe Int
  }

parseArgs :: [String] -> Opts -> Opts
parseArgs as o = case as of
  ("--dump" : f : r) -> parseArgs r o { oDump = Just f }
  ("--pages-dir" : d : r) -> parseArgs r o { oPages = Just d }
  ("--dpi" : d : r) -> parseArgs r o { oDpi = read d }
  ("--timing" : r) -> parseArgs r o
  ("--heap" : r) -> parseArgs r o { oHeap = True }
  -- --rss-bar MB: fail (exit 1, after everything else) when the peak
  -- resident size once the document is paginated (the layout environment,
  -- every checkpoint and page 1, what the page view holds) is over MB.
  -- Linux only (/proc/self/status VmHWM).
  ("--rss-bar" : m : r) -> parseArgs r o { oRss = Just (read m) }
  -- --shift-px X: render the pages moved X device pixels right (to measure
  -- what a sub-pixel offset alone costs the pixel comparison).
  ("--shift-px" : x : r) -> parseArgs r o { oShift = read x }
  (f : r) -> parseArgs r o { oIn = Just f }
  [] -> o

main :: IO ()
main = do
  hSetBuffering stderr LineBuffering
  args <- getArgs
  let o = parseArgs args (Opts False 0 Nothing Nothing 96 Nothing Nothing)
  path <- maybe (hPutStrLn stderr "usage: DocLayoutCheck --dump OUT.json [--pages-dir DIR --dpi 96] INPUT.docx" >> exitFailure) pure (oIn o)
  t0 <- getMonotonicTime
  bytes <- BS.readFile path
  fp <- newFontProvider
  startFontDiscovery fp (pure ())
  files <- fromMaybe [] <$> providerFiles 60000000 fp
  tFonts <- getMonotonicTime
  (members, readM) <- either (\e -> hPutStrLn stderr ("not a zip: " ++ e) >> exitFailure) pure (openZip bytes)
  t1 <- getMonotonicTime
  let wanted = docxPartsToRead members
  parts <- readParts readM wanted
  let pkg = Package { pkgMembers = members, pkgRead = \n -> M.lookup n parts }
      dm = parseDocx pkg
  _ <- evaluate (DM.forceDocModel dm)
  t2 <- getMonotonicTime
  ft <- buildFaceTable fp files dm
  _ <- evaluate (length (show (M.keys (ftChains ft))))
  t3 <- getMonotonicTime
  let env = mkLayoutEnv ft dm
      ps1 = initialPageStart dm
      (pl1, nx1) = layoutPage env dm ps1
  _ <- evaluate (length (show pl1) `seq` nx1 == nx1)
  t4 <- getMonotonicTime
  let sts = pageStarts env dm
  n <- foldM (\k s -> evaluate (s == s) >> pure (k + 1)) (0 :: Int) sts
  t5 <- getMonotonicTime
  let ms a b = showFFloat (Just 1) ((b - a) * 1000) ""
  hPutStrLn stderr $ concat
    [ takeBaseName path, ": ", show n, " page(s); fonts discovered ", ms t0 tFonts, " ms, zip ", ms tFonts t1
    , " ms, parse ", ms t1 t2, " ms, faces ", ms t2 t3, " ms, page 1 layout ", ms t3 t4
    , " ms; page 1 ready ", ms tFonts t4, " ms (excluding discovery); paginate ", ms t3 t5, " ms = "
    , showFFloat (Just 1) (fromIntegral n / max 1e-9 (t5 - t3)) "", " pages/s" ]
  forM_ (DM.dmNotes dm ++ ftNotes ft) (\s -> hPutStrLn stderr ("  note: " ++ s))
  hwm <- peakRssMB
  rssOK <- case (oRss o, hwm) of
    (Just bar, Just mb) -> do
      hPutStrLn stderr ("  peak RSS after pagination: " ++ show mb ++ " MB  [bar <= " ++ show bar ++ " MB] -> "
                        ++ (if mb <= bar then "PASS" else "FAIL"))
      pure (mb <= bar)
    (Just _, Nothing) -> hPutStrLn stderr "  peak RSS: unavailable (no /proc/self/status)" >> pure True
    (Nothing, Just mb) -> hPutStrLn stderr ("  peak RSS after pagination: " ++ show mb ++ " MB") >> pure True
    _ -> pure True
  let layouts = [ fst (layoutPage env dm s) | s <- sts ]
  forM_ (oDump o) $ \out -> do
    let penv = PaintEnv { peEnv = env, peImage = const Nothing, peSvg = const Nothing, peTotalPages = Just n, peSectPages = const Nothing }
        js = dumpJson (takeBaseName path) ft n (pageTextFlow penv dm) layouts
    BB.writeFile out js
  -- --heap: paint every page, keep the scenes (as the page view keeps its
  -- cache), force them by rasterising, and report the live heap they hold
  -- (run with +RTS -T).
  when (oHeap o) $ do
    _ <- evaluate (length (show layouts))
    performMajorGC
    s0 <- getRTSStats
    let pe0 = PaintEnv { peEnv = env, peImage = const Nothing, peSvg = const Nothing, peTotalPages = Just n, peSectPages = const Nothing }
        scenes = [ fst (paintPage pe0 dm pl) | pl <- layouts ]
    forM_ scenes $ \sc -> do
      let (img, _) = renderScene (defaultRenderOpts 64 80 (scaleA 0.1 0.1)) sc
      _ <- evaluate (imgW img)
      pure ()
    performMajorGC
    s1 <- getRTSStats
    hPutStrLn stderr ("heap: " ++ show (length scenes) ++ " scenes retained, live "
                      ++ show (gcdetails_live_bytes (gc s1) `div` 1024) ++ " KiB (layouts alone "
                      ++ show (gcdetails_live_bytes (gc s0) `div` 1024) ++ " KiB)")
    _ <- evaluate (length (concatMap scCmds scenes))
    pure ()
  forM_ (oPages o) $ \dir -> do
    createDirectoryIfMissing True dir
    let digits = length (show n)
        imgCache = M.fromList [ (k, decodeImage v) | (k, v) <- M.toList parts ]
        media r = case M.lookup (DM.imPart r) imgCache of
          Just (Right i) -> Just i
          _ -> case readM (DM.imPart r) of
                 Just bs -> either (const Nothing) Just (decodeImage bs)
                 Nothing -> Nothing
        total = Just n
    forM_ (zip [1 :: Int ..] layouts) $ \(k, pl) -> do
      let pe = PaintEnv { peEnv = env, peImage = media, peSvg = const Nothing, peTotalPages = total, peSectPages = const Nothing }
          (sc, _) = paintPage pe dm pl
          scale = oDpi o / 72
          w = max 1 (round (twip64ToPt (layW pl) * scale)) :: Int
          h = max 1 (round (twip64ToPt (layH pl) * scale)) :: Int
          opts = (defaultRenderOpts w h (composeA (translateA (oShift o) 0) (scaleA scale scale))) { roBackground = white }
          (img, _) = renderScene opts sc
          name = "page-" ++ (let s = show k in replicate (digits - length s) '0' ++ s) ++ ".png"
      r <- try (BS.writeFile (dir </> name) (encodePng img)) :: IO (Either SomeException ())
      either (\e -> hPutStrLn stderr ("page " ++ show k ++ ": " ++ show e)) pure r
  _ <- pure (oDpi o)
  when (not rssOK) exitFailure

-- The process's peak resident size so far, in MB (Linux).
peakRssMB :: IO (Maybe Int)
peakRssMB = do
  r <- try (readFile "/proc/self/status") :: IO (Either SomeException String)
  pure $ case r of
    Right st -> case [ w | l <- lines st, ("VmHWM:" : w : _) <- [words l] ] of
      (w : _) | [(kb, "")] <- reads w -> Just (kb `div` 1024)
      _ -> Nothing
    Left _ -> Nothing

------------------------------------------------------------------------------
-- The package

openZip :: BS.ByteString -> Either String ([T.Text], T.Text -> Maybe BS.ByteString)
openZip bs = do
  let sz = toInteger (BS.length bs)
      tl = BS.drop (max 0 (BS.length bs - Z.eocdSearchBytes)) bs
  ec <- Z.findEocd tl (sz - toInteger (BS.length tl))
  let cd = BS.take (fromInteger (Z.ecCdSize ec)) (BS.drop (fromInteger (Z.ecCdOff ec)) bs)
  es <- Z.parseCentral (Z.ecPrefix ec) cd
  let rd nm = case Z.findEntry nm es of
        Nothing -> Nothing
        Just e ->
          let off = fromInteger (Z.zeOffset e)
              hdr = BS.take Z.localHeaderBytes (BS.drop off bs)
          in case Z.localDataOffset hdr of
               Left _ -> Nothing
               Right skip ->
                 let raw = BS.take (fromInteger (min Z.maxMemberBytes (if Z.zePacked e > 0 then Z.zePacked e else Z.maxMemberBytes)))
                                   (BS.drop (off + skip) bs)
                 in either (const Nothing) Just (Z.memberBytes e raw)
  pure (map Z.zeName es, rd)

-- Read the parts in order under the package budgets.
readParts :: (T.Text -> Maybe BS.ByteString) -> [T.Text] -> IO (M.Map T.Text BS.ByteString)
readParts rd names = go M.empty 0 (take DM.maxDocParts names)
  where
    go !m !used ns = case ns of
      [] -> pure m
      (n : rest) -> case rd n of
        Nothing -> go m used rest
        Just b | used + BS.length b > DM.maxDocXmlBytes -> pure m
               | otherwise -> go (M.insert n b m) (used + BS.length b) rest

------------------------------------------------------------------------------
-- Faces

-- One face table the way the driver builds one: a face (or substitute) per
-- key, fallbacks by the kinds of character the key sets, a distinct id per
-- (program, synthetic bold, synthetic italic, symbol font), at most
-- maxDocFaces programs.
buildFaceTable :: FontProvider -> [FilePath] -> DocModel -> IO FaceTable
buildFaceTable fp files dm = do
  let needs = docFaceNeeds dm
  idsRef <- newIORef (M.empty :: M.Map (Int, Bool, Bool, Bool) Int)
  facesRef <- newIORef (IM.empty :: IM.IntMap DocFace)
  progs <- newIORef (M.empty :: M.Map Int ())
  notesRef <- newIORef ([] :: [String])
  let faceFor :: FaceKey -> Bool -> (Int, Font) -> IO (Maybe FaceId)
      faceFor k isSub (pk, fnt) = do
        ps <- readIORef progs
        if not (M.member pk ps) && M.size ps >= maxDocFaces
          then modifyIORef' notesRef ("font cap reached" :) >> pure Nothing
          else do
            modifyIORef' progs (M.insert pk ())
            let sb = fkBold k && not (fontBold fnt)
                si = fkItalic k && not (fontItalic fnt)
                sym = if isSub then symbolFontOf (fkFamily k) else Nothing
                ident = (pk, sb, si, isJust sym)
            m <- readIORef idsRef
            case M.lookup ident m of
              Just i -> pure (Just (FaceId i))
              Nothing -> do
                ks <- allocFaceKeys fp 1
                case ks of
                  (i : _) -> do
                    modifyIORef' idsRef (M.insert ident i)
                    modifyIORef' facesRef (IM.insert i DocFace { dfId = FaceId i, dfFont = fnt, dfProgram = pk
                                                               , dfSubstitute = isSub, dfSynthBold = sb, dfSynthItalic = si
                                                               , dfSymbols = sym, dfBytes = 0 })
                    pure (Just (FaceId i))
                  [] -> pure Nothing
      firstJust [] = pure Nothing
      firstJust (a : as) = a >>= maybe (firstJust as) (pure . Just)
      load k = firstJust [ fontFor fp files rq | rq <- faceRequests dm k ]
      fallback k cls = fontForClass fp files cls (faceKeyRequest k)
  chains <- forM needs $ \(k, cn) -> do
    prim <- load k
    pid <- case prim of
      Just f -> faceFor k (not (sameFamily k (snd f))) f
      Nothing -> pure Nothing
    extras <- forM [ (needCJK, ClsCJKSans), (needSymbol, ClsWingdings), (needMath, ClsMath) ] $ \(bit, cls) ->
      if hasNeed cn bit then fallback k cls >>= maybe (pure Nothing) (faceFor k True) else pure Nothing
    pure (k, [ i | Just i <- pid : extras ])
  let dk = runFaceKey (DM.dmDefaultRun dm) DM.SlotAscii
  lr <- forM [ClsSerif, ClsSans] $ \cls -> fontForClass fp files cls (faceKeyRequest dk) >>= maybe (pure Nothing) (faceFor dk True)
  faces <- readIORef facesRef
  notes <- readIORef notesRef
  pure FaceTable { ftFaces = faces, ftChains = M.fromList chains, ftLastResort = [ i | Just i <- lr ]
                 , ftVersion = 1, ftNotes = take 1 notes }
  where
    sameFamily k fnt = T.toLower (T.filter (not . isSpace) (fkFamily k)) == T.toLower (T.filter (not . isSpace) (fontFamily fnt))

------------------------------------------------------------------------------
-- The dump

data W = W { wText :: String, wX0, wX1, wTop, wBot :: Double }

dumpJson :: String -> FaceTable -> Int -> (PageLayout -> [Either (Affine, [Item]) Item]) -> [PageLayout] -> BB.Builder
dumpJson fixture ft total flowOf pls =
  "{\"schema\": 1, \"fixture\": " <> str fixture <> ", \"source\": \"cmedit\", \"pages\": ["
  <> mconcat (sepBy ", " (map page pls)) <> "]}\n"
  where
    page pl =
      let ls = [ l | l <- linesOfFlow (flowOf pl), not (null l) ]
          excl = [ poBox o | ItObject o <- pageItems pl, isExcluded (poObject o) ]
          box b = "[" <> num (twip64ToPt (bxX b)) <> ", " <> num (twip64ToPt (bxY b)) <> ", "
                  <> num (twip64ToPt (bxX b + bxW b)) <> ", " <> num (twip64ToPt (bxY b + bxH b)) <> "]"
      in "{\"page\": " <> BB.intDec (layPage pl) <> ", \"w\": " <> num (twip64ToPt (layW pl))
         <> ", \"h\": " <> num (twip64ToPt (layH pl)) <> ", \"lines\": ["
         <> mconcat (sepBy ", " (map line ls)) <> "], \"exclude\": [" <> mconcat (sepBy ", " (map box excl)) <> "]}"
    -- Objects whose text is drawn by renderers we do not dump (a chart's
    -- labels, an equation's symbols): the comparator leaves out the
    -- reference lines inside them.
    isExcluded o = case o of
      DM.ObjChart _ -> True
      DM.ObjMath _ -> True
      _ -> False
    -- The page's text in reading order, frames and text boxes transformed to
    -- page space: axis-aligned ones join the ordinary line grouping, turned
    -- ones become lines of their own.
    linesOfFlow flow =
      let srcs = concatMap expandE flow
          go [] = []
          go xs@((m, _) : _)
            | axisAligned m = let (as, rest) = span (axisAligned . fst) xs
                              in linesOf [ r | (m', it) <- as, r0 <- asRun it, r <- [mapRun m' r0] ] ++ go rest
            | otherwise = let (as, rest) = break (axisAligned . fst) xs
                          in [ rotLine m' r | (m', it) <- as, r <- asRun it ] ++ go rest
      in go srcs
    expandE e = case e of
      Right it -> expandI identityA it
      Left (m, items) -> concatMap (expandI m) items
    expandI m it = case it of
      ItFrame fr kids ->
        let m' = composeA m (composeA (translateA (twip64ToPt (frX fr)) (twip64ToPt (frY fr))) (turnA (frTurn fr)))
        in concatMap (expandI m') kids
      _ -> [(m, it)]
    turnA t = case t `mod` 4 of
      1 -> Affine 0 1 (-1) 0 0 0
      2 -> Affine (-1) 0 0 (-1) 0 0
      3 -> Affine 0 (-1) 1 0 0 0
      _ -> identityA
    axisAligned (Affine a b c d _ _) = abs b < 1e-9 && abs c < 1e-9 && a > 0 && d > 0
    -- A run moved into page space by an axis-aligned matrix.
    mapRun m@(Affine a _ _ d e f) r
      | m == identityA = r
      | otherwise =
          let tx v = ptToTwip64 (a * twip64ToPt v + e)
              ty v = ptToTwip64 (d * twip64ToPt v + f)
              sc v = ptToTwip64 (a * twip64ToPt v)
          in r { prX = tx (prX r), prBase = ty (prBase r), prTop = ty (prTop r), prBottom = ty (prBottom r)
               , prEm = ptToTwip64 (d * twip64ToPt (prEm r)), prW = sc (prW r)
               , prGlyphs = [ g { lgX = sc (lgX g), lgAdv = sc (lgAdv g) } | g <- prGlyphs r ] }
    -- A turned run: one line, words split at spaces, boxes from the turned corners.
    rotLine m r =
      let ap (Affine a b c d e f) x y = (a * x + c * y + e, b * x + d * y + f)
          gls = [ (c, ap m (twip64ToPt (prX r + lgX g)) (twip64ToPt (prTop r)), ap m (twip64ToPt (prX r + lgX g + lgAdv g)) (twip64ToPt (prBottom r)))
                | g <- prGlyphs r, c <- srcOf r g ]
          ws = filter (not . null) (splitWs gls)
          splitWs xs = case break (\(c, _, _) -> isSpace c) xs of
            (w, []) -> [w]
            (w, _ : rest) -> w : splitWs rest
      in [ W { wText = [ c | (c, _, _) <- w ]
             , wX0 = minimum (concat [ [x0, x1] | (_, (x0, _), (x1, _)) <- w ]), wX1 = maximum (concat [ [x0, x1] | (_, (x0, _), (x1, _)) <- w ])
             , wTop = minimum (concat [ [y0, y1] | (_, (_, y0), (_, y1)) <- w ]), wBot = maximum (concat [ [y0, y1] | (_, (_, y0), (_, y1)) <- w ]) }
         | w <- ws ]
    line ws =
      let top = minimum (map wTop ws); bot = maximum (map wBot ws)
      in "{\"base\": " <> num bot <> ", \"top\": " <> num top <> ", \"bot\": " <> num bot <> ", \"words\": ["
         <> mconcat (sepBy ", " [ "{\"text\": " <> str (wText w) <> ", \"x0\": " <> num (wX0 w) <> ", \"x1\": " <> num (wX1 w)
                                   <> ", \"top\": " <> num (wTop w) <> ", \"bot\": " <> num (wBot w) <> "}" | w <- ws ])
         <> "]}"
    -- Lines in flow order: runs grouped by their line band, in item order,
    -- then cut where pdftotext cuts them: at an empty gap wider than about
    -- an em (a tab). Words split at spaces and at smaller gaps. Leader glyphs
    -- (no source text) count as their character, as they do in a PDF.
    linesOf runs =
      let groups = groupConsec (\a b -> prTop a == prTop b && prBottom a == prBottom b) runs
      in concatMap segments groups
    -- A NUMPAGES field as the run the painter draws for it.
    asRun it = case it of
      ItGlyphs r -> [r]
      ItField f ->
        let txt = DM.formatNumber (pfFmt f) total
            (_, gl) = foldl' (\(x, acc) (gr, g, c) -> (x + sgAdv g, acc ++ [(grFace gr, grEm gr, PlacedGlyph (sgGid g) x (sgAdv g) c)])) (0, [])
                        [ (gr, g, T.singleton ch) | gr <- shapeRun ft (pfProps f) txt, (g, ch) <- zip (grGlyphs gr) (T.unpack (T.drop (grStart gr) txt)) ]
        in case gl of
             ((fid, em, _) : _) -> [ PlacedRun { prFace = fid, prEm = em, prHScale = 100, prColor = pfColor f, prX = pfX f
                                               , prBase = pfBase f, prW = pfW f, prTop = pfTop f, prBottom = pfBottom f
                                               , prGlyphs = [ g | (_, _, g) <- gl ], prDecor = pfDecor f } ]
             [] -> []
      _ -> []
    segments rs =
      let gl = sortOn (\(x, _, _, _, _, _) -> x)
                 [ (twip64ToPt (prX r + lgX g), twip64ToPt (prX r + lgX g + lgAdv g), c, asc r, desc r, twip64ToPt (prEm r))
                 | r <- rs, g <- prGlyphs r, c <- srcOf r g ]
          cut [] = []
          cut (x : xs) = go [x] x xs
            where go acc _ [] = [reverse acc]
                  go acc (_, p1, _, _, _, sz) (y@(y0, _, _, _, _, _) : ys)
                    | y0 - p1 > 1.0 * sz = reverse acc : go [y] y ys
                    | otherwise = go (y : acc) y ys
      in map wordsOf (cut gl)
    srcOf r g
      | not (T.null (lgSrc g)) = T.unpack (lgSrc g)
      | otherwise = case lookupFace ft (prFace r) of
          Just f -> take 1 [ c | c <- ".-_\x00b7", glyphForChar (dfFont f) c == Just (lgGid g) ]
          Nothing -> []
    wordsOf gl =
      let split [] = []
          split xs = let xs' = dropWhile (\(_, _, c, _, _, _) -> isSpace c) xs
                         (w, rest) = brk xs'
                     in if null w then [] else w : split rest
          brk [] = ([], [])
          brk (a : more) = let (w, r) = go [a] a more in (reverse w, r)
            where go acc _ [] = (acc, [])
                  go acc (_, p1, _, _, _, sz) (y@(y0, _, c, _, _, _) : ys)
                    | isSpace c || y0 - p1 > 0.02 * sz = (acc, y : ys)
                    | otherwise = go (y : acc) y ys
      in [ W { wText = [ c | (_, _, c, _, _, _) <- w ], wX0 = minimum [ a | (a, _, _, _, _, _) <- w ]
             , wX1 = maximum [ b | (_, b, _, _, _, _) <- w ]
             , wTop = minimum [ t | (_, _, _, t, _, _) <- w ], wBot = maximum [ d | (_, _, _, _, d, _) <- w ] }
         | w <- split gl ]
    asc r = twip64ToPt (prBase r) - faceAsc r * twip64ToPt (prEm r)
    desc r = twip64ToPt (prBase r) - faceDesc r * twip64ToPt (prEm r)
    faceAsc r = maybe 0.8 (fontAscent . dfFont) (lookupFace ft (prFace r))
    faceDesc r = maybe (-0.2) (fontDescent . dfFont) (lookupFace ft (prFace r))
    num :: Double -> BB.Builder
    num d = BB.string7 (showFFloat (Just 3) d "")
    str s = BB.char7 '"' <> BB.stringUtf8 (concatMap esc s) <> BB.char7 '"'
    esc c = case c of
      '"' -> "\\\""
      '\\' -> "\\\\"
      '\n' -> "\\n"
      _ | c < ' ' -> " "
        | otherwise -> [c]
    sepBy s xs = case xs of
      [] -> []
      (a : rest) -> a : concatMap (\x -> [s, x]) rest

groupConsec :: (a -> a -> Bool) -> [a] -> [[a]]
groupConsec _ [] = []
groupConsec f (x : xs) = go [x] x xs
  where
    go acc _ [] = [reverse acc]
    go acc prev (y : ys)
      | f prev y = go (y : acc) y ys
      | otherwise = reverse acc : go [y] y ys

------------------------------------------------------------------------------
-- PNG

encodePng :: Image -> BS.ByteString
encodePng img =
  let w = imgW img; h = imgH img
      px = imgPix img
      -- flatten on white, RGB, filter 0 per row
      row y = BB.word8 0 <> mconcat [ rgb (y * w + x) | x <- [0 .. w - 1] ]
      rgb i = let a = fromIntegral (px ! (i * 4 + 3)) :: Int
                  ch k = let v = fromIntegral (px ! (i * 4 + k)) :: Int
                         in BB.word8 (fromIntegral ((v * a + 255 * (255 - a) + 127) `div` 255))
              in ch 0 <> ch 1 <> ch 2
      raw = BL.toStrict (BB.toLazyByteString (mconcat [ row y | y <- [0 .. h - 1] ]))
      be32 n = BB.word32BE (fromIntegral n)
      ihdr = BL.toStrict (BB.toLazyByteString (be32 w <> be32 h <> BB.word8 8 <> BB.word8 2 <> BB.word8 0 <> BB.word8 0 <> BB.word8 0))
      chunk ty dat = be32 (BS.length dat) <> BB.byteString ty <> BB.byteString dat <> BB.word32BE (crc (ty <> dat))
  in BL.toStrict (BB.toLazyByteString (BB.byteString (BS.pack [137, 80, 78, 71, 13, 10, 26, 10])
       <> chunk "IHDR" ihdr <> chunk "IDAT" (zlibCompress raw) <> chunk "IEND" BS.empty))

crcTable :: UArray Int Word32
crcTable = listArray (0, 255) [ go (fromIntegral n) (8 :: Int) | n <- [0 .. 255 :: Int] ]
  where go c 0 = c
        go c k = go (if c .&. 1 == 1 then 0xedb88320 `xor` (c `shiftR` 1) else c `shiftR` 1) (k - 1)

crc :: BS.ByteString -> Word32
crc = xor 0xffffffff . BS.foldl' (\c b -> (crcTable ! fromIntegral ((c `xor` fromIntegral b) .&. 0xff)) `xor` (c `shiftR` 8)) 0xffffffff
