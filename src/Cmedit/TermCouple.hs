{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case -funfolding-use-threshold=20 #-}
-- | The pure side of the terminal panel's coupling to the editor (plan 0046
-- §6, phase H2): command blocks folded from shell-integration marks, the
-- compiler-error parser that feeds the diagnostics list, link candidates in
-- a line of output, the @cmedit@ client's command line, and the sniff that
-- shows piped tabular text in the table view.
--
-- A leaf: boot libraries, "Cmedit.TermTypes", "Cmedit.Link",
-- "Cmedit.Lint" (for 'Severity'), "Cmedit.History", "Cmedit.Width" and
-- "Cmedit.CtlProto" (for the queued requests).
-- Nothing here does IO; the driver resolves paths ('teAlts', 'lcAlts')
-- against the terminal's directory and keeps only those that exist.
module Cmedit.TermCouple
  ( -- * Command blocks
    CmdBlock(..)
  , blockMark
  , blockRunning
  , blockFailed
  , blockAtPrompt
  , promptEmpty
  , blocksInView
  , blockAt
  , blockSummary
  , lastFinished
    -- * The panel's coupling state
  , PanelCouple(..)
  , emptyCouple
  , maxCtlQueue
  , maxCtlQueueBytes
  , ctlReqBytes
  , TermHover(..)
  , HoverTarget(..)
  , CtlWait(..)
  , WaitKey(..)
  , FilterAt(..)
  , textPrint
    -- * Errors in output
  , TermErr(..)
  , parseErrors
  , maxTermErrs
  , maxErrScanLines
  , maxErrPaths
  , errDiags
  , errSummary
    -- * Links in output
  , LinkCand(..)
  , LinkTarget(..)
  , LinkReq(..)
  , LinkAct(..)
  , linkCandidates
  , linkFromOsc8
  , linkAtCell
  , cellToChar
  , charToCell
  , pathAlternatives
    -- * The client (a @cmedit@ started inside the panel)
  , ClientArgs(..)
  , ClientItem(..)
  , parseClientArgs
  , splitLineSuffix
  , editorCommand
    -- * Tabular text
  , sniffDelim
  , docTitle
  , pipeTitle
  ) where

import qualified Data.ByteString as BS
import Data.Char (isAlphaNum, isDigit, isSpace, toLower)
import Data.List (isPrefixOf, sortOn)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust, isNothing, listToMaybe, mapMaybe)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.Encoding.Error as TEE
import qualified Data.Text.Foreign as TF
import Text.Read (readMaybe)

import Cmedit.CtlProto (CtlReq(..))

import Cmedit.History (pushHist)
import Cmedit.Link (urlSpans)
import Cmedit.Lint (Diag(..), LinterId(..), Severity(..))
import Cmedit.TermStats (fmtDuration)
import Cmedit.TermTypes (ShellMark(..))
import Cmedit.Width (glyphCells)

------------------------------------------------------------------------------
-- Command blocks

