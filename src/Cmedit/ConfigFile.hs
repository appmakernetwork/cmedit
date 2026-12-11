{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The user configuration file and the persisted recent-files list.
--
-- This is a leaf module (it imports nothing from Cmedit) so the pure model in
-- "Cmedit.Editor" can import it without cycles. The parsing is pure and unit
-- tested; only the small load/save helpers at the bottom do IO.
--
-- The config file lives at @~\/.config\/cmedit\/config@ (respecting
-- @XDG_CONFIG_HOME@) and holds @key = value@ lines; the recent-files list at
-- @~\/.config\/cmedit\/recent@ holds one @line:col:path@ entry per line
-- (1-based, most recent first) so re-opening a file restores the cursor; the
-- sessions under @~\/.config\/cmedit\/sessions\/@ (one file per workspace
-- folder, plus the folderless @~\/.config\/cmedit\/session@) record what was
-- open last time.
module Cmedit.ConfigFile
  ( -- * Configuration
    Config(..)
  , ThemeName(..)
  , PageViewMode(..)
  , PageFit(..)
  , PageDrag(..)
  , FolderSort(..)
  , FolderLayout(..)
  , KeySpec(..)
  , parseKeySpec
  , renderKeySpec
  , defaultConfig
  , parseConfigText
  , updateConfigText
  , configKeysHelp
  , configFilePath
  , loadConfigFile
    -- * Recent files
  , RecentEntry(..)
  , maxRecentEntries
  , parseRecentText
  , renderRecentText
  , recentFilePath
  , loadRecentFile
  , saveRecentFile
    -- * Session (what @--restore@ reopens)
  , Session(..)
  , SessionFile(..)
  , SessionSummary(..)
  , maxSessionFiles
  , sessionDirMax
  , sessionVersion
  , splitLeadingFields
  , parseSessionText
  , renderSessionText
  , summarizeSession
  , newestSession
  , RestorePlan(..)
  , planRestore
  , sessionFilePath
  , sessionsDirPath
  , loadSessionFile
  , saveSessionFile
  , loadSessionFrom
  , saveSessionTo
    -- * Find/replace input history
  , maxHistoryEntries
  , parseHistoryText
  , renderHistoryText
  , historyFilePath
  , loadHistoryFile
  , saveHistoryFile
  ) where

import Control.Exception (SomeException, try)
import Data.Char (isSpace, toLower)
import Data.List (isPrefixOf)
import Cmedit.Lint (LinterId, Linter(..), linters)
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.IO as TIO
import System.Directory
  ( XdgDirectory(XdgConfig), createDirectoryIfMissing, doesFileExist
  , getXdgDirectory, renameFile )
import System.FilePath ((</>), takeDirectory)
import Text.Read (readMaybe)

------------------------------------------------------------------------------
-- Configuration

-- | The colour theme (interpreted by "Cmedit.Render"). 'ThemeAuto' follows
-- the terminal's background colour when the terminal reports it (the driver's
-- OSC 11 query), and falls back to dark where it doesn't. 'ThemeDark' and
-- 'ThemeLight' keep the terminal's own background (hence \"dark terminal\" /
-- \"light terminal\" in the UI); 'ThemeCherryBlossom' (light pink),
-- 'ThemeFlashbang' (blinding white), 'ThemeMidnight' (deep navy) and
-- 'ThemeGraphite' (neutral near-black) paint their own background on every
-- cell, so they never depend on the terminal's palette.
data ThemeName = ThemeDark | ThemeLight | ThemeAuto | ThemeCherryBlossom
               | ThemeFlashbang | ThemeMidnight | ThemeGraphite
  deriving (Eq, Show)

-- | How a PDF opens: its page as a picture, its text reflowed, or the page
-- when the terminal can show pixels and the reflow otherwise.
data PageViewMode = PageViewAuto | PageViewPage | PageViewReflow
  deriving (Eq, Show)

-- | How the PDF page view lays pages out: one page fitted inside the window
-- (turned page by page), or every page as wide as the window in one
-- continuous column, scrolled smoothly past the page breaks.
data PageFit = PageFitPage | PageFitWidth
  deriving (Eq, Show)

-- | What dragging a rectangle over the PDF page view does: zoom into it, or
-- select the text inside it (Ctrl+C copies).
data PageDrag = PageDragZoom | PageDragSelect
  deriving (Eq, Show)

-- | The folder view's sort order (plan 0050, section 4b): by name (natural
-- order, \"file2\" before \"file10\"), by the date modified, by size, or by
-- type (the kind the Type column names, then the extension, then the name).
data FolderSort = FolderSortName | FolderSortDate | FolderSortSize | FolderSortType
  deriving (Eq, Ord, Show, Enum, Bounded)

-- | The folder view's layout: a grid of icons and thumbnails, or a details
-- list (one row per entry with its size, date and type).
data FolderLayout = FolderGrid | FolderDetails
  deriving (Eq, Show)

-- | A key named in the config file (@terminal-key@): Ctrl, Ctrl+Shift or
-- Alt with a character (letters lower-case), or a function key with or
-- without Shift. Matched against decoded keys by "Cmedit.TermPanel".
data KeySpec
  = KSCtrl !Char
  | KSCtrlShift !Char
  | KSAlt !Char
  | KSFn !Int !Bool
  deriving (Eq, Show)

-- | Parse @ctrl+`@, @alt+`@, @ctrl+shift+t@, @f12@, @shift+f5@ (any case;
-- @space@ names the space bar).
parseKeySpec :: String -> Maybe KeySpec
parseKeySpec raw =
  let ws = splitPlus (map toLower (filter (not . isSpace) raw))
      mods = init' ws
      key = if null ws then "" else last ws
      ch = case key of
             [c]     -> Just c
             "space" -> Just ' '
             _       -> Nothing
      fn = case key of
             ('f' : ds) | not (null ds), all (`elem` ['0' .. '9']) ds
                        , n <- read ds, n >= 1, n <= 12 -> Just (n :: Int)
             _ -> Nothing
  in case (mods, ch, fn) of
       (["ctrl"], Just c, _)          -> Just (KSCtrl c)
       (["ctrl", "shift"], Just c, _) | c >= 'a' && c <= 'z' -> Just (KSCtrlShift c)
       (["shift", "ctrl"], Just c, _) | c >= 'a' && c <= 'z' -> Just (KSCtrlShift c)
       (["alt"], Just c, _)           -> Just (KSAlt c)
       ([], _, Just n)                -> Just (KSFn n False)
       (["shift"], _, Just n)         -> Just (KSFn n True)
       _                              -> Nothing
  where
    init' xs = if null xs then [] else init xs
    -- "ctrl++" names the plus key: an empty piece after a separator is '+'
    splitPlus s = case break (== '+') s of
      (a, '+' : '+' : rest) | null rest -> [a, "+"]
      (a, '+' : rest) -> a : splitPlus rest
      (a, _)          -> [a]

-- | The config-file spelling of a 'KeySpec' ('parseKeySpec' reads it back).
renderKeySpec :: KeySpec -> String
renderKeySpec spec = case spec of
  KSCtrl c      -> "ctrl+" ++ ch c
  KSCtrlShift c -> "ctrl+shift+" ++ ch c
  KSAlt c       -> "alt+" ++ ch c
  KSFn n s      -> (if s then "shift+" else "") ++ "f" ++ show n
  where ch ' ' = "space"
        ch c   = [c]

