{-# LANGUAGE OverloadedStrings #-}
-- | Tests for moving and copying files between folders (plan 0050, section
-- 1): the pure rules ("Cmedit.FileOps": the clipboard, where a paste may go,
-- clash plans and answers, free names, the report, the drag state machine),
-- the hub (Cut / Copy / Paste keys and menus in the folder view and the
-- explorer, the clash dialog, the run's progress and result, drag and drop
-- with its hit-testing), the pictures' keys, and the IO ("Cmedit.FileCopy")
-- on a scratch tree under ~/.cache/cmedit-work.
--
-- Spec.hs calls 'fileOpsSpec' with its own @check@.
module FileOpsSpec (fileOpsSpec) where

import qualified Data.ByteString as BS
import qualified Data.ByteString.Builder as B
import qualified Data.ByteString.Lazy as BL
import Data.IORef
import Data.List (isInfixOf, sort)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust, isNothing)
import qualified Data.Sequence as Seq
import qualified Data.Set as S
import qualified Data.Text as T

import Control.Concurrent (forkIO, killThread)
import Control.Concurrent.MVar (MVar, newEmptyMVar, putMVar, takeMVar, tryPutMVar)
import Control.Exception (IOException, SomeException, finally, try)
import Control.Monad (forM_, when)
import System.Directory
import System.FilePath ((</>), takeFileName)
import System.IO.Error (mkIOError, isAlreadyExistsError, isDoesNotExistError)
import GHC.IO.Exception (IOErrorType(..))
import System.Posix.Files (fileMode, getFileStatus, setFileMode, intersectFileModes, createNamedPipe)
import System.Posix.Process (getProcessID)
import GHC.Clock (getMonotonicTime)

import Cmedit.App (planFileOp)
import Cmedit.Browser (FileNode(..))
import qualified Cmedit.Browser as Br
import Cmedit.Caps (TermCaps(..), defaultCaps)
import Cmedit.ConfigFile (defaultConfig)
import Cmedit.Dialog (Dialog(..), DialogKind(..))
import Cmedit.ChromeGfx (ChromeKey(..), ExplorerRowSpec(..), buildExplorerSpecs)
import Cmedit.DirOverlay (DirDrv(..), newDirDrv, dirOverlay)
import Cmedit.DirView (Grid(..), Crumb(..), Header(..))
import qualified Cmedit.DirView as DV
import Cmedit.Editor
import Cmedit.EditorState (CtxMenu(..), CtxEntry(..), CtxAction(..), Layout(..), computeLayout)
import Cmedit.EditorDoc (allOpenDocs)
import Cmedit.FileCopy (OpEnv(..), defaultEnv, runSteps, measureTree, isCrossDevice, isPartName, tempName, removeTreeSafe)
import Cmedit.Term (rawOpenRead, rawCreateNew, rawRead, rawWrite, rawClose, removeFileSafe, removeDirSafe, renamePathSafe)
import Cmedit.FileOps
import Cmedit.Gfx (KittyPayload(..))
import Cmedit.Menu (MenuEntry(..), MenuAction(..))
import Cmedit.Types

fileOpsSpec :: (String -> Bool -> IO ()) -> IO ()
fileOpsSpec check = do
  clipTests check
  ruleTests check
  planTests check
  reportTests check
  dragModelTests check
  hubClipTests check
  hubPlanTests check
  hubDragTests check
  lookTests check
  overlayTests check
  fsTests check
  safeCallTests check

------------------------------------------------------------------------------
-- Fixtures (the folder of DirViewSpec)

listing :: [(FilePath, Bool, Maybe Integer)]
listing =
  [ ("/w/proj/src", True, Nothing)
  , ("/w/proj/README.md", False, Just 120)
  , ("/w/proj/docs", True, Nothing)
  , ("/w/proj/main.hs", False, Just 4000)
  , ("/w/proj/.hidden", False, Just 1)
  , ("/w/proj/photo.JPG", False, Just 900000)
  ]

-- shown: .. docs src main.hs photo.JPG README.md
gfxEd :: Editor
gfxEd = setCellPx (10, 20) (setGfxCaps True False False (newEditor (40, 120) defaultConfig))

withView :: Editor
withView =
  let (ed1, _) = openFolderView "/w/proj" gfxEd
  in dirViewLoaded "/w/proj" listing ed1

pressE :: Key -> Editor -> Editor
pressE k = fst . update k

selectIx :: Int -> Editor -> Editor
selectIx i ed = ed { edDirView = fmap (DV.dvSetSel i) (edDirView ed) }

tileCell :: Editor -> Int -> (Int, Int)
tileCell ed i =
  let dv = maybe (error "view") id (edDirView ed)
      g = dirGrid ed dv
      (r, c, _, _) = maybe (error "tile") id (DV.tileRect g (dvTop dv) i)
  in (r + 1, c + 2)

mouse :: MouseButton -> Bool -> Bool -> Mods -> (Int, Int) -> MouseEvent
mouse b pressed drag mods (r, c) = MouseEvent b c r pressed drag mods 1 Nothing

ctrlMods :: Mods
ctrlMods = noMods { modCtrl = True }

ctxLabels :: Editor -> [T.Text]
ctxLabels ed = maybe [] (\cm -> [ l | CtxItem l _ _ <- cxEntries cm ]) (edCtxMenu ed)

runCtx :: CtxAction -> Editor -> (Editor, [Effect])
runCtx act ed = case edCtxMenu ed of
  Just cm -> case [ i | (i, CtxItem _ _ a) <- zip [0 :: Int ..] (cxEntries cm), a == act ] of
    (i : _) -> update KEnter ed { edCtxMenu = Just cm { cxSel = i } }
    [] -> (ed, [])
  Nothing -> (ed, [])

planEffs :: [Effect] -> [(OpMode, [FilePath], FilePath, Bool)]
planEffs effs = [ (m, s, d, c) | EffPlanFileOp m s d c <- effs ]

------------------------------------------------------------------------------
-- Pure: the clipboard

clipTests :: (String -> Bool -> IO ()) -> IO ()
clipTests check = do
  check "fileops: an empty clipboard is no clipboard"
    (isNothing (mkFileClip ClipCut []))
  let c = mkFileClip ClipCut ["/a/x", "/a/y", "/a/x"]
  check "fileops: the clipboard keeps order and drops duplicates"
    (fmap fcPaths c == Just ["/a/x", "/a/y"])
  check "fileops: cut paths are cut, copied ones are not"
    (clipIsCut c "/a/x" && not (clipIsCut c "/a/z")
     && not (clipIsCut (mkFileClip ClipCopy ["/a/x"]) "/a/x") && not (clipIsCut Nothing "/a/x"))
  check "fileops: a rename moves clipboard paths at and under it"
    (fmap (fcPaths . clipRename "/a" "/b") (mkFileClip ClipCopy ["/a/x", "/ab/y", "/a"])
       == Just ["/b/x", "/ab/y", "/b"])

------------------------------------------------------------------------------
-- Pure: where a paste may go

ruleTests :: (String -> Bool -> IO ()) -> IO ()
ruleTests check = do
  check "fileops: under is by path component"
    (sameOrUnder "/a/b" "/a/b/c" && sameOrUnder "/a/b" "/a/b" && sameOrUnder "/a/b/" "/a/b/c"
     && not (sameOrUnder "/a/b" "/a/bc") && not (sameOrUnder "/a/b/c" "/a/b"))
  check "fileops: nested sources travel with their folder"
    (pruneNested ["/a/b/c.txt", "/a/b", "/a/d", "/a/b"] == ["/a/b", "/a/d"])
  check "fileops: a folder into itself is refused"
    (maybe False ("into itself" `isInfixOf`) (pasteRefusal OpMove ["/w/src"] "/w/src"))
  check "fileops: a folder into one inside it is refused"
    (maybe False ("inside it" `isInfixOf`) (pasteRefusal OpCopy ["/w/src"] "/w/src/lib/deep"))
  check "fileops: a sibling folder is fine"
    (isNothing (pasteRefusal OpMove ["/w/src"] "/w/srcs"))
  check "fileops: drops: not into a dragged folder or below it; a move needs somewhere new"
    (not (dropAllowed OpMove ["/w/src"] "/w/src")
     && not (dropAllowed OpMove ["/w/src", "/w/a.txt"] "/w/src/x")
     && not (dropAllowed OpMove ["/w/a.txt"] "/w")
     && dropAllowed OpCopy ["/w/a.txt"] "/w"
     && dropAllowed OpMove ["/w/a.txt"] "/w/src"
     && dropAllowed OpMove ["/w/a.txt", "/v/b.txt"] "/w"
     && not (dropAllowed OpMove [] "/w/src"))

