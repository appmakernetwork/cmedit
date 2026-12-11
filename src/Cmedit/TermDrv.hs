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
  , OutQ(..)
  , emptyOutQ
  , outPush
  , outTake
  , outWritten
  , termInputCap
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
  , termSampleSoon
  , SampReq(..)
  , SampQ(..)
  , emptySampQ
  , sqRequest
  , sqTake
  , sqLanded
  , sqOutstanding
  , sampleLanded
  , samplesPending
  , requestFinalSample
  , MarkWait(..)
  , queueMarks
  , marksHead
  , popMarks
  , awaitMarks
  , takeAllMarks
  , dropMarks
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
  , TermStart(..)
  , privateDir
  , makePrivateIn
  , writePrivateFiles
  , privateDirOk
  , baseDirOk
  , baseFixable
  , cacheBase
    -- * The control socket and the coupling (phase H2)
  , ctlSocketPath
  , ctlReply
  , resolveTermPath
  , resolveLinkJob
  , resolveErrorsJob
  , runFilter
  , filterCommand
  , maxCtlConns
  , privateNote
  ) where

import Control.Concurrent (ThreadId, forkIOWithUnmask, killThread, threadDelay)
import Control.Concurrent.MVar (MVar, newEmptyMVar, putMVar, readMVar, takeMVar, tryPutMVar, tryReadMVar)
import Control.Concurrent.STM
import Control.Exception (IOException, SomeException, bracket, catch, finally, onException, try)
import Data.Bits ((.&.))
import Control.Monad (forM, forM_, unless, void, when)
import qualified Data.ByteString as BS
import Data.ByteString.Builder (Builder, intDec, string7)
import Data.IORef
import qualified Data.IntMap.Strict as IM
import Data.Maybe (catMaybes, fromMaybe)
import Data.Sequence (Seq, ViewL(..), viewl, (|>), (<|))
import qualified Data.Sequence as Seq
import Data.Time.Clock.POSIX (getPOSIXTime)
import Data.Time.LocalTime (TimeZone, getCurrentTimeZone, timeZoneMinutes)
import GHC.Clock (getMonotonicTime)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import GHC.Clock (getMonotonicTimeNSec)
import Numeric (showHex)
import qualified Data.Text.Encoding.Error as TEE
import System.Directory
  ( XdgDirectory(..), canonicalizePath, createDirectoryIfMissing, doesDirectoryExist
  , doesFileExist, findExecutable, getCurrentDirectory, getHomeDirectory, getXdgDirectory
  , removeDirectoryRecursive, removeFile )
import System.Environment (getEnvironment, getExecutablePath, lookupEnv)
import System.Exit (ExitCode(..))
import System.FilePath (isAbsolute, splitDirectories, takeDirectory, (</>))
import System.IO (Handle, IOMode(..), hClose, hSetBinaryMode, withBinaryFile)
import System.Info (os)
import System.Process
  ( readCreateProcessWithExitCode, proc, shell, CreateProcess(..), StdStream(..), createProcess
  , getPid, terminateProcess, waitForProcess, ProcessHandle )
import System.Timeout (timeout)

import Cmedit.CtlClient (readCtlFrame, writeCtl)
import Cmedit.CtlProto (CtlReq(..), CtlResp(..), decodeReq, encodeResp)
import Cmedit.Jobs (JobTable, newJobTable, startJobIn, cancelJobIn, forkBackground)
import Cmedit.ShellInteg (Integration(..), shellIntegration, shellKind)
import Cmedit.Term
  ( Pty, ptySupported, ptySpawn, ptyRead, ptyWrite, ptyResize, ptyPid, ptyForeground, ptySignal
  , ptySignalGroup, ptyGroupAlive
  , ptyReap, ptyClose
  , setPrivateMode, pathStat, currentUid, mkdirPrivate, writeNewPrivate
  , CtlServer, ctlListen, ctlAccept, ctlCloseServer )
import Cmedit.TermCouple (LinkAct(..), LinkReq(..), TermErr, editorCommand, pathAlternatives)
import Cmedit.Width (strCells, takeCells)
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
  | TMSample !Int !Int !Int !Bool !(Maybe ProcSnapshot)
      -- ^ The sampler read a process tree: the request's key, terminal id,
      -- shell pid, whether it is the last sample of an ending command
      -- ('requestFinalSample'), and the snapshot ('Nothing': it failed).
  | TMLink !LinkReq !(Maybe FilePath)
      -- ^ A link's path looked up off the main thread ('resolveLinkJob').
  | TMErrors !Bool !Int !(Maybe T.Text) ![TermErr] ![(FilePath, FilePath)]
      -- ^ The files errors from output name, looked up off the main thread
      -- ('resolveErrorsJob'): manual, terminal, command, the errors, the
      -- paths found (as printed, resolved).

-- | A live pty and its two threads: the reader posting its output and the
-- writer feeding it what the editor sends ('tiOut'), so the event loop
-- never waits on a child that is not reading.
data TermIO = TermIO
  { tiPty    :: !Pty
  , tiReader :: !ThreadId
  , tiWriter :: !ThreadId
  , tiOut    :: !(TVar OutQ)
  }

