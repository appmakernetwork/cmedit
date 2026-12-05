{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the terminal panel's process analytics (plan 0046, the STATS
-- package): the command model ("Cmedit.TermStats"), the Terminal Activity
-- report ("Cmedit.TermReport"), the shell-integration snippets
-- ("Cmedit.ShellInteg") and the control-socket wire format
-- ("Cmedit.CtlProto").
--
-- The model is fed synthetic marks and snapshots, with expected figures
-- worked out by hand. The snippets are syntax-checked by whichever of bash,
-- zsh and fish is installed, and bash runs one end to end through a pipe.
--
-- Spec.hs calls 'termStatsSpec' with its own @check@. 'sampleReport' is a
-- realistic report, for looking at.
module TermStatsSpec (termStatsSpec, sampleReport) where

import Control.Exception (SomeException, evaluate, try)
import Control.Monad (forM_, when)
import Data.Bits (shiftR, xor, (.&.))
import qualified Data.ByteString as BS
import Data.Foldable (foldl', toList)
import Data.List (isInfixOf, sort)
import Data.Maybe (isJust, isNothing, mapMaybe)
import qualified Data.Text as T
import Data.Text (Text)
import qualified Data.Text.IO as TIO
import Data.Word (Word64)
import GHC.Clock (getMonotonicTimeNSec)
import GHC.Stats (GCDetails(..), RTSStats(..), getRTSStats, getRTSStatsEnabled)
import System.Directory (createDirectoryIfMissing, findExecutable, getTemporaryDirectory, removePathForcibly)
import System.Exit (ExitCode(..))
import System.FilePath (takeDirectory, (</>))
import System.Mem (performMajorGC)
import System.Process (CreateProcess(..), proc, readCreateProcessWithExitCode)

import Cmedit.CtlProto
import Cmedit.ShellInteg
import Cmedit.TermReport
import Cmedit.TermStats
import Cmedit.TermTypes
import Cmedit.Width (textCells)

termStatsSpec :: (String -> Bool -> IO ()) -> IO ()
termStatsSpec check = do
  formatTests check
  markTests check
  cpuTests check
  heuristicTests check
  aggregateTests check
  boundTests check
  leakTests check
  reportTests check
  csvTests check
  shellTests check
  ctlTests check

------------------------------------------------------------------------------
-- Fixtures

mib :: Int
mib = 1024 * 1024

shellPid :: Int
shellPid = 100

-- The boot clock runs 1000 s ahead of the monotonic clock in every fixture.
startTicksAt :: Double -> Int
startTicksAt t = round ((t + 1000) * 100)

-- pid, parent, group, comm, cmdline, cpu ticks, started (monotonic), rss, hwm.
mkProc :: Int -> Int -> Int -> Text -> Text -> Int -> Double -> Int -> Int -> ProcSample
mkProc pid ppid pgid comm cmd ticks started rss hwm = ProcSample
  { psPid = pid, psPpid = ppid, psPgid = pgid, psComm = comm, psCmdline = cmd, psState = 'R'
  , psCpuTicks = ticks, psStartTicks = startTicksAt started, psRss = rss, psHwm = hwm
  , psThreads = 1, psReadBytes = -1, psWriteBytes = -1 }

shellProc :: Int -> ProcSample
shellProc ticks = (mkProc shellPid 1 shellPid "bash" "bash" ticks 0 (5 * mib) (6 * mib)) { psState = 'S' }

wall0 :: Double
wall0 = 1796461200   -- 2026-12-05 09:00:00 UTC

-- A snapshot at monotonic t with this foreground group and these processes
-- besides the shell.
snap :: Double -> Int -> [ProcSample] -> ProcSnapshot
snap t fg ps = ProcSnapshot
  { snTime = t, snWall = wall0 + t, snTicks = 100, snShellPid = shellPid, snFgPgid = Just fg
  , snProcs = shellProc (round (t * 2)) : ps, snMemTotal = 16 * 1024 * mib, snCpus = 8 }

mark :: Double -> Int -> ShellMark -> TermStats -> TermStats
mark t line m = statsMark t (wall0 + t) line m "/home/u/proj"

near :: Double -> Double -> Double -> Bool
near eps a b = abs (a - b) <= eps

-- A shell sampled at its birth, so the clock offset is exact from the start.
born :: TermStats
born = statsSample (snap 0 shellPid []) (emptyStats 200)

------------------------------------------------------------------------------
-- sparkline, fmtBytes, fmtDuration

formatTests :: (String -> Bool -> IO ()) -> IO ()
formatTests check = do
  check "fmtBytes: bytes" (fmtBytes 0 == "0 B" && fmtBytes 1023 == "1023 B" && fmtBytes (-5) == "0 B")
  check "fmtBytes: 18 KiB" (fmtBytes (18 * 1024) == "18 KiB")
  check "fmtBytes: 312 MiB" (fmtBytes (312 * mib) == "312 MiB")
  check "fmtBytes: 1.4 GiB" (fmtBytes 1503238553 == "1.4 GiB")
  check "fmtBytes: one decimal under ten" (fmtBytes (1536 * 1024) == "1.5 MiB" && fmtBytes 1024 == "1.0 KiB")
  check "fmtBytes: 1000 of a unit moves up" (fmtBytes (1000 * mib) == "1.0 GiB" && fmtBytes (999 * mib) == "999 MiB")
  check "fmtBytes: never wider than 7" (all (\n -> T.length (fmtBytes n) <= 7) (takeWhile (< 2 ^ (52 :: Int)) (iterate (\n -> n * 3 + 1) 1)))
  check "fmtDuration: 850 ms" (fmtDuration 0.85 == "850 ms")
  check "fmtDuration: 12.4 s" (fmtDuration 12.4 == "12.4 s")
  check "fmtDuration: 3m 07s" (fmtDuration 187 == "3m 07s")
  check "fmtDuration: 2h 14m" (fmtDuration 8040 == "2h 14m")
  check "fmtDuration: edges round up a unit" (fmtDuration 0.9996 == "1.0 s" && fmtDuration 59.97 == "1m 00s")
  check "fmtDuration: days, zero, negative, NaN"
    (fmtDuration 273600 == "3d 04h" && fmtDuration 0 == "0 ms" && fmtDuration (-3) == "0 ms" && fmtDuration (0 / 0) == "?")
  check "fmtDuration: never wider than 7" (all (\d -> T.length (fmtDuration d) <= 7) (takeWhile (< 8e6) (iterate (* 1.37) 0.001)))
  check "sparkline: the eight levels" (sparkline 8 [0 .. 7] == "\x2581\x2582\x2583\x2584\x2585\x2586\x2587\x2588")
  check "sparkline: zero is the lowest bar, all zeros too" (sparkline 4 [0, 0, 0] == "\x2581\x2581\x2581")
  check "sparkline: a small value above zero is not the lowest bar" (sparkline 3 [1, 0, 1000] == "\x2582\x2581\x2588")
  check "sparkline: empty and zero width" (sparkline 10 [] == "" && sparkline 0 [1, 2] == "")
  check "sparkline: more values than cells are grouped by their largest"
    (sparkline 2 [1, 8, 2, 4] == "\x2588\x2585" && T.length (sparkline 6 [1 .. 120]) == 6)
  check "sparkline: never wider than asked"
    (and [ textCells (sparkline w [1 .. n]) <= w | w <- [1, 2, 5, 6, 28, 120], n <- [1, 3, 7, 119, 120, 500] ])

------------------------------------------------------------------------------
-- Marks: boundaries, the time-weighted average, the VmHWM floor

-- One command sampled on the ramp. The child's resident size at each sample
-- and its cumulative ticks.
rampRun :: TermStats
rampRun =
  let child rss ticks = mkProc 200 shellPid 200 "make" "make all" ticks 10 (rss * mib) (rss * mib)
      s0 = mark 10 42 (MarkExec (Just "  make all  ") True) (mark 9.9 41 (MarkInput 0) (mark 9 41 MarkPrompt born))
      samples = [ (10.0, 10, 0), (10.05, 20, 5), (10.15, 40, 25), (10.35, 80, 45), (10.75, 100, 85), (11.75, 60, 135) ]
      s1 = foldl' (\st (t, rss, ticks) -> statsSample (snap t 200 [child rss ticks]) st) s0 samples
  in s1

markTests :: (String -> Bool -> IO ()) -> IO ()
markTests check = do
  check "an empty model has nothing" (null (statsRuns born) && isNothing (statsCurrent born) && not (statsBusy born))
  check "a prompt alone starts nothing" (not (statsBusy (mark 9 41 MarkPrompt born)))
  let running = rampRun
  check "MarkExec starts a command" (statsBusy running && fmap crId (statsCurrent running) == Just 1)
  check "the running command has no end yet" (fmap crEnd (statsCurrent running) == Just Nothing)
  let done = mark 12 50 (MarkDone (Just 0)) running
  check "MarkDone ends it" (not (statsBusy done) && length (statsRuns done) == 1)
  case statsRuns done of
    [r] -> do
      check "the command line is trimmed" (crCmd r == "make all")
      check "cwd, line, exit and exactness come from the marks"
        (crCwd r == "/home/u/proj" && crLine r == Just 42 && crExit r == Just 0 && crExact r)
      check "start and end are the marks' times" (crStart r == 10 && crEnd r == Just 12 && crStartWall r == wall0 + 10)
      check "six samples" (crSamples r == 6)
      -- 10*.05 + 20*.1 + 40*.2 + 80*.4 + 100*1 + 60*.25 = 157.5 MiB s over 2 s
      check "the average is weighted by time (78.75 MiB)" (near 4 (fromIntegral (crAvgRss r)) (78.75 * fromIntegral mib))
      check "an unweighted mean would have been 51.7 MiB" (crAvgRss r > 70 * mib)
      check "peak is the largest sample" (crPeakRss r == 100 * mib)
      check "CPU seconds are the tick deltas (135 ticks)" (near 1e-9 (crCpuSecs r) 1.35)
      -- 20 ticks in the 0.1 s interval; the 0.05 s interval is too short to count
      check "peak CPU is 200% of a core" (near 1e-6 (crPeakCpu r) 200)
      check "the sparklines hold every sample, oldest first"
        (toList (crRssSpark r) == map (* mib) [10, 20, 40, 80, 100, 60] && toList (crCpuSpark r) == [0, 100, 200, 100, 100, 50])
      check "the process summary" (map prName (crProcs r) == ["make"] && map prPeakRss (crProcs r) == [100 * mib]
                                   && all (near 1e-9 1.35 . prCpuSecs) (crProcs r))
    _ -> check "one finished command" False
  -- the figures so far, while running: the last sample has no weight yet
  case statsCurrent running of
    Just r  -> check "the average so far stops at the last sample (81.4 MiB)"
                 (near 4 (fromIntegral (crAvgRss r)) (142.5 / 1.75 * fromIntegral mib))
    Nothing -> check "a current command" False
  -- VmHWM catches a peak between samples
  let hwmRun = mark 22 60 (MarkDone (Just 0))
                 (statsSample (snap 21 300 [mkProc 300 shellPid 300 "cc1" "cc1 a.c" 50 20 (40 * mib) (130 * mib)])
                   (statsSample (snap 20 300 [mkProc 300 shellPid 300 "cc1" "cc1 a.c" 0 20 (30 * mib) (30 * mib)])
                     (mark 20 59 (MarkExec (Just "cc a.c") True) born)))
  check "VmHWM is a floor for the peak" (map crPeakRss (statsRuns hwmRun) == [130 * mib])
  -- a pipeline: the sum is over all its processes
  let pipe t a b = snap t 400 [ mkProc 400 shellPid 400 "sort" "sort big" 0 30 (a * mib) (a * mib)
                              , mkProc 401 shellPid 400 "uniq" "uniq -c" 0 30 (b * mib) (b * mib) ]
      pipeRun = mark 33 70 (MarkDone (Just 0))
                  (statsSample (pipe 32 20 10) (statsSample (pipe 31 60 70) (statsSample (pipe 30 50 5)
                    (mark 30 69 (MarkExec (Just "sort big | uniq -c") True) born))))
  check "a pipeline's peak is the largest sum (130 MiB), not one process's 70"
    (map crPeakRss (statsRuns pipeRun) == [130 * mib])
  check "its processes are listed by peak" (concatMap (map prName . crProcs) (statsRuns pipeRun) == ["uniq", "sort"])
  -- (55*1 + 130*1 + 30*1) / 3
  check "a pipeline's average is of the sums" (all (near 4 (215 / 3 * fromIntegral mib) . fromIntegral . crAvgRss) (statsRuns pipeRun))
  -- lost marks
  let lost = mark 41 81 MarkPrompt (mark 40 80 (MarkExec (Just "true") True) born)
  check "a prompt ends a command whose end mark was lost, status unknown"
    (map crExit (statsRuns lost) == [Nothing] && not (statsBusy lost))
  let twice = mark 51 91 (MarkExec (Just "b") True) (mark 50 90 (MarkExec (Just "a") True) born)
  check "a second MarkExec ends the first" (map crCmd (statsRuns twice) == ["a"] && fmap crCmd (statsCurrent twice) == Just "b")
  check "MarkDone with nothing running is ignored" (null (statsRuns (mark 5 1 (MarkDone (Just 0)) born)))
  -- no command line in the mark: the foreground process names it
  let anon = statsSample (snap 60 500 [mkProc 500 shellPid 500 "rsync" "rsync -a src dst" 0 60 mib mib])
               (mark 60 95 (MarkExec Nothing False) born)
  check "a mark without a command line takes the foreground process's" (fmap crCmd (statsCurrent anon) == Just "rsync -a src dst")
  check "ids count up" (map crId (statsRuns (mark 71 2 (MarkDone Nothing) (mark 70 2 (MarkExec (Just "x") True) done))) == [2, 1])
  check "statsEnd closes the running command" (map crExit (statsRuns (statsEnd 13 (Just 129) running)) == [Just 129])

------------------------------------------------------------------------------
-- CPU from ticks; the live tree

cpuTests :: (String -> Bool -> IO ()) -> IO ()
cpuTests check = do
  -- A background job from long ago (pid 150, started at 5) sits beside the
  -- command's own process (pid 200, started with the command at 10).
  let old ticks = mkProc 150 shellPid 150 "indexer" "indexer --watch" ticks 5 (300 * mib) (900 * mib)
      new ticks = mkProc 200 shellPid 200 "gcc" "gcc x.c" ticks 10 (50 * mib) (50 * mib)
      s0 = mark 10 1 (MarkExec (Just "gcc x.c") True) born
      s1 = statsSample (snap 10 200 [old 5000, new 0]) s0
      s2 = statsSample (snap 11 200 [old 5010, new 150]) s1
      s3 = statsSample (snap 13 200 [old 5010, new 250, mkProc 201 200 200 "as" "as -o x.o" 30 12.5 (8 * mib) (8 * mib)]) s2
      done = mark 14 2 (MarkDone (Just 0)) s3
  case statsRuns done of
    [r] -> do
      -- 10 + 150 ticks, then 100 + 30 from zero for the new child: 290
      check "a process older than the command gives no CPU on its first sight" (near 1e-9 (crCpuSecs r) 2.9)
      check "peak CPU: 160 ticks in 1 s" (near 1e-6 (crPeakCpu r) 160)
      check "the old process's VmHWM is not this command's peak" (crPeakRss r == 358 * mib)
      check "a child that started between samples counts from zero"
        ([ prCpuSecs p | p <- crProcs r, prPid p == 201 ] == [0.3])
    _ -> check "one finished command" False
  -- live percentages over the real interval
  let live = statsLive s3
  check "the live tree leaves the shell out" (map (psPid . lpSample) live == [150, 200, 201])
  check "children are indented under their parent" (map lpDepth live == [0, 0, 1])
  check "live CPU%: 100 ticks over 2 s is 50%" (map lpCpuPct live == [0, 50, 15])
  check "a process's age comes from its start time" (map lpAge live == [8, 3, 0.5])
  check "the shell is reported apart" (fmap (psPid . lpSample) (statsShell s3) == Just shellPid)
  -- pid reuse: same pid, another start time, is a new process
  let r1 = statsSample (snap 20 shellPid [mkProc 700 shellPid 700 "a" "a" 400 15 mib mib]) born
      r2 = statsSample (snap 21 shellPid [mkProc 700 shellPid 700 "b" "b" 20 20.5 mib mib]) r1
  check "a reused pid does not give a negative or stale delta" (map lpCpuPct (statsLive r2) == [20])
  -- tree order with a deeper tree, given out of order
  let tree = statsSample (snap 30 shellPid
               [ mkProc 30 12 12 "c" "c" 0 1 mib mib, mkProc 12 shellPid 12 "a" "a" 0 1 mib mib
               , mkProc 11 shellPid 11 "b" "b" 0 1 mib mib, mkProc 13 12 12 "d" "d" 0 1 mib mib
               , mkProc 40 30 12 "e" "e" 0 1 mib mib ]) born
  check "tree order is depth first, by pid within a parent"
    (map (\l -> (psPid (lpSample l), lpDepth l)) (statsLive tree) == [(11, 0), (12, 0), (13, 1), (30, 1), (40, 2)])
  let loop = statsSample (snap 31 shellPid [mkProc 50 51 50 "x" "x" 0 1 mib mib, mkProc 51 50 50 "y" "y" 0 1 mib mib]) born
  check "a parent loop still lists every process once" (sort (map (psPid . lpSample) (statsLive loop)) == [50, 51])

------------------------------------------------------------------------------
-- Without shell integration

heuristicTests :: (String -> Bool -> IO ()) -> IO ()
heuristicTests check = do
  let sleepP ticks = mkProc 300 shellPid 300 "sleep" "sleep 5" ticks 1.6 (2 * mib) (2 * mib)
      s1 = statsSample (snap 1 shellPid []) born
      s2 = statsSample (snap 2 300 [sleepP 1]) s1
      s3 = statsSample (snap 3 300 [sleepP 2]) s2
      s4 = statsSample (snap 4 shellPid []) s3
  check "the shell in the foreground is not a command" (not (statsBusy s1))
  check "another foreground group starts one" (statsBusy s2 && not (statsHasMarks s2))
  check "its command is the group leader's" (fmap crCmd (statsCurrent s2) == Just "sleep 5")
  check "it ends when the shell is back in the foreground" (not (statsBusy s4) && length (statsRuns s4) == 1)
  case statsRuns s4 of
    [r] -> do
      check "exit status unknown, not exact, no line" (isNothing (crExit r) && not (crExact r) && isNothing (crLine r))
      check "it started when its leader started, not at the sample" (near 1e-6 (crStart r) 1.6 && crEnd r == Just 4)
      check "the wall-clock start follows" (near 1e-6 (crStartWall r) (wall0 + 1.6))
      check "two samples, 2 ticks of CPU" (crSamples r == 2 && near 1e-9 (crCpuSecs r) 0.02)
    _ -> check "one finished command" False
  -- foreground moves straight to another job
  let s5 = statsSample (snap 5 310 [mkProc 310 shellPid 310 "vim" "vim a" 0 4.9 mib mib]) s4
      s6 = statsSample (snap 6 320 [mkProc 310 shellPid 310 "vim" "vim a" 0 4.9 mib mib, mkProc 320 shellPid 320 "top" "top" 0 5.5 mib mib]) s5
  check "a change of foreground group is a new command"
    (fmap crCmd (statsCurrent s6) == Just "top" && map crCmd (statsRuns s6) == ["vim a", "sleep 5"])
  -- once a mark is seen the heuristic is off
  let m1 = mark 7 3 MarkPrompt s6
      m2 = statsSample (snap 8 330 [mkProc 330 shellPid 330 "ls" "ls" 0 7.9 mib mib]) m1
  check "the first mark ends a heuristic command" (not (statsBusy m1) && length (statsRuns m1) == 3)
  check "after a mark, samples start nothing" (not (statsBusy m2) && statsHasMarks m2 && length (statsRuns m2) == 3)
  let m3 = statsSample (snap 9 shellPid []) (mark 8.5 4 (MarkExec (Just "ls") True) m2)
  check "after a mark, the shell in the foreground ends nothing" (statsBusy m3)
  -- no /proc: timing still works
  let bare t fg = ProcSnapshot t (wall0 + t) 100 shellPid (Just fg) [] 0 1
      n = statsSample (bare 3 shellPid) (statsSample (bare 2 900) (statsSample (bare 1 shellPid) (emptyStats 10)))
  check "without /proc a command is still timed" (map (\r -> (crStart r, crEnd r, crSamples r)) (statsRuns n) == [(2, Just 3, 1)])

------------------------------------------------------------------------------
-- Per-program aggregates

-- One command with one process, sampled at start, start + 1 and start + 2,
-- ending at start + 3.
oneProc :: Double -> Int -> Text -> Text -> Int -> Int -> Maybe Int -> TermStats -> TermStats
oneProc start pid comm cmd rss ticksPerSec exit st0 =
  let p k = mkProc pid shellPid pid comm cmd (ticksPerSec * k) start (rss * mib) (rss * mib)
      s1 = mark start 1 (MarkExec (Just cmd) True) st0
      s2 = foldl' (\st k -> statsSample (snap (start + fromIntegral k) pid [p k]) st) s1 [0, 1, 2]
  in mark (start + 3) 2 (MarkDone exit) s2

aggregateTests :: (String -> Bool -> IO ()) -> IO ()
aggregateTests check = do
  let st = mark 51 9 (MarkDone (Just 0)) (mark 50 9 (MarkExec (Just "FOO=1 /usr/bin/true --x") True)
             (oneProc 40 520 "grep" "grep -r x" 10 0 (Just 1)
               (oneProc 30 510 "cargo" "cargo build" 300 100 (Just 0)
                 (oneProc 20 500 "cargo" "cargo test" 100 50 (Just 101) born))))
      byName n = [ a | a <- statsPrograms st, paName a == n ]
  check "programs are listed by their largest peak" (map paName (statsPrograms st) == ["cargo", "grep", "true"])
  case byName "cargo" of
    [a] -> do
      check "a program's commands are counted" (paRuns a == 2 && paFailed a == 1)
      check "its largest peak" (paMaxPeak a == 300 * mib)
      check "the average of its per-command peaks" (paAvgPeak a == 200 * mib)
      check "total and average time" (near 1e-6 (paWall a) 6 && near 1e-6 (paAvgWall a) 3)
      -- 50 and 100 ticks a second, two intervals each
      check "total CPU" (near 1e-9 (paCpuSecs a) 3)
    _ -> check "one cargo aggregate" False
  check "a command no sample caught counts under its first word"
    (map (\a -> (paRuns a, paMemRuns a, paWall a)) (byName "true") == [(1, 0, 1)])
  check "history and aggregates agree on the count" (statsFinished st == 4 && length (statsRuns st) == 4)

------------------------------------------------------------------------------
-- Bounds

boundTests :: (String -> Bool -> IO ()) -> IO ()
boundTests check = do
  let push st i = let t = fromIntegral (i :: Int)
                  in mark (t + 0.5) i (MarkDone (Just 0)) (mark t i (MarkExec (Just (T.pack ("cmd" ++ show (i `mod` 2000)))) True) st)
      st = foldl' push (emptyStats 200) [1 .. 10000]
  check "10 000 commands into a cap of 200 leave 200" (length (statsRuns st) == 200)
  check "the newest are kept, newest first" (map crId (take 3 (statsRuns st)) == [10000, 9999, 9998])
  check "the count of finished commands is not capped" (statsFinished st == 10000)
  check "the program aggregate is capped" (length (statsPrograms st) == maxPrograms)
  check "a cap of zero keeps nothing" (null (statsRuns (foldl' push (emptyStats 0) [1 .. 5])))
  -- a long command: sparklines and the process table stay bounded
  let many = foldl' (\s i -> statsSample (snap (100 + fromIntegral i) 5000
                       [ mkProc (5000 + i * 3 + k) shellPid 5000 "cc1" "cc1" i (100 + fromIntegral i) ((1 + (i + k) `mod` 97) * mib) 0 | k <- [0, 1, 2] ]) s)
               (mark 100 1 (MarkExec (Just "make -j3") True) born) [0 .. 999 :: Int]
  case statsCurrent many of
    Just r -> do
      check "a sparkline keeps the last 120 samples" (length (crRssSpark r) == sparkCap && length (crCpuSpark r) == sparkCap)
      check "a command lists at most 32 processes, the largest first"
        (length (crProcs r) == maxRunProcs && map prPeakRss (crProcs r) == reverse (sort (map prPeakRss (crProcs r))))
      check "1000 samples counted" (crSamples r == 1000)
    Nothing -> check "a current command" False
  check "the live tree is the last sample only" (length (statsLive many) == 3)

-- Live heap after a long command must not grow with the number of samples.
leakTests :: (String -> Bool -> IO ()) -> IO ()
leakTests check = do
  on <- getRTSStatsEnabled
  when on $ do
    let step :: TermStats -> Int -> IO TermStats
        step st i = evaluate (statsSample (snap (10 + fromIntegral i * 0.5) 200
                      [ mkProc 200 shellPid 200 "make" "make -j2" i 10 (20 * mib) (20 * mib)
                      , mkProc (1000 + i `div` 10) 200 200 "cc1" "cc1 -O2 file.c" (i `mod` 10 * 40) (10 + fromIntegral (i `div` 10) * 5) ((50 + i `mod` 50) * mib) 0
                      , mkProc (500000 + i `div` 7) 200 200 "as" "as -o file.o" (i `mod` 7) (10 + fromIntegral (i `div` 7) * 3.5) (3 * mib) 0 ]) st)
        run st from to = go st from
          where go s i | i >= to = pure s
                       | otherwise = step s i >>= \s' -> go s' (i + 1)
        live = gcdetails_live_bytes . gc <$> (performMajorGC >> getRTSStats)
    s1 <- run (mark 10 1 (MarkExec (Just "make -j2") True) born) 0 20000
    l1 <- live
    s2 <- run s1 20000 100000
    l2 <- live
    check "100 000 samples of one command were folded" (fmap crSamples (statsCurrent s2) == Just 100000)
    check ("live heap is flat from 20 000 to 100 000 samples (" ++ show l1 ++ " -> " ++ show l2 ++ " bytes)")
      (fromIntegral l2 < (fromIntegral l1 :: Double) + 200000)
    -- and finishing the command keeps only its summary
    s3 <- evaluate (mark 60000 2 (MarkDone (Just 0)) s2)
    check "the finished command keeps 32 processes" (map (length . crProcs) (statsRuns s3) == [maxRunProcs])

------------------------------------------------------------------------------
-- A realistic history, for the report tests and for looking at

data Sim = Sim
  { siPid    :: Int
  , siPpid   :: Int
  , siComm   :: Text
  , siCmd    :: Text
  , siFrom   :: Double            -- seconds after the command started
  , siTo     :: Double
  , siRss    :: Double -> Double  -- MiB at this fraction of its life
  , siCores  :: Double
  , siThr    :: Int
  }

-- The hub's sampling ramp after a command starts.
ramp :: Double -> [Double]
ramp dur = takeWhile (< dur) ([0, 0.05, 0.15, 0.35, 0.75] ++ [1.75, 2.75 ..])

simSnap :: Double -> Double -> [Sim] -> ProcSnapshot
simSnap start tau sims =
  let alive = [ s | s <- sims, siFrom s <= tau, tau < siTo s ]
      toProc s =
        let age  = tau - siFrom s
            frac = age / max 0.001 (siTo s - siFrom s)
            rssAt f = round (siRss s f * fromIntegral mib) :: Int
            hwm  = maximum [ rssAt (frac * k / 8) | k <- [0 .. 8] ]
        in (mkProc (siPid s) (siPpid s) (siPid (head sims)) (siComm s) (siCmd s)
                   (round (siCores s * age * 100)) (start + siFrom s) (rssAt frac) hwm)
             { psThreads = siThr s, psState = if siCores s > 0.5 then 'R' else 'S'
             , psReadBytes = round (age * 3.1 * fromIntegral mib), psWriteBytes = round (age * 0.4 * fromIntegral mib) }
      fg = case alive of { [] -> shellPid; _ -> siPid (head sims) }
  in snap (start + tau) fg (map toProc alive)

-- A whole command: its marks and its samples on the ramp.
simRun :: Double -> Double -> Int -> Text -> Maybe Int -> [Sim] -> TermStats -> TermStats
simRun start dur line cmd exit sims st0 =
  let s1 = mark start line (MarkExec (Just cmd) True) (mark (start - 0.4) line (MarkInput 0) (mark (start - 2) line MarkPrompt st0))
      s2 = foldl' (\st tau -> statsSample (simSnap start tau sims) st) s1 (ramp dur)
  in mark (start + dur) (line + 3) (MarkDone exit) s2

one :: Int -> Text -> Text -> Double -> (Double -> Double) -> Double -> Int -> [Sim]
one pid comm cmd dur rss cores thr = [Sim pid shellPid comm cmd 0 dur rss cores thr]

hump :: Double -> Double -> Double
hump top f = top * (0.15 + 0.85 * sin (pi * min 1 (max 0 f)) ** 0.7)

rise :: Double -> Double -> Double
rise top f = top * (0.1 + 0.9 * min 1 (f * 1.3))

flat :: Double -> Double -> Double
flat top _ = top

-- Terminal 1: twelve finished commands and a running @make -j8@.
sampleStats :: TermStats
sampleStats =
  let cargo = Sim 2001 shellPid "cargo" "cargo build --release" 0 161 (flat 85) 0.3 9
              : [ Sim (2010 + k) 2001 "rustc" (T.pack ("rustc --crate-name crate" ++ show k ++ " --edition=2021 -C opt-level=3"))
                      (fromIntegral k * 18) (fromIntegral k * 18 + 44) (hump (260 + fromIntegral k * 45)) 0.95 5
                | k <- [0 .. 6 :: Int] ]
      pytest = one 2101 "pytest" "/usr/bin/python3 /usr/bin/pytest -x tests/" 48.3 (rise 412) 0.97 3
      train  = Sim 2301 shellPid "python3" "python3 train.py --epochs 3 --batch 64" 0 312 (rise 3480) 3.6 18
               : [ Sim 2302 2301 "python3" "python3 -c from multiprocessing.spawn import spawn_main" 4 312 (flat 240) 0.4 2 ]
      hist = foldl' (\st f -> f st) born
        [ simRun 100 0.04 10 "git status" (Just 0) (one 1901 "git" "git status" 0.04 (flat 6) 0.5 1)
        , simRun 130 161 20 "cargo build --release" (Just 0) cargo
        , simRun 320 48.3 60 "pytest -x tests/" (Just 1) pytest
        , simRun 400 0.31 90 "grep -rn \"TODO\" src/ | wc -l" (Just 0)
            [ Sim 2201 shellPid "grep" "grep -rn TODO src/" 0 0.31 (flat 9) 0.9 1, Sim 2202 shellPid "wc" "wc -l" 0 0.31 (flat 2) 0.05 1 ]
        , simRun 420 0.02 95 "grep -q nosuchtarget Makefile" (Just 1) []
        , simRun 440 12.2 100 "sleep 600" (Just 137) (one 2250 "sleep" "sleep 600" 12.2 (flat 1.8) 0 1)
        , simRun 470 312 110 "python3 train.py --epochs 3 --batch 64" (Just 0) train
        , simRun 800 0.9 150 "make clean" (Just 0) (one 2401 "make" "make clean" 0.9 (flat 3) 0.6 1)
        , simRun 815 3.4 160 "du -sh ~/.cache" (Just 0) (one 2420 "du" "du -sh /home/ben/.cache" 3.4 (rise 14) 0.35 1)
        , simRun 840 27.9 170 "npm test -- --runInBand" (Just 0)
            [ Sim 2501 shellPid "npm" "npm test -- --runInBand" 0 27.9 (flat 61) 0.05 11
            , Sim 2502 2501 "node" "node /home/ben/app/node_modules/.bin/jest --runInBand" 0.6 27.9 (hump 705) 1.2 14 ]
        , simRun 900 7.6 200 "tail -f build.log" (Just 130) (one 2601 "tail" "tail -f build.log" 7.6 (flat 1.1) 0.01 1)
        , simRun 930 0.12 210 "git diff --stat" (Just 0) (one 2650 "git" "git diff --stat" 0.12 (flat 11) 0.8 1)
        ]
      make = Sim 3001 shellPid "make" "make -j8" 0 1e9 (flat 3.2) 0.02 1
             : concat [ [ Sim (3100 + k * 2) 3001 "sh" (T.pack ("/bin/sh -c cc -O2 -c src/mod" ++ show k ++ ".c")) (fromIntegral k * 0.3) 1e9 (flat 1.4) 0 1
                        , Sim (3101 + k * 2) (3100 + k * 2) "cc1" (T.pack ("/usr/libexec/gcc/x86_64-linux-gnu/14/cc1 -quiet src/mod" ++ show k ++ ".c -O2"))
                              (fromIntegral k * 0.3 + 0.1) (150 + fromIntegral k * 40) (rise (150 + fromIntegral k * 37)) 0.96 1 ]
                      | k <- [0 .. 7 :: Int] ]
      s1 = mark 1000 230 (MarkExec (Just "make -j8") True) (mark 999 229 MarkPrompt hist)
  in foldl' (\st tau -> statsSample (simSnap 1000 tau make) st) s1 (ramp 83.4)

sampleNow :: Double
sampleNow = 1083.4

sampleTerms :: [ReportTerm]
sampleTerms =
  [ ReportTerm "Terminal 1" "/home/ben/work/cmedit" "/bin/bash" True sampleStats
  , ReportTerm "Terminal 2" "/home/ben" "/usr/bin/zsh" True (emptyStats 200) ]

-- | The sample report: local time 13 hours east of UTC, 16 GiB of RAM.
sampleReport :: Text
sampleReport = renderReportTz (13 * 3600) sampleNow (wall0 + sampleNow) (16 * 1024 * mib) sampleTerms

------------------------------------------------------------------------------
-- The report

reportTests :: (String -> Bool -> IO ()) -> IO ()
reportTests check = do
  let rep   = sampleReport
      ls    = T.lines rep
      has t = t `T.isInfixOf` rep
      widest t = maximum (0 : map textCells (T.lines t))
  check "the report has a title, the terminals and the sections"
    (all has [ "# Terminal Activity", "## Terminal 1 \x00b7 bash \x00b7 /home/ben/work/cmedit", "## Terminal 2 \x00b7 zsh"
             , "### Running now", "### Recent commands", "### Heaviest", "### Programs" ])
  check "the summary counts terminals and running commands" (has "**2 terminals** \x00b7 **1 running**")
  check "the summary gives local time when a zone is given" (has "updated 22:18:03" && not (has "UTC"))
  check "without a zone the times are UTC and say so"
    ("updated 09:18:03 UTC" `T.isInfixOf` renderReport sampleNow (wall0 + sampleNow) 0 sampleTerms)
  check "the running command leads its block" (any (\l -> "\x25cf  #13   `make -j8`" `T.isPrefixOf` l) ls)
  check "its elapsed time is live" (has "**1m 23s**")
  check "the process tree is indented" (any ("    cc1" `T.isInfixOf`) ls && any ("  sh " `T.isInfixOf`) ls)
  check "a failed command shows its status" (any (\l -> "\x2717  #3 " `T.isPrefixOf` l && "pytest -x tests/" `T.isInfixOf` l) ls)
  check "a killed command shows its signal" (any (\l -> "\x26a1 #6 " `T.isPrefixOf` l && " KILL " `T.isInfixOf` l) ls)
  check "an interrupted command shows its signal" (any (\l -> "\x26a1 #11 " `T.isPrefixOf` l && " INT " `T.isInfixOf` l) ls)
  check "a command no sample caught has dashes, not zeros"
    (any (\l -> "\x2717  #5 " `T.isPrefixOf` l && "\x2013" `T.isInfixOf` l && not (" 0 B" `T.isInfixOf` l)) ls)
  check "the peak of the heaviest command is shown" (has "3.4 GiB" && any (\l -> "most memory" `T.isInfixOf` l && "#7" `T.isInfixOf` l) ls)
  check "the programs table has the compiler" (any (\l -> "   rustc " `T.isPrefixOf` l) ls)
  check "an empty terminal has a friendly line" (has "No commands yet \x2014 run something in the terminal (View > Terminal).")
  check "the footer names the keys" (all has ["`Enter`", "`r` rerun", "`c` copy", "`k` interrupt (`K` kill)", "`e` export CSV"])
  check "no line is wider than 100 cells" (widest rep <= reportWidth)
  check "the same arguments give the same text" (rep == renderReportTz (13 * 3600) sampleNow (wall0 + sampleNow) (16 * 1024 * mib) sampleTerms)
  check "the report ends with a newline and has no control characters" (T.isSuffixOf "\n" rep && T.all (\c -> c == '\n' || c >= ' ') rep)
  -- every command line reads back
  let ids = mapMaybe reportRunAt ls
  check "every finished command has a line that reads back to its id" (all (`elem` ids) [1 .. 12])
  check "the running command reads back too" (13 `elem` ids)
  check "headings, table titles and program rows are no command"
    (all (isNothing . reportRunAt) (filter (\l -> any (`T.isPrefixOf` l) ["#", ">", " ", "-", "`", "*"]) ls))
  check "reportRunAt: forms"
    (reportRunAt "\x2713  #14  09:00:00" == Just 14 && reportRunAt "#7" == Just 7 && reportRunAt "| #12 | x" == Just 12
     && reportRunAt "\x26a1 #130  x" == Just 130 && isNothing (reportRunAt "# Terminal Activity") && isNothing (reportRunAt "#12abc")
     && isNothing (reportRunAt "   #12 indented") && isNothing (reportRunAt "") && isNothing (reportRunAt "#99999999999999999999"))
  -- lines to terminals
  let at p = head ([ i | (i, l) <- zip [0 ..] ls, p l ] ++ [-1])
  check "reportLocate: above the first terminal is nothing" (isNothing (reportLocate ls 0) && isNothing (reportLocate ls 2))
  check "reportLocate: a recent command's line"
    (reportLocate ls (at (\l -> "\x2717  #3 " `T.isPrefixOf` l)) == Just (0, Just 3))
  check "reportLocate: a process row belongs to the running command"
    (reportLocate ls (at ("    cc1" `T.isInfixOf`)) == Just (0, Just 13))
  check "reportLocate: the memory line belongs to the running command"
    (reportLocate ls (at ("   memory" `T.isPrefixOf`)) == Just (0, Just 13))
  check "reportLocate: a heading is its terminal, no command"
    (reportLocate ls (at ("### Programs" `T.isPrefixOf`)) == Just (0, Nothing))
  check "reportLocate: the second terminal" (reportLocate ls (at ("No commands yet" `T.isPrefixOf`)) == Just (1, Nothing))
  check "reportLocate: the footer and past the end are nothing"
    (isNothing (reportLocate ls (length ls - 1)) && isNothing (reportLocate ls (length ls)) && isNothing (reportLocate ls (-1)))
  -- long and wide text cannot break the layout
  let wideCmd = T.replicate 60 "\x6f22\x5b57 `x` | **b** "
      wideSt  = statsSample (snap 501 900 [mkProc 900 shellPid 900 "\x30d7\x30ed\x30b0\x30e9\x30e0\x540d\x524d\x9577\x3044" wideCmd 5 500 (10 * mib) (10 * mib)])
                  (mark 500 5 (MarkExec (Just wideCmd) True)
                    (mark 400 4 (MarkDone (Just 2)) (mark 300 3 (MarkExec (Just wideCmd) True)
                      (mark 250 2 (MarkDone (Just 0)) (mark 200 1 (MarkExec (Just "a\tb\nc\ESC[31m") True) born)))))
      wideRep = renderReport 600 (wall0 + 600) 0
                  [ReportTerm (T.replicate 30 "\x7aef\x672b") (T.replicate 40 "/\x30c7\x30a3\x30ec\x30af\x30c8\x30ea") "/bin/bash" False wideSt]
  check "wide and long command lines stay within 100 cells" (widest wideRep <= reportWidth)
  check "wide text keeps the columns: every recent row's command starts at the same cell"
    (let rows = [ l | l <- T.lines wideRep, isJust (reportRunAt l), "  `" `T.isInfixOf` l, not ("most" `T.isInfixOf` l || "longest" `T.isInfixOf` l), not ("\x25cf" `T.isPrefixOf` l) ]
         cell l = textCells (fst (T.breakOn "`" l))
     in length rows == 2 && length (filter ((== cell (head rows)) . cell) rows) == 2)
  check "control characters and backquotes in a command are made harmless"
    (T.all (\c -> c == '\n' || c >= ' ') wideRep && not ("`x`" `T.isInfixOf` wideRep))
  check "an exited terminal says so" ("\x00b7 exited" `T.isInfixOf` wideRep)
  check "no terminals at all" ("No terminal is open" `T.isInfixOf` renderReport 0 wall0 0 [])
  -- heuristic commands are flagged
  let heur = statsSample (snap 4 shellPid []) (statsSample (snap 2 300 [mkProc 300 shellPid 300 "sleep" "sleep 2" 0 1.5 mib mib]) born)
  check "commands without shell integration are flagged"
    ("No shell integration" `T.isInfixOf` renderReport 5 (wall0 + 5) 0 [ReportTerm "T" "" "/bin/dash" True heur])
  check "reportTitle and reportPath" (reportTitle == "Terminal Activity" && reportPath == "cmedit://Terminal Activity.md")

------------------------------------------------------------------------------
-- CSV

csvTests :: (String -> Bool -> IO ()) -> IO ()
csvTests check = do
  let st = mark 12.5 2 (MarkDone (Just 3))
             (statsSample (snap 11 200 [mkProc 200 shellPid 200 "sh" "sh" 50 10 (7 * mib) (8 * mib)])
               (statsMark 10 1765000000 1 (MarkExec (Just "echo \"a,b\"\nnext") True) "/tmp/x y" born))
      csv = reportCsv [ReportTerm "Term, one" "/" "/bin/bash" True st, ReportTerm "empty" "/" "/bin/sh" True born]
  check "csv: the header"
    (T.takeWhile (/= '\n') csv == "terminal,id,start,command,cwd,duration_s,exit,peak_rss_bytes,avg_rss_bytes,cpu_s,samples")
  check "csv: quoting of commas, quotes and newlines; ISO 8601 UTC start; plain numbers"
    (T.drop 1 (T.dropWhile (/= '\n') csv)
       == "\"Term, one\",1,2025-12-06T05:46:40Z,\"echo \"\"a,b\"\"\nnext\",/tmp/x y,2.500,3,8388608,7340032,0.50,1\n")
  let big = reportCsv sampleTerms
  check "csv: one row per finished command, oldest first"
    (length (T.lines big) == 13 && "Terminal 1,1,2026-12-05T09:01:40Z,git status," `T.isPrefixOf` (T.lines big !! 1))
  check "csv: the running command is not in it" (not ("make -j8" `T.isInfixOf` big))
  check "csv: an unknown exit status is an empty field"
    (",,0,0,0.00,0\n" `T.isSuffixOf` reportCsv [ReportTerm "t" "" "" True (mark 2 1 MarkPrompt (mark 1 1 (MarkExec (Just "x") True) born))])

------------------------------------------------------------------------------
-- Shell integration

-- The integration for a shell that has one.
integ :: FilePath -> FilePath -> [(String, String)] -> Integration
integ shell dir env = maybe (Integration [] [] []) id (shellIntegration shell dir env)

shellTests :: (String -> Bool -> IO ()) -> IO ()
shellTests check = do
  check "shellKind: by file name, a login dash ignored"
    (map shellKind ["/bin/bash", "-bash", "/usr/local/bin/zsh", "-zsh", "fish", "/usr/bin/fish"]
       == map Just [Bash, Bash, Zsh, Zsh, Fish, Fish])
  check "no integration for other shells"
    (all (\s -> isNothing (shellIntegration s "/d" [])) ["/bin/sh", "/bin/dash", "/usr/bin/nu", "bash.exe", "", "/opt/zsh/"])
  let b = integ "/bin/bash" "/run/u/cm" []
      z = integ "-zsh" "/run/u/cm" [("ZDOTDIR", "/home/u/.zsh")]
      z0 = integ "zsh" "/run/u/cm" []
      f = integ "/usr/bin/fish" "/run/u/cm" [("XDG_DATA_DIRS", "/a:/b")]
      f0 = integ "fish" "/run/u/cm" []
  check "bash: --rcfile on the file it writes" (igArgs b == ["--rcfile", "/run/u/cm/bashrc"] && map fst (igFiles b) == ["bashrc"])
  check "every integration sets CMEDIT_TERM=1" (all ((== Just "1") . lookup "CMEDIT_TERM" . igEnv) [b, z, z0, f, f0])
  check "zsh: ZDOTDIR points at its directory, the original is kept"
    (lookup "ZDOTDIR" (igEnv z) == Just "/run/u/cm/zsh" && lookup "CMEDIT_ORIG_ZDOTDIR" (igEnv z) == Just "/home/u/.zsh")
  check "zsh: no original ZDOTDIR, none invented" (isNothing (lookup "CMEDIT_ORIG_ZDOTDIR" (igEnv z0)) && null (igArgs z))
  check "zsh: the four startup files, each reading the user's own"
    (map fst (igFiles z) == ["zsh/.zshenv", "zsh/.zprofile", "zsh/.zshrc", "zsh/.zlogin"]
     && and [ ("builtin source ${ZDOTDIR-$HOME}/" <> T.pack (drop 4 n)) `T.isInfixOf` t | (n, t) <- igFiles z ])
  check "fish: its directory leads XDG_DATA_DIRS"
    (lookup "XDG_DATA_DIRS" (igEnv f) == Just "/run/u/cm/fish:/a:/b" && isNothing (lookup "CMEDIT_FISH_XDG_UNSET" (igEnv f))
     && map fst (igFiles f) == ["fish/fish/vendor_conf.d/cmedit.fish"])
  check "fish: an unset XDG_DATA_DIRS gets the default and is unset again"
    (lookup "XDG_DATA_DIRS" (igEnv f0) == Just "/run/u/cm/fish:/usr/local/share:/usr/share" && lookup "CMEDIT_FISH_XDG_UNSET" (igEnv f0) == Just "1")
  check "the snippets send the marks with BEL terminators"
    (and [ all (`T.isInfixOf` t) ["133;A", "133;B", "133;C", "133;D", "633;E", "]7;file://"] && not ("\\e\\\\" `T.isInfixOf` t)
         | t <- [snd (head (igFiles b)), snd (igFiles z !! 2), snd (head (igFiles f))] ])
  check "the snippets are plain ASCII" (all (T.all (\c -> c == '\n' || (c >= ' ' && c < '\DEL')) . snd) (concatMap igFiles [b, z, f]))
  -- on disk, through the real shells where there are any
  tmp <- getTemporaryDirectory
  ns  <- getMonotonicTimeNSec
  let dir = tmp </> ("cmedit-stats-spec-" ++ show ns)
      write ig = forM_ (igFiles ig) $ \(rel, t) -> do
        createDirectoryIfMissing True (takeDirectory (dir </> rel))
        TIO.writeFile (dir </> rel) t
      bashIg = integ "bash" dir []
      zshIg  = integ "zsh" dir []
      fishIg = integ "fish" dir []
      syntax sh ig = do
        found <- findExecutable sh
        case found of
          Nothing  -> pure ()
          Just exe -> forM_ (igFiles ig) $ \(rel, _) -> do
            (code, _, err) <- readCreateProcessWithExitCode (proc exe ["-n", dir </> rel]) ""
            check (sh ++ " -n accepts " ++ rel ++ (if null err then "" else ": " ++ take 200 err)) (code == ExitSuccess)
  mapM_ write [bashIg, zshIg, fishIg]
  syntax "bash" bashIg
  syntax "zsh" zshIg
  syntax "fish" fishIg
  mbash <- findExecutable "bash"
  msh   <- findExecutable "sh"
  -- the marks need bash 4.4 (PS0); an older bash is left alone, by design
  recent <- case mbash of
    Nothing   -> pure False
    Just bash -> do
      (code, _, _) <- readCreateProcessWithExitCode
        (proc bash ["-c", "(( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) ))"]) ""
      pure (code == ExitSuccess)
  case (mbash, msh) of
    (Just bash, Just sh) | recent -> do
      let home = dir </> "home"
      createDirectoryIfMissing True (home </> "w rk%dir")
      writeFile (home </> ".bashrc") "CMEDIT_SPEC_RC=ran\nPROMPT_COMMAND='printf \"[pc:%s]\" \"$?\"'\nPS1='$ '\nHISTCONTROL=ignoreboth\n"
      -- interactive bash with stdin from a pipe writes its prompts to stderr
      let script = "exec \"$0\" --rcfile \"$1\" -i 2>&1"
          input  = "echo hi\nfalse\necho \"a;b\\\\c\"\n\ncd 'w rk%dir'\necho rc=$CMEDIT_SPEC_RC term=$CMEDIT_TERM\necho n=${CMEDIT_NONCE:-unset}\n. \"$CMEDIT_SPEC_FILE\"\ntrue\nexit\n"
          rcfile = igArgs bashIg !! 1
          env'   = [ ("HOME", home), ("PATH", "/usr/bin:/bin"), ("HOSTNAME", "spechost")
                   , ("CMEDIT_SPEC_FILE", rcfile), ("CMEDIT_NONCE", "n0nce42") ] ++ igEnv bashIg
      r <- try (readCreateProcessWithExitCode ((proc sh ["-c", script, bash, rcfile]) { env = Just env', cwd = Just home }) input)
      case r of
        Left (e :: SomeException) -> check ("bash end to end ran: " ++ show e) False
        Right (_, out, _) -> do
          let o = T.pack out
              ix needle = let (before, rest) = T.breakOn needle o in if T.null rest then Nothing else Just (T.length before)
              c = ix "\ESC]133;C\a"; d0 = ix "\ESC]133;D;0\a"; d1 = ix "\ESC]133;D;1\a"
          check "bash: C, then D;0, then D;1" (isJust c && c < d0 && d0 < d1)
          check "bash: the command line before C, with the nonce" ("\ESC]633;E;echo hi;n0nce42\a\ESC]133;C\a" `T.isInfixOf` o)
          check "bash: the nonce is gone from the environment children see" ("n=unset" `T.isInfixOf` o && not ("n=n0nce42" `T.isInfixOf` o))
          check "bash: sourced again, the nonce is kept" ("\ESC]633;E;true;n0nce42\a" `T.isInfixOf` o)
          check "bash: the command line is escaped as VS Code does" ("\ESC]633;E;echo \"a\\x3bb\\\\\\\\c\";n0nce42\a" `T.isInfixOf` o)
          check "bash: the prompt is wrapped in A and B" ("\ESC]133;A\a$ \ESC]133;B\a" `T.isInfixOf` o)
          check "bash: OSC 7 with the cwd, percent-encoded" ("\ESC]7;file://" `T.isInfixOf` o && "/home/w%20rk%25dir\a" `T.isInfixOf` o)
          check "bash: the user's .bashrc ran first and CMEDIT_TERM is set" ("rc=ran term=1" `T.isInfixOf` o)
          check "bash: the user's PROMPT_COMMAND still runs and sees the status" ("[pc:0]" `T.isInfixOf` o && "[pc:1]" `T.isInfixOf` o)
          check "bash: an empty line sends no C and no D"
            (T.count "\ESC]133;C\a" o == 9 && T.count "\ESC]133;D;" o == 8)
          check "bash: sourced twice, the hooks still run once per prompt"
            (let afterTwice = snd (T.breakOnEnd "CMEDIT_SPEC_FILE" o)
             -- (readline may draw a prompt twice, so the prompt marks are not counted)
             in T.count "\ESC]7;" afterTwice == 2 && T.count "\ESC]133;D;" afterTwice == 2 && T.count "[pc:" afterTwice == 2)
    _ -> pure ()
  removePathForcibly dir

------------------------------------------------------------------------------
-- The control socket's wire format

-- xorshift64*
next :: Word64 -> Word64
next x0 = let x1 = x0 `xor` (x0 `shiftR` 12); x2 = x1 `xor` (x1 * 33554432); x3 = x2 `xor` (x2 `shiftR` 27)
          in x3 * 2685821657736338717

rands :: Word64 -> [Int]
rands = map (\x -> fromIntegral (x `shiftR` 33)) . tail . iterate next

ctlTests :: (String -> Bool -> IO ()) -> IO ()
ctlTests check = do
  let reqs = [ CtlOpen "/home/u/a.txt" Nothing False, CtlOpen "/home/u/\x6f22\x5b57 file.md" (Just 120) True
             , CtlOpen "/" (Just 0) False, CtlOpen ('/' : replicate 4095 'x') (Just 2147483647) True
             , CtlText "stdin" "hello\nworld\n" False, CtlText "" "" True
             , CtlText "\x6a19\x6e96\x5165\x529b" (T.replicate 5000 "line \x2713\n") True ]
      resps = [CtlOk, CtlClosed, CtlErr "no such file", CtlErr "", CtlErr "\x30a8\x30e9\x30fc"]
      isLeft = either (const True) (const False)
  check "requests round-trip" (all (\r -> decodeReq (encodeReq r) == Right r) reqs)
  check "responses round-trip" (all (\r -> decodeResp (encodeResp r) == Right r) resps)
  check "maxCtlFrame is 16 MiB and 8 KiB" (maxCtlFrame == 16 * 1024 * 1024 + 8 * 1024)
  check "ctlFrameLen gives the whole frame's length from its header"
    (all (\r -> let e = encodeReq r in ctlFrameLen (BS.take ctlHeaderLen e) == Right (BS.length e)) reqs)
  check "a request is not a response, nor the reverse"
    (all (isLeft . decodeResp . encodeReq) reqs && all (isLeft . decodeReq . encodeResp) resps)
  check "a relative path is refused" (isLeft (decodeReq (encodeReq (CtlOpen "a.txt" Nothing False))))
  check "an empty path is refused" (isLeft (decodeReq (encodeReq (CtlOpen "" Nothing False))))
  check "a path with a NUL is refused" (isLeft (decodeReq (encodeReq (CtlOpen "/a\NULb" Nothing False))))
  check "a path over 4 KiB is refused" (isLeft (decodeReq (encodeReq (CtlOpen ('/' : replicate 4096 'x') Nothing False))))
  check "text over 16 MiB is refused, by the header alone"
    (let e = encodeReq (CtlText "t" (T.replicate (16 * 1024 * 1024 + 9000) "a") False)
     in isLeft (ctlFrameLen (BS.take ctlHeaderLen e)) && isLeft (decodeReq e))
  check "text of exactly 16 MiB is accepted"
    (let r = CtlText "t" (T.replicate (16 * 1024 * 1024) "a") True in decodeReq (encodeReq r) == Right r)
  let good = encodeReq (CtlOpen "/a/b" (Just 7) True)
      setAt i v bs = BS.take i bs <> BS.singleton v <> BS.drop (i + 1) bs
  check "invalid UTF-8 in a path is refused" (isLeft (decodeReq (setAt 11 0xff good)))
  check "a wrong magic byte is refused" (isLeft (decodeReq (setAt 0 0xC2 good)))
  check "an unknown type is refused" (isLeft (decodeReq (setAt 1 9 good)))
  check "a flag that is not 0 or 1 is refused" (isLeft (decodeReq (setAt (BS.length good - 1) 2 good)))
  check "trailing bytes are refused" (isLeft (decodeReq (good <> "x")))
  check "every truncation of a frame is refused"
    (and [ isLeft (decodeReq (BS.take n e)) | r <- take 6 reqs, let e = encodeReq r, n <- [0 .. min 64 (BS.length e) - 1] ++ [BS.length e - 1] ])
  check "an empty frame is refused" (isLeft (decodeReq BS.empty) && isLeft (decodeResp BS.empty))
  -- random, truncated and corrupted frames: a Left or a valid value, never an exception
  let seeds = take 4000 (iterate next 0x9E3779B97F4A7C15)
      frameOf s =
        let rs = rands s
            base = encodeReq (reqs !! (rs !! 0 `mod` 6))
            n = BS.length base
        in case rs !! 1 `mod` 5 of
             0 -> BS.pack (map fromIntegral (take (rs !! 2 `mod` 80) (drop 3 rs)))                      -- noise
             1 -> BS.pack ([0xC1, fromIntegral (rs !! 2 `mod` 4)] ++ map fromIntegral (take (rs !! 3 `mod` 60) (drop 4 rs)))
             2 -> BS.take (rs !! 2 `mod` (n + 1)) base                                                 -- cut
             3 -> setAt (rs !! 2 `mod` n) (fromIntegral (rs !! 3)) base                                -- one byte changed
             _ -> let i = rs !! 2 `mod` n in BS.take i base <> BS.pack (map fromIntegral (take 4 (drop 3 rs))) <> BS.drop i base
      valid (Right (CtlOpen p _ _)) = take 1 p == "/" && length p <= 4096 && '\NUL' `notElem` p
      valid (Right (CtlText t _ _)) = T.length t <= 4096
      valid (Left _) = True
  outcomes <- mapM (\s -> try (evaluate (let f = frameOf s
                                             a = decodeReq f
                                             b = decodeResp f
                                         in length (show a) `seq` length (show b) `seq` (valid a, isLeft a)))) seeds
  check "4000 random, cut and corrupted frames decode without an exception"
    (all (\o -> case o of { Left (_ :: SomeException) -> False; Right _ -> True }) outcomes)
  check "what decodes from them is a valid request" (all (\o -> case o of { Right (ok, _) -> ok; _ -> True }) outcomes)
  check "most of them are refused" (length [ () | Right (_, True) <- outcomes ] > 2500)