------------------------------------------------------------------------------
-- Pure: plans, clashes, names

planTests :: (String -> Bool -> IO ()) -> IO ()
planTests check = do
  let existing = S.fromList ["a.txt", "photos", "deep"]
      kindOf n = if n `elem` ["photos", "deep"] then KDir else KFile
      pl = buildPlan OpMove "/d" existing kindOf
             [ ("/s/a.txt", Just KFile), ("/s/photos", Just KFile), ("/s/new.txt", Just KFile)
             , ("/d/here.txt", Just KFile), ("/s/gone.txt", Nothing) ]
  check "plan: clashes are found and say what is in the way"
    (map piClash (plItems pl)
       == [Just (Clash KFile False), Just (Clash KDir False), Nothing])
  check "plan: a move of something already there is skipped, a missing source noted"
    (plSkipped pl == 1 && plMissing pl == ["/s/gone.txt"])
  check "plan: the clashes wait for answers, in order"
    (pendingClashes pl == [0, 1])
  let plCopy = buildPlan OpCopy "/d" existing kindOf [("/d/a.txt", Just KFile)]
  check "plan: a copy into its own folder is a duplicate, never asked"
    (map piRes (plItems plCopy) == [RKeepBoth] && null (pendingClashes plCopy)
     && map stDest (finalSteps plCopy) == ["/d/a-copy.txt"])
  let plIn = buildPlan OpMove "/d" existing kindOf [("/d/deep/deep", Just KDir)]
  check "plan: what is in the way holds the source: Replace is not offered"
    (map piClash (plItems plIn) == [Just (Clash KDir True)]
     && clashChoices (head (plItems plIn)) == [RKeepBoth, RSkip])
  check "plan: Keep Both is the first (default) choice"
    (clashChoices (head (plItems pl)) == [RKeepBoth, RReplace, RSkip])
  let one = resolveClash 0 RReplace False pl
  check "plan: an answer settles its own clash only"
    (pendingClashes one == [1])
  let allR = resolveClash 0 RSkip True pl
  check "plan: 'do the same for the rest' answers every later clash"
    (null (pendingClashes allR))
  let mixed = buildPlan OpMove "/d" existing kindOf [("/s/a.txt", Just KFile), ("/d/deep/deep", Just KDir)]
      mixedR = resolveClash 0 RReplace True mixed
  check "plan: Replace for all still asks about a clash it cannot replace"
    (pendingClashes mixedR == [1])
  let steps = finalSteps (resolveClash 1 RKeepBoth False (resolveClash 0 RReplace False pl))
  check "plan: steps carry the final names and the replace flag"
    (steps == [ Step "/s/a.txt" "/d/a.txt" KFile True
              , Step "/s/photos" "/d/photos-copy" KFile False
              , Step "/s/new.txt" "/d/new.txt" KFile False ])
  check "plan: a skipped item has no step"
    (map stSrc (finalSteps (resolveClash 0 RSkip True pl)) == ["/s/new.txt"])
  let twins = buildPlan OpCopy "/d" S.empty kindOf [("/x/r.md", Just KFile), ("/y/r.md", Just KFile)]
  check "plan: two sources of one name: the second gets a free name"
    (map stDest (finalSteps twins) == ["/d/r.md", "/d/r-copy.md"])
  let twinsClash = resolveClash 0 RReplace True
                     (buildPlan OpCopy "/d" (S.fromList ["r.md"]) kindOf [("/x/r.md", Just KFile), ("/y/r.md", Just KFile)])
  check "plan: Replace never replaces what this paste just put there"
    (map stDest (finalSteps twinsClash) == ["/d/r.md", "/d/r-copy.md"]
     && map stReplace (finalSteps twinsClash) == [True, False])
  check "names: files keep their extension, folders and dotfiles do not split"
    (copyName 1 KFile "notes.txt" == "notes-copy.txt" && copyName 3 KFile "a.tar.gz" == "a.tar-copy3.gz"
     && copyName 1 KDir "my.folder" == "my.folder-copy" && copyName 2 KFile ".env" == ".env-copy2")
  check "names: the first free copy name"
    (freeName (S.fromList ["a-copy.txt", "a-copy2.txt"]) KFile "a.txt" == "a-copy3.txt")
  check "names: duplicateName still names copies the same way"
    (duplicateName 1 "/w/a.txt" == "/w/a-copy.txt")
  check "clash dialog: a folder replacing a folder says its contents go"
    (let pl2 = buildPlan OpMove "/d" existing kindOf [("/s/photos", Just KDir)]
         m = T.unpack (clashMessage pl2 0)
     in "everything in it" `isInfixOf` m && "not merged" `isInfixOf` m)
  check "clash dialog: a file over a folder says so"
    (let m = T.unpack (clashMessage pl 1) in "A folder named" `isInfixOf` m && "puts this file" `isInfixOf` m)

------------------------------------------------------------------------------
-- Pure: progress and the report

reportTests :: (String -> Bool -> IO ()) -> IO ()
reportTests check = do
  let r res sk c = OpReport OpMove "/d/photos" res sk c []
  check "report: one item"
    (opReportText (r [("/s/a.txt", IODone "/d/photos/a.txt")] 0 False) == Right "Moved \x201c\&a.txt\x201d to \x201cphotos\x201d")
  check "report: several, with skips"
    (opReportText (r [("/s/a", IODone "/d/a"), ("/s/b", IODone "/d/b")] 1 False)
       == Right "Moved 2 items to \x201cphotos\x201d; skipped 1")
  check "report: partial failure names the first and counts the rest"
    (opReportText (r [("/s/a", IODone "/d/a"), ("/s/b", IOFailed "Permission denied"), ("/s/c", IOFailed "x")] 0 False)
       == Left "Moved 1 of 3; could not move b: Permission denied (+1 more)")
  check "report: a cancel says how far it got"
    (opReportText (r [("/s/a", IODone "/d/a"), ("/s/b", IOCancelled)] 0 True) == Left "Cancelled: moved 1 of 2")
  check "report: a working name left on disk is named, even after a success"
    (opReportText ((r [("/s/a", IODone "/d/a")] 0 False) { orLeftovers = [("/d/.a.cmedit-old", "could not delete the replaced item: busy")] })
       == Left "Moved \x201c\&a\x201d to \x201cphotos\x201d; left behind: /d/.a.cmedit-old (could not delete the replaced item: busy)")
  check "progress: items and bytes, and how to cancel"
    (progressText OpCopy (Progress 1 3 (2 * 1024 * 1024) (10 * 1024 * 1024) False)
       == "Copying 2 of 3 items \xb7 2.0 MB of 10.0 MB \x2014 Esc to cancel")

------------------------------------------------------------------------------
-- Pure: the drag state machine

dragModelTests :: (String -> Bool -> IO ()) -> IO ()
dragModelTests check = do
  let fd0 = dragBegin (10, 10) (Just "/w/a.txt") ["/w/a.txt"] (PressSelect "/w/a.txt")
      tgt p = Just (DropTarget p (DropTile 1))
  check "drag: a release where it was pressed is a click"
    (dragRelease (10, 10) False (tgt "/w/src") Nothing fd0 == EndClick (PressSelect "/w/a.txt"))
  let fd1 = dragMotion (11, 12) False (tgt "/w/src") fd0
  check "drag: moving a cell makes it a drag, with the target under it"
    (fdActive fd1 && fmap dtPath (fdTarget fd1) == Just "/w/src")
  check "drag: a drop moves; with Ctrl it copies"
    (dragRelease (11, 12) False (tgt "/w/src") Nothing fd1 == EndDrop OpMove ["/w/a.txt"] "/w/src"
     && dragRelease (11, 12) True (tgt "/w/src") Nothing fd1 == EndDrop OpCopy ["/w/a.txt"] "/w/src")
  check "drag: a target a drop may not go to is no target"
    (isNothing (fdTarget (dragMotion (11, 12) False (tgt "/w") fd1))
     && isJust (fdTarget (dragMotion (11, 12) True (tgt "/w") fd1)))
  check "drag: let go over nothing cancels"
    (dragRelease (20, 20) False Nothing Nothing fd1 == EndCancel)
  check "drag: let go on another tile that takes nothing cancels"
    (dragRelease (10, 10) False Nothing (Just "/w/b.txt") fd1 == EndCancel)
  check "drag: a press that jittered but came up on its own tile is a click"
    (dragRelease (10, 11) False Nothing (Just "/w/a.txt") fd1 == EndClick (PressSelect "/w/a.txt"))
  check "drag: nothing to carry never becomes a drag"
    (not (fdActive (dragMotion (30, 30) False Nothing (dragBegin (10, 10) Nothing [] PressNone))))

