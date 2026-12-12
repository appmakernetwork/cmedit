-- | Compact reader locations. No rendered lines, file contents or scenes.
module Cmedit.Reading where

import Cmedit.History (pushHist)
import Data.Foldable (toList, foldl')
import qualified Data.Map.Strict as M
import qualified Data.Sequence as Seq
import Data.Sequence (Seq)
import qualified Data.Text as T
import Text.Read (readMaybe)

data Place = Paragraph !Int !Int | PdfText !Int !Int | Page !Int
           | Strip !Int !Int !Int !Int -- page, offset, zoom, pan (millionths)
           | LogLine !Int !Int !Int | Picture !Int !Int !Int !Int !Int !Int
           deriving (Read,Show,Eq,Ord)

data Entry = Entry !FilePath !Place deriving (Read,Show,Eq)
data Library = Library
  { positions :: !(Seq Entry)
  , bookmarks :: !(Seq Entry)
  , pending :: !(M.Map FilePath Place)
  } deriving (Eq, Show)

empty :: Library
empty = Library Seq.empty Seq.empty M.empty

-- Store at most 100 documents and 256 user marks across all files.
remember :: FilePath -> Place -> Library -> Library
remember path place lib =
  let !entry = Entry path place
  in lib { positions = pushHist 100 entry (Seq.filter (\(Entry p _) -> p /= path) (positions lib)) }

toggle :: FilePath -> Place -> Library -> (Library,Bool)
toggle path place lib =
  let !entry = Entry path place
      marks = bookmarks lib
      add = entry `notElem` marks
  in (lib { bookmarks = if add then pushHist 256 entry marks else Seq.filter (/= entry) marks }, add)

places :: FilePath -> Library -> [Place]
places path lib = [loc | Entry p loc <- toList (bookmarks lib), p == path]

forgetPending :: FilePath -> Library -> Library
forgetPending path lib = lib { pending = M.delete path (pending lib) }

renamePaths :: (FilePath -> FilePath) -> Library -> Library
renamePaths f lib =
  let move (Entry p loc) = let !q = f p in Entry q loc
      rewrite = foldl' (\xs e -> let !x = move e in xs Seq.|> x) Seq.empty
  in Library (rewrite (positions lib)) (rewrite (bookmarks lib)) (M.mapKeys f (pending lib))

encode :: Library -> T.Text
encode lib = T.unlines $ "CMeDit reading 1" :
  [T.pack (kind : show e) | (kind,xs) <- [('P',positions lib),('B',bookmarks lib)], e <- toList xs]

decode :: T.Text -> Library
decode txt = case T.lines txt of
  "CMeDit reading 1":rows ->
    let items kind limit = Seq.fromList (take limit
          [e | row <- take 356 rows, T.length row <= 16384
             , Just (k,rest) <- [T.uncons row], k == kind
             , Just e@(Entry path loc) <- [readMaybe (T.unpack rest)]
             , not (null path), valid loc])
        ps = items 'P' 100
    in Library ps (items 'B' 256) (M.fromList [(p,x) | Entry p x <- toList ps])
  _ -> empty
  where
    valid x = all (\n -> n >= 0 && n <= 1000000000) $ case x of
      Paragraph p l -> [p,l]
      PdfText p l -> [p,l]
      Page p -> [p]
      Strip p off z pan -> [p,off,z,pan]
      LogLine l t c -> [l,t,c]
      Picture w h a b c d -> [w,h,a,b,c,d]
