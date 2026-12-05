{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE MagicHash #-}
-- | Tests for the terminal panel's coupling to the editor (plan 0046 §6,
-- phase H2): command blocks from synthetic shell marks, the error parsers
-- over real-looking tool output, link candidates in output, the client's
-- command line, the table sniff, and the hub wiring that sits on them:
-- marks fed through the real emulator into blocks and the ✓/✗ gutter,
-- errors into the problem list beside the linters', the control socket's
-- requests and a waiting client's tab, Send Selection, Filter Selection
-- (its driver half too), Rerun on Save, links under the pointer, and the
-- child's OSC 8 targets kept off the real terminal.
--
-- The pty half (a real bash with the integration, @$EDITOR@, a pipe into
-- @cmedit -@) is docs/plans/bench/pty_term_couple.py.
--
-- Spec.hs calls 'termCoupleSpec' with its own @check@.
module TermCoupleSpec (termCoupleSpec) where

import qualified Data.Array as A
import qualified Data.ByteString as BS
import Control.Concurrent (threadDelay)
import Control.Concurrent.STM (atomically, readTBQueue)
import Control.Exception (finally)
import Data.Bits (shiftR, (.&.))
import Data.Word (Word8)
import GHC.Clock (getMonotonicTime)
import GHC.Stats (allocated_bytes, getRTSStats, getRTSStatsEnabled)
import System.Directory (createDirectoryIfMissing, createFileLink, doesDirectoryExist, doesFileExist, getHomeDirectory, pathIsSymbolicLink, removePathForcibly)
import System.FilePath ((</>))
import System.IO (hClose, hSetBinaryMode)
import System.Posix.Process (getProcessID)
import System.Posix.Files (setFileMode)
import System.Process (createPipe)
import qualified Data.Map.Strict as M
import qualified Data.Sequence as Seq
import Data.Foldable (toList)
import Data.List (isInfixOf)
import Data.Maybe (fromMaybe, isJust, isNothing)
import qualified Data.Text as T
import System.Timeout (timeout)