data Config = Config
  { cfgTabWidth       :: !Int
  , cfgTabsToSpaces   :: !Bool
  , cfgAutoIndent     :: !Bool
  , cfgWordWrap       :: !Bool
  , cfgLineNumbers    :: !Bool
  , cfgShowWhitespace :: !Bool
  , cfgScrollBarV     :: !Bool   -- ^ Show the vertical scrollbar (the rightmost column is reserved only when on).
  , cfgScrollBarH     :: !Bool   -- ^ Show the horizontal scrollbar along the bottom of the text area.
  , cfgTrimTrailingWs :: !Bool   -- ^ Strip trailing whitespace from each line on save.
  , cfgEnsureFinalNl  :: !Bool   -- ^ Make sure the file ends with a newline on save.
  , cfgFreezeHeader   :: !Bool   -- ^ CSV table view: pin the first row while scrolling (View ▸ Freeze Header Row toggles it per-session).
  , cfgJournal        :: !Bool   -- ^ Journal unsaved changes to @~\/.cache\/cmedit\/journal@ so a crash can be recovered from (off for editing secrets).
  , cfgAutoReload     :: !Bool   -- ^ A clean document whose file changes on disk reloads itself (one undo step).
  , cfgRestoreSession :: !Bool   -- ^ Reopen the last session (folder + files) when started with no arguments; @--restore@ forces it.
  , cfgTheme          :: !ThemeName
  , cfgPagedView      :: !Bool   -- ^ Offer the read-only paged view for files too large to load, instead of refusing them.
  , cfgFolderView     :: !Bool   -- ^ Opening a folder also shows it as a graphical folder view (icons and thumbnails), where the terminal draws pixels (plan 0047).
  , cfgFolderGit :: !Bool -- ^ Git status badges on the folder view's tiles in a work tree (plan 0050, section 5; default on).
  , cfgFolderFollowTerm :: !Bool -- ^ A @cd@ in the terminal panel's shell moves the folder view in front to that folder (plan 0050, section 3; default off).
  , cfgFolderSort     :: !FolderSort   -- ^ @folder-sort@: the order a new folder view lists its entries in (plan 0050, section 4b).
  , cfgFolderSortDesc :: !Bool         -- ^ @folder-sort-descending@: Z to A, newest, largest first.
  , cfgFolderDirsFirst :: !Bool        -- ^ @folder-folders-first@: folders before files whatever the order.
  , cfgFolderLayout   :: !FolderLayout -- ^ @folder-layout@: a new folder view's layout, the grid or the details list.
  , cfgFolderFont     :: !Bool   -- ^ The folder view sets its labels and context menu in CMeDit Fine, the editor's own reading face, as pictures (True); or in the terminal's font and cell menu.
  , cfgTextRender     :: !Bool   -- ^ Optional Kitty full graphics mode (plan 0049): render text rows and UI chrome graphically on Kitty terminals (True), or standard terminal cells (False, default).
  , cfgTextFont       :: !String -- ^ Monospace font for Kitty graphical text mode: @"builtin"@ (embedded CMeDit Mono, default), @"system"@ (system monospace), or a system font family name.
  , cfgProseMode      :: !Bool   -- ^ Rich proportional prose editing mode (plan 0049 Phase 3): render text/Markdown with mixed-size CMeDit Fine + inline CMeDit Mono pills (default False).
  , cfgProseLivePreview :: !Bool -- ^ Hide raw Markdown syntax delimiters on non-cursor lines in Prose View (default True).
  , cfgSvgPicture     :: !Bool   -- ^ @svg-view = picture@: open an SVG as its picture (Alt+T shows the source); @source@ opens the markup.
  , cfgPdfView        :: !PageViewMode -- ^ @pdf-view@: how a PDF opens (Alt+T switches either way).
  , cfgPdfFit         :: !PageFit      -- ^ @pdf-fit@: the page view's layout a PDF opens in (W switches).
  , cfgPdfDrag        :: !PageDrag     -- ^ @pdf-drag@: what a drag over the page view does (S switches).
  , cfgDocxView       :: !PageViewMode -- ^ @docx-view@: how a Word document opens (Alt+T switches either way).
  , cfgDebugStats     :: !Bool   -- ^ Show live session counters (frames, heap, jobs) on the status bar.
  , cfgLint           :: !Bool                -- ^ Master switch for external-linter diagnostics.
  , cfgLintOn         :: ![(LinterId, Bool)]  -- ^ Per-linter enable flags, one entry per 'Cmedit.Lint.linters' row.
  , cfgTermShell      :: !FilePath  -- ^ @terminal-shell@: the program the terminal panel runs; empty = @$SHELL@, else @/bin/sh@.
  , cfgTermHeight     :: !Double    -- ^ @terminal-height@: the panel's share of the rows it splits with the document (0.1-0.9) until dragged.
  , cfgTermScrollback :: !Int       -- ^ @terminal-scrollback@: lines kept above each terminal's screen (100-100000).
  , cfgTermIntegration :: !Bool     -- ^ @terminal-integration@: inject the shell-integration scripts (bash, zsh, fish).
  , cfgTermKey        :: !KeySpec   -- ^ @terminal-key@: the key that shows, focuses and leaves the terminal panel.
  , cfgTermNotifyAfter :: !Int      -- ^ @terminal-notify-after@: a command that ran at least this many seconds is announced when it ends out of sight (0 = never).
  } deriving (Eq, Show)

defaultConfig :: Config
defaultConfig = Config
  { cfgTabWidth       = 4
  , cfgTabsToSpaces   = False   -- real tabs by default (override with --spaces)
  , cfgAutoIndent     = True
  , cfgWordWrap       = False
  , cfgLineNumbers    = False   -- gutter hidden by default (override with --line-numbers)
  , cfgShowWhitespace = False
  , cfgScrollBarV     = True
  , cfgScrollBarH     = True
  , cfgTrimTrailingWs = False
  , cfgEnsureFinalNl  = False
  , cfgFreezeHeader   = True    -- spreadsheets almost always have a header row
  , cfgJournal        = True    -- losing unsaved work is worse than a cache file
  , cfgAutoReload     = True    -- like Sublime/VS Code; the reload is undoable
  , cfgRestoreSession = False   -- opt-in: a bare `cmedit` should stay a blank page
  , cfgTheme          = ThemeAuto   -- follow the terminal background; dark when undetectable
  , cfgPagedView      = True
  , cfgFolderView     = True
  , cfgFolderFont     = True
  , cfgFolderGit = True
  , cfgFolderFollowTerm = False
  , cfgFolderSort     = FolderSortName
  , cfgFolderSortDesc = False
  , cfgFolderDirsFirst = True
  , cfgFolderLayout   = FolderGrid
  , cfgTextRender     = False
  , cfgTextFont       = "builtin"
  , cfgProseMode      = False
  , cfgProseLivePreview = True
  , cfgSvgPicture     = True
  , cfgPdfView        = PageViewAuto
  , cfgPdfFit         = PageFitPage
  , cfgPdfDrag        = PageDragZoom
    -- pages when the terminal draws pixels, the text otherwise (and always
    -- for a script the page view cannot lay out); flipped from reflow once
    -- plan 0043's oracle bars held (§6.2, Fable review #4)
  , cfgDocxView       = PageViewAuto
  , cfgDebugStats     = False
  , cfgLint           = True
  , cfgLintOn         = [ (linId l, linDefaultOn l) | l <- linters ]
  , cfgTermShell      = ""
  , cfgTermHeight     = 0.3
  , cfgTermScrollback = 10000
  , cfgTermIntegration = True
  , cfgTermKey        = KSCtrl '`'   -- VS Code's; NUL on terminals without the kitty keyboard protocol
  , cfgTermNotifyAfter = 10
  }

