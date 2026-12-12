-- | The shared workspace picker, walk ownership and overlay focus.
module Cmedit.EditorPicker where

import qualified Data.Text as T
import Data.Text (Text)
import Data.Maybe (isJust)
import Cmedit.ConfigFile (RecentEntry(..))
import Cmedit.DirView (DirView(..), DirSearch(..))
import qualified Cmedit.DirView as DV
import Cmedit.EditorState
import Cmedit.EditorDoc (openPathsList, dirScrollInto)
import Cmedit.QuickOpen (QuickOpen(..))
import qualified Cmedit.QuickOpen as Q

closeQuickOpen :: Editor -> Editor
closeQuickOpen ed = ed { edQuickOpen = Nothing, edFocus = target }
  where target = case edPickerOrigin ed of
          FExplorer | isJust (edExplorer ed) -> FExplorer
          FTerm | termShowing ed -> FTerm
          _ -> contentFocus ed

-- | Driver callback: the root has been canonicalised — install it, seed the
-- recents-first ordering (recently-used and open files under the root lead
-- while the walk streams in), and re-rank.
quickOpenSeed :: Int -> FilePath -> Editor -> Editor
quickOpenSeed gen root ed
  | Just dv <- edDirView ed, Just ds <- dvSearch dv, qoGen (dsQO ds) == gen =
      ed { edDirView = Just (DV.dvSearchSeed gen root dv) }
quickOpenSeed gen root ed = case edQuickOpen ed of
  Just qo | qoGen qo == gen ->
    let recents = [ T.pack rel
                  | p <- map rePath (edRecent ed) ++ openPathsList ed
                  , edPath ed /= Just p    -- you're already looking at the active file
                  , Just rel <- [relativeTo root p] ]
        dedup [] = []
        dedup (x : xs) = x : dedup (filter (/= x) xs)
    in ed { edQuickOpen = Just (Q.qoRescore qo { qoRoot = root
                                               , qoRecent = take 20 (dedup recents) }) }
  _ -> ed

-- The picker and the folder share one walker. A parked folder cannot
-- consume batches, so restart an interrupted query under a fresh generation.
reconcileWalk :: Int -> Editor -> (Editor, [Effect])
reconcileWalk running ed
  | Just qo <- edQuickOpen ed, qoRunning qo = noEff ed
  | Just dv <- edDirView ed, Just ds <- dvSearch dv, qoRunning (dsQO ds) =
      if qoGen (dsQO ds) == running then noEff ed else
        let gen = max running (edQuickGen ed) + 1
            fresh = Q.newQuickOpen gen (dvPath dv) [] []
            query = Q.qoEditField (const (qoField (dsQO ds))) fresh
            next = (DV.dvSearchStart gen dv) { dvSearch = Just ds { dsQO = query }, dvSel = 0, dvTop = 0 }
        in (ed { edDirView = Just next, edQuickGen = gen }, [EffQuickOpen gen (dvPath dv)])
  | running /= 0 = (ed, [EffStopQuick])
  | otherwise = noEff ed

-- | Driver callback: a batch of discovered files (workspace-relative paths).
quickFilesFound :: Int -> [Text] -> Editor -> Editor
quickFilesFound gen paths ed = case edQuickOpen ed of
  Just qo | qoGen qo == gen -> ed { edQuickOpen = Just (Q.qoAddFiles paths qo) }
  -- (or the folder view's search, which runs on the same walk)
  _ | Just dv <- edDirView ed -> dirScrollInto ed { edDirView = Just (DV.dvSearchFiles gen paths dv) }
  _ -> ed

-- | Driver callback: the walk finished.
quickDone :: Int -> Editor -> Editor
quickDone gen = finishQuick gen False

quickFailed :: Int -> String -> Editor -> Editor
quickFailed gen err ed
  | gen == edQuickGen ed = (quickDone gen ed) { edStatus = "File scan failed: " <> T.pack (take 160 err) }
  | otherwise = ed

finishQuick :: Int -> Bool -> Editor -> Editor
finishQuick gen capped ed = case edQuickOpen ed of
  Just qo | qoGen qo == gen -> ed { edQuickOpen = Just qo { qoRunning = False, qoTrunc = capped || qoTrunc qo } }
  _ | Just dv <- edDirView ed -> ed { edDirView = Just (DV.dvSearchFinish gen capped dv) }
  _ -> ed

-- | Geometry of the quick-open box: @(top, left, height, width)@. Shared by
-- the renderer and mouse hit-testing. Rows: border/title, the query input,
-- 'quickOpenViewH' list rows, a footer, and the bottom border.
quickOpenGeom :: Editor -> (Int, Int, Int, Int)
quickOpenGeom ed =
  let (rows, cols) = edSize ed
      n  = maybe 0 (length . qoMatches) (edQuickOpen ed)
      w  = max 40 (min 76 (cols - 4))
      vh = max 1 (min (max 1 n) (max 3 (rows - 9)))
      h  = vh + 4
      x  = max 0 ((cols - w) `div` 2)
      y  = max 1 ((rows - h) `div` 3)   -- sit high like a palette, not centred
  in (y, x, h, w)

quickOpenViewH :: Editor -> Int
quickOpenViewH ed = let (_, _, h, _) = quickOpenGeom ed in max 1 (h - 4)