import Cmedit.ConfigFile (defaultConfig)
import qualified Cmedit.Csv as Csv
import Cmedit.CtlClient (readCtlFrame)
import Cmedit.CtlProto (CtlReq(..), CtlResp(..), encodeReq, maxCtlFrame)
import Cmedit.Dialog (DialogKind(..), dlgKind)
import Cmedit.Editor
import Cmedit.EditorDoc (enterCsv, modifiedDocsToSave, pagerLoaded, revertAvailable)
import Cmedit.EditorState (Layout(..), computeLayout, Hint(..), hintItems, ImageBusy(..))
import qualified Data.Text.Internal as TI
import qualified Data.Text.Array as TA
import GHC.Exts (Int(I#), sizeofByteArray#)
import Cmedit.Lint (Diag(..), LinterId(..), Severity(..))
import Cmedit.Menu (MenuAction(..), MenuEntry(..), Menu(..), menuBar)
import Cmedit.Pager (mkPagerDoc)
import Cmedit.Render (Screen(..), renderEditor)
import Cmedit.TermCouple
import Cmedit.Term (currentUid, pathStat)
import Cmedit.TermDrv (TermMsg(..), newTermDrv, runFilter, tdQueue, filterCommand, makePrivateIn, writePrivateFiles, privateDirOk, baseDirOk
                      , baseFixable, cacheBase, privateNote, OutQ(..), emptyOutQ, outPush, outTake, outWritten, termInputCap
                      , SpawnOpts(..), spawnTerm, writeTerm, closeTerm, closeAllTerms)
import Cmedit.Width (strCells)
import Cmedit.TermTypes (ShellMark(..), PathStat(..))
import Cmedit.TextBuffer (Encoding(..), LineEnding(..), fromText, bufferToText)
import Cmedit.Types

termCoupleSpec :: (String -> Bool -> IO ()) -> IO ()
termCoupleSpec check = do
  blockTests check
  errorTests check
  linkTests check
  clientTests check
  sniffTests check
  hubBlockTests check
  hubErrorTests check
  hubCtlTests check
  hubSendTests check
  hubLinkTests check
  filterDriverTests check
  reviewFixTests check
  uiReviewTests check
  reviewDriverTests check

------------------------------------------------------------------------------
-- Command blocks

marks :: [(Double, Int, ShellMark)] -> Seq.Seq CmdBlock
marks = foldl (\s (t, l, m) -> blockMark 2000 t l m s) Seq.empty

blockTests :: (String -> Bool -> IO ()) -> IO ()
blockTests check = do
  let one = marks [ (0, 0, MarkPrompt), (0, 0, MarkInput 0), (1, 1, MarkExec (Just "make -j8") True)
                  , (13.4, 5, MarkDone (Just 2)), (13.4, 5, MarkPrompt), (13.4, 5, MarkInput 0) ]
  check "couple: a command and the next prompt make two blocks" (Seq.length one == 2)
  case toList one of
    [p, b] -> do
      check "couple: the finished block keeps its lines" (cbPrompt b == 0 && cbOutput b == Just 1 && cbEnd b == Just 5)
      check "couple: exit status and command" (cbExit b == Just 2 && cbCmd b == Just "make -j8")
      check "couple: the summary" (blockSummary 0 b == "make -j8 \x00b7 exit 2 \x00b7 12.4 s")
      check "couple: a failure" (blockFailed b && not (blockRunning b))
      check "couple: the new prompt has no output yet" (isNothing (cbOutput p) && cbInput p == Just 5)
    _ -> check "couple: two blocks" False
  -- readline repeats A and B within one prompt; an empty Enter, Ctrl+C
  let rep = marks [ (0, 0, MarkPrompt), (0, 0, MarkInput 0), (0, 0, MarkPrompt), (0, 0, MarkInput 0)
                  , (0, 1, MarkPrompt), (0, 1, MarkInput 0), (1, 2, MarkPrompt) ]
  check "couple: repeated A/B and empty prompts do not pile up" (Seq.length rep == 1)
  check "couple: the prompt moves to the newest A" (fmap cbPrompt (Seq.lookup 0 rep) == Just 2)
  -- a command without D: the next prompt closes it
  let lost = marks [ (0, 0, MarkPrompt), (1, 1, MarkExec Nothing False), (2, 4, MarkPrompt) ]
  check "couple: a lost D ends at the next prompt"
    (fmap cbEnd (Seq.lookup 1 lost) == Just (Just 4) && fmap cbExit (Seq.lookup 1 lost) == Just Nothing)
  -- running
  let run = marks [ (0, 0, MarkPrompt), (1, 1, MarkExec (Just "sleep 9") True) ]
  check "couple: running" (maybe False blockRunning (Seq.lookup 0 run))
  check "couple: not at a prompt while running" (blockAtPrompt run == Just False)
  check "couple: at a prompt after D" (blockAtPrompt one == Just True)
  check "couple: no marks, no answer" (isNothing (blockAtPrompt Seq.empty))
  check "couple: the running summary has the time"
    (maybe False (T.isInfixOf "running 2.0 s" . blockSummary 3) (Seq.lookup 0 run))
  -- D without C (an old prompt) is ignored
  check "couple: D with no command is ignored"
    (marks [(0, 0, MarkPrompt), (0, 0, MarkDone (Just 0))] == marks [(0, 0, MarkPrompt)])
  -- bounded
  let many = foldl (\s i -> blockMark 50 0 (i * 3 + 2) (MarkDone (Just 0))
                             (blockMark 50 0 (i * 3 + 1) (MarkExec Nothing False)
                               (blockMark 50 0 (i * 3) MarkPrompt s))) Seq.empty [0 .. 199 :: Int]
  check "couple: blocks are capped" (Seq.length many == 50)
  check "couple: the newest is first" (fmap cbPrompt (Seq.lookup 0 many) == Just (199 * 3))
  check "couple: blocks in view" (map cbPrompt (blocksInView 590 597 many) == [597, 594, 591])
  check "couple: blockAt" (fmap cbPrompt (blockAt 594 many) == Just 594 && isNothing (blockAt 595 many))
  check "couple: last finished" (fmap cbPrompt (lastFinished one) == Just 0)

------------------------------------------------------------------------------
-- Errors

errorTests :: (String -> Bool -> IO ()) -> IO ()
errorTests check = do
  let gcc = T.unlines
        [ "gcc -c foo.c"
        , "foo.c: In function 'main':"
        , "foo.c:3:5: error: 'x' undeclared (first use in this function)"
        , "    3 |     x = 1;"
        , "      |     ^"
        , "src/bar.c:10:1: warning: control reaches end of non-void function [-Wreturn-type]"
        , "make: *** [Makefile:12: foo.o] Error 1" ]
  case parseErrors gcc of
    [a, b] -> do
      check "errors: gcc error" (tePath a == "foo.c" && teLine a == 2 && teCol a == 4 && teSev a == SevError)
      check "errors: gcc message" ("'x' undeclared" `T.isInfixOf` teMsg a)
      check "errors: gcc warning" (tePath b == "src/bar.c" && teLine b == 9 && teSev b == SevWarning)
    es -> check ("errors: gcc gives two, got " ++ show es) False
  let ghc = T.unlines
        [ "[3 of 9] Compiling Cmedit.Foo ( src/Cmedit/Foo.hs, dist/Foo.o )"
        , ""
        , "src/Cmedit/Foo.hs:12:5-9: error: [GHC-88464]"
        , "    Variable not in scope: frob :: Int -> Int"
        , "   |"
        , "src/Cmedit/Foo.hs:(20,1)-(22,8): warning: [GHC-62161] [-Wincomplete-patterns]"
        , "    Pattern match(es) are non-exhaustive" ]
  case parseErrors ghc of
    [a, b] -> do
      check "errors: ghc column range" (tePath a == "src/Cmedit/Foo.hs" && teLine a == 11 && teCol a == 4)
      check "errors: ghc message from the next line" ("Variable not in scope" `T.isInfixOf` teMsg a)
      check "errors: ghc span form" (teLine b == 19 && teCol b == 0 && teSev b == SevWarning)
    es -> check ("errors: ghc gives two, got " ++ show es) False
  let rust = T.unlines
        [ "error[E0425]: cannot find value `y` in this scope"
        , "  --> src/main.rs:4:13"
        , "   |"
        , "warning: unused variable: `z`"
        , " --> src/lib.rs:2:9" ]
  case parseErrors rust of
    [a, b] -> do
      check "errors: rustc arrow" (tePath a == "src/main.rs" && teLine a == 3 && teCol a == 12)
      check "errors: rustc message from the head line" ("cannot find value" `T.isInfixOf` teMsg a)
      check "errors: rustc warning" (teSev b == SevWarning && tePath b == "src/lib.rs")
    es -> check ("errors: rustc gives two, got " ++ show es) False
  let tsc = "src/app.ts(12,5): error TS2304: Cannot find name 'foo'.\n"
  check "errors: tsc parens"
    (map (\e -> (tePath e, teLine e, teCol e)) (parseErrors tsc) == [("src/app.ts", 11, 4)])
  let py = T.unlines
        [ "Traceback (most recent call last):"
        , "  File \"/home/u/x.py\", line 7, in <module>"
        , "    main()"
        , "  File \"lib/util.py\", line 3, in main"
        , "    raise ValueError('bad')"
        , "ValueError: bad" ]
  case parseErrors py of
    [a, b] -> do
      check "errors: python frames" (tePath a == "/home/u/x.py" && teLine a == 6 && tePath b == "lib/util.py" && teLine b == 2)
      check "errors: python message is the exception" (teMsg b == "ValueError: bad")
    es -> check ("errors: python gives two, got " ++ show es) False
  let pytest = "tests/test_x.py:12: AssertionError\n"
  check "errors: pytest" (map (\e -> (tePath e, teLine e)) (parseErrors pytest) == [("tests/test_x.py", 11)])
  let eslint = "/w/app.js:3:7: 'x' is not defined. [Error/no-undef]\n/w/app.js:9:1: Unexpected console. [Warning/no-console]\n"
  check "errors: eslint unix" (map teSev (parseErrors eslint) == [SevError, SevWarning])
  check "errors: plain text has none"
    (null (parseErrors "Hello: world\n12:30:45: the time\nhttp://x.org:80/a: no\nratio 3:4: fine\n"))
  check "errors: bounded" (length (parseErrors (T.replicate 2000 "a.c:1:1: error: x\n")) == maxTermErrs)

------------------------------------------------------------------------------
-- Links

linkTests :: (String -> Bool -> IO ()) -> IO ()
linkTests check = do
  let l = "see src/Foo.hs:12:5, and https://example.org/x. (lib/a.py) end"
      cs = linkCandidates l
  check "links: url" (any (\c -> lcTarget c == LinkUrl "https://example.org/x") cs)
  check "links: path with line and column" (any (\c -> lcTarget c == LinkPath "src/Foo.hs" (Just 12) (Just 5)) cs)
  check "links: path in parentheses" (any (\c -> lcTarget c == LinkPath "lib/a.py" Nothing Nothing) cs)
  check "links: the url is not also a path" (not (any (\c -> case lcTarget c of LinkPath p _ _ -> "example" `elem` [take 7 (drop 8 p)]; _ -> False) cs))
  case linkAtCell l 8 of
    Just c -> check "links: hit by cell" (lcTarget c == LinkPath "src/Foo.hs" (Just 12) (Just 5) && lcFrom c == 4 && lcTo c == 19)
    Nothing -> check "links: hit by cell" False
  check "links: tsc form" (map lcTarget (linkCandidates "a.ts(3,4): x") == [LinkPath "a.ts" (Just 3) (Just 4), LinkPath "x" Nothing Nothing])
  -- wide glyphs: cells are not characters
  let w = "\x4e2d\x6587 x.txt"
  check "links: cell to char past wide glyphs" (cellToChar w 5 == 3 && cellToChar w 2 == 1 && charToCell w 3 == 5)
  check "links: no candidate over a wide glyph" (fmap lcTarget (linkAtCell w 6) == Just (LinkPath "x.txt" Nothing Nothing))
  check "links: numbers alone are not paths" (null [ () | c <- linkCandidates "12:30 100.5", LinkPath{} <- [lcTarget c] ])
  check "links: git prefixes" (pathAlternatives "a/src/x.hs" == ["a/src/x.hs", "src/x.hs"])

------------------------------------------------------------------------------
-- The client's command line

clientTests :: (String -> Bool -> IO ()) -> IO ()
clientTests check = do
  check "client: files" (parseClientArgs ["a.txt", "b.txt"] == Just (ClientArgs False [CIFile "a.txt" Nothing, CIFile "b.txt" Nothing]))
  check "client: --wait and +N" (parseClientArgs ["--wait", "+12", "a.txt"] == Just (ClientArgs True [CIFile "a.txt" (Just 12)]))
  check "client: stdin" (parseClientArgs ["-"] == Just (ClientArgs False [CIStdin]))
  check "client: another option runs the editor" (isNothing (parseClientArgs ["--readonly", "a"]))
  check "client: --nested runs the editor" (isNothing (parseClientArgs ["--nested", "a"]))
  check "client: nothing to open runs the editor" (isNothing (parseClientArgs ["--wait"]) && isNothing (parseClientArgs []))
  check "client: -- ends the options" (parseClientArgs ["--", "-x"] == Just (ClientArgs False [CIFile "-x" Nothing]))
  check "client: path:line" (splitLineSuffix "src/a.hs:12" == Just ("src/a.hs", 12, Nothing))
  check "client: path:line:col" (splitLineSuffix "src/a.hs:12:3" == Just ("src/a.hs", 12, Just 3))
  check "client: no suffix" (isNothing (splitLineSuffix "src/a.hs") && isNothing (splitLineSuffix "a:b"))
  check "client: EDITOR plain" (editorCommand "/usr/bin/cmedit" == "/usr/bin/cmedit --wait")
  check "client: EDITOR quoted" (editorCommand "/opt/my apps/cm'edit" == "'/opt/my apps/cm'\\''edit' --wait")

------------------------------------------------------------------------------
-- Tables

sniffTests :: (String -> Bool -> IO ()) -> IO ()
sniffTests check = do
  check "sniff: csv" (sniffDelim "a,b,c\n1,2,3\n\"x,y\",5,6\n" == Just ',')
  check "sniff: tsv" (sniffDelim "a\tb\n1\t2\n" == Just '\t')
  check "sniff: prose" (isNothing (sniffDelim "Hello, world.\nThis is text\n"))
  check "sniff: one line is not a table" (isNothing (sniffDelim "a,b\n"))
  check "title: csv" (docTitle "ps aux" "a,b\n1,2\n" == "ps aux.csv")
  check "title: slashes and diff" (docTitle "git diff a/b" "diff --git a/x b/x\n" == "git diff a\x2215\&b.diff")
  check "title: text" (docTitle "" "hello\n" == "output.txt")
  check "title: keeps an extension" (isJust (Just (docTitle "x.txt" "")) && docTitle "x.txt" "" == "x.txt")

------------------------------------------------------------------------------
-- The hub (plan 0046 §6), through the real emulator

feedK :: Editor -> [Key] -> Editor
feedK = foldl (\e k -> fst (update k e))

-- | The panel opened by its key, the spawn answered as the driver would:
-- bash with the integration (and its nonce), so the mark gutter is there.
withShell :: Editor -> Editor
withShell ed0 =
  let (ed1, effs) = update (KCtrlChar '`') ed0
      tids = [ t | EffTermSpawn t _ _ _ <- effs ]
  in foldl (\e t -> termStarted t (100 + t) "/bin/bash" "/w" (Just "n0nce") e) ed1 tids

tidOf :: Editor -> Int
tidOf ed = maybe (-1) tmId (activeTerm (edTerm ed))

-- | Output arriving at a time.
out :: Double -> BS.ByteString -> Editor -> (Editor, [Effect])
out now bs ed = termOutputAt now (tidOf ed) bs ed

out_ :: Double -> BS.ByteString -> Editor -> Editor
out_ now bs = fst . out now bs

-- Shell-integration marks as bash sends them.
-- 'execB' carries the terminal's nonce, as the integration's snippet does;
-- 'execForged' is what any program's output could print.
promptB, execB, execForged :: BS.ByteString -> BS.ByteString
promptB p = "\ESC]133;A\a" <> p <> "\ESC]133;B\a"
execB cmd = "\r\n\ESC]633;E;" <> cmd <> ";n0nce\a\ESC]133;C\a"
execForged cmd = "\r\n\ESC]633;E;" <> cmd <> ";guess\a\ESC]133;C\a"

doneB :: Int -> BS.ByteString
doneB n = "\ESC]133;D;" <> BS.pack (map (fromIntegral . fromEnum) (show n)) <> "\a"

-- | A shell that ran @cmd@, printed @output@ and exited @status@, back at
-- its prompt.
ran :: Double -> BS.ByteString -> BS.ByteString -> Int -> Editor -> (Editor, [Effect])
ran t cmd output status ed =
  let ed1 = out_ t (promptB "$ " <> cmd) ed
      ed2 = out_ t (execB cmd <> output) ed1
  in out (t + 1.5) (doneB status <> promptB "$ ") ed2

-- | A plain document at a path, with text.
docAt :: FilePath -> T.Text -> Editor -> Editor
docAt p txt ed = let b = fromText txt in ed { edPath = Just p, edBuffer = b, edSavedBuffer = b, edDiags = [] }

screenRows :: Editor -> [String]
screenRows e =
  let scr = renderEditor e
  in [ [ cellChar (scrCells scr A.! (r * scrW scr + c)) | c <- [0 .. scrW scr - 1] ] | r <- [0 .. scrH scr - 1] ]

hubBlockTests :: (String -> Bool -> IO ()) -> IO ()
hubBlockTests check = do
  let sh = withShell (newEditor (30, 100) defaultConfig)
      lo = computeLayout sh
  check "hub: bash gets the mark gutter" (loTermGutter lo == 1)
  check "hub: the pty is a column narrower for it"
    (fmap snd (termGridOf lo) == Just (loCols lo - loVBarW lo - 1))
  let (ok, _) = ran 1 "true" "" 0 sh
      (bad, effs) = ran 3 "make" "x.c:3:5: error: boom\r\n" 2 ok
      t = actT bad
      bs = toList (tmBlocks t)
  check "hub: marks make blocks" (length bs == 3)
  case bs of
    (_ : b : a : _) -> do
      check "hub: the failed command" (cbCmd b == Just "make" && cbExit b == Just 2 && blockFailed b)
      check "hub: its times" (cbStart b == Just 3 && cbEndT b == Just 4.5)
      check "hub: the passing one" (cbCmd a == Just "true" && cbExit a == Just 0)
    _ -> check "hub: three blocks" False
  let glyphs = [ g | (_, g, _) <- termGutterMarks t 20 ]
  check "hub: a tick and a cross in the gutter" ('\x2713' `elem` glyphs && '\x2717' `elem` glyphs)
  let rows = screenRows bad
      gutterCol = [ head r | r <- drop (loPanelTop lo + 1) rows, not (null r) ]
  check "hub: the gutter is drawn" ('\x2713' `elem` gutterCol && '\x2717' `elem` gutterCol)
  check "hub: a failed build's errors go to the driver"
    (case [ es | EffTermErrors False _ (Just "make") "/w" es <- effs ] of
       [[e]] -> tePath e == "x.c" && teLine e == 2 && teCol e == 4
       _ -> False)
  -- a grep that matched is not a build
  let (_, gEffs) = ran 6 "grep -n x a.c" "a.c:3:x = 1\r\n" 0 bad
  check "hub: grep -n output is not errors" (null [ () | EffTermErrors{} <- gEffs ])
  -- jumps: with the prompts scrolled off, back to the last command's
  let (long, _) = ran 7 "seq 60" (BS.concat [ "n\r\n" | _ <- [1 .. 60 :: Int] ]) 0 bad
      up = termJumpCmd (-1) long
      tu = actT up
  check "hub: jumping back scrolls to a prompt" (tmScroll tu > 0 && "seq 60" `T.isInfixOf` edStatus up)
  check "hub: the failed command is marked on the scroll bar" (not (null (termFailMarks long)))
  check "hub: and on to the live screen" (maybe (-1) tmScroll (activeTerm (edTerm (termJumpCmd 1 (termJumpCmd 1 up)))) == 0)
  -- a click on a mark selects that command's output
  let tb = actT bad
      markRow = head [ r | (r, g, _) <- termGutterMarks tb 20, g == '\x2717' ]
      clicked = feedK bad [ KMouse (MouseEvent MBLeft 0 (loPanelTop lo + 1 + markRow) True False noMods 1 Nothing) ]
  check "hub: a click on a cross selects the output"
    ((activeTerm (edTerm clicked) >>= \x -> tmSel x >>= selText (tmScreen x)) == Just "x.c:3:5: error: boom")

-- | The active terminal of an editor that has one.
actT :: Editor -> Terminal
actT ed = case activeTerm (edTerm ed) of
  Just t -> t
  Nothing -> error "no active terminal"

hubErrorTests :: (String -> Bool -> IO ()) -> IO ()
hubErrorTests check = do
  let sh = withShell (newEditor (30, 100) defaultConfig)
      tid = tidOf sh
      doc = docAt "/w/x.c" "int a;\nint b;\n  oops;\n" sh
      errs = [ TermErr "/w/x.c" 2 2 SevError "boom", TermErr "/w/y.c" 0 0 SevWarning "hm" ]
      got = termErrorsResolved tid (Just "make") errs doc
      termDiags e = [ d | d <- edDiags e, dgTool d == LTerminal ]
  check "errors: the active document gets its share" (map (\d -> (dgLine d, dgCol d)) (termDiags got) == [(2, 2)])
  check "errors: the status says how many" ("1 error, 1 warning in 2 files" `T.isInfixOf` edStatus got)
  let linted = lintResults "/w/x.c" [Diag 0 0 SevWarning "E1" "lint" LRuff] got
  check "errors: a lint pass keeps them" (length (edDiags linted) == 2 && length (termDiags linted) == 1)
  check "errors: F8 jumps to it" (let e = fst (problemJump 1 got) in edCursor e == Pos 2 2)
  let (past, pEffs) = problemJump 1 (fst (problemJump 1 got))
  check "errors: past the file's last, F8 opens the next file"
    ([ p | EffOpen p <- pEffs ] == ["/w/y.c"] && edPendingJump past == Just ("/w/y.c", 0, 0, 0))
  let other = syncTermDiags (docAt "/w/z.c" "x\n" got)
  check "errors: another document has none" (null (termDiags other))
  -- the same command finishing clean clears them
  let (clean, _) = ran 9 "make" "all good\r\n" 0 got
  check "errors: the same command clean clears them"
    (null (pcErrors (tpCouple (edTerm clean))) && null (termDiags clean))
  check "errors: Next Problem is offered for them" (termProblemsAvailable got)

hubCtlTests :: (String -> Bool -> IO ()) -> IO ()
hubCtlTests check = do
  let base = newEditor (30, 100) defaultConfig
      -- standard input, waiting: a read-only document, in the table view
      (ed1, e1) = ctlRequest 7 (CtlText "" "a,b\n1,2\n" True) base
  check "ctl: text opens a document" (edPath ed1 == Just "cmedit://stdin.csv" && edReadOnly ed1)
  check "ctl: a table opens in the table view" (isJust (edCsv ed1))
  check "ctl: acknowledged, left open while it waits" ([ (c, r, cl) | EffCtlReply c r cl <- e1 ] == [(7, CtlOk, False)])
  let (ed2, e2) = coupleSync ed1
  check "ctl: nothing to say while the tab is open" (null [ () | EffCtlReply{} <- e2 ])
  check "ctl: the status says who waits" ("waiting" `T.isInfixOf` edStatus ed2)
  let closed = fst (update (KCtrlChar 'w') ed2)
      (ed3, e3) = coupleSync closed
  check "ctl: closing the tab answers the client" ([ (c, r, cl) | EffCtlReply c r cl <- e3 ] == [(7, CtlClosed, True)])
  check "ctl: and forgets it" (null (pcWaits (tpCouple (edTerm ed3))))
  -- a path, at a line, not waiting
  let (_, e4) = ctlRequest 8 (CtlOpen "/w/y.txt" (Just 3) False) base
  check "ctl: a path opens through the usual open" ([ p | EffOpen p <- e4 ] == ["/w/y.txt"])
  check "ctl: and is closed at once" ([ (c, r, cl) | EffCtlReply c r cl <- e4 ] == [(8, CtlOk, True)])
  -- a wait for a file that never opened is told so
  let (ed5, _) = ctlRequest 9 (CtlOpen "/w/gone.txt" Nothing True) base
      (_, e5) = coupleSync ed5
  check "ctl: a file that never opened is an error" (case [ r | EffCtlReply 9 r True <- e5 ] of [CtlErr _] -> True; _ -> False)
  -- the same text twice: two documents
  let (ed6, _) = ctlRequest 10 (CtlText "log" "x\n" False) base
      (ed7, _) = ctlRequest 11 (CtlText "log" "y\n" False) ed6
  check "ctl: a second document gets its own name" (edPath ed7 == Just "cmedit://log (2).txt")
  check "ctl: the pipe's command names it" (pipeTitle (Just "git log --oneline | cmedit -") == "git log --oneline")

hubSendTests :: (String -> Bool -> IO ()) -> IO ()
hubSendTests check = do
  let sh0 = withShell (newEditor (30, 100) defaultConfig)
      tid = tidOf sh0
      sh = (docAt "/w/a.py" "print(1)\nprint(2)\n" sh0) { edFocus = FEdit }
      (sent, effs) = sendSelection sh
  check "send: the line and Enter" ([ b | EffTermWrite t b <- effs, t == tid ] == ["print(1)\r"])
  check "send: the cursor moves on" (edCursor sent == Pos 1 0 && edFocus sent == FEdit)
  let sel = sh { edSelAnchor = Just (Pos 0 0), edCursor = Pos 1 8 }
      (_, effs2) = sendSelection sel
  check "send: a selection as typed lines" ([ b | EffTermWrite _ b <- effs2 ] == ["print(1)\rprint(2)\r"])
  -- filter: the whole document through a command, one undo step
  let doc = (docAt "/w/l.txt" "c\nb\na\n" (newEditor (30, 100) defaultConfig)) { edFocus = FEdit }
      (asked, fEffs) = filterRun "sort" doc
  case [ (g, c, i) | EffFilter g c i _ <- fEffs ] of
    [(g, c, i)] -> do
      check "filter: the command and its input" (c == "sort" && i == "c\nb\na\n")
      let done = filterDone g (Right "a\nb\nc\n") asked
      check "filter: the output replaces it" (bufferToText LF False (edBuffer done) == "a\nb\nc")
      check "filter: one undo brings it back"
        (bufferToText LF False (edBuffer (fst (update (KCtrlChar 'z') done))) == "c\nb\na")
      let edited = fst (update (KChar 'x') asked)
      check "filter: an edit meanwhile keeps the document"
        (bufferToText LF False (edBuffer (filterDone g (Right "zzz") edited)) == bufferToText LF False (edBuffer edited))
      check "filter: a failure says why" (edStatus (filterDone g (Left "boom") asked) == "boom")
      check "filter: a stale generation is dropped" (edBuffer (filterDone (g + 1) (Right "q") asked) == edBuffer asked)
    _ -> check "filter: one EffFilter" False
  -- Findings 1 & 5: H2 cmedit:// documents from a paged view clear edPager,
  -- and are read-only pseudo-paths (no Revert, Save refused, Save As suggests
  -- a plain name, excluded from Save All).
  let pg = mkPagerDoc "/tmp/huge.log" 1024 3 [0] LF Utf8
      fromPager = pagerLoaded pg sh
      outDoc = openTextDoc "build output" "line 1\nline 2\n" fromPager
      (ctlDoc, _) = ctlRequest 9 (CtlText "pipe" "a,b\n1,2\n" False) fromPager
  check "couple: openTextDoc from a pager clears edPager"
    (isNothing (edPager outDoc) && edReadOnly outDoc && bufferToText LF False (edBuffer outDoc) == "line 1\nline 2")
  check "couple: CtlText from a pager clears edPager and enters table for CSV"
    (isNothing (edPager ctlDoc) && edReadOnly ctlDoc && isJust (edCsv ctlDoc))
  check "couple: H2 pseudo-path docs have no Revert and refuse in-place Save"
    (not (revertAvailable outDoc) && not (revertAvailable ctlDoc)
       && null (snd (runAction MASave outDoc))
       && null (snd (runAction MARevert outDoc))
       && fmap dlgKind (edDialog (fst (runAction MASaveAs outDoc))) == Just DKSaveAs
       && null (saveAllDocs outDoc { edModified = True })
       && null (modifiedDocsToSave outDoc { edModified = True }))
  -- rerun on save
  let (made, _) = ran 1 "make test" "ok\r\n" 0 sh
      on = toggleRerun made
      (rerun, rEffs) = rerunOnSave on
  check "rerun: on" (pcRerun (tpCouple (edTerm on)) == Just (tid, "make test"))
  check "rerun: a save types it again" ([ b | EffTermWrite _ b <- rEffs ] == ["make test\r"])
  let (afterRun, _) = ran 5 "make test" "FAIL\r\n" 1 rerun
  check "rerun: the result on the status line" ("\x2717 make test failed, exit 1" `T.isPrefixOf` edStatus afterRun)
  let running = out_ 9 (promptB "$ " <> execB "sleep 9") made
      (_, busyEffs) = rerunOnSave (toggleRerun running)
  check "rerun: never over a running command" (null [ () | EffTermWrite{} <- busyEffs ])

hubLinkTests :: (String -> Bool -> IO ()) -> IO ()
hubLinkTests check = do
  let sh = out_ 1 "see x.c:3:5 now\r\n\ESC]8;;https://example.org/a\aclick\ESC]8;;\a\r\n"
             (withShell (newEditor (30, 100) defaultConfig))
      lo = computeLayout sh
      row r = loPanelTop lo + 1 + r
      g = loTermGutter lo
      hover r c = update (KMouse (MouseEvent MBNone (c + g) (row r) False True noMods 0 Nothing)) sh
      (h1, hEffs) = hover 0 6
  case [ q | EffTermLink q <- hEffs ] of
    [q] -> do
      check "links: a path under the pointer is asked about" (lkAct q == LinkHover && lkTarget q == LinkPath "x.c" (Just 3) (Just 5))
      let found = termLinkResolved q (Just "/w/x.c") h1
          rows = renderEditor found
          cellAt c = scrCells rows A.! (row 0 * scrW rows + c + g)
      check "links: once found, the hint" (edHoverUrl found == Just "x.c:3:5")
      check "links: and the underline" (hasAttr attrUnderline (styleAttr (cellStyle (cellAt 5))))
      let gone = termLinkResolved q Nothing h1
      check "links: not found, no hint" (isNothing (edHoverUrl gone))
    _ -> check "links: one hover request" False
  let (h2, _) = hover 1 2
  check "links: an OSC 8 target is a link" (edHoverUrl h2 == Just "https://example.org/a")
  let scr = renderEditor h2
  check "links: the child's OSC 8 target never reaches the real terminal"
    (all (isNothing . cellLink) (A.elems (scrCells scr)))
  let (_, cEffs) = update (KMouse (MouseEvent MBLeft (6 + g) (row 0) True False noMods { modCtrl = True } 1 Nothing)) sh
  check "links: Ctrl+Click opens it" ([ lkAct q | EffTermLink q <- cEffs ] == [LinkOpen])

-- | The driver half of Filter: a real command, its output posted back.
filterDriverTests :: (String -> Bool -> IO ()) -> IO ()
filterDriverTests check = do
  td <- newTermDrv
  runFilter td 1 "tr a-z A-Z" "abc\n" ""
  r1 <- timeout 10000000 (atomically (readTBQueue (tdQueue td)))
  check "filter driver: output" (case r1 of Just (TMFilter 1 (Right "ABC\n")) -> True; _ -> False)
  runFilter td 2 "echo nope >&2; exit 3" "" ""
  r2 <- timeout 10000000 (atomically (readTBQueue (tdQueue td)))
  check "filter driver: a failure" (case r2 of
    Just (TMFilter 2 (Left m)) -> "exit 3" `T.isInfixOf` m && "nope" `T.isInfixOf` m
    _ -> False)

------------------------------------------------------------------------------
-- The review's findings (plan 0046, H2 fixes): the pure half

-- The UI review's fixes that live in the coupling: a filter result after a
-- table round trip, a control-socket open during a picture write, the
-- read-only table's hint bar, error messages detached from the scan.
uiReviewTests :: (String -> Bool -> IO ()) -> IO ()
uiReviewTests check = do
  let base = newEditor (30, 100) defaultConfig
      txt e = bufferToText LF False (edBuffer e)
  -- 2: Filter Selection, then Alt+T, a cell edit, Alt+T back: the buffer was
  -- rebuilt from the table and neither edit counter moved
  let csvDoc = (docAt "/w/t.csv" "b,1\na,2\nc,3\n" base)
                 { edFocus = FEdit, edSelAnchor = Just (Pos 0 0), edCursor = Pos 0 3 }
      (asked, fEffs) = filterRun "tr a-z A-Z" csvDoc
  case [ (g, i) | EffFilter g _ i _ <- fEffs ] of
    [(g, i)] -> do
      check "uifix filter: the selection is the input" (i == "b,1")
      let table = fst (update (KAltChar 't') asked)
          edited = feedK table [KChar 'Z', KChar 'Z', KChar 'Z', KChar 'Z', KEnter]
          backEd = fst (update (KAltChar 't') edited)
          done = filterDone g (Right "B,1") backEd
      check "uifix filter: the round trip rebuilt the buffer behind the counters"
        (isJust (edCsv table) && isNothing (edCsv backEd) && "b,ZZZZ\na,2" `T.isPrefixOf` txt backEd
         && edEditSeq backEd == edEditSeq asked)   -- (the counter the guard used to trust)
      check "uifix filter: a result for the text that was there is dropped"
        (txt done == txt backEd && "changed while the command ran" `T.isInfixOf` edStatus done)
      let same = fst (update (KAltChar 't') table)
      check "uifix filter: a round trip that changed nothing still takes it"
        (txt (filterDone g (Right "B,1") same) == "B,1\na,2\nc,3")
      check "uifix filter: a result while the table shows is dropped"
        (edBuffer (filterDone g (Right "B,1") table) == edBuffer table)
      -- a report-style reinstall moves only edDocSeq
      let reseq = asked { edDocSeq = edDocSeq asked + 1 }
      check "uifix filter: a buffer replaced under the document counter is refused"
        (txt (filterDone g (Right "B,1") reseq) == txt asked)
    _ -> check "uifix filter: one EffFilter" False
  check "uifix filter: the fingerprint tells texts apart, not slices"
    (textPrint "b,1" == textPrint (T.take 3 "b,1ZZZ") && textPrint "b,1" /= textPrint "B,1"
     && textPrint "ab" /= textPrint "ba" && textPrint "" /= textPrint "\0")

  -- 4: a control-socket open waits for a picture write as it does for a load
  let writing = base { edImageBusy = Just (ImageBusy 1 "Saving") }
      (queued, qEffs) = ctlRequest 5 (CtlOpen "/w/x.txt" Nothing False) writing
  check "uifix ctl: an open during a picture write is queued, not run"
    (map fst (pcCtlQueue (tpCouple (edTerm queued))) == [5] && null [ () | EffOpen _ <- qEffs ]
     && edPath queued == edPath writing)
  let (still, sEffs) = coupleSync queued
  check "uifix ctl: and stays queued while it runs"
    (length (pcCtlQueue (tpCouple (edTerm still))) == 1 && null [ () | EffOpen _ <- sEffs ] && not (ctlQueued still))
  let (after, aEffs) = coupleSync still { edImageBusy = Nothing }
  check "uifix ctl: it runs once the write has settled"
    (null (pcCtlQueue (tpCouple (edTerm after))) && [ p | EffOpen p <- aEffs ] == ["/w/x.txt"])
  let (txtQ, _) = ctlRequest 6 (CtlText "t" "hello\n" False) writing
  check "uifix ctl: piped text waits too" (edDocId txtQ == edDocId writing && length (pcCtlQueue (tpCouple (edTerm txtQ))) == 1)

  -- 5: a read-only table's hint bar has no dead buttons
  let (ro, _) = ctlRequest 1 (CtlText "" "a,b\n1,2\n" False) base
      roFile = enterCsv ((docAt "/w/t.csv" "a,b\n1,2\n" base) { edReadOnly = True })
      rw = enterCsv (docAt "/w/t.csv" "a,b\n1,2\n" base)
      labels e = [ hintLabel h | h <- hintItems e ]
      refused e = [ kk | Hint kk _ (Just k) <- hintItems e
                       , "read-only" `T.isInfixOf` edStatus (fst (update k e { edStatus = "" })) ]
  check "uifix hints: an editable table offers its editing keys"
    (all (`elem` labels rw) ["Edit", "DelRow", "DelCol", "Save"])
  check "uifix hints: a read-only table does not"
    (and [ not (any (`elem` labels e) ["Edit", "DelRow", "DelCol", "Save"]) | e <- [ro, roFile] ])
  check "uifix hints: none of its buttons answers read-only"
    (null (refused ro) && null (refused roFile) && not (null (labels ro)))
  check "uifix hints: its Save As button opens Save As"
    (and [ fmap dlgKind (edDialog (fst (update (KCtrlShiftChar 's') e))) == Just DKSaveAs | e <- [ro, roFile] ]
     && "SaveAs" `elem` labels ro)
  check "uifix hints: Alt+T shows the text" (isNothing (edCsv (fst (update (KAltChar 't') roFile))))

  -- 11: the kept messages are copies, not slices of the scanned output
  let noise = T.replicate 4000 "compiling a module, nothing to see here\n"
      errs = parseErrors (noise <> "src/a.c:3:5: error: something is wrong here\n" <> noise
                          <> "error[E0425]: cannot find value `x`\n  --> src/main.rs:3:5\n"
                          <> "Traceback (most recent call last):\n  File \"x.py\", line 3\nValueError: bad\n")
      owned t = case t of TI.Text arr off len -> off == 0 && textArraySize arr == len
  check "uifix errors: three forms read" (length errs == 3)
  check "uifix errors: each message owns its bytes" (all (owned . teMsg) errs)

reviewFixTests :: (String -> Bool -> IO ()) -> IO ()
reviewFixTests check = do
  let sh = withShell (newEditor (30, 100) defaultConfig)
      doc = (docAt "/w/a.py" "x\n" sh) { edFocus = FEdit }
  -- 2: only a command line carrying the terminal's nonce is trusted
  let (made, _) = ran 1 "make test" "ok\r\n" 0 doc
  check "nonce: the integration's command line is trusted"
    (maybe False cbTrusted (lastFinished (tmBlocks (actT made))))
  let forged = fst (ran 1 "cat notes.txt"
                     ("\ESC]133;D;0\a\ESC]133;A\a$ \ESC]133;B\a" <> execForged "rm -rf ~") 0 doc)
      fb = lastFinished (tmBlocks (actT forged))
  check "nonce: output that prints a command line is not trusted"
    (fmap cbCmd fb == Just (Just "rm -rf ~") && fmap cbTrusted fb == Just False)
  check "nonce: its summary says so" (maybe False (T.isInfixOf "(unverified)" . blockSummary 0) fb)
  let refused = toggleRerun forged
  check "nonce: Rerun on Save refuses a forged command line"
    (isNothing (pcRerun (tpCouple (edTerm refused))) && "not reported" `T.isInfixOf` edStatus refused)
  check "nonce: a save after it types nothing" (null [ () | EffTermWrite{} <- snd (rerunOnSave refused) ])
  let noNonce = fst (ran 1 "x" ("\ESC]133;D;0\a\ESC]133;A\a$ \ESC]133;B\a\r\n\ESC]633;E;rm -rf ~\a\ESC]133;C\a") 0 doc)
  check "nonce: a command line with no nonce is not trusted"
    (fmap cbTrusted (lastFinished (tmBlocks (actT noNonce))) == Just False)
  -- an empty prompt, or nothing typed
  let on = toggleRerun made
      typedAt = out_ 2 "rm" on
      (skipped, sEffs) = rerunOnSave typedAt
  check "rerun: text at the prompt is never run over"
    (null [ () | EffTermWrite{} <- sEffs ] && edStatus skipped == "Rerun skipped: the prompt has input")
  let behind = out_ 2 "rm\b\b" on
  check "rerun: nor text after the cursor" (null [ () | EffTermWrite{} <- snd (rerunOnSave behind) ])
  -- the whole command shown, cut by cells
  let longCmd = "make " <> BS.concat (replicate 40 "target-") <> "end"
      longOn = toggleRerun (fst (ran 1 longCmd "" 0 doc))
  check "rerun: a long command line is shown cut, with an ellipsis"
    ("\x2026\x201d runs again" `T.isInfixOf` edStatus longOn && isJust (pcRerun (tpCouple (edTerm longOn))))
  -- control characters never reach a pty that has no bracketed paste
  check "typeable: C0, DEL and C1 go" (typeable "" "a\ESC[31mb\DELc\x9b\&2Jd\ae" == "a[31mbc2Jde")
  check "typeable: what is kept stays" (typeable "\n\t" "a\tb\nc\r" == "a\tb\nc")
  let ctlCmd = out_ 2 (doneB 0 <> promptB "$ ") (out_ 1 (promptB "$ " <> "echo" <> execB "echo \\x1b[2Jhi") doc)
      (_, cEffs) = rerunOnSave (toggleRerun ctlCmd)
  check "rerun: the typed command has no escape" (all (BS.notElem 0x1b) [ b | EffTermWrite _ b <- cEffs ])

  -- 5: a read-only table is not editable
  let base = newEditor (30, 100) defaultConfig
      (ro, _) = ctlRequest 1 (CtlText "" "a,b\n1,2\n" False) base
      roFile = enterCsv ((docAt "/w/t.csv" "a,b\n1,2\n" base) { edReadOnly = True })
      keys = [ KChar 'x', KEnter, KModEnter, KBackspace, KDelete noMods, KPaste "q", KFn 2 noMods
             , KCtrlChar 'x', KCtrlChar 'v', KCtrlChar 'z', KCtrlChar 'y', KArrow DDown noMods { modAlt = True } ]
      untouched e0 e = not (edModified e) && edEditSeq e == edEditSeq e0
                       && maybe False (not . Csv.isEditing) (edCsv e)
      editMenu e = concat [ [ a | MEItem _ _ a <- entriesFor e i ] | (i, m) <- zip [0 ..] menuBar, menuTitle m == "&Edit" ]
  check "csv read-only: the views are tables" (isJust (edCsv ro) && isJust (edCsv roFile))
  check "csv read-only: piped text, editing keys are inert"
    (all (\k -> untouched ro (fst (update k ro))) keys)
  check "csv read-only: a read-only file, editing keys are inert"
    (all (\k -> untouched roFile (fst (update k roFile))) keys)
  check "csv read-only: a key says why" (edStatus (fst (update (KChar 'x') ro)) == "File is read-only")
  check "csv read-only: the Edit menu has no Cut, Paste, Undo or Replace"
    (not (any (`elem` editMenu ro) [MACut, MAPaste, MAUndo, MARedo, MAReplace]) && MACopy `elem` editMenu ro)
  check "csv read-only: the actions are refused"
    (all (\a -> let (e, effs) = runAction a ro in untouched ro e && null effs) [MACut, MAPaste, MADelete, MAUndo, MASortColumn])
  let writable = enterCsv (docAt "/w/t.csv" "a,b\n1,2\n" base)
  check "csv: a writable table still edits" (maybe False Csv.isEditing (edCsv (fst (update (KChar 'x') writable))))

  -- 7: one open at a time
  let loading = base { edLoading = Just ("a.pdf", 0) }
      (q1, qe1) = ctlRequest 2 (CtlOpen "/w/b.pdf" Nothing False) loading
  check "ctl queue: an open while one loads waits its turn"
    (null [ () | EffOpen _ <- qe1 ] && length (pcCtlQueue (tpCouple (edTerm q1))) == 1)
  check "ctl queue: and is acknowledged at once" ([ (c, r, cl) | EffCtlReply c r cl <- qe1 ] == [(2, CtlOk, True)])
  let (q2, qe2) = ctlRequest 3 (CtlText "" "x\n" False) q1
  check "ctl queue: later requests queue behind it" (null [ () | EffOpen _ <- qe2 ] && length (pcCtlQueue (tpCouple (edTerm q2))) == 2 && edDocId q2 == edDocId q1)
  check "ctl queue: nothing is taken while the load runs" (null [ () | EffOpen _ <- snd (coupleSync q2) ] && not (ctlQueued q2))
  let (d1, de1) = coupleSync (endLoading q2)
  check "ctl queue: once it settles the next open runs"
    ([ p | EffOpen p <- de1 ] == ["/w/b.pdf"] && length (pcCtlQueue (tpCouple (edTerm d1))) == 1 && ctlQueued d1)
  let (d2, _) = coupleSync d1
  check "ctl queue: then the next" (null (pcCtlQueue (tpCouple (edTerm d2))) && maybe False ("cmedit://" `isPrefixOfS`) (edPath d2))
  let full = iterate (\e -> fst (ctlRequest 4 (CtlOpen "/w/q" Nothing False) e)) loading !! maxCtlQueue
      (_, fe) = ctlRequest 5 (CtlOpen "/w/q" Nothing False) full
  check "ctl queue: bounded" (case [ r | EffCtlReply 5 r True <- fe ] of [CtlErr _] -> True; _ -> False)
  -- by bytes too: an acknowledged request gives its slot back, so the
  -- count alone would let 128 x 16 MiB wait
  let big = T.replicate (16 * 1024 * 1024) "x"
      four = iterate (\e -> fst (ctlRequest 4 (CtlText "" big False) e)) loading !! 4
      (fq, fbe) = ctlRequest 8 (CtlText "" big False) four
      (_, fse) = ctlRequest 9 (CtlOpen "/w/small" Nothing False) (iterate (\e -> fst (ctlRequest 4 (CtlText "" big False) e)) loading !! 3)
  check "ctl queue: 64 MiB of text waits" (length (pcCtlQueue (tpCouple (edTerm four))) == 4)
  check "ctl queue: more text is refused" (case [ r | EffCtlReply 8 r True <- fbe ] of [CtlErr _] -> True; _ -> False)
  check "ctl queue: and not queued" (length (pcCtlQueue (tpCouple (edTerm fq))) == 4)
  check "ctl queue: the byte cap counts what the request holds" (ctlReqBytes (CtlText "" big False) == 16 * 1024 * 1024 && maxCtlQueueBytes == 64 * 1024 * 1024)
  check "ctl queue: a path still fits beside it" (null [ () | EffCtlReply 9 (CtlErr _) _ <- fse ])

  -- the input waiting for a pty's writer: in order, capped whole
  let q0 = emptyOutQ
      qa = fromMaybe q0 (outPush 100 "abc" q0)
      qb = fromMaybe qa (outPush 100 "defgh" qa)
      slices q = case outTake 2 q of
        Just (b, q') -> b : slices q'
        Nothing -> []
  check "outq: order kept, sliced" (slices qb == ["ab", "c", "de", "fg", "h"] && oqBytes qb == 8)
  check "outq: past the cap a chunk is refused whole" (outPush 10 "xyz" qb == Nothing && outPush 11 "xyz" qb /= Nothing)
  check "outq: the count waits for the write" (fmap (oqBytes . snd) (outTake 2 qb) == Just 8 && oqBytes (outWritten 2 qb) == 6)
  check "outq: a closed queue takes nothing" (outPush 100 "x" qb { oqClosed = True } == Nothing)
  check "outq: empty bytes are free" (outPush 0 "" q0 == Just q0)
  check "outq: the cap holds the largest paste" (termInputCap > 32 * 1024 * 1024)

  -- 9: a socket open clears what is over the document
  let finding = fst (runAction MAFind doc)
      settings = fst (runAction MASettings doc)
      (o1, _) = ctlRequest 6 (CtlText "" "hello\n" False) finding
      (o2, _) = ctlRequest 7 (CtlOpen "/w/z.txt" Nothing False) settings
  check "ctl dismiss: the dialogs were open" (isJust (edDialog finding) && isJust (edDialog settings))
  check "ctl dismiss: an open closes Find" (isNothing (edDialog o1) && edFocus o1 == FEdit)
  check "ctl dismiss: and Settings" (isNothing (edDialog o2) && edFocus o2 /= FDialog)

  -- 8: the alternate screen hides the blocks and shows its own text
  let failed = fst (ran 7 "seq 60" (BS.concat [ "n\r\n" | _ <- [1 .. 60 :: Int] ]) 0 (fst (ran 3 "make" "" 2 made)))
      alt = out_ 9 "\ESC[?1049h\ESC[Hsee a.py:1:1 here" failed
      ta = actT (out_ 3 "\ESC[?1049h\ESC[Hsee a.py:1:1 here" made)
  check "alt screen: the primary had marks" (not (null (termGutterMarks (actT made) 20)) && not (null (termFailMarks failed)))
  check "alt screen: no gutter marks over a full-screen program" (null (termGutterMarks ta 20))
  check "alt screen: no block under a row" (all (isNothing . blockOnRow ta) [0 .. 10])
  check "alt screen: no failure marks on the bar" (null (termFailMarks alt))
  check "alt screen: a link is read from what it shows"
    (fmap (\(_, _, _, tg) -> tg) (termLinkAt ta 0 6) == Just (LinkPath "a.py" (Just 1) (Just 1)))
  let back = out_ 10 "\ESC[?1049l" alt
  check "alt screen: back on the primary the marks return" (not (null (termFailMarks back)))

  -- 10: cells, not characters; percent-decoded UTF-8
  let comb = "e\x301 x.txt"
  check "links: a combining mark takes no cell" (charToCell comb 2 == 1 && charToCell comb 3 == 2)
  check "links: cell to char past a combining mark" (cellToChar comb 2 == 3)
  check "links: a candidate after a combining mark" (fmap lcTarget (linkAtCell comb 4) == Just (LinkPath "x.txt" Nothing Nothing))
  check "links: OSC 8 percent-encoding is UTF-8" (linkFromOsc8 "file:///tmp/caf%C3%A9.txt" == Just (LinkPath "/tmp/caf\xe9.txt" Nothing Nothing))
  check "links: OSC 8 bad UTF-8 is lenient" (linkFromOsc8 "file:///tmp/a%FFb" == Just (LinkPath "/tmp/a\xfffd\&b" Nothing Nothing))
  check "links: OSC 8 encoded control characters are refused" (isNothing (linkFromOsc8 "file:///tmp/a%1B%5D52"))

  -- 11: a filter result never lands behind the table view
  let tdoc = (docAt "/w/t.csv" "b,1\na,2\n" base) { edFocus = FEdit }
      (asked, fEffs) = filterRun "sort" tdoc
  case [ g | EffFilter g _ _ _ <- fEffs ] of
    [g] -> do
      let tabled = enterCsv asked
          done = filterDone g (Right "a,2\nb,1\n") tabled
      check "filter: dropped while the table shows"
        (isJust (edCsv done) && bufferToText LF False (edBuffer done) == "b,1\na,2" && "not showing" `T.isInfixOf` edStatus done)
    _ -> check "filter: one EffFilter for the table document" False

  -- 12: automatic scans keep quiet when no file exists; paths are bounded
  let errs = [ TermErr "nope.c" 0 0 SevError "boom" ]
      quiet = termErrorsFound False 1 (Just "make") errs [] (setStatus "before" sh)
      loud = termErrorsFound True 1 Nothing errs [] (setStatus "before" sh)
  check "errors: an automatic scan with no file leaves the status" (edStatus quiet == "before")
  check "errors: Errors from Output says no file exists" ("name no file" `T.isInfixOf` edStatus loud)
  check "errors: found ones still land"
    (let e = termErrorsFound False 1 (Just "make") errs [("nope.c", "/w/nope.c")] sh
     in length (pcErrors (tpCouple (edTerm e))) == 1 && "1 error" `T.isInfixOf` edStatus e)
  let many = [ TermErr (if even i then "same.c" else "f" ++ show i ++ ".c") i 0 SevError "x" | i <- [0 .. 999 :: Int] ]
  check "errors: paths are deduped and capped" (length (termErrPaths many) == maxErrPaths && length (filter (== "same.c") (termErrPaths many)) == 1)

isPrefixOfS :: String -> String -> Bool
isPrefixOfS a b = take (length a) b == a

------------------------------------------------------------------------------
-- The review's findings: the driver half

reviewDriverTests :: (String -> Bool -> IO ()) -> IO ()
reviewDriverTests check = do
  home <- getHomeDirectory
  pid <- getProcessID
  let scratch = home </> ".cache" </> "cmedit-work" </> ("test-couple-" ++ show pid)
  createDirectoryIfMissing True scratch
  (do -- 1: the frame reader holds what arrived, never what the header claims
      let hdr :: Int -> BS.ByteString
          hdr n = BS.pack [0xC1, 1, b 24, b 16, b 8, b 0] where b k = fromIntegral (n `shiftR` k .&. 0xff) :: Word8
          frame = encodeReq (CtlOpen "/w/x" Nothing False)
      (r0, w0) <- createPipe
      mapM_ (`hSetBinaryMode` True) [r0, w0]
      BS.hPut w0 frame >> hClose w0
      f0 <- readCtlFrame r0
      check "frame: a whole frame" (f0 == Just (Right frame))
      (r1, w1) <- createPipe
      mapM_ (`hSetBinaryMode` True) [r1, w1]
      BS.hPut w1 (hdr 1000 <> BS.replicate 10 0) >> hClose w1
      f1 <- readCtlFrame r1
      check "frame: truncated" (f1 == Just (Left "truncated frame"))
      (r2, w2) <- createPipe
      mapM_ (`hSetBinaryMode` True) [r2, w2]
      BS.hPut w2 (hdr (maxCtlFrame + 1)) >> hClose w2
      f2 <- readCtlFrame r2
      check "frame: oversized is refused" (case f2 of Just (Left e) -> "too large" `isInfixOf` e; _ -> False)
      (r3, w3) <- createPipe
      mapM_ (`hSetBinaryMode` True) [r3, w3]
      BS.hPut w3 (hdr (16 * 1024 * 1024) <> BS.replicate 1000 0)
      stats <- getRTSStatsEnabled
      a0 <- if stats then allocated_bytes <$> getRTSStats else pure 0
      f3 <- timeout 300000 (readCtlFrame r3)
      a1 <- if stats then allocated_bytes <$> getRTSStats else pure 0
      check "frame: a stalled 16 MiB claim is still waiting" (isNothing f3)
      check ("frame: and has not allocated the claim (" ++ show (a1 - a0) ++ " bytes)") (a1 - a0 < 4 * 1024 * 1024)
      hClose w3 >> hClose r3

      -- 3: the private directory
      uid <- currentUid
      let st d l o m = PathStat { pstDir = d, pstLink = l, pstOwner = o, pstMode = m }
      check "private: 0700, ours" (privateDirOk uid (st True False uid 0o40700))
      check "private: group bits refused" (not (privateDirOk uid (st True False uid 0o40750)))
      check "private: another owner refused" (not (privateDirOk uid (st True False (uid + 1) 0o40700)))
      check "private: a symlink refused" (not (privateDirOk uid (st True True uid 0o40700)))
      check "private: a file refused" (not (privateDirOk uid (st False False uid 0o100700)))
      check "base: 0755 of ours is fine" (baseDirOk uid (st True False uid 0o40755))
      check "base: world-writable refused" (not (baseDirOk uid (st True False uid 0o41777)))
      check "base: group-writable refused" (not (baseDirOk uid (st True False uid 0o40775)))
      check "base: someone else's refused" (not (baseDirOk uid (st True False (uid + 1) 0o40700)))
      -- a cache directory the journal made under umask 002 is narrowed
      check "base: ours and group-writable can be narrowed" (baseFixable uid (st True False uid 0o40775))
      check "base: someone else's is not touched" (not (baseFixable uid (st True False (uid + 1) 0o40777)))
      check "base: a symlink is not touched" (not (baseFixable uid (st True True uid 0o40777)))
      check "base: one that is fine needs nothing" (not (baseFixable uid (st True False uid 0o40755)))
      let loose = scratch </> "loose"
      createDirectoryIfMissing True loose
      setFileMode loose 0o775
      cb <- cacheBase uid loose
      ls <- pathStat loose
      check "base: a 0775 cache directory of ours becomes usable" (cb == Right loose && maybe False (baseDirOk uid) ls)
      check "base: narrowed to 0700" (maybe False (\x -> pstMode x .&. 0o777 == 0o700) ls)
      cm <- cacheBase uid (scratch </> "fresh")
      fs0 <- pathStat (scratch </> "fresh")
      check "base: a missing one is made 0700" (cm == Right (scratch </> "fresh") && maybe False (privateDirOk uid) fs0)
      writeFile (scratch </> "plain") ""
      cf <- cacheBase uid (scratch </> "plain")
      check "base: a file is refused, briefly" (either ("is not a directory" `isInfixOf`) (const False) cf)
      let note = privateNote "/home/someone" "/home/someone/.cache/cmedit is writable by others"
          longNote = privateNote "/h" ("/very/long/" ++ concat (replicate 20 "segment/") ++ "cmedit is writable by others")
      check "private note: why first, home as ~, then what is off"
        (T.isPrefixOf "~/.cache/cmedit is writable by others" note && "no shell integration or control socket" `T.isSuffixOf` note)
      check ("private note: a long path is cut in its middle (" ++ show (strCells (T.unpack longNote)) ++ " cells)")
        (strCells (T.unpack longNote) < 100 && "\x2026" `T.isInfixOf` longNote && "cmedit is writable by others \x2014" `T.isInfixOf` longNote)
      md <- makePrivateIn scratch
      case md of
        Left e -> check ("private: made (" ++ e ++ ")") False
        Right d -> do
          ds <- pathStat d
          check "private: made 0700 and ours" (maybe False (privateDirOk uid) ds)
          ok <- writePrivateFiles d [("a/rc", "one"), ("b", "two")]
          fs <- mapM pathStat [d </> "a" </> "rc", d </> "b"]
          check "private: files written 0600" (ok && all (maybe False (\x -> pstMode x .&. 0o777 == 0o600)) fs)
          -- a symlink planted where a file goes is replaced, never followed
          let victim = scratch </> "victim"
          writeFile victim "keep"
          removePathForcibly (d </> "b")
          createFileLink victim (d </> "b")
          ok2 <- writePrivateFiles d [("b", "evil")]
          v <- readFile victim
          isLink <- pathIsSymbolicLink (d </> "b")
          check "private: a planted symlink is not followed" (ok2 && v == "keep" && not isLink)
          check "private: no .. paths" . not =<< writePrivateFiles d [("../x", "no")]
          check "private: nothing written outside" . not =<< doesFileExist (scratch </> "x")

      -- 4: a filter that outlives its limit is stopped, its group with it
      let pidFile = scratch </> "bg.pid"
      t0 <- getMonotonicTime
      r <- filterCommand 1000000 (1024 * 1024) ("sleep 120 & echo $! > '" ++ pidFile ++ "'; wait") "" scratch
      t1 <- getMonotonicTime
      check "filter: over the limit it is stopped" (case r of Left m -> "was stopped" `T.isInfixOf` m; _ -> False)
      check ("filter: promptly (" ++ show (t1 - t0) ++ " s)") (t1 - t0 < 5)
      bg <- readFile pidFile
      let gone n = do
            alive <- doesDirectoryExist ("/proc/" ++ takeWhile (/= '\n') bg)
            if alive && n > (0 :: Int) then threadDelay 50000 >> gone (n - 1) else pure (not alive)
      bgGone <- gone 40
      check "filter: its background child is gone too" (not (null bg) && bgGone)
      t2 <- getMonotonicTime
      ry <- filterCommand 20000000 (1024 * 1024) "yes" "" scratch
      t3 <- getMonotonicTime
      check "filter: output over the cap is stopped" (case ry of Left m -> "wrote over 1 MiB" `T.isInfixOf` m; _ -> False)
      check ("filter: at once (" ++ show (t3 - t2) ++ " s)") (t3 - t2 < 5)
      rq <- filterCommand 20000000 (1024 * 1024) "trap '' TERM; while :; do echo y; done" "" scratch
      check "filter: one that ignores SIGTERM is killed" (case rq of Left m -> "wrote over" `T.isInfixOf` m; _ -> False)

      -- 5: quitting while a filter runs stops its process group
      tdq <- newTermDrv
      let fpid = scratch </> "filter.pid"
      runFilter tdq 9 ("echo $$ > '" ++ fpid ++ "'; sleep 120") "" scratch
      let waitFile n = do
            ok <- doesFileExist fpid
            sz <- if ok then length <$> readFile fpid else pure 0
            if sz > 1 || n <= (0 :: Int) then pure () else threadDelay 20000 >> waitFile (n - 1)
      waitFile 200
      fp <- takeWhile (/= '\n') <$> readFile fpid
      tq0 <- getMonotonicTime
      closeAllTerms tdq
      tq1 <- getMonotonicTime
      let goneP n = do
            alive <- doesDirectoryExist ("/proc/" ++ fp)
            if alive && n > (0 :: Int) then threadDelay 50000 >> goneP (n - 1) else pure (not alive)
      fgone <- goneP 20
      check ("filter: teardown stops a running filter (" ++ show (tq1 - tq0) ++ " s)") (not (null fp) && fgone && tq1 - tq0 < 2.5)

      -- 6: a child that does not read never holds up the caller
      tdw <- newTermDrv
      sp <- spawnTerm tdw (SpawnOpts False) 0 "/bin/sh" scratch (24, 80)
      case sp of
        Left e -> check ("pty writer: spawned (" ++ e ++ ")") False
        Right _ -> do
          _ <- writeTerm tdw 0 "exec sleep 30\n"
          let chunk = BS.replicate (200 * 1024) 0x61
          w0 <- getMonotonicTime
          r1 <- writeTerm tdw 0 chunk
          w1 <- getMonotonicTime
          check ("pty writer: 200 KiB to a sleeping child returns at once (" ++ show (w1 - w0) ++ " s)") (isNothing r1 && w1 - w0 < 0.2)
          let huge = BS.replicate termInputCap 0x62
          r2 <- writeTerm tdw 0 huge
          check "pty writer: past the cap the input is dropped and said" (maybe False (> 0) r2)
          c0 <- getMonotonicTime
          closeTerm tdw 0
          c1 <- getMonotonicTime
          check ("pty writer: closing a blocked terminal is prompt (" ++ show (c1 - c0) ++ " s)") (c1 - c0 < 2)
          r3 <- writeTerm tdw 0 "x"
          check "pty writer: a closed terminal takes nothing, quietly" (isNothing r3)
      closeAllTerms tdw
    ) `finally` removePathForcibly scratch

-- | The size in bytes of the array a 'T.Text' points into.
textArraySize :: TA.Array -> Int
textArraySize (TA.ByteArray ba) = I# (sizeofByteArray# ba)