------------------------------------------------------------------------------
-- Hub: Cut / Copy / Paste

hubClipTests :: (String -> Bool -> IO ()) -> IO ()
hubClipTests check = do
  let onMain = selectIx 3 withView
      (cut, effsCut) = update (KCtrlChar 'x') onMain
  check "hub: Ctrl+X cuts the selected tile (and its path goes to the text clipboard)"
    (fmap fcPaths (edFileClip cut) == Just ["/w/proj/main.hs"] && fmap fcMode (edFileClip cut) == Just ClipCut
     && any (\case EffCopy "/w/proj/main.hs" -> True; _ -> False) effsCut
     && "cut" `T.isInfixOf` edStatus cut)
  let marked = pressE (KArrow DRight (noMods { modShift = True })) onMain
      (cp, effsCp) = update (KCtrlChar 'c') marked
  check "hub: Ctrl+C copies the marked tiles, paths newline-separated"
    (fmap fcPaths (edFileClip cp) == Just ["/w/proj/main.hs", "/w/proj/photo.JPG"]
     && fmap fcMode (edFileClip cp) == Just ClipCopy
     && any (\case EffCopy t -> t == "/w/proj/main.hs\n/w/proj/photo.JPG"; _ -> False) effsCp)
  check "hub: Ctrl+C on the parent tile still copies the folder's path"
    (any (\case EffCopy "/w/proj" -> True; _ -> False) (snd (update (KCtrlChar 'c') withView))
     && isNothing (edFileClip (pressE (KCtrlChar 'c') withView)))
  check "hub: Ctrl+V with nothing cut or copied says so"
    (null (planEffs (snd (update (KCtrlChar 'v') withView))) && "Nothing to paste" `T.isInfixOf` edStatus (pressE (KCtrlChar 'v') withView))
  let (same, effsSame) = update (KCtrlChar 'v') cut
  check "hub: pasting a cut into its own folder does nothing"
    (null (planEffs effsSame) && "Already in" `T.isInfixOf` edStatus same)
  let (_, effsCopyHere) = update (KCtrlChar 'v') cp
  check "hub: pasting a copy into its own folder plans duplicates"
    (planEffs effsCopyHere == [(OpCopy, ["/w/proj/main.hs", "/w/proj/photo.JPG"], "/w/proj", False)])
  -- the context menu: Paste into Folder on a folder tile
  let srcTile = tileCell cut 2
      ctxSrc = pressE (KMouse (mouse MBRight True False noMods srcTile)) cut
  check "hub: a folder tile's menu offers Cut, Copy and Paste into Folder"
    (all (`elem` ctxLabels ctxSrc) ["Cut", "Copy", "Paste into Folder"])
  check "hub: Paste into Folder moves the cut into that folder"
    (planEffs (snd (runCtx CxFilePasteInto ctxSrc)) == [(OpMove, ["/w/proj/main.hs"], "/w/proj/src", True)])
  check "hub: Paste is hidden while the clipboard is empty"
    (let m = pressE (KMouse (mouse MBRight True False noMods (tileCell withView 3))) withView
     in "Paste" `notElem` ctxLabels m && "Paste into Folder" `notElem` ctxLabels m && "Cut" `elem` ctxLabels m)
  -- a folder into itself
  let cutSrc = pressE (KCtrlChar 'x') (selectIx 2 withView)
      inSrc = dirViewLoaded "/w/proj/src" [("/w/proj/src/lib", True, Nothing)]
                (fst (dirViewGo "/w/proj/src" Nothing cutSrc))
      (refused, effsRef) = update (KCtrlChar 'v') inSrc
  check "hub: a folder pasted into itself is refused with a reason"
    (null (planEffs effsRef) && "into itself" `T.isInfixOf` edStatus refused)
  check "hub: Esc calls off a cut"
    (isNothing (edFileClip (pressE KEsc cut)) && "Cut cancelled" == edStatus (pressE KEsc cut))
  check "hub: the Edit menu says Cut, Copy and Paste act on files"
    (let ls = [ l | MEItem l _ a <- entriesFor withView 1, a `elem` [MACut, MACopy, MAPaste] ]
     in ls == ["Cu&t Files", "&Copy Files", "&Paste Files"])
  -- the explorer shares the clipboard
  let withExp = (explorerStart "/w/proj" listing cut) { edFocus = FExplorer }
      expOnSrc = withExp { edExplorer = fmap (\br -> Br.selectPath "/w/proj/src" br) (edExplorer withExp) }
      (_, effsExp) = update (KCtrlChar 'v') expOnSrc
  check "hub: the explorer pastes the folder view's cut into its selected folder"
    (planEffs effsExp == [(OpMove, ["/w/proj/main.hs"], "/w/proj/src", True)])
  let expOnReadme = withExp { edExplorer = fmap (Br.selectPath "/w/proj/README.md") (edExplorer withExp) }
      expCut = pressE (KCtrlChar 'x') expOnReadme
  check "hub: Ctrl+X in the explorer cuts its selected row"
    (fmap fcPaths (edFileClip expCut) == Just ["/w/proj/README.md"])
  let expCtx = pressE (KFn 10 (noMods { modShift = True })) expOnSrc
  check "hub: the explorer's folder menu offers Cut, Copy and Paste into Folder"
    (all (`elem` ctxLabels expCtx) ["Cut", "Copy", "Paste into Folder"])

------------------------------------------------------------------------------
-- Hub: the plan, the clash dialog, the run

