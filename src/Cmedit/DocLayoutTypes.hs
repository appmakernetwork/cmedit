{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
-- | The types the typesetter of the graphical page view speaks (plan 0043):
-- pagination checkpoints ('PageStart'), the layout environment
-- ('LayoutEnv'), one laid-out page ('PageLayout') and what the painter
-- needs beside it ('PaintEnv').
--
-- __Frozen contract__ (@docs\/plans\/completed\/0043-contracts.md@).
--
-- __Why these are not in "Cmedit.DocLayout".__ That module is workstream
-- C's implementation and will churn for weeks; the editor (workstream G)
-- stores @Seq PageStart@ in its state, the oracle (H) reads 'PageLayout's,
-- and both must compile against something that does not change. So the
-- types live here, owned by nobody, and "Cmedit.DocLayout" exports only
-- functions over them.
--
-- __Page space.__ Every coordinate in a 'PageLayout' is a 'Twip64' in page
-- space: origin at the page's top-left corner, x to the right, y /down/.
-- The painter divides by 1280 to get scene points.
module Cmedit.DocLayoutTypes
  ( -- * Checkpoints
    PageStart(..)
  , PageFlowMode(..)
  , BlockCursor(..)
  , CellCursor(..)
  , EndnoteCursor(..)
  , FootnoteState(..)
  , NoteCont(..)
  , QueuedNote(..)
  , emptyFootnoteState
    -- * Progress
  , ProgressKey(..)
  , ModeKey(..)
  , ResumeKey(..)
  , CellKey(..)
  , pageStartKey
  , pageStartAdvances
    -- * Reading a checkpoint
  , pageStartSection
  , pageStartSize
  , pageHFKind
    -- * The layout environment
  , LayoutEnv(..)
  , LayoutCaps(..)
  , defaultLayoutCaps
  , HFHeights(..)
  , hfHeights
  , tableMeasure
    -- * A laid-out page
  , PageLayout(..)
  , emptyPageLayout
  , Item(..)
  , PlacedRun(..)
  , PlacedGlyph(..)
  , Decor(..)
  , noDecor
  , Rule(..)
  , PlacedObj(..)
  , PlacedField(..)
  , Frame(..)
  , pageItems
  , pageObjects
  , pageImages
    -- * Painting
  , PaintEnv(..)
  ) where

import qualified Data.IntMap.Lazy as IML
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import qualified Data.Map as M
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)

import Cmedit.DocModel
import Cmedit.Image (Image)
import Cmedit.Scene (Color, Scene)
import Cmedit.TextShape (BreakRules, FaceId, FaceTable)

------------------------------------------------------------------------------
-- Checkpoints