-- | One command, from shell-integration marks. Lines are absolute (see
-- "Cmedit.VtScreen"), times monotonic seconds as the driver read them when
-- the output carrying the mark arrived.
data CmdBlock = CmdBlock
  { cbPrompt :: !Int            -- ^ The prompt's first line (OSC 133;A).
  , cbInput  :: !(Maybe Int)    -- ^ Where the command is typed (133;B).
  , cbOutput :: !(Maybe Int)    -- ^ The output's first line (133;C): the command ran.
  , cbEnd    :: !(Maybe Int)    -- ^ The line after the output (133;D): it finished.
  , cbExit   :: !(Maybe Int)    -- ^ Its exit status, when the shell said.
  , cbCmd    :: !(Maybe Text)   -- ^ The command line (633;E; absent for lines the history ignored).
  , cbStart  :: !(Maybe Double)
  , cbEndT   :: !(Maybe Double)
  , cbInputCol :: !Int          -- ^ The column of 'cbInput' where typing starts (133;B).
  , cbTrusted :: !Bool
    -- ^ 'cbCmd' is authenticated (its 633;E carried the terminal's nonce):
    -- only such a line is ever typed back into the shell (Rerun on Save).
    -- Any program's output can send the marks, so an unauthenticated line is
    -- what that output claims and is shown as such.
  } deriving (Eq, Show)

fresh :: Int -> CmdBlock
fresh l = CmdBlock l Nothing Nothing Nothing Nothing Nothing Nothing Nothing 0 False

-- | Fold one mark into a terminal's blocks (newest first, at most @cap@).
--
-- A prompt that never ran a command (an empty Enter, Ctrl+C at the prompt,
-- readline redrawing its prompt and repeating A and B) is replaced by the
-- next one instead of piling up; a command whose D never came (the shell
-- was replaced or killed) ends where the next prompt starts.
blockMark :: Int -> Double -> Int -> ShellMark -> Seq CmdBlock -> Seq CmdBlock
blockMark cap now line mark bs = case mark of
  MarkPrompt -> case newest of
    Just b | isNothing (cbOutput b) -> replace (fresh line)
           | isNothing (cbEnd b) -> push (fresh line) (replace b { cbEnd = Just line, cbEndT = Just now })
    _ -> push (fresh line) bs
  MarkInput col -> case newest of
    Just b | isNothing (cbOutput b) -> replace b { cbInput = Just line, cbInputCol = max 0 col }
    _ -> push (fresh line) { cbInput = Just line, cbInputCol = max 0 col } bs
  MarkExec cmd ok ->
    let run b = b { cbOutput = Just line, cbCmd = fmap (T.copy . T.take 2000) cmd, cbStart = Just now
                  , cbTrusted = ok && isJust cmd }
    in case newest of
         Just b | isNothing (cbOutput b) -> replace (run b)
         _ -> push (run (fresh line)) bs
  MarkDone st -> case newest of
    Just b | isJust (cbOutput b), isNothing (cbEnd b) ->
      replace b { cbEnd = Just (max line (maybe line id (cbOutput b))), cbExit = st, cbEndT = Just now }
    _ -> bs
  where
    newest = Seq.lookup 0 bs
    replace b = Seq.update 0 b bs
    push b s = pushHist cap b s

-- | The command runs (C seen, D not yet).
blockRunning :: CmdBlock -> Bool
blockRunning b = isJust (cbOutput b) && isNothing (cbEnd b)

-- | It finished with a non-zero status.
blockFailed :: CmdBlock -> Bool
blockFailed b = isJust (cbEnd b) && maybe False (/= 0) (cbExit b)

-- | Is the shell waiting at a prompt, by the marks? 'Nothing' when there
-- are no marks to tell (no integration, or not yet).
blockAtPrompt :: Seq CmdBlock -> Maybe Bool
blockAtPrompt bs = case Seq.lookup 0 bs of
  Nothing -> Nothing
  Just b -> Just (not (blockRunning b))

-- | Is the shell waiting at an /empty/ prompt? The newest block is a prompt
-- whose input mark (133;B) came and that ran nothing yet, and the cursor
-- (absolute line, column) is where the input starts with nothing after it
-- on its line (@lineText@: that line's text). Text typed at the prompt
-- (@rm -rf @), a right-hand prompt, a cursor elsewhere: not empty, so
-- nothing is typed after it.
promptEmpty :: Seq CmdBlock -> (Int, Int) -> Text -> Bool
promptEmpty bs (cl, cc) lineText = case Seq.lookup 0 bs of
  Just b | isNothing (cbOutput b), Just il <- cbInput b ->
    il == cl && cc == cbInputCol b && charToCell lineText (T.length lineText) <= cc
  _ -> False

-- | The blocks whose prompt line lies in @[lo, hi]@ (newest first).
blocksInView :: Int -> Int -> Seq CmdBlock -> [CmdBlock]
blocksInView lo hi bs = [ b | b <- foldr (:) [] (Seq.takeWhileL ((>= lo) . cbPrompt) bs), cbPrompt b <= hi ]

-- | The block whose prompt starts on this line.
blockAt :: Int -> Seq CmdBlock -> Maybe CmdBlock
blockAt l bs = listToMaybe (blocksInView l l bs)

-- | The newest block that finished.
lastFinished :: Seq CmdBlock -> Maybe CmdBlock
lastFinished bs = listToMaybe [ b | b <- foldr (:) [] bs, isJust (cbEnd b) ]

-- | "make -j8 · exit 2 · 12.4 s" (or "· running 3.1 s", given the time now).
blockSummary :: Double -> CmdBlock -> Text
blockSummary now b =
  let cmd = maybe "(command)" (\c -> T.take 80 c <> (if cbTrusted b then "" else " (unverified)")) (cbCmd b)
      dur = case (cbStart b, cbEndT b) of
        (Just s, Just e) -> [fmtDuration (e - s)]
        (Just s, Nothing) | now > 0 -> ["running " <> fmtDuration (now - s)]
        _ -> []
      st | blockRunning b = []
         | isNothing (cbOutput b) = ["at the prompt"]
         | otherwise = [maybe "finished" (\n -> "exit " <> T.pack (show n)) (cbExit b)]
  in T.intercalate " \x00b7 " (cmd : st ++ dur)

------------------------------------------------------------------------------
-- The panel's coupling state

-- | What the pointer hovers in the panel's grid: a link candidate, once
-- the driver has said what it is ('Nothing' while the check is out).
data TermHover = TermHover
  { thTid    :: !Int
  , thLine   :: !Int          -- ^ Absolute line.
  , thFrom   :: !Int          -- ^ First cell (grid column).
  , thTo     :: !Int          -- ^ Cell after the last.
  , thTarget :: !(Maybe HoverTarget)
  } deriving (Eq, Show)

data HoverTarget
  = HUrl !Text
  | HFile !FilePath !(Maybe Int) !(Maybe Int)  -- ^ An existing file (canonical path), line, column (1-based).
  | HNone                                      -- ^ Checked: nothing there.
  deriving (Eq, Show)

-- | A @cmedit --wait@ in a terminal waiting for a tab to close.
data CtlWait = CtlWait
  { cwConn :: !Int        -- ^ The driver's connection id.
  , cwKey  :: !WaitKey
  , cwSeen :: !Bool       -- ^ The document has been open (a load may still be on its way before).
  } deriving (Eq, Show)

data WaitKey = WaitPath !FilePath | WaitDoc !Int
  deriving (Eq, Show)

-- | A Filter Selection in flight: what its output may replace, and how to
-- tell that it still can.
data FilterAt = FilterAt
  { faDoc     :: !Int         -- ^ The document's id.
  , faEditSeq :: !Int         -- ^ 'edEditSeq' then.
  , faDocSeq  :: !Int         -- ^ 'edDocSeq' then.
  , faFrom    :: !(Int, Int)  -- ^ The range (line, column) the output replaces.
  , faTo      :: !(Int, Int)
  , faPrint   :: !(Int, Int)  -- ^ 'textPrint' of the text given to the command.
  } deriving (Eq, Show)

-- | A text's length and a hash of its characters: two Ints that tell a
-- changed text from the one a job was started on without keeping it.
textPrint :: Text -> (Int, Int)
textPrint t =
  let !n = T.length t
      !h = T.foldl' (\a c -> (a * 16777619 + fromEnum c) `mod` 2305843009213693951) 1469598103934665603 t
  in (n, h)

-- | The coupling's global state, in 'Cmedit.TermPanel.tpCouple'.
data PanelCouple = PanelCouple
  { pcHover    :: !(Maybe TermHover)
  , pcErrors   :: ![TermErr]        -- ^ The last errors read from output, paths absolute and existing, in output order; at most 'maxTermErrs'.
  , pcErrDiags :: !(M.Map FilePath [Diag])  -- ^ The same by file, as diagnostics ('errDiags'), for the documents' problem lists.
  , pcErrCmd   :: !(Maybe (Int, Maybe Text))  -- ^ The terminal and command they came from (the same command finishing clean clears them).
  , pcWaits    :: ![CtlWait]
  , pcRerun    :: !(Maybe (Int, Text))  -- ^ Rerun on save: the terminal and the command.
  , pcRerunRun :: !Bool             -- ^ A rerun was typed and its result is not in yet.
  , pcFilter   :: !Int              -- ^ Filter-selection generation (a stale result is dropped).
  , pcFilterAt :: !(Maybe FilterAt)   -- ^ The filter running.
  , pcFilterHist :: !(Seq Text)     -- ^ Commands given to Filter Selection, newest first (bounded).
  , pcCtlQueue :: ![(Int, CtlReq)]
    -- ^ Control-socket requests (connection id, request) waiting for the
    -- open before them to settle, oldest first: one load at a time, since a
    -- second open would cancel the first's ('ctlSweep' takes the next once
    -- nothing loads). At most 'maxCtlQueue'; each was acknowledged when queued.
  } deriving (Eq, Show)

emptyCouple :: PanelCouple
emptyCouple = PanelCouple Nothing [] M.empty Nothing [] Nothing False 0 Nothing Seq.empty []

-- | Bound on 'pcCtlQueue' (the driver serves at most 64 connections at once,
-- so this is a backstop).
maxCtlQueue :: Int
maxCtlQueue = 128

-- | Bound on the text the queued requests hold ('ctlReqBytes'): each may
-- carry 'Cmedit.CtlProto.maxCtlText' (16 MiB) and its connection's slot is
-- given back once it is acknowledged, so the count alone would let about
-- 2 GiB wait.
maxCtlQueueBytes :: Int
maxCtlQueueBytes = 64 * 1024 * 1024

-- | What a request holds while it waits: its text (UTF-8 bytes) and path.
ctlReqBytes :: CtlReq -> Int
ctlReqBytes r = case r of
  CtlOpen p _ _ -> length p
  CtlText t x _ -> TF.lengthWord8 t + TF.lengthWord8 x

------------------------------------------------------------------------------
-- Errors in output

-- | One @file:line:col: message@ found in output. Line and column are
-- 0-based (as 'Cmedit.Lint.Diag' has them); the path is as printed
-- (the driver resolves it).
data TermErr = TermErr
  { tePath :: !FilePath
  , teLine :: !Int
  , teCol  :: !Int
  , teSev  :: !Severity
  , teMsg  :: !Text
  } deriving (Eq, Show)

-- | Bound on errors taken from one command's output.
maxTermErrs :: Int
maxTermErrs = 500

-- | Lines of output scanned at most (the last ones).
maxErrScanLines :: Int
maxErrScanLines = 5000

-- | Distinct paths the driver resolves for one scan at most (each is a
-- @stat@ on the event loop's thread); errors in further files are dropped.
maxErrPaths :: Int
maxErrPaths = 100

-- | Errors whose paths the driver resolved (absolute, existing), by file,
-- as diagnostics of the 'LTerminal' source, sorted by position.
errDiags :: [TermErr] -> M.Map FilePath [Diag]
errDiags es = M.map (sortOn (\d -> (dgLine d, dgCol d)))
  (M.fromListWith (flip (++)) [ (tePath e, [toDiag e]) | e <- es ])
  where toDiag e = Diag { dgLine = teLine e, dgCol = teCol e, dgSev = teSev e
                        , dgCode = T.empty, dgMsg = T.copy (teMsg e), dgTool = LTerminal }

-- | "3 errors, 1 warning in 2 files".
errSummary :: [TermErr] -> Text
errSummary es =
  let ne = length [ () | e <- es, teSev e == SevError ]
      nw = length es - ne
      nf = M.size (M.fromList [ (tePath e, ()) | e <- es ])
      plural n w = T.pack (show n) <> " " <> w <> (if n == 1 then "" else "s")
      parts = [ plural ne "error" | ne > 0 ] ++ [ plural nw (if ne > 0 then "warning" else "problem") | nw > 0 ]
  in T.intercalate ", " parts <> " in " <> plural nf "file"

-- | Find compiler, linter and test-runner locations in output: gcc, clang,
-- GHC (also its @(l,c)-(l,c)@ ranges), eslint's unix format, pytest,
-- @path:line: message@ in general, @path(line,col): message@ (tsc,
-- MSVC), rustc's @--> path:l:c@ under its @error[..]: message@ line, and
-- Python tracebacks (@File "x", line N@, with the exception line as the
-- message). A message that is only a severity (GHC puts the text on the
-- next lines) takes the next indented line.
parseErrors :: Text -> [TermErr]
parseErrors txt = map detach (take maxTermErrs (go Nothing (zip [0 :: Int ..] ls)))
  where
    -- a message is a slice of the scanned output (up to 'maxErrScanLines'
    -- lines of it) and is kept in 'pcErrors' long after: copied out, so
    -- the few kept messages never pin the whole scan
    detach e = e { teMsg = T.copy (teMsg e) }
    ls = map (T.filter (/= '\r')) (T.lines txt)
    lineArr = Seq.fromList ls
    go _ [] = []
    go rustMsg ((i, l) : rest)
      | Just m <- rustHead l = go (Just m) rest
      | Just (p, ln, c) <- rustArrow l =
          let (sev, msg) = maybe (SevError, "error") id rustMsg
          in TermErr p ln c sev msg : go Nothing rest
      | Just (p, ln) <- pyFrame l = TermErr p ln 0 SevError (pyMessage i) : go rustMsg rest
      | Just e <- colonForm l = withNext i e : go rustMsg rest
      | Just e <- parenForm l = withNext i e : go rustMsg rest
      | otherwise = go rustMsg rest
    -- GHC and others: "x.hs:3:5: error: [GHC-123]" then the text indented
    withNext i e
      | T.length (T.filter isAlphaNum (stripCode (teMsg e))) <= 7 =
          case [ T.strip n | n <- foldr (:) [] (Seq.take 4 (Seq.drop (i + 1) lineArr))
                           , not (T.null (T.strip n)) ] of
            (n : _) | T.isPrefixOf " " (nextRaw i) || T.isPrefixOf "\t" (nextRaw i) ->
              e { teMsg = T.strip (teMsg e <> " " <> T.dropWhile (`elem` ("\x2022\x00b7* " :: String)) n) }
            _ -> e
      | otherwise = e
    nextRaw i = maybe "" id (Seq.lookup (i + 1) lineArr)
    stripCode m = T.unwords [ w | w <- T.words m, not ("[" `T.isPrefixOf` w) ]
    -- the exception line that ends a Python traceback
    pyMessage i =
      case [ l | l <- foldr (:) [] (Seq.take 60 (Seq.drop (i + 1) lineArr))
               , not (T.null l), not (isSpace (T.head l)), not ("Traceback" `T.isPrefixOf` l) ] of
        (l : _) -> T.take 300 l
        [] -> "traceback"

-- "error[E0425]: cannot find value `x`" / "warning: unused variable"
rustHead :: Text -> Maybe (Severity, Text)
rustHead l
  | "error" `T.isPrefixOf` l, isHead = Just (SevError, T.strip l)
  | "warning" `T.isPrefixOf` l, isHead = Just (SevWarning, T.strip l)
  | otherwise = Nothing
  where isHead = case T.breakOn ":" l of
          (h, r) -> not (T.null r) && T.all (\c -> isAlphaNum c || c `elem` ("[]" :: String)) h

-- "  --> src/main.rs:3:5"
rustArrow :: Text -> Maybe (FilePath, Int, Int)
rustArrow l = do
  r <- T.stripPrefix "--> " (T.stripStart l)
  (p, ln, c) <- locTriple (T.strip r)
  pure (p, ln, c)
  where
    locTriple t = case T.splitOn ":" t of
      [p, a, b] | Just x <- num a, Just y <- num b, validPath p -> Just (T.unpack p, x - 1, y - 1)
      [p, a] | Just x <- num a, validPath p -> Just (T.unpack p, x - 1, 0)
      _ -> Nothing

-- '  File "src/x.py", line 12, in main'
pyFrame :: Text -> Maybe (FilePath, Int)
pyFrame l = do
  r <- T.stripPrefix "File \"" (T.stripStart l)
  let (p, r2) = T.breakOn "\"" r
  r3 <- T.stripPrefix "\", line " r2
  n <- num (T.takeWhile isDigit r3)
  if validPath p && not ("<" `T.isPrefixOf` p) then Just (T.unpack p, n - 1) else Nothing

-- "path:line:col: message", "path:line: message", GHC's
-- "path:(l,c)-(l,c): message"
colonForm :: Text -> Maybe TermErr
colonForm l0 = do
  let l = T.stripStart l0
      (p, r) = T.breakOn ":" l
  if T.null r || not (validPath p) then Nothing else do
    let r1 = T.drop 1 r
    (ln, c, rest) <- case T.uncons r1 of
      Just ('(', _) -> ghcRange r1
      _ -> do
        let (a, r2) = T.span isDigit r1
        x <- num a
        case T.uncons r2 of
          Just (':', r3) ->
            let (b, r4a) = T.span isDigit r3
                -- GHC's column range "5-9"
                r4 = case T.uncons r4a of
                       Just ('-', t) | not (T.null b) -> T.dropWhile isDigit t
                       _ -> r4a
            in case (num b, T.uncons r4) of
                 (Just y, Just (':', r5)) -> Just (x - 1, y - 1, r5)
                 (Nothing, _) | T.null b -> Just (x - 1, 0, r3)
                 _ -> Nothing
          _ -> Nothing
    let msg = T.strip rest
    if T.null msg then Nothing else pure (mkErr (T.unpack p) ln c msg)
  where
    ghcRange t = do
      t1 <- T.stripPrefix "(" t
      let (a, t2) = T.span isDigit t1
      t3 <- T.stripPrefix "," t2
      let (b, t4) = T.span isDigit t3
      x <- num a
      y <- num b
      let t5 = T.dropWhile (/= ':') t4
      t6 <- T.stripPrefix ":" t5
      pure (x - 1, y - 1, t6)

-- "src/a.ts(12,5): error TS2304: Cannot find name"
parenForm :: Text -> Maybe TermErr
parenForm l0 = do
  let l = T.stripStart l0
      (p, r) = T.breakOn "(" l
  if T.null r || not (validPath p) then Nothing else do
    let (inside, r2) = T.breakOn ")" (T.drop 1 r)
    r3 <- T.stripPrefix "):" r2
    (ln, c) <- case T.splitOn "," inside of
      [a, b] -> (,) <$> num a <*> num b
      [a] -> (\x -> (x, 1)) <$> num a
      _ -> Nothing
    let msg = T.strip r3
    if T.null msg then Nothing else pure (mkErr (T.unpack p) (ln - 1) (c - 1) msg)

mkErr :: FilePath -> Int -> Int -> Text -> TermErr
mkErr p ln c msg = TermErr p (max 0 ln) (max 0 c) (sevOf msg) (T.take 300 msg)
  where
    sevOf m = let w = T.toLower (T.take 12 m)
              in if "warning" `T.isPrefixOf` w || "[warning/" `T.isInfixOf` T.toLower m then SevWarning
                 else if any (`T.isPrefixOf` w) ["note", "info", "hint"] then SevInfo
                 else SevError

-- A path as printed by a tool: no spaces, something path-like (a slash or
-- an extension), not a URL scheme or a time of day.
validPath :: Text -> Bool
validPath p =
  not (T.null p) && T.length p <= 1024
    && not (T.any (\c -> isSpace c || c `elem` ("\"'<>|*?" :: String)) p)
    && (T.any (== '/') p || T.any (== '.') (T.drop 1 p))
    && T.any isAlphaNum p
    && not (T.all (\c -> isDigit c || c == '.') p)
    && not ("http" `T.isPrefixOf` T.toLower p && T.isInfixOf "//" p)

num :: Text -> Maybe Int
num t | T.null t || T.length t > 9 || not (T.all isDigit t) = Nothing
      | otherwise = case readMaybe (T.unpack t) of
          Just n | n >= 1 -> Just n
          _ -> Nothing

------------------------------------------------------------------------------
-- Links in output

-- | What a link in output points at.
data LinkTarget
  = LinkUrl !Text                              -- ^ An http(s) URL (or an OSC 8 target that is not a file).
  | LinkPath !FilePath !(Maybe Int) !(Maybe Int) -- ^ A path as printed, and a 1-based line and column.
  deriving (Eq, Show)

-- | What to do with a link once the driver has resolved it.
data LinkAct = LinkHover | LinkOpen
  deriving (Eq, Show)

-- | A link in terminal @lkTid@'s output, for the driver to resolve against
-- the terminal's directory: on a hover it says whether there is a file
-- ('HoverTarget'), on an open it opens it (an existing file through the
-- usual open, so a PDF or a picture lands in its view; a URL in the
-- browser).
data LinkReq = LinkReq
  { lkAct    :: !LinkAct
  , lkTid    :: !Int
  , lkLine   :: !Int        -- ^ Absolute line.
  , lkFrom   :: !Int        -- ^ First cell.
  , lkTo     :: !Int        -- ^ Cell after the last.
  , lkCwd    :: !FilePath
  , lkTarget :: !LinkTarget
  } deriving (Eq, Show)

-- | An OSC 8 hyperlink's target as a link: a @file:@ URL is a path (its
-- host ignored, percent escapes decoded), http(s) a URL; any other scheme
-- is not followed.
linkFromOsc8 :: Text -> Maybe LinkTarget
linkFromOsc8 u
  | Just r <- T.stripPrefix "file://" u =
      let path = pctDecode (T.unpack (T.dropWhile (/= '/') r))
      in if null path || any (\c -> c < ' ' || c == '\DEL' || (c >= '\x80' && c < '\xa0')) path
           then Nothing else Just (LinkPath path Nothing Nothing)
  | any (`T.isPrefixOf` T.toLower u) ["http://", "https://"] = Just (LinkUrl u)
  | otherwise = Nothing
  where
    -- %XX are bytes of the path's UTF-8 (caf%C3%A9 is café), decoded
    -- leniently: a stray byte becomes U+FFFD
    pctDecode = T.unpack . TE.decodeUtf8With TEE.lenientDecode . BS.pack . bytes
    bytes ('%' : a : b : rest) | Just n <- hex2 a b = fromIntegral n : bytes rest
    bytes (c : rest) = BS.unpack (TE.encodeUtf8 (T.singleton c)) ++ bytes rest
    bytes [] = []
    hex2 a b = (\x y -> x * 16 + y) <$> hexv a <*> hexv b
    hexv c | isDigit c = Just (fromEnum c - fromEnum '0')
           | c >= 'a' && c <= 'f' = Just (fromEnum c - fromEnum 'a' + 10)
           | c >= 'A' && c <= 'F' = Just (fromEnum c - fromEnum 'A' + 10)
           | otherwise = Nothing

-- | A link candidate on one line: character offsets (end exclusive).
data LinkCand = LinkCand
  { lcFrom   :: !Int
  , lcTo     :: !Int
  , lcTarget :: !LinkTarget
  } deriving (Eq, Show)

-- | Every link candidate on a line of output: URLs, then path-like words
-- (with an optional @:line[:col]@ or @(line,col)@). Paths are only
-- candidates: the driver keeps one when it names a file that exists.
linkCandidates :: Text -> [LinkCand]
linkCandidates line =
  let urls = [ LinkCand a b (LinkUrl u) | (a, b, u) <- urlSpans line ]
      inUrl i = any (\c -> i >= lcFrom c && i < lcTo c) urls
      words' = tokens 0 (T.unpack line)
      paths = mapMaybe pathCand [ w | w@(i, _) <- words', not (inUrl i) ]
  in urls ++ paths
  where
    tokens _ [] = []
    tokens i s@(c : cs)
      | isSpace c = tokens (i + 1) cs
      | otherwise = let (w, rest) = break isSpace s
                    in (i, w) : tokens (i + length w) rest
    pathCand (i, w) =
      let lead = length (takeWhile (`elem` ("([{<'\"`" :: String)) w)
          w1 = drop lead w
          w2 = reverse (dropWhile (`elem` (".,;:!?)]}>'\"`" :: String)) (reverse w1))
          -- keep a closing parenthesis that belongs to "(line,col)"
          w3 = if parenLoc w1 then takeWhile (/= ')') w1 ++ ")" else w2
          (p, ln, col) = splitLoc w3
      in if null p || length p > 1024 || not (any isAlphaNum p) || "://" `isInfixOfS` p
              || all (\c -> isDigit c || c `elem` (".:-" :: String)) p
           then Nothing
           else Just (LinkCand (i + lead) (i + lead + length w3) (LinkPath p ln col))
    parenLoc w = case break (== '(') w of
      (p, '(' : r) | not (null p) -> case break (== ')') r of
        (inside, ')' : _) -> not (null inside) && all (\c -> isDigit c || c == ',') inside
        _ -> False
      _ -> False
    splitLoc w = case break (== '(') w of
      (p, '(' : r) | parenLoc w ->
        let inside = takeWhile (/= ')') r
            (a, b) = break (== ',') inside
        in (p, readMaybe a, if null b then Nothing else readMaybe (drop 1 b))
      _ -> case splitLineSuffix w of
             Just (p, l, c) -> (p, Just l, c)
             Nothing -> (w, Nothing, Nothing)
    isInfixOfS needle hay = any (needle `isPrefixOf`) (suffixes hay)
    suffixes s = s : case s of { [] -> []; (_ : t) -> suffixes t }

-- | The candidate under a cell column of a line.
linkAtCell :: Text -> Int -> Maybe LinkCand
linkAtCell line col =
  let i = cellToChar line col
  in listToMaybe [ c | c <- linkCandidates line, i >= lcFrom c, i < lcTo c ]

-- | The character a cell column falls on (wide glyphs take two cells, a
-- combining mark none: 'glyphCells', the one rule; a column past the end
-- maps past the end).
cellToChar :: Text -> Int -> Int
cellToChar line col = go 0 0 (T.unpack line)
  where
    go i _ [] = i + 1
    go i c (x : xs)
      | w > 0 && col < c + w = i
      | otherwise = go (i + 1) (c + w) xs
      where w = glyphCells c x

-- | The first cell of a character offset.
charToCell :: Text -> Int -> Int
charToCell line i = T.foldl' (\c x -> c + glyphCells c x) 0 (T.take i line)

-- | Ways to read a path as printed, the likeliest first: as is, and
-- without git's @a/@ and @b/@ prefixes.
pathAlternatives :: FilePath -> [FilePath]
pathAlternatives p = p : [ drop 2 p | any (`isPrefixOf` p) ["a/", "b/"], length p > 2 ]

------------------------------------------------------------------------------
-- The client

-- | One thing a @cmedit@ inside the panel asks the outer editor to open.
data ClientItem
  = CIFile !FilePath !(Maybe Int)   -- ^ A path as given (the client makes it absolute) and a 1-based line.
  | CIStdin                         -- ^ @-@: standard input as a new document.
  deriving (Eq, Show)

data ClientArgs = ClientArgs
  { caWait  :: !Bool
  , caItems :: ![ClientItem]
  } deriving (Eq, Show)

-- | The client's command line: @[--wait] [+N] file[:line[:col]] ... [-]@.
-- 'Nothing' when the arguments ask for anything else (another option,
-- @--nested@, nothing to open): the editor then runs as usual. The
-- @:line@ suffix is split later, by 'splitLineSuffix', only when the whole
-- argument is not itself an existing file.
parseClientArgs :: [String] -> Maybe ClientArgs
parseClientArgs = go False Nothing [] False
  where
    go w _ acc _ [] = if null acc then Nothing else Just (ClientArgs w (reverse acc))
    go w pend acc ended (a : rest)
      | ended = go w Nothing (CIFile a pend : acc) True rest
      | a == "--" = go w pend acc True rest
      | a `elem` ["--wait", "-w"] = go True pend acc False rest
      | a == "-" = go w Nothing (CIStdin : acc) False rest
      | ('+' : n) <- a, Just k <- readMaybe n, k >= (1 :: Int) = go w (Just k) acc False rest
      | "-" `isPrefixOf` a = Nothing
      | otherwise = go w Nothing (CIFile a pend : acc) False rest

-- | @path:line@ or @path:line:col@ → (path, line, column).
splitLineSuffix :: String -> Maybe (FilePath, Int, Maybe Int)
splitLineSuffix s =
  let (a, b) = breakEndColon s
  in case readNum b of
       Just n | not (null a) ->
         let (a2, b2) = breakEndColon a
         in case readNum b2 of
              Just m | not (null a2) -> Just (a2, m, Just n)
              _ -> Just (a, n, Nothing)
       _ -> Nothing
  where
    breakEndColon x = case break (== ':') (reverse x) of
      (r, ':' : l) -> (reverse l, reverse r)
      _ -> ("", x)
    readNum t | not (null t), all isDigit t, length t <= 9 = case readMaybe t of
                  Just n | n >= 1 -> Just n
                  _ -> Nothing
              | otherwise = Nothing

-- | The value for @EDITOR@ / @VISUAL@: this binary with @--wait@, quoted
-- for @sh@ when the path needs it (git, crontab and most tools run the
-- editor through the shell).
editorCommand :: FilePath -> String
editorCommand exe = quote exe ++ " --wait"
  where
    quote p | all safe p, not (null p) = p
            | otherwise = "'" ++ concatMap (\c -> if c == '\'' then "'\\''" else [c]) p ++ "'"
    safe c = isAlphaNum c || c `elem` ("/._-+,@%=" :: String)

------------------------------------------------------------------------------
-- Tabular text

-- | The field separator of text that looks like a table: at least two
-- non-empty lines among the first 50, each with the same number (two or
-- more) of fields, tabs before commas. Quoted commas do not count.
sniffDelim :: Text -> Maybe Char
sniffDelim txt =
  let ls = take 50 (filter (not . T.null . T.strip) (T.lines (T.take 65536 txt)))
      fieldsBy d l = 1 + countOutside d (T.unpack l)
      same d = case map (fieldsBy d) ls of
        (n : ns) -> n >= 2 && all (== n) ns
        [] -> False
  in if length ls < 2 then Nothing
     else listToMaybe [ d | d <- ['\t', ','], same d ]
  where
    countOutside d = go False (0 :: Int)
      where go _ n [] = n
            go q n (c : cs)
              | c == '"' = go (not q) n cs
              | c == d && not q = go q (n + 1) cs
              | otherwise = go q n cs

-- | A file-name-like title for a document made from output: slashes and
-- control characters replaced, cut to 60 characters, with an extension
-- that picks the view (@.tsv@ / @.csv@ for a table, @.diff@ for a patch,
-- else @.txt@).
docTitle :: Text -> Text -> Text
docTitle title body =
  let clean = T.map (\c -> if c == '/' then '\x2215' else if c < ' ' then ' ' else c) (T.strip title)
      base = if T.null clean then "output" else T.take 60 clean
      ext = case sniffDelim body of
        Just '\t' -> ".tsv"
        Just _ -> ".csv"
        Nothing | any (`T.isPrefixOf` body) ["diff --git ", "--- ", "Index: "] -> ".diff"
                | otherwise -> ".txt"
      lower = T.map toLower base
  in if any (`T.isSuffixOf` lower) [".txt", ".csv", ".tsv", ".diff"] then base else base <> ext

-- | The title for text piped to @cmedit -@: the command line that ran, the
-- pipe into cmedit cut off (@git log | cmedit -@ is "git log"); "stdin"
-- when that is not known.
pipeTitle :: Maybe Text -> Text
pipeTitle mcmd =
  let front = maybe T.empty (T.strip . beforePipe) mcmd
  in if T.null front then "stdin" else T.take 60 front
  where
    -- everything before the last "| cmedit ..." (or the whole line)
    beforePipe c = case T.breakOnAll "|" c of
      [] -> c
      ps -> let (a, b) = last ps
            in if "cmedit" `T.isPrefixOf` T.stripStart (T.drop 1 b) then a else c
