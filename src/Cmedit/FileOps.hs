{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Moving and copying files between folders (plan 0049, section 1): the
-- pure half. The file clipboard (Cut / Copy / Paste of files in the folder
-- view and the explorer), the rules for where a paste or a drop may go, the
-- plan a paste becomes once the driver has looked at the destination (which
-- names clash, and with what), the answers to the clash dialog, the final
-- destination names, the progress line and the closing report, and the drag
-- state machine of drag-and-drop.
--
-- Editor-independent and IO-free: the hub interprets keys, clicks and the
-- clash dialog; "Cmedit.FileCopy" does the IO; the driver joins them.
module Cmedit.FileOps
  ( -- * The file clipboard
    ClipMode(..)
  , FileClip(..)
  , mkFileClip
  , clipIsCut
  , clipCount
  , clipRename
    -- * Where a paste may go
  , OpMode(..)
  , opVerb
  , opVerbing
  , opVerbed
  , sameOrUnder
  , pruneNested
  , pasteRefusal
  , alreadyThere
  , dropAllowed
    -- * Plans and clashes
  , Kind(..)
  , Clash(..)
  , Resolution(..)
  , PlanItem(..)
  , Plan(..)
  , buildPlan
  , pendingClashes
  , clashChoices
  , resolveClash
  , clashMessage
  , Step(..)
  , finalSteps
  , copyName
  , freeName
  , maxCopyNameTries
    -- * Progress and the report
  , Progress(..)
  , emptyProgress
  , progressText
  , ItemOutcome(..)
  , OpReport(..)
  , opReportText
  , humanSize
    -- * Drag and drop
  , DropWhere(..)
  , DropTarget(..)
  , PressAction(..)
  , FileDrag(..)
  , DragEnd(..)
  , dragBegin
  , dragMotion
  , dragRelease
  , dragMoved
  ) where

import Data.Maybe (isJust)
import Data.List (foldl', isPrefixOf)
import qualified Data.Set as Set
import Data.Set (Set)
import Data.Text (Text)
import qualified Data.Text as T
import System.FilePath (takeDirectory, takeExtension, takeFileName, splitDirectories, equalFilePath)

------------------------------------------------------------------------------
-- The file clipboard

-- | Cut moves on paste (and the clipboard empties); Copy copies (and can be
-- pasted again).
data ClipMode = ClipCut | ClipCopy
  deriving (Eq, Show)

-- | Absolute paths in the order they were selected, with a set beside them
-- for the per-tile "is this cut?" question the renderer asks.
data FileClip = FileClip
  { fcMode  :: !ClipMode
  , fcPaths :: ![FilePath]
  , fcSet   :: !(Set FilePath)
  } deriving (Eq, Show)

-- | A clipboard of these paths (duplicates dropped, order kept), or nothing
-- when there are none. The strings are forced, so no slice of a listing is
-- retained by a clipboard that outlives it.
mkFileClip :: ClipMode -> [FilePath] -> Maybe FileClip
mkFileClip mode ps =
  let go _ [] = []
      go seen (p : rest)
        | Set.member p seen = go seen rest
        | otherwise = p : go (Set.insert p seen) rest
      !uniq = forceList (go Set.empty ps)
      !set = Set.fromList uniq
  in if null uniq then Nothing else Just (FileClip mode uniq set)
  where
    forceList xs = foldr (\x acc -> length x `seq` acc) () xs `seq` xs

-- | Is this path on the clipboard as a cut (drawn dimmed)?
clipIsCut :: Maybe FileClip -> FilePath -> Bool
clipIsCut (Just c) p = fcMode c == ClipCut && Set.member p (fcSet c)
clipIsCut Nothing _ = False

clipCount :: FileClip -> Int
clipCount = length . fcPaths

-- | A rename (or a move) on disk: paths on the clipboard at or under @old@
-- follow it to @new@.
clipRename :: FilePath -> FilePath -> FileClip -> FileClip
clipRename old new c =
  let rew p | p == old = new
            | sameOrUnder old p = new ++ drop (length old) p
            | otherwise = p
      ps = map rew (fcPaths c)
  in if ps == fcPaths c then c
     else maybe c id (mkFileClip (fcMode c) ps)

------------------------------------------------------------------------------
-- Where a paste may go

data OpMode = OpMove | OpCopy
  deriving (Eq, Show)

opVerb, opVerbing, opVerbed :: OpMode -> String
opVerb OpMove = "Move"
opVerb OpCopy = "Copy"
opVerbing OpMove = "Moving"
opVerbing OpCopy = "Copying"
opVerbed OpMove = "Moved"
opVerbed OpCopy = "Copied"

-- | @sameOrUnder dir p@: @p@ is @dir@ or lies somewhere below it. Compared
-- by path components, so @/a/bc@ is not under @/a/b@, and separators of
-- either kind (and a trailing one) do not matter.
sameOrUnder :: FilePath -> FilePath -> Bool
sameOrUnder dir p =
  let ds = comps dir; ps = comps p
  in not (null ds) && ds `isPrefixOf` ps
  where comps = filter (`notElem` ["", "."]) . map stripSep . splitDirectories
        stripSep s = case reverse s of
          (c : rest) | c `elem` ("/\\" :: String), not (null rest) -> reverse rest
          _ -> s

-- | Drop sources that lie inside another source (they travel with it), and
-- duplicates.
pruneNested :: [FilePath] -> [FilePath]
pruneNested ps =
  let uniq = foldr (\p acc -> if any (equalFilePath p) acc then acc else p : acc) [] (reverse ps)
      ordered = reverse uniq
  in [ p | p <- ordered, not (any (\q -> not (equalFilePath q p) && sameOrUnder q p) ordered) ]

-- | Why a paste of @srcs@ into @dest@ is refused outright: a folder into
-- itself or into a folder inside it. 'Nothing' when it may go ahead.
pasteRefusal :: OpMode -> [FilePath] -> FilePath -> Maybe String
pasteRefusal mode srcs dest =
  case [ s | s <- srcs, sameOrUnder s dest ] of
    [] -> Nothing
    (s : _)
      | equalFilePath s dest -> Just ("Cannot " ++ lower (opVerb mode) ++ " " ++ quote s ++ " into itself")
      | otherwise -> Just ("Cannot " ++ lower (opVerb mode) ++ " " ++ quote s ++ " into a folder inside it")
  where lower = map (\c -> if c >= 'A' && c <= 'Z' then toEnum (fromEnum c + 32) else c)

quote :: FilePath -> String
quote p = "\x201c" ++ takeFileName p ++ "\x201d"

-- | Sources already directly in @dest@ (moving them there does nothing).
alreadyThere :: FilePath -> FilePath -> Bool
alreadyThere dest s = equalFilePath (takeDirectory s) dest

-- | May these sources be dropped on @target@ with this mode? Never into one
-- of them or below one; a move needs at least one source that is not
-- already there (a copy into the sources' own folder makes duplicates).
dropAllowed :: OpMode -> [FilePath] -> FilePath -> Bool
dropAllowed mode srcs target =
  not (null srcs)
  && pasteRefusal mode srcs target == Nothing
  && (mode == OpCopy || not (all (alreadyThere target) srcs))

------------------------------------------------------------------------------
-- Plans and clashes

-- | What is at a path, as far as moving it goes: a symbolic link is moved
-- and copied as a link, so it counts as a file whatever it points at.
data Kind = KFile | KDir
  deriving (Eq, Show)

-- | A destination name that is taken: by what, and whether the thing there
-- holds the source itself (then Replace, which deletes it, is not offered).
data Clash = Clash
  { clExisting       :: !Kind
  , clContainsSource :: !Bool
  } deriving (Eq, Show)

-- | The answer for one item. 'RNone' is "no clash, or not answered yet".
data Resolution = RNone | RReplace | RKeepBoth | RSkip
  deriving (Eq, Show)

data PlanItem = PlanItem
  { piSrc   :: !FilePath
  , piKind  :: !Kind
  , piName  :: !FilePath            -- ^ The name it takes in the destination.
  , piClash :: !(Maybe Clash)
  , piRes   :: !Resolution
  } deriving (Eq, Show)

data Plan = Plan
  { plMode     :: !OpMode
  , plDest     :: !FilePath         -- ^ The destination folder (canonical).
  , plItems    :: ![PlanItem]
  , plExisting :: !(Set FilePath)   -- ^ Names in the destination when the plan was made.
  , plMissing  :: ![FilePath]       -- ^ Sources that were gone already.
  , plSkipped  :: !Int              -- ^ Sources already in the destination (a move there is nothing).
  } deriving (Eq, Show)

-- | A plan from what the driver found: the destination's names (and the
-- kind of a name, when asked), and each source's kind ('Nothing': it is
-- gone). Copies into their own folder become duplicates ("Keep Both")
-- without asking; moves into their own folder are dropped.
buildPlan :: OpMode -> FilePath -> Set FilePath -> (FilePath -> Kind)
          -> [(FilePath, Maybe Kind)] -> Plan
buildPlan mode dest existing kindOf srcs =
  let present = [ (s, k) | (s, Just k) <- srcs ]
      missing = [ s | (s, Nothing) <- srcs ]
      allSrcs = map fst present
      (here, away) = foldr (\x@(s, _) (h, a) -> if alreadyThere dest s then (x : h, a) else (h, x : a)) ([], []) present
      item (s, k) =
        let name = takeFileName s
            own = alreadyThere dest s
            clash | own = Nothing
                  | Set.member name existing =
                      -- Replace is not offered when what is in the way holds
                      -- anything this batch moves or copies (not only this
                      -- item's own source): deleting it would take that too
                      Just (Clash (kindOf name) (any (sameOrUnder (joinDest name)) allSrcs))
                  | otherwise = Nothing
            res | own = RKeepBoth
                | otherwise = RNone
        in PlanItem s k name clash res
      joinDest n = dest ++ (if null dest || last dest `elem` ("/\\" :: String) then "" else "/") ++ n
      items = case mode of
        OpMove -> map item away
        OpCopy -> map item present
      skipped = case mode of
        OpMove -> length here
        OpCopy -> 0
  in Plan mode dest items existing missing skipped

-- | Indices of items with an unanswered clash, in order.
pendingClashes :: Plan -> [Int]
pendingClashes pl = [ i | (i, it) <- zip [0 ..] (plItems pl), isPendingClash it ]

isPendingClash :: PlanItem -> Bool
isPendingClash it = case piClash it of
  Just _ -> piRes it == RNone
  Nothing -> False

-- | The answers the clash dialog offers for an item, in button order (the
-- first is the default, and the safe one): Replace only when the thing in
-- the way does not hold the source.
clashChoices :: PlanItem -> [Resolution]
clashChoices it = case piClash it of
  Just c | clContainsSource c -> [RKeepBoth, RSkip]
  _ -> [RKeepBoth, RReplace, RSkip]

-- | Answer item @i@; with @toAll@ the same answer goes to every later
-- unanswered clash that offers it (one that does not is still asked).
resolveClash :: Int -> Resolution -> Bool -> Plan -> Plan
resolveClash i res toAll pl =
  let upd k it
        | k == i, res `elem` clashChoices it = it { piRes = res }
        | toAll, k > i, isPendingClash it, res `elem` clashChoices it = it { piRes = res }
        | otherwise = it
  in pl { plItems = zipWith upd [0 ..] (plItems pl) }

-- | The clash dialog's text for item @i@: what is in the way, and what
-- Replace would do to it (a folder is said to go with everything in it,
-- and a file replacing a folder or the reverse is spelled out).
clashMessage :: Plan -> Int -> Text
clashMessage pl i = case drop i (plItems pl) of
  (it : _) | Just c <- piClash it ->
    let name = quote (piName it)
        dest = quote (plDest pl)
        what = case clExisting c of KDir -> "A folder named " ++ name; KFile -> "A file named " ++ name
        rest = length (pendingClashes pl) - 1
        replaceNote
          | clContainsSource c = "It holds what you are " ++ lower (opVerbing (plMode pl)) ++ ", so it cannot be replaced."
          | otherwise = case (clExisting c, piKind it) of
              (KDir, KDir) -> "Replace deletes that folder and everything in it, then puts this folder in its place (folders are not merged)."
              (KDir, KFile) -> "Replace deletes that folder and everything in it, and puts this file in its place."
              (KFile, KDir) -> "Replace deletes that file and puts this folder in its place."
              (KFile, KFile) -> "Replace overwrites it."
        more | rest > 0 = "\n" ++ show rest ++ " more " ++ (if rest == 1 then "name clashes" else "names clash") ++ " after this one."
             | otherwise = ""
    in T.pack (what ++ " already exists in " ++ dest ++ ".\n" ++ replaceNote
               ++ "\nKeep Both gives the new one a free \"-copy\" name." ++ more)
  _ -> ""
  where lower = map (\ch -> if ch >= 'A' && ch <= 'Z' then toEnum (fromEnum ch + 32) else ch)

-- | One thing to do: put @stSrc@ at @stDest@ (a full path), replacing what
-- is there when @stReplace@.
data Step = Step
  { stSrc     :: !FilePath
  , stDest    :: !FilePath
  , stKind    :: !Kind
  , stReplace :: !Bool
  } deriving (Eq, Show)

-- | The steps of an answered plan, with their final names: skipped items
-- drop; Keep Both and a name another item of the batch already took get a
-- free "-copy" name; Replace keeps the name (unless an earlier item of the
-- batch took it, which it must not replace).
finalSteps :: Plan -> [Step]
finalSteps pl = reverse (snd (foldl' step (plExisting pl, []) (plItems pl)))
  where
    step (taken, acc) it = case piRes it of
      RSkip -> (taken, acc)
      _ | isPendingClash it -> (taken, acc)   -- unanswered: nothing (callers answer first)
      RReplace
        | Set.member (piName it) assigned -> keep taken acc it (freeName taken (piKind it) (piName it)) False
        | otherwise -> keep taken acc it (piName it) True
      RKeepBoth -> keep taken acc it (freeName taken (piKind it) (piName it)) False
      RNone
        | Set.member (piName it) taken -> keep taken acc it (freeName taken (piKind it) (piName it)) False
        | otherwise -> keep taken acc it (piName it) False
      where assigned = Set.fromList [ takeFileName (stDest s) | s <- acc ]
    keep taken acc it name rep =
      (Set.insert name taken, Step (piSrc it) (joinPath2 (plDest pl) name) (piKind it) rep : acc)
    joinPath2 d n = d ++ (if null d || last d `elem` ("/\\" :: String) then "" else "/") ++ n

-- | The name a copy gets on its @n@th try (1-based): @notes.txt@ becomes
-- @notes-copy.txt@, then @notes-copy2.txt@; a folder (and a dotfile, which
-- has no extension to keep) gets the suffix at the end: @photos-copy@.
copyName :: Int -> Kind -> FilePath -> FilePath
copyName n kind name =
  let ext = takeExtension name
      (stem, ext') | kind == KDir || null ext || ext == name = (name, "")
                   | otherwise = (take (length name - length ext) name, ext)
  in stem ++ "-copy" ++ (if n <= 1 then "" else show n) ++ ext'

-- | How many "-copy" names are tried before a numbered fallback.
maxCopyNameTries :: Int
maxCopyNameTries = 999

-- | The first 'copyName' not in @taken@.
freeName :: Set FilePath -> Kind -> FilePath -> FilePath
freeName taken kind name =
  case [ c | n <- [1 .. maxCopyNameTries], let c = copyName n kind name, Set.notMember c taken ] of
    (c : _) -> c
    [] -> head [ c | n <- [maxCopyNameTries + 1 ..] :: [Int], let c = copyName n kind name, Set.notMember c taken ]

------------------------------------------------------------------------------
-- Progress and the report

data Progress = Progress
  { prItemsDone  :: !Int
  , prItemsTotal :: !Int
  , prBytesDone  :: !Integer
  , prBytesTotal :: !Integer
  , prCounting   :: !Bool       -- ^ Still measuring what there is to copy.
  } deriving (Eq, Show)

emptyProgress :: Progress
emptyProgress = Progress 0 0 0 0 True

-- | The status line while an operation runs.
progressText :: OpMode -> Progress -> Text
progressText mode p
  | prCounting p = T.pack (opVerbing mode ++ "\x2026 counting " ++ show (prItemsTotal p) ++ " items \x2014 Esc to cancel")
  | otherwise =
      let items = show (min (prItemsTotal p) (prItemsDone p + 1)) ++ " of " ++ show (prItemsTotal p)
                  ++ (if prItemsTotal p == 1 then " item" else " items")
          bytes | prBytesTotal p > 0 = " \xb7 " ++ humanSize (prBytesDone p) ++ " of " ++ humanSize (prBytesTotal p)
                | otherwise = ""
      in T.pack (opVerbing mode ++ " " ++ items ++ bytes ++ " \x2014 Esc to cancel")

-- | What happened to one source.
data ItemOutcome
  = IODone !FilePath          -- ^ It is now at this path.
  | IOFailed !String          -- ^ It could not be done: why.
  | IOCancelled               -- ^ The operation was cancelled before it (or during it; nothing is left half-done).
  deriving (Eq, Show)

data OpReport = OpReport
  { orMode      :: !OpMode
  , orDest      :: !FilePath
  , orResults   :: ![(FilePath, ItemOutcome)]  -- ^ Per source, in order.
  , orSkipped   :: !Int                        -- ^ Answered Skip, or already there.
  , orCancelled :: !Bool
  , orLeftovers :: ![(FilePath, String)]       -- ^ Working names left on disk, and why (normally none).
  } deriving (Eq, Show)

-- | The closing message: @Right@ for the status line, @Left@ for an error
-- (something failed, the operation was cancelled part way, or a working
-- name was left on disk: named, so it can be found).
opReportText :: OpReport -> Either String String
opReportText r = case orLeftovers r of
  [] -> opReportText' r
  ((p, why) : more) ->
    let msg = either id id (opReportText' r)
        extra = if null more then "" else " (+" ++ show (length more) ++ " more)"
    in Left (msg ++ "; left behind: " ++ p ++ " (" ++ why ++ ")" ++ extra)

opReportText' :: OpReport -> Either String String
opReportText' r =
  let total = length (orResults r)
      done = [ p | (p, IODone _) <- orResults r ]
      nDone = length done
      fails = [ (takeFileName p, why) | (p, IOFailed why) <- orResults r ]
      verbed = opVerbed (orMode r)
      verbL = map toLowerA (opVerb (orMode r))
      into = " to " ++ quote (orDest r)
      skipNote | orSkipped r > 0 = "; skipped " ++ show (orSkipped r)
               | otherwise = ""
      what = case done of
        [p] | total == 1 -> quote p
        _ -> show nDone ++ (if nDone == 1 then " item" else " items")
  in case fails of
       ((x, why) : more) ->
         let extra = if null more then "" else " (+" ++ show (length more) ++ " more)"
         in Left (verbed ++ " " ++ show nDone ++ " of " ++ show total ++ "; could not " ++ verbL ++ " "
                  ++ x ++ ": " ++ why ++ extra ++ (if orCancelled r then " (cancelled)" else ""))
       []
         | orCancelled r -> Left ("Cancelled: " ++ map toLowerA verbed ++ " " ++ show nDone ++ " of " ++ show total)
         | total == 0 && orSkipped r > 0 -> Right ("Nothing to " ++ verbL ++ "; skipped " ++ show (orSkipped r))
         | total == 0 -> Right ("Nothing to " ++ verbL)
         | otherwise -> Right (verbed ++ " " ++ what ++ into ++ skipNote)
  where toLowerA c = if c >= 'A' && c <= 'Z' then toEnum (fromEnum c + 32) else c

-- | A byte count for people: @812 B@, @4.2 KB@, @1.0 MB@.
humanSize :: Integer -> String
humanSize n
  | n < 1024            = show n ++ " B"
  | n < 1024 * 1024     = oneDp 1024 ++ " KB"
  | n < 1024*1024*1024  = oneDp (1024*1024) ++ " MB"
  | otherwise           = oneDp (1024*1024*1024) ++ " GB"
  where oneDp unit = let whole = n `div` unit
                         tenth = (n * 10 `div` unit) `mod` 10
                     in show whole ++ "." ++ show tenth

------------------------------------------------------------------------------
-- Drag and drop

-- | Where a drop would land: a tile of the folder view (its index in
-- 'Cmedit.DirView.dvShown'), a breadcrumb (its index), or an explorer row.
data DropWhere = DropTile !Int | DropCrumb !Int | DropExplorer !Int
  deriving (Eq, Show)

data DropTarget = DropTarget
  { dtPath  :: !FilePath
  , dtWhere :: !DropWhere
  } deriving (Eq, Show)

-- | What a press does if it turns out to be a click (released without
-- moving, or on the tile it was pressed on): nothing more, select one tile
-- (clearing marks), or toggle a mark. Tiles are named by path, not by
-- index: a re-list between press and release must not act on another tile.
data PressAction = PressNone | PressSelect !FilePath | PressToggle !FilePath
  deriving (Eq, Show)

-- | A left press on a tile, until its release. It becomes a drag once the
-- pointer moves off the pressed cell.
data FileDrag = FileDrag
  { fdFrom    :: !(Int, Int)        -- ^ The pressed cell (row, col).
  , fdAt      :: !(Int, Int)        -- ^ Where the pointer is.
  , fdPaths   :: ![FilePath]        -- ^ What a drag carries.
  , fdActive  :: !Bool              -- ^ It has moved: a drag, not a click.
  , fdClick   :: !PressAction       -- ^ The click's deferred part.
  , fdTarget  :: !(Maybe DropTarget) -- ^ A valid target under the pointer.
  , fdCopy    :: !Bool              -- ^ Ctrl is held: a drop copies.
  , fdPress   :: !(Maybe FilePath)  -- ^ The pressed tile: a release on it is a click.
  } deriving (Eq, Show)

-- | How a press ended.
data DragEnd
  = EndClick !PressAction                       -- ^ No movement (or back on the pressed tile): a click.
  | EndDrop !OpMode ![FilePath] !FilePath       -- ^ Dropped on a valid target.
  | EndCancel                                   -- ^ Dragged, and let go where nothing takes it.
  deriving (Eq, Show)

-- | A press at a cell on the tile @press@, that would drag @paths@.
dragBegin :: (Int, Int) -> Maybe FilePath -> [FilePath] -> PressAction -> FileDrag
dragBegin at press paths click =
  let !ps = foldr (\p acc -> length p `seq` acc) () paths `seq` paths
      !pr = fmap (\p -> length p `seq` p) press
  in FileDrag at at ps False click Nothing False pr

-- | Has the pointer left the pressed cell (the drag threshold: one cell)?
dragMoved :: (Int, Int) -> (Int, Int) -> Bool
dragMoved (r0, c0) (r1, c1) = max (abs (r1 - r0)) (abs (c1 - c0)) >= 1

-- | The pointer moved to @at@ with Ctrl @ctrl@; @mt@ is the folder under it
-- (the hub's hit test). The target is kept only when a drop there is allowed.
dragMotion :: (Int, Int) -> Bool -> Maybe DropTarget -> FileDrag -> FileDrag
dragMotion at ctrl mt fd =
  let active = fdActive fd || (not (null (fdPaths fd)) && dragMoved (fdFrom fd) at)
      mode = if ctrl then OpCopy else OpMove
      tgt | active, Just t <- mt, dropAllowed mode (fdPaths fd) (dtPath t) = Just t
          | otherwise = Nothing
  in fd { fdAt = at, fdActive = active, fdTarget = tgt, fdCopy = ctrl }

-- | The button came up at @at@ (with Ctrl @ctrl@, over @mt@, on the tile
-- @under@). Let go on the tile it was pressed on, a press that jittered a
-- cell is still a click.
dragRelease :: (Int, Int) -> Bool -> Maybe DropTarget -> Maybe FilePath -> FileDrag -> DragEnd
dragRelease at ctrl mt under fd0 =
  let fd = dragMotion at ctrl mt fd0
  in if not (fdActive fd) || (isJust under && under == fdPress fd) then EndClick (fdClick fd)
     else case fdTarget fd of
       Just t -> EndDrop (if fdCopy fd then OpCopy else OpMove) (fdPaths fd) (dtPath t)
       Nothing -> EndCancel