hubPlanTests :: (String -> Bool -> IO ()) -> IO ()
hubPlanTests check = do
  let cut = pressE (KCtrlChar 'x') (selectIx 3 withView)
      pl = buildPlan OpMove "/w/proj/src" (S.fromList ["main.hs"]) (const KFile) [("/w/proj/main.hs", Just KFile)]
      (asked, effsAsk) = fileOpPlanned pl True (fromDirEd cut)
  check "run: a clash opens the clash dialog before anything runs"
    (maybe False ((== DKFileClash) . dlgKind) (edDialog asked) && null [ () | EffRunFileOp {} <- effsAsk ]
     && maybe [] dlgButtons (edDialog asked) == ["Keep Both", "Replace", "Skip", "Cancel"])
  let (kept, effsKept) = update KEnter asked
  check "run: Enter keeps both (the default) and starts the run"
    (case [ p | EffRunFileOp _ p <- effsKept ] of
       [p] -> map piRes (plItems p) == [RKeepBoth]
       _ -> False
     && isJust (edFileOp kept) && isNothing (edDialog kept))
  check "run: a cut is used up by its paste"
    (isNothing (edFileClip kept))
  let canceled = pressE KEsc asked
  check "run: Cancel at the clash dialog does nothing and keeps the cut"
    (isNothing (edFilePlan canceled) && isNothing (edFileOp canceled) && isJust (edFileClip canceled)
     && isNothing (edDialog canceled))
  let pl2 = buildPlan OpCopy "/w/proj/src" (S.fromList ["a", "b"]) (const KFile)
              [("/x/a", Just KFile), ("/x/b", Just KFile)]
      (ask2, _) = fileOpPlanned pl2 False withView
      d2 = maybe (error "dialog") id (edDialog ask2)
      allOn = ask2 { edDialog = Just d2 { dlgOptions = [ (l, True) | (l, _) <- dlgOptions d2 ] } }
      -- focus: the option, then Keep Both, Replace...: press Replace (button 1)
      (_, effsAll) = update KEnter allOn { edDialog = fmap (\d -> d { dlgFocus = 2 }) (edDialog allOn) }
  check "run: 'do the same for the other clashes' answers them all at once"
    (length (dlgOptions d2) == 1
     && case [ p | EffRunFileOp _ p <- effsAll ] of
          [p] -> map piRes (plItems p) == [RReplace, RReplace]
          _ -> False)
  let gen = maybe 0 forGen (edFileOp kept)
      prog = fileOpProgress gen (Progress 0 1 10 100 False) kept
  check "run: progress shows on the status line, stale progress is ignored"
    ("Moving 1 of 1 item" `T.isInfixOf` edStatus prog
     && edStatus (fileOpProgress (gen + 7) (Progress 0 1 50 100 False) kept) == edStatus kept)
  let (canc, effsC) = update KEsc prog
  check "run: Esc asks the run to stop"
    (any (\case EffCancelFileOp g -> g == gen; _ -> False) effsC && edStatus canc == "Cancelling\x2026")
  check "run: a second paste while one runs is refused"
    (let (e, effs) = startFileOp OpCopy ["/x/y"] "/w/proj" False prog
     in null (planEffs effs) && "still running" `T.isInfixOf` edStatus e)
  let fin = fileOpFinished gen (Right "Moved \x201cmain.hs\x201d to \x201csrc\x201d") prog
  check "run: the result clears the run and reports"
    (isNothing (edFileOp fin) && "Moved" `T.isInfixOf` edStatus fin)
  let finErr = fileOpFinished gen (Left "Moved 0 of 1; could not move main.hs: denied") prog
  check "run: a failure is an error box in the folder view"
    (maybe False ((== DKFileOpReport) . dlgKind) (edDialog finErr))
  check "run: closing the box gives the keys back to the folder view"
    (let c = pressE KEnter finErr in isNothing (edDialog c) && edFocus c == FEdit)
  -- typing in a document when the run ends: the status line, no box
  let inDoc = prog { edDirView = Nothing, edFocus = FEdit }
      finDoc = fileOpFinished gen (Left "Moved 0 of 1; could not move main.hs: denied") inDoc
  check "run: a failure while a document has the keys goes to the status line"
    (isNothing (edDialog finDoc) && "could not move" `T.isInfixOf` edStatus finDoc)
  let inExp = (explorerStart "/w/proj" listing prog) { edFocus = FExplorer }
      finExp = fileOpFinished gen (Left "Moved 0 of 1; could not move main.hs: denied") inExp
  check "run: from the explorer, the box closes back to the explorer"
    (maybe False ((== DKFileOpReport) . dlgKind) (edDialog finExp)
     && edFocus (pressE KEnter finExp) == FExplorer)
  -- Esc: only where the paste was made, and not once stopping
  check "run: Esc in a text document does not stop the run"
    (null [ () | EffCancelFileOp _ <- snd (update KEsc inDoc) ])
  let markedRun = pressE (KArrow DRight (noMods { modShift = True })) (selectIx 3 prog)
      (escM, effsM) = update KEsc markedRun
  check "run: Esc in the folder view clears marks before it stops the run"
    (null [ () | EffCancelFileOp _ <- effsM ] && maybe 0 DV.dvMarkCount (edDirView escM) == 0)
  check "run: Esc in the explorer stops the run"
    (not (null [ () | EffCancelFileOp _ <- snd (update KEsc inExp) ]))
  check "run: once stopping, Esc does its usual job (the explorer gives up the keys)"
    (let stopping = pressE KEsc inExp
         (again, effsA) = update KEsc stopping
     in null [ () | EffCancelFileOp _ <- effsA ] && edFocus again /= FExplorer)
  -- quitting while a run goes asks first
  let (askQ, _) = update (KCtrlChar 'q') prog
  check "run: quitting while a run goes asks first"
    (maybe False ((== DKConfirmQuitFileOp) . dlgKind) (edDialog askQ) && not (edQuit askQ))
  check "run: Stop and Quit quits (the exit stops the run)"
    (edQuit (pressE KEnter askQ))
  check "run: Cancel keeps the editor and the run"
    (let c = pressE KEsc askQ in not (edQuit c) && isJust (edFileOp c))
  -- Replace and open documents
  let openDirty = (fromDirEd cut) { edPath = Just "/w/proj/src/main.hs", edModified = True }
      plR = buildPlan OpMove "/w/proj/src" (S.fromList ["main.hs"]) (const KFile) [("/w/proj/main.hs", Just KFile)]
      (askR, _) = fileOpPlanned plR True openDirty
  check "docs: the clash dialog says the file in the way is open with unsaved changes"
    (maybe False (\d -> "unsaved changes" `T.isInfixOf` dlgMessage d) (edDialog askR))
  let base = (newEditor (40, 120) defaultConfig) { edPath = Just "/d/a.txt", edModified = True, edDocId = 7 }
      other = (captureDoc base { edPath = Just "/d/b.txt", edModified = False }) { docDocId = 8 }
      twin = (captureDoc base { edPath = Just "/d/a.txt", edModified = False }) { docDocId = 9 }
      eds = base { edBefore = [other], edAfter = [twin] }
  check "docs: the replaced path's documents are found by id"
    (S.fromList (replacedDocIds ["/d/a.txt"] eds) == S.fromList [7, 9])
  let (settled, nUntitled) = settleReplacedDocs [7, 9] eds { edAfter = [twin { docPath = Just "/d/a.txt" }] }
  check "docs: unsaved edits of a replaced file become an untitled document"
    (nUntitled == 1 && isNothing (edPath settled) && edModified settled)
  check "docs: an unmodified twin left with the replaced file's path stays (one path, one document)"
    (length [ () | d <- allOpenDocs settled, docPath d == Just "/d/a.txt" ] == 1)
  let dupEd = eds { edModified = False, edPath = Just "/d/a.txt" }
      (dupSettled, _) = settleReplacedDocs [9] dupEd
  check "docs: an unmodified document of the replaced file is closed when a moved one has its path"
    (length [ () | d <- allOpenDocs dupSettled, docPath d == Just "/d/a.txt" ] == 1
     && all ((/= 9) . docDocId) (allOpenDocs dupSettled))
  let plC = buildPlan OpMove "/d" (S.fromList ["photos"]) (const KDir)
              [("/s/photos", Just KDir), ("/d/photos/pic.jpg", Just KFile)]
  check "plan: Replace is not offered when what is in the way holds another item of the batch"
    (case plItems plC of
       (it : _) -> fmap clContainsSource (piClash it) == Just True && RReplace `notElem` clashChoices it
       _ -> False)
  check "run: a stale result changes nothing"
    (isJust (edFileOp (fileOpFinished (gen + 1) (Right "x") prog)))
  check "run: the context menu offers to cancel while it runs"
    ("Cancel Move or Copy" `elem` ctxLabels (pressE (KMouse (mouse MBRight True False noMods (tileCell prog 3))) prog))
  where
    fromDirEd ed = ed { edOpsFromDir = True }

------------------------------------------------------------------------------
-- Hub: drag and drop

