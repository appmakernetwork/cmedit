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
    -- * Process sampling and the report's clock (phase H3)
  , termClock
  , termSchedule
  , termTick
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
import Data.Time.Clock.POSIX (getPOSIXTime)
import Data.Time.LocalTime (TimeZone, getCurrentTimeZone, timeZoneMinutes)
import GHC.Clock (getMonotonicTime)
import qualified Data.Text as T
import System.Directory (doesFileExist, findExecutable, getCurrentDirectory)
import System.Environment (getEnvironment, lookupEnv)
import System.Exit (ExitCode(..))
import System.Info (os)
import System.Process (readCreateProcessWithExitCode, proc, CreateProcess(..))
import System.Timeout (timeout)

import Cmedit.Term (Pty, ptySupported, ptySpawn, ptyRead, ptyWrite, ptyResize, ptyPid, ptyForeground, ptySignal, ptyReap, ptyClose)
import Cmedit.TermTypes
import Cmedit.TermPanel (SampWant(..), TermClock(..))
import Cmedit.ProcStat (sampleTree)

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
  , tdSamp  :: !(IORef (IM.IntMap Samp))
      -- ^ The sampler's schedule, one entry per live terminal.
  , tdTimer :: !(IORef (Maybe (Double, TVar Bool)))
      -- ^ The sampler's timer and the monotonic time it is due: kept across
      -- loop iterations until it fires or what is due next changes.
  , tdReportAt  :: !(IORef Double)   -- ^ When the report was last regenerated (monotonic).
  , tdReportWas :: !(IORef Bool)     -- ^ The report was the active document at the last look.
  , tdZone  :: !(IORef (Double, Int))
      -- ^ The local zone's offset (seconds east) and when it was read; read
      -- again after 'zoneRefreshS' (daylight saving).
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
                     <*> newIORef IM.empty <*> newIORef Nothing <*> newIORef 0 <*> newIORef False
                     <*> newIORef (-1e9, 0)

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
-- every 'idleRefreshS' (every 'idleSampleS' while the report is open).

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
termSchedule td wants reportOpen report = do
  m <- readIORef (tdSamp td)
  if null wants && IM.null m && report == Nothing
    then writeIORef (tdTimer td) Nothing >> pure Nothing
    else do
      now <- getMonotonicTime
      let m' = IM.fromList [ (swId w, sampAdjust now reportOpen w (IM.lookup (swId w) m)) | w <- wants ]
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

-- | The timer fired: take the samples that are due. @fast@: the report is
-- the active document, so a running command is sampled twice as often.
termTick :: TermDrv -> [SampWant] -> Bool -> Bool -> IO [(Int, ProcSnapshot)]
termTick td wants reportOpen fast = do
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
            let gap = sampGap fast reportOpen w s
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
sampAdjust now reportOpen w ms = case ms of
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
          s { saBusy = False, saStage = 0, saDue = now + idleGap reportOpen w, saPoll = now + idleSampleS }
      -- the report was opened over an idle shell on the slow refresh
      | not (swBusy w) && saDue s > now + idleGap reportOpen w = s { saDue = now }
      | otherwise = s

-- | When a terminal next needs the timer: its next sample, or without
-- marks the next look at the foreground group if that is sooner.
sampDue :: SampWant -> Samp -> Double
sampDue w s | not (swMarks w) = min (saDue s) (saPoll s)
            | otherwise = saDue s

-- | The gap after a sample taken now: the ramp while a command is young,
-- then 'busySampleS' (half of it when @fast@: the report is the active
-- document); an idle shell's refresh otherwise.
sampGap :: Bool -> Bool -> SampWant -> Samp -> Double
sampGap fast reportOpen w s
  | saBusy s = case drop (saStage s) sampleRamp of
      (g : _) -> g
      [] -> if fast then busySampleS / 2 else busySampleS
  | otherwise = idleGap reportOpen w

-- How long an idle shell goes between samples.
idleGap :: Bool -> SampWant -> Double
idleGap reportOpen w
  | reportOpen && swMarks w = marksIdleS
  | reportOpen              = idleSampleS
  | swMarks w               = never
  | otherwise               = idleRefreshS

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