-- | Apply a config file's text to a base config. Unknown keys and unparsable
-- values are reported as warnings (with their line number) rather than
-- aborting, so one bad line never takes the rest of the file down with it.
parseConfigText :: Text -> Config -> (Config, [String])
parseConfigText txt cfg0 = foldl step (cfg0, []) (zip [1 :: Int ..] (T.lines txt))
  where
    step (cfg, warns) (ln, raw) =
      let line = T.strip (T.takeWhile (/= '#') raw)
      in if T.null line
           then (cfg, warns)
           else case T.breakOn "=" line of
             (_, rhs) | T.null rhs ->
               (cfg, warns ++ [warn ln "expected 'key = value'"])
             (k, rhs) ->
               let key = T.unpack (T.strip k)
                   val = T.unpack (T.strip (T.drop 1 rhs))
               in case applyKey key val cfg of
                    Right cfg' -> (cfg', warns)
                    Left err   -> (cfg, warns ++ [warn ln err])
    warn ln msg = "line " ++ show ln ++ ": " ++ msg

applyKey :: String -> String -> Config -> Either String Config
applyKey key val cfg = case key of
  "tab-width" -> case readMaybe val of
    Just w | w >= 1 && w <= 16 -> Right cfg { cfgTabWidth = w }
    _ -> Left "tab-width expects a number between 1 and 16"
  "indent" -> case map toLower val of
    "tabs"   -> Right cfg { cfgTabsToSpaces = False }
    "spaces" -> Right cfg { cfgTabsToSpaces = True }
    _        -> Left "indent expects 'tabs' or 'spaces'"
  "auto-indent"  -> boolKey (\b -> cfg { cfgAutoIndent = b })
  "word-wrap"    -> boolKey (\b -> cfg { cfgWordWrap = b })
  "line-numbers" -> boolKey (\b -> cfg { cfgLineNumbers = b })
  "whitespace"   -> boolKey (\b -> cfg { cfgShowWhitespace = b })
  "scrollbar-vertical"   -> boolKey (\b -> cfg { cfgScrollBarV = b })
  "scrollbar-horizontal" -> boolKey (\b -> cfg { cfgScrollBarH = b })
  "trim-trailing-whitespace" -> boolKey (\b -> cfg { cfgTrimTrailingWs = b })
  "final-newline"            -> boolKey (\b -> cfg { cfgEnsureFinalNl = b })
  "freeze-header"            -> boolKey (\b -> cfg { cfgFreezeHeader = b })
  "journal"                  -> boolKey (\b -> cfg { cfgJournal = b })
  "restore-session"          -> boolKey (\b -> cfg { cfgRestoreSession = b })
  "auto-reload"              -> boolKey (\b -> cfg { cfgAutoReload = b })
  "theme" -> case map toLower val of
    "dark-terminal"  -> Right cfg { cfgTheme = ThemeDark }
    "dark"           -> Right cfg { cfgTheme = ThemeDark }   -- legacy spelling
    "light-terminal" -> Right cfg { cfgTheme = ThemeLight }
    "light"          -> Right cfg { cfgTheme = ThemeLight }  -- legacy spelling
    "auto"           -> Right cfg { cfgTheme = ThemeAuto }
    "cherry-blossom" -> Right cfg { cfgTheme = ThemeCherryBlossom }
    "cherryblossom"  -> Right cfg { cfgTheme = ThemeCherryBlossom }
    "cherry"         -> Right cfg { cfgTheme = ThemeCherryBlossom }
    "flashbang"      -> Right cfg { cfgTheme = ThemeFlashbang }
    "midnight"       -> Right cfg { cfgTheme = ThemeMidnight }
    "graphite"       -> Right cfg { cfgTheme = ThemeGraphite }
    _ -> Left "theme expects 'auto', 'dark-terminal', 'light-terminal', 'cherry-blossom', 'flashbang', 'midnight' or 'graphite'"
  "paged-view" -> boolKey (\b -> cfg { cfgPagedView = b })
  "folder-view" -> boolKey (\b -> cfg { cfgFolderView = b })
  "folder-follow-terminal" -> boolKey (\b -> cfg { cfgFolderFollowTerm = b })
  "folder-git" -> boolKey (\b -> cfg { cfgFolderGit = b })
  "folder-font" -> case map toLower val of
    "fine" -> Right cfg { cfgFolderFont = True }
    "cmedit-fine" -> Right cfg { cfgFolderFont = True }
    "terminal" -> Right cfg { cfgFolderFont = False }
    _ -> Left "folder-font expects 'fine' or 'terminal'"
  "folder-sort" -> case map toLower val of
    "name" -> Right cfg { cfgFolderSort = FolderSortName }
    "date" -> Right cfg { cfgFolderSort = FolderSortDate }
    "modified" -> Right cfg { cfgFolderSort = FolderSortDate }
    "size" -> Right cfg { cfgFolderSort = FolderSortSize }
    "type" -> Right cfg { cfgFolderSort = FolderSortType }
    _ -> Left "folder-sort expects 'name', 'date', 'size' or 'type'"
  "folder-sort-descending" -> boolKey (\b -> cfg { cfgFolderSortDesc = b })
  "folder-folders-first" -> boolKey (\b -> cfg { cfgFolderDirsFirst = b })
  "folder-layout" -> case map toLower val of
    "grid" -> Right cfg { cfgFolderLayout = FolderGrid }
    "icons" -> Right cfg { cfgFolderLayout = FolderGrid }
    "details" -> Right cfg { cfgFolderLayout = FolderDetails }
    "list" -> Right cfg { cfgFolderLayout = FolderDetails }
    _ -> Left "folder-layout expects 'grid' or 'details'"
  "text-render" -> case map toLower val of
    "kitty"    -> Right cfg { cfgTextRender = True }
    "graphics" -> Right cfg { cfgTextRender = True }
    "terminal" -> Right cfg { cfgTextRender = False }
    _          -> Left "text-render expects 'kitty' or 'terminal'"
  "text-font" ->
    let v = val
        lo = map toLower v
    in if null v
         then Left "text-font expects 'builtin', 'system', or a font family name"
         else if lo `elem` ["builtin", "cmedit-mono", "cmedit mono"]
           then Right cfg { cfgTextFont = "builtin" }
           else if lo == "system"
             then Right cfg { cfgTextFont = "system" }
             else Right cfg { cfgTextFont = v }
  "prose-mode" -> boolKey (\b -> cfg { cfgProseMode = b })
  "prose-live-preview" -> boolKey (\b -> cfg { cfgProseLivePreview = b })
  "svg-view" -> case map toLower val of
    "picture" -> Right cfg { cfgSvgPicture = True }
    "source"  -> Right cfg { cfgSvgPicture = False }
    _         -> Left "svg-view expects 'picture' or 'source'"
  "pdf-view" -> case map toLower val of
    "auto"   -> Right cfg { cfgPdfView = PageViewAuto }
    "page"   -> Right cfg { cfgPdfView = PageViewPage }
    "reflow" -> Right cfg { cfgPdfView = PageViewReflow }
    _        -> Left "pdf-view expects 'auto', 'page' or 'reflow'"
  "pdf-fit" -> case map toLower val of
    "page"  -> Right cfg { cfgPdfFit = PageFitPage }
    "width" -> Right cfg { cfgPdfFit = PageFitWidth }
    _       -> Left "pdf-fit expects 'page' or 'width'"
  "pdf-drag" -> case map toLower val of
    "zoom"   -> Right cfg { cfgPdfDrag = PageDragZoom }
    "select" -> Right cfg { cfgPdfDrag = PageDragSelect }
    _        -> Left "pdf-drag expects 'zoom' or 'select'"
  "docx-view" -> case map toLower val of
    "auto"   -> Right cfg { cfgDocxView = PageViewAuto }
    "page"   -> Right cfg { cfgDocxView = PageViewPage }
    "reflow" -> Right cfg { cfgDocxView = PageViewReflow }
    _        -> Left "docx-view expects 'auto', 'page' or 'reflow'"
  "debug-stats" -> boolKey (\b -> cfg { cfgDebugStats = b })
  "lint" -> boolKey (\b -> cfg { cfgLint = b })
  "terminal-shell" -> Right cfg { cfgTermShell = val }
  "terminal-height" ->
    let pct = case reverse val of
                ('%' : ds) -> fmap (/ 100) (readMaybe (reverse ds))
                _          -> readMaybe val
    in case pct of
         Just f | f >= 0.1 && f <= 0.9 -> Right cfg { cfgTermHeight = f }
         _ -> Left "terminal-height expects a fraction between 0.1 and 0.9 (or 10% to 90%)"
  "terminal-scrollback" -> case readMaybe val of
    Just n | n >= 100 && n <= 100000 -> Right cfg { cfgTermScrollback = n }
    _ -> Left "terminal-scrollback expects a number of lines between 100 and 100000"
  "terminal-integration" -> boolKey (\b -> cfg { cfgTermIntegration = b })
  "terminal-key" -> case parseKeySpec val of
    Just k  -> Right cfg { cfgTermKey = k }
    Nothing -> Left "terminal-key expects a key such as ctrl+`, alt+`, ctrl+shift+t or f12"
  "terminal-notify-after" -> case readMaybe val of
    Just n | n >= 0 && n <= 86400 -> Right cfg { cfgTermNotifyAfter = n }
    _ -> Left "terminal-notify-after expects a number of seconds between 0 (off) and 86400"
  _ | Just suffix <- stripPrefix' "lint-" key
    , Just l <- lookupLinter suffix ->
        boolKey (\b -> cfg { cfgLintOn = setLintOn (linId l) b (cfgLintOn cfg) })
  _ -> Left ("unknown key '" ++ key ++ "'")
  where
    boolKey set = case parseBool val of
      Just b  -> Right (set b)
      Nothing -> Left (key ++ " expects true or false")
    stripPrefix' p s = if p `isPrefixOf` s then Just (drop (length p) s) else Nothing
    lookupLinter nm = case [ l | l <- linters, linName l == nm ] of
      (l : _) -> Just l
      []      -> Nothing
    setLintOn lid b = map (\(i, x) -> if i == lid then (i, b) else (i, x))