data TermDrv = TermDrv
  { tdPtys  :: !(IORef (IM.IntMap TermIO))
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
  , tdSlots :: !(IORef Int)
      -- ^ Control connections held: those being read ('serveConn') and
      -- those in 'tdConns'. At most 'maxCtlConns'; a connection past that is
      -- closed at once, before anything is read from it.
  , tdJobs :: !(JobTable ())
      -- ^ Filter Selection Through Command: one at a time, a newer one
      -- cancelling the older ('runFilter').
  , tdFilterDone :: !(IORef (Maybe (MVar ())))
      -- ^ Filled when the running filter job has stopped its command (its
      -- process group killed, the shell reaped): 'closeAllTerms' cancels
      -- the job and waits for this.
  , tdLookups :: !(JobTable Int)
      -- ^ Paths named by terminal output looked up off the main thread: the
      -- hover's (key -1; a newer one cancels the older), a click's (-2) and
      -- each terminal's errors (its id).
  , tdSampQ :: !(IORef SampQ)
      -- ^ The sampler's requests: one worker thread at a time reads the
      -- trees ('sampleTree') and posts 'TMSample's.
  , tdMarks :: !(IORef (IM.IntMap MarkWait))
      -- ^ Shell marks whose statistics fold waits for a sample
      -- ('queueMarks'): per terminal, in arrival order.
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
                     <*> newIORef 0 <*> newJobTable
                     <*> newIORef Nothing <*> newJobTable
                     <*> newIORef emptySampQ <*> newIORef IM.empty
                     <*> newIORef IM.empty

-- | How a terminal starts, from the config.
data SpawnOpts = SpawnOpts
  { soIntegration :: !Bool   -- ^ @terminal-integration@: load the shell-integration scripts.
  }

-- | The private directory, made on first use: @cmedit-<random>@ under
-- @$XDG_RUNTIME_DIR@ when that is a real directory of this user's that
-- nobody else can write to, else under the cache directory (checked the
-- same way). It is made in one step with mode @0700@ (an existing name is
-- never reused) and then checked with @lstat@: a real directory, not a
-- symlink, owned by this user, mode exactly @0700@ ('privateDirOk').
-- Anything else is refused ('Left' says why): then there is no control
-- socket and no shell integration.
privateDir :: TermDrv -> IO (Either String FilePath)
privateDir td = do
  cur <- readIORef (tdPrivate td)
  case cur of
    Just d -> pure (Right d)
    Nothing -> do
      uid <- currentUid
      rt <- lookupEnv "XDG_RUNTIME_DIR"
      rtOk <- case rt of
        Just d | isAbsolute d -> maybe False (baseDirOk uid) <$> pathStat d
        _ -> pure False
      base <- if rtOk then pure (Right (fromMaybe "" rt)) else
        getXdgDirectory XdgCache "cmedit" >>= cacheBase uid
      case base of
        Left why -> pure (Left why)
        Right b -> do
          md <- makePrivateIn b
          either (const (pure ())) (writeIORef (tdPrivate td) . Just) md
          pure md

-- | The cache directory @c@ as the base of the private one: made @0700@
-- when missing; when it is ours and only too permissive (the journal made
-- it first under a umask such as @002@, so it is @0775@) it is narrowed to
-- @0700@ ('baseFixable'), which costs the journal nothing. Checked by
-- @lstat@ afterwards like any base ('baseDirOk'); 'Left' says why not in a
-- few words. (A @chmod@ follows a symlink, but one planted between the
-- @lstat@ and it needs write access to the cache directory's parent, and
-- the check after it refuses the result anyway.)
cacheBase :: Int -> FilePath -> IO (Either String FilePath)
cacheBase uid c = do
  _ <- try (createDirectoryIfMissing True (takeDirectory c)) :: IO (Either SomeException ())
  st0 <- pathStat c
  case st0 of
    Nothing -> void (mkdirPrivate c)
    Just s0 | baseFixable uid s0 -> setPrivateMode c
    Just _ -> pure ()
  st <- pathStat c
  pure $ case st of
    Just s' | baseDirOk uid s' -> Right c
    Just s' | pstLink s' || not (pstDir s') -> Left (c ++ " is not a directory")
            | pstOwner s' /= uid -> Left (c ++ " belongs to another user")
            | otherwise -> Left (c ++ " is writable by others")
    Nothing -> Left ("cannot make " ++ c)

-- | A base directory that is ours and only too permissive: a real
-- directory owned by @uid@ that its group or others can write to.
baseFixable :: Int -> PathStat -> Bool
baseFixable uid st = pstDir st && not (pstLink st) && pstOwner st == uid && pstMode st .&. 0o022 /= 0

-- | The status note when there is no private directory: why first (what
-- the user can fix), the home directory as @~@ and a long path cut in its
-- middle (by cells), so it survives a narrow status bar; then what is off.
privateNote :: FilePath -> String -> T.Text
privateNote home why =
  T.pack (unwords (map shorten (words why)) ++ " \x2014 no shell integration or control socket")
  where
    shorten w
      | not (null home), home == w = "~"
      | not (null home), (home ++ "/") == take (length home + 1) w = shorten' ('~' : drop (length home) w)
      | otherwise = shorten' w
    shorten' w
      | strCells w <= 32 = w
      | otherwise = takeCells 12 w ++ "\x2026" ++ reverse (takeCells 19 (reverse w))

-- | Make a fresh private directory (@cmedit-@ and 64 random bits) in
-- @base@, which the caller has checked ('baseDirOk'), and check it.
makePrivateIn :: FilePath -> IO (Either String FilePath)
makePrivateIn base = attempt (8 :: Int)
  where
    attempt n | n <= 0 = pure (Left ("could not make a private directory in " ++ base))
    attempt n = do
      tag <- randomTag
      let d = base </> ("cmedit-" ++ tag)
      r <- mkdirPrivate d
      case r of
        Left _ -> attempt (n - 1)
        Right () -> do
          ok <- checkPrivate d
          if ok then pure (Right d) else pure (Left (d ++ " is not private (mode 0700, this user's)"))

-- | Is @d@ (by @lstat@) a private directory of the current user's?
checkPrivate :: FilePath -> IO Bool
checkPrivate d = do
  uid <- currentUid
  maybe False (privateDirOk uid) <$> pathStat d

-- | A private directory: a real directory (no symlink) owned by @uid@,
-- mode exactly @0700@.
privateDirOk :: Int -> PathStat -> Bool
privateDirOk uid st = pstDir st && not (pstLink st) && pstOwner st == uid && pstMode st .&. 0o7777 == 0o700

-- | A directory to make the private one in: a real directory owned by
-- @uid@ that neither its group nor others can write to.
baseDirOk :: Int -> PathStat -> Bool
baseDirOk uid st = pstDir st && not (pstLink st) && pstOwner st == uid && pstMode st .&. 0o022 == 0

-- | 16 hex digits from @/dev/urandom@ (the clock where there is none).
randomTag :: IO String
randomTag = randomHex 8

-- | @2n@ hex digits from @n@ bytes of @/dev/urandom@ (the clock where
-- there is none).
randomHex :: Int -> IO String
randomHex n = do
  r <- try (withBinaryFile "/dev/urandom" ReadMode (`BS.hGet` n)) :: IO (Either SomeException BS.ByteString)
  ns <- getMonotonicTimeNSec
  pure $ case r of
    Right bs | BS.length bs == n -> concatMap (\w -> let h = showHex w "" in if length h < 2 then '0' : h else h) (BS.unpack bs)
    _ -> showHex ns ""

-- | Write the integration's files under the private directory: each
-- subdirectory made @0700@ and checked like the directory itself, each
-- file new (an old copy is unlinked first, a symlink never followed) with
-- mode @0600@. 'False' when any of them could not be written.
writeIntegration :: FilePath -> Integration -> IO Bool
writeIntegration dir ig = writePrivateFiles dir [ (rel, TE.encodeUtf8 body) | (rel, body) <- igFiles ig ]

-- | 'writeIntegration' for any files (relative paths, no @..@).
writePrivateFiles :: FilePath -> [(FilePath, BS.ByteString)] -> IO Bool
writePrivateFiles dir files = do
  dirOk <- checkPrivate dir
  if not dirOk then pure False else and <$> mapM one files
  where
    one (rel, body)
      | ".." `elem` splitDirectories rel || isAbsolute rel = pure False
      | otherwise = do
          let path = dir </> rel
              subs = scanl1 (</>) (init (splitDirectories rel))
          okDirs <- and <$> mapM (\sub -> sub `seq` ensureDir (dir </> sub)) subs
          if not okDirs then pure False else do
            st <- pathStat path
            _ <- case st of
              Just _ -> try (removeFile path) :: IO (Either SomeException ())
              Nothing -> pure (Right ())
            either (const False) (const True) <$> writeNewPrivate path body
    ensureDir d = do
      st <- pathStat d
      case st of
        Nothing -> mkdirPrivate d >> checkPrivate d
        Just _ -> checkPrivate d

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

-- | A terminal that started: its pid, the program and directory it really
-- runs, the nonce its shell integration authenticates command lines with
-- ('Nothing': it runs without the integration) and a note for the status
-- line (the private directory could not be made safely).
data TermStart = TermStart
  { startPid   :: !Int
  , startProg  :: !FilePath
  , startDir   :: !FilePath
  , startNonce :: !(Maybe T.Text)
  , startNote  :: !(Maybe T.Text)
  }

-- | Start terminal @tid@: the shell in @dir@ (the current directory when
-- empty) at the grid's size, and its reader thread. Gives what started,
-- or why it could not start.
spawnTerm :: TermDrv -> SpawnOpts -> Int -> FilePath -> FilePath -> (Int, Int)
          -> IO (Either String TermStart)
spawnTerm td opts tid shell dir0 size = do
  dir <- if null dir0 then getCurrentDirectory else pure dir0
  rs <- resolveShell shell
  case rs of
    Left e -> pure (Left e)
    Right prog -> do
      env0 <- termEnv
      -- the private directory holds the integration's scripts and the
      -- control socket; one that cannot be made safely means neither
      let wantInteg = soIntegration opts && shellKind prog /= Nothing
      md <- privateDir td
      home <- either (const "") id <$> (try getHomeDirectory :: IO (Either SomeException FilePath))
      let note = case md of
            Left why -> Just (privateNote home why)
            _ -> Nothing
      -- shell integration: its scripts in the private directory, its
      -- arguments first, its variables over ours, and a nonce of its own
      -- (128 random bits) that it appends to the command lines it reports;
      -- a shell it does not know, or a script that cannot be written,
      -- starts plain
      integ <- if not wantInteg then pure Nothing else case md of
        Left _ -> pure Nothing
        Right d -> case shellIntegration prog d env0 of
          Nothing -> pure Nothing
          Just ig -> do
            ok <- writeIntegration d ig
            if not ok then pure Nothing else do
              nonce <- randomHex 16
              pure (Just (ig, nonce))
      -- the control socket: a cmedit started in the terminal (and $EDITOR,
      -- $VISUAL: git commit, crontab -e) opens its files here
      sock <- either (const (pure Nothing)) (const (ctlSocketPath td)) md
      exe <- try getExecutablePath :: IO (Either SomeException FilePath)
      let ctlEnv = case (sock, exe) of
            (Just sp, Right e) -> [("CMEDIT_SOCKET", sp), ("EDITOR", editorCommand e), ("VISUAL", editorCommand e)]
            _ -> []
          integEnv = maybe [] (\(ig, nonce) -> igEnv ig ++ [("CMEDIT_NONCE", nonce)]) integ
          env = overlayEnv (ctlEnv ++ integEnv) [ kv | kv@(k, _) <- env0, k /= "CMEDIT_NONCE" ]
          args = maybe [] (igArgs . fst) integ
      r <- ptySpawn prog args env dir size
      case r of
        Left e -> pure (Left e)
        Right p -> do
          out <- newTVarIO emptyOutQ
          wt <- forkBackground (writerLoop out p)
          rt <- forkBackground (readerLoop td tid p out)
          modifyIORef' (tdPtys td) (IM.insert tid (TermIO p rt wt out))
          pure (Right (TermStart (ptyPid p) prog dir (fmap (T.pack . snd) integ) note))

-- | The reader: output to the main loop until the child has gone; then the
-- input queue is closed (what waits is dropped, the writer ends) and the
-- exit is posted.
readerLoop :: TermDrv -> Int -> Pty -> TVar OutQ -> IO ()
readerLoop td tid p out = go
  where
    go = do
      bs <- ptyRead p
      if BS.null bs
        then do atomically (modifyTVar' out closeOutQ)
                st <- reap (40 :: Int)
                atomically (writeTBQueue (tdQueue td) (TMExit tid st))
        else atomically (writeTBQueue (tdQueue td) (TMOut tid bs)) >> go
    -- The output can end a moment before the child is reapable.
    reap n = do
      r <- ptyReap p
      case r of
        Just st -> pure st
        Nothing | n > 0 -> threadDelay 50000 >> reap (n - 1)
                | otherwise -> pure (-1)

-- | The writer: whatever the editor queued for the child, in order, a slice
-- at a time; it waits on the child (its own thread only) and ends once the
-- queue is closed and empty. A write that fails (the pty closed) just
-- drains the queue.
writerLoop :: TVar OutQ -> Pty -> IO ()
writerLoop out p = loop
  where
    loop = do
      mb <- atomically $ do
        q <- readTVar out
        case outTake outSlice q of
          Just (b, q') -> Just b <$ writeTVar out q'
          Nothing | oqClosed q -> pure Nothing
                  | otherwise -> retry
      forM_ mb $ \b -> do
        -- (an IOException only: a kill on close must end the thread)
        _ <- try (ptyWrite p b) :: IO (Either IOException ())
        atomically (modifyTVar' out (outWritten (BS.length b)))
        loop

withPty :: TermDrv -> Int -> (Pty -> IO ()) -> IO ()
withPty td tid f = do
  m <- readIORef (tdPtys td)
  forM_ (IM.lookup tid m) (f . tiPty)

-- | Queue bytes for terminal @tid@'s child (keys, a paste, the emulator's
-- replies) and return at once: its writer thread delivers them in order.
-- 'Just' the bytes already waiting when this would take the queue past
-- 'termInputCap' (the bytes are dropped whole: the child has stopped
-- reading); 'Nothing' otherwise, including a terminal that has gone.
writeTerm :: TermDrv -> Int -> BS.ByteString -> IO (Maybe Int)
writeTerm td tid bs = do
  m <- readIORef (tdPtys td)
  case IM.lookup tid m of
    Nothing -> pure Nothing
    Just ti -> atomically $ do
      q <- readTVar (tiOut ti)
      case outPush termInputCap bs q of
        Just q' -> Nothing <$ writeTVar (tiOut ti) q'
        Nothing | oqClosed q -> pure Nothing
                | otherwise -> pure (Just (oqBytes q))

-- | Input waiting for a terminal's child: the bytes not yet written (a
-- slice being written included), the chunks in order, and whether the
-- terminal has gone (nothing more is taken). Pure, so the cap and the order
-- are tested ("TermCoupleSpec").
data OutQ = OutQ
  { oqBytes  :: !Int
  , oqChunks :: !(Seq BS.ByteString)
  , oqClosed :: !Bool
  } deriving (Eq, Show)

emptyOutQ :: OutQ
emptyOutQ = OutQ 0 Seq.empty False

closeOutQ :: OutQ -> OutQ
closeOutQ q = q { oqChunks = Seq.empty, oqBytes = 0, oqClosed = True }

-- | The most input that waits for one terminal: the largest paste
-- ('Cmedit.Input.maxPasteBytes', 32 MiB) and room for keys and replies
-- beside it.
termInputCap :: Int
termInputCap = 32 * 1024 * 1024 + 64 * 1024

-- | The writer's slice: the waiting count goes down as the child takes it.
outSlice :: Int
outSlice = 64 * 1024

-- | Queue @bs@ behind what waits, unless that would pass @cap@ bytes (then
-- 'Nothing': the chunk is refused whole, never cut, so a bracketed paste
-- is never left open) or the queue is closed.
outPush :: Int -> BS.ByteString -> OutQ -> Maybe OutQ
outPush cap bs q
  | oqClosed q = Nothing
  | BS.null bs = Just q
  | oqBytes q + BS.length bs > cap = Nothing
  | otherwise = Just q { oqBytes = oqBytes q + BS.length bs, oqChunks = oqChunks q |> bs }

-- | The next slice to write (at most @n@ bytes of the first chunk); the
-- count stays until 'outWritten'.
outTake :: Int -> OutQ -> Maybe (BS.ByteString, OutQ)
outTake n q = case viewl (oqChunks q) of
  EmptyL -> Nothing
  c :< rest
    | BS.length c <= n -> Just (c, q { oqChunks = rest })
    | otherwise -> let (a, b) = BS.splitAt n c in Just (a, q { oqChunks = b <| rest })

-- | @k@ bytes were written (or dropped by a failed write).
outWritten :: Int -> OutQ -> OutQ
outWritten k q = q { oqBytes = max 0 (oqBytes q - k) }

resizeTerm :: TermDrv -> Int -> (Int, Int) -> (Int, Int) -> IO ()
resizeTerm td tid sz px = withPty td tid (\p -> ptyResize p sz px)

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
    Just ti -> let p = tiPty ti in case sig of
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
  forM_ (IM.lookup tid m) $ \ti -> do
    killThread (tiReader ti)
    killThread (tiWriter ti)
    atomically (modifyTVar' (tiOut ti) closeOutQ)
    ptyClose (tiPty ti)
  modifyIORef' (tdPtys td) (IM.delete tid)
  modifyIORef' (tdPaused td) (IM.delete tid)
  dropMarks td tid

-- | On the way out (also on SIGTERM/SIGHUP): every pty in parallel, so a
-- slow child costs one grace period, not one each, and a running filter
-- command, whose process group is stopped (SIGTERM, then SIGKILL) by its
-- own job's cleanup, which this waits for within the same grace.
closeAllTerms :: TermDrv -> IO ()
closeAllTerms td = do
  writeIORef (tdPaused td) IM.empty
  writeIORef (tdMarks td) IM.empty
  m <- atomicModifyIORef' (tdPtys td) (\x -> (IM.empty, x))
  fdone <- readIORef (tdFilterDone td)
  _ <- cancelJobIn (tdJobs td) ()
  dones <- forM (IM.elems m) $ \ti -> do
    v <- newEmptyMVar
    let shut = killThread (tiReader ti) >> killThread (tiWriter ti) >> ptyClose (tiPty ti)
    _ <- forkBackground ((try shut :: IO (Either SomeException ())) >> putMVar v ())
    pure v
  void (timeout 1500000 (mapM_ takeMVar dones >> mapM_ readMVar fdone))
  -- the control socket, and the clients still waiting (they see the end
  -- of the stream: the editor went away)
  mc <- atomicModifyIORef' (tdCtl td) (\x -> (Nothing, x))
  forM_ mc $ \(srv, _) -> void (try (ctlCloseServer srv) :: IO (Either SomeException ()))
  (_, conns) <- atomicModifyIORef' (tdConns td) (\(n, m) -> ((n, IM.empty), (n, m)))
  forM_ (IM.elems conns) $ \h -> closeQuiet h >> releaseSlot td
  md <- atomicModifyIORef' (tdPrivate td) (\x -> (Nothing, x))
  forM_ md $ \d -> (try (removeDirectoryRecursive d) :: IO (Either SomeException ())) >> pure ()

-- | The terminals (of those asked) whose foreground process group is not
-- the shell's own: a command runs there.
busyTerms :: TermDrv -> [Int] -> IO [Int]
busyTerms td tids = do
  m <- readIORef (tdPtys td)
  fmap catMaybes . forM tids $ \tid -> case IM.lookup tid m of
    Nothing -> pure Nothing
    Just ti -> do
      let p = tiPty ti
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
      _ <- forkBackground $ do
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

-- | The timer fired: ask for the samples that are due. @reportAct@: the
-- report is the active document (faster busy sampling and live idle
-- refresh; an inactive report tab does not keep idle shells sampling).
-- Only the foreground group is read here (an ioctl); the trees are read by
-- the sampler's worker ('sqRequest'), whose snapshots arrive as
-- 'TMSample's: a tree of thousands of processes costs the worker, never
-- the keys.
termTick :: TermDrv -> [SampWant] -> Bool -> IO ()
termTick td wants reportAct = do
  writeIORef (tdTimer td) Nothing
  now <- getMonotonicTime
  m <- readIORef (tdSamp td)
  ptys <- readIORef (tdPtys td)
  rs <- forM wants $ \w -> case (IM.lookup (swId w) m, IM.lookup (swId w) ptys) of
    (Just s, Just ti) -> do
      let p = tiPty ti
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
            requestSample td (swId w) (ptyPid p) fg False
            let gap = sampGap reportAct w s
                s' = s { saStage = saStage s + 1, saDue = now + gap, saPoll = now + pollGap }
            pure (Just (swId w, s'))
          else pure (Just (swId w, s { saPoll = now + pollGap }))
    _ -> pure Nothing
  let done = catMaybes rs
  modifyIORef' (tdSamp td) (\m0 -> foldr (\(i, s) -> IM.insert i s) m0 done)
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

------------------------------------------------------------------------------
-- The sampler's worker and the marks that wait for it

-- | One tree to read: the request's key, terminal, shell pid, foreground
-- group (read on the main thread when asked), and whether it is the last
-- sample of an ending command.
data SampReq = SampReq
  { srKey   :: !Int
  , srTid   :: !Int
  , srPid   :: !Int
  , srFg    :: !(Maybe Int)
  , srFinal :: !Bool
  } deriving (Eq, Show)

-- | The sampler's state: the next key, the requests not yet taken (in
-- order), per terminal the requests asked and not yet landed, and whether a
-- worker runs. Pure ("TermActivitySpec").
data SampQ = SampQ
  { sqNext    :: !Int
  , sqWait    :: !(Seq SampReq)
  , sqOut     :: !(IM.IntMap Int)
  , sqRunning :: !Bool
  } deriving (Eq, Show)

emptySampQ :: SampQ
emptySampQ = SampQ 0 Seq.empty IM.empty False

-- | Ask for a tree. A routine sample of a terminal that has one asked and
-- not landed is skipped (a slow tree is not read twice over); a final one
-- is always queued. Gives the key ('Nothing': skipped) and whether a worker
-- must be started.
sqRequest :: Int -> Int -> Maybe Int -> Bool -> SampQ -> (SampQ, (Maybe Int, Bool))
sqRequest tid pid fg final q
  | not final && sqOutstanding tid q > 0 = (q, (Nothing, False))
  | otherwise =
      let k = sqNext q
          q' = q { sqNext = k + 1, sqWait = sqWait q |> SampReq k tid pid fg final
                 , sqOut = IM.insertWith (+) tid 1 (sqOut q), sqRunning = True }
      in (q', (Just k, not (sqRunning q)))

-- | The worker's next request; none left stops it (atomically with the
-- check, so a request asked meanwhile starts a new one).
sqTake :: SampQ -> (SampQ, Maybe SampReq)
sqTake q = case viewl (sqWait q) of
  EmptyL -> (q { sqRunning = False }, Nothing)
  r :< rest -> (q { sqWait = rest }, Just r)

-- | A sample of terminal @tid@ landed in the main loop.
sqLanded :: Int -> SampQ -> SampQ
sqLanded tid q = q { sqOut = IM.update (\n -> if n <= 1 then Nothing else Just (n - 1)) tid (sqOut q) }

-- | Samples of terminal @tid@ asked and not yet landed.
sqOutstanding :: Int -> SampQ -> Int
sqOutstanding tid q = IM.findWithDefault 0 tid (sqOut q)

-- | Queue a tree read; start the worker when none runs.
requestSample :: TermDrv -> Int -> Int -> Maybe Int -> Bool -> IO (Maybe Int)
requestSample td tid pid fg final = do
  (mk, start) <- atomicModifyIORef' (tdSampQ td) (sqRequest tid pid fg final)
  when start (void (forkBackground (sampler td)))
  pure mk

-- | The worker: reads the trees asked for, oldest first, posting each, and
-- ends when there are none (one worker at a time: 'sqRunning').
sampler :: TermDrv -> IO ()
sampler td = loop `onException` atomicModifyIORef' (tdSampQ td) (\q -> (q { sqRunning = False }, ()))
  where
    loop = do
      mr <- atomicModifyIORef' (tdSampQ td) sqTake
      forM_ mr $ \r -> do
        sn <- try (sampleTree (srPid r) (srFg r)) :: IO (Either SomeException ProcSnapshot)
        atomically (writeTBQueue (tdQueue td) (TMSample (srKey r) (srTid r) (srPid r) (srFinal r) (either (const Nothing) Just sn)))
        loop

-- | A 'TMSample' reached the main loop: count it landed, and say whether it
-- is still wanted (its terminal is the same shell; a restarted or closed
-- one's is dropped).
sampleLanded :: TermDrv -> Int -> Int -> IO Bool
sampleLanded td tid pid = do
  atomicModifyIORef' (tdSampQ td) (\q -> (sqLanded tid q, ()))
  m <- readIORef (tdPtys td)
  pure (maybe False ((== pid) . ptyPid . tiPty) (IM.lookup tid m))

-- | Samples of terminal @tid@ asked and not yet landed.
samplesPending :: TermDrv -> Int -> IO Int
samplesPending td tid = sqOutstanding tid <$> readIORef (tdSampQ td)

-- | The last sample of a command whose end mark has arrived, asked of the
-- worker (the foreground group read here); its key, which the waiting
-- marks remember ('awaitMarks'). 'Nothing': the terminal has gone.
requestFinalSample :: TermDrv -> Int -> IO (Maybe Int)
requestFinalSample td tid = do
  m <- readIORef (tdPtys td)
  case IM.lookup tid m of
    Nothing -> pure Nothing
    Just ti -> do
      let p = tiPty ti
      fg <- ptyForeground p
      requestSample td tid (ptyPid p) fg True

-- | Shell marks of one terminal that wait to be folded into its
-- statistics: batches in arrival order, each with the driver's clock when
-- it came, and the key of the final sample the first one waits for.
data MarkWait = MarkWait
  { mwBatches :: !(Seq (TermClock, [(Int, ShellMark)]))
  , mwAwait   :: !(Maybe Int)
  }

-- | Put a batch of marks behind those of the terminal that wait.
queueMarks :: TermDrv -> Int -> TermClock -> [(Int, ShellMark)] -> IO ()
queueMarks td tid clk marks = modifyIORef' (tdMarks td) $ \m ->
  let mw = IM.findWithDefault (MarkWait Seq.empty Nothing) tid m
  in IM.insert tid mw { mwBatches = mwBatches mw |> (clk, marks) } m

-- | The terminal's first waiting batch and the sample key it waits for.
marksHead :: TermDrv -> Int -> IO (Maybe (TermClock, [(Int, ShellMark)], Maybe Int))
marksHead td tid = do
  m <- readIORef (tdMarks td)
  pure $ case IM.lookup tid m of
    Just mw | (clk, ms) :< _ <- viewl (mwBatches mw) -> Just (clk, ms, mwAwait mw)
    _ -> Nothing

-- | The first batch was folded.
popMarks :: TermDrv -> Int -> IO ()
popMarks td tid = modifyIORef' (tdMarks td) (IM.update pop tid)
  where
    pop mw = case viewl (mwBatches mw) of
      _ :< rest | not (Seq.null rest) -> Just (MarkWait rest Nothing)
      _ -> Nothing

-- | The first batch waits for the sample with this key.
awaitMarks :: TermDrv -> Int -> Int -> IO ()
awaitMarks td tid k = modifyIORef' (tdMarks td) (IM.adjust (\mw -> mw { mwAwait = Just k }) tid)

-- | Every waiting batch of the terminal, removed (its shell has exited).
takeAllMarks :: TermDrv -> Int -> IO [(TermClock, [(Int, ShellMark)])]
takeAllMarks td tid = atomicModifyIORef' (tdMarks td) $ \m ->
  (IM.delete tid m, maybe [] (foldr (:) [] . mwBatches) (IM.lookup tid m))

-- | Forget the terminal's waiting marks (it was closed).
dropMarks :: TermDrv -> Int -> IO ()
dropMarks td tid = modifyIORef' (tdMarks td) (IM.delete tid)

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
        Left _ -> pure Nothing
        Right d -> do
          let path = d </> "ctl"
          r <- try (ctlListen path) :: IO (Either SomeException (Either String CtlServer))
          case r of
            Right (Right srv) -> do
              writeIORef (tdCtl td) (Just (srv, path))
              _ <- forkBackground (acceptLoop td srv)
              pure (Just path)
            _ -> pure Nothing

-- | Accept until the server is closed ('ctlCloseServer' wakes the accept
-- with an error); each connection is served on its own thread, at most
-- 'maxCtlConns' at once counting those waiting for their tab ('tdSlots'):
-- one past that is closed before a byte of it is read.
acceptLoop :: TermDrv -> CtlServer -> IO ()
acceptLoop td srv = do
  r <- try (ctlAccept srv) :: IO (Either SomeException Handle)
  case r of
    Left _ -> pure ()
    Right h -> do
      ok <- atomicModifyIORef' (tdSlots td) (\n -> if n >= maxCtlConns then (n, False) else (n + 1, True))
      if ok then void (forkBackground (serveConn td h)) else closeQuiet h
      acceptLoop td srv

closeQuiet :: Handle -> IO ()
closeQuiet h = void (try (hClose h) :: IO (Either SomeException ()))

-- | Give back a connection's slot ('tdSlots').
releaseSlot :: TermDrv -> IO ()
releaseSlot td = atomicModifyIORef' (tdSlots td) (\n -> (max 0 (n - 1), ()))

-- | One connection: one frame, within 10 s (read in bounded chunks, so the
-- memory it takes is what actually arrived, not what its header claims). A
-- connection that sends nothing (the stale-socket probe of 'ctlListen') is
-- closed quietly; a malformed frame is answered with an error. A request
-- goes to the main loop with its own id, the path of an open made
-- absolute-canonical (relative paths are refused) so it matches the open
-- document's; its slot then belongs to 'tdConns' until 'ctlReply' closes it.
serveConn :: TermDrv -> Handle -> IO ()
serveConn td h = do
  handed <- serve `catch` \(_ :: SomeException) -> pure False
  unless handed (closeQuiet h >> releaseSlot td)
  where
    serve = do
      mf <- timeout 10000000 (readCtlFrame h)
      case mf of
        Nothing -> pure False
        Just Nothing -> pure False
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
              cid <- atomicModifyIORef' (tdConns td) $ \(n, m) -> ((n + 1, IM.insert n h m), n)
              atomically (writeTBQueue (tdQueue td) (TMCtl cid req'))
              pure True
    refuse msg = False <$ writeCtl h (encodeResp (CtlErr msg))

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
      closeQuiet h
      had <- atomicModifyIORef' (tdConns td) (\(n, x) -> ((n, IM.delete cid x), IM.member cid x))
      when had (releaseSlot td)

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
      -- (IOExceptions only: a newer lookup's cancel must stop this one)
      ok <- either (const False) id <$> (try (doesFileExist full) :: IO (Either IOException Bool))
      if ok then Just . either (const full) id <$> (try (canonicalizePath full) :: IO (Either IOException FilePath))
            else go rest
    expand p = case p of
      '~' : '/' : r -> (</> r) <$> getHomeDirectory
      _ | isAbsolute p -> pure p
        | null cwd -> (</> p) <$> getCurrentDirectory
        | otherwise -> pure (cwd </> p)

-- | Look a link's path up off the main thread (a dead network mount must
-- not stall the keys); the answer arrives as 'TMLink'. A newer hover's
-- lookup cancels an older one's (its answer would be dropped anyway).
resolveLinkJob :: TermDrv -> LinkReq -> FilePath -> FilePath -> IO ()
resolveLinkJob td req cwd p = void . startJobIn (tdLookups td) (if lkAct req == LinkHover then -1 else -2) $ do
  found <- resolveTermPath cwd p
  atomically (writeTBQueue (tdQueue td) (TMLink req found))

-- | Look up the files errors from output name (each distinct path once,
-- the caller's list) off the main thread; the answer arrives as
-- 'TMErrors'. A newer scan of the same terminal cancels the older.
resolveErrorsJob :: TermDrv -> Bool -> Int -> Maybe T.Text -> FilePath -> [TermErr] -> [FilePath] -> IO ()
resolveErrorsJob td manual tid cmd cwd errs paths = void . startJobIn (tdLookups td) tid $ do
  found <- forM paths $ \p -> (,) p <$> resolveTermPath cwd p
  atomically (writeTBQueue (tdQueue td) (TMErrors manual tid cmd errs [ (p, fp) | (p, Just fp) <- found ]))

------------------------------------------------------------------------------
-- Filter Selection Through Command

-- | Run @cmd@ with the system shell in @dir@, @input@ on its standard
-- input, off the main thread (a job of 'tdJobs': a newer filter cancels an
-- older one, whose process group is then stopped); post its output
-- ('TMFilter'). At most a minute and 64 MiB of output ('filterCommand').
runFilter :: TermDrv -> Int -> String -> T.Text -> FilePath -> IO ()
runFilter td gen cmd input dir0 = do
  done <- newEmptyMVar
  writeIORef (tdFilterDone td) (Just done)
  void . startJobIn (tdJobs td) () $ (do
    dir <- if null dir0 then getCurrentDirectory else pure dir0
    res <- filterCommand filterLimitUs filterCapBytes cmd input dir
    atomically (writeTBQueue (tdQueue td) (TMFilter gen res))) `finally` void (tryPutMVar done ())

filterLimitUs, filterCapBytes :: Int
filterLimitUs = 60000000
filterCapBytes = 64 * 1024 * 1024

-- | Run @cmd@ (@sh -c@) in @dir@ with @input@ on its standard input: its
-- output, or why not (a non-zero status, with the first line it wrote to
-- standard error; more than @limitUs@; more than @cap@ bytes of output).
--
-- The command is its own process group. Whatever way it ends that is not a
-- clean finish (the time limit, the cap, an exception, the job cancelled)
-- the whole group gets SIGTERM, then SIGKILL after a short grace, so a
-- grandchild (@sh -c 'sleep 120'@) does not outlive it holding the pipes;
-- the group is signalled before the shell is reaped, so its id cannot have
-- been reused. On every path all three pipes are closed, the helper
-- threads stopped and the shell reaped (by its own waiter thread: a
-- blocking @waitpid@ cannot be interrupted by the time limit).
filterCommand :: Int -> Int -> String -> T.Text -> FilePath -> IO (Either T.Text T.Text)
filterCommand limitUs cap cmd input dir = do
  r <- try (bracket start stop run) :: IO (Either SomeException (Either T.Text T.Text))
  pure (either (\e -> Left (T.pack ("Could not run the command: " ++ firstLine (show e)))) id r)
  where
    start = do
      (Just hin, Just hout, Just herr, ph) <- createProcess (shell cmd)
        { cwd = Just dir, std_in = CreatePipe, std_out = CreatePipe, std_err = CreatePipe
        , create_group = True }
      let closeAll = mapM_ closeQuiet [hin, hout, herr]
      (do mapM_ (`hSetBinaryMode` True) [hin, hout, herr]
          mpid <- getPid ph
          exitV <- newEmptyMVar
          outV <- newEmptyMVar
          errV <- newEmptyMVar
          clean <- newIORef False
          _ <- forkU ((try (waitForProcess ph) :: IO (Either SomeException ExitCode))
                              >>= void . tryPutMVar exitV . either (const (ExitFailure (-1))) id)
          writer <- forkU ((BS.hPut hin (TE.encodeUtf8 input) >> hClose hin) `catch` \(_ :: SomeException) -> pure ())
          errT <- forkU ((readHead herr 4096 >>= putMVar errV) `catch` \(_ :: SomeException) -> void (tryPutMVar errV BS.empty))
          outT <- forkU ((readCapped hout >>= putMVar outV) `catch` \(_ :: SomeException) -> void (tryPutMVar outV (BS.empty, False)))
          pure (FProc hin hout herr ph (maybe 0 fromIntegral mpid) exitV outV errV clean [writer, errT, outT]))
        `onException` (terminateProcess ph >> closeAll)
    run fp = do
      mr <- timeout limitUs $ do
        (out, over) <- takeMVar (fpOut fp)
        if over then pure Nothing else do
          ec <- readMVar (fpExit fp)
          -- standard error is drained by now unless something the command
          -- started still holds it
          err <- fromMaybe BS.empty <$> timeout 1000000 (takeMVar (fpErrV fp))
          pure (Just (out, ec, err))
      case mr of
        Nothing -> pure (Left (T.pack ("The command ran for " ++ fmtLimit ++ " and was stopped \x2014 nothing was replaced")))
        Just Nothing -> pure (Left (T.pack ("The command wrote over " ++ show (cap `div` (1024 * 1024)) ++ " MiB \x2014 nothing was replaced")))
        Just (Just (out, ec, err)) -> do
          writeIORef (fpClean fp) True
          pure $ case ec of
            ExitSuccess -> Right (TE.decodeUtf8With TEE.lenientDecode out)
            ExitFailure n ->
              let msg = T.strip (T.takeWhile (/= '\n') (TE.decodeUtf8With TEE.lenientDecode err))
              in Left (T.pack ("The command failed (exit " ++ show n ++ ")") <> (if T.null msg then "" else ": " <> T.take 200 msg))
    stop fp = do
      clean <- readIORef (fpClean fp)
      unless clean (stopGroup fp)
      mapM_ killThread (fpThreads fp)
      mapM_ closeQuiet [fpIn fp, fpOutH fp, fpErr fp]
      -- reaped by the waiter; the group was killed, so this is prompt
      void (timeout 2000000 (readMVar (fpExit fp)))
    -- SIGTERM to the group, a grace, then SIGKILL (a process that ignores
    -- SIGTERM, or one still holding the pipes after the shell went)
    stopGroup fp = do
      let sig s = do
            ok <- ptySignalGroup (fpPid fp) s
            unless ok (void (try (terminateProcess (fpPh fp)) :: IO (Either SomeException ())))
      sig PSTerm
      _ <- timeout 300000 (readMVar (fpExit fp))
      sig PSKill
    fmtLimit | limitUs >= 60000000 && limitUs < 120000000 = "a minute"
             | otherwise = show (limitUs `div` 1000000) ++ " s"
    -- standard output: all of it, or give up past @cap@ bytes (the flag)
    readCapped hd = loop 0 []
      where
        loop k acc = do
          c <- BS.hGetSome hd 65536
          if BS.null c then pure (BS.concat (reverse acc), False)
          else if k + BS.length c > cap then pure (BS.empty, True)
          else loop (k + BS.length c) (c : acc)
    -- standard error: its first @n@ bytes, the rest drained
    readHead hd n = loop 0 []
      where
        loop k acc = do
          c <- BS.hGetSome hd 65536
          if BS.null c then pure (BS.take n (BS.concat (reverse acc)))
          else loop (k + BS.length c) (if k >= n then acc else c : acc)
    firstLine = takeWhile (/= '\n')
    -- the helpers start unmasked (they are forked inside 'bracket''s
    -- acquire), so stopping them lands at once
    forkU act = forkIOWithUnmask (\unmask -> unmask act)

-- A running filter command: its pipes, process, pid (its group's id),
-- the waiter's exit code, the readers' results, whether it finished
-- cleanly, and its helper threads.
data FProc = FProc
  { fpIn      :: !Handle
  , fpOutH    :: !Handle
  , fpErr     :: !Handle
  , fpPh      :: !ProcessHandle
  , fpPid     :: !Int
  , fpExit    :: !(MVar ExitCode)
  , fpOut     :: !(MVar (BS.ByteString, Bool))
  , fpErrV    :: !(MVar BS.ByteString)
  , fpClean   :: !(IORef Bool)
  , fpThreads :: ![ThreadId]
  }