hubDragTests :: (String -> Bool -> IO ()) -> IO ()
hubDragTests check = do
  let ed0 = withView
      mainC = tileCell ed0 3
      srcC = tileCell ed0 2
      fileC = tileCell ed0 4
      pressed = pressE (KMouse (mouse MBLeft True False noMods mainC)) ed0
  check "drag: a press on a file tile selects it and holds a press"
    (selName pressed == Just "main.hs" && isJust (edFileDrag pressed))
  let released = pressE (KMouse (mouse MBLeft False False noMods mainC)) pressed
  check "drag: released in place it was a click: no drag, nothing planned"
    (isNothing (edFileDrag released) && selName released == Just "main.hs")
  let moving = pressE (KMouse (mouse MBLeft True True noMods srcC)) pressed
  check "drag: over a folder tile it targets the folder and says what a drop does"
    (fmap dtPath (dragTarget moving) == Just "/w/proj/src" && dirDropTile moving == Just 2
     && "Move \x201cmain.hs\x201d to \x201csrc\x201d" `T.isInfixOf` edStatus moving)
  let (dropped, effsDrop) = update (KMouse (mouse MBLeft False False noMods srcC)) moving
  check "drag: dropping on the folder moves the tile there"
    (planEffs effsDrop == [(OpMove, ["/w/proj/main.hs"], "/w/proj/src", False)] && isNothing (edFileDrag dropped))
  let (_, effsCopy) = update (KMouse (mouse MBLeft False False ctrlMods srcC)) moving
  check "drag: Ctrl at the release copies"
    (planEffs effsCopy == [(OpCopy, ["/w/proj/main.hs"], "/w/proj/src", False)])
  let overFile = pressE (KMouse (mouse MBLeft True True noMods fileC)) pressed
      (cancelled, effsCanc) = update (KMouse (mouse MBLeft False False noMods fileC)) overFile
  check "drag: let go over a file: cancelled, nothing changes"
    (isNothing (dragTarget overFile) && null (planEffs effsCanc) && isNothing (edFileDrag cancelled)
     && "Drag cancelled" `T.isInfixOf` edStatus cancelled)
  let escd = pressE KEsc moving
  check "drag: Esc cancels"
    (isNothing (edFileDrag escd) && null (planEffs (snd (update (KMouse (mouse MBLeft False False noMods srcC)) escd))))
  let lost = pressE (KMouse (mouse MBNone False True noMods srcC)) moving
  check "drag: a lost release (motion with no button) ends it"
    (isNothing (edFileDrag lost))
  -- the parent tile and the breadcrumbs
  let parentC = tileCell ed0 0
      (_, effsUp) = update (KMouse (mouse MBLeft False False noMods parentC))
                      (pressE (KMouse (mouse MBLeft True True noMods parentC)) pressed)
  check "drag: onto the parent tile moves it up"
    (planEffs effsUp == [(OpMove, ["/w/proj/main.hs"], "/w", False)])
  let lo = computeLayout ed0
      hd = DV.headerGeom (loTextLeft lo) (loTextWidth lo)
      crumbs = DV.crumbsFor (edHomeDir ed0) "/w/proj" (hdCrumbW hd)
      wCrumb = head [ (k, c) | (k, c) <- zip [0 :: Int ..] crumbs, crPath c == "/w" ]
      crumbCell = (loTextTop lo, hdCrumbCol hd + crCol (snd wCrumb))
      overCrumb = pressE (KMouse (mouse MBLeft True True noMods crumbCell)) pressed
      (_, effsCrumb) = update (KMouse (mouse MBLeft False False noMods crumbCell)) overCrumb
  check "drag: a breadcrumb is a drop target, highlighted"
    (dirDropCrumb overCrumb == Just (fst wCrumb)
     && planEffs effsCrumb == [(OpMove, ["/w/proj/main.hs"], "/w", False)])
  check "drag: the current folder's crumb takes a copy but not a move"
    (let here = (loTextTop lo, hdCrumbCol hd + crCol (last crumbs))
     in isNothing (dragTarget (pressE (KMouse (mouse MBLeft True True noMods here)) pressed))
        && isJust (dragTarget (pressE (KMouse (mouse MBLeft True True ctrlMods here)) pressed)))
  -- the marked set
  let twoMarked = pressE (KArrow DRight (noMods { modShift = True })) (selectIx 3 ed0)
      pressMarked = pressE (KMouse (mouse MBLeft True False noMods (tileCell twoMarked 4))) twoMarked
  check "drag: a press on a marked tile keeps the marks (the set may be dragged)"
    (maybe 0 DV.dvMarkCount (edDirView pressMarked) == 2)
  let (_, effsSet) = update (KMouse (mouse MBLeft False False noMods srcC))
                       (pressE (KMouse (mouse MBLeft True True noMods srcC)) pressMarked)
  check "drag: dragging a marked tile carries the whole set"
    (planEffs effsSet == [(OpMove, ["/w/proj/main.hs", "/w/proj/photo.JPG"], "/w/proj/src", False)])
  let clickMarked = pressE (KMouse (mouse MBLeft False False noMods (tileCell twoMarked 4))) pressMarked
  check "drag: a click (no movement) on a marked tile selects just it"
    (maybe 0 DV.dvMarkCount (edDirView clickMarked) == 0 && selName clickMarked == Just "photo.JPG")
  check "drag: Ctrl+click still toggles a mark"
    (let c1 = pressE (KMouse (mouse MBLeft False False ctrlMods (tileCell ed0 4)))
                (pressE (KMouse (mouse MBLeft True False ctrlMods (tileCell ed0 4))) (selectIx 3 ed0))
     in maybe 0 DV.dvMarkCount (edDirView c1) == 2)
  let (r0, c0) = mainC
      jitter = pressE (KMouse (mouse MBLeft True True noMods (r0, c0 + 1))) pressed
      (jClick, effsJ) = update (KMouse (mouse MBLeft False False noMods (r0, c0 + 1))) jitter
  check "drag: a press that jittered a cell but came up on its tile is a click"
    (null (planEffs effsJ) && isNothing (edFileDrag jClick)
     && not ("Drag cancelled" `T.isInfixOf` edStatus jClick) && selName jClick == Just "main.hs")
  let relisted = dirViewLoaded "/w/proj" (("/w/proj/aaa", True, Nothing) : listing) pressMarked
      clickRelisted = pressE (KMouse (mouse MBLeft False False noMods (tileCell twoMarked 4))) relisted
  check "drag: a deferred click names its tile by path, so a re-list cannot retarget it"
    (selName clickRelisted == Just "photo.JPG")
  check "drag: the parent tile cannot be dragged"
    (isNothing (edFileDrag (pressE (KMouse (mouse MBLeft True False noMods parentC)) ed0)))
  -- explorer rows
  let withExp = (explorerStart "/w/proj" listing ed0) { edFocus = FEdit }
      loE = computeLayout withExp
      br = maybe (error "explorer") id (edExplorer withExp)
      rows = Br.visibleRows br
      docsRow = head [ i | (i, (_, n)) <- zip [0 ..] rows, fnPath n == "/w/proj/docs" ]
      rowCell = (loTextTop loE + 1 + docsRow - Br.brTop br, 3)
      pressedE = pressE (KMouse (mouse MBLeft True False noMods (tileCell withExp 3))) withExp
      overRow = pressE (KMouse (mouse MBLeft True True noMods rowCell)) pressedE
      (_, effsRow) = update (KMouse (mouse MBLeft False False noMods rowCell)) overRow
  check "drag: an explorer folder row is a drop target"
    (explorerDropRow overRow == Just docsRow
     && planEffs effsRow == [(OpMove, ["/w/proj/main.hs"], "/w/proj/docs", False)])
  -- the graphical explorer of Full Graphics Mode and --gui (plan 0049)
  -- draws the drop target and a cut name too (merge with plan 0050)
  let gfxRows e = M.fromList [ (erName sp, sp) | (_, CkExpRow sp) <- buildExplorerSpecs e (computeLayout e) (10, 20) mempty Nothing ]
      docsOver = M.lookup "docs/" (gfxRows overRow)
      docsIdle = M.lookup "docs/" (gfxRows withExp)
  check "drag: the graphical explorer row shows the drop target as a pill"
    (maybe False (isJust . erSelPill) docsOver && isJust docsIdle
     && fmap erSelPill docsOver /= fmap erSelPill docsIdle)
  let cutExp = withExp { edFileClip = mkFileClip ClipCut ["/w/proj/main.hs"] }
  check "drag: the graphical explorer fades a cut name"
    (let a = fmap erFg (M.lookup "main.hs" (gfxRows cutExp)); b = fmap erFg (M.lookup "main.hs" (gfxRows withExp))
     in isJust a && a /= b)
  -- auto-scroll near the bottom edge of a long grid
  let big = [ ("/b/f" ++ show i, False, Just 1) | i <- [1 .. 300 :: Int] ]
      bigEd = dirViewLoaded "/b" big (fst (openFolderView "/b" gfxEd))
      bigDv = maybe (error "v") id (edDirView bigEd)
      gB = dirGrid bigEd bigDv
      bottomRow = grTop gB + grRows gB * grTileH gB - 1
      pB = pressE (KMouse (mouse MBLeft True False noMods (tileCell bigEd 1))) bigEd
      atEdge = pressE (KMouse (mouse MBLeft True True noMods (bottomRow, 5))) pB
      ticked = dragTick (dragTick atEdge)
  let bigExp = (explorerStart "/b" big bigEd) { edFocus = FEdit }
      loX = computeLayout bigExp
      pX = pressE (KMouse (mouse MBLeft True False noMods (tileCell bigExp 1))) bigExp
      overExp = pressE (KMouse (mouse MBLeft True True noMods (loTextTop loX + 2, 3))) pX
      wheeled = pressE (KMouse (mouse MBWheelDown True False noMods (loTextTop loX + 2, 3))) overExp
      brTopOf e = maybe 0 Br.brTop (edExplorer e)
      brSelOf e = fmap Br.brSelected (edExplorer e)
  check "drag: the wheel over the explorer scrolls the explorer, not the grid or its selection"
    (brTopOf wheeled > brTopOf overExp && brSelOf wheeled == brSelOf overExp
     && fmap dvTop (edDirView wheeled) == fmap dvTop (edDirView overExp) && isJust (edFileDrag wheeled))
  check "drag: held at the bottom edge it scrolls on the timer, selection kept"
    (dragScrolling atEdge && maybe 0 dvTop (edDirView ticked) == 2
     && selName ticked == selName atEdge)
  where
    selName ed = edDirView ed >>= DV.dvSelected >>= Just . T.unpack . deName

------------------------------------------------------------------------------
-- How tiles look

lookTests :: (String -> Bool -> IO ()) -> IO ()
lookTests check = do
  let cut = pressE (KCtrlChar 'x') (selectIx 3 withView)
      dv = maybe (error "v") id (edDirView cut)
      e3 = Seq.index (DV.dvShown dv) 3
      e4 = Seq.index (DV.dvShown dv) 4
  check "look: a cut tile is dimmed, others are not"
    (tlCut (dirTileLook cut dv 3 e3) && not (tlCut (dirTileLook cut dv 4 e4)))
  let moving = pressE (KMouse (mouse MBLeft True True noMods (tileCell cut 2)))
                 (pressE (KMouse (mouse MBLeft True False noMods (tileCell cut 4))) cut)
      dvM = maybe (error "v") id (edDirView moving)
  check "look: the drop target is marked as such"
    (tlDrop (dirTileLook moving dvM 2 (Seq.index (DV.dvShown dvM) 2)))