parseBool :: String -> Maybe Bool
parseBool s = case map toLower s of
  x | x `elem` ["true", "yes", "on", "1"]  -> Just True
    | x `elem` ["false", "no", "off", "0"] -> Just False
  _ -> Nothing

-- | The recognised keys and their meaning, for @--help@.
configKeysHelp :: [String]
configKeysHelp =
  [ "tab-width = N        Tab width in columns, 1-16 (default 4)."
  , "indent = tabs|spaces Indent with real tabs or spaces (default tabs)."
  , "auto-indent = BOOL   Copy indentation onto new lines (default true)."
  , "word-wrap = BOOL     Start with word wrap on (default false)."
  , "line-numbers = BOOL  Show the line-number gutter (default false)."
  , "whitespace = BOOL    Show whitespace markers (default false)."
  , "scrollbar-vertical = BOOL"
  , "                     Show the vertical scrollbar (default true)."
  , "scrollbar-horizontal = BOOL"
  , "                     Show the horizontal scrollbar (default true)."
  , "trim-trailing-whitespace = BOOL"
  , "                     Strip trailing spaces/tabs on save (default false)."
  , "final-newline = BOOL Ensure the file ends with a newline on save"
  , "                     (default false)."
  , "freeze-header = BOOL Pin a CSV table's first row while scrolling"
  , "                     (default true)."
  , "journal = BOOL       Cache buffer contents under ~/.cache/cmedit for"
  , "                     crash recovery and session snapshots (default true)."
  , "                     Unsaved changes are journalled as you type and"
  , "                     offered back the next time cmedit starts; a clean"
  , "                     exit also snapshots every open document, so a"
  , "                     restored session can offer the files as you left"
  , "                     them when they have changed on disk since. Both"
  , "                     hold file content, so set it to off when editing"
  , "                     secrets."
  , "auto-reload = BOOL   Reload an open file that changed on disk when it"
  , "                     has no unsaved edits (default true). The reload is"
  , "                     one undo step: Ctrl+Z brings back what was showing."
  , "restore-session = BOOL"
  , "                     Reopen this directory's session (folder and files)"
  , "                     when cmedit is started with no arguments (default"
  , "                     false). --restore does the same on demand."
  , "theme = auto|dark-terminal|light-terminal|cherry-blossom|flashbang|"
  , "        midnight|graphite"
  , "                     Colour theme; 'auto' follows the terminal"
  , "                     background (default dark). The terminal themes keep"
  , "                     the terminal's own background; cherry-blossom (light"
  , "                     pink), flashbang (bright white), midnight (deep"
  , "                     navy) and graphite (neutral near-black) paint their"
  , "                     own background colours."
  , "lint = BOOL          Run external linters on the active file (default"
  , "                     true). Per-linter switches: lint-ruff, lint-flake8,"
  , "                     lint-eslint, lint-stylelint, lint-pyright,"
  , "                     lint-shellcheck (each = on|off)."
  , "paged-view = BOOL    Open files too large to edit in a read-only paged"
  , "                     viewer instead of refusing them (default true)."
  , "folder-view = BOOL   Opening a folder (cmedit DIR, File > Open Folder) also"
  , "                     shows it as a grid of icons and thumbnails, on a"
  , "                     terminal that draws pixels (default true)."
  , "text-render = terminal|kitty"
  , "                     Draw text & UI chrome as Kitty graphics (default"
  , "                     terminal). View > Full Graphics Mode toggles it."
  , "text-font = builtin|system|FAMILY"
  , "                     Monospace font for Kitty graphics mode (default"
  , "                     builtin CMeDit Mono)."
  , "prose-mode = on|off  Rich proportional prose & Markdown mode in graphics/GUI"
  , "                     mode (default off). View > Prose View toggles it."
  , "prose-live-preview = on|off"
  , "                     Hide Markdown delimiters on non-cursor lines in Prose View"
  , "                     (default on; the cursor line always reveals raw syntax)."
  , "folder-font = fine|terminal"
  , "                     Set the folder view's file names and context menu in"
  , "                     CMeDit Fine, the editor's own reading face, drawn as"
  , "                     pixels (default), or in the terminal's font and cell menu."
  , "folder-git = BOOL     In a git work tree, badge the folder view's tiles with"
  , "                     their status: modified, staged, untracked, conflicted"
  , "                     (a dot on a folder with changes inside), ignored ones"
  , "                     dimmed (default true; runs git status in the"
  , "                     background with the repository's own filters, hooks,"
  , "                     fsmonitor and submodules switched off, so a folder"
  , "                     never runs code of its own)."
  , "folder-follow-terminal = BOOL"
  , "                     When the terminal panel's shell changes directory"
  , "                     (cd) on this machine, the folder view in front goes"
  , "                     there too (default false; View > Follow Terminal"
  , "                     Folder switches it for the session)."
  , "folder-layout = grid|details"
  , "                     How a new folder view shows a folder: a grid of icons"
  , "                     and thumbnails (default) or a details list with each"
  , "                     entry's size, date modified and type (Ctrl+1 and"
  , "                     Ctrl+2, or View, switch a folder view)."
  , "folder-sort = name|date|size|type"
  , "                     The order a new folder view lists entries in (default"
  , "                     name, in natural order: file2 before file10). type is"
  , "                     the kind (the Type column), then the extension, then"
  , "                     the name. Alt+S, the View menu,"
  , "                     the context menu and the details headers change it."
  , "folder-sort-descending = BOOL"
  , "                     Reverse that order: Z to A, newest or largest first"
  , "                     (default false)."
  , "folder-folders-first = BOOL"
  , "                     List folders before files in either direction"
  , "                     (default true)."
  , "svg-view = picture|source"
  , "                     Open .svg files as the picture they draw (default)"
  , "                     or as their markup. Alt+T switches either way; the"
  , "                     file itself is always the text, whichever shows."
  , "pdf-view = auto|page|reflow"
  , "                     Open a PDF as its pages (drawn as pictures) or as"
  , "                     reflowed text for reading, selecting and finding."
  , "                     'auto' (default) shows pages when the terminal can"
  , "                     draw pixels (kitty graphics or sixel) and reflow"
  , "                     otherwise. Alt+T switches either way."
  , "pdf-fit = page|width The page view's layout: one page fitted in the window"
  , "                     (default; PgDn turns), or every page as wide as the"
  , "                     window in one continuous column that scrolls"
  , "                     smoothly across the page breaks. W switches."
  , "pdf-drag = zoom|select"
  , "                     What dragging a box over the page view does: zoom"
  , "                     into it (default), or select the text inside it for"
  , "                     Ctrl+C. S switches. pdf-fit and pdf-drag apply to a"
  , "                     Word document's page view too."
  , "docx-view = auto|page|reflow"
  , "                     Open a Word document (.docx) as laid-out pages or as"
  , "                     reflowed text. 'auto' (default) shows pages when the"
  , "                     terminal can draw pixels and the text otherwise, and"
  , "                     always the text for right-to-left or complex-script"
  , "                     documents. Alt+T switches either way; View > Archive"
  , "                     Contents shows the archive."
  , "debug-stats = BOOL   Show live session counters (frame time, heap, jobs)"
  , "                     on the status bar (default off). For a one-shot"
  , "                     summary instead, run with --stats-on-exit."
  , "terminal-shell = PATH"
  , "                     The program the terminal panel runs (default: $SHELL,"
  , "                     else /bin/sh)."
  , "terminal-height = FRACTION"
  , "                     The panel's share of the rows below the menu bar until"
  , "                     its top edge is dragged, 0.1-0.9 or 10%-90% (default"
  , "                     0.3)."
  , "terminal-scrollback = N"
  , "                     Lines each terminal keeps above its screen, 100-100000"
  , "                     (default 10000)."
  , "terminal-integration = BOOL"
  , "                     Load cmedit's shell integration into bash, zsh and fish"
  , "                     (command blocks, the working directory; default true)."
  , "terminal-key = KEY   The key that shows the terminal panel, moves between it"
  , "                     and the document, and is never sent to the shell"
  , "                     (default ctrl+`; also alt+`, ctrl+\\, f12, ...)."
  , "terminal-notify-after = SECONDS"
  , "                     Announce a command that ran at least this long when it"
  , "                     ends while the panel is hidden or without the keys, or"
  , "                     the window is not focused (default 10; 0 = never)."
  ]

