{-# LANGUAGE OverloadedStrings #-}
-- | Tests for plan 0049 section 5 (folder view polish) and the review fixes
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
import Data.List (isInfixOf)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust, isNothing)
import qualified Data.Text as T
import System.Directory
  ( createDirectoryIfMissing, getHomeDirectory, removePathForcibly
  , getPermissions, setPermissions, setOwnerSearchable, doesDirectoryExist )
import System.FilePath ((</>))
import System.IO.Error (isPermissionError)

import Cmedit.ConfigFile (defaultConfig, Config(..))
import Cmedit.Dialog (Dialog(..), Field(..), mkFind)
import qualified Cmedit.DirView as DV
import Cmedit.Editor
import Cmedit.EditorState (Layout(..), computeLayout)
import Cmedit.FileCopy (removeTreeSafe)
import Cmedit.Render (Screen(..), renderEditor, dirPixelLabel)
import Cmedit.Types
import Cmedit.GitStatus
import Cmedit.InlineEdit (InlineEdit(..), InlineCommit(..), IEField(..))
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
  check "names: spaces only refused" (not (ok (IE.validateNameFor False "   ")))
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
  -- leaving for the explorer commits; a refused name then cancels
  let (_, effsLeave) = update (KFn 5 noMods) (typeS "x" r1)
  check "inline: another key (F5) commits first, then does its own thing"
    (any (\e -> case e of EffInlineCommit _ -> True; _ -> False) effsLeave
      && any (\e -> case e of EffDirViewList {} -> True; _ -> False) effsLeave)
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
      (top, allTop) = gitMarksFor [] recs
  check "marks: a file's own badge" (M.lookup "README.md" top == Just (GitBadge GkAdded False))
  check "marks: a folder with changes inside gets an aggregate (the highest kind)"
    (M.lookup "lib" top == Just (GitBadge GkConflict True))
  check "marks: a folder's own record wins over what is inside it"
    (M.lookup "src" top == Just (GitBadge GkModified False))
  check "marks: an untracked folder is untracked; an ignored one ignored"
    (M.lookup "tmp" top == Just (GitBadge GkUntracked False) && M.lookup "build" top == Just (GitBadge GkIgnored False))
  check "marks: nothing marks the whole top folder" (isNothing allTop)
  let (sub, _) = gitMarksFor ["src"] recs
  check "marks: in src/ the files carry their own badges"
    (M.lookup "a.hs" sub == Just (GitBadge GkModified False) && M.lookup "new.hs" sub == Just (GitBadge GkUntracked False)
      && M.lookup "x.o" sub == Just (GitBadge GkIgnored False))
  check "marks: ignored files deeper inside do not mark a folder"
    (isNothing (M.lookup "deep" (fst (gitMarksFor ["lib"] [(GkIgnored, "lib/deep/a.o")]))))
  let (inTmp, allTmp) = gitMarksFor ["tmp", "x"] recs
  check "marks: inside an untracked folder every tile is untracked"
    (M.null inTmp && allTmp == Just GkUntracked)
  let gm = GitMarks inTmp allTmp "/r" False
  check "marks: badgeIn falls back to the folder-wide state"
    (badgeIn gm "anything" == Just (GitBadge GkUntracked False))
  check "badges: letters" (map badgeLetter [GkModified, GkAdded, GkUntracked, GkConflict] == "MAU!")
  check "git args: verbatim NUL-ended paths, no optional locks, no fsmonitor, only this folder"
    (all (`elem` gitArgs) ["--no-optional-locks", "-z", "--porcelain=v1", "--ignored=matching", "core.fsmonitor=false"]
      && take 2 (reverse gitArgs) == [".", "--"])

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
