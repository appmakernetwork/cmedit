{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | The resolved document model of the graphical page view (plan 0043):
-- what the OOXML parser ("Cmedit.DocxParse", workstream A) produces and what
-- the typesetter ("Cmedit.DocLayout", workstream C) and the object renderers
-- ("Cmedit.DocxDraw", "Cmedit.Chart", "Cmedit.MathLayout") consume.
--
-- __This module is a frozen contract.__ Eight workstreams build against it
-- without talking to each other; a change goes through the coordinator, never
-- into a workstream's branch. @docs\/plans\/completed\/0043-contracts.md@ is
-- the guide to it.
--
-- __"Resolved" is the whole point.__ Nothing downstream of the parser ever
-- sees a style id it must look up, a theme colour, a @basedOn@ chain, a
-- numbering definition or a @vMerge@ flag. Every paragraph carries its final
-- 'ParProps', every run its final 'RunProps', every list item its finished
-- label text, every table cell its explicit row span and its own four
-- borders after the style cascade. The typesetter needs font metrics and
-- this model, and nothing else.
--
-- __Units.__ Every length is a 'Twip64': an 'Int64' counting 1\/64 twip =
-- 1\/1280 pt. Integer units give exact equality on pagination checkpoints,
-- no NaN, and Word's own twip grid. The conversion helpers below are the
-- only place an OOXML unit becomes a 'Twip64', and they clamp
-- ('maxTwip64'), so no attribute value can overflow later arithmetic.
-- Page space is y-down with the origin at the page's top-left corner.
--
-- __Colours.__ 'Color' is "Cmedit.Scene"'s straight-alpha sRGB. Theme
-- colours and their @lumMod@\/@tint@\/@shade@ transforms are resolved by the
-- parser. \"auto\" survives in exactly one place, a run's text colour
-- ('rpColor' = 'Nothing'), because what it means depends on the shading the
-- text ends up over; everywhere else the parser writes a concrete colour.
--
-- __Text.__ Every 'Text' in the model is 'T.copy'-detached by the parser: a
-- slice of the decoded XML would pin a multi-megabyte buffer for as long as
-- the document is open (@CONTRIBUTING.md@, performance invariant 2).
--
-- __Strictness.__ Record fields are strict, but 'Seq', 'IM.IntMap' and list
-- /elements/ are lazy: the parser forces each element before storing it
-- (invariant 7), and stores lists already built.
--
-- __Three interiors are owned by their workstreams.__ 'Drawing' (and
-- everything under it) belongs to workstream D, 'ChartIR' to E and 'MathIR'
-- to F: each is produced and consumed by that one workstream, which may add
-- fields and constructors without a coordinator round trip, /provided/ the
-- types keep 'Eq' and 'Show', the walkers below ('foldBlocks' and friends,
-- 'objectImages', 'forceDocModel') and "Cmedit.TextShape"'s @docFaceNeeds@
-- stay complete for whatever is added, and nobody else constructs those
-- types positionally (use record syntax, or the workstream's own smart
-- constructors). Everything else in this module changes only through the
-- coordinator.
--
-- __Import it qualified in the editor's modules.__ 'Theme' and 'Cell' are
-- also names in the editor ("Cmedit.Render", "Cmedit.Types"); workstream
-- G's modules import this one as @DM@.
--
-- __Every type derives 'Eq' and 'Show'__: 'Show' because the model sits in
-- the editor state, which derives it; 'Eq' so tests can compare models and
-- layouts. That is why fills are this module's own 'Fill' and not
-- "Cmedit.Scene"'s @Paint@ (which has no 'Eq').
--
-- Leaf module: "Cmedit.Geom" is not even needed; from "Cmedit.Scene" only the
-- value types 'Color', 'Stop', 'LineCap' and 'LineJoin'.
module Cmedit.DocModel
  ( -- * Units
    Twip64
  , maxTwip64
  , clampTwip64
  , twip64PerTwip, twip64PerPt, twip64PerHalfPt, twip64PerEighthPt, twip64PerInch
  , twipsT, ptsT, halfPtsT, eighthPtsT, inchesT
  , emuToTwip64
  , ptToTwip64
  , twip64ToPt
  , mulDivT
  , pct50Of
  , pct100kOf
  , line240Of
  , angleRad
  , Box(..)
  , boxRight, boxBottom
    -- * Bounds (plan §5.4)
  , maxDocBlocks, maxDocPages, maxLinesPerPage, maxFloatsPerPage
  , maxFootnotesPerPage, maxStyleDepth, maxTableNestDepth, maxShapeNestDepth
  , maxMathDepth, maxFieldNestDepth, maxChartTicks, maxChartPoints
  , maxTableCols, maxTextCols, maxEmbeddedFonts, maxEmbeddedFontBytes
  , maxDocXmlBytes, maxDocParts
  , maxRunChars, maxImagePixels, maxPageImagePixels
  , maxRunSpacing, maxIndent
    -- * The document
  , DocModel(..)
  , emptyDocModel
  , Section(..)
  , SectEndnote(..)
  , SectProps(..)
  , defaultSectProps
  , sanitizeSect
  , sectBodyWidth
  , SectBreak(..)
  , Column(..)
  , DocGrid(..)
  , GridType(..)
  , PgNum(..)
  , PageVAlign(..)
  , PageBorders(..)
  , HFKind(..)
  , HdrFtrRefs(..)
  , noHdrFtr
  , hfHeader, hfFooter
  , NoteProps(..)
  , NoteRestart(..)
  , NotePos(..)
  , defaultFootnoteProps, defaultEndnoteProps
  , Theme(..)
  , defaultTheme
  , DocSettings(..)
  , defaultSettings
  , CoreProps(..)
  , EmbeddedFont(..)
  , FontInfo(..)
  , FontGeneric(..)
  , FontPitch(..)
    -- * Blocks
  , Block(..)
  , Par(..)
  , ParProps(..)
  , defaultParProps
  , Align(..)
  , LineSpacing(..)
  , TabStop(..)
  , TabKind(..)
  , TabLeader(..)
  , ParBorders(..)
  , noParBorders
  , ListLabel(..)
  , LabelSuffix(..)
  , NumFmt(..)
  , formatNumber
    -- * Borders
  , Border(..)
  , BorderStyle(..)
  , noBorder
  , borderVisible
  , strongerBorder
    -- * Tables
  , Table(..)
  , TblWidth(..)
  , TblLayout(..)
  , Row(..)
  , RowHeight(..)
  , Cell(..)
  , CellMargins(..)
  , CellBorders(..)
  , BoxBorders(..)
  , noBoxBorders
  , VAlign(..)
  , TextDir(..)
    -- * Inlines
  , Inline(..)
  , RunProps(..)
  , defaultRunProps
  , RunFonts(..)
  , FontSlot(..)
  , FontHint(..)
  , ULine(..)
  , Strike(..)
  , VertAlign(..)
  , Caps(..)
  , BreakKind(..)
  , BreakClear(..)
  , PTab(..)
  , PTabRel(..)
  , DynField(..)
  , InlineObj(..)
    -- * Floating anchors
  , FloatObj(..)
  , FloatPos(..)
  , FloatPlace(..)
  , FloatAlign(..)
  , RelFrom(..)
  , Wrap(..)
  , WrapSide(..)
    -- * Objects
  , Object(..)
  , ImageRef(..)
  , ImageKind(..)
  , Crop(..)
  , noCrop
    -- * Drawings (DrawingML, VML, SmartArt)
  , Drawing(..)
  , Shape(..)
  , ShapeKind(..)
  , Xfrm(..)
  , identityXfrm
  , ShapeGeom(..)
  , Guide(..)
  , CustPath(..)
  , PathCmd(..)
  , GeomVal(..)
  , GeomPt(..)
  , ShapeStyle(..)
  , Fill(..)
  , GradKind(..)
  , LineStyle(..)
  , DashKind(..)
  , ArrowEnd(..)
  , ArrowType(..)
  , ArrowSize(..)
  , TextBox(..)
    -- * Charts
  , ChartIR(..)
  , emptyChartIR
  , DispBlanks(..)
  , ChartText(..)
  , Plot(..)
  , PlotKind(..)
  , BarDir(..)
  , Grouping(..)
  , ScatterStyle(..)
  , RadarStyle(..)
  , Series(..)
  , SerCats(..)
  , Marker(..)
  , MarkerSym(..)
  , DataLabels(..)
  , noDataLabels
  , LabelPos(..)
  , Axis(..)
  , AxisKind(..)
  , AxisPos(..)
  , AxisCross(..)
  , CrossBetween(..)
  , TickMark(..)
  , TickLabelPos(..)
  , Legend(..)
  , LegendPos(..)
    -- * Mathematics (OMML)
  , MathIR(..)
  , MathJc(..)
  , MathNode(..)
  , MathStyle(..)
  , defaultMathStyle
  , MathScript(..)
  , FracType(..)
  , BorderBoxProps(..)
  , plainBorderBox
  , LimLoc(..)
  , MathVPos(..)
    -- * Walking the model
  , Visit(..)
  , foldBlocks
  , foldObject
  , foldDoc
  , mathArgs
  , bodyParOrds
  , forceDocModel
  , objectImages
  , storyImages
  ) where

import Data.Char (chr, ord)
import Data.Foldable (foldl', toList)
import Data.Int (Int64)
import qualified Data.IntMap.Strict as IM
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.Scene (Color(..), LineCap(..), LineJoin(..), Stop(..), black, white)

------------------------------------------------------------------------------
-- Units

-- | The layout unit: 1\/64 twip = 1\/1280 pt = 1\/92160 inch. An A4 page is
-- 762 394 units wide; 'Int64' leaves 43 bits of headroom above 'maxTwip64'.
type Twip64 = Int64

-- | The largest magnitude any length in the model may have (2^40 units,
-- about 300 km). Every helper below clamps to it, so sums of a few thousand
-- lengths and products with a percentage cannot overflow 'Int64'.
maxTwip64 :: Twip64
maxTwip64 = 1099511627776

clampTwip64 :: Twip64 -> Twip64
clampTwip64 = max (negate maxTwip64) . min maxTwip64
{-# INLINE clampTwip64 #-}

twip64PerTwip, twip64PerPt, twip64PerHalfPt, twip64PerEighthPt, twip64PerInch :: Twip64
twip64PerTwip = 64
twip64PerPt = 1280
twip64PerHalfPt = 640
twip64PerEighthPt = 160
twip64PerInch = 92160

-- Multiply an attribute value by a unit, clamping first so the product
-- cannot overflow whatever the attribute said.
scaleUnit :: Twip64 -> Int -> Twip64
scaleUnit u n =
  let lim = maxTwip64 `div` u
      n' = max (negate lim) (min lim (fromIntegral n))
  in n' * u

-- | Twentieths of a point (@w:ind@, @w:spacing@, @w:pgSz@, @dxa@ widths).
twipsT :: Int -> Twip64
twipsT = scaleUnit twip64PerTwip

-- | Whole points (@w:space@ on a border).
ptsT :: Int -> Twip64
ptsT = scaleUnit twip64PerPt

-- | Half-points (@w:sz@, @w:position@, @w:kern@).
halfPtsT :: Int -> Twip64
halfPtsT = scaleUnit twip64PerHalfPt

-- | Eighths of a point (a border's @w:sz@).
eighthPtsT :: Int -> Twip64
eighthPtsT = scaleUnit twip64PerEighthPt

-- | Whole inches (tests and defaults).
inchesT :: Int -> Twip64
inchesT = scaleUnit twip64PerInch

-- | English Metric Units (DrawingML: 914 400 per inch, so one EMU is
-- 64\/635 of a unit, which terminates in neither base 2 nor base 10).
-- Rounded to the /nearest/ unit, symmetrically about zero; 635 is odd, so
-- there are no ties and the error is at most 317\/635 of a unit, under
-- 1\/2560 pt. This is the only EMU conversion anywhere: converting an EMU
-- value twice by two formulas would break checkpoint equality.
emuToTwip64 :: Int -> Twip64
emuToTwip64 e
  | e < 0 = negate (go (negate (fromIntegral (max (-emuLim) e))))
  | otherwise = go (fromIntegral (min emuLim e))
  where
    go :: Int64 -> Twip64
    go n = (n * 64 + 317) `div` 635
    emuLim :: Int
    emuLim = 10909216931840   -- maxTwip64 * 635 / 64

-- | A length in points as a 'Double' (VML's @pt@\/@in@\/@cm@ strings, chart
-- geometry), rounded to the nearest unit. NaN and infinities are 0.
ptToTwip64 :: Double -> Twip64
ptToTwip64 p
  | isNaN p || isInfinite p = 0
  | abs p >= 858993459.2 = if p > 0 then maxTwip64 else negate maxTwip64
  | otherwise = clampTwip64 (round (p * 1280))

-- | Units to points, for the scene (one scene unit per point). Correctly
-- rounded (1280 has a factor of 5, so most values are not exact binary
-- fractions) and it round-trips: @ptToTwip64 (twip64ToPt t) == t@ for every
-- value in range.
twip64ToPt :: Twip64 -> Double
twip64ToPt t = fromIntegral t / 1280
{-# INLINE twip64ToPt #-}

-- | @mulDivT a b c@ is @a * b \/ c@ rounded to nearest, computed without
-- overflow and saturating at 'maxTwip64'; 0 when @c@ is 0. __The only way
-- to scale a length by a ratio of two lengths__ (distributing a table's
-- width over its columns, mapping a group's child space onto its box,
-- shrinking margins): a plain product of two lengths can reach 2^80.
mulDivT :: Twip64 -> Twip64 -> Twip64 -> Twip64
mulDivT a b c
  | c == 0 = 0
  | otherwise =
      let n = toInteger a * toInteger b
          d = toInteger c
          q = (2 * n + d) `div` (2 * d)
          lim = toInteger maxTwip64
      in fromInteger (max (negate lim) (min lim q))

-- | Fiftieths of a percent of a base (@w:tblW w:type="pct"@: 5000 = 100%),
-- rounded to nearest. The percentage is clamped to 0–1000%.
pct50Of :: Int -> Twip64 -> Twip64
pct50Of p base =
  let p' = fromIntegral (max 0 (min 50000 p)) :: Int64
  in clampTwip64 ((clampTwip64 base * p' + 2500) `div` 5000)

-- | Thousandths of a percent of a base (DrawingML @ST_Percentage@:
-- 100000 = 100%), rounded to nearest. Clamped to ±1000%.
pct100kOf :: Int -> Twip64 -> Twip64
pct100kOf p base =
  let p' = fromIntegral (max (-1000000) (min 1000000 p)) :: Int64
      n = clampTwip64 base * p'
  in clampTwip64 (if n >= 0 then (n + 50000) `div` 100000 else negate ((negate n + 50000) `div` 100000))

-- | 240ths of a natural line height (@w:spacing w:lineRule="auto"@:
-- 240 = single, 276 = 1.15, 480 = double), rounded to nearest. The factor is
-- clamped to 1\/240–132 lines.
line240Of :: Int -> Twip64 -> Twip64
line240Of n natural =
  let n' = fromIntegral (max 1 (min 31680 n)) :: Int64
  in clampTwip64 ((clampTwip64 natural * n' + 120) `div` 240)

-- | A DrawingML angle (60000ths of a degree, clockwise on the y-down page)
-- in radians.
angleRad :: Int -> Double
angleRad a = fromIntegral (a `rem` 21600000) * pi / 10800000

-- | An axis-aligned box in page (or object-local) space: left, top, width,
-- height. Width and height are non-negative.
data Box = Box
  { bxX :: !Twip64
  , bxY :: !Twip64
  , bxW :: !Twip64
  , bxH :: !Twip64
  } deriving (Eq, Show)

boxRight, boxBottom :: Box -> Twip64
boxRight b = bxX b + bxW b
boxBottom b = bxY b + bxH b

------------------------------------------------------------------------------
-- Bounds

-- | Paragraphs + tables in one 'DocModel', nested ones included. The parser
-- stops there and says so in 'dmNotes'.
maxDocBlocks :: Int
maxDocBlocks = 200000

-- | Pages one pagination will produce before stopping with a note.
maxDocPages :: Int
maxDocPages = 5000

-- | Lines on one page (a guard against degenerate tiny-font pages).
maxLinesPerPage :: Int
maxLinesPerPage = 2000

-- | Floats whose exclusion geometry one page will honour.
maxFloatsPerPage :: Int
maxFloatsPerPage = 64

-- | Footnotes one page will start.
maxFootnotesPerPage :: Int
maxFootnotesPerPage = 64

-- | @basedOn@ \/ @link@ \/ @numStyleLink@ chain length.
maxStyleDepth :: Int
maxStyleDepth = 32

-- | Tables inside tables. The parser flattens anything deeper into its
-- cell's paragraphs, so the model never exceeds it.
maxTableNestDepth :: Int
maxTableNestDepth = 8

-- | Groups inside groups and text boxes inside text boxes.
maxShapeNestDepth :: Int
maxShapeNestDepth = 16

-- | Nesting of 'MathNode's.
maxMathDepth :: Int
maxMathDepth = 32

-- | Nested complex fields.
maxFieldNestDepth :: Int
maxFieldNestDepth = 16

-- | Ticks on one chart axis.
maxChartTicks :: Int
maxChartTicks = 200

-- | Points in one chart series.
maxChartPoints :: Int
maxChartPoints = 10000

-- | Grid columns in a table (Word's own limit).
maxTableCols :: Int
maxTableCols = 63

-- | Text columns in a section (Word's own limit).
maxTextCols :: Int
maxTextCols = 45

-- | Embedded (@.odttf@) fonts one document may load, and their total size.
maxEmbeddedFonts, maxEmbeddedFontBytes :: Int
maxEmbeddedFonts = 16
maxEmbeddedFontBytes = 32 * 1024 * 1024

-- | Inflated XML across all parts of one open, and distinct parts read.
maxDocXmlBytes, maxDocParts :: Int
maxDocXmlBytes = 64 * 1024 * 1024
maxDocParts = 256

-- | Characters in one 'IRun'. The parser splits a longer run into pieces
-- of at most this many (see 'parInlines'), so that a pagination cursor's
-- character offset is a short seek and a page never re-shapes megabytes of
-- text to resume a paragraph.
maxRunChars :: Int
maxRunChars = 2048

-- | Decoded pixels of one picture, and of all the pictures of one page
-- (8 MP and 32 MP: 32 MiB and 128 MiB of RGBA). The page job reduces a
-- picture to fit the first and paints a placeholder past the second.
maxImagePixels, maxPageImagePixels :: Int
maxImagePixels = 8 * 1000 * 1000
maxPageImagePixels = 32 * 1000 * 1000

-- | Word's own ranges, which the parser clamps to: letter spacing and
-- baseline shift to ±1584 pt, and indents, tab stops and table indents to
-- ±22 inches. They are what keep sums over a line or a page far from
-- overflow.
maxRunSpacing, maxIndent :: Twip64
maxRunSpacing = 1584 * twip64PerPt
maxIndent = 22 * twip64PerInch

------------------------------------------------------------------------------
-- The document

-- | A whole document, resolved.
--
-- Invariants the parser guarantees and every consumer may rely on:
--
-- * 'dmSections' is non-empty, its sections' block ranges are contiguous,
--   in order, and cover 'dmBlocks' exactly (the last section may be empty
--   only if the document is). Every 'SectProps' has been through
--   'sanitizeSect'.
-- * Every index stored in the model is valid: header\/footer ids are keys of
--   'dmHdrFtrs', note ids referenced by 'IFootnoteRef'\/'IEndnoteRef' are
--   keys of 'dmFootnotes'\/'dmEndnotes' (a dangling reference is dropped at
--   parse time), an 'IAnchor' indexes its own paragraph's 'parFloats'.
-- * 'IFootnoteRef' and 'IEndnoteRef' occur only in the body (table cells
--   included): never in a header, a footer, a note or a text box, where the
--   parser drops them (plan §7).
-- * The whole value has been through 'forceDocModel': no thunk in it can
--   pin a decoded part. Equal 'RunProps', 'ParProps' and 'RunFonts' are
--   shared (the parser interns them per parse; a million unshared runs
--   would be hundreds of megabytes).
-- * Nesting respects 'maxTableNestDepth', 'maxShapeNestDepth' and
--   'maxMathDepth'; the block count respects 'maxDocBlocks'.
-- * 'parOrd' follows plan §4.3 and is non-decreasing in document order
--   over the body ('bodyParOrds'); headers, footers, notes and text boxes
--   carry @-1@. It is strictly increasing except for the two kinds of
--   paragraph that have no @\<w:p\>@ of their own in the canonical count,
--   which repeat the ordinal before them (0 at the very start): one that
--   came from a selected @mc:Fallback@, and one the parser synthesised (an
--   empty trailing section, a cell with no paragraph).
data DocModel = DocModel
  { dmSections  :: !(Seq Section)
  , dmBlocks    :: !(Seq Block)
      -- ^ The body, in document order, all sections concatenated. A
      -- pagination checkpoint addresses it by index.
  , dmHdrFtrs   :: !(IM.IntMap (Seq Block))
      -- ^ Header and footer stories by a parser-assigned id (one per part,
      -- so a header shared by ten sections is stored once).
  , dmFootnotes :: !(IM.IntMap (Seq Block))
      -- ^ Footnote bodies by @w:id@. Separator and continuation-separator
      -- notes are not stored: the layout draws its own rule.
  , dmEndnotes  :: !(IM.IntMap (Seq Block))
  , dmFootnotePr :: !NoteProps   -- ^ Document-wide footnote properties (a section's own, when it has them, are in 'spFootnotePr').
  , dmEndnotePr  :: !NoteProps
  , dmTheme     :: !Theme
  , dmSettings  :: !DocSettings
  , dmCore      :: !CoreProps
  , dmDefaultRun :: !RunProps
      -- ^ @docDefaults@ + the default paragraph style's run properties: what
      -- text with no formatting at all looks like. Object renderers start
      -- from it.
  , dmEmbedded  :: ![EmbeddedFont]   -- ^ At most 'maxEmbeddedFonts'.
  , dmFonts     :: ![FontInfo]
      -- ^ @word\/fontTable.xml@'s description of each font the document
      -- names, for choosing a substitute when it is not installed. At most
      -- 256 entries.
  , dmBackground :: !(Maybe Color)
      -- ^ @w:background@, when @w:displayBackgroundShape@ is set: painted
      -- over the whole of every page, under everything.
  , dmParCount  :: !Int
      -- ^ Canonical @\<w:p\>@ ordinals issued: one more than the largest
      -- 'parOrd' in the body.
  , dmNotes     :: ![String]
      -- ^ Honest notes for the status line ("RTL\/complex-script shaping not
      -- supported", "3 EMF pictures not shown"), deduplicated.
  , dmEstBytes  :: !Int
      -- ^ The parser's estimate of this value's live heap, in bytes, for
      -- parking inactive documents (boot libraries cannot measure it). Not
      -- part of the document: two parses of one file agree on it, and
      -- nothing in layout reads it.
  } deriving (Eq, Show)

-- | A document with one default section and no content.
emptyDocModel :: DocModel
emptyDocModel = DocModel
  { dmSections = Seq.singleton (Section 0 0 defaultSectProps Seq.empty)
  , dmBlocks = Seq.empty, dmHdrFtrs = IM.empty
  , dmFootnotes = IM.empty, dmEndnotes = IM.empty
  , dmFootnotePr = defaultFootnoteProps, dmEndnotePr = defaultEndnoteProps
  , dmTheme = defaultTheme, dmSettings = defaultSettings
  , dmCore = CoreProps T.empty T.empty
  , dmDefaultRun = defaultRunProps, dmEmbedded = [], dmFonts = [], dmBackground = Nothing
  , dmParCount = 0, dmNotes = [], dmEstBytes = 0 }

-- | One section: a run of body blocks sharing a page setup.
--
-- OOXML attaches a section's properties to its /last/ paragraph (or to the
-- body, for the final section); the parser has already turned that inside
-- out, so a consumer only ever asks "which section is block @i@ in".
data Section = Section
  { secStart :: !Int         -- ^ Index into 'dmBlocks' of the section's first block.
  , secCount :: !Int         -- ^ Number of body blocks in it (0 for an empty section).
  , secProps :: !SectProps
  , secEndnotes :: !(Seq SectEndnote)
      -- ^ The endnotes referenced from this section's body, in reference
      -- order, each once. With endnotes at section end this is the
      -- section's endnote stream; at document end the stream is the
      -- concatenation over all sections.
  } deriving (Eq, Show)

-- | One endnote of a section's stream. Endnote numbers never depend on
-- layout (they restart, at most, per section), so the parser assigns them.
data SectEndnote = SectEndnote
  { seNote   :: !Int   -- ^ The note's id (a key of 'dmEndnotes').
  , seNumber :: !Int   -- ^ Its number, to be printed in the section's endnote format; 0 for a custom mark.
  } deriving (Eq, Show)

-- | How a section /begins/ (OOXML's @w:type@ on a section's own
-- properties describes the break before it). Meaningless on the first
-- section, where the parser writes 'SbNextPage'.
data SectBreak
  = SbNextPage
  | SbContinuous    -- ^ No page break: the section starts where the last one stopped.
  | SbEvenPage      -- ^ Starts on the next even page, leaving a blank one if needed.
  | SbOddPage
  | SbNextColumn
  deriving (Eq, Show)

-- | A text column: its width and the gap to the next one (0 after the last).
data Column = Column
  { colW   :: !Twip64
  , colGap :: !Twip64
  } deriving (Eq, Show)

data GridType
  = GridNone
  | GridLines          -- ^ Lines snap to 'dgLinePitch'.
  | GridLinesAndChars  -- ^ Line pitch; the character grid is not modelled (treated as 'GridLines').
  | GridSnapToChars    -- ^ As above.
  deriving (Eq, Show)

-- | @w:docGrid@.
data DocGrid = DocGrid
  { dgType      :: !GridType
  , dgLinePitch :: !Twip64   -- ^ 0 when absent (then no snapping whatever the type).
  } deriving (Eq, Show)

-- | @w:pgNumType@.
data PgNum = PgNum
  { pnStart :: !(Maybe Int)  -- ^ Restart the section's page number here; 'Nothing' continues from the previous section.
  , pnFmt   :: !NumFmt       -- ^ How @PAGE@ fields in this section print.
  } deriving (Eq, Show)

-- | Vertical placement of the body on a short page (@w:vAlign@).
data PageVAlign = PvTop | PvCenter | PvBottom | PvJustify
  deriving (Eq, Show)

-- | @w:pgBorders@.
data PageBorders = PageBorders
  { pbTop, pbLeft, pbBottom, pbRight :: !Border
  , pbFromText  :: !Bool   -- ^ 'bdSpace' is measured from the text area ('True') or from the page edge.
  , pbFirstOnly :: !Bool   -- ^ @w:display="firstPage"@.
  , pbNotFirst  :: !Bool   -- ^ @w:display="notFirstPage"@.
  } deriving (Eq, Show)

-- | Which of a section's three headers (or footers) a page uses.
data HFKind
  = HFDefault   -- ^ Odd pages, or every page.
  | HFFirst     -- ^ The section's first page, when 'spTitlePg'.
  | HFEven      -- ^ Even pages, when 'setEvenAndOdd'.
  deriving (Eq, Ord, Show)

-- | A section's header and footer stories as keys of 'dmHdrFtrs'.
--
-- __Inheritance is already resolved.__ A section that names no header of
-- some kind inherits the previous section's of that kind; the parser has
-- copied the id forward, so 'Nothing' means "there is none", full stop.
-- Which kind a page uses is the layout's decision ('spTitlePg',
-- 'setEvenAndOdd', the page's parity).
data HdrFtrRefs = HdrFtrRefs
  { hfHdrDefault, hfHdrFirst, hfHdrEven :: !(Maybe Int)
  , hfFtrDefault, hfFtrFirst, hfFtrEven :: !(Maybe Int)
  } deriving (Eq, Show)

noHdrFtr :: HdrFtrRefs
noHdrFtr = HdrFtrRefs Nothing Nothing Nothing Nothing Nothing Nothing

-- | The header (footer) story of a kind, if the section has one.
hfHeader, hfFooter :: HdrFtrRefs -> HFKind -> Maybe Int
hfHeader r k = case k of HFDefault -> hfHdrDefault r; HFFirst -> hfHdrFirst r; HFEven -> hfHdrEven r
hfFooter r k = case k of HFDefault -> hfFtrDefault r; HFFirst -> hfFtrFirst r; HFEven -> hfFtrEven r

-- | A section's page setup.
--
-- Every value has been through 'sanitizeSect', so: the page is 0.1–22
-- inches each way; margins are non-negative and leave a body at least half
-- an inch wide and high; 'spCols' is non-empty, has at most 'maxTextCols'
-- entries and fits the body width. The gutter is already folded into the
-- margins by the parser (left, or top with @gutterAtTop@).
data SectProps = SectProps
  { spPageW, spPageH :: !Twip64
      -- ^ As written in @w:pgSz@ (@w:orient@ is only a hint to a printer: a
      -- landscape page already has its width and height swapped).
  , spMarL, spMarR   :: !Twip64
  , spMarT, spMarB   :: !Twip64   -- ^ Magnitudes; see 'spFixedT'.
  , spFixedT, spFixedB :: !Bool
      -- ^ The margin was written negative: the body starts exactly there and
      -- a tall header overlaps it instead of pushing it down.
  , spHdrDist, spFtrDist :: !Twip64  -- ^ Page edge to the header's top \/ the footer's bottom.
  , spCols     :: ![Column]
  , spColSep   :: !Bool           -- ^ A vertical rule between columns.
  , spGrid     :: !DocGrid
  , spPgNum    :: !PgNum
  , spBreak    :: !SectBreak
  , spTitlePg  :: !Bool           -- ^ The first page uses the 'HFFirst' header and footer.
  , spHdrFtr   :: !HdrFtrRefs
  , spVAlign   :: !PageVAlign
  , spBorders  :: !(Maybe PageBorders)
  , spFootnotePr :: !(Maybe NoteProps)   -- ^ Overrides 'dmFootnotePr' for this section.
  , spEndnotePr  :: !(Maybe NoteProps)
  , spRtl      :: !Bool           -- ^ @w:bidi@: columns run right to left. Not honoured (plan §3.2); a note says so.
  } deriving (Eq, Show)

-- | US Letter, one-inch margins, one column: what Word assumes for a
-- document with no @w:sectPr@ at all.
defaultSectProps :: SectProps
defaultSectProps = SectProps
  { spPageW = twipsT 12240, spPageH = twipsT 15840
  , spMarL = twipsT 1440, spMarR = twipsT 1440
  , spMarT = twipsT 1440, spMarB = twipsT 1440
  , spFixedT = False, spFixedB = False
  , spHdrDist = twipsT 720, spFtrDist = twipsT 720
  , spCols = [Column (twipsT 9360) 0], spColSep = False
  , spGrid = DocGrid GridNone 0
  , spPgNum = PgNum Nothing NfDecimal
  , spBreak = SbNextPage, spTitlePg = False, spHdrFtr = noHdrFtr
  , spVAlign = PvTop, spBorders = Nothing
  , spFootnotePr = Nothing, spEndnotePr = Nothing, spRtl = False }

-- | The width between the left and right margins.
sectBodyWidth :: SectProps -> Twip64
sectBodyWidth sp = spPageW sp - spMarL sp - spMarR sp

-- | Clamp a page setup to Word's own limits (plan §7): the page to 0.1–22
-- inches, margins made non-negative and shrunk proportionally until the
-- body is at least half an inch each way (or the whole page, if the page is
-- smaller than that), header and footer distances into the page, and the
-- columns to 1–'maxTextCols' entries of positive width that fit the body
-- (anything else becomes one full-width column). Idempotent. The parser
-- applies it to every section; layout may then divide by a column width or
-- subtract margins without checking.
sanitizeSect :: SectProps -> SectProps
sanitizeSect sp =
  let lo = twip64PerInch `div` 10
      hi = 22 * twip64PerInch
      w = max lo (min hi (spPageW sp))
      h = max lo (min hi (spPageH sp))
      minBody = twip64PerInch `div` 2
      fit total a b =
        let a' = min total (abs a); b' = min total (abs b)
            avail = max 0 (total - min total minBody)
        in if a' + b' <= avail then (a', b')
           else let a2 = min avail (max 0 (mulDivT a' avail (a' + b'))) in (a2, avail - a2)
      (ml, mr) = fit w (spMarL sp) (spMarR sp)
      (mt, mb) = fit h (spMarT sp) (spMarB sp)
      body = w - ml - mr
      cols0 = take maxTextCols (spCols sp)
      colsOK = not (null cols0)
            && all (\c -> colW c > 0 && colGap c >= 0) cols0
            && sum (map colW cols0) + sum (map colGap (dropLast cols0)) <= body
      cols | colsOK = zeroLastGap cols0
           | otherwise = [Column body 0]
      pitch = max 0 (min h (dgLinePitch (spGrid sp)))
  in sp { spPageW = w, spPageH = h
        , spMarL = ml, spMarR = mr, spMarT = mt, spMarB = mb
        , spHdrDist = max 0 (min h (spHdrDist sp))
        , spFtrDist = max 0 (min h (spFtrDist sp))
        , spCols = cols
        , spGrid = (spGrid sp) { dgLinePitch = pitch } }
  where
    dropLast xs = take (length xs - 1) xs
    zeroLastGap xs = case reverse xs of
      (c : r) -> reverse (c { colGap = 0 } : r)
      [] -> []

-- | Where a note's number restarts (@w:numRestart@).
data NoteRestart = NrContinuous | NrEachSect | NrEachPage
  deriving (Eq, Show)

-- | Where notes are set. Footnotes are always at the page bottom here
-- (@beneathText@ is treated the same, with no note); endnotes at the end of
-- the document or of each section. Position is a document-wide setting:
-- the layout reads 'npPos' __only from 'dmEndnotePr'__ and ignores it in a
-- section's own 'spEndnotePr' (whose format, start and restart do apply).
data NotePos = NpPageBottom | NpSectEnd | NpDocEnd
  deriving (Eq, Show)

-- | @w:footnotePr@ \/ @w:endnotePr@.
data NoteProps = NoteProps
  { npPos     :: !NotePos
  , npFmt     :: !NumFmt
  , npStart   :: !Int          -- ^ First number (1 unless overridden).
  , npRestart :: !NoteRestart
  } deriving (Eq, Show)

defaultFootnoteProps, defaultEndnoteProps :: NoteProps
defaultFootnoteProps = NoteProps NpPageBottom NfDecimal 1 NrContinuous
defaultEndnoteProps = NoteProps NpDocEnd NfLowerRoman 1 NrContinuous

-- | The theme, kept for the object renderers (a chart with no explicit
-- series colours cycles 'thAccents'). Body text never consults it: its
-- theme references were resolved by the parser.
data Theme = Theme
  { thMajorLatin, thMinorLatin :: !Text   -- ^ Heading and body faces.
  , thMajorEA, thMinorEA       :: !Text   -- ^ Empty when the theme names none.
  , thMajorCs, thMinorCs       :: !Text
  , thDk1, thLt1, thDk2, thLt2 :: !Color
  , thAccents                  :: ![Color]   -- ^ @accent1@..@accent6@, exactly six.
  , thHlink, thFolHlink        :: !Color
  } deriving (Eq, Show)

-- | The Office 2013+ theme, used when the package has none.
defaultTheme :: Theme
defaultTheme = Theme
  { thMajorLatin = "Calibri Light", thMinorLatin = "Calibri"
  , thMajorEA = T.empty, thMinorEA = T.empty, thMajorCs = T.empty, thMinorCs = T.empty
  , thDk1 = black, thLt1 = white, thDk2 = rgb 0x44 0x54 0x6a, thLt2 = rgb 0xe7 0xe6 0xe6
  , thAccents = [ rgb 0x44 0x72 0xc4, rgb 0xed 0x7d 0x31, rgb 0xa5 0xa5 0xa5
                , rgb 0xff 0xc0 0x00, rgb 0x5b 0x9b 0xd5, rgb 0x70 0xad 0x47 ]
  , thHlink = rgb 0x05 0x63 0xc1, thFolHlink = rgb 0x95 0x4f 0x72 }
  where rgb :: Int -> Int -> Int -> Color
        rgb r g b = Color (fromIntegral r / 255) (fromIntegral g / 255) (fromIntegral b / 255) 1

-- | The parts of @word\/settings.xml@ that change layout.
data DocSettings = DocSettings
  { setDefaultTab   :: !Twip64  -- ^ @w:defaultTabStop@; always positive (720 twips when absent or non-positive).
  , setEvenAndOdd   :: !Bool    -- ^ @w:evenAndOddHeaders@: even pages use the 'HFEven' stories.
  , setMirrorMargins :: !Bool   -- ^ Left and right margins swap on even pages.
  , setCompatMode   :: !Int     -- ^ @compatibilityMode@ (15 = Word 2013+; 0 when absent, which Word reads as 12).
  , setNoteNoKinsoku :: !Bool   -- ^ @w:kinsoku@ switched off document-wide: no CJK line-start\/end rules.
  , setNoBreakBefore :: !Text
      -- ^ Custom kinsoku: characters that may not begin a line
      -- (@w:noLineBreaksBefore@), empty for the built-in set.
  , setNoBreakAfter  :: !Text   -- ^ Characters that may not end a line.
  , setSplitPgBreakAndParaMark :: !Bool
      -- ^ Compat: when a page break is the last thing in its paragraph, the
      -- paragraph mark still moves to the next page (an empty line at its
      -- top). Off, which is the default at every compatibility mode, the
      -- mark stays with the break and the next page starts with the next
      -- block.
  , setDoNotExpandShiftReturn :: !Bool
      -- ^ Compat: a justified line ended by a line break is not stretched.
  , setUlTrailSpace :: !Bool    -- ^ Compat: underline trailing spaces.
  , setNoColumnBalance :: !Bool -- ^ Compat: do not balance columns at a continuous section break.
  , setAdjustLineHeightInTable :: !Bool  -- ^ Compat: the document grid applies inside table cells.
  , setAllowSpaceOfSameStyleInTable :: !Bool
      -- ^ Compat: contextual spacing is ignored inside tables unless this is set.
  , setUseFELayout  :: !Bool    -- ^ Compat: East Asian line-breaking rules for all text.
  , setNoHtmlParaSpacing :: !Bool
      -- ^ @w:doNotUseHTMLParagraphAutoSpacing@: the space after one paragraph
      -- and before the next /add up/; without it they collapse to the larger
      -- (both measured against LibreOffice).
  } deriving (Eq, Show)

defaultSettings :: DocSettings
defaultSettings = DocSettings
  { setDefaultTab = twipsT 720, setEvenAndOdd = False, setMirrorMargins = False
  , setCompatMode = 15, setNoteNoKinsoku = False
  , setNoBreakBefore = T.empty, setNoBreakAfter = T.empty
  , setSplitPgBreakAndParaMark = False, setDoNotExpandShiftReturn = False
  , setUlTrailSpace = False, setNoColumnBalance = False
  , setAdjustLineHeightInTable = False, setAllowSpaceOfSameStyleInTable = False
  , setUseFELayout = False, setNoHtmlParaSpacing = False }

-- | @docProps\/core.xml@. The parser has already substituted these into
-- @TITLE@ and @AUTHOR@ fields; they are kept for the status line.
data CoreProps = CoreProps
  { cpTitle  :: !Text
  , cpAuthor :: !Text
  } deriving (Eq, Show)

-- | One embedded font of @word\/fontTable.xml@. The model records /where/
-- the obfuscated bytes are; the driver reads the member, XORs its first 32
-- bytes with the key (the GUID's 16 bytes, reversed, applied twice) and
-- hands the result to @Cmedit.Font.parseFont@.
data EmbeddedFont = EmbeddedFont
  { efFamily :: !Text    -- ^ The @w:font w:name@ the document's runs refer to.
  , efBold   :: !Bool
  , efItalic :: !Bool
  , efPart   :: !Text    -- ^ Canonical ZIP member path (@word\/fonts\/font1.odttf@).
  , efKey    :: !Text    -- ^ @w:fontKey@ as written: @{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}@.
  } deriving (Eq, Show)

-- | @w:family@: the generic kind of a font.
data FontGeneric = FgAuto | FgRoman | FgSwiss | FgModern | FgScript | FgDecorative
  deriving (Eq, Show)

-- | @w:pitch@.
data FontPitch = FpDefault | FpFixed | FpVariable
  deriving (Eq, Show)

-- | One @w:font@ of the font table: what the document knows about a font
-- it names, so that a missing one is replaced by something of the same
-- kind ("Cmedit.TextShape"'s @faceRequests@).
data FontInfo = FontInfo
  { fiName     :: !Text       -- ^ As the runs write it.
  , fiAltNames :: ![Text]     -- ^ @w:altName@, split at commas: other names for the same design, tried before a substitute.
  , fiGeneric  :: !FontGeneric
  , fiPitch    :: !FontPitch
  , fiSymbol   :: !Bool       -- ^ @w:charset w:val="02"@: a symbol encoding.
  } deriving (Eq, Show)

------------------------------------------------------------------------------
-- Blocks

-- | A block of a story (the body, a header, a note, a table cell, a text
-- box).
--
-- __There is no page-break, column-break or section-break block.__ In OOXML
-- a page or column break is a character inside a run ('IBreak'), and text
-- after it continues the same paragraph on the next page; modelling it as a
-- block would split that paragraph in two and lose its ordinal, its spacing
-- and its justification. @w:pageBreakBefore@ is the paragraph property
-- 'ppPageBreakBefore'. A section boundary is not a block either: it is the
-- edge between two 'Section' ranges.
data Block
  = BPar !Par
  | BTable !Table
  deriving (Eq, Show)

-- | A paragraph.
data Par = Par
  { parProps   :: !ParProps
  , parOrd     :: !Int
      -- ^ The canonical @\<w:p\>@ ordinal of plan §4.3 for a body paragraph
      -- (cells included); @-1@ in headers, footers, notes and text boxes.
  , parList    :: !(Maybe ListLabel)
  , parMark    :: !RunProps
      -- ^ The paragraph mark's run properties: they set the line height of
      -- an empty paragraph and of the mark's share of the last line.
  , parInlines :: !(Seq Inline)
      -- ^ A pagination cursor addresses this by index, so its order and
      -- length are part of the contract, and the parser builds it by one
      -- deterministic rule: adjacent 'IRun's with equal properties are
      -- merged; the merged text is then cut into pieces of exactly
      -- 'maxRunChars' characters (the last one shorter), a cut moving
      -- /back/ to the nearest position that is not before a combining mark
      -- (U+0300–U+036F, U+20D0–U+20FF, U+FE00–U+FE0F, U+200D) so a cluster
      -- is never split; no 'IRun' is empty. Kerning is not applied across a
      -- cut, like any other run boundary.
  , parFloats  :: !(Seq FloatObj)   -- ^ The paragraph's anchored objects; an 'IAnchor' says where each is anchored.
  } deriving (Eq, Show)

data Align
  = AlLeft
  | AlCenter
  | AlRight
  | AlBoth        -- ^ Justified; the last line is left-aligned.
  | AlDistribute  -- ^ Justified, the last line included.
  deriving (Eq, Show)

-- | @w:spacing w:line@ with its rule.
data LineSpacing
  = LineAuto !Int        -- ^ In 240ths of the line's natural height ('line240Of'); 240 is single.
  | LineExact !Twip64    -- ^ Exactly this, clipping taller content.
  | LineAtLeast !Twip64  -- ^ The natural height, but no less than this.
  deriving (Eq, Show)

data TabKind = TabLeft | TabCenter | TabRight | TabDecimal | TabBar
  deriving (Eq, Show)

data TabLeader = LeaderNone | LeaderDot | LeaderHyphen | LeaderUnderscore | LeaderMiddleDot
  deriving (Eq, Show)

-- | A custom tab stop. Positions are measured from the paragraph's
-- /left margin edge/ (the column's left edge), not from its indent.
data TabStop = TabStop
  { tsPos    :: !Twip64
  , tsKind   :: !TabKind
  , tsLeader :: !TabLeader
  } deriving (Eq, Show)

-- | A paragraph's six borders.
data ParBorders = ParBorders
  { pbdTop, pbdLeft, pbdBottom, pbdRight :: !Border
  , pbdBetween :: !Border   -- ^ Drawn between consecutive paragraphs with identical borders, in place of their facing top and bottom.
  , pbdBar     :: !Border   -- ^ A bar on the outside edge of the page.
  } deriving (Eq, Show)

noParBorders :: ParBorders
noParBorders = ParBorders noBorder noBorder noBorder noBorder noBorder noBorder

-- | A paragraph's properties after the whole cascade (document defaults,
-- style chain, table style and conditional formatting, numbering level,
-- direct formatting).
data ParProps = ParProps
  { ppAlign       :: !Align
  , ppIndLeft     :: !Twip64   -- ^ From the column's left edge (may be negative). Every indent and tab position is within ±'maxIndent'.
  , ppIndRight    :: !Twip64
  , ppIndFirst    :: !Twip64   -- ^ Extra indent of the first line; negative is a hanging indent.
  , ppSpaceBefore :: !Twip64   -- ^ Non-negative. @beforeAutospacing@ is already resolved to 14 pt.
  , ppSpaceAfter  :: !Twip64
  , ppLine        :: !LineSpacing
  , ppContextual  :: !Bool     -- ^ Drop the spacing between this paragraph and a neighbour of the same 'ppStyle'.
  , ppKeepNext    :: !Bool
  , ppKeepLines   :: !Bool
  , ppWidowControl :: !Bool
  , ppPageBreakBefore :: !Bool
  , ppTabs        :: ![TabStop]
      -- ^ Ascending by position, cleared stops already removed, the
      -- numbering level's own stop merged in. Beyond the last one the
      -- default stops ('setDefaultTab') apply.
  , ppBorders     :: !ParBorders
  , ppShade       :: !(Maybe Color)   -- ^ Background (a @w:shd@ pattern is blended to one colour by the parser).
  , ppStyle       :: !Int
      -- ^ The paragraph style, interned to a small integer by the parser
      -- (equal ids, equal style). Only ever compared, for 'ppContextual'.
  , ppOutlineLvl  :: !Int      -- ^ 0–8 for a heading, @-1@ for body text.
  , ppSnapToGrid  :: !Bool     -- ^ Take part in the section's 'DocGrid' (on by default).
  , ppRtl         :: !Bool     -- ^ @w:bidi@. Laid out left to right regardless (plan §3.2); the parser adds the note.
  } deriving (Eq, Show)

defaultParProps :: ParProps
defaultParProps = ParProps
  { ppAlign = AlLeft, ppIndLeft = 0, ppIndRight = 0, ppIndFirst = 0
  , ppSpaceBefore = 0, ppSpaceAfter = 0, ppLine = LineAuto 240
  , ppContextual = False, ppKeepNext = False, ppKeepLines = False
  , ppWidowControl = True, ppPageBreakBefore = False
  , ppTabs = [], ppBorders = noParBorders, ppShade = Nothing
  , ppStyle = 0, ppOutlineLvl = -1, ppSnapToGrid = True, ppRtl = False }

-- | What follows a list label.
data LabelSuffix
  = SuffixTab     -- ^ Advance to the next tab stop (normally the hanging indent).
  | SuffixSpace
  | SuffixNothing
  deriving (Eq, Show)

-- | A list item's label, finished: the counters were run in document order
-- by the parser (numbering depends on document order alone, never on
-- layout), so this is plain text to set at the start of the first line.
-- The level's indents are already in the paragraph's 'ParProps'.
data ListLabel = ListLabel
  { llText   :: !Text         -- ^ "1.2.", "(a)", or a bullet character (Symbol\/Wingdings code points as written; "Cmedit.TextShape" maps them). May be empty.
  , llProps  :: !RunProps     -- ^ The level's run properties over the paragraph mark's.
  , llSuffix :: !LabelSuffix
  , llAlign  :: !Align        -- ^ @w:lvlJc@: the label is left-, centre- or right-aligned /at/ the first-line position.
  , llLevel  :: !Int          -- ^ 0–8.
  } deriving (Eq, Show)

-- | Number formats shared by list levels, page numbers and note marks.
data NumFmt
  = NfDecimal
  | NfDecimalZero   -- ^ 01, 02, … 10.
  | NfLowerLetter   -- ^ a … z, aa, bb, …
  | NfUpperLetter
  | NfLowerRoman
  | NfUpperRoman
  | NfChicago       -- ^ *, †, ‡, §, **, … up to §§§§ (16); decimal beyond, so a mark is never long.
  | NfBullet        -- ^ Not a number: the level text is the label.
  | NfNone          -- ^ No number at all.
  deriving (Eq, Show)

-- | A counter value in a format. The one implementation, shared by the
-- parser (list labels), the layout (@PAGE@ fields, note marks) and the
-- painter (@NUMPAGES@), so they can never print different numerals.
-- Non-positive values and values past a format's range print as decimal.
formatNumber :: NumFmt -> Int -> Text
formatNumber fmt n = case fmt of
  NfDecimal -> dec
  NfDecimalZero | n >= 0 && n < 10 -> T.pack ('0' : show n)
                | otherwise -> dec
  NfLowerLetter -> letters 'a'
  NfUpperLetter -> letters 'A'
  NfLowerRoman -> maybe dec T.toLower roman
  NfUpperRoman -> maybe dec id roman
  NfChicago | n >= 1 && n <= 16 ->
                let syms = "*\x2020\x2021\x00a7" :: String
                    (q, r) = (n - 1) `divMod` 4
                in T.replicate (q + 1) (T.singleton (syms !! r))
            | otherwise -> dec
  NfBullet -> T.empty
  NfNone -> T.empty
  where
    dec = T.pack (show n)
    -- Word repeats the letter: 27 is "aa", 28 "bb", 53 "aaa".
    letters base
      | n >= 1 && n <= 780 =
          let (q, r) = (n - 1) `divMod` 26
          in T.replicate (q + 1) (T.singleton (chr (ord base + r)))
      | otherwise = dec
    roman
      | n >= 1 && n <= 32767 = Just (T.pack (go n table))
      | otherwise = Nothing
    go 0 _ = []
    go _ [] = []
    go k ts@((v, s) : rest)
      | k >= v = s ++ go (k - v) ts
      | otherwise = go k rest
    table :: [(Int, String)]
    table = [ (1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC")
            , (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I") ]

------------------------------------------------------------------------------
-- Borders

data BorderStyle
  = BsNone
  | BsSingle
  | BsThick
  | BsDouble
  | BsTriple
  | BsDotted
  | BsDashed
  | BsDotDash
  | BsDotDotDash
  | BsWave
  | BsOther     -- ^ Any of the ~190 art and compound styles: drawn as 'BsSingle'.
  deriving (Eq, Show)

-- | One border edge.
data Border = Border
  { bdStyle :: !BorderStyle
  , bdWidth :: !Twip64   -- ^ Line width (from eighths of a point; the parser clamps to Word's 1\/4–6 pt for a visible border).
  , bdSpace :: !Twip64   -- ^ Gap between the border and what it surrounds.
  , bdColor :: !Color    -- ^ \"auto\" is already black.
  } deriving (Eq, Show)

noBorder :: Border
noBorder = Border BsNone 0 0 black

-- | Does the edge draw anything?
borderVisible :: Border -> Bool
borderVisible b = bdStyle b /= BsNone && bdWidth b > 0

-- | The winner where two cells' borders share an edge (collapsed borders,
-- ECMA-376 §17.4.66, simplified): a visible border beats none; then the
-- wider; then the heavier style (double and triple over thick over single
-- over dashes over dots); then the darker colour; then the first argument.
-- Total, and @strongerBorder a a == a@. Table layout applies it; it lives
-- here so the layout and its tests cannot disagree about the rule.
strongerBorder :: Border -> Border -> Border
strongerBorder a b
  | not (borderVisible b) = a
  | not (borderVisible a) = b
  | bdWidth a /= bdWidth b = if bdWidth a > bdWidth b then a else b
  | rank a /= rank b = if rank a > rank b then a else b
  | lum b < lum a = b
  | otherwise = a
  where
    rank :: Border -> Int
    rank x = case bdStyle x of
      BsTriple -> 7; BsDouble -> 6; BsThick -> 5; BsSingle -> 4; BsOther -> 4
      BsWave -> 3; BsDashed -> 2; BsDotDash -> 2; BsDotDotDash -> 2
      BsDotted -> 1; BsNone -> 0
    lum x = let Color r g bl _ = bdColor x in 0.2126 * r + 0.7152 * g + 0.0722 * bl

------------------------------------------------------------------------------
-- Tables

-- | A width as OOXML writes it (@w:tblW@, @w:tcW@).
data TblWidth
  = TwAuto
  | TwDxa !Twip64
  | TwPct !Int      -- ^ Fiftieths of a percent of the available width ('pct50Of').
  deriving (Eq, Show)

data TblLayout
  = TblFixed     -- ^ Column widths are the grid's.
  | TblAutoFit   -- ^ Widths adapt to content, starting from the grid.
  deriving (Eq, Show)

data VAlign = VaTop | VaCenter | VaBottom
  deriving (Eq, Show)

-- | Text direction in a cell or text box.
data TextDir
  = TdLrTb    -- ^ Ordinary horizontal text.
  | TdTbRl    -- ^ Rotated a quarter turn clockwise (lines run top to bottom, stacking right to left).
  | TdBtLr    -- ^ Rotated a quarter turn counter-clockwise.
  deriving (Eq, Show)

-- | Padding inside a cell.
data CellMargins = CellMargins
  { cmTop, cmLeft, cmBottom, cmRight :: !Twip64
  } deriving (Eq, Show)

-- | A cell's own borders after the cascade.
--
-- __The model holds the inputs to conflict resolution, not its result.__
-- The parser resolves /which border each cell asks for on each side/: table
-- style, conditional formatting (@tblLook@\/@cnfStyle@), @w:tblBorders@
-- with its @insideH@\/@insideV@ distributed to the interior edges, then
-- @w:tcBorders@. Two neighbours may still ask for different borders on the
-- edge they share; the layout settles that with 'strongerBorder', because
-- only it knows which edges actually meet (a row split across pages closes
-- with the cell's own border, not its neighbour's).
data CellBorders = CellBorders
  { cbTop, cbLeft, cbBottom, cbRight :: !Border
  , cbTl2br, cbTr2bl :: !Border    -- ^ Diagonals.
  } deriving (Eq, Show)

-- | Four edges of a box.
data BoxBorders = BoxBorders
  { bbTop, bbLeft, bbBottom, bbRight :: !Border
  } deriving (Eq, Show)

noBoxBorders :: BoxBorders
noBoxBorders = BoxBorders noBorder noBorder noBorder noBorder

data RowHeight
  = RhAuto
  | RhAtLeast !Twip64
  | RhExact !Twip64
  deriving (Eq, Show)

-- | A table cell.
--
-- __Vertical merges are explicit row spans.__ The cell that starts a merge
-- has 'cellRowSpan' = the number of rows it covers (1 for an ordinary
-- cell). Each cell it covers in a later row is still present in that row,
-- at the same 'cellGridCol' and 'cellGridSpan', with 'cellRowSpan' = 0 and
-- no blocks: a /covered/ cell. It takes no content and draws no shading,
-- but its bottom and side borders are the merged cell's borders on that
-- row, which is how OOXML specifies them.
data Cell = Cell
  { cellGridCol  :: !Int
      -- ^ The first grid column it occupies, as an __absolute__ index into
      -- 'tblGrid' (0-based; at least the row's 'rowGridBefore'). A covered
      -- cell has the same value as the cell that covers it, whatever its
      -- own row's 'rowGridBefore', which is what lets a pagination cursor
      -- key cells by it across rows.
  , cellGridSpan :: !Int          -- ^ Grid columns it spans, at least 1; never past the grid.
  , cellRowSpan  :: !Int          -- ^ See above: 0 = covered, otherwise rows spanned (never past the table's last row).
  , cellWidth    :: !TblWidth     -- ^ @w:tcW@: the preferred width, an input to auto-fit.
  , cellMar      :: !CellMargins  -- ^ Resolved (@w:tcMar@ over the table's and the style's defaults).
  , cellBorders  :: !CellBorders
  , cellShade    :: !(Maybe Color)
  , cellVAlign   :: !VAlign
  , cellTextDir  :: !TextDir
  , cellNoWrap   :: !Bool
  , cellBlocks   :: !(Seq Block)
      -- ^ Never empty for an uncovered cell (OOXML requires a paragraph; the
      -- parser supplies an empty one if a producer left it out).
  } deriving (Eq, Show)

data Row = Row
  { rowCells      :: !(Seq Cell)   -- ^ Ascending by 'cellGridCol', non-overlapping.
  , rowHeader     :: !Bool
      -- ^ Repeats at the top of each page the table continues on. Only a
      -- leading run of rows can be headers; the parser clears the flag on
      -- any later row.
  , rowCantSplit  :: !Bool
  , rowHeight     :: !RowHeight
  , rowGridBefore :: !Int          -- ^ Grid columns skipped before the first cell.
  , rowGridAfter  :: !Int
  } deriving (Eq, Show)

-- | A table. A floating table (@w:tblpPr@) is laid out in the flow, with a
-- note; a table nested deeper than 'maxTableNestDepth' never reaches the
-- model.
data Table = Table
  { tblGrid     :: ![Twip64]
      -- ^ @w:tblGrid@: one width per grid column, 1 to 'maxTableCols'
      -- entries, each non-negative. A missing or short grid is completed by
      -- the parser from the cells' widths, so every cell's columns exist.
  , tblWidth    :: !TblWidth
  , tblLayout   :: !TblLayout
  , tblAlign    :: !Align        -- ^ 'AlLeft', 'AlCenter' or 'AlRight' only.
  , tblIndent   :: !Twip64       -- ^ @w:tblInd@, from the column's left edge; within ±'maxIndent'.
  , tblCellSpacing :: !Twip64    -- ^ Gap between cells; non-zero switches border collapsing off.
  , tblBorders  :: !BoxBorders
      -- ^ The table's own outer borders. Drawn only when 'tblCellSpacing' is
      -- non-zero (a frame around the separated cells); with collapsed
      -- borders they are already in the outer cells' 'cellBorders'.
  , tblRows     :: !(Seq Row)    -- ^ Non-empty.
  } deriving (Eq, Show)

------------------------------------------------------------------------------
-- Inlines

-- | Which of a run's four fonts a character takes.
data FontSlot = SlotAscii | SlotHAnsi | SlotEastAsia | SlotCs
  deriving (Eq, Ord, Show)

-- | @w:rFonts w:hint@: which slot the ambiguous ranges (general
-- punctuation, Latin-1 symbols, …) fall into.
data FontHint = HintDefault | HintEastAsia | HintCs
  deriving (Eq, Show)

-- | A run's four fonts as /family names/: theme references
-- (@w:asciiTheme="minorHAnsi"@) are already replaced by the theme's face
-- names. Never empty: an unspecified slot inherits through the cascade
-- down to the document defaults, and the parser's last resort is
-- "Times New Roman".
data RunFonts = RunFonts
  { rfAscii    :: !Text
  , rfHAnsi    :: !Text
  , rfEastAsia :: !Text
  , rfCs       :: !Text
  , rfHint     :: !FontHint
  } deriving (Eq, Show)

data ULine
  = UlNone
  | UlSingle
  | UlWords        -- ^ Single, skipping spaces.
  | UlDouble
  | UlThick
  | UlDotted
  | UlDash
  | UlDotDash
  | UlDotDotDash
  | UlWave
  deriving (Eq, Show)

data Strike = StrikeNone | StrikeSingle | StrikeDouble
  deriving (Eq, Show)

data VertAlign = VertBaseline | VertSuper | VertSub
  deriving (Eq, Show)

data Caps = CapsNone | CapsSmall | CapsAll
  deriving (Eq, Show)

-- | A run's properties after the whole cascade (document defaults,
-- paragraph style, character style, table style, direct formatting).
--
-- __Hidden text never reaches the model.__ Runs under @w:vanish@, @w:del@
-- and @w:moveFrom@ are dropped by the parser (their paragraph and its
-- ordinal remain). @w:webHidden@ text is /kept/: it is hidden only in
-- Word's web layout, and this is a print layout.
data RunProps = RunProps
  { rpFonts     :: !RunFonts
  , rpSizeHp    :: !Int       -- ^ Size in half-points, 2–3276 (1–1638 pt, Word's range).
  , rpBold      :: !Bool
  , rpItalic    :: !Bool
  , rpUnderline :: !ULine
  , rpUlColor   :: !(Maybe Color)   -- ^ 'Nothing': the text's colour.
  , rpStrike    :: !Strike
  , rpColor     :: !(Maybe Color)
      -- ^ 'Nothing' is \"auto\": black, or white over a dark shading (the
      -- painter decides, since it knows what the text sits on).
  , rpHighlight :: !(Maybe Color)   -- ^ @w:highlight@, one of the 16 fixed colours.
  , rpShade     :: !(Maybe Color)   -- ^ Run shading, drawn under the highlight.
  , rpVertAlign :: !VertAlign
  , rpPosition  :: !Twip64    -- ^ @w:position@: raise (positive) or lower the baseline. Within ±'maxRunSpacing'.
  , rpCaps      :: !Caps
  , rpSpacing   :: !Twip64    -- ^ @w:spacing@: added after every character (may be negative). Within ±'maxRunSpacing'.
  , rpScale     :: !Int       -- ^ @w:w@: horizontal scaling in percent, 1–600 (100 = none).
  , rpKernHp    :: !Int
      -- ^ @w:kern@: pair kerning applies when this is positive /and/
      -- 'rpSizeHp' is at least this many half-points. 0 = kerning off.
  , rpBorder    :: !Border    -- ^ @w:bdr@: a box around the run.
  , rpRtl       :: !Bool      -- ^ @w:rtl@. Set left to right regardless (plan §3.2).
  } deriving (Eq, Show)

-- | 10 pt Times New Roman, no formatting: OOXML's own defaults for a
-- package with no @docDefaults@.
defaultRunProps :: RunProps
defaultRunProps = RunProps
  { rpFonts = RunFonts tnr tnr tnr tnr HintDefault
  , rpSizeHp = 20, rpBold = False, rpItalic = False
  , rpUnderline = UlNone, rpUlColor = Nothing, rpStrike = StrikeNone
  , rpColor = Nothing, rpHighlight = Nothing, rpShade = Nothing
  , rpVertAlign = VertBaseline, rpPosition = 0, rpCaps = CapsNone
  , rpSpacing = 0, rpScale = 100, rpKernHp = 0
  , rpBorder = noBorder, rpRtl = False }
  where tnr = "Times New Roman"

-- | What a text-wrapping break clears (@w:br w:clear@).
data BreakClear = ClearNone | ClearLeft | ClearRight | ClearAll
  deriving (Eq, Show)

data BreakKind
  = BrLine !BreakClear   -- ^ A line break; with a clear, the next line starts below the floats on that side.
  | BrPage
  | BrColumn
  deriving (Eq, Show)

-- | What an absolute position tab is measured from.
data PTabRel = PTabMargin | PTabIndent
  deriving (Eq, Show)

-- | @w:ptab@: a tab to the left edge, centre or right edge of the line,
-- whatever the paragraph's tab stops say (what Word's built-in headers use
-- for "left ⇥ centre ⇥ right").
data PTab = PTab
  { ptAlign  :: !Align       -- ^ 'AlLeft', 'AlCenter' or 'AlRight'.
  , ptRel    :: !PTabRel
  , ptLeader :: !TabLeader
  } deriving (Eq, Show)

-- | A field whose text depends on pagination.
data DynField
  = FldPage          -- ^ The page's number in its section's numbering. Known when the page is laid out.
  | FldNumPages      -- ^ The document's page count. Known only when pagination finishes.
  | FldSectionPages  -- ^ The section's page count. Likewise.
  deriving (Eq, Show)

-- | One inline of a paragraph. A pagination cursor addresses an inline by
-- its index in 'parInlines' plus a character offset, which is non-zero only
-- inside an 'IRun': every other inline is atomic.
data Inline
  = IRun !RunProps !Text
      -- ^ Text. Never empty, at most 'maxRunChars' characters (see
      -- 'parInlines'), and free of tabs, line separators and field
      -- machinery (those are their own inlines); a non-breaking hyphen is
      -- U+2011 and an optional hyphen U+00AD. @w:sym@ arrives here too, as
      -- its code point with its font in 'rfAscii'\/'rfHAnsi'.
  | ITab !RunProps
  | IPTab !RunProps !PTab
  | IBreak !RunProps !BreakKind
  | IField !RunProps !DynField !(Maybe NumFmt) !Text
      -- ^ A pagination-dependent field: its number format (a @\\* roman@
      -- switch; 'Nothing' = the section's 'pnFmt' for 'FldPage', decimal
      -- otherwise) and its cached result, which may be empty. Atomic: it is
      -- never broken across lines.
      --
      -- __Every other field is already plain inlines.__ @HYPERLINK@,
      -- @DATE@, @REF@, a table of contents: the parser flattens the cached
      -- result into the paragraph (with its own run formatting) and drops
      -- the field code. @TITLE@ and @AUTHOR@ become the core properties'
      -- text. That is not a shortcut: a cached result can be long enough to
      -- wrap, and a cursor of (inline, character) can only point into
      -- top-level 'IRun's.
  | IObject !InlineObj
  | IFootnoteRef !RunProps !Int !(Maybe Text)
      -- ^ A reference mark: the note's id, and a custom mark if the
      -- reference carries one (it then consumes no number).
  | IEndnoteRef !RunProps !Int !Int !(Maybe Text)
      -- ^ Likewise for an endnote: id, the number the parser assigned (as
      -- in 'secEndnotes'; 0 with a custom mark), custom mark.
  | INoteMark !RunProps
      -- ^ Inside a note's own body: the note's number (@w:footnoteRef@ \/
      -- @w:endnoteRef@), which the layout supplies.
  | IAnchor !Int
      -- ^ The anchor point of @parFloats !! i@. Zero width. Each float of
      -- the paragraph has exactly one.
  deriving (Eq, Show)

-- | An object set in the line like a big character.
data InlineObj = InlineObj
  { ioProps  :: !RunProps   -- ^ Of the run that holds it (baseline shift, and the base size of an 'ObjMath').
  , ioW, ioH :: !Twip64
      -- ^ The extent from the XML (@wp:extent@), non-negative. Authoritative
      -- for everything but 'ObjMath', whose size is whatever
      -- "Cmedit.MathLayout" measures and for which both are 0.
  , ioObject :: !Object
  } deriving (Eq, Show)

------------------------------------------------------------------------------
-- Floating anchors

-- | What a float's position is measured from (@relativeFrom@).
data RelFrom
  = RelPage | RelMargin | RelColumn | RelParagraph | RelLine | RelCharacter
  | RelLeftMargin | RelRightMargin | RelTopMargin | RelBottomMargin
  | RelInsideMargin | RelOutsideMargin
  deriving (Eq, Show)

data FloatAlign = FaStart | FaCenter | FaEnd | FaInside | FaOutside
  deriving (Eq, Show)

data FloatPlace
  = FpOffset !Twip64      -- ^ @wp:posOffset@.
  | FpAlign !FloatAlign   -- ^ @wp:align@ (start = left or top).
  deriving (Eq, Show)

-- | One axis of a float's position.
data FloatPos = FloatPos
  { fpRel   :: !RelFrom
  , fpPlace :: !FloatPlace
  } deriving (Eq, Show)

data WrapSide = WsBoth | WsLeft | WsRight | WsLargest
  deriving (Eq, Show)

data Wrap
  = WrapNone                 -- ^ Text ignores it (in front of or behind, per 'foBehind').
  | WrapSquare !WrapSide
  | WrapTight !WrapSide      -- ^ Laid out as 'WrapSquare' on the bounding box (the parser notes the simplification).
  | WrapThrough !WrapSide    -- ^ Likewise.
  | WrapTopBottom
  deriving (Eq, Show)

-- | An anchored (floating) object.
data FloatObj = FloatObj
  { foPosH, foPosV :: !FloatPos
  , foW, foH       :: !Twip64   -- ^ @wp:extent@, non-negative.
  , foDistT, foDistB, foDistL, foDistR :: !Twip64   -- ^ Clearance kept from wrapped text.
  , foWrap         :: !Wrap
  , foBehind       :: !Bool     -- ^ @behindDoc@: painted under the text.
  , foZ            :: !Int      -- ^ @relativeHeight@: paint order among floats (ascending).
  , foLayoutInCell :: !Bool     -- ^ Inside a table cell, position relative to the cell.
  , foAllowOverlap :: !Bool
  , foObject       :: !Object
  } deriving (Eq, Show)

------------------------------------------------------------------------------
-- Objects

-- | Something drawn in a box. Object renderers never interact with
-- pagination: a box's size comes from the XML (or, for mathematics, from a
-- pure measurement), and what goes in it is decided at paint time.
data Object
  = ObjImage !ImageRef
  | ObjDrawing !Drawing
  | ObjChart !ChartIR
  | ObjMath !MathIR
  | ObjPlaceholder !Text
      -- ^ Something that cannot be shown (an EMF with no fallback, an OLE
      -- object with no preview, a part past 'maxDocParts'): a labelled grey
      -- box. The label is short and human ("EMF picture").
  deriving (Eq, Show)

data ImageKind
  = ImgRaster     -- ^ Anything "Cmedit.Image" sniffs (PNG, JPEG, GIF, BMP, WebP).
  | ImgSvg        -- ^ 'imSvgPart' is the picture; 'imPart' its raster fallback.
  deriving (Eq, Show)

-- | The part of a picture that is shown, as @a:srcRect@ writes it:
-- thousandths of a percent trimmed from each side (negative values pad).
data Crop = Crop
  { crL, crT, crR, crB :: !Int
  } deriving (Eq, Show)

noCrop :: Crop
noCrop = Crop 0 0 0 0

-- | A picture, by reference. __Layout never touches media bytes__: the
-- model names the ZIP member and the page job that paints the page decodes
-- it. Paths are canonical member names (relationship targets resolved,
-- percent-decoded, traversal rejected, looked up in the central directory);
-- an external or missing target never becomes an 'ImageRef' (it becomes an
-- 'ObjPlaceholder').
data ImageRef = ImageRef
  { imPart    :: !Text           -- ^ The raster member (@word\/media\/image1.png@). Empty only for an SVG with no fallback.
  , imSvgPart :: !(Maybe Text)   -- ^ An @asvg:svgBlip@ member, preferred when it parses.
  , imKind    :: !ImageKind
  , imCrop    :: !Crop
  , imAlpha   :: !Int            -- ^ Opacity in thousandths of a percent (100000 = opaque).
  } deriving (Eq, Show)

------------------------------------------------------------------------------
-- Drawings

-- | __Owned by workstream D__ (see the module header), with every type
-- under it ('Shape', 'ShapeKind', 'ShapeGeom', 'ShapeStyle', 'TextBox', …;
-- 'Fill' and 'LineStyle' are shared with charts and change through the
-- coordinator).
--
-- A DrawingML, VML or cached-SmartArt picture: a shape tree in a local
-- coordinate space of 'drW' × 'drH' with the origin at its top-left. All
-- three producers reduce to this one IR; VML's coordinate strings and
-- SmartArt's @dsp:@ tree are converted by the parser.
data Drawing = Drawing
  { drW, drH  :: !Twip64    -- ^ The drawing's own extent (equals the placement's extent before scaling).
  , drShapes  :: ![Shape]   -- ^ Painted in order, first at the bottom.
  } deriving (Eq, Show)

-- | @a:xfrm@, in the parent's coordinate space. Rotation is about the
-- box's centre and flips are applied before it.
data Xfrm = Xfrm
  { xfX, xfY  :: !Twip64
  , xfW, xfH  :: !Twip64    -- ^ Non-negative.
  , xfRot     :: !Int       -- ^ 60000ths of a degree, clockwise ('angleRad').
  , xfFlipH   :: !Bool
  , xfFlipV   :: !Bool
  } deriving (Eq, Show)

identityXfrm :: Xfrm
identityXfrm = Xfrm 0 0 0 0 0 False False

-- | A shape and where it sits.
data Shape = Shape
  { shXfrm :: !Xfrm
  , shKind :: !ShapeKind
  } deriving (Eq, Show)

data ShapeKind
  = SkGeom !ShapeGeom !ShapeStyle !(Maybe TextBox)
      -- ^ @wps:wsp@, a VML shape, a SmartArt node: an outline, how to paint
      -- it, and the text inside it.
  | SkPicture !ImageRef !ShapeStyle
      -- ^ @pic:pic@ \/ @v:imagedata@: only the style's line is used.
  | SkGroup !Xfrm ![Shape]
      -- ^ @wpg:wgp@ \/ @v:group@. The 'Xfrm' is the /child/ space
      -- (@a:chOff@, @a:chExt@): children are placed in it and it is mapped
      -- onto the shape's own box. A zero child extent maps nothing (the
      -- renderer draws no children; it never divides by it).
  | SkWordArt !Text !RunProps !ShapeStyle
      -- ^ @v:textpath@: one line of text stretched to fill the box (a
      -- header watermark), filled and stroked per the style.
  | SkObject !Object
      -- ^ A chart or other object inside a group (@a:graphicFrame@).
  deriving (Eq, Show)

-- | A number in a shape's path: a literal in path units, or the name of a
-- guide.
data GeomVal
  = GvLit !Int
  | GvRef !Text
  deriving (Eq, Show)

data GeomPt = GeomPt !GeomVal !GeomVal
  deriving (Eq, Show)

-- | A guide formula, unevaluated (@\<a:gd name="x1" fmla="*\/ w 1 4"\/>@).
-- The evaluator ("Cmedit.DocxPreset") owns the formula language, its
-- built-in names (@w@, @h@, @ss@, @cd4@, …) and its guards (division by
-- zero, @sqrt@ of a negative, an undefined or cyclic name: all 0).
data Guide = Guide
  { gdName :: !Text
  , gdFmla :: !Text
  } deriving (Eq, Show)

-- | One @a:path@ command. Angles are 60000ths of a degree.
data PathCmd
  = PcMove !GeomPt
  | PcLine !GeomPt
  | PcQuad !GeomPt !GeomPt
  | PcCubic !GeomPt !GeomPt !GeomPt
  | PcArc !GeomVal !GeomVal !GeomVal !GeomVal   -- ^ @wR@, @hR@, @stAng@, @swAng@.
  | PcClose
  deriving (Eq, Show)

-- | One sub-path of a custom geometry, in its own @w@ × @h@ coordinate
-- space (0 = the shape's own size in EMU-derived units).
data CustPath = CustPath
  { cpW, cpH   :: !Int
  , cpFilled   :: !Bool     -- ^ @fill="none"@ clears it.
  , cpStroked  :: !Bool
  , cpCmds     :: ![PathCmd]
  } deriving (Eq, Show)

data ShapeGeom
  = GeomPreset !Text ![(Text, Int)]
      -- ^ @a:prstGeom@: the preset's name (@"roundRect"@) and its adjust
      -- values (@a:avLst@, name and literal value). An unknown name is
      -- drawn as a rectangle with a note.
  | GeomCustom ![Guide] ![Guide] ![CustPath]
      -- ^ @a:custGeom@: adjust values, guides, paths.
  | GeomNone
      -- ^ No outline at all (a text box with no shape).
  deriving (Eq, Show)

data GradKind
  = GradLinear !Int    -- ^ Angle in 60000ths of a degree, clockwise from left-to-right.
  | GradRadial         -- ^ @a:path path="circle"@ (and @rect@\/@shape@, approximated), centred.
  deriving (Eq, Show)

-- | How a shape's inside (or a line) is painted. This module's own type
-- rather than "Cmedit.Scene"'s @Paint@: it is what the XML says, has 'Eq',
-- and is turned into a @Paint@ by the renderer once the shape's box is
-- known.
data Fill
  = FillNone
  | FillSolid !Color
  | FillGradient !GradKind ![Stop]   -- ^ Stops ascending by offset, at least one.
  | FillImage !ImageRef              -- ^ @a:blipFill@, stretched to the shape's box.
  deriving (Eq, Show)

data DashKind
  = DashSolid
  | DashDot | DashDash | DashLgDash | DashDashDot | DashLgDashDot | DashLgDashDotDot
  | DashSysDot | DashSysDash
  | DashCustom ![Int]   -- ^ On\/off lengths in thousandths of a percent of the line width.
  deriving (Eq, Show)

data ArrowType = ArrowTriangle | ArrowStealth | ArrowDiamond | ArrowOval | ArrowOpen
  deriving (Eq, Show)

data ArrowSize = ArrowSm | ArrowMed | ArrowLg
  deriving (Eq, Show)

-- | @a:headEnd@ \/ @a:tailEnd@.
data ArrowEnd = ArrowEnd
  { aeType :: !ArrowType
  , aeW    :: !ArrowSize
  , aeLen  :: !ArrowSize
  } deriving (Eq, Show)

-- | @a:ln@.
data LineStyle = LineStyle
  { lnFill  :: !Fill
  , lnWidth :: !Twip64      -- ^ 0 is a hairline.
  , lnDash  :: !DashKind
  , lnCap   :: !LineCap
  , lnJoin  :: !LineJoin
  , lnHead  :: !(Maybe ArrowEnd)   -- ^ At the path's start.
  , lnTail  :: !(Maybe ArrowEnd)
  } deriving (Eq, Show)

-- | How a shape is painted. References into the theme's format scheme
-- (@wps:style@'s @a:lnRef@\/@a:fillRef@) are already resolved to concrete
-- fills by the parser; explicit @a:noFill@ beats them.
data ShapeStyle = ShapeStyle
  { styFill :: !Fill
  , styLine :: !(Maybe LineStyle)   -- ^ 'Nothing' = no outline.
  } deriving (Eq, Show)

-- | The text inside a shape (@wps:txbx@ \/ @w:txbxContent@, @v:textbox@,
-- a SmartArt node's @a:txBody@, whose DrawingML paragraphs the parser maps
-- onto 'Par's).
--
-- The box is the shape's own (@a:ext@ is authoritative; @a:spAutoFit@ is
-- ignored), inset by the four margins; text that overflows is clipped. The
-- blocks' paragraphs carry 'parOrd' = @-1@. Footnote references and floats
-- inside a text box are dropped by the parser.
data TextBox = TextBox
  { tbBlocks :: !(Seq Block)
  , tbInsL, tbInsT, tbInsR, tbInsB :: !Twip64
  , tbVAlign :: !VAlign
  , tbDir    :: !TextDir
  , tbWrap   :: !Bool      -- ^ @wrap="none"@ clears it: lines are not wrapped to the box.
  } deriving (Eq, Show)

------------------------------------------------------------------------------
-- Charts

-- | A 2D chart, read from @word\/charts\/chart*.xml@'s cached values.
-- __Owned by workstream E__ (see the module header): E's parser builds it
-- and E's renderer draws it.
--
-- A chart holds no pictures: there is __no 'FillImage' anywhere in a
-- 'ChartIR'__ (the parser turns a picture fill into a flat colour and a
-- note), which is why the renderer needs no image lookup and
-- 'objectImages' reports nothing for a chart.
-- Numbers are 'Double's with the parser's guarantee that none is NaN or
-- infinite (a point with no usable value is 'Nothing'). 3D chart types
-- arrive as their 2D kind with 'chWas3D' set.
-- | How empty points are plotted (@c:dispBlanksAs@).
data DispBlanks = BlanksGap | BlanksZero | BlanksSpan
  deriving (Eq, Show)

data ChartIR = ChartIR
  { chTitle      :: !(Maybe ChartText)
  , chPlots      :: ![Plot]          -- ^ Overlaid in order (a combo chart has several).
  , chAxes       :: ![Axis]
  , chLegend     :: !(Maybe Legend)
  , chText       :: !RunProps        -- ^ Default text properties (@c:txPr@ over the document's defaults; charts default to 10 pt).
  , chBack       :: !Fill            -- ^ Chart-space background.
  , chBorder     :: !(Maybe LineStyle)
  , chPlotBack   :: !Fill            -- ^ Plot-area background.
  , chPlotBorder :: !(Maybe LineStyle)   -- ^ Plot-area outline.
  , chAccents    :: ![Color]         -- ^ The theme's six accents: the series colour cycle.
  , chWas3D      :: !Bool
  , chDispBlanks :: !DispBlanks
  } deriving (Eq, Show)

-- | An empty chart with default styling.
emptyChartIR :: ChartIR
emptyChartIR = ChartIR
  { chTitle = Nothing, chPlots = [], chAxes = [], chLegend = Nothing
  , chText = defaultRunProps { rpSizeHp = 20 }, chBack = FillNone, chBorder = Nothing
  , chPlotBack = FillNone, chPlotBorder = Nothing, chAccents = thAccents defaultTheme
  , chWas3D = False, chDispBlanks = BlanksGap }

-- | A title or axis title: styled text, one entry per line.
data ChartText = ChartText
  { ctLines   :: ![(RunProps, Text)]
  , ctOverlay :: !Bool               -- ^ @c:overlay@: drawn over the plot area without shrinking it.
  } deriving (Eq, Show)

data BarDir = BarColumn | BarHorizontal
  deriving (Eq, Show)

data Grouping = GrpStandard | GrpClustered | GrpStacked | GrpPercent
  deriving (Eq, Show)

data ScatterStyle = ScatterMarkers | ScatterLines | ScatterLineMarkers | ScatterSmooth | ScatterSmoothMarkers
  deriving (Eq, Show)

data RadarStyle = RadarLines | RadarMarkers | RadarFilled
  deriving (Eq, Show)

data PlotKind
  = PkBar !BarDir !Grouping
  | PkLine !Grouping
  | PkArea !Grouping
  | PkPie !Int            -- ^ First slice angle in degrees, clockwise from 12 o'clock.
  | PkDoughnut !Int !Int  -- ^ First slice angle; hole size in percent (10–90).
  | PkScatter !ScatterStyle
  | PkBubble
  | PkRadar !RadarStyle
  | PkUnsupported !Text   -- ^ Surface, stock, or other unsupported plot type (labelled placeholder + note).
  deriving (Eq, Show)

-- | One plot of the plot area.
data Plot = Plot
  { plKind        :: !PlotKind
  , plSeries      :: ![Series]
  , plAxes        :: ![Int]        -- ^ @c:axId@s it is drawn against (keys of 'axId'); empty for pie and doughnut.
  , plVary        :: !Bool         -- ^ @c:varyColors@: colour by point, not by series.
  , plGap         :: !Int          -- ^ Bar gap width in percent of a bar (0–500, default 150).
  , plOverlap     :: !Int          -- ^ Bar overlap in percent (-100–100).
  , plBubbleScale :: !Int          -- ^ Bubble scale in percent (0–300, default 100).
  , plLabels      :: !DataLabels
  } deriving (Eq, Show)

-- | A series' categories (or X values).
data SerCats
  = CatsNone                      -- ^ 1, 2, 3, …
  | CatsText ![Text]
  | CatsNum ![Maybe Double]       -- ^ Numeric categories, and a scatter or bubble series' X values.
  deriving (Eq, Show)

data MarkerSym
  = MkNone | MkAuto | MkCircle | MkSquare | MkDiamond | MkTriangle | MkX | MkPlus | MkStar | MkDash | MkDot
  deriving (Eq, Show)

data Marker = Marker
  { mkSym  :: !MarkerSym
  , mkSize :: !Int                 -- ^ Points, 2–72.
  , mkFill :: !(Maybe Fill)        -- ^ 'Nothing': the series colour.
  , mkLine :: !(Maybe LineStyle)   -- ^ Optional marker outline.
  } deriving (Eq, Show)

-- | One series. Every list has at most 'maxChartPoints' entries, built
-- from the points actually present in the cache (never from @c:ptCount@).
data Series = Series
  { serName          :: !Text
  , serCats          :: !SerCats
  , serVals          :: ![Maybe Double]
  , serSizes         :: ![Maybe Double]       -- ^ Bubble sizes; empty otherwise.
  , serFill          :: !(Maybe Fill)         -- ^ 'Nothing': from the accent cycle, by series index.
  , serLine          :: !(Maybe LineStyle)
  , serMarker        :: !Marker
  , serSmooth        :: !Bool
  , serPoints        :: ![(Int, Fill)]        -- ^ Per-point fills (@c:dPt@), ascending by point index.
  , serPointLines    :: ![(Int, LineStyle)]   -- ^ Per-point outlines (@c:dPt@).
  , serPointExplodes :: ![(Int, Int)]         -- ^ Per-point pie explosion in percent (@c:dPt@).
  , serExplode       :: !Int                  -- ^ Series-level pie explosion in percent.
  , serLabels        :: !(Maybe DataLabels)   -- ^ Overrides the plot's.
  , serFmt           :: !Text                 -- ^ The values' number format code ("General", "0.00%", …).
  , serCatFmt        :: !Text                 -- ^ The categories' number format code (for numeric/date categories).
  , serIndex         :: !Int                  -- ^ @c:idx@: position in the colour cycle.
  , serOrder         :: !Int                  -- ^ @c:order@: plotting order.
  } deriving (Eq, Show)

data LabelPos = LpBestFit | LpCenter | LpInsideEnd | LpInsideBase | LpOutsideEnd | LpLeft | LpRight | LpTop | LpBottom
  deriving (Eq, Show)

data DataLabels = DataLabels
  { dlValue    :: !Bool
  , dlCategory :: !Bool
  , dlSeries   :: !Bool
  , dlPercent  :: !Bool
  , dlPos      :: !LabelPos
  , dlFmt      :: !Text               -- ^ A number format overriding the series'; empty = none.
  , dlSep      :: !Text               -- ^ Separator between label parts (empty = default @", "@).
  , dlText     :: !(Maybe RunProps)   -- ^ Overrides 'chText' for the labels.
  , dlDeleted  :: ![Int]              -- ^ Point indices with @c:dLbl\/c:delete@.
  } deriving (Eq, Show)

noDataLabels :: DataLabels
noDataLabels = DataLabels False False False False LpBestFit T.empty T.empty Nothing []

data AxisKind = AxCategory | AxValue | AxDate | AxSeries
  deriving (Eq, Show)

data AxisPos = AxLeft | AxRight | AxTop | AxBottom
  deriving (Eq, Show)

-- | Where an axis crosses its partner.
data AxisCross = CrossAuto | CrossMin | CrossMax | CrossAt !Double
  deriving (Eq, Show)

-- | @c:crossBetween@ on a value axis: whether the category axis' points
-- sit /between/ the tick marks (bars, and the default) or /on/ them (a line
-- or area chart drawn edge to edge).
data CrossBetween = BetweenTicks | OnTicks
  deriving (Eq, Show)

data TickMark = TickNone | TickIn | TickOut | TickCross
  deriving (Eq, Show)

data TickLabelPos = TlNextTo | TlLow | TlHigh | TlNone
  deriving (Eq, Show)

data Axis = Axis
  { axId           :: !Int
  , axKind         :: !AxisKind
  , axPos          :: !AxisPos
  , axCrossAx      :: !Int               -- ^ The 'axId' of the axis it crosses.
  , axCrosses      :: !AxisCross
  , axBetween      :: !CrossBetween
  , axHidden       :: !Bool              -- ^ @c:delete@.
  , axReversed     :: !Bool              -- ^ @orientation="maxMin"@.
  , axTitle        :: !(Maybe ChartText)
  , axMin, axMax   :: !(Maybe Double)    -- ^ Explicit bounds; 'Nothing' = auto-scale.
  , axMajorUnit, axMinorUnit :: !(Maybe Double)
      -- ^ Explicit units, positive when present. The renderer still
      -- generates ticks by bounded count ('maxChartTicks'), never by
      -- stepping.
  , axLogBase      :: !(Maybe Double)    -- ^ A logarithmic scale's base (at least 2).
  , axMajorGrid, axMinorGrid :: !(Maybe LineStyle)
  , axLine         :: !(Maybe LineStyle)
  , axMajorTick, axMinorTick :: !TickMark
  , axLabelPos     :: !TickLabelPos
  , axNumFmt       :: !Text              -- ^ Number format code for the tick labels.
  , axNumFmtLinked :: !Bool              -- ^ @sourceLinked@ on @c:numFmt@.
  , axLblSkip      :: !(Maybe Int)       -- ^ @c:tickLblSkip@ on category axis.
  , axText         :: !(Maybe RunProps)  -- ^ Overrides 'chText' for the tick labels.
  } deriving (Eq, Show)

data LegendPos = LegTop | LegBottom | LegLeft | LegRight | LegTopRight
  deriving (Eq, Show)

data Legend = Legend
  { lgPos     :: !LegendPos
  , lgOverlay :: !Bool               -- ^ Drawn over the plot area instead of beside it.
  , lgText    :: !(Maybe RunProps)
  , lgDeleted :: ![Int]              -- ^ @c:legendEntry\/c:delete@ indices.
  , lgFill    :: !Fill               -- ^ Legend box background.
  , lgBorder  :: !(Maybe LineStyle)  -- ^ Legend box outline.
  } deriving (Eq, Show)

------------------------------------------------------------------------------
-- Mathematics

data MathJc = MjLeft | MjCenter | MjRight | MjCenterGroup
  deriving (Eq, Show)

-- | An OMML equation (@m:oMath@; with 'maDisplay', an @m:oMathPara@ on a
-- line of its own). __Owned by workstream F__ (see the module header). Nesting is at most 'maxMathDepth'; the parser replaces
-- anything deeper with an empty list.
data MathIR = MathIR
  { maDisplay :: !Bool
  , maJc      :: !MathJc      -- ^ A display equation's justification.
  , maProps   :: !RunProps
      -- ^ Base size and colour, with all four font slots set to the
      -- document's math font (@m:mathFont@, normally "Cambria Math").
  , maBody    :: ![MathNode]
  } deriving (Eq, Show)

-- | Mathematical alphabets (@m:scr@).
data MathScript = MsRoman | MsScript | MsFraktur | MsDoubleStruck | MsSansSerif | MsMonospace
  deriving (Eq, Show)

-- | A math run's style (@m:rPr@).
data MathStyle = MathStyle
  { msScript :: !MathScript
  , msBold   :: !Bool
  , msItalic :: !Bool
      -- ^ As resolved by the parser from @m:sty@: when the run gives none,
      -- OMML's default applies (italic) and the layout still sets digits and
      -- operators upright.
  , msExplicit :: !Bool       -- ^ @m:sty@ was written: honour 'msItalic' for every character.
  , msNormal :: !Bool         -- ^ @m:nor@: ordinary text inside the equation, set with the run's own font and no math spacing.
  , msLit    :: !Bool         -- ^ @m:lit@: literal text (no automatic math italicisation or operator spacing).
  , msColor  :: !(Maybe Color)
  , msProps  :: !(Maybe RunProps)
      -- ^ For an 'msNormal' run: its own resolved run properties (fonts
      -- included), which it is set with instead of 'maProps'. 'Nothing'
      -- otherwise.
  } deriving (Eq, Show)

defaultMathStyle :: MathStyle
defaultMathStyle = MathStyle MsRoman False True False False False Nothing Nothing

-- | @m:borderBoxPr@: which sides are hidden and which strikes are drawn.
data BorderBoxProps = BorderBoxProps
  { mbxHideTop, mbxHideBottom, mbxHideLeft, mbxHideRight :: !Bool
  , mbxStrikeH    :: !Bool   -- ^ A horizontal line through the middle.
  , mbxStrikeV    :: !Bool   -- ^ A vertical line through the middle.
  , mbxStrikeBLTR :: !Bool   -- ^ A diagonal from bottom-left to top-right.
  , mbxStrikeTLBR :: !Bool   -- ^ A diagonal from top-left to bottom-right.
  } deriving (Eq, Show)

-- | A plain box: all four sides, no strikes.
plainBorderBox :: BorderBoxProps
plainBorderBox = BorderBoxProps False False False False False False False False

data FracType = FracBar | FracSkewed | FracLinear | FracNoBar
  deriving (Eq, Show)

-- | Where limits go on an n-ary operator.
data LimLoc = LimUndOvr | LimSubSup
  deriving (Eq, Show)

data MathVPos = MvTop | MvBottom
  deriving (Eq, Show)

-- | One OMML construct. An argument is a list of nodes (a row).
data MathNode
  = MRun !MathStyle !Text
      -- ^ @m:r@: characters. An alignment point inside an equation array is
      -- 'MAlign', not an @&@ here.
  | MAlign
  | MFrac !FracType ![MathNode] ![MathNode]              -- ^ Numerator, denominator.
  | MRad !Bool ![MathNode] ![MathNode]                   -- ^ Degree hidden?, degree, radicand.
  | MSup ![MathNode] ![MathNode]                         -- ^ Base, superscript.
  | MSub ![MathNode] ![MathNode]
  | MSubSup ![MathNode] ![MathNode] ![MathNode]          -- ^ Base, subscript, superscript.
  | MPre ![MathNode] ![MathNode] ![MathNode]             -- ^ Pre-subscript, pre-superscript, base.
  | MNary !Char !LimLoc !Bool !Bool !Bool ![MathNode] ![MathNode] ![MathNode]
      -- ^ Operator character (∫ when the file gives none), limit location,
      -- subscript hidden?, superscript hidden?, grows with its operand?,
      -- then lower limit, upper limit, operand.
  | MDelim !(Maybe Char) !(Maybe Char) !(Maybe Char) !Bool ![[MathNode]]
      -- ^ Opening, separator and closing characters ('Nothing' = none),
      -- grows with its content?, the separated elements.
  | MMatrix ![Align] !Bool ![[[MathNode]]]
      -- ^ Column alignments ('AlLeft', 'AlCenter', 'AlRight'; missing
      -- columns are centred), placeholders hidden?, rows of cells.
  | MEqArr ![[MathNode]]                                 -- ^ Rows, aligned at their 'MAlign' points.
  | MAcc !Char ![MathNode]                               -- ^ Accent character (a combining mark or its spacing form), base.
  | MBar !MathVPos ![MathNode]
  | MBorderBox !BorderBoxProps ![MathNode]
  | MBox ![MathNode]
  | MFunc ![MathNode] ![MathNode]                        -- ^ Function name (set upright), argument.
  | MLimLow ![MathNode] ![MathNode]                      -- ^ Base, limit.
  | MLimUpp ![MathNode] ![MathNode]
  | MGroupChr !Char !MathVPos ![MathNode]                -- ^ A stretched character (an over- or underbrace) on that side of the content.
  | MPhantom !Bool !Bool ![MathNode]                     -- ^ Shown?, zero width?, content.
  | MDelimShp !(Maybe Char) !(Maybe Char) !(Maybe Char) !Bool !Bool ![[MathNode]]
      -- ^ Like 'MDelim', with @m:shp@: 'True' = @match@ content height instead of symmetric about the math axis.
  | MMatrixSp ![Align] !Bool !Twip64 !Twip64 ![[[MathNode]]]
      -- ^ Like 'MMatrix', with explicit row gap and column gap (0 = default).
  | MGroupChrJc !Char !MathVPos !MathVPos ![MathNode]
      -- ^ Like 'MGroupChr', with explicit @m:vertJc@ ('MvTop' or 'MvBottom').
  | MPhantomEx !Bool !Bool !Bool !Bool ![MathNode]
      -- ^ Like 'MPhantom': shown?, zero width?, zero ascent?, zero descent?, content.
  deriving (Eq, Show)

------------------------------------------------------------------------------
-- Walking the model

-- | What the walkers report: every piece of text with the 'RunProps' that
-- set it, and every 'Object' (inline, floating, or nested in a drawing).
--
-- 'vRun' is called for a run with its text; for a list label, a field's
-- cached result, a custom note mark, WordArt, a chart's titles, series and
-- category names, and an equation's characters, each with its text; and
-- with the /empty/ text for properties that set a line's height but no
-- characters of their own (a paragraph mark, a tab, a break, an object's
-- run, a chart's default and tick-label properties, an equation's base).
data Visit a = Visit
  { vRun :: a -> RunProps -> Text -> a
  , vObj :: a -> Object -> a
  }

-- | A strict left fold over a story, descending into table cells, floats,
-- drawings and their text boxes, charts and equations. The one traversal of
-- the model's shape, so that "which fonts does this document need"
-- ("Cmedit.TextShape") and "which media does this page need" cannot each
-- forget a different corner. A workstream that adds a field holding text,
-- run properties or an object to its IR extends the walk here.
foldBlocks :: Visit a -> a -> Seq Block -> a
foldBlocks v = foldl' (walkBlock v)

-- | 'foldBlocks' for one object: 'vObj' for it, then everything inside it
-- (a drawing's nested objects and the stories of its text boxes, a chart's
-- and an equation's text).
foldObject :: Visit a -> a -> Object -> a
foldObject = walkObject

walkBlock :: Visit a -> a -> Block -> a
walkBlock v !a (BPar p) =
  let a1 = vRun v a (parMark p) T.empty
      a2 = maybe a1 (\l -> vRun v a1 (llProps l) (llText l)) (parList p)
      a3 = foldl' (walkInline v) a2 (parInlines p)
  in foldl' (\ !b f -> walkObject v b (foObject f)) a3 (parFloats p)
walkBlock v !a (BTable t) =
  foldl' (\ !b r -> foldl' (\ !c cell -> foldl' (walkBlock v) c (cellBlocks cell)) b (rowCells r))
         a (tblRows t)

walkInline :: Visit a -> a -> Inline -> a
walkInline v !a i = case i of
  IRun rp t -> vRun v a rp t
  ITab rp -> vRun v a rp T.empty
  IPTab rp _ -> vRun v a rp T.empty
  IBreak rp _ -> vRun v a rp T.empty
  IField rp _ _ cached -> vRun v a rp (if T.null cached then "0123456789" else cached)
  IObject o -> walkObject v (vRun v a (ioProps o) T.empty) (ioObject o)
  IFootnoteRef rp _ mark -> vRun v a rp (maybe "0123456789" id mark)
  IEndnoteRef rp _ _ mark -> vRun v a rp (maybe "0123456789" id mark)
  INoteMark rp -> vRun v a rp "0123456789"
  IAnchor _ -> a

walkObject :: Visit a -> a -> Object -> a
walkObject v !a o =
  let a1 = vObj v a o
  in case o of
       ObjDrawing d -> foldl' (walkShape v) a1 (drShapes d)
       ObjChart c -> walkChart v a1 c
       ObjMath m -> walkMath v (maProps m) (vRun v a1 (maProps m) T.empty) (maBody m)
       ObjImage _ -> a1
       ObjPlaceholder _ -> a1

walkShape :: Visit a -> a -> Shape -> a
walkShape v !a s = case shKind s of
  SkGeom _ _ (Just tb) -> foldl' (walkBlock v) a (tbBlocks tb)
  SkGeom _ _ Nothing -> a
  SkPicture _ _ -> a
  SkGroup _ ss -> foldl' (walkShape v) a ss
  SkWordArt t rp _ -> vRun v a rp t
  SkObject o -> walkObject v a o

walkChart :: Visit a -> a -> ChartIR -> a
walkChart v !a c =
  let base = chText c
      texts = maybe [] ctLines (chTitle c) ++ concat [ maybe [] ctLines (axTitle x) | x <- chAxes c ]
      a1 = vRun v a base "0123456789"
      a2 = foldl' (\ !b (rp, t) -> vRun v b rp t) a1 texts
      a3 = foldl' (\ !b x -> maybe b (\rp -> vRun v b rp "0123456789") (axText x)) a2 (chAxes c)
      legendProps = maybe base id (chLegend c >>= lgText)
      series = concatMap plSeries (chPlots c)
      a4 = foldl' (\ !b s -> vRun v b legendProps (serName s)) a3 series
      a5 = foldl' (\ !b s -> case serCats s of
                      CatsText ts -> foldl' (\ !d t -> vRun v (vRun v d base t) legendProps t) b ts
                      _ -> b) a4 series
      labels = map plLabels (chPlots c) ++ [ l | s <- series, Just l <- [serLabels s] ]
  in foldl' (\ !b l -> maybe b (\rp -> vRun v b rp "0123456789") (dlText l)) a5 labels

walkMath :: Visit a -> RunProps -> a -> [MathNode] -> a
walkMath v base = foldl' node
  where
    node !a n = case n of
      MRun st t
        | msNormal st -> vRun v a (maybe base id (msProps st)) t
        | msLit st ->
            let rp = base { rpBold = msBold st, rpItalic = if msExplicit st then msItalic st else False }
            in vRun v a rp t
        | msExplicit st ->
            vRun v a (base { rpBold = msBold st, rpItalic = msItalic st }) t
        | msBold st || msItalic st ->
            let (stT, upT) = T.partition isAutoItalic t
                a1 = if T.null upT then a else vRun v a base upT
            in if T.null stT then a1
               else vRun v a1 (base { rpBold = msBold st, rpItalic = msItalic st }) stT
        | otherwise -> vRun v a base t
      _ -> foldl' (foldl' node) (single a n) (mathArgs n)
    isAutoItalic c =
      (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
      || (c >= '\x03b1' && c <= '\x03c9')
    -- The characters a construct draws itself.
    single a n = case n of
      MNary ch _ _ _ _ _ _ _ -> vRun v a base (T.singleton ch)
      MDelim o sep cl _ _ -> vRun v a base (T.pack [ ch | Just ch <- [o, sep, cl] ])
      MDelimShp o sep cl _ _ _ -> vRun v a base (T.pack [ ch | Just ch <- [o, sep, cl] ])
      MAcc ch _ -> vRun v a base (T.singleton ch)
      MGroupChr ch _ _ -> vRun v a base (T.singleton ch)
      MGroupChrJc ch _ _ _ -> vRun v a base (T.singleton ch)
      _ -> a

-- | The argument rows of a construct, in reading order (none for 'MRun'
-- and 'MAlign'). The one place that knows each constructor's shape, shared
-- by the walkers here and by anything that needs to visit an equation.
mathArgs :: MathNode -> [[MathNode]]
mathArgs n = case n of
  MRun _ _ -> []
  MAlign -> []
  MFrac _ a b -> [a, b]
  MRad _ a b -> [a, b]
  MSup a b -> [a, b]
  MSub a b -> [a, b]
  MSubSup a b c -> [a, b, c]
  MPre a b c -> [a, b, c]
  MNary _ _ _ _ _ a b c -> [a, b, c]
  MDelim _ _ _ _ es -> es
  MDelimShp _ _ _ _ _ es -> es
  MMatrix _ _ rows -> concat rows
  MMatrixSp _ _ _ _ rows -> concat rows
  MEqArr rows -> rows
  MAcc _ a -> [a]
  MBar _ a -> [a]
  MBorderBox _ a -> [a]
  MBox a -> [a]
  MFunc a b -> [a, b]
  MLimLow a b -> [a, b]
  MLimUpp a b -> [a, b]
  MGroupChr _ _ a -> [a]
  MGroupChrJc _ _ _ a -> [a]
  MPhantom _ _ a -> [a]
  MPhantomEx _ _ _ _ a -> [a]

-- | 'foldBlocks' over every story of a document: the body, headers and
-- footers, footnotes, endnotes (and the document's default run properties).
foldDoc :: Visit a -> a -> DocModel -> a
foldDoc v a0 dm =
  let a1 = foldBlocks v (vRun v a0 (dmDefaultRun dm) T.empty) (dmBlocks dm)
      stories m a = IM.foldl' (foldBlocks v) a m
  in stories (dmEndnotes dm) (stories (dmFootnotes dm) (stories (dmHdrFtrs dm) a1))

-- The pictures an object holds /itself/: not those of objects nested in it,
-- which the walk reports as objects of their own. A chart has none (see
-- 'ChartIR').
directImages :: Object -> [ImageRef]
directImages o = case o of
  ObjImage r -> [r]
  ObjDrawing d -> concatMap shape (drShapes d)
  ObjChart _ -> []
  ObjMath _ -> []
  ObjPlaceholder _ -> []
  where
    shape s = case shKind s of
      SkGeom _ st _ -> styleRefs st
      SkPicture r st -> r : styleRefs st
      SkGroup _ ss -> concatMap shape ss
      SkWordArt _ _ st -> styleRefs st
      SkObject _ -> []
    styleRefs st = fillRefs (styFill st) ++ maybe [] (fillRefs . lnFill) (styLine st)
    fillRefs f = case f of
      FillImage r -> [r]
      _ -> []

imageVisit :: Visit [ImageRef]
imageVisit = Visit { vRun = \a _ _ -> a, vObj = \a o -> foldl' (flip (:)) a (directImages o) }

-- | Every picture an object needs decoded before it can be painted: its
-- own, a drawing's pictures and image fills, and those of anything nested
-- in its groups and text boxes. Duplicates included (the caller memoises by
-- member path).
objectImages :: Object -> [ImageRef]
objectImages = reverse . foldObject imageVisit []

-- | 'objectImages' over all the objects of a story.
storyImages :: Seq Block -> [ImageRef]
storyImages = reverse . foldBlocks imageVisit []

-- | The 'parOrd' of every body paragraph in document order, table cells
-- included (row by row, cell by cell), text boxes not. For a model that
-- satisfies the invariants this is non-decreasing, starts at 0 when not
-- empty, and its maximum is @'dmParCount' - 1@.
bodyParOrds :: DocModel -> [Int]
bodyParOrds dm = concatMap block (toList (dmBlocks dm))
  where
    block b = case b of
      BPar p -> [parOrd p]
      BTable t -> concat [ concatMap block (toList (cellBlocks c))
                         | r <- toList (tblRows t), c <- toList (rowCells r) ]

------------------------------------------------------------------------------
-- Forcing

-- | Evaluate a model completely. Record fields are strict, but the
-- /elements/ of lists, sequences and maps, and what is inside a 'Maybe' or
-- a pair, are not: an unevaluated element is a thunk that can hold the
-- decoded XML it was computed from. The parser calls this once on the
-- finished model, before posting it (it is the last thing the parse job
-- does, so the cost lands off the UI thread); afterwards the model is plain
-- data all the way down.
--
-- Hand-written rather than @(==)@ on itself: derived equality stops at the
-- first difference, and a NaN is different from itself. A workstream that
-- adds a lazy position (a list, a 'Maybe', a tuple) to its IR extends this.
forceDocModel :: DocModel -> ()
forceDocModel dm =
  fSeq fSection (dmSections dm)
  `seq` fSeq fBlock (dmBlocks dm)
  `seq` fStories (dmHdrFtrs dm) `seq` fStories (dmFootnotes dm) `seq` fStories (dmEndnotes dm)
  `seq` fList w (thAccents (dmTheme dm))
  `seq` fRun (dmDefaultRun dm)
  `seq` fList w (dmEmbedded dm)
  `seq` fList (\f -> fList w (fiAltNames f)) (dmFonts dm)
  `seq` fMaybe w (dmBackground dm)
  `seq` fList (fList w) (dmNotes dm)
  where
    fStories = IM.foldl' (\ !u st -> u `seq` fSeq fBlock st) ()

-- WHNF, which for a type with only strict fields is everything.
w :: a -> ()
w x = x `seq` ()

fList :: (a -> ()) -> [a] -> ()
fList f = go
  where go [] = ()
        go (x : xs) = f x `seq` go xs

fSeq :: (a -> ()) -> Seq a -> ()
fSeq f = foldl' (\ !u x -> u `seq` f x) ()

fMaybe :: (a -> ()) -> Maybe a -> ()
fMaybe = maybe ()

fSection :: Section -> ()
fSection s =
  let sp = secProps s
  in fSeq w (secEndnotes s) `seq` fList w (spCols sp) `seq` fMaybe w (spBorders sp)
     `seq` fMaybe w (spFootnotePr sp) `seq` fMaybe w (spEndnotePr sp)

fBlock :: Block -> ()
fBlock b = case b of
  BPar p ->
    let pp = parProps p
    in fList w (ppTabs pp) `seq` fMaybe w (ppShade pp)
       `seq` fMaybe (\l -> fRun (llProps l)) (parList p)
       `seq` fRun (parMark p)
       `seq` fSeq fInline (parInlines p)
       `seq` fSeq (\f -> fObject (foObject f)) (parFloats p)
  BTable t ->
    fList w (tblGrid t)
    `seq` fSeq (fSeq (\c -> fMaybe w (cellShade c) `seq` fSeq fBlock (cellBlocks c)) . rowCells) (tblRows t)

fRun :: RunProps -> ()
fRun rp = fMaybe w (rpUlColor rp) `seq` fMaybe w (rpColor rp)
          `seq` fMaybe w (rpHighlight rp) `seq` fMaybe w (rpShade rp)

fInline :: Inline -> ()
fInline i = case i of
  IRun rp _ -> fRun rp
  ITab rp -> fRun rp
  IPTab rp _ -> fRun rp
  IBreak rp _ -> fRun rp
  IField rp _ fmt _ -> fRun rp `seq` fMaybe w fmt
  IObject o -> fRun (ioProps o) `seq` fObject (ioObject o)
  IFootnoteRef rp _ mark -> fRun rp `seq` fMaybe w mark
  IEndnoteRef rp _ _ mark -> fRun rp `seq` fMaybe w mark
  INoteMark rp -> fRun rp
  IAnchor _ -> ()

fObject :: Object -> ()
fObject o = case o of
  ObjImage r -> fImage r
  ObjDrawing d -> fList fShape (drShapes d)
  ObjChart c -> fChart c
  ObjMath m -> fRun (maProps m) `seq` fList fMath (maBody m)
  ObjPlaceholder _ -> ()

fImage :: ImageRef -> ()
fImage r = fMaybe w (imSvgPart r)

fShape :: Shape -> ()
fShape s = case shKind s of
  SkGeom g st tb -> fGeom g `seq` fStyle st `seq` fMaybe (fSeq fBlock . tbBlocks) tb
  SkPicture r st -> fImage r `seq` fStyle st
  SkGroup _ ss -> fList fShape ss
  SkWordArt _ rp st -> fRun rp `seq` fStyle st
  SkObject ob -> fObject ob
  where
    fGeom g = case g of
      GeomPreset _ avs -> fList (\(n, x) -> n `seq` x `seq` ()) avs
      GeomCustom avs gds paths -> fList w avs `seq` fList w gds `seq` fList (fList w . cpCmds) paths
      GeomNone -> ()

fStyle :: ShapeStyle -> ()
fStyle st = fFill (styFill st) `seq` fMaybe fLine (styLine st)

fFill :: Fill -> ()
fFill f = case f of
  FillGradient _ stops -> fList w stops
  FillImage r -> fImage r
  FillSolid _ -> ()
  FillNone -> ()

fLine :: LineStyle -> ()
fLine l = fFill (lnFill l) `seq` fMaybe w (lnHead l) `seq` fMaybe w (lnTail l)
          `seq` (case lnDash l of
                   DashCustom xs -> fList w xs
                   _ -> ())

fChart :: ChartIR -> ()
fChart c =
  fMaybe fText (chTitle c) `seq` fList fPlot (chPlots c) `seq` fList fAxis (chAxes c)
  `seq` fMaybe fLegend (chLegend c) `seq` fRun (chText c)
  `seq` fFill (chBack c) `seq` fMaybe fLine (chBorder c)
  `seq` fFill (chPlotBack c) `seq` fMaybe fLine (chPlotBorder c)
  `seq` fList w (chAccents c)
  where
    fText t = fList (\(rp, x) -> fRun rp `seq` w x) (ctLines t)
    fLegend lg = fMaybe fRun (lgText lg) `seq` fList w (lgDeleted lg)
                 `seq` fFill (lgFill lg) `seq` fMaybe fLine (lgBorder lg)
    fLabels l = fMaybe fRun (dlText l) `seq` fList w (dlDeleted l)
    fPlot p = fList fSeries (plSeries p) `seq` fList w (plAxes p) `seq` fLabels (plLabels p)
    fSeries s =
      (case serCats s of
         CatsNone -> ()
         CatsText ts -> fList w ts
         CatsNum xs -> fList (fMaybe w) xs)
      `seq` fList (fMaybe w) (serVals s) `seq` fList (fMaybe w) (serSizes s)
      `seq` fMaybe fFill (serFill s) `seq` fMaybe fLine (serLine s)
      `seq` fMaybe fFill (mkFill (serMarker s)) `seq` fMaybe fLine (mkLine (serMarker s))
      `seq` fList (\(i, f) -> i `seq` fFill f) (serPoints s)
      `seq` fList (\(i, l) -> i `seq` fLine l) (serPointLines s)
      `seq` fList (\(i, e) -> i `seq` e `seq` ()) (serPointExplodes s)
      `seq` fMaybe fLabels (serLabels s)
    fAxis x =
      fMaybe fText (axTitle x) `seq` fMaybe w (axMin x) `seq` fMaybe w (axMax x)
      `seq` fMaybe w (axMajorUnit x) `seq` fMaybe w (axMinorUnit x) `seq` fMaybe w (axLogBase x)
      `seq` fMaybe fLine (axMajorGrid x) `seq` fMaybe fLine (axMinorGrid x) `seq` fMaybe fLine (axLine x)
      `seq` fMaybe w (axLblSkip x) `seq` fMaybe fRun (axText x)

fMath :: MathNode -> ()
fMath n =
  (case n of
     MRun st _ -> fMaybe w (msColor st) `seq` fMaybe fRun (msProps st)
     MDelim o sep cl _ _ -> fMaybe w o `seq` fMaybe w sep `seq` fMaybe w cl
     MDelimShp o sep cl _ _ _ -> fMaybe w o `seq` fMaybe w sep `seq` fMaybe w cl
     MMatrix aligns _ _ -> fList w aligns
     MMatrixSp aligns _ _ _ _ -> fList w aligns
     _ -> ())
  `seq` fList (fList fMath) (mathArgs n)