------------------------------------------------------------------------------
-- Writing the config back

-- | The supported keys and how to render each one's value from a 'Config'. The
-- rendering must round-trip through 'applyKey' (bools as @on@\/@off@, @indent@
-- as @tabs@\/@spaces@, @theme@ as its canonical word), so the writer and parser
-- can't drift apart.
configFields :: [(Text, Config -> Text)]
configFields =
  [ ("tab-width",                \c -> T.pack (show (cfgTabWidth c)))
  , ("indent",                   \c -> if cfgTabsToSpaces c then "spaces" else "tabs")
  , ("auto-indent",              renderBool . cfgAutoIndent)
  , ("word-wrap",                renderBool . cfgWordWrap)
  , ("line-numbers",             renderBool . cfgLineNumbers)
  , ("whitespace",               renderBool . cfgShowWhitespace)
  , ("scrollbar-vertical",       renderBool . cfgScrollBarV)
  , ("scrollbar-horizontal",     renderBool . cfgScrollBarH)
  , ("trim-trailing-whitespace", renderBool . cfgTrimTrailingWs)
  , ("final-newline",            renderBool . cfgEnsureFinalNl)
  , ("freeze-header",            renderBool . cfgFreezeHeader)
  , ("journal",                  renderBool . cfgJournal)
  , ("restore-session",          renderBool . cfgRestoreSession)
  , ("auto-reload",              renderBool . cfgAutoReload)
  , ("theme",                    renderTheme . cfgTheme)
  , ("paged-view",               renderBool . cfgPagedView)
  , ("folder-view",              renderBool . cfgFolderView)
  , ("folder-font",              \c -> if cfgFolderFont c then "fine" else "terminal")
  , ("folder-follow-terminal",   renderBool . cfgFolderFollowTerm)
  , ("folder-git",               renderBool . cfgFolderGit)
  , ("folder-layout",            \c -> case cfgFolderLayout c of FolderGrid -> "grid"; FolderDetails -> "details")
  , ("folder-sort",              \c -> case cfgFolderSort c of
                                         FolderSortName -> "name"; FolderSortDate -> "date"
                                         FolderSortSize -> "size"; FolderSortType -> "type")
  , ("folder-sort-descending",   renderBool . cfgFolderSortDesc)
  , ("folder-folders-first",     renderBool . cfgFolderDirsFirst)
  , ("text-render",              \c -> if cfgTextRender c then "kitty" else "terminal")
  , ("text-font",                T.pack . cfgTextFont)
  , ("prose-mode",               renderBool . cfgProseMode)
  , ("prose-live-preview",       renderBool . cfgProseLivePreview)
  , ("svg-view",                 \c -> if cfgSvgPicture c then "picture" else "source")
  , ("pdf-view",                 \c -> case cfgPdfView c of
                                         PageViewAuto -> "auto"; PageViewPage -> "page"; PageViewReflow -> "reflow")
  , ("pdf-fit",                  \c -> case cfgPdfFit c of PageFitPage -> "page"; PageFitWidth -> "width")
  , ("pdf-drag",                 \c -> case cfgPdfDrag c of PageDragZoom -> "zoom"; PageDragSelect -> "select")
  , ("docx-view",                \c -> case cfgDocxView c of
                                         PageViewAuto -> "auto"; PageViewPage -> "page"; PageViewReflow -> "reflow")
  , ("debug-stats",              renderBool . cfgDebugStats)
  , ("lint",                     renderBool . cfgLint)
  , ("terminal-shell",           T.pack . cfgTermShell)
  , ("terminal-height",          \c -> T.pack (show (cfgTermHeight c)))
  , ("terminal-scrollback",      \c -> T.pack (show (cfgTermScrollback c)))
  , ("terminal-integration",     renderBool . cfgTermIntegration)
  , ("terminal-key",             T.pack . renderKeySpec . cfgTermKey)
  , ("terminal-notify-after",    \c -> T.pack (show (cfgTermNotifyAfter c)))
  ] ++
  [ ( T.pack ("lint-" ++ linName l)
    , \c -> renderBool (maybe (linDefaultOn l) id (lookup (linId l) (cfgLintOn c))) )
  | l <- linters ]

