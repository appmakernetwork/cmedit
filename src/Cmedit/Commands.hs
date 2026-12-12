-- | Command descriptions shared by the shortcut router, contextual menus,
-- command palette and clickable hints. The caller chooses the active scope.
module Cmedit.Commands where

import Cmedit.Menu
import Cmedit.Types
import Data.List (find)
import qualified Data.Text as T

data Command = Command
  { action :: !MenuAction, key :: !Key, shortcut :: !String
  , label :: !T.Text, hint :: !String }

entry :: Command -> MenuEntry
entry c = MEItem (label c) (T.pack (shortcut c)) (action c)

lookupKey :: Key -> [Command] -> Maybe MenuAction
lookupKey k cmds = action <$> find ((== k) . key) cmds

windows, results, marks, zoom :: [Command]
windows =
  [ Command MASwitcher KCtrlTab "Ctrl+Tab" "Switch Documents…" "Switch"
  , Command MALastFile (KAltChar '0') "Alt+0" "Last Document" "Last" ]
results =
  [ Command MAReturnResults (KFn 7 noMods) "F7" "Return to Results" "Results"
  , Command MANextResult (KFn 11 noMods) "F11" "Next Result" "Next"
  , Command MAPrevResult (KFn 11 shiftOnly) "Shift+F11" "Previous Result" "Previous" ]
marks =
  [ Command MAToggleMark (KFn 2 noMods) "F2" "Toggle Bookmark" "Mark"
  , Command MANextMark (KFn 2 shiftOnly) "Shift+F2" "Next Bookmark" "NextMark"
  , Command MAPrevMark (KFn 2 ctrlOnly) "Ctrl+F2" "Previous Bookmark" "PrevMark" ]
zoom =
  [ Command MAZoomIn (KChar '+') "+" "Zoom In" "ZoomIn"
  , Command MAZoomOut (KChar '-') "-" "Zoom Out" "ZoomOut"
  , Command MAZoomReset (KChar '0') "0" "Reset Zoom" "Reset" ]
width :: Command
width = Command MAImageWidth (KChar 'w') "W" "Fit Width" "FitWidth"
