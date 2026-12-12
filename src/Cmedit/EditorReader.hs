-- | Reader actions shared by the menu, keyboard, hint bar and palette.
module Cmedit.EditorReader (readerAction) where

import Data.List (sort)
import qualified Cmedit.Commands as Cmd
import Cmedit.EditorState
import Cmedit.EditorDoc
import Cmedit.Menu
import qualified Cmedit.Reading as Reading
import qualified Data.Text as T

readerAction :: MenuAction -> Editor -> (Editor,[Effect])
readerAction action ed
  | action `notElem` map Cmd.action (readerCommands ed) = noEff ed
  | action == MAZoomReset = noEff $ if pageStripOn ed then stripZoomTo 1 (stripCentre ed) ed
                                    else refreshImage (zoomFull ed)
  | action == MAZoomIn || action == MAZoomOut =
      let up = action == MAZoomIn
      in noEff $ if pageStripOn ed then stripZoomStep up (stripCentre ed) ed else pdfZoomCentre up ed
  | action == MAImageWidth, Just im <- edImage ed =
      let (w,h) = imageDims im
          lo = computeLayout ed
          height = max 1 (min h (round (fromIntegral (2 * max 1 (loTextHeight lo)) * cellAspect ed
                                  * fromIntegral w / fromIntegral (max 1 (loTextWidth lo)))))
      in noEff (refreshImage ed { edImage = Just im { idCrop = Just (0,0,w,height) } })
  | Just p <- edPath ed, Just loc <- readingPlace ed =
      let lib = edReading ed
          (next,added) = Reading.toggle p loc lib
          marks = sort (Reading.places p lib)
          order = if action == MAPrevMark then reverse marks else marks
          after x = if action == MAPrevMark then x < loc else x > loc
      in if action == MAToggleMark
         then noEff ed { edReading = next, edStatus = if added then "Bookmark added" else "Bookmark removed" }
         else case filter after order ++ order of
           [] -> noEff ed { edStatus = "No bookmarks in this document. F2 adds one" }
           target:_ ->
             let origin = if loc == target then ed else pushNavHere ed
             in noEff (seekReading target origin) { edStatus = "Bookmark (" <> T.pack (show (length marks)) <> ")" }
  | otherwise = noEff ed