------------------------------------------------------------------------------
-- The pictures follow the look

overlayTests :: (String -> Bool -> IO ()) -> IO ()
overlayTests check = do
  dd <- newDirDrv
  let kit = defaultCaps { tcKittyGfx = True }
      enc _ _ _ = pure (KpRaw BS.empty)
      ed0 = selectIx 3 withView
  _ <- dirOverlay dd kit ed0 False (const False) enc
  up0 <- M.size <$> readIORef (ddKitty dd)
  (out1, _) <- dirOverlay dd kit (pressE (KCtrlChar 'x') ed0) False (const False) enc
  up1 <- M.size <$> readIORef (ddKitty dd)
  check "overlay: cutting a tile uploads its faded picture and re-places it"
    (isJust out1 && up1 > up0)
  dd2 <- newDirDrv
  let six = defaultCaps { tcSixel = True }
  _ <- dirOverlay dd2 six ed0 False (const False) enc
  (out2, dmg2) <- dirOverlay dd2 six (pressE (KCtrlChar 'x') ed0) False (const False) enc
  check "overlay: on sixel the cut tile is sent again (and its old box repainted)"
    (isJust out2 && not (null dmg2))

------------------------------------------------------------------------------
-- IO: FileCopy and the driver's plan on a scratch tree

fsTests :: (String -> Bool -> IO ()) -> IO ()
fsTests check = do
  home <- getHomeDirectory
  let root = home </> ".cache" </> "cmedit-work" </> "fileops-test"
  removePathForcibly root
  createDirectoryIfMissing True root
  croot <- canonicalizePath root
  (fsBody check croot) `finally` removePathForcibly root

fsBody :: (String -> Bool -> IO ()) -> FilePath -> IO ()
fsBody check root = do
  let src = root </> "src"
      dst = root </> "dst"
  createDirectoryIfMissing True (src </> "tree" </> "inner" </> "deeper")
  createDirectoryIfMissing True dst
  writeFile (src </> "tree" </> "a.txt") "alpha"
  writeFile (src </> "tree" </> "inner" </> "b.txt") "bravo"
  writeFile (src </> "tree" </> "inner" </> "deeper" </> "c.txt") "charlie"
  createFileLink "a.txt" (src </> "tree" </> "link-to-a")
  createDirectoryLink "inner" (src </> "tree" </> "link-to-inner")
  createFileLink "nowhere" (src </> "tree" </> "broken")
  let mt = read "2020-01-02 03:04:05 UTC"
  setModificationTime (src </> "tree" </> "a.txt") mt
  -- copy a tree
  (res, cancelled, _) <- runSteps defaultEnv OpCopy [Step (src </> "tree") (dst </> "tree") KDir False]
  okA <- (== "alpha") <$> readFile (dst </> "tree" </> "a.txt")
  okC <- (== "charlie") <$> readFile (dst </> "tree" </> "inner" </> "deeper" </> "c.txt")
  l1 <- pathIsSymbolicLink (dst </> "tree" </> "link-to-a")
  l2 <- pathIsSymbolicLink (dst </> "tree" </> "link-to-inner")
  l3 <- pathIsSymbolicLink (dst </> "tree" </> "broken")
  t1 <- getSymbolicLinkTarget (dst </> "tree" </> "link-to-inner")
  mtA <- getModificationTime (dst </> "tree" </> "a.txt")
  srcStill <- doesDirectoryExist (src </> "tree")
  check "fs: a folder copies recursively, links as links (never followed)"
    (res == [(src </> "tree", IODone (dst </> "tree"))] && not cancelled
     && okA && okC && l1 && l2 && l3 && t1 == "inner" && srcStill)
  check "fs: a copy keeps the modification time"
    (mtA == mt)
  leftovers <- filter isPartName <$> listDirectory dst
  check "fs: no part names are left behind"
    (null leftovers)
  bytes <- measureTree (pure False) (src </> "tree")
  check "fs: measuring counts files once and never follows links"
    (bytes == 5 + 5 + 7)
  -- the driver's plan: clash kinds, own folder, into itself
  writeFile (dst </> "a.txt") "old"
  writeFile (src </> "a.txt") "new"
  createDirectoryIfMissing True (src </> "photos")
  writeFile (dst </> "photos") "a file named photos"
  Right pl <- planFileOp OpMove [src </> "a.txt", src </> "photos", src </> "missing"] dst
  check "fs: the plan finds clashes and what is in the way"
    (map piClash (plItems pl) == [Just (Clash KFile False), Just (Clash KFile False)]
     && map piKind (plItems pl) == [KFile, KDir] && plMissing pl == [src </> "missing"])
  refused <- planFileOp OpMove [src </> "tree"] (src </> "tree" </> "inner")
  check "fs: the plan refuses a folder into itself (canonical paths)"
    (either ("inside it" `isInfixOf`) (const False) refused)
  -- replace a file
  (resR, _, _) <- runSteps defaultEnv OpMove (finalSteps (resolveClash 0 RReplace False
                                                         (resolveClash 1 RSkip False pl)))
  newA <- readFile (dst </> "a.txt")
  goneA <- not <$> doesFileExist (src </> "a.txt")
  check "fs: Replace puts the new file in place of the old"
    (resR == [(src </> "a.txt", IODone (dst </> "a.txt"))] && newA == "new" && goneA)
  -- replace a folder: no merge, its contents go
  createDirectoryIfMissing True (dst </> "box")
  writeFile (dst </> "box" </> "old-only.txt") "old"
  createDirectoryIfMissing True (src </> "box")
  writeFile (src </> "box" </> "new-only.txt") "new"
  (resB, _, _) <- runSteps defaultEnv OpMove [Step (src </> "box") (dst </> "box") KDir True]
  oldGone <- not <$> doesFileExist (dst </> "box" </> "old-only.txt")
  newThere <- doesFileExist (dst </> "box" </> "new-only.txt")
  asides <- filter isPartName <$> listDirectory dst
  check "fs: Replace of a folder replaces it whole (folders are not merged)"
    (resB == [(src </> "box", IODone (dst </> "box"))] && oldGone && newThere && null asides)
  -- a Replace whose step fails puts the old one back
  writeFile (dst </> "keep.txt") "keep me"
  (resK, _, _) <- runSteps defaultEnv OpMove [Step (src </> "no-such") (dst </> "keep.txt") KFile True]
  kept <- readFile (dst </> "keep.txt")
  check "fs: a failed Replace leaves what was there"
    (case resK of [(_, IOFailed _)] -> True; _ -> False) >> check "fs: ... and its content intact" (kept == "keep me")
  -- moving within a filesystem is a rename
  writeFile (src </> "m.txt") "move me"
  (resM, _, _) <- runSteps defaultEnv OpMove [Step (src </> "m.txt") (dst </> "m.txt") KFile False]
  mThere <- readFile (dst </> "m.txt")
  check "fs: a move lands and the source is gone"
    (resM == [(src </> "m.txt", IODone (dst </> "m.txt"))] && mThere == "move me")
  -- a move never replaces silently (rename(2) would)
  writeFile (src </> "m.txt") "second"
  (resNo, _, _) <- runSteps defaultEnv OpMove [Step (src </> "m.txt") (dst </> "m.txt") KFile False]
  mStill <- readFile (dst </> "m.txt")
  check "fs: a move onto a taken name fails instead of replacing"
    ((case resNo of [(_, IOFailed why)] -> "already exists" `isInfixOf` why; _ -> False) && mStill == "move me")
  -- across filesystems (a rename that fails with EXDEV): copy, then delete
  let exdev _ _ = ioError (mkIOError UnsupportedOperation "rename: unsupported operation (Invalid cross-device link)" Nothing Nothing)
      xenv = defaultEnv { envRename = exdev }
  check "fs: EXDEV is recognised as across filesystems"
    (isCrossDevice (mkIOError UnsupportedOperation "rename" Nothing Nothing))
  createDirectoryIfMissing True (src </> "xd" </> "sub")
  writeFile (src </> "xd" </> "sub" </> "f.txt") "far"
  createFileLink "sub" (src </> "xd" </> "lnk")
  (resX, _, _) <- runSteps xenv OpMove [Step (src </> "xd") (dst </> "xd") KDir False]
  xThere <- readFile (dst </> "xd" </> "sub" </> "f.txt")
  xLink <- pathIsSymbolicLink (dst </> "xd" </> "lnk")
  xGone <- not <$> doesPathExist (src </> "xd")
  check "fs: across filesystems a move copies, then deletes the source"
    (resX == [(src </> "xd", IODone (dst </> "xd"))] && xThere == "far" && xLink && xGone)
  -- unreadable files (skipped when running as root, who reads anything)
  createDirectoryIfMissing True (src </> "locked" </> "in")
  writeFile (src </> "locked" </> "ok.txt") "fine"
  writeFile (src </> "locked" </> "in" </> "secret.txt") "no"
  setPermissions (src </> "locked" </> "in" </> "secret.txt") emptyPermissions
  canRead <- either (const False) (const True)
               <$> (try (readFile (src </> "locked" </> "in" </> "secret.txt") >>= \s -> length s `seq` pure ())
                      :: IO (Either SomeException ()))
  if canRead then putStrLn "  (fileops: running as a user who reads anything; unreadable-file checks skipped)" else do
    (resU, _, _) <- runSteps xenv OpMove [Step (src </> "locked") (dst </> "locked") KDir False]
    srcIntact <- doesFileExist (src </> "locked" </> "ok.txt")
    noDst <- not <$> doesPathExist (dst </> "locked")
    left <- filter isPartName <$> listDirectory dst
    check "fs: a move across filesystems that cannot copy everything leaves the source and no copy"
      ((case resU of [(_, IOFailed why)] -> "secret.txt" `isInfixOf` why; _ -> False)
       && srcIntact && noDst && null left)
    (resC, _, _) <- runSteps defaultEnv OpCopy [Step (src </> "locked") (dst </> "locked") KDir False]
    okCopied <- doesFileExist (dst </> "locked" </> "ok.txt")
    noSecret <- not <$> doesFileExist (dst </> "locked" </> "in" </> "secret.txt")
    check "fs: a copy goes on past an unreadable file and says which"
      ((case resC of [(_, IOFailed why)] -> "secret.txt" `isInfixOf` why; _ -> False) && okCopied && noSecret)
    (resF, _, _) <- runSteps defaultEnv OpCopy
                   [ Step (src </> "locked" </> "in" </> "secret.txt") (dst </> "secret.txt") KFile False
                   , Step (src </> "locked" </> "ok.txt") (dst </> "ok2.txt") KFile False ]
    noHalf <- not <$> doesPathExist (dst </> "secret.txt")
    left2 <- filter isPartName <$> listDirectory dst
    check "fs: one failure does not stop the rest, and leaves nothing half-written"
      (case resF of
         [(_, IOFailed _), (_, IODone _)] -> noHalf && null left2
         _ -> False)
  setPermissions (src </> "locked" </> "in" </> "secret.txt")
    (setOwnerWritable True (setOwnerReadable True emptyPermissions))
  -- a pipe-free special case: not a regular file is refused (a socket or
  -- fifo would need unix; the copy of /dev/null stands in where present)
  hasNull <- doesFileExist "/dev/null"
  when hasNull $ do
    (resN, _, _) <- runSteps defaultEnv OpCopy [Step "/dev/null" (dst </> "null-copy") KFile False]
    check "fs: a device is not copied"
      (case resN of [(_, IOFailed why)] -> "not a regular file" `isInfixOf` why; _ -> False)
  -- cancel during a big copy: nothing under the real name, no part left
  BS.writeFile (src </> "big.bin") (BS.replicate (3 * 1024 * 1024 + 17) 7)
  flag <- newIORef False
  let cenv = defaultEnv { envCancel = readIORef flag
                        , envProgress = \p -> when (prBytesDone p > 0) (writeIORef flag True) }
  (resCan, wasCancelled, _) <- runSteps cenv OpCopy
                              [ Step (src </> "big.bin") (dst </> "big.bin") KFile False
                              , Step (src </> "m.txt") (dst </> "m2.txt") KFile False ]
  noBig <- not <$> doesPathExist (dst </> "big.bin")
  left3 <- filter isPartName <$> listDirectory dst
  check "fs: a cancelled copy leaves nothing under the real name and no part"
    (wasCancelled && map snd resCan == [IOCancelled, IOCancelled] && noBig && null left3)
  -- progress counts bytes
  progRef <- newIORef emptyProgress
  _ <- runSteps defaultEnv { envProgress = writeIORef progRef } OpCopy [Step (src </> "big.bin") (dst </> "big.bin") KFile False]
  lastP <- readIORef progRef
  check "fs: progress reaches every byte and item"
    (prBytesDone lastP == prBytesTotal lastP && prBytesTotal lastP == 3 * 1024 * 1024 + 17
     && prItemsDone lastP == 1)
  -- Keep Both end to end
  Right plKB <- planFileOp OpCopy [dst </> "big.bin"] dst
  (resKB, _, _) <- runSteps defaultEnv OpCopy (finalSteps plKB)
  check "fs: copy into its own folder makes a -copy beside it"
    (resKB == [(dst </> "big.bin", IODone (dst </> "big-copy.bin"))])
  -- a top-level link is copied as a link
  createFileLink "big.bin" (dst </> "lnk.bin")
  (resL, _, _) <- runSteps defaultEnv OpCopy [Step (dst </> "lnk.bin") (src </> "lnk.bin") KFile False]
  isL <- pathIsSymbolicLink (src </> "lnk.bin")
  check "fs: a link item is copied as a link"
    (resL == [(dst </> "lnk.bin", IODone (src </> "lnk.bin"))] && isL)
  fsSafetyTests check src dst

