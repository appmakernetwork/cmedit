{-# LANGUAGE OverloadedStrings #-}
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
import Control.Concurrent.STM (atomically, readTBQueue)
import qualified Data.Map.Strict as M
import qualified Data.Sequence as Seq
import Data.Foldable (toList)
import Data.List (isInfixOf)
import Data.Maybe (isJust, isNothing)
import qualified Data.Text as T
import System.Timeout (timeout)

import Cmedit.ConfigFile (defaultConfig)
import Cmedit.CtlProto (CtlReq(..), CtlResp(..))
import Cmedit.Dialog (DialogKind(..), dlgKind)
import Cmedit.Editor
import Cmedit.EditorDoc (modifiedDocsToSave, pagerLoaded, revertAvailable)
import Cmedit.EditorState (Layout(..), computeLayout)
import Cmedit.Lint (Diag(..), LinterId(..), Severity(..))
import Cmedit.Menu (MenuAction(..))
import Cmedit.Pager (mkPagerDoc)
import Cmedit.Render (Screen(..), renderEditor)
import Cmedit.TermCouple
import Cmedit.TermDrv (TermMsg(..), newTermDrv, runFilter, tdQueue)
import Cmedit.TermTypes (ShellMark(..))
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

------------------------------------------------------------------------------
-- Command blocks

marks :: [(Double, Int, ShellMark)] -> Seq.Seq CmdBlock
marks = foldl (\s (t, l, m) -> blockMark 2000 t l m s) Seq.empty

blockTests :: (String -> Bool -> IO ()) -> IO ()
blockTests check = do
  let one = marks [ (0, 0, MarkPrompt), (0, 0, MarkInput), (1, 1, MarkExec (Just "make -j8"))
                  , (13.4, 5, MarkDone (Just 2)), (13.4, 5, MarkPrompt), (13.4, 5, MarkInput) ]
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
  let rep = marks [ (0, 0, MarkPrompt), (0, 0, MarkInput), (0, 0, MarkPrompt), (0, 0, MarkInput)
                  , (0, 1, MarkPrompt), (0, 1, MarkInput), (1, 2, MarkPrompt) ]
  check "couple: repeated A/B and empty prompts do not pile up" (Seq.length rep == 1)
  check "couple: the prompt moves to the newest A" (fmap cbPrompt (Seq.lookup 0 rep) == Just 2)
  -- a command without D: the next prompt closes it
  let lost = marks [ (0, 0, MarkPrompt), (1, 1, MarkExec Nothing), (2, 4, MarkPrompt) ]
  check "couple: a lost D ends at the next prompt"
    (fmap cbEnd (Seq.lookup 1 lost) == Just (Just 4) && fmap cbExit (Seq.lookup 1 lost) == Just Nothing)
  -- running
  let run = marks [ (0, 0, MarkPrompt), (1, 1, MarkExec (Just "sleep 9")) ]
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
                             (blockMark 50 0 (i * 3 + 1) (MarkExec Nothing)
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
-- bash, so the integration's mark gutter is there.
withShell :: Editor -> Editor
withShell ed0 =
  let (ed1, effs) = update (KCtrlChar '`') ed0
      tids = [ t | EffTermSpawn t _ _ _ <- effs ]
  in foldl (\e t -> termSpawned t (100 + t) "/bin/bash" "/w" e) ed1 tids

tidOf :: Editor -> Int
tidOf ed = maybe (-1) tmId (activeTerm (edTerm ed))

-- | Output arriving at a time.
out :: Double -> BS.ByteString -> Editor -> (Editor, [Effect])
out now bs ed = termOutputAt now (tidOf ed) bs ed

out_ :: Double -> BS.ByteString -> Editor -> Editor
out_ now bs = fst . out now bs

-- Shell-integration marks as bash sends them.
promptB, execB :: BS.ByteString -> BS.ByteString
promptB p = "\ESC]133;A\a" <> p <> "\ESC]133;B\a"
execB cmd = "\r\n\ESC]633;E;" <> cmd <> "\a\ESC]133;C\a"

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
    (case [ es | EffTermErrors _ (Just "make") "/w" es <- effs ] of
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
