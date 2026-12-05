# 0046 — Contracts between the work packages

Plan: `0046-integrated-terminal-panel.md`. Written 2026-12-05 for a parallel
build: four packages, each in its own git worktree and branch, merged into
`p46/integration`.

**The signatures below are frozen.** A package may add exports, but must not
change or remove one listed here without saying so in its final report (the
hub is written against them at the same time). Shared types live in
`src/Cmedit/TermTypes.hs` (already written; read it first). Do not edit
`TermTypes.hs`; if you need a change there, report it.

| Package | Branch / worktree | Owns |
|---|---|---|
| VT | `p46/vt`, `../cmedit-46-vt` | `src/Cmedit/Vt.hs`, `src/Cmedit/VtScreen.hs`, `test/VtSpec.hs` |
| PTY | `p46/pty`, `../cmedit-46-pty` | `cbits/cmedit_term.c` (additions), `platform/*/Cmedit/Term.hs` (additions), `src/Cmedit/ProcStat.hs`, `src/Cmedit/VtKeys.hs`, `test/PtySpec.hs`, `test/VtKeysSpec.hs` |
| STATS | `p46/stats`, `../cmedit-46-stats` | `src/Cmedit/TermStats.hs`, `src/Cmedit/TermReport.hs`, `src/Cmedit/ShellInteg.hs`, `src/Cmedit/CtlProto.hs`, `test/TermStatsSpec.hs` |
| HUB | `p46/integration`, `../cmedit-46` | everything else: `TermPanel`, `EditorState`, `Editor*`, `Render`, `App`, `Menu`, `ConfigFile`, `Main`, `test/Spec.hs`, docs, PTY harness |

Leaf packages touch **only** the files in their row (plus a throwaway test
runner they delete before finishing). Each spec module exports
`xxxSpec :: (String -> Bool -> IO ()) -> IO ()` like `test/HintBarSpec.hs`;
the hub adds it to `test/Spec.hs` at merge time.

## VT — `Cmedit.VtScreen` (and its parser `Cmedit.Vt`)

Hot modules: full `-O2`, **no** cold pragma. Pure. Imports only `Types`,
`Width`, `TermTypes`, boot libraries.

```haskell
data VtScreen                      -- abstract; strict; rows are packed arrays
newVtScreen   :: Int -> Int -> Int -> VtScreen        -- scrollback cap (lines), rows, cols
feed          :: ByteString -> VtScreen -> (VtScreen, [VtEvent])
                 -- any chunking: a UTF-8 sequence or escape split across
                 -- calls is carried in the state
resizeVt      :: Int -> Int -> VtScreen -> VtScreen   -- rows, cols (truncate, do not re-wrap)
vtSize        :: VtScreen -> (Int, Int)               -- (rows, cols)
vtModes       :: VtScreen -> VtModes
vtCursor      :: VtScreen -> Maybe (Int, Int)         -- (row, col) on the live screen; Nothing when hidden
vtCursorShape :: VtScreen -> (CursorShape, Bool)      -- shape, blinking
vtTitle       :: VtScreen -> Text
vtSyncHeld    :: VtScreen -> Bool                     -- ?2026 set: the hub may keep the last frame (with a timeout)
vtAltActive   :: VtScreen -> Bool

-- Absolute line numbers: every line that ever existed on the primary screen
-- has one, counting from 0 at the first line; they never change, so marks
-- and selections survive scrollback trimming. The live screen's row r is
-- line (vtFirstAbs s + vtScrollbackLen s + r).
vtFirstAbs      :: VtScreen -> Int                    -- abs number of the oldest retained line
vtScrollbackLen :: VtScreen -> Int                    -- retained lines above the primary screen
vtLineCount     :: VtScreen -> Int                    -- scrollback + rows

-- Rendering. offset 0 = the live screen; k > 0 = scrolled k lines back into
-- the scrollback (clamped). On the alternate screen the offset is ignored.
-- Exactly cols cells; a wide glyph is its head cell plus a continuation cell
-- whose char is '\0' (= Render.contChar); colours are Types.Color as sent
-- (named, Color256, ColorRGB; the renderer maps them down); attributes use
-- Types' attr bits; OSC 8 links go in cellLink; combining marks in cellComb.
vtViewCells   :: VtScreen -> Int -> Int -> [Cell]     -- offset, view row
vtLineText    :: VtScreen -> Int -> Maybe (Text, Bool) -- abs line -> (text without trailing blanks, soft-wrapped into the next line)
vtTextRange   :: VtScreen -> (Int, Int) -> (Int, Int) -> Text
                 -- (abs line, col) inclusive start .. exclusive end; soft wraps joined, hard breaks as '\n'
vtAllText     :: VtScreen -> Text                     -- scrollback + primary screen, for "open as document"
```

