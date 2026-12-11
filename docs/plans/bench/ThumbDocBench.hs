-- | Plan 0050, section 4a: time the folder view's document thumbnails and
-- Quick Look loads ("Cmedit.Preview") on real files, through the driver's
-- own environment ('Cmedit.App.previewEnvFor', system fonts discovered as
-- the editor discovers them).
--
--   ThumbDocBench [--box WxH] [--ql WxH] FILE...
--   ThumbDocBench --contended N [PDF...]
--   ThumbDocBench --one thumb|ql FILE
--
-- @--one@ makes one thumbnail (120x96) or one Quick Look load (1800x1000)
-- in a fresh process and prints its time and the process's peak RSS
-- (VmHWM), so each is measured alone.
--
-- @--contended N@ runs, on capability 0, the scan prescale (3044x4050 to
-- 707x1000) and each PDF's first page as the page view draws it (parse,
-- scene, raster at 1200x1700), first alone and then beside N CPU-bound
-- threads pinned to the same capability (jobs are pinned, @-qm@). Run it
-- with @+RTS -N2 -qm@. A loop that gives its timeslice away per row
-- crawls there; one that is preempted by the timer does not.
--
-- Prints one line per file: the thumbnail's time and size (or why there is
-- none), then the Quick Look load's time and body. Each is run twice and
-- the second (warm font cache) time is reported after the first.
--
-- Build (from the repository root; reuses the `make` objects):
--   ghc -O2 -threaded --make -isrc -iplatform/posix -outputdir dist-build \
--     -main-is ThumbDocBench docs/plans/bench/ThumbDocBench.hs \
--     -o ~/.cache/cmedit-work/thumbdocbench <the Makefile's PKGS_POSIX EXTS>
module ThumbDocBench (main) where

import Control.Concurrent (forkIO, forkOn, killThread, threadDelay, newEmptyMVar, putMVar, takeMVar, myThreadId, threadCapability, getNumCapabilities)
import Control.Monad (forM_, forever)
import Data.IORef
import qualified Data.ByteString as BS
import GHC.Clock (getMonotonicTime)
import System.Environment (getArgs)
import Text.Printf (printf)

import Cmedit.App (previewEnvFor)
import Cmedit.FontProvider (newFontProvider, startFontDiscovery, providerFiles)
import Cmedit.Icons (iconKindFor)
import Cmedit.Preview (docThumbable, docThumbnail, quickLookLoad, sceneFitRGBA)
import Control.Exception (evaluate)
import qualified Data.IntMap.Strict as IM
import qualified Cmedit.PdfObj as PO
import qualified Cmedit.PdfRender as PR
import Cmedit.VecView (measureScene)
import Cmedit.Raster (prescaleRGBA)
import Data.Array.Unboxed (UArray, listArray, (!))
import Data.Word (Word8)
import Cmedit.Image (Image(..), decodeImage)
import Cmedit.QuickLook
import Cmedit.Thumb (Thumb(..), thumbnailFile)

main :: IO ()
main = do
  args0 <- getArgs
  case args0 of
    ("--phases" : fs) -> mapM_ phases fs
    ["--prescale"] -> do
      let w = 3044; h = 4050
          px = listArray (0, w * h * 4 - 1) (cycle [10, 200, 30, 255]) :: UArray Int Word8
      _ <- evaluate px
      forM_ [(707, 1000), (67, 96)] $ \(w', h') -> do
        (t, g, r) <- stalled (evaluate (prescaleRGBA w h px w' h') >>= \a -> evaluate (a ! 0))
        printf "prescale to %dx%d: %.0f ms (stall %.0f ms) %d\n" w' h' (t * 1000) (g * 1000) r
    ("--contended" : n : fs) -> contended (read n) fs
    ["--one", what, f] -> one what f
    ("--decode" : fs) -> forM_ fs $ \f -> do
      bs <- BS.readFile f
      (t, g, r) <- stalled (case decodeImage bs of
                              Left e -> pure (Left e)
                              Right im -> evaluate (imgW im) >> pure (Right (imgW im, imgH im)))
      printf "decode %s: %.0f ms (stall %.0f ms)\n" (show r) (t * 1000) (g * 1000)
    _ -> mainWith args0

