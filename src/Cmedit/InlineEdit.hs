{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Renaming and naming in place in the folder view (plan 0050, section 5):
-- the tile's label becomes a one-line field. Pure and Editor-independent;
-- the hub ("Cmedit.Editor") routes keys and clicks here, the renderer draws
-- the field over the label rows, and the driver carries out the rename or
-- the creation when the field is committed.
--
-- The field is a text with a caret and an anchor: the characters between
-- them are selected, typing replaces them, and a renamed file starts with
-- its stem selected (not its extension), as in Finder and Explorer.
module Cmedit.InlineEdit
  ( -- * The field
    IEField(..)
  , mkIEField
  , ieSelection
  , ieHasSelection
  , ieSelectedText
  , ieInsertText
  , ieBackspace
  , ieDelete
  , ieDeleteWordLeft
  , ieMoveLeft
  , ieMoveRight
  , ieMoveHome
  , ieMoveEnd
  , ieWordLeft
  , ieWordRight
  , ieSelectAll
  , ieCutSelection
  , ieSetCaret
  , ieKillToStart
  , ieKillToEnd
  , cleanPaste
    -- * The edit
  , IETarget(..)
  , InlineEdit(..)
  , InlineCommit(..)
  , newRenameEdit
  , newCreateEdit
  , ieText
  , ieIsNew
  , ieOldName
  , ieRestoreOriginal
  , phantomPath
  , ieUnchanged
  , RenameCheck(..)
  , renameCheck
  , stemEnd
    -- * Names
  , validateName
  , validateNameFor
  , defaultNewName
  , maxNameBytes
  ) where

import Data.Char (isAlphaNum, isControl, isSpace, toLower, toUpper)
import qualified Data.Set as S
import Data.Text (Text)
import qualified Data.Text as T
import System.FilePath (takeFileName)
import System.Info (os)

------------------------------------------------------------------------------
-- The field

-- | A one-line field: its text, the caret (a character index) and the
-- anchor; the characters between the two are selected.
data IEField = IEField
  { iefText   :: !Text
  , iefCur    :: !Int
  , iefAnchor :: !Int
  } deriving (Eq, Show)

-- | A field holding @t@ with characters @[a, b)@ selected and the caret at
-- @b@.
mkIEField :: Text -> (Int, Int) -> IEField
mkIEField t (a, b) =
  let n = T.length t
      a' = max 0 (min n a)
      b' = max 0 (min n b)
  in IEField t b' a'

-- | The selected range @[from, to)@ (empty when the anchor is the caret).
ieSelection :: IEField -> (Int, Int)
ieSelection f = (min (iefCur f) (iefAnchor f), max (iefCur f) (iefAnchor f))

ieHasSelection :: IEField -> Bool
ieHasSelection f = iefCur f /= iefAnchor f

ieSelectedText :: IEField -> Text
ieSelectedText f = let (a, b) = ieSelection f in T.take (b - a) (T.drop a (iefText f))

-- Replace the selection (or nothing, at the caret) with @s@.
replaceSel :: Text -> IEField -> IEField
replaceSel s f =
  let (a, b) = ieSelection f
      t = iefText f
      !t' = T.take a t <> s <> T.drop b t
      c = a + T.length s
  in IEField t' c c

-- | Typing or pasting: replaces the selection.
ieInsertText :: Text -> IEField -> IEField
ieInsertText = replaceSel

-- | Backspace: the selection, else the character before the caret.
ieBackspace :: IEField -> IEField
ieBackspace f
  | ieHasSelection f = replaceSel T.empty f
  | iefCur f > 0 = replaceSel T.empty f { iefAnchor = iefCur f - 1 }
  | otherwise = f

-- | Delete: the selection, else the character after the caret.
ieDelete :: IEField -> IEField
ieDelete f
  | ieHasSelection f = replaceSel T.empty f
  | iefCur f < T.length (iefText f) = replaceSel T.empty f { iefAnchor = iefCur f + 1 }
  | otherwise = f

-- | Ctrl+Backspace / Ctrl+W: the selection, else the word before the caret.
ieDeleteWordLeft :: IEField -> IEField
ieDeleteWordLeft f
  | ieHasSelection f = replaceSel T.empty f
  | otherwise = replaceSel T.empty f { iefAnchor = wordLeftOf (iefText f) (iefCur f) }

-- Move the caret to @c@; with @extend@ the anchor stays (Shift), else the
-- selection collapses there.
moveTo :: Bool -> Int -> IEField -> IEField
moveTo extend c f =
  let c' = max 0 (min (T.length (iefText f)) c)
  in if extend then f { iefCur = c' } else IEField (iefText f) c' c'

-- | Left: a selection collapses to its start; else one character back.
ieMoveLeft :: Bool -> IEField -> IEField
ieMoveLeft extend f
  | not extend, ieHasSelection f = moveTo False (fst (ieSelection f)) f
  | otherwise = moveTo extend (iefCur f - 1) f

-- | Right: a selection collapses to its end; else one character on.
ieMoveRight :: Bool -> IEField -> IEField
ieMoveRight extend f
  | not extend, ieHasSelection f = moveTo False (snd (ieSelection f)) f
  | otherwise = moveTo extend (iefCur f + 1) f

ieMoveHome, ieMoveEnd :: Bool -> IEField -> IEField
ieMoveHome extend = moveTo extend 0
ieMoveEnd extend f = moveTo extend (T.length (iefText f)) f

-- | Ctrl+Left / Ctrl+Right: to the start of this or the previous word, to
-- the end of this or the next word.
ieWordLeft, ieWordRight :: Bool -> IEField -> IEField
ieWordLeft extend f = moveTo extend (wordLeftOf (iefText f) (iefCur f)) f
ieWordRight extend f = moveTo extend (wordRightOf (iefText f) (iefCur f)) f

-- A word is a run of letters and digits; everything else separates.
wordLeftOf :: Text -> Int -> Int
wordLeftOf t c =
  let before = reverse (T.unpack (T.take c t))
      gap = length (takeWhile (not . isAlphaNum) before)
      word = length (takeWhile isAlphaNum (drop gap before))
  in c - gap - word

wordRightOf :: Text -> Int -> Int
wordRightOf t c =
  let after = T.unpack (T.drop c t)
      gap = length (takeWhile (not . isAlphaNum) after)
      word = length (takeWhile isAlphaNum (drop gap after))
  in c + gap + word

ieSelectAll :: IEField -> IEField
ieSelectAll f = IEField (iefText f) (T.length (iefText f)) 0

-- | Ctrl+X: the selection goes (to the clipboard: 'ieSelectedText').
ieCutSelection :: IEField -> IEField
ieCutSelection = replaceSel T.empty

-- | A click in the field: the caret to character @c@, nothing selected.
ieSetCaret :: Int -> IEField -> IEField
ieSetCaret = moveTo False

-- | Ctrl+U: everything before the caret goes (with a selection, the
-- selection).
ieKillToStart :: IEField -> IEField
ieKillToStart f
  | ieHasSelection f = replaceSel T.empty f
  | otherwise = replaceSel T.empty f { iefAnchor = 0 }

-- | Ctrl+K: everything after the caret goes (with a selection, the
-- selection).
ieKillToEnd :: IEField -> IEField
ieKillToEnd f
  | ieHasSelection f = replaceSel T.empty f
  | otherwise = replaceSel T.empty f { iefAnchor = T.length (iefText f) }

-- | Pasted text for a one-line name: line breaks, tabs and other control
-- characters dropped.
cleanPaste :: Text -> Text
cleanPaste = T.filter (not . isControl)

------------------------------------------------------------------------------
-- The edit

-- | What committing does: rename an existing item, or create one (nothing
-- exists until then, so cancelling removes nothing).
data IETarget
  = IERename !FilePath        -- ^ The item renamed (its full path).
  | IENew                     -- ^ A new file or folder ('ieIsDir').
  deriving (Eq, Show)

-- | What a commit asks the driver to do: rename @old@ to @new@, or create
-- a file or (with 'True') a folder.
data InlineCommit
  = ICRename !FilePath !FilePath
  | ICCreate !FilePath !Bool
  deriving (Eq, Show)

-- | A label being edited in a folder view.
data InlineEdit = InlineEdit
  { ieDoc     :: !Int             -- ^ The folder view's document id.
  , ieDir     :: !FilePath        -- ^ Its folder.
  , ieTarget  :: !IETarget
  , iePath    :: !FilePath        -- ^ The tile being edited (a new item's placeholder tile).
  , ieIsDir   :: !Bool
  , ieField   :: !IEField
  , ieNote    :: !Text            -- ^ Why the last commit was refused ("" when none).
  , ieBusy    :: !Bool            -- ^ Committed: the driver is carrying it out ('Cmedit.Editor.inlineCommitted' / 'inlineRefused' answer).
  , ieRestore :: !(Maybe FilePath) -- ^ A new item's: the tile selected before it, selected again on cancel.
  , ieOrig    :: !IEField         -- ^ The field as the edit began (Ctrl+Z; "unchanged" is judged against its text).
  } deriving (Eq, Show)

-- | Rename the item at @path@ (its name is the field): a file's stem is
-- selected, a folder's (or a dot-file's) whole name.
newRenameEdit :: Int -> FilePath -> FilePath -> Bool -> InlineEdit
newRenameEdit doc dir path isDir =
  let name = T.pack (takeFileName path)
      end = if isDir then T.length name else stemEnd name
      f = mkIEField name (0, end)
  in InlineEdit doc dir (IERename path) path isDir f "" False Nothing f

-- | Name a new file or folder, @name@ suggested (its stem selected), shown
-- at the placeholder tile @path@.
newCreateEdit :: Int -> FilePath -> FilePath -> Bool -> Maybe FilePath -> InlineEdit
newCreateEdit doc dir path isDir restore =
  let name = T.pack (takeFileName path)
      end = if isDir then T.length name else stemEnd name
      f = mkIEField name (0, end)
  in InlineEdit doc dir IENew (phantomPath path) isDir f "" False restore f

-- | The placeholder tile's path for a new item at @path@: the path and a
-- NUL, a name no file can have, so a file of that name appearing in the
-- folder meanwhile is a tile of its own and nothing (thumbnails, Quick
-- Look, a re-listing) mistakes the placeholder for it.
phantomPath :: FilePath -> FilePath
phantomPath path = path ++ "\0"

-- | Ctrl+Z: the name as it was when the edit began, selected the same way.
ieRestoreOriginal :: InlineEdit -> InlineEdit
ieRestoreOriginal ie = ie { ieField = ieOrig ie, ieNote = "" }

-- | Is the name still the one the edit began with? (Compared as the field's
-- text, so a name the file system holds in bytes that are not UTF-8, shown
-- with replacement characters, is never "renamed" to that form unchanged.)
ieUnchanged :: InlineEdit -> Bool
ieUnchanged ie = iefText (ieField ie) == iefText (ieOrig ie)

-- | What the driver found at a rename's new name.
data RenameCheck
  = RenameFree        -- ^ Nothing there: rename (never replacing).
  | RenameSameFile    -- ^ The same file, its name differing only in case (a case-insensitive file system): rename.
  | RenameTaken       -- ^ Another file, or the same file under another name (a hard link): refuse.
  deriving (Eq, Show)

-- | Decide from the two names and their identities (device and inode, or
-- Windows' volume and file index; 'Nothing' where nothing is). Only the
-- identity says "the same file": two distinct files whose names differ
-- only in case (a case-sensitive file system) are two files. The case
-- comparison is one character at a time ('Data.Char.toLower'), so it never
-- equates names of different lengths.
--
-- @newListed@: the folder's listing has an entry spelled exactly as the new
-- name. Then the same identity is a second hard link whose name differs
-- only in case (a case-sensitive file system), not the same entry seen
-- through a case-insensitive one: rename(2) between two links of one file
-- does nothing and succeeds, so it is refused as taken.
renameCheck :: Eq i => String -> String -> Maybe i -> Maybe i -> Bool -> RenameCheck
renameCheck oldName newName oldId newId newListed = case newId of
  Nothing -> RenameFree
  Just n
    | Just n == oldId, map toLower oldName == map toLower newName, not newListed -> RenameSameFile
    | otherwise -> RenameTaken

ieText :: InlineEdit -> Text
ieText = iefText . ieField

ieIsNew :: InlineEdit -> Bool
ieIsNew ie = ieTarget ie == IENew

-- | The name the edit started from (a rename's current name).
ieOldName :: InlineEdit -> Maybe String
ieOldName ie = case ieTarget ie of
  IERename p -> Just (takeFileName p)
  IENew -> Nothing

-- | Where a file name's stem ends: before its last dot, unless that dot
-- starts the name (a dot-file) or ends it.
stemEnd :: Text -> Int
stemEnd name =
  let n = T.length name
  in case T.breakOnEnd "." name of
       (pre, _) | T.length pre >= 2, T.length pre <= n - 1 -> T.length pre - 1
       _ -> n

------------------------------------------------------------------------------
-- Names

-- | The longest name, in UTF-8 bytes, most file systems accept (NAME_MAX).
maxNameBytes :: Int
maxNameBytes = 255

-- | Is the typed text a name this platform accepts? @Left@ says why not.
-- (Whether it is free, and whether the folder can be written, only the
-- driver can know.)
validateName :: Text -> Either Text String
validateName = validateNameFor (os == "mingw32")

-- | 'validateName' for POSIX (@False@) or Windows (@True@) rules.
validateNameFor :: Bool -> Text -> Either Text String
validateNameFor win t
  | T.null t = Left "A name cannot be empty"
  | win, T.all isSpace t = Left "A name cannot be only spaces"
  | s `elem` [".", ".."] = Left (T.pack ("\x201c" ++ s ++ "\x201d is not a name a file can have"))
  | any isControl s = Left "A name cannot contain control characters"
  | '/' `elem` s = Left "A name cannot contain /"
  | win, Just c <- firstBad = Left (T.pack ("A name cannot contain " ++ [c]))
  | win, last s `elem` (". " :: String) = Left "A name cannot end in a dot or a space"
  | win, reserved = Left (T.pack (s ++ " is a name Windows reserves"))
  | (if win then utf16Len s else utf8Len s) > maxNameBytes = Left "The name is too long"
  | otherwise = Right s
  where
    s = T.unpack t
    firstBad = case filter (`elem` ("\\:*?\"<>|" :: String)) s of
      (c : _) -> Just c
      [] -> Nothing
    base = map toUpper (takeWhile (/= '.') s)
    reserved = base `elem` (["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
                            ++ [ p ++ [d] | p <- ["COM", "LPT"], d <- ['1' .. '9'] ++ "\x00b9\x00b2\x00b3" ])
    utf16Len = sum . map (\c -> if fromEnum c > 0xFFFF then 2 else 1 :: Int)
    utf8Len = sum . map (\c -> let o = fromEnum c
                                in if o < 0x80 then 1 else if o < 0x800 then 2
                                   else if o < 0x10000 then 3 else 4 :: Int)

-- | The suggested name for a new folder ("New Folder", "New Folder 2", ...)
-- or file ("untitled.txt", "untitled 2.txt", ...): the first not taken by
-- the names given (compared ignoring case, as some file systems do).
defaultNewName :: Bool -> [String] -> String
defaultNewName isDir names =
  let taken = S.fromList (map (map toLower) names)
      cand :: Int -> String
      cand 1 = if isDir then "New Folder" else "untitled.txt"
      cand k = if isDir then "New Folder " ++ show k else "untitled " ++ show k ++ ".txt"
  in head ([ c | k <- [1 .. 10000], let c = cand k, S.notMember (map toLower c) taken ] ++ [cand 10001])
