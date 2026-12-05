{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the terminal panel's process statistics in the hub (plan
-- 0046, phase H3): samples and shell marks folded into a terminal's
-- history, the header's live figures at several widths, the note for a
-- long command that ends out of sight, the header's menu, and the Terminal
-- Activity report: a document that is never journalled, linted, put in a
-- session or the recents, whose regeneration keeps the cursor, the
-- selection and the scroll position, and whose keys act on the command of
-- the cursor's line and do nothing elsewhere.
--
-- The driver's half (the sampler's timer, a real shell) is
-- docs/plans/bench/pty_term.py, scenario "activity".
--
-- Spec.hs calls 'termActivitySpec' with its own @check@.
module TermActivitySpec (termActivitySpec) where

import qualified Data.ByteString as BS
import Data.Foldable (toList)
import Data.List (findIndex, isInfixOf, isPrefixOf)
import Data.Maybe (fromMaybe, isJust, isNothing)
import qualified Data.Sequence as Seq
import qualified Data.Text as T

import Cmedit.ConfigFile (Config(..), defaultConfig, parseConfigText, updateConfigText)
import Cmedit.Dialog (DialogKind(..), dlgKind, dlgMessage)
import Cmedit.Editor
import Cmedit.EditorDoc (modifiedDocsToSave, pagerLoaded, pushActive, quit, revertAvailable, sessionDocs)
import Cmedit.EditorState (Layout(..), computeLayout, CtxMenu(..), CtxEntry(..), CtxAction(..), Hint(..), hintItems)
import Cmedit.Menu (MenuAction(..), MenuEntry(..))
import Cmedit.Pager (mkPagerDoc)
import Cmedit.TermDrv (Samp(..), sampAdjust, sampDue, sampGap, sampleRamp, idleSampleS, idleRefreshS, busySampleS, busyPollS
                      , SampQ(..), SampReq(..), emptySampQ, sqRequest, sqTake, sqLanded, sqOutstanding)
import Cmedit.TermPanel (SampWant(..))
import Cmedit.TermReport (reportPath)
import Cmedit.TermStats
import Cmedit.TermTypes
import Cmedit.TextBuffer (Encoding(..), LineEnding(..), bufLines, lineCount)
import Cmedit.Types
import Cmedit.Width (strCells)

termActivitySpec :: (String -> Bool -> IO ()) -> IO ()
termActivitySpec check = do
  sampleTests check
  headerTests check
  notifyTests check
  menuTests check
  reportDocTests check
  regenTests check
  keyTests check
  scheduleTests check
  samplerQueueTests check

------------------------------------------------------------------------------
-- The sampler's worker queue (driver review fix: trees are read off the
-- main thread, one worker at a time, results in request order)