Bounds (hostile output): at most 32 CSI params, params clamped to 65535, OSC/DCS
strings capped (4 KiB titles, 1 MiB OSC 52, else 64 KiB), tab stops by width,
scrollback by the cap, rows/cols clamped 1..1000. Malformed input is dropped,
never an exception.

## PTY — `Cmedit.Term` additions (both platforms, identical exports)

```haskell
data Pty                                              -- master fd, child pid
ptySupported  :: Bool                                 -- False on Windows until ConPTY
ptySpawn      :: FilePath -> [String] -> [(String, String)] -> FilePath -> (Int, Int)
              -> IO (Either String Pty)
                 -- program, args, the COMPLETE environment, cwd, (rows, cols).
                 -- setsid + TIOCSCTTY, signals reset to default, fds >2 closed.
ptyRead       :: Pty -> IO ByteString                 -- blocks this Haskell thread only (threadWaitRead); <= 64 KiB; empty = EOF
ptyWrite      :: Pty -> ByteString -> IO ()           -- all bytes; never blocks the RTS
ptyResize     :: Pty -> (Int, Int) -> IO ()           -- TIOCSWINSZ (rows, cols)
ptyPid        :: Pty -> Int
ptyForeground :: Pty -> IO (Maybe Int)                -- tcgetpgrp on the master
ptySignal     :: Pty -> PtySignal -> IO ()            -- killpg the foreground group (else the child)
ptyReap       :: Pty -> IO (Maybe Int)                -- non-blocking waitpid: Just status once exited (128+n for signal n)
ptyClose      :: Pty -> IO ()                         -- SIGHUP the session's groups, close the master, reap (SIGKILL after 0.5 s)
procClockTicks :: Int                                 -- sysconf(_SC_CLK_TCK)

-- Control socket (Unix domain stream socket; the `network` package is not available)
data CtlServer
ctlListen     :: FilePath -> IO (Either String CtlServer)   -- creates the socket mode 0600 (dir must be 0700)
ctlAccept     :: CtlServer -> IO Handle                     -- blocks this thread only
ctlCloseServer :: CtlServer -> IO ()                        -- closes and unlinks
ctlConnect    :: FilePath -> IO (Either String Handle)
```

## PTY — `Cmedit.ProcStat` (portable source, Linux data)

```haskell
sampleTree    :: Int -> Maybe Int -> IO ProcSnapshot
                 -- shell pid, foreground pgid: the shell and every descendant.
                 -- Walks /proc/<pid>/task/<tid>/children, falling back to a
                 -- /proc scan; [] processes where /proc is absent (not Linux).
parseStat     :: ByteString -> Maybe ProcSample        -- /proc/<pid>/stat (comm may hold spaces and ')')
parseStatus   :: ByteString -> ProcSample -> ProcSample -- fills VmRSS, VmHWM, Threads
parseIo       :: ByteString -> ProcSample -> ProcSample
```

## PTY — `Cmedit.VtKeys` (pure)

```haskell
encodeKey   :: VtModes -> Key -> Maybe ByteString     -- Nothing: the key has no bytes (KResize, KReply ...)
encodeMouse :: VtModes -> MouseEvent -> Maybe ByteString -- coordinates already relative to the panel's grid (0-based)
encodePaste :: VtModes -> Text -> ByteString          -- bracketed when asked; ESC and C1 stripped from the payload
encodeFocus :: VtModes -> Bool -> Maybe ByteString
```

## STATS — `Cmedit.TermStats` (pure, cold)

