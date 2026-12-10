{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case -funfolding-use-threshold=20 #-}
-- | The terminal panel's coupling to the editor (plan 0046 §6, phase H2),
-- in the hub between "Cmedit.EditorTerm" (the panel itself) and
-- "Cmedit.Editor": what a finished command means for the documents, the
-- control socket's requests (a @cmedit@ started in a terminal opens its
-- files here, @cmedit --wait@ until their tabs close, @cmd | cmedit -@
-- its standard input), errors read from output into the problem list,
-- text from a document to a terminal or through a command, Rerun on Save,
-- and output opened as a document.
--
-- Pure like the rest of the hub; the driver answers 'EffCtlReply',
-- 'EffTermLink', 'EffTermErrors' and 'EffFilter' and calls back
-- 'termErrorsResolved', 'filterDone' and ('Cmedit.EditorTerm')
-- 'termLinkResolved'.
--
-- The control socket can only open a path or show text, and a document
-- opened through it is an ordinary one (plan §9): nothing a client sends
-- runs anything.
module Cmedit.EditorCouple where

import qualified Data.ByteString as BS
import Data.Containers.ListUtils (nubOrd)
import Data.Foldable (toList)
import Data.List (nub, sortOn)
import qualified Data.Map.Strict as M
import Data.Maybe (fromMaybe, isJust, isNothing, listToMaybe)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T
import System.FilePath (dropExtension, takeExtension, takeFileName)

import Cmedit.CtlProto (CtlReq(..), CtlResp(..))
import Cmedit.Dialog
import Cmedit.History (pushHist)
import Cmedit.Lint (Diag(..), LinterId(..))
import Cmedit.Menu (MenuAction(..), MenuEntry(..))
import Cmedit.TermCouple
import Cmedit.TermPanel
import Cmedit.TermStats (fmtDuration)
import Cmedit.TermTypes
import Cmedit.TextBuffer
import Cmedit.Types
import Cmedit.VtKeys (encodePaste)
import Cmedit.VtScreen
import Cmedit.Width (colToDisplay, strCells, takeCells)

import Cmedit.EditorState
import Cmedit.EditorEdit
import Cmedit.EditorDoc
import Cmedit.EditorTerm

------------------------------------------------------------------------------
-- Small helpers

setCouple :: (PanelCouple -> PanelCouple) -> Editor -> Editor
setCouple f = modifyPanel (\p -> p { tpCouple = f (tpCouple p) })

couple :: Editor -> PanelCouple
couple = tpCouple . edTerm

-- | The active terminal first, then the others.
termsActiveFirst :: Editor -> [Terminal]
termsActiveFirst ed =
  let tp = edTerm ed
      act = activeTerm tp
  in maybe [] pure act ++ [ t | t <- toList (tpTerms tp), Just (tmId t) /= fmap tmId act ]

-- | The command line running now (by the marks), in the active terminal
-- first: who a @cmedit@ client most likely came from.
runningCmd :: Editor -> Maybe Text
runningCmd ed = listToMaybe
  [ c | t <- termsActiveFirst ed, Just b <- [Seq.lookup 0 (tmBlocks t)], blockRunning b, Just c <- [cbCmd b] ]

-- | The text of a block's output, its last 'maxErrScanLines' lines at most
-- (what is still in the scrollback).
blockOutput :: Terminal -> CmdBlock -> Maybe Text
blockOutput t b = case (cbOutput b, cbEnd b) of
  (Just o, Just e) | e > o ->
    let scr = tmScreen t
        start = maximum [o, e - maxErrScanLines, vtFirstAbs scr]
    in if start >= e then Nothing else Just (vtTextRange scr (start, 0) (e, 0))
  _ -> Nothing

-- | Open a file a link in output named (the driver found it), at its
-- 1-based line and column, recorded in the navigation history.
openLinkedFile :: FilePath -> Maybe Int -> Maybe Int -> Editor -> (Editor, [Effect])
openLinkedFile p ml mc = openMatch p (maybe 0 (subtract 1) ml) (maybe 0 (subtract 1) mc) 0

-- | A command's name for the status line.
cmdName :: Maybe Text -> Text
cmdName = maybe "The command" (T.take 60)

------------------------------------------------------------------------------
-- Output, and what a finished command means

