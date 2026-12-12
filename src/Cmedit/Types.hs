{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Core shared types: keyboard/mouse events, colours, styles and screen
-- positions. Kept dependency-free so every other module can import it.
{-# LANGUAGE MagicHash #-}
{-# LANGUAGE PatternSynonyms #-}
module Cmedit.Types
  ( -- * Geometry
    Pos(..)
  , origin
    -- * Cheap identity
  , ptrEq
    -- * Input events
  , Key(..)
  , TermReply(..)
  , Dir(..)
  , Mods(..)
  , noMods
  , shiftOnly
  , ctrlOnly
  , hasShift
  , hasCtrl
  , hasAlt
  , MouseEvent(..)
  , MouseButton(..)
    -- * Colours and styles
  , Color(..)
  , Attr
  , attrNone
  , attrBold
  , attrUnderline
  , attrReverse
  , attrItalic
  , attrDim
  , attrUndercurl
  , attrStrike
  , hasAttr
  , Style(Style, StyleU, styleFg, styleBg, styleAttr, styleUl)
  , defaultStyle
  , Cell(Cell, CellL, CellC, cellChar, cellStyle, cellLink, cellComb)
  , withLink
  , blankCell
    -- * Negotiated emitter capabilities
  , RenderCaps(..)
  , plainCaps
  ) where

import Data.Bits (Bits, (.&.), (.|.))
import qualified Data.ByteString as BS
import Data.Text (Text)
import qualified Data.Text as T
import Data.Word (Word8)
import GHC.Exts (isTrue#, reallyUnsafePtrEquality#)

-- | Same heap object? GC can move objects between comparisons, so a mismatch
-- proves nothing (callers fall back to (==)) — but a match is a sound "equal".
-- Used to skip comparing shared substructure (undo snapshots, cache
-- validation) in O(1).
ptrEq :: a -> a -> Bool
ptrEq a b = isTrue# (reallyUnsafePtrEquality# a b)

-- | A position in the text buffer: 0-based line and 0-based column. Columns
-- count /characters/ (code points), not display cells; the renderer maps
-- character columns to display columns using 'Cmedit.Width'.
data Pos = Pos
  { posLine :: !Int
  , posCol  :: !Int
  } deriving (Eq, Ord, Show)

origin :: Pos
origin = Pos 0 0

-- | Direction for arrow-style navigation.
data Dir = DUp | DDown | DLeft | DRight
  deriving (Eq, Ord, Show)

-- | Keyboard modifier flags carried by navigation keys.
data Mods = Mods
  { modShift :: !Bool
  , modAlt   :: !Bool
  , modCtrl  :: !Bool
  } deriving (Eq, Ord, Show)

noMods :: Mods
noMods = Mods False False False

shiftOnly :: Mods
shiftOnly = Mods True False False

ctrlOnly :: Mods
ctrlOnly = Mods False False True

hasShift, hasCtrl, hasAlt :: Mods -> Bool
hasShift = modShift
hasCtrl  = modCtrl
hasAlt   = modAlt

-- | A fully decoded input event. The parser in "Cmedit.Input" produces these;
-- 'KResize' is injected by the SIGWINCH handler rather than the byte parser.
data Key
  = KChar !Char           -- ^ A printable character (already UTF-8 decoded).
  | KCtrlChar !Char       -- ^ Ctrl + the given (lower-case) letter or symbol.
  | KCtrlShiftChar !Char  -- ^ Ctrl+Shift + a (lower-case) letter, or @`@ (needs the Kitty protocol to be distinguishable from Ctrl+letter).
  | KAltChar !Char        -- ^ Alt/Meta + a printable character.
  | KFn !Int !Mods        -- ^ Function key F1..F12.
  | KArrow !Dir !Mods     -- ^ Arrow key with modifiers.
  | KHome !Mods
  | KEnd !Mods
  | KPageUp !Mods
  | KPageDown !Mods
  | KInsert !Mods
  | KDelete !Mods
  | KEnter
  | KModEnter            -- ^ Enter with a modifier (Ctrl/Shift/Alt): a newline, and a literal newline inside a CSV cell.
  | KTab
  | KCtrlTab             -- ^ Distinct only with modified-key reporting.
  | KBackTab              -- ^ Shift+Tab.
  | KBackspace
  | KEsc
  | KMouse !MouseEvent
  | KPaste !Text          -- ^ Bracketed-paste payload (Text: giant pastes must not materialise as a char list).
  | KPasteTruncated !Text -- ^ As 'KPaste', but the payload hit 'maxPasteBytes' and the rest was discarded. Normalised to 'KPaste' (plus a status note) at the top of 'Cmedit.Editor.update'.
  | KResize               -- ^ Terminal was resized (injected, not parsed).
  | KFocus !Bool          -- ^ Terminal gained (True) / lost focus (CSI I / CSI O).
  | KReply !TermReply     -- ^ A terminal reply to one of our queries (driver-consumed, like 'KFocus').
  | KUnknown ![Word8]     -- ^ Bytes we could not interpret.
  deriving (Eq, Show)

-- | A decoded reply from the terminal to one of the queries the driver sends
-- at startup (colours, capabilities, pixel geometry). Produced by the input
-- parser, consumed by the driver in its key loop; the pure model ignores them
-- the same way it ignores 'KFocus'.
data TermReply
  = TrBgColor !Word8 !Word8 !Word8 -- ^ OSC 11 reply: the terminal's background colour (8-bit per channel).
  | TrPaletteColor !Int !Word8 !Word8 !Word8 -- ^ OSC 4 reply: ANSI palette index (0..15) and its 8-bit RGB colour.
  | TrDA1 ![Int]                   -- ^ Primary device attributes (CSI ? .. c): advertised feature params.
  | TrTermVersion !String          -- ^ XTVERSION reply (DCS > | text ST): terminal name/version.
  | TrCellPx !Int !Int             -- ^ XTWINOPS 16 reply (CSI 6;h;w t): one cell's (height, width) in pixels.
  | TrTextPx !Int !Int             -- ^ XTWINOPS 14 reply (CSI 4;h;w t): the text area's (height, width) in pixels.
  | TrCursorPos !Int !Int          -- ^ DECXCPR reply (CSI ? row ; col R), 1-based: used by the REP probe.
  | TrKittyGfx !Bool               -- ^ Kitty graphics probe reply (i=31): True when it came back "OK".
  | TrKittyShm !Bool               -- ^ Kitty local transport probe reply (i=32): True when it came back "OK".
  | TrKittyZlib !Bool              -- ^ Kitty zlib compression probe reply (i=33): True when it came back "OK".
  | TrDecrqm !Int !Int             -- ^ DECRPM reply (CSI ? mode ; state $ y) to a DECRQM private-mode query: the mode and its state (0 = not recognised, 1/2 = set/reset, 3/4 = permanently so).
  | TrKittyKeys !Int               -- ^ Kitty keyboard protocol query reply (CSI ? flags u): the terminal speaks it, so Ctrl+` and Ctrl+Space arrive apart.
  | TrFileTransfer !BS.ByteString  -- ^ A kitty file transfer reply (OSC 5113): the payload after @5113;@ (at most 'Cmedit.FileXfer.maxXfcPayload' bytes). The reader thread hands it to the running transfer, never to the loop (plan 0051).
  deriving (Eq, Show)

data MouseButton = MBLeft | MBMiddle | MBRight
                 | MBWheelUp | MBWheelDown | MBWheelLeft | MBWheelRight
                 | MBBack | MBForward   -- ^ The extra buttons 8 and 9 (SGR 128, 129): Go Back / Go Forward.
                 | MBNone
  deriving (Eq, Ord, Show)

-- | A decoded SGR mouse event. Coordinates are 0-based (col, row) into the
-- screen grid.
data MouseEvent = MouseEvent
  { meButton  :: !MouseButton
  , meCol     :: !Int
  , meRow     :: !Int
  , mePressed :: !Bool     -- ^ True on press, False on release.
  , meDrag    :: !Bool     -- ^ True if this is a motion (drag) report.
  , meMods    :: !Mods
  , meClicks  :: !Int      -- ^ Click count for a press (1 single, 2 double, 3 triple); set by the driver.
  , mePx      :: !(Maybe (Int, Int))
    -- ^ The pointer in terminal pixels (x, y from the grid's top-left), when
    -- the terminal reports pixels (SGR-Pixels, mode 1016, switched on only
    -- while image edit mode's canvas takes the mouse): the reader thread turns
    -- such a report back into cells for 'meCol'/'meRow' and keeps the pixels
    -- here ('Cmedit.Input.pixelMouseStep'). 'Nothing' on the usual cell
    -- reports.
  } deriving (Eq, Show)

-- | A terminal colour. We support the 16 ANSI colours, the 256-colour cube and
-- direct 24-bit RGB, plus a "use the terminal default" sentinel.
data Color
  = Default
  | Black | Red | Green | Yellow | Blue | Magenta | Cyan | White
  | BrightBlack | BrightRed | BrightGreen | BrightYellow
  | BrightBlue | BrightMagenta | BrightCyan | BrightWhite
  | Color256 !Word8
  | ColorRGB !Word8 !Word8 !Word8
  deriving (Eq, Ord, Show)

-- | Text attributes packed into a bitmask.
type Attr = Int

attrNone, attrBold, attrUnderline, attrReverse, attrItalic, attrDim, attrUndercurl :: Attr
attrStrike :: Attr
attrNone      = 0
attrBold      = 1
attrUnderline = 2
attrReverse   = 4
attrItalic    = 8
attrDim       = 16
-- | Curly (undercurl) underline. Terminals that support the SGR 4:3 colon
-- form render a squiggle; elsewhere the renderer falls back to a plain
-- underline, so styles carrying this attr degrade gracefully.
attrUndercurl = 32
-- | Crossed-out text (SGR 9), for RTF's @\\strike@. Needs no capability gate:
-- an unrecognised /numeric/ SGR parameter is ignored by terminals that lack it,
-- unlike the colon sub-parameter forms above or REP, which corrupt the stream.
attrStrike    = 64

hasAttr :: Attr -> Attr -> Bool
hasAttr flag a = (a .&. flag) /= 0

-- | The visual style of a single cell. 'styleUl' is the underline (undercurl)
-- colour, kept off the common constructor exactly like 'Cell'/'CellL' keeps
-- 'cellLink' off 'Cell': almost every style leaves the underline colour at the
-- terminal default, so 'Style' (the pattern synonym) stays three-field for
-- construction and matching, while the real 'StyleU' constructor carries the
-- fourth field for diagnostics squiggles. 'styleUl' participates in Eq, so the
-- frame diff and REP run compression treat it like any other field.
data Style = StyleU
  { styleFg   :: !Color
  , styleBg   :: !Color
  , styleAttr :: !Attr
  , styleUl   :: !Color
  } deriving (Eq, Show)

-- | The common no-underline-colour style, in constructor position.
pattern Style :: Color -> Color -> Attr -> Style
pattern Style fg bg a <- StyleU fg bg a _ where
  Style fg bg a = StyleU fg bg a Default
{-# COMPLETE Style #-}

defaultStyle :: Style
defaultStyle = Style Default Default attrNone

-- | One character cell in the screen back-buffer. 'cellLink' is an OSC 8
-- hyperlink target: the diff emitter opens/closes the link around runs of
-- cells that carry it, and terminals without hyperlink support skip the OSC
-- string bytes entirely, so it needs no capability gate. Wide-glyph
-- continuation cells must carry the same link as their head cell.
--
-- 'cellComb' holds the combining marks drawn over this cell's glyph (the
-- acute of a decomposed "e\x301", a Thai tone mark): terminals attach those
-- to the preceding character and do not advance, so they belong to its cell
-- rather than to one of their own. It is empty for nearly every cell, and
-- like 'cellLink' it stays off the common constructors.
data Cell = CellC
  { cellChar  :: !Char
  , cellStyle :: !Style
  , cellLink  :: !(Maybe Text)
  , cellComb  :: !Text
  } deriving (Eq, Show)

-- | A cell with a link target and no combining marks.
pattern CellL :: Char -> Style -> Maybe Text -> Cell
pattern CellL c s l <- CellC c s l _ where
  CellL c s l = CellC c s l T.empty
{-# COMPLETE CellL #-}

-- | The common no-link cell, in constructor position: almost every cell has
-- no link target, so construction and matching stay two-field ('cellLink'
-- participates in Eq regardless, which is what the frame diff needs).
pattern Cell :: Char -> Style -> Cell
pattern Cell c s <- CellC c s _ _ where
  Cell c s = CellC c s Nothing T.empty
{-# COMPLETE Cell #-}

-- | Attach (or clear) a hyperlink target.
withLink :: Maybe Text -> Cell -> Cell
withLink l c = c { cellLink = l }

blankCell :: Cell
blankCell = Cell ' ' defaultStyle

-- | What the connected terminal is known to support, as far as the emitted
-- escape stream cares. Everything defaults to off ('plainCaps'); the driver
-- upgrades fields from probe replies, so an unknown terminal always gets the
-- portable byte stream.
data RenderCaps = RenderCaps
  { rcUndercurl :: !Bool   -- ^ SGR 4:3 curly underline (colon sub-parameters).
  , rcRep       :: !Bool   -- ^ REP (CSI n b) repeat-character, probe-confirmed.
  } deriving (Eq, Show)

plainCaps :: RenderCaps
plainCaps = RenderCaps False False