renderBool :: Bool -> Text
renderBool b = if b then "on" else "off"

renderTheme :: ThemeName -> Text
renderTheme t = case t of
  ThemeAuto          -> "auto"
  ThemeDark          -> "dark-terminal"
  ThemeLight         -> "light-terminal"
  ThemeCherryBlossom -> "cherry-blossom"
  ThemeFlashbang     -> "flashbang"
  ThemeMidnight      -> "midnight"
  ThemeGraphite      -> "graphite"

-- | Produce config-file text setting every key to @desired@, editing the given
-- current text as little as possible: a supported key already present has only
-- its value rewritten (leading indentation, the @=@ spacing and any trailing
-- @# comment@ are preserved, and every occurrence is updated since the parser
-- lets a later line win); comments, blank lines, unknown keys and malformed
-- lines pass through untouched. Keys absent from the file are appended at the
-- end only when their desired value differs from 'defaultConfig' (so a pristine
-- file isn't spammed with defaults), separated from existing content by one
-- blank line. It satisfies @fst (parseConfigText (updateConfigText c t)
-- defaultConfig) == c@.
updateConfigText :: Config -> Text -> Text
updateConfigText desired txt =
  let results = map (rewriteLine desired) (T.lines txt)
      body    = map fst results
      present = [ k | (_, Just k) <- results ]
      missing = [ k <> " = " <> render desired
                | (k, render) <- configFields
                , k `notElem` present
                , render desired /= render defaultConfig ]
  in if null missing
       then T.unlines body
       else let sep = [ "" | not (null body), not (isBlank (last body)) ]
            in T.unlines (body ++ sep ++ missing)
  where
    isBlank = T.null . T.strip

-- | Rewrite one line if it sets a supported key, returning the new line and the
-- key it set (so the caller knows which keys were present). Anything that isn't
-- a @supported-key = value@ line is returned verbatim.
rewriteLine :: Config -> Text -> (Text, Maybe Text)
rewriteLine cfg raw =
  let (code, comment) = T.break (== '#') raw
  in if T.null (T.strip code)
       then (raw, Nothing)
       else case T.breakOn "=" code of
         (_, rest) | T.null rest -> (raw, Nothing)          -- no '=', malformed
         (lhs, rest) ->
           case lookup (T.strip lhs) configFields of
             Nothing     -> (raw, Nothing)                  -- unknown key
             Just render ->
               let afterEq   = T.drop 1 rest                -- text after '='
                   (ws1, r1) = T.span isSpace afterEq       -- leading value spacing
                   trimmed   = T.stripEnd r1
                   ws2       = T.drop (T.length trimmed) r1 -- trailing spacing before comment
                   newCode   = lhs <> "=" <> ws1 <> render cfg <> ws2
               in (newCode <> comment, Just (T.strip lhs))

------------------------------------------------------------------------------
-- Recent files

-- | One remembered file: its path and the cursor position (0-based) it had
-- when last closed, so re-opening it puts the cursor back.
data RecentEntry = RecentEntry
  { rePath :: !FilePath
  , reLine :: !Int
  , reCol  :: !Int
  } deriving (Eq, Show)

-- | How many entries the recent-files list keeps (the File menu shows fewer).
maxRecentEntries :: Int
maxRecentEntries = 50

-- | Parse the recent file's contents: @line:col:path@ per line, 1-based, most
-- recent first. Malformed lines are skipped (the file is user-visible state,
-- not a format we can assume intact).
parseRecentText :: Text -> [RecentEntry]
parseRecentText txt =
  take maxRecentEntries
    -- Only the front of a line is trimmed (and a CR from a CRLF file): the
    -- path is the tail, and a filename may end in a space.
    [ e | raw <- T.lines txt
        , Just e <- [parseRecentLine (T.stripStart (T.dropWhileEnd (== '\r') raw))] ]

-- | Split a @f1:f2:\@\<k fields\>:path@ line: exactly @k@ colon-separated
-- leading fields, and /everything/ after the k-th colon is the path.
--
-- This is the one property the recents encoding has that must not be lost — a
-- POSIX filename may contain colons, so only the first @k@ of them separate.
-- Two callers: the recents and v1 sessions pass @k = 2@ (@line:col:path@), v2
-- sessions pass @k = 3@ (@line:col:mtime:path@). A third fixed field before the
-- path keeps the property; appending one after the path would destroy it.
splitLeadingFields :: Int -> Text -> Maybe ([Text], FilePath)
splitLeadingFields k0 line0 = go k0 line0 []
  where
    go 0 rest acc =
      let p = T.unpack rest
      in if null p then Nothing else Just (reverse acc, p)
    go n t acc = case T.breakOn ":" t of
      (_, r) | T.null r -> Nothing              -- fewer than k colons
      (f, r)            -> go (n - 1 :: Int) (T.drop 1 r) (f : acc)

-- | One @line:col:path@ entry (1-based on disk, 0-based in the record).
parseRecentLine :: Text -> Maybe RecentEntry
parseRecentLine line
  | T.null line = Nothing
  | otherwise = do
      ([lt, ct], path) <- splitLeadingFields 2 line
      l <- readMaybe (T.unpack lt)
      c <- readMaybe (T.unpack ct)
      pure (RecentEntry path (max 0 (l - 1)) (max 0 (c - 1)))

renderRecentLine :: RecentEntry -> Text
renderRecentLine e =
  T.pack (show (reLine e + 1) ++ ":" ++ show (reCol e + 1) ++ ":" ++ rePath e)

renderRecentText :: [RecentEntry] -> Text
renderRecentText entries =
  T.unlines (map renderRecentLine (take maxRecentEntries entries))

------------------------------------------------------------------------------
-- Session
--
-- What was open last time, so @--restore@ (or @restore-session = on@) can put
-- it back. The file is rewritten whenever the session's /shape/ changes and
-- once more on the way out — the same discipline as the recents list, and for
-- a sharper reason: a session that is only written on a clean exit is exactly
-- the one a SIGKILL loses, which is the case the crash journal exists for.
--
-- It records paths, not content. Untitled buffers are deliberately absent:
-- there is nothing to reopen, and their content is the journal's business.

-- | One open document as a session records it: its path, the cursor it had,
-- and the on-disk timestamp the session last saw for it.
--
-- The timestamp is exact picoseconds since the Unix epoch
-- ('Cmedit.Journal.diskTimeToPicos'), not a decimal, because the question it
-- exists to answer is @recorded == current@ — and a lossy rendering makes that
-- answer \"changed\" for a file nobody touched on any filesystem with
-- sub-second timestamps. 'Nothing' (written @-@) is a file with no baseline:
-- named but never created, or recorded by a v1 session that had no such field.
-- It means \"no change detection for this one\", never \"unchanged\".
data SessionFile = SessionFile
  { sfPath  :: !FilePath
  , sfLine  :: !Int                -- ^ 0-based, like 'RecentEntry'.
  , sfCol   :: !Int                -- ^ 0-based.
  , sfMtime :: !(Maybe Integer)    -- ^ Picoseconds since the epoch, or 'Nothing'.
  } deriving (Eq, Show)

-- | The open documents (in zipper order, with their cursors), which of them
-- was active, the workspace folder if one was open, and when the file was
-- last written.
data Session = Session
  { seFolder :: !(Maybe FilePath)  -- ^ The open workspace folder, if any.
  , seFiles  :: ![SessionFile]     -- ^ Open documents in order, with cursor positions.
  , seActive :: !Int               -- ^ Index into 'seFiles' of the active document.
  , seClosed :: !(Maybe Integer)
    -- ^ When this file was last written, in picoseconds since the epoch
    -- ('Nothing' for a v1 file, which had no such field). Written on /every/
    -- write, not only at exit: for a session that ended, the exit write is the
    -- last one and it reads as \"closed at\"; for one that was killed it is the
    -- last shape change, which is the honest answer and the same thing every
    -- other field in the file is saying. It is /recorded/ rather than read back
    -- off the filesystem, so the menu's ordering survives an @rsync@ or a
    -- restore of @~\/.config@, which would flatten every mtime into one instant.
  } deriving (Eq, Show)

-- | How many open files a session records. A session larger than this is a
-- runaway, not a workspace, and restoring it would be slower than opening the
-- files by hand.
maxSessionFiles :: Int
maxSessionFiles = 50

-- | How many per-workspace session files @~\/.config\/cmedit\/sessions@ keeps
-- ('maxRecentEntries'' number, for the same reason). Evicted oldest-'seClosed'
-- first on write; the folderless @session@ file is not in that directory and is
-- therefore never touched by the cap.
sessionDirMax :: Int
sessionDirMax = 50

-- | The format version written. v1 (plan 0025) is still /read/ — see
-- 'parseSessionText'.
sessionVersion :: Int
sessionVersion = 2

-- | Render a session (always at 'sessionVersion'). The first line is the
-- version, so a past or future format can be told from this one instead of
-- being half-understood.
renderSessionText :: Session -> Text
renderSessionText s = T.unlines $
  [ T.pack ("cmedit-session " ++ show sessionVersion) ]
    ++ [ T.pack ("folder: " ++ f) | Just f <- [seFolder s] ]
    ++ [ T.pack ("closed: " ++ show c) | Just c <- [seClosed s] ]
    ++ [ T.pack ("active: " ++ show (seActive s)) ]
    ++ map renderSessionLine (take maxSessionFiles (seFiles s))

renderSessionLine :: SessionFile -> Text
renderSessionLine f =
  T.pack (show (sfLine f + 1) ++ ":" ++ show (sfCol f + 1) ++ ":"
          ++ maybe "-" show (sfMtime f) ++ ":" ++ sfPath f)

-- | Parse a session entry line at the given format version: @k = 2@ for v1
-- (@line:col:path@) and @k = 3@ for v2 (@line:col:mtime:path@), through the one
-- 'splitLeadingFields'.
parseSessionLine :: Int -> Text -> Maybe SessionFile
parseSessionLine 1 line = do
  ([lt, ct], path) <- splitLeadingFields 2 line
  l <- readMaybe (T.unpack lt)
  c <- readMaybe (T.unpack ct)
  pure (SessionFile path (max 0 (l - 1)) (max 0 (c - 1)) Nothing)
parseSessionLine _ line = do
  ([lt, ct, mt], path) <- splitLeadingFields 3 line
  l <- readMaybe (T.unpack lt)
  c <- readMaybe (T.unpack ct)
  m <- if mt == T.pack "-" then Just Nothing
                           else Just <$> readMaybe (T.unpack mt)
  pure (SessionFile path (max 0 (l - 1)) (max 0 (c - 1)) m)

-- | Parse the session file. Unknown lines are skipped the way the config
-- parser skips them (this is user-visible state on disk, not a format we can
-- assume intact); an unknown version means \"no session\" rather than a
-- guess, since a later format's lines would only look like malformed ones.
--
-- The version line governs, as it always has. A v1 file parses exactly as it
-- did before with every 'sfMtime' 'Nothing' — so no file is ever reported
-- changed and a first restore after the upgrade behaves precisely like a 0025
-- restore, which is the right outcome for a session recorded by a binary that
-- did not know what to record.
parseSessionText :: Text -> Maybe Session
parseSessionText txt = case dropWhile (T.null . T.strip) rawLines of
  (v : rest) | Just ver <- versionOf v, ver `elem` supportedVersions ->
      Just (finish (foldl (step ver) (Nothing, [], 0, Nothing) rest))
  _ -> Nothing
  where
    supportedVersions = [1, sessionVersion]
    -- (the tail of a line is a path, which may end in a space: trim the front only)
    rawLines = map (T.stripStart . T.dropWhileEnd (== '\r')) (T.lines txt)
    versionOf line = case T.words line of
      ["cmedit-session", n] -> readMaybe (T.unpack n) :: Maybe Int
      _                     -> Nothing
    step ver acc@(folder, files, active, closed) line
      | T.null (T.strip line) = acc
      | Just f <- T.stripPrefix "folder:" line =
          -- An empty value is no folder, not a folder named "".
          ( if T.null (T.strip f) then Nothing else Just (T.unpack (T.stripStart f))
          , files, active, closed )
      | Just a <- T.stripPrefix "active:" line =
          (folder, files, maybe active id (readMaybe (T.unpack (T.strip a))), closed)
      | Just c <- T.stripPrefix "closed:" line =
          (folder, files, active, readMaybe (T.unpack (T.strip c)) `orElse` closed)
      | Just e <- parseSessionLine ver line = (folder, e : files, active, closed)
      | otherwise = acc
    orElse (Just x) _ = Just x
    orElse Nothing  y = y
    finish (folder, files, active, closed) =
      Session folder (take maxSessionFiles (reverse files)) active closed

-- | What the File menu needs to know about one session file without reading
-- its contents twice: which file it is, whose folder it describes, how many
-- documents it recorded, and when it was written.
--
-- Deliberately not the file list: the menu shows a label, and the /restore/
-- re-reads the file at the moment it acts, so a session another instance has
-- rewritten since the listing is honoured rather than remembered.
data SessionSummary = SessionSummary
  { sumFile   :: !FilePath          -- ^ The session file's path (what a restore reads).
  , sumFolder :: !(Maybe FilePath)  -- ^ Its workspace folder; 'Nothing' is the folderless session.
  , sumCount  :: !Int               -- ^ How many documents it recorded.
  , sumClosed :: !(Maybe Integer)   -- ^ Its 'seClosed' stamp (orders the menu).
  } deriving (Eq, Show)

summarizeSession :: FilePath -> Session -> SessionSummary
summarizeSession path s =
  SessionSummary path (seFolder s) (length (seFiles s)) (seClosed s)

-- | The most recently written session of any kind — what @--restore@ falls back
-- to when the current directory has no session of its own (plan 0030 §2.3 step
-- 2). That fallback is what preserves the muscle memory 0025 built: a user who
-- has always typed @cmedit --restore@ from their home directory keeps getting
-- their last session, and the status line names which folder it came from.
--
-- An unstamped v1 file ('Nothing') loses to anything that knows when it was
-- written, and only wins when it is all there is.
newestSession :: [SessionSummary] -> Maybe SessionSummary
newestSession [] = Nothing
newestSession xs = Just (foldr1 newer xs)
  where newer a b = if sumClosed b > sumClosed a then b else a

-- | What a restore should actually do, given which recorded files are still
-- there. Separated from the IO so the index arithmetic — the only part that
-- can be wrong — is a pure function with a test.
data RestorePlan = RestorePlan
  { rpFiles    :: ![SessionFile]  -- ^ The files to open, in session order.
  , rpActive   :: !Int            -- ^ Index into 'rpFiles' of the one to make active.
  , rpRecorded :: !Int            -- ^ How many files the session recorded (for \"4 of 5\").
  } deriving (Eq, Show)

-- | Plan a restore: @exists@ carries one flag per 'seFiles' entry, in order
-- (a short list is treated as \"the rest are gone\").
planRestore :: [Bool] -> Session -> RestorePlan
planRestore exists s = RestorePlan kept active (length files)
  where
    files  = seFiles s
    tagged = zip files (exists ++ repeat False)
    kept   = [ e | (e, True) <- tagged ]
    -- The recorded index addresses the list as it was; after the missing files
    -- are dropped it has to address the list as it is. Counting the survivors
    -- ahead of it does that, and when the active file is itself gone the count
    -- lands on the next survivor — the nearest thing to where the user left.
    want   = max 0 (min (length files - 1) (seActive s))
    active = max 0 (min (length kept - 1) (length (filter snd (take want tagged))))

-- | @~\/.config\/cmedit\/session@ — the session for a run with /no workspace
-- folder open/, and the read fallback for anything written before plan 0030.
-- Deliberately unmoved: a folderless session is a real session, it needs a key,
-- and the file 0025 already writes is the obvious key for it.
sessionFilePath :: IO FilePath
sessionFilePath = (</> "session") <$> configDir

-- | @~\/.config\/cmedit\/sessions@ — one file per workspace folder, named by
-- 'Cmedit.Journal.sessionFileName' so a given folder's session file can be
-- /computed/ rather than searched for.
sessionsDirPath :: IO FilePath
sessionsDirPath = (</> "sessions") <$> configDir

-- | Load the folderless session, if there is a readable one.
loadSessionFile :: IO (Maybe Session)
loadSessionFile = sessionFilePath >>= loadSessionFrom

-- | Persist the folderless session.
saveSessionFile :: Session -> IO ()
saveSessionFile s = sessionFilePath >>= \p -> saveSessionTo p s

-- | Load a session from a named file (missing, unreadable or unparsable ⇒
-- 'Nothing' — never an exception, because this runs on the startup path).
loadSessionFrom :: FilePath -> IO (Maybe Session)
loadSessionFrom path = do
  r <- try readIt :: IO (Either SomeException (Maybe Session))
  pure (either (const Nothing) id r)
  where
    readIt = do
      exists <- doesFileExist path
      if exists then parseSessionText <$> TIO.readFile path else pure Nothing

-- | Persist a session to a named file (atomically, via a temp file). Failures
-- are swallowed, like the recents: losing the session must never take the
-- editor down.
saveSessionTo :: FilePath -> Session -> IO ()
saveSessionTo path s = do
  _ <- try writeIt :: IO (Either SomeException ())
  pure ()
  where
    writeIt = do
      createDirectoryIfMissing True (takeDirectory path)
      let tmp = path ++ ".tmp"
      TIO.writeFile tmp (renderSessionText s)
      renameFile tmp path

------------------------------------------------------------------------------
-- Find / replace input history

-- | How many find/replace terms are remembered (each list).
maxHistoryEntries :: Int
maxHistoryEntries = 50

-- | Parse @~\/.config\/cmedit\/history@: @find <term>@ / @repl <term>@ lines,
-- newest first, with the term Haskell-string-escaped so multi-line terms
-- survive. Returns (find history, replace history).
parseHistoryText :: Text -> ([Text], [Text])
parseHistoryText txt =
  ( take maxHistoryEntries [ t | ("find", t) <- entries ]
  , take maxHistoryEntries [ t | ("repl", t) <- entries ] )
  where
    entries = [ (T.unpack kind, T.pack s)
              | line <- T.lines txt
              , let (kind, rest) = T.breakOn " " line
              , Just s <- [readMaybe (T.unpack (T.drop 1 rest)) :: Maybe String] ]

renderHistoryText :: [Text] -> [Text] -> Text
renderHistoryText finds repls = T.unlines $
  [ T.pack ("find " ++ show (T.unpack t)) | t <- take maxHistoryEntries finds ]
    ++ [ T.pack ("repl " ++ show (T.unpack t)) | t <- take maxHistoryEntries repls ]

historyFilePath :: IO FilePath
historyFilePath = (</> "history") <$> configDir

loadHistoryFile :: IO ([Text], [Text])
loadHistoryFile = do
  r <- try readIt :: IO (Either SomeException ([Text], [Text]))
  pure (either (const ([], [])) id r)
  where
    readIt = do
      path <- historyFilePath
      exists <- doesFileExist path
      if exists then parseHistoryText <$> TIO.readFile path else pure ([], [])

saveHistoryFile :: [Text] -> [Text] -> IO ()
saveHistoryFile finds repls = do
  _ <- try writeIt :: IO (Either SomeException ())
  pure ()
  where
    writeIt = do
      path <- historyFilePath
      createDirectoryIfMissing True (takeDirectory path)
      let tmp = path ++ ".tmp"
      TIO.writeFile tmp (renderHistoryText finds repls)
      renameFile tmp path

------------------------------------------------------------------------------
-- IO

configDir :: IO FilePath
configDir = getXdgDirectory XdgConfig "cmedit"

-- | @~\/.config\/cmedit\/config@ (respecting @XDG_CONFIG_HOME@).
configFilePath :: IO FilePath
configFilePath = (</> "config") <$> configDir

-- | @~\/.config\/cmedit\/recent@.
recentFilePath :: IO FilePath
recentFilePath = (</> "recent") <$> configDir

-- | Load the user config, if present. Never fails: a missing file is the
-- default config, and IO/parse problems come back as warnings.
loadConfigFile :: IO (Config, [String])
loadConfigFile = do
  r <- try readIt :: IO (Either SomeException (Config, [String]))
  pure (either (const (defaultConfig, [])) id r)
  where
    readIt = do
      path <- configFilePath
      exists <- doesFileExist path
      if not exists
        then pure (defaultConfig, [])
        else do
          txt <- TIO.readFile path
          pure (parseConfigText txt defaultConfig)

-- | Load the recent-files list (empty on any problem).
loadRecentFile :: IO [RecentEntry]
loadRecentFile = do
  r <- try readIt :: IO (Either SomeException [RecentEntry])
  pure (either (const []) id r)
  where
    readIt = do
      path <- recentFilePath
      exists <- doesFileExist path
      if exists then parseRecentText <$> TIO.readFile path else pure []

-- | Persist the recent-files list (atomically, via a temp file). Failures are
-- swallowed: losing the recents list must never take the editor down.
saveRecentFile :: [RecentEntry] -> IO ()
saveRecentFile entries = do
  _ <- try writeIt :: IO (Either SomeException ())
  pure ()
  where
    writeIt = do
      path <- recentFilePath
      createDirectoryIfMissing True (takeDirectory path)
      let tmp = path ++ ".tmp"
      TIO.writeFile tmp (renderRecentText entries)
      renameFile tmp path
