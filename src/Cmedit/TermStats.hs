{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case -funfolding-use-threshold=20 #-}
-- | What has been running in one terminal: the model behind the Terminal
-- Activity report (plan 0046 §7).
--
-- Two streams feed it. 'statsMark' takes the shell-integration marks
-- (OSC 133), which give exact command boundaries, the command line and the
-- exit status. 'statsSample' takes a 'ProcSnapshot' of the shell's process
-- tree, which gives memory and CPU. Until a mark has been seen the
-- boundaries come from the samples instead: a command runs while the pty's
-- foreground process group is not the shell's.
--
-- Samples arrive at irregular intervals (a ramp of 50 ms .. 1 s), so every
-- average is weighted by time and every CPU figure is a tick delta over the
-- real interval.
--
-- Everything is bounded: finished runs by the cap given to 'emptyStats'
-- ('pushHist'), sparklines by 'sparkCap', the per-run process table by
-- 'maxRunProcs', the per-program aggregates by 'maxPrograms', and the
-- per-pid tick table is rebuilt from each snapshot. All fields are strict
-- and 'statsSample' forces what it stores, so a long-running command does
-- not build thunks whatever the optimisation level.
--
-- Pure; a leaf apart from "Cmedit.TermTypes" and "Cmedit.History".
module Cmedit.TermStats
  ( TermStats
  , CmdRun(..)
  , ProcSummary(..)
  , LiveProc(..)
  , emptyStats
  , statsMark
  , statsSample
  , statsRuns
  , statsCurrent
  , statsLive
  , statsShell
  , statsBusy
  , sparkline
  , fmtBytes
  , fmtDuration
    -- * Beyond the contract
  , ProgAgg(..)
  , statsPrograms
  , paAvgWall
  , paAvgPeak
  , statsEnd
  , statsSetCwd
  , statsHasMarks
  , statsFinished
  , statsLastSample
  , sparkCap
  , maxRunProcs
  , maxPrograms
  ) where

import Data.Foldable (foldl', toList)
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (find, sortBy)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust)
import Data.Ord (Down(..), comparing)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.History (pushHist)
import Cmedit.TermTypes

-- | One command: finished ('crEnd' is 'Just') or still running.
data CmdRun = CmdRun
  { crId        :: !Int
  , crCmd       :: !Text
  , crCwd       :: !Text
  , crStart     :: !Double          -- ^ Monotonic seconds.
  , crEnd       :: !(Maybe Double)
  , crStartWall :: !Double          -- ^ POSIX seconds, for display.
  , crExit      :: !(Maybe Int)
  , crPeakRss   :: !Int             -- ^ Bytes: the largest sum over the command's processes, or one process's VmHWM if larger.
  , crAvgRss    :: !Int             -- ^ Bytes, weighted by time.
  , crCpuSecs   :: !Double
  , crPeakCpu   :: !Double          -- ^ Percent of one core.
  , crSamples   :: !Int
  , crRssSpark  :: !(Seq Int)       -- ^ Oldest first; at most 'sparkCap'.
  , crCpuSpark  :: !(Seq Int)       -- ^ Percent, oldest first; at most 'sparkCap'.
  , crProcs     :: ![ProcSummary]   -- ^ By peak memory, largest first; at most 'maxRunProcs'.
  , crLine      :: !(Maybe Int)     -- ^ Absolute line of the command's output start.
  , crExact     :: !Bool            -- ^ Boundaries from shell integration, not the heuristic.
  , crTrusted   :: !Bool
    -- ^ 'crCmd' came from the shell integration, authenticated by the
    -- terminal's nonce ('MarkExec'): only such a line is run again as is.
  } deriving (Eq, Show)

-- | One process seen during a command.
data ProcSummary = ProcSummary
  { prPid     :: !Int
  , prName    :: !Text
  , prCmdline :: !Text
  , prPeakRss :: !Int
  , prCpuSecs :: !Double
  , prFirst   :: !Double   -- ^ Monotonic seconds: when it started, or the command's start if it is older.
  , prLast    :: !Double   -- ^ Monotonic seconds of the last sample that held it.
  , prAlive   :: !Bool     -- ^ It was in the command's last sample.
  } deriving (Eq, Show)

-- | One process of the last sample.
data LiveProc = LiveProc
  { lpSample :: !ProcSample
  , lpCpuPct :: !Double    -- ^ Percent of one core over the last interval.
  , lpAge    :: !Double    -- ^ Seconds since it started (an estimate, see 'statsSample').
  , lpDepth  :: !Int       -- ^ 0 for a child of the shell.
  } deriving (Eq, Show)

-- | A program (by @comm@) across every finished command of the terminal,
-- including commands the history cap has dropped.
data ProgAgg = ProgAgg
  { paName     :: !Text
  , paRuns     :: !Int      -- ^ Commands it appeared in.
  , paWall     :: !Double   -- ^ Total seconds it was running.
  , paMaxPeak  :: !Int      -- ^ The largest per-process peak, bytes.
  , paSumPeak  :: !Int      -- ^ Sum of its peak in each command that has memory data.
  , paMemRuns  :: !Int      -- ^ Commands that have memory data for it.
  , paCpuSecs  :: !Double
  , paFailed   :: !Int      -- ^ Of 'paRuns', commands with a non-zero exit status.
  , paLastId   :: !Int      -- ^ 'crId' of the last command it appeared in.
  } deriving (Eq, Show)

-- | Average seconds per command.
paAvgWall :: ProgAgg -> Double
paAvgWall a = if paRuns a > 0 then paWall a / fromIntegral (paRuns a) else 0

-- | Average of the per-command peak, bytes.
paAvgPeak :: ProgAgg -> Int
paAvgPeak a = if paMemRuns a > 0 then paSumPeak a `div` paMemRuns a else 0

-- | Samples a sparkline keeps.
sparkCap :: Int
sparkCap = 120

-- | Processes a finished command keeps.
maxRunProcs :: Int
maxRunProcs = 32

-- | Processes tracked while a command runs (dead ones go first).
maxTrackedProcs :: Int
maxTrackedProcs = 256

-- | Program names the aggregate keeps (the least recently seen go first).
maxPrograms :: Int
maxPrograms = 512

-- | Characters of a command line kept.
maxCmdChars :: Int
maxCmdChars = 2000

-- An interval shorter than this gives no CPU percentage (the tick is 10 ms).
minPctDt :: Double
minPctDt = 0.02

-- An interval shorter than this cannot set the peak CPU percentage.
minPeakDt :: Double
minPeakDt = 0.08

data PidPrev = PidPrev { ppTicks :: !Int, ppStart :: !Int }

-- The command that is running.
data Cur = Cur
  { cuId       :: !Int
  , cuCmd      :: !Text
  , cuCwd      :: !Text
  , cuStart    :: !Double
  , cuWall     :: !Double
  , cuLine     :: !(Maybe Int)
  , cuExact    :: !Bool
  , cuTrusted  :: !Bool      -- the command line is authenticated (see 'crTrusted')
  , cuPgid     :: !Int       -- heuristic runs: the foreground group; else 0
  , cuBorn     :: !Double    -- a process that started after this belongs to the run
  , cuPeakSum  :: !Int
  , cuHwm      :: !Int
  , cuInt      :: !Double    -- integral of rss dt up to cuLastT
  , cuFirstT   :: !Double
  , cuLastT    :: !Double
  , cuLastRss  :: !Int
  , cuCpu      :: !Double
  , cuPeakCpu  :: !Double
  , cuSamples  :: !Int
  , cuRssSpark :: !(Seq Int) -- newest first
  , cuCpuSpark :: !(Seq Int)
  , cuProcs    :: !(IM.IntMap ProcSummary)
  }

-- | One terminal's command history.
data TermStats = TermStats
  { tsCap      :: !Int
  , tsRuns     :: !(Seq CmdRun)          -- newest first, at most tsCap
  , tsCur      :: !(Maybe Cur)
  , tsNextId   :: !Int
  , tsMarks    :: !Bool
  , tsCwd      :: !Text
  , tsPrev     :: !(IM.IntMap PidPrev)   -- the last snapshot's ticks, by pid
  , tsHavePrev :: !Bool
  , tsPrevT    :: !Double
  , tsOff      :: !Double                -- boot clock minus monotonic clock, a lower bound
  , tsHaveOff  :: !Bool
  , tsLast     :: ![ProcSample]
  , tsLastSn   :: !(Maybe ProcSnapshot)  -- the last snapshot, without its processes
  , tsPct      :: !(IM.IntMap Double)
  , tsProgs    :: !(M.Map Text ProgAgg)  -- at most maxPrograms
  , tsFinished :: !Int
  }

-- | An empty history that keeps at most this many finished commands.
emptyStats :: Int -> TermStats
emptyStats cap = TermStats
  { tsCap = max 0 cap, tsRuns = Seq.empty, tsCur = Nothing, tsNextId = 1
  , tsMarks = False, tsCwd = T.empty
  , tsPrev = IM.empty, tsHavePrev = False, tsPrevT = 0
  , tsOff = 0, tsHaveOff = False
  , tsLast = [], tsLastSn = Nothing, tsPct = IM.empty
  , tsProgs = M.empty, tsFinished = 0 }

-- | Finished commands, newest first.
statsRuns :: TermStats -> [CmdRun]
statsRuns = toList . tsRuns

-- | The command that is running, with its figures so far.
statsCurrent :: TermStats -> Maybe CmdRun
statsCurrent ts = curToRun Nothing Nothing <$> tsCur ts

-- | A command is running.
statsBusy :: TermStats -> Bool
statsBusy ts = case tsCur ts of
  Just _  -> True
  Nothing -> False

-- | A shell-integration mark has been seen, so marks own the boundaries.
statsHasMarks :: TermStats -> Bool
statsHasMarks = tsMarks

-- | Commands finished since the terminal started (the history cap does not
-- lower this).
statsFinished :: TermStats -> Int
statsFinished = tsFinished

-- | The last snapshot folded in, with an empty process list (use
-- 'statsLive' and 'statsShell' for the processes).
statsLastSample :: TermStats -> Maybe ProcSnapshot
statsLastSample = tsLastSn

-- | Per-program aggregates, largest peak first.
statsPrograms :: TermStats -> [ProgAgg]
statsPrograms = sortBy (comparing (\a -> (Down (paMaxPeak a), Down (paWall a), paName a))) . M.elems . tsProgs

-- | Tell the model the working directory (from OSC 7), for commands the
-- heuristic starts.
statsSetCwd :: Text -> TermStats -> TermStats
statsSetCwd cwd ts
  | cwd == tsCwd ts = ts
  | otherwise       = ts { tsCwd = T.copy cwd }

-- | Close the running command, if any: the shell exited or the terminal was
-- closed. Monotonic now, exit status when known.
statsEnd :: Double -> Maybe Int -> TermStats -> TermStats
statsEnd = finishCur

------------------------------------------------------------------------------
-- Marks

-- | Fold one shell mark: monotonic now, wall now, absolute line, the mark,
-- the working directory.
statsMark :: Double -> Double -> Int -> ShellMark -> Text -> TermStats -> TermStats
statsMark mono wall line mark cwd ts0 =
  let ts1 = statsSetCwd cwd ts0 { tsMarks = True }
  in case mark of
       MarkPrompt   -> finishCur mono Nothing ts1
       MarkInput _  -> finishCur mono Nothing ts1
       MarkDone st  -> finishCur mono st ts1
       MarkExec cmd ok ->
         let ts2 = finishCur mono Nothing ts1
             !c0 = newCur (tsNextId ts2) (maybe T.empty cleanCmd cmd) (tsCwd ts2)
                          mono wall (Just line) True 0 (mono - 0.5)
             !c  = c0 { cuTrusted = ok && isJust cmd }
         in ts2 { tsCur = Just c, tsNextId = tsNextId ts2 + 1 }

cleanCmd :: Text -> Text
cleanCmd = T.copy . T.take maxCmdChars . T.strip

newCur :: Int -> Text -> Text -> Double -> Double -> Maybe Int -> Bool -> Int -> Double -> Cur
newCur i cmd cwd mono wall line exact pgid born = Cur
  { cuId = i, cuCmd = cmd, cuCwd = cwd, cuStart = mono, cuWall = wall
  , cuLine = line, cuExact = exact, cuTrusted = False, cuPgid = pgid, cuBorn = born
  , cuPeakSum = 0, cuHwm = 0, cuInt = 0, cuFirstT = mono, cuLastT = mono
  , cuLastRss = 0, cuCpu = 0, cuPeakCpu = 0, cuSamples = 0
  , cuRssSpark = Seq.empty, cuCpuSpark = Seq.empty, cuProcs = IM.empty }

finishCur :: Double -> Maybe Int -> TermStats -> TermStats
finishCur now st ts = case tsCur ts of
  Nothing -> ts
  Just c  ->
    let end  = max now (cuStart c)
        !run = curToRun (Just end) st c
        !pg  = addPrograms end st c (tsProgs ts)
    in ts { tsCur = Nothing, tsRuns = pushHist (tsCap ts) run (tsRuns ts)
          , tsProgs = pg, tsFinished = tsFinished ts + 1 }

curToRun :: Maybe Double -> Maybe Int -> Cur -> CmdRun
curToRun mEnd st c =
  let endT  = maybe (cuLastT c) (max (cuLastT c)) mEnd
      total = endT - cuFirstT c
      integ = cuInt c + fromIntegral (cuLastRss c) * (endT - cuLastT c)
      avg | cuSamples c == 0 = 0
          | total > 1e-9     = round (integ / total)
          | otherwise        = cuLastRss c
      procs = take maxRunProcs (sortBy (comparing (\p -> (Down (prPeakRss p), prPid p))) (IM.elems (cuProcs c)))
  in forceList procs `seq` CmdRun
       { crId = cuId c, crCmd = cuCmd c, crCwd = cuCwd c
       , crStart = cuStart c, crEnd = mEnd, crStartWall = cuWall c, crExit = st
       , crPeakRss = max (cuPeakSum c) (cuHwm c), crAvgRss = avg
       , crCpuSecs = cuCpu c, crPeakCpu = cuPeakCpu c, crSamples = cuSamples c
       , crRssSpark = Seq.reverse (cuRssSpark c), crCpuSpark = Seq.reverse (cuCpuSpark c)
       , crProcs = procs, crLine = cuLine c, crExact = cuExact c
       , crTrusted = cuTrusted c }

forceList :: [a] -> ()
forceList = foldl' (\u x -> x `seq` u) ()

-- Fold a finished command into the per-program aggregates. A command no
-- sample caught a process of counts under the first word of its line.
addPrograms :: Double -> Maybe Int -> Cur -> M.Map Text ProgAgg -> M.Map Text ProgAgg
addPrograms end st c m0 =
  let wall    = max 0 (end - cuStart c)
      failed  = case st of { Just n | n /= 0 -> 1; _ -> 0 }
      perName = M.fromListWith merge
                  [ (prName p, (prPeakRss p, prCpuSecs p, prFirst p, if prAlive p then end else prLast p))
                  | p <- IM.elems (cuProcs c) ]
      merge (pk1, cp1, f1, l1) (pk2, cp2, f2, l2) = (max pk1 pk2, cp1 + cp2, min f1 f2, max l1 l2)
      entries
        | not (M.null perName) =
            [ (n, pk, cp, min wall (max 0 (l - f)), 1) | (n, (pk, cp, f, l)) <- M.toList perName ]
        | otherwise = case cmdProgram (cuCmd c) of
            Just n  -> [(n, 0, 0, wall, 0)]
            Nothing -> []
      add m (n, pk, cp, w, mem) = M.insertWith combine n (ProgAgg n 1 w pk pk mem cp failed (cuId c)) m
      combine new old = ProgAgg
        { paName = paName old, paRuns = paRuns old + 1, paWall = paWall old + paWall new
        , paMaxPeak = max (paMaxPeak old) (paMaxPeak new)
        , paSumPeak = paSumPeak old + paSumPeak new, paMemRuns = paMemRuns old + paMemRuns new
        , paCpuSecs = paCpuSecs old + paCpuSecs new, paFailed = paFailed old + paFailed new
        , paLastId = paLastId new }
  in trimPrograms (foldl' add m0 entries)

trimPrograms :: M.Map Text ProgAgg -> M.Map Text ProgAgg
trimPrograms m
  | M.size m <= maxPrograms = m
  | otherwise =
      let old = take (M.size m - maxPrograms) (sortBy (comparing paLastId) (M.elems m))
      in foldl' (\acc a -> M.delete (paName a) acc) m old

-- The program a command line names: its first word that is not a variable
-- assignment, without the directory.
cmdProgram :: Text -> Maybe Text
cmdProgram cmd = case dropWhile isAssign (T.words cmd) of
  (w : _) | name <- T.takeWhileEnd (/= '/') w, not (T.null name) -> Just (T.copy (T.take 32 name))
  _ -> Nothing
  where isAssign w = case T.breakOn "=" w of
          (k, rest) -> not (T.null rest) && not (T.null k)
                         && T.all (\ch -> ch == '_' || ch `elem` ['a'..'z'] || ch `elem` ['A'..'Z'] || ch `elem` ['0'..'9']) k

------------------------------------------------------------------------------
-- Samples

-- | Fold one sample of the terminal's process tree.
--
-- Without marks, a command starts when the foreground group leaves the
-- shell's and ends when it returns (exit status unknown).
--
-- The command's processes are every descendant of the shell. CPU is the
-- per-pid tick delta since the previous sample; a pid seen for the first
-- time counts from zero only if it started after that sample (or, on a
-- command's first sample, after the command started). @\/proc@ gives start
-- times on the boot clock and the snapshot is on the monotonic clock, so
-- the offset between them is estimated as the largest (start - sample time)
-- seen: exact once any process has been sampled just after it started.
statsSample :: ProcSnapshot -> TermStats -> TermStats
statsSample sn ts0 =
  let t        = snTime sn
      tk       = fromIntegral (max 1 (snTicks sn)) :: Double
      procs    = snProcs sn
      shPid    = snShellPid sn
      startSecs p = fromIntegral (psStartTicks p) / tk
      off0     = if tsHaveOff ts0 then tsOff ts0 else -1e300
      !off     = foldl' (\a p -> max a (startSecs p - t)) off0 procs
      haveOff  = tsHaveOff ts0 || not (null procs)
      startMono p = startSecs p - off
      others   = filter ((/= shPid) . psPid) procs
      shellPgid = maybe shPid psPgid (find ((== shPid) . psPid) procs)
      havePrev = tsHavePrev ts0
      prevT    = tsPrevT ts0
      fgLeader = case snFgPgid sn of
        Just g | g /= shellPgid -> find ((== g) . psPid) others
        _ -> Nothing

      -- Boundaries, when no mark has been seen.
      ts1 | tsMarks ts0 = ts0
          | otherwise = case snFgPgid sn of
              Nothing -> ts0
              Just g
                | g == shellPgid -> finishCur t Nothing ts0
                | otherwise -> case tsCur ts0 of
                    Just c | cuPgid c == g -> ts0
                    _ ->
                      let ts'   = finishCur t Nothing ts0
                          born  = if havePrev then min t prevT else t - 2
                          start = case fgLeader of
                            Just p  -> max born (min t (startMono p))
                            Nothing -> t
                          !c    = newCur (tsNextId ts') T.empty (tsCwd ts') start
                                         (snWall sn - (t - start)) Nothing False g born
                      in ts' { tsCur = Just c, tsNextId = tsNextId ts' + 1 }

      -- Ticks since the previous sample, and whether the pid is new.
      rawDelta p = case IM.lookup (psPid p) (tsPrev ts0) of
        Just pp | ppStart pp == psStartTicks p -> (max 0 (psCpuTicks p - ppTicks pp), False)
        _ -> (max 0 (psCpuTicks p), True)
      liveDt = if havePrev then t - prevT else 0
      liveDelta p = case rawDelta p of
        (d, False) -> d
        (d, True) | havePrev && startMono p >= prevT - slack -> d
                  | otherwise -> 0
      pctOf p | liveDt >= minPctDt = fromIntegral (liveDelta p) / tk / liveDt * 100
              | otherwise          = IM.findWithDefault 0 (psPid p) (tsPct ts0)
      !pct  = IM.fromList [ (psPid p, pctOf p) | p <- procs ]
      !prev = IM.fromList [ (psPid p, PidPrev (psCpuTicks p) (psStartTicks p)) | p <- procs ]

      cur' = case tsCur ts1 of
        Just c | t >= cuStart c - slack -> let !c' = foldCur c in Just c'
        other -> other

      foldCur c =
        let first = cuSamples c == 0
            ref   = if first then cuBorn c else cuLastT c
            runDelta p = case rawDelta p of
              (d, True) | startMono p >= ref - slack -> d
                        | otherwise                  -> 0
              (d, False) | first     -> 0
                         | otherwise -> d
            dt     = t - (if first then cuStart c else cuLastT c)
            born p = startMono p >= cuBorn c - slack
            rss    = foldl' (\a p -> a + psRss p) 0 others
            hwm    = foldl' (\a p -> if born p then max a (psHwm p) else a) (cuHwm c) others
            secs   = fromIntegral (foldl' (\a p -> a + runDelta p) 0 others) / tk
            pctRun = if dt >= minPctDt then secs / dt * 100 else 0
            peakCpu = if dt >= minPeakDt then max (cuPeakCpu c) pctRun else cuPeakCpu c
            int'   = if first then 0 else cuInt c + fromIntegral (cuLastRss c) * max 0 (t - cuLastT c)
            upsert m p =
              let d   = fromIntegral (runDelta p) / tk
                  pk  = max (psRss p) (if born p then psHwm p else 0)
                  new = ProcSummary (psPid p) (T.copy (psComm p)) (T.copy (psCmdline p)) pk d
                                    (max (cuStart c) (min t (startMono p))) t True
                  upd old
                    | prName old == psComm p && prCmdline old == psCmdline p =
                        old { prPeakRss = max (prPeakRss old) pk, prCpuSecs = prCpuSecs old + d
                            , prLast = t, prAlive = True }
                    | otherwise =
                        old { prName = T.copy (psComm p), prCmdline = T.copy (psCmdline p)
                            , prPeakRss = max (prPeakRss old) pk, prCpuSecs = prCpuSecs old + d
                            , prLast = t, prAlive = True }
              in IM.insertWith (\_ old -> upd old) (psPid p) new m
            dead s = if prAlive s then s { prAlive = False } else s
            cmd' | not (T.null (cuCmd c)) = cuCmd c
                 | otherwise = case fgLeader of
                     Just p  -> cleanCmd (psCmdline p)
                     Nothing -> maybe T.empty (cleanCmd . psCmdline) (find born others)
        in c { cuCmd = cmd'
             , cuPeakSum = max (cuPeakSum c) rss, cuHwm = hwm, cuInt = int'
             , cuFirstT = if first then t else cuFirstT c, cuLastT = t, cuLastRss = rss
             , cuCpu = cuCpu c + secs, cuPeakCpu = peakCpu, cuSamples = cuSamples c + 1
             , cuRssSpark = pushHist sparkCap rss (cuRssSpark c)
             , cuCpuSpark = pushHist sparkCap (round pctRun) (cuCpuSpark c)
             , cuProcs = trimTracked (foldl' upsert (IM.map dead (cuProcs c)) others) }

      !sn' = sn { snProcs = [] }
  in forceList procs `seq`
       ts1 { tsCur = cur', tsPrev = prev, tsHavePrev = True, tsPrevT = t
           , tsOff = off, tsHaveOff = haveOff
           , tsLast = procs, tsLastSn = Just sn', tsPct = pct }
  where slack = 0.005

-- Keep the tracked processes bounded: the living first, then by peak.
trimTracked :: IM.IntMap ProcSummary -> IM.IntMap ProcSummary
trimTracked m
  | IM.size m <= maxTrackedProcs = m
  | otherwise =
      IM.fromList [ (prPid s, s)
                  | s <- take (maxTrackedProcs * 3 `div` 4)
                           (sortBy (comparing (\s -> (Down (prAlive s), Down (prPeakRss s), prPid s))) (IM.elems m)) ]

------------------------------------------------------------------------------
-- The live tree

-- | The last sample's processes without the shell, depth first, children by
-- pid.
statsLive :: TermStats -> [LiveProc]
statsLive ts = case tsLastSn ts of
  Nothing -> []
  Just sn ->
    let shPid  = snShellPid sn
        others = filter ((/= shPid) . psPid) (tsLast ts)
        pids   = IS.fromList (map psPid others)
        key p | psPpid p /= psPid p && IS.member (psPpid p) pids = psPpid p
              | otherwise = -1
        kids   = IM.map (sortBy (comparing psPid)) (IM.fromListWith (++) [ (key p, [p]) | p <- others ])
        walk depth k st0 = foldl' step st0 (IM.findWithDefault [] k kids)
          where step (acc, seen) p
                  | IS.member (psPid p) seen = (acc, seen)
                  | otherwise = walk (depth + 1) (psPid p)
                                     (liveProc ts sn depth p : acc, IS.insert (psPid p) seen)
        (accR, seenAll) = walk (0 :: Int) (-1) ([], IS.empty)
        -- a parent loop (pid reuse between two reads) hangs off nothing
        rest = [ liveProc ts sn 0 p | p <- sortBy (comparing psPid) others, not (IS.member (psPid p) seenAll) ]
    in reverse accR ++ rest

-- | The shell itself, from the last sample.
statsShell :: TermStats -> Maybe LiveProc
statsShell ts = do
  sn <- tsLastSn ts
  p  <- find ((== snShellPid sn) . psPid) (tsLast ts)
  pure (liveProc ts sn 0 p)

liveProc :: TermStats -> ProcSnapshot -> Int -> ProcSample -> LiveProc
liveProc ts sn depth p = LiveProc
  { lpSample = p
  , lpCpuPct = IM.findWithDefault 0 (psPid p) (tsPct ts)
  , lpAge    = max 0 (snTime sn + tsOff ts - fromIntegral (psStartTicks p) / fromIntegral (max 1 (snTicks sn)))
  , lpDepth  = depth }

------------------------------------------------------------------------------
-- Formatting

-- | A row of block characters, at most @width@ cells. More values than
-- cells are grouped, each cell showing its group's largest. The scale is the
-- largest value given; zero (or less) is the lowest bar, and a value above
-- zero is never the lowest bar.
sparkline :: Int -> [Int] -> Text
sparkline w vals
  | w <= 0 || n == 0 = T.empty
  | otherwise        = T.pack (map glyph cells)
  where
    n = length vals
    cells | n <= w    = vals
          | otherwise = groups 0 vals
    groups i xs
      | i >= w    = []
      | otherwise = let k = (i + 1) * n `div` w - i * n `div` w
                        (a, b) = splitAt k xs
                    in (if null a then 0 else maximum a) : groups (i + 1) b
    top = maximum cells
    glyph v
      | v <= 0 || top <= 0 = '\x2581'
      | otherwise =
          let lvl = (toInteger v * 7 + toInteger top - 1) `div` toInteger top
          in toEnum (0x2581 + fromInteger (max 1 (min 7 lvl)))

-- | Bytes for people: @0 B@, @18 KiB@, @312 MiB@, @1.4 GiB@. One decimal
-- under 10 of a unit; never more than 7 characters.
fmtBytes :: Int -> Text
fmtBytes n0
  | n < 1024  = T.pack (show n ++ " B")
  | otherwise = go 1024 ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"]
  where
    n = toInteger (max 0 n0)
    go :: Integer -> [String] -> Text
    go u (name : rest) =
      let tenths = (n * 10 + u `div` 2) `div` u
          whole  = (n + u `div` 2) `div` u
      in if tenths < 100 then T.pack (show (tenths `div` 10) ++ "." ++ show (tenths `mod` 10) ++ " " ++ name)
         else if whole >= 1000 && not (null rest) then go (u * 1024) rest
         else T.pack (show whole ++ " " ++ name)
    go _ [] = T.pack (show n ++ " B")

-- | Seconds for people: @850 ms@, @12.4 s@, @3m 07s@, @2h 14m@, @3d 04h@.
-- Never more than 7 characters under 100 days.
fmtDuration :: Double -> Text
fmtDuration d0
  | isNaN d0 || isInfinite d0 = "?"
  | ms < 1000     = T.pack (show ms ++ " ms")
  | tenths < 600  = T.pack (show (tenths `div` 10) ++ "." ++ show (tenths `mod` 10) ++ " s")
  | secs < 3600   = T.pack (show (secs `div` 60) ++ "m " ++ two (secs `mod` 60) ++ "s")
  | secs < 86400  = T.pack (show (secs `div` 3600) ++ "h " ++ two (secs `mod` 3600 `div` 60) ++ "m")
  | otherwise     = T.pack (show (secs `div` 86400) ++ "d " ++ two (secs `mod` 86400 `div` 3600) ++ "h")
  where
    d      = max 0 (min 1e15 d0)
    ms     = round (d * 1000) :: Integer
    tenths = round (d * 10) :: Integer
    secs   = round d :: Integer
    two x  = if x < 10 then '0' : show x else show x
