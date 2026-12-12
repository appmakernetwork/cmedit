-- | Rendering. A pure function turns the 'Editor' into a 'Screen' (a grid of
-- styled cells), and a diff against the previously displayed screen produces
-- the minimal stream of escape sequences to update the terminal. Wide glyphs
-- occupy a cell plus a continuation sentinel so the diff keeps columns aligned.
module Cmedit.Render
  ( Screen(..)
  , splitLabel
  , dirPixelLabel
  , gitBadgeColor
  , ScrollHint(..)
  , RenderCache
  , emptyRenderCache
  , renderEditor, fieldValueWidth
  , renderEditorCached
  , renderFrame
  , damageRect
  , rectChanged
  , scrollPlan
  , refreshHighlight
  , Theme(..)
  , defaultTheme
  , lightTheme
  , cherryBlossomTheme
  , flashbangTheme
  , midnightTheme
  , graphiteTheme
  , themeFor
  , isDarkTheme
  , FileKind(..)
  , fileKind
  , fileKindStyle
  , renderGfxTextRows
  , diagStatusMsg, statusMessage, visibleDiags, diagOverFor, gutterStyleFor
  , expandLineCells   -- exposed for the diagnostics-overlay unit test
  , expandLineCellsFrom
  , expandLineCellsDirect
  ) where

