-- | File walks and batch IO. The driver owns supervision and the queue.
module Cmedit.WorkspaceJobs where

import Control.Concurrent.STM
import Control.Exception (SomeAsyncException, SomeException, fromException, throwIO, try, evaluate)
import Control.Monad (unless, when, forM_)
import Data.IORef
import Data.List (sort)
import System.Directory (listDirectory)
import System.FilePath ((</>), makeRelative)
import Cmedit.EditorDoc (saveAllDocs)
import Cmedit.EditorState
import Cmedit.EditorSave
import Cmedit.TextBuffer
import Cmedit.Term
import qualified Cmedit.Search as S
import qualified Cmedit.QuickOpen as Q

-- | 'try' for the work a job does, letting asynchronous exceptions through:
-- a job killed by a newer one must die, not post a failure for a request
-- nobody is waiting on.
trySync :: IO a -> IO (Either SomeException a)
trySync act = do
  r <- try act
  case r of
    Left e | Just (_ :: SomeAsyncException) <- fromException e -> throwIO e
    _ -> pure r

-- The acknowledgement is always posted for ordinary errors. Cancellation
-- propagates to the supervisor instead of impersonating a failed operation.
writeBatch :: (Int -> IO ()) -> Editor -> IO ([Written], Maybe String)
writeBatch progress ed = go 0 [] Nothing (saveAllDocs ed)
  where
    go !_ acc err [] = pure (reverse acc,err)
    go !n acc err (d:ds) | Just p <- docPath d = do
      r <- trySync $ do
        let (!buf,!trimmed,!final) = prepare (edConfig ed) d
        saved <- saveFile p (docEncoding d) (docLineEnding d) final buf
        case saved of
          Left problem -> pure (Left problem)
          Right (_,mt) -> Right <$> evaluate (Written p (revision d) mt buf trimmed final)
      progress (n+1)
      case either (Left . show) id r of
        Right w -> go (n+1) (w:acc) err ds
        Left problem -> go (n+1) acc (case err of
          Just _ -> err
          Nothing -> Just ("Could not save " ++ p ++ ": " ++ problem)) ds
    go n acc err (_:ds) = go n acc err ds

-- Force each open-buffer result before handing it to STM. A lazy list of
-- matches in the queue would put the matching cost back on the UI thread.
streamOpen :: IO Bool -> (S.FileResult -> IO ()) -> [S.FileResult] -> IO Bool
streamOpen alive post = go 0 0
  where
    go !files !hits rs = do
      keep <- alive
      if not keep || files >= S.maxResultFiles || hits >= S.maxTotalMatches
        then pure True
        else case rs of
          [] -> pure False
          fr:rest -> do
            count <- evaluate (S.fileMatchCount fr)
            post fr
            go (files+1) (hits+count) rest

-- | The quick-open walk: enumerate every regular file under the root (the
-- same pruning as the search walker — dot/heavy dirs, symlinks — but no file
-- reads at all), streaming workspace-relative paths in batches so the picker
-- fills as the walk runs. Bails when a newer walk supersedes it, and stops at
-- 'Q.maxQuickFiles'.
runQuickWalker :: ([FilePath] -> IO ()) -> (Bool -> IO ()) -> TVar Int -> Int -> FilePath -> IO ()
runQuickWalker post finish genRef gen root = do
  batchRef <- newIORef ([] :: [FilePath], 0 :: Int)
  countRef <- newIORef (0 :: Int)
  let alive = (gen ==) <$> readTVarIO genRef
      flush = do
        (b, _) <- atomicModifyIORef' batchRef (\s -> (([], 0), s))
        unless (null b) $ do
          ok <- alive
          when ok $ post (reverse b)
      push rel = do
        modifyIORef' countRef (+ 1)
        n <- atomicModifyIORef' batchRef (\(b, k) -> ((rel : b, k + 1), k + 1))
        when (n >= 400) flush
      walk dir = do
        ok <- alive
        cnt <- readIORef countRef
        when (ok && cnt < Q.maxQuickFiles) $ do
          names <- listDirNames dir
          forM_ names $ \name -> do
            keep <- alive
            c <- readIORef countRef
            when (keep && c < Q.maxQuickFiles) $ do
              let path = dir </> name
              mst <- statEntry path
              case mst of
                Nothing              -> pure ()
                Just EntryOther      -> pure ()   -- symlinks and specials: skip
                Just EntryDir        -> unless (S.dirPruned [] name) (walk path)
                Just (EntryFile _)   -> push (makeRelative root path)
  walk root
  flush
  ok <- alive
  count <- readIORef countRef
  when ok $ finish (count >= Q.maxQuickFiles)

-- Directory entry names, sorted; unreadable directories yield nothing.
listDirNames :: FilePath -> IO [FilePath]
listDirNames dir = do
  r <- trySync (listDirectory dir) :: IO (Either SomeException [FilePath])
  pure (either (const []) sort r)