-- | Where a page begins: everything 'Cmedit.DocLayout.layoutPage' needs,
-- beside the document and the fonts, to lay out that page and no other.
--
-- Pagination keeps one of these per page and nothing else (plan §5.1), so
-- it is small, strict all the way down, holds no 'Text' (nothing here can
-- pin a document buffer) and has structural equality: painting page @N@
-- re-runs the layout from checkpoint @N@ and compares what comes out with
-- checkpoint @N+1@.
--
-- "Strict all the way down" needs two things of whoever builds one: the
-- maps inside a 'BCTable' are built with the /strict/ 'IM.IntMap' API
-- (@Data.IntMap.Strict@; the lazy functions would store thunks that hold
-- the discarded 'PageLayout'), and the pagination job forces each
-- checkpoint (@ps == ps@ does it: equality on these types visits
-- everything) before posting it.
--
-- __Which section a page belongs to.__ 'psSect' is the section of the
-- first body content the page will place: the section containing
-- 'psBlock' (the last section once the body is finished). A continuous
-- section that begins part-way down a page therefore does not change that
-- page's 'psSect'; the page keeps the page setup, headers and footers of
-- the section at its top, and the new section's first /page/
-- ('psFirstOfSect') is the next page that starts in it. A parity blank
-- ('FlowPendingBlank') has the /new/ section as its 'psSect' (so it has
-- that section's page size) but is not yet numbered by it: its
-- 'psSectPage' is the previous page's number plus one and its
-- 'psFirstOfSect' is 'False'. The page after it is the section's first:
-- 'psFirstOfSect' is 'True' and 'psSectPage' is the section's 'pnStart',
-- or the blank's number plus one. Whether a blank is needed is decided
-- from the number that first page would otherwise print ('pnStart', or the
-- previous page's plus one) against the parity the section asks for; a
-- 'pnStart' of the wrong parity gets no blank, since none could fix it.
-- The blank itself draws no header or footer.
--
-- __Endnotes before the next section.__ A 'FlowNormal' (or
-- 'FlowPendingBlank') checkpoint at the first block of a section means the
-- endnotes of the section before it are /complete/: with endnotes at
-- section end, the layout emits 'FlowEndnotes' pages for the ending section
-- first and only then moves on.
--
-- __Every page begins in column 0__, so there is no column field: a page
-- break always restarts the columns.
data PageStart = PageStart
  { psPage      :: !Int
      -- ^ 1-based index of the page in the document (blank parity pages
      -- count).
  , psSect      :: !Int
      -- ^ Index into 'dmSections' of the section whose page setup this page
      -- uses: the section of the first content on it. The page's size comes
      -- straight from it ('pageStartSize') without laying the page out.
  , psSectPage  :: !Int
      -- ^ The number the page /prints/ (what a @PAGE@ field shows):
      -- restarted by the section's 'pnStart' when it has one, otherwise
      -- continuing from the previous page. Its parity picks even or odd
      -- headers.
  , psFirstOfSect :: !Bool
      -- ^ This is the first page of 'psSect' (the page that uses the
      -- 'HFFirst' header when the section has 'spTitlePg'). Not derivable
      -- from 'psSectPage', which need not restart at a section.
  , psMode      :: !PageFlowMode
  , psBlock     :: !Int
      -- ^ Index into 'dmBlocks' of the first body block with anything left
      -- to place; the length of 'dmBlocks' once the body is finished (pages
      -- may still follow: footnote continuations, endnotes).
  , psParOrd    :: !Int
      -- ^ Canonical @\<w:p\>@ ordinal (plan §4.3) of the paragraph at the
      -- page's top, for keeping one's place across Alt+T: the 'parOrd' of
      -- the paragraph being resumed, or of the first body paragraph at or
      -- after 'psBlock' (descending into a table's first cell); 'dmParCount'
      -- when there is none. Non-decreasing page over page.
  , psResume    :: !BlockCursor   -- ^ Where inside block 'psBlock' the page picks up.
  , psFootnotes :: !FootnoteState
  } deriving (Eq, Show)

-- | What kind of page comes next.
data PageFlowMode
  = FlowNormal
      -- ^ Lay out body content from the cursor.
  | FlowPendingBlank
      -- ^ Emit one blank page first: the section at the cursor starts on an
      -- even (odd) page and this one has the wrong parity. The page after
      -- it is 'FlowNormal' at the same cursor.
  | FlowPendingBreak !Int
      -- ^ Emit an empty page for an explicit page break that immediately
      -- followed another, with this many more empty pages to come after it
      -- (so @n@ counts down to 0, then 'FlowNormal'). The cursor is already
      -- past all of the breaks.
  | FlowEndnotes !EndnoteCursor
      -- ^ The page continues the endnotes of the section before the cursor
      -- (or of the whole document, when the body is finished).
  deriving (Eq, Show)

-- | A position inside one block.
data BlockCursor
  = BCStart
      -- ^ At the top of the block.
  | BCPar !Int !Int !IS.IntSet
      -- ^ Inside a paragraph: index into 'parInlines' of the first inline
      -- not fully placed, the character offset into it (non-zero only in an
      -- 'IRun', and then less than its length; the inline index may equal
      -- the number of inlines, meaning only the paragraph mark's own line is
      -- left), and the indices into
      -- 'parFloats' of the floats already placed on an earlier page, so a
      -- split paragraph never draws an anchored object twice. Never equal
      -- to the paragraph's start with an empty set (that is 'BCStart').
  | BCTable !Int !(IM.IntMap CellCursor)
      -- ^ Inside a table: the row to resume at and, when that row was split
      -- across the page break, where each cell picks up.
      --
      -- The map is keyed by the cell's 'cellGridCol' and is either
      -- __empty__ (every cell of the row starts at its top) or has an entry
      -- for __every uncovered cell that intersects the row__, including a
      -- vertically merged cell that began in an earlier row. Nothing in
      -- between: 'pageStartKey' compares these maps position by position.
      -- Never @BCTable 0 empty@ (that is 'BCStart').
  deriving (Eq, Show)

-- | Where one cell of a split row picks up.
data CellCursor
  = CCAt !Int !BlockCursor
      -- ^ Index into 'cellBlocks' and a cursor into that block (recursive,
      -- so a nested table can be split too, down to 'maxTableNestDepth').
      -- @CCAt 0 BCStart@ is a cell not yet begun.
  | CCDone
      -- ^ All of the cell's content was placed on earlier pages.
  deriving (Eq, Show)

-- | A position in an endnote stream.
data EndnoteCursor = EndnoteCursor
  { ecNote   :: !Int
      -- ^ Index into the stream of endnotes: a section's 'secEndnotes'
      -- (endnotes at section end), or the concatenation of every section's
      -- (endnotes at document end). Which of the two is the document's
      -- 'npPos' in 'dmEndnotePr', and only there.
  , ecBlock  :: !Int           -- ^ Index into that note's blocks.
  , ecResume :: !BlockCursor
  } deriving (Eq, Show)

-- | A footnote that ran out of room and continues on this page.
data NoteCont = NoteCont
  { ncNote   :: !Int           -- ^ The note's id (a key of 'dmFootnotes').
  , ncNumber :: !Int           -- ^ The number it was given where it was referenced (0 for a custom mark).
  , ncSect   :: !Int           -- ^ The section of the reference: its footnote properties format the number.
  , ncBlock  :: !Int           -- ^ Index into the note's blocks.
  , ncResume :: !BlockCursor
  } deriving (Eq, Show)

-- | A footnote referenced on an earlier page that has not started yet.
data QueuedNote = QueuedNote
  { qnNote   :: !Int           -- ^ The note's id.
  , qnNumber :: !Int           -- ^ The number given at the reference (0 for a custom mark).
  , qnSect   :: !Int           -- ^ The section of the reference.
  } deriving (Eq, Show)

-- | The footnotes carried across a page boundary, and the footnote counter.
-- (Endnotes need no counter: the parser numbers them, see 'secEndnotes'.)
data FootnoteState = FootnoteState
  { fsCont     :: !(Maybe NoteCont)
      -- ^ The note at the head of the page's footnote area: the rest of one
      -- that began on an earlier page.
  , fsQueue    :: !(Seq QueuedNote)
      -- ^ After it, notes referenced on earlier pages that have not started
      -- yet, oldest first. Bounded by the number of footnotes in the
      -- document. (A 'Seq' is lazy in its elements: force each
      -- 'QueuedNote' before appending it.)
  , fsDone     :: !Int
      -- ^ How many footnotes have been set /completely/ so far. Monotone;
      -- it is what makes a page that only continues footnotes a step
      -- forward ('pageStartKey').
  , fsNextFoot :: !Int
      -- ^ The number the next automatically numbered footnote reference
      -- gets (per 'npRestart': reset at a section or at every page by the
      -- layout).
  } deriving (Eq, Show)

-- | Nothing pending, the counter at 1.
emptyFootnoteState :: FootnoteState
emptyFootnoteState = FootnoteState Nothing Seq.empty 0 1

------------------------------------------------------------------------------
-- Progress

-- | The well-founded measure of plan §7: a value that is __strictly
-- greater__ at every page than at the page before it, under the derived
-- lexicographic 'Ord'.
--
-- Read it as "how much of the document is behind us": the body block, the
-- position inside it, which of the page kinds that consume no body content
-- have been spent at that position, then the footnotes. Every component is
-- bounded by the size of the document, so a strictly increasing chain is
-- finite: pagination terminates, and it still allows the pages that place
-- no body text at all (a parity blank, a page for an explicit break, a page
-- of nothing but a float, a footnote continuation, endnotes).
--
-- At one body position the modes are ordered
-- @'FlowPendingBreak' n@ (n counting down) < 'FlowEndnotes' (cursor
-- counting up) < 'FlowPendingBlank' < 'FlowNormal', and the layout must
-- sequence them in that order: break pages, then the ending section's
-- endnotes, then the next section's parity blank, then its content.
data ProgressKey = ProgressKey
  { pkBlock  :: !Int
  , pkResume :: !ResumeKey
  , pkMode   :: !ModeKey
  , pkNotesDone :: !Int
  , pkNoteCont  :: !(Maybe (Int, ResumeKey))
      -- ^ 'Nothing' (no continuation) sorts below any continuation of the
      -- same 'pkNotesDone', and finishing the note raises 'pkNotesDone'.
  } deriving (Eq, Ord, Show)

-- | 'PageFlowMode', in progress order (the constructor order matters).
data ModeKey
  = MKBreak !Int                     -- ^ Minus the remaining count, so it rises as the count falls.
  | MKEndnotes !Int !Int !ResumeKey
  | MKBlank
  | MKNormal
  deriving (Eq, Ord, Show)

-- | 'BlockCursor', in progress order (the constructor order matters; a
-- block is a paragraph or a table, so 'RKPar' and 'RKTable' never meet).
data ResumeKey
  = RKStart
  | RKPar !Int !Int !Int             -- ^ Inline, character, floats placed.
  | RKTable !Int ![(Int, CellKey)]   -- ^ Row, then the cells ascending by column.
  deriving (Eq, Ord, Show)

data CellKey
  = CKAt !Int !ResumeKey
  | CKDone
  deriving (Eq, Ord, Show)

-- | The progress measure of a checkpoint.
pageStartKey :: PageStart -> ProgressKey
pageStartKey ps = ProgressKey
  { pkBlock = psBlock ps
  , pkResume = resumeKey (psResume ps)
  , pkMode = case psMode ps of
      FlowPendingBreak n -> MKBreak (negate n)
      FlowEndnotes c -> MKEndnotes (ecNote c) (ecBlock c) (resumeKey (ecResume c))
      FlowPendingBlank -> MKBlank
      FlowNormal -> MKNormal
  , pkNotesDone = fsDone fs
  , pkNoteCont = fmap (\c -> (ncBlock c, resumeKey (ncResume c))) (fsCont fs) }
  where fs = psFootnotes ps

resumeKey :: BlockCursor -> ResumeKey
resumeKey c = case c of
  BCStart -> RKStart
  BCPar i off placed -> RKPar i off (IS.size placed)
  BCTable row cells -> RKTable row [ (col, cellKey cc) | (col, cc) <- IM.toAscList cells ]
  where
    cellKey cc = case cc of
      CCAt b r -> CKAt b (resumeKey r)
      CCDone -> CKDone

-- | Is the second checkpoint a legal successor of the first: the next page
-- number, and strictly further through the document? This is the invariant
-- of plan §7 as a predicate; the layout's tests assert it for every
-- consecutive pair of every corpus document, and the pagination driver
-- stops (with a note) rather than loop if it ever fails.
pageStartAdvances :: PageStart -> PageStart -> Bool
pageStartAdvances a b = psPage b == psPage a + 1 && pageStartKey a < pageStartKey b

------------------------------------------------------------------------------
-- Reading a checkpoint

-- | The section whose page setup a page uses (the last section when the
-- index is out of range; 'defaultSectProps' for a model with none, which
-- the parser never produces).
pageStartSection :: DocModel -> PageStart -> SectProps
pageStartSection dm ps =
  let secs = dmSections dm
      i = max 0 (min (Seq.length secs - 1) (psSect ps))
  in maybe defaultSectProps secProps (Seq.lookup i secs)

-- | A page's width and height, without laying it out: what the fit-width
-- strip needs for every page of a document.
pageStartSize :: DocModel -> PageStart -> (Twip64, Twip64)
pageStartSize dm ps = let sp = pageStartSection dm ps in (spPageW sp, spPageH sp)

-- | Which of its section's headers and footers a page uses: the first-page
-- pair on the section's first page when the section has a title page, the
-- even pair on an even /printed/ page number when the document
-- distinguishes them, otherwise the default pair.
pageHFKind :: DocModel -> PageStart -> HFKind
pageHFKind dm ps
  | psFirstOfSect ps && spTitlePg (pageStartSection dm ps) = HFFirst
  | setEvenAndOdd (dmSettings dm) && even (psSectPage ps) = HFEven
  | otherwise = HFDefault

------------------------------------------------------------------------------
-- The layout environment

-- | The caps a pagination runs under (plan §5.4). Tests shrink them.
data LayoutCaps = LayoutCaps
  { lcMaxPages      :: !Int   -- ^ 'layoutPage' returns no successor for a page with this index.
  , lcMaxLines      :: !Int   -- ^ Lines per page.
  , lcMaxFloats     :: !Int   -- ^ Floats honoured per page.
  , lcMaxFootnotes  :: !Int   -- ^ Footnotes started per page.
  } deriving (Eq, Show)

defaultLayoutCaps :: LayoutCaps
defaultLayoutCaps = LayoutCaps maxDocPages maxLinesPerPage maxFloatsPerPage maxFootnotesPerPage

-- | The measured heights of one section's header and footer of one kind:
-- from the header's top to the bottom of its last line, and from the
-- footer's first line to its bottom. 0 for a story the section does not
-- have.
data HFHeights = HFHeights
  { hhHeader :: !Twip64
  , hhFooter :: !Twip64
  } deriving (Eq, Show)

-- | Everything the layout needs beside the document and a checkpoint.
--
-- __It lives driver-side__, keyed by (path, epoch), never in the editor
-- state: 'FaceTable' holds @Font@s, which are closures. It is immutable for
-- the life of one pagination; if the fonts change, the driver builds a new
-- one (with a new 'Cmedit.TextShape.ftVersion') and re-paginates.
--
-- __How a pure record carries a memo.__ 'leHdrFtr' is a /lazy/ map with
-- one entry per (section, kind) the document can use, built by
-- 'Cmedit.DocLayout.mkLayoutEnv', each value an unevaluated call of the
-- layout's own story measurer. The first page that needs a header's height
-- forces its thunk; every later page finds it evaluated. No @IORef@, no
-- fixed point, and the heights are a pure function of (faces, model), so
-- pagination and painting cannot disagree about them.
data LayoutEnv = LayoutEnv
  { leFaces  :: !FaceTable
  , leBreaks :: !BreakRules      -- ^ 'Cmedit.TextShape.breakRulesFor' the document's settings.
  , leHdrFtr :: M.Map (Int, HFKind) HFHeights
      -- ^ Lazy in its values on purpose (see above). Keyed by section
      -- index. Measured with \"999\" standing for @PAGE@ and for the page
      -- counts, so a header's height does not depend on which page it is on.
  , leTables :: IML.IntMap [(Twip64, Twip64)]
      -- ^ Lazy in its values, the same way: for each /top-level/ body block
      -- that is an auto-fit table (keyed by its index in 'dmBlocks'), the
      -- minimum and maximum content width of each grid column, measured
      -- once over the whole table. A table that spans pages is re-entered
      -- at every page (and again by each page job); without this, every
      -- entry would re-measure every cell of the table to find its column
      -- widths.
  , leCaps   :: !LayoutCaps
  }

-- | A section's header and footer heights for a kind; zero when the
-- environment has no entry.
hfHeights :: LayoutEnv -> Int -> HFKind -> HFHeights
hfHeights env sect kind = M.findWithDefault (HFHeights 0 0) (sect, kind) (leHdrFtr env)

-- | An auto-fit table's per-column (minimum, maximum) content widths from
-- the environment's memo; 'Nothing' for a block it has no entry for (the
-- layout then measures on the spot).
tableMeasure :: LayoutEnv -> Int -> Maybe [(Twip64, Twip64)]
tableMeasure env block = IML.lookup block (leTables env)

------------------------------------------------------------------------------
-- A laid-out page

-- | One page, positioned: what 'Cmedit.DocLayout.layoutPage' returns and
-- the painter turns into a scene and the selection's glyph boxes.
--
-- It is /transient/: pagination discards it and keeps only the next
-- checkpoint; a page job builds it, paints it and drops it. So it may
-- share structure with the 'DocModel' freely (objects are carried by
-- value, which is a pointer), and it holds small 'Text's for selection.
--
-- __Layers.__ The six item lists are painted in this order: 'layBehind',
-- 'layHeader', 'layFooter', 'layBody', 'layFootnotes', 'layFront'; within a
-- list, in list order (first at the bottom). The /reading/ order for
-- selection is header, body, footnotes, footer.
data PageLayout = PageLayout
  { layPage     :: !Int        -- ^ 'psPage' of the checkpoint it was laid out from.
  , laySect     :: !Int        -- ^ 'psSect'.
  , laySectPage :: !Int        -- ^ 'psSectPage': the number @PAGE@ fields on it were set with.
  , layW, layH  :: !Twip64     -- ^ The page's size ('pageStartSize').
  , layBodyBox  :: !Box
      -- ^ The frame the body was laid out in: inside the margins, pushed
      -- down by a tall header and up by a tall footer and by the footnote
      -- area.
  , layBehind   :: ![Item]     -- ^ The document background ('dmBackground'), page borders, floats with @behindDoc@ (watermarks).
  , layHeader   :: ![Item]
  , layFooter   :: ![Item]
  , layBody     :: ![Item]     -- ^ Body text, tables, inline objects, floats wrapped by text, column rules.
  , layFootnotes :: ![Item]    -- ^ The separator rule and the notes (endnote pages put their notes in 'layBody').
  , layFront    :: ![Item]     -- ^ Floats in front of the text.
  , layNotes    :: ![String]
      -- ^ What this page could not do ("page cap reached", "float pinned
      -- after one re-flow"); deduplicated, short.
  } deriving (Eq, Show)

-- | A blank page of a size, for a checkpoint.
emptyPageLayout :: PageStart -> Twip64 -> Twip64 -> PageLayout
emptyPageLayout ps w h = PageLayout
  { layPage = psPage ps, laySect = psSect ps, laySectPage = psSectPage ps
  , layW = w, layH = h, layBodyBox = Box 0 0 w h
  , layBehind = [], layHeader = [], layFooter = [], layBody = []
  , layFootnotes = [], layFront = [], layNotes = [] }

-- | One positioned thing on a page.
data Item
  = ItGlyphs !PlacedRun
  | ItRect !Box !Color
      -- ^ A filled rectangle: paragraph and cell shading, highlight, run
      -- shading. Emitted before the text it sits under.
  | ItRule !Rule
  | ItObject !PlacedObj
  | ItField !PlacedField
  | ItFrame !Frame ![Item]
      -- ^ Items in a coordinate system of their own: rotated cell text, a
      -- clipped exact-height row.
  deriving (Eq, Show)

-- | One glyph of a placed run.
data PlacedGlyph = PlacedGlyph
  { lgGid :: !Int
  , lgX   :: !Twip64
      -- ^ The glyph's origin, as an offset from the run's 'prX' along the
      -- baseline. Justification is already in these offsets.
  , lgAdv :: !Twip64    -- ^ Its advance (its selection box is @lgX .. lgX + lgAdv@).
  , lgSrc :: !Text
      -- ^ The text the glyph stands for, for selection and copy: one
      -- character normally, several for a ligature, /empty/ for the
      -- second and later glyphs of a cluster and for anything that is not
      -- document text (a tab leader's dots). A list label's and a page
      -- number's glyphs carry their text.
  } deriving (Eq, Show)

-- | Underline and strikeout of a run, with their geometry resolved (the
-- painter draws rules; it does not consult font metrics).
data Decor = Decor
  { dcUnder   :: !ULine
  , dcUlColor :: !Color
  , dcUlY     :: !Twip64    -- ^ Page y of the underline's centre.
  , dcUlThick :: !Twip64
  , dcStrike  :: !Strike
  , dcStY     :: !Twip64    -- ^ Page y of the strikeout's centre.
  , dcStThick :: !Twip64
  } deriving (Eq, Show)

-- | No underline and no strikeout (the colour and geometry are unused).
noDecor :: Color -> Decor
noDecor c = Decor UlNone c 0 0 StrikeNone 0 0

-- | A run of glyphs in one face, size and colour on one baseline.
data PlacedRun = PlacedRun
  { prFace   :: !FaceId      -- ^ A key of the environment's face table; 'Cmedit.TextShape.noFace' draws nothing (but is still selectable).
  , prEm     :: !Twip64      -- ^ The em size the outlines are drawn at.
  , prHScale :: !Int         -- ^ Horizontal stretch of the outlines, percent.
  , prColor  :: !Color       -- ^ Resolved: an automatic colour is already black or white.
  , prX      :: !Twip64      -- ^ Page x of the first glyph's origin.
  , prBase   :: !Twip64      -- ^ Page y of the baseline the glyphs sit on (any super\/subscript shift included).
  , prW      :: !Twip64      -- ^ The run's advance width (decorations span @prX .. prX + prW@).
  , prTop, prBottom :: !Twip64
      -- ^ Page y of the top and bottom of the run's /line/: every run of a
      -- line carries the same pair, so a selection highlight is one even
      -- band.
  , prGlyphs :: ![PlacedGlyph]
  , prDecor  :: !Decor
  } deriving (Eq, Show)

-- | A straight line with a border's style: a paragraph, cell or page
-- border edge, a column separator, the footnote separator. The endpoints
-- are the line's centre; a double or triple style is drawn about it.
data Rule = Rule
  { ruX0, ruY0, ruX1, ruY1 :: !Twip64
  , ruBorder :: !Border      -- ^ Style, width and colour ('bdSpace' is unused).
  } deriving (Eq, Show)

-- | An object in its box.
data PlacedObj = PlacedObj
  { poBox    :: !Box
      -- ^ Where it goes. The painter renders the object at this size (a
      -- drawing or chart is given the box; an equation is drawn at its own
      -- size, which the layout measured to get this box) and translates it
      -- here.
  , poObject :: !Object      -- ^ Shared with the model, not copied.
  , poAvail  :: !Twip64
      -- ^ The available width the layout measured an equation against (the
      -- third argument of @layoutMath@), so the painter's second call gets
      -- exactly the same one and draws what was measured. 0 for every other
      -- object.
  , poProps  :: !RunProps    -- ^ Of the run that held it (the document's defaults for a float), for placeholder labels.
  } deriving (Eq, Show)

-- | A field the layout could not set because its value is not known until
-- pagination finishes (@NUMPAGES@, @SECTIONPAGES@). The layout reserved
-- 'pfW' for it, measured from the field's cached result (or \"999\"); the
-- painter shapes the real number, or \"…\" while the total is unknown, and
-- sets it from 'pfX' without moving anything else. @PAGE@ is never one of
-- these: the layout knows the page's number and sets it as ordinary glyphs.
data PlacedField = PlacedField
  { pfKind  :: !DynField     -- ^ 'FldNumPages' or 'FldSectionPages'.
  , pfFmt   :: !NumFmt
  , pfSect  :: !Int          -- ^ The section a 'FldSectionPages' counts.
  , pfProps :: !RunProps
  , pfColor :: !Color
  , pfX     :: !Twip64
  , pfBase  :: !Twip64
  , pfW     :: !Twip64       -- ^ The width reserved.
  , pfTop, pfBottom :: !Twip64   -- ^ The line's extent, as 'prTop' and 'prBottom'.
  , pfDecor :: !Decor
  } deriving (Eq, Show)

-- | A child coordinate system: the children's origin is at ('frX', 'frY')
-- of the parent, turned clockwise by 'frTurn' quarter turns about that
-- origin, and (after the turn, in child coordinates) clipped to 'frClip'.
data Frame = Frame
  { frX, frY :: !Twip64
  , frTurn   :: !Int             -- ^ 0–3 quarter turns clockwise (1 for @tbRl@ cell text, 3 for @btLr@).
  , frClip   :: !(Maybe Box)
  } deriving (Eq, Show)

-- | Every item of a page in paint order, frames flattened (a frame's
-- children follow in place; their coordinates are still the frame's own).
pageItems :: PageLayout -> [Item]
pageItems pl = concatMap flat (concat [ layBehind pl, layHeader pl, layFooter pl
                                      , layBody pl, layFootnotes pl, layFront pl ])
  where
    flat it = case it of
      ItFrame _ kids -> concatMap flat kids
      _ -> [it]

-- | The objects placed on a page, in paint order.
pageObjects :: PageLayout -> [PlacedObj]
pageObjects pl = [ o | ItObject o <- pageItems pl ]

-- | The pictures a page job must decode before it can paint the page,
-- each with the width and height of the box of the object that places it
-- (the picture's own box for an 'ObjImage'; the whole drawing's for a
-- picture inside one, an upper bound on its size). The driver uses the box
-- to pick how far to reduce the decode (the smallest scale that still
-- covers it at a useful zoom) and memoises by 'imPart', taking the largest
-- box when a member is placed twice. Layout itself never needs media.
pageImages :: PageLayout -> [(ImageRef, Twip64, Twip64)]
pageImages pl =
  [ (r, bxW (poBox o), bxH (poBox o)) | o <- pageObjects pl, r <- objectImages (poObject o) ]

------------------------------------------------------------------------------
-- Painting

-- | What the painter (@Cmedit.DocPaint.paintPage@, workstream C) needs
-- beside a 'PageLayout'. Built by the page job (workstream G), which is
-- where media is read and decoded.
data PaintEnv = PaintEnv
  { peEnv        :: LayoutEnv
      -- ^ The same environment the page was laid out with: its faces draw
      -- the glyphs, and text boxes inside drawings are laid out with it.
  , peImage      :: ImageRef -> Maybe Image
      -- ^ The decoded picture of a reference's 'imPart': __the whole
      -- member, reduced__ to a sensible size by the job, and nothing else.
      -- The job memoises by 'imPart' and does not look at 'imCrop' or
      -- 'imAlpha'; __cropping and opacity are applied by whoever draws the
      -- picture__ (the painter for an 'ObjImage', "Cmedit.DocxDraw" for a
      -- picture or an image fill inside a drawing), once. 'Nothing'
      -- (missing, undecodable, over the page's image budget) paints a
      -- labelled placeholder and a note.
  , peSvg        :: ImageRef -> Maybe Scene
      -- ^ A parsed SVG for a reference with an 'imSvgPart', parsed with
      -- external resolution disabled; preferred over 'peImage'.
  , peTotalPages :: !(Maybe Int)
      -- ^ The document's page count, once pagination has finished.
      -- 'Nothing' paints \"…\" for @NUMPAGES@; the scene's identity must
      -- then record that the total was unknown so it is repainted later
      -- (plan §5.1).
  , peSectPages  :: Int -> Maybe Int
      -- ^ A section's page count, likewise.
  }
