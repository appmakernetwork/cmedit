{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the terminal panel's coupling to the editor (plan 0046 §6,
-- phase H2): command blocks from synthetic shell marks (the emulator stand-in
-- emits none), the error parsers over real-looking tool output, link
-- candidates in output, the client's command line, the table sniff, and the
-- hub wiring that sits on them.
--
-- Spec.hs calls 'termCoupleSpec' with its own @check@.
module TermCoupleSpec (termCoupleSpec) where

import qualified Data.Sequence as Seq
import Data.Foldable (toList)
import Data.Maybe (isJust, isNothing)
import qualified Data.Text as T

import Cmedit.Lint (Severity(..))
import Cmedit.TermCouple
import Cmedit.TermTypes (ShellMark(..))

termCoupleSpec :: (String -> Bool -> IO ()) -> IO ()
termCoupleSpec check = do
  blockTests check
  errorTests check
  linkTests check
  clientTests check
  sniffTests check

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
