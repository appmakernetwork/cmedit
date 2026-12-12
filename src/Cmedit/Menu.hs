{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The menu-bar definition and its navigation state. This module is pure
-- data: it knows what the menus look like and which 'MenuAction' each item
-- triggers, but not how to perform them. "Cmedit.Editor" interprets the
-- actions.
module Cmedit.Menu
  ( MenuAction(..)
  , MenuEntry(..)
  , Menu(..)
  , menuBar
  , MenuState(..)
  , closedMenu
  , menuAt
  , menuTitleDisp
  , entriesOf
  , selectableIndices
  , firstSelectable
  , menuAccelFor
  , parseMnemonic
  , mnemonicChar
  , mnemonicItem
  , mnemonicItemIn
  , isWindowMenu
  , isFileMenu
  , isTerminalMenu
  ) where

import Data.Char (toLower)
import Data.Maybe (listToMaybe)
import Data.Text (Text)
import qualified Data.Text as T

-- | Every command reachable from the menus (and from keyboard shortcuts).
data MenuAction
  = MANew | MAOpen | MAOpenFolder | MACloseFolder | MASave | MASaveAs | MASaveAll | MARevert | MACloseFile | MAExit
  | MASettings                 -- ^ Open the Settings dialog (every config key as a live choice row).
  | MAQuickOpen                -- ^ The fuzzy go-to-file picker (Ctrl+P).
  | MAPalette                  -- ^ The command palette (quick open in '>' mode).
  | MAUndo | MARedo
  | MACut | MACopy | MAPaste | MADelete | MASelectAll
  | MADuplicateLine | MAMoveLineUp | MAMoveLineDown | MADeleteLine | MAJoinLines
  | MAToggleComment
  | MAFind | MAFindNext | MAFindPrev | MAReplace | MAGoToLine
  | MANextProblem              -- ^ Jump to the next linter diagnostic (F8).
  | MAPrevProblem              -- ^ Jump to the previous one (Shift+F8).
  | MAFindInFiles | MAReplaceInFiles   -- ^ Workspace-wide (multi-file) find / replace.
  | MAGoToDef                  -- ^ Go to the definition of the identifier at the cursor.
  | MAGoToBracket              -- ^ Jump to the bracket matching the one at the cursor.
  | MANavBack | MANavFwd       -- ^ Navigation history: go back / forward (Alt+Left / Alt+Right).
  | MAToggleWordWrap | MAToggleLineNumbers | MAToggleWhitespace
  | MAToggleExplorer           -- ^ Show/focus/hide the file-explorer panel.
  | MAFollowTerminal           -- ^ Toggle Follow Terminal Folder: a cd in the terminal panel moves the folder view in front (plan 0050, section 3).
  | MAFolderLayout             -- ^ Folder view: switch between the grid and the details list (Ctrl+1 / Ctrl+2; plan 0050, section 4b).
  | MAFolderSortName | MAFolderSortDate | MAFolderSortSize | MAFolderSortType
                               -- ^ Folder view: sort by name, date modified, size or type; the order in use reverses.
  | MAFolderSortReverse        -- ^ Folder view: the same order the other way round (Alt+Shift+S).
  | MAFolderDirsFirst          -- ^ Folder view: folders before files, or mixed in.
  | MAFolderView               -- ^ Open the graphical folder view of the workspace folder (or the active file's folder); pixel terminals only (plan 0047).
  | MAToggleGraphicsMode       -- ^ Toggle full Kitty graphical text & UI chrome mode; Kitty terminals only (plan 0049).
  | MAToggleProseMode          -- ^ Toggle mixed-size proportional prose/Markdown mode (plan 0049 Phase 3).
  | MAToggleCsv                -- ^ Toggle CSV table view (for .csv files).
  | MAToggleRtf                -- ^ Toggle the formatted RTF view (for .rtf files); shares Alt+T with 'MAToggleCsv', which no file can also be.
  | MATogglePageView            -- ^ Switch a PDF between its page view (the pages as pictures) and its reflow view (Alt+T).
  | MAPageFit                   -- ^ The PDF page view's layout: one page fitted in the window, or the continuous fit-width column (W).
  | MAPageDrag                  -- ^ What a drag over the PDF page view does: zoom into the box, or select the text in it (S).
  | MAToggleSvg                -- ^ Swap an SVG between the picture it draws and its source (Alt+T, for .svg/.svgz files; no file is also a CSV, RTF or container).
  | MAArchiveView              -- ^ Swap a ZIP container (.docx/.xlsx/.epub) between its rendered reading view and its archive listing. Shares Alt+T with the two toggles above for the same reason they share it: Alt+T means "show this file as the other thing it is", and a file is only ever one kind of container.
  | MAToggleFreezeHeader       -- ^ Freeze the first table row while scrolling.
  | MASortColumn               -- ^ Sort the table by the current column (toggles asc/desc).
  | MACycleLineEnding          -- ^ Switch the saved line ending (LF ⇄ CRLF).
  | MAToggleBom                -- ^ Toggle the UTF-8 BOM written on save.
  | MAToggleTheme              -- ^ Open the theme picker dialog (auto / dark-terminal / light-terminal / cherry-blossom / flashbang / midnight / graphite, live-previewed).
  | MASwitchFile !Int          -- ^ Switch to the open file at this index.
  | MARecentFile !Int          -- ^ Open the k-th entry of the File menu's recent-files list.
  | MARestoreSession !Int      -- ^ Restore the k-th entry of the File menu's recent-sessions list (a driver round trip: restoring is file IO by definition). Adds to what is open; it never closes anything.
  | MAToggleMark | MANextMark | MAPrevMark | MAZoomIn | MAZoomOut | MAZoomReset | MAImageWidth
  | MASwitcher | MALastFile | MAReturnResults | MANextResult | MAPrevResult
  | MANextFile | MAPrevFile
  | MAAbout | MAHelp
  | MAManual                   -- ^ Open the built-in manual as a read-only document.
  | MAEditImage                 -- ^ Show or leave image edit mode on a picture (E): draw arrows, boxes, text over it, then save or copy the result. Pruned unless the terminal shows pixels (kitty or sixel).
  | MACropImage                 -- ^ Start a crop / straighten frame in image edit mode (X).
  | MARotateCCW                 -- ^ Rotate the picture 90° anticlockwise.
  | MARotateCW                  -- ^ Rotate the picture 90° clockwise.
  | MARotate180                 -- ^ Rotate the picture 180°.
  | MAFlipH                     -- ^ Flip the picture horizontally (left-to-right).
  | MAFlipV                     -- ^ Flip the picture vertically (top-to-bottom).
  | MAResizeImage               -- ^ Open the Resize Image dialog.
  | MAClearRetouchSource        -- ^ Clear the sampled Clone/Heal source (Heal returns to auto).
  -- The terminal panel (plan 0046).
  | MAToggleTerminal            -- ^ The @terminal-key@ (Ctrl+`): show and focus the panel, or move between it and the document.
  | MAOpenTerminal              -- ^ File ▸ Open Terminal Panel: show and focus the panel (starting a terminal if there is none); never moves the keys away from it.
  | MANewTerminal               -- ^ Start another terminal (a tab in the panel).
  | MACloseTerminal             -- ^ Close the active terminal (asks first when a command is running).
  | MANextTerminal | MAPrevTerminal
  | MAMaximiseTerminal          -- ^ Give the panel every row but the document's minimum, or restore it.
  | MAHideTerminal              -- ^ Hide the panel; its terminals keep running.
  | MAClearScrollback           -- ^ Forget the active terminal's scrollback.
  | MATermInterrupt             -- ^ SIGINT to the active terminal's foreground job.
  | MATermKill                  -- ^ SIGKILL to the active terminal's foreground job.
  | MATermTerminate             -- ^ SIGTERM to the active terminal's foreground job.
  | MATermPause                 -- ^ SIGSTOP to the active terminal's foreground job.
  | MATermResume                -- ^ SIGCONT to the active terminal's foreground job.
  | MATermSendSelection         -- ^ Type the document's selection (or line) into the terminal (phase H2).
  | MATermOpenOutput            -- ^ Open the last command's output (or the terminal's selection) as a document (phase H2).
  | MATermOpenScrollback        -- ^ Open the whole scrollback as a document.
  | MATermPrevCmd | MATermNextCmd  -- ^ Scroll the terminal to the previous / next command's prompt.
  | MATermErrors                -- ^ Read the errors in the last command's output into the problems list.
  | MATermRerun                 -- ^ Toggle "Rerun on Save" for the active terminal's last command.
  | MAFilterSelection           -- ^ Edit ▸ Filter Selection Through Command: run a command on the selection and replace it.
  | MATermActivity              -- ^ The live Terminal Activity report (phase H3).
  | MAHostSplit                 -- ^ Ask the terminal cmedit runs in (tmux, zellij, WezTerm, kitty, Windows Terminal) to split and start a shell.
  | MANop
  deriving (Eq, Show)

-- | One row in a dropdown: either a command or a separator.
data MenuEntry
  = MEItem !Text !Text !MenuAction   -- ^ label, accelerator hint, action
  | MESep
  deriving (Eq, Show)

-- | A top-level menu: a title plus its dropdown entries.
data Menu = Menu
  { menuTitle   :: !Text
  , menuEntries :: ![MenuEntry]
  } deriving (Eq, Show)

-- | The full menu bar, in display order.
-- Item labels use an ampersand to mark the mnemonic key (e.g. @E&xit@ ->
-- press @x@); 'parseMnemonic' strips it for display.
menuBar :: [Menu]
menuBar =
  [ Menu "&File"
      [ MEItem "&New"            "Ctrl+N" MANew
      , MEItem "&Open\x2026"     "Ctrl+O" MAOpen
      , MEItem "Open &Folder\x2026" "" MAOpenFolder
      -- (the key shown is the configured @terminal-key@: 'relabelEntry')
      , MEItem "Open Terminal &Panel" "Ctrl+`" MAOpenTerminal
      , MEItem "Go to F&ile\x2026" "Ctrl+P" MAQuickOpen
      , MEItem "&Save"           "Ctrl+S" MASave
      , MEItem "Save &As\x2026"  "Ctrl+Shift+S" MASaveAs
      , MEItem "Save A&ll"       "" MASaveAll
      , MEItem "Re&vert"         "" MARevert
      , MESep
      , MEItem "&Close File"     "Ctrl+W" MACloseFile
      , MEItem "Close Fol&der"   "" MACloseFolder
      , MESep
      , MEItem "Se&ttings\x2026" "Ctrl+," MASettings
      , MEItem "E&xit"           "Ctrl+Q" MAExit
      ]
  , Menu "&Edit"
      [ MEItem "&Undo"           "Ctrl+Z" MAUndo
      , MEItem "&Redo"           "Ctrl+Y" MARedo
      , MESep
      , MEItem "Cu&t"            "Ctrl+X" MACut
      , MEItem "&Copy"           "Ctrl+C" MACopy
      , MEItem "&Paste"          "Ctrl+V" MAPaste
      , MEItem "&Delete"         "Del"    MADelete
      , MESep
      , MEItem "Dup&licate Line" "Ctrl+D" MADuplicateLine
      , MEItem "&Move Line Up"   "Alt+\x2191" MAMoveLineUp
      , MEItem "Mo&ve Line Down" "Alt+\x2193" MAMoveLineDown
      , MEItem "D&elete Line"    "Ctrl+Shift+K" MADeleteLine
      , MEItem "&Join Lines"     "Alt+J"  MAJoinLines
      , MEItem "Toggle C&omment" "Ctrl+/" MAToggleComment
      , MESep
      , MEItem "Select &All"     "Ctrl+A" MASelectAll
      , MEItem "&Filter Selection Through Command\x2026" "" MAFilterSelection
      -- Picture transforms (pruned unless image edit mode is active).
      , MESep
      , MEItem "Cr&op / Straighten\x2026" "X" MACropImage
      , MEItem "Rotate &Left 90\x00B0"    ""  MARotateCCW
      , MEItem "Rotate Ri&ght 90\x00B0"   ""  MARotateCW
      , MEItem "Rotate &180\x00B0"        ""  MARotate180
      , MEItem "Flip &Horizontal"         ""  MAFlipH
      , MEItem "Flip &Vertical"           ""  MAFlipV
      , MEItem "Resi&ze Image\x2026"      ""  MAResizeImage
      , MESep
      -- A picture's (pruned elsewhere; relabelled "Done Editing" while
      -- the mode shows).
      , MEItem "Edit &Image"      "E"      MAEditImage
      ]
  , Menu "F&ind"
      [ MEItem "&Find\x2026"     "Ctrl+F" MAFind
      , MEItem "Find &Next"      "F3"     MAFindNext
      , MEItem "Find &Previous"  "Shift+F3" MAFindPrev
      , MEItem "&Replace\x2026"  "Ctrl+R" MAReplace
      , MESep
      , MEItem "Find in Fi&les\x2026"    "F4" MAFindInFiles
      , MEItem "Replace in Files\x2026"  "F6" MAReplaceInFiles
      , MESep
      , MEItem "Go to &Definition" "F12" MAGoToDef
      , MEItem "&Go to Line\x2026" "Ctrl+G" MAGoToLine
      , MEItem "Go to &Bracket"  "Ctrl+]" MAGoToBracket
      , MEItem "Next Proble&m"   "F8"     MANextProblem
      , MEItem "Pre&vious Problem" "Shift+F8" MAPrevProblem
      , MESep
      , MEItem "Go Bac&k"        "Alt+\x2190" MANavBack
      , MEItem "Go For&ward"     "Alt+\x2192" MANavFwd
      ]
  , Menu "&View"
      [ MEItem "&Table View (CSV)" "Alt+T" MAToggleCsv
      , MEItem "&Freeze Header Row" "" MAToggleFreezeHeader
      , MEItem "S&ort by Column"   "Alt+S" MASortColumn
      -- Mutually exclusive with the table rows above: a file is .csv or .rtf,
      -- so at most one of these groups survives 'Cmedit.Editor.pruneEntries'.
      , MEItem "For&matted View (RTF)" "Alt+T" MAToggleRtf
      -- Likewise for .svg: the picture/source toggle.
      , MEItem "SVG &Picture" "Alt+T" MAToggleSvg
      -- And for a PDF: relabelled "Reflow View" while the pages show.
      , MEItem "&Page View" "Alt+T" MATogglePageView
      -- The page view's two switches (relabelled to say what they switch
      -- to, and pruned unless the page view is showing).
      , MEItem "F&it Width" "W" MAPageFit
      , MEItem "Drag Selects Te&xt" "S" MAPageDrag
      -- Relabelled per document ("Document View" when the listing is what is
      -- showing) and pruned unless the active file is a container that has
      -- both views.
      , MEItem "&Archive Contents" "Alt+T" MAArchiveView
      , MESep
      , MEItem "&Word Wrap"       "Alt+Z" MAToggleWordWrap
      , MEItem "&Line Numbers"    "Alt+L" MAToggleLineNumbers
      , MEItem "White&space"      ""      MAToggleWhitespace
      , MEItem "&Explorer"        "Ctrl+B" MAToggleExplorer
      -- (pruned unless the terminal draws pixels: 'Cmedit.Editor.pruneEntries')
      , MEItem "Fol&der View"     ""      MAFolderView
      -- (folder view only; relabelled with its state, "...: on"; it takes
      -- Line Numbers' letter, which the folder view prunes)
      , MEItem "Fo&llow Terminal Folder: off" "" MAFollowTerminal
      -- (folder view only, plan 0050 section 4b: the layout row says what it
      -- switches to; the order in use shows its direction as its key hint;
      -- the letters are ones the folder view's own pruning frees)
      , MEItem "Deta&ils View"     "Ctrl+2" MAFolderLayout
      , MEItem "Sort by &Name"     ""      MAFolderSortName
      , MEItem "Sort by D&ate Modified" "" MAFolderSortDate
      , MEItem "Sort by Si&ze"     ""      MAFolderSortSize
      , MEItem "Sort by Ty&pe"     ""      MAFolderSortType
      , MEItem "Re&verse Order"    "Alt+Shift+S" MAFolderSortReverse
      , MEItem "Folders &First: on" ""     MAFolderDirsFirst
      -- (pruned unless running on Kitty with known cell pixels; relabelled on/off)
      , MEItem "Full &Graphics Mode: off" "" MAToggleGraphicsMode
      -- (pruned outside Kitty/GUI plain-text mode; relabelled on/off)
      , MEItem "Prose &View: off" "" MAToggleProseMode
      -- (the key shown is the configured @terminal-key@: 'relabelEntry')
      , MEItem "Te&rminal"        "Ctrl+`" MAToggleTerminal
      , MEItem "Terminal Activit&y" "F9"  MATermActivity
      , MESep
      -- Labels are rewritten per document to show the current value
      -- (Cmedit.Editor.relabelEntries).
      , MEItem "Line E&ndings: LF" "" MACycleLineEnding
      , MEItem "&UTF-8 BOM: off"   "" MAToggleBom
      , MEItem "The&me: dark\x2026" "" MAToggleTheme
      ]
  , Menu "&Window"
      [ MEItem "&Next File"       "Alt+." MANextFile
      , MEItem "&Previous File"   "Alt+," MAPrevFile
      ]
  -- The terminal panel. Every entry is pruned when the platform has no
  -- pseudo-terminal except the host split. The menu itself is off the bar
  -- until a terminal exists ('Cmedit.Editor.menuShown'); File ▸ Open
  -- Terminal Panel and View ▸ Terminal start one.
  , Menu "Te&rminal"
      -- (every letter is used once, in every relabelled state: see
      -- 'Cmedit.Editor.relabelEntry' and 'Cmedit.EditorCouple.coupleRelabel';
      -- the keys shown are the ones that work where the menu was opened)
      [ MEItem "&New Terminal"      "Ctrl+Shift+`" MANewTerminal
      , MEItem "&Close Terminal"    ""          MACloseTerminal
      , MEItem "Ne&xt Terminal"     "Ctrl+PgDn" MANextTerminal
      , MEItem "&Previous Terminal" "Ctrl+PgUp" MAPrevTerminal
      , MESep
      , MEItem "&Maximise Panel"    ""          MAMaximiseTerminal
      , MEItem "&Hide Panel"        ""          MAHideTerminal
      , MEItem "C&lear Scrollback"  ""          MAClearScrollback
      , MESep
      , MEItem "&Interrupt (SIGINT)" ""         MATermInterrupt
      , MEItem "&Terminate (SIGTERM)" ""        MATermTerminate
      , MEItem "&Kill Command (SIGKILL)" ""     MATermKill
      , MEItem "Pa&use (SIGSTOP)"   ""          MATermPause
      , MEItem "Resume (SI&GCONT)"  ""          MATermResume
      , MESep
      , MEItem "Pre&vious Command"  "Ctrl+Shift+\x2191" MATermPrevCmd
      , MEItem "Next Comman&d"      "Ctrl+Shift+\x2193" MATermNextCmd
      , MEItem "&Send Selection"    ""          MATermSendSelection
      , MEItem "Open &Output as Document" ""    MATermOpenOutput
      , MEItem "Open Scroll&back as Document" "" MATermOpenScrollback
      , MEItem "&Errors from Output" ""         MATermErrors
      , MEItem "&Rerun on Save"     ""          MATermRerun
      , MEItem "Terminal Activit&y" "F9"        MATermActivity
      , MESep
      , MEItem "Open Termin&al Here (Host Split)" "" MAHostSplit
      ]
  , Menu "&Help"
      [ MEItem "&Command Palette\x2026" "Ctrl+Shift+P" MAPalette
      , MEItem "&Keyboard Help"   "F1"    MAHelp
      , MEItem "&Manual"          ""      MAManual
      , MEItem "&About CMeDit"     ""      MAAbout
      ]
  ]

-- | True if menu @i@ is the Window menu, whose entries are generated from the
-- open-files list rather than the static definition above.
isWindowMenu :: Int -> Bool
isWindowMenu i = fmap menuTitleDisp (menuAt i) == Just "Window"

-- | True if menu @i@ is the File menu, which gets a dynamic recent-files
-- section spliced in above Exit.
isFileMenu :: Int -> Bool
isFileMenu i = fmap menuTitleDisp (menuAt i) == Just "File"

-- | True if menu @i@ is the Terminal menu.
isTerminalMenu :: Int -> Bool
isTerminalMenu i = fmap menuTitleDisp (menuAt i) == Just "Terminal"

-- | Navigation state for the menu bar.
data MenuState = MenuState
  { msMenuIx :: !Int        -- ^ Highlighted top-level menu.
  , msOpen   :: !Bool       -- ^ Is the dropdown open (vs. just bar focus)?
  , msItemIx :: !Int        -- ^ Highlighted entry within the open dropdown.
  } deriving (Eq, Show)

closedMenu :: MenuState
closedMenu = MenuState 0 False 0

menuAt :: Int -> Maybe Menu
menuAt i
  | i >= 0 && i < length menuBar = Just (menuBar !! i)
  | otherwise                    = Nothing

entriesOf :: Int -> [MenuEntry]
entriesOf i = maybe [] menuEntries (menuAt i)

-- | Indices of entries that can be highlighted (skipping separators).
selectableIndices :: [MenuEntry] -> [Int]
selectableIndices es = [ i | (i, e) <- zip [0 ..] es, selectable e ]
  where selectable MESep = False
        selectable _     = True

firstSelectable :: [MenuEntry] -> Int
firstSelectable es = case selectableIndices es of
  (i : _) -> i
  []      -> 0

-- | Find the menu action whose title starts with the given accelerator
-- letter (used for Alt+letter menu access).
-- | The on-screen menu title (mnemonic ampersand stripped). The raw 'menuTitle'
-- keeps the @&@ so a menu can mark a mnemonic other than its first letter
-- (e.g. @F&ind@ -> @i@, leaving @f@ free for File).
menuTitleDisp :: Menu -> Text
menuTitleDisp = fst . parseMnemonic . menuTitle

menuAccelFor :: Char -> Maybe Int
menuAccelFor ch =
  let c = toLower ch
  in listToMaybe [ i | (i, m) <- zip [0 ..] menuBar, mnemonicChar (menuTitle m) == Just c ]

-- | Strip the @&@ mnemonic marker from a label, returning the display text and
-- the index (into the display text) of the mnemonic character, or -1 if none.
parseMnemonic :: Text -> (Text, Int)
parseMnemonic t =
  let (before, rest) = T.breakOn (T.pack "&") t
  in if T.null rest
       then (t, -1)
       else (before <> T.drop 1 rest, T.length before)

-- | The mnemonic character of a label (lower-cased), if it has one.
mnemonicChar :: Text -> Maybe Char
mnemonicChar t =
  let (disp, i) = parseMnemonic t
  in if i >= 0 && i < T.length disp then Just (toLower (T.index disp i)) else Nothing

-- | Index of the entry in menu @mi@ whose mnemonic matches @c@ (case
-- insensitive), if any.
mnemonicItem :: Int -> Char -> Maybe Int
mnemonicItem mi = mnemonicItemIn (entriesOf mi)

-- | As 'mnemonicItem' but over an explicit entry list (for dynamic menus).
-- Falls back to matching the first letter of the display label.
mnemonicItemIn :: [MenuEntry] -> Char -> Maybe Int
mnemonicItemIn entries c =
  let target = toLower c
      byMnemonic = [ i | (i, MEItem lbl _ _) <- zip [0 ..] entries
                       , mnemonicChar lbl == Just target ]
      byFirst    = [ i | (i, MEItem lbl _ _) <- zip [0 ..] entries
                       , let d = fst (parseMnemonic lbl)
                       , not (T.null d), toLower (T.head d) == target ]
  in listToMaybe (byMnemonic ++ byFirst)