-- | Where a PDF thumbnail's time goes, and the longest stall of a ticker
-- thread in each phase (a loop with no allocation holds up every thread
-- at the next GC).
phases :: FilePath -> IO ()
phases f = do
  bs <- BS.readFile f
  (ta, ga, r) <- stalled (case PO.openPdfFile PO.maxPdfDecoded bs of
                             Left e -> pure (Left e)
                             Right (file, _) -> do
                               _ <- evaluate (IM.size (PO.pfObjs file))
                               pure (Right file))
  case r of
    Left e -> putStrLn ("open: " ++ e)
    Right file -> do
      (tb, gb, pages) <- stalled (let ps = PO.collectPages file in evaluate (length ps) >> pure ps)
      case pages of
        [] -> putStrLn "no pages"
        (d : _) -> do
          let renv = PR.defaultRenderEnv { PR.reFonts = const Nothing, PR.reAnnotations = True }
          (tc, gc, sc) <- stalled (let (sc, _) = PR.renderPage renv file PO.fuelDefault d in measureScene sc >> pure sc)
          (td, gd, _) <- stalled (evaluate (fmap (\(w, _, _) -> w) (sceneFitRGBA 25000000 sc 67 96)))
          printf "open %.0f ms (stall %.0f)  pages %.0f ms (stall %.0f)  scene %.0f ms (stall %.0f)  raster %.0f ms (stall %.0f)\n"
            (ta * 1000) (ga * 1000) (tb * 1000) (gb * 1000) (tc * 1000) (gc * 1000) (td * 1000) (gd * 1000)

