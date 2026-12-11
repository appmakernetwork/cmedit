{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns #-}
-- | The folder view's typed path (plan 0050, section 3): the editable path
-- field Ctrl+L puts where the breadcrumbs were, its Tab completion, and the
-- answer the driver gives when Enter asks where a path leads.
--
-- Pure and Editor-independent. Listings and the Enter check are the
-- driver's (asynchronous jobs keyed by a generation, so a slow filesystem
-- never blocks the editor and a stale answer is dropped); this module only
-- says what the text means and what Tab does with a listing.
module Cmedit.DirNav
  ( -- * The field
    PathField(..)
  , PfWant(..)
  , newPathField
  , pfText
  , pfEdit
  , pfCloseCands
  , pfSetCand
  , maxPathCands
  , pathCandRows
    -- * What the text means
  , abbrevHome
  , expandTyped
  , splitTyped
  , typedFolder
    -- * Completion
  , Completion(..)
  , completeIn
  , completeFold
  , commonPrefixCI
  , candText
    -- * Enter
  , DirResolve(..)
  , ResolveFor(..)
    -- * Follow Terminal Folder
  , isLocalHost
  ) where

import Data.Char (toLower)
import Data.List (sortOn, isPrefixOf)
import Data.Text (Text)
import qualified Data.Text as T
import System.FilePath (dropTrailingPathSeparator, isAbsolute, isPathSeparator, pathSeparator, splitDirectories, joinPath, (</>))

import Cmedit.Search (SField(..), mkField)

-- | What a pending driver request is for.
data PfWant
  = WantNone      -- ^ Nothing pending (a listing may still land: it is kept for the next Tab).
  | WantTab       -- ^ Tab is waiting for the folder's listing.
  | WantGo        -- ^ Enter is waiting to hear where the path leads.
  deriving (Eq, Show)

-- | The path field: the text, the newest request's generation and purpose,
-- the last listing (of 'pfListDir', kept so repeated Tabs in one folder ask
-- once), the candidate list Tab shows, and a note (an error, or how many
-- matches) for the line under the bar.
data PathField = PathField
  { pfField   :: !SField
  , pfGen     :: !Int               -- ^ Generation of the newest request (0: none yet).
  , pfWant    :: !PfWant
  , pfListDir :: !FilePath          -- ^ The folder 'pfList' lists ("" for none).
  , pfList    :: ![(String, Bool)]  -- ^ Its entries: name, is a folder.
  , pfCands   :: ![(String, Bool)]  -- ^ The candidate list showing (empty: none).
  , pfBase    :: !String            -- ^ The typed text the candidates are appended to.
  , pfCandSel :: !Int               -- ^ The highlighted candidate, or -1.
  , pfCandTop :: !Int               -- ^ First visible candidate.
  , pfAmbig   :: !Bool              -- ^ The last Tab left several matches: the next one lists them.
  , pfFold    :: !Bool              -- ^ Those matches were found ignoring case: the next Tab matches so too.
  , pfNote    :: !Text
  } deriving (Eq, Show)

-- | A field holding @text@, the caret at its end.
newPathField :: String -> PathField
newPathField text = PathField
  { pfField = mkField (T.pack text), pfGen = 0, pfWant = WantNone
  , pfListDir = "", pfList = [], pfCands = [], pfBase = "", pfCandSel = -1, pfCandTop = 0
  , pfAmbig = False, pfFold = False, pfNote = T.empty }

pfText :: PathField -> String
pfText = T.unpack . sfText . pfField

-- | An edit to the text (a typed character, Backspace, a paste): the
-- candidate list closes, a pending Tab or Enter is forgotten (an Enter's
-- answer would be for text no longer there), and so is the note.
pfEdit :: (SField -> SField) -> PathField -> PathField
pfEdit f pf =
  let !fld = f (pfField pf)
  in pfCloseCands pf { pfField = fld, pfWant = WantNone, pfAmbig = False, pfFold = False, pfNote = T.empty }

pfCloseCands :: PathField -> PathField
pfCloseCands pf = pf { pfCands = [], pfBase = "", pfCandSel = -1, pfCandTop = 0 }

-- | Highlight candidate @i@ (wrapping) and put it in the field, scrolling
-- the list so it shows.
pfSetCand :: Int -> PathField -> PathField
pfSetCand i pf = case pfCands pf of
  [] -> pf
  cs ->
    let n = length cs
        !k = i `mod` n
        (nm, d) = cs !! k
        !txt = T.pack (candText (pfBase pf) nm d)
        vis = min n pathCandRows
        top0 = pfCandTop pf
        !top | k < top0 = k
             | k >= top0 + vis = k - vis + 1
             | otherwise = top0
    in pf { pfField = mkField txt, pfCandSel = k, pfCandTop = max 0 (min (n - vis) top) }

-- | At most this many candidates are listed (the rest are left out, and
-- the note says so).
maxPathCands :: Int
maxPathCands = 500

-- | Rows the candidate list shows at once; it scrolls beyond.
pathCandRows :: Int
pathCandRows = 10

------------------------------------------------------------------------------
-- What the text means

