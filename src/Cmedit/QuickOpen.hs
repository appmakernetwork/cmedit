{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The Ctrl+P "Go to File" quick-open picker: a query field, the streamed
-- list of workspace files, and a from-scratch fuzzy matcher that ranks them.
--
-- Like "Cmedit.Definition" this is Editor-independent data + pure helpers:
-- "Cmedit.Editor" interprets what picking a file means, and the IO tree walk
-- lives in "Cmedit.App" (streamed in over the same channel as search results,
-- with its own supersede generation).
--
-- Cost model: a full re-rank of every known file happens only when the QUERY
-- changes (one linear scoring pass per keystroke). Streamed batches of newly
-- discovered files are scored alone and merged into the ranked list, so a
-- 50k-file walk arriving in hundreds of batches never re-scores the world.
module Cmedit.QuickOpen
  ( QuickOpen(..)
  , newQuickOpen
  , qoQuery
  , qoAddFiles
  , qoRemovePaths
  , qoEditField
  , qoRescore
  , qoMoveSel
  , qoSelTo
  , maxQuickFiles
  , maxQuickResults
    -- * Command-palette mode (a leading '>')
  , qoCommandMode
  , qoPickedCommand
    -- * Fuzzy matching (exposed for tests)
  , fuzzyMatch
  ) where

import Data.Char (isUpper, toLower, ord)
import Data.Bits ((.&.), (.|.))
import qualified Data.ByteString as BS
import qualified Data.Text.Encoding as TE
import Data.List (findIndex, foldl', isPrefixOf, sortBy)
import Data.Ord (comparing, Down(..))
import Data.Sequence (Seq, (|>))
import qualified Data.Sequence as Seq
import qualified Data.Set as Set
import Data.Foldable (toList)
import Data.Text (Text)
import qualified Data.Text as T
import System.FilePath (addTrailingPathSeparator, (</>))

import Cmedit.Menu (MenuAction)
import Cmedit.Search (SField(..), mkField)

-- | Hard cap on files collected by the walk (a runaway tree stays cheap).
maxQuickFiles :: Int
maxQuickFiles = 50000

-- | How many ranked results are kept for display/scrolling.
maxQuickResults :: Int
maxQuickResults = 256

-- A ranked entry: score, path, matched char positions (for highlighting).
type Ranked = (Int, Text, [Int])

-- Cache the two character offsets used for every query. Never retain a
-- slice of another path or a previous picker generation here.
data Candidate = Candidate !Text !Int !Int !BS.ByteString deriving (Eq, Show)

prepare :: Text -> Candidate
prepare p = Candidate p len (T.length (fst (T.breakOnEnd "/" p))) bytes
  where
    len = T.length p
    -- One byte per ASCII character for short paths, at most 12.8 MB
    -- across the entire walk. Keep Unicode offsets in character space.
    -- High bit marks a word boundary, low bits contain the lowercase
    -- character. The matching loop never has to decode the path again.
    upper c = c >= 65 && c <= 90
    encode prev c =
      let lower = if upper c then c+32 else c
          boundary = prev == 47 || prev == 95 || prev == 45 || prev == 46 || prev == 32
                     || (upper c && not (upper prev))
      in (c, if boundary then lower .|. 128 else lower)
    bytes | len <= 256 && T.all (< '\128') p = snd (BS.mapAccumL encode 47 (TE.encodeUtf8 p))
          | otherwise = BS.empty

data QuickOpen = QuickOpen
  { qoGen     :: !Int              -- ^ Supersede id for the background walk.
  , qoRoot    :: !FilePath         -- ^ Workspace root the paths are relative to.
  , qoField   :: !SField           -- ^ The query input.
  , qoFiles   :: !(Seq Candidate)       -- ^ Discovered files (workspace-relative), walk order.
  , qoNarrow  :: !(Maybe (Seq Candidate)) -- all matches, only for selective queries
  , qoWindows :: !Bool -- an in-memory open-document picker
  , qoPinned  :: !Bool -- a deliberate selection follows the path across batches
  , qoRecent  :: ![Text]           -- ^ Recently-used files (relative), best-first — lead when the query is empty.
  , qoCommands :: ![(Text, MenuAction)] -- ^ Every menu command (label, action) — searched when the query starts with @>@.
  , qoTrunc   :: !Bool             -- ^ The walk hit 'maxQuickFiles'.
  , qoRunning :: !Bool             -- ^ The walk is still streaming.
  , qoMatches :: ![Ranked]         -- ^ Ranked results, best first (display order).
  , qoTotal   :: !Int              -- ^ Matches before the display cap.
  , qoSel     :: !Int
  , qoTop     :: !Int
  } deriving (Eq, Show)

newQuickOpen :: Int -> FilePath -> [Text] -> [(Text, MenuAction)] -> QuickOpen
newQuickOpen gen root recent commands = qoRescore QuickOpen
  { qoGen = gen, qoRoot = root, qoField = mkField ""
  , qoFiles = Seq.empty, qoNarrow = Nothing, qoPinned = False, qoWindows = False, qoRecent = recent, qoCommands = commands
  , qoTrunc = False, qoRunning = True
  , qoMatches = [], qoTotal = 0, qoSel = 0, qoTop = 0 }

-- | Is the picker in command-palette mode (query starts with @>@)?
qoCommandMode :: QuickOpen -> Bool
qoCommandMode qo = qoWindows qo || ">" `T.isPrefixOf` qoQuery qo

-- | The action of the selected row, when in command-palette mode.
qoPickedCommand :: QuickOpen -> Maybe MenuAction
qoPickedCommand qo
  | not (qoCommandMode qo) = Nothing
  | otherwise = case drop (qoSel qo) (qoMatches qo) of
      ((_, lbl, _) : _) -> lookup lbl (qoCommands qo)
      []                -> Nothing

qoQuery :: QuickOpen -> Text
qoQuery = sfText . qoField

-- Ranking order: best score first, then shortest path, then name.
rankOrd :: Ranked -> (Down Int, Int, Text)
rankOrd (s, p, _) = (Down s, T.length p, p)

-- Recents outrank everything when the query is empty, best-first.
recentRanked :: [Text] -> [Ranked]
recentRanked rs = [ (recentScoreBase - i, p, []) | (i, p) <- zip [0 ..] rs ]

recentScoreBase :: Int
recentScoreBase = 1000000

-- | Fold a streamed batch of discovered files in and merge them into the
-- ranked list — scoring only the batch, not the whole set.
qoAddFiles :: [Text] -> QuickOpen -> QuickOpen
qoAddFiles new qo
  -- In command mode streamed files only accumulate; the visible list is
  -- commands and must not be disturbed.
  | qoCommandMode qo =
      let room = maxQuickFiles - Seq.length (qoFiles qo)
      in qo { qoFiles = appendPaths qo (take room new)
            , qoTrunc = qoTrunc qo || length new > room }
qoAddFiles new qo =
  let room = maxQuickFiles - Seq.length (qoFiles qo)
      add  = take room new
      q = qoQuery qo
      recentSet = Set.fromList (qoRecent qo)
      scoredNew
        | T.null q  = [ (0, p, []) | p <- add, not (Set.member p recentSet) ]
        | otherwise = [ (s, p, ps) | p <- add, Just (s, ps) <- [fuzzyMatch q p] ]
      sortedNew = sortBy (comparing rankOrd) scoredNew
      merged = take maxQuickResults (mergeOn rankOrd (qoMatches qo) sortedNew)
      selected = case drop (qoSel qo) (qoMatches qo) of
        (_,path,_):_ | qoPinned qo -> findIndex (\(_,p,_) -> p == path) merged
        _ -> Nothing
      i = maybe (qoSel qo) id selected
  in clampSel qo { qoSel = i, qoTop = max 0 (qoTop qo + i - qoSel qo)
                 , qoNarrow = Nothing, qoFiles = appendPaths qo add
                 , qoTrunc = qoTrunc qo || length new > room
                 , qoMatches = merged
                 , qoTotal = qoTotal qo + length scoredNew }

appendPaths :: QuickOpen -> [Text] -> Seq Candidate
appendPaths qo = foldl' (\xs p -> let !x = prepare p in xs |> x) (qoFiles qo)

mergeOn :: Ord k => (a -> k) -> [a] -> [a] -> [a]
mergeOn key = go
  where
    go [] ys = ys
    go xs [] = xs
    go (x : xs) (y : ys)
      | key x <= key y = x : go xs (y : ys)
      | otherwise      = y : go (x : xs) ys

-- | Remove files matching any deleted path (or living under a deleted
-- directory) and re-score the matches.
qoRemovePaths :: [FilePath] -> QuickOpen -> QuickOpen
qoRemovePaths [] qo = qo
qoRemovePaths deleted qo =
  let root = qoRoot qo
      delSet = Set.fromList deleted
      delPfxs = map addTrailingPathSeparator deleted
      isGone rel =
        let p = root </> T.unpack rel
        in Set.member p delSet || any (`isPrefixOf` p) delPfxs
      !files' = Seq.filter (\(Candidate p _ _ _) -> not (isGone p)) (qoFiles qo)
      !recent' = filter (not . isGone) (qoRecent qo)
  in if Seq.length files' == Seq.length (qoFiles qo) && length recent' == length (qoRecent qo)
       then qo
       else qoRescore qo { qoFiles = files', qoRecent = recent' }

-- | Apply an edit to the query field, then re-rank from scratch (resetting
-- the selection to the best match).
qoEditField :: (SField -> SField) -> QuickOpen -> QuickOpen
qoEditField f qo =
  let field = f (qoField qo)
      next = qo { qoField = field, qoSel = 0, qoTop = 0, qoPinned = False }
  in case qoNarrow qo of
       Just xs | not (qoCommandMode next), qoQuery qo `T.isPrefixOf` sfText field -> scoreFiles xs next
       _ -> qoRescore next

-- | Recompute the ranked matches for the current query over everything known.
-- Empty query: recents lead, then all files (shortest path first). Otherwise
-- every file is fuzzy-scored and the best 'maxQuickResults' kept.
qoRescore :: QuickOpen -> QuickOpen
qoRescore input
  -- Command palette: fuzzy-rank the menu commands ('>' alone lists them all
  -- in menu order).
  | Just cq0 <- if qoWindows qo then Just q else T.stripPrefix ">" q =
      let cq = T.strip cq0
          scored
            | T.null cq = [ (0, lbl, []) | (lbl, _) <- qoCommands qo ]
            | otherwise = [ (s, lbl, ps)
                          | (lbl, _) <- qoCommands qo
                          , Just (s, ps) <- [fuzzyMatch cq lbl] ]
          ranked | T.null cq = scored                       -- keep menu order
                 | otherwise = sortBy (comparing rankOrd) scored
      in clampSel qo { qoMatches = take maxQuickResults ranked
                     , qoTotal = length scored }
  | T.null q =
      let recentSet = Set.fromList (qoRecent qo)
          rest = [ (0, p, []) | Candidate p _ _ _ <- toList (qoFiles qo), not (Set.member p recentSet) ]
          ranked = recentRanked (qoRecent qo) ++ sortBy (comparing rankOrd) rest
      in clampSel qo { qoMatches = take maxQuickResults ranked
                     , qoTotal = length (qoRecent qo) + length rest }
  | otherwise = scoreFiles (qoFiles qo) qo
  where qo = input { qoNarrow = Nothing }
        q = qoQuery qo

-- Keep at most 256 ranking keys. Defer position lists until a row wins.
-- Retain a narrowing set only while small, never a chain of past queries.
scoreFiles :: Seq Candidate -> QuickOpen -> QuickOpen
scoreFiles xs qo =
  let !term = qoQuery qo
      query = map toLower (T.unpack term)
      step (!n, !best, !subset) x@(Candidate p len base bytes) =
        let !s = if BS.null bytes then maybe minBound id (matchScore query p base)
                 else asciiScore query bytes base
        in if s == minBound then (n,best,subset) else
            let key = (Down s, len, p)
                winners | Set.size best < maxQuickResults = Set.insert key best
                        | key < Set.findMax best = Set.insert key (Set.deleteMax best)
                        | otherwise = best
                kept | n >= 4096 = Nothing
                     | otherwise = case subset of
                         Nothing -> Nothing
                         Just ys -> Just $! ys |> x
            in (n+1, winners, kept)
      (!count, !top, !small) = foldl' step (0, Set.empty, Just Seq.empty) xs
      rows = [ (s,p,maybe [] snd (fuzzyMatch term p)) | (Down s,_,p) <- Set.toAscList top ]
  in clampSel qo { qoTotal = count, qoMatches = rows, qoNarrow = small }

clampSel :: QuickOpen -> QuickOpen
clampSel qo =
  let n = length (qoMatches qo)
  in qo { qoSel = max 0 (min (max 0 (n - 1)) (qoSel qo)) }

-- | Move the selection by @d@ rows, keeping it inside a @vh@-row window.
qoMoveSel :: Int -> Int -> QuickOpen -> QuickOpen
qoMoveSel d vh qo = qoSelTo (qoSel qo + d) vh qo

qoSelTo :: Int -> Int -> QuickOpen -> QuickOpen
qoSelTo i vh qo =
  let n = length (qoMatches qo)
      sel = max 0 (min (max 0 (n - 1)) i)
      top | sel < qoTop qo       = sel
          | sel >= qoTop qo + vh = sel - vh + 1
          | otherwise            = qoTop qo
      maxTop = max 0 (n - vh)
  in qo { qoPinned = True, qoSel = sel, qoTop = max 0 (min maxTop top) }

------------------------------------------------------------------------------
-- Fuzzy matching

-- | Score @query@ against @path@ (case-insensitive subsequence). Returns the
-- score and the matched character positions for highlighting; 'Nothing' when
-- the query is not a subsequence. Two alignments are tried — from the path
-- start and anchored at the basename — and the better one wins, so @edi@
-- prefers @src\/editor.hs@'s basename over a scattered directory match.
fuzzyMatch :: Text -> Text -> Maybe (Int, [Int])
fuzzyMatch q0 path
  | T.null q0 = Just (0, [])
  | otherwise = do
      let base = T.length (fst (T.breakOnEnd "/" path))
          q = map toLower (T.unpack q0)
      (score,start) <- bestStart q path base
      pure (score, positions start (T.drop start path) q)
  where
    positions _ _ [] = []
    positions !i rest query@(x:xs) = case T.uncons rest of
      Nothing -> []
      Just (c,cs) | toLower c == x -> i : positions (i+1) cs xs
                  | otherwise -> positions (i+1) cs query

matchScore :: String -> Text -> Int -> Maybe Int
matchScore q p base = fst <$> bestStart q p base

-- The same two greedy alignments as bestStart. ASCII needs neither
-- Unicode case tables nor a newly sliced Text per character.
asciiScore :: String -> BS.ByteString -> Int -> Int
asciiScore query bytes base =
  let scan start = go start query (-1) (-2) 0 0
      go !_ [] !first !_ !score !gap =
        let !value = score - min 40 gap
        in if first >= base then value else max value (scan base)
      go !i q@(x:xs) !first !lastHit !score !gap
        | i >= BS.length bytes = minBound
        | c .&. 127 /= ord x = go (i+1) q first lastHit score gap
        | otherwise =
            let boundary = c >= 128
                bonus = (if i == lastHit+1 then 8 else 0) + (if boundary then 12 else 0)
                      + (if first < 0 && i >= base then 24 else 0)
                      + (if first < 0 && i == base then 8 else 0)
            in go (i+1) xs (if first < 0 then i else first) i (score+10+bonus)
                 (if first < 0 then 0 else gap+i-lastHit-1)
        where
          c = fromIntegral (BS.index bytes i) :: Int
  in scan 0

-- Fuse greedy matching and scoring. Each skipped character between hits
-- contributes to the same capped spread penalty as the position-list score.
bestStart :: String -> Text -> Int -> Maybe (Int,Int)
bestStart q path base = do
  (total, first) <- scan 0 path
  let normal = (total,0)
  if first >= base then pure normal else case scan base (T.drop base path) of
    Just (s,_) | s > total -> pure (s,base)
    _ -> pure normal
  where
    scan start txt = go start '/' txt q (-1) (-2) 0 0
    go !_ !_ !_ [] !first !_ !score !gap = Just (score - min 40 gap,first)
    go !i !prev !txt query@(x:xs) !first !lastHit !score !gap =
      case T.uncons txt of
        Nothing -> Nothing
        Just (c,cs)
          | toLower c /= x -> go (i+1) c cs query first lastHit score gap
          | otherwise ->
              let boundary = prev == '/' || prev == '_' || prev == '-' || prev == '.' || prev == ' '
                              || (isUpper c && not (isUpper prev))
                  bonus = (if i == lastHit+1 then 8 else 0) + (if boundary then 12 else 0)
                        + (if first < 0 && i >= base then 24 else 0)
                        + (if first < 0 && i == base then 8 else 0)
              in go (i+1) c cs xs (if first < 0 then i else first) i (score+10+bonus)
                   (if first < 0 then 0 else gap+i-lastHit-1)