-- The review's safety fixes (plan 0050): modes, strict Replace, long names,
-- kills and cancels mid-Replace.
fsSafetyTests :: (String -> Bool -> IO ()) -> FilePath -> FilePath -> IO ()
fsSafetyTests check src dst = do
  let modeOf p = (`intersectFileModes` 0o7777) . fileMode <$> getFileStatus p
  -- modes never widen: a 0600 file, a 0700 folder; and the part is already
  -- 0600 while its bytes are written
  createDirectoryIfMissing True (src </> "priv")
  BS.writeFile (src </> "priv" </> "secret.bin") (BS.replicate (2 * 1024 * 1024 + 5) 1)
  setFileMode (src </> "priv" </> "secret.bin") 0o600
  setFileMode (src </> "priv") 0o700
  partModes <- newIORef []
  let watch p = when (prBytesDone p > 0) $ do
        ns <- filter isPartName <$> listDirectory (dst </> ".priv.cmedit-part")
        ms <- mapM (\n -> modeOf (dst </> ".priv.cmedit-part" </> n)) ns
        modifyIORef partModes (ms ++)
  (resP, _, _) <- runSteps defaultEnv { envProgress = \p -> () <$ (try (watch p) :: IO (Either SomeException ())) }
                    OpCopy [Step (src </> "priv") (dst </> "priv") KDir False]
  mf <- modeOf (dst </> "priv" </> "secret.bin")
  md <- modeOf (dst </> "priv")
  pms <- readIORef partModes
  check "fs: a copy keeps a 0600 file 0600 and a 0700 folder 0700"
    (resP == [(src </> "priv", IODone (dst </> "priv"))] && mf == 0o600 && md == 0o700)
  check "fs: the part file has the original's mode before its bytes are written"
    (not (null pms) && all (== 0o600) pms)
  -- long names: the working names fall back to short ones
  let long = replicate 250 'n' ++ ".txt"
  writeFile (src </> long) "long new"
  writeFile (dst </> long) "long old"
  check "fs: a working name that would pass NAME_MAX is a short one"
    (takeFileName (tempName (dst </> long) "part" 0) == ".cmedit-part-0"
     && takeFileName (tempName (dst </> "a.txt") "old" 2) == ".a.txt.cmedit-old2"
     && isPartName ".cmedit-part-3" && isPartName ".cmedit-old-0")
  (resLn, _, _) <- runSteps defaultEnv OpCopy [Step (src </> long) (dst </> long) KFile True]
  lnNew <- readFile (dst </> long)
  lnLeft <- filter isPartName <$> listDirectory dst
  check "fs: a name of 254 bytes copies and replaces, nothing left behind"
    (resLn == [(src </> long, IODone (dst </> long))] && lnNew == "long new" && null lnLeft)
  -- a cancel during a Replace puts the original back
  BS.writeFile (src </> "huge.bin") (BS.replicate (4 * 1024 * 1024) 3)
  writeFile (dst </> "huge.bin") "the original"
  flagR <- newIORef False
  (resCR, cR, _) <- runSteps defaultEnv { envCancel = readIORef flagR
                                        , envProgress = \p -> when (prBytesDone p > 0) (writeIORef flagR True) }
                      OpCopy [Step (src </> "huge.bin") (dst </> "huge.bin") KFile True]
  origCR <- readFile (dst </> "huge.bin")
  leftCR <- filter isPartName <$> listDirectory dst
  check "fs: a cancel during a Replace puts the original back, nothing left behind"
    (cR && map snd resCR == [IOCancelled] && origCR == "the original" && null leftCR)
  -- a kill (the job's thread killed) during a Replace puts the original back
  started <- newEmptyMVar
  ended <- newEmptyMVar
  never <- newEmptyMVar :: IO (MVar ())
  -- the copy holds mid-file (on its first progress) until the kill lands
  tid <- forkIO $ (() <$ runSteps defaultEnv { envProgress = \p -> when (prBytesDone p > 0) (tryPutMVar started () >> takeMVar never) }
                            OpCopy [Step (src </> "huge.bin") (dst </> "huge.bin") KFile True])
                  `finally` putMVar ended ()
  takeMVar started
  killThread tid
  takeMVar ended
  origK <- readFile (dst </> "huge.bin")
  leftK <- filter isPartName <$> listDirectory dst
  check "fs: a kill during a Replace puts the original back, nothing left behind"
    (origK == "the original" && null leftK)
  -- a Replace of a folder whose copy is incomplete keeps the old folder
  createDirectoryIfMissing True (dst </> "rbox")
  writeFile (dst </> "rbox" </> "old.txt") "old"
  createDirectoryIfMissing True (src </> "rbox")
  writeFile (src </> "rbox" </> "ok.txt") "ok"
  writeFile (src </> "rbox" </> "secret.txt") "no"
  setPermissions (src </> "rbox" </> "secret.txt") emptyPermissions
  canRead <- either (const False) (const True)
               <$> (try (readFile (src </> "rbox" </> "secret.txt") >>= \t -> length t `seq` pure ())
                      :: IO (Either SomeException ()))
  if canRead then putStrLn "  (fileops: strict Replace check skipped: every file is readable)" else do
    (resRB, _, _) <- runSteps defaultEnv OpCopy [Step (src </> "rbox") (dst </> "rbox") KDir True]
    oldKept <- doesFileExist (dst </> "rbox" </> "old.txt")
    noNew <- not <$> doesFileExist (dst </> "rbox" </> "ok.txt")
    leftRB <- filter isPartName <$> listDirectory dst
    check "fs: a Replace whose folder copy is incomplete keeps the old folder"
      ((case resRB of [(_, IOFailed why)] -> "secret.txt" `isInfixOf` why; _ -> False)
       && oldKept && noNew && null leftRB)
  setPermissions (src </> "rbox" </> "secret.txt") (setOwnerWritable True (setOwnerReadable True emptyPermissions))

------------------------------------------------------------------------------
-- The safe calls behind moves, copies and deletes (plan 0050, "the
-- freeze"): what they do. That they do not stop the program while the
-- kernel takes its time is the PTY scenario @slow_unlink@
-- (pty_folderview.py), which slows unlink(2) and rename(2) under the editor.

safeCallTests :: (String -> Bool -> IO ()) -> IO ()
safeCallTests check = do
  home <- getHomeDirectory
  let root0 = home </> ".cache" </> "cmedit-work" </> "fileops-safe-test"
  removePathForcibly root0
  createDirectoryIfMissing True root0
  root <- canonicalizePath root0
  (safeCallBody check root) `finally` removePathForcibly root0

safeCallBody :: (String -> Bool -> IO ()) -> FilePath -> IO ()
safeCallBody check root = do
  let ioTry :: IO a -> IO (Either IOException a)
      ioTry = try
      f = root </> "f.bin"
      payload = BS.pack (take 300000 (cycle [0 .. 250]))
  -- write and read back, in chunks
  w <- rawCreateNew f
  rawWrite w (BS.take 100000 payload) >> rawWrite w (BS.drop 100000 payload)
  rawClose w
  r <- rawOpenRead f
  let readAll acc = do
        c <- rawRead r 65536
        if BS.null c then pure (BS.concat (reverse acc)) else readAll (c : acc)
  back <- readAll []
  atEnd <- rawRead r 65536
  rawClose r
  check "safe calls: what rawWrite wrote, rawRead reads back; empty at the end"
    (back == payload && BS.null atEnd)
  -- rawCreateNew never opens what is there (nor through a link)
  again <- ioTry (rawCreateNew f)
  intact <- BS.readFile f
  createFileLink (root </> "target-not-there") (root </> "dangling")
  viaLink <- ioTry (rawCreateNew (root </> "dangling"))
  noTarget <- not <$> doesPathExist (root </> "target-not-there")
  check "safe calls: rawCreateNew refuses a taken name and leaves the file whole"
    (either isAlreadyExistsError (const False) again && intact == payload)
  check "safe calls: rawCreateNew refuses a dangling link's name and creates nothing behind it"
    (either isAlreadyExistsError (const False) viaLink && noTarget)
  -- rawOpenRead: only a regular file, and at once (a FIFO's open would
  -- wait for a writer forever)
  let fifo = root </> "fifo"
  createNamedPipe fifo 0o600
  t0 <- getMonotonicTime
  rf <- ioTry (rawOpenRead fifo)
  t1 <- getMonotonicTime
  check "safe calls: rawOpenRead refuses a FIFO without waiting for a writer"
    (either (("not a regular file" `isInfixOf`) . show) (const False) rf && t1 - t0 < 2)
  rd <- ioTry (rawOpenRead root)
  check "safe calls: rawOpenRead refuses a folder" (either (const True) (const False) rd)
  createFileLink f (root </> "link-to-f")
  rl <- ioTry (rawOpenRead (root </> "link-to-f"))
  check "safe calls: rawOpenRead does not follow a final link" (either (const True) (const False) rl)
  -- removeFileSafe unlinks a link, never what it points to
  createDirectoryIfMissing True (root </> "keep")
  writeFile (root </> "keep" </> "k.txt") "k"
  createDirectoryLink (root </> "keep") (root </> "dirlink")
  removeFileSafe (root </> "dirlink")
  removeFileSafe (root </> "link-to-f")
  linkGone <- not <$> doesPathExist (root </> "dirlink")
  kept <- doesFileExist (root </> "keep" </> "k.txt")
  fStill <- doesFileExist f
  check "safe calls: removeFileSafe removes links, not their targets" (linkGone && kept && fStill)
  missing <- ioTry (removeFileSafe (root </> "no-such"))
  check "safe calls: a missing file is a does-not-exist error" (either isDoesNotExistError (const False) missing)
  -- removeDirSafe: empty folders only
  full <- ioTry (removeDirSafe (root </> "keep"))
  createDirectoryIfMissing True (root </> "empty")
  removeDirSafe (root </> "empty")
  emptyGone <- not <$> doesPathExist (root </> "empty")
  check "safe calls: removeDirSafe removes an empty folder and refuses a full one"
    (either (const True) (const False) full && emptyGone)
  -- renamePathSafe: a file and a folder; across file systems an error
  -- 'isCrossDevice' knows (when the scratch area is a file system of its own)
  renamePathSafe f (root </> "g.bin")
  renamePathSafe (root </> "keep") (root </> "kept")
  moved <- (&&) <$> doesFileExist (root </> "g.bin") <*> doesFileExist (root </> "kept" </> "k.txt")
  check "safe calls: renamePathSafe renames files and folders" moved
  pid <- getProcessID
  let other = "/dev/shm/cmedit-safe-rename-" ++ show pid
  shm <- doesDirectoryExist "/dev/shm"
  when shm $ do
    writeFile other "x"
    rx <- ioTry (renamePathSafe other (root </> "from-shm"))
    _ <- ioTry (removeFile other)
    _ <- ioTry (removeFile (root </> "from-shm"))
    case rx of
      Left e -> check "safe calls: a rename across file systems is recognised as one" (isCrossDevice e)
      Right () -> putStrLn "  (fileops: /dev/shm is on the scratch area's file system; cross-device rename check skipped)"
  -- removeTreeSafe: everything under it, links unlinked as themselves
  createDirectoryIfMissing True (root </> "tree" </> "a" </> "b")
  writeFile (root </> "tree" </> "a" </> "b" </> "deep.txt") "d"
  writeFile (root </> "tree" </> "top.txt") "t"
  createDirectoryLink (root </> "kept") (root </> "tree" </> "a" </> "out")
  createFileLink (root </> "g.bin") (root </> "tree" </> "glink")
  removeTreeSafe (root </> "tree")
  treeGone <- not <$> doesPathExist (root </> "tree")
  outside <- (&&) <$> doesFileExist (root </> "kept" </> "k.txt") <*> doesFileExist (root </> "g.bin")
  check "safe calls: removeTreeSafe removes a tree and nothing its links point to" (treeGone && outside)