```haskell
data TermStats                                        -- one terminal's history; bounded
data CmdRun = CmdRun
  { crId :: !Int, crCmd :: !Text, crCwd :: !Text
  , crStart :: !Double, crEnd :: !(Maybe Double)      -- monotonic secs
  , crStartWall :: !Double                            -- POSIX secs, for display
  , crExit :: !(Maybe Int)
  , crPeakRss :: !Int, crAvgRss :: !Int, crCpuSecs :: !Double, crPeakCpu :: !Double  -- CPU in percent of one core
  , crSamples :: !Int
  , crRssSpark :: !(Seq Int), crCpuSpark :: !(Seq Int)  -- bounded (last 120 samples)
  , crProcs :: ![ProcSummary]                         -- per program in the command, by peak memory
  , crLine :: !(Maybe Int)                            -- abs line of the command's output start
  , crExact :: !Bool                                  -- boundaries from shell integration, not the heuristic
  }
data ProcSummary = ProcSummary { prPid :: !Int, prName :: !Text, prCmdline :: !Text
  , prPeakRss :: !Int, prCpuSecs :: !Double, prFirst :: !Double, prLast :: !Double, prAlive :: !Bool }
data LiveProc = LiveProc { lpSample :: !ProcSample, lpCpuPct :: !Double, lpAge :: !Double, lpDepth :: !Int }

emptyStats   :: Int -> TermStats                      -- history cap (runs kept)
statsMark    :: Double -> Double -> Int -> ShellMark -> Text -> TermStats -> TermStats
                -- mono now, wall now, abs line, mark, cwd
statsSample  :: ProcSnapshot -> TermStats -> TermStats
                -- folds one sample; without marks, a run starts when the
                -- foreground group leaves the shell's and ends when it returns
statsRuns    :: TermStats -> [CmdRun]                 -- finished, newest first
statsCurrent :: TermStats -> Maybe CmdRun             -- running now
statsLive    :: TermStats -> [LiveProc]               -- last sample's process tree (shell excluded), tree order
statsShell   :: TermStats -> Maybe LiveProc           -- the shell itself
statsBusy    :: TermStats -> Bool                     -- a command is running (sampling needed)
sparkline    :: Int -> [Int] -> Text                  -- width, values -> ▁▂▃▄▅▆▇█
fmtBytes     :: Int -> Text                           -- 1.4 GiB, 312 MiB, 18 KiB
fmtDuration  :: Double -> Text                        -- 850 ms, 12.4 s, 3m 07s, 2h 14m
```

## STATS — `Cmedit.TermReport` (pure, cold)

```haskell
data ReportTerm = ReportTerm { rtName :: !Text, rtCwd :: !Text, rtShell :: !Text
                             , rtAlive :: !Bool, rtStats :: !TermStats }
renderReport :: Double -> Double -> Int -> [ReportTerm] -> Text
                -- mono now, wall now, total RAM bytes, terminals.
                -- Markdown (the manual's lexer colours it); the line of each
                -- run starts "#<crId>" so the hub can map a cursor line to a run.
reportRunAt  :: Text -> Maybe Int                     -- the run id a report line belongs to, if any
reportCsv    :: [ReportTerm] -> Text                  -- one row per finished run, RFC 4180
```

## STATS — `Cmedit.ShellInteg` (pure, cold)

```haskell
data Integration = Integration
  { igFiles :: ![(FilePath, Text)]                    -- relative to the private dir; written 0600
  , igEnv   :: ![(String, String)]                    -- added to / overriding the environment
  , igArgs  :: ![String] }                            -- extra shell arguments
shellIntegration :: FilePath -> FilePath -> [(String, String)] -> Maybe Integration
                    -- shell path, private dir (absolute), current environment.
                    -- bash, zsh, fish; Nothing for any other shell.
```

## STATS — `Cmedit.CtlProto` (pure, cold)

```haskell
data CtlReq  = CtlOpen !FilePath !(Maybe Int) !Bool   -- absolute path, line, wait until closed
             | CtlText !Text !Text !Bool              -- title, content (stdin), wait
             deriving (Eq, Show)
data CtlResp = CtlOk | CtlClosed | CtlErr !Text deriving (Eq, Show)
encodeReq  :: CtlReq -> ByteString;  decodeReq  :: ByteString -> Either String CtlReq
encodeResp :: CtlResp -> ByteString; decodeResp :: ByteString -> Either String CtlResp
-- one request per connection; length-prefixed frames; capped (16 MiB text, 4 KiB path)
maxCtlFrame :: Int
```

## Rules for every package

- Read `CLAUDE.md`, `CONTRIBUTING.md` and `docs/architecture/README.md` first.
- Boot libraries only. No `unix` imports in `src/`. New cold modules carry the
  cold pragma as their first line; `Vt`/`VtScreen` do not.
- Bounded memory is correctness: strict fields, no lazy accumulators, every
  history capped.
- **Do not run `make`, `make test` or `make test-full` in a leaf worktree.**
  Compile only your modules and spec with a throwaway runner:
  `ghc -j4 +RTS -A64m -RTS --make /tmp/<pkg>-run/Main.hs -isrc -itest -iplatform/posix cbits/cmedit_term.c -outputdir /tmp/<pkg>-run/out -o /tmp/<pkg>-run/run -O1 $(PKGS_POSIX) $(EXTS) $(WARN)`
  with the flag lists copied from the `Makefile`. Your build must be free of
  warnings under `$(WARN)`.
- Commit on your branch when done (message style: see `git log`; one
  paragraph, no AI attribution). Delete the throwaway runner first.
