{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The driver half of the terminal panel (plan 0046): the live ptys, one
-- reader thread per pty, and the bounded queue those threads post to. The
-- model is "Cmedit.TermPanel" / "Cmedit.EditorTerm"; "Cmedit.App" turns the
-- panel's effects into calls here and feeds 'TermMsg's back to the editor.
--
-- The pty calls are "Cmedit.Term"'s (package PTY).
module Cmedit.TermDrv
  ( TermDrv
  , TermMsg(..)
  , newTermDrv
  , tdQueue
  , spawnTerm
  , writeTerm
  , resizeTerm
  , SignalOutcome(..)
  , signalTerm
  , prunePaused
  , clearPausedTerm
  , closeTerm
  , closeAllTerms
  , busyTerms
  , hostSplitFor
  , startHostSplit
  , drainTermMsgs
  , cursorShapePart
  , termEnv
  , termBatchBytes
    -- * Process sampling and the report's clock (phase H3)
  , termClock
  , termSchedule
  , termTick
  , syncSchedule
  , clearSyncTimer
  , termSampleNow
  , termSampleSoon
  , reportWanted
  , reportDone
  , Samp(..)
  , sampAdjust
  , sampDue
  , sampGap
  , sampleRamp
  , idleRefreshS
  , idleSampleS
  , busySampleS
  , busyPollS
  , SpawnOpts(..)
  , privateDir
    -- * The control socket and the coupling (phase H2)
  , ctlSocketPath
  , ctlReply
  , resolveTermPath
  , runFilter
  , maxCtlConns
  ) where

import Control.Concurrent (ThreadId, forkIO, killThread, threadDelay)
import Control.Concurrent.MVar (newEmptyMVar, putMVar, takeMVar)
import Control.Concurrent.STM
import Control.Exception (SomeException, catch, try)
import Control.Monad (forM, forM_, unless, void, when)
import qualified Data.ByteString as BS
import Data.ByteString.Builder (Builder, intDec, string7)
import Data.IORef
import qualified Data.IntMap.Strict as IM
import Data.Maybe (catMaybes, fromMaybe)
import Data.Time.Clock.POSIX (getPOSIXTime)
import Data.Time.LocalTime (TimeZone, getCurrentTimeZone, timeZoneMinutes)
import GHC.Clock (getMonotonicTime)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import GHC.Clock (getMonotonicTimeNSec)
import Numeric (showHex)
import qualified Data.Text.Encoding.Error as TEE
import System.Directory
  ( XdgDirectory(..), canonicalizePath, createDirectory, createDirectoryIfMissing, doesDirectoryExist
  , doesFileExist, findExecutable, getCurrentDirectory, getHomeDirectory, getXdgDirectory
  , removeDirectoryRecursive )
import System.Environment (getEnvironment, getExecutablePath, lookupEnv)
import System.Exit (ExitCode(..))
import System.FilePath (isAbsolute, takeDirectory, (</>))
import System.IO (Handle, IOMode(..), hClose, hSetBinaryMode, withBinaryFile)
import System.Info (os)
import System.Process
  ( readCreateProcessWithExitCode, proc, shell, CreateProcess(..), StdStream(..), createProcess
  , terminateProcess, waitForProcess )
import System.Timeout (timeout)

import Cmedit.CtlClient (readCtlFrame, writeCtl)
import Cmedit.CtlProto (CtlReq(..), CtlResp(..), decodeReq, encodeResp)
import Cmedit.ShellInteg (Integration(..), shellIntegration)
import Cmedit.Term
  ( Pty, ptySupported, ptySpawn, ptyRead, ptyWrite, ptyResize, ptyPid, ptyForeground, ptySignal
  , ptySignalGroup, ptyGroupAlive
  , ptyReap, ptyClose, setPrivateMode, setPrivateFileMode
  , CtlServer, ctlListen, ctlAccept, ctlCloseServer )
import Cmedit.TermCouple (editorCommand, pathAlternatives)
import Cmedit.TermTypes
import Cmedit.TermPanel (SampWant(..), TermClock(..))
import Cmedit.ProcStat (sampleTree)

-- | What a reader thread (or a host split) tells the main loop.
data TermMsg
  = TMOut !Int !BS.ByteString   -- ^ Output from terminal @id@.
  | TMExit !Int !Int            -- ^ Terminal @id@'s child ended with this status.
  | TMNote !T.Text              -- ^ A status-line note (a host split's outcome).
  | TMCtl !Int !CtlReq          -- ^ A control-socket request from connection @n@ (an open's path made canonical).
  | TMFilter !Int !(Either T.Text T.Text)  -- ^ Filter generation @n@ finished: its output, or why not.

data TermDrv = TermDrv
  { tdPtys  :: !(IORef (IM.IntMap (Pty, ThreadId)))
  , tdQueue :: !(TBQueue TermMsg)
  , tdShape :: !(IORef (Maybe (CursorShape, Bool)))
      -- ^ The cursor shape last sent while a terminal had the keys.
  , tdSamp  :: !(IORef (IM.IntMap Samp))
      -- ^ The sampler's schedule, one entry per live terminal.
  , tdTimer :: !(IORef (Maybe (Double, TVar Bool)))
      -- ^ The sampler's timer and the monotonic time it is due: kept across
      -- loop iterations until it fires or what is due next changes.
  , tdSyncTimer :: !(IORef (Maybe (Double, TVar Bool)))
      -- ^ The synchronized-output (?2026) timeout timer and its due time:
      -- kept across loop iterations so a stream of events cannot starve it.
  , tdReportAt  :: !(IORef Double)   -- ^ When the report was last regenerated (monotonic).
  , tdReportWas :: !(IORef Bool)     -- ^ The report was the active document at the last look.
  , tdZone  :: !(IORef (Double, Int))
      -- ^ The local zone's offset (seconds east) and when it was read; read
      -- again after 'zoneRefreshS' (daylight saving).
  , tdPrivate :: !(IORef (Maybe FilePath))
      -- ^ The private directory (0700) for the shell-integration scripts
      -- and the control socket, made when the first terminal starts and
      -- removed on the way out ('closeAllTerms').
  , tdCtl :: !(IORef (Maybe (CtlServer, FilePath)))
      -- ^ The control socket, listening once the first terminal starts.
  , tdConns :: !(IORef (Int, IM.IntMap Handle))
      -- ^ Control connections waiting for an answer (or for their tab to
      -- close), by id; the next id.
  , tdPaused :: !(IORef (IM.IntMap Int))
      -- ^ Per terminal id, the process group the editor stopped with SIGSTOP
      -- so Resume can reach it even after a job-control shell takes the
      -- foreground back.
  }

-- | One terminal's place in the sampling schedule.
data Samp = Samp
  { saPid   :: !Int
  , saBusy  :: !Bool     -- a command runs (as of the last look at the model)
  , saStage :: !Int      -- samples taken on the current command's ramp
  , saDue   :: !Double   -- monotonic time of the next sample (infinite: none)
  , saPoll  :: !Double   -- next look at the foreground group (no marks, busy)
  } deriving (Eq, Show)

-- | Bounded: a child that writes faster than the editor paints blocks in its
-- own @write@ once 256 chunks (at most 16 MiB) wait, instead of growing the heap.
newTermDrv :: IO TermDrv
newTermDrv = TermDrv <$> newIORef IM.empty <*> newTBQueueIO 256 <*> newIORef Nothing
                     <*> newIORef IM.empty <*> newIORef Nothing <*> newIORef Nothing <*> newIORef 0 <*> newIORef False
                     <*> newIORef (-1e9, 0)
                     <*> newIORef Nothing <*> newIORef Nothing <*> newIORef (0, IM.empty)
                     <*> newIORef IM.empty

-- | How a terminal starts, from the config.
data SpawnOpts = SpawnOpts
  { soIntegration :: !Bool   -- ^ @terminal-integration@: load the shell-integration scripts.
  }

-- | The private directory, made on first use:
-- @$XDG_RUNTIME_DIR/cmedit-<random>@ (else under the cache directory,
-- itself made @0700@), created afresh (an existing name is never reused)
-- with 64 random bits in its name, and restricted to its owner before
-- anything goes in it.
privateDir :: TermDrv -> IO (Maybe FilePath)
privateDir td = do
  cur <- readIORef (tdPrivate td)
  case cur of
    Just d -> pure (Just d)
    Nothing -> do
      rt <- lookupEnv "XDG_RUNTIME_DIR"
      rtOk <- maybe (pure False) (\d -> if null d then pure False else doesDirectoryExist d) rt
      base <- if rtOk then pure (fromMaybe "" rt) else do
        c <- getXdgDirectory XdgCache "cmedit"
        _ <- try (createDirectoryIfMissing True c >> setPrivateMode c) :: IO (Either SomeException ())
        pure c
      let attempt :: Int -> IO (Maybe FilePath)
          attempt n | n <= 0 = pure Nothing
          attempt n = do
            tag <- randomTag
            let d = base </> ("cmedit-" ++ tag)
            r <- try (createDirectory d) :: IO (Either SomeException ())
            case r of
              Right () -> setPrivateMode d >> pure (Just d)
              Left _ -> attempt (n - 1)
      md <- attempt 8
      writeIORef (tdPrivate td) md
      pure md

-- | 16 hex digits from @/dev/urandom@ (the clock where there is none).
randomTag :: IO String
randomTag = do
  r <- try (withBinaryFile "/dev/urandom" ReadMode (`BS.hGet` 8)) :: IO (Either SomeException BS.ByteString)
  ns <- getMonotonicTimeNSec
  pure $ case r of
    Right bs | BS.length bs == 8 -> concatMap (\w -> let h = showHex w "" in if length h < 2 then '0' : h else h) (BS.unpack bs)
    _ -> showHex ns ""

-- | Write the integration's files (0600) under the private directory;
-- 'False' when any of them could not be written.
writeIntegration :: FilePath -> Integration -> IO Bool
writeIntegration dir ig = do
  rs <- forM (igFiles ig) $ \(rel, body) -> do
    let path = dir </> rel
    r <- try (do createDirectoryIfMissing True (takeDirectory path)
                 setPrivateMode (takeDirectory path)
                 BS.writeFile path (TE.encodeUtf8 body)
                 setPrivateFileMode path) :: IO (Either SomeException ())
    pure (either (const False) (const True) r)
  pure (and rs)

-- | Put these variables in front of an environment (replacing the same names).
overlayEnv :: [(String, String)] -> [(String, String)] -> [(String, String)]
overlayEnv new env = new ++ [ kv | kv@(k, _) <- env, k `notElem` map fst new ]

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
spawnTerm :: TermDrv -> SpawnOpts -> Int -> FilePath -> FilePath -> (Int, Int)
          -> IO (Either String (Int, FilePath, FilePath))
spawnTerm td opts tid shell dir0 size = do
  dir <- if null dir0 then getCurrentDirectory else pure dir0
  rs <- resolveShell shell
  case rs of
    Left e -> pure (Left e)
    Right prog -> do
      env0 <- termEnv
      -- shell integration: its scripts in the private directory, its
      -- arguments first, its variables over ours; a shell it does not
      -- know, or a script that cannot be written, starts plain
      integ <- if not (soIntegration opts) then pure Nothing else do
        md <- privateDir td
        case md >>= \d -> (,) d <$> shellIntegration prog d env0 of
          Nothing -> pure Nothing
          Just (d, ig) -> do
            ok <- writeIntegration d ig
            pure (if ok then Just ig else Nothing)
      -- the control socket: a cmedit started in the terminal (and $EDITOR,
      -- $VISUAL: git commit, crontab -e) opens its files here
      sock <- ctlSocketPath td
      exe <- try getExecutablePath :: IO (Either SomeException FilePath)
      let ctlEnv = case (sock, exe) of
            (Just sp, Right e) -> [("CMEDIT_SOCKET", sp), ("EDITOR", editorCommand e), ("VISUAL", editorCommand e)]
            _ -> []
          env = overlayEnv (ctlEnv ++ maybe [] igEnv integ) env0
          args = maybe [] igArgs integ
      r <- ptySpawn prog args env dir size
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

-- | What 'signalTerm' did: whether the terminal's paused-group record
-- changed (@Just mp@ updates 'tmPaused'; @Nothing@ leaves it alone) and an
-- optional status-bar note.
data SignalOutcome = SignalOutcome
  { soPaused :: !(Maybe (Maybe Int))
  , soNote   :: !(Maybe T.Text)
  } deriving (Eq, Show)

-- | Deliver a signal to terminal @tid@.
--
-- Destructive signals ('PSTerm', 'PSKill', 'PSStop') never hit the shell
-- itself: when @tcgetpgrp@ is the shell's own group (the shell is a session
-- leader, so its pgid equals 'ptyPid') they are refused with a note, and
-- otherwise sent directly to the foreground group ('ptySignalGroup', never
-- falling back to the shell pid). 'PSStop' remembers the group it stopped;
-- 'PSCont' signals that recorded group (even if a job-control shell took
-- the foreground back) and says honestly when the job continues in the
-- background. 'PSInt' stays available at an idle prompt.
signalTerm :: TermDrv -> Int -> PtySignal -> IO SignalOutcome
signalTerm td tid sig = do
  m <- readIORef (tdPtys td)
  case IM.lookup tid m of
    Nothing -> pure (SignalOutcome Nothing Nothing)
    Just (p, _) -> case sig of
      PSCont -> do
        pm <- readIORef (tdPaused td)
        case IM.lookup tid pm of
          Nothing -> pure (SignalOutcome (Just Nothing) (Just "Nothing is paused"))
          Just g -> do
            modifyIORef' (tdPaused td) (IM.delete tid)
            ok <- ptySignalGroup g PSCont
            if not ok
              then pure (SignalOutcome (Just Nothing) (Just "The paused command has already ended"))
              else do
                fgNow <- ptyForeground p
                let note | fgNow == Just g = "Resumed (SIGCONT)"
                         | otherwise       = "Resumed in the background \x2014 type fg to bring it back"
                pure (SignalOutcome (Just Nothing) (Just note))
      PSStop -> do
        fg <- ptyForeground p
        case fg of
          Just g | g /= ptyPid p -> do
            ok <- ptySignalGroup g PSStop
            if ok
              then do
                modifyIORef' (tdPaused td) (IM.insert tid g)
                pure (SignalOutcome (Just (Just g)) (Just "Paused (SIGSTOP)"))
              else pure (SignalOutcome Nothing (Just "Nothing is running"))
          _ -> pure (SignalOutcome Nothing (Just "Nothing is running"))
      _ | sig == PSTerm || sig == PSKill -> do
        fg <- ptyForeground p
        case fg of
          Just g | g /= ptyPid p -> do
            ok <- ptySignalGroup g sig
            if ok
              then do
                pm <- readIORef (tdPaused td)
                let wasPaused = IM.lookup tid pm == Just g
                when wasPaused $ modifyIORef' (tdPaused td) (IM.delete tid)
                let note = if sig == PSKill then "Sent SIGKILL" else "Sent SIGTERM"
                pure (SignalOutcome (if wasPaused then Just Nothing else Nothing) (Just note))
              else pure (SignalOutcome Nothing (Just "Nothing is running"))
          _ -> pure (SignalOutcome Nothing (Just "Nothing is running"))
      _ -> do
        ptySignal p sig
        pure (SignalOutcome Nothing Nothing)

-- | Drop any recorded paused process group that no longer exists and return
-- the terminal ids whose record was cleared. O(1) when nothing is paused.
prunePaused :: TermDrv -> IO [Int]
prunePaused td = do
  pm <- readIORef (tdPaused td)
  if IM.null pm then pure [] else do
    dead <- fmap catMaybes . forM (IM.toList pm) $ \(tid, g) -> do
      alive <- ptyGroupAlive g
      pure (if alive then Nothing else Just tid)
    unless (null dead) $
      modifyIORef' (tdPaused td) (\m -> foldr IM.delete m dead)
    pure dead

-- | Forget any paused-group record for terminal @tid@ (its shell exited).
clearPausedTerm :: TermDrv -> Int -> IO ()
clearPausedTerm td tid = modifyIORef' (tdPaused td) (IM.delete tid)

-- | Stop the reader first, so no output of a closed terminal is posted.
closeTerm :: TermDrv -> Int -> IO ()
closeTerm td tid = do
  m <- readIORef (tdPtys td)
  forM_ (IM.lookup tid m) $ \(p, rt) -> do
    killThread rt
    ptyClose p
  modifyIORef' (tdPtys td) (IM.delete tid)
  modifyIORef' (tdPaused td) (IM.delete tid)

-- | On the way out (also on SIGTERM/SIGHUP): every pty in parallel, so a
-- slow child costs one grace period, not one each.
closeAllTerms :: TermDrv -> IO ()
closeAllTerms td = do
  writeIORef (tdPaused td) IM.empty
  m <- atomicModifyIORef' (tdPtys td) (\x -> (IM.empty, x))
  dones <- forM (IM.elems m) $ \(p, rt) -> do
    v <- newEmptyMVar
    _ <- forkIO (do _ <- try (killThread rt >> ptyClose p) :: IO (Either SomeException ())
                    putMVar v ())
    pure v
  void (timeout 1500000 (mapM_ takeMVar dones))
  -- the control socket, and the clients still waiting (they see the end
  -- of the stream: the editor went away)
  mc <- atomicModifyIORef' (tdCtl td) (\x -> (Nothing, x))
  forM_ mc $ \(srv, _) -> void (try (ctlCloseServer srv) :: IO (Either SomeException ()))
  (_, conns) <- atomicModifyIORef' (tdConns td) (\(n, m) -> ((n, IM.empty), (n, m)))
  forM_ (IM.elems conns) $ \h -> void (try (hClose h) :: IO (Either SomeException ()))
  md <- atomicModifyIORef' (tdPrivate td) (\x -> (Nothing, x))
  forM_ md $ \d -> (try (removeDirectoryRecursive d) :: IO (Either SomeException ())) >> pure ()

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

------------------------------------------------------------------------------
-- Process sampling (plan 0046 §7)
--
-- One timer for all terminals, a branch of the event loop's wait like the
-- animation timers; nothing here runs on the output path. A sample is one
-- 'ptyForeground' (an ioctl) and one walk of the shell's process tree in
-- @/proc@ ('sampleTree', about 0.4 ms).
--
-- With shell marks ('swMarks') the marks own the boundaries and a
-- terminal is sampled only while a command runs: at once, then on
-- 'sampleRamp', then every 'busySampleS' (half that while the report is
-- the active document). Without marks the foreground group is the
-- boundary detector: it is polled (the ioctl alone) every 'idleSampleS'
-- while the shell is idle and every 'busyPollS' while a command runs, and
-- the tree is read at once when the group changes hands, so a start and an
-- end are both seen promptly. An idle shell's own figures are refreshed
-- every 'idleRefreshS' (every 'idleSampleS' while the report is active).

-- | Gaps between the first samples of a command (seconds): short commands
-- still get a few, long ones settle to 'busySampleS'.
sampleRamp :: [Double]
sampleRamp = [0.05, 0.1, 0.2, 0.4]

idleSampleS, idleRefreshS, busySampleS, busyPollS, marksIdleS, zoneRefreshS :: Double
idleSampleS = 1.0
idleRefreshS = 10.0
busySampleS = 1.0
busyPollS = 0.1
-- With marks an idle shell is sampled only for the report (its memory and
-- uptime), and slowly.
marksIdleS = 5.0
zoneRefreshS = 60

never :: Double
never = 1 / 0

-- | The driver's clocks for the pure side.
termClock :: TermDrv -> IO TermClock
termClock td = do
  mono <- getMonotonicTime
  wall <- realToFrac <$> getPOSIXTime
  (at, z0) <- readIORef (tdZone td)
  z <- if mono - at < zoneRefreshS then pure z0 else do
         r <- try getCurrentTimeZone :: IO (Either SomeException TimeZone)
         let z1 = either (const 0) ((* 60) . timeZoneMinutes) r
         writeIORef (tdZone td) (mono, z1)
         pure z1
  pure (TermClock mono wall z)

-- | Bring the schedule in line with the live terminals and give the timer
-- to wait on ('Nothing': nothing is due, ever, until something changes).
-- @report@: the interval at which the active report regenerates.
-- Called once per loop iteration; O(terminals), no IO beyond the clock.
termSchedule :: TermDrv -> [SampWant] -> Bool -> Maybe Double -> IO (Maybe (TVar Bool))
termSchedule td wants reportAct report = do
  m <- readIORef (tdSamp td)
  if null wants && IM.null m && report == Nothing
    then writeIORef (tdTimer td) Nothing >> pure Nothing
    else do
      now <- getMonotonicTime
      let m' = IM.fromList [ (swId w, sampAdjust now reportAct w (IM.lookup (swId w) m)) | w <- wants ]
          dueOf = sampDue
      writeIORef (tdSamp td) m'
      at <- readIORef (tdReportAt td)
      let due = minimum (maybe never (at +) report
                         : [ dueOf w s | w <- wants, Just s <- [IM.lookup (swId w) m'] ])
      if isInfinite due then writeIORef (tdTimer td) Nothing >> pure Nothing else do
        cur <- readIORef (tdTimer td)
        case cur of
          Just (d, tv) | d == due -> pure (Just tv)
          _ -> do
            tv <- registerDelay (max 0 (min 60000000 (ceiling ((due - now) * 1e6))))
            writeIORef (tdTimer td) (Just (due, tv))
            pure (Just tv)

-- | Keep a timer armed for the earliest synchronized-output (?2026) hold
-- expiry ('Cmedit.EditorTerm.termSyncDue'). Kept across loop iterations
-- keyed on its due time, like 'tdTimer', so wake-ups never re-create it.
-- O(1) with no clock read when nothing is held.
syncSchedule :: TermDrv -> Maybe Double -> IO (Maybe (TVar Bool))
syncSchedule td Nothing = do
  cur <- readIORef (tdSyncTimer td)
  case cur of
    Nothing -> pure Nothing
    Just _  -> writeIORef (tdSyncTimer td) Nothing >> pure Nothing
syncSchedule td (Just due) = do
  cur <- readIORef (tdSyncTimer td)
  case cur of
    Just (d, tv) | d == due -> pure (Just tv)
    _ -> do
      now <- getMonotonicTime
      -- +1 ms slack ensures getMonotonicTime >= due when the timer fires
      let us = max 1000 (min 5000000 (ceiling ((due - now) * 1e6) + 1000))
      tv <- registerDelay us
      writeIORef (tdSyncTimer td) (Just (due, tv))
      pure (Just tv)

-- | Disarm the synchronized-output timer after it has fired.
clearSyncTimer :: TermDrv -> IO ()
clearSyncTimer td = writeIORef (tdSyncTimer td) Nothing

-- | The timer fired: take the samples that are due. @reportAct@: the
-- report is the active document (faster busy sampling and live idle
-- refresh; an inactive report tab does not keep idle shells sampling).
termTick :: TermDrv -> [SampWant] -> Bool -> IO [(Int, ProcSnapshot)]
termTick td wants reportAct = do
  writeIORef (tdTimer td) Nothing
  now <- getMonotonicTime
  m <- readIORef (tdSamp td)
  ptys <- readIORef (tdPtys td)
  rs <- forM wants $ \w -> case (IM.lookup (swId w) m, IM.lookup (swId w) ptys) of
    (Just s, Just (p, _)) -> do
      let heur = not (swMarks w)
          fullDue = saDue s <= now + slack
          pollDue = heur && saPoll s <= now + slack
          pollGap = if saBusy s then busyPollS else idleSampleS
      if not fullDue && not pollDue then pure Nothing else do
        fg <- ptyForeground p
        -- the foreground group changed hands: a command began or ended
        let atShell = fg == Just (ptyPid p)
            changed = heur && fg /= Nothing && atShell == saBusy s
        if fullDue || changed
          then do
            r <- try (sampleTree (ptyPid p) fg) :: IO (Either SomeException ProcSnapshot)
            let gap = sampGap reportAct w s
                s' = s { saStage = saStage s + 1, saDue = now + gap, saPoll = now + pollGap }
            pure (Just (swId w, s', either (const Nothing) Just r))
          else pure (Just (swId w, s { saPoll = now + pollGap }, Nothing))
    _ -> pure Nothing
  let done = catMaybes rs
  modifyIORef' (tdSamp td) (\m0 -> foldr (\(i, s, _) -> IM.insert i s) m0 done)
  pure [ (i, sn) | (i, _, Just sn) <- done ]
  where slack = 0.002

-- | A terminal's schedule entry after a look at the model at @now@
-- (pure: "TermActivitySpec" walks the ramp with it). A new terminal, or a
-- tab whose shell was restarted, is sampled at once.
sampAdjust :: Double -> Bool -> SampWant -> Maybe Samp -> Samp
sampAdjust now reportAct w ms = case ms of
  Just s | saPid s == swPid w -> adjust s
  _ -> Samp (swPid w) (swBusy w) 0 now (now + idleSampleS)
  where
    adjust s
      -- a command began: marks say so exactly, so sample it now; a
      -- sample found it, so the next is one ramp step on
      | swBusy w && not (saBusy s) =
          s { saBusy = True, saStage = if swMarks w then 0 else 1
            , saDue = if swMarks w then now else now + head sampleRamp, saPoll = now + busyPollS }
      | not (swBusy w) && saBusy s =
          s { saBusy = False, saStage = 0, saDue = now + idleGap reportAct w, saPoll = now + idleSampleS }
      -- the report became active over an idle shell on the slow refresh
      | not (swBusy w) && saDue s > now + idleGap reportAct w = s { saDue = now }
      | otherwise = s

-- | When a terminal next needs the timer: its next sample, or without
-- marks the next look at the foreground group if that is sooner.
sampDue :: SampWant -> Samp -> Double
sampDue w s | not (swMarks w) = min (saDue s) (saPoll s)
            | otherwise = saDue s

-- | The gap after a sample taken now: the ramp while a command is young,
-- then 'busySampleS' (half of it when @reportAct@: the report is the active
-- document); an idle shell's refresh otherwise.
sampGap :: Bool -> SampWant -> Samp -> Double
sampGap reportAct w s
  | saBusy s = case drop (saStage s) sampleRamp of
      (g : _) -> g
      [] -> if reportAct then busySampleS / 2 else busySampleS
  | otherwise = idleGap reportAct w

-- How long an idle shell goes between samples.
idleGap :: Bool -> SampWant -> Double
idleGap reportAct w
  | reportAct && swMarks w = marksIdleS
  | reportAct              = idleSampleS
  | swMarks w              = never
  | otherwise              = idleRefreshS

-- | One sample of a terminal now (the last one of a command whose end mark
-- has just arrived).
termSampleNow :: TermDrv -> Int -> IO (Maybe ProcSnapshot)
termSampleNow td tid = do
  ptys <- readIORef (tdPtys td)
  case IM.lookup tid ptys of
    Nothing -> pure Nothing
    Just (p, _) -> do
      r <- try (ptyForeground p >>= sampleTree (ptyPid p)) :: IO (Either SomeException ProcSnapshot)
      pure (either (const Nothing) Just r)

-- | Look at a terminal again shortly (it was signalled).
termSampleSoon :: TermDrv -> Int -> IO ()
termSampleSoon td tid = do
  now <- getMonotonicTime
  modifyIORef' (tdSamp td) (IM.adjust (\s -> s { saDue = min (saDue s) (now + 0.15), saPoll = now + 0.03 }) tid)

-- | Should the report be regenerated now? @active@: it is the active
-- document; @iv@: its interval; @force@: its terminals changed. 'Just'
-- says whether it has just become the active document. An inactive report
-- is left alone until it is switched to.
reportWanted :: TermDrv -> Bool -> Double -> Bool -> IO (Maybe Bool)
reportWanted td active iv force
  | not active = Nothing <$ writeIORef (tdReportWas td) False
  | otherwise = do
      was <- readIORef (tdReportWas td)
      now <- getMonotonicTime
      at <- readIORef (tdReportAt td)
      pure (if force || not was || now - at >= iv - 0.02 then Just (not was) else Nothing)

-- | The report was regenerated.
reportDone :: TermDrv -> IO ()
reportDone td = do
  getMonotonicTime >>= writeIORef (tdReportAt td)
  writeIORef (tdReportWas td) True
-- The control socket (plan 0046 §6.1, §9)

-- | At most this many connections at once; more are refused.
maxCtlConns :: Int
maxCtlConns = 64

-- | The control socket's path, listening from the first call on:
-- @ctl@ in the private directory (0700; the socket itself is 0600), so
-- only this user can connect. 'Nothing' where there are no Unix sockets
-- or the directory could not be made. A request can only open a path or
-- show text ("Cmedit.CtlProto"); nothing it says is run.
ctlSocketPath :: TermDrv -> IO (Maybe FilePath)
ctlSocketPath td = do
  cur <- readIORef (tdCtl td)
  case cur of
    Just (_, p) -> pure (Just p)
    Nothing | not ptySupported -> pure Nothing
    Nothing -> do
      md <- privateDir td
      case md of
        Nothing -> pure Nothing
        Just d -> do
          let path = d </> "ctl"
          r <- try (ctlListen path) :: IO (Either SomeException (Either String CtlServer))
          case r of
            Right (Right srv) -> do
              writeIORef (tdCtl td) (Just (srv, path))
              _ <- forkIO (acceptLoop td srv)
              pure (Just path)
            _ -> pure Nothing

-- | Accept until the server is closed ('ctlCloseServer' wakes the accept
-- with an error); each connection is served on its own thread.
acceptLoop :: TermDrv -> CtlServer -> IO ()
acceptLoop td srv = do
  r <- try (ctlAccept srv) :: IO (Either SomeException Handle)
  case r of
    Left _ -> pure ()
    Right h -> forkIO (serveConn td h) >> acceptLoop td srv

-- | One connection: one frame, within 10 s. A connection that sends
-- nothing (the stale-socket probe of 'ctlListen') is closed quietly; a
-- malformed frame is answered with an error. A request goes to the main
-- loop with its own id, the path of an open made absolute-canonical
-- (relative paths are refused) so it matches the open document's.
serveConn :: TermDrv -> Handle -> IO ()
serveConn td h = do
  mf <- timeout 10000000 (readCtlFrame h)
  case mf of
    Nothing -> close
    Just Nothing -> close
    Just (Just (Left e)) -> refuse (T.pack e)
    Just (Just (Right bs)) -> case decodeReq bs of
      Left e -> refuse (T.pack e)
      Right (CtlOpen p _ _) | not (isAbsolute p) -> refuse "the path must be absolute"
      Right req -> do
        isDir <- case req of
          CtlOpen p _ _ -> doesDirectoryExist p
          _ -> pure False
        if isDir then refuse "that is a directory" else do
          req' <- case req of
            CtlOpen p l w -> (\c -> CtlOpen c l w) <$> canonicalSafe p
            _ -> pure req
          mcid <- atomicModifyIORef' (tdConns td) $ \(n, m) ->
            if IM.size m >= maxCtlConns then ((n, m), Nothing) else ((n + 1, IM.insert n h m), Just n)
          case mcid of
            Nothing -> refuse "too many requests at once"
            Just cid -> atomically (writeTBQueue (tdQueue td) (TMCtl cid req'))
  where
    close = void (try (hClose h) :: IO (Either SomeException ()))
    refuse msg = void (writeCtl h (encodeResp (CtlErr msg))) >> close

canonicalSafe :: FilePath -> IO FilePath
canonicalSafe p = either (const p) id <$> (try (canonicalizePath p) :: IO (Either SomeException FilePath))

-- | Answer connection @cid@; with @close@ (or when the client has gone)
-- the connection is closed and forgotten.
ctlReply :: TermDrv -> Int -> CtlResp -> Bool -> IO ()
ctlReply td cid resp close = do
  (_, m) <- readIORef (tdConns td)
  forM_ (IM.lookup cid m) $ \h -> do
    ok <- writeCtl h (encodeResp resp)
    when (close || not ok) $ do
      void (try (hClose h) :: IO (Either SomeException ()))
      atomicModifyIORef' (tdConns td) (\(n, x) -> ((n, IM.delete cid x), ()))

------------------------------------------------------------------------------
-- Links and errors in output

-- | The file a path printed in a terminal names: as printed, then without
-- git's @a/@ / @b/@; @~@ is the home directory, a relative path is the
-- terminal's directory's. Only an existing regular file counts; the path
-- comes back canonical (what the open document will have).
resolveTermPath :: FilePath -> FilePath -> IO (Maybe FilePath)
resolveTermPath cwd p0 = go (pathAlternatives p0)
  where
    go [] = pure Nothing
    go (p : rest) = do
      full <- expand p
      ok <- either (const False) id <$> (try (doesFileExist full) :: IO (Either SomeException Bool))
      if ok then Just <$> canonicalSafe full else go rest
    expand p = case p of
      '~' : '/' : r -> (</> r) <$> getHomeDirectory
      _ | isAbsolute p -> pure p
        | null cwd -> (</> p) <$> getCurrentDirectory
        | otherwise -> pure (cwd </> p)

------------------------------------------------------------------------------
-- Filter Selection Through Command

-- | Run @cmd@ with the system shell in @dir@, @input@ on its standard
-- input, off the main thread; post its output ('TMFilter'). At most a
-- minute and 64 MiB of output; a non-zero status is a failure with the
-- first line it wrote to standard error.
runFilter :: TermDrv -> Int -> String -> T.Text -> FilePath -> IO ()
runFilter td gen cmd input dir0 = void . forkIO $ do
  dir <- if null dir0 then getCurrentDirectory else pure dir0
  r <- try (go dir) :: IO (Either SomeException (Either T.Text T.Text))
  let res = either (\e -> Left (T.pack ("Could not run the command: " ++ firstLine (show e)))) id r
  atomically (writeTBQueue (tdQueue td) (TMFilter gen res))
  where
    cap = 64 * 1024 * 1024
    go dir = do
      (Just hin, Just hout, Just herr, ph) <- createProcess (shell cmd)
        { cwd = Just dir, std_in = CreatePipe, std_out = CreatePipe, std_err = CreatePipe }
      mapM_ (`hSetBinaryMode` True) [hin, hout, herr]
      _ <- forkIO ((BS.hPut hin (TE.encodeUtf8 input) >> hClose hin) `catch` \(_ :: SomeException) -> pure ())
      errV <- newEmptyMVar
      outV <- newEmptyMVar
      _ <- forkIO ((readHead herr 4096 >>= putMVar errV) `catch` \(_ :: SomeException) -> putMVar errV BS.empty)
      _ <- forkIO ((readCapped hout cap >>= putMVar outV) `catch` \(_ :: SomeException) -> putMVar outV (BS.empty, False))
      mr <- timeout 60000000 $ do
        (out, over) <- takeMVar outV
        when over (terminateProcess ph)
        ec <- waitForProcess ph
        err <- takeMVar errV
        pure (out, over, ec, err)
      case mr of
        Nothing -> do
          terminateProcess ph
          pure (Left "The command ran for a minute and was stopped \x2014 nothing was replaced")
        Just (out, over, ec, err)
          | over -> pure (Left "The command wrote over 64 MiB \x2014 nothing was replaced")
          | otherwise -> pure $ case ec of
              ExitSuccess -> Right (TE.decodeUtf8With TEE.lenientDecode out)
              ExitFailure n ->
                let msg = T.strip (T.takeWhile (/= '\n') (TE.decodeUtf8With TEE.lenientDecode err))
                in Left (T.pack ("The command failed (exit " ++ show n ++ ")") <> (if T.null msg then "" else ": " <> T.take 200 msg))
    -- standard output: all of it, or give up past @n@ bytes (the flag)
    readCapped hd n = loop 0 []
      where
        loop k acc = do
          c <- BS.hGetSome hd 65536
          if BS.null c then pure (BS.concat (reverse acc), False)
          else if k + BS.length c > n then pure (BS.empty, True)
          else loop (k + BS.length c) (c : acc)
    -- standard error: its first @n@ bytes, the rest drained
    readHead hd n = loop 0 []
      where
        loop k acc = do
          c <- BS.hGetSome hd 65536
          if BS.null c then pure (BS.take n (BS.concat (reverse acc)))
          else loop (k + BS.length c) (if k >= n then acc else c : acc)
    firstLine = takeWhile (/= '\n')