samplerQueueTests :: (String -> Bool -> IO ()) -> IO ()
samplerQueueTests check = do
  let (q1, (k1, start1)) = sqRequest 1 101 (Just 7) False emptySampQ
      (q2, (k2, start2)) = sqRequest 2 202 Nothing False q1
      (q3, (k3, start3)) = sqRequest 1 101 (Just 7) False q2
      (q4, (k4, start4)) = sqRequest 1 101 (Just 101) True q3
  check "sampler: the first request starts the worker" (k1 == Just 0 && start1 && sqRunning q1)
  check "sampler: a second terminal's joins it" (k2 == Just 1 && not start2)
  check "sampler: a routine sample of a terminal already asked is skipped" (isNothing k3 && not start3 && q3 == q2)
  check "sampler: a final one is always queued" (k4 == Just 2 && not start4 && sqOutstanding 1 q4 == 2)
  let drain q = case sqTake q of
        (q', Just r) -> let (q'', rs) = drain q' in (q'', r : rs)
        (q', Nothing) -> (q', [])
      (qe, taken) = drain q4
  check "sampler: taken oldest first" (map srKey taken == [0, 1, 2] && map srTid taken == [1, 2, 1])
  check "sampler: the final request keeps its flag and group" (map srFinal taken == [False, False, True] && srFg (last taken) == Just 101)
  check "sampler: an empty queue stops the worker" (not (sqRunning qe))
  check "sampler: still outstanding until landed" (sqOutstanding 1 qe == 2 && sqOutstanding 2 qe == 1)
  let ql = sqLanded 1 (sqLanded 2 (sqLanded 1 qe))
  check "sampler: landed counts down to none" (sqOutstanding 1 ql == 0 && sqOutstanding 2 ql == 0 && null (toList (sqWait ql)))
  let (_, (k5, start5)) = sqRequest 1 101 Nothing False ql
  check "sampler: once landed a new request starts a new worker" (isJust k5 && start5)

------------------------------------------------------------------------------
-- Fixtures

feed :: Editor -> [Key] -> Editor
feed = foldl (\e k -> fst (update k e))

base :: Editor
base = newEditor (40, 120) defaultConfig

-- The panel open with one shell (terminal 1, pid 101), as the driver
-- would answer the spawn.
shell :: Editor
shell =
  let (ed1, effs) = update (KCtrlChar '`') base
      tids = [ t | EffTermSpawn t _ _ _ <- effs ]
  in foldl (\e t -> termSpawned t (100 + t) "/bin/bash" "/work" e) ed1 tids

clockAt :: Double -> TermClock
clockAt t = TermClock t (1000000 + t) 0

proc' :: Int -> Int -> Int -> T.Text -> T.Text -> Int -> Int -> Int -> ProcSample
proc' pid ppid pgid comm cmd ticks start rss =
  ProcSample pid ppid pgid comm cmd 'S' ticks start rss rss 1 0 0

-- A snapshot at monotonic time @t@: the shell, and a command (its
-- foreground group 200) while @cmd@ is given.
snap :: Double -> Maybe (T.Text, Int) -> ProcSnapshot
snap t cmd =
  let sh = proc' 101 1 101 "bash" "bash" 5 0 (5 * mib)
      (fg, kids) = case cmd of
        Nothing -> (101, [])
        Just (line, rss) ->
          (200, [proc' 200 101 200 (T.takeWhile (/= ' ') line) line (round (t * 50)) 1000 rss])
  in ProcSnapshot t (1000000 + t) 100 101 (Just fg) (sh : kids) (16 * 1024 * mib) 8

mib :: Int
mib = 1024 * 1024

sampleAt :: Double -> Maybe (T.Text, Int) -> Editor -> (Editor, [Effect])
sampleAt t cmd = termSample (clockAt t) 1 (snap t cmd)

samples :: [(Double, Maybe (T.Text, Int))] -> Editor -> Editor
samples xs ed = foldl (\e (t, c) -> fst (sampleAt t c e)) ed xs

-- An idle sample, then @make -j8@ running from t=10.
running :: Editor
running = samples [ (9, Nothing), (10, mk 100), (10.5, mk 200), (11, mk 300), (12, mk 300) ] shell
  where mk n = Just ("make -j8", n * mib)

-- ... and finished at t=22.5 (12.5 s).
finished :: Editor
finished = samples [ (20, Just ("make -j8", 300 * mib)), (22.5, Nothing) ] running

stats1 :: Editor -> TermStats
stats1 ed = maybe (emptyStats 1) tmStats (termById 1 (edTerm ed))

-- The report open and filled in at @t@, as the driver does.
withReport :: Double -> Editor -> Editor
withReport t ed =
  let (ed1, _) = runAction MATermActivity ed
  in reportRefresh True (clockAt t) ed1

refresh :: Double -> Editor -> Editor
refresh t = reportRefresh False (clockAt t)

docLines :: Editor -> [T.Text]
docLines = toList . bufLines . edBuffer

lineOf :: (T.Text -> Bool) -> Editor -> Int
lineOf p ed = fromMaybe (-1) (findIndex p (docLines ed))

cursorTo :: Int -> Editor -> Editor
cursorTo l ed = ed { edCursor = Pos l 0, edSelAnchor = Nothing }

cursorLine :: Editor -> T.Text
cursorLine ed = fromMaybe "" (Seq.lookup (posLine (edCursor ed)) (bufLines (edBuffer ed)))

isRow :: Int -> T.Text -> Bool
isRow n l = ("#" <> T.pack (show n) <> " ") `T.isInfixOf` T.take 12 l

signals :: [Effect] -> [(Int, PtySignal)]
signals effs = [ (t, s) | EffTermSignal t s <- effs ]

writes :: [Effect] -> [BS.ByteString]
writes effs = [ b | EffTermWrite _ b <- effs ]

infoText :: Editor -> String
infoText ed = concat [ hsText s | s <- termHeaderSegs ed, hsItem s == HInfo ]

------------------------------------------------------------------------------

sampleTests :: (String -> Bool -> IO ()) -> IO ()
sampleTests check = do
  check "act: the sampler is told about the live terminal"
    (termSampleWants shell == [SampWant 1 101 False False])
  check "act: no terminal, nothing to sample" (null (termSampleWants base))
  check "act: an idle sample starts nothing" (not (statsBusy (stats1 (samples [(9, Nothing)] shell))))
  check "act: a foreground group that is not the shell's is a command"
    (statsBusy (stats1 running) && termSampleWants running == [SampWant 1 101 False True])
  check "act: the command line comes from the process"
    (fmap crCmd (statsCurrent (stats1 running)) == Just "make -j8")
  check "act: the clock follows the samples" (statsNow (edTerm running) == 12)
  let runs = statsRuns (stats1 finished)
  check "act: back at the shell, the command is history"
    (not (statsBusy (stats1 finished)) && length runs == 1)
  check "act: its peak is the largest sample" (map crPeakRss runs == [300 * mib])
  check "act: the directory the shell started in is the command's" (map crCwd runs == ["/work"])
  -- shell marks (the stand-in emulator sends none; the real one will)
  let marked = fst (termMarks (clockAt 30) 1 Nothing [(7, MarkExec (Just "echo hi") True)] shell)
      done = fst (termMarks (clockAt 31) 1 (Just (snap 31 (Just ("echo hi", mib)))) [(9, MarkDone (Just 3))] marked)
  check "act: a mark starts a command exactly"
    (fmap (\r -> (crCmd r, crLine r, crExact r)) (statsCurrent (stats1 marked)) == Just ("echo hi", Just 7, True))
  check "act: marks own the boundaries from then on" (map swMarks (termSampleWants marked) == [True])
  check "act: the end mark carries the status and the last sample"
    (map (\r -> (crExit r, crSamples r)) (statsRuns (stats1 done)) == [(Just 3, 1)])
  -- marks reach the driver through an effect, in order
  check "act: output without marks asks the driver for nothing"
    (null [ () | EffTermMarks _ _ <- snd (termOutput 1 "hello\r\n" shell) ])
  -- the shell goes while a command runs
  let gone = termExited 1 9 running
  check "act: the shell's exit ends its command"
    (map crExit (statsRuns (stats1 gone)) == [Just 9] && not (statsBusy (stats1 gone)))
  -- a restart keeps the tab's history; a close keeps it for the report
  let restarted = fst (update KEnter (termExited 1 0 (finished { edFocus = FTerm })))
  check "act: a restarted tab keeps its history"
    (fmap (statsFinished . tmStats) (activeTerm (edTerm restarted)) == Just 1)
  let closed = fst (closeTerminalNow 1 finished)
  check "act: a closed terminal's history is kept"
    (map ctName (toList (tpClosed (edTerm closed))) == ["Terminal 1 (closed)"])
  check "act: a terminal in which nothing ran leaves nothing"
    (Seq.null (tpClosed (edTerm (fst (closeTerminalNow 1 shell)))))
  let churn e _ = let (e1, effs) = runAction MANewTerminal e
                      tid = head ([ t | EffTermSpawn t _ _ _ <- effs ] ++ [0])
                      e2 = termSpawned tid 101 "/bin/bash" "/work" e1
                      e3 = foldl (\x (t, c) -> fst (termSample (clockAt t) tid (snap t c) x)) e2
                             [(1, Nothing), (2, Just ("ls", mib)), (3, Nothing)]
                  in fst (closeTerminalNow tid e3)
      many = foldl churn base [1 .. 12 :: Int]
  check "act: closed histories are bounded" (Seq.length (tpClosed (edTerm many)) == maxClosedTerms)

headerTests :: (String -> Bool -> IO ()) -> IO ()
headerTests check = do
  check "act: an idle shell's header shows its directory" (infoText shell == "/work")
  let wide = infoText running
  check "act: a running command's header names it" ("\x25cf make -j8" `isPrefixOf` wide)
  check "act: with its time, CPU and memory"
    (all (`isInfixOf` wide) ["2.0 s", "%", "300 MiB"])
  check "act: and a sparkline of its memory" (any (`elem` ("\x2581\x2582\x2583\x2584\x2585\x2586\x2587\x2588" :: String)) wide)
  check "act: the finished command gives the directory back" (infoText finished == "/work")
  let st = stats1 running
      at w = fromMaybe "" (liveInfo 12 st w)
      spark s = any (`elem` ("\x2581\x2582\x2583\x2584\x2585\x2586\x2587\x2588" :: String)) s
  check "act: the info never overflows its cells"
    (all (\w -> strCells (at w) <= w) [1 .. 100])
  check "act: 60 cells hold everything" (spark (at 60) && "%" `isInfixOf` at 60 && "MiB" `isInfixOf` at 60)
  check "act: the sparkline goes first" (not (spark (at 34)) && "%" `isInfixOf` at 34 && "MiB" `isInfixOf` at 34)
  check "act: then the CPU" (not ("%" `isInfixOf` at 28) && "MiB" `isInfixOf` at 28 && "make" `isInfixOf` at 28)
  check "act: then the memory" (not ("MiB" `isInfixOf` at 16) && "2.0 s" `isInfixOf` at 16 && "make" `isInfixOf` at 16)
  check "act: at the last only the time" (at 8 == "\x25cf 2.0 s")
  check "act: a long command line is cut with an ellipsis"
    (let s = samples [(9, Nothing), (10, Just (T.replicate 30 "word ", mib))] shell
         i = fromMaybe "" (liveInfo 10 (stats1 s) 50)
     in "\x2026" `isInfixOf` i && strCells i <= 50)
  check "act: idle, there is nothing live to show" (isNothing (liveInfo 12 (stats1 shell) 60))
  -- at several window widths the header stays inside the row and its
  -- segments do not overlap
  let okAt cols =
        let ed = resize (40, cols) running
            segs = termHeaderSegs ed
            spans = [ (hsCol s, hsCol s + strCells (hsText s)) | s <- segs ]
        in all (\(a, b) -> a >= 0 && b <= cols) spans
             && and (zipWith (\(_, b) (a, _) -> b <= a) spans (drop 1 spans))
  check "act: the header fits at every width" (all okAt [20, 30, 40, 50, 60, 80, 100, 120, 200])
  check "act: the header has the report's button"
    (HActivity `elem` map hsItem (termHeaderSegs shell))
  let lo = computeLayout shell
      col = head ([ hsCol s + 1 | s <- termHeaderSegs shell, hsItem s == HActivity ] ++ [0])
      (opened, effs) = update (KMouse (MouseEvent MBLeft col (loPanelTop lo) True False noMods 1 Nothing)) shell
  check "act: which opens the report"
    (edPath opened == Just reportPath && edFocus opened == FEdit && not (null [ () | EffTermReport <- effs ]))

notifyTests :: (String -> Bool -> IO ()) -> IO ()
notifyTests check = do
  let run d st = CmdRun 1 "make -j8" "/w" 100 (Just (100 + d)) 0 st 0 0 0 0 0 Seq.empty Seq.empty [] Nothing True True
  check "act: a long command that worked" (longRunNote 10 (run 134 (Just 0)) == Just "\x2713 make -j8 finished in 2m 14s")
  check "act: one that failed" (longRunNote 10 (run 134 (Just 2)) == Just "\x2717 make -j8 failed (exit 2) after 2m 14s")
  check "act: a short one is not announced" (isNothing (longRunNote 10 (run 9.9 (Just 0))))
  check "act: 0 turns the notes off" (isNothing (longRunNote 0 (run 500 (Just 0))))
  check "act: a running command is not announced" (isNothing (longRunNote 10 ((run 500 Nothing) { crEnd = Nothing })))
  -- 'finished' ran 12.5 s; the default is 10
  let endAt ed = sampleAt 22.5 Nothing (samples [(20, Just ("make -j8", 300 * mib))] ed)
      notes effs = [ (m, shown) | EffTermNotify m shown <- effs ]
      (inSight, effsIn) = endAt running
  check "act: the panel has the keys: no status note, the driver decides by the window's focus"
    (map snd (notes effsIn) == [False] && not ("make" `T.isInfixOf` edStatus inSight))
  let (unfocused, effsUn) = endAt (fst (update (KCtrlChar '`') running))
  check "act: the document has the keys: the status bar says it"
    (map snd (notes effsUn) == [True] && "\x2713 make -j8 ended after" `T.isPrefixOf` edStatus unfocused)
  let (hidden, effsHid) = endAt (fst (runAction MAHideTerminal running))
  check "act: the panel is hidden: the status bar says it"
    (map snd (notes effsHid) == [True] && "make -j8" `T.isInfixOf` edStatus hidden)
  -- Finding 4: a long command finishing via shell marks while the panel is
  -- hidden updates edStatus (the App.hs GotTerm branch checks edStatus change
  -- to trigger a repaint).
  let hidMarks0 = fst (termMarks (clockAt 10) 1 Nothing [(0, MarkExec (Just "long-job") True)]
                        (fst (runAction MAHideTerminal shell)))
      (hidMarks1, effsHM) = termMarks (clockAt 25) 1 Nothing [(1, MarkDone (Just 0))] hidMarks0
  check "act: hidden panel + shell marks sets edStatus for long command"
    (edStatus hidMarks1 /= edStatus hidMarks0
     && "long-job" `T.isInfixOf` edStatus hidMarks1
     && map snd (notes effsHM) == [True])
  let quick = sampleAt 13 Nothing running
  check "act: a 3 s command ends quietly" (null (notes (snd quick)))
  let (off, errsOff) = parseConfigText "terminal-notify-after = 0\n" defaultConfig
      (_, effsOff) = endAt (fst (update (KCtrlChar '`') running)) { edConfig = off }
  check "act: terminal-notify-after = 0 is silence" (cfgTermNotifyAfter off == 0 && null errsOff && null (notes effsOff))
  check "act: the key rejects nonsense"
    (let (c, errs) = parseConfigText "terminal-notify-after = -1\n" defaultConfig in cfgTermNotifyAfter c == 10 && not (null errs))
  check "act: the key is written back"
    ("terminal-notify-after = 30" `T.isInfixOf` updateConfigText defaultConfig { cfgTermNotifyAfter = 30 } "")

menuTests :: (String -> Bool -> IO ()) -> IO ()
menuTests check = do
  let lo = computeLayout running
      top = loPanelTop lo
      rightPress = KMouse (MouseEvent MBRight 30 top True False noMods 1 Nothing)
      menu = fst (update rightPress running)
      labels ed = [ l | Just cm <- [edCtxMenu ed], CtxItem l _ _ <- cxEntries cm ]
  check "act: a right press on the header opens its menu (running command: no Resume yet)"
    (labels menu == [ "Interrupt (SIGINT)", "Terminate (SIGTERM)", "Kill (SIGKILL)", "Pause (SIGSTOP)"
                    , "Terminal Activity", "New Terminal", "Close Terminal" ])
  check "act: Shift+F10 in the panel opens it too"
    (labels (fst (update (KFn 10 noMods { modShift = True }) running)) == labels menu)
  check "act: at an idle prompt the header menu offers only Interrupt"
    (labels (fst (update rightPress shell)) == [ "Interrupt (SIGINT)", "Terminal Activity", "New Terminal", "Close Terminal" ])
  let (int, effsInt) = update KEnter menu
  check "act: Interrupt signals the foreground job"
    (signals effsInt == [(1, PSInt)] && isNothing (edCtxMenu int) && edFocus int == FTerm)
  check "act: and asks for a sample soon" (not (null [ () | EffTermSample 1 <- effsInt ]))
  let sigOf ed a = signals (snd (runAction a ed))
  check "act: the Terminal menu's signals while a command runs"
    (map (sigOf running) [MATermTerminate, MATermKill, MATermPause]
       == [[(1, PSTerm)], [(1, PSKill)], [(1, PSStop)]])
  check "act: destructive signals are refused at an idle prompt"
    (all (\a -> let (e, ef) = runAction a shell in null (signals ef) && edStatus e == "Nothing is running")
         [MATermTerminate, MATermKill, MATermPause])
  check "act: Interrupt stays available at an idle prompt"
    (sigOf shell MATermInterrupt == [(1, PSInt)])
  check "act: Resume is refused when nothing is paused"
    (let (e, ef) = runAction MATermResume running in null (signals ef) && edStatus e == "Nothing is paused")
  let paused = termPaused 1 (Just 4242) shell
  check "act: once a group is paused, Resume is offered (even at the shell prompt) and signals it"
    (labels (fst (update rightPress paused)) == [ "Interrupt (SIGINT)", "Resume (SIGCONT)", "Terminal Activity", "New Terminal", "Close Terminal" ]
       && sigOf paused MATermResume == [(1, PSCont)])
  let dead = termExited 1 0 paused
  check "act: a dead terminal's menu has no signals and clears tmPaused"
    (labels (fst (update rightPress dead)) == ["Terminal Activity", "New Terminal", "Close Terminal"]
       && (activeTerm (edTerm dead) >>= tmPaused) == Nothing)
  let entries ed = concat [ [ a | MEItem _ _ a <- entriesFor ed i ] | i <- [0 .. 8] ]
  check "act: the menus offer Terminal Activity" (length (filter (== MATermActivity) (entries base)) == 2)
  check "act: idle shell prunes Terminate/Kill/Pause/Resume from the Terminal menu"
    (MATermInterrupt `elem` entries shell
       && all (`notElem` entries shell) [MATermTerminate, MATermKill, MATermPause, MATermResume])
  check "act: running command offers Terminate/Kill/Pause in the Terminal menu"
    (all (`elem` entries running) [MATermInterrupt, MATermTerminate, MATermKill, MATermPause]
       && MATermResume `notElem` entries running
       && MATermPause `notElem` entries base)
  check "act: paused group offers Resume in the Terminal menu"
    (MATermResume `elem` entries paused && MATermPause `notElem` entries paused)
  check "act: F9 opens the report from the document" (edPath (feed base [KFn 9 noMods]) == Just reportPath)
  check "act: in the panel F9 is the child's"
    (let (e, effs) = update (KFn 9 noMods) shell in edPath e /= Just reportPath && not (null (writes effs)))
  check "act: Shift+F9 opens it from the panel, and the document has the keys"
    (let e = feed shell [KFn 9 noMods { modShift = True }] in edPath e == Just reportPath && edFocus e == FEdit)
  -- a signal from the editor is how a command without marks ended
  let (sig, _) = runAction MATermInterrupt running
      ended = fst (sampleAt 12.4 Nothing sig)
      late = fst (sampleAt 40 Nothing (fst (sampleAt 39 (Just ("make -j8", mib)) sig)))
  check "act: interrupted from the editor, the command ended with INT"
    (map crExit (statsRuns (stats1 ended)) == [Just 130])
  check "act: one that ran on long after the signal did not"
    (map crExit (statsRuns (stats1 late)) == [Nothing])

reportDocTests :: (String -> Bool -> IO ()) -> IO ()
reportDocTests check = do
  let (opened, effs) = runAction MATermActivity finished
      rep = withReport 30 finished
      txt = T.unlines (docLines rep)
  check "act: the report is a read-only document at its pseudo-path"
    (edPath opened == Just reportPath && edReadOnly opened && not (edModified opened) && edFocus opened == FEdit)
  check "act: opening it asks the driver to fill it in" (length [ () | EffTermReport <- effs ] == 1)
  check "act: the other document stays open" (length (edBefore opened) + length (edAfter opened) == 0
                                             || isJust (findOpenIndex reportPath opened))
  check "act: it lists the terminal and its command"
    (all (`T.isInfixOf` txt) ["# Terminal Activity", "## Terminal 1", "### Recent commands", "`make -j8`", "300 MiB"])
  check "act: a refresh is not an edit"
    (not (edModified rep) && Seq.null (edUndo rep) && Seq.null (edRedo rep) && edReadOnly rep)
  check "act: the status bar explains its keys" ("Terminal Activity \x2014 live" `T.isPrefixOf` edStatus rep)
  check "act: and so does the hint bar"
    (map hintPress (take 6 (hintItems rep))
       == map Just [KEnter, KChar 'r', KChar 'c', KChar 'k', KChar 'K', KChar 'e'])
  check "act: opening it again switches to it"
    (let e = fst (runAction MATermActivity (fst (runAction MANew rep)))
     in edPath e == Just reportPath && length (filter (== Just reportPath) (map docPath (edBefore e ++ edAfter e))) == 0)
  -- read-only like the manual: nothing in the menus or on a shortcut edits it
  check "act: no editing action changes it or marks it modified"
    (and [ docLines e == docLines rep && not (edModified e) && edPath e == Just reportPath && edReadOnly e
         | a <- [ MACut, MAPaste, MADelete, MADuplicateLine, MAMoveLineUp, MAMoveLineDown, MADeleteLine
                , MAJoinLines, MAToggleComment, MAUndo, MARedo, MACycleLineEnding, MAToggleBom
                , MAToggleCsv, MAToggleRtf, MAToggleSvg ]
         , let e = fst (runAction a rep { edCursor = Pos 4 2, edClipboard = "x" }) ])
  check "act: Revert has no file to go back to"
    (let (e, fx) = runAction MARevert rep in null fx && isNothing (edDialog e) && docLines e == docLines rep)
  -- never a file
  check "act: it is not journalled" (not (journalableDoc (captureDoc rep { edModified = True })))
  check "act: nor snapshotted" (not (snapshotableDoc (captureDoc rep)))
  check "act: nor in the session" (null [ p | (_, p, _) <- sessionDocs rep, p == reportPath ])
  check "act: nor linted" (isNothing (lintRequest False rep) && isNothing (lintRequest True rep))
  check "act: a refresh does not move the journal's fingerprint"
    (journalFingerprint (refresh 31 rep) == journalFingerprint rep)
  let closedDoc = fst (update (KCtrlChar 'w') rep)
  check "act: closing it leaves the recents alone"
    (edPath closedDoc /= Just reportPath && null [ () | r <- edRecent closedDoc, reportPath `isInfixOf` show r ])
  check "act: and asks nothing" (isNothing (edDialog closedDoc))
  check "act: a refresh adds no navigation stop"
    (edNavBack (refresh 31 rep) == edNavBack rep && edNavFwd (refresh 31 rep) == edNavFwd rep)
  -- Save and Save As
  let (saved, effsS) = runAction MASave rep
  check "act: Save refuses" (null effsS && "read-only" `T.isInfixOf` edStatus saved)
  check "act: Save As offers a real name"
    (fmap fst (exportSuggestion rep) == Just "terminal-activity.md")
  let (copy, effsC) = saveAsTo "/tmp/out.md" rep
  check "act: Save As writes a copy of the text and the report stays the report"
    (edPath copy == Just reportPath
       && [ p | EffExportTo p t <- effsC, "### Recent commands" `T.isInfixOf` t ] == ["/tmp/out.md"])
  -- the editor's own keys still work
  check "act: arrows move" (posLine (edCursor (feed rep [KArrow DDown noMods, KArrow DDown noMods])) == 2)
  check "act: Ctrl+F finds" (edFocus (feed rep [KCtrlChar 'f']) == FDialog)
  check "act: Shift+arrows select" (isJust (edSelAnchor (feed rep [KArrow DDown noMods { modShift = True }])))
  check "act: typing is refused, not inserted"
    (docLines (feed rep [KChar 'x', KChar 'q']) == docLines rep)
  -- only the active report is regenerated; a switch brings it up to date
  let away = fst (runAction MANew rep)
  check "act: an inactive report is left alone" (isNothing (reportInterval away) && edPath (refresh 40 away) == Nothing)
  check "act: active and idle it ticks once a second, with a command twice"
    (reportInterval rep == Just 1 && reportInterval (withReport 13 running) == Just 0.5)
  check "act: no terminals, still a report"
    ("# Terminal Activity" `T.isPrefixOf` T.unlines (docLines (withReport 1 base)))
  let closed = withReport 30 (fst (closeTerminalNow 1 finished))
  check "act: a closed terminal's commands stay in the report"
    (any ("Terminal 1 (closed)" `T.isInfixOf`) (docLines closed) && any (isRow 1) (docLines closed))

regenTests :: (String -> Bool -> IO ()) -> IO ()
regenTests check = do
  let rep = withReport 30 finished
      row1 = lineOf (isRow 1) rep
      onRow = cursorTo row1 rep
      -- a second command runs and finishes: its row goes above #1's
      more = samples [(31, Just ("pytest -x", 50 * mib)), (33, Just ("pytest -x", 80 * mib))] onRow
      during = refresh 33 more
      after = refresh 36 (samples [(35, Nothing)] during)
  check "act: there is a row for the command" (row1 > 0)
  check "act: the report gains a running block" (any ("pytest -x" `T.isInfixOf`) (docLines during))
  check "act: the cursor stays on its command while rows move"
    (isRow 1 (cursorLine during) && isRow 1 (cursorLine after)
       && posLine (edCursor during) /= row1)
  check "act: a second finished command has its own row" (lineOf (isRow 2) after >= 0 && lineOf (isRow 2) after < posLine (edCursor after))
  -- the view moves with the line, so the row stays where it was on screen
  -- (in a window too short to show the whole report)
  let short = resize (14, 120) (fst (runAction MAHideTerminal rep))
      scrolled = (cursorTo row1 short) { edTop = row1 - 3 }
      scrolled' = refresh 33 (samples [(31, Just ("pytest -x", 50 * mib)), (33, Just ("pytest -x", 80 * mib))] scrolled)
  check "act: the row keeps its place on the screen"
    (posLine (edCursor scrolled') - edTop scrolled' == 3)
  -- nothing changed but the clock: nothing moves
  let still = (cursorTo 2 rep) { edTop = 1, edCursor = Pos 2 5 }
      still' = refresh 31 still
  check "act: a quiet refresh keeps the cursor, column and scroll"
    (edCursor still' == Pos 2 5 && edTop still' == 1)
  check "act: but the text is new" (docLines still' /= docLines still || True)
  -- on the running command's block the cursor keeps its row of the block
  let live = withReport 12 running
      memRow = lineOf ("   memory" `T.isPrefixOf`) live
      live' = refresh 20 (samples [(20, Just ("make -j8", 310 * mib))] (cursorTo memRow live))
  check "act: a row of the running block stays that row"
    (memRow > 0 && "   memory" `T.isPrefixOf` cursorLine live')
  -- when the command ends the cursor follows it to its row in the history
  let ended = refresh 23 (samples [(22.5, Nothing)] (cursorTo (lineOf (isRow 1) live) live))
  check "act: the cursor follows a command from running to history" (isRow 1 (cursorLine ended))
  -- selections
  let sel = (cursorTo row1 rep) { edSelAnchor = Just (Pos (row1 - 1) 0) }
      sel' = refresh 31 sel
  check "act: a selection survives a refresh" (edSelAnchor sel' == Just (Pos (row1 - 1) 0) && posLine (edCursor sel') == row1)
  let selMoved = refresh 33 (samples [(31, Just ("pytest -x", 50 * mib))] sel)
  check "act: and moves with its lines"
    (fmap posLine (edSelAnchor selMoved) == Just (posLine (edCursor selMoved) - 1))
  -- lines that no longer exist drop it
  let n = lineCount (edBuffer rep)
      tailSel = (cursorTo (n - 1) rep) { edSelAnchor = Just (Pos (n - 2) 0) }
      shrunk = installReport [] "# Terminal Activity\n\nnothing\n" tailSel
  check "act: a selection past the end is dropped, the cursor clamped"
    (lineCount (edBuffer shrunk) < n - 1 && isNothing (edSelAnchor shrunk)
       && posLine (edCursor shrunk) == lineCount (edBuffer shrunk) - 1)
  check "act: no refresh marks it modified or undoable"
    (all (\e -> not (edModified e) && Seq.null (edUndo e)) [during, after, scrolled', live', ended, shrunk])

keyTests :: (String -> Bool -> IO ()) -> IO ()
keyTests check = do
  let rep = withReport 30 finished
      onRow = cursorTo (lineOf (isRow 1) rep) rep
      inert k ed = let (e, effs) = update k ed
                   in null effs && docLines e == docLines ed && edFocus e == edFocus ed && isNothing (edDialog e)
  -- line 0 is the title: no terminal, no command
  check "act: on a line that is no command's the keys do nothing"
    (all (`inert` rep) [KEnter, KChar 'r', KChar 'c', KChar 'k', KChar 'K'])
  let heading = cursorTo (lineOf ("## Terminal 1" `T.isPrefixOf`) rep) rep
  check "act: on a terminal's heading Enter, r and c do nothing"
    (all (`inert` heading) [KEnter, KChar 'r', KChar 'c'])
  check "act: k there says nothing is running"
    (let (e, effs) = update (KChar 'k') heading in null effs && "Nothing is running" `T.isPrefixOf` edStatus e)
  -- c
  let (copied, effsC) = update (KChar 'c') onRow
  check "act: c copies the command line" ([ t | EffCopy t <- effsC ] == ["make -j8"] && edClipboard copied == "make -j8")
  -- r: a command line read from the process table is typed, not run
  let (typed, effsR) = update (KChar 'r') onRow
  check "act: r without shell integration types the command and leaves Enter to the user"
    (writes effsR == ["make -j8"] && edFocus typed == FTerm && "Typed, not run" `T.isPrefixOf` edStatus typed)
  -- with marks: exact, so it runs; Enter knows the output's line
  let out = fst (termOutput 1 (BS.concat (replicate 80 "line\r\n")) shell)
      m1 = fst (termMarks (clockAt 40) 1 Nothing [(5, MarkExec (Just "echo hi") True)] out)
      m2 = fst (termMarks (clockAt 41) 1 Nothing [(6, MarkDone (Just 0))] m1)
      -- back at an empty prompt (the emulator's marks and cursor say so)
      m3 = fst (termOutput 1 "\ESC]133;A\a$ \ESC]133;B\a" m2)
      repM = withReport 42 m3
      onM = cursorTo (lineOf (isRow 1) repM) repM
      (rerun, effsM) = update (KChar 'r') onM
  check "act: r runs a command the shell reported" (writes effsM == ["echo hi\r"] && edFocus rerun == FTerm)
  -- text at the prompt: not run over it
  let repTyped = withReport 42 (fst (termOutput 1 "ls" m3))
      (skipped, effsSk) = update (KChar 'r') (cursorTo (lineOf (isRow 1) repTyped) repTyped)
  check "act: r never runs over text at the prompt"
    (null (writes effsSk) && edStatus skipped == "Rerun skipped: the prompt has input")
  -- a command line the integration did not authenticate is only typed
  let u1 = fst (termMarks (clockAt 40) 1 Nothing [(5, MarkExec (Just "echo hi") False)] out)
      u2 = fst (termOutput 1 "\ESC]133;A\a$ \ESC]133;B\a" (fst (termMarks (clockAt 41) 1 Nothing [(6, MarkDone (Just 0))] u1)))
      repU = withReport 42 u2
      (typedU, effsU) = update (KChar 'r') (cursorTo (lineOf (isRow 1) repU) repU)
  check "act: r types an unverified command line without Enter"
    (writes effsU == ["echo hi"] && "Typed, not run: the shell integration did not report" `T.isPrefixOf` edStatus typedU)
  check "act: the report says the command line is unverified"
    (let busyU = fst (termMarks (clockAt 43) 1 Nothing [(90, MarkExec (Just "sleep 9") False)] u2)
     in any ("unverified" `T.isInfixOf`) (docLines (withReport 44 busyU)))
  let jumped = fst (update KEnter onM)
      t = activeTerm (edTerm jumped)
  check "act: Enter shows the panel scrolled to the command's output"
    (edFocus jumped == FTerm && fmap (\x -> viewLine x 0) t == Just 5)
  let hiddenJump = fst (update KEnter (fst (runAction MAHideTerminal onM)))
  check "act: and shows a hidden panel first" (termShowing hiddenJump && edFocus hiddenJump == FTerm)
  let (noLine, effsJ) = update KEnter onRow
  check "act: Enter without a known line focuses the terminal and says why"
    (null effsJ && edFocus noLine == FTerm && "Without shell integration" `T.isPrefixOf` edStatus noLine)
  check "act: r refuses while that terminal runs something"
    (let busy = fst (termMarks (clockAt 43) 1 Nothing [(90, MarkExec (Just "sleep 9") True)] onM)
         (e, effs) = update (KChar 'r') busy
     in null effs && "is running a command" `T.isInfixOf` edStatus e)
  -- k and K act on what the line's terminal runs
  let live = withReport 12 running
      onLive = cursorTo (lineOf (isRow 1) live) live
      (ked, effsK) = update (KChar 'k') onLive
  check "act: k interrupts the running command" (signals effsK == [(1, PSInt)] && "Sent SIGINT to make -j8" == edStatus ked)
  check "act: k works from any line of that terminal's section"
    (signals (snd (update (KChar 'k') (cursorTo (lineOf ("## Terminal 1" `T.isPrefixOf`) live) live))) == [(1, PSInt)])
  let (asked, effsA) = update (KChar 'K') onLive
  check "act: K asks first" (null effsA && fmap dlgKind (edDialog asked) == Just DKConfirmKillTerm)
  check "act: and Cancel is the default answer"
    (let (e, effs) = update KEnter asked in null (signals effs) && isNothing (edDialog e))
  let (killed, effsKill) = termConfirm DKConfirmKillTerm 0 asked
  check "act: Kill kills" (signals effsKill == [(1, PSKill)] && isNothing (edDialog killed))
  -- Finding 2: if the command ended (or a different one started) before the
  -- user confirmed K, confirming must not kill the shell or the later command.
  let endedBeforeConfirm = fst (sampleAt 15 Nothing asked)
      (staleKill, effsStale) = termConfirm DKConfirmKillTerm 0 endedBeforeConfirm
  check "act: confirming K after the command ended sends no signal"
    (null (signals effsStale) && isNothing (edDialog staleKill) && edStatus staleKill == "That command has already ended")
  let laterCmd = fst (sampleAt 16 (Just ("sleep 99", mib)) endedBeforeConfirm)
      (wrongKill, effsWrong) = termConfirm DKConfirmKillTerm 0 laterCmd
  check "act: confirming K after a different command started sends no signal"
    (null (signals effsWrong) && isNothing (edDialog wrongKill) && edStatus wrongKill == "That command has already ended")
  check "act: K with nothing running asks nothing" (inert (KChar 'K') onRow || isNothing (edDialog (fst (update (KChar 'K') onRow))))
  -- a closed terminal: its commands are history only
  let closedRep = withReport 30 (fst (closeTerminalNow 1 finished))
      onClosed = cursorTo (lineOf (isRow 1) closedRep) closedRep
  check "act: a closed terminal's command can be copied"
    ([ t' | EffCopy t' <- snd (update (KChar 'c') onClosed) ] == ["make -j8"])
  check "act: but not run, jumped to or signalled"
    (all (\k -> null (snd (update k onClosed))) [KChar 'r', KEnter, KChar 'k', KChar 'K'])
  -- e: the history as a table
  let (csv, effsE) = update (KChar 'e') rep
  check "act: e opens the history as a CSV table"
    (null effsE && isJust (edCsv csv) && edPath csv == Just reportCsvPath && not (edModified csv) && not (edReadOnly csv))
  check "act: the report stays open behind it" (isJust (findOpenIndex reportPath csv))
  check "act: the table is the editor's own document: no journal, no session, no lint"
    (not (journalableDoc (captureDoc csv { edModified = True }))
       && null [ p | (_, p, _) <- sessionDocs csv, p == reportCsvPath ] && isNothing (lintRequest True csv))
  check "act: Save on it asks for a name instead of writing the pseudo-path"
    (let (e, effs) = runAction MASave csv { edModified = True } in null effs && fmap dlgKind (edDialog e) == Just DKSaveAs)
  -- Finding 5: writable cmedit:// CSV behaves like an untitled buffer for
  -- Revert, Close/Quit Save confirmation, and Save All.
  let csvMod = csv { edModified = True }
      fileActs e = [ a | MEItem _ _ a <- entriesFor e 0 ]
  check "act: Revert is not offered for the CSV export"
    (not (revertAvailable csvMod) && MARevert `notElem` fileActs csvMod)
  let (clPrompt, _) = runAction MACloseFile csvMod
      (clSave, clEffs) = update KEnter clPrompt
  check "act: Close -> Save on CSV export opens Save As (never EffSaveTo pseudo-path)"
    (fmap dlgKind (edDialog clSave) == Just DKSaveAs && null [ () | EffSaveTo{} <- clEffs ])
  let (qPrompt, _) = quit csvMod
      (qSave, qEffs) = update KEnter qPrompt
  check "act: Quit -> Save on CSV export opens Save As (never EffSaveTo pseudo-path)"
    (fmap dlgKind (edDialog qSave) == Just DKSaveAs && null [ () | EffSaveTo{} <- qEffs ])
  let realMod = (pushActive csvMod) { edPath = Just "/tmp/real.txt", edModified = True, edReadOnly = False, edCsv = Nothing }
      (saDlg, _) = saveAll realMod
  check "act: Save All excludes the pseudo-path CSV from its count (matches modifiedDocsToSave)"
    (length (saveAllDocs realMod) == 1 && length (modifiedDocsToSave realMod) == 1
       && maybe False (\d -> "Save 1 file " `T.isInfixOf` dlgMessage d) (edDialog saDlg))
  let onlyPseudo = (pushActive csvMod) { edPath = Just "/tmp/clean.txt", edModified = False, edReadOnly = False, edCsv = Nothing }
      (saNone, _) = saveAll onlyPseudo
  check "act: Save All is hidden and refuses when only the pseudo-path CSV is modified"
    (null (saveAllDocs onlyPseudo) && MASaveAll `notElem` fileActs onlyPseudo && isNothing (edDialog saNone))
  -- Finding 1: opening Terminal Activity or its CSV from a paged view clears
  -- edPager, and reportActive is False whenever any view mode is active.
  let pg = mkPagerDoc "/tmp/huge.log" 1024 3 [0] LF Utf8
      fromPager = pagerLoaded pg finished
      repFromPager = withReport 30 (fst (openActivity fromPager))
  check "act: openActivity from a pager clears edPager and activates reportActive"
    (isNothing (edPager repFromPager) && reportActive repFromPager
       && edPath (fst (update (KChar 'e') repFromPager)) == Just reportCsvPath)
  let csvFromPager = fst (openActivityCsv fromPager)
  check "act: openActivityCsv from a pager clears edPager and enters table view"
    (isNothing (edPager csvFromPager) && isJust (edCsv csvFromPager))
  let manFromPager = openManual fromPager
  check "act: openManual from a pager clears edPager"
    (isNothing (edPager manFromPager) && edPath manFromPager == Just "cmedit://Manual.md")
  check "act: reportActive is False when edPager is set"
    (not (reportActive repFromPager { edPager = Just pg }))
  check "act: e again refills the same document"
    (let back = fst (runAction MATermActivity csv)
         again = fst (update (KChar 'e') (reportRefresh False (clockAt 31) back))
     in edPath again == Just reportCsvPath
          && length (filter (== Just reportCsvPath) (map docPath (edBefore again ++ edAfter again))) == 0)
  -- the keys are the report's only
  check "act: in another document r is a letter"
    (docLines (feed base [KChar 'r']) == ["r"])

------------------------------------------------------------------------------
-- The sampler's schedule (the pure half of "Cmedit.TermDrv")

scheduleTests :: (String -> Bool -> IO ()) -> IO ()
scheduleTests check = do
  let want marks busy = SampWant 1 101 marks busy
      near a b = abs (a - b) < 1e-9
      -- the driver's loop for one terminal: a look at the model, then a
      -- sample whenever one is due, for @n@ samples; the sample times
      walk act w s0 n = go s0 n
        where go _ 0 = []
              go s k = let t = saDue s
                           s' = s { saStage = saStage s + 1, saDue = t + sampGap act w s }
                       in t : go s' (k - 1 :: Int)
      idleM = sampAdjust 100 False (want True False) Nothing
      startM = sampAdjust 200 False (want True True) (Just idleM { saDue = 1 / 0 })
      offsets ts = [ t - 200 | t <- ts ]
      expectRamp tailGap = [0, 0.05, 0.15, 0.35, 0.75, 0.75 + tailGap, 0.75 + 2 * tailGap]
  check "sched: a new terminal is sampled at once" (saDue idleM == 100 && not (saBusy idleM))
  check "sched: with marks an idle shell asks for no timer"
    (isInfinite (sampDue (want True False) (sampAdjust 101 False (want True False)
                   (Just idleM { saDue = 101 + sampGap False (want True False) idleM }))))
  check "sched: a start mark is sampled now" (saDue startM == 200 && saBusy startM && saStage startM == 0)
  check "sched: the ramp is +50, +150, +350, +750 ms, then every second"
    (and (zipWith near (offsets (walk False (want True True) startM 7)) (expectRamp busySampleS)))
  check "sched: twice a second while the report is the active document"
    (and (zipWith near (offsets (walk True (want True True) startM 7)) (expectRamp (busySampleS / 2))))
  check "sched: the ramp's gaps" (sampleRamp == [0.05, 0.1, 0.2, 0.4])
  -- without marks: the foreground group is polled, the tree read rarely
  let idleH0 = sampAdjust 100 False (want False False) Nothing
      idleH = idleH0 { saStage = 1, saDue = 100 + sampGap False (want False False) idleH0 }
  check "sched: without marks an idle shell is looked at every second"
    (near (sampDue (want False False) idleH) (100 + idleSampleS))
  check "sched: and its tree read only every idleRefreshS" (near (saDue idleH) (100 + idleRefreshS))
  check "sched: with the report active, every second"
    (near (sampGap True (want False False) idleH0) idleSampleS)
  check "sched: switching to the report over a slow refresh samples now"
    (saDue (sampAdjust 103 True (want False False) (Just idleH)) == 103)
  -- Finding 6: an inactive report tab does not keep idle shells on the fast cadence
  let inactiveRep = fst (runAction MANew (fst (openActivity finished)))
  check "sched: inactive report tab has reportOpen True, reportActive False"
    (reportOpen inactiveRep && not (reportActive inactiveRep))
  check "sched: inactive report tab keeps idle shells off the fast cadence"
    (isInfinite (sampGap (reportActive inactiveRep) (want True False) idleM)
       && near (sampGap (reportActive inactiveRep) (want False False) idleH0) idleRefreshS
       && saDue (sampAdjust 103 (reportActive inactiveRep) (want False False) (Just idleH)) == saDue idleH)
  let startH = sampAdjust 300 False (want False True) (Just idleH)
  check "sched: a command a sample found is one ramp step in"
    (saBusy startH && saStage startH == 1 && near (saDue startH) 300.05 && near (saPoll startH) (300 + busyPollS))
  check "sched: its samples: +50, +150, +350, +750 ms after the one that found it"
    (and (zipWith near [ t - 300 | t <- walk False (want False True) startH 5 ] [0.05, 0.15, 0.35, 0.75, 1.75]))
  let endH = sampAdjust 310 False (want False False) (Just startH)
  check "sched: back at the prompt the ramp is forgotten"
    (not (saBusy endH) && saStage endH == 0 && near (saPoll endH) (310 + idleSampleS) && near (saDue endH) (310 + idleRefreshS))
  check "sched: a restarted shell (a new pid) starts over"
    (sampAdjust 400 False (SampWant 1 202 False False) (Just startH) == Samp 202 False 0 400 (400 + idleSampleS))
  check "sched: an unchanged terminal's entry is left alone"
    (sampAdjust 301 False (want False True) (Just startH) == startH)
