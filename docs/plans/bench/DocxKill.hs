-- Kill test for the DOCX page view's file reads (plan 0043, Fable review #2
-- B2): the layout job's package read ('readDocxModel') and the page job's
-- picture decode ('decodePageImages') are interrupted at N evenly spaced
-- points. A killed read must DIE: it may produce nothing, or (if the kill
-- came after it finished) exactly the undisturbed result, but never a
-- different one. Before the fix, 'readMember', 'readAt' and 'fileMtime'
-- caught ThreadKilled as an ordinary read error, so a cancelled job carried
-- on and returned a partial model, a picture set with "missing" members, or
-- "changed on disk".
--
-- Build (threaded, from the repository root):
--   ghc --make docs/plans/bench/DocxKill.hs -isrc -iplatform/posix cbits/cmedit_term.c \
--     -threaded -O2 -rtsopts -with-rtsopts=-N4 -outputdir dist-kill -o docxkill \
--     -package unix -lrt -XLambdaCase -XOverloadedStrings -XBangPatterns -XTupleSections \
--     -XScopedTypeVariables -XMultiWayIf -XRecordWildCards -XNamedFieldPuns
--   ./docxkill N FILE.docx...
--
-- Exit status: the number of interrupted runs that returned a wrong result.
module Main where

import Control.Concurrent
import Control.Exception
import Control.Monad
import qualified Data.Map.Strict as M
import qualified Data.Sequence as Seq
import qualified Data.Text as T
import GHC.Clock (getMonotonicTimeNSec)
import GHC.Conc (threadStatus, ThreadStatus(..))
import System.Environment (getArgs)
import System.Exit (exitWith, ExitCode(..))

import Cmedit.App (readDocxModel, decodePageImages)
import qualified Cmedit.DocModel as DM
import Cmedit.Image (Image(..))
import Cmedit.TextBuffer (fileMtime)

-- What a model read produced, in a form two runs can compare.
modelSig :: Either String (DM.DocModel, [(DM.EmbeddedFont, a)]) -> String
modelSig (Left e) = "Left " ++ e
modelSig (Right (dm, fonts)) =
  show (DM.dmParCount dm, Seq.length (DM.dmBlocks dm), DM.dmEstBytes dm, length fonts, length (DM.dmNotes dm))

imagesSig :: (M.Map T.Text Image, M.Map T.Text b, [String]) -> String
imagesSig (imgs, svgs, notes) =
  show ([ (k, imgW i, imgH i) | (k, i) <- M.toList imgs ], M.keys svgs, notes)

-- Run an action on a thread, kill it after @us@ µs, and say what it left:
-- Nothing (it died) or the signature it finished with.
killedAt :: Int -> IO String -> IO (Maybe String)
killedAt us act = do
  out <- newEmptyMVar
  t <- forkIO (act >>= evaluate . forceStr >>= putMVar out)
  threadDelay (max 1 us)
  killThread t
  let waitDead = do st <- threadStatus t
                    unless (st == ThreadFinished || st == ThreadDied) (yield >> waitDead)
  waitDead
  tryTakeMVar out
  where forceStr s = length s `seq` s

-- Time an action and return its signature.
timed :: IO String -> IO (String, Int)
timed act = do
  t0 <- getMonotonicTimeNSec
  s <- act >>= evaluate
  t1 <- getMonotonicTimeNSec
  pure (s, fromIntegral (t1 - t0) `div` 1000)

trial :: Int -> String -> IO String -> IO Int
trial n what act = do
  (ref, durUs) <- timed act
  rs <- forM [0 .. n - 1] $ \k -> killedAt (durUs * (k + 1) `div` (n + 1)) act
  let died = length [ () | Nothing <- rs ]
      wrong = [ s | Just s <- rs, s /= ref ]
  putStrLn ("  " ++ what ++ ": " ++ show durUs ++ " us undisturbed; " ++ show n ++ " kills: "
            ++ show died ++ " died, " ++ show (n - died - length wrong) ++ " finished first, "
            ++ show (length wrong) ++ " WRONG")
  forM_ (take 3 wrong) $ \s -> putStrLn ("    wrong result: " ++ take 160 s)
  pure (length wrong)

main :: IO ()
main = do
  (nS : files) <- getArgs
  let n = read nS :: Int
  bad <- fmap sum $ forM files $ \f -> do
    putStrLn f
    mt <- fileMtime f
    a <- trial n "package read" (modelSig <$> readDocxModel f mt)
    -- the pictures of the whole document, each in a 3-inch box
    m <- readDocxModel f mt
    case m of
      Right (dm, _) | refs@(_ : _) <- DM.storyImages (DM.dmBlocks dm) -> do
        let boxes = [ (r, DM.inchesT 3, DM.inchesT 3) | r <- refs ]
        b <- trial n "picture decode" (imagesSig <$> decodePageImages f boxes)
        pure (a + b)
      _ -> pure a
  exitWith (if bad == 0 then ExitSuccess else ExitFailure (min 255 bad))