import Control.Monad (forM_, unless, when)
import Control.Monad.ST (ST, runST)
import Data.Bits ((.|.), shiftR)
import Data.Array (Array, (!), (//), bounds, listArray)
import Data.Array.Base (unsafeAt, unsafeWrite)
import Data.Array.MArray (newArray, readArray, writeArray)
import Data.Array.Unsafe (unsafeFreeze)
import Data.Array.ST (STArray)
import Data.ByteString.Builder (Builder, charUtf8, stringUtf8, intDec, string7)
import qualified Data.IntMap.Strict as IntMap
import qualified Data.Map.Strict as Map
import Data.Char (toLower)
import Data.List (find, foldl')
import Data.Maybe (fromMaybe, isJust, isNothing)
import Cmedit.VecView (VecDoc(..))
import Data.Text (Text)
import qualified Data.Text as T
import Data.Text.Unsafe (Iter(..), iter, lengthWord8)

import Cmedit.About (aboutFrameCells)
import Cmedit.HelpCard (helpFrameCells)
import Cmedit.Ansi
import Cmedit.Browser (Browser(..), FileNode(..))
import qualified Cmedit.Browser as Br
import Cmedit.Search
  ( SearchState(..), SField(..), SearchField(..), FileResult(..), Match(..)
  , SRow(..), HLine(..) )
import qualified Cmedit.Search as S
import qualified Data.Sequence as Seq
import Cmedit.Csv (CsvView(..))
import Cmedit.Link (filePathUri, urlSpans, urlSpansIn)
import Cmedit.Pager (PagerDoc(..))
import Cmedit.DirView (DirView(..), DirEntry(..), DirSearch(..), Header(..), Crumb(..))
import qualified Cmedit.DirView as DV
import qualified Cmedit.QuickLook as QL
import Cmedit.DirNav (PathField(..))
import qualified Cmedit.DirNav as DN
import qualified Cmedit.FileOps as FO
import Cmedit.Icons (iconCellGlyph)
import Cmedit.GitStatus (GitBadge(..), GitKind(..), badgeLetter)
import qualified Cmedit.InlineEdit as IE
import Cmedit.InlineEdit (InlineEdit(..))
import Cmedit.FineFont (fineFont, fineCovers)
import qualified Cmedit.Pager as Pg
import Cmedit.Rtf (RtfDoc(..), RtfLine(..), RtfFmt(..))
import qualified Cmedit.Pdf as Pdf
import Cmedit.Pdf (PdfDoc(..), PdfLine(..), PdfFmt(..))
import qualified Cmedit.Rtf as Rtf
import qualified Cmedit.Csv as Csv
import Cmedit.ConfigFile (ThemeName(..))
import Cmedit.Definition (DefPick(..), DefItem(..))
import Cmedit.QuickOpen (QuickOpen(..))
import qualified Cmedit.QuickOpen as Q
import Cmedit.Dialog
import Cmedit.Editor
import Cmedit.Lint (Diag(..), Severity(..), diagSpans, linName, linterById)
import System.FilePath (makeRelative, pathSeparator, takeDirectory, takeExtension)
import Cmedit.Menu
import Cmedit.Syntax
import Cmedit.TextBuffer
import Cmedit.Types
import Cmedit.TermTypes (VtModes(..))
import Cmedit.VtScreen (vtSize, vtViewCells, vtCursor, vtModes, vtViewPlaces, vtImage)
import Cmedit.VtImage (VtPlace(..), drawnPlaces, halfBlockAt)
import qualified Data.IntSet as IntSet
import Cmedit.Image (Image(..), ImgMode(..), renderImage)
import Cmedit.Geom (Rect(..))
import Cmedit.ImageEdit (AnnoDoc(..), AnnoPrefs(..), Draft(..), Rgb(..), TbItem(..), contrastOn, toolbarLayout, cropBarOf)
import Cmedit.PageStrip (StripGeom(..))
import qualified Cmedit.PageStrip as St
import Cmedit.Width (cellAdvance, charWidth, colToDisplay, controlCaret, dropCellsEnd, fitCells, inputWindow, isCombining, strCells, takeCells, textCells, isControlChar, isInvisibleFormat, windowStart)

-- | A rendered frame: a flat row-major grid plus the desired cursor position.
-- 'scrHint' describes where this frame's scrollable band sat, so the diff can
-- recognise two consecutive frames as "the same content, shifted" and emit a
-- hardware scroll instead of repainting the band ('scrollPlan').
data Screen = Screen
  { scrW      :: !Int
  , scrH      :: !Int
  , scrCells  :: !(Array Int Cell)
  , scrCursor :: !(Maybe (Int, Int))
  , scrHint   :: !(Maybe ScrollHint)
  }

-- | The scroll identity of a frame's text band: candidate frames must agree
-- on geometry and 'shKey' (which folds in the document index and horizontal
-- offsets); the difference of their 'shPos' is the candidate shift. The hint
-- is only ever a /candidate/ — 'scrollPlan' verifies against the actual cell
-- content before any scroll escape is emitted, so a wrong or colliding hint
-- costs nothing.
data ScrollHint = ScrollHint
  { shTop    :: !Int   -- ^ First row of the scrollable band.
  , shHeight :: !Int   -- ^ Band height in rows.
  , shKey    :: !Int   -- ^ Identity of the content stream (doc, h-scroll, layout).
  , shPos    :: !Int   -- ^ Scroll position in rows (e.g. the top buffer line).
  } deriving (Eq, Show)

-- Continuation sentinel placed in the trailing cell(s) of a wide glyph.
contChar :: Char
contChar = '\0'

------------------------------------------------------------------------------
-- Theme

data Theme = Theme
  { thText         :: !Style
  , thGutter       :: !Style
  , thGutterCur    :: !Style
  , thMenuBar      :: !Style
  , thMenuActive   :: !Style
  , thMenuItem     :: !Style
  , thMenuSel      :: !Style
  , thMenuAccel    :: !Style
  , thStatus       :: !Style
  , thStatusKey    :: !Style
  , thHint         :: !Style
  , thHintKey      :: !Style
  , thSelection    :: !Style
  , thDialog       :: !Style
  , thDialogTitle  :: !Style
  , thField        :: !Style
  , thFieldFocus   :: !Style
  , thButton       :: !Style
  , thButtonFocus  :: !Style
  , thWhitespace   :: !Style
  , thFindMatch    :: !Style   -- ^ Every-match highlight while the Find dialog is open.
  , thBracket      :: !Style   -- ^ The bracket pair enclosing/under the cursor.
  , thScrollbar    :: !Style   -- ^ The right-edge scrollbar track and thumb.
  , thDiagErr      :: !Color   -- ^ Underline colour for error diagnostics.
  , thDiagWarn     :: !Color   -- ^ Underline colour for warning diagnostics.
  , thDiagInfo     :: !Color   -- ^ Underline colour for info diagnostics.
  , thGutterDiag   :: !Style   -- ^ Gutter line number on a line carrying diagnostics.
  , thDialogDim    :: !Style   -- ^ Dimmed dialog text (per-row notes / scroll markers).
  , thTokens       :: !(Tok -> Style) -- ^ Syntax-token palette (differs between dark and light).
  , thRemap        :: !(Maybe (Style -> Style))
    -- ^ Applied to every finished cell before the frame is frozen. Themes
    -- that paint their own background (Cherry Blossom, Flashbang, Midnight)
    -- use this to remap the 16 ANSI colours — including the hardcoded styles
    -- in views like the explorer, search and quick-open — onto their palette,
    -- so no cell ever falls through to the terminal's own colours. 'Nothing'
    -- skips the pass.
  }

defaultTheme :: Theme
defaultTheme = Theme
  { thText        = Style Default Default attrNone
  , thGutter      = Style BrightBlack Default attrNone
  , thGutterCur   = Style BrightYellow Default attrNone
  , thMenuBar     = Style BrightWhite Blue attrNone
  , thMenuActive  = Style Black White attrNone
  , thMenuItem    = Style Black White attrNone
  , thMenuSel     = Style BrightWhite Blue attrNone
  , thMenuAccel   = Style BrightBlack White attrNone
  , thStatus      = Style BrightWhite Blue attrNone
  , thStatusKey   = Style BrightYellow Blue attrBold
  , thHint        = Style Default Default attrNone
  , thHintKey     = Style Black Cyan attrNone
  , thSelection   = Style BrightWhite Blue attrNone
  , thDialog      = Style Black White attrNone
  , thDialogTitle = Style BrightWhite Blue attrBold
  , thField       = Style Black BrightWhite attrNone
  , thFieldFocus  = Style BrightWhite Blue attrNone
  , thButton      = Style Black White attrNone
  , thButtonFocus = Style BrightWhite Blue attrBold
  , thWhitespace  = Style BrightBlack Default attrNone
  , thFindMatch   = Style Black Yellow attrNone
    -- Undercurl where the terminal has it ('rcUndercurl'); the emitter falls
    -- back to the plain underline this always used elsewhere.
  , thBracket     = Style BrightCyan Default (attrBold .|. attrUndercurl)
  , thScrollbar   = Style BrightBlack Default attrNone
  , thDiagErr     = Red
  , thDiagWarn    = Yellow
  , thDiagInfo    = Blue
  , thGutterDiag  = Style Red Default attrNone
  , thDialogDim   = Style Black White attrDim
  , thTokens      = darkTokens
  , thRemap       = Nothing
  }

-- | The light variant: chrome (menus, dialogs, status) is already explicit
-- black-on-white/blue and carries over; what changes are the colours that sit
-- on the terminal's own background — syntax tokens, the current-line gutter
-- number and the bracket highlight — which trade the bright-on-dark hues for
-- ones readable on white.
lightTheme :: Theme
lightTheme = defaultTheme
  { thGutterCur = Style Blue Default attrBold
  , thBracket   = Style Blue Default (attrBold .|. attrUndercurl)
    -- Darker diagnostic hues that stay legible squiggling on a white ground.
  , thDiagErr    = ColorRGB 197 15 31
  , thDiagWarn   = ColorRGB 176 120 0
  , thDiagInfo   = ColorRGB 30 90 190
  , thGutterDiag = Style (ColorRGB 197 15 31) Default attrNone
  , thTokens    = lightTokens
  }

-- | Cherry Blossom: a light 24-bit theme with (soft pinks with lilac/purple accents)
-- toned down for day-long work:
-- a near-white pink page, dark plum-grey text, and muted accents that keep
-- readable contrast on the tinted ground. The chrome fields below are set in
-- explicit RGB, and 'cherryRemap' catches everything else, so every cell
-- carries its own colours and the terminal palette never shows through.
cherryBlossomTheme :: Theme
cherryBlossomTheme = Theme
  { thText        = txt
  , thGutter      = Style (rgb 184 143 174) cbBase attrNone
  , thGutterCur   = Style cbRaspberry cbBase attrBold
  , thMenuBar     = Style cbInk cbBarPink attrNone
  , thMenuActive  = Style cbInkDeep cbLilac attrNone
  , thMenuItem    = Style cbInk cbDropPink attrNone
  , thMenuSel     = Style cbInkDeep cbLilac attrNone
  , thMenuAccel   = Style (rgb 147 100 139) cbDropPink attrNone
  , thStatus      = Style cbInk cbBarPink attrNone
  , thStatusKey   = Style (rgb 122 21 96) cbBarPink attrBold
  , thHint        = Style (rgb 92 67 86) cbBase attrNone
  , thHintKey     = Style cbInkDeep (rgb 242 153 231) attrNone
  , thSelection   = Style cbInkDeep cbSelLav attrNone
  , thDialog      = Style cbInk cbDlgPink attrNone
  , thDialogTitle = Style cbInkDeep cbLilac attrBold
  , thField       = Style cbInk (rgb 255 255 255) attrNone
  , thFieldFocus  = Style cbInkDeep cbSelLav attrNone
  , thButton      = Style cbInk cbDropPink attrNone
  , thButtonFocus = Style (rgb 255 255 255) cbPurple attrBold
  , thWhitespace  = Style (rgb 224 179 212) cbBase attrNone
  , thFindMatch   = Style cbInkDeep (rgb 247 208 112) attrNone
  , thBracket     = Style cbRaspberry cbBase (attrBold .|. attrUndercurl)
  , thScrollbar   = Style (rgb 216 168 207) cbBase attrNone
    -- Diagnostics in keeping with the plum/rose palette; readable on the pink page.
  , thDiagErr     = rgb 181 72 77
  , thDiagWarn    = rgb 178 101 0
  , thDiagInfo    = rgb 94 85 184
  , thGutterDiag  = Style (rgb 181 72 77) cbBase attrNone
  , thDialogDim   = Style cbInk cbDlgPink attrDim
  , thTokens      = cherryTokens
  , thRemap       = Just cherryRemap
  }
  where
    rgb = ColorRGB
    txt = Style cbText cbBase attrNone

-- The Cherry Blossom palette. The pinks are: navbar #ffb6f6,
-- dropdown #ffdcfc, modal #ffe9fc, active-gradient lilac #d29cf1, primary
-- purple #6d67c5; page and inks are toned for contrast on the pink ground.
cbBase, cbText, cbInk, cbInkDeep, cbBarPink, cbDropPink, cbDlgPink,
  cbLilac, cbSelLav, cbPurple, cbRaspberry :: Color
cbBase      = ColorRGB 255 240 250   -- page: barely-pink white
cbText      = ColorRGB 45 37 48      -- body text: dark warm grey
cbInk       = ColorRGB 58 36 55      -- chrome text: dark plum-grey
cbInkDeep   = ColorRGB 42 22 51
cbBarPink   = ColorRGB 255 182 246   -- menu/status bars
cbDropPink  = ColorRGB 255 220 252   -- dropdowns, buttons
cbDlgPink   = ColorRGB 255 233 252   -- dialogs
cbLilac     = ColorRGB 210 156 241   -- highlighted menu items, titles
cbSelLav    = ColorRGB 220 194 245   -- text selection
cbPurple    = ColorRGB 109 103 197   -- strong accent (focused button)
cbRaspberry = ColorRGB 163 18 95

-- Remap one finished cell style onto the Cherry Blossom palette. Cells the
-- theme fields already coloured are pure RGB and pass through unchanged; what
-- this really handles are the ANSI-named styles hardcoded in the explorer,
-- search view, quick-open, CSV table, browser and About wordmark. Named
-- colours never reach the terminal, so the forced background stays intact.
cherryRemap :: Style -> Style
cherryRemap st@(Style fg bg _) = st { styleFg = fg', styleBg = mapBg bg }
  where
    -- Blue and Black backgrounds are the dark chrome (selections, table
    -- headers); they keep light foregrounds. Everything else sits on a light
    -- pink ground and gets the dark on-base palette.
    fg' = if bg == Blue || bg == Black then lightFg fg else darkFg fg
    mapBg c = case c of
      Default     -> cbBase
      Black       -> cbInk
      Blue        -> cbPurple
      Cyan        -> cbLilac
      White       -> cbDropPink
      BrightWhite -> ColorRGB 255 255 255
      BrightBlack -> ColorRGB 185 162 180      -- unfocused selection
      Yellow      -> ColorRGB 247 208 112      -- find-match amber
      Green       -> ColorRGB 182 236 205      -- mint
      Red         -> ColorRGB 232 160 164
      Magenta     -> ColorRGB 242 153 231
      other       -> other                     -- RGB / 256 pass through
    -- Light tints for dark (purple) chrome.
    lightFg c = case c of
      BrightWhite   -> ColorRGB 255 255 255
      White         -> ColorRGB 243 227 240
      Yellow        -> ColorRGB 255 227 179
      BrightYellow  -> ColorRGB 255 227 179
      BrightBlack   -> ColorRGB 217 198 230
      Green         -> ColorRGB 196 240 216
      BrightGreen   -> ColorRGB 196 240 216
      Red           -> ColorRGB 255 196 200
      BrightRed     -> ColorRGB 255 196 200
      Cyan          -> ColorRGB 201 232 242
      BrightCyan    -> ColorRGB 201 232 242
      Magenta       -> ColorRGB 247 201 239
      BrightMagenta -> ColorRGB 247 201 239
      Blue          -> ColorRGB 212 208 245
      BrightBlue    -> ColorRGB 212 208 245
      ColorRGB{}    -> c
      Color256{}    -> c
      _             -> ColorRGB 255 255 255    -- Default / Black
    -- Dark hues readable on the pink page and light chrome.
    darkFg c = case c of
      Default       -> cbText
      Black         -> cbInkDeep
      White         -> ColorRGB 125 107 119
      BrightWhite   -> cbInkDeep               -- "emphasized" on dark terminals
      BrightBlack   -> ColorRGB 150 112 139
      Red           -> ColorRGB 181 72 77
      BrightRed     -> ColorRGB 196 64 74
      Green         -> ColorRGB 46 125 84
      BrightGreen   -> ColorRGB 46 143 94
      Yellow        -> ColorRGB 178 101 0
      BrightYellow  -> ColorRGB 178 101 0
      Blue          -> ColorRGB 94 85 184
      BrightBlue    -> cbPurple
      Magenta       -> cbRaspberry
      BrightMagenta -> ColorRGB 192 57 154
      Cyan          -> ColorRGB 14 116 144
      BrightCyan    -> ColorRGB 14 116 144
      _             -> c                       -- RGB / 256 pass through

-- | Flashbang: a light 24-bit theme that paints a pure-white page on every
-- cell (the name is a promise), with near-black text, neutral grey chrome and
-- one strong blue accent. Structured exactly like Cherry Blossom: explicit
-- RGB chrome fields plus 'flashbangRemap' for everything else, so the
-- terminal palette never shows through — the same blinding page on any
-- terminal.
flashbangTheme :: Theme
flashbangTheme = Theme
  { thText        = Style fbText fbBase attrNone
  , thGutter      = Style (rgb 168 168 168) fbBase attrNone
  , thGutterCur   = Style fbAccent fbBase attrBold
  , thMenuBar     = Style fbInk fbBar attrNone
  , thMenuActive  = Style (rgb 255 255 255) fbAccent attrNone
  , thMenuItem    = Style fbInk fbDrop attrNone
  , thMenuAccel   = Style (rgb 122 122 122) fbDrop attrNone
  , thMenuSel     = Style (rgb 255 255 255) fbAccent attrNone
  , thStatus      = Style fbInk fbBar attrNone
  , thStatusKey   = Style fbAccent fbBar attrBold
  , thHint        = Style (rgb 88 88 88) fbBase attrNone
  , thHintKey     = Style (rgb 255 255 255) fbAccent attrNone
  , thSelection   = Style fbInk fbSel attrNone
  , thDialog      = Style fbInk fbDlg attrNone
  , thDialogTitle = Style (rgb 255 255 255) fbAccent attrBold
  , thField       = Style fbInk (rgb 235 240 248) attrNone
  , thFieldFocus  = Style fbInk fbSel attrNone
  , thButton      = Style fbInk (rgb 229 229 229) attrNone
  , thButtonFocus = Style (rgb 255 255 255) fbAccent attrBold
  , thWhitespace  = Style (rgb 208 208 208) fbBase attrNone
  , thFindMatch   = Style fbInk (rgb 255 232 122) attrNone
  , thBracket     = Style fbAccent fbBase (attrBold .|. attrUndercurl)
  , thScrollbar   = Style (rgb 196 196 196) fbBase attrNone
  , thDiagErr     = rgb 197 15 31
  , thDiagWarn    = rgb 154 105 0
  , thDiagInfo    = fbAccent
  , thGutterDiag  = Style (rgb 197 15 31) fbBase attrNone
  , thDialogDim   = Style fbInk fbDlg attrDim
  , thTokens      = flashbangTokens
  , thRemap       = Just flashbangRemap
  }
  where rgb = ColorRGB

-- The Flashbang palette: a pure-white page, greyscale chrome, one blue accent.
fbBase, fbText, fbInk, fbBar, fbDrop, fbDlg, fbSel, fbAccent :: Color
fbBase   = ColorRGB 255 255 255   -- page: maximum brightness, as advertised
fbText   = ColorRGB 26 26 26      -- body text: near black
fbInk    = ColorRGB 18 18 18      -- chrome text
fbBar    = ColorRGB 233 233 233   -- menu/status bars
fbDrop   = ColorRGB 246 246 246   -- dropdowns, buttons
fbDlg    = ColorRGB 250 250 250   -- dialogs
fbSel    = ColorRGB 178 211 255   -- text selection: pale blue
fbAccent = ColorRGB 0 95 184      -- the one strong accent

-- Remap one finished cell style onto the Flashbang palette (the ANSI-named
-- styles hardcoded in the explorer, search view, quick-open, CSV table,
-- browser and About wordmark) — the same shape as 'cherryRemap'.
flashbangRemap :: Style -> Style
flashbangRemap st@(Style fg bg _) = st { styleFg = fg', styleBg = mapBg bg }
  where
    -- Blue and Black backgrounds are the accent/dark chrome (selections,
    -- table headers); they keep light foregrounds. Everything else sits on
    -- the white page and gets the dark palette.
    fg' = if bg == Blue || bg == Black then lightFg fg else darkFg fg
    mapBg c = case c of
      Default     -> fbBase
      Black       -> fbInk
      Blue        -> fbAccent
      Cyan        -> ColorRGB 205 226 250
      White       -> fbDrop
      BrightWhite -> ColorRGB 255 255 255
      BrightBlack -> ColorRGB 206 206 206      -- unfocused selection
      Yellow      -> ColorRGB 255 232 122      -- find-match amber
      Green       -> ColorRGB 205 238 214
      Red         -> ColorRGB 250 205 208
      Magenta     -> ColorRGB 243 214 245
      other       -> other                     -- RGB / 256 pass through
    -- Light tints for the blue accent / dark chrome.
    lightFg c = case c of
      BrightWhite   -> ColorRGB 255 255 255
      White         -> ColorRGB 235 240 248
      Yellow        -> ColorRGB 255 224 130
      BrightYellow  -> ColorRGB 255 224 130
      BrightBlack   -> ColorRGB 198 214 235
      Green         -> ColorRGB 190 235 200
      BrightGreen   -> ColorRGB 190 235 200
      Red           -> ColorRGB 255 190 196
      BrightRed     -> ColorRGB 255 190 196
      Cyan          -> ColorRGB 190 228 244
      BrightCyan    -> ColorRGB 190 228 244
      Magenta       -> ColorRGB 238 200 240
      BrightMagenta -> ColorRGB 238 200 240
      Blue          -> ColorRGB 205 220 248
      BrightBlue    -> ColorRGB 205 220 248
      ColorRGB{}    -> c
      Color256{}    -> c
      _             -> ColorRGB 255 255 255    -- Default / Black
    -- Dark hues readable on the white page and light chrome.
    darkFg c = case c of
      Default       -> fbText
      Black         -> fbInk
      White         -> ColorRGB 122 122 122
      BrightWhite   -> fbInk                   -- "emphasized" on dark terminals
      BrightBlack   -> ColorRGB 128 128 128
      Red           -> ColorRGB 197 15 31
      BrightRed     -> ColorRGB 216 22 40
      Green         -> ColorRGB 16 124 65
      BrightGreen   -> ColorRGB 19 145 76
      Yellow        -> ColorRGB 154 105 0
      BrightYellow  -> ColorRGB 154 105 0
      Blue          -> fbAccent
      BrightBlue    -> ColorRGB 0 78 152
      Magenta       -> ColorRGB 136 23 152
      BrightMagenta -> ColorRGB 160 32 178
      Cyan          -> ColorRGB 0 130 153
      BrightCyan    -> ColorRGB 0 130 153
      _             -> c                       -- RGB / 256 pass through

-- | Midnight: a dark 24-bit theme that paints its own deep-navy page on
-- every cell — the dark counterpart of Flashbang for terminals whose own
-- background is the wrong shade (or the wrong mode entirely). Moonlit
-- periwinkle accent, slate-navy chrome, and 'midnightRemap' catching the
-- hardcoded ANSI styles so nothing falls through to the terminal palette.
midnightTheme :: Theme
midnightTheme = Theme
  { thText        = Style mnText mnBase attrNone
  , thGutter      = Style (rgb 92 101 145) mnBase attrNone
  , thGutterCur   = Style mnAccent mnBase attrBold
  , thMenuBar     = Style mnBright mnBar attrNone
  , thMenuActive  = Style mnDeep mnAccent attrNone
  , thMenuItem    = Style mnText mnDrop attrNone
  , thMenuAccel   = Style (rgb 122 132 178) mnDrop attrNone
  , thMenuSel     = Style mnDeep mnAccent attrNone
  , thStatus      = Style mnBright mnBar attrNone
  , thStatusKey   = Style (rgb 224 175 104) mnBar attrBold
  , thHint        = Style (rgb 132 142 188) mnBase attrNone
  , thHintKey     = Style mnDeep (rgb 125 207 255) attrNone
  , thSelection   = Style mnBright mnSel attrNone
  , thDialog      = Style mnText mnDlg attrNone
  , thDialogTitle = Style mnDeep mnAccent attrBold
  , thField       = Style mnBright (rgb 47 56 96) attrNone
  , thFieldFocus  = Style mnBright mnSel attrNone
  , thButton      = Style mnText (rgb 42 50 87) attrNone
  , thButtonFocus = Style mnDeep mnAccent attrBold
  , thWhitespace  = Style (rgb 62 70 110) mnBase attrNone
  , thFindMatch   = Style mnDeep (rgb 224 175 104) attrNone
  , thBracket     = Style mnAccent mnBase (attrBold .|. attrUndercurl)
  , thScrollbar   = Style (rgb 62 70 110) mnBase attrNone
  , thDiagErr     = rgb 247 118 142
  , thDiagWarn    = rgb 224 175 104
  , thDiagInfo    = mnAccent
  , thGutterDiag  = Style (rgb 247 118 142) mnBase attrNone
  , thDialogDim   = Style mnText mnDlg attrDim
  , thTokens      = midnightTokens
  , thRemap       = Just midnightRemap
  }
  where rgb = ColorRGB

-- The Midnight palette: a deep-navy page with slate chrome and a moonlit
-- periwinkle accent.
mnBase, mnText, mnBright, mnDeep, mnBar, mnDrop, mnDlg, mnSel, mnAccent :: Color
mnBase   = ColorRGB 13 16 33      -- page: deep midnight navy
mnText   = ColorRGB 192 202 240   -- body text: moonlit lavender-grey
mnBright = ColorRGB 222 229 255   -- emphasized text
mnDeep   = ColorRGB 10 12 26      -- dark ink on the accent
mnBar    = ColorRGB 30 36 66      -- menu/status bars
mnDrop   = ColorRGB 24 29 54      -- dropdowns, buttons
mnDlg    = ColorRGB 21 26 48      -- dialogs
mnSel    = ColorRGB 45 55 100     -- text selection
mnAccent = ColorRGB 122 162 247   -- periwinkle accent

-- Remap one finished cell style onto the Midnight palette. The hardcoded
-- ANSI styles were designed for light chrome panels (Black-on-White headers,
-- BrightWhite-on-Blue selections); here every panel is a navy, so named
-- foregrounds map to light hues except on the two backgrounds that stay
-- light (the find-match amber and pure BrightWhite).
midnightRemap :: Style -> Style
midnightRemap st@(Style fg bg _) = st { styleFg = fg', styleBg = mapBg bg }
  where
    fg' = if bg == Yellow || bg == BrightWhite then darkFg fg else lightFg fg
    mapBg c = case c of
      Default     -> mnBase
      Black       -> mnDeep
      Blue        -> ColorRGB 61 78 145        -- selections, table headers
      Cyan        -> ColorRGB 47 82 126
      White       -> mnDrop                    -- light chrome panels go navy
      BrightWhite -> ColorRGB 222 229 255
      BrightBlack -> ColorRGB 52 60 100        -- unfocused selection
      Yellow      -> ColorRGB 224 175 104      -- find-match amber
      Green       -> ColorRGB 34 74 54
      Red         -> ColorRGB 94 42 52
      Magenta     -> ColorRGB 78 50 104
      other       -> other                     -- RGB / 256 pass through
    -- Light hues for the navy grounds (nearly everything).
    lightFg c = case c of
      Default       -> mnText
      Black         -> mnBright                -- was dark-on-light chrome text
      White         -> ColorRGB 160 170 214
      BrightWhite   -> mnBright
      BrightBlack   -> ColorRGB 108 118 164
      Red           -> ColorRGB 247 118 142
      BrightRed     -> ColorRGB 255 138 158
      Green         -> ColorRGB 158 206 106
      BrightGreen   -> ColorRGB 178 222 130
      Yellow        -> ColorRGB 224 175 104
      BrightYellow  -> ColorRGB 238 195 128
      Blue          -> mnAccent
      BrightBlue    -> ColorRGB 146 180 255
      Magenta       -> ColorRGB 187 154 247
      BrightMagenta -> ColorRGB 204 176 255
      Cyan          -> ColorRGB 125 207 255
      BrightCyan    -> ColorRGB 148 216 255
      _             -> c                       -- RGB / 256 pass through
    -- Dark ink for the few light grounds.
    darkFg c = case c of
      ColorRGB{} -> c
      Color256{} -> c
      _          -> mnDeep

-- | Graphite: a dark 24-bit theme painting a neutral near-black page — the
-- grey counterpart to Midnight's navy, in the spirit of the mainstream
-- dark-IDE palettes (orchid keywords, gold function names, terracotta
-- strings, moss comments over a colourless ground).
--
-- One thing sets it apart from the other forced-background themes: its
-- chrome is /darker/ than the page (@gpBar@ below @gpBase@), so the menu and
-- status bars recede instead of standing proud. Cherry Blossom and Midnight
-- both assume the opposite, which is why 'graphiteRemap' maps the hardcoded
-- @White@ panel backgrounds onto a shade barely above the page rather than a
-- lighter one — panels are separated by their borders and their accent, not
-- by being brighter.
graphiteTheme :: Theme
graphiteTheme = Theme
  { thText        = Style gpText gpBase attrNone
  , thGutter      = Style gpDim gpBase attrNone
  , thGutterCur   = Style gpAccFg gpBase attrBold
  , thMenuBar     = Style gpBright gpBar attrNone
  , thMenuActive  = Style gpOnAcc gpAccent attrNone
  , thMenuItem    = Style gpText gpDrop attrNone
  , thMenuAccel   = Style gpDim gpDrop attrNone
  , thMenuSel     = Style gpOnAcc gpAccent attrNone
  , thStatus      = Style gpBright gpBar attrNone
  , thStatusKey   = Style gpAccFg gpBar attrBold
  , thHint        = Style (rgb 138 138 145) gpBase attrNone
  , thHintKey     = Style gpOnAcc gpAccent attrNone
  , thSelection   = Style gpBright gpSel attrNone
  , thDialog      = Style gpText gpDlg attrNone
  , thDialogTitle = Style gpOnAcc gpAccent attrBold
  , thField       = Style gpBright (rgb 43 43 47) attrNone
  , thFieldFocus  = Style gpBright gpSel attrNone
  , thButton      = Style gpText (rgb 51 51 56) attrNone
  , thButtonFocus = Style gpOnAcc gpAccent attrBold
  , thWhitespace  = Style (rgb 55 55 59) gpBase attrNone
  , thFindMatch   = Style gpInk gpAmber attrNone
  , thBracket     = Style gpAccFg gpBase (attrBold .|. attrUndercurl)
  , thScrollbar   = Style (rgb 66 66 70) gpBase attrNone
  , thDiagErr     = rgb 241 76 76
  , thDiagWarn    = rgb 204 167 0
  , thDiagInfo    = rgb 55 148 255
  , thGutterDiag  = Style (rgb 241 76 76) gpBase attrNone
  , thDialogDim   = Style gpText gpDlg attrDim
  , thTokens      = graphiteTokens
  , thRemap       = Just graphiteRemap
  }
  where rgb = ColorRGB

-- The Graphite palette: a colourless near-black page, chrome a shade below
-- it, one clear blue accent and a steel-blue selection.
gpBase, gpText, gpBright, gpInk, gpDim, gpBar, gpDrop, gpDlg, gpSel,
  gpAccent, gpAccFg, gpOnAcc, gpAmber :: Color
gpBase   = ColorRGB 31 31 33      -- page: neutral near-black
gpText   = ColorRGB 204 204 204   -- body text: soft grey, never pure white
gpBright = ColorRGB 239 239 239   -- emphasized text
gpInk    = ColorRGB 26 26 28      -- dark ink on the light grounds (find match)
gpDim    = ColorRGB 110 118 129   -- gutter numbers, accelerators
gpBar    = ColorRGB 23 23 25      -- menu/status bars: *below* the page
gpDrop   = ColorRGB 32 32 35      -- dropdowns, panels
gpDlg    = ColorRGB 38 38 42      -- dialogs
gpSel    = ColorRGB 38 79 120     -- text selection: desaturated steel
gpAccent = ColorRGB 0 120 212     -- accent used as a background
gpAccFg  = ColorRGB 79 166 245    -- the same accent, legible as a foreground
gpOnAcc  = ColorRGB 255 255 255   -- ink on the accent
gpAmber  = ColorRGB 215 186 125   -- find-match ground

-- Remap one finished cell style onto the Graphite palette, the same job
-- 'midnightRemap' does for the navy page: the explorer, search view,
-- quick-open, CSV table, browser and About wordmark hardcode ANSI names
-- chosen for light chrome, and none of them may reach the terminal or the
-- forced background breaks. Every ground here is dark bar the find-match
-- amber and pure BrightWhite, so foregrounds go light almost everywhere.
graphiteRemap :: Style -> Style
graphiteRemap st@(Style fg bg _) = st { styleFg = fg', styleBg = mapBg bg }
  where
    fg' = if bg == Yellow || bg == BrightWhite then darkFg fg else lightFg fg
    mapBg c = case c of
      Default     -> gpBase
      Black       -> gpBar                     -- deepest chrome
      Blue        -> gpSel                     -- selections, table headers
      Cyan        -> ColorRGB 31 70 97         -- secondary highlight
      White       -> gpDrop                    -- light chrome panels go graphite
      BrightWhite -> gpBright
      BrightBlack -> ColorRGB 61 61 66         -- unfocused selection
      Yellow      -> gpAmber                   -- find-match amber
      Green       -> ColorRGB 30 62 40
      Red         -> ColorRGB 92 40 44
      Magenta     -> ColorRGB 66 46 74
      other       -> other                     -- RGB / 256 pass through
    -- Light hues for the graphite grounds (nearly everything).
    lightFg c = case c of
      Default       -> gpText
      Black         -> gpBright                -- was dark-on-light chrome text
      White         -> ColorRGB 165 165 172
      BrightWhite   -> gpBright
      BrightBlack   -> ColorRGB 128 128 136
      Red           -> ColorRGB 241 76 76
      BrightRed     -> ColorRGB 255 106 106
      Green         -> ColorRGB 137 178 110
      BrightGreen   -> ColorRGB 166 208 138
      Yellow        -> gpAmber
      BrightYellow  -> ColorRGB 229 202 148
      Blue          -> gpAccFg
      BrightBlue    -> ColorRGB 124 189 255
      Magenta       -> ColorRGB 197 134 192    -- the signature orchid
      BrightMagenta -> ColorRGB 216 160 211
      Cyan          -> ColorRGB 78 201 176
      BrightCyan    -> ColorRGB 118 216 195
      _             -> c                       -- RGB / 256 pass through
    -- Dark ink for the few light grounds.
    darkFg c = case c of
      ColorRGB{} -> c
      Color256{} -> c
      _          -> gpInk

-- | Pick the palette the editor's config asks for.
themeFor :: ThemeName -> Theme
themeFor ThemeDark  = defaultTheme
themeFor ThemeLight = lightTheme
themeFor ThemeCherryBlossom = cherryBlossomTheme
themeFor ThemeFlashbang = flashbangTheme
themeFor ThemeMidnight  = midnightTheme
themeFor ThemeGraphite  = graphiteTheme
themeFor ThemeAuto  = defaultTheme   -- resolved before we get here ('resolvedTheme'); dark is the fallback

darkTokens :: Tok -> Style
darkTokens t = case t of
  TkText      -> Style Default Default attrNone
  TkPunct     -> Style Default Default attrNone
  TkKeyword   -> Style Magenta Default attrBold
  TkType      -> Style Cyan Default attrNone
  TkString    -> Style Green Default attrNone
  TkComment   -> Style BrightBlack Default attrItalic
  TkNumber    -> Style Yellow Default attrNone
  TkFunction  -> Style BrightYellow Default attrNone
  TkBuiltin   -> Style Cyan Default attrNone
  TkDecorator -> Style BrightYellow Default attrNone
  TkTag       -> Style Blue Default attrNone
  TkAttr      -> Style Cyan Default attrNone
  TkHeading   -> Style BrightYellow Default attrBold
  TkEmph      -> Style Default Default attrItalic
  TkStrong    -> Style Default Default attrBold
  TkCode      -> Style Green Default attrNone
  TkLink      -> Style Blue Default attrUnderline
  TkProperty  -> Style BrightBlue Default attrNone

-- Darker hues for light terminal backgrounds (bright yellow/cyan wash out).
lightTokens :: Tok -> Style
lightTokens t = case t of
  TkText      -> Style Default Default attrNone
  TkPunct     -> Style Default Default attrNone
  TkKeyword   -> Style Magenta Default attrBold
  TkType      -> Style Blue Default attrNone
  TkString    -> Style Green Default attrNone
  TkComment   -> Style BrightBlack Default attrItalic
  TkNumber    -> Style Red Default attrNone
  TkFunction  -> Style Blue Default attrBold
  TkBuiltin   -> Style Blue Default attrNone
  TkDecorator -> Style Magenta Default attrNone
  TkTag       -> Style Blue Default attrNone
  TkAttr      -> Style Cyan Default attrNone
  TkHeading   -> Style Magenta Default attrBold
  TkEmph      -> Style Default Default attrItalic
  TkStrong    -> Style Default Default attrBold
  TkCode      -> Style Green Default attrNone
  TkLink      -> Style Blue Default attrUnderline
  TkProperty  -> Style Blue Default attrNone

-- Hand-tuned hues for the Cherry Blossom page (the Default backgrounds are
-- turned into the pink base by 'cherryRemap'): raspberry keywords, plum
-- functions, deep green strings, mauve comments — all picked for contrast on
-- the tinted near-white ground.
cherryTokens :: Tok -> Style
cherryTokens t = case t of
  TkText      -> Style Default Default attrNone
  TkPunct     -> Style Default Default attrNone
  TkKeyword   -> on cbRaspberry attrBold
  TkType      -> on (ColorRGB 94 85 184) attrNone
  TkString    -> on (ColorRGB 46 125 84) attrNone
  TkComment   -> on (ColorRGB 151 107 139) attrItalic
  TkNumber    -> on (ColorRGB 181 72 77) attrNone
  TkFunction  -> on (ColorRGB 156 61 146) attrNone
  TkBuiltin   -> on (ColorRGB 124 80 200) attrNone
  TkDecorator -> on (ColorRGB 178 101 0) attrNone
  TkTag       -> on (ColorRGB 94 85 184) attrNone
  TkAttr      -> on (ColorRGB 140 86 200) attrNone
  TkHeading   -> on cbRaspberry attrBold
  TkEmph      -> Style Default Default attrItalic
  TkStrong    -> Style Default Default attrBold
  TkCode      -> on (ColorRGB 46 125 84) attrNone
  TkLink      -> on (ColorRGB 124 80 200) attrUnderline
  TkProperty  -> on (ColorRGB 94 85 184) attrNone
  where on fg = Style fg Default

-- The 'lightTokens' hues pinned to explicit RGB for the Flashbang page (the
-- Default backgrounds become pure white via 'flashbangRemap'): classic
-- light-IDE colours picked for contrast on #ffffff.
flashbangTokens :: Tok -> Style
flashbangTokens t = case t of
  TkText      -> Style Default Default attrNone
  TkPunct     -> Style Default Default attrNone
  TkKeyword   -> on (ColorRGB 136 23 152) attrBold
  TkType      -> on (ColorRGB 0 95 184) attrNone
  TkString    -> on (ColorRGB 16 124 65) attrNone
  TkComment   -> on (ColorRGB 122 122 122) attrItalic
  TkNumber    -> on (ColorRGB 197 15 31) attrNone
  TkFunction  -> on (ColorRGB 0 95 184) attrBold
  TkBuiltin   -> on (ColorRGB 0 130 153) attrNone
  TkDecorator -> on (ColorRGB 136 23 152) attrNone
  TkTag       -> on (ColorRGB 0 95 184) attrNone
  TkAttr      -> on (ColorRGB 0 130 153) attrNone
  TkHeading   -> on (ColorRGB 136 23 152) attrBold
  TkEmph      -> Style Default Default attrItalic
  TkStrong    -> Style Default Default attrBold
  TkCode      -> on (ColorRGB 16 124 65) attrNone
  TkLink      -> on (ColorRGB 0 95 184) attrUnderline
  TkProperty  -> on (ColorRGB 0 78 152) attrNone
  where on fg = Style fg Default

-- Moonlit hues for the Midnight page (the Default backgrounds become the
-- deep navy via 'midnightRemap'): periwinkle functions, violet keywords,
-- sage strings, slate comments — all tuned for the navy ground.
midnightTokens :: Tok -> Style
midnightTokens t = case t of
  TkText      -> Style Default Default attrNone
  TkPunct     -> Style Default Default attrNone
  TkKeyword   -> on (ColorRGB 187 154 247) attrBold
  TkType      -> on (ColorRGB 125 207 255) attrNone
  TkString    -> on (ColorRGB 158 206 106) attrNone
  TkComment   -> on (ColorRGB 96 106 152) attrItalic
  TkNumber    -> on (ColorRGB 255 158 100) attrNone
  TkFunction  -> on (ColorRGB 122 162 247) attrNone
  TkBuiltin   -> on (ColorRGB 42 195 222) attrNone
  TkDecorator -> on (ColorRGB 224 175 104) attrNone
  TkTag       -> on (ColorRGB 122 162 247) attrNone
  TkAttr      -> on (ColorRGB 115 218 202) attrNone
  TkHeading   -> on (ColorRGB 255 158 100) attrBold
  TkEmph      -> Style Default Default attrItalic
  TkStrong    -> Style Default Default attrBold
  TkCode      -> on (ColorRGB 158 206 106) attrNone
  TkLink      -> on (ColorRGB 122 162 247) attrUnderline
  TkProperty  -> on (ColorRGB 122 162 247) attrNone
  where on fg = Style fg Default

-- Mainstream dark-IDE hues for the Graphite page (the Default backgrounds
-- become the near-black via 'graphiteRemap'): orchid keywords, gold function
-- names, terracotta strings, moss comments and pale-sky properties — colour
-- carried entirely by the tokens, since the ground has none.
graphiteTokens :: Tok -> Style
graphiteTokens t = case t of
  TkText      -> Style Default Default attrNone
  TkPunct     -> Style Default Default attrNone
  TkKeyword   -> on (ColorRGB 197 134 192) attrBold
  TkType      -> on (ColorRGB 78 201 176) attrNone
  TkString    -> on (ColorRGB 206 145 120) attrNone
  TkComment   -> on (ColorRGB 106 153 85) attrItalic
  TkNumber    -> on (ColorRGB 181 206 168) attrNone
  TkFunction  -> on (ColorRGB 220 220 170) attrNone
  TkBuiltin   -> on (ColorRGB 86 156 214) attrNone
  TkDecorator -> on (ColorRGB 215 186 125) attrNone
  TkTag       -> on (ColorRGB 86 156 214) attrNone
  TkAttr      -> on (ColorRGB 156 220 254) attrNone
  TkHeading   -> on (ColorRGB 86 156 214) attrBold
  TkEmph      -> Style Default Default attrItalic
  TkStrong    -> Style Default Default attrBold
  TkCode      -> on (ColorRGB 206 145 120) attrNone
  TkLink      -> on (ColorRGB 79 166 245) attrUnderline
  TkProperty  -> on (ColorRGB 156 220 254) attrNone
  where on fg = Style fg Default

------------------------------------------------------------------------------
-- Pure render to a cell grid

type Surf s = STArray s Int Cell

newSurf :: Int -> ST s (Surf s)
newSurf n = newArray (0, max 0 (n - 1)) blankCell

-- Pointer-equality fast path: a True result proves equality in O(1); a False
-- result always falls back to structural (==) (or an equivalent full
-- computation, as in 'remapRangeInPlace') because GC can move objects or GHC
-- can rebox headers under -O2. Never let a False ptrEq change semantics.
sameText :: Text -> Text -> Bool
sameText !a !b = ptrEq a b || a == b
{-# INLINE sameText #-}

sameToks :: [TokRun] -> [TokRun] -> Bool
sameToks !a !b = ptrEq a b || a == b
{-# INLINE sameToks #-}

sameCell :: Cell -> Cell -> Bool
sameCell !a !b = ptrEq a b || a == b
{-# INLINE sameCell #-}

isExactColor :: Color -> Bool
isExactColor ColorRGB{} = True
isExactColor Color256{} = True
isExactColor _          = False
{-# INLINE isExactColor #-}

-- Apply a theme remap function in place over [0 .. len - 1].
--
-- Theme remap contract (verified in RenderCacheSpec): every built-in theme
-- remap must (1) pass cells whose fg and bg are both ColorRGB/Color256 through
-- unchanged, (2) be idempotent (f . f == f) across all styles, and (3) map
-- every text-area style (tokens, gutter, selection, whitespace, find-match,
-- bracket, blankCell) to exact ColorRGB/Color256 fg and bg so pre-remapped
-- cached rows bypass the per-frame remap pass in O(1) with zero allocation.
remapRangeInPlace :: (Style -> Style) -> Cell -> STArray s Int Cell -> Int -> ST s ()
remapRangeInPlace f !remappedBlank arr !len = go 0
  where
    go !i
      | i >= len  = pure ()
      | otherwise = do
          !cell <- readArray arr i
          if ptrEq cell blankCell
            then writeArray arr i remappedBlank
            else let !st = cellStyle cell
                 in if isExactColor (styleFg st) && isExactColor (styleBg st)
                      then pure ()
                      else let !st' = f st
                           in when (st' /= st) $ do
                                let !cell' = cell { cellStyle = st' }
                                writeArray arr i cell'
          go (i + 1)

-- | Pure, driver-owned row cache for the plain-text and word-wrapped views
-- (plan 0042). Stores pre-remap, pre-overlay row slices covering only the
-- buffer lines visible in the most recent frame, so memory is strictly
-- O(screen) and closed buffers are never pinned.
data RenderCache = RenderCache
  { rcDocId     :: !Int
  , rcCols      :: !Int
  , rcRows      :: !Int
  , rcTheme     :: !ThemeName
  , rcLang      :: !(Maybe Lang)
  , rcTextGeom  :: !(Int, Int, Int, Int, Int) -- ^ (loTextTop, loContentLeft, loTextLeft, loTextWidth, loGutter)
  , rcTabWidth  :: !Int
  , rcShowWs    :: !Bool
  , rcWordWrap  :: !Bool
  , rcHasHBar   :: !Bool
  , rcLeft      :: !Int
  , rcFindKey   :: !(Maybe (Text, Bool, Bool))
  , rcRowsCache :: !(IntMap.IntMap CachedRow)
  , rcWrapCache :: !(IntMap.IntMap CachedWrapRow)
  }

data CachedRow = CachedRow
  { crLine      :: !Text
  , crToks      :: ![TokRun]
  , crCurLine   :: !Bool
  , crSel       :: !(Maybe (Int, Int, Bool))
  , crBrackets  :: ![Int]
  , crDiags     :: ![Diag]
  , crLineWidth :: !Int
  , crCells     :: !(Array Int Cell)
  }

data CachedWrapRow = CachedWrapRow
  { cwrLine     :: !Text
  , cwrToks     :: ![TokRun]
  , cwrCurLine  :: !Bool
  , cwrSel      :: !(Maybe (Int, Int, Bool))
  , cwrBrackets :: ![Int]
  , cwrDiags    :: ![Diag]
  , cwrComplete :: !Bool
  , cwrRows     :: ![Array Int Cell]
  }

-- | Empty cache with no retained row slices or buffer references.
emptyRenderCache :: RenderCache
emptyRenderCache = RenderCache
  { rcDocId     = -1
  , rcCols      = 0
  , rcRows      = 0
  , rcTheme     = ThemeDark
  , rcLang      = Nothing
  , rcTextGeom  = (0, 0, 0, 0, 0)
  , rcTabWidth  = 4
  , rcShowWs    = False
  , rcWordWrap  = False
  , rcHasHBar   = False
  , rcLeft      = 0
  , rcFindKey   = Nothing
  , rcRowsCache = IntMap.empty
  , rcWrapCache = IntMap.empty
  }

-- | Uncached direct render (also serves as the oracle for 'renderEditorCached').
renderEditor :: Editor -> Screen
renderEditor ed = fst (renderEditorCore Nothing ed)

-- | Render with row-level caching across consecutive frames of the plain-text
-- and word-wrapped views. Output is bit-for-bit identical to 'renderEditor';
-- switching to a non-text view or another file drops the previous viewport's
-- cached rows immediately so closed buffers are never retained.
renderEditorCached :: RenderCache -> Editor -> (Screen, RenderCache)
renderEditorCached rc ed = renderEditorCore (Just rc) ed

renderEditorCore :: Maybe RenderCache -> Editor -> (Screen, RenderCache)
renderEditorCore mrc ed = runST $ do
  let lo = computeLayout ed
      rows = loRows lo
      cols = loCols lo
      thName = resolvedTheme ed
      th = themeFor thName
  arr <- newSurf (rows * cols)
  (mWidest, rc') <-
    if searchViewActive ed
      then maybe (pure ()) (\ss -> drawSearch th ss lo arr) (edSearch ed) >> pure (Nothing, emptyRenderCache)
      else case edImage ed of
        Just idoc -> drawImage ed idoc lo arr >> pure (Nothing, emptyRenderCache)
        Nothing | Just dv <- edDirView ed -> drawDirView th ed dv lo arr >> pure (Nothing, emptyRenderCache)
        Nothing   -> case edPager ed of
          Just pg -> drawPager th ed pg lo arr >> pure (Nothing, emptyRenderCache)
          -- a DOCX's page view is a mode of its reflow view: drawn instead
          Nothing | docxPageOn ed, pageStripOn ed ->
                      drawPageStrip ed lo arr >> pure (Nothing, emptyRenderCache)
                  | docxPageOn ed, Just pic <- activePicture ed ->
                      drawImage ed pic lo arr >> drawPdfPageSel ed lo arr >> pure (Nothing, emptyRenderCache)
          Nothing -> case edRtf ed of
            Just rd -> drawRtf th ed rd lo arr >> pure (Nothing, emptyRenderCache)
            Nothing -> case edPdf ed of
              -- the page view is the PDF view's other mode: its picture is
              -- drawn by the image view's code ('activePicture')
              Just _ | pageStripOn ed ->
                drawPageStrip ed lo arr >> pure (Nothing, emptyRenderCache)
              Just _ | pageViewOn ed, Just pic <- activePicture ed ->
                drawImage ed pic lo arr >> drawPdfPageSel ed lo arr >> pure (Nothing, emptyRenderCache)
              Just pd -> drawPdf th ed pd lo arr >> pure (Nothing, emptyRenderCache)
              Nothing -> case edCsv ed of
                Just v  -> drawCsvTable th ed v lo arr >> pure (Nothing, emptyRenderCache)
                Nothing -> case mrc of
                  Nothing -> drawTextArea th ed lo arr >> pure (Nothing, emptyRenderCache)
                  Just rc -> drawTextAreaCached rc thName th ed lo arr
  maybe (pure ()) (\tr -> drawEditToolbar th ed lo tr arr) (loToolRow lo)
  maybe (pure ()) (drawVScroll th arr cols rows) (scrollBarInfo ed)
  maybe (pure ()) (drawHScrollWith th arr cols rows ed lo mWidest) (loHBarRow lo)
  when (isJust (edExplorer ed)) $ drawExplorer th ed lo arr
  when (loPanelH lo > 0) $ drawTermPanel th ed lo arr
  when (edShowMenu ed)   $ drawMenuBar th ed lo arr
  when (edShowStatus ed) $ drawStatus th ed lo arr
  when (edShowHints ed)  $ drawHints th ed lo arr
  when (edFocus ed == FMenu && msOpen (edMenu ed)) $ drawDropdown th ed lo arr
  maybe (pure ()) (\d -> drawDialog th ed lo d arr) (edDialog ed)
  when (edFocus ed == FBrowser) $ drawBrowser th ed arr
  when (edFocus ed == FDefPick) $ maybe (pure ()) (\dp -> drawDefPick th ed dp arr) (edDefPick ed)
  when (edFocus ed == FQuickOpen) $ maybe (pure ()) (\qo -> drawQuickOpen th ed qo arr) (edQuickOpen ed)
  when (edFocus ed == FEdit) $ maybe (pure ()) (\cp -> drawComplete th ed cp arr) (edComplete ed)
  maybe (pure ()) (\cm -> unless (dirPixelCtxMenu ed) (drawCtxMenu th ed cm arr)) (edCtxMenu ed)
  maybe (pure ()) (\ld -> drawLoading th ed lo ld arr) (edLoading ed)
  -- Forced-background themes remap every cell onto their palette (see
  -- 'thRemap'); dark/light skip this entirely. Share the single remapped
  -- blankCell and skip writes when the style is already remapped.
  case thRemap th of
    Nothing -> pure ()
    Just f  -> do
      let !remappedBlank = blankCell { cellStyle = f (cellStyle blankCell) }
      remapRangeInPlace f remappedBlank arr (rows * cols)
  sanitizeGrid arr cols rows
  frozen <- unsafeFreeze arr
  let !scr = Screen cols rows frozen (computeCursor ed lo) (scrollHintFor ed lo)
  rc' `seq` pure (scr, rc')

-- | The last pass over a frame, and the one place two grid invariants are
-- /enforced/ rather than hoped for, because the emitter prints whatever a
-- cell holds:
--
--  * __No control character reaches the terminal.__ The text view spells
--    them out, but a CSV cell, a file name in the explorer or a search term
--    went into cells verbatim, so a file could carry an escape sequence (an
--    OSC 52 clipboard write, a screen clear) straight to the terminal.
--  * __A wide glyph is a head followed by its continuation, or it is not
--    there.__ A clip edge or an overlay (scroll bar, menu, dialog) can cut
--    one in half; the emitter skips a continuation without advancing and
--    prints a lone head two columns wide, so half a glyph shifted the rest of
--    its row, or pushed the last column past the right margin.
--
-- Either half of a split glyph becomes a space in the same style.
sanitizeGrid :: Surf s -> Int -> Int -> ST s ()
sanitizeGrid arr cols rows = forM_ [0 .. rows - 1] $ \r -> row (r * cols) 0
  where
    row !base !c
      | c >= cols = pure ()
      | otherwise = do
          cell <- readArray arr (base + c)
          let ch = cellChar cell
          if | ch == contChar -> blank base c cell >> row base (c + 1)   -- orphan: heads consume theirs
             | ch < '\x200B' ->
                 if isUnsafe ch
                   then writeArray arr (base + c) cell { cellChar = '\xFFFD', cellComb = T.empty } >> row base (c + 1)
                   else row base (c + 1)
             -- A format control the terminal prints nothing for, and does not
             -- advance over: left in a cell of its own it would pull the
             -- rest of the row one column left. The text view gives it a cell
             -- on purpose (it is a character you can put the cursor on, and
             -- an invisible one is worth seeing), so it is shown as a mark.
             | isInvisibleFormat ch ->
                 writeArray arr (base + c) cell { cellChar = '\xFFFD', cellComb = T.empty } >> row base (c + 1)
             | charWidth ch == 2 -> do
                 ok <- if c + 1 < cols
                         then (== contChar) . cellChar <$> readArray arr (base + c + 1)
                         else pure False
                 if ok then row base (c + 2) else blank base c cell >> row base (c + 1)
             | otherwise -> row base (c + 1)
    blank base c cell = writeArray arr (base + c) cell { cellChar = ' ', cellComb = T.empty }
    -- C0 (the continuation sentinel is handled above), DEL and C1
    isUnsafe ch = ch < ' ' || (ch >= '\DEL' && ch < '\xA0')

-- The scroll identity of this frame, when the main content is the plain
-- (non-wrapped) text view — the one path whose vertical scroll moves whole
-- rows uniformly. Overlays (menus, dialogs) may still cover part of the band;
-- 'scrollPlan' verifies content before scrolling, so the hint stays valid.
scrollHintFor :: Editor -> Layout -> Maybe ScrollHint
scrollHintFor ed lo
  | edSearchMode ed || isJust (edImage ed) || isJust (edCsv ed) || isJust (edPdf ed)
      || pageViewOn ed || edWordWrap ed = Nothing
  | loTextHeight lo < 4 = Nothing
  | otherwise = Just ScrollHint
      { shTop    = loTextTop lo
      , shHeight = loTextHeight lo
      , shKey    = fileIndex ed * 7919 + edLeft ed * 131
                     + loTextLeft lo * 17 + loContentLeft lo
      , shPos    = edTop ed
      }

-- Low-level cell writers ----------------------------------------------------

putCell :: Surf s -> Int -> Int -> Int -> Int -> Cell -> ST s ()
putCell arr cols rows r c cell =
  when (r >= 0 && r < rows && c >= 0 && c < cols) $
    writeArray arr (r * cols + c) cell

drawStr :: Surf s -> Int -> Int -> Int -> Int -> Style -> String -> ST s ()
drawStr arr cols rows r c0 st = drawStrL arr cols rows r c0 st Nothing

-- | 'drawStr' with an OSC 8 hyperlink target attached to every cell
-- ('Nothing' is a plain 'drawStr', so callers can pass a computed target).
drawStrL :: Surf s -> Int -> Int -> Int -> Int -> Style -> Maybe Text -> String -> ST s ()
drawStrL arr cols rows r c0 st mlnk = go c0 (-1)
  where
    -- Width-aware, like the text view: a wide glyph takes its cell plus a
    -- continuation (carrying its style and link), or the row it is on ends up
    -- longer than the screen is wide; a combining mark joins the cell of the
    -- glyph before it (@prev@), or a blank one when the string starts with it.
    go _ _ [] = pure ()
    go !c !prev (ch : cs)
      | ch < '\x300' = putCell arr cols rows r c (CellL ch st mlnk) >> go (c + 1) c cs
      | isInvisibleFormat ch = go c prev cs
      | isCombining ch =
          if prev >= 0 then addComb arr cols rows r prev ch >> go c prev cs
          else putCell arr cols rows r c (CellC ' ' st mlnk (T.singleton ch)) >> go (c + 1) c cs
      | otherwise = do
          let cw = max 1 (charWidth ch)
          putCell arr cols rows r c (CellL ch st mlnk)
          when (cw == 2) $ putCell arr cols rows r (c + 1) (CellL contChar st mlnk)
          go (c + cw) c cs

-- | Draw individually styled characters into exactly @w@ cells from column
-- @c0@: clipped at the last whole glyph that fits and padded with @padSty@.
-- The lists the pickers and the search results build have a style per
-- /character/, which is not a cell index once a glyph is wide; writing them
-- one cell apiece left every CJK character without its continuation cell.
drawStyledW :: Surf s -> Int -> Int -> Int -> Int -> Int -> Style -> [(Char, Style)] -> ST s ()
drawStyledW arr cols rows r c0 w padSty = go 0 (-1)
  where
    go !d _ [] = forM_ [d .. w - 1] $ \k -> putCell arr cols rows r (c0 + k) (Cell ' ' padSty)
    go !d !prev ((ch, st) : cs)
      | ch < '\x300' = if d + 1 > w then go d prev []
                       else putCell arr cols rows r (c0 + d) (Cell ch st) >> go (d + 1) d cs
      | isInvisibleFormat ch = go d prev cs
      | isCombining ch, prev >= 0 = addComb arr cols rows r (c0 + prev) ch >> go d prev cs
      | otherwise = do
          let lone = isCombining ch
              a = if lone then 1 else max 1 (charWidth ch)
          if d + a > w then go d prev [] else do
            putCell arr cols rows r (c0 + d) (if lone then CellC ' ' st Nothing (T.singleton ch) else Cell ch st)
            when (a == 2) $ putCell arr cols rows r (c0 + d + 1) (Cell contChar st)
            go (d + a) d cs

-- | The most combining marks one cell carries; past that they are dropped,
-- which bounds what a line of stacked diacritics can make a frame emit.
maxComb :: Int
maxComb = 8

-- Add a combining mark to the glyph already drawn at a cell.
addComb :: Surf s -> Int -> Int -> Int -> Int -> Char -> ST s ()
addComb arr cols rows r c m =
  when (r >= 0 && r < rows && c >= 0 && c < cols) $ do
    cell <- readArray arr (r * cols + c)
    when (T.length (cellComb cell) < maxComb) $
      writeArray arr (r * cols + c) cell { cellComb = T.snoc (cellComb cell) m }

-- Like 'drawStr' but underlines the character at index @ui@ (the menu
-- mnemonic). A negative @ui@ underlines nothing.
drawStrU :: Surf s -> Int -> Int -> Int -> Int -> Style -> Int -> String -> ST s ()
drawStrU arr cols rows r c0 st ui = go c0 (-1) (0 :: Int)
  where
    go _ _ _ [] = pure ()
    go !c !prev !k (ch : cs)
      | ch >= '\x300', isInvisibleFormat ch = go c prev (k + 1) cs
      | ch >= '\x300', isCombining ch, prev >= 0 = addComb arr cols rows r prev ch >> go c prev (k + 1) cs
      | otherwise = do
          let st' = if k == ui then st { styleAttr = styleAttr st .|. attrUnderline } else st
              lone = ch >= '\x300' && isCombining ch
              cw = if ch < '\x300' || lone then 1 else max 1 (charWidth ch)
          putCell arr cols rows r c (if lone then CellC ' ' st' Nothing (T.singleton ch) else Cell ch st')
          when (cw == 2) $ putCell arr cols rows r (c + 1) (Cell contChar st')
          go (c + cw) c (k + 1) cs

-- | 'drawStr' but clip characters that would land at a screen column below
-- @minC@ (used by the CSV table, whose column region is shifted left by
-- 'csvXOff' so the leftmost column is drawn partially). Wide-glyph aware:
-- a 2-cell character writes the base cell plus a 'contChar' continuation
-- into the next grid position so the diff renderer's contChar-skip keeps
-- the grid and the terminal cursor in step; the caller must have already
-- trimmed the string to the column's display width (see 'takeCellsPad'),
-- since this function will otherwise happily walk past @c0 + w@. Truly
-- invisible formatting controls (ZWSP, BOM, LTR/RTL marks) are dropped
-- from the emitted stream — terminals render nothing for them and the
-- cursor does not advance, so leaving them in would desync the grid.
drawStrClipL :: Surf s -> Int -> Int -> Int -> Int -> Int -> Style -> String -> ST s ()
drawStrClipL arr cols rows r c0 minC st = go c0 (-1)
  where
    go _ _ [] = pure ()
    go !c !prev (ch:cs)
      | ch < '\x300' = when (c >= minC) (putCell arr cols rows r c (Cell ch st)) >> go (c + 1) c cs
      | isInvisibleFormat ch = go c prev cs
      -- A combining mark joins the glyph before it, when that was drawn.
      | isCombining ch, prev >= 0 =
          when (prev >= minC) (addComb arr cols rows r prev ch) >> go c prev cs
      | isCombining ch = do
          when (c >= minC) $ putCell arr cols rows r c (CellC ' ' st Nothing (T.singleton ch))
          go (c + 1) c cs
      | otherwise = do
          let cw = max 1 (charWidth ch)
          when (c >= minC) $ do
            putCell arr cols rows r c (Cell ch st)
            when (cw == 2) $ putCell arr cols rows r (c + 1) (Cell contChar st)
          go (c + cw) c cs

-- | Trim @s@ to at most @w@ display cells, then pad with trailing spaces to
-- exactly @w@ cells. A 2-cell glyph that would straddle the boundary is
-- dropped (leaving a space in the last cell) so callers can rely on the
-- returned string's cells-consumed count being exactly @w@. Truly invisible
-- formatting controls consume no cells but are kept in the string, since
-- 'drawStrClipL' drops them at emit time (skipping them here would
-- silently mutate the cell contents relative to the buffer).
takeCellsPad :: Int -> String -> String
takeCellsPad = fitCells

fillRow :: Surf s -> Int -> Int -> Int -> Style -> ST s ()
fillRow arr cols rows r st =
  forM_ [0 .. cols - 1] $ \c -> putCell arr cols rows r c (Cell ' ' st)

-- The right-edge vertical scrollbar: a track with a proportional thumb.
drawVScroll :: Theme -> Surf s -> Int -> Int -> (Int, Int, Int, Int, Int) -> ST s ()
drawVScroll th arr cols rows (x, top, h, total, win) = do
  let (tt, tl) = scrollThumb h total win
  forM_ [0 .. h - 1] $ \i ->
    putCell arr cols rows (top + i) x
      (Cell (if i >= tt && i < tt + tl then '\x2588' else '\x2502') (thScrollbar th))

-- The bottom horizontal scrollbar: a track spanning the scrollable region with
-- a proportional thumb overlaid when the content actually overflows. The
-- sidebar/gutter cells to the left of the region are blanked with the default
-- background so the row reads as chrome, not document content.
drawHScrollWith :: Theme -> Surf s -> Int -> Int -> Editor -> Layout -> Maybe Int -> Int -> ST s ()
drawHScrollWith th arr cols rows ed lo mWidest r = do
  let x0 = case edCsv ed of
             -- CSV pins the row-number gutter, so the track spans only the
             -- scrollable column region (see 'hScrollBarInfo').
             Just v  -> loContentLeft lo + csvGutterWidthFor v
             Nothing -> loTextLeft lo
  -- Sidebar + gutter portion: blank on the default background.
  forM_ [0 .. x0 - 1] $ \c -> putCell arr cols rows r c (Cell ' ' (thText th))
  -- Track from the region's left edge to the last column (a matching '─'
  -- keeps it visually coherent with the vertical bar's track, when one is
  -- shown in that same rightmost column). The thumb's actual range comes
  -- from 'hScrollBarInfo', which stops one column short of the corner when
  -- the vertical bar is enabled, or uses the full width when it is not.
  forM_ [x0 .. cols - 1] $ \c -> putCell arr cols rows r c (Cell '\x2500' (thScrollbar th))
  -- Thumb overlay when content overflows (track width plays the vertical bar's
  -- track height in 'scrollThumb'). When 'drawTextAreaCached' already tracked
  -- the widest visible line, reuse it instead of re-folding every visible line.
  let info = case mWidest of
        Just widest | isNothing (edCsv ed) -> hScrollBarInfoFor ed lo widest
        _                                  -> hScrollBarInfo ed
  case info of
    Just (_, tx0, trackWidth, totalWidth, offset) ->
      let (tt, tl) = scrollThumb trackWidth totalWidth offset
      in forM_ [0 .. tl - 1] $ \i ->
           putCell arr cols rows r (tx0 + tt + i) (Cell '\x2588' (thScrollbar th))
    Nothing -> pure ()

fillRect :: Surf s -> Int -> Int -> Int -> Int -> Int -> Int -> Style -> ST s ()
fillRect arr cols rows r0 c0 h w st =
  forM_ [r0 .. r0 + h - 1] $ \r ->
    forM_ [c0 .. c0 + w - 1] $ \c -> putCell arr cols rows r c (Cell ' ' st)

------------------------------------------------------------------------------
-- Text area

-- | Copy a pre-built row slice covering @[cl .. cl + sliceW - 1]@ straight
-- into @arr@ at screen row @sr@. Bounds are validated once outside the loop.
copyRowSlice :: Surf s -> Int -> Int -> Int -> Int -> Array Int Cell -> ST s ()
copyRowSlice arr !cols !rows !sr !cl src =
  when (sr >= 0 && sr < rows && cl >= 0 && cl < cols) $ do
    let !(loB, hiB) = bounds src
        !n = if loB == 0 && hiB >= 0 then min (hiB + 1) (cols - cl) else 0
        !dstBase = sr * cols + cl
    go dstBase n 0
  where
    go !base !n !k
      | k >= n    = pure ()
      | otherwise = do
          let !cell = unsafeAt src k
          unsafeWrite arr (base + k) cell
          go base n (k + 1)

-- | Write pure ASCII digits (e.g. a gutter line number) into a 0-based row
-- slice of length @sliceW@.
drawAsciiIntoRow :: STArray s Int Cell -> Int -> Int -> Style -> String -> ST s ()
drawAsciiIntoRow rowArr !sliceW !c0 !st = go c0
  where
    go _  [] = pure ()
    go !c (ch : cs)
      | c >= sliceW = pure ()
      | c < 0       = go (c + 1) cs
      | otherwise   = writeArray rowArr c (Cell ch st) >> go (c + 1) cs

-- | Uncached direct-write text area renderer.
drawTextArea :: Theme -> Editor -> Layout -> Surf s -> ST s ()
drawTextArea th ed lo arr
  | edWordWrap ed = drawTextAreaWrapped th ed lo arr
  | otherwise = do
      let cols = loCols lo
          rows = loRows lo
          buf = edBuffer ed
          n = lineCount buf
          sel = getSelection ed
          tabw = tabWidthOf ed
          showWS = edShowWhitespace ed
          gut = loGutter lo
          cl = loContentLeft lo
          tl = loTextLeft lo
          tw = loTextWidth lo
          left = edLeft ed
          mhl = visibleHighlightCache ed (loTextHeight lo)
          dmap = visibleDiags ed (loTextHeight lo)
          noDiags = Map.null dmap
          brs = bracketPair ed
          noBrs = null brs
          noFind = isNothing (liveFindTerm ed)
          dEnd = left + max 0 (min tw (cols - tl))
      forM_ [0 .. loTextHeight lo - 1] $ \row -> do
        let bl = edTop ed + row
            sr = loTextTop lo + row
        when (bl < n && sr >= 0 && sr < rows) $ do
          let diagsOnLine = if noDiags then [] else Map.findWithDefault [] bl dmap
          -- gutter / line number
          when (gut > 0) $ do
            let numStr = show (bl + 1)
                pad = gut - 1 - length numStr
                gstyle = gutterStyleFor th ed diagsOnLine bl
            drawStr arr cols rows sr (cl + max 0 pad) gstyle numStr
          -- line content: expand directly into arr for [left .. dEnd)
          when (tl >= 0 && tl < cols && dEnd > left) $ do
            let line = getLine' bl buf
                msel = lineSelInterval sel bl (T.length line)
                (selRange, selEOL) = case msel of
                                       Just (s, e, eol) -> (Just (s, e), eol)
                                       Nothing          -> (Nothing, False)
                toks = tokRunsFor mhl bl
                baseSty = if null toks then BsConst (thText th) else BsRuns th toks
                (startCol, startDisp) = windowStart tabw left line
                findOv = if noFind then [] else [ (s, e, thFindMatch th) | (s, e) <- liveMatchSpans ed line ]
                brOv   = if noBrs  then [] else [ (bc, bc + 1, thBracket th) | Pos brl bc <- brs, brl == bl ]
                overlays = findOv ++ brOv
                diagOver = if null diagsOnLine then [] else diagOverFor th diagsOnLine line
                links = urlLinksIn startCol (startCol + tw + 8) line
                subLine = if startCol == 0 then line else T.drop startCol line
            expandLineCellsInto arr (sr * cols + tl) left dEnd
              tabw showWS baseSty (thSelection th) (thWhitespace th)
              selRange selEOL overlays diagOver links startCol startDisp subLine

-- | Cached text area renderer (handles both non-wrapped and word-wrapped
-- modes). Returns @(mWidest, nextRenderCache)@ where @mWidest@ is the widest
-- visible display width when in non-wrapped mode with a horizontal scrollbar.
drawTextAreaCached
  :: RenderCache -> ThemeName -> Theme -> Editor -> Layout -> Surf s
  -> ST s (Maybe Int, RenderCache)
drawTextAreaCached rc thName th ed lo arr = do
  let docId  = edDocId ed
      cols   = loCols lo
      rows   = loRows lo
      lang   = langForPath (edPath ed)
      geom   = (loTextTop lo, loContentLeft lo, loTextLeft lo, loTextWidth lo, loGutter lo)
      tabw   = tabWidthOf ed
      showWS = edShowWhitespace ed
      wrap   = edWordWrap ed
      hasHB  = isJust (loHBarRow lo)
      left   = if wrap then 0 else edLeft ed
      fKey   = liveFindTerm ed
      valid  = rcDocId rc == docId
            && rcCols rc == cols
            && rcRows rc == rows
            && rcTheme rc == thName
            && rcLang rc == lang
            && rcTextGeom rc == geom
            && rcTabWidth rc == tabw
            && rcShowWs rc == showWS
            && rcWordWrap rc == wrap
            && rcHasHBar rc == hasHB
            && rcLeft rc == left
            && rcFindKey rc == fKey
      baseRc = RenderCache
        { rcDocId     = docId
        , rcCols      = cols
        , rcRows      = rows
        , rcTheme     = thName
        , rcLang      = lang
        , rcTextGeom  = geom
        , rcTabWidth  = tabw
        , rcShowWs    = showWS
        , rcWordWrap  = wrap
        , rcHasHBar   = hasHB
        , rcLeft      = left
        , rcFindKey   = fKey
        , rcRowsCache = IntMap.empty
        , rcWrapCache = IntMap.empty
        }
  if wrap
    then do
      let prevWrap = if valid then rcWrapCache rc else IntMap.empty
      nextWrap <- drawTextAreaWrappedCached prevWrap th ed lo arr
      let !rc' = baseRc { rcWrapCache = nextWrap }
      pure (Nothing, rc')
    else do
      let prevRows = if valid then rcRowsCache rc else IntMap.empty
      (widest, nextRows) <- drawTextAreaPlainCached prevRows hasHB th ed lo arr
      let !rc' = baseRc { rcRowsCache = nextRows }
      pure (if hasHB then Just widest else Nothing, rc')

drawTextAreaPlainCached
  :: IntMap.IntMap CachedRow -> Bool -> Theme -> Editor -> Layout -> Surf s
  -> ST s (Int, IntMap.IntMap CachedRow)
drawTextAreaPlainCached prevRows hasHB th ed lo arr = do
  let cols    = loCols lo
      rows    = loRows lo
      buf     = edBuffer ed
      n       = lineCount buf
      sel     = getSelection ed
      tabw    = tabWidthOf ed
      showWS  = edShowWhitespace ed
      gut     = loGutter lo
      cl      = loContentLeft lo
      tl      = loTextLeft lo
      tw      = loTextWidth lo
      left    = edLeft ed
      th'     = loTextHeight lo
      curLine = posLine (edCursor ed)
      mhl     = visibleHighlightCache ed th'
      dmap    = visibleDiags ed th'
      noDiags = Map.null dmap
      brs     = bracketPair ed
      noBrs   = null brs
      noFind  = isNothing (liveFindTerm ed)
      sliceW  = max 0 (min cols (tl + tw) - cl)
      textOff = tl - cl
      dEnd    = left + max 0 (sliceW - textOff)
      go !row !widest !acc
        | row >= th' = pure (widest, acc)
        | otherwise  = do
            let !bl = edTop ed + row
                !sr = loTextTop lo + row
            if bl >= n
              then pure (widest, acc)
              else do
                let line        = getLine' bl buf
                    toks        = tokRunsFor mhl bl
                    isCur       = bl == curLine
                    msel        = lineSelInterval sel bl (T.length line)
                    brsOnLine   = if noBrs then [] else [ bc | Pos brl bc <- brs, brl == bl ]
                    diagsOnLine = if noDiags then [] else Map.findWithDefault [] bl dmap
                cr <- case IntMap.lookup bl prevRows of
                  Just old
                    | crCurLine old == isCur
                    , crSel old == msel
                    , crBrackets old == brsOnLine
                    , crDiags old == diagsOnLine
                    , sameText (crLine old) line
                    , sameToks (crToks old) toks ->
                        -- If the match went through (==) rather than ptrEq (e.g.
                        -- Revert/reload into a fresh buffer), re-anchor crLine/crToks
                        -- to the current buffer so the old decoded file can be GC'd.
                        if ptrEq (crLine old) line && ptrEq (crToks old) toks
                          then pure old
                          else let !cr' = old { crLine = line, crToks = toks } in pure cr'
                  _ -> do
                    rowArr <- newArray (0, max 0 (sliceW - 1)) blankCell
                    when (sliceW > 0) $ do
                      when (gut > 0) $ do
                        let numStr = show (bl + 1)
                            pad    = gut - 1 - length numStr
                            gstyle = gutterStyleFor th ed diagsOnLine bl
                        drawAsciiIntoRow rowArr sliceW (max 0 pad) gstyle numStr
                      when (textOff >= 0 && dEnd > left) $ do
                        let (selRange, selEOL) = case msel of
                              Just (s, e, eol) -> (Just (s, e), eol)
                              Nothing          -> (Nothing, False)
                            baseSty = if null toks then BsConst (thText th) else BsRuns th toks
                            (startCol, startDisp) = windowStart tabw left line
                            findOv = if noFind then [] else [ (s, e, thFindMatch th) | (s, e) <- liveMatchSpans ed line ]
                            brOv   = if null brsOnLine then [] else [ (bc, bc + 1, thBracket th) | bc <- brsOnLine ]
                            overlays = findOv ++ brOv
                            diagOver = if null diagsOnLine then [] else diagOverFor th diagsOnLine line
                            links = urlLinksIn startCol (startCol + tw + 8) line
                            subLine = if startCol == 0 then line else T.drop startCol line
                        expandLineCellsInto rowArr textOff left dEnd
                          tabw showWS baseSty (thSelection th) (thWhitespace th)
                          selRange selEOL overlays diagOver links startCol startDisp subLine
                    case thRemap th of
                      Nothing -> pure ()
                      Just f  -> do
                        let !remappedBlank = blankCell { cellStyle = f (cellStyle blankCell) }
                        remapRangeInPlace f remappedBlank rowArr sliceW
                    frozenRow <- unsafeFreeze rowArr
                    let !lw = if hasHB then lineDispWidth tabw line else 0
                    pure CachedRow
                      { crLine      = line
                      , crToks      = toks
                      , crCurLine   = isCur
                      , crSel       = msel
                      , crBrackets  = brsOnLine
                      , crDiags     = diagsOnLine
                      , crLineWidth = lw
                      , crCells     = frozenRow
                      }
                when (sliceW > 0) $ copyRowSlice arr cols rows sr cl (crCells cr)
                let !widest' = if hasHB then max widest (crLineWidth cr) else widest
                    !acc'    = IntMap.insert bl cr acc
                go (row + 1) widest' acc'
  go 0 0 IntMap.empty

-- | The paged read-only view of a file too large to load.
--
-- Structurally simpler than 'drawTextArea': there is no selection, no cursor
-- column, no word wrap and no diagnostics — only a window of lines that the
-- driver has read from disk, drawn with the same gutter and horizontal scroll.
-- A line that is not in the loaded window yet renders as a dim placeholder
-- rather than blank, so scrolling never looks like data loss.
--
-- Syntax highlighting deliberately lexes each visible line from 'initialState':
-- the state before it would require reading from the top of a multi-gigabyte
-- file. A construct opened earlier (a block comment, a triple-quoted string) is
-- therefore not carried in — the honest trade for a view that costs O(screen).
drawPager :: Theme -> Editor -> PagerDoc -> Layout -> Surf s -> ST s ()
drawPager th ed pg lo arr = do
  let cols = loCols lo; rows = loRows lo
      gut  = loGutter lo
      cl   = loContentLeft lo
      tw   = loTextWidth lo
      tabw = tabWidthOf ed
      left = pgLeft pg
      mlang = langForPath (edPath ed)
  forM_ [0 .. loTextHeight lo - 1] $ \row -> do
    let bl = pgTop pg + row
        sr = loTextTop lo + row
    when (bl < pgLineCount pg) $ do
      when (gut > 0) $ do
        let numStr = show (bl + 1)
            pad = gut - 1 - length numStr
            gstyle = if bl == pgCursor pg then thGutterCur th else thGutter th
        drawStr arr cols rows sr (cl + max 0 pad) gstyle numStr
      case Pg.pagerLine pg bl of
        Nothing ->
          drawStr arr cols rows sr (loTextLeft lo) (thGutter th) "\x2026"
        Just line -> do
          let toks = case mlang of
                       Just lang | T.length line <= maxHlLine ->
                         fst (lexLineRuns lang initialState line)
                       _ -> []
              -- The cursor line is reverse-highlighted: with no editable
              -- cursor to place, the line itself is the position indicator.
              baseSty
                | (a,b) <- Pg.pagerRange pg, bl >= a && bl <= b = BsConst (thSelection th)
                | null toks         = BsConst (thText th)
                | otherwise         = BsRuns th toks
              (startCol, startDisp) = windowStart tabw left line
              tl = loTextLeft lo
              dEnd = left + max 0 (min tw (cols - tl))
              subLine = if startCol == 0 then line else T.drop startCol line
          when (sr >= 0 && sr < rows && tl >= 0 && tl < cols && dEnd > left) $
            expandLineCellsInto arr (sr * cols + tl) left dEnd
              tabw (edShowWhitespace ed) baseSty (thSelection th) (thWhitespace th)
              Nothing False [] [] (urlLinksIn startCol (startCol + tw + 8) line)
              startCol startDisp subLine

-- | The folder view (plan 0047): the header bar (breadcrumbs, search field,
-- zoom buttons), a line of counts or search progress, and the grid of tiles.
-- Each tile's picture box is blank while pixels cover it ('dirOverlayActive':
-- the driver places the icon or thumbnail there) and otherwise holds the
-- kind's one-cell glyph on a block of its colour; the label is always cells.
drawDirView :: Theme -> Editor -> DirView -> Layout -> Surf s -> ST s ()
drawDirView th ed dv lo arr = do
  let cols = loCols lo; rows = loRows lo
      top = loTextTop lo; left = loTextLeft lo; w = loTextWidth lo
      hd = DV.headerGeom left w
      g = dirGrid ed dv
      tilePixFor = dirTilePixels ed
      bar = thMenuBar th
      dim = (thGutter th)
      crumbs = DV.crumbsFor (edHomeDir ed) (dvPath dv) (hdCrumbW hd)
      searchFocus = maybe False dsFocus (dvSearch dv)
      editing = fmap (iePath . fst) (activeInline ed)
  -- Header bar.
  fillRect arr cols rows top left 1 w bar
  -- Back and Forward (plan 0050, section 3): dim when there is nowhere to go.
  when (hdNavW hd > 0) $ do
    let navSty on = if on then bar { styleAttr = attrBold } else bar { styleAttr = attrDim }
    drawStr arr cols rows top (hdNavCol hd) (navSty (navCanBack ed)) "[\x2039]"
    drawStr arr cols rows top (hdNavCol hd + 3) (navSty (navCanFwd ed)) "[\x203a]"
  case dvPathField dv of
    -- the typed path in place of the crumbs
    Just pf -> do
      let fsty = thFieldFocus th
          fw = hdCrumbW hd + 1
          txt = DN.pfText pf
          cur = sfCur (pfField pf)
          (off, _) = inputWindow fw cur txt
      fillRect arr cols rows top (hdCrumbCol hd) 1 fw fsty
      drawStr arr cols rows top (hdCrumbCol hd) fsty (takeCells fw (drop off txt))
    Nothing -> do
      let lastC = length crumbs - 1
          dropCrumb = dirDropCrumb ed
          -- the separator whose list is open is drawn pressed
          openSep = case edCtxMenu ed of
            Just cm | Just cd <- cxDrop cm -> Just (cdSep cd)
            _ -> Nothing
      forM_ (zip [0 ..] crumbs) $ \(k, c) -> do
        let col = hdCrumbCol hd + crCol c
            sty | dropCrumb == Just k = thFindMatch th     -- a drag's drop target (plan 0050)
                | k == lastC = bar { styleAttr = attrBold }
                | otherwise = bar
        drawStr arr cols rows top col sty (T.unpack (crLabel c))
      forM_ (DV.crumbSeps crumbs) $ \(k, sc, sw) -> do
        let ssty = if openSep == Just k then thMenuSel th else bar { styleAttr = attrDim }
        drawStr arr cols rows top (hdCrumbCol hd + sc) ssty (take sw " \x203a ")
  when (hdSearchW hd > 0) $ do
    let fsty = if searchFocus then thFieldFocus th else thField th
        sw = hdSearchW hd
        q = T.unpack (DV.dvQuery dv)
        shown | null q && not searchFocus = "/ Search\x2026"
              | otherwise = "/ " ++ q
        (_, body) = (0 :: Int, if strCells shown > sw - 1 then lastCellsOf (sw - 1) shown else shown)
    fillRect arr cols rows top (hdSearchCol hd) 1 sw fsty
    drawStr arr cols rows top (hdSearchCol hd) (if null q && not searchFocus then fsty { styleAttr = attrDim } else fsty) (takeCells (sw - 1) body)
  -- (zoom is the grid's: dim over the details list)
  when (hdZoomW hd > 0) $
    drawStr arr cols rows top (hdZoomCol hd) (if DV.dvDetails dv then bar { styleAttr = attrDim } else bar) "[-][+]"
  -- Counts / search progress.
  let info | isJust (dvSearch dv) = T.unpack (DV.searchHint dv)
           | not (dvLoaded dv) = "Reading\x2026"
           | otherwise =
               let es = [ e | e <- foldr (:) [] (DV.dvShown dv), not (deParent e), not (DV.dvIsPhantom e dv) ]
                   nd = length (filter deIsDir es); nf = length es - nd
                   plural n s = show n ++ " " ++ s ++ (if n == 1 then "" else "s")
               in plural nd "folder" ++ ", " ++ plural nf "file"
                    ++ (if dvTruncated dv then "  (only the first " ++ show DV.maxDirEntries ++ " shown)" else "")
                    ++ (if dvShowHidden dv then "  \x00b7 hidden files shown" else "")
  let info' = case dvPathField dv of
        Just pf | not (T.null (pfNote pf)) -> T.unpack (pfNote pf)
                | otherwise -> "Tab completes \x00b7 Enter goes there \x00b7 Esc cancels"
        Nothing -> case (activeInline ed, activeTypeAhead ed) of
          -- a refused name says why where the eye is (plan 0050, section 5)
          (Just (ie, _), _) | not (T.null (ieNote ie)) -> T.unpack (ieNote ie)
          -- what type-ahead has gathered, until it lapses
          (_, Just ta) -> "Go to: " ++ T.unpack (taText ta)
                          ++ (if taMatched ta then "" else "  (no name starts with that)")
          _ -> info
  fillRect arr cols rows (top + 1) left 1 w (thText th)
  drawStr arr cols rows (top + 1) (left + 1) dim (takeCells (max 0 (w - 2)) info')
  -- The details list (plan 0050, section 4b), or the tiles.
  when (DV.grDetails g) $ drawDirDetails th ed dv g arr cols rows
  unless (DV.grDetails g) $ forM_ (DV.visibleTiles g dv) $ \(i, e, box@(r, c, tw, tileH)) -> do
    -- selected, a drag's drop target, cut (dimmed): 'dirTileLook', which the
    -- pictures follow too (plan 0050)
    let look = dirTileLook ed dv i e
        sel = tlSel look
        tilePix = tilePixFor box
        tsty | tlDrop look = thFindMatch th
             | sel = thSelection th
             | otherwise = thText th
        (ir, ic, iw, ih) = DV.iconRect g box
    when (sel || tlDrop look) $ fillRect arr cols rows r c tileH tw tsty
    unless tilePix $ do
      let (ch, (cr, cg, cb)) = iconCellGlyph (deKind e)
          -- a cut tile's block takes the theme's dim colour (the gutter's)
          blockCol = if tlCut look then styleFg dim else ColorRGB cr cg cb
          bw = max 1 (min iw (iw * 2 `div` 3)); bh = max 1 (min ih (ih * 2 `div` 3))
          br = ir + (ih - bh) `div` 2; bc = ic + (iw - bw) `div` 2
          blockSty = Style Black blockCol attrNone
      fillRect arr cols rows br bc bh bw blockSty
      putCell arr cols rows (br + bh `div` 2) (bc + bw `div` 2) (Cell ch (Style BrightWhite blockCol attrBold))
    let lw = max 1 (tw - 2)
        (l1, l2) = DV.labelLines strCells lw dv e
        nameSty0 = if deIsDir e then tsty { styleAttr = attrBold } else tsty
        nameSty | not (tlCut look) = nameSty0
                | sel || tlDrop look = nameSty0 { styleAttr = attrDim }
                | otherwise = dim
        l2Sty = if DV.dvSearching dv && not sel then dim else nameSty
        centre s = c + 1 + (lw - strCells s) `div` 2
        lr = ir + ih
    -- set in CMeDit Fine by the driver instead ('dirPixelLabel'), unless this
    -- tile is occluded by a cell-mode menu ('dirTilePixels')
    unless ((tilePix && dirPixelLabel ed dv e) || editing == Just (dePath e)) $ do
      drawStr arr cols rows lr (centre l1) nameSty l1
      unless (null l2) $ drawStr arr cols rows (lr + 1) (centre l2) l2Sty l2
    -- its git badge in cells, when its picture is cells too: a coloured
    -- letter (a dot for changes inside a folder) in the tile's right margin
    -- on the label row (plan 0050, section 5)
    case gitBadgeOf ed dv e of
      Just b | not tilePix, gbKind b /= GkIgnored, tw >= 3 ->
        putCell arr cols rows lr (c + tw - 1)
          (Cell (if gbInside b then '\x25cf' else badgeLetter (gbKind b))
                (Style (gitBadgeColor th (gbKind b)) (styleBg tsty) attrBold))
      _ -> pure ()
  -- A name edited in place (plan 0050, section 5): a field over its tile's
  -- label rows, scrolled in cells so the caret stays in it, the selection
  -- highlighted; the label's picture is not placed meanwhile
  -- ('dirPixelLabel').
  case (activeInline ed, inlineFieldRect ed) of
    (Just (ie, _), Just (fr, fc, fw)) -> do
      let f = ieField ie
          txt = T.unpack (IE.iefText f)
          (off, _) = inputWindow fw (IE.iefCur f) txt
          (sa, sb) = IE.ieSelection f
          fsty = thFieldFocus th
          ssty = thMenuSel th
          cells = takeCells fw (drop off txt)
          styled = [ (ch, if k >= sa && k < sb then ssty else fsty) | (k, ch) <- zip [off ..] cells ]
      fillRect arr cols rows fr fc 1 fw fsty
      drawStyledW arr cols rows fr fc fw fsty styled
    _ -> pure ()
  when (dvLoaded dv && DV.dvShownCount dv == 0) $
    drawStr arr cols rows (DV.grTop g + 1) (left + 2) dim
      (if DV.dvSearching dv then "No files match" else "This folder is empty")
  -- The path field's candidate list, over the tiles (which fall back to
  -- cells under it: 'dirOccluders').
  case dvPathField dv of
    Just pf | not (null (pfCands pf)) -> do
      let (cr, cc, cw, chh) = pathCandGeom ed dv pf
          cands = pfCands pf
      forM_ [0 .. chh - 1] $ \i -> do
        let k = pfCandTop pf + i
        case drop k cands of
          ((n, isD) : _) -> do
            let sty = if k == pfCandSel pf then thMenuSel th else thMenuItem th
                lbl = n ++ [ pathSeparator | isD ]
            fillRect arr cols rows (cr + i) cc 1 cw sty
            drawStr arr cols rows (cr + i) (cc + 1) (if isD then sty { styleAttr = attrBold } else sty)
              (DV.ellipsizeEndBy strCells (max 1 (cw - 2)) lbl)
          [] -> pure ()
    _ -> pure ()
  -- Quick Look's panel over the grid (plan 0050, section 4a).
  case activeQuickLook ed of
    Just (ql, _) -> drawQuickLook th ed dv ql arr cols rows
    Nothing -> pure ()

-- | Quick Look (plan 0050, section 4a): a title bar (name, size, date, the
-- kind's facts, a close button), the body, a footer (position, keys). A
-- picture's cells are left blank while the driver draws it
-- ('quickLookPixels'); otherwise they say what it is. Text previews are
-- cells, highlighted with the theme's token colours.
drawQuickLook :: Theme -> Editor -> DirView -> QL.QuickLook -> Surf s -> Int -> Int -> ST s ()
drawQuickLook th ed dv ql arr cols rows = do
  let g = quickLookGeom ed
      QL.QLGeom pr pc pw ph (br, bc, bw, bh) = g
      bar = thMenuBar th
      dim = thGutter th
      txt = thText th
      e = QL.qlEntry ql
      want = quickLookWant ed
      shown = quickLookShown ed
      kind = maybe (QL.qlKindFor (dePath e) (deIsDir e) (deKind e)) QL.qwKind want
      (name, facts) = QL.qlHeader e kind shown
      px = DV.grCellPx (dirGrid ed dv)
      tabw = max 1 (tabWidthOf ed)
      centreAt r s = let s' = takeCells bw s
                     in drawStr arr cols rows r (bc + max 0 ((bw - strCells s') `div` 2)) dim s'
  when (pw > 0 && ph > 0) $ do
    fillRect arr cols rows pr pc ph pw txt
    -- title bar
    fillRect arr cols rows pr pc 1 pw bar
    let room = max 0 (pw - 6)
        nm = takeCells room (T.unpack name)
        rest = takeCells (max 0 (room - strCells nm - 3)) (T.unpack facts)
    drawStr arr cols rows pr (pc + 1) bar { styleAttr = attrBold } nm
    unless (null rest) $
      drawStr arr cols rows pr (pc + 1 + strCells nm) bar { styleAttr = attrDim } ("  " ++ rest)
    when (pw >= 8) $ drawStr arr cols rows pr (QL.qlCloseCol g) bar "[\x00d7]"
    -- footer
    when (ph >= 2) $ do
      let fr = pr + ph - 1
          (posT, keysT) = QL.qlFooter (DV.dvDetails dv) (dvSel dv) (DV.dvShownCount dv) kind (QL.qlPagesKnown ql) (QL.qlPage ql)
          posS = takeCells (max 0 (pw - 2)) (T.unpack posT)
          keysS = takeCells (max 0 (pw - strCells posS - 5)) (T.unpack keysT)
      fillRect arr cols rows fr pc 1 pw bar
      drawStr arr cols rows fr (pc + 1) bar posS
      drawStr arr cols rows fr (pc + pw - 1 - strCells keysS) bar { styleAttr = attrDim } keysS
    -- body
    when (bw > 0 && bh > 0) $ case shown of
      Nothing -> centreAt (br + bh `div` 2) "Loading\x2026"
      Just r -> case QL.qrBody r of
        QL.QBError msg -> do
          let ls = QL.wrapPreview (max 1 (bw - 4)) (max 1 bh) [msg]
              top = br + max 0 ((bh - length ls) `div` 2)
          forM_ (zip [0 ..] ls) $ \(k, l) -> centreAt (top + k) (T.unpack l)
        QL.QBPicture w h
          | isJust (quickLookPixels ed) -> pure ()
          | otherwise -> do
              let (rr, _, _, rh) = QL.qlPicRect g px (w, h)
              centreAt (rr + rh `div` 2) ("[picture " ++ show w ++ " \x00d7 " ++ show h ++ "]")
        QL.QBCard w h ls -> do
          let ((ir, ic, iw, ih), placed) = QL.qlCardLayout g px (w, h) ls
          when (iw > 0 && ih > 0 && isNothing (quickLookPixels ed)) $ do
            let (ch, (cr, cg, cb)) = iconCellGlyph (deKind e)
                blockSty = Style Black (ColorRGB cr cg cb) attrNone
            fillRect arr cols rows ir ic ih iw blockSty
            putCell arr cols rows (ir + ih `div` 2) (ic + iw `div` 2) (Cell ch (Style BrightWhite (ColorRGB cr cg cb) attrBold))
          forM_ (zip [0 :: Int ..] placed) $ \(k, (rr, cc, t)) ->
            drawStr arr cols rows rr cc (if k == 0 then txt { styleAttr = attrBold } else txt) (T.unpack t)
        QL.QBText ls ->
          forM_ (zip [0 .. bh - 1] ls) $ \(k, QL.QLLine t runs) ->
            drawStyledW arr cols rows (br + k) bc bw txt (qlStyled tabw (thTokens th) txt runs t)

-- | A preview line's characters with their styles: token runs (counted in
-- characters) mapped through the theme, tabs expanded to the tab width.
qlStyled :: Int -> (Tok -> Style) -> Style -> [TokRun] -> Text -> [(Char, Style)]
qlStyled tabw tokSty base runs t = go 0 (T.unpack t) (expand runs)
  where
    expand rs = concat [ replicate n (onBase tok) | TokRun n tok <- rs ]
    onBase TkText = base
    onBase tok = let ts = tokSty tok in ts { styleBg = styleBg base, styleFg = if styleFg ts == Default then styleFg base else styleFg ts }
    go _ [] _ = []
    go col (c : cs) sts =
      let (st, sts') = case sts of
            (x : xs) -> (x, xs)
            [] -> (base, [])
      in if c == '\t'
           then let n = tabw - col `mod` tabw
                in replicate n (' ', st) ++ go (col + n) cs sts'
           else (c, st) : go (col + charWidth c) cs sts'

-- | The folder view's details list (plan 0050, section 4b): a row of
-- column headers (the order in use bold with its arrow; a click sorts), then
-- one row per entry: the icon (a picture placed by the driver over the two
-- blank cells while pixels show, else the kind's glyph on its colour), the
-- name (bold for a folder), and the size, date and type, dimmer. Columns and
-- rows come from "Cmedit.DirView" ('DV.detailColsFor', the details 'Grid'),
-- as the clicks' do. Every string is cut in cells.
drawDirDetails :: Theme -> Editor -> DirView -> DV.Grid -> Surf s -> Int -> Int -> ST s ()
drawDirDetails th ed dv g arr cols rows = do
  let dcols = DV.detailColsFor dv g
      hr = DV.detailsHeaderRow g
      left = DV.grLeft g
      w = DV.grTileW g
      dim = thGutter th
      tilePixFor = dirTilePixels ed
      fitCol c cw str
        | c == DV.ColSize = let t = DV.ellipsizeCells cw str in replicate (cw - strCells t) ' ' ++ t
        | c == DV.ColFolder, strCells str > cw = if cw <= 1 then takeCells cw "\x2026" else "\x2026" ++ lastCellsOf (cw - 1) str
        | otherwise = DV.ellipsizeCells cw str
  fillRect arr cols rows hr left 1 w (thText th)
  forM_ dcols $ \(c, x, cw) -> do
    let active = DV.colSort c == Just (dvSortBy dv) && not (DV.dvSearching dv)
        title = DV.colTitle c ++ (if not active then "" else if dvSortDesc dv then " \x2193" else " \x2191")
    drawStr arr cols rows hr x (if active then dim { styleAttr = attrBold } else dim) (fitCol c cw title)
  forM_ (DV.visibleTiles g dv) $ \(i, e, box@(r, c, tw, _)) -> do
    let look = dirTileLook ed dv i e
        sel = tlSel look
        hot = sel || tlDrop look
        rsty | tlDrop look = thFindMatch th
             | sel = thSelection th
             | otherwise = thText th
        cut = tlCut look
        nameSty0 = if deIsDir e then rsty { styleAttr = attrBold } else rsty
        nameSty | not cut = nameSty0
                | hot = nameSty0 { styleAttr = attrDim }
                | otherwise = dim
        restSty | hot = if cut then rsty { styleAttr = attrDim } else rsty
                | otherwise = dim
        (ir, ic, iw, _) = DV.iconRect g box
    when hot $ fillRect arr cols rows r c 1 tw rsty
    unless (tilePixFor box) $ do
      let (ch, (cr, cg, cb)) = iconCellGlyph (deKind e)
          blockCol = if cut then styleFg dim else ColorRGB cr cg cb
      when (iw > 0) $ do   -- ('DV.iconRect' keeps it inside the row)
        fillRect arr cols rows ir ic 1 iw (Style Black blockCol attrNone)
        putCell arr cols rows ir ic (Cell ch (Style BrightWhite blockCol attrBold))
    forM_ dcols $ \(col, x, cw) ->
      drawStr arr cols rows r x (if col == DV.ColName then nameSty else restSty)
        (fitCol col cw (DV.detailCell dv col e))
    -- its git badge (plan 0050, sections 4b and 5 together): the coloured
    -- letter (a dot for changes inside a folder) in the blank cell between
    -- the icon and the name, on every terminal; the 2x1 icon picture is too
    -- small to carry one ('DirOverlay' leaves it out of the list's pictures)
    case gitBadgeOf ed dv e of
      Just b | gbKind b /= GkIgnored, tw >= 6 ->
        putCell arr cols rows r (c + 3)
          (Cell (if gbInside b then '\x25cf' else badgeLetter (gbKind b))
                (Style (gitBadgeColor th (gbKind b)) (styleBg rsty) attrBold))
      _ -> pure ()

-- | A file name over two label rows of @w@ cells ('DV.splitLabelBy').
splitLabel :: Int -> String -> (String, String)
splitLabel = DV.splitLabelBy strCells

-- | Is this tile's label a picture set in CMeDit Fine ("Cmedit.FineFont",
-- drawn by "Cmedit.DirOverlay") rather than terminal text? When pixels
-- cover the folder view, the @folder-font@ setting asks for it, and Fine
-- has a glyph for every character of the name (and, for a search hit, of
-- its folder). The driver asks the same question.
dirPixelLabel :: Editor -> DirView -> DirEntry -> Bool
dirPixelLabel ed dv e =
  cfgFolderFont (edConfig ed) && dirOverlayActive ed && isJust fineFont
  -- (a name being edited is a field of cells over the label rows)
  && maybe True (\(ie, _) -> iePath ie /= dePath e) (activeInline ed)
  && not (DV.dvDetails dv)        -- (the details list's names are terminal text)
  && fineCovers (T.unpack (deName e))
  && (not (DV.dvSearching dv) || fineCovers (takeDirectory (T.unpack (deRel e))))

-- | A git badge's colour, from the theme: a conflict as an error, a
-- modification as a warning, a staged change as strings are coloured, an
-- untracked file as information (plan 0050, section 5).
gitBadgeColor :: Theme -> GitKind -> Color
gitBadgeColor th k = case k of
  GkConflict -> thDiagErr th
  GkModified -> thDiagWarn th
  GkAdded -> let c = styleFg (thTokens th TkString) in if c == Default then Green else c
  GkUntracked -> thDiagInfo th
  GkIgnored -> styleFg (thGutter th)

-- | The last @n@ cells of a string.
lastCellsOf :: Int -> String -> String
lastCellsOf n s = reverse (takeCells n (reverse s))

-- | The search field's caret, while the field has the keys; the path
-- field's while it shows.
dirSearchCursor :: Editor -> Layout -> DirView -> Maybe (Int, Int)
dirSearchCursor ed _ _ | Just (ie, _) <- activeInline ed =
  case inlineFieldRect ed of
    Just (fr, fc, fw) -> let f = ieField ie
                             (_, cx) = inputWindow fw (IE.iefCur f) (T.unpack (IE.iefText f))
                         in Just (fr, fc + min (fw - 1) cx)
    Nothing -> Nothing
dirSearchCursor _ lo dv | Just pf <- dvPathField dv =
  let hd = DV.headerGeom (loTextLeft lo) (loTextWidth lo)
      (_, cx) = inputWindow (hdCrumbW hd + 1) (sfCur (pfField pf)) (DN.pfText pf)
  in Just (loTextTop lo, hdCrumbCol hd + cx)
dirSearchCursor _ lo dv = case dvSearch dv of
  Just ds | dsFocus ds ->
    let hd = DV.headerGeom (loTextLeft lo) (loTextWidth lo)
        q = T.unpack (DV.dvQuery dv)
        cur = sfCur (qoField (dsQO ds))
        before = "/ " ++ take cur q
        x = min (hdSearchW hd - 1) (strCells before)
    in if hdSearchW hd > 0 then Just (loTextTop lo, hdSearchCol hd + x) else Nothing
  _ -> Nothing

-- | The formatted RTF view: a word-processor document drawn as text.
--
-- The layout is already done ("Cmedit.Rtf" wrapped, indented and aligned every
-- line for this width), so this only has to place styled cells — and it does
-- that through the very same 'expandLineCellsFrom' the plain text view uses,
-- handing it a @baseAt@ built from the document's own formatting runs instead
-- of from a lexer's tokens. Tabs, wide glyphs and their continuation cells
-- therefore behave identically to everywhere else.
drawRtf :: Theme -> Editor -> RtfDoc -> Layout -> Surf s -> ST s ()
drawRtf th ed rd lo arr = do
  let cols = loCols lo; rows = loRows lo
      tabw = tabWidthOf ed
      dark = isDarkTheme (resolvedTheme ed)
      ls   = Rtf.rtfLines rd
      sel  = Rtf.rtfSelection rd
  forM_ [0 .. loTextHeight lo - 1] $ \row -> do
    let li = rdTop rd + row
        sr = loTextTop lo + row
    case Seq.lookup li ls of
      Nothing -> pure ()
      Just l
        -- A page or section break, drawn as a rule across the text area.
        | rlRule l ->
            drawStr arr cols rows sr (loTextLeft lo) (thGutter th)
              (replicate (loTextWidth lo) '\x2500')
        | otherwise -> do
            -- The selection highlight is the text view's own mechanism over
            -- this view's coordinates: laid-out line and character index.
            let baseAt = rtfBaseAt th dark (rlSpans l)
                (selRange, selEOL) = case lineSelInterval sel li (T.length (rlText l)) of
                  Just (a, b, eol) -> (Just (a, b), eol)
                  Nothing          -> (Nothing, False)
                -- The layout's leading pad is indent plus alignment; clip
                -- anything that a narrow window pushes past the right edge.
                x0 = loTextLeft lo + rlPad l
                dEnd = min (loTextWidth lo - rlPad l) (cols - x0)
            when (sr >= 0 && sr < rows && x0 >= 0 && x0 < cols && dEnd > 0) $
              expandLineCellsInto arr (sr * cols + x0) 0 dEnd
                tabw False (BsFunc baseAt) (thSelection th) (thWhitespace th)
                selRange selEOL [] []
                (urlLinksIn 0 (T.length (rlText l)) (rlText l))
                0 0 (rlText l)

-- A per-character base-style lookup over a laid-out RTF line's formatting
-- runs — the formatted view's answer to 'mkBaseAt'. Runs are few per line and
-- in order, so a linear scan is cheaper than building an array per row.
rtfBaseAt :: Theme -> Bool -> [(Int, Int, RtfFmt)] -> (Int -> Style)
rtfBaseAt th dark spans = \i ->
  case [ f | (s, e, f) <- spans, i >= s, i < e ] of
    (f : _) -> rtfStyle th dark f
    []      -> thText th

-- Map RTF character formatting onto a terminal style.
--
-- Colour needs care that the other attributes do not: a document's colour
-- table names absolute colours, and the body text of nearly every real RTF
-- file is *black*, which on a dark terminal is invisible. So a colour is only
-- honoured when it would actually read against the theme's background
-- ('legibleOn'); otherwise the theme's own text colour wins. Font size has no
-- terminal analogue, so a run set noticeably larger than the body default
-- reads as bold — which is what a heading is doing there anyway.
rtfStyle :: Theme -> Bool -> RtfFmt -> Style
rtfStyle th dark f = base { styleFg = fg, styleAttr = styleAttr base .|. attrs }
  where
    base  = thText th
    heading = rfSize f >= 28          -- half-points: 14pt and up
    attrs = orAttrs
      [ (rfBold f || heading, attrBold)
      , (rfItalic f,          attrItalic)
      , (rfUnder f,           attrUnderline)
      , (rfStrike f,          attrStrike)
      ]
    fg = case rfColor f of
           Just c | legibleOn dark c -> c
           _                         -> styleFg base
    orAttrs = foldr (\(on, a) acc -> if on then a .|. acc else acc) attrNone

-- Would this colour be readable against the theme's background? Perceptual
-- luminance against a threshold at each end: near-black text is dropped on a
-- dark theme and near-white on a light one, which is exactly the case that
-- makes a document's own colours dangerous to honour blindly.
legibleOn :: Bool -> Color -> Bool
legibleOn dark col = case col of
  ColorRGB r g b ->
    let lum = (299 * fromIntegral r + 587 * fromIntegral g + 114 * fromIntegral b)
                `div` (1000 :: Int)
    in if dark then lum >= 60 else lum <= 205
  _ -> True

-- | The PDF reading view. Identical in shape to 'drawRtf' — "Cmedit.Pdf" has
-- already wrapped, indented and aligned every line for this width, so all
-- that is left is to place styled cells through the same
-- 'expandLineCellsFrom' the plain text view uses. Page boundaries draw as a
-- rule, the way an RTF page break does.
drawPdf :: Theme -> Editor -> PdfDoc -> Layout -> Surf s -> ST s ()
drawPdf th ed pd lo arr = do
  let cols = loCols lo; rows = loRows lo
      tabw = tabWidthOf ed
      ls   = Pdf.pdfLines pd
      sel  = Pdf.pdfSelection pd
  forM_ [0 .. loTextHeight lo - 1] $ \row -> do
    let li = pdTop pd + row
        sr = loTextTop lo + row
    case Seq.lookup li ls of
      Nothing -> pure ()
      Just l
        | plRule l ->
            drawStr arr cols rows sr (loTextLeft lo) (thGutter th)
              (replicate (loTextWidth lo) '\x2500')
        | otherwise -> do
            -- The selection and the live find highlights come from the same
            -- two mechanisms the text view uses, over this view's own
            -- coordinates: laid-out line and character index.
            let baseAt = pdfBaseAt th (plSpans l)
                (selRange, selEOL) = case lineSelInterval sel li (T.length (plText l)) of
                  Just (a, b, eol) -> (Just (a, b), eol)
                  Nothing          -> (Nothing, False)
                overlays = [ (a, b, thFindMatch th) | (a, b) <- liveMatchSpans ed (plText l) ]
                x0 = loTextLeft lo + plPad l
                dEnd = min (loTextWidth lo - plPad l) (cols - x0)
            when (sr >= 0 && sr < rows && x0 >= 0 && x0 < cols && dEnd > 0) $
              expandLineCellsInto arr (sr * cols + x0) 0 dEnd
                tabw False (BsFunc baseAt) (thSelection th) (thWhitespace th)
                selRange selEOL overlays []
                (urlLinksIn 0 (T.length (plText l)) (plText l))
                0 0 (plText l)

-- A per-character base-style lookup over a laid-out PDF line's formatting
-- runs; 'rtfBaseAt' for the PDF view, and linear for the same reason.
pdfBaseAt :: Theme -> [(Int, Int, PdfFmt)] -> (Int -> Style)
pdfBaseAt th spans = \i ->
  case [ f | (s, e, f) <- spans, i >= s, i < e ] of
    (f : _) -> pdfStyle th f
    []      -> thText th

-- Map PDF character formatting onto a terminal style. Colour is deliberately
-- not carried across (see 'rtfStyle' for what honouring a document's own
-- colours costs); weight and slope are, and a monospaced run is dimmed the
-- way a code listing reads on a page.
pdfStyle :: Theme -> PdfFmt -> Style
pdfStyle th f = base { styleAttr = styleAttr base .|. attrs }
  where
    base = thText th
    attrs = foldr (\(on, a) acc -> if on then a .|. acc else acc) attrNone
      [ (pfBold f,   attrBold)
      , (pfItalic f, attrItalic)
      ]

-- Does the resolved theme paint light text on a dark ground?
isDarkTheme :: ThemeName -> Bool
isDarkTheme t = t `notElem` [ThemeLight, ThemeCherryBlossom, ThemeFlashbang]

-- Word-wrapped text rendering: each buffer line occupies one or more visual
-- rows. Tab stops and selection styling are taken from the full line so they
-- stay consistent with the cursor math in "Cmedit.Editor".
-- Advance display column across a slice of text, matching 'colToDisplay'.
advanceDisp :: Int -> Int -> Text -> Int
advanceDisp tabw = T.foldl' step
  where
    step !disp c
      | c == '\t' = disp + (tabw - disp `mod` tabw)
      | otherwise = disp + cellAdvance disp c

-- Uncached direct-write word-wrapped text area renderer.
drawTextAreaWrapped :: Theme -> Editor -> Layout -> Surf s -> ST s ()
drawTextAreaWrapped th ed lo arr = loop (edTop ed) 0
  where
    cols = loCols lo; rows = loRows lo
    buf = edBuffer ed; n = lineCount buf
    sel = getSelection ed; tabw = tabWidthOf ed
    showWS = edShowWhitespace ed
    gut = loGutter lo; cl = loContentLeft lo; tl = loTextLeft lo; th' = loTextHeight lo
    mhl = visibleHighlightCache ed th'
    dmap = visibleDiags ed th'
    noDiags = Map.null dmap
    brs = bracketPair ed
    noBrs = null brs
    noFind = isNothing (liveFindTerm ed)
    maxColsText = max 0 (cols - tl)
    loop !li !vrow
      | vrow >= th' || li >= n = pure ()
      | otherwise = do
          let line = getLine' li buf
              segs = lineSegs ed li
              msel = lineSelInterval sel li (T.length line)
              (selRange, eolFlag) = case msel of
                                      Just (s, e, eol) -> (Just (s, e), eol)
                                      Nothing          -> (Nothing, False)
              toks = tokRunsFor mhl li
              baseSty = if null toks then BsConst (thText th) else BsRuns th toks
              diagsOnLine = if noDiags then [] else Map.findWithDefault [] li dmap
              findOv = if noFind then [] else [ (s, e, thFindMatch th) | (s, e) <- liveMatchSpans ed line ]
              brOv   = if noBrs  then [] else [ (bc, bc + 1, thBracket th) | Pos brl bc <- brs, brl == li ]
              overlays = findOv ++ brOv
              diagOver = if null diagsOnLine then [] else diagOverFor th diagsOnLine line
              links = urlLinksIn 0 (T.length line) line
          vrow' <- drawSegs li baseSty selRange eolFlag overlays diagOver links diagsOnLine line 0 segs 0 vrow
          loop (li + 1) vrow'
    drawSegs _ _ _ _ _ _ _ _ _ _ [] _ !vrow = pure vrow
    drawSegs li baseSty selRange eolFlag overlays diagOver links diagsOnLine curTxt !ds ((s, e) : rest) !si !vrow
      | vrow >= th' = pure vrow
      | otherwise = do
          let sr = loTextTop lo + vrow
              (segTxt, nextTxt) = T.splitAt (e - s) curTxt
              !de = advanceDisp tabw ds segTxt
              !isLast = null rest
          when (sr >= 0 && sr < rows) $ do
            when (gut > 0 && si == 0) $ do
              let numStr = show (li + 1)
                  pad = gut - 1 - length numStr
                  gstyle = gutterStyleFor th ed diagsOnLine li
              drawStr arr cols rows sr (cl + max 0 pad) gstyle numStr
            let !dEnd = min de (ds + maxColsText)
            when (tl >= 0 && tl < cols && dEnd > ds) $
              expandLineCellsInto arr (sr * cols + tl) ds dEnd
                tabw showWS baseSty (thSelection th) (thWhitespace th)
                selRange False overlays diagOver links s ds curTxt
            when (isLast && eolFlag) $
              putCell arr cols rows sr (tl + (de - ds)) (Cell ' ' (thSelection th))
          drawSegs li baseSty selRange eolFlag overlays diagOver links diagsOnLine nextTxt de rest (si + 1) (vrow + 1)

-- | Cached word-wrapped text area renderer (Phase 2). Caches the pre-remap
-- visual row slices per buffer line; lines clipped at the bottom of the screen
-- record @cwrComplete = False@ so scrolling down rebuilds the newly exposed
-- trailing segments.
drawTextAreaWrappedCached
  :: IntMap.IntMap CachedWrapRow -> Theme -> Editor -> Layout -> Surf s
  -> ST s (IntMap.IntMap CachedWrapRow)
drawTextAreaWrappedCached prevWrap th ed lo arr = loop (edTop ed) 0 IntMap.empty
  where
    cols    = loCols lo; rows = loRows lo
    buf     = edBuffer ed; n = lineCount buf
    sel     = getSelection ed; tabw = tabWidthOf ed
    showWS  = edShowWhitespace ed
    gut     = loGutter lo; cl = loContentLeft lo; tl = loTextLeft lo; th' = loTextHeight lo
    curLine = posLine (edCursor ed)
    mhl     = visibleHighlightCache ed th'
    dmap    = visibleDiags ed th'
    noDiags = Map.null dmap
    brs     = bracketPair ed
    noBrs   = null brs
    noFind  = isNothing (liveFindTerm ed)
    sliceW  = max 0 (cols - cl)
    textOff = tl - cl
    maxColsText = max 0 (sliceW - textOff)
    loop !li !vrow !acc
      | vrow >= th' || li >= n = pure acc
      | otherwise = do
          let line        = getLine' li buf
              toks        = tokRunsFor mhl li
              isCur       = li == curLine
              msel        = lineSelInterval sel li (T.length line)
              brsOnLine   = if noBrs then [] else [ bc | Pos brl bc <- brs, brl == li ]
              diagsOnLine = if noDiags then [] else Map.findWithDefault [] li dmap
              needRows    = th' - vrow
          cwr <- case IntMap.lookup li prevWrap of
            Just old
              | cwrCurLine old == isCur
              , cwrSel old == msel
              , cwrBrackets old == brsOnLine
              , cwrDiags old == diagsOnLine
              , cwrComplete old || length (cwrRows old) >= needRows
              , sameText (cwrLine old) line
              , sameToks (cwrToks old) toks ->
                  if ptrEq (cwrLine old) line && ptrEq (cwrToks old) toks
                    then pure old
                    else let !cwr' = old { cwrLine = line, cwrToks = toks } in pure cwr'
            _ -> do
              let segs = lineSegs ed li
                  (selRange, eolFlag) = case msel of
                                          Just (s, e, eol) -> (Just (s, e), eol)
                                          Nothing          -> (Nothing, False)
                  baseSty = if null toks then BsConst (thText th) else BsRuns th toks
                  findOv = if noFind then [] else [ (s, e, thFindMatch th) | (s, e) <- liveMatchSpans ed line ]
                  brOv   = if null brsOnLine then [] else [ (bc, bc + 1, thBracket th) | bc <- brsOnLine ]
                  overlays = findOv ++ brOv
                  diagOver = if null diagsOnLine then [] else diagOverFor th diagsOnLine line
                  links = urlLinksIn 0 (T.length line) line
              (builtRows, isComplete) <-
                buildWrapRows li baseSty selRange eolFlag overlays diagOver links diagsOnLine
                              line 0 segs 0 needRows []
              pure CachedWrapRow
                { cwrLine     = line
                , cwrToks     = toks
                , cwrCurLine  = isCur
                , cwrSel      = msel
                , cwrBrackets = brsOnLine
                , cwrDiags    = diagsOnLine
                , cwrComplete = isComplete
                , cwrRows     = builtRows
                }
          vrow' <- blitRows vrow (cwrRows cwr)
          loop (li + 1) vrow' (IntMap.insert li cwr acc)
    blitRows !vrow [] = pure vrow
    blitRows !vrow (rArr : rest)
      | vrow >= th' = pure vrow
      | otherwise   = do
          when (sliceW > 0) $ copyRowSlice arr cols rows (loTextTop lo + vrow) cl rArr
          blitRows (vrow + 1) rest
    buildWrapRows _ _ _ _ _ _ _ _ _ _ [] _ _ revAcc = pure (reverse revAcc, True)
    buildWrapRows _ _ _ _ _ _ _ _ _ _ _ _ !remRows revAcc
      | remRows <= 0 = pure (reverse revAcc, False)
    buildWrapRows li baseSty selRange eolFlag overlays diagOver links diagsOnLine curTxt !ds ((s, e) : rest) !si !remRows revAcc = do
      let (segTxt, nextTxt) = T.splitAt (e - s) curTxt
          !de     = advanceDisp tabw ds segTxt
          !isLast = null rest
      rowArr <- newArray (0, max 0 (sliceW - 1)) blankCell
      when (sliceW > 0) $ do
        when (gut > 0 && si == 0) $ do
          let numStr = show (li + 1)
              pad    = gut - 1 - length numStr
              gstyle = gutterStyleFor th ed diagsOnLine li
          drawAsciiIntoRow rowArr sliceW (max 0 pad) gstyle numStr
        let !dEnd = min de (ds + maxColsText)
        when (textOff >= 0 && dEnd > ds) $
          expandLineCellsInto rowArr textOff ds dEnd
            tabw showWS baseSty (thSelection th) (thWhitespace th)
            selRange False overlays diagOver links s ds curTxt
        when (isLast && eolFlag) $ do
          let !off = textOff + (de - ds)
          when (off >= 0 && off < sliceW) $
            writeArray rowArr off (Cell ' ' (thSelection th))
      case thRemap th of
        Nothing -> pure ()
        Just f  -> do
          let !remappedBlank = blankCell { cellStyle = f (cellStyle blankCell) }
          remapRangeInPlace f remappedBlank rowArr sliceW
      frozenRow <- unsafeFreeze rowArr
      buildWrapRows li baseSty selRange eolFlag overlays diagOver links diagsOnLine
                    nextTxt de rest (si + 1) (remRows - 1) (frozenRow : revAcc)

-- | Render @nRows@ graphical visual rows of width @stripCols@ (with gutter
-- width @gut@) for Kitty graphical text mode when zoomed or smooth-scrolled
-- (plan 0049 Phase 2). Returns the 0-based per-row cell arrays and the
-- graphical cursor @(vrow, stripCol)@ if the cursor sits inside those rows.
renderGfxTextRows
  :: Theme -> Editor -> Layout -> Int -> Int -> Int
  -> ([Array Int Cell], Maybe (Int, Int))
renderGfxTextRows th ed _lo nRows stripCols gut
  | nRows <= 0 || stripCols <= 0 = ([], Nothing)
  | otherwise = runST $ do
      let buf     = edBuffer ed
          n       = lineCount buf
          sel     = getSelection ed
          tabw    = tabWidthOf ed
          showWS  = edShowWhitespace ed
          left    = edLeft ed
          textOff = max 0 (min stripCols gut)
          maxColsText = max 0 (stripCols - textOff)
          mhl     = visibleHighlightCache ed nRows
          dmap    = visibleDiags ed nRows
          noDiags = Map.null dmap
          brs     = bracketPair ed
          noBrs   = null brs
          noFind  = isNothing (liveFindTerm ed)
          remappedBlank = case thRemap th of
            Nothing -> blankCell
            Just f  -> blankCell { cellStyle = f (cellStyle blankCell) }
          mkBlankRow = do
            rowArr <- newArray (0, stripCols - 1) remappedBlank :: ST s (STArray s Int Cell)
            unsafeFreeze rowArr
          finalizeRow rowArr = do
            case thRemap th of
              Nothing -> pure ()
              Just f  -> remapRangeInPlace f remappedBlank rowArr stripCols
            unsafeFreeze rowArr
          Pos curL curC = edCursor ed
          mCur
            | edFocus ed /= FEdit = Nothing
            | edWordWrap ed =
                if curL < edTop ed then Nothing
                else let vr = visualOffset ed (edTop ed) (Pos curL curC)
                         segs = lineSegs ed curL
                         (s0, _) = segs !! segIndexOf segs curC
                         ln = getLine' curL buf
                         sc = textOff + (colToDisplay tabw curC ln - colToDisplay tabw s0 ln)
                     in if vr >= 0 && vr < nRows && sc >= 0 && sc < stripCols
                          then Just (vr, sc)
                          else Nothing
            | otherwise =
                let vr = curL - edTop ed
                    d  = colToDisplay tabw curC (getLine' curL buf) - left
                    sc = textOff + d
                in if vr >= 0 && vr < nRows && d >= 0 && sc >= 0 && sc < stripCols
                     then Just (vr, sc)
                     else Nothing
      rowsOut <- if edWordWrap ed
        then do
          let loopWrap !li !vrow acc
                | vrow >= nRows = pure (reverse acc)
                | li >= n = do
                    b <- mkBlankRow
                    loopWrap li (vrow + 1) (b : acc)
                | otherwise = do
                    let line        = getLine' li buf
                        segs        = lineSegs ed li
                        msel        = lineSelInterval sel li (T.length line)
                        (selRange, eolFlag) = case msel of
                          Just (s, e, eol) -> (Just (s, e), eol)
                          Nothing          -> (Nothing, False)
                        toks        = tokRunsFor mhl li
                        baseSty     = if null toks then BsConst (thText th) else BsRuns th toks
                        diagsOnLine = if noDiags then [] else Map.findWithDefault [] li dmap
                        findOv      = if noFind then [] else [ (s, e, thFindMatch th) | (s, e) <- liveMatchSpans ed line ]
                        brOv        = if noBrs  then [] else [ (bc, bc + 1, thBracket th) | Pos brl bc <- brs, brl == li ]
                        overlays    = findOv ++ brOv
                        diagOver    = if null diagsOnLine then [] else diagOverFor th diagsOnLine line
                        links       = urlLinksIn 0 (T.length line) line
                        drawSegs _ _ [] _ !vr a = pure (vr, a)
                        drawSegs curTxt !ds ((s, e) : rest) !si !vr a
                          | vr >= nRows = pure (vr, a)
                          | otherwise = do
                              let (segTxt, nextTxt) = T.splitAt (e - s) curTxt
                                  !de     = advanceDisp tabw ds segTxt
                                  !isLast = null rest
                              rowArr <- newArray (0, stripCols - 1) blankCell
                              when (gut > 0 && si == 0) $ do
                                let numStr = show (li + 1)
                                    pad    = gut - 1 - length numStr
                                    gstyle = gutterStyleFor th ed diagsOnLine li
                                drawAsciiIntoRow rowArr stripCols (max 0 pad) gstyle numStr
                              let !dEnd = min de (ds + maxColsText)
                              when (dEnd > ds) $
                                expandLineCellsInto rowArr textOff ds dEnd
                                  tabw showWS baseSty (thSelection th) (thWhitespace th)
                                  selRange False overlays diagOver links s ds curTxt
                              when (isLast && eolFlag) $ do
                                let !off = textOff + (de - ds)
                                when (off >= 0 && off < stripCols) $
                                  writeArray rowArr off (Cell ' ' (thSelection th))
                              fr <- finalizeRow rowArr
                              drawSegs nextTxt de rest (si + 1) (vr + 1) (fr : a)
                    (vrow', acc') <- drawSegs line 0 segs 0 vrow acc
                    loopWrap (li + 1) vrow' acc'
          loopWrap (edTop ed) 0 []
        else do
          let dEnd = left + maxColsText
              loopPlain !row acc
                | row >= nRows = pure (reverse acc)
                | otherwise = do
                    let !bl = edTop ed + row
                    if bl >= n
                      then do
                        b <- mkBlankRow
                        loopPlain (row + 1) (b : acc)
                      else do
                        let line        = getLine' bl buf
                            toks        = tokRunsFor mhl bl
                            msel        = lineSelInterval sel bl (T.length line)
                            brsOnLine   = if noBrs then [] else [ bc | Pos brl bc <- brs, brl == bl ]
                            diagsOnLine = if noDiags then [] else Map.findWithDefault [] bl dmap
                        rowArr <- newArray (0, stripCols - 1) blankCell
                        when (gut > 0) $ do
                          let numStr = show (bl + 1)
                              pad    = gut - 1 - length numStr
                              gstyle = gutterStyleFor th ed diagsOnLine bl
                          drawAsciiIntoRow rowArr stripCols (max 0 pad) gstyle numStr
                        when (dEnd > left) $ do
                          let (selRange, selEOL) = case msel of
                                Just (s, e, eol) -> (Just (s, e), eol)
                                Nothing          -> (Nothing, False)
                              baseSty = if null toks then BsConst (thText th) else BsRuns th toks
                              (startCol, startDisp) = windowStart tabw left line
                              findOv = if noFind then [] else [ (s, e, thFindMatch th) | (s, e) <- liveMatchSpans ed line ]
                              brOv   = if null brsOnLine then [] else [ (bc, bc + 1, thBracket th) | bc <- brsOnLine ]
                              overlays = findOv ++ brOv
                              diagOver = if null diagsOnLine then [] else diagOverFor th diagsOnLine line
                              links = urlLinksIn startCol (startCol + maxColsText + 8) line
                              subLine = if startCol == 0 then line else T.drop startCol line
                          expandLineCellsInto rowArr textOff left dEnd
                            tabw showWS baseSty (thSelection th) (thWhitespace th)
                            selRange selEOL overlays diagOver links startCol startDisp subLine
                        fr <- finalizeRow rowArr
                        loopPlain (row + 1) (fr : acc)
          loopPlain 0 []
      pure (rowsOut, mCur)

-- Selection columns for a given buffer line: (startCol, endCol, includesEOL).
lineSelInterval :: Maybe (Pos, Pos) -> Int -> Int -> Maybe (Int, Int, Bool)
lineSelInterval Nothing _ _ = Nothing
lineSelInterval (Just (Pos sl sc, Pos el ec)) bl len
  | bl < sl || bl > el = Nothing
  | sl == el           = Just (sc, ec, False)
  | bl == sl           = Just (sc, len, True)
  | bl == el           = Just (0, ec, False)
  | otherwise          = Just (0, len, True)

-- | Source of per-character base styles for 'expandLineCellsInto'.
data BaseStyle
  = BsConst !Style         -- ^ Plain text / uniform style (zero lookup cost).
  | BsRuns  !Theme ![TokRun] -- ^ Streaming syntax token runs (O(1) amortized, zero Array).
  | BsFunc  !(Int -> Style)  -- ^ Arbitrary function (RTF / PDF formatted runs).

-- | Direct-write equivalent of 'expandLineCellsFrom': walks @line@ using
-- 'Data.Text.Unsafe.iter' without unpacking to @[Char]@ or building an
-- intermediate @[(Int, Cell)]@ list, writing visible cells for display columns
-- @[dMin .. dEnd)@ directly into @arr@ at @rowBase + (d - dMin)@. Stops
-- immediately once @dcol >= dEnd@.
expandLineCellsInto
  :: STArray s Int Cell
  -> Int -> Int -> Int
  -> Int -> Bool -> BaseStyle -> Style -> Style
  -> Maybe (Int, Int) -> Bool -> [(Int, Int, Style)] -> [(Int, Int, Color)]
  -> [(Int, Int, Text)]
  -> Int -> Int -> Text -> ST s ()
expandLineCellsInto arr !rowBase !dMin !dEnd tabw showWS baseSrc selSty wsSty msel selEOL overlays diagOver links i0 d0 line = do
  let !byteLen = lengthWord8 line
      !noSel   = isNothing msel
      !noOv    = null overlays
      !noDiag  = null diagOver
      !noLinks = null links
      (rEnd0, rSty0, runs0) = case baseSrc of
        BsConst sty      -> (maxBound, sty, [])
        BsRuns th runs   -> advanceRuns th i0 0 (thText th) runs
        BsFunc _         -> (maxBound, defaultStyle, [])
  go 0 d0 i0 rEnd0 rSty0 runs0 byteLen noSel noOv noDiag noLinks
  where
    advanceRuns th !i !rEnd !rSty rs
      | i < rEnd  = (rEnd, rSty, rs)
      | otherwise = case rs of
          []                   -> (maxBound, thText th, [])
          (TokRun n tok : rs') ->
            let !rEnd' = rEnd + n
            in if i < rEnd'
                 then (rEnd', tokStyle th tok, rs')
                 else advanceRuns th i rEnd' rSty rs'

    inSel !i = case msel of
      Just (s, e) -> i >= s && i < e
      Nothing     -> False

    overlayAt !i = findOv overlays
      where
        findOv [] = Nothing
        findOv ((s, e, sty) : rest)
          | i >= s && i < e = Just sty
          | otherwise       = findOv rest

    diagTint !i !s = findDg diagOver
      where
        findDg [] = s
        findDg ((s0, e0, col) : rest)
          | i >= s0 && i < e0 = s { styleAttr = styleAttr s .|. attrUndercurl, styleUl = col }
          | otherwise         = findDg rest

    lnkAt !noLinks !i
      | noLinks   = Nothing
      | otherwise = findLn links
      where
        findLn [] = Nothing
        findLn ((s, e, u) : rest)
          | i >= s && i < e = Just u
          | otherwise       = findLn rest

    resolveBase !i !rEnd !rSty rs = case baseSrc of
      BsConst sty -> (rEnd, rSty, rs, sty)
      BsFunc f    -> (rEnd, rSty, rs, f i)
      BsRuns th _ ->
        if i < rEnd
          then (rEnd, rSty, rs, rSty)
          else let !(rEnd', rSty', rs') = advanceRuns th i rEnd rSty rs
               in (rEnd', rSty', rs', rSty')

    styFor !noSel !noOv !noDiag !i !bSty =
      let !baseS
            | not noSel && inSel i = selSty
            | not noOv, Just ov <- overlayAt i = ov
            | otherwise = bSty
      in if noDiag then baseS else diagTint i baseS

    wsFor !noSel !noDiag !i =
      let !baseS = if not noSel && inSel i then selSty else wsSty
      in if noDiag then baseS else diagTint i baseS

    emitAt !d !cell =
      when (d >= dMin && d < dEnd) $
        writeArray arr (rowBase + (d - dMin)) cell

    collectMarks !byteLen !offAcc !cntAcc revMarks
      | offAcc >= byteLen = (offAcc, cntAcc, reverse revMarks)
      | otherwise =
          let !(Iter mc md) = iter line offAcc
          in if isCombining mc
               then collectMarks byteLen (offAcc + md) (cntAcc + 1)
                      (if cntAcc < maxComb then mc : revMarks else revMarks)
               else (offAcc, cntAcc, reverse revMarks)

    go !off !dcol !i !rEnd !rSty rs !byteLen !noSel !noOv !noDiag !noLinks
      | dcol >= dEnd = pure ()
      | off >= byteLen =
          when (selEOL && dcol >= dMin) $
            writeArray arr (rowBase + (dcol - dMin)) (Cell ' ' selSty)
      | otherwise =
          let !(Iter c delta) = iter line off
              !off1 = off + delta
          in if c >= ' ' && c < '\DEL'
               then
                 -- Fast path for printable ASCII: width is always 1; only peek
                 -- for a following combining mark (>= U+0300).
                 if off1 < byteLen && let !(Iter m _) = iter line off1 in m >= '\x300' && isCombining m
                   then do
                     let !(Iter m md) = iter line off1
                         !(off2, nMarks, marks) = collectMarks byteLen (off1 + md) 1 [m]
                         !c' = if showWS && c == ' ' then '\183' else c
                         !(rEnd', rSty', rs', bSty) = resolveBase i rEnd rSty rs
                     when (dcol >= dMin) $ do
                       let !s = styFor noSel noOv noDiag i bSty
                           !lnk = lnkAt noLinks i
                       writeArray arr (rowBase + (dcol - dMin))
                         (CellC c' s lnk (T.pack marks))
                     go off2 (dcol + 1) (i + 1 + nMarks) rEnd' rSty' rs' byteLen noSel noOv noDiag noLinks
                   else do
                     if dcol >= dMin
                       then do
                         let !c' = if showWS && c == ' ' then '\183' else c
                             !(rEnd', rSty', rs', bSty) = resolveBase i rEnd rSty rs
                             !s = styFor noSel noOv noDiag i bSty
                             !cell = if noLinks then Cell c' s else CellL c' s (lnkAt False i)
                         writeArray arr (rowBase + (dcol - dMin)) cell
                         go off1 (dcol + 1) (i + 1) rEnd' rSty' rs' byteLen noSel noOv noDiag noLinks
                       else
                         go off1 (dcol + 1) (i + 1) rEnd rSty rs byteLen noSel noOv noDiag noLinks
               else if c == '\t'
                 then do
                   let !w = tabw - dcol `mod` tabw
                   if dcol + w > dMin
                     then do
                       let !(rEnd', rSty', rs', bSty) = resolveBase i rEnd rSty rs
                           !s = styFor noSel noOv noDiag i bSty
                           !lnk = lnkAt noLinks i
                           !spCell = CellL ' ' s lnk
                       if showWS
                         then do
                           emitAt dcol (CellL '\8594' (wsFor noSel noDiag i) lnk)
                           let fillTab !k
                                 | k >= w    = pure ()
                                 | otherwise = emitAt (dcol + k) spCell >> fillTab (k + 1)
                           fillTab 1
                         else do
                           let fillTab !k
                                 | k >= w    = pure ()
                                 | otherwise = emitAt (dcol + k) spCell >> fillTab (k + 1)
                           fillTab 0
                       go off1 (dcol + w) (i + 1) rEnd' rSty' rs' byteLen noSel noOv noDiag noLinks
                     else
                       go off1 (dcol + w) (i + 1) rEnd rSty rs byteLen noSel noOv noDiag noLinks
                 else if isControlChar c
                   then do
                     if dcol + 2 > dMin
                       then do
                         let !(rEnd', rSty', rs', bSty) = resolveBase i rEnd rSty rs
                             !s = styFor noSel noOv noDiag i bSty
                             !lnk = lnkAt noLinks i
                             cc = take 2 (controlCaret c ++ "  ")
                         emitAt dcol       (CellL (cc !! 0) s lnk)
                         emitAt (dcol + 1) (CellL (cc !! 1) s lnk)
                         go off1 (dcol + 2) (i + 1) rEnd' rSty' rs' byteLen noSel noOv noDiag noLinks
                       else
                         go off1 (dcol + 2) (i + 1) rEnd rSty rs byteLen noSel noOv noDiag noLinks
                   else if c >= '\x300' && isCombining c
                     then if dcol == 0
                       then do
                         let !(off2, totalUsed, marks) = collectMarks byteLen off1 1 [c]
                             !(rEnd', rSty', rs', bSty) = resolveBase i rEnd rSty rs
                         when (dcol >= dMin) $ do
                           let !s = styFor noSel noOv noDiag i bSty
                               !lnk = lnkAt noLinks i
                           writeArray arr (rowBase + (dcol - dMin))
                             (CellC ' ' s lnk (T.pack marks))
                         go off2 1 (i + totalUsed) rEnd' rSty' rs' byteLen noSel noOv noDiag noLinks
                       else
                         go off1 dcol (i + 1) rEnd rSty rs byteLen noSel noOv noDiag noLinks
                     else do
                       -- Non-ASCII base glyph (possibly wide, possibly followed by combining marks).
                       let !w = max 1 (charWidth c)
                           (off2, used, marks) =
                             if off1 < byteLen
                               then let !(Iter m md) = iter line off1
                                    in if m >= '\x300' && isCombining m
                                         then let !(o2, nM, ms) = collectMarks byteLen (off1 + md) 1 [m]
                                              in (o2, 1 + nM, ms)
                                         else (off1, 1, [])
                               else (off1, 1, [])
                       if dcol + w > dMin
                         then do
                           let !(rEnd', rSty', rs', bSty) = resolveBase i rEnd rSty rs
                               !s = styFor noSel noOv noDiag i bSty
                               !lnk = lnkAt noLinks i
                               !hd = if null marks then CellL c s lnk else CellC c s lnk (T.pack marks)
                           emitAt dcol hd
                           when (w > 1) $ do
                             let !cont = CellL contChar s lnk
                                 fillCont !k
                                   | k >= w    = pure ()
                                   | otherwise = emitAt (dcol + k) cont >> fillCont (k + 1)
                             fillCont 1
                           go off2 (dcol + w) (i + used) rEnd' rSty' rs' byteLen noSel noOv noDiag noLinks
                         else
                           go off2 (dcol + w) (i + used) rEnd rSty rs byteLen noSel noOv noDiag noLinks

-- Expand a line into (displayColumn, Cell) pairs, applying selection styling,
-- find-match highlights and whitespace markers, with wide glyphs followed by
-- continuation cells.
-- | Pure wrapper around 'expandLineCellsInto' exposed for randomized
-- differential tests against 'expandLineCellsFrom'. Returns the cell grid for
-- display columns @[dMin .. dEnd - 1]@ initialized to 'blankCell'.
expandLineCellsDirect
  :: Theme -> Int -> Int -> Int -> Bool -> Either (Int -> Style) [TokRun]
  -> Style -> Style -> Maybe (Int, Int) -> Bool
  -> [(Int, Int, Style)] -> [(Int, Int, Color)] -> [(Int, Int, Text)]
  -> Int -> Int -> Text -> [Cell]
expandLineCellsDirect th dMin dEnd tabw showWS baseSpec selSty wsSty msel selEOL overlays diagOver links i0 d0 line
  | dEnd <= dMin = []
  | otherwise = runST $ do
      let !w = dEnd - dMin
      arr <- newArray (0, w - 1) blankCell
      let baseSrc = case baseSpec of
            Left f     -> BsFunc f
            Right []   -> BsConst (thText th)
            Right runs -> BsRuns th runs
      expandLineCellsInto arr 0 dMin dEnd tabw showWS baseSrc selSty wsSty
                          msel selEOL overlays diagOver links i0 d0 line
      frozen <- unsafeFreeze arr
      pure [ frozen ! k | k <- [0 .. w - 1] ]

expandLineCells
  :: Int -> Bool -> (Int -> Style) -> Style -> Style
  -> Maybe (Int, Int) -> Bool -> [(Int, Int, Style)] -> [(Int, Int, Color)]
  -> [(Int, Int, Text)] -> Text -> [(Int, Cell)]
expandLineCells tabw showWS baseAt selSty wsSty msel selEOL overlays diagOver links line =
  expandLineCellsFrom tabw showWS baseAt selSty wsSty msel selEOL overlays diagOver links 0 0 line

-- | 'expandLineCells' starting from character index @i0@ (whose display
-- column is @d0@) with the leading characters already dropped from @line@ —
-- so a view deep into a huge single line only expands the window, not the
-- whole prefix. @overlays@ are absolute character intervals painted with the
-- given style (find matches, the bracket pair); the selection wins where they
-- overlap, and the first covering overlay wins among themselves. @diagOver@ are
-- absolute character intervals carrying a diagnostic underline colour: applied
-- /after/ the style resolves so the squiggle layers over selection/overlays/
-- base without clobbering fg/bg (it only ORs in 'attrUndercurl' and sets
-- 'styleUl'). @links@ are absolute character intervals whose cells carry an OSC
-- 8 hyperlink target (independent of styling; a wide glyph's continuation cells
-- carry it too).
expandLineCellsFrom
  :: Int -> Bool -> (Int -> Style) -> Style -> Style
  -> Maybe (Int, Int) -> Bool -> [(Int, Int, Style)] -> [(Int, Int, Color)]
  -> [(Int, Int, Text)]
  -> Int -> Int -> Text -> [(Int, Cell)]
expandLineCellsFrom tabw showWS baseAt selSty wsSty msel selEOL overlays diagOver links i0 d0 line =
  go d0 i0 (T.unpack line)
  where
    inSel i = case msel of Just (s, e) -> i >= s && i < e; Nothing -> False
    overlayAt i = case [ sty | (s, e, sty) <- overlays, i >= s, i < e ] of
                    (sty : _) -> Just sty
                    []        -> Nothing
    diagTint i s = case [ col | (s0, e0, col) <- diagOver, i >= s0, i < e0 ] of
                     (col : _) -> s { styleAttr = styleAttr s .|. attrUndercurl, styleUl = col }
                     []        -> s
    styAt i = diagTint i baseSty
      where baseSty | inSel i   = selSty
                    | otherwise = fromMaybe (baseAt i) (overlayAt i)
    wsAt i  = diagTint i (if inSel i then selSty else wsSty)
    lnkAt i = case [ u | (s, e, u) <- links, i >= s, i < e ] of
                (u : _) -> Just u
                []      -> Nothing
    mkC i ch s = CellL ch s (lnkAt i)
    go dcol _ [] = [ (dcol, Cell ' ' selSty) | selEOL ]
    go dcol i (c : cs)
      | c == '\t' =
          let w = tabw - dcol `mod` tabw
              s = styAt i
              cells = if showWS
                        then (dcol, mkC i '\8594' (wsAt i))
                               : [ (dcol + k, mkC i ' ' s) | k <- [1 .. w - 1] ]
                        else [ (dcol + k, mkC i ' ' s) | k <- [0 .. w - 1] ]
          in cells ++ go (dcol + w) (i + 1) cs
      | isControlChar c =
          let s = styAt i
              cc = take 2 (controlCaret c ++ "  ")
          in (dcol, mkC i (cc !! 0) s) : (dcol + 1, mkC i (cc !! 1) s)
               : go (dcol + 2) (i + 1) cs
      -- A combining mark that reaches here has no glyph in this run to sit
      -- on. At the start of a line it is drawn on a blank cell of its own
      -- ('Width.glyphCells' counts it the same way); anywhere else its glyph
      -- is a tab, a caret pair, or off the window's left edge, and it is
      -- dropped rather than stuck onto whatever happens to be in the cell
      -- before.
      | c >= '\x300', isCombining c =
          if dcol == 0
            then let (marks, rest) = span isCombining cs
                 in glyph ' ' 1 (c : marks) (1 + length marks) rest
            else go dcol (i + 1) cs
      | otherwise =
          let c' = if showWS && c == ' ' then '\183' else c
          in case cs of
               (m : _) | m >= '\x300', isCombining m ->
                 let (marks, rest) = span isCombining cs
                 in glyph c' (max 1 (charWidth c)) marks (1 + length marks) rest
               _ -> glyph c' (max 1 (charWidth c)) [] 1 cs
      where
        -- One glyph: its head cell (carrying any combining marks that follow
        -- it), its continuation cells if it is wide, then the rest. @used@ is
        -- how many characters of the line that was.
        glyph ch w marks used rest =
          let s = styAt i
              hd | null marks = mkC i ch s
                 | otherwise  = CellC ch s (lnkAt i) (T.pack (take maxComb marks))
              cont = [ (dcol + k, mkC i contChar s) | k <- [1 .. w - 1] ]
          in (dcol, hd) : cont ++ go (dcol + w) (i + used) rest

-- | Group the active document's diagnostics by buffer line for the visible
-- window, computed **once per frame** and shared by the squiggle overlay and
-- the gutter tint (scanning all of @edDiags@ per visible row was
-- O(rows × diags) twice over — this is the 'visibleHighlight' discipline).
visibleDiags :: Editor -> Int -> Map.Map Int [Diag]
visibleDiags ed count
  | null (edDiags ed) = Map.empty
  | otherwise =
      Map.fromListWith (flip (++))
        [ (dgLine d, [d]) | d <- edDiags ed
        , dgLine d >= top, dgLine d < top + count ]
  where top = edTop ed

-- | The diagnostic underline spans for one buffer line, given that line's
-- pre-grouped diags (from 'visibleDiags'): character-column spans coloured by
-- severity. Only the text-document draw paths build this; CSV/image/search
-- views never do.
diagOverFor :: Theme -> [Diag] -> Text -> [(Int, Int, Color)]
diagOverFor th onLine line =
  [ (s, e, sevColour th sv) | (s, e, sv) <- diagSpans line onLine ]

-- | Underline colour for a diagnostic severity, from the active theme.
sevColour :: Theme -> Severity -> Color
sevColour th SevError   = thDiagErr th
sevColour th SevWarning = thDiagWarn th
sevColour th SevInfo    = thDiagInfo th

-- | The status-bar text for a diagnostic under the cursor: @"tool: code: msg"@
-- with the code (and its separator) dropped when empty.
diagStatusMsg :: Diag -> String
diagStatusMsg d =
  linName (linterById (dgTool d)) ++ ": "
    ++ (if T.null (dgCode d) then "" else T.unpack (dgCode d) ++ ": ")
    ++ T.unpack (dgMsg d)

-- | The gutter line-number style for buffer line @bl@: the cursor line keeps
-- 'thGutterCur' precedence; otherwise a line carrying any error diag tints red
-- ('thGutterDiag'), any other diag tints the warning colour, and a clean line
-- uses the plain 'thGutter'. The width is never touched (a diag-dependent
-- gutter width would oscillate the wrap width).
gutterStyleFor :: Theme -> Editor -> [Diag] -> Int -> Style
gutterStyleFor th ed onLine bl
  | bl == posLine (edCursor ed) = thGutterCur th
  | otherwise = case map dgSev onLine of
      [] -> thGutter th
      ss | minimum ss == SevError -> thGutterDiag th
         | otherwise              -> (thGutterDiag th) { styleFg = thDiagWarn th }

-- | The URL hyperlink spans of a document line that could be visible in the
-- character window @[from, to)@, with the same length guard as highlighting so
-- a megabyte-long minified line can't dominate a frame.
--
-- Short lines are scanned whole (identical to before, and cheaper than working
-- out a window); past 'urlWindowLine' only the window is scanned, because
-- per-frame cost must follow what is on screen rather than how long the line
-- happens to be.
urlLinksIn :: Int -> Int -> Text -> [(Int, Int, Text)]
urlLinksIn from to line
  | len > maxHlLine      = []
  | len <= urlWindowLine = urlSpans line
  | otherwise            = urlSpansIn from to line
  where len = T.length line

-- Lines at or under this length are scanned for URLs in full.
urlWindowLine :: Int
urlWindowLine = 2000

-- Map a syntax token to a display style (per-theme palette).
tokStyle :: Theme -> Tok -> Style
tokStyle = thTokens

-- The refreshed highlight cache for the visible region (avoids materialising
-- an intermediate Map of visible token runs every frame).
visibleHighlightCache :: Editor -> Int -> Maybe HlCache
visibleHighlightCache ed count = case langForPath (edPath ed) of
  Just lang ->
    let buf   = edBuffer ed
        lastL = min (lineCount buf - 1) (edTop ed + count - 1)
    in Just (refreshHlCacheFor lang (bufLines buf) (edDocSeq ed) (edTop ed) lastL (edHlCache ed))
  Nothing -> Nothing

tokRunsFor :: Maybe HlCache -> Int -> [TokRun]
tokRunsFor Nothing  _  = []
tokRunsFor (Just c) li = hlTokenRuns c li

-- | Bring the editor's highlight-state cache up to date for the current
-- viewport so the render that follows finds it fresh. The driver calls this
-- before each repaint and keeps the returned editor, which is what carries
-- the lexer states across frames; rendering stays correct without it, just
-- slower (the cache would be rebuilt from scratch every frame).
--
-- Only for the views that draw the buffer through the cache (the text area),
-- and the refreshed cache is stored /evaluated/. Both halves matter: the
-- cache is a 'Just' around a call that reads this editor and the previous
-- cache, so a frame that never draws the buffer (a DOCX's reflow or page view,
-- an RTF's formatted view, a PDF, the pager) used to store a thunk that held
-- this frame's whole editor, and the next frame's held that one: a chain of
-- every editor since the document opened, its page scenes included, which
-- also survived closing the document (an untitled buffer never refreshes the
-- cache, so the last thunk was never forced). Measured: 14.7 MB live after
-- closing a five-page DOCX, against 0.2 MB once it is gone.
refreshHighlight :: Editor -> Editor
refreshHighlight ed
  | edSearchMode ed || isJust (edImage ed) || isJust (edCsv ed) || isJust (edRtf ed)
    || isJust (edPdf ed) || isJust (edPager ed) || pageViewOn ed = ed
  | otherwise = case langForPath (edPath ed) of
      Nothing -> ed
      Just lang ->
        let lo    = computeLayout ed
            buf   = edBuffer ed
            lastL = min (lineCount buf - 1) (edTop ed + loTextHeight lo - 1)
            !hc   = refreshHlCacheFor lang (bufLines buf) (edDocSeq ed)
                      (edTop ed) lastL (edHlCache ed)
        in ed { edHlCache = Just hc }

------------------------------------------------------------------------------
-- Menu bar

drawMenuBar :: Theme -> Editor -> Layout -> Surf s -> ST s ()
drawMenuBar th ed lo arr = do
  let cols = loCols lo; rows = loRows lo; r = loMenuRow lo
  fillRow arr cols rows r (thMenuBar th)
  mapM_ draw (menuBarSlots ed)
  where
    cols = loCols lo; rows = loRows lo; r = loMenuRow lo
    active i = edFocus ed == FMenu && msMenuIx (edMenu ed) == i
    draw (i, col, m) = do
      let (disp, mIdx) = parseMnemonic (menuTitle m)
          title = T.unpack disp
          len = length title
          st = if active i then thMenuActive th else thMenuBar th
      putCell arr cols rows r col (Cell ' ' st)
      drawStrU arr cols rows r (col + 1) st mIdx title   -- underline the mnemonic
      putCell arr cols rows r (col + 1 + len) (Cell ' ' st)

------------------------------------------------------------------------------
-- Dropdown

drawDropdown :: Theme -> Editor -> Layout -> Surf s -> ST s ()
drawDropdown th ed lo arr = do
  let cols = loCols lo; rows = loRows lo
      ms = edMenu ed
      mi = msMenuIx ms
      entries = entriesFor ed mi
      accelW = maximum (0 : [ T.length a | MEItem _ a _ <- entries ])
      -- Geometry shared with the mouse hit-testing in Cmedit.Editor.
      (y0, x0, h, innerW) = dropdownGeom ed
  -- box background
  fillRect arr cols rows y0 x0 h (innerW + 2) (thMenuItem th)
  drawBox th arr cols rows y0 x0 h (innerW + 2) (thMenuItem th)
  forM_ (zip [0 ..] entries) $ \(j, e) -> do
    let r = y0 + 1 + j
    case e of
      MESep ->
        drawStr arr cols rows r x0 (thMenuItem th)
          ('\9500' : replicate innerW '\9472' ++ "\9508")
      MEItem lbl accel _ -> do
        let selected = msItemIx ms == j
            st = if selected then thMenuSel th else thMenuItem th
            ast = if selected then thMenuSel th else thMenuAccel th
            (disp, mIdx) = parseMnemonic lbl
        fillRect arr cols rows r (x0 + 1) 1 innerW st
        drawStrU arr cols rows r (x0 + 2) st mIdx (T.unpack disp)
        drawStr arr cols rows r (x0 + 1 + innerW - accelW - 1) ast (T.unpack accel)

-- The explorer's right-click menu: the dropdown's look, anchored at the click
-- ('ctxMenuGeom' is shared with the hit-test).
drawCtxMenu :: Theme -> Editor -> CtxMenu -> Surf s -> ST s ()
drawCtxMenu th ed cm arr = do
  let (rows, cols) = edSize ed
      (y0, x0, h, innerW) = ctxMenuGeom ed cm
      es  = cxEntries cm
      n   = length es
      vis = max 0 (h - 2)
      top = max 0 (min (max 0 (n - vis)) (cxTop cm))
  fillRect arr cols rows y0 x0 h (innerW + 2) (thMenuItem th)
  drawBox th arr cols rows y0 x0 h (innerW + 2) (thMenuItem th)
  when (top > 0 && innerW >= 2) $
    putCell arr cols rows y0 (x0 + innerW) (Cell '\9650' (thMenuAccel th))
  when (top + vis < n && h >= 2 && innerW >= 2) $
    putCell arr cols rows (y0 + h - 1) (x0 + innerW) (Cell '\9660' (thMenuAccel th))
  forM_ (zip [0 .. vis - 1] (drop top es)) $ \(j, e) -> do
    let idx = top + j
        r   = y0 + 1 + j
    case e of
      CtxSep ->
        drawStr arr cols rows r x0 (thMenuItem th)
          ('\9500' : replicate innerW '\9472' ++ "\9508")
      CtxItem lbl hint _ -> do
        let selected = cxSel cm == idx
            st  = if selected then thMenuSel th else thMenuItem th
            ast = if selected then thMenuSel th else thMenuAccel th
        fillRect arr cols rows r (x0 + 1) 1 innerW st
        drawStr arr cols rows r (x0 + 2) st (T.unpack lbl)
        drawStr arr cols rows r (x0 + 1 + innerW - strCells (T.unpack hint) - 1) ast (T.unpack hint)

drawBox :: Theme -> Surf s -> Int -> Int -> Int -> Int -> Int -> Int -> Style -> ST s ()
drawBox _ arr cols rows y0 x0 h w st = do
  let r1 = y0; r2 = y0 + h - 1
      c1 = x0; c2 = x0 + w - 1
  putCell arr cols rows r1 c1 (Cell '\9484' st)   -- ┌
  putCell arr cols rows r1 c2 (Cell '\9488' st)   -- ┐
  putCell arr cols rows r2 c1 (Cell '\9492' st)   -- └
  putCell arr cols rows r2 c2 (Cell '\9496' st)   -- ┘
  forM_ [c1 + 1 .. c2 - 1] $ \c -> do
    putCell arr cols rows r1 c (Cell '\9472' st)
    putCell arr cols rows r2 c (Cell '\9472' st)
  forM_ [r1 + 1 .. r2 - 1] $ \r -> do
    putCell arr cols rows r c1 (Cell '\9474' st)
    putCell arr cols rows r c2 (Cell '\9474' st)

------------------------------------------------------------------------------
-- Image edit toolbar

-- | Image edit mode's toolbar: one row directly above the picture, in the menu
-- bar's colours, laid out by 'Cmedit.ImageEdit.toolbarLayout' (which the
-- mouse hit-test shares). The current tool (and the fill, when on) shows
-- in the active style; the colour swatches are cells painted in their own
-- colours, the current one marked. While a crop frame is being set it is
-- the crop bar instead, its name and Apply in the active style. The bar
-- spans the whole row, like the menu bar above it: over the explorer panel
-- (which starts below it, at 'loTextTop') and the scroll-bar column too, so
-- no cell of the row is left unpainted; the items start where the
-- picture's area does.
drawEditToolbar :: Theme -> Editor -> Layout -> Int -> Surf s -> ST s ()
drawEditToolbar th ed lo r arr = do
  let cols = loCols lo; rows = loRows lo
      x0 = loTextLeft lo
      w = loTextWidth lo
      p = edAnnoPrefs ed
      bar = thMenuBar th
      on = thMenuActive th
      mcb = maybe Nothing (\idoc -> cropBarOf (idAnno idoc)) (edImage ed)
  fillRow arr cols rows r bar
  forM_ (toolbarLayout w p mcb) $ \(c, _, it, lbl, mn) -> do
    let col = x0 + c
    case it of
      TbSwatch rgb ->
        let Rgb cr cg cb = rgb
            Rgb kr kg kb = contrastOn rgb
            st = Style (ColorRGB kr kg kb) (ColorRGB cr cg cb) attrNone
        in drawStr arr cols rows r col st (if rgb == apColor p then "\x2039\x203A" else lbl)
      -- the custom-colour well wears its colour once there is one
      TbCustom | Just rgb <- apCustom p ->
        let Rgb cr cg cb = rgb
            Rgb kr kg kb = contrastOn rgb
            st = Style (ColorRGB kr kg kb) (ColorRGB cr cg cb) attrNone
        in drawStr arr cols rows r col st (if rgb == apColor p then "\x2039#\x203A" else lbl)
      TbSep -> drawStr arr cols rows r col bar lbl
      _ ->
        let active = case it of
              TbTool t    -> t == apTool p
              TbFill      -> apFill p
              TbCropLabel -> True
              TbApply     -> True
              _           -> False
            st = if active then on else bar
        in maybe (drawStr arr cols rows r col st lbl)
                 (\i -> drawStrU arr cols rows r col st i lbl) mn

------------------------------------------------------------------------------
-- Status bar

statusMessage :: Editor -> String
-- The link-hover hint temporarily overlays the message slot while the
-- pointer is on a URL (hovering is the *current* action; any status
-- message is older news and comes back when the pointer moves off).
-- Priority: a URL hover (the current action) tops everything, then a
-- diagnostic under the cursor ("<tool>: <code>: <msg>", code omitted when
-- empty), then the ordinary transient status message.
statusMessage ed = case edHoverUrl ed of
  _ | Just (done,total) <- edSaving ed -> "Saving " ++ show done ++ "/" ++ show total ++ " files…"
  _ | Just b <- edImageBusy ed -> T.unpack (ibNote b)
  Just u  -> "Ctrl+Click to open " ++ T.unpack u
  Nothing -> case diagUnderCursor ed of
    Just d  -> diagStatusMsg d
    Nothing -> T.unpack (edStatus ed)

drawStatus :: Theme -> Editor -> Layout -> Surf s -> ST s ()
drawStatus th ed lo arr = do
  let cols = loCols lo; rows = loRows lo; r = loStatusRow lo
  fillRow arr cols rows r (thStatus th)
  let name = maybe (activeDocName ed) shortName (edPath ed)
      modi = if edModified ed then "\9679 " else "  "   -- ●
      -- (a picture that can be edited is not read-only: it saves as PNG
      -- or JPEG)
      ro   = if edReadOnly ed && not (imageEditable ed) then " [RO]" else ""
      tabs = if fileCount ed > 1
               then "[" ++ show (fileIndex ed) ++ "/" ++ show (fileCount ed) ++ "] "
               else ""
      prefix = " " ++ modi ++ tabs
      left = prefix ++ name ++ ro
      -- The file name is an OSC 8 hyperlink to the file itself (absolute
      -- real paths only — untitled buffers and cmedit:// pseudo-paths give
      -- 'Nothing' and draw plain).
      nameLink = filePathUri =<< edPath ed
      -- The right side (and its clickable zones) comes from the shared
      -- builder in Cmedit.Editor so mouse hit-testing can never disagree.
      right = fst (statusRightInfo ed)
      status = statusMessage ed
  drawStr arr cols rows r 0 (thStatus th) prefix
  drawStrL arr cols rows r (strCells prefix) (thStatus th) nameLink name
  drawStr arr cols rows r (strCells prefix + strCells name) (thStatus th) ro
  -- transient status message just after the filename
  when (not (null status)) $
    -- cut so it stops two cells short of the right-hand zones, instead of
    -- running into them ("Alt+T to reaPage 1/5")
    let start = strCells left + 2
        room = max 0 (cols - strCells right - 2 - start)
        shown | strCells status <= room = status
              | room <= 1 = ""
              | otherwise = takeCells (room - 1) status ++ "\x2026"
    in drawStr arr cols rows r start (thStatusKey th) shown
  drawStr arr cols rows r (max 0 (cols - strCells right)) (thStatus th) right

shortName :: FilePath -> String
shortName = reverse . takeWhile (/= '/') . reverse

------------------------------------------------------------------------------
-- Hint bar (nano-style)

drawHints :: Theme -> Editor -> Layout -> Surf s -> ST s ()
drawHints th ed lo arr = do
  let cols = loCols lo; rows = loRows lo; r = loHintRow lo
  fillRow arr cols rows r (thHint th)
  -- 'hintLayout' places them, the same layout the mouse presses
  -- ('hintPressAt'); 'drawStr' cuts the last one at the edge.
  forM_ (hintLayout cols (hintItems ed)) $ \(c, _, h) -> do
    drawStr arr cols rows r c (thHintKey th) (hintKey h)
    drawStr arr cols rows r (c + strCells (hintKey h) + 1) (thHint th) (hintLabel h)

------------------------------------------------------------------------------
-- Dialog

-- The dialog body layout (DRow, dialogRows, dialogGeom, fieldRowIndex,
-- fieldLineWidth) lives in Cmedit.Editor so the editor can hit-test mouse
-- clicks against it; the renderer just consumes it.

drawDialog :: Theme -> Editor -> Layout -> Dialog -> Surf s -> ST s ()
drawDialog th ed lo d arr = do
  let cols = loCols lo; rows = loRows lo
      (y, x, h, w) = dialogGeom ed d lo
  fillRect arr cols rows y x h w (thDialog th)
  drawBox th arr cols rows y x h w (thDialog th)
  -- Title centred on the top border; the About box colours its wordmark.
  if dlgKind d == DKAbout
    then drawAboutTitle arr cols rows y x w
    else do
      let title = " " ++ T.unpack (dlgTitle d) ++ " "
          tx = x + max 1 ((w - strCells title) `div` 2)
      drawStr arr cols rows y tx (thDialogTitle th) (takeCells (w - 2) title)
  -- The body scrolls when it overflows a short terminal. The scroll offset is
  -- derived purely (from focus) by the same 'dialogScroll' the mouse hit-test
  -- uses, so clicks and drawing never disagree: visible window position @p@
  -- maps to absolute row @p + scroll@, drawn at @y + 1 + p@.
  let rs = dialogRows d
      visible = h - 2
      scroll  = dialogScroll visible d
  forM_ (zip [0 ..] (take visible (drop scroll rs))) $ \(p, dr) -> do
    let r = y + 1 + p
    drawDRow th ed d arr cols rows r (x + 2) (w - 4) dr
  -- Dim scroll markers in the border's right corner when rows are clipped.
  when (scroll > 0) $
    putCell arr cols rows y (x + w - 2) (Cell '\x25B2' (thDialogDim th))
  when (scroll + visible < length rs) $
    putCell arr cols rows (y + h - 1) (x + w - 2) (Cell '\x25BC' (thDialogDim th))
  -- The About box's animated wordmark, overlaid on the blank canvas rows at
  -- the top of its body (frame counter ticked by the event loop).
  when (dlgKind d == DKAbout) $
    forM_ (aboutFrameCells (w - 4) (edAboutTick ed)) $ \((rr, cc), cell) ->
      putCell arr cols rows (y + 1 + rr) (x + 2 + cc) cell
  -- The keyboard card, likewise overlaid on the help dialog's blank canvas.
  when (dlgKind d == DKHelp) $
    forM_ (helpFrameCells (w - 4)) $ \((rr, cc), cell) ->
      putCell arr cols rows (y + 1 + rr) (x + 2 + cc) cell

-- "About CMeDit" on the top border, with the CMeDit wordmark in its brand
-- colours: C / M / D blue, e / t red, i grey (on the dialog's light border).
drawAboutTitle :: Surf s -> Int -> Int -> Int -> Int -> Int -> ST s ()
drawAboutTitle arr cols rows r x0 w =
  let blue = Style Blue White attrBold
      red  = Style Red White attrBold
      grey = Style BrightBlack White attrBold
      lbl  = Style Black White attrBold
      brand = [ ('C', blue), ('M', blue), ('e', red)
              , ('D', blue), ('i', grey), ('t', red) ]
      pre = " About "
      total = length pre + length brand + 1
      sc = x0 + max 0 ((w - total) `div` 2)
  in do
    drawStr arr cols rows r sc lbl pre
    forM_ (zip [0 ..] brand) $ \(i, (ch, st)) ->
      putCell arr cols rows r (sc + length pre + i) (Cell ch st)
    putCell arr cols rows r (sc + length pre + length brand) (Cell ' ' lbl)

drawDRow :: Theme -> Editor -> Dialog -> Surf s -> Int -> Int -> Int -> Int -> Int -> DRow -> ST s ()
drawDRow th _ed d arr cols rows r x innerW dr = case dr of
  DRBlank -> pure ()
  DRMsg m -> drawStr arr cols rows r x (thDialog th) (takeCells innerW (T.unpack m))
  DRField i li visH -> do
    -- One visual line of a (possibly multi-line) field. The value box reuses the
    -- table view's 'cellDisplay': the focused field scrolls vertically to keep the
    -- cursor line shown and horizontally to keep the cursor column shown.
    let Field lbl t cur = dlgFields d !! i
        focused  = dlgFocus d == i
        fst'     = if focused then thFieldFocus th else thField th
        labelW   = textCells lbl + 1
        valStart = x + labelW
        valW     = max 1 (innerW - labelW)
        dispLines = cellDisplay valW visH (if focused then Just cur else Nothing) t
        content   = if li < length dispLines then dispLines !! li else ""
    when (li == 0) $ drawStr arr cols rows r x (thDialog th) (T.unpack lbl ++ " ")
    fillRect arr cols rows r valStart 1 valW fst'
    drawStr arr cols rows r valStart fst' (fitCells valW content)
    -- Mirror the table view's '+': flag a field with more lines than fit.
    when (li == visH - 1 && Csv.cellLineCount t > visH) $
      drawStr arr cols rows r x (thDialog th) "+"
    -- cursor handled separately
    pure ()
  DROption i -> do
    let (lbl, on) = dlgOptions d !! i
        focused = dlgFocus d == length (dlgFields d) + i
        st = if focused then thButtonFocus th else thDialog th
        box = if on then "[x] " else "[ ] "
    drawStr arr cols rows r x st (box ++ T.unpack lbl)
  -- Section header above a choice group: the dialog's title/emphasis style.
  DRHeader hd -> drawStr arr cols rows r x (thDialogTitle th) (T.unpack hd)
  -- A dimmed per-row note (e.g. a linter's availability / install hint),
  -- indented under its owning choice row. No focus highlight on notes.
  DRNote n -> drawStr arr cols rows r (x + choiceIndent + 2) (thDialogDim th) (T.unpack n)
  -- A settings-style choice row: "  Label            \x2039 value \x203a". The
  -- token is compact and right-aligned to the row's right edge (see
  -- 'choiceCols'), so the guillemets always hug the value. The focused row is
  -- highlighted across its whole width.
  DRChoice i -> do
    let ch = dlgChoices d !! i
        base = length (dlgFields d) + length (dlgOptions d)
        focused = dlgFocus d == base + i
        st = if focused then thButtonFocus th else thDialog th
        (open, _valStart, _close) = choiceCols d ch
        val  = if chIx ch >= 0 && chIx ch < length (chValues ch)
                 then T.unpack (chValues ch !! chIx ch) else ""
    fillRect arr cols rows r x 1 innerW st
    drawStr arr cols rows r (x + choiceIndent) st (T.unpack (chLabel ch))
    drawStr arr cols rows r (x + open) st ("\x2039 " ++ val ++ " \x203a")
  DRButtons btns -> do
    let total = sum [ T.length b + 4 | (_, b) <- btns ] + (length btns - 1)
        start = x + max 0 ((innerW - total) `div` 2)
    drawButtons th d arr cols rows r start btns

drawButtons :: Theme -> Dialog -> Surf s -> Int -> Int -> Int -> Int -> [(Int, Text)] -> ST s ()
drawButtons _ _ _ _ _ _ _ [] = pure ()
drawButtons th d arr cols rows r col ((i, b) : rest) = do
  let focused = focusedButton d == Just i
      st = if focused then thButtonFocus th else thButton th
      label = "  " ++ T.unpack b ++ "  "
  drawStr arr cols rows r col st label
  drawButtons th d arr cols rows r (col + length label + 1) rest

------------------------------------------------------------------------------
-- File browser

drawBrowser :: Theme -> Editor -> Surf s -> ST s ()
drawBrowser th ed arr = do
  let (rows, cols) = edSize ed
      (y, x, h, w) = browserBox ed
      dirSty  = Style Blue White attrBold
      selSty  = Style BrightWhite Blue attrNone
      selDir  = Style BrightWhite Blue attrBold
      hdrSty  = Style Black White attrBold
  fillRect arr cols rows y x h w (thDialog th)
  drawBox th arr cols rows y x h w (thDialog th)
  let pick = edBrowserPick ed
      title = if pick then " Open Folder " else " Open File "
      tx = x + (w - length title) `div` 2
  drawStr arr cols rows y tx (thDialogTitle th) title
  case edBrowser ed of
    Nothing -> drawStr arr cols rows (y + 2) (x + 2) (thDialog th) "Loading\x2026"
    Just br -> do
      -- Header: the current root directory path (clipped on the left).
      drawStr arr cols rows (y + 1) (x + 2) hdrSty (ellipsizeLeft (w - 4) (fnPath (brRoot br)))
      -- Tree rows.
      let treeTop = y + 2
          vh = browserTreeHeight ed
          allRows = Br.visibleRows br
          shown = take vh (drop (brTop br) allRows)
      forM_ (zip [0 ..] shown) $ \(i, (depth, node)) -> do
        let r = treeTop + i
            idx = brTop br + i
            selected = idx == brSelected br
            indent = depth * 2
            marker
              | fnParent node                   = "\x2191 "    -- up arrow for ".."
              | fnIsDir node && fnExpanded node = "\x25be "    -- down triangle
              | fnIsDir node                    = "\x25b8 "    -- right triangle
              | otherwise                       = "  "
            suffix  = if fnIsDir node && not (fnParent node) then "/" else ""
            nameStr = T.unpack (fnName node) ++ suffix
            rowSty  = if selected then selSty else thDialog th
            nameSty
              | selected   = if fnIsDir node then selDir else selSty
              | fnIsDir node = dirSty
              | otherwise  = thDialog th
            startCol = x + 2 + indent
            avail = w - 4 - indent - length marker
        fillRect arr cols rows r (x + 1) 1 (w - 2) rowSty
        drawStr arr cols rows r startCol rowSty marker
        drawStr arr cols rows r (startCol + length marker) nameSty (takeCells (max 0 avail) nameStr)
      -- Footer hint.
      let act = if edBrowserPick ed then "\x21b5 open folder" else "\x21b5 open"
          hint = " \x2191\x2193 move   \x2192 expand   \x2190 up   " ++ act
                 ++ "   . hidden   Esc cancel "
      drawStr arr cols rows (y + h - 2) (x + 2) hdrSty (take (w - 4) hint)

-- Clip a string to width, keeping the right-hand (most specific) end.
ellipsizeLeft :: Int -> String -> String
ellipsizeLeft maxw s
  | strCells s <= maxw = s
  | maxw <= 1          = takeCells maxw s
  | otherwise          = '\x2026' : dropCellsEnd (maxw - 1) s

------------------------------------------------------------------------------
-- Go-to-definition picker

-- The modal list of definition sites ('defPickGeom' supplies the box; the
-- Editor's mouse hit-testing uses the same geometry).
drawDefPick :: Theme -> Editor -> DefPick -> Surf s -> ST s ()
drawDefPick th ed dp arr = do
  let (rows, cols) = edSize ed
      (y, x, h, w) = defPickGeom ed
      vh = max 1 (h - 3)
      selSty = Style BrightWhite Blue attrNone
      dimSty = Style BrightBlack White attrNone
  fillRect arr cols rows y x h w (thDialog th)
  drawBox th arr cols rows y x h w (thDialog th)
  let title = " Definitions of \x2018" ++ T.unpack (dpName dp) ++ "\x2019 "
      tx = x + max 1 ((w - strCells title) `div` 2)
  drawStr arr cols rows y tx (thDialogTitle th) (takeCells (w - 2) title)
  let items = dpItems dp
      shown = take vh (drop (dpTop dp) items)
      innerW = w - 2
      pathW  = min 44 (max 16 (innerW * 2 `div` 5))
  if null items
    then drawStr arr cols rows (y + 1) (x + 2) (thDialog th)
           (if dpRunning dp then "Searching\x2026" else "No definitions found")
    else forM_ (zip [0 ..] shown) $ \(i, it) -> do
      let r = y + 1 + i
          selected = dpTop dp + i == dpSel dp
          sty = if selected then selSty else thDialog th
          loc = makeRelative (dpRoot dp) (diPath it) ++ ":" ++ show (diLine it + 1)
          snippet = T.unpack (T.map detab (T.strip (diText it)))
          row = " " ++ fitCells pathW (ellipsizeLeft pathW loc) ++ " \x2502 " ++ snippet
      drawStr arr cols rows r (x + 1) sty (fitCells innerW row)
  let n = length items
      more | dpRunning dp = "searching\x2026  "
           | otherwise    = show n ++ " definition" ++ (if n == 1 then "" else "s") ++ "  "
      hint = " " ++ more ++ "\x21b5 open   \x2191\x2193 move   Esc cancel "
  drawStr arr cols rows (y + h - 2) (x + 1) dimSty (fitCells (w - 2) hint)
  where
    detab c = if c == '\t' then ' ' else c

-- The Ctrl+P quick-open palette: a query input over a ranked file list, with
-- the fuzzy-matched characters emphasised.
drawQuickOpen :: Theme -> Editor -> QuickOpen -> Surf s -> ST s ()
drawQuickOpen th ed qo arr = do
  let (rows, cols) = edSize ed
      (y, x, h, w) = quickOpenGeom ed
      vh = max 1 (h - 4)
      selSty = Style BrightWhite Blue attrNone
      dimSty = Style BrightBlack White attrNone
      innerW = w - 2
  fillRect arr cols rows y x h w (thDialog th)
  drawBox th arr cols rows y x h w (thDialog th)
  let title = if qoWindows qo then " Switch Documents " else if Q.qoCommandMode qo then " Command Palette " else " Go to File "
      tx = x + max 1 ((w - length title) `div` 2)
  drawStr arr cols rows y tx (thDialogTitle th) title
  -- Query input: "> query", scrolled so the cursor stays visible.
  let SField qtext qcur = qoField qo
      valW = max 1 (w - 6)
      (off, _) = inputWindow valW qcur (T.unpack qtext)
  drawStr arr cols rows (y + 1) (x + 2) (thDialog th)
    ("> " ++ fitCells valW (T.unpack (T.drop off qtext)))
  -- Ranked results; matched characters bold+underlined for scannability.
  let items = take vh (drop (qoTop qo) (qoMatches qo))
  if null (qoMatches qo)
    then drawStr arr cols rows (y + 2) (x + 2) dimSty
           (if qoRunning qo then "Scanning\x2026" else "No matching files")
    else forM_ (zip [0 ..] items) $ \(i, (_, path, ps)) -> do
      let r = y + 2 + i
          selected = qoTop qo + i == qoSel qo
          sty = if selected then selSty else thDialog th
          emph = sty { styleAttr = styleAttr sty .|. attrBold .|. attrUnderline }
          disp = ' ' : T.unpack path
      drawStyledW arr cols rows r (x + 1) innerW sty
        [ (ch, if (k - 1) `elem` ps then emph else sty) | (k, ch) <- zip [0 :: Int ..] disp ]
  -- Footer: match count / walk progress + key hints.
  let n = qoTotal qo
      cmdMode = Q.qoCommandMode qo
      state | qoWindows qo = show n ++ " documents  "
            | cmdMode      = show n ++ " command" ++ (if n == 1 then "" else "s") ++ "  "
            | qoRunning qo = "scanning\x2026  "
            | qoTrunc qo   = show n ++ " matches (first 50,000 files)  "
            | otherwise    = show n ++ " match" ++ (if n == 1 then "" else "es") ++ "  "
      hint = " " ++ state ++ (if cmdMode && not (qoWindows qo) then "\x21b5 run " else "\x21b5 open ")
               ++ "  \x2191\x2193 move   Esc cancel "
  drawStr arr cols rows (y + h - 2) (x + 1) dimSty
    (take innerW (hint ++ repeat ' '))

-- The Ctrl+Space completion popup: a compact list anchored at the prefix,
-- selected row highlighted, prefix part dimmed for scannability.
drawComplete :: Theme -> Editor -> Complete -> Surf s -> ST s ()
drawComplete th ed cp arr = do
  let (rows, cols) = edSize ed
      (y, x, h, w) = completeGeom ed cp
      items = take h (drop (cpTop cp) (cpItems cp))
      plen = T.length (cpPrefix cp)
  forM_ (zip [0 ..] items) $ \(i, wtxt) -> do
    let r = y + i
        selected = cpTop cp + i == cpSel cp
        sty = if selected then thMenuSel th else thMenuItem th
        preSty = sty { styleAttr = styleAttr sty .|. attrBold }
        disp = ' ' : T.unpack wtxt
    drawStyledW arr cols rows r x w sty
      [ (ch, if k >= 1 && k <= plen then preSty else sty) | (k, ch) <- zip [0 :: Int ..] disp ]

------------------------------------------------------------------------------
-- File explorer panel (workspace sidebar)

------------------------------------------------------------------------------
-- The terminal panel (plan 0046)

-- | The panel under the document: a header in the menu bar's colours
-- ('termHeaderSegs', which the mouse hit-tests too), then the active
-- terminal's grid as its emulator renders it ('vtViewCells'), the selection
-- over it, its scroll bar, and the cursor. Focused, the cursor is the
-- terminal's own ('computeCursor'); unfocused it is drawn as a dim reverse
-- cell. The panel spans the whole width, under the explorer too.
drawTermPanel :: Theme -> Editor -> Layout -> Surf s -> ST s ()
drawTermPanel th ed lo arr = do
  let cols = loCols lo; rows = loRows lo
      top = loPanelTop lo
      hdr = thMenuBar th
      focused = edFocus ed == FTerm
      tp = edTerm ed
      segStyle seg = case hsItem seg of
        HTab i | i == tpActive tp -> if focused then thMenuActive th else hdr { styleAttr = attrBold .|. attrUnderline }
        -- a running command's figures stand out; an idle shell's directory is dim
        HInfo | take 1 (hsText seg) == "\x25cf" -> hdr
        HInfo -> hdr { styleAttr = attrDim }
        HKey  -> thStatusKey th
        HTab _ -> hdr
        _     -> hdr { styleAttr = attrBold }
  fillRow arr cols rows top hdr
  forM_ (termHeaderSegs ed) $ \seg -> drawStr arr cols rows top (hsCol seg) (segStyle seg) (hsText seg)
  case (activeTerm tp, termGridOf lo) of
    (Just t, Just (gRows, gCols)) -> do
      let scr = displayScreen t
          off = displayScroll t
          (_, vCols) = vtSize scr
          sel = tmSel t >>= selBounds scr
          blank = Cell ' ' (thText th)
          gut = loTermGutter lo
          marks = termGutterMarks t gRows
      forM_ [0 .. gRows - 1] $ \r -> do
        let sr = top + 1 + r
            cells = take gCols (vtViewCells scr off r)
            absL = liveTop scr - min (maxScrollOf scr) off + r
            span' = sel >>= selSpanOn vCols absL
            hov = termHoverSpan ed t r
        forM_ (zip [0 ..] cells) $ \(c, cell0) -> do
          -- the child's OSC 8 targets stay here (plan 0046 §9): the
          -- hyperlink is the panel's to follow ('termLinkAt'), never
          -- passed on to the real terminal
          let cell = cell0 { cellLink = Nothing }
              inSel = maybe False (\(a, b) -> c >= a && c < b) span'
              inHov = maybe False (\(a, b) -> c >= a && c < b) hov
              st | inSel = thSelection th
                 | otherwise = cellStyle cell
              st' = if inHov then st { styleAttr = styleAttr st .|. attrUnderline } else st
          putCell arr cols rows sr (c + gut) cell { cellStyle = st' }
        forM_ [length cells .. gCols - 1] $ \c -> putCell arr cols rows sr (c + gut) blank
        -- the command-mark gutter
        when (gut > 0) $ putCell arr cols rows sr 0 $ case [ (g, f) | (mr, g, f) <- marks, mr == r ] of
          ((g, f) : _) -> Cell g (Style (case f of Just True -> Red; Just False -> Green; Nothing -> Yellow)
                                        (styleBg (thText th)) attrBold)
          [] -> blank
      -- Pictures its programs showed (sixel, kitty graphics) as half-block
      -- cells, unless the real terminal draws their pixels over the grid
      -- ('termGfxActive'; the driver's 'termGfxOverlay').
      unless (termGfxActive ed) $ forM_ (drawnPlaces (gRows, gCols) (vtViewPlaces scr off)) $ \(vt, pl) ->
        forM_ (vtImage scr (vpImg pl)) $ \img ->
        forM_ [max 0 (negate vt) .. min (vpRows pl) (gRows - vt) - 1] $ \j ->
          forM_ [0 .. min (vpCols pl) (gCols - vpCol pl) - 1] $ \i ->
            when (IntSet.notMember (j * vpCols pl + i) (vpErased pl)) $ do
              let (tc, bc) = halfBlockAt img pl i j
                  ix = (top + 1 + vt + j) * cols + vpCol pl + i + gut
              cell <- readArray arr ix
              -- a picture placed below the text (z < 0) leaves the text be
              let under = vpZ pl < 0 && cellChar cell /= ' '
                  bg0 = styleBg (cellStyle cell)
                  st f b = Style f b attrNone
              unless (under || (tc < 0 && bc < 0)) $ writeArray arr ix $
                if | tc < 0 -> Cell '\x2584' (st (rgbOf bc) bg0)
                   | bc < 0 -> Cell '\x2580' (st (rgbOf tc) bg0)
                   | otherwise -> Cell '\x2580' (st (rgbOf tc) (rgbOf bc))
      -- The cursor of a terminal that does not have the keys: a dim block.
      case vtCursor scr of
        Just (cr, cc) | not focused, termAlive t, vmCursorVisible (vtModes scr)
                      , cr + min off (maxScrollOf scr) < gRows, cc < gCols -> do
          let sr = top + 1 + cr + min off (maxScrollOf scr)
              i = sr * cols + cc + gut
          when (sr < rows) $ do
            cell <- readArray arr i
            let st = cellStyle cell
            writeArray arr i cell { cellStyle = st { styleAttr = styleAttr st .|. attrReverse .|. attrDim } }
        _ -> pure ()
      maybe (pure ()) (drawVScroll th arr cols rows) (termScrollBar ed)
      -- failed commands, marked on the scroll bar
      case termScrollBar ed of
        Just (bc, _, _, _, _) -> forM_ (termFailMarks ed) $ \br -> do
          let i = br * cols + bc
          cell <- readArray arr i
          writeArray arr i cell { cellStyle = (cellStyle cell) { styleFg = Red } }
        Nothing -> pure ()
    (Nothing, Just (gRows, _)) ->
      forM_ [0 .. gRows - 1] $ \r -> fillRow arr cols rows (top + 1 + r) (thText th)
    _ -> pure ()

-- | A half-block colour ('halfBlockAt', @0xRRGGBB@) as a cell colour.
rgbOf :: Int -> Color
rgbOf v = ColorRGB (fromIntegral (v `shiftR` 16)) (fromIntegral (v `shiftR` 8)) (fromIntegral v)

drawExplorer :: Theme -> Editor -> Layout -> Surf s -> ST s ()
drawExplorer th ed lo arr
  | cl <= 0   = pure ()
  | edExpCollapsed ed = drawExplorerStrip th ed lo arr
  | otherwise = drawExplorerPanel th ed lo arr
  where cl = loContentLeft lo

-- The collapsed single-column strip: click anywhere to expand.
drawExplorerStrip :: Theme -> Editor -> Layout -> Surf s -> ST s ()
drawExplorerStrip th _ed lo arr = do
  let cols = loCols lo; rows = loRows lo
      ptop = loTextTop lo; ph = loTextHeight lo
      sty = thMenuBar th
  forM_ [ptop .. ptop + ph - 1] $ \r -> putCell arr cols rows r 0 (Cell ' ' sty)
  putCell arr cols rows ptop 0 (Cell '\xbb' sty)   -- » : expand

-- | A coarse file-type classification (by extension) used to tint file names
-- in the explorer and flag the images we can display. Purely a display hint;
-- actual openability is still decided by content when a file is opened.
data FileKind
  = FKImage    -- ^ a raster image the viewer can display
  | FKCode     -- ^ a source language we highlight/lint
  | FKMarkup   -- ^ Markdown / HTML / XML
  | FKData     -- ^ JSON / YAML / TOML / INI / CSV and friends
  | FKBinary   -- ^ a known opaque/binary blob we cannot open as text
  | FKPlain    -- ^ anything else (treated as plain text)
  deriving (Eq, Show)

-- | Extensions of raster images the viewer can decode ('Cmedit.Image'). Kept in
-- step with the magic-byte sniffer there — this is only the explorer's hint.
imageExtensions :: [String]
imageExtensions =
  ["png","jpg","jpeg","gif","bmp","webp","jxl","ppm","pgm","pbm","pnm"
  -- vector pictures: they open in the image view too (as a derived picture of
  -- their source text)
  ,"svg","svgz"]

fileKind :: FilePath -> FileKind
fileKind path
  | ext `elem` imageExtensions            = FKImage
  | Just lang <- langForPath (Just path)  = case lang of
      Markdown -> FKMarkup
      HTML     -> FKMarkup
      JSON     -> FKData
      YAML     -> FKData
      TOML     -> FKData
      INI      -> FKData
      CSV      -> FKData
      -- An archive is no longer a blob we refuse: it opens as its listing.
      Archive  -> FKData
      _        -> FKCode
  | S.binaryExtension path                = FKBinary
  | otherwise                             = FKPlain
  where ext = map toLower (drop 1 (takeExtension path))

-- | Name colour for a file kind against the panel background (unopened files;
-- open/active/modified files keep their state colour). Binary blobs are dimmed
-- so they read as "nothing to open here".
fileKindStyle :: Theme -> FileKind -> Style
fileKindStyle th k = case k of
  FKImage  -> Style Magenta Default attrNone
  FKCode   -> Style Green   Default attrNone
  FKMarkup -> Style Cyan    Default attrNone
  FKData   -> Style Yellow  Default attrNone
  FKBinary -> Style BrightBlack Default attrNone
  FKPlain  -> thText th

-- | The leading glyph for a file kind (only images get one for now), or a space.
fileKindIcon :: FileKind -> Char
fileKindIcon FKImage = '\x274f'   -- ❏ : a displayable image
fileKindIcon _       = ' '

-- The expanded panel: a header (folder name + collapse/close buttons), the
-- directory tree with open/modified/disk-changed decorations, and a divider.
drawExplorerPanel :: Theme -> Editor -> Layout -> Surf s -> ST s ()
drawExplorerPanel th ed lo arr = do
  let cols = loCols lo; rows = loRows lo
      cl   = loContentLeft lo
      ptop = loTextTop lo; ph = loTextHeight lo
      dividerCol = cl - 1
      pcw  = cl - 1                         -- panel content width (excl. divider)
      hdrSty   = thMenuBar th
      btnSty   = (thMenuBar th) { styleAttr = attrBold }
      divSty   = Style BrightBlack Default attrNone
      focused  = edFocus ed == FExplorer
      closeCol = explorerCloseCol lo
      collCol  = explorerCollapseCol lo
  -- Divider down the full height of the panel.
  forM_ [ptop .. ptop + ph - 1] $ \r -> putCell arr cols rows r dividerCol (Cell '\x2502' divSty)
  -- Header bar: folder name + « collapse + ✕ close.
  fillRect arr cols rows ptop 0 1 pcw hdrSty
  drawStr arr cols rows ptop 1 hdrSty (takeCells (max 0 (collCol - 2)) (explorerRootName ed))
  putCell arr cols rows ptop collCol  (Cell '\xab' btnSty)    -- «
  putCell arr cols rows ptop closeCol (Cell '\x2715' btnSty)  -- ✕
  -- Tree.
  case edExplorer ed of
    Nothing -> pure ()
    Just br -> do
      let treeTop = ptop + 1
          vh = explorerTreeHeight ed
          allRows = Br.visibleRows br
          shown = take vh (drop (brTop br) allRows)
      forM_ (zip [0 ..] shown) $ \(i, (depth, node)) -> do
        let r = treeTop + i
            idx = brTop br + i
            selected = idx == brSelected br
            isDir = fnIsDir node
            indent = depth * 2
            path = fnPath node
            kind = if isDir then FKPlain else fileKind path
            fmk  = if isDir then Nothing else fileMarkFor ed path
            open = isJust fmk
            modi = maybe False fmModified fmk
            disk = maybe False fmDiskChanged fmk
            active = maybe False fmActive fmk
            markCh | isDir && fnExpanded node = '\x25be'   -- ▾
                   | isDir                    = '\x25b8'   -- ▸
                   | otherwise                = ' '
            nameStr = T.unpack (fnName node) ++ (if isDir then "/" else "")
            tooBig  = not isDir && maybe False (> maxOpenBytes) (fnSize node)
            dropRow = explorerDropRow ed == Just idx   -- a drag's drop target (plan 0050)
            cut = not (fnParent node) && FO.clipIsCut (edFileClip ed) path
            selSty | dropRow   = thFindMatch th
                   | focused   = Style BrightWhite Blue attrNone
                   | otherwise = Style BrightWhite BrightBlack attrNone
            rowSty = if selected || dropRow then selSty else thText th
            nameSty
              | dropRow    = selSty { styleAttr = if isDir then attrBold else attrNone }
              | cut && selected = selSty { styleAttr = attrDim }
              | cut        = Style BrightBlack Default attrDim   -- cut: dimmed until pasted
              | selected   = selSty { styleAttr = if isDir || active then attrBold else attrNone }
              | tooBig     = Style BrightBlack Default attrNone   -- too large to edit: dimmed
              | isDir      = Style Blue Default attrBold
              | active     = Style BrightWhite Default attrBold
              | modi       = Style Yellow Default attrNone
              | open       = Style BrightWhite Default attrNone
              | otherwise  = fileKindStyle th kind   -- tint unopened files by type
            statusCh | disk = '\x25c6'   -- ◆ changed on disk since opened
                     | modi = '\x25cf'   -- ● unsaved edits
                     | otherwise = ' '
            statusSty = case () of
              _ | selected  -> selSty
                | disk      -> Style Cyan Default attrNone
                | modi      -> Style Yellow Default attrNone
                | otherwise -> thText th
            -- Size label for large files, right-aligned before the status char.
            sizeStr = case fnSize node of
                        Just sz | not isDir && sz >= sizeLabelThreshold -> shortSize sz
                        _ -> ""
            statusCol = pcw - 1
            sizeCol = if null sizeStr then statusCol else statusCol - 1 - length sizeStr
            sizeSty | selected  = selSty
                    | tooBig    = Style Red Default attrNone
                    | otherwise = Style BrightBlack Default attrNone
            startCol = indent + 1
            nameCol  = startCol + 2
            avail    = max 0 (sizeCol - nameCol)
        fillRect arr cols rows r 0 1 pcw rowSty
        putCell arr cols rows r startCol (Cell markCh rowSty)
        -- Type glyph in the leading indicator column (where a directory's
        -- arrow goes), so image rows read like "❏ name" beside "▸ folder".
        -- Currently only displayable images get one.
        let iconCh  = fileKindIcon kind
            iconSty | selected  = selSty
                    | otherwise = fileKindStyle th kind
        when (iconCh /= ' ' && startCol < sizeCol) $
          putCell arr cols rows r startCol (Cell iconCh iconSty)
        -- The name is an OSC 8 hyperlink to the file/folder, so a
        -- terminal that supports links lets Ctrl+Click open it in the OS.
        drawStrL arr cols rows r nameCol nameSty (filePathUri path) (takeCells avail nameStr)
        drawStr arr cols rows r sizeCol sizeSty sizeStr
        putCell arr cols rows r statusCol (Cell statusCh statusSty)

------------------------------------------------------------------------------
-- Workspace search view (find/replace in files)

drawSearch :: Theme -> SearchState -> Layout -> Surf s -> ST s ()
drawSearch th ss lo arr = do
  let cols = loCols lo; rows = loRows lo
      (top, left, h, w) = searchRegion lo
      baseSty  = thText th
      hls      = S.headerLines ss
      hh       = length hls
  -- Blank the whole region first.
  fillRect arr cols rows top left h w baseSty
  -- Header lines.
  forM_ (zip [0 ..] hls) $ \(i, hl) ->
    drawSearchHeader th ss arr cols rows (top + i) left w hl
  -- Results (scrolling).
  let resTop = top + hh
      resH   = max 0 (h - hh)
      allRows = S.resultRows ss
      shown  = take resH (drop (ssTop ss) allRows)
      curRow = S.cursorRowInResults ss
  forM_ (zip [0 ..] shown) $ \(i, srow) -> do
    let r = resTop + i
        idx = ssTop ss + i
        selected = curRow == Just idx
    drawResultRow th ss arr cols rows r left w srow selected

-- One fixed header line of the search view.
drawSearchHeader :: Theme -> SearchState -> Surf s -> Int -> Int -> Int -> Int -> Int -> HLine -> ST s ()
drawSearchHeader th ss arr cols rows r left w hl = case hl of
  HLScope -> do
    let sty = thStatus th
        spin | ssRunning ss = [spinnerFrames !! (ssSpin ss `mod` length spinnerFrames), ' ']
             | otherwise    = "\x2315 "         -- ⌕
        rootNm = let p = ssRoot ss; nm = shortName p in if null nm then p else nm
        title = " " ++ spin ++ "SEARCH  " ++ rootNm
    fillRect arr cols rows r left 1 w sty
    drawStr arr cols rows r left sty (fitCells w title)
  HLFind    -> drawSearchField th ss arr cols rows r left w SFFind "Find"
  HLReplace -> drawSearchField th ss arr cols rows r left w SFReplace "Replace"
  HLInclude -> drawSearchField th ss arr cols rows r left w SFInclude "Files"
  HLExclude -> drawSearchField th ss arr cols rows r left w SFExclude "Excl"
  HLSummary -> do
    let msg | S.staleResults ss = "Search changed — press Enter in Find to refresh before replacing"
            | ssRunning ss = T.unpack (ssMessage ss) ++ "searching\x2026 (" ++ show (ssScanned ss) ++ " scanned)"
            | T.null (ssMessage ss) && not (ssSearched ss) = "Enter a term and press Enter"
            | otherwise    = T.unpack (ssMessage ss)
        sty = Style BrightBlack Default attrNone
    drawStr arr cols rows r left sty (takeCells w (" " ++ msg))
  HLDivider ->
    forM_ [left .. left + w - 1] $ \c -> putCell arr cols rows r c (Cell '\x2500' (Style BrightBlack Default attrNone))

-- Draw a labelled, editable field row (with focus highlight, controls, scroll).
drawSearchField :: Theme -> SearchState -> Surf s -> Int -> Int -> Int -> Int -> Int -> SearchField -> String -> ST s ()
drawSearchField th ss arr cols rows r left w fld label = do
  let labelSty = Style BrightBlack Default attrNone
      focused  = S.focusedField ss == Just fld
      fst'     = if focused then thFieldFocus th else thField th
      (SField t cur) = fieldOf fld ss
      vcol     = left + searchFieldValueCol
      (valW, ctls) = fieldValueWidth ss left w fld
      -- horizontal scroll so the cursor stays visible when focused
      off      = if focused then fst (inputWindow valW cur (T.unpack t)) else 0
      shownTxt = takeCells valW (T.unpack (T.drop off t))
      placeholder = case fld of
        SFFind    | T.null t -> "text to find \x2014 press Enter to search"
        SFReplace | T.null t -> "replacement text \x2014 Alt+R replaces all"
        SFInclude | T.null t -> "include, e.g. *.hs, src/**"
        SFExclude | T.null t -> "exclude, e.g. *.min.js, docs/**"
        _ -> ""
  -- label
  drawStr arr cols rows r (left + 1) labelSty (take (searchFieldValueCol - 1) (label ++ repeat ' '))
  -- value box
  fillRect arr cols rows r vcol 1 valW fst'
  if null shownTxt && not (null placeholder)
    then drawStr arr cols rows r vcol (fst' { styleFg = BrightBlack }) (takeCells valW placeholder)
    else drawStr arr cols rows r vcol fst' (fitCells valW shownTxt)
  -- controls (Find line: Aa/W/toggle; Replace line: [Replace All])
  mapM_ (\(c, s, ctl) -> drawStr arr cols rows r c (ctlStyle th ss ctl) s) ctls

-- The controls to draw on a field row, and the value-box width left over.
fieldValueWidth :: SearchState -> Int -> Int -> SearchField -> (Int, [(Int, String, SearchCtl)])
fieldValueWidth _ left w SFFind =
  let ctls = findLineCtls left w
      firstC = case ctls of ((c, _, _) : _) -> c; [] -> left + w
  in (max 4 (firstC - 1 - (left + searchFieldValueCol)), ctls)
fieldValueWidth ss left w SFReplace =
  let start = left + w - length replaceAllLabel
      ctls  = [(start, replaceAllLabel, CtlReplaceAll)]
      shown = if ssShowReplace ss then ctls else []
      right = if ssShowReplace ss then start else left + w
  in (max 4 (right - 1 - (left + searchFieldValueCol)), shown)
fieldValueWidth _ left w _ = (max 4 (left + w - 1 - (left + searchFieldValueCol)), [])

ctlStyle :: Theme -> SearchState -> SearchCtl -> Style
ctlStyle _ ss ctl = case ctl of
  CtlCase       -> if ssCase ss then onSty else offSty
  CtlWord       -> if ssWord ss then onSty else offSty
  CtlRegex      -> if ssRegex ss then onSty else offSty
  CtlDocs       -> if ssDocs ss then onSty else offSty
  CtlReplToggle -> if ssShowReplace ss then onSty else offSty
  -- The Replace All button reverses to blue when it holds keyboard focus.
  CtlReplaceAll -> if S.focusedReplaceAll ss then Style BrightWhite Blue attrBold
                                             else Style Black Cyan attrBold
  where onSty  = Style Black Cyan attrBold
        offSty = Style BrightBlack Default attrNone

fieldOf :: SearchField -> SearchState -> SField
fieldOf SFFind    = ssFind
fieldOf SFReplace = ssReplace
fieldOf SFInclude = ssInclude
fieldOf SFExclude = ssExclude

-- A results row: a file header or a matching line.
drawResultRow :: Theme -> SearchState -> Surf s -> Int -> Int -> Int -> Int -> Int -> SRow -> Bool -> ST s ()
drawResultRow th ss arr cols rows r left w srow selected = do
  let selSty = Style BrightWhite Blue attrNone
      rowBg  = if selected then selSty else thText th
  fillRect arr cols rows r left 1 w rowBg
  case srow of
    SRFile fi -> case Seq.lookup fi (ssResults ss) of
      Just fr -> do
        let chev = if frCollapsed fr then '\x25b8' else '\x25be'   -- ▸ / ▾
            nm   = shortName (frPath fr)
            dir  = relPathTo (ssRoot ss) (frPath fr)
            cnt  = S.fileMatchCount fr
            -- A document result says so on its header row: its matches are
            -- addressed by page/chapter/sheet rather than by line, and it
            -- cannot be replaced in.
            kindS = maybe "" (\k -> " " ++ S.docKindName k) (frDoc fr)
            cntS = show cnt ++ (if frTruncated fr then "+" else "") ++ kindS
            nmSty  = if selected then selSty { styleAttr = attrBold } else Style BrightWhite Default attrBold
            dirSty = if selected then selSty else Style BrightBlack Default attrNone
            cntSty = if selected then selSty else Style BrightBlack Default attrNone
            cntCol = left + w - strCells cntS - 1
        putCell arr cols rows r (left + 1) (Cell chev rowBg)
        -- The file header is an OSC 8 hyperlink to the matched file.
        drawStrL arr cols rows r (left + 3) nmSty (filePathUri (frPath fr))
                 (takeCells (max 0 (cntCol - (left + 3) - 1)) nm)
        let dirCol = left + 3 + strCells nm + 1
        when (dirCol < cntCol) $
          drawStr arr cols rows r dirCol dirSty (takeCells (max 0 (cntCol - dirCol - 1)) dir)
        drawStr arr cols rows r cntCol cntSty cntS
      _ -> pure ()
    SRMatch fi mi -> case Seq.lookup fi (ssResults ss) of
      Just fr -> case drop mi (frMatches fr) of
        (m : _) -> do
          let -- For a document, the line number is meaningless (the view's rows
              -- are a function of the window width), so the unit the view can
              -- navigate to is shown in its place. Widening the gutter for a
              -- document keeps the labels from clipping, and is consistent
              -- within a file group because every match in one has the same
              -- kind of label.
              lnS  = maybe (show (mLine m + 1)) (T.unpack . snd) (mUnit m)
              gutW = if isJust (frDoc fr) then 8 else 6
              lnCol = left + 4
              lnSty = if selected then selSty else Style BrightBlack Default attrNone
              txtCol = left + 4 + gutW
              availT = max 1 (w - (txtCol - left) - 1)
              cols0  = mCols m
              firstC = case cols0 of ((c, _) : _) -> c; [] -> 0
              -- auto-scroll to the first match, plus the user's manual pan
              scroll = ssLeft ss + (if firstC >= availT then firstC - availT `div` 2 else 0)
              snip   = displaySnippet (mText m)
              seg    = drop scroll snip
              hiSty  = if selected then selSty { styleAttr = attrBold, styleFg = BrightYellow }
                                   else Style Black Yellow attrNone
              inMatch col = any (\(c, l) -> col >= c && col < c + l) cols0
          drawStr arr cols rows r lnCol lnSty (fitCells (gutW - 1) lnS)
          drawStyledW arr cols rows r txtCol availT rowBg
            [ (ch, if inMatch (scroll + k) then hiSty else rowBg) | (k, ch) <- zip [0 :: Int ..] seg ]
        _ -> pure ()
      _ -> pure ()

-- Replace control chars (tabs etc.) with spaces so a snippet stays 1 char/cell
-- and match columns keep lining up.
displaySnippet :: Text -> String
displaySnippet = map (\c -> if c < ' ' then ' ' else c) . T.unpack

-- Path of a file relative to the search root (for the dimmed directory hint).
relPathTo :: FilePath -> FilePath -> String
relPathTo root p =
  let r = if not (null root) && last root == '/' then root else root ++ "/"
      rel = if r `isPrefixList` p then drop (length r) p else p
      d = reverse (dropWhile (/= '/') (reverse rel))
  in if null d then "" else init d   -- directory part, without trailing slash
  where isPrefixList a b = take (length a) b == a

------------------------------------------------------------------------------
-- Loading spinner (shown while a large file loads off the main thread)

drawLoading :: Theme -> Editor -> Layout -> (String, Int) -> Surf s -> ST s ()
drawLoading th _ed lo (name, frame) arr = do
  let cols = loCols lo; rows = loRows lo
      spin = spinnerFrames !! (frame `mod` length spinnerFrames)
      label = spin : "  Loading " ++ name ++ "\x2026"
      w = min (cols - 2) (max 24 (strCells label + 4))
      h = 3
      x = max 0 ((cols - w) `div` 2)
      y = max 0 ((rows - h) `div` 2)
      sty = thDialog th
  fillRect arr cols rows y x h w sty
  drawBox th arr cols rows y x h w sty
  drawStr arr cols rows (y + 1) (x + 2) sty (takeCells (w - 4) label)

------------------------------------------------------------------------------
-- CSV table view

-- Columns visible starting at @left@, each taking width+1 (separator), within
-- @avail@ display columns: returns @(colIndex, xOffset)@ pairs.
visibleCsvCols :: Int -> [Int] -> Int -> [(Int, Int)]
visibleCsvCols left ws avail = go left 0
  where
    n = length ws
    go c x
      | c >= n = []
      | x + colW c + 1 > avail && c > left = []
      | otherwise = (c, x) : go (c + 1) (x + colW c + 1)
    colW c = ws !! c

padCenter :: Int -> String -> String
padCenter w s =
  let pad = max 0 (w - length s); l = pad `div` 2
  in replicate l ' ' ++ s ++ replicate (pad - l) ' '

-- Paint the active image into the text area. Uses the cached, pre-scaled cell
-- grid when it matches the current size/mode; otherwise scales on the fly
-- (so a frame is never wrong, only the cache makes it cheap).
drawImage :: Editor -> ImageDoc -> Layout -> Surf s -> ST s ()
drawImage ed idoc lo arr = do
  let cols = loCols lo; rows = loRows lo
      top  = loTextTop lo; left = loTextLeft lo
      th   = loTextHeight lo; tw = loTextWidth lo
      crop = imageCrop idoc
      pxk  = cellPxKey ed
  if imageOverlayActive ed
    then
      -- A real pixel placement will cover this area, so leave the cells blank:
      -- painting the half-block picture underneath lets its blocky edges and
      -- transparency checkerboard bleed through the overlay's transparent
      -- pixels (see 'imageOverlayActive'). Blank = terminal background, which
      -- is exactly what the overlay composites its own transparency over.
      forM_ [0 .. th-1] $ \r -> forM_ [0 .. tw-1] $ \c ->
        putCell arr cols rows (top+r) (left+c) blankCell
    else case idVec idoc of
      -- A vector picture's grid is built from its latest raster by
      -- 'refreshImage'; while a new raster is pending the previous grid stays
      -- on screen (when it is the right shape), and before the first one the
      -- area is blank. It never falls back to sampling 'idImage', which for a
      -- vector picture is a placeholder.
      -- A picture that failed says so where the picture would be (a PDF page
      -- the renderer could not draw), not only on the status line.
      Just vd | Just err <- vdError vd, maybe True (const False) (vdScene vd) -> do
        forM_ [0 .. th-1] $ \rr -> forM_ [0 .. tw-1] $ \cc ->
          putCell arr cols rows (top+rr) (left+cc) blankCell
        let msg = takeCells (max 0 (tw - 4)) ("This page could not be drawn: " ++ err)
            hint = takeCells (max 0 (tw - 4)) "Alt+T shows its text"
            at r m = drawStr arr cols rows (top + r) (left + max 0 ((tw - strCells m) `div` 2))
                       (Style BrightBlack Default attrNone) m
        at (th `div` 2 - 1) msg
        at (th `div` 2 + 1) hint
      Just _ -> case idCache idoc of
        Just (c, r, _, _, _, _, g) | c == tw && r == th ->
          forM_ [0 .. th-1] $ \rr -> forM_ [0 .. tw-1] $ \cc ->
            putCell arr cols rows (top+rr) (left+cc) (g ! (rr, cc))
        _ -> forM_ [0 .. th-1] $ \rr -> forM_ [0 .. tw-1] $ \cc ->
               putCell arr cols rows (top+rr) (left+cc) blankCell
      Nothing -> do
        let grid = case idCache idoc of
                     Just (c, r, m, cr, px, fr, g)
                       | c == tw && r == th && m == idMode idoc && cr == crop && px == pxk
                           && fr == idFrame idoc -> g
                     _ -> renderPicture ed idoc tw th
        forM_ [0 .. th-1] $ \r -> forM_ [0 .. tw-1] $ \c ->
          putCell arr cols rows (top+r) (left+c) (grid ! (r, c))
  -- While dragging, highlight the border of the selection rectangle (in
  -- cells only where the cells are the picture: over pixels the driver draws
  -- it as a fine line, and reversing blank cells would punch holes in sixel).
  case idDrag idoc of
    _ | imageOverlayActive ed -> pure ()
    Nothing -> pure ()
    Just (ar, ac, br, bc) -> do
      let r0 = min ar br; r1 = max ar br; c0 = min ac bc; c1 = max ac bc
      forM_ [r0 .. r1] $ \r -> forM_ [c0 .. c1] $ \c ->
        when (r == r0 || r == r1 || c == c0 || c == c1) $ do
          let rr = top + r; cc = left + c
          when (rr >= 0 && rr < rows && cc >= 0 && cc < cols) $ do
            cell <- readArray arr (rr*cols + cc)
            writeArray arr (rr*cols + cc)
              cell { cellStyle = (cellStyle cell)
                       { styleAttr = styleAttr (cellStyle cell) .|. attrReverse } }

-- | The PDF page view's fit-width layout. Under pixels ('stripOverlayActive')
-- the cells are blank except where a band of a page is still being drawn,
-- which shows as paper, so a page's shape is there from the first frame;
-- otherwise (a cell terminal, or a menu over a pixel one) the cell picture
-- sampled from the bands. Then what neither can draw: a failed page's
-- reason, and (cells only) the rubber band of a drag.
drawPageStrip :: Editor -> Layout -> Surf s -> ST s ()
drawPageStrip ed lo arr = do
  let cols = loCols lo; rows = loRows lo
      top = loTextTop lo; left = loTextLeft lo
      th = loTextHeight lo; tw = loTextWidth lo
      paperCell = Cell ' ' (Style Default (ColorRGB 0xEE 0xEE 0xEC) attrNone)
  forM_ [0 .. th - 1] $ \r -> forM_ [0 .. tw - 1] $ \c -> putCell arr cols rows (top + r) (left + c) blankCell
  case stripState ed of
    Nothing -> pure ()
    Just (_, pv, g, a, pan) -> do
      let pieces = St.visiblePieces g a
          (cw, ch) = stripCellPx ed
          -- a layout pixel rectangle as the cells it touches
          toCells (x0, y0, x1, y1)
            | stripPixel ed = (y0 `div` ch, (y1 + ch - 1) `div` ch, x0 `div` cw, (x1 + cw - 1) `div` cw)
            | otherwise = (y0 `div` 2, (y1 + 1) `div` 2, x0, x1)
          cl = St.colLeft g pan
          pageCells pc = toCells (max 0 cl, max 0 (St.pcTop pc), min (sgViewW g) (cl + St.colWidth g), min (sgViewH g) (St.pcTop pc + St.pcH pc))
          paint (r0, r1, c0, c1) cell =
            forM_ [max 0 r0 .. min th r1 - 1] $ \r -> forM_ [max 0 c0 .. min tw c1 - 1] $ \c ->
              putCell arr cols rows (top + r) (left + c) cell
      if stripOverlayActive ed
        then forM_ pieces $ \pc ->
          if stripSceneOf pv (St.pcPage pc) < 0
            then paint (pageCells pc) paperCell
            else forM_ (stripTileKeys ed pv g a pan 0 (sgViewH g)) $ \k ->
              when (St.tkPage k == St.pcPage pc && Map.notMember k (pvTiles pv)) $ do
                let x0 = cl + St.tkX k; y0 = St.pcTop pc + St.tkY k
                paint (toCells (max 0 x0, max 0 y0, min (sgViewW g) (x0 + St.tkW k), min (sgViewH g) (y0 + St.tkH k))) paperCell
        else case stripCellGrid ed of
          Just grid -> forM_ [0 .. th - 1] $ \r -> forM_ [0 .. tw - 1] $ \c ->
            putCell arr cols rows (top + r) (left + c) (grid ! (r, c))
          Nothing -> pure ()
      -- a page that could not be drawn says so where it would be
      forM_ pieces $ \pc -> case lookup (St.pcPage pc) (pvFailed pv) of
        Just err -> do
          let (r0, r1, c0, c1) = pageCells pc
              w = max 0 (min tw c1 - max 0 c0)
              msg = takeCells (max 0 (w - 2)) ("Page " ++ show (St.pcPage pc) ++ " could not be drawn: " ++ err)
              r = (max 0 r0 + min th r1) `div` 2
          when (r >= 0 && r < th && w > 2) $ do
            paint (r0, r1, c0, c1) paperCell
            drawStr arr cols rows (top + r) (left + max 0 c0 + max 0 ((w - strCells msg) `div` 2))
              (Style Black (ColorRGB 0xEE 0xEE 0xEC) attrNone) msg
        Nothing -> pure ()
      -- the rubber band, where no pixel layer draws it
      when (not (stripOverlayActive ed)) $ drawBandCells ed lo arr (pvBox pv)

-- | The select tool over the fitted page picture, where the cells are the
-- picture (a cell terminal, or a menu over a pixel one): the selected lines
-- tinted and the rubber band in reverse video. Under pixels the driver
-- draws both as a layer of its own.
drawPdfPageSel :: Editor -> Layout -> Surf s -> ST s ()
drawPdfPageSel ed lo arr = when (not (imageOverlayActive ed)) $ case edPageView ed of
  Just pv -> do
    let cols = loCols lo; rows = loRows lo
        top = loTextTop lo; left = loTextLeft lo
        th = loTextHeight lo; tw = loTextWidth lo
    forM_ (picHighlightsSub ed) $ \(Rect x0 y0 x1 y1) ->
      forM_ [max 0 (floor (y0 / 2)) .. min (th - 1) (ceiling (y1 / 2) - 1)] $ \r ->
        forM_ [max 0 (floor x0) .. min (tw - 1) (ceiling x1 - 1)] $ \c -> do
          let i = (top + r) * cols + (left + c)
          when (top + r < rows && left + c < cols) $ do
            cell <- readArray arr i
            writeArray arr i (tintCell cell)
    drawBandCells ed lo arr (pvBox pv)
  Nothing -> pure ()

-- Blend a cell's colours towards the selection colour.
tintCell :: Cell -> Cell
tintCell cell =
  let st = cellStyle cell
      (sr, sg, sb) = selFillRGB
      mix v w = round (fromIntegral v * 0.6 + fromIntegral w * (0.4 :: Double))
      t (ColorRGB r g b) = ColorRGB (mix r sr) (mix g sg) (mix b sb)
      t Default = ColorRGB sr sg sb
      t c = c
  in cell { cellStyle = st { styleFg = t (styleFg st), styleBg = t (styleBg st) } }

-- The border of a drag box (text-area cells) in reverse video.
drawBandCells :: Editor -> Layout -> Surf s -> Maybe (Int, Int, Int, Int) -> ST s ()
drawBandCells _ _ _ Nothing = pure ()
drawBandCells _ lo arr (Just (ar, ac, br, bc)) = do
  let cols = loCols lo; rows = loRows lo
      top = loTextTop lo; left = loTextLeft lo
      r0 = min ar br; r1 = max ar br; c0 = min ac bc; c1 = max ac bc
  when ((ar, ac) /= (br, bc)) $
    forM_ [r0 .. r1] $ \r -> forM_ [c0 .. c1] $ \c ->
      when (r == r0 || r == r1 || c == c0 || c == c1) $ do
        let rr = top + r; cc = left + c
        when (rr >= 0 && rr < rows && cc >= 0 && cc < cols) $ do
          cell <- readArray arr (rr * cols + cc)
          writeArray arr (rr * cols + cc)
            cell { cellStyle = (cellStyle cell) { styleAttr = styleAttr (cellStyle cell) .|. attrReverse } }

drawCsvTable :: Theme -> Editor -> CsvView -> Layout -> Surf s -> ST s ()
drawCsvTable th ed v lo arr = do
  let cols = loCols lo; rows = loRows lo
      cl = loContentLeft lo
      gut = csvGutterWidthFor v
      xoff = csvXOff v
      minC = cl + gut                    -- left edge of the (clipped) column region
      headerRow = loTextTop lo
      ws = Csv.columnWidths v
      avail = cols - cl - gut
      -- Lay the columns out over avail+xoff so the extra column exposed at the
      -- right edge is included; each is then drawn shifted left by xoff and
      -- left-clipped at 'minC', so the leftmost column renders partially.
      visCols = visibleCsvCols (csvLeft v) ws (avail + xoff)
      curRow = csvCurRow v; curCol = csvCurCol v
      (sr0, sc0, sr1, sc1) = Csv.selRect v       -- highlighted rectangle
      inSelRow r = r >= sr0 && r <= sr1
      inSelCol c = c >= sc0 && c <= sc1
      hdr    = Style BrightWhite Blue attrBold
      hdrSel = Style Black Cyan attrBold
      gutS   = Style BrightBlack Default attrNone
      gutSel = Style BrightYellow Default attrBold
      cellS  = thText th
      cellSel = Style BrightWhite Blue attrNone     -- active cell
      cellSelExt = Style Black Cyan attrNone        -- other selected cells
      cellFind = thFindMatch th                     -- lit while the Find dialog is open
      headRow0 = (thText th) { styleAttr = attrBold }
      sepS   = Style BrightBlack Default attrNone
  -- Column-header row (selected columns lit).
  fillRect arr cols rows headerRow cl 1 (cols - cl) hdr
  forM_ visCols $ \(c, x) -> do
    let w = ws !! c
        st = if inSelCol c then hdrSel else hdr
        sx = cl + gut + x - xoff
    drawStrClipL arr cols rows headerRow sx minC st (takeCellsPad w (padCenter w (Csv.colLabel c)))
    when (sx + w >= minC) $
      putCell arr cols rows headerRow (sx + w) (Cell '\x2502' hdr)
  -- Data rows (each can span several screen lines when a cell has newlines).
  forM_ (csvRowLayout (edFreezeHeader ed) v lo) $ \(r, sl, visH) -> do
    let numStr = show (r + 1)
        gstyle = if inSelRow r then gutSel else gutS
    drawStr arr cols rows sl (cl + max 0 (gut - 1 - length numStr)) gstyle numStr
    -- A row taller than the cap carries a drag handle on its last visible
    -- gutter line: '+' while lines are hidden, '−' once it is fully expanded.
    -- 'csvRowMarkerAt' hit-tests the same cell.
    when (csvRowExpandable v r && visH >= 2) $
      drawStr arr cols rows (sl + visH - 1) (cl + max 0 (gut - 2)) gstyle
        (if Csv.rowHeight v r < Csv.rowLineCount v r then "+" else "\x2212")
    forM_ visCols $ \(c, x) -> do
      let w = ws !! c
          sx = cl + gut + x - xoff
          isCursor = r == curRow && c == curCol
          editingHere = isCursor && Csv.isEditing v
          -- Live find highlighting, on the same terms as the text view's:
          -- every matching cell is lit while the dialog is open. It sits below
          -- the cursor (which Find has just moved onto the first hit, and which
          -- must stay obviously the cursor) and above the selection and the
          -- header, since a search is the thing being looked at right now.
          st | isCursor              = cellSel
             | liveCellMatch ed (Csv.cellAt r c v) = cellFind
             | inSelRow r && inSelCol c = cellSelExt
             | r == 0                = headRow0
             | otherwise             = cellS
          mCur = if editingHere then Just (maybe 0 fst (csvEdit v)) else Nothing
          dispLines = cellDisplay w visH mCur (Csv.cellAt r c v)
      forM_ (zip [0 ..] dispLines) $ \(li, s) -> do
        drawStrClipL arr cols rows (sl + li) sx minC st (takeCellsPad w s)
        when (sx + w >= minC) $
          putCell arr cols rows (sl + li) (sx + w) (Cell '\x2502' sepS)

-- The @visH@ display strings (each ≤ w wide) for a cell. When editing (mCur is
-- the in-cell cursor), the cell scrolls vertically to keep the cursor line shown
-- and that line scrolls horizontally to keep the cursor column shown.
cellDisplay :: Int -> Int -> Maybe Int -> Text -> [String]
cellDisplay w visH mCur cellText =
  let rawLines = map (map sani . T.unpack) (T.splitOn (T.pack "\n") cellText)
      n = length rawLines
      mLineCol = fmap (Csv.cursorLineCol cellText) mCur
      winTop = case mLineCol of
        Just (cl, _) | cl >= visH -> cl - visH + 1
        _                         -> 0
      lineAt idx
        | idx < 0 || idx >= n = replicate w ' '
        | otherwise = case mLineCol of
            Just (cl, cc) | cl == idx ->
              let ln = rawLines !! idx in drop (fst (inputWindow w cc ln)) ln
            _ -> clipStr w (rawLines !! idx)
  in [ lineAt (winTop + li) | li <- [0 .. visH - 1] ]
  where sani ch = if ch == '\t' then ' ' else ch

-- The window of the line of a (possibly multi-line) value that holds its
-- cursor: 'inputWindow' over that line, as 'cellDisplay' draws it. Shared by
-- the three cursors that sit in such a value.
cursorWindow :: Int -> Text -> Int -> Int -> (Int, Int)
cursorWindow w t cl cc =
  inputWindow w cc (case drop cl (T.splitOn (T.pack "\n") t) of
                      (l : _) -> T.unpack l
                      []      -> "")

-- Truncate to display cells (not code points): if @s@ overflows the column
-- width, trim it to @w-1@ cells and append an ellipsis (which is itself
-- one cell). A wide glyph that would sit half-in half-out is dropped whole
-- rather than split. Truly invisible formatting controls contribute zero
-- cells (see 'isInvisibleFormat') so ZWSP / BOM / bidi marks don't push
-- the boundary in and eat a real character.
clipStr :: Int -> String -> String
clipStr w s
  | strCells s <= w = s
  | otherwise       = takeCells (max 0 (w - 1)) s ++ "\x2026"

-- Cursor for the cell being edited in CSV mode (on the right line + column of a
-- multi-line cell). Mirrors the windowing done by 'cellDisplay'.
csvCursor :: Editor -> CsvView -> Layout -> Maybe (Int, Int)
csvCursor ed v lo
  | not (Csv.isEditing v) = Nothing
  | otherwise = do
      let cleft = loContentLeft lo
          gut = csvGutterWidthFor v
          xoff = csvXOff v
          ws = Csv.columnWidths v
          avail = loCols lo - cleft - gut
          visCols = visibleCsvCols (csvLeft v) ws (avail + xoff)
          w = ws !! csvCurCol v
          (cl, cc) = Csv.cursorLineCol (Csv.currentCellText v) (maybe 0 fst (csvEdit v))
      x <- lookup (csvCurCol v) visCols
      (_, sl, visH) <- find (\(r, _, _) -> r == csvCurRow v) (csvRowLayout (edFreezeHeader ed) v lo)
      let winTop = if cl >= visH then cl - visH + 1 else 0
          li = cl - winTop
          (_, cx) = cursorWindow w (Csv.currentCellText v) cl cc
          srow = sl + li
          scol = cleft + gut + x - xoff + cx
      if li >= 0 && li < visH && srow < loTextTop lo + loTextHeight lo
           && scol >= cleft + gut && scol < loCols lo
        then Just (srow, scol) else Nothing

------------------------------------------------------------------------------
-- Cursor position

computeCursor :: Editor -> Layout -> Maybe (Int, Int)
computeCursor ed _ | isJust (edLoading ed) = Nothing
computeCursor ed lo = case edFocus ed of
  FMenu -> Nothing
  -- The terminal's own cursor, where its child left it (moved down by the
  -- lines the view is scrolled back, and gone once it scrolls off).
  FTerm -> do
    t <- activeTerm (edTerm ed)
    (gRows, gCols) <- termGridOf lo
    let scr = displayScreen t
        off = displayScroll t
    (r, c) <- vtCursor scr
    let r' = r + min off (maxScrollOf scr)
    if termAlive t && vmCursorVisible (vtModes scr) && r' < gRows && c < gCols
      then Just (loPanelTop lo + 1 + r', c + loTermGutter lo) else Nothing
  FBrowser -> Nothing
  FExplorer -> Nothing
  FDefPick -> Nothing
  FQuickOpen -> edQuickOpen ed >>= \qo ->
    let (y, x, _, w) = quickOpenGeom ed
        cur = sfCur (qoField qo)
        valW = max 1 (w - 6)
        (_, cx) = inputWindow valW cur (T.unpack (sfText (qoField qo)))
    in Just (y + 1, x + 4 + cx)
  FSearch -> edSearch ed >>= searchCursor lo
  FDialog -> edDialog ed >>= dialogCursor ed lo
  -- The image view is read-only and has no cursor interaction: falling
  -- through to the text path would blink a cursor over the picture at the
  -- stale buffer's position, so hide it.
  FEdit | isJust (edImage ed) -> Nothing
  -- The folder view: the search field's caret while it has the keys.
  FEdit | Just dv <- edDirView ed -> dirSearchCursor ed lo dv
  -- The formatted view is a projection of the buffer (or of a container's
  -- XML), with no position of its own for the *buffer's* cursor to mean:
  -- falling through would park a blinking cursor wherever that cursor happens
  -- to sit, which is a point in the markup and so lands somewhere arbitrary on
  -- screen. What it does have is its own selection, and while one is being
  -- made its caret is the one thing on screen worth pointing at — exactly the
  -- PDF view's rule below, and for the same reason.
  FEdit | pageViewOn ed -> Nothing
  FEdit | Just rd <- edRtf ed ->
    case rdAnchor rd of
      Nothing -> Nothing
      Just _ ->
        let Pos l _ = rdCaret rd
            sr = loTextTop lo + (l - rdTop rd)
            sc = loTextLeft lo + Rtf.rtfCellOfPos (tabWidthOf ed) (rdCaret rd) rd
        in if sr >= loTextTop lo && sr < loTextTop lo + loTextHeight lo && sc < loCols lo
             then Just (sr, sc) else Nothing
  -- The PDF view has no buffer for a cursor to sit in — but it does have a
  -- selection, and while one is being made the caret is the one thing on
  -- screen worth pointing at. With no selection it goes back to having no
  -- position at all, so no cursor is shown. (The page view, of either
  -- format, has none: it was answered above, before the reflow views.)
  FEdit | Just pd <- edPdf ed ->
    case pdAnchor pd of
      Nothing -> Nothing
      Just _ ->
        let Pos l _ = pdCaret pd
            sr = loTextTop lo + (l - pdTop pd)
            sc = loTextLeft lo + Pdf.pdfCellOfPos (tabWidthOf ed) (pdCaret pd) pd
        in if sr >= loTextTop lo && sr < loTextTop lo + loTextHeight lo && sc < loCols lo
             then Just (sr, sc) else Nothing
  FEdit | Just v <- edCsv ed -> csvCursor ed v lo
  FEdit | edWordWrap ed ->
    let Pos l c = edCursor ed
        vrow = visualOffset ed (edTop ed) (edCursor ed)
        segs = lineSegs ed l
        (s, _) = segs !! segIndexOf segs c
        line = getLine' l (edBuffer ed)
        vcol = colToDisplay (tabWidthOf ed) c line - colToDisplay (tabWidthOf ed) s line
        sr = loTextTop lo + vrow
        sc = loTextLeft lo + vcol
    in if sr >= loTextTop lo && sr < loTextTop lo + loTextHeight lo && sc < loCols lo
         then Just (sr, sc) else Nothing
  FEdit ->
    let Pos l c = edCursor ed
        dcol = colToDisplay (tabWidthOf ed) c (currentLine ed)
        sr = loTextTop lo + (l - edTop ed)
        sc = loTextLeft lo + (dcol - edLeft ed)
    in if sr >= loTextTop lo && sr < loTextTop lo + loTextHeight lo
          && sc >= loTextLeft lo && sc < loCols lo
         then Just (sr, sc) else Nothing

-- Cursor in the focused search-panel input field (only when editing a field).
searchCursor :: Layout -> SearchState -> Maybe (Int, Int)
searchCursor lo ss = do
  fld <- S.focusedField ss
  let (top, left, _, w) = searchRegion lo
      hls = S.headerLines ss
      hlOf SFFind = HLFind; hlOf SFReplace = HLReplace; hlOf SFInclude = HLInclude; hlOf SFExclude = HLExclude
  ri <- lookupIndex (hlOf fld) hls
  let SField t cur = fieldOf fld ss
      (valW, _) = fieldValueWidth ss left w fld
      vcol = left + searchFieldValueCol
      (_, cx) = inputWindow valW cur (T.unpack t)
  Just (top + ri, vcol + cx)
  where lookupIndex x xs = case [ i | (i, y) <- zip [0 ..] xs, y == x ] of (i : _) -> Just i; [] -> Nothing

dialogCursor :: Editor -> Layout -> Dialog -> Maybe (Int, Int)
dialogCursor ed lo d = case focusedField d of
  Nothing -> Nothing
  Just fi ->
    let (y, x, _, w) = dialogGeom ed d lo
        innerW = w - 4
        j = fieldRowIndex d fi
        f@(Field lbl t cur) = dlgFields d !! fi
        visH     = fieldVisH f
        labelW   = textCells lbl + 1
        valStart = (x + 2) + labelW
        valW     = max 1 (innerW - labelW)
        (cl, cc) = Csv.cursorLineCol t cur
        winTop   = if cl >= visH then cl - visH + 1 else 0
        (_, cx)  = cursorWindow valW t cl cc
    in Just (y + 1 + j + (cl - winTop), valStart + cx)

------------------------------------------------------------------------------
-- Diff to escape sequences

-- | Produce the escape-sequence stream to turn the previous screen into the
-- current one. Only the changed cell spans of each row are emitted (a size
-- change forces a clear and full redraw); unchanged regions emit nothing.
-- When two frames are the same content vertically shifted ('scrollPlan'), a
-- hardware scroll moves the band and only the newly exposed rows (plus any
-- overlay damage) are painted — scroll regions are VT100-core, so this needs
-- no capability gate.
renderFrame :: RenderCaps -> Maybe Screen -> Screen -> Builder
renderFrame caps mprev cur =
  let h = scrH cur
      sameSize = case mprev of
        Just p -> scrW p == scrW cur && scrH p == h
        Nothing -> False
      (body, esEnd) = case mprev of
        Just p | sameSize ->
          case scrollPlan p cur of
            Just (top, bot, delta, predScr) ->
              -- Blank rows exposed by SU/SD are erased with the current
              -- background: reset SGR first so they match 'blankCell'.
              let (d, es) = diffRows caps predScr cur
              in ( resetSgr <> setScrollRegion top bot
                     <> (if delta > 0 then scrollUp delta else scrollDown (negate delta))
                     <> resetScrollRegion
                     <> d
                 , es )
            Nothing -> diffRows caps p cur
        _ -> let (d, es) = foldl (\(acc, s) r -> let (b, s') = drawRow caps cur r s
                                                 in (acc <> b, s'))
                                 (mempty, emitState0) [0 .. h - 1]
             in (clearScreen <> d, es)
      curPart = case scrCursor cur of
        Just (r, c) -> moveTo r c <> showCursor
        Nothing -> hideCursor
      -- A frame never leaves a hyperlink open: whatever goes out next (the
      -- title, graphics escapes, the next frame) must not join the link.
      linkPart = case esLink esEnd of
        Just _  -> linkClose
        Nothing -> mempty
  in hideCursor <> body <> linkPart <> resetSgr <> curPart

-- | A frame with a rectangle of it (top row, left column, width, height, in
-- cells; clipped to the screen) marked unknown, so that 'renderFrame'
-- against it repaints those cells whatever the next frame holds there.
-- For what no cell records: a sixel picture's pixels are on the terminal's
-- screen, not in the grid, so when one is re-placed smaller (or moved) the
-- blank cells it covered are blank in both frames and the diff would leave
-- its old pixels standing. Repainting a cell over sixel pixels clears them.
-- The marker holds a control character, which no frame does
-- ('sanitizeGrid'), so it never matches a real cell.
damageRect :: (Int, Int, Int, Int) -> Screen -> Screen
damageRect (top, left, w, h) scr
  | not (screenCovers scr) || null idxs = scr
  | otherwise = scr { scrCells = scrCells scr // [ (i, damaged) | i <- idxs ] }
  where
    sw = scrW scr
    r0 = max 0 top; r1 = min (scrH scr) (top + h)
    c0 = max 0 left; c1 = min sw (left + w)
    idxs = [ r * sw + c | r <- [r0 .. r1 - 1], c <- [c0 .. c1 - 1] ]
    damaged = blankCell { cellChar = '\x01' }

-- | Did any cell inside @(top, left, w, h)@ change between @mprev@ and @cur@
-- (including a bridged diff span or hardware scroll overlapping the box)?
-- Used by the sixel menu overlay to re-send its pixels whenever the diff is
-- about to repaint cells beneath it.
rectChanged :: (Int, Int, Int, Int) -> Maybe Screen -> Screen -> Bool
rectChanged (top, left, w, h) mprev cur
  | w <= 0 || h <= 0 = False
  | otherwise = case mprev of
      Nothing -> True
      Just p
        | scrW p /= scrW cur || scrH p /= scrH cur
            || not (screenCovers p && screenCovers cur) -> True
        | Just (sTop, sBot, _, _) <- scrollPlan p cur
        , r0 <= sBot && r1 > sTop -> True
        | otherwise ->
            any (\r -> any (\(a, e) -> a < c1 && e >= c0) (rowSpans p cur r))
                [r0 .. r1 - 1]
  where
    r0 = max 0 top; r1 = min (scrH cur) (top + h)
    c0 = max 0 left; c1 = min (scrW cur) (left + w)

-- | Decide whether to turn this frame transition into a hardware scroll:
-- when both frames carry matching hints with a plausible shift, build the
-- /predicted/ post-scroll screen (rows shifted within the band, exposed rows
-- blank) and count the band cells each strategy would repaint. Only when the
-- scroll genuinely saves work does it return @(top, bottom, delta, predicted)@;
-- the caller then diffs against the predicted screen, which repairs any part
-- of the prediction that was wrong (overlays, the scrollbar thumb, a sidebar)
-- — so this is an optimisation with no correctness surface.
scrollPlan :: Screen -> Screen -> Maybe (Int, Int, Int, Screen)
scrollPlan p cur = do
  hp <- scrHint p
  hc <- scrHint cur
  let delta = shPos hc - shPos hp
  if shTop hp /= shTop hc || shHeight hp /= shHeight hc || shKey hp /= shKey hc
       || delta == 0 || abs delta >= shHeight hc
    then Nothing
    else do
      let top = shTop hc
          hgt = shHeight hc
          predScr = shiftScreen p top hgt delta
          plainCost = bandDiffCells p cur top hgt
          predCost  = bandDiffCells predScr cur top hgt
      -- ~24 cells' worth of escape bytes for region setup + scroll + reset.
      if predCost + 24 < plainCost
        then Just (top, top + hgt - 1, delta, predScr)
        else Nothing

-- The screen as a terminal would show it after scrolling rows [top..top+h-1]
-- by delta (positive = content moves up): shifted rows inside the band,
-- blanks where rows were exposed, everything else untouched.
shiftScreen :: Screen -> Int -> Int -> Int -> Screen
shiftScreen p top hgt delta =
  let w = scrW p
      cellFor i =
        let (r, c) = i `divMod` w
        in if r < top || r >= top + hgt
             then scrCells p ! i
             else let src = r + delta
                  in if src >= top && src < top + hgt
                       then scrCells p ! (src * w + c)
                       else blankCell
  in p { scrCells = listArray (0, w * scrH p - 1)
                      [ cellFor i | i <- [0 .. w * scrH p - 1] ] }

-- O(1) proof that @scrCells s@ covers @[0 .. scrW s * scrH s - 1]@ so
-- 'unsafeAt' is guaranteed in-bounds (hand-crafted screens that violate the
-- invariant fall back to bounds-checked '(!)').
screenCovers :: Screen -> Bool
screenCovers s =
  let !w = scrW s; !h = scrH s
  in w <= 0 || h <= 0 || let !(loB, hiB) = bounds (scrCells s) in loB == 0 && hiB >= w * h - 1
{-# INLINE screenCovers #-}

-- How many cells inside the band differ between two same-size screens.
bandDiffCells :: Screen -> Screen -> Int -> Int -> Int
bandDiffCells a b top hgt =
  let w = scrW a
      lo = max 0 (top * w)
      hi = min (scrW a * scrH a) ((top + hgt) * w) - 1
      ca = scrCells a
      cb = scrCells b
      !fast = screenCovers a && screenCovers b
      go !acc !i
        | i > hi = acc
        | otherwise =
            let !x = if fast then unsafeAt ca i else ca ! i
                !y = if fast then unsafeAt cb i else cb ! i
            in if sameCell x y then go acc (i + 1) else go (acc + 1) (i + 1)
  in go 0 lo

-- Repositioning the cursor costs ~8 bytes plus an SGR re-sync, while
-- re-emitting an unchanged cell costs a few, so runs of changed cells
-- separated by an unchanged gap up to this long are emitted as one run.
bridgeGap :: Int
bridgeGap = 12

-- | The SGR and OSC 8 hyperlink state threaded across a frame's emission
-- (the terminal keeps both across cursor moves), so a run only emits what
-- actually changes. 'Nothing' for the style means "unknown, emit before the
-- next cell"; 'Nothing' for the link means "no link open" — every frame both
-- starts and ends with no link open ('renderFrame' closes a trailing one).
data EmitState = EmitState
  { esStyle :: !(Maybe Style)
  , esLink  :: !(Maybe Text)
  }

emitState0 :: EmitState
emitState0 = EmitState Nothing Nothing

-- The escape prefix needed before painting a cell in the given state, and
-- the state afterwards. Opening a different link implicitly replaces the
-- previous one, so only a link→no-link transition emits a close.
cellPre :: RenderCaps -> Cell -> EmitState -> (Builder, EmitState)
cellPre caps cell es =
  let st = cellStyle cell
      lnk = cellLink cell
      preS = if esStyle es == Just st then mempty else styleSgrWith caps st
      preL | esLink es == lnk = mempty
           | otherwise        = maybe linkClose linkOpen lnk
  in (preS <> preL, EmitState (Just st) lnk)

-- Emit only the changed cell runs of each row, threading the SGR state across
-- the whole frame (the terminal keeps it across cursor moves), so a cursor
-- move or single-character edit costs a handful of bytes instead of full rows.
diffRows :: RenderCaps -> Screen -> Screen -> (Builder, EmitState)
diffRows caps p cur = foldl' step (mempty, emitState0) [0 .. scrH cur - 1]
  where
    step (!acc, !es) r =
      case rowSpans p cur r of
        []    -> (acc, es)
        spans -> let (b, es') = drawSpans caps cur r spans es
                 in (acc <> b, es')

-- The changed column spans of a row, bridging small unchanged gaps and
-- widening over wide-glyph continuation sentinels so glyphs repaint whole.
rowSpans :: Screen -> Screen -> Int -> [(Int, Int)]
rowSpans p cur r = go 0
  where
    !w = scrW cur
    !base = r * w
    !cp = scrCells p
    !cc = scrCells cur
    !fast = screenCovers p && screenCovers cur
    changed !c =
      let !idx = base + c
          !x = if fast then unsafeAt cp idx else cp ! idx
          !y = if fast then unsafeAt cc idx else cc ! idx
      in not (sameCell x y)
    go c
      | c >= w = []
      | not (changed c) = go (c + 1)
      | otherwise = let e  = grow (c + 1) c
                        a' = widenL c
                        e' = widenR e
                    in (a', e') : go (e' + 1)
    grow j lastHit
      | j >= w || j - lastHit > bridgeGap = lastHit
      | changed j = grow (j + 1) j
      | otherwise = grow (j + 1) lastHit
    widenL a
      | a > 0 && cellChar (cellAt cur w r a) == contChar = widenL (a - 1)
      | otherwise = a
    widenR e
      | e + 1 < w && cellChar (cellAt cur w r (e + 1)) == contChar = widenR (e + 1)
      | otherwise = e

-- Emit the changed runs of one row, carrying the frame's SGR state through.
-- With REP confirmed ('rcRep'), a run of identical ASCII cells collapses to
-- one character plus CSI n b.
drawSpans :: RenderCaps -> Screen -> Int -> [(Int, Int)] -> EmitState -> (Builder, EmitState)
drawSpans caps cur r spans es0 = foldl one (mempty, es0) spans
  where
    w = scrW cur
    one (acc, es) (a, e) = go (acc <> moveTo r a) es a
      where
        go acc' es' c
          | c > e = (acc', es')
          | otherwise =
              let cell = cellAt cur w r c
              in if cellChar cell == contChar
                   then go acc' es' (c + 1)   -- covered by the preceding wide glyph
                   else
                     let (pre, es'') = cellPre caps cell es'
                         n = cellRun caps cur w r c e cell
                     in go (acc' <> pre <> emitRun cell n) es'' (c + n)

cellAt :: Screen -> Int -> Int -> Int -> Cell
cellAt scr w r c = scrCells scr ! (r * w + c)

-- The length of the repeatable run starting at column c (bounded by e):
-- identical printable-ASCII cells only, and only worth 1 unless REP works.
cellRun :: RenderCaps -> Screen -> Int -> Int -> Int -> Int -> Cell -> Int
cellRun caps cur w r c e cell
  | not (rcRep caps) = 1
  | ch < ' ' || ch > '~' = 1
  | not (T.null (cellComb cell)) = 1   -- REP repeats a character, not a cluster
  | otherwise = go (c + 1)
  where
    ch = cellChar cell
    go j | j <= e && cellAt cur w r j == cell = go (j + 1)
         | otherwise = j - c

-- One cell, repeated: literal for short runs, REP for long ones (the emitted
-- char is the "preceding graphic character" REP repeats).
emitRun :: Cell -> Int -> Builder
emitRun cell n
  | n >= 4    = charUtf8 (cellChar cell) <> repChar (n - 1)
  | n == 1    = if T.null (cellComb cell) then charUtf8 (cellChar cell)
                -- The glyph, then the marks the terminal draws over it.
                else charUtf8 (cellChar cell) <> stringUtf8 (T.unpack (cellComb cell))
  | otherwise = mconcat (replicate n (charUtf8 (cellChar cell)))

-- Redraw a whole row, skipping wide-glyph continuation sentinels so physical
-- columns stay aligned. Emits SGR / link changes only at transitions; the
-- state threads across rows on the full-redraw path.
drawRow :: RenderCaps -> Screen -> Int -> EmitState -> (Builder, EmitState)
drawRow caps cur r es0 = go (moveTo r 0) es0 0
  where
    w = scrW cur
    go acc es c
      | c >= w = (acc, es)
      | otherwise =
          let cell = cellAt cur w r c
          in if cellChar cell == contChar
               then go acc es (c + 1)    -- covered by the preceding wide glyph
               else
                 let (pre, es') = cellPre caps cell es
                     n = cellRun caps cur w r c (w - 1) cell
                 in go (acc <> pre <> emitRun cell n) es' (c + n)