-- | Output for terminal @tid@ at monotonic time @now@ ('termOutputEv'),
-- then whatever the command blocks that finished in it mean for the editor.
termOutputAt :: Double -> Int -> BS.ByteString -> Editor -> (Editor, [Effect])
termOutputAt now tid bytes ed0 =
  let (ed1, effs, marks) = termOutputEv now tid bytes ed0
      step (ed, acc) (m, b) = case m of
        MarkDone _ | isJust (cbEnd b) -> let (e, fs) = blockFinished tid b ed in (e, acc ++ fs)
        _ -> (ed, acc)
      (ed2, effs2) = foldl step (ed1, []) marks
      -- Follow Terminal Folder (plan 0049, section 3): a cd in the terminal
      -- showing in the panel takes the folder view in front with it. Only
      -- this direction: the folder view never types into the shell.
      cwdOf e = fmap (\t -> (tmId t, tmCwdHost t, tmCwd t, tmCwdOsc t)) (activeTerm (edTerm e))
      (ed3, effs3) = case (cwdOf ed0, cwdOf ed2) of
        (before, now@(Just (i, host, cwd, True))) | i == tid, before /= now -> followTermCwd host cwd ed2
        _ -> (ed2, [])
  in (ed3, effs ++ effs2 ++ effs3)

-- | A command finished in terminal @tid@. Its output is read for
-- @file:line:col@ locations when it failed or they say "error" or
-- "warning" (a @grep -n@ that matched is not a build); found, they
-- replace the problem list (the driver checks the files exist first).
-- The same command finishing clean clears them. A rerun on save reports
-- how it went.
blockFinished :: Int -> CmdBlock -> Editor -> (Editor, [Effect])
blockFinished tid b ed = case termById tid (edTerm ed) of
  Nothing -> noEff ed
  Just t ->
    let errs = maybe [] parseErrors (blockOutput t b)
        failed = maybe False (/= 0) (cbExit b)
        sameCmd = pcErrCmd (couple ed) == Just (tid, cbCmd b) && not (null (pcErrors (couple ed)))
        ed1 = rerunReport tid b ed
    in if not (null errs) && (failed || any loud errs)
         then (ed1, [EffTermErrors False tid (cbCmd b) (tmCwd t) errs])
         else if sameCmd && not failed
           then noEff (setStatus (cmdName (cbCmd b) <> ": no problems now") (clearTermErrors ed1))
           else noEff ed1

------------------------------------------------------------------------------
-- Errors from output → the problem list