-- | Time the prescale and each PDF's page on capability 0, alone and with
-- @n@ busy threads on the same capability.
contended :: Int -> [FilePath] -> IO ()
contended n fs = do
  let w = 3044; h = 4050
      px = listArray (0, w * h * 4 - 1) (cycle [10, 200, 30, 255]) :: UArray Int Word8
  _ <- evaluate (px ! 0)
  blobs <- mapM BS.readFile fs
  forM_ [0, n] $ \k -> do
    spinners <- mapM (\_ -> forkOn 0 (spin 0)) [1 .. k]
    threadDelay 20000
    -- (the width read from an IORef, so the call is not shared between runs)
    w' <- newIORef (707 :: Int) >>= readIORef
    t <- onCap0 (evaluate (prescaleRGBA w h px w' 1000) >>= \a -> evaluate (a ! 0))
    printf "competitors %d: prescale 3044x4050 to 707x1000: %.0f ms\n" k (t * 1000)
    forM_ (zip fs blobs) $ \(f, bs) -> do
      tp <- onCap0 (pageOf bs)
      printf "competitors %d: %s page (parse, scene, raster 1200x1700): %.0f ms\n" k f (tp * 1000)
    mapM_ killThread spinners
  where
    spin :: Int -> IO ()
    spin i = do
      let go :: Int -> Int -> Int
          go !acc 0 = acc
          go !acc m = go (acc + length (show m)) (m - 1)
      _ <- evaluate (go 0 (2000000 + i `mod` 7))
      spin (i + 1)
    onCap0 act = do
      v <- newEmptyMVar
      _ <- forkOn 0 (timed act >>= putMVar v . fst)
      takeMVar v
    pageOf bs = case PO.openPdfFile PO.maxPdfDecoded bs of
      Left e -> putStrLn ("open: " ++ e)
      Right (file, _) -> case PO.collectPages file of
        [] -> putStrLn "no pages"
        (d : _) -> do
          let renv = PR.defaultRenderEnv { PR.reFonts = const Nothing, PR.reAnnotations = True }
              (sc, _) = PR.renderPage renv file PO.fuelDefault d
          _ <- evaluate (fmap (\(a, _, _) -> a) (sceneFitRGBA 100000000 sc 1200 1700))
          pure ()

-- | The time of an action and the longest gap of a 1 ms ticker thread
-- meanwhile. The ticker runs on another capability when there is one (run
-- with @+RTS -N2@), so a gap is a collection waiting for a loop without a
-- safe point, not the action's own timeslice.
-- | One thumbnail or one Quick Look load, its time and the peak RSS.
one :: String -> FilePath -> IO ()
one what f = do
  fp <- newFontProvider
  startFontDiscovery fp (pure ())
  _ <- providerFiles 30000000 fp
  let env = previewEnvFor fp
  hwm0 <- vmHWM
  (t, desc) <- case what of
    "thumb" -> timed $ do
      r <- if docThumbable f then docThumbnail env 120 96 f else thumbnailFile 120 96 f
      pure $! either ("none: " ++) (\th -> show (thW th) ++ "x" ++ show (thH th)) r
    _ -> timed $ do
      let w = QLWant f (qlKindFor f False (iconKindFor f False)) (iconKindFor f False) Nothing 1 1 (1800, 1000) (180, 50) (10, 20)
      (r, px) <- quickLookLoad env w
      _ <- evaluate (maybe 0 BS.length px)
      pure $! case qrBody r of
        QBPicture a b -> "picture " ++ show a ++ "x" ++ show b
        QBError e -> "error " ++ show e
        QBText ls -> "text " ++ show (length ls)
        QBCard {} -> "card"
  hwm1 <- vmHWM
  printf "%s %s: %.0f ms, %s; VmHWM %s (after fonts %s)\n" what f (t * 1000) desc hwm1 hwm0
  where
    vmHWM = do
      st <- readFile "/proc/self/status"
      let v = concat [ unwords (drop 1 (words l)) | l <- lines st, take 6 l == "VmHWM:" ]
      length v `seq` pure v

stalled :: IO a -> IO (Double, Double, a)
stalled act = do
  gap <- newIORef 0
  last0 <- getMonotonicTime >>= newIORef
  (cap, _) <- myThreadId >>= threadCapability
  n <- getNumCapabilities
  ticker <- forkOn ((cap + 1) `mod` max 1 n) $ forever $ do
    threadDelay 1000
    now <- getMonotonicTime
    prev <- readIORef last0
    writeIORef last0 now
    modifyIORef' gap (max (now - prev))
  (t, x) <- timed act
  killThread ticker
  g <- readIORef gap
  pure (t, g, x)

mainWith :: [String] -> IO ()
mainWith args = do
  let (box, ql, files) = opts (120, 96) (1800, 1000) args
  fp <- newFontProvider
  startFontDiscovery fp (pure ())
  _ <- providerFiles 30000000 fp
  let env = previewEnvFor fp
  forM_ files $ \f -> do
    gap <- newIORef 0
    last0 <- getMonotonicTime >>= newIORef
    ticker <- forkIO $ forever $ do
      threadDelay 1000
      now <- getMonotonicTime
      prev <- readIORef last0
      writeIORef last0 now
      modifyIORef' gap (max (now - prev))
    (t1, r1) <- timed (thumb env box f)
    killThread ticker
    g <- readIORef gap
    printf "%s\tstall\t%.1f ms (longest gap of a 1 ms ticker thread during the thumbnail)\n" f (g * 1000)
    (t2, _) <- timed (thumb env box f)
    case r1 of
      Right th -> printf "%s\tthumb\t%.1f ms\t(warm %.1f ms)\t%dx%d %s\n" f (t1 * 1000) (t2 * 1000) (thW th) (thH th) (thFormat th)
      Left e -> printf "%s\tthumb\t%.1f ms\tnone: %s\n" f (t1 * 1000) e
    let w = QLWant f (qlKindFor f False (iconKindFor f False)) (iconKindFor f False) Nothing 1 1 ql (fst ql `div` 10, snd ql `div` 20) (10, 20)
    (q1, (r, px)) <- timed (quickLookLoad env w)
    (q2, _) <- timed (quickLookLoad env w { qwGen = 2 })
    printf "%s\tquicklook\t%.1f ms\t(warm %.1f ms)\t%s %s\n" f (q1 * 1000) (q2 * 1000) (bodyDesc (qrBody r)) (show (qrFacts r))
    _ <- pure (fmap BS.length px)
    pure ()
  where
    thumb env (bw, bh) f = if docThumbable f then docThumbnail env bw bh f else thumbnailFile bw bh f
    bodyDesc b = case b of
      QBPicture w h -> "picture " ++ show w ++ "x" ++ show h
      QBText ls -> "text " ++ show (length ls) ++ " lines"
      QBCard {} -> "card"
      QBError e -> "error " ++ show e
    opts box ql as = case as of
      ("--box" : v : rest) -> opts (dims v) ql rest
      ("--ql" : v : rest) -> opts box (dims v) rest
      fs -> (box, ql, fs)
    dims v = let (a, b) = break (== 'x') v in (read a, read (drop 1 b))

timed :: IO a -> IO (Double, a)
timed act = do
  t0 <- getMonotonicTime
  x <- act
  t1 <- x `seq` getMonotonicTime
  pure (t1 - t0, x)