-- | A folder as the field first shows it: home as @~@, with a separator at
-- the end so typing continues inside it.
abbrevHome :: Maybe FilePath -> FilePath -> String
abbrevHome mhome path =
  let withSep p = if null p || isPathSeparator (last p) then p else p ++ [pathSeparator]
  in case mhome of
       Just home
         | let hp = splitDirectories home, not (null hp), length hp > 1
         , let pp = splitDirectories path, hp `isPrefixOf` pp ->
             withSep (joinPath ("~" : drop (length hp) pp))
       _ -> withSep path

-- | The absolute path the text names: @~@ and @~/...@ are under home, an
-- absolute path is itself, anything else is relative to @cwd@ (the folder
-- showing). Nothing is resolved on disk here: @..@ and links are the
-- driver's to settle when Enter asks.
expandTyped :: Maybe FilePath -> FilePath -> String -> FilePath
expandTyped mhome cwd s = case s of
  "~" | Just h <- mhome -> h
  ('~' : c : rest) | isPathSeparator c, Just h <- mhome -> if null rest then h else h </> rest
  _ | isAbsolute s -> s
    | null s -> cwd
    | otherwise -> cwd </> s

-- | The text split at its last separator: the folder part (with the
-- separator) and the name being typed.
splitTyped :: String -> (String, String)
splitTyped s =
  let (revFrag, revDir) = break isPathSeparator (reverse s)
  in (reverse revDir, reverse revFrag)

-- | The folder Tab completes in, for the text: its folder part expanded.
typedFolder :: Maybe FilePath -> FilePath -> String -> FilePath
typedFolder mhome cwd s =
  let (d, _) = splitTyped s
  in if null d then cwd else dropTrailingPathSeparator (expandTyped mhome cwd d)

------------------------------------------------------------------------------
-- Completion

-- | What Tab can do with a fragment in a listing.
data Completion
  = NoMatch
  | Unique String Bool                -- ^ The one match: its name, and whether it is a folder.
  | Several String [(String, Bool)]   -- ^ The matches' common prefix and the matches.
  deriving (Eq, Show)

-- | Complete @frag@ against a folder's entries. Names starting with it
-- match, case-sensitively when any do, else ignoring case (the fold is
-- per character, so lengths never change). Dot-files match only when the
-- view shows hidden files or the fragment itself starts with a dot.
completeIn :: Bool -> String -> [(String, Bool)] -> Completion
completeIn showHidden frag entries = fst (completeFold False showHidden frag entries)

-- | 'completeIn', told whether to ignore case from the start (@True@ when
-- the last Tab's matches were found so: completing @Ab@ to @abc@ must not
-- narrow the next Tab to the names that start with a lower-case @abc@).
-- Also says whether the matches it gives were found ignoring case.
completeFold :: Bool -> Bool -> String -> [(String, Bool)] -> (Completion, Bool)
completeFold foldFirst showHidden frag entries =
  let visible = [ e | e@(n, _) <- entries
                    , showHidden || take 1 frag == "." || take 1 n /= "." ]
      exact = if foldFirst then [] else [ e | e@(n, _) <- visible, frag `isPrefixOf` n ]
      fold = map toLower
      ci = [ e | e@(n, _) <- visible, fold frag `isPrefixOf` fold n ]
      folded = null exact
      ms = sortOn (\(n, _) -> (fold n, n)) (if folded then ci else exact)
      c = case ms of
        [] -> NoMatch
        [(n, d)] -> Unique n d
        _ -> Several (commonPrefixCI folded (map fst ms)) ms
  in (c, folded)

-- | The longest common prefix of the names (ignoring case when asked, the
-- characters then being the first name's).
commonPrefixCI :: Bool -> [String] -> String
commonPrefixCI _ [] = ""
commonPrefixCI ci (n0 : rest) = foldl common n0 rest
  where
    eq a b = if ci then toLower a == toLower b else a == b
    common acc n = map fst (takeWhile (uncurry eq) (zip acc n))

-- | The field's text with a candidate in place of the fragment: a folder
-- gets a separator so the next Tab looks inside it.
candText :: String -> String -> Bool -> String
candText base name isDir = base ++ name ++ [ pathSeparator | isDir ]

------------------------------------------------------------------------------
-- Enter

-- | Where a typed path leads, as the driver found it (canonical paths).
data DirResolve
  = ResolvedDir FilePath           -- ^ A folder that can be listed.
  | ResolvedFile FilePath          -- ^ Something else that exists: go to its folder and select it.
  | ResolveFailed Text             -- ^ Missing, or not readable: the message says which.
  deriving (Eq, Show)

-- | Who asked: the path field's Enter, or Follow Terminal Folder checking
-- the shell's new directory before the folder view follows it.
data ResolveFor = ForPathField | ForFollow
  deriving (Eq, Show)

------------------------------------------------------------------------------
-- Follow Terminal Folder

-- | Is the host an OSC 7 report names (@file:\/\/HOST\/path@) this
-- machine, whose name is @me@? No host, @localhost@, or this machine's name
-- (ignoring case; a short name matches its fully qualified form, as shells
-- report either). With @me@ unknown only the first two are.
isLocalHost :: String -> String -> Bool
isLocalHost me host =
  null h || h == "localhost" || (not (null m) && (h == m || short h == short m))
  where
    h = map toLower host
    m = map toLower me
    short = takeWhile (/= '.')