-- Does an error's message say it is one? (Out of line: the text search
-- unfolds into kilobytes wherever it is used.)
loud :: TermErr -> Bool
loud e = any (`T.isInfixOf` T.toLower (teMsg e)) ["error", "warning", "exception"]
{-# NOINLINE loud #-}

-- | The driver's answer to 'EffTermErrors': the errors whose files exist,
-- paths absolute. They replace the list (and every document's share of
-- it); none at all leaves the old list alone.
termErrorsResolved :: Int -> Maybe Text -> [TermErr] -> Editor -> Editor
termErrorsResolved tid cmd errs ed
  | null errs = ed
  | otherwise =
      let ed1 = setCouple (\c -> c { pcErrors = errs, pcErrDiags = errDiags errs, pcErrCmd = Just (tid, cmd) }) ed
      in syncTermDiags (setStatus (cmdName cmd <> ": " <> errSummary errs <> " \x2014 F8 goes to the next") ed1)

-- | The distinct paths an error list names, at most 'maxErrPaths': what
-- the driver looks up for 'EffTermErrors' (a log naming one file a
-- thousand times costs one lookup; one naming ten thousand files, a
-- hundred).
termErrPaths :: [TermErr] -> [FilePath]
termErrPaths = take maxErrPaths . nubOrd . map tePath

-- | The driver's answer to 'EffTermErrors' @manual@: the paths it found
-- (as printed, resolved). Only the errors in those files are kept. None
-- found is said only when the user asked (Errors from Output); an
-- automatic scan after a command that happened to print @x:1:@ lines
-- leaves the status bar alone.
termErrorsFound :: Bool -> Int -> Maybe Text -> [TermErr] -> [(FilePath, FilePath)] -> Editor -> Editor
termErrorsFound manual tid cmd errs found ed =
  let table = M.fromList found
      errs' = [ e { tePath = fp } | e <- errs, Just fp <- [M.lookup (tePath e) table] ]
  in if null errs'
       then (if manual then setStatus "The locations in the output name no file that exists here" ed else ed)
       else termErrorsResolved tid cmd errs' ed

clearTermErrors :: Editor -> Editor
clearTermErrors ed = syncTermDiags (setCouple (\c -> c { pcErrors = [], pcErrDiags = M.empty, pcErrCmd = Nothing }) ed)

-- | The active document's problem list carries exactly its share of the
-- errors read from output (as 'LTerminal' diagnostics beside the
-- linters'). Derived after every batch, so a document opened, switched to
-- or reloaded later gets its share too; cheap when there are none.
syncTermDiags :: Editor -> Editor
syncTermDiags ed =
  let want = maybe [] (\p -> M.findWithDefault [] p (pcErrDiags (couple ed))) (edPath ed)
      isTerm d = dgTool d == LTerminal
      have = filter isTerm (edDiags ed)
  in if want == have then ed
     else ed { edDiags = sortOn (\d -> (dgLine d, dgCol d)) (filter (not . isTerm) (edDiags ed) ++ want) }

-- | Terminal ▸ Errors from Output: read the terminal's selection, else the
-- last command's output, else the end of the scrollback, for locations
-- (all of them: the user asked). None clears the list.
errorsFromOutput :: Editor -> (Editor, [Effect])
errorsFromOutput ed = case activeTerm (edTerm ed) of
  Nothing -> noEff (setStatus "No terminal" ed)
  Just t ->
    let scr = tmScreen t
        fromSel = tmSel t >>= selText scr
        lastB = lastFinished (tmBlocks t)
        fromBlock = lastB >>= blockOutput t
        tailText = let e = vtFirstAbs scr + vtLineCount scr
                       s = max (vtFirstAbs scr) (e - maxErrScanLines)
                   in vtTextRange scr (s, 0) (e, 0)
        (txt, cmd) = case (fromSel, fromBlock) of
          (Just s, _) -> (s, Nothing)
          (_, Just o) -> (o, lastB >>= cbCmd)
          _ -> (tailText, Nothing)
        errs = parseErrors txt
    in if null errs
         then noEff (setStatus "No file:line locations in the output" (clearTermErrors ed))
         else (setStatus "Reading the locations\x2026" ed, [EffTermErrors True (tmId t) cmd (tmCwd t) errs])

-- | F8 / Shift+F8 (Find ▸ Next / Previous Problem). Within the active
-- document it goes through its problems (the linters' and the output's)
-- as before; past its last one, with errors read from output in other
-- files, it opens the next such file (in the order the output listed
-- them) at its first problem, so a build's errors are walked file by file.
problemJump :: Int -> Editor -> (Editor, [Effect])
problemJump dir ed
  | M.null byFile || inFile = noEff (if dir > 0 then jumpNextDiag ed else jumpPrevDiag ed)
  | otherwise = case nextFile of
      Just p | Just (d : _) <- fmap (if dir > 0 then id else reverse) (M.lookup p byFile) ->
        let k = length (takeWhile (/= (p, dgLine d, dgCol d)) order) + 1
            (ed1, effs) = openMatch p (dgLine d) (dgCol d) 0 ed
        in (setStatus (T.pack ("Problem " ++ show k ++ " of " ++ show (length order) ++ " (" ++ takeFileName p ++ "): ")
                       <> dgMsg d) ed1, effs)
      _ -> noEff (if dir > 0 then jumpNextDiag ed else jumpPrevDiag ed)
  where
    byFile = pcErrDiags (couple ed)
    files = nub (map tePath (pcErrors (couple ed)))
    order = [ (p, dgLine d, dgCol d) | p <- files, d <- M.findWithDefault [] p byFile ]
    Pos cl cc = edCursor ed
    -- a problem of this document's own lies ahead in this direction
    inFile = not (null [ () | d <- edDiags ed
                            , if dir > 0 then (dgLine d, dgCol d) > (cl, cc) else (dgLine d, dgCol d) < (cl, cc) ])
    nextFile = case edPath ed of
      Just p | Just i <- lookup p (zip files [0 :: Int ..]) ->
        let n = length files
            j = (i + (if dir > 0 then 1 else -1)) `mod` n
        in if n <= 1 && isJust (M.lookup p byFile) && not (null (edDiags ed)) then Nothing else Just (files !! j)
      _ -> listToMaybe (if dir > 0 then files else reverse files)

-- | 'jumpNextDiag' backwards: the problem before the cursor, wrapping to
-- the last.
jumpPrevDiag :: Editor -> Editor
jumpPrevDiag ed = case edDiags ed of
  [] -> setStatus "No problems" ed
  ds ->
    let Pos cl cc = edCursor ed
        before = [ d | d <- ds, (dgLine d, dgCol d) < (cl, cc) ]
        target = if null before then last ds else last before
        k = length (takeWhile (/= target) ds) + 1
        tl = min (max 0 (dgLine target)) (max 0 (lineCount (edBuffer ed) - 1))
        line = getLine' tl (edBuffer ed)
        tc = min (max 0 (dgCol target)) (T.length line)
        pos = Pos tl tc
        ed1 = pushNavIfFar (edPath ed) pos ed
        codeS = if T.null (dgCode target) then "" else dgCode target <> " "
    in ensureVisible ed1
         { edCursor = pos, edSelAnchor = Nothing
         , edDesiredCol = colToDisplay (tabWidthOf ed) tc line
         , edStatus = T.pack ("Problem " ++ show k ++ " of " ++ show (length ds) ++ ": ") <> codeS <> dgMsg target }

-- | Is there a problem to go to (the menu's Next / Previous Problem)?
termProblemsAvailable :: Editor -> Bool
termProblemsAvailable ed = not (M.null (pcErrDiags (couple ed)))

------------------------------------------------------------------------------
-- The control socket

-- | A request from control-socket connection @cid@ (a @cmedit@ started in
-- a terminal). A path opens as any file does (an open one is switched
-- to), at the line asked; text opens as a read-only document named after
-- the command that piped it ('openTextDoc'). Either is acknowledged at
-- once; a waiting client's connection stays open until the tab closes
-- ('ctlSweep').
--
-- One open at a time: while a load runs (or requests wait before this
-- one) the request is queued ('pcCtlQueue') and 'coupleSyncWith' takes it
-- once nothing loads, because a second open would cancel the first's load
-- (@cmedit a.pdf b.pdf@ would never show a.pdf). @dismiss@ closes what is
-- over the document first (a dialog, a menu, a popup), as Esc would: the
-- hub passes its own ('Cmedit.Editor.ctlRequest').
ctlRequestWith :: (Editor -> Editor) -> Int -> CtlReq -> Editor -> (Editor, [Effect])
ctlRequestWith dismiss cid req ed
  | ctlBusy ed =
      if length (pcCtlQueue (couple ed)) >= maxCtlQueue
           || sum (map (ctlReqBytes . snd) (pcCtlQueue (couple ed))) + ctlReqBytes req > maxCtlQueueBytes
        then (ed, [EffCtlReply cid (CtlErr "the editor is busy with other requests") True])
        else ( setCouple (\c -> c { pcCtlQueue = pcCtlQueue c ++ [(cid, req)] }) ed
             , [EffCtlReply cid CtlOk (not (ctlWaits req))] )
  | otherwise =
      let (ed1, effs) = ctlApply dismiss cid req ed
      in (ed1, effs ++ [EffCtlReply cid CtlOk (not (ctlWaits req))])

-- | Must a request wait its turn: a load is running, a picture is being
-- written (the document it encodes must stay the active one: 'edImageBusy'
-- holds the keys for the same reason), or others are queued?
ctlBusy :: Editor -> Bool
ctlBusy ed = docHeld ed || not (null (pcCtlQueue (couple ed)))

-- | The active document must not change now: a load or a picture write is
-- in flight.
docHeld :: Editor -> Bool
docHeld ed = isJust (edLoading ed) || isJust (edImageBusy ed)

ctlWaits :: CtlReq -> Bool
ctlWaits r = case r of
  CtlOpen _ _ w -> w
  CtlText _ _ w -> w

-- | Carry out a request (already acknowledged, or acknowledged by the
-- caller after this).
ctlApply :: (Editor -> Editor) -> Int -> CtlReq -> Editor -> (Editor, [Effect])
ctlApply dismiss cid req ed0 =
  let ed = dismiss ed0
      (edR, effsR) = case req of
        CtlOpen path ml wait ->
          let (ed1, effs) = case ml of
                Just l -> openMatch path (max 0 (l - 1)) 0 0 ed
                Nothing -> case findOpenIndex path ed of
                  Just k -> noEff (switchToFile k (pushNavIfFar (Just path) origin ed))
                  Nothing -> (pushNavIfFar (Just path) origin ed, [EffOpen path])
          in (addWait wait (WaitPath path) (setFocusE FEdit ed1), effs)
        CtlText title txt wait ->
          let ttl = if T.null (T.strip title) then pipeTitle (runningCmd ed) else title
              ed1 = openTextDoc ttl txt ed
          in (addWait wait (WaitDoc (edDocId ed1)) ed1, [])
      (edF, effsF) = syncTermFocusReport (syncTermFocus edR)
  in (edF, effsF ++ effsR)
  where
    addWait w k e | w = setCouple (\x -> x { pcWaits = pcWaits x ++ [CtlWait cid k False] }) e
                  | otherwise = e

-- | The next queued request, once nothing loads ('Nothing': none to take).
ctlTakeQueued :: (Editor -> Editor) -> Editor -> Maybe (Editor, [Effect])
ctlTakeQueued dismiss ed
  | docHeld ed = Nothing
  | otherwise = case pcCtlQueue (couple ed) of
      [] -> Nothing
      ((cid, req) : rest) -> Just (ctlApply dismiss cid req (setCouple (\c -> c { pcCtlQueue = rest }) ed))

-- | Requests are queued and nothing loads: 'coupleSyncWith' has one to take.
ctlQueued :: Editor -> Bool
ctlQueued ed = not (null (pcCtlQueue (couple ed))) && not (docHeld ed)

-- | Derived after every batch: a waiting client whose tab has closed is
-- told so ('CtlClosed') and the keys go back to the panel it typed in;
-- one whose file never opened (the load failed) is told that. Nothing to
-- do, and nothing walked, when no client waits.
ctlSweep :: Editor -> (Editor, [Effect])
ctlSweep ed = case pcWaits (couple ed) of
  [] -> noEff ed
  ws ->
    let open k = case k of
          WaitPath p -> isJust (findOpenIndex p ed)
          WaitDoc n -> edDocId ed == n || any ((== n) . docDocId) (edBefore ed ++ edAfter ed)
        step w (keep, effs, closed, seen)
          | open (cwKey w) = (w { cwSeen = True } : keep, effs, closed, seen || not (cwSeen w))
          | cwSeen w = (keep, EffCtlReply (cwConn w) CtlClosed True : effs, True, seen)
          | isJust (edLoading ed) = (w : keep, effs, closed, seen)
          | otherwise = (keep, EffCtlReply (cwConn w) (CtlErr (failMsg (cwKey w))) True : effs, closed, seen)
        (kept, replies, anyClosed, newlySeen) = foldr step ([], [], False, False) ws
        ed1 = setCouple (\c -> c { pcWaits = kept }) ed
        who = maybe "the terminal" (\c -> "\x201c" <> T.take 40 c <> "\x201d") (runningCmd ed)
        ed2 | newlySeen = setStatus (who <> " is waiting \x2014 close this tab (Ctrl+W) when you are done") ed1
            | anyClosed, null kept, edFocus ed1 == FEdit, termShowing ed1 =
                setStatus "Handed back to the terminal" (focusOnly ed1)
            | otherwise = ed1
    in (ed2, replies)
  where
    failMsg k = case k of
      WaitPath p -> T.pack ("could not open " ++ p)
      WaitDoc _ -> "could not show the text"

-- | Everything derived after a batch: the clients' tabs, the next queued
-- request once nothing loads (its effects run after this, so the sweep
-- comes first: a wait just added must not be judged before its open has
-- run), the problem list. The driver calls it again while 'ctlQueued' says
-- an open settled at once and more wait.
coupleSyncWith :: (Editor -> Editor) -> Editor -> (Editor, [Effect])
coupleSyncWith dismiss ed =
  let (ed1, effs1) = ctlSweep ed
      (ed1', effsQ) = fromMaybe (ed1, []) (ctlTakeQueued dismiss ed1)
      (ed2, effsF) = syncTermFocusReport (syncTermFocus (syncTermDiags ed1'))
  in (ed2, effsF ++ effs1 ++ effsQ)

------------------------------------------------------------------------------
-- Output as a document

-- | Open text as a new read-only document named @title@ (a file-like name
-- with an extension that picks the view: a table opens in the table
-- view, a patch with the diff colours), at a @cmedit://@ pseudo-path like
-- the manual's, so it is never saved over anything: Save As writes a copy.
openTextDoc :: Text -> Text -> Editor -> Editor
openTextDoc title body ed0 =
  let name = T.unpack (docTitle title body)
      path = freshPseudo name
      ed1 = freshDocId (if isPristine ed0 then ed0 else pushActive ed0)
      buf = fromText (T.copy body)
      lines' = lineCount buf
      status = T.pack (name ++ " \x2014 " ++ show lines' ++ " line" ++ (if lines' == 1 then "" else "s")
                       ++ ", read-only; Save As (Ctrl+Shift+S) keeps a copy")
      ed2 = installPseudoDoc path True buf status ed1
  in if isCsvPath path then enterCsv ed2 else ed2
  where
    freshPseudo n =
      let cands = ("cmedit://" ++ n)
                  : [ "cmedit://" ++ dropExtension n ++ " (" ++ show k ++ ")" ++ takeExtension n | k <- [2 :: Int .. 99] ]
      in fromMaybe (last cands) (listToMaybe [ c | c <- cands, isNothing (findOpenIndex c ed0) ])

-- | Terminal ▸ Open Output as Document: the terminal's selection, else
-- the last command's output, else the whole scrollback.
openOutput :: Editor -> Editor
openOutput ed = case activeTerm (edTerm ed) of
  Nothing -> setStatus "No terminal" ed
  Just t ->
    let scr = tmScreen t
        lastB = lastFinished (tmBlocks t)
    in case (tmSel t >>= selText scr, lastB >>= \b -> (,) b <$> blockOutput t b) of
         (Just s, _) -> openTextDoc (termName t <> " selection") s ed
         (_, Just (b, o)) -> openTextDoc (fromMaybe "output" (cbCmd b)) o ed
         _ -> openScrollback ed

-- | Terminal ▸ Open Scrollback as Document: everything the terminal still
-- holds, so find, regex and selection work on it.
openScrollback :: Editor -> Editor
openScrollback ed = case activeTerm (edTerm ed) of
  Nothing -> setStatus "No terminal" ed
  Just t -> openTextDoc (termName t <> " scrollback") (vtAllText (tmScreen t)) ed

termName :: Terminal -> Text
termName t = "terminal " <> T.pack (show (tmId t))

------------------------------------------------------------------------------
-- From the document to a terminal

-- | Terminal ▸ Send Selection: the selection (or the cursor's line, and
-- the cursor moves to the next, so a script can be stepped through a
-- REPL) is typed into the active terminal followed by Enter, as a
-- bracketed paste where the program asked for that. The panel shows (a
-- terminal starts if there is none); the keys stay in the document.
sendSelection :: Editor -> (Editor, [Effect])
sendSelection ed0
  | not (bufferShowing ed0) = noEff (setStatus "Send Selection works on a text document" ed0)
  | otherwise =
      let (txt, ed1) = case getSelection ed0 of
            Just (a, b) -> (textInRange a b (edBuffer ed0), ed0)
            Nothing ->
              let Pos l _ = edCursor ed0
                  next = Pos (min (lineCount (edBuffer ed0) - 1) (l + 1)) 0
              in (getLine' l (edBuffer ed0), ed0 { edCursor = next, edSelAnchor = Nothing, edDesiredCol = 0 })
          body = T.dropWhileEnd (== '\n') (typeable "\n\t" txt)
          focusBack e = setFocusE (docFocus e) e
      in case activeTerm (edTerm ed1) of
           Just t | termAlive t ->
             let bs = encodePaste (vtModes (tmScreen t)) body <> "\r"
                 (ed2, effs) = sendBytes (tmId t) bs ed1
                 ed3 = if tpVisible (edTerm ed2) then ed2 else relayout (modifyPanel (\p -> p { tpVisible = True }) ed2)
             in (setStatus (sentNote body) (ensureVisible ed3), effs)
           _ ->
             -- start one; the shell reads what was typed once it is ready
             let (ed2, effs) = newTerminal ed1
                 tid = maybe (-1) tmId (activeTerm (edTerm ed2))
                 bs = encodePaste defaultVtModes body <> "\r"
             in (setStatus (sentNote body) (ensureVisible (focusBack ed2)), effs ++ [EffTermWrite tid bs | tid >= 0])
  where
    sentNote b = let n = length (T.lines b) in T.pack ("Sent " ++ show n ++ " line" ++ (if n == 1 then "" else "s") ++ " to the terminal")

-- | Edit ▸ Filter Selection Through Command: ask for the command.
openFilterDialog :: Editor -> Editor
openFilterDialog ed
  | not (bufferShowing ed) || edReadOnly ed = setStatus "Filter works on an editable text document" ed
  | otherwise =
      let lastCmd = fromMaybe "" (Seq.lookup 0 (pcFilterHist (couple ed)))
      in openDialog (mkFilterCmd lastCmd (if hasSelection ed then "selection" else "whole document")) ed

-- | The dialog's Run: the selection (else the whole document) goes to the
-- command, which the driver runs with the system shell in the document's
-- directory; 'filterDone' puts the output in its place.
filterRun :: Text -> Editor -> (Editor, [Effect])
filterRun cmd0 ed0
  | T.null cmd = noEff ed
  | otherwise =
      let buf = edBuffer ed
          sel = getSelection ed
          (a, b) = fromMaybe (origin, docEnd buf) sel
          -- the whole document goes as the file would be read, its final
          -- newline included (the output's is dropped again on the way back)
          input = textInRange a b buf <> (if isNothing sel && edFinalNewline ed then "\n" else "")
          gen = pcFilter (couple ed) + 1
          ed1 = setCouple (\c -> c { pcFilter = gen, pcFilterHist = pushHist 20 (T.copy cmd) (Seq.filter (/= cmd) (pcFilterHist c))
                                   , pcFilterAt = Just (FilterAt (edDocId ed) (edEditSeq ed) (edDocSeq ed) (posLine a, posCol a) (posLine b, posCol b)
                                                               (textPrint (textInRange a b buf))) }) ed
      in ( setStatus ("Running " <> T.take 60 cmd <> "\x2026") ed1
         , [EffFilter gen (T.unpack cmd) input (termStartDir ed)] )
  where
    cmd = T.strip cmd0
    ed = closeDialog ed0

-- | The driver's answer to 'EffFilter': the command's output (or why it
-- failed: its status and first line of errors). Applied as one undoable
-- edit, selected, when the document is the one asked about and has not
-- changed since; otherwise dropped with a note.
filterDone :: Int -> Either Text Text -> Editor -> Editor
filterDone gen res ed = case pcFilterAt (couple ed) of
  Just (FilterAt docId seq' dseq (al, ac) (bl, bc) fp) | gen == pcFilter (couple ed) ->
    let ed1 = setCouple (\c -> c { pcFilterAt = Nothing }) ed
    in case res of
         Left why -> setStatus why ed1
         Right out
           | edDocId ed1 /= docId || edEditSeq ed1 /= seq' || edDocSeq ed1 /= dseq ->
               setStatus "The document changed while the command ran \x2014 nothing was replaced" ed1
           -- a view over the buffer (the table view) would be rewritten
           -- behind its back
           | not (bufferShowing ed1) ->
               setStatus "The text is not showing any more \x2014 nothing was replaced" ed1
           | edReadOnly ed1 -> setStatus "File is read-only" ed1
           -- the counters do not see every way a buffer is replaced (a
           -- table round trip, Alt+T twice with a cell edited between,
           -- rebuilds it from the table): the text the command was given
           -- must still be what the range holds
           | clampPos (Pos al ac) (edBuffer ed1) /= Pos al ac || clampPos (Pos bl bc) (edBuffer ed1) /= Pos bl bc
               || textPrint (textInRange (Pos al ac) (Pos bl bc) (edBuffer ed1)) /= fp ->
               setStatus "The document changed while the command ran \x2014 nothing was replaced" ed1
           | otherwise ->
               let a = Pos al ac
                   b = Pos bl bc
                   old = textInRange a b (edBuffer ed1)
                   -- a selection without a final newline keeps none
                   out' = if not (T.isSuffixOf "\n" old) && T.isSuffixOf "\n" out then T.dropEnd 1 out else out
                   ed2 = removeSelection (beginEdit EKOther ed1 { edSelAnchor = Just a, edCursor = b })
                   ed3 = insertRaw (T.copy out') ed2
                   ed4 = setDesired (afterEdit ed3)
                   n = length (T.lines out')
               in ed4 { edSelAnchor = Just a
                      , edStatus = T.pack ("Replaced with " ++ show n ++ " line" ++ (if n == 1 then "" else "s") ++ " of output") }
  _ -> ed

------------------------------------------------------------------------------
-- Rerun on Save

-- | Terminal ▸ Rerun on Save: on, the active terminal's last command
-- (by the marks) is typed again after every save, when its shell waits at
-- an empty prompt; off again with the same entry. Only a command line the
-- shell integration reported (authenticated by the terminal's nonce,
-- 'cbTrusted') is taken: any program's output can claim a command. The
-- status line shows the whole line it will type (cut to the bar with an
-- ellipsis), not a prefix.
toggleRerun :: Editor -> Editor
toggleRerun ed = case pcRerun (couple ed) of
  Just _ -> setStatus "Rerun on Save is off" (setCouple (\c -> c { pcRerun = Nothing, pcRerunRun = False }) ed)
  Nothing -> case activeTerm (edTerm ed) of
    Just t | Just b <- lastFinished (tmBlocks t), Just cmd0 <- cbCmd b, not (T.null (T.strip cmd0)) ->
      let cmd = typeable "" cmd0
          room = max 20 (loCols (computeLayout ed) - 40)
      in if not (cbTrusted b)
           then setStatus "Rerun on Save: the last command line was not reported by cmedit's shell integration" ed
           else setStatus ("Rerun on Save: \x201c" <> cutCells room cmd <> "\x201d runs again after every save")
                  (setCouple (\c -> c { pcRerun = Just (tmId t, T.copy cmd) }) ed)
    _ -> setStatus "Rerun on Save needs a command that has finished in this terminal (with shell integration)" ed

-- | At most @n@ cells of @t@, an ellipsis marking a cut.
cutCells :: Int -> Text -> Text
cutCells n t =
  let s = T.unpack t
  in if strCells s <= n then t else T.pack (takeCells (max 0 (n - 1)) s) <> "\x2026"

-- | After a save: type the command again where it ran, if that shell is
-- waiting at an empty prompt (never over a running command, never after
-- text typed at the prompt).
rerunOnSave :: Editor -> (Editor, [Effect])
rerunOnSave ed = case pcRerun (couple ed) of
  Nothing -> noEff ed
  Just (tid, cmd) -> case termById tid (edTerm ed) of
    Just t | termAlive t -> case blockAtPrompt (tmBlocks t) of
      Just True
        | termPromptEmpty t ->
            let line = typeable "" cmd
            in ( setStatus ("Rerunning " <> cutCells 60 line)
                   (setCouple (\c -> c { pcRerunRun = True }) (modifyPanel (mapTermId tid snapLive) ed))
               , [EffTermWrite tid (encodePaste defaultVtModes line <> "\r")] )
        | otherwise -> noEff (setStatus "Rerun skipped: the prompt has input" ed)
      _ -> noEff (setStatus (cutCells 60 cmd <> " is still running \x2014 not run again") ed)
    _ -> noEff (setStatus "Rerun on Save is off: its terminal has closed"
                  (setCouple (\c -> c { pcRerun = Nothing, pcRerunRun = False }) ed))

-- | A command finished: if it was a rerun, say how it went.
rerunReport :: Int -> CmdBlock -> Editor -> Editor
rerunReport tid b ed = case pcRerun (couple ed) of
  Just (rt, _) | rt == tid, pcRerunRun (couple ed) ->
    let dur = case (cbStart b, cbEndT b) of
          (Just s, Just e) -> " (" <> fmtDuration (e - s) <> ")"
          _ -> ""
        name = cmdName (cbCmd b)
        msg = case cbExit b of
          Just 0 -> "\x2713 " <> name <> " passed" <> dur
          Just n -> "\x2717 " <> name <> " failed, exit " <> T.pack (show n) <> dur
          Nothing -> name <> " finished" <> dur
    in setStatus msg (setCouple (\c -> c { pcRerunRun = False }) ed)
  _ -> ed

------------------------------------------------------------------------------
-- The menu

-- | The coupling's menu actions.
coupleAction :: MenuAction -> Editor -> (Editor, [Effect])
coupleAction a ed = case a of
  MATermSendSelection  -> sendSelection ed
  MATermOpenOutput     -> noEff (openOutput ed)
  MATermOpenScrollback -> noEff (openScrollback ed)
  MATermErrors         -> errorsFromOutput ed
  MATermRerun          -> noEff (toggleRerun ed)
  MAFilterSelection    -> noEff (openFilterDialog ed)
  _ -> noEff ed

-- | Labels that say the state: Rerun on Save on or off, Open Output when
-- it would open the selection.
coupleRelabel :: Editor -> MenuEntry -> MenuEntry
coupleRelabel ed e = case e of
  MEItem _ acc MATermRerun ->
    MEItem (if isJust (pcRerun (couple ed)) then "&Rerun on Save: on" else "&Rerun on Save: off") acc MATermRerun
  MEItem _ acc MATermOpenOutput | maybe False (isJust . tmSel) (activeTerm (edTerm ed)) ->
    MEItem "&Open Selection as Document" acc MATermOpenOutput
  _ -> e
