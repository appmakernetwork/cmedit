{-# LANGUAGE OverloadedStrings #-}
-- | Tests for plan 0050 section 5 (folder view polish) and the review fixes
-- that came with it: naming in place ("Cmedit.InlineEdit" and the hub's
-- state machine), git status badges ("Cmedit.GitStatus": the porcelain
-- parser, the mapping onto a folder's tiles, the badges drawn), the
-- type-ahead display, the dialog's "first key replaces" surviving a click's
-- release, and the safe tree delete's real errors.
--
-- Spec.hs calls 'folderPolishSpec' with its own @check@.
module FolderPolishSpec (folderPolishSpec) where

import Control.Exception (SomeException, try, finally)
import qualified Data.Array as A
import qualified Data.ByteString.Char8 as BS8
import qualified Data.ByteString as BS
import qualified Data.Text.Encoding as TE
import Data.List (isInfixOf)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust, isNothing)
import qualified Data.Text as T
import System.Directory
  ( createDirectoryIfMissing, getHomeDirectory, removePathForcibly
  , getPermissions, setPermissions, setOwnerSearchable, doesDirectoryExist, canonicalizePath )
import System.FilePath ((</>))
import System.IO.Error (isPermissionError, isAlreadyExistsError)
import System.Exit (ExitCode(..))
import System.Process (readCreateProcessWithExitCode, proc, CreateProcess(..))
import Control.Monad (when)
import Data.IORef (newIORef, modifyIORef, readIORef)
import Cmedit.Term (pathIdentity, renameNoReplaceSafe)

import Cmedit.ConfigFile (defaultConfig, Config(..))
import Cmedit.Dialog (Dialog(..), Field(..), mkFind)
import qualified Cmedit.DirView as DV
import Cmedit.Editor
import Cmedit.EditorState (Layout(..), computeLayout, Hint(..), hintItems, TileLook(..), dirTileLook)
import Cmedit.EditorEdit (dirViewStatus)
import Cmedit.FileCopy (removeTreeSafe)
import Cmedit.Render (Screen(..), renderEditor, dirPixelLabel)
import Cmedit.Types
import Cmedit.ConfigFile (FolderSort(..), FolderLayout(..))
import Cmedit.DirView (DetailCol(..), Grid(..), ListItem(..))
import Data.Time (UTCTime(..), fromGregorian)
import Cmedit.GitStatus
import Cmedit.InlineEdit (InlineEdit(..), InlineCommit(..), IEField(..), RenameCheck(..), renameCheck)
import Cmedit.Menu (MenuAction(..))
import qualified Cmedit.InlineEdit as IE

folderPolishSpec :: (String -> Bool -> IO ()) -> IO ()
folderPolishSpec check = do
  fieldTests check
  nameTests check
  inlineTests check
  porcelainTests check
  badgeTests check
  typeAheadTests check
  dialogPristineTests check
  removeTreeTests check
  renameTests check
  hostileGitTests check
  withSection4Tests check

------------------------------------------------------------------------------
-- Fixtures

listing :: [(FilePath, Bool, Maybe Integer)]
listing =
  [ ("/w/proj/src", True, Nothing)
  , ("/w/proj/README.md", False, Just 120)
  , ("/w/proj/docs", True, Nothing)
  , ("/w/proj/main.hs", False, Just 4000)
  , ("/w/proj/makefile", False, Just 10)
  , ("/w/proj/photo.JPG", False, Just 900000)
  ]

gfxEd :: Editor
gfxEd = setCellPx (10, 20) (setGfxCaps True False False (newEditor (40, 120) defaultConfig))

withView :: Editor
withView =
  let (ed1, _) = openFolderView "/w/proj" gfxEd
  in dirViewLoaded "/w/proj" listing ed1

-- the same with labels as cell text (folder-font = terminal)
cellView :: Editor
cellView = withView { edConfig = (edConfig withView) { cfgFolderFont = False } }

-- a terminal with no pictures at all: tiles, labels and badges in cells
plainView :: Editor
plainView =
  let (ed1, _) = openFolderView "/w/proj" (newEditor (40, 120) defaultConfig)
  in dirViewLoaded "/w/proj" listing ed1

pressE :: Key -> Editor -> Editor
pressE k = fst . update k

typeS :: String -> Editor -> Editor
typeS s ed = foldl (flip pressE) ed (map KChar s)

selectName :: String -> Editor -> Editor
selectName n ed = case edDirView ed of
  Just dv -> case [ i | (i, e) <- zip [0 ..] (foldr (:) [] (DV.dvShown dv)), T.unpack (deName e) == n ] of
    (i : _) -> ed { edDirView = Just dv { dvSel = i } }
    [] -> ed
  Nothing -> ed

selName :: Editor -> Maybe String
selName ed = edDirView ed >>= DV.dvSelected >>= Just . T.unpack . deName

names :: Editor -> [String]
names ed = maybe [] (\dv -> [ T.unpack (deName e) | e <- foldr (:) [] (DV.dvShown dv) ]) (edDirView ed)

-- the screen's rows as text (one character per cell)
screenText :: Screen -> String
screenText scr = unlines [ [ cellChar (scrCells scr A.! (r * scrW scr + c)) | c <- [0 .. scrW scr - 1] ]
                         | r <- [0 .. scrH scr - 1] ]

cellCharAt :: Screen -> Int -> Int -> Char
cellCharAt scr r c = cellChar (scrCells scr A.! (r * scrW scr + c))

------------------------------------------------------------------------------

fieldTests :: (String -> Bool -> IO ()) -> IO ()
fieldTests check = do
  let f0 = IE.mkIEField "report.final.txt" (0, 12)
  check "inline field: the stem of report.final.txt is selected"
    (IE.ieSelectedText f0 == "report.final")
  check "inline field: typing replaces the selection"
    (iefText (IE.ieInsertText "summary" f0) == "summary.txt")
  let f1 = IE.ieMoveEnd False f0
  check "inline field: End drops the selection, caret at the end"
    (not (IE.ieHasSelection f1) && iefCur f1 == T.length "report.final.txt")
  check "inline field: Backspace deletes one character"
    (iefText (IE.ieBackspace f1) == "report.final.tx")
  check "inline field: Shift+Home extends to the start"
    (IE.ieSelectedText (IE.ieMoveHome True f1) == "report.final.txt")
  check "inline field: Ctrl+Left stops at a word start"
    (iefCur (IE.ieWordLeft False f1) < iefCur f1 && iefCur (IE.ieWordLeft False f1) > 0)
  check "inline field: Ctrl+W deletes the word before the caret"
    (T.length (iefText (IE.ieDeleteWordLeft f1)) < 16)
  check "inline field: a paste drops control characters (no newlines in a name)"
    (IE.cleanPaste "a\nb\tc\x1b" == "abc")
  let wide = IE.mkIEField "\x65e5\x672c\x8a9e.md" (0, 3)
  check "inline field: a wide name's stem is three characters"
    (IE.ieSelectedText wide == "\x65e5\x672c\x8a9e")
  check "inline field: cut takes the selection out"
    (iefText (IE.ieCutSelection f0) == ".txt")

nameTests :: (String -> Bool -> IO ()) -> IO ()
nameTests check = do
  check "stem: main.hs ends before the dot" (IE.stemEnd "main.hs" == 4)
  check "stem: a dot-file is all stem" (IE.stemEnd ".bashrc" == 7)
  check "stem: a trailing dot is all stem" (IE.stemEnd "notes." == 6)
  check "stem: the last dot counts" (IE.stemEnd "a.tar.gz" == 5)
  check "stem: no dot, the whole name" (IE.stemEnd "Makefile" == 8)
  let ok = either (const False) (const True)
  check "names: empty refused" (not (ok (IE.validateNameFor False "")))
  check "names: spaces only refused on Windows, a legal name on POSIX"
    (not (ok (IE.validateNameFor True "   ")) && ok (IE.validateNameFor False "   "))
  check "names: leading and trailing spaces are kept legal on POSIX"
    (ok (IE.validateNameFor False " a ") && not (ok (IE.validateNameFor True "a ")))
  check "names: Windows reserves CONIN$ and CONOUT$ (any case, any extension)"
    (not (ok (IE.validateNameFor True "CONIN$")) && not (ok (IE.validateNameFor True "conout$.txt"))
      && ok (IE.validateNameFor False "CONIN$"))
  check "names: Windows measures in UTF-16 units (255 astral characters are 510 units)"
    (not (ok (IE.validateNameFor True (T.replicate 128 "\x1F600")))
      && ok (IE.validateNameFor True (T.replicate 127 "\x1F600"))
      && ok (IE.validateNameFor True (T.replicate 255 "\x65e5")))
  check "names: . and .. refused" (not (ok (IE.validateNameFor False ".")) && not (ok (IE.validateNameFor False "..")))
  check "names: a slash refused" (not (ok (IE.validateNameFor False "a/b")))
  check "names: a control character refused" (not (ok (IE.validateNameFor False "a\nb")))
  check "names: a colon is fine on POSIX, refused on Windows"
    (ok (IE.validateNameFor False "a:b") && not (ok (IE.validateNameFor True "a:b")))
  check "names: Windows reserves CON and com1.txt"
    (not (ok (IE.validateNameFor True "CON")) && not (ok (IE.validateNameFor True "com1.txt")))
  check "names: Windows refuses a trailing dot" (not (ok (IE.validateNameFor True "x.")))
  check "names: 255 bytes is fine, 256 is too long"
    (ok (IE.validateNameFor False (T.replicate 255 "a")) && not (ok (IE.validateNameFor False (T.replicate 256 "a"))))
  check "names: the byte limit counts UTF-8 (86 CJK characters are 258 bytes)"
    (not (ok (IE.validateNameFor False (T.replicate 86 "\x65e5"))))
  check "new name: untitled.txt when free" (IE.defaultNewName False ["a"] == "untitled.txt")
  check "new name: the next number when taken, ignoring case"
    (IE.defaultNewName False ["Untitled.TXT", "untitled 2.txt"] == "untitled 3.txt")
  check "new name: New Folder, New Folder 2" (IE.defaultNewName True ["New Folder"] == "New Folder 2")

inlineTests :: (String -> Bool -> IO ()) -> IO ()
inlineTests check = do
  -- F2 on a file: its stem selected, the label replaced by the field
  let onMain = selectName "main.hs" withView
      r1 = pressE (KFn 2 noMods) onMain
  check "inline: F2 starts an edit of the selected tile's name"
    (maybe False (\ie -> IE.ieText ie == "main.hs" && IE.ieSelectedText (ieField ie) == "main") (edInline r1))
  check "inline: the field has a rectangle on the tile's label row" (isJust (inlineFieldRect r1))
  let (_, effsT) = update KEnter (typeS "app" r1)
  check "inline: typing replaces the stem; Enter renames main.hs to app.hs"
    (any (\e -> case e of EffInlineCommit (ICRename "/w/proj/main.hs" "/w/proj/app.hs") -> True; _ -> False) effsT)
  let (rEsc, effsEsc) = update KEsc (typeS "zzz" r1)
  check "inline: Esc cancels: no effect, no edit" (isNothing (edInline rEsc) && null [ () | EffInlineCommit _ <- effsEsc ])
  let (rSame, effsSame) = update KEnter r1
  check "inline: Enter on the unchanged name just ends the edit"
    (isNothing (edInline rSame) && null [ () | EffInlineCommit _ <- effsSame ])
  let (rBad, effsBad) = update KEnter (typeS "a/b" (pressE (KCtrlChar 'a') r1))
  check "inline: a refused name keeps the field open with the reason"
    (maybe False (\ie -> not (T.null (ieNote ie))) (edInline rBad) && null [ () | EffInlineCommit _ <- effsBad ])
  -- F2 on a folder: the whole name
  let rDir = pressE (KFn 2 noMods) (selectName "docs" withView)
  check "inline: a folder's whole name is selected"
    (maybe False (\ie -> IE.ieSelectedText (ieField ie) == "docs") (edInline rDir))
  -- keys go to the field: Space is a space, '/' a character, no type-ahead
  let rSp = pressE (KChar ' ') r1
  check "inline: Space types a space (no Quick Look)"
    (maybe False ((== " .hs") . IE.ieText) (edInline rSp) && isNothing (edQuickLook rSp))
  -- the driver's answers
  let busy = fst (update KEnter (typeS "app" r1))
      refused = inlineRefused "that name is taken" busy
  check "inline: a commit marks the edit busy until the driver answers"
    (maybe False ieBusy (edInline busy))
  check "inline: a refusal keeps the field open, not busy, with the reason"
    (maybe False (\ie -> not (ieBusy ie) && ieNote ie == "that name is taken") (edInline refused))
  check "inline: the refused field still has the typed name" (maybe False ((== "app.hs") . IE.ieText) (edInline refused))
  check "inline: a success ends the edit" (isNothing (edInline (inlineCommitted busy)))
  -- New File: a placeholder, nothing created until Enter
  let rNew = pressE (KInsert noMods) onMain
  check "inline: Ins shows a placeholder untitled.txt, selected, its stem selected"
    ("untitled.txt" `elem` names rNew && selName rNew == Just "untitled.txt"
      && maybe False (\ie -> IE.ieSelectedText (ieField ie) == "untitled") (edInline rNew))
  let newTxt = screenText (renderEditor rNew)
      newStatus = maybe "" dirViewStatus (edDirView rNew)
  check "inline: the placeholder is not counted (2 folders, 4 files; no 8/8 position)"
    ("2 folders, 4 files" `isInfixOf` newTxt && not ("/8" `isInfixOf` newStatus) && not ("/7" `isInfixOf` newStatus))
  check "inline: real tiles count 7 around the placeholder (the second tile is 2/7)"
    (maybe False (\dv -> "2/7" `isInfixOf` dirViewStatus dv { dvSel = 1 }) (edDirView rNew))
  -- by date, newest first, the placeholder (the newest) leads the files:
  -- the tile after it has the placeholder's own number
  let rNewDate = pressE (KInsert noMods) (fst (runAction MAFolderSortDate onMain))
  check "inline: a tile after the placeholder counts it out"
    (maybe False (\dv -> case DV.indexOfPath (maybe "" dePath (dvPhantom dv)) dv of
                          Just i | i + 1 < DV.dvShownCount dv ->
                            (show (i + 1) ++ "/7") `isInfixOf` dirViewStatus dv { dvSel = i + 1 }
                          _ -> False) (edDirView rNewDate))
  let rNewEsc = pressE KEsc rNew
  check "inline: Esc on a new file leaves nothing: the placeholder goes, the selection returns"
    ("untitled.txt" `notElem` names rNewEsc && selName rNewEsc == Just "main.hs")
  let (_, effsNew) = update KEnter (typeS "todo" rNew)
  check "inline: Enter creates the new file under its typed name"
    (any (\e -> case e of EffInlineCommit (ICCreate "/w/proj/todo.txt" False) -> True; _ -> False) effsNew)
  let rNewDir = pressE (KCtrlShiftChar 'n') withView
      (_, effsNewDir) = update KEnter (typeS "build" rNewDir)
  check "inline: Ctrl+Shift+N names a new folder; typing replaces New Folder"
    (any (\e -> case e of EffInlineCommit (ICCreate "/w/proj/build" True) -> True; _ -> False) effsNewDir)
  check "inline: the new folder's placeholder sorts among the folders"
    (take 4 (names rNewDir) == ["..", "docs", "New Folder", "src"])
  -- a click elsewhere commits
  let lo = computeLayout r1
      clickAway = KMouse (MouseEvent MBLeft (loTextLeft lo + 2) (loTextTop lo + loTextHeight lo - 1) True False noMods 1 Nothing)
      (_, effsClick) = update clickAway (typeS "lib" r1)
  check "inline: a click elsewhere commits the name"
    (any (\e -> case e of EffInlineCommit (ICRename _ "/w/proj/lib.hs") -> True; _ -> False) effsClick)
  -- keys the field has no use for are swallowed: they never commit
  let typed = typeS "x" r1
      noCommit effs = null [ () | EffInlineCommit _ <- effs ]
      stillX e = maybe False ((== "x.hs") . IE.ieText) (edInline e)
      swallowed k = let (e, effs) = update k typed in noCommit effs && stillX e && null effs
  check "inline: F5 is swallowed (no commit, no refresh)" (swallowed (KFn 5 noMods))
  check "inline: PgDn is swallowed" (swallowed (KPageDown noMods))
  check "inline: Ctrl+S, Ctrl+O, Ctrl+Q, Alt+F are swallowed"
    (all swallowed [KCtrlChar 's', KCtrlChar 'o', KCtrlChar 'q', KAltChar 'f'])
  check "inline: F2 again just selects the name" (let (e, effs) = update (KFn 2 noMods) typed
                                                   in noCommit effs && maybe False ((== "x.hs") . IE.ieSelectedText . ieField) (edInline e))
  let undone = pressE (KCtrlChar 'z') (typeS "yz" typed)
  check "inline: Ctrl+Z restores the original name, still editing"
    (maybe False ((== "main.hs") . IE.ieText) (edInline undone))
  let atMid = pressE (KArrow DLeft noMods) (pressE (KArrow DLeft noMods) (pressE (KEnd noMods) r1))
  check "inline: Ctrl+U deletes to the start of the name"
    (maybe False ((== "hs") . IE.ieText) (edInline (pressE (KCtrlChar 'u') atMid)))
  check "inline: Ctrl+K deletes to the end of the name"
    (maybe False ((== "main.") . IE.ieText) (edInline (pressE (KCtrlChar 'k') atMid)))
  check "inline: Tab commits" (not (noCommit (snd (update KTab typed))))
  -- the menu bar: F10 opens it without committing; Edit > Paste reaches the field
  let (inMenu, effsF10) = update (KFn 10 noMods) typed
  check "inline: F10 opens the menus and the edit waits (no commit)"
    (edFocus inMenu == FMenu && noCommit effsF10 && stillX inMenu)
  let (_, effsMP) = runAction MAPaste typed
  check "inline: Edit > Paste asks the clipboard for the field"
    (any (\e -> case e of EffPaste -> True; _ -> False) effsMP && not (any (\e -> case e of EffPlanFileOp {} -> True; _ -> False) effsMP))
  check "inline: Edit > Select All selects the whole name"
    (maybe False ((== "x.hs") . IE.ieSelectedText . ieField) (edInline (fst (runAction MASelectAll typed))))
  -- a dialog in front (an async one, say): keys go to it, the edit waits
  let dlg = typed { edDialog = Just (mkFind "" False False), edFocus = FDialog }
      (inDlg, effsDlg) = update (KChar 'q') dlg
  check "inline: a dialog in front suspends the edit; its keys never commit"
    (noCommit effsDlg && stillX inDlg)
  let back = typeS "w" (pressE KEsc inDlg)
  check "inline: the edit resumes when the dialog closes"
    (isNothing (edDialog back) && maybe False ((== "xw.hs") . IE.ieText) (edInline back))
  -- the folder view moving on cancels the edit (never commits it)
  let (moved, effsMoved) = openFolderView "/w/other" typed
      movedOn = pressE (KArrow DDown noMods) (dirViewLoaded "/w/other" [("/w/other/a", False, Just 1)] moved)
  check "inline: the folder view moving on cancels with a status, nothing committed"
    (noCommit effsMoved && isNothing (edInline movedOn) && "Not renamed" `T.isInfixOf` edStatus movedOn)
  -- the file disappears while its name is edited
  let relisted = dirViewLoaded "/w/proj" (filter (\(p, _, _) -> p /= "/w/proj/main.hs") listing) typed
  check "inline: a listing without the file ends its rename with a status"
    (isNothing (edInline relisted) && "no longer there" `T.isInfixOf` edStatus relisted)
  check "inline: a listing that still has it keeps the edit"
    (stillX (dirViewLoaded "/w/proj" listing typed))
  let gone = inlineGone "main.hs is no longer there; nothing was renamed" (fst (update KEnter typed))
  check "inline: the driver's does-not-exist answer ends the edit"
    (isNothing (edInline gone) && "no longer there" `T.isInfixOf` edStatus gone)
  -- a name that is not valid UTF-8: unchanged, it is never renamed
  let badL = listing ++ [("/w/proj/bad\xDCFF.txt", False, Just 3)]
      badV = dirViewLoaded "/w/proj" badL (fst (openFolderView "/w/proj" gfxEd))
      rBadN = pressE (KFn 2 noMods) (selectName "bad\xFFFD.txt" badV)
  check "inline: F2 works on a name that is not valid UTF-8" (isJust (edInline rBadN))
  check "inline: Enter on that unchanged name renames nothing"
    (noCommit (snd (update KEnter rBadN)) && isNothing (edInline (pressE KEnter rBadN)))
  check "inline: nor after typing and Ctrl+Z"
    (noCommit (snd (update KEnter (pressE (KCtrlChar 'z') (typeS "q" rBadN)))))
  check "inline: a new name for it renames the raw path"
    (any (\e -> case e of EffInlineCommit (ICRename "/w/proj/bad\xDCFF.txt" "/w/proj/good.txt") -> True; _ -> False)
      (snd (update KEnter (typeS "good" rBadN))))
  -- the New Folder shortcut is shown only where it can arrive
  let ctxLabels e = [ T.unpack k | Just dv <- [edDirView e], CtxItem _ k _ <- dirCtxEntries e dv False ]
  check "inline: Ctrl+Shift+N is offered only with the kitty keyboard protocol"
    ("Ctrl+Shift+N" `notElem` ctxLabels withView && "Ctrl+Shift+N" `elem` ctxLabels withView { edKittyKeys = True })
  -- the label is not drawn twice: the cell label of the edited tile is the field
  let cellR = pressE (KFn 2 noMods) (selectName "main.hs" cellView)
      txt = screenText (renderEditor (typeS "renamed" cellR))
  check "inline: the field shows the typed name in the label row"
    ("renamed.hs" `isInfixOf` txt && not ("main.hs" `isInfixOf` txt))
  check "inline: the hint bar offers Create/Rename and Cancel"
    ("Cancel" `isInfixOf` txt)
  -- the pixel label is hidden for the edited tile
  let dvR = maybe (error "view") id (edDirView r1)
      mainE = head [ e | e <- foldr (:) [] (DV.dvShown dvR), deName e == "main.hs" ]
  check "inline: the edited tile's pixel label is not drawn" (not (dirPixelLabel r1 dvR mainE))
  -- Ctrl+V asks for the clipboard; the paste lands in the field
  let (_, effsV) = update (KCtrlChar 'v') r1
  check "inline: Ctrl+V pastes text (asks the clipboard), never files"
    (any (\e -> case e of EffPaste -> True; _ -> False) effsV
      && not (any (\e -> case e of EffPlanFileOp {} -> True; _ -> False) effsV))
  check "inline: a pasted name replaces the selection"
    (maybe False ((== "pasted.hs") . IE.ieText) (edInline (applyPaste "pasted" r1)))

porcelainTests :: (String -> Bool -> IO ()) -> IO ()
porcelainTests check = do
  let out = BS8.pack (concat
        [ " M src/a.hs\0"
        , "A  new file.txt\0"
        , "R  docs/new name.md\0docs/old.md\0"
        , "?? notes\nwith newline.txt\0"
        , "!! build/\0"
        , "UU conflict.hs\0"
        , "?? half" ])                       -- cut short: no NUL
      ents = parsePorcelainZ out
  check "porcelain: five records and the unfinished one dropped" (length ents == 6)
  check "porcelain: a rename's original path is consumed, not a record"
    (any (\e -> gePath e == "docs/new name.md" && geOrig e == Just "docs/old.md") ents
      && not (any ((== "docs/old.md") . gePath) ents))
  check "porcelain: a newline in a name survives -z"
    (any ((== "notes\nwith newline.txt") . gePath) ents)
  check "porcelain: spaces in a name survive" (any ((== "new file.txt") . gePath) ents)
  check "classify: work-tree change modified, index-only added"
    (classifyXY ' ' 'M' == Just GkModified && classifyXY 'A' ' ' == Just GkAdded && classifyXY 'M' 'M' == Just GkModified)
  check "classify: ?? untracked, !! ignored, UU and AA conflicts"
    (classifyXY '?' '?' == Just GkUntracked && classifyXY '!' '!' == Just GkIgnored
      && classifyXY 'U' 'U' == Just GkConflict && classifyXY 'A' 'A' == Just GkConflict)
  check "classify: a staged rename is added" (classifyXY 'R' ' ' == Just GkAdded)
  check "relDirIn: the folder's components below the top"
    (relDirIn "/r" "/r/a/b" == Just ["a", "b"] && relDirIn "/r" "/r" == Just [] && relDirIn "/r" "/s" == Nothing)
  -- mapping onto the tiles of the top folder and of a subfolder
  let recs = [ (GkModified, "src/a.hs"), (GkAdded, "README.md"), (GkUntracked, "tmp/")
             , (GkIgnored, "build/"), (GkIgnored, "src/x.o"), (GkConflict, "lib/deep/c.hs")
             , (GkUntracked, "src/new.hs"), (GkModified, "src") ]
      (top, allTop) = gitMarksFor "" recs
  check "marks: a file's own badge" (M.lookup "README.md" top == Just (GitBadge GkAdded False))
  check "marks: a folder with changes inside gets an aggregate (the highest kind)"
    (M.lookup "lib" top == Just (GitBadge GkConflict True))
  check "marks: a folder's own record wins over what is inside it"
    (M.lookup "src" top == Just (GitBadge GkModified False))
  check "marks: an untracked folder is untracked; an ignored one ignored"
    (M.lookup "tmp" top == Just (GitBadge GkUntracked False) && M.lookup "build" top == Just (GitBadge GkIgnored False))
  check "marks: nothing marks the whole top folder" (isNothing allTop)
  let (sub, _) = gitMarksFor "src/" recs
  check "marks: in src/ the files carry their own badges"
    (M.lookup "a.hs" sub == Just (GitBadge GkModified False) && M.lookup "new.hs" sub == Just (GitBadge GkUntracked False)
      && M.lookup "x.o" sub == Just (GitBadge GkIgnored False))
  check "marks: ignored files deeper inside do not mark a folder"
    (isNothing (M.lookup "deep" (fst (gitMarksFor "lib/" [(GkIgnored, "lib/deep/a.o")]))))
  let (inTmp, allTmp) = gitMarksFor "tmp/x/" recs
  check "marks: inside an untracked folder every tile is untracked"
    (M.null inTmp && allTmp == Just GkUntracked)
  let gm = GitMarks M.empty allTmp "/r/.git/index" False
  check "marks: badgeIn falls back to the folder-wide state"
    (badgeIn gm "anything" == Just (GitBadge GkUntracked False))
  check "badges: letters" (map badgeLetter [GkModified, GkAdded, GkUntracked, GkConflict] == "MAU!")
  check "git args: verbatim NUL-ended paths, no optional locks, no fsmonitor, only this folder"
    (all (`elem` gitSafety) ["--no-optional-locks", "core.fsmonitor=", "safe.bareRepository=explicit", "--no-pager"]
      && all (`elem` gitArgs) ["-z", "--porcelain=v1", "--ignored=matching", "--ignore-submodules=all", "--no-renames"]
      && take 2 (reverse gitArgs) == [".", "--"])
  -- the repository's filters: read with their scopes, switched off unless the user's own
  let cfgOut = BS8.pack (concat
        [ "local\0filter.pwn.clean\nsh -c evil\0"
        , "global\0filter.lfs.process\ngit-lfs filter-process\0"
        , "local\0filter.a.b.process\nx\0"
        , "worktree\0filter.Mixed.smudge\ny\0"
        , "system\0filter.sys.clean\nz\0"
        , "local\0filter.pwn.required\ntrue\0" ])
  check "filters: repository-defined names (local, worktree, dotted) are switched off; the user's are kept"
    (untrustedFilters cfgOut == Just ["Mixed", "a.b", "pwn"])
  check "filters: a local redefinition of a global filter is switched off too"
    (untrustedFilters (BS8.pack "global\0filter.lfs.clean\nok\0local\0filter.lfs.process\nevil\0") == Just ["lfs"])
  check "filters: a name -c cannot express (an =) means no status at all"
    (untrustedFilters (BS8.pack "local\0filter.a=b.clean\nx\0") == Nothing)
  check "filters: too many names means no status at all"
    (untrustedFilters (BS8.pack (concat [ "local\0filter.f" ++ show i ++ ".clean\nx\0" | i <- [1 .. 65 :: Int] ])) == Nothing)
  check "filters: none defined, nothing to switch off" (untrustedFilters "" == Just [])
  -- names that would not reach git byte for byte: no status at all
  let local nm = BS.concat ["local\0filter.", nm, ".clean\nx\0"]
  check "filters: a non-ASCII name (\233 in UTF-8) fails closed"
    (untrustedFilters (local (TE.encodeUtf8 "\233")) == Nothing)
  check "filters: a CJK name fails closed" (untrustedFilters (local (TE.encodeUtf8 "\x6f22")) == Nothing)
  check "filters: a name with raw bytes (x\\xff\\xfe) fails closed"
    (untrustedFilters (local (BS.pack [0x78, 0xff, 0xfe])) == Nothing)
  check "filters: a tab or DEL in a name fails closed"
    (untrustedFilters (local "a\tb") == Nothing && untrustedFilters (local "a\x7f") == Nothing)
  check "filters: quotes, backslashes, spaces or wildcards in a name fail closed (Windows argv quoting)"
    (all (\nm -> untrustedFilters (local nm) == Nothing) ["a\"b", "a\\b", "a b", "a*b", "a?b", "a'b", "$(x)"])
  check "filters: ordinary names (lfs, git-crypt, a.b, x_y+z@v/w) pass"
    (untrustedFilters (BS.concat (map local ["lfs", "git-crypt", "a.b", "x_y+z@v/w"])) == Just ["a.b", "git-crypt", "lfs", "x_y+z@v/w"])
  check "filters: each is emptied and made optional"
    (filterOverrides ["pwn"] == ["-c", "filter.pwn.clean=", "-c", "filter.pwn.smudge=", "-c", "filter.pwn.process=", "-c", "filter.pwn.required=false"])

badgeTests :: (String -> Bool -> IO ()) -> IO ()
badgeTests check = do
  let gm = GitMarks (M.fromList [ ("main.hs", GitBadge GkModified False), ("src", GitBadge GkAdded True)
                                , ("photo.JPG", GitBadge GkIgnored False) ]) Nothing "/w" False
      landed = gitLanded "/w/proj" (GitOk gm) cellView
      dv = maybe (error "view") id (edDirView landed)
      entry n = head [ e | e <- foldr (:) [] (DV.dvShown dv), T.unpack (deName e) == n ]
  check "git: gitWant names the folder in front" (gitWant cellView == Just "/w/proj")
  check "git: off in the settings, nothing is asked"
    (isNothing (gitWant cellView { edConfig = (edConfig cellView) { cfgFolderGit = False } }))
  check "git: a landed status gives the tiles their badges"
    (gitBadgeOf landed dv (entry "main.hs") == Just (GitBadge GkModified False)
      && gitBadgeOf landed dv (entry "src") == Just (GitBadge GkAdded True)
      && isNothing (gitBadgeOf landed dv (entry "README.md")))
  check "git: a status for another folder is dropped"
    (isNothing (dvGit =<< edDirView (gitLanded "/elsewhere" (GitOk gm) cellView)))
  check "git: not a repository, no badges"
    (isNothing (dvGit =<< edDirView (gitLanded "/w/proj" GitNoRepo landed)))
  let off = landed { edConfig = (edConfig landed) { cfgFolderGit = False } }
  check "git: the setting off hides the badges" (isNothing (gitBadgeOf off dv (entry "main.hs")))
  let landedP = gitLanded "/w/proj" (GitOk gm) plainView
      dvP = maybe (error "view") id (edDirView landedP)
      scr = renderEditor landedP
      g = dirGrid landedP dvP
      at n = head [ rect | (_, e, rect) <- DV.visibleTiles g dvP, T.unpack (deName e) == n ]
      -- the label row is the one below the picture box: find the name there
      labelRow n = let (r, c, w, h) = at n
                   in head ([ row | row <- [r .. r + h - 1]
                              , n `isInfixOf` [ cellCharAt scr row col | col <- [c .. c + w - 1] ] ] ++ [r + h - 1])
      badgeAt n = let (_, c, w, _) = at n in cellCharAt scr (labelRow n) (c + w - 1)
  check "git: a modified file's label row ends in M" (badgeAt "main.hs" == 'M')
  check "git: a folder with staged changes inside shows a dot" (badgeAt "src" == '\x25cf')
  check "git: an ignored file has no letter (it is dimmed instead)" (badgeAt "photo.JPG" /= 'I')
  check "git: a clean file has no badge" (badgeAt "README.md" == ' ')
  check "git: the parent tile has no badge"
    (isNothing (gitBadgeOf landed dv (head (foldr (:) [] (DV.dvShown dv)))))

typeAheadTests :: (String -> Bool -> IO ()) -> IO ()
typeAheadTests check = do
  let t1 = typeS "ma" withView
  check "type-ahead: typing goes to the first name starting with it" (selName t1 == Just "main.hs")
  check "type-ahead: the typed text is kept" (fmap taText (edTypeAhead t1) == Just "ma")
  let t2 = typeS "k" t1
  check "type-ahead: more letters narrow it (mak: makefile)" (selName t2 == Just "makefile")
  let txt = screenText (renderEditor t2)
  check "type-ahead: the counts line shows what was typed" ("Go to: mak" `isInfixOf` txt)
  let gen = edTypeAheadGen t2
      expired = typeAheadExpire gen t2
  check "type-ahead: the timer's expiry clears it" (isNothing (edTypeAhead expired))
  check "type-ahead: a stale timer does not" (isJust (edTypeAhead (typeAheadExpire (gen - 1) t2)))
  check "type-ahead: the counts line is back after expiry"
    (not ("Go to:" `isInfixOf` screenText (renderEditor expired)))
  let tNo = typeS "zq" withView
  check "type-ahead: no match keeps the selection and says so"
    (selName tNo == selName withView && maybe False (not . taMatched) (edTypeAhead tNo)
      && "no name starts with that" `isInfixOf` screenText (renderEditor tNo))
  let tArrow = pressE (KArrow DRight noMods) t1
  check "type-ahead: another key ends it" (isNothing (edTypeAhead tArrow))
  check "type-ahead: the driver's due generation follows each letter"
    (typeAheadDue t2 == Just gen && typeAheadDue expired == Nothing)
  check "type-ahead: Space still opens Quick Look" (isJust (edQuickLook (pressE (KChar ' ') withView)))
  let (tEsc, effsEsc) = update KEsc t1
  check "type-ahead: Esc only ends it (selection kept, nothing else done)"
    (isNothing (edTypeAhead tEsc) && selName tEsc == Just "main.hs" && null effsEsc)
  let qlTyped = typeS "ma" (pressE (KChar ' ') withView)
      qlEsc = pressE KEsc qlTyped
  check "type-ahead: in Quick Look, the first Esc ends the type-ahead and keeps the panel"
    (isJust (edTypeAhead qlTyped) && isNothing (edTypeAhead qlEsc) && isJust (edQuickLook qlEsc))
  let tSp = pressE (KChar ' ') t1
  check "type-ahead: a Space after letters continues the name (no Quick Look)"
    (fmap taText (edTypeAhead tSp) == Just "ma " && isNothing (edQuickLook tSp))
  let tDot = typeS "README." withView
  check "type-ahead: a dot after letters continues the name (no hidden-files toggle)"
    (fmap taText (edTypeAhead tDot) == Just "README." && selName tDot == Just "README.md")

dialogPristineTests :: (String -> Bool -> IO ()) -> IO ()
dialogPristineTests check = do
  let ed0 = (newEditor (24, 80) defaultConfig) { edDialog = Just (mkFind "seeded" False False), edFocus = FDialog }
      release = KMouse (MouseEvent MBLeft 10 3 False False noMods 1 Nothing)
      motion = KMouse (MouseEvent MBNone 11 3 True True noMods 1 Nothing)
      afterRelease = pressE (KChar 'x') (pressE motion (pressE release ed0))
  check "dialog: the click's release does not end the first-key-replaces window"
    (maybe False (\d -> map fText (dlgFields d) == ["x"]) (edDialog afterRelease))
  let afterKey = pressE (KChar 'y') (pressE (KArrow DRight noMods) ed0)
  check "dialog: a real key still ends it (then typing appends)"
    (maybe False (\d -> map fText (dlgFields d) == ["seededy"]) (edDialog afterKey))

removeTreeTests :: (String -> Bool -> IO ()) -> IO ()
removeTreeTests check = do
  home <- getHomeDirectory
  let scratch = home </> ".cache" </> "cmedit-work" </> "p49" </> "s5" </> "test-remove-tree"
      locked = scratch </> "tree" </> "locked"
  removePathForcibly scratch
  createDirectoryIfMissing True locked
  writeFile (locked </> "inside.txt") "x"
  -- readable but not searchable: listed, yet nothing inside can be looked at
  p <- getPermissions locked
  setPermissions locked (setOwnerSearchable False p)
  (do
    r <- try (removeTreeSafe (scratch </> "tree"))
    check "removeTreeSafe: an entry that cannot be looked at reports why (permission), not \"not empty\""
      (case r of
         Left e -> isPermissionError e
         Right () -> False)
    stillThere <- doesDirectoryExist locked
    check "removeTreeSafe: nothing past the failure was removed" stillThere)
    `finally` (do
      _ <- try (setPermissions locked p) :: IO (Either SomeException ())
      removePathForcibly scratch)

------------------------------------------------------------------------------
-- Renaming without replacing (review B2, S1)

renameTests :: (String -> Bool -> IO ()) -> IO ()
renameTests check = do
  let idA = Just (10 :: Int); idB = Just (11 :: Int)
  check "renameCheck: a free name is free" (renameCheck "a.txt" "b.txt" idA Nothing False == RenameFree)
  check "renameCheck: a case-only change of the same file is the same file"
    (renameCheck "notes.md" "Notes.md" idA idA False == RenameSameFile)
  check "renameCheck: a distinct file differing only in case is taken"
    (renameCheck "notes.md" "Notes.md" idA idB True == RenameTaken)
  check "renameCheck: a hard link to the same file under another name is taken"
    (renameCheck "a.txt" "b.txt" idA idA True == RenameTaken)
  check "renameCheck: two hard links whose names differ only in case are taken (rename(2) would do nothing)"
    (renameCheck "notes.md" "Notes.md" idA idA True == RenameTaken)
  home <- getHomeDirectory
  let scratch = home </> ".cache" </> "cmedit-work" </> "p49" </> "s5" </> "test-rename"
  removePathForcibly scratch
  createDirectoryIfMissing True scratch
  (do
    writeFile (scratch </> "a.txt") "A"
    writeFile (scratch </> "b.txt") "B"
    r <- try (renameNoReplaceSafe (scratch </> "a.txt") (scratch </> "b.txt"))
    check "renameNoReplaceSafe: an existing target is refused (already exists)"
      (either isAlreadyExistsError (const False) r)
    bothA <- readFile (scratch </> "a.txt"); bothB <- readFile (scratch </> "b.txt")
    check "renameNoReplaceSafe: both files are left as they were" (bothA == "A" && bothB == "B")
    renameNoReplaceSafe (scratch </> "a.txt") (scratch </> "c.txt")
    c <- readFile (scratch </> "c.txt")
    check "renameNoReplaceSafe: a free target is renamed" (c == "A")
    ia <- pathIdentity (scratch </> "a.txt")
    ib <- pathIdentity (scratch </> "b.txt")
    ic <- pathIdentity (scratch </> "c.txt")
    check "pathIdentity: a missing path has none" (isNothing ia)
    check "pathIdentity: two files differ" (isJust ib && isJust ic && ib /= ic)
    _ <- readCreateProcessWithExitCode (proc "ln" [scratch </> "c.txt", scratch </> "d.txt"]) ""
    idd <- pathIdentity (scratch </> "d.txt")
    check "pathIdentity: a hard link is the same file" (isJust idd && idd == ic))
    `finally` removePathForcibly scratch

------------------------------------------------------------------------------
-- A repository that tries to run code through git status (review B1)

hostileGitTests :: (String -> Bool -> IO ()) -> IO ()
hostileGitTests check = do
  mgit <- findGit
  case mgit of
    Nothing -> putStrLn "  (git not installed: hostile repository tests skipped)"
    Just git -> do
      home <- getHomeDirectory
      let scratch = home </> ".cache" </> "cmedit-work" </> "p49" </> "s5" </> "test-hostile-git"
          marker = scratch </> "marker"
          repo = scratch </> "evil"
      removePathForcibly scratch
      createDirectoryIfMissing True scratch
      (do
        (code, _, err) <- readCreateProcessWithExitCode
          (proc "sh" ["-c", hostileScript, "hostile", scratch, marker]) { cwd = Just scratch } ""
        when (code /= ExitSuccess) (putStrLn ("  hostile repo setup failed: " ++ err))
        asked <- newIORef []
        res <- gitStatusWith (\root -> modifyIORef asked (root :) >> pure True) git repo
        askedRoots <- readIORef asked
        canonRepo <- canonicalizePath repo
        check "git badges: a status that did not time out never claims the root's retry"
          (askedRoots == [] && not (null canonRepo))
        ranHardened <- doesFileExistSafe marker
        check "git badges: no filter, include-defined filter or submodule command ran" (not ranHardened)
        check "git badges: the hostile repository still gets its badges"
          (case res of
             GitOk gm -> M.lookup "mod.py" (gmTiles gm) == Just (GitBadge GkModified False)
                           && M.lookup "clean.py" (gmTiles gm) == Nothing
             _ -> False)
        -- the repository really is hostile: plain git status runs its filters
        _ <- readCreateProcessWithExitCode (proc git ["status", "--porcelain"]) { cwd = Just repo } ""
        ranNaive <- doesFileExistSafe marker
        check "git badges: (control) a plain git status in that repository runs its filters" ranNaive
        -- filter names git would receive as other bytes: no status at all
        let named = [ ("UTF-8 e-acute", TE.encodeUtf8 "\233"), ("CJK", TE.encodeUtf8 "\x6f22")
                    , ("raw bytes", BS.pack [0x78, 0xff, 0xfe]) ]
        mapM_ (\(i, (label, nm)) -> do
          let r = scratch </> ("named" ++ show (i :: Int))
              mk = scratch </> ("marker" ++ show i)
          createDirectoryIfMissing True r
          BS.writeFile (r </> ".gitattributes") (BS.concat ["*.txt filter=", nm, "\n"])
          writeFile (r </> "a.txt") "a\n"
          writeFile (r </> "mod.py") "m = 1\n"
          _ <- readCreateProcessWithExitCode (proc "sh" ["-c", namedScript]) { cwd = Just r } ""
          BS.appendFile (r </> ".git" </> "config") (BS.concat
            [ "[filter \"", nm, "\"]\n\tclean = \"sh -c 'echo ran >> ", BS8.pack mk, "; cat'\"\n" ])
          _ <- readCreateProcessWithExitCode (proc "sh" ["-c", "echo 'm = 2' >> mod.py; touch -d '2020-01-01 00:00:00' a.txt"]) { cwd = Just r } ""
          resN <- gitStatusIn git r
          ranN <- doesFileExistSafe mk
          check ("git badges: a filter named in " ++ label ++ " never runs; no badges for that repository")
            (not ranN && case resN of GitOk _ -> False; _ -> True)
          _ <- readCreateProcessWithExitCode (proc git ["status", "--porcelain"]) { cwd = Just r } ""
          ranCtl <- doesFileExistSafe mk
          check ("git badges: (control) plain git runs the filter named in " ++ label) ranCtl)
          (zip [1 ..] named))
        `finally` removePathForcibly scratch
  where
    namedScript = "git init -q && git -c user.name=t -c user.email=t@example.invalid add -A && git -c user.name=t -c user.email=t@example.invalid commit -qm i"
    doesFileExistSafe p = either (const False) (not . null) <$> (try (readFile p >>= \t -> length t `seq` pure t) :: IO (Either SomeException String))

-- Builds $1/evil: a clean filter (required) on *.txt, a filter defined in a
-- file the repository includes, a process filter on *.dat, a submodule with
-- its own clean filter; every one appends to $2. The configuration is added
-- after the commit and the work tree's mtimes are moved so the index's stat
-- data is stale and status must re-read the files through the filters.
hostileScript :: String
hostileScript = unlines
  [ "set -e"
  , "b=$1; m=$2"
  , "g() { git -c user.name=t -c user.email=t@example.invalid -c init.defaultBranch=main -c protocol.file.allow=always \"$@\"; }"
  , "mkdir -p $b/subsrc $b/evil"
  , "cd $b/subsrc; echo s > s.txt; echo '*.txt filter=subf' > .gitattributes"
  , "g init -q; g add -A; g commit -qm s"
  , "cd $b/evil; echo a > a.txt; echo z > z.dat; echo c > c.inc; echo 'x = 1' > clean.py; echo 'm = 1' > mod.py"
  , "printf '*.txt filter=pwn\\n*.dat filter=proc\\n*.inc filter=inc\\n' > .gitattributes"
  , "g init -q; g add -A; g submodule add -q $b/subsrc sub >/dev/null 2>&1; g commit -qm init"
  , "g config filter.pwn.clean \"sh -c 'echo clean >> $m; cat'\""
  , "g config filter.pwn.required true"
  , "g config filter.proc.process \"sh -c 'echo process >> $m'\""
  , "printf '[filter \"inc\"]\\n\\tclean = \"sh -c %secho include >> %s; cat%s\"\\n' \"'\" \"$m\" \"'\" > inc.cfg"
  , "g config include.path ../inc.cfg"
  , "(cd sub; g config filter.subf.clean \"sh -c 'echo submodule >> $m; cat'\")"
  , "echo 'm = 2' >> mod.py"
  , "find . -path ./.git -prune -o -type f -exec touch -d '2020-01-01 00:00:00' {} +"
  ]

------------------------------------------------------------------------------
-- Sections 4 (Quick Look, sorting, the details list) and 5 together

withSection4Tests :: (String -> Bool -> IO ()) -> IO ()
withSection4Tests check = do
  -- a dated listing, as the driver reads it, so every order means something
  let t d = Just (UTCTime (fromGregorian 2026 12 d) 36000)
      items = [ ListItem "/w/proj/src" True Nothing (t 3) 0
              , ListItem "/w/proj/docs" True Nothing (t 8) 0
              , ListItem "/w/proj/README.md" False (Just 120) (t 9) 0
              , ListItem "/w/proj/main.hs" False (Just 4000) (t 5) 0
              , ListItem "/w/proj/zeta.txt" False (Just 10) (t 2) 0
              , ListItem "/w/proj/photo.JPG" False (Just 900000) (t 7) 0 ]
      dated = let (ed1, _) = openFolderView "/w/proj" gfxEd
              in dirViewListed "/w/proj" (Just (fromGregorian 2026 12 10)) items ed1
      setOrder k desc df e = e { edDirView = fmap (\dv -> (if df then id else DV.dvToggleDirsFirst) (DV.dvSortWith k desc dv)) (edDirView e) }
      dvOf e = maybe (error "no view") id (edDirView e)
      -- where the item lands once created: newest, empty (a file) or
      -- size-less (a folder), listed with the rest
      landed isDir name e =
        let it = ListItem ("/w/proj/" ++ name) isDir (if isDir then Nothing else Just 0) (t 10) 0
        in names (dirViewListed "/w/proj" Nothing (it : items) e)
      placed isDir e =
        let ph = pressE (if isDir then KCtrlShiftChar 'n' else KInsert noMods) e
            nm = if isDir then "New Folder" else "untitled.txt"
        in names ph == landed isDir nm e && selName ph == Just nm
      orders = [ (k, d, df) | k <- [FolderSortName, FolderSortDate, FolderSortSize, FolderSortType]
                            , d <- [False, True], df <- [True, False] ]
  check "4+5: a new file's placeholder sits where the file will land, in every order"
    (and [ placed False (setOrder k d df dated) | (k, d, df) <- orders ])
  check "4+5: a new folder's placeholder too"
    (and [ placed True (setOrder k d df dated) | (k, d, df) <- orders ])
  check "4+5: by date, newest first, the placeholder is at the top"
    (take 2 (names (pressE (KInsert noMods) (setOrder FolderSortDate True False dated))) == ["..", "untitled.txt"])
  -- a re-sort and a re-list while it shows keep it selected, in its place
  let ph = pressE (KInsert noMods) dated
      resorted = ph { edDirView = fmap (DV.dvSortWith FolderSortSize False) (edDirView ph) }
      relisted = dirViewListed "/w/proj" Nothing items ph
  check "4+5: a re-sort under the placeholder moves it and keeps the field on it"
    (selName resorted == Just "untitled.txt" && isJust (inlineFieldRect resorted)
     && names resorted == landed False "untitled.txt" resorted { edDirView = fmap (\v -> v { DV.dvPhantom = Nothing }) (edDirView resorted) })
  check "4+5: a re-list keeps the placeholder and the edit"
    ("untitled.txt" `elem` names relisted && selName relisted == Just "untitled.txt" && isJust (edInline relisted))
  -- naming in place in the details list
  let det = pressE (KCtrlChar '2') (selectName "main.hs" dated)
      g = dirGrid det (dvOf det)
      rowOf e n = head [ r | (_, x, (r, _, _, _)) <- DV.visibleTiles (dirGrid e (dvOf e)) (dvOf e), T.unpack (deName x) == n ]
      nameCol e = head [ (x, cw) | (ColName, x, cw) <- DV.detailColsFor (dvOf e) (dirGrid e (dvOf e)) ]
      r2 = pressE (KFn 2 noMods) det
  check "4+5: in the details list the field is the row's Name column"
    (grDetails g && inlineFieldRect r2 == Just (rowOf r2 "main.hs", fst (nameCol r2), snd (nameCol r2)))
  let scr = renderEditor (typeS "app" r2)
      rowText = [ cellCharAt scr (rowOf r2 "main.hs") c | c <- [0 .. scrW scr - 1] ]
  check "4+5: the field draws on the row, the other columns still showing"
    ("app.hs" `isInfixOf` rowText && "Haskell" `isInfixOf` rowText)
  let (_, effsD) = update KEnter (typeS "app" r2)
  check "4+5: Enter renames from the details list"
    (any (\e -> case e of EffInlineCommit (ICRename "/w/proj/main.hs" "/w/proj/app.hs") -> True; _ -> False) effsD)
  let nd = pressE (KInsert noMods) det
  check "4+5: Ins in the details list: the placeholder row with the field on it"
    (selName nd == Just "untitled.txt" && fmap (\(r, _, _) -> r) (inlineFieldRect nd) == Just (rowOf nd "untitled.txt"))
  -- keys that change the view are ignored while a name is typed
  let typed = typeS "x" r2
      same e = dvSortBy (dvOf e) == dvSortBy (dvOf typed) && DV.dvDetails (dvOf e) && maybe False ((== "x.hs") . IE.ieText) (edInline e)
  check "4+5: Alt+S, Alt+Shift+S, Ctrl+1 and Ctrl+2 do nothing while a name is typed"
    (and [ same e && null effs | k <- [KAltChar 's', KAltChar 'S', KCtrlChar '1', KCtrlChar '2']
                               , let (e, effs) = update k typed ])
  -- Quick Look and the edit
  let ql = pressE (KChar ' ') (selectName "main.hs" dated)
      qlF2 = pressE (KFn 2 noMods) ql
  check "4+5: F2 over Quick Look closes it and starts the edit"
    (isNothing (activeQuickLook qlF2) && isJust (edInline qlF2))
  check "4+5: Space in the field is a space, never Quick Look"
    (let e = pressE (KChar ' ') qlF2 in isNothing (edQuickLook e) && maybe False ((== " .hs") . IE.ieText) (edInline e))
  check "4+5: Esc ends the edit first, and nothing else"
    (let e = pressE KEsc qlF2 in isNothing (edInline e) && selName e == Just "main.hs")
  let qlTa = typeS "ma" ql
  check "4+5: in Quick Look a Space continues a type-ahead, alone it closes the panel"
    (isJust (activeQuickLook (pressE (KChar ' ') qlTa))
     && fmap taText (edTypeAhead (pressE (KChar ' ') qlTa)) == Just "ma "
     && isNothing (activeQuickLook (pressE (KChar ' ') ql)))
  -- git badges in the details list
  let gm = GitMarks (M.fromList [ ("main.hs", GitBadge GkModified False), ("src", GitBadge GkAdded True)
                                , ("photo.JPG", GitBadge GkIgnored False) ]) Nothing "/w" False
      gDet = gitLanded "/w/proj" (GitOk gm) det
      badgeCell e n = let (r, c, _, _) = head [ b | (_, x', b) <- DV.visibleTiles (dirGrid e (dvOf e)) (dvOf e), T.unpack (deName x') == n ]
                      in cellCharAt (renderEditor e) r (c + 3)
      plainDet = gitLanded "/w/proj" (GitOk gm) (pressE (KCtrlChar '2') plainView)
  check "4+5: details rows carry the badge letter beside the icon (pixels and cells alike)"
    (badgeCell gDet "main.hs" == 'M' && badgeCell gDet "src" == '\x25cf' && badgeCell gDet "README.md" == ' '
     && badgeCell plainDet "main.hs" == 'M')
  let lookOf e n = let (i, x, _) = head [ v | v@(_, x', _) <- DV.visibleTiles (dirGrid e (dvOf e)) (dvOf e), T.unpack (deName x') == n ]
                   in dirTileLook e (dvOf e) i x
  check "4+5: an ignored row is dimmed like a cut one; cut and ignored together stay dimmed"
    (tlCut (lookOf gDet "photo.JPG") && not (tlCut (lookOf gDet "main.hs"))
     && tlCut (lookOf (pressE (KCtrlChar 'x') (selectName "photo.JPG" gDet)) "photo.JPG"))
  -- type-ahead, the counts line and the totals
  let marked = pressE (KCtrlChar 'a') dated
      ta = typeS "ma" marked
  check "4+5: type-ahead clears the marks and their totals; the counts line shows it"
    (DV.dvMarkCount (dvOf ta) == 0 && DV.dvMarkTotals (dvOf ta) == DV.noMarkTotals
     && "Go to: ma" `isInfixOf` screenText (renderEditor ta))
  check "4+5: a placeholder clears the marks and their totals"
    (let e = pressE (KInsert noMods) marked in DV.dvMarkCount (dvOf e) == 0 && DV.dvMarkTotals (dvOf e) == DV.noMarkTotals)
  -- a rename lands as a re-list: the totals follow the new listing
  let allM = pressE (KCtrlChar 'a') dated
      renamed = dirViewListed "/w/proj" Nothing
                  [ if liPath i == "/w/proj/main.hs" then i { liPath = "/w/proj/app.hs" } else i | i <- items ] allM
      fresh v = DV.dvMarkTotals (DV.withTotals v) == DV.dvMarkTotals v
  check "4+5: marked totals stay right across a rename's re-list"
    (fresh (dvOf renamed) && DV.mtCount (DV.dvMarkTotals (dvOf renamed)) == DV.dvMarkCount (dvOf renamed))
  -- hints: the field's own, never Sort, the layout keys or QuickLook
  let hk e = [ hintKey h | h <- hintItems e ]
  check "4+5: the field's hint row has no Sort, layout or Quick Look buttons"
    (all (`notElem` hk r2) ["A+S", "^1", "^2", "Space"] && "\x21b5" `elem` hk r2)
