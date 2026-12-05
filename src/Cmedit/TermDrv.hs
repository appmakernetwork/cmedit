{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The driver half of the terminal panel (plan 0046): the live ptys, one
-- reader thread per pty, and the bounded queue those threads post to. The
-- model is "Cmedit.TermPanel" / "Cmedit.EditorTerm"; "Cmedit.App" turns the
-- panel's effects into calls here and feeds 'TermMsg's back to the editor.
--
-- The pty calls go through the contract names only ('ptySpawn',
-- 'ptyRead', ...), so the switch from the phase H1 stand-in to
-- "Cmedit.Term" is a change of import.
module Cmedit.TermDrv
  ( TermDrv
  , TermMsg(..)
  , newTermDrv
  , tdQueue
  , spawnTerm
  , writeTerm
  , resizeTerm
  , signalTerm
  , closeTerm
  , closeAllTerms
  , busyTerms
  , hostSplitFor
  , startHostSplit
  , drainTermMsgs
  , cursorShapePart
  , termEnv
  , termBatchBytes
  ) where

import Control.Concurrent (ThreadId, forkIO, killThread, threadDelay)
import Control.Concurrent.MVar (newEmptyMVar, putMVar, takeMVar)
import Control.Concurrent.STM
import Control.Exception (SomeException, try)
import Control.Monad (forM, forM_, void)
import qualified Data.ByteString as BS
import Data.ByteString.Builder (Builder, intDec, string7)
import Data.IORef
import qualified Data.IntMap.Strict as IM
import Data.Maybe (catMaybes, fromMaybe)
import qualified Data.Text as T
import System.Directory (doesFileExist, findExecutable, getCurrentDirectory)
import System.Environment (getEnvironment, lookupEnv)
import System.Exit (ExitCode(..))
import System.Info (os)
import System.Process (readCreateProcessWithExitCode, proc, CreateProcess(..))
import System.Timeout (timeout)

import Cmedit.PtyShim
import Cmedit.TermTypes

-- | What a reader thread (or a host split) tells the main loop.
data TermMsg
  = TMOut !Int !BS.ByteString   -- ^ Output from terminal @id@.
  | TMExit !Int !Int            -- ^ Terminal @id@'s child ended with this status.
  | TMNote !T.Text              -- ^ A status-line note (a host split's outcome).

data TermDrv = TermDrv
  { tdPtys  :: !(IORef (IM.IntMap (Pty, ThreadId)))
  , tdQueue :: !(TBQueue TermMsg)
  , tdShape :: !(IORef (Maybe (CursorShape, Bool)))
      -- ^ The cursor shape last sent while a terminal had the keys.
  }

-- | Bounded: a child that writes faster than the editor paints blocks in its
-- own @write@ once 256 chunks (at most 16 MiB) wait, instead of growing the heap.
newTermDrv :: IO TermDrv
newTermDrv = TermDrv <$> newIORef IM.empty <*> newTBQueueIO 256 <*> newIORef Nothing

-- | About the most output one repaint folds in; the rest waits a frame.
termBatchBytes :: Int
termBatchBytes = 1024 * 1024

-- | The child's environment: ours, without the size variables (the pty has
-- the size), with the terminal type the emulator speaks.
termEnv :: IO [(String, String)]
termEnv = do
  env <- getEnvironment
  let drop' = ["LINES", "COLUMNS", "TERM", "COLORTERM", "TERM_PROGRAM", "TERM_PROGRAM_VERSION"]
  pure ([ kv | kv@(k, _) <- env, k `notElem` drop' ]
        ++ [("TERM", "xterm-256color"), ("COLORTERM", "truecolor"), ("TERM_PROGRAM", "cmedit")])

-- | The shell to run: the @terminal-shell@ setting (a path, or a name looked
-- up on @PATH@), else @$SHELL@, else @/bin/sh@.
resolveShell :: FilePath -> IO (Either String FilePath)
resolveShell want = do
  sh <- if null want then fromMaybe "" <$> lookupEnv "SHELL" else pure want
  let cand = if null sh then "/bin/sh" else sh
  if '/' `elem` cand
    then do ok <- doesFileExist cand
            pure (if ok then Right cand else Left (cand ++ ": no such file"))
    else maybe (Left (cand ++ ": not found on PATH")) Right <$> findExecutable cand

-- | Start terminal @tid@: the shell in @dir@ (the current directory when
-- empty) at the grid's size, and its reader thread. Gives the pid and the
-- program, or why it could not start.
spawnTerm :: TermDrv -> Int -> FilePath -> FilePath -> (Int, Int)
          -> IO (Either String (Int, FilePath, FilePath))
spawnTerm td tid shell dir0 size = do
  dir <- if null dir0 then getCurrentDirectory else pure dir0
  rs <- resolveShell shell
  case rs of
    Left e -> pure (Left e)
    Right prog -> do
      env <- termEnv
      r <- ptySpawn prog [] env dir size
      case r of
        Left e -> pure (Left e)
        Right p -> do
          rt <- forkIO (readerLoop td tid p)
          modifyIORef' (tdPtys td) (IM.insert tid (p, rt))
          pure (Right (ptyPid p, prog, dir))

readerLoop :: TermDrv -> Int -> Pty -> IO ()
readerLoop td tid p = go
  where
    go = do
      bs <- ptyRead p
      if BS.null bs
        then do st <- reap (40 :: Int)
                atomically (writeTBQueue (tdQueue td) (TMExit tid st))
        else atomically (writeTBQueue (tdQueue td) (TMOut tid bs)) >> go
    -- The output can end a moment before the child is reapable.
    reap n = do
      r <- ptyReap p
      case r of
        Just st -> pure st
        Nothing | n > 0 -> threadDelay 50000 >> reap (n - 1)
                | otherwise -> pure (-1)

withPty :: TermDrv -> Int -> (Pty -> IO ()) -> IO ()
withPty td tid f = do
  m <- readIORef (tdPtys td)
  forM_ (IM.lookup tid m) (f . fst)

writeTerm :: TermDrv -> Int -> BS.ByteString -> IO ()
writeTerm td tid bs = withPty td tid (`ptyWrite` bs)

resizeTerm :: TermDrv -> Int -> (Int, Int) -> IO ()
resizeTerm td tid sz = withPty td tid (`ptyResize` sz)

signalTerm :: TermDrv -> Int -> PtySignal -> IO ()
signalTerm td tid s = withPty td tid (`ptySignal` s)

-- | Stop the reader first, so no output of a closed terminal is posted.
closeTerm :: TermDrv -> Int -> IO ()
closeTerm td tid = do
  m <- readIORef (tdPtys td)
  forM_ (IM.lookup tid m) $ \(p, rt) -> do
    killThread rt
    ptyClose p
  modifyIORef' (tdPtys td) (IM.delete tid)

-- | On the way out (also on SIGTERM/SIGHUP): every pty in parallel, so a
-- slow child costs one grace period, not one each.
closeAllTerms :: TermDrv -> IO ()
closeAllTerms td = do
  m <- atomicModifyIORef' (tdPtys td) (\x -> (IM.empty, x))
  dones <- forM (IM.elems m) $ \(p, rt) -> do
    v <- newEmptyMVar
    _ <- forkIO (do _ <- try (killThread rt >> ptyClose p) :: IO (Either SomeException ())
                    putMVar v ())
    pure v
  void (timeout 1500000 (mapM_ takeMVar dones))

-- | The terminals (of those asked) whose foreground process group is not
-- the shell's own: a command runs there.
busyTerms :: TermDrv -> [Int] -> IO [Int]
busyTerms td tids = do
  m <- readIORef (tdPtys td)
  fmap catMaybes . forM tids $ \tid -> case IM.lookup tid m of
    Nothing -> pure Nothing
    Just (p, _) -> do
      fg <- ptyForeground p
      pure $ case fg of
        Just g | g /= ptyPid p -> Just tid
        _ -> Nothing

-- | The multiplexer or terminal we run inside and the command that splits
-- it with a shell in @dir@, the innermost first (tmux inside kitty splits
-- tmux). 'Nothing' when there is none we know.
hostSplitFor :: [(String, String)] -> FilePath -> Maybe (String, FilePath, [String])
hostSplitFor env dir = case filter (\(v, _) -> maybe False (not . null) (lookup v env)) hosts of
  ((_, h) : _) -> Just h
  [] -> Nothing
  where
    hosts =
      [ ("TMUX", ("tmux", "tmux", ["split-window", "-v", "-c", dir]))
      , ("ZELLIJ", ("zellij", "zellij", ["action", "new-pane", "--direction", "down", "--cwd", dir]))
      , ("WEZTERM_PANE", ("WezTerm", "wezterm", ["cli", "split-pane", "--bottom", "--cwd", dir]))
      , ("KITTY_WINDOW_ID", ("kitty", "kitty", ["@", "launch", "--location=hsplit", "--cwd=" ++ dir]))
      , ("WT_SESSION", ("Windows Terminal", if os == "mingw32" then "wt" else "wt.exe"
                       , ["-w", "0", "split-pane", "-H", "-d", dir]))
      ]

-- | Run the split off the main thread; its outcome arrives as a 'TMNote'.
-- 'False' when no host was found (nothing was started).
startHostSplit :: TermDrv -> FilePath -> IO Bool
startHostSplit td dir0 = do
  dir <- if null dir0 then getCurrentDirectory else pure dir0
  env <- getEnvironment
  case hostSplitFor env dir of
    Nothing -> pure False
    Just (name, prog, args) -> do
      _ <- forkIO $ do
        r <- try (timeout 5000000 (readCreateProcessWithExitCode (proc prog args) { cwd = Just dir } ""))
        let note = case r of
              Left e -> name ++ ": " ++ firstLine (show (e :: SomeException))
              Right Nothing -> name ++ " did not answer"
              Right (Just (ExitSuccess, _, _)) -> "Opened a " ++ name ++ " pane in " ++ dir
              Right (Just (ExitFailure n, _, err)) ->
                name ++ " split failed (" ++ show n ++ ")" ++ (if null err then "" else ": " ++ firstLine err)
        atomically (writeTBQueue (tdQueue td) (TMNote (T.pack note)))
      pure True
  where
    firstLine = takeWhile (/= '\n') . dropWhile (`elem` (" \n" :: String))

-- | Everything queued now, up to about 'termBatchBytes' of output, with
-- each terminal's consecutive chunks joined.
drainTermMsgs :: TermDrv -> TermMsg -> IO [TermMsg]
drainTermMsgs td m0 = go (size m0) [m0]
  where
    size (TMOut _ b) = BS.length b
    size _ = 0
    go n acc
      | n >= termBatchBytes = pure (merge (reverse acc))
      | otherwise = do
          mm <- atomically (tryReadTBQueue (tdQueue td))
          case mm of
            Nothing -> pure (merge (reverse acc))
            Just m -> go (n + size m) (m : acc)
    merge (TMOut a x : TMOut b y : rest) | a == b = merge (TMOut a (x <> y) : rest)
    merge (m : rest) = m : merge rest
    merge [] = []

-- | DECSCUSR for the terminal that has the keys ('Nothing': the editor's
-- own, the user's default), sent only when it changes.
cursorShapePart :: TermDrv -> Maybe (CursorShape, Bool) -> IO Builder
cursorShapePart td want = do
  cur <- readIORef (tdShape td)
  if cur == want then pure mempty else do
    writeIORef (tdShape td) want
    pure $ case want of
      Nothing -> csiQ 0
      Just (shape, blink) ->
        let base = case shape of CursorBlock -> 1; CursorUnderline -> 3; CursorBar -> 5
        in csiQ (if blink then base else base + 1)
  where
    csiQ :: Int -> Builder
    csiQ n = string7 "\ESC[" <> intDec n <> string7 " q"
