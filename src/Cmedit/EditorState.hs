{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The editor model itself: the state records, configuration,
-- effects, layout and the small pure queries over them. The lowest
-- layer of the editor logic (everything else imports it).
module Cmedit.EditorState where


import Control.Monad (guard)
import Data.Char (isAlpha, isAlphaNum, isSpace, isDigit)
import Data.Foldable (foldl', toList)
import Data.List (findIndex, intercalate, intersperse, isPrefixOf, isSuffixOf, partition, sortBy, sortOn)
import Data.Ord (comparing)
import Data.Sequence (Seq, (|>))
import qualified Data.Sequence as Seq
import qualified Data.Set as Set
import Data.Maybe (fromMaybe, isJust, isNothing, mapMaybe)
import Data.Char (toLower)
import Data.Text (Text)
import qualified Data.Text as T
import System.FilePath (takeDirectory, takeExtension, takeFileName)

import Data.Array (Array)

import Cmedit.Types
import qualified Cmedit.Reading as Reading
import Cmedit.TextBuffer
import Cmedit.History (pushHist)
import Cmedit.Width (colToDisplay, displayToCol, textCells, wrapLine, strCells)
import qualified Cmedit.Zip as Zip
import Cmedit.ProseStrip
  ( ProseLineKind(..), ProseMetrics(..), ProseVisualRow(..), inFenceAt
  , isMarkdownPath, layoutProseLineWith, proseLineHeight, proseLineKind
  , proseMetrics, proseVisualXToCol, singleProseVisualRow, wrapProseLayout )
import Cmedit.ConfigFile
  ( Config(..), ThemeName(..), PageViewMode(..), PageFit(..), PageDrag(..), FolderSort(..), FolderLayout(..), defaultConfig, RecentEntry(..)
  , maxRecentEntries, maxHistoryEntries, SessionSummary(..), KeySpec(..) )
import Cmedit.Menu
import qualified Cmedit.Commands as Cmd
import Cmedit.Dialog
import Cmedit.Browser (Browser(..), FileNode(..), Entry)
import qualified Cmedit.Browser as Br
import Cmedit.Search
  ( SearchState(..), SField(..), SearchField(..), SearchReq(..)
  , FileResult(..), Match(..), SRow(..), HLine(..), FocusItem(..) )
import qualified Cmedit.Search as S
import Cmedit.Definition (DefReq(..), DefItem(..), DefPick(..))
import qualified Cmedit.Definition as D
import Cmedit.QuickOpen (QuickOpen(..))
import qualified Cmedit.QuickOpen as Q
import qualified Cmedit.Regex as Rx
import Cmedit.Csv (CsvView(..))
import qualified Cmedit.Csv as Csv
import Cmedit.About (aboutCanvasH, aboutCanvasMinW, aboutTotalFrames)
import Cmedit.Help (versionNumber)
import Cmedit.HelpCard (helpCanvasMinW, helpDialogText)
import Cmedit.Clipboard (CopyOutcome(..), ImageCopyOutcome(..))
import Cmedit.Image (Image(..), ImgMode(..), renderImage, renderImagePlaced, viewFit, jpegFitScale, scaleRGBA)
import Cmedit.ImageEdit
  ( AnnoDoc(..), AnnoPrefs(..), TbItem, FontState(..), Draft(..), SaveFmt(..), Tool(..), BaseImg(..), CropDraft(..)
  , displayItems, emptyAnnoDoc, defaultAnnoPrefs, annoTouchHover, annoPinned, annoBaseFixed, annoVisible, annosCmds, cropView
  , renderLayers, compositeBS, fontOf, paletteSize, paletteWidth, paletteHeight, toolbarHit, cropBarOf, cropDragging )
import Cmedit.ImageCrop (Frame(..))
import Cmedit.ImageEdit (StepLabel(..), RetouchSrc(..), UndoWork(..))
import Cmedit.ImageRetouch (Brush(..), RetouchOp(..))
import Cmedit.ImageTransform (TransformOp(..))
import qualified Data.Array.Unboxed as UA
import Cmedit.Gfx (gfxFit, maxGfxPixels)
import Cmedit.VecView (VecDoc(..), SceneSize(..), emptyVecDoc, vecDims, placeholderImage)
import Cmedit.Scene (Scene)
import Cmedit.Geom (Rect(..), Pt(..))
import Cmedit.PageStrip (TileKey(..), TileBits(..), HlRect(..))
import qualified Data.Map.Strict as M
import qualified Data.IntMap.Strict as IM
import Cmedit.Pager (PagerDoc(..), pagerStatus)
import Cmedit.DirView (DirView(..), DirSearch(..))
import Cmedit.DirNav (PathField(..), DirResolve(..), ResolveFor(..))
import Cmedit.QuickLook (QuickLook(..), QLWant(..), QLResult(..), QLBody(..), QLGeom(..))
import qualified Cmedit.QuickLook as QL
import Cmedit.InlineEdit (InlineEdit(..), IEField(..), InlineCommit(..))
import qualified Cmedit.InlineEdit as IE
import Cmedit.GitStatus (GitResult(..), GitBadge(..), GitKind(..))
import Cmedit.FileXfer (XferUi(..), xferUi0)
import qualified Cmedit.DirView as DV
import Cmedit.FileOps (FileClip(..), FileDrag(..), DropTarget(..), DropWhere(..), Plan(..), Progress(..), OpMode(..), Kind(..), copyName)
import qualified Cmedit.FileOps as FO
import Cmedit.FineFont (fineFont, fineCovers, maxMenuPixels, fitsPixelCap)
import Cmedit.Rtf (RtfDoc(..))
import qualified Cmedit.Rtf as Rtf
import Cmedit.Xlsx (Workbook(..))
import qualified Cmedit.Xlsx as Xlsx
import Cmedit.PageGlyph (PageGlyph)
import Cmedit.Pdf (PdfDoc(..))
import qualified Cmedit.Pdf as Pdf
import qualified Cmedit.PdfObj as PO
import Cmedit.PageStrip (StripGeom(..), Piece(..))
import qualified Cmedit.PageStrip as St
import qualified Cmedit.Pager as Pg
import qualified Cmedit.DocModel as DM
import qualified Data.ByteString as BS
import Data.Bits (xor)
import Data.Char (digitToInt, isHexDigit)
import Data.Word (Word8)
import qualified Cmedit.DocLayoutTypes as DL
import Cmedit.Syntax (HlCache, CommentSyntax(..), langComment, langForPath)
import Cmedit.Lint
  ( Diag(..), Severity(..), LintAvail, LinterId, Linter(..), linters, linterById
  , lintersForPath, diagAt )
import qualified Cmedit.Lint as Lint
import Cmedit.Journal (Journal(..), RecoveryCase(..))
import qualified Cmedit.Journal as J
import Cmedit.TermPanel
import Cmedit.TermTypes (PtySignal(..), ProcSnapshot, ShellMark)
import Cmedit.TermReport (reportPath)
import Cmedit.TermStats (statsBusy)
import Cmedit.TermCouple (LinkReq, TermErr)
import Cmedit.VtScreen (vtAltActive)
import Cmedit.CtlProto (CtlResp)


------------------------------------------------------------------------------
-- State

-- | Which part of the UI currently has keyboard focus.
data Focus = FEdit | FMenu | FDialog | FBrowser | FExplorer | FSearch | FDefPick | FQuickOpen
  | FTerm   -- ^ The terminal panel: keys go to the active terminal's child ('Cmedit.EditorTerm').
  deriving (Eq, Show)

-- | Per-file decoration shown in the explorer panel: whether the file is the
-- active document, has unsaved edits, or has changed on disk since it was
-- loaded. A file with no open document yields 'Nothing' from 'fileMarkFor'.
data FileMark = FileMark
  { fmActive      :: !Bool
  , fmModified    :: !Bool
  , fmDiskChanged :: !Bool
  } deriving (Eq, Show)

-- | The kind of the most recent edit, used to coalesce undo steps.
-- 'EKMoveLine' coalesces too, so holding Alt+Up/Down to walk a line across the
-- file undoes in one step.
data EditKind = EKNone | EKType | EKDelete | EKMoveLine | EKOther
  deriving (Eq, Show)

-- View coordinates only. Never retain a document, result list, layout
-- or grid in the trail. Restore selections only on the same revision.
data NavContext = NavContext !Int !Int !Int !Int !(Maybe Pos) !NavSurface
  deriving (Eq, Show)

data NavSurface = NavText | NavTable !Int !Int !Int !Int !(Maybe (Int,Int))
                | NavReader !(Maybe Reading.Place) | NavResults !Int !Int !Int | NavExplorer !FilePath | NavTerminal
  deriving (Eq, Show)

-- | One remembered location in the Alt+Left/Right navigation history.
-- 'Nothing' path = an untitled buffer (revisitable while open),
-- or, with 'nsDir', a folder view (plan 0050, section 3).
data NavStop = NavStop
  { nsPath :: !(Maybe FilePath)
  , nsPos  :: !Pos
  , nsContext :: !(Maybe NavContext)
  , nsDir  :: !(Maybe NavDir)   -- ^ A folder view's stop: which one, its folder, selection and scroll.
  } deriving (Eq, Show)

-- | Where a folder view was: the document ('edDocId', so Back returns to that
-- very view while it is open), the folder, the selected tile and the first
-- visible tile row. The paths are 'detach'ed copies of what was showing.
data NavDir = NavDir
  { ndDoc    :: !Int
  , ndFolder :: !FilePath
  , ndSel    :: !(Maybe FilePath)
  , ndTop    :: !Int
  } deriving (Eq, Show)

-- | The Ctrl+Space word-completion popup: the prefix being completed (kept in
-- step as the user types), where it starts, and the candidate words.
data Complete = Complete
  { cpPrefix :: !Text
  , cpStart  :: !Pos
  , cpItems  :: ![Text]
  , cpSel    :: !Int
  , cpTop    :: !Int
  } deriving (Eq, Show)

-- | What a row of a right-click menu does. The explorer's rows act on its
-- selected entry; 'CxCut', 'CxCopy' and 'CxPaste' (the text area's menu)
-- act on the text selection.
data CtxAction
  = CxOpen | CxReload | CxToggleDir | CxRefresh
  | CxNew | CxRename | CxDuplicate | CxDelete
  | CxCopyPath | CxCopyRelPath
  | CxToggleHidden | CxSearchFolder   -- ^ The folder view's own menu (plan 0047).
  | CxFolderView                      -- ^ The explorer's: show this folder in the folder view.
  | CxDownload | CxUpload | CxXferCancel -- ^ kitty file transfer (plan 0051): Download to This Computer, Upload Here, Cancel Transfer.
  | CxCut | CxCopy | CxPaste
  | CxFileCut | CxFileCopy           -- ^ Files to the file clipboard (plan 0050).
  | CxFilePaste                      -- ^ The file clipboard into the folder showing (or the explorer's folder).
  | CxFilePasteInto                  -- ^ The file clipboard into the folder tile / row the menu was opened on.
  | CxCancelFileOp                   -- ^ Stop the running move or copy.
  | CxGoFolder !FilePath             -- ^ A breadcrumb list's folder: the folder view goes there (plan 0050, section 3).
  | CxNone                           -- ^ A row that does nothing (a breadcrumb list's "Reading…").
  | CxTermHere                       -- ^ A new terminal in the folder (the folder view's Open Terminal Here).
  | CxFollowTerm                     -- ^ Toggle Follow Terminal Folder.
  | CxQuickLook                      -- ^ Quick Look at the tile (plan 0050, section 4a).
  | CxNewFile | CxNewFolder          -- ^ A new file or folder named in place in the folder view (plan 0050, section 5).
  | CxAction !MenuAction
  | CxSetSource !Pt
  | CxClearSource
  | CxPickColor !Pt
  | CxCropApply
  | CxCropReset
  | CxCropCancel
  deriving (Eq, Show)

-- | One row of a context menu: a label, a key hint, and what it does.
data CtxEntry = CtxItem !Text !Text !CtxAction | CtxSep
  deriving (Eq, Show)

-- | A right-click menu: the explorer's, or the text area's over a selection.
-- It acts on a *selection* (a right-click selects the explorer row first; the
-- text menu opens only on the text selection), so it carries no path or
-- range of its own and can never act on anything but what is highlighted.
data CtxMenu = CtxMenu
  { cxRow     :: !Int          -- ^ Anchor: the screen cell that was clicked.
  , cxCol     :: !Int
  , cxEntries :: ![CtxEntry]
  , cxSel     :: !Int          -- ^ Highlighted row (always a 'CtxItem').
  , cxTop     :: !Int          -- ^ First visible entry index (for short terminals).
  , cxDrop    :: !(Maybe CrumbDrop) -- ^ A folder view breadcrumb list rather than a context menu (plan 0050, section 3).
  } deriving (Eq, Show)

-- | A context menu with no entries scrolled and the first highlighted.
mkCtxMenu :: Int -> Int -> [CtxEntry] -> CtxMenu
mkCtxMenu row col es = CtxMenu row col es 0 0 Nothing

-- | What a breadcrumb list shows: the separator it hangs from (after crumb
-- 'cdSep'), the folder whose subfolders it lists, the folder next on the
-- path showing (highlighted when it arrives), and the generation of the
-- listing it waits for.
data CrumbDrop = CrumbDrop
  { cdSep  :: !Int
  , cdDir  :: !FilePath
  , cdNext :: !(Maybe FilePath)
  , cdGen  :: !Int
  } deriving (Eq, Show)

-- | Rows a breadcrumb list shows at once (it scrolls beyond).
crumbDropRows :: Int
crumbDropRows = 16

-- | Box geometry of a context menu, @(y0, x0, height, innerWidth)@, kept on
-- screen: it opens below-right of the anchor, flips up / slides left when it
-- would not fit, and clamps height to the terminal's rows (scrolling inside
-- when taller than the screen). Shared by the renderer and the mouse hit-test.
ctxMenuGeom :: Editor -> CtxMenu -> (Int, Int, Int, Int)
ctxMenuGeom ed cm =
  let (rows, cols) = edSize ed
      es = cxEntries cm
      labelW = maximum (1 : [ textCells l | CtxItem l _ _ <- es ])
      hintW  = maximum (0 : [ textCells k | CtxItem _ k _ <- es ])
      innerW = labelW + 2 + (if hintW > 0 then hintW + 2 else 0)
      -- (a breadcrumb list hangs below the bar, at most 'crumbDropRows' tall)
      cap = case cxDrop cm of
              Just _ -> min (crumbDropRows + 2) (max 3 (rows - cxRow cm - 2))
              Nothing -> rows
      h  = max 1 (min (length es + 2) (min cap rows))
      x0 = max 0 (min (cxCol cm) (cols - innerW - 2))
      below = cxRow cm + 1
      y0 | below + h <= rows  = below
         | cxRow cm - h >= 0  = cxRow cm - h
         | otherwise          = max 0 (rows - h)
  in (y0, x0, h, innerW)

-- | Clamp 'cxTop' so the highlighted item 'cxSel' is visible within the
-- context menu's current viewport height.
ctxMenuClampTop :: Editor -> CtxMenu -> CtxMenu
ctxMenuClampTop ed cm =
  let (_, _, h, _) = ctxMenuGeom ed cm
      vis    = max 1 (h - 2)
      n      = length (cxEntries cm)
      maxTop = max 0 (n - vis)
      sel    = cxSel cm
      top0   = max 0 (min maxTop (cxTop cm))
      top1
        | sel < top0        = sel
        | sel >= top0 + vis = sel - vis + 1
        | otherwise         = top0
  in cm { cxTop = max 0 (min maxTop top1) }

-- | The name a duplicate of a file gets on its @n@th attempt (1-based):
-- @notes.txt@ becomes @notes-copy.txt@, then @notes-copy2.txt@, and so on.
-- A dotfile (@.env@) has no extension to preserve.
duplicateName :: Int -> FilePath -> FilePath
duplicateName n path = takeDirectory path ++ "/" ++ copyName n KFile (takeFileName path)

-- | A background move or copy of files (plan 0050): its number, what it
-- does, how far it has got, and whether Esc has asked it to stop.
data FileOpRun = FileOpRun
  { forGen        :: !Int
  , forMode       :: !OpMode
  , forProgress   :: !Progress
  , forCancelling :: !Bool
  } deriving (Eq, Show)

-- | A single undo checkpoint.
data UndoState = UndoState
  { usBuffer :: !Buffer
  , usCursor :: !Pos
  , usAnchor :: !(Maybe Pos)
  , usReload :: !Bool
    -- ^ This step undoes (or, on the redo stack, redoes) an automatic reload
    --   from disk. A reloaded buffer shares nothing with the one it replaced,
    --   so each such step pins a whole copy of the file; 'autoReloaded' keeps
    --   at most one by cutting the history at the previous one.
  } deriving (Show)

-- | A saved, inactive document. The active document lives directly in the
-- 'Editor' fields; switching files swaps these in and out so that all of the
-- editing logic can keep operating on the active fields unchanged.
data Document = Document
  { docBuffer       :: !Buffer
  , docSavedBuffer  :: !Buffer          -- ^ Buffer as last saved/loaded (for the modified flag).
  , docCursor       :: !Pos
  , docSelAnchor    :: !(Maybe Pos)
  , docDesiredCol   :: !Int
  , docTop          :: !Int
  , docLeft         :: !Int
  , docPath         :: !(Maybe FilePath)
  , docModified     :: !Bool
  , docDiskMtime    :: !(Maybe DiskTime)  -- ^ On-disk mtime when last loaded/saved.
  , docDiskChanged  :: !Bool               -- ^ File on disk is newer than 'docDiskMtime'.
  , docLineEnding   :: !LineEnding
  , docSavedEol     :: !LineEnding         -- ^ Line ending as last loaded/saved (the modified flag tracks divergence).
  , docEncoding     :: !Encoding
  , docSavedEnc     :: !Encoding           -- ^ Encoding (BOM) as last loaded/saved.
  , docFinalNewline :: !Bool
  , docReadOnly     :: !Bool
  , docUndo         :: !(Seq UndoState)
  , docRedo         :: !(Seq UndoState)
  , docLastEdit     :: !EditKind
  , docOverwrite    :: !Bool
  , docDiscard      :: !Bool
  , docCsv          :: !(Maybe CsvView)
  , docCsvStash      :: !(Maybe CsvView)  -- ^ Table model kept while in plain-text view (preserves CSV undo).
  , docImage         :: !(Maybe ImageDoc) -- ^ Image-view model when this doc is an image.
  , docSvgStash      :: !(Maybe ImageDoc) -- ^ An SVG's picture-view model kept while its source is showing (see 'edSvgStash').
  , docPageView      :: !(Maybe PageView) -- ^ The PDF page view's state (see 'edPageView'); its scenes are dropped while inactive.
  , docPager         :: !(Maybe PagerDoc) -- ^ Paged read-only view when this doc is too big to load.
  , docDirView       :: !(Maybe DirView)  -- ^ The graphical folder view, when this doc is one (see 'edDirView').
  , docRtf           :: !(Maybe RtfDoc)   -- ^ Formatted read-only view when this doc is an RTF file being shown as a document.
  , docPdf           :: !(Maybe PdfDoc)   -- ^ Reading view when this doc is a PDF.
  , docDocx          :: !(Maybe DocxState) -- ^ A DOCX's page source (see 'edDocx'); its model may be parked away while inactive.
  , docSheets        :: !(Maybe Workbook) -- ^ Workbook when this doc is an @.xlsx@ (the sheets; the showing one lives in 'docCsv').
  , docHlCache       :: !(Maybe HlCache)  -- ^ Cached syntax-highlight states/runs (perf only; keyed by 'docDocSeq').
  , docDiags         :: ![Diag]           -- ^ Latest linter diagnostics for this doc (sorted by line,col; @[]@ until a lint pass posts).
  , docDocId         :: !Int              -- ^ Stable per-document id; names this document's journal while it is untitled ('Cmedit.Journal.journalFileName'). See 'edDocId'.
  , docDocSeq        :: !Int              -- ^ This document's own edit counter (see 'edDocSeq').
  , docJournalSeq    :: !Int              -- ^ The 'docDocSeq' value its on-disk journal holds (see 'edJournalSeq').
  } deriving (Show)

-- | A read-only image-view document: the decoded image, the current paint mode,
-- and a cache of the last rendered cell grid (keyed by size + mode) so we only
-- re-scale on resize or a mode toggle. This is a wholly separate view mode to
-- both plain-text and CSV — nothing here flows through the line buffer.
--
-- A JPEG may be decoded at a reduced scale ('idDen'): the decoded pixels
-- are then smaller than the picture in the file, but every piece of view
-- geometry ('idCrop', 'imageDims', 'viewFit', the wheel zoom, the drag crop,
-- 'imageFitCap', the overlay's 'Cmedit.Gfx.gfxFit') stays in the file's
-- full-resolution coordinates ('idFull'), and only the samplers translate,
-- through 'pictureSample'. A zoom that needs more source pixels than the
-- decode has asks the driver for a finer one ('imageRefineWant').
data ImageDoc = ImageDoc
  { idImage :: !Image                         -- ^ The frame currently displayed ('idFrames' !! 'idFrame').
  , idMode  :: !ImgMode
    -- ^ The cell picture's style: what shows wherever the cells are the
    -- picture (a terminal without pixel graphics, a menu or dialog over the
    -- pixels, or 'idPixels' off).
  , idPixels :: !Bool
    -- ^ Show the picture in pixels where the terminal can draw them (kitty
    -- or sixel; the default). Off, the cells are the picture even there:
    -- @a@ cycles pixels, ASCII, colour ('nextPicView'), so it always
    -- changes what is on screen. Per picture, like 'idMode'; page turns
    -- carry both ('inheritPicView').
  , idCrop  :: !(Maybe (Int, Int, Int, Int))  -- ^ Zoomed view rect in full-resolution source px (x,y,w,h); Nothing = whole image.
  , idDrag  :: !(Maybe (Int, Int, Int, Int))  -- ^ In-progress drag rect in text-area cells (aRow,aCol,curRow,curCol).
  , idFrames :: ![(Image, Int)]               -- ^ All frames with their delays (ms); a singleton for a static image.
  , idFrame  :: !Int                          -- ^ Index of the displayed frame in 'idFrames'.
    -- The cache key carries the cell pixel geometry ('cellPxKey') as well as
    -- size/mode/crop/frame: a font-size change alters the fitted shape even
    -- when the cell grid dimensions stay the same, and an animation step must
    -- re-scale the new frame. (A refined decode empties the cache outright.)
  , idCache :: !(Maybe (Int, Int, ImgMode, (Int, Int, Int, Int), (Int, Int), Int, Array (Int, Int) Cell))
  , idVec   :: !(Maybe VecDoc)
    -- ^ A vector picture (an SVG) instead of a decoded bitmap: 'idImage' and
    -- 'idFrames' then hold a 1×1 placeholder that nothing samples, the
    -- geometry runs in the picture's virtual pixels ('imageDims'), and every
    -- raster comes from the scene at exactly the size it is shown at (see
    -- "Cmedit.VecView"). Unlike a bitmap the document under it is a live,
    -- editable text buffer, so the "image means no buffer" checks ask
    -- 'bufferlessImage' instead of 'isJust'.
  , idFull  :: !(Int, Int)
    -- ^ The picture's size in the file. Equal to the decoded size except
    -- for a JPEG decoded at 1/'idDen'.
  , idDen   :: !Int
    -- ^ The decoded pixels are the file's at 1/den (1, 2, 4 or 8; only a JPEG
    -- is ever above 1). Moves only towards 1 while the document is showing
    -- ('imageRedecoded' never coarsens), and back to the opening scale when
    -- it goes inactive ('parkImage').
  , idBaseDen :: !Int
    -- ^ The scale it was opened at ('dcDen'), which is what parking returns
    -- to. Recorded, not recomputed: a stream opens finer than 'jpegOpenDen'
    -- would pick (it cannot be re-read), and recomputing would coarsen it
    -- for good on the first tab switch.
  , idStream :: !Bool
    -- ^ Read from a pipe or a device ('dcStream'): there is nothing to
    -- re-read, so no refinement is ever wanted ('imageRefineWant').
  , idEpoch :: !Int
    -- ^ This picture model's identity, from the session clock
    -- ('tickVecClock'): fresh on every open, re-open and Revert, so a
    -- re-decode begun for an earlier model can never install into this one.
  , idDenStuck :: !Bool
    -- ^ A re-decode failed (or found the file changed under it): stay at the
    -- current scale, with a status note, rather than asking again.
  , idRefines :: !Int
    -- ^ Re-decodes installed since the document last became active (at most
    -- 'maxImageRefines').
  , idAnno :: !AnnoDoc
    -- ^ Image edit mode's state for this picture: whether it is showing, the
    -- annotations, their redo stack and saved point, a drag or text entry in
    -- progress ("Cmedit.ImageEdit"). Per document, so it travels through
    -- 'captureDoc'/'restoreDoc' inside the 'ImageDoc'.
  } deriving (Show)

-- | A decoded bitmap as the loader hands it to the image view: its frames,
-- the picture's full size in the file, and the scale it was decoded at.
data Decoded = Decoded
  { dcFrames :: ![(Image, Int)]   -- ^ Frames + delays (ms); a singleton for a still. Never empty.
  , dcFull   :: !(Int, Int)       -- ^ The picture's size in the file.
  , dcDen    :: !Int              -- ^ Decoded at 1/den (only a JPEG is ever above 1).
  , dcMtime  :: !(Maybe DiskTime) -- ^ The file's mtime when it was read: the
                                  --   baseline that lets the freshness poll mark a
                                  --   changed picture and offer Revert, like a text file's.
  , dcStream :: !Bool             -- ^ Read from a pipe or a device, which cannot be read twice.
  }

-- | A decode at full size (every format but a large JPEG): the file's size
-- is the first frame's.
fullDecode :: [(Image, Int)] -> Decoded
fullDecode frames = Decoded frames dims 1 Nothing False
  where dims = case frames of
                 ((i, _) : _) -> (imgW i, imgH i)
                 []           -> (0, 0)

-- | Build the image-view model for a decoded frame sequence (never empty; the
-- first frame becomes the displayed one), under a fresh epoch from
-- 'tickVecClock'. Taking the epoch here is what stops an installer from
-- forgetting one.
mkImageDoc :: Int -> Decoded -> ImageDoc
mkImageDoc epoch dc = case dcFrames dc of
  frames@((img, _) : _) -> ImageDoc
    { idImage = img, idMode = HalfBlock, idPixels = True, idCrop = Nothing, idDrag = Nothing
    , idFrames = frames, idFrame = 0, idCache = Nothing, idVec = Nothing
    , idFull = dcFull dc, idDen = max 1 (dcDen dc), idBaseDen = max 1 (dcDen dc)
    , idStream = dcStream dc, idEpoch = epoch
    , idDenStuck = False, idRefines = 0, idAnno = emptyAnnoDoc
    }
  [] -> error "mkImageDoc: empty frame list"  -- decoders never produce this

-- | A picture view of a vector document, waiting for its first parse, with
-- a fresh epoch (see 'Cmedit.VecView.vdEpoch').
mkVectorDoc :: Int -> ImageDoc
mkVectorDoc epoch = (mkImageDoc epoch (fullDecode [(placeholderImage, 0)])) { idVec = Just (emptyVecDoc epoch) }

-- | Draw the next value of the session clock that stamps vector-picture
-- epochs and recency.
tickVecClock :: Editor -> (Int, Editor)
tickVecClock ed = (edVecClock ed, ed { edVecClock = edVecClock ed + 1 })

-- | The image view's source size: the bitmap's pixels, or a vector
-- picture's virtual grid ("Cmedit.VecView").
imageDims :: ImageDoc -> (Int, Int)
imageDims idoc = case idVec idoc of
  Just vd -> vecDims (vdSize vd)
  Nothing -> idFull idoc

-- | The current view rectangle in full-resolution source pixels (the whole
-- image when unzoomed).
imageCrop :: ImageDoc -> (Int, Int, Int, Int)
imageCrop idoc = case idCrop idoc of
  Just r  -> r
  Nothing -> let (w, h) = imageDims idoc in (0, 0, w, h)

-- | What to sample for a full-resolution crop: the decoded image and the
-- same rectangle in /its/ pixels. The only translation between the view's
-- geometry and a reduced JPEG decode, shared by every sampler (the cell
-- picture, 'Cmedit.Render.drawImage', the driver's pixel placement). At
-- 1/den, decoded pixel @i@ covers source pixels @[i·den, (i+1)·den)@, so
-- each edge maps by the scale to the nearest decoded pixel boundary, not
-- proportionally to the sizes (those differ by the partial last pixel, and
-- proportional mapping drifts by up to a pixel towards the far edge). An
-- edge at or past the picture's own maps to the decode's: the last decoded
-- pixel is partial (libjpeg's scaled output covers the whole picture), but
-- it is the picture's edge. The result keeps at least one pixel each way.
pictureSample :: ImageDoc -> (Int, Int, Int, Int) -> (Image, (Int, Int, Int, Int))
pictureSample idoc crop@(x, y, w, h)
  | (dw, dh) == (fw, fh) = (img, crop)
  | otherwise =
      let x0 = clampTo (dw - 1) (edge x fw dw)
          y0 = clampTo (dh - 1) (edge y fh dh)
          x1 = clampTo dw (edge (x + w) fw dw)
          y1 = clampTo dh (edge (y + h) fh dh)
      in (img, (x0, y0, max 1 (x1 - x0), max 1 (y1 - y0)))
  where
    img = idImage idoc
    dw = imgW img; dh = imgH img
    (fw0, fh0) = idFull idoc
    fw = max 1 fw0; fh = max 1 fh0
    den = max 1 (idDen idoc)
    edge v full dec
      | v >= full = dec
      | otherwise = min dec ((2 * v + den) `quot` (2 * den))
    clampTo hi v = max 0 (min hi v)

-- | The cell picture of a bitmap: fitted in full-resolution coordinates
-- (so the native-size cap and the centring are the file's, whatever scale
-- it was decoded at), sampled from the decoded pixels ('pictureSample').
renderPicture :: Editor -> ImageDoc -> Int -> Int -> Array (Int, Int) Cell
renderPicture ed idoc cols rows =
  let crop@(_, _, cw, ch) = imageCrop idoc
      placed@(ow, oh, _, _) = viewFit (cellAspect ed) (imageFitCap ed idoc) cols rows (max 1 cw) (max 1 ch)
      (img, dcrop) = pictureSample idoc crop
      ad = idAnno idoc
      annos = toList (displayItems ad)
  in if isNothing (idVec idoc) && not (null annos)
       -- Annotations ride on the cell picture too (it is what shows under a
       -- menu or a dialog on a pixel terminal): the crop is scaled to the
       -- sub-pixel box, the annotations painted over it at that size.
       then let base = scaleRGBA img dcrop ow oh
                (tiles, _) = renderLayers (cropView crop ow oh) ow oh
                               (annosCmds (fontOf (edAnnoFont ed)) annos)
                comp = compositeBS ow oh base tiles
                pic = Image ow oh (imgFmt img) (UA.listArray (0, ow * oh * 4 - 1) (BS.unpack comp))
            in renderImagePlaced (idMode idoc) cols rows placed (0, 0, ow, oh) pic
       else renderImagePlaced (idMode idoc) cols rows placed dcrop img

------------------------------------------------------------------------------
-- Reduced-scale JPEG decoding: the opening scale and the refinement.

-- | The scale a JPEG of this full size opens at: the coarsest whose output
-- still has at least 'maxGfxPixels' pixels, the most a pixel placement ever
-- sends (so the whole-picture view, on any terminal, needs nothing finer),
-- and never finer than the size limits allow ('jpegFitScale'). A function of
-- the file alone, deliberately: the terminal's capability and cell-size
-- replies arrive after the first frame and must not change what was decoded.
-- The half-block picture needs far less (two sub-pixels per cell: a
-- 300x100 terminal is 60 000 pixels), and sixel the same as kitty (both are
-- fitted by 'gfxFit' under the same cap), so one rule covers all three.
jpegOpenDen :: (Int, Int) -> Int
jpegOpenDen full@(w, h) = max (jpegFitScale full) coarse
  where
    coarse = last (1 : [ d | d <- [2, 4, 8], scaledDim w d * scaledDim h d >= maxGfxPixels ])
    scaledDim n d = (n + d - 1) `quot` d

-- | Re-decodes a document may install per visit (it goes back to its opening
-- scale when it goes inactive, and the count with it).
maxImageRefines :: Int
maxImageRefines = 2

-- | The coarsest scale the current view of a bitmap can be drawn from
-- without enlarging it: the largest denominator whose decode still has, in
-- the displayed crop, the pixels the view shows (within 1/16, so a cell
-- rounding is never worth a decode). On a terminal that draws pixels the
-- view's size is the placement payload 'gfxFit' wants, whether or not a
-- menu or dialog covers it this frame (closing a menu must not restart a
-- decode); elsewhere it is the half-block picture's sub-pixel box.
imageNeedDen :: Editor -> ImageDoc -> Int
imageNeedDen ed idoc =
  let lo = computeLayout ed
      cols = loTextWidth lo; rows = loTextHeight lo
      (_, _, cw, ch) = imageCrop idoc
      (wantW, wantH)
        | edGfxCaps ed =
            let px = cellPxKey ed
                cellPx = if px == (0, 0) then (8, 16) else px
                allowUp = isJust (idCrop idoc) || px == (0, 0)
                (_, _, _, _, pw, ph) = gfxFit cellPx (loTextTop lo, loTextLeft lo, cols, rows) (cw, ch) allowUp
            in (pw, ph)
        | otherwise =
            let (ow, oh, _, _) = viewFit (cellAspect ed) (imageFitCap ed idoc) cols rows (max 1 cw) (max 1 ch)
            in (ow, oh)
      enough d = cw * 16 >= wantW * d * 15 && ch * 16 >= wantH * d * 15
      minD = jpegFitScale (idFull idoc)
  in case filter enough (filter (>= minD) [1, 2, 4, 8]) of
       [] -> minD
       ds -> last ds

-- | A finer decode the active image view wants: the file, the picture model
-- it is for, the scale, and the full size the file must still have.
data ImgWant = ImgWant
  { iwPath  :: !FilePath
  , iwEpoch :: !Int
  , iwDen   :: !Int
  , iwFull  :: !(Int, Int)
  , iwMtime :: !(Maybe DiskTime)
    -- ^ The file's mtime when the picture was opened ('edDiskMtime'): the
    -- job refuses a file that has changed since, even at the same size.
  } deriving (Eq, Show)

-- | The re-decode the active bitmap needs, if any: only a reduced JPEG
-- ('idDen' > 1) that is showing, was read from a file that can be read again
-- (never a stream, 'idStream'), is not stuck, is under its refinement cap,
-- and whose view needs a finer scale than it has. Never a coarser one. The
-- driver ('App.imageUpkeep') starts the job when this names something not
-- already in flight and cancels it when this stops naming it.
imageRefineWant :: Editor -> Maybe ImgWant
imageRefineWant ed = case (edImage ed, edPath ed) of
  (Just idoc, Just path)
    | isNothing (idVec idoc), idDen idoc > 1, not (idStream idoc), not (idDenStuck idoc)
    , pinned || idRefines idoc < maxImageRefines, isNothing (edLoading ed)
      -- Not while a write or a crop holds input: what it writes or cuts,
      -- and the scale it reports, are the base's as it began (a request
      -- in flight is cancelled, and asked for again afterwards).
    , isNothing (edImageBusy ed)
      -- Once this session has written the document's file it no longer holds
      -- the pixels the annotations are drawn over, and once it has cropped
      -- the picture the base is its own: never re-read it.
    , not (annoBaseFixed ad)
    , let need = if pinned then jpegFitScale (idFull idoc) else imageNeedDen ed idoc
    , need < idDen idoc
    -> Just (ImgWant path (idEpoch idoc) need (idFull idoc) (edDiskMtime ed))
  _ -> Nothing
  where
    ad = maybe emptyAnnoDoc idAnno (edImage ed)
    -- A picture being edited wants its finest decode: that is what a
    -- save writes (and a picture saved over its own file must be whole).
    pinned = annoPinned ad

-- | The status bar's note on a reduced picture, while the view is showing
-- fewer pixels than it could (a re-decode is on its way, or could not be
-- made): @"(1/4 scale)"@. Empty otherwise, which is almost always.
imageScaleNote :: Editor -> ImageDoc -> String
imageScaleNote ed idoc
  | isNothing (idVec idoc), idDen idoc > 1, imageNeedDen ed idoc < idDen idoc =
      "  (1/" ++ show (idDen idoc) ++ " scale)"
  | otherwise = ""

-- | An image view with no buffer under it (a decoded bitmap). A vector
-- picture is the opposite: its buffer is the document.
bufferlessImage :: Maybe ImageDoc -> Bool
bufferlessImage = maybe False (isNothing . idVec)

-- | The active document's SVG picture, when its picture view is showing.
-- (SVG-specific: the "edits the buffer under it" guards. The picture
-- machinery itself asks 'activePicVec', which also covers a PDF page.)
activeVec :: Editor -> Maybe VecDoc
activeVec ed = edImage ed >>= idVec

-- | The PDF page view's state, per document (see 'PageView').
--
-- __The page view is a mode of the PDF view, not an image document.__ The
-- document stays 'edPdf' (its pages, Go To page, its disabled actions, its
-- place in the zipper); the page view adds a vector picture of /one page/
-- ('pvPic', an ordinary vector 'ImageDoc' whose 'vdSeq' is the page it holds)
-- and borrows the whole picture machinery through 'activePicture'/
-- 'modPicture': fit, zoom crops, drag-to-zoom, the cell raster, the overlay.
data PageView = PageView
  { pvOn          :: !Bool    -- ^ The page view is showing (False: the reflow view).
  , pvManual      :: !Bool    -- ^ The user chose the mode (Alt+T); @pdf-view = auto@ never overrides it.
  , pvAutoPending :: !Bool    -- ^ Auto chose reflow for want of pixel caps; switch once, if they arrive.
  , pvPage        :: !Int     -- ^ Current page, 1-based.
  , pvPages       :: !Int     -- ^ Page dictionaries in the file.
  , pvEpoch       :: !Int     -- ^ Identity of this opening of the file (see 'Cmedit.VecView.vdEpoch').
  , pvPic         :: !ImageDoc -- ^ The current page's picture.
  , pvScenes      :: ![(Int, PageScene)]
    -- ^ Other pages' scenes: prefetched, or recently shown. Held to the
    -- current page ±1 within a cost budget ('Cmedit.VecView.keepScenes').
  , pvFailed      :: ![(Int, String)]
    -- ^ Pages whose render failed in this opening, with the reason: never
    -- prefetched again, and shown as the error when turned to.
  , pvNoFit       :: ![Int]
    -- ^ Neighbours prefetched for the current page that the cache could not
    -- keep within its budget: not prefetched again until the page changes
    -- (without this, two heavy neighbours evict each other forever).
  , pvLeftAt      :: !(Maybe Int)
    -- ^ The reflow window's top line as the page view left it. Re-entering
    -- with the window still there returns to 'pvPage' exactly; the reflow
    -- window cannot always show the page's start (a short document clamps
    -- the scroll), so deriving the page from it again would lose the page.
  , pvFit         :: !PageFit
    -- ^ The layout: one page fitted in the window ('pvPic', turned page by
    -- page), or the continuous fit-width column ("Cmedit.PageStrip").
  , pvDrag        :: !PageDrag  -- ^ What a drag does: zoom into the box, or select the text in it.
  , pvAnchor      :: !Int
    -- ^ Fit width: the page at the view's top edge. 'pvPage' is then the
    -- page the view is /on/ (the most visible one), kept in step with it.
  , pvOff         :: !Double
    -- ^ Fit width: how far below the top of 'pvAnchor' the view's top edge
    -- is, in units of that page's width (so a resize or a zoom keeps the
    -- reading position, not the pixel count). Past the page's height it is
    -- in the gap after it.
  , pvZoom        :: !Double   -- ^ Fit width: the column's width over the view's (1 = fit width).
  , pvPanX        :: !Double
    -- ^ Fit width, zoomed wider than the view: the view's left edge in the
    -- column, as a fraction of the column's width.
  , pvTiles       :: !(M.Map TileKey TileBits)
    -- ^ Fit width: rendered bands of the pages near the view (device pixels
    -- on a pixel terminal, sub-pixels for the cell picture), made once on
    -- jobs and composited per frame. Held to the view's neighbourhood.
  , pvTileFailed  :: ![TileKey]  -- ^ Bands whose raster failed: not asked for again.
  , pvGlyphs      :: !(IM.IntMap [PageGlyph])
    -- ^ Positioned characters of the pages parsed in this opening (they
    -- arrive with the page's scene), for the select tool. Small; held for
    -- the pages near the current one.
  , pvBox         :: !(Maybe (Int, Int, Int, Int))
    -- ^ A drag in progress over the page view, in text-area cells (anchor
    -- row and column, current row and column). Drawn as a rubber band; what
    -- it does on release depends on 'pvDrag'.
  , pvSel         :: !(Maybe PageBoxSel)  -- ^ The text the select tool took.
  , pvPagesKnown  :: !Bool
    -- ^ 'pvPages' is the document's page count. Always for a PDF; for a DOCX
    -- only once its pagination has finished ('dxDone'): until then it is the
    -- paginated prefix, and the status line says @Page 3/37…@.
  , pvGoal        :: !(Maybe PageGoal)
    -- ^ Where the view is going once pagination gets there: a jump from the
    -- reflow view to a paragraph not paginated yet, or Ctrl+G / End past the
    -- known pages. Resolved as checkpoints arrive; any manual move drops it.
  } deriving (Show)

-- | A destination the page view cannot reach yet (see 'pvGoal').
data PageGoal
  = GoalPar !Int    -- ^ The page holding this canonical @\<w:p\>@ ordinal.
  | GoalPage !Int   -- ^ This page (clamped to the count once it is known).
  deriving (Eq, Show)

-- | A DOCX document's graphical page source (plan 0043 §6.1): what the page
-- view needs beside the reflow view ('edRtf') of the same file.
--
-- __The layout environment is not here.__ It holds fonts, which are records
-- of closures, and the editor state derives 'Show'; it lives in the driver,
-- keyed by (path, 'pvEpoch'), and is evicted together with 'dxModel'.
--
-- The model is parked away (set to 'Nothing') for documents not shown
-- recently ('trimDocxModels'), but the checkpoints stay: returning re-parses
-- the file (checking its mtime) and carries on from the last checkpoint.
data DocxState = DocxState
  { dxPath         :: !FilePath
  , dxMtime        :: !(Maybe DiskTime)  -- ^ The file's mtime when the document view was read; every job checks it.
  , dxModel        :: !(Maybe DM.DocModel)  -- ^ The resolved model, once the layout job has parsed it.
  , dxPages        :: !(Seq DL.PageStart)
    -- ^ The pagination checkpoints: element @k@ is where page @k+1@ starts.
    -- Appended (strictly) by 'docxPaged', each only when it advances on the
    -- one before it.
  , dxDone         :: !Bool            -- ^ The last checkpoint's page is the last page.
  , dxStaleRetries :: !Int
    -- ^ Automatic re-paginations after a page job found the checkpoints out
    -- of step with the layout (at most one per opening and font set).
  , dxParMap       :: !(IM.IntMap Int)  -- ^ Reflow paragraph index → canonical @\<w:p\>@ ordinal (Alt+T place-keeping).
  , dxNotes        :: ![String]         -- ^ The parser's notes, for the status line.
  , dxError        :: !(Maybe String)   -- ^ Why there are no pages (the file changed on disk, the parse failed).
  , dxSectSizes    :: !(Seq (Double, Double))
    -- ^ Each section's page size in points. Kept when the model is parked,
    -- so the fit-width column has every known page's true size meanwhile.
  , dxFontless     :: !Bool
    -- ^ The checkpoints (and the model's environment) were made before
    -- font discovery finished: redone when the fonts arrive.
  , dxTotals       :: !Bool
    -- ^ The document has @NUMPAGES@ or @SECTIONPAGES@ fields: pages painted
    -- before pagination finished show \"…\" there and are repainted then.
  , dxUsed         :: !Int              -- ^ When it was last the active document (the vector clock), for parking.
  , dxFaceBytes    :: !Int              -- ^ Font program bytes its driver-side layout environment pins.
  , dxScript       :: !(Maybe String)
    -- ^ A right-to-left or complex-shaping script the text uses
    -- ('complexScript'), which the page view cannot lay out: @docx-view =
    -- auto@ then opens the reflow view (plan 0043 review #4 B3).
  } deriving (Show)

-- | A fresh page source for a DOCX just opened.
newDocxState :: FilePath -> Maybe DiskTime -> IM.IntMap Int -> Maybe String -> DocxState
newDocxState path mt pm cx = DocxState
  { dxPath = path, dxMtime = mt, dxModel = Nothing, dxPages = Seq.empty, dxDone = False
  , dxStaleRetries = 0, dxParMap = pm, dxNotes = [], dxError = Nothing
  , dxSectSizes = Seq.empty, dxFontless = False, dxTotals = False, dxUsed = 0, dxFaceBytes = 0
  , dxScript = cx }

-- | The first script in a reflowed document that the page view cannot lay
-- out (right to left, or needing complex shaping: there is no bidi
-- reordering and no shaping engine), by name. One pass over the text, with
-- a quick test per run that skips everything below U+0590.
complexScript :: Seq Rtf.RtfPar -> Maybe String
complexScript = go . concatMap Rtf.rpRuns . toList
  where
    go [] = Nothing
    go (r : rs) = case T.find (\c -> c >= '\x0590' && isJust (charScript c)) (Rtf.rrText r) of
      Just c -> charScript c
      Nothing -> go rs

-- | The script of a character, when it is one the page view cannot draw
-- properly; 'Nothing' for everything it can.
charScript :: Char -> Maybe String
charScript c
  | o < 0x0590 = Nothing
  | o <= 0x05FF || (o >= 0xFB1D && o <= 0xFB4F) = Just "Hebrew"
  | o <= 0x06FF || (o >= 0x0750 && o <= 0x077F) || (o >= 0x0870 && o <= 0x08FF)
    || (o >= 0xFB50 && o <= 0xFDFF) || (o >= 0xFE70 && o <= 0xFEFF) = Just "Arabic"
  | o <= 0x074F = Just "Syriac"
  | o >= 0x0780 && o <= 0x07BF = Just "Thaana"
  | o >= 0x07C0 && o <= 0x07FF = Just "N'Ko"
  | o >= 0x0800 && o <= 0x086F = Just "right-to-left text"
  | o >= 0x0900 && o <= 0x0DFF = Just (indic o)
  | o >= 0x0E00 && o <= 0x0E7F = Just "Thai"
  | o >= 0x0E80 && o <= 0x0EFF = Just "Lao"
  | o >= 0x0F00 && o <= 0x0FFF = Just "Tibetan"
  | o >= 0x1000 && o <= 0x109F = Just "Myanmar"
  | o >= 0x1780 && o <= 0x17FF = Just "Khmer"
  | o >= 0x1800 && o <= 0x18AF = Just "Mongolian"
  | o >= 0x1900 && o <= 0x1AAF = Just "complex-script text"     -- Limbu, Tai Le, New Tai Lue, Buginese, Tai Tham
  | o >= 0x1B00 && o <= 0x1C4F = Just "complex-script text"     -- Balinese, Sundanese, Batak, Lepcha
  | o >= 0xA800 && o <= 0xA8FF = Just "complex-script text"     -- Syloti Nagri, Phags-pa, Saurashtra, Devanagari Ext.
  | o >= 0xA980 && o <= 0xAAFF = Just "complex-script text"     -- Javanese, Myanmar Ext., Cham, Tai Viet
  | o >= 0xABC0 && o <= 0xABFF = Just "complex-script text"     -- Meetei Mayek
  | o >= 0x10800 && o <= 0x10FFF = Just "right-to-left text"
  | o >= 0x11000 && o <= 0x11FFF = Just "complex-script text"   -- Brahmi and the historic Indic scripts
  | o >= 0x1E800 && o <= 0x1EFFF = Just "right-to-left text"    -- Adlam, Mende Kikakui, Arabic math
  | otherwise = Nothing
  where
    o = fromEnum c
    indic k
      | k < 0x0980 = "Devanagari"
      | k < 0x0A00 = "Bengali"
      | k < 0x0A80 = "Gurmukhi"
      | k < 0x0B00 = "Gujarati"
      | k < 0x0B80 = "Oriya"
      | k < 0x0C00 = "Tamil"
      | k < 0x0C80 = "Telugu"
      | k < 0x0D00 = "Kannada"
      | k < 0x0D80 = "Malayalam"
      | otherwise = "Sinhala"

-- | A page size in points for page @n@ of a DOCX: its checkpoint's section
-- (the last known checkpoint's past the paginated prefix); US Letter until
-- the model has been read.
docxPageSize :: DocxState -> Int -> (Double, Double)
docxPageSize dx n =
  let k = Seq.length (dxPages dx)
      cp = Seq.lookup (max 0 (min (k - 1) (n - 1))) (dxPages dx)
      sizes = dxSectSizes dx
      sect = maybe 0 DL.psSect cp
  in case Seq.lookup (max 0 (min (Seq.length sizes - 1) sect)) sizes of
       Just wh -> wh
       Nothing -> (612, 792)

-- | Each section's page size in points.
docxSectSizes :: DM.DocModel -> Seq (Double, Double)
docxSectSizes dm =
  -- built strictly: a lazy 'fmap' would hold every 'DM.Section' (and so the
  -- model's section records) for as long as a parked document keeps these
  foldl' (\acc sec -> let sp = DM.secProps sec
                          !w = max 1 (DM.twip64ToPt (DM.spPageW sp))
                          !h = max 1 (DM.twip64ToPt (DM.spPageH sp))
                      in acc |> (w, h))
         Seq.empty (DM.dmSections dm)

-- | The source of a page view's pages.
data PageSrc = SrcPdf !PdfDoc | SrcDocx !DocxState

-- | The active document's page source, when it has one.
pageSrc :: Editor -> Maybe PageSrc
pageSrc ed = case (edPdf ed, edDocx ed) of
  (Just pd, _) -> Just (SrcPdf pd)
  (_, Just dx) -> Just (SrcDocx dx)
  _ -> Nothing

-- | A page's displayed size in points, from whichever source has it.
pageSrcSize :: PageSrc -> Int -> (Double, Double)
pageSrcSize (SrcPdf pd) = pdfPageSize pd
pageSrcSize (SrcDocx dx) = docxPageSize dx

-- | The name the status line gives the page source.
pageSrcLabel :: Editor -> String
pageSrcLabel ed = if isJust (edDocx ed) then "DOCX" else "PDF"

-- | Can page @k@ of the active page source be drawn now? Always for a PDF; a
-- DOCX needs its model and the page's checkpoint, and no error.
pageSrcReady :: Editor -> Int -> Bool
pageSrcReady ed k = case edDocx ed of
  Nothing -> True
  Just dx -> isJust (dxModel dx) && isNothing (dxError dx) && k >= 1 && k <= Seq.length (dxPages dx)

-- | A box selection in the page view: per page, the rectangle the user drew
-- (page points), the characters inside it, their text, and one highlight
-- rectangle per line. Stored in page coordinates, so it survives scrolling,
-- zooming and a change of layout.
data PageBoxSel = PageBoxSel
  { bsBoxes :: ![(Int, Rect)]
  , bsRects :: ![(Int, Rect)]
  , bsText  :: !Text
  } deriving (Show)

-- | A page's displayed size in points: its crop box, with @/Rotate@ applied.
-- Cheap (a dictionary lookup), so a page's picture has its true aspect from
-- the first frame, before its scene exists.
pdfPageSize :: PdfDoc -> Int -> (Double, Double)
pdfPageSize pd n = case Pdf.pdfPageSource pd n of
  Nothing -> (612, 792)
  Just (f, d) ->
    let Rect x0 y0 x1 y1 = PO.pageCropBox f d
        w = max 1 (x1 - x0); h = max 1 (y1 - y0)
    in if PO.pageRotation f d `elem` [90, 270] then (h, w) else (w, h)

-- | The cell's pixel size in effect (8×16 when the terminal never said).
stripCellPx :: Editor -> (Int, Int)
stripCellPx ed = case edCellPx ed of
  Just (w, h) | w > 0, h > 0 -> (w, h)
  _ -> (8, 16)

-- | Does the fit-width layout draw in device pixels (the terminal shows
-- pixels), or in half-block sub-pixels?
stripPixel :: Editor -> Bool
stripPixel = edGfxCaps

-- | The layout's geometry for the active document.
stripGeomOf :: Editor -> PageSrc -> PageView -> StripGeom
stripGeomOf ed src pv =
  let lo = computeLayout ed
      tw = max 0 (loTextWidth lo); th = max 0 (loTextHeight lo)
      (cw, ch) = stripCellPx ed
      pixel = stripPixel ed
  in StripGeom
       { sgViewW = if pixel then tw * cw else tw
       , sgViewH = if pixel then th * ch else 2 * th
       , sgAspect = if pixel then 1 else cellAspect ed
       , sgGap = if pixel then ch else 2
       , sgZoom = pvZoom pv
       , sgPages = pvPages pv
       , sgSize = pageSrcSize src }

-- | The geometry, the anchor in its pixels and the horizontal pan, when the
-- fit-width layout is showing.
stripState :: Editor -> Maybe (PageSrc, PageView, StripGeom, St.Anchor, Int)
stripState ed = case (pageSrc ed, edPageView ed) of
  (Just src, Just pv) | pageStripOn ed ->
    let g = stripGeomOf ed src pv
        a = (pvAnchor pv, St.offToPx g (pvAnchor pv) (pvOff pv))
        pan = round (pvPanX pv * fromIntegral (St.colWidth g))
    in Just (src, pv, g, a, pan)
  _ -> Nothing

-- | The scene id the bands of page @k@ would be drawn from (-1: none yet).
stripSceneOf :: PageView -> Int -> Int
stripSceneOf pv k = maybe (-1) psSceneId (lookup k (pvScenes pv))

-- Every band the pieces overlapping rows @[lo, hi)@ need (pages with a
-- scene only), in order.
stripTileKeys :: Editor -> PageView -> StripGeom -> St.Anchor -> Int -> Int -> Int -> [TileKey]
stripTileKeys ed pv g a pan lo hi =
  [ k | pc <- St.piecesIn g a lo hi, stripSceneOf pv (pcPage pc) >= 0
      , k <- St.tilesFor g pan (not (stripPixel ed)) (stripSceneOf pv) pc lo hi ]

-- | Are all the bands on screen drawn? (False while any is still coming.)
stripScreenReady :: Editor -> Bool
stripScreenReady ed = case stripState ed of
  Nothing -> True
  Just (_, pv, g, a, pan) ->
    all (\pc -> stripSceneOf pv (pcPage pc) >= 0 || isJust (lookup (pcPage pc) (pvFailed pv))) (St.visiblePieces g a)
      && all (\k -> M.member k (pvTiles pv) || k `elem` pvTileFailed pv) (stripTileKeys ed pv g a pan 0 (sgViewH g))

-- | Is the active document's page view in the continuous fit-width layout?
pageStripOn :: Editor -> Bool
pageStripOn ed = pageViewOn ed && maybe False ((== PageFitWidth) . pvFit) (edPageView ed)

-- | A cached page scene.
data PageScene = PageScene
  { psSceneId :: !Int
  , psScene   :: !Scene
  , psNotes   :: ![String]
  , psFontless :: !Bool
  , psSize    :: !SceneSize   -- ^ Measured by the job ('Cmedit.VecView.measureScene'), never on this thread.
  } deriving (Show)

-- | Is the active document's page view showing?
--
-- The invariant: 'edPageView' is 'Just' iff the active document has a
-- graphical page source ('edPdf' or 'edDocx'), so this is just 'pvOn'.
pageViewOn :: Editor -> Bool
pageViewOn ed = maybe False pvOn (edPageView ed)

-- | Is the active document a DOCX whose page view is showing?
docxPageOn :: Editor -> Bool
docxPageOn ed = isJust (edDocx ed) && pageViewOn ed

-- | The picture the image-view machinery works on: an image document's, or
-- the PDF page view's current page. Not the fit-width layout's: that shows
-- several pages at once and has machinery of its own ("Cmedit.PageStrip"),
-- so every single-picture path (the fit, zoom crops, the cell raster, the
-- overlay) is simply off while it shows.
activePicture :: Editor -> Maybe ImageDoc
activePicture ed = case edImage ed of
  Just i -> Just i
  Nothing | pageViewOn ed, not (pageStripOn ed) -> fmap pvPic (edPageView ed)
          | otherwise -> Nothing

-- | Update the picture 'activePicture' returns (no-op without one).
modPicture :: (ImageDoc -> ImageDoc) -> Editor -> Editor
modPicture f ed = case edImage ed of
  Just i -> ed { edImage = Just (f i) }
  Nothing | pageViewOn ed, not (pageStripOn ed), Just pv <- edPageView ed -> ed { edPageView = Just pv { pvPic = f (pvPic pv) } }
          | otherwise -> ed

-- | The vector side of 'activePicture'.
activePicVec :: Editor -> Maybe VecDoc
activePicVec ed = activePicture ed >>= idVec

-- | Is this an SVG (by extension)? The extension says a file is a
-- candidate; 'Cmedit.Svg.sniffSvgText' on its content decides whether the
-- picture view is entered (so an XML file that merely mentions @<svg@ is
-- never shown as a picture, and a broken .svg falls back to its source).
isSvgPath :: FilePath -> Bool
isSvgPath p = map toLower (takeExtension p) `elem` [".svg", ".svgz"]

isSvgFile :: Editor -> Bool
isSvgFile ed = maybe False isSvgPath (edPath ed)

data ToolsDrag
  = MoveTools !(Int,Int) !(Int,Int) -- Grab offset and original position.
  | PickToolColour !TbItem !AnnoPrefs -- Field or hue strip and pre-drag preferences.
  deriving (Eq,Show)

data Editor = Editor
  { edBuffer        :: !Buffer
  , edSavedBuffer   :: !Buffer          -- ^ Buffer content as last saved/loaded; the modified flag tracks divergence from it.
  , edCursor        :: !Pos
  , edSelAnchor     :: !(Maybe Pos)
  , edDesiredCol    :: !Int
  , edTop           :: !Int
  , edLeft          :: !Int
  , edPath          :: !(Maybe FilePath)
  , edModified      :: !Bool
  , edDiskMtime     :: !(Maybe DiskTime)  -- ^ On-disk mtime when the active file was last loaded/saved.
  , edDiskChanged   :: !Bool               -- ^ Active file on disk is newer than 'edDiskMtime' (refreshed when a menu opens).
  , edLineEnding    :: !LineEnding
  , edSavedEol      :: !LineEnding         -- ^ Line ending as last loaded/saved; a switched EOL keeps the file "modified" even if the text matches.
  , edEncoding      :: !Encoding
  , edSavedEnc      :: !Encoding           -- ^ Encoding (BOM) as last loaded/saved.
  , edFinalNewline  :: !Bool
  , edReadOnly      :: !Bool
  , edUndo          :: !(Seq UndoState)
  , edRedo          :: !(Seq UndoState)
  , edLastEdit      :: !EditKind
  , edSize          :: !(Int, Int)         -- (rows, cols)
  , edStatus        :: !Text
  , edFocus         :: !Focus
  , edMenu          :: !MenuState
  , edDialog        :: !(Maybe Dialog)
  , edChoiceDrop    :: !(Maybe Int) -- highlighted value in the open Settings list
  , edConfig        :: !Config
  , edClipboard     :: !Text               -- internal mirror / paste fallback
  , edSearchTerm    :: !Text
  , edReplaceTerm   :: !Text
  , edSearchCase    :: !Bool
  , edSearchWord    :: !Bool
  , edQuit          :: !Bool
  , edSaving        :: !(Maybe (Int, Int)) -- ^ Single in-flight Save All, completed / total.
  , edQuitting      :: !Bool   -- ^ A multi-file quit-save sequence is in progress.
  , edDiscard       :: !Bool   -- ^ Active file marked "don't save" during quit.
  , edPendingClose  :: !Bool
  , edWordWrap      :: !Bool
  , edShowLineNumbers :: !Bool
  , edShowWhitespace  :: !Bool
  , edFreezeHeader  :: !Bool   -- ^ Keep the first table row pinned while scrolling (CSV view).
  , edShowMenu      :: !Bool
  , edShowStatus    :: !Bool
  , edShowHints     :: !Bool
  , edMouseSelecting :: !Bool
  , edOverwrite     :: !Bool
  , edBefore        :: ![Document]    -- ^ Open files before the active one.
  , edAfter         :: ![Document]    -- ^ Open files after the active one.
  , edBrowser       :: !(Maybe Browser) -- ^ The Open-file tree browser, when active.
  , edBrowserPick   :: !Bool            -- ^ The modal browser is choosing a folder (not a file).
  , edExplorer      :: !(Maybe Browser) -- ^ The workspace file-explorer panel tree, when a folder is open.
  , edExpWidth      :: !Int             -- ^ Desired expanded width (cells) of the explorer panel.
  , edExpCollapsed  :: !Bool            -- ^ The panel is collapsed to a single-column strip.
  , edSidebarDrag   :: !Bool            -- ^ A panel-width drag (on the divider) is in progress.
  , edScrollDrag    :: !Bool            -- ^ A vertical scrollbar-thumb drag is in progress (swallows mouse until release).
  , edPanDrag       :: !(Maybe (Int, Int))
    -- ^ A pan drag over a picture is in progress (Ctrl+drag or the middle
    -- button over a zoomed picture or the PDF fit-width column): the cell
    -- the pointer was last at. Swallows the mouse until release.
  , edHScrollDrag   :: !Bool            -- ^ A horizontal scrollbar-thumb drag is in progress (swallows mouse until release).
  , edCsvColDrag    :: !(Maybe Int)     -- ^ A CSV column-width drag (on a header border) is in progress: the column being resized.
  , edCsvRowDrag    :: !(Maybe Int)     -- ^ A CSV row-height drag (on a tall row's gutter @+@) is in progress: the row being resized.
  , edLoading       :: !(Maybe (String, Int)) -- ^ A file is loading in the background: (display name, spinner frame).
  , edAboutTick     :: !Int             -- ^ Frame counter of the About-box animation (reset when the dialog opens).
  , edSearch        :: !(Maybe SearchState) -- ^ Workspace-wide find/replace panel state (global, not per-document).
  , edSearchMode    :: !Bool                 -- ^ The search view occupies the main content area (drawn instead of the document); stays set while a menu/dialog overlays it.
  , edSaveAsTarget  :: !(Maybe FilePath)
    -- ^ The path an open 'DKConfirmOverwrite' prompt is asking about: Save As
    -- named a file that already exists, and the save waits on the answer.
  , edDeleteTargets :: ![FilePath]
    -- ^ Exact target path(s) snapshotted when 'DKConfirmDelete' opened, so
    -- confirmation deletes only what the dialog named (cleared on close/cancel).
  , edPendingJump   :: !(Maybe (FilePath, Int, Int, Int)) -- ^ After opening a search result: (path, line, col, len) to move the cursor to once loaded.
  , edPendingOrdinal :: !Int -- ^ Earlier matches in the same source unit.
  , edPendingDoc    :: !(Maybe (FilePath, Int, Text))
    -- ^ After opening a workspace-search result that was found /inside a
    -- document/: @(path, unit, term)@ to land on once loaded. Separate from
    -- 'edPendingJump' because it addresses a reading view rather than a
    -- buffer — a page\/chapter\/paragraph\/sheet plus the term to re-find
    -- there, since these views have no stable line numbers to store.
  , edDefPick       :: !(Maybe DefPick) -- ^ The go-to-definition picker dialog, when open.
  , edDefGen        :: !Int             -- ^ Monotonic id of the newest definition scan (stale results are dropped).
  , edWindowTrail   :: !(Seq (Maybe FilePath, Int)) -- recent window identities, no buffers
  , edPickerOrigin  :: !Focus
  , edQuickOpen     :: !(Maybe QuickOpen) -- ^ The Ctrl+P go-to-file picker, when open.
  , edQuickGen      :: !Int             -- ^ Monotonic id of the newest quick-open walk.
  , edReading       :: !Reading.Library
  , edNavBack       :: !(Seq NavStop)   -- ^ Locations to go back to (Alt+Left), most recent first (bounded by 'pushHist').
  , edNavFwd        :: !(Seq NavStop)   -- ^ Locations undone by Go Back (Alt+Right re-visits them).
  , edFindHist      :: !(Seq Text)      -- ^ Previous search terms, newest first (Up in the Find field recalls them).
  , edReplHist      :: !(Seq Text)      -- ^ Previous replacement terms.
  , edHistPos       :: !(Maybe Int)     -- ^ Index being browsed in the focused field's history, if any.
  , edHistStash     :: !Text            -- ^ The in-progress field text stashed while browsing history.
  , edComplete      :: !(Maybe Complete) -- ^ The Ctrl+Space word-completion popup, when open.
  , edCtxMenu       :: !(Maybe CtxMenu)  -- ^ The explorer's right-click menu, when open (global UI state; captures all input).
  , edCsv           :: !(Maybe CsvView) -- ^ Table view, when the active doc is in CSV mode.
  , edCsvStash      :: !(Maybe CsvView) -- ^ Table model retained while viewing a CSV doc as plain text (keeps its undo across toggles).
  , edImage         :: !(Maybe ImageDoc) -- ^ Image view, when the active doc is an image (a separate mode to text/CSV).
  , edVecClock      :: !Int
    -- ^ Session-monotonic clock for vector pictures: each new picture model
    -- takes its epoch from it, and each deactivation its recency stamp.
    -- Global, not per document.
  , edFontsReady    :: !Bool  -- ^ The driver's system-font discovery has finished.
  , edVecGfxReady   :: !Bool
    -- ^ Mirrored by the driver before each frame: a pixel placement of the
    -- active vector picture, for the current view, is in hand. Until it is,
    -- the cell picture stays painted (see 'imageOverlayActive').
  , edPageView      :: !(Maybe PageView)
    -- ^ The PDF page view's state, when the active document is a PDF (per
    -- document: 'docPageView'). 'Nothing' for every other document.
  , edSvgStash      :: !(Maybe ImageDoc)
    -- ^ An SVG's picture-view model, kept while its source is showing (Alt+T):
    -- toggling back reuses it outright when the buffer has not been edited
    -- since ('vdSeq' still equals 'edDocSeq'), and otherwise shows it until
    -- the re-parse lands. Per document, like 'edCsvStash'.
  , edPager         :: !(Maybe PagerDoc) -- ^ Paged read-only view, when the active doc is too big to hold in a buffer (a fourth view mode; see "Cmedit.Pager").
  , edDirView       :: !(Maybe DirView)
    -- ^ The graphical folder view (plan 0047), when the active document is
    -- one: a folder as a grid of icons and thumbnails. No buffer, no path
    -- ('edPath' stays 'Nothing'; the folder is 'dvPath'), read-only like
    -- the other views. Per document ('docDirView').
  , edDirPending    :: !(Maybe FilePath)
    -- ^ A folder opened before the terminal said whether it draws pixels
    -- (@cmedit DIR@ at startup): the driver opens its folder view at the
    -- capability fence if it does, and drops the request either way. Global.
  , edDirCtxTile    :: !Bool
    -- ^ The folder view's context menu showing was opened on a tile (its
    -- entries act on the selection) rather than on the empty grid (they act
    -- on the folder).
  , edHomeDir       :: !(Maybe FilePath)
    -- ^ The user's home directory (set by the driver at startup), shown as
    -- @~@ in the folder view's breadcrumbs.
  , edDirPeekGen    :: !Int
    -- ^ The newest folder-view peek's generation (plan 0050, section 3):
    -- the path field's listings and Enter checks, the breadcrumb lists and
    -- Follow Terminal Folder's checks are numbered from it, and an answer
    -- whose number no longer matches what asked is dropped. Global.
  , edFollowGen     :: !Int
    -- ^ The generation of Follow Terminal Folder's pending check (0: none).
  , edFollowOn      :: !(Maybe Bool)
    -- ^ Follow Terminal Folder turned on or off from a menu for this session
    -- ('Nothing': as @folder-follow-terminal@ says). Kept out of 'edConfig'
    -- so a Settings save never writes it ('followTermOn').
  , edFollowAt      :: !(Maybe (Int, FilePath))
    -- ^ Where the last followed move landed (folder view id, folder): a
    -- follow from there replaces that stop rather than stacking a new one.
  , edFollowPending :: !(Maybe FilePath)
    -- ^ A followed move held while the user is in the middle of something
    -- in the folder view ('followHeld'); the newest wins, and it lands when
    -- that is over.
  , edHostName      :: !String
    -- ^ This machine's name (set by the driver at startup): an OSC 7
    -- directory from another host is not followed.
  , edQuickLook     :: !(Maybe QuickLook)
    -- ^ Quick Look (plan 0050, section 4a): a large preview of the folder
    -- view's selected tile over its grid. Global (one at a time), tied to
    -- the folder view it was opened in ('activeQuickLook'); closed by the
    -- hub when that view stops being in front ('quickLookStep').
  , edQuickLookGen  :: !Int
    -- ^ Quick Look sessions opened so far: each Space starts a new one, so
    -- a file is read again rather than taken from the driver's cache.
  , edInline        :: !(Maybe InlineEdit)
    -- ^ A folder-view tile's name being edited in place (plan 0050,
    -- section 5): a rename, or a new file or folder not created until the
    -- name is committed. Global (one at a time), tied to its folder view
    -- like Quick Look ('activeInline'); 'Cmedit.Editor.inlineStep' commits
    -- it when the keys go elsewhere.
  , edTypeAhead     :: !(Maybe TypeAhead)
    -- ^ What has been typed into the folder view's type-ahead (plan 0050,
    -- section 5), shown in its counts line until 'typeAheadUs' passes
    -- without a key ('typeAheadDue').
  , edTypeAheadGen  :: !Int
    -- ^ Bumped by every type-ahead key: the driver's kept timer is armed per
    -- generation, so each key restarts it and mouse motion does not.
  , edNavVisit      :: !(Maybe (Bool, FilePath))
    -- ^ Back ('True') or Forward just asked for this folder's listing: if
    -- the folder has gone, that stop is skipped ('dirViewListFailed').
  , edOpsFromDir    :: !Bool
    -- ^ The file-management prompts and the context menu showing act on the
    -- folder view's selection rather than the explorer's (set by whichever
    -- raised them). Global, like 'edCtxMenu'.
  , edFileClip      :: !(Maybe FileClip)
    -- ^ The file clipboard (plan 0050): paths cut or copied in the folder
    -- view or the explorer, pasted by either. Global; cut paths draw dimmed.
  , edFileDrag      :: !(Maybe FileDrag)
    -- ^ A left press on a folder-view tile, until its release: a click if it
    -- does not move, else a drag of files to a folder. Owns the mouse.
  , edFilePlan      :: !(Maybe (Plan, Bool))
    -- ^ A paste or drop waiting on the clash dialog ('DKFileClash'): the plan
    -- with the answers so far, and whether it came from a cut clipboard
    -- (emptied when the run starts).
  , edFileOp        :: !(Maybe FileOpRun)
    -- ^ The move or copy running in the background, while it runs.
  , edFileOpGen     :: !Int
    -- ^ The newest run's number; progress and results of any other are stale.
  , edXfer          :: !XferUi
    -- ^ File transfers over the tty (kitty's OSC 5113, plan 0051): whether
    -- the terminal speaks it, whether one runs, the dialogs' targets and the
    -- last download folder. Global.
  , edRtf           :: !(Maybe RtfDoc)  -- ^ Formatted RTF view, when the active doc is an @.rtf@ shown as a document rather than as its markup (a fifth view mode; see "Cmedit.Rtf"). Read-only and derived: the buffer stays the document and is the only thing saved.
  , edSheets        :: !(Maybe Workbook) -- ^ Open workbook, when the active doc is an @.xlsx@ (see "Cmedit.Xlsx"). The showing sheet is an ordinary 'edCsv' table view, so the renderer, key handler and scroll bars need to know nothing about workbooks; this holds the other sheets and marks the view read-only.
  , edDocx          :: !(Maybe DocxState)
    -- ^ A DOCX's graphical page source, beside its reflow view ('edRtf'):
    -- the resolved model and the pagination checkpoints (see 'DocxState').
    -- Per document ('docDocx'). 'Nothing' for every other document.
  , edPdf           :: !(Maybe PdfDoc)  -- ^ PDF reading view, when the active doc is a PDF (a sixth view mode; see "Cmedit.Pdf"). Like the image view and unlike the RTF one it has no buffer at all: the file is binary, so there is nothing to toggle to and nothing to save.
  , edHlCache       :: !(Maybe HlCache) -- ^ Cached syntax-highlight states/runs for the active doc (perf only; keyed by 'edDocSeq').
  , edRecent        :: ![RecentEntry]   -- ^ Recently-opened files, most recent first (global; persisted by the driver).
  , edDetectedDark  :: !(Maybe Bool)    -- ^ OSC 11 verdict: the terminal background is dark (drives @theme = auto@; Nothing until the terminal answers).
  , edCellPx        :: !(Maybe (Int, Int)) -- ^ One character cell's (width, height) in pixels, when the terminal reported it (image aspect ratio).
  , edGfxCaps       :: !Bool             -- ^ The terminal supports a pixel-graphics protocol (kitty or sixel); the driver mirrors 'Cmedit.Caps.TermCaps' here so the renderer can suppress the half-block picture under a real placement.
  , edPixelMenu     :: !Bool             -- ^ Render-only: a graphical menu covers the picture this frame.
  , edGfxKitty      :: !Bool             -- ^ Specifically the kitty graphics protocol (placements; animation may still be client-driven — see 'edGfxKittyAnim').
  , edGfxKittyAnim  :: !Bool             -- ^ The terminal also implements kitty's animation actions (whitelisted real kitty), so it loops an uploaded animation itself. Without this, kitty-protocol animations are stepped by the editor's tick as cheap placement swaps.
  , edToolsVisible  :: !Bool
  , edToolsPos      :: !(Int, Int) -- ^ Preferred row and column relative to the image viewport.
  , edToolsDrag     :: !(Maybe ToolsDrag)
  , edAnnoPrefs     :: !AnnoPrefs        -- ^ Image edit mode's tool, colour and size (global, like a paint program's: they carry from picture to picture).
  , edAnnoFont      :: !FontState        -- ^ The face text annotations draw with: looked for by a driver job the first time image edit mode shows ('annoFontWanted'), installed by 'annoFontLoaded'.
  , edImageBusy     :: !(Maybe ImageBusy) -- ^ A picture write ('EffImageOut') is running: its request number and what the status bar says meanwhile. Input is held (Esc asks to cancel) until the driver's result for /that/ request ('imageOutDone' / 'imageCopied') or its confirmed cancel ('imageOutCancelled') clears it, so the document it writes cannot change under it.
  , edImageReq      :: !Int              -- ^ The last picture write's request number ('ImageOut' 'imoReq'): a result or a cancel for any other is stale and dropped.
  , edRetouchBusy   :: !(Maybe RetouchReq) -- ^ Active in-flight retouch request (when 'edImageBusy' is a retouch job); lets rapid dabs queue behind it.
  , edRetouchQueue  :: !(Seq QueuedRetouch) -- ^ Bounded queue (at most 'maxRetouchQueue') of retouch strokes drawn while a retouch job runs.
  , edHoverUrl      :: !(Maybe Text)     -- ^ The http(s) URL the mouse is hovering in the text area, for the status-bar hint ("Ctrl+Click to open"). Set/cleared by mouse motion, cleared by any keystroke.
  , edHoverSeen     :: !Bool             -- ^ Whether buttonless mouse motion (?1003, MBNone drag) has been observed in this session; gates restoring the image-edit hover brush after a click/release.
  , edSettingsStash :: !(Maybe Config)   -- ^ The session-effective config captured when the Settings dialog opened; Cancel/Esc re-applies it (changes apply live, so cancel is an explicit undo).
  , edDiags         :: ![Diag]           -- ^ Linter diagnostics for the active document (sorted by line,col; the renderer draws squiggles/counts from these; per-doc twin 'docDiags').
  , edLintAvail     :: !LintAvail         -- ^ Which linters the driver has detected as installed (drives the run list and the Settings availability notes); global, refreshed by 'EffDetectLinters'.
  , edEditSeq       :: !Int              -- ^ Monotonic edit counter bumped at every buffer edit/undo/redo/load; the driver fingerprints it to debounce lint passes.
  , edDocSeq        :: !Int
    -- ^ The /active document's own/ edit counter, bumped in lockstep with
    -- 'edEditSeq' (and by table edits, which 'edEditSeq' ignores). It exists
    -- because 'edEditSeq' is global: an edit in one file advances it for
    -- every file, so a journal-staleness test built on it would rewrite the
    -- journal of every modified document each time any one of them was
    -- touched. Per-document twin 'docDocSeq'.
  , edJournalSeq    :: !Int
    -- ^ The 'edDocSeq' value the active document's on-disk journal holds.
    -- Equal ⇒ the journal is current and the write-behind skips it; different
    -- ⇒ stale. Per-document twin 'docJournalSeq'.
  , edDocId         :: !Int
    -- ^ Stable identity of the active document, from 'edNextDocId'. Only
    -- untitled buffers need it — they have no path to hash, so their journal
    -- is named @untitled-\<id\>@ — but zipper positions shift as files open
    -- and close, so the number cannot come from the position. Per-document
    -- twin 'docDocId'.
  , edNextDocId     :: !Int              -- ^ Next 'edDocId' to hand out (global). Seeded past every recovered/kept untitled journal at startup so a fresh untitled buffer cannot clobber one.
  , edRecover       :: ![RecoverItem]    -- ^ Journals found at startup and offered by the 'DKRecover' dialog; emptied when the user answers it. Global, like 'edSearch'.
  , edSessions      :: ![SessionSummary]
    -- ^ The past sessions the File menu offers ('MARestoreSession'). Filled by
    -- a driver round trip ('EffListSessions' → 'sessionsListed'), fired once at
    -- startup and again whenever the File menu opens — the same hook that
    -- already emits 'EffStatFile' there, and for the same reason: another
    -- instance may have exited since. Global state like 'edRecent', /not/ in
    -- 'Document'.
  , edSessionChanged :: ![ChangedFile]
    -- ^ Files a just-restored session recorded at an mtime the disk no longer
    -- has ('DKSessionChanged'). Global, like 'edRecover', and emptied when the
    -- dialog is answered.
  , edStats         :: !(Maybe Text)     -- ^ Live session counters for the status bar (@debug-stats@). Pre-rendered by the driver so the pure side stays IO-free; 'Nothing' when the key is off.
  , edKittyKeys     :: !Bool
    -- ^ The terminal answered the kitty keyboard protocol's query, so keys
    -- such as Ctrl+` and Ctrl+Space arrive apart (mirrored by the driver).
  , edTextZoom      :: !Int              -- ^ Graphical text zoom step (0 = 100%, range -4..10; plan 0049 Phase 2).
  , edScrollPx      :: !Int              -- ^ Smooth sub-cell vertical scroll offset in pixels [0..gCh-1] (plan 0049 Phase 2).
  , edGuiWindow     :: !Bool
    -- ^ Running in the native GUI window (@--gui@), which composites text,
    -- chrome and the cell grid but none of the terminal-graphics overlays:
    -- the native compositor draws folder tiles directly from RGBA.
  , edTerm          :: !TermPanel
    -- ^ The terminal panel (plan 0046): global UI state like the explorer,
    -- never in 'Document'. The driver owns the pseudo-terminals its
    -- terminals stand for, by id.
  } deriving (Show)

-- | One restored file that moved on disk while its session was closed, with
-- the session's own copy of it if there is a usable one.
--
-- The driver does the IO (stat the path, read and parse the snapshot under the
-- stamp check); this is what it hands the pure layer, exactly as 'RecoverItem'
-- is for the journal. A 'Nothing' snapshot is annotated in the dialog and stays
-- at its disk version under either answer — a crashed session (no snapshots at
-- all), a file over 'maxSnapshotBytes', or @journal = off@.
data ChangedFile = ChangedFile
  { cfPath     :: !FilePath          -- ^ The restored document's path.
  , cfSnapshot :: !(Maybe Journal)   -- ^ The session's saved copy, in the journal format.
  } deriving (Show)

-- | What to do about one restored path, from the three facts that decide it and
-- nothing else: the mtime the session recorded, the mtime on disk now, and
-- whether a usable snapshot exists. Plan 0030 §2.8's table, as a function.
--
-- Both times are exact picoseconds ('Cmedit.Journal.diskTimeToPicos'), because
-- the question is @recorded == current@ and a lossy comparison answers
-- \"changed\" for a file nobody touched.
data ChangeVerdict
  = CVUnchanged  -- ^ Nothing to say: no baseline (v1 or never created), the file is gone (the restore already skipped and counted it), or it is byte-for-byte the session's.
  | CVOffer      -- ^ Listed, and /As You Left Them/ can install the session's copy.
  | CVDiskOnly   -- ^ Listed and annotated: it changed, but there is no copy to offer, so disk wins under either answer.
  deriving (Eq, Show)

sessionChangeVerdict :: Maybe Integer -> Maybe Integer -> Bool -> ChangeVerdict
sessionChangeVerdict recorded now hasSnapshot = case (recorded, now) of
  (Nothing, _)                -> CVUnchanged
  (_, Nothing)                -> CVUnchanged
  (Just r, Just c)
    | r == c                  -> CVUnchanged
    | hasSnapshot             -> CVOffer
    | otherwise               -> CVDiskOnly

-- | One journal found by the startup scan, with the verdict the recovery
-- dialog reports for it. The driver does the IO (list, parse, stat the
-- journalled path); this is what it hands the pure layer.
data RecoverItem = RecoverItem
  { riKey     :: !FilePath      -- ^ The journal's file /name/ (no directory) — what the driver deletes or adopts.
  , riCase    :: !RecoveryCase  -- ^ 'Cmedit.Journal.classifyJournal' against the path's current state.
  , riJournal :: !Journal
  } deriving (Show)

-- | A fresh editor for the given terminal size and config.
newEditor :: (Int, Int) -> Config -> Editor
newEditor size cfg = Editor
  { edBuffer        = emptyBuffer
  , edSavedBuffer   = emptyBuffer
  , edCursor        = origin
  , edSelAnchor     = Nothing
  , edDesiredCol    = 0
  , edTop           = 0
  , edLeft          = 0
  , edPath          = Nothing
  , edModified      = False
  , edDiskMtime     = Nothing
  , edDiskChanged   = False
  , edLineEnding    = LF
  , edSavedEol      = LF
  , edEncoding      = Utf8
  , edSavedEnc      = Utf8
  , edFinalNewline  = True
  , edReadOnly      = False
  , edUndo          = Seq.empty
  , edRedo          = Seq.empty
  , edLastEdit      = EKNone
  , edSize          = size
  , edStatus        = ""
  , edFocus         = FEdit
  , edMenu          = closedMenu
  , edDialog        = Nothing
  , edChoiceDrop    = Nothing
  , edConfig        = cfg
  , edClipboard     = ""
  , edSearchTerm    = ""
  , edReplaceTerm   = ""
  , edSearchCase    = False
  , edSearchWord    = False
  , edQuit          = False
  , edSaving        = Nothing
  , edQuitting      = False
  , edDiscard       = False
  , edPendingClose  = False
  , edWordWrap      = cfgWordWrap cfg
  , edShowLineNumbers = cfgLineNumbers cfg
  , edShowWhitespace  = cfgShowWhitespace cfg
  , edFreezeHeader  = cfgFreezeHeader cfg
  , edShowMenu      = True
  , edShowStatus    = True
  , edShowHints     = True
  , edMouseSelecting = False
  , edOverwrite     = False
  , edBefore        = []
  , edAfter         = []
  , edBrowser       = Nothing
  , edBrowserPick   = False
  , edExplorer      = Nothing
  , edExpWidth      = defaultExplorerWidth
  , edExpCollapsed  = False
  , edSidebarDrag   = False
  , edTerm          = emptyPanel
  , edKittyKeys     = False
  , edTextZoom      = 0
  , edScrollPx      = 0
  , edGuiWindow     = False
  , edScrollDrag    = False
  , edPanDrag       = Nothing
  , edHScrollDrag   = False
  , edCsvColDrag    = Nothing
  , edCsvRowDrag    = Nothing
  , edLoading       = Nothing
  , edAboutTick     = 0
  , edSearch        = Nothing
  , edSearchMode    = False
  , edSaveAsTarget  = Nothing
  , edDeleteTargets = []
  , edPendingJump   = Nothing
  , edPendingOrdinal = 0, edPendingDoc    = Nothing
  , edDefPick       = Nothing
  , edDefGen        = 0
  , edWindowTrail   = Seq.empty, edPickerOrigin = FEdit
  , edQuickOpen     = Nothing
  , edQuickGen      = 0
  , edReading       = Reading.empty
  , edNavBack       = Seq.empty
  , edNavFwd        = Seq.empty
  , edFindHist      = Seq.empty
  , edReplHist      = Seq.empty
  , edHistPos       = Nothing
  , edHistStash     = ""
  , edComplete      = Nothing
  , edCtxMenu       = Nothing
  , edCsv           = Nothing
  , edCsvStash      = Nothing
  , edImage         = Nothing
  , edSvgStash      = Nothing
  , edPageView       = Nothing
  , edVecClock      = 1
  , edFontsReady    = False
  , edVecGfxReady   = False
  , edPager         = Nothing
  , edDirView       = Nothing
  , edDirPending    = Nothing
  , edOpsFromDir    = False
  , edFileClip      = Nothing
  , edFileDrag      = Nothing
  , edFilePlan      = Nothing
  , edFileOp        = Nothing
  , edFileOpGen     = 0
  , edXfer          = xferUi0
  , edDirCtxTile    = False
  , edHomeDir       = Nothing
  , edDirPeekGen    = 0
  , edFollowGen     = 0
  , edFollowOn      = Nothing
  , edFollowAt      = Nothing
  , edFollowPending = Nothing
  , edHostName      = ""
  , edNavVisit      = Nothing
  , edQuickLook     = Nothing
  , edQuickLookGen  = 0
  , edInline        = Nothing
  , edTypeAhead     = Nothing
  , edTypeAheadGen  = 0
  , edRtf           = Nothing
  , edSheets        = Nothing
  , edPdf           = Nothing
  , edDocx          = Nothing
  , edHlCache       = Nothing
  , edRecent        = []
  , edDetectedDark  = Nothing
  , edCellPx        = Nothing
  , edGfxCaps       = False
  , edPixelMenu     = False
  , edGfxKitty      = False
  , edGfxKittyAnim  = False
  , edToolsVisible  = True
  , edToolsPos      = (1, 1)
  , edToolsDrag     = Nothing
  , edAnnoPrefs     = defaultAnnoPrefs
  , edAnnoFont      = FontUnknown
  , edImageBusy     = Nothing
  , edImageReq      = 0
  , edRetouchBusy   = Nothing
  , edRetouchQueue  = Seq.empty
  , edHoverUrl      = Nothing
  , edHoverSeen     = False
  , edSettingsStash = Nothing
  , edDiags         = []
  , edLintAvail     = [ (linId l, Nothing) | l <- linters ]
  , edEditSeq       = 0
  , edDocSeq        = 0
  , edJournalSeq    = 0
  , edDocId         = 1
  , edNextDocId     = 2
  , edRecover       = []
  , edSessions      = []
  , edSessionChanged = []
  , edStats         = Nothing
  }

-- | The theme buttons of the 'DKTheme' picker, in button order
-- ('Cmedit.Dialog.mkTheme' lists them as Auto, Dark Terminal, Light Terminal,
-- Cherry Blossom, Flashbang, Midnight, Graphite; anything past this list is
-- its Cancel button).
themeChoices :: [ThemeName]
themeChoices = [ ThemeAuto, ThemeDark, ThemeLight
               , ThemeCherryBlossom, ThemeFlashbang, ThemeMidnight
               , ThemeGraphite ]

-- | The 'themeChoices' index of a theme (the initial focus for 'mkTheme').
themeIndex :: ThemeName -> Int
themeIndex t = length (takeWhile (/= t) themeChoices)

-- | The theme to draw with this frame: an explicit config choice wins; with
-- @theme = auto@ the detected terminal background decides, defaulting to dark
-- until (unless) the terminal answers the driver's OSC 11 query. While the
-- View ▸ Theme picker is open, the focused theme button wins instead — that
-- is the live preview; Esc restores simply because nothing was written.
resolvedTheme :: Editor -> ThemeName
resolvedTheme ed = case base of
  ThemeAuto -> case edDetectedDark ed of
                 Just False -> ThemeLight
                 _          -> ThemeDark
  t         -> t
  where
    base = case edDialog ed of
      Just d | dlgKind d == DKTheme
             , Just b <- focusedButton d
             , b < length themeChoices -> themeChoices !! b
      _ -> cfgTheme (edConfig ed)

-- | Detach a 'Text' from the array it was sliced out of.
--
-- @Data.Text@ values are slices — an offset and a length into a shared byte
-- array — so @T.take@ \/ @T.drop@ \/ @T.splitOn@ never copy. Since a buffer's
-- lines are slices of the whole decoded file, **any slice that outlives the
-- buffer pins the entire file**: measured, ten lines (680 characters) kept out
-- of a 49 MB file held 49 MB live. Copy at every boundary where a 'Text'
-- escapes its document — the clipboard, search\/replace terms and their
-- persisted history, completion candidates — exactly as "Cmedit.Search" does
-- for result snippets. Values that were freshly built (an @'<>'@, an
-- @intercalate@) are already detached; copying them again is only wasted work.
detach :: Text -> Text
detach = T.copy

-- | Driver callback: install the pre-rendered @debug-stats@ segment (or clear
-- it). Kept as text because the pure model has no business knowing what an
-- RTS statistic is.
setStatsLine :: Maybe Text -> Editor -> Editor
setStatsLine t ed = ed { edStats = t }

-- | Is the active document the paged read-only view?
pagerActive :: Editor -> Bool
pagerActive = isJust . edPager

-- | Is the active document showing its RTF formatted view?
rtfActive :: Editor -> Bool
rtfActive = isJust . edRtf

-- | The viewport height available to the formatted RTF view.
rtfHeight :: Editor -> Int
rtfHeight = loTextHeight . computeLayout

-- | Is the active document showing the PDF reading view?
pdfActive :: Editor -> Bool
pdfActive = isJust . edPdf

-- | Is the active document one of the ZIP-container reading views — a DOCX or
-- EPUB rendered through the formatted view, or an XLSX rendered through the
-- table view?
--
-- This is the question behind \"can Save write this?\", \"is there a buffer
-- underneath?\" and \"does Alt+T show markup or the archive listing?\", and
-- it is derived from the view state rather than from the file extension so
-- that a container renamed to @.zip@ behaves like what it is.
containerViewActive :: Editor -> Bool
containerViewActive ed = maybe False Rtf.rtfDerived (edRtf ed) || isJust (edSheets ed)

-- | Is the active document the archive /listing/ of a file that also has a
-- reading view — so Alt+T can go back to it?
--
-- Deliberately by extension. Nothing about a listing records what it was
-- listed from (it is an ordinary read-only text buffer, which is the whole
-- point of "Cmedit.Zip"'s design), and re-deriving the view is a driver round
-- trip that will re-sniff the file properly anyway. A wrong guess here costs
-- one status-line message.
containerListing :: Editor -> Bool
containerListing ed =
  not (containerViewActive ed) && edReadOnly ed
    && isNothing (edImage ed) && isNothing (edPdf ed) && isNothing (edPager ed)
    && maybe False isContainerPath (edPath ed)

-- | Extensions of the ZIP containers that have a reading view.
isContainerPath :: FilePath -> Bool
isContainerPath p =
  map toLower (takeExtension p)
    -- Flat OpenDocument (.fodt/.fods) is deliberately absent: it is a single
    -- XML file rather than a ZIP, so it has no archive to toggle to — it opens
    -- as its own markup, like any other XML.
    `elem` [".docx", ".docm", ".xlsx", ".xlsm", ".epub", ".odt", ".ods"]


-- | The viewport height available to the PDF view.
pdfHeight :: Editor -> Int
pdfHeight = loTextHeight . computeLayout

-- | The viewport height available to the paged view (same text area as a
-- normal document; the pager never word-wraps).
pagerHeight :: Editor -> Int
pagerHeight = loTextHeight . computeLayout

-- | Keep every terminal emulator's reported fg/bg colours ('vtSetColors') in
-- step with 'resolvedTheme'. O(1) no-op when the resolved theme is unchanged.
syncTermTheme :: Editor -> Editor
syncTermTheme ed =
  let th = resolvedTheme ed
      tp = edTerm ed
  in if tpTheme tp == Just th
       then ed
       else ed { edTerm = setPanelTheme th tp }

-- | Record the OSC 11 verdict (driver callback) and update any live terminal
-- emulators when @theme = auto@ resolves to a different palette.
setDetectedDark :: Bool -> Editor -> Editor
setDetectedDark dark ed = syncTermTheme ed { edDetectedDark = Just dark }

-- | Sub-pixel aspect ratio for the image view: the height of one half-cell in
-- units of the cell width. 1.0 — the classic "a cell is twice as tall as it
-- is wide" assumption — when the terminal's pixel geometry is unknown, and
-- clamped so a nonsense reply can never distort the picture badly.
cellAspect :: Editor -> Double
cellAspect ed = case edCellPx ed of
  Just (w, h) | w > 0 && h > 0 ->
    min 1.6 (max 0.7 (fromIntegral h / (2 * fromIntegral w)))
  _ -> 1.0

-- | The cell pixel geometry as it participates in the image render-cache key
-- ((0,0) when unknown).
cellPxKey :: Editor -> (Int, Int)
cellPxKey ed = fromMaybe (0, 0) (edCellPx ed)

-- | The fit-scale cap for the given image doc (the @maxScale@ argument to
-- 'Cmedit.Image.viewFit'/'renderImage'). When the terminal's real cell pixel
-- size is known and the whole image is shown, cap the scale at native
-- resolution (@1 / cellWidthPx@ in viewFit's cell-widths-per-source-pixel
-- units) so a small picture sits centred at 1:1 rather than being blown up to
-- fill the view; a zoom crop ('idCrop') lifts the cap so a selected region
-- fills the view. Returns 'Nothing' (fill, as before) when the pixel geometry
-- is unknown or a zoom is active. Kept in step with the pixel-overlay cap in
-- 'Cmedit.Gfx.gfxFit'.
imageFitCap :: Editor -> ImageDoc -> Maybe Double
imageFitCap ed idoc = case edCellPx ed of
  -- A vector picture has no native size worth pinning: it fills the view.
  _ | isJust (idVec idoc) -> Nothing
  Just (pw, _) | isNothing (idCrop idoc), pw > 0 -> Just (1 / fromIntegral pw)
  _                                              -> Nothing

-- | Record whether the terminal supports a pixel-graphics protocol (the driver
-- mirrors 'Cmedit.Caps.TermCaps' after each capability reply): @kitty@, then
-- whether it truly implements kitty's *animation* actions (whitelisted real
-- kitty only — Ghostty/WezTerm/Konsole speak the static protocol but drop the
-- animation actions), then @sixel@. Feeds 'imageOverlayActive' and the
-- animation scheduling ('imageTickUs').
setGfxCaps :: Bool -> Bool -> Bool -> Editor -> Editor
setGfxCaps kitty kittyAnim sixel ed =
  ed { edGfxCaps = kitty || sixel
     , edGfxKitty = kitty
     , edGfxKittyAnim = kitty && kittyAnim }

-- | How a picture shows: in the terminal's pixels (kitty or sixel), or in
-- cells, as colour half-blocks or as ASCII art.
data PicView = ViewPixels | ViewColour | ViewAscii
  deriving (Eq, Show)

-- | Does the picture want its pixels? 'idPixels', or image edit mode, which
-- only exists over pixels (so whatever route enters it, the picture shows
-- in pixels while it is on).
picPixels :: ImageDoc -> Bool
picPixels idoc = idPixels idoc || (isNothing (idVec idoc) && adOn (idAnno idoc))

-- | What the picture shows as on this terminal: pixels only where the
-- terminal draws them ('edGfxCaps'), otherwise the cell style.
picView :: Editor -> ImageDoc -> PicView
picView ed idoc
  | edGfxCaps ed && picPixels idoc = ViewPixels
  | otherwise = case idMode idoc of
      HalfBlock -> ViewColour
      Ascii     -> ViewAscii

-- | What @a@ turns a view into: pixels, ASCII, colour and round again on a
-- terminal that draws pixels (@pix@); elsewhere the two cell styles.
nextPicView :: Bool -> PicView -> PicView
nextPicView pix v = case v of
  ViewPixels -> ViewAscii
  ViewAscii  -> ViewColour
  ViewColour -> if pix then ViewPixels else ViewAscii

-- | Set a picture's view. Pixels keep colour half-blocks as their cell
-- style, which is what shows under a menu.
setPicView :: PicView -> ImageDoc -> ImageDoc
setPicView v idoc = case v of
  ViewPixels -> idoc { idPixels = True,  idMode = HalfBlock }
  ViewColour -> idoc { idPixels = False, idMode = HalfBlock }
  ViewAscii  -> idoc { idPixels = False, idMode = Ascii }

-- | A new page's picture shows the way the page it replaces did.
inheritPicView :: ImageDoc -> ImageDoc -> ImageDoc
inheritPicView old new = new { idMode = idMode old, idPixels = idPixels old }

-- | The view's name: the status note after @a@ (long) and the status bar's
-- @IMAGE/…@ segment (short).
picViewName, picViewWord :: PicView -> String
picViewName v = case v of
  ViewPixels -> "pixels"
  ViewColour -> "colour (half-block)"
  ViewAscii  -> "ASCII"
picViewWord v = case v of
  ViewPixels -> "pixels"
  ViewColour -> "colour"
  ViewAscii  -> "ASCII"

-- | The hint bar's label for @a@: on a terminal that draws pixels, the view
-- a press turns to (three of them: naming all would crowd the bar);
-- elsewhere the two-way toggle it has always been.
picViewHint :: Editor -> ImageDoc -> String
picViewHint ed idoc
  | edGfxCaps ed = case nextPicView True (picView ed idoc) of
      ViewPixels -> "Pixels"
      ViewColour -> "Colour"
      ViewAscii  -> "ASCII"
  | otherwise = "ASCII/Colour"

-- | Will a real pixel-graphics placement cover the image view this frame? True
-- exactly when the terminal can draw pixels ('edGfxCaps'), the picture is
-- shown in them ('picPixels': not ASCII or colour cells chosen with @a@) and
-- the active image is the unobstructed content — the same conditions the
-- driver's @wantGfx@ uses to emit the placement. The renderer consults this
-- to paint blank cells instead of the half-block picture, so the blocky
-- fallback (and its transparency checkerboard) never bleeds through the
-- overlay's transparent pixels; keep it in step with @wantGfx@ so the two
-- never disagree (blanking a cell the driver won't cover would leave a hole,
-- and vice versa).
imageOverlayActive :: Editor -> Bool
imageOverlayActive ed =
  imageOverlayWanted ed
    -- A vector picture's placement is rasterised on a background job, and
    -- may be slow or refused; until it exists the cells are the picture.
    && (isNothing (activePicVec ed) || edVecGfxReady ed)

-- | The folder view's grid on the active text area.
dirGrid :: Editor -> DirView -> DV.Grid
dirGrid ed dv =
  let lo = computeLayout ed
  in DV.gridFor dv (loTextTop lo, loTextLeft lo, loTextWidth lo, loTextHeight lo) (edCellPx ed)

-- | The path field's candidate list box @(row, col, width, height)@ (plan
-- 0050, section 3): shared by the renderer, the hub's clicks and the tile
-- occlusion ('Cmedit.Editor.dirOccluders'). Zero height when no list shows.
pathCandGeom :: Editor -> DirView -> PathField -> (Int, Int, Int, Int)
pathCandGeom ed _ pf =
  let lo = computeLayout ed
      hd = DV.headerGeom (loTextLeft lo) (loTextWidth lo)
      widths = [ strCells n + (if d then 1 else 0) | (n, d) <- pfCands pf ]
  in if null (pfCands pf) then (loTextTop lo + 1, DV.hdCrumbCol hd, 0, 0)
     else DV.pathCandBox hd (loTextTop lo) (loTextHeight lo) widths

-- | Can the folder view draw pixel overlays right now, ignoring any open
-- context menu?
dirPixelsReady :: Editor -> Bool
dirPixelsReady ed = case edDirView ed of
  Nothing -> False
  Just _ ->
    let lo = computeLayout ed
    in edGfxCaps ed
         && (not (edGuiWindow ed) || cfgTextRender (edConfig ed))
         -- (sixel is drawn at the cell size, which it must know; kitty
         -- scales each picture to its cell box)
         && (edGfxKitty ed || isJust (edCellPx ed))
         && edFocus ed `elem` [FEdit, FExplorer, FTerm, FMenu]
         && not (edSearchMode ed)
         && not (searchViewActive ed)
         && isNothing (edDialog ed)
         && isNothing (edLoading ed)
         && loTextWidth lo > 0 && loTextHeight lo > 0

-- | Zoom step bounds and human-friendly percentage table for Kitty graphical
-- text mode (plan 0049 Phase 2). Step 0 is exact 100% (1:1 terminal cell).
textZoomMin, textZoomMax :: Int
textZoomMin = -4
textZoomMax = 10

textZoomPercent :: Int -> Int
textZoomPercent z =
  let clamped = max textZoomMin (min textZoomMax z)
      table = [60, 70, 80, 90, 100, 115, 130, 145, 165, 185, 210, 240, 275, 315, 360]
  in table !! (clamped - textZoomMin)

-- | Human-readable label for the configured @text-font@ setting.
textFontLabel :: String -> String
textFontLabel s = case s of
  ""        -> "CMeDit Mono"
  "builtin" -> "CMeDit Mono"
  "system"  -> "system monospace"
  other     -> other

-- | Pixel and logical grid geometry for Kitty graphical text mode, decoupling
-- zoomed text cells @(tggCw, tggCh)@ from the terminal's @(tggCellW, tggCellH)@.
data TextGfxGeom = TextGfxGeom
  { tggCellW     :: !Int  -- ^ Terminal cell width in pixels.
  , tggCellH     :: !Int  -- ^ Terminal cell height in pixels.
  , tggCw        :: !Int  -- ^ Graphical text cell width in pixels.
  , tggCh        :: !Int  -- ^ Graphical text cell height in pixels.
  , tggFullRows  :: !Int  -- ^ Complete graphical rows fitting in the text viewport.
  , tggDrawRows  :: !Int  -- ^ Graphical rows to draw (including any partial bottom row).
  , tggStripCols :: !Int  -- ^ Graphical columns across gutter + text area.
  , tggTextCols  :: !Int  -- ^ Graphical text columns (excluding gutter).
  , tggVpLeftPx  :: !Int  -- ^ Text viewport left edge in terminal pixels.
  , tggVpTopPx   :: !Int  -- ^ Text viewport top edge in terminal pixels.
  , tggVpWPx     :: !Int  -- ^ Text viewport width in terminal pixels.
  , tggVpHPx     :: !Int  -- ^ Text viewport height in terminal pixels.
  } deriving (Eq, Show)

-- | Active graphical text geometry when 'textOverlayActive' is True.
textGfxGeom :: Editor -> Maybe TextGfxGeom
textGfxGeom ed
  | not (textOverlayActive ed) = Nothing
  | otherwise = case edCellPx ed of
      Nothing -> Nothing
      Just (cw, ch) | cw > 0 && ch > 0 ->
        let lo = computeLayout ed
            stripCols0 = loGutter lo + loTextWidth lo
            vpLeftPx = loContentLeft lo * cw
            vpTopPx  = loTextTop lo * ch
            vpWPx    = stripCols0 * cw
            vpHPx    = loTextHeight lo * ch
            z        = edTextZoom ed
            pct      = textZoomPercent z
            gCw      = if z == 0 then cw else max 4 (min 64 ((cw * pct + 50) `div` 100))
            gCh      = if z == 0 then ch else max 8 (min 96 ((ch * pct + 50) `div` 100))
            spx      = max 0 (min (gCh - 1) (edScrollPx ed))
            gStripC  = if z == 0 then stripCols0 else max (loGutter lo + 1) ((vpWPx + gCw - 1) `div` gCw)
            gTextC   = max 1 (gStripC - loGutter lo)
            gFullR   = if z == 0 then loTextHeight lo else max 1 (vpHPx `div` gCh)
            gDrawR   = if z == 0 && spx == 0
                         then loTextHeight lo
                         else max 1 ((vpHPx + spx + gCh - 1) `div` gCh)
        in Just TextGfxGeom
             { tggCellW     = cw
             , tggCellH     = ch
             , tggCw        = gCw
             , tggCh        = gCh
             , tggFullRows  = gFullR
             , tggDrawRows  = gDrawR
             , tggStripCols = gStripC
             , tggTextCols  = gTextC
             , tggVpLeftPx  = vpLeftPx
             , tggVpTopPx   = vpTopPx
             , tggVpWPx     = vpWPx
             , tggVpHPx     = vpHPx
             }
      _ -> Nothing

-- | Visible text rows for scrolling / cursor clamping: zoomed rows when
-- graphical text zoom is active, otherwise terminal cell rows.
textVisHeight :: Editor -> Int
textVisHeight ed = case textGfxGeom ed of
  Just g  -> tggFullRows g
  Nothing -> loTextHeight (computeLayout ed)

-- | Visible text columns for horizontal scroll / word wrap: zoomed columns
-- when graphical text zoom is active, otherwise terminal cell columns.
textVisWidth :: Editor -> Int
textVisWidth ed = case textGfxGeom ed of
  Just g  -> tggTextCols g
  Nothing -> loTextWidth (computeLayout ed)

-- | Request SGR-Pixels (mode 1016) mouse reports in graphical text mode while
-- the text area takes clicks, so zoomed / smooth-scrolled hit-testing is
-- pixel-exact.
textPixelMouseWanted :: Editor -> Bool
textPixelMouseWanted ed =
  textOverlayActive ed
    && edFocus ed == FEdit
    && isNothing (edCtxMenu ed)
    && isNothing (edComplete ed)

-- | True when mixed-size proportional Prose View (plan 0049 Phase 3) is active.
proseModeActive :: Editor -> Bool
proseModeActive ed =
  textOverlayActive ed && cfgProseMode (edConfig ed)

-- | Active ProseMetrics when proseModeActive is True.
proseMetricsFor :: Editor -> Maybe ProseMetrics
proseMetricsFor ed
  | not (proseModeActive ed) = Nothing
  | otherwise = case textGfxGeom ed of
      Nothing -> Nothing
      Just g  ->
        let lo = computeLayout ed
        in Just (proseMetrics (tggCw g) (tggCh g) (loGutter lo) (tggVpWPx g))

-- | One visible strip row in Prose View (either an unwrapped buffer line or one
-- proportionally soft-wrapped visual row of a buffer line).
data ProseVisItem = ProseVisItem
  { pviLine      :: !Int           -- ^ 0-based buffer line index.
  , pviWrapIdx   :: !Int           -- ^ -1 when unwrapped; 0..k-1 when wrapped.
  , pviIsLastRow :: !Bool          -- ^ True for unwrapped or last wrapped row of the line.
  , pviRelY      :: !Int           -- ^ Top pixel relative to viewport top (may be < 0).
  , pviHeight    :: !Int           -- ^ Strip height in pixels.
  , pviKind      :: !ProseLineKind
  , pviInFence   :: !Bool
  , pviColStart  :: !Int           -- ^ Inclusive start column on this visual row.
  , pviColEnd    :: !Int           -- ^ Exclusive end column (or line length on last row).
  } deriving (Eq, Show)

-- | Whether raw Markdown syntax delimiters on line @li@ should collapse to zero
-- width under live-preview mode (non-cursor lines only when enabled).
proseHideSyntaxFor :: Editor -> Int -> Bool
proseHideSyntaxFor ed !li =
  cfgProseLivePreview (edConfig ed) && li /= posLine (edCursor ed)

-- | Visual rows of buffer line @li@ in Prose View (single row when unwrapped,
-- proportionally word-wrapped rows when @edWordWrap@ is on).
proseLineVisualRows :: Editor -> ProseMetrics -> Bool -> Int -> Bool -> [ProseVisualRow]
proseLineVisualRows ed pm !isMd !li !inF =
  let ln = getLine' li (edBuffer ed)
      pl = layoutProseLineWith pm [] (proseHideSyntaxFor ed li) isMd inF ln
  in if edWordWrap ed
       then wrapProseLayout pm pl ln
       else [singleProseVisualRow pl]

-- | Total pixel height of buffer line @li@ in Prose View (including all
-- proportionally wrapped visual rows when @edWordWrap@ is on).
proseLineTotalHeight :: Editor -> ProseMetrics -> Bool -> Int -> Bool -> Int
proseLineTotalHeight ed pm !isMd !li !inF =
  let ln   = getLine' li (edBuffer ed)
      kind = proseLineKind isMd inF ln
      lh   = proseLineHeight pm kind
  in if edWordWrap ed
       then lh * max 1 (length (proseLineVisualRows ed pm isMd li inF))
       else lh

-- | Visible prose strips (unwrapped lines or wrapped visual rows) covering the
-- viewport vertically starting from @edTop@ shifted up by @edScrollPx@.
proseViewportItems :: Editor -> ProseMetrics -> [ProseVisItem]
proseViewportItems ed pm = case textGfxGeom ed of
  Nothing -> []
  Just g  ->
    let buf    = edBuffer ed
        n      = lineCount buf
        isMd   = isMarkdownPath (edPath ed)
        vpH    = tggVpHPx g
        topL   = max 0 (edTop ed)
        spx    = max 0 (edScrollPx ed)
        wrapOn = edWordWrap ed
        fence0 = isMd && inFenceAt buf topL
        go !li !y !inF acc
          | li >= n || y >= vpH = reverse acc
          | otherwise =
              let ln   = getLine' li buf
                  kind = proseLineKind isMd inF ln
                  lh   = proseLineHeight pm kind
                  inF' = if kind == PlFenceDelim then not inF else inF
              in if not wrapOn
                   then
                     let item = ProseVisItem li (-1) True y lh kind inF 0 (T.length ln)
                     in go (li + 1) (y + lh) inF' (item : acc)
                   else
                     let vrows = proseLineVisualRows ed pm isMd li inF
                         nR    = length vrows
                         emitV !yv [] a = (yv, a)
                         emitV !yv (vr : vrs) a
                           | yv >= vpH = (yv, a)
                           | otherwise =
                               let !isLast = pvrIndex vr == nR - 1
                                   !item   = ProseVisItem li (pvrIndex vr) isLast yv lh kind inF
                                               (pvrColStart vr) (pvrColEnd vr)
                               in emitV (yv + lh) vrs (item : a)
                         (!yNext, acc') = emitV y vrows acc
                     in go (li + 1) yNext inF' acc'
    in go topL (-spx) fence0 []

-- | Visible buffer lines laid out vertically for Prose View:
-- @(bufLine, yRelToVpTopPx, heightPx, kind, inFence)@ starting from @edTop@
-- shifted up by @edScrollPx@ until covering @tggVpHPx@.
proseViewportRows :: Editor -> ProseMetrics -> [(Int, Int, Int, ProseLineKind, Bool)]
proseViewportRows ed pm =
  [ (pviLine r, pviRelY r, pviHeight r, pviKind r, pviInFence r)
  | r <- proseViewportItems ed pm ]

-- | Pixel-exact mouse hit-testing for mixed-size proportional Prose View:
-- maps terminal/window pixel coordinates @(pxX, pxY)@ to buffer @Pos@,
-- accounting for variable line heights, proportional word-wrap, horizontal
-- scroll, and live-preview syntax hiding.
proseHitTest :: Editor -> Int -> Int -> Maybe Pos
proseHitTest ed !pxX !pxY = do
  g  <- textGfxGeom ed
  pm <- proseMetricsFor ed
  let items   = proseViewportItems ed pm
      relY    = pxY - tggVpTopPx g
      scrollX = if edWordWrap ed then 0 else max 0 (edLeft ed) * tggCw g
      relX    = fromIntegral (pxX - tggVpLeftPx g + scrollX) :: Double
      isMd    = isMarkdownPath (edPath ed)
      hitItem it =
        let vrows = proseLineVisualRows ed pm isMd (pviLine it) (pviInFence it)
            vr = if pviWrapIdx it >= 0
                   then case drop (pviWrapIdx it) vrows of
                          (r : _) -> r
                          []      -> case reverse vrows of
                                       (rl : _) -> rl
                                       []       -> head vrows
                   else head vrows
        in Just (Pos (pviLine it) (proseVisualXToCol vr relX))
      pick [] = case reverse items of
        (it : _) -> hitItem it
        []       -> Nothing
      pick (it : rest)
        | relY < pviRelY it + pviHeight it || null rest = hitItem it
        | otherwise = pick rest
  pick items

-- | Cell rectangle @(row, col, wCells, hCells)@ and pixel dimensions
-- @(wPx, hPx, cw, ch)@ for the folder view's graphical context menu, or
-- 'Nothing' when the menu should be drawn as a cell menu instead. Only menus
-- opened from the folder view itself ('edOpsFromDir') are graphical; the
-- explorer's and terminal panel's menus stay cell menus. Shared by
-- 'dirPixelCtxMenu' and 'Cmedit.DirOverlay.ctxMenuSpec' so 'Cmedit.Render'
-- never suppresses the cell menu unless the picture can actually be drawn.
dirPixelCtxGeom :: Editor -> Maybe ((Int, Int, Int, Int), (Int, Int, Int, Int))
dirPixelCtxGeom ed = do
  guard (dirPixelsReady ed && edFocus ed /= FMenu && edOpsFromDir ed && cfgFolderFont (edConfig ed) && isJust fineFont)
  dv <- edDirView ed
  cm <- edCtxMenu ed
  guard (all entryCovered (cxEntries cm))
  let (rows, cols) = edSize ed
      (y0, x0, h0, innerW) = ctxMenuGeom ed cm
      wCells = min (max 0 (cols - x0)) (innerW + 2)
      hCells = min (max 0 (rows - y0)) h0
  guard (y0 >= 0 && x0 >= 0 && wCells > 0 && hCells > 0)
  let g = dirGrid ed dv
      (cw, ch) = DV.grCellPx g
  guard (cw > 0 && ch > 0)
  guard (fitsPixelCap maxMenuPixels wCells cw && fitsPixelCap maxMenuPixels hCells ch)
  let wPx = wCells * cw
      hPx = hCells * ch
  guard (fitsPixelCap maxMenuPixels wPx hPx)
  pure ((y0, x0, wCells, hCells), (wPx, hPx, cw, ch))
  where
    entryCovered CtxSep = True
    entryCovered (CtxItem l h _) = fineCovers (T.unpack l) && fineCovers (T.unpack h)

-- | Is the open context menu drawn as a graphical picture in CMeDit Fine
-- over the folder view rather than cell box-drawing characters? Follows
-- @folder-font@ ('cfgFolderFont') and 'dirPixelCtxGeom': only menus opened
-- from the folder view itself, and only when the menu fits within
-- 'maxMenuPixels' and Fine covers every glyph, draw as pictures; otherwise
-- the cell menu draws as before.
dirPixelCtxMenu :: Editor -> Bool
dirPixelCtxMenu = isJust . dirPixelCtxGeom

-- | Can the folder view draw pixels this frame? True whenever the terminal
-- supports pixels and no whole-grid modal (dialog, picker, file browser,
-- search panel, or load spinner) covers it. Cell-mode context menus and
-- menu-bar dropdowns keep this on and occlude only the tiles they overlap
-- ('Cmedit.Editor.dirOccluders' / 'Cmedit.Editor.dirTilePixels'), while the
-- folder view's own graphical context menu ('dirPixelCtxMenu') paints above
-- the tiles without occluding any of them. Mirrored by the driver exactly.
dirOverlayActive :: Editor -> Bool
dirOverlayActive = dirPixelsReady

-- | The open Quick Look and its folder view, while that view is the active
-- document (plan 0050, section 4a).
activeQuickLook :: Editor -> Maybe (QuickLook, DirView)
activeQuickLook ed = do
  ql <- edQuickLook ed
  dv <- edDirView ed
  guard (qlDoc ql == edDocId ed && qlDir ql == dvPath dv)
  pure (ql, dv)

-- | The folder view's type-ahead: the text typed so far into which folder
-- view, and whether a name starts with it.
data TypeAhead = TypeAhead
  { taDoc     :: !Int
  , taText    :: !Text
  , taMatched :: !Bool
  } deriving (Eq, Show)

-- | How long the type-ahead text lasts without a key (and shows).
typeAheadUs :: Int
typeAheadUs = 1000000

-- | The type-ahead showing in the active folder view.
activeTypeAhead :: Editor -> Maybe TypeAhead
activeTypeAhead ed = do
  ta <- edTypeAhead ed
  _ <- edDirView ed
  guard (taDoc ta == edDocId ed)
  pure ta

-- | The driver's timer for the type-ahead: its generation while one is
-- live (any folder view), so a new key re-arms it ('Cmedit.App').
typeAheadDue :: Editor -> Maybe Int
typeAheadDue ed = edTypeAheadGen ed <$ edTypeAhead ed

-- | The inline name edit of the active folder view (plan 0050, section 5).
activeInline :: Editor -> Maybe (InlineEdit, DirView)
activeInline ed = do
  ie <- edInline ed
  dv <- edDirView ed
  guard (ieDoc ie == edDocId ed && ieDir ie == dvPath dv)
  pure (ie, dv)

-- | The cells of the inline name field: the first label row of its tile,
-- inside the tile's one-cell margins, when the tile is on screen; in the
-- details list, the row's Name column.
inlineFieldRect :: Editor -> Maybe (Int, Int, Int)
inlineFieldRect ed = do
  (ie, dv) <- activeInline ed
  let g = dirGrid ed dv
  i <- DV.indexOfPath (iePath ie) dv
  box@(r, c, tw, _) <- DV.tileRect g (dvTop dv) i
  let (ir, _, _, ih) = DV.iconRect g box
  if DV.grDetails g
    -- the details list (plan 0050, sections 4b and 5 together): the Name
    -- column of the row, the icon and the other columns left showing
    then pure (case [ (x, cw) | (DV.ColName, x, cw) <- DV.detailColsFor dv g ] of
                 ((x, cw) : _) -> (r, x, max 1 cw)
                 [] -> (r, c, max 1 tw))
    else pure (ir + ih, c + 1, max 1 (tw - 2))

-- | Is Esc, and the hint bar's stop button, in a place where background
-- file work may take it (plans 0050 and 0051)? The folder view as the
-- active document with its grid holding the keys (no Quick Look, marks,
-- search, path field or name being edited), or the explorer; never with a
-- dialog, menu, breadcrumb list, completion popup or drag up. One
-- predicate for the hint rows, the Esc handlers and the context menus'
-- shortcut labels, so a hint never offers an Esc that something closer
-- would take.
workEscContext :: Editor -> Bool
workEscContext ed =
  isNothing (edDialog ed) && isNothing (edCtxMenu ed) && isNothing (edComplete ed)
  && isNothing (edFileDrag ed)
  && case edFocus ed of
       FExplorer -> True
       FEdit -> case edDirView ed of
         Just dv -> Set.null (dvMarks dv) && isNothing (dvSearch dv) && isNothing (dvPathField dv)
                    && isNothing (activeQuickLook ed) && isNothing (activeInline ed)
         Nothing -> False
       _ -> False

-- | Does Esc stop the running move or copy here ('workEscContext')?
fileOpEscStops :: Editor -> Bool
fileOpEscStops ed = fileOpStoppable ed && workEscContext ed

-- | The Quick Look panel over the active text area (the grid's rows).
quickLookGeom :: Editor -> QLGeom
quickLookGeom ed =
  let lo = computeLayout ed
  in QL.qlGeom DV.headerRows (loTextTop lo, loTextLeft lo, loTextWidth lo, loTextHeight lo)

-- | The request the driver works from: what is previewed, the page, and
-- the body's size. 'Nothing' while no Quick Look shows (or the panel has no
-- room).
quickLookWant :: Editor -> Maybe QLWant
quickLookWant ed = do
  (ql, dv) <- activeQuickLook ed
  let g = quickLookGeom ed
      px = DV.grCellPx (dirGrid ed dv)
      (_, _, bw, bh) = qgBody g
      e = qlEntry ql
  guard (bw > 0 && bh > 0)
  pure QLWant { qwPath = DV.dePath e, qwKind = QL.qlKindFor (DV.dePath e) (DV.deIsDir e) (DV.deKind e)
              , qwIkind = DV.deKind e, qwSize = DV.deSize e, qwGen = qlGen ql, qwPage = qlPage ql
              , qwBoxPx = QL.qlBodyPx g px, qwCells = (bw, bh), qwCellPx = px }

-- | The answer the panel shows now, if the one for the current request (or
-- one that still fits) is in.
quickLookShown :: Editor -> Maybe QLResult
quickLookShown ed = do
  (ql, _) <- activeQuickLook ed
  QL.qlShown (quickLookWant ed) ql

-- | The picture in the panel this frame, if its answer has one: the cells
-- it covers, its pixel size, and the request it was made for (the driver
-- keys its bytes by it).
quickLookPicture :: Editor -> Maybe ((Int, Int, Int, Int), (Int, Int), QLWant)
quickLookPicture ed = do
  r <- quickLookShown ed
  (_, dv) <- activeQuickLook ed
  let g = quickLookGeom ed
      px = DV.grCellPx (dirGrid ed dv)
  case qrBody r of
    QBPicture pw ph | pw > 0, ph > 0 -> pure (QL.qlPicRect g px (pw, ph), (pw, ph), qrWant r)
    QBCard pw ph ls | pw > 0, ph > 0 -> pure (fst (QL.qlCardLayout g px (pw, ph) ls), (pw, ph), qrWant r)
    _ -> Nothing

-- | The drop target an active file drag is over (plan 0050), if a drop
-- there is allowed.
dragTarget :: Editor -> Maybe DropTarget
dragTarget ed = case edFileDrag ed of
  Just fd | fdActive fd -> fdTarget fd
  _ -> Nothing

-- | The folder-view tile, breadcrumb or explorer row an active drag would
-- drop on: drawn highlighted (cells, and the pictures' keys).
dirDropTile, dirDropCrumb, explorerDropRow :: Editor -> Maybe Int
dirDropTile ed = case dtWhere <$> dragTarget ed of { Just (DropTile i) -> Just i; _ -> Nothing }
dirDropCrumb ed = case dtWhere <$> dragTarget ed of { Just (DropCrumb i) -> Just i; _ -> Nothing }
explorerDropRow ed = case dtWhere <$> dragTarget ed of { Just (DropExplorer i) -> Just i; _ -> Nothing }

-- | How a folder-view tile draws: selected, the drop target under a drag,
-- and cut (dimmed until pasted or the clipboard changes) or ignored by git
-- (dimmed while it is). One answer for
-- the cells ("Cmedit.Render") and the pictures ("Cmedit.DirOverlay"), and
-- part of the pictures' keys so kitty re-places and sixel re-sends a tile
-- whose look changed.
data TileLook = TileLook
  { tlSel  :: !Bool
  , tlDrop :: !Bool
  , tlCut  :: !Bool
  } deriving (Eq, Ord, Show)

dirTileLook :: Editor -> DirView -> Int -> DV.DirEntry -> TileLook
dirTileLook ed dv i e =
  TileLook (DV.dvTileSelected i e dv) (dirDropTile ed == Just i)
           (not (DV.deParent e) && (FO.clipIsCut (edFileClip ed) (DV.dePath e)
                                    || fmap gbKind (gitBadgeOf ed dv e) == Just GkIgnored))

-- | A tile's git badge, when the setting shows them (plan 0050, section 5).
gitBadgeOf :: Editor -> DirView -> DV.DirEntry -> Maybe GitBadge
gitBadgeOf ed dv e
  | cfgFolderGit (edConfig ed) = DV.dvGitBadge e dv
  | otherwise = Nothing

-- Shared controls are independent of the renderer that owns the viewport.
-- Full-screen modals keep their cell fallback. Partial menus have their
-- own overlay or occlude just the pieces underneath.
chromeOverlayActive :: Editor -> Bool
chromeOverlayActive ed =
  let lo = computeLayout ed
  in cfgTextRender (edConfig ed) && edGfxKitty ed
       && maybe False (\(cw,ch) -> cw > 0 && ch > 0) (edCellPx ed)
       && (not (edSearchMode ed) || searchViewActive ed)
       && edFocus ed `elem` [FEdit, FExplorer, FTerm, FMenu, FSearch]
       && isNothing (edDialog ed) && isNothing (edLoading ed)
       && loTextWidth lo > 0 && loTextHeight lo > 0

-- Only plain text gets row strips, prose, zoom and pixel text hit testing.
textOverlayActive :: Editor -> Bool
textOverlayActive ed = chromeOverlayActive ed && not (edSearchMode ed)
  && isNothing (edImage ed) && isNothing (edDirView ed)
  && isNothing (edPager ed) && isNothing (edRtf ed)
  && isNothing (edPdf ed) && isNothing (edCsv ed)

-- | The driver's half of 'imageOverlayActive': is a pixel placement /wanted/
-- (the terminal can draw pixels and the image is the unobstructed content)?
-- For a bitmap the two are the same; for a vector picture the placement must
-- also have been rendered before the renderer may blank the cells under it.
imageOverlayWanted :: Editor -> Bool
imageOverlayWanted ed = case activePicture ed of
  Nothing   -> False
  Just idoc ->
    let lo = computeLayout ed
    in edGfxCaps ed
         -- (ASCII or colour cells chosen with @a@: the cells are the picture)
         && picPixels idoc
         && (edPixelMenu ed || (edFocus ed == FEdit || edFocus ed == FExplorer) && isNothing (edCtxMenu ed))
         && not (edSearchMode ed)
         && isNothing (edDialog ed)
         && isNothing (edLoading ed)
         -- A drag-to-zoom no longer drops the pixels for the blocky cells:
         -- its rubber band is drawn over them (a layer of its own on kitty,
         -- burned into the payload on sixel; see the driver's 'hlOverlay').
         && dragOk idoc
         && loTextWidth lo > 0 && loTextHeight lo > 0
  where
    -- ... except on kitty with no known cell size, where the layer cannot be
    -- placed at a pixel: there the cells (with their border) still show.
    dragOk idoc
      | edGfxKitty ed && isNothing (edCellPx ed) =
          isNothing (idDrag idoc) && maybe True (\pv -> isNothing (pvBox pv) && isNothing (pvSel pv)) (edPageView ed)
      | otherwise = True

-- | Do pixels cover the fit-width layout this frame? (Its 'imageOverlayActive':
-- the same unobstructed-view conditions; the driver places the bands it has,
-- and the renderer leaves those cells blank and paints paper where a band is
-- still being drawn.)
stripOverlayActive :: Editor -> Bool
stripOverlayActive ed =
  let lo = computeLayout ed
  in pageStripOn ed
       && edGfxCaps ed
       -- the layout stays in device pixels ('stripPixel') when @a@ picks a
       -- cell style: its cells are sampled from the bands, as under a menu
       && maybe True (picPixels . pvPic) (edPageView ed)
       && (edPixelMenu ed || (edFocus ed == FEdit || edFocus ed == FExplorer) && isNothing (edCtxMenu ed))
       && not (edSearchMode ed)
       && isNothing (edDialog ed)
       && isNothing (edLoading ed)
       && loTextWidth lo > 0 && loTextHeight lo > 0

-- | The active image doc, when it is a multi-frame animation. An animation
-- being edited (or carrying annotations) is a still of the frame they
-- were drawn on.
imageAnim :: Editor -> Maybe ImageDoc
imageAnim ed = case edImage ed of
  Just idoc | length (idFrames idoc) > 1, not (annoPinned (idAnno idoc)) -> Just idoc
  _                                      -> Nothing

------------------------------------------------------------------------------
-- Image edit mode (see "Cmedit.ImageEdit")

-- | Can image edit mode work on the active document? A bitmap picture (not an
-- SVG's picture, which has its own editable source, nor a PDF page) on a
-- terminal that draws pixels: the cell picture is far too coarse to draw on,
-- so the mode does not exist elsewhere. The cell size in pixels must be known
-- too (XTWINOPS or the kernel's window size): without it neither where the
-- picture is in pixels (sixel draws 1:1) nor where a draft layer goes (kitty
-- places it at pixel offsets) can be worked out, so the pointer would not
-- land where the drawing does.
imageEditable :: Editor -> Bool
imageEditable ed = edGfxCaps ed && isJust (edCellPx ed) && case edImage ed of
  Just idoc -> isNothing (idVec idoc)
  Nothing   -> False

-- | Image edit mode is showing on the active picture.
editingImage :: Editor -> Bool
editingImage ed = case edImage ed of
  Just idoc -> isNothing (idVec idoc) && adOn (idAnno idoc)
  Nothing   -> False

-- | Image edit mode shows and the picture is what takes the mouse: no dialog,
-- menu, context menu, palette or panel has the focus. Only then does the
-- driver ask for pixel-precise mouse reports (SGR-Pixels, 1016:
-- 'App.pixelMouseUpkeep'); everything else is hit-tested in cells and gets
-- cell reports straight from the terminal.
editCanvasLive :: Editor -> Bool
editCanvasLive ed = editingImage ed && edFocus ed == FEdit
  && isNothing (edDialog ed) && isNothing (edCtxMenu ed) && isNothing (edLoading ed)

-- Only a live image message needs a blink timer. Typing, moving the
-- insertion point and formatting all start a fresh visible interval.
imageCaretKey :: Editor -> Maybe (Int,Int)
imageCaretKey ed
  | Just doc <- edImage ed, let ad = idAnno doc, Just DText{} <- adDraft ad
  , editCanvasLive ed, imageOverlayWanted ed, isNothing (edImageBusy ed) =
      let !ep = idEpoch doc; !g = adGen ad in Just (ep,g)
  | otherwise = Nothing

-- The blink only affects the transient overlay. In particular it must
-- leave the draft generation, cached picture and undo history unchanged.
setImageCaretHidden :: Bool -> Editor -> Editor
setImageCaretHidden hidden ed
  | Just doc <- edImage ed, let ad = idAnno doc, Just DText{} <- adDraft ad
  , hidden /= adCaretHidden ad =
      ed { edImage = Just doc { idAnno = annoTouchHover ad { adCaretHidden = hidden } } }
  | otherwise = ed

tickImageCaret :: (Int,Int) -> Editor -> Editor
tickImageCaret token ed
  | imageCaretKey ed == Just token, Just doc <- edImage ed =
      setImageCaretHidden (not (adCaretHidden (idAnno doc))) ed
  | otherwise = ed

-- Measure against the full canvas before reserving a toolbar row. Temporary
-- occlusion (dialogs, sampling) must not move the image under the pointer.
floatingToolsSize :: Editor -> Int -> Int -> Maybe (Int, Int)
floatingToolsSize ed cols rows
  | edToolsVisible ed, edGfxCaps ed, not (cropping ed)
  , cols >= paletteWidth, rows >= paletteHeight
  , Just (cw,ch) <- edCellPx ed, cw > 0, ch > 0, cw <= 64, ch <= 80
  , cw*ch*pw*ph <= 1048576 = Just (pw,ph)
  | otherwise = Nothing
  where (pw,ph) = paletteSize cols rows (edAnnoPrefs ed)

-- Keep the entire handle reachable after resizing or opening a sidebar.
toolsBox :: Editor -> Maybe (Int, Int, Int, Int)
toolsBox ed
  | editCanvasLive ed, not (apSampling (edAnnoPrefs ed)), imageOverlayWanted ed
  , isNothing (loToolRow lo)
  , Just (pw,ph) <- floatingToolsSize ed (loTextWidth lo) (loTextHeight lo) =
      Just (loTextTop lo + min (max 0 r) (loTextHeight lo - ph),
            loTextLeft lo + min (max 0 c) (loTextWidth lo - pw),
            pw, ph)
  | otherwise = Nothing
  where
    lo = computeLayout ed
    (r,c) = edToolsPos ed

toolsAt :: Editor -> Int -> Int -> Maybe (Int, Int)
toolsAt ed row col
  | Just (r,c,w,h) <- toolsBox ed, row >= r, col >= c, row < r+h, col < c+w = Just (row-r,col-c)
  | otherwise = Nothing

-- | A drag is drawing on the picture, or moving, sizing or drawing the crop
-- frame (the button is down): it owns every mouse event until the button
-- comes up ('Cmedit.Editor.dispatchKey').
editDragging :: Editor -> Bool
editDragging ed = case edImage ed of
  Just idoc | isNothing (idVec idoc), adOn (idAnno idoc) ->
    case adDraft (idAnno idoc) of
      Just DDrag{}    -> True
      Just DRetouch{} -> True
      _ -> maybe False cropDragging (adCrop (idAnno idoc))
  _ -> False

-- | A crop frame is being set on the active picture (its toolbar is the
-- crop bar).
cropping :: Editor -> Bool
cropping ed = maybe False (isJust . adCrop) (activeAnno ed) && editingImage ed

-- | The base picture of a bitmap view, as the edit history keeps it.
imageBase :: ImageDoc -> BaseImg
imageBase idoc = BaseImg
  { biImage = idImage idoc, biFrames = idFrames idoc, biFrame = idFrame idoc
  , biFull = idFull idoc, biDen = idDen idoc, biBaseDen = idBaseDen idoc }

-- | Show another base picture (a crop, or undoing one) under a fresh epoch:
-- everything keyed by the old one (the overlay, a re-decode or a write
-- begun for it) is then stale. The zoom goes back to the whole picture.
setImageBase :: Int -> BaseImg -> ImageDoc -> ImageDoc
setImageBase epoch b idoc = idoc
  { idImage = biImage b, idFrames = biFrames b, idFrame = biFrame b
  , idFull = biFull b, idDen = biDen b, idBaseDen = biBaseDen b
  , idCrop = Nothing, idDrag = Nothing, idCache = Nothing
  , idEpoch = epoch, idRefines = 0 }

-- | The active bitmap's annotation state.
activeAnno :: Editor -> Maybe AnnoDoc
activeAnno ed = case edImage ed of
  Just idoc | isNothing (idVec idoc) -> Just (idAnno idoc)
  _ -> Nothing

-- | Should the driver look for the text face now? The first time image edit
-- mode shows; once found (or found missing) it is never looked for again.
annoFontWanted :: Editor -> Bool
annoFontWanted ed = editingImage ed && case edAnnoFont ed of
  FontUnknown -> True
  _           -> False

-- | Where the active picture shows on screen, in terminal pixels (left, top,
-- width, height), and the source crop it shows: the box the pixel placement
-- fills, computed as the driver's placement computes it ('gfxFit'). Kitty
-- stretches its payload over whole cells; sixel draws it 1:1 from the box's
-- top-left. The pointer maps through this to source pixels, and the scale
-- (terminal pixels per source pixel) sizes new annotations.
pictureBox :: Editor -> ImageDoc -> ((Double, Double, Double, Double), (Int, Int, Int, Int))
pictureBox ed idoc =
  let lo = computeLayout ed
      crop@(_, _, cw, ch) = imageCrop idoc
      px@(pw, ph) = case cellPxKey ed of (0, 0) -> (8, 16); p -> p
      allowUp = isJust (idCrop idoc) || cellPxKey ed == (0, 0)
      (row, col, cols, rows, pxW, pxH) = gfxFit px (loTextTop lo, loTextLeft lo, loTextWidth lo, loTextHeight lo) (cw, ch) allowUp
      x0 = fromIntegral (col * pw); y0 = fromIntegral (row * ph)
      box | edGfxKitty ed = (x0, y0, fromIntegral (cols * pw), fromIntegral (rows * ph))
          | otherwise     = (x0, y0, fromIntegral pxW, fromIntegral pxH)
  in (box, crop)

-- | A mouse report as a point on the picture, in full-resolution source
-- pixels, with the view's scale there (terminal pixels per source pixel,
-- which sizes what is drawn). Pixel-precise when the terminal reports
-- pixels ('mePx'), otherwise the centre of the cell.
pointerSrc :: Editor -> ImageDoc -> MouseEvent -> (Pt, Double)
pointerSrc ed idoc me =
  let ((bx, by, bw, bh), (cx, cy, cw, ch)) = pictureBox ed idoc
      (pw, ph) = case cellPxKey ed of (0, 0) -> (8, 16); p -> p
      (px, py) = case mePx me of
        Just (x, y) -> (fromIntegral x + 0.5, fromIntegral y + 0.5)
        Nothing     -> ( (fromIntegral (meCol me) + 0.5) * fromIntegral pw
                       , (fromIntegral (meRow me) + 0.5) * fromIntegral ph )
      sx = bw / fromIntegral (max 1 cw)
      sy = bh / fromIntegral (max 1 ch)
  in (Pt (fromIntegral cx + (px - bx) / sx) (fromIntegral cy + (py - by) / sy), (sx + sy) / 2)

-- | A real-kitty terminal drives the animation loop itself: the driver
-- uploads every frame with its gap alongside the placement and issues the
-- run-loop control, so the editor must not also step frames. Holds only when
-- the terminal is whitelisted as implementing the animation actions
-- ('edGfxKittyAnim' — a terminal that merely speaks the static protocol gets
-- editor-stepped placement swaps instead) and a placement covers the view;
-- under a zoom crop the placement is a still of the current frame
-- (re-uploading a cropped frame per tick would cost a full transmission), so
-- the animation deliberately freezes while zoomed on any kitty-protocol
-- terminal.
imageKittyAnim :: Editor -> Bool
imageKittyAnim ed =
  isJust (imageAnim ed) && edGfxKittyAnim ed && imageOverlayActive ed
    && maybe True (isNothing . idCrop) (edImage ed)

-- | Microseconds until the next animation frame is due, when the *editor*
-- must step the animation itself — the half-block cell picture, a sixel
-- placement re-emitted per frame, or (on kitty-protocol terminals without
-- the animation extension) a cheap placement swap between pre-uploaded
-- frames. 'Nothing' when there is nothing to animate, a load is in progress,
-- a whitelisted-kitty placement covers the view (the terminal loops
-- natively), or a zoom crop shows a still on any kitty-protocol terminal
-- (see 'imageKittyAnim'). Cell repaints and kitty placement swaps are held
-- to >= 50ms; sixel steps additionally scale with the placement's pixel
-- area, since each one re-encodes and re-transmits the whole picture (a huge
-- placement animates slower rather than flooding the terminal).
imageTickUs :: Editor -> Maybe Int
imageTickUs ed = case imageAnim ed of
  Nothing -> Nothing
  Just idoc
    | isJust (edLoading ed)                       -> Nothing
    | edGfxKittyAnim ed && imageOverlayActive ed  -> Nothing
    | edGfxKitty ed && imageOverlayActive ed
        && isJust (idCrop idoc)                   -> Nothing
    | loTextWidth lo <= 0 || loTextHeight lo <= 0 -> Nothing
    | otherwise ->
        let delay = snd (idFrames idoc !! (idFrame idoc `mod` max 1 (length (idFrames idoc))))
            floorMs
              | imageOverlayActive ed && not (edGfxKitty ed) =
                  -- sixel: a whole re-encoded upload per step
                  let (cw, ch) = case cellPxKey ed of (0, 0) -> (8, 16); p -> p
                      pxArea = loTextWidth lo * cw * loTextHeight lo * ch
                  in max 100 (pxArea `div` 5000)
              | otherwise = 50   -- cell repaint / kitty placement swap per step
        in Just (1000 * max floorMs delay)
  where lo = computeLayout ed

-- Width of the row-number gutter for a given table.
csvGutterWidthFor :: CsvView -> Int
csvGutterWidthFor v = max 3 (length (show (Csv.nRows v)) + 1)

-- | The column whose separator border (the @│@ after its cells) sits at
-- screen column @x@, measured relative to 'loContentLeft'. Shared by the
-- pointer-shape hint and the hub's column-resize hit test / drag geometry.
csvBorderColAt :: CsvView -> Int -> Maybe Int
csvBorderColAt v x = go (csvLeft v) (csvGutterWidthFor v - csvXOff v)
  where
    ws = Csv.columnWidths v
    n = length ws
    go c bx
      | c >= n            = Nothing
      | x == bx + ws !! c = Just c
      | x <  bx + ws !! c = Nothing
      | otherwise         = go (c + 1) (bx + ws !! c + 1)

-- | Screen layout of the visible table rows: (tableRow, firstScreenLine, height).
-- Rows have variable height (capped); the last one may be clipped at the bottom.
-- When @freeze@ is on, row 0 is pinned directly under the column header and the
-- scrolling rows (>= 1) flow beneath it.
csvRowLayout :: Bool -> CsvView -> Layout -> [(Int, Int, Int)]
csvRowLayout freeze v lo =
  let dataTop = loTextTop lo + 1
      dataEnd = loTextTop lo + loTextHeight lo
      walk sl r
        | sl >= dataEnd     = []
        | r >= Csv.nRows v  = []
        | otherwise         = let h = Csv.rowHeight v r
                              in (r, sl, min h (dataEnd - sl)) : walk (sl + h) (r + 1)
  in if freeze && Csv.nRows v > 0
       then let h0 = Csv.rowHeight v 0
            in (0, dataTop, min h0 (dataEnd - dataTop)) : walk (dataTop + h0) (max 1 (csvTop v))
       else walk dataTop (csvTop v)

-- | Does row @r@ have more lines than the automatic height shows, so that its
-- gutter carries the expand/collapse drag handle?
csvRowExpandable :: CsvView -> Int -> Bool
csvRowExpandable v r = Csv.rowLineCount v r > Csv.maxCellLines

-- | The row whose gutter drag handle (the @+@ \/ @−@ on its last visible line,
-- drawn by 'Cmedit.Render.drawCsvTable') is at screen (@row@, @col@), together
-- with the row's first screen line. The handle cell and the blank column after
-- it both count, so the target is two cells wide. Shared by the pointer-shape
-- hint and the hub's row-resize press.
csvRowMarkerAt :: Editor -> CsvView -> Int -> Int -> Maybe (Int, Int)
csvRowMarkerAt ed v row col =
  let lo  = computeLayout ed
      gut = csvGutterWidthFor v
      x   = col - loContentLeft lo
      hit (r, sl, visH) = visH >= 2 && row == sl + visH - 1 && csvRowExpandable v r
  in if x < gut - 2 || x >= gut then Nothing
     else case filter hit (csvRowLayout (edFreezeHeader ed) v lo) of
            ((r, sl, _) : _) -> Just (r, sl)
            []               -> Nothing

-- | Screen column (relative to 'loContentLeft') where column @c@'s cells
-- begin, honouring the horizontal scroll; 'Nothing' if it is scrolled off.
csvColStartX :: CsvView -> Int -> Maybe Int
csvColStartX v c
  | c < csvLeft v = Nothing
  | otherwise = Just (csvGutterWidthFor v - csvXOff v
                        + sum [ w + 1 | w <- take (c - csvLeft v)
                                               (drop (csvLeft v) (Csv.columnWidths v)) ])

-- | The mouse-pointer shape to suggest for a screen cell (the OSC 22 hint the
-- driver emits on hover): an I-beam over editable text, a hand over the
-- clickable chrome (menu bar, status zones, explorer rows, search results),
-- a crosshair over the image view's zoom-drag area, and the default arrow
-- elsewhere. Purely advisory — terminals without OSC 22 ignore it.
--
-- Dragging the explorer divider and dragging a CSV column border are the
-- same gesture, so they share the same shape — both while hovering the
-- handle and for the duration of the drag.
pointerShapeFor :: Editor -> Int -> Int -> String
pointerShapeFor ed row col
  | isJust (edLoading ed)   = "wait"
  | isJust (edImageBusy ed) = "wait"                      -- a picture being written
  | isJust (edCsvColDrag ed) = "col-resize"                -- mid column-width drag
  | isJust (edCsvRowDrag ed) = "row-resize"                -- mid row-height drag
  | edSidebarDrag ed         = "col-resize"                -- mid panel-width drag
  | isJust (edCtxMenu ed)    = "default"
  | edFocus ed `elem` [FDialog, FBrowser, FDefPick, FQuickOpen, FMenu] = "default"
  | edShowMenu ed   && row == loMenuRow lo   = "pointer"
  | Just PickToolColour{} <- edToolsDrag ed = "crosshair"
  | Just MoveTools{} <- edToolsDrag ed = "grabbing"
  | Just (0,x) <- toolsAt ed row col, x < paletteWidth - 3 = "grab"
  | isJust (toolsAt ed row col) = "pointer"
  -- image edit mode's toolbar: a hand over its buttons
  | Just tr <- loToolRow lo, row == tr       =
      if isJust (toolbarHit (loTextWidth lo) (edAnnoPrefs ed) (activeAnno ed >>= cropBarOf) (col - loTextLeft lo)) then "pointer" else "default"
  -- the terminal panel: its header is the resize edge (a hand over its
  -- tabs and buttons), its grid selects text
  | Just (DragEdge _) <- tpDrag (edTerm ed)  = "row-resize"
  | loPanelH lo > 0 && row == loPanelTop lo  =
      if isJust (termHeaderHitAt ed col) then "pointer" else "row-resize"
  | loPanelH lo > 0 && row > loPanelTop lo && row < loPanelTop lo + loPanelH lo =
      if loVBarW lo > 0 && col >= loCols lo - 1 then "default" else "text"
  | edShowStatus ed && row == loStatusRow lo = "pointer"
  -- the hint bar: a hand over a hint a click presses
  | edShowHints ed  && row == loHintRow lo   =
      if hintsTakeMouse ed && isJust (hintHit (loCols lo) (hintItems ed) col) then "pointer" else "default"
  | Just r <- loHBarRow lo, row == r         = "default"   -- horizontal scrollbar
  | loVBarW lo > 0 && col >= loCols lo - 1   = "default"   -- vertical scrollbar
  | onDivider                                = "col-resize" -- panel width handle
  | inPanel                                  = "pointer"
  | edSearchMode ed && inContent             = "pointer"   -- result rows / fields
  | isJust (edPanDrag ed)                    = "grabbing"  -- mid pan drag
  -- Over a picture the pointer says what a drag would do: zoom into a box
  -- (a crosshair), or select the text in a box (an I-beam, the PDF select
  -- tool), the same in every layout and zoom.
  | pictureShown ed && inContent            = if pdfSelectTool ed then "text" else "crosshair"
  | Just v <- edCsv ed, row == loTextTop lo, inContent
  , isJust (csvBorderColAt v (col - loContentLeft lo))
                                             = "col-resize" -- header column border
  | Just v <- edCsv ed, inContent
  , isJust (csvRowMarkerAt ed v row col)     = "row-resize" -- tall row's gutter handle
  | isJust (edCsv ed) && inContent           = "default"
  | inText                                   = "text"
  | otherwise                                = "default"
  where
    lo = computeLayout ed
    inRows    = row >= loTextTop lo && row < loTextTop lo + loTextHeight lo
    -- The panel region, matching 'Cmedit.Editor.inExplorerRegion' exactly, and
    -- its rightmost column: the width-drag handle when the panel is expanded,
    -- the one-cell click-to-expand strip when it is collapsed.
    inPanel   = loContentLeft lo > 0 && col < loContentLeft lo && inRows
    onDivider = inPanel && col == loContentLeft lo - 1 && not (edExpCollapsed ed)
    inContent = inRows && col >= loContentLeft lo
    inText    = inRows && col >= loTextLeft lo

-- | The terminal panel's header as drawn: 'headerLayout' fed from the
-- editor, shared by the renderer and the mouse.
termHeaderSegs :: Editor -> [HeaderSeg]
termHeaderSegs ed =
  let lo = computeLayout ed
      tp = edTerm ed
      spec = cfgTermKey (edConfig ed)
      focused = edFocus ed == FTerm
      keyHint = keySpecShort spec ++ (if focused then " Editor" else " Terminal")
      info w = case activeTerm tp of
        Nothing -> ""
        Just t -> case tmStatus t of
          TSFailed why -> T.unpack why
          TSExited n   -> "exited with " ++ show n ++ " \x2014 Enter restarts, Ctrl+D closes"
          -- a running command: what it is and what it costs ('liveInfo');
          -- an idle shell: where it is
          _            -> fromMaybe (tmCwd t) (liveInfo (statsNow tp) (tmStats t) w)
  in headerLayoutW (loCols lo) (tpActive tp) (tabInfos tp) info keyHint (tpMax tp)

-- | A @cmedit:\/\/@ pseudo-path: a document the editor makes itself (the
-- manual, the Terminal Activity report, its CSV export). Never a file:
-- not journalled, not in a session or the recents, not linted, not saved
-- in place.
isPseudoPath :: FilePath -> Bool
isPseudoPath = ("cmedit://" `isPrefixOf`)

-- | The plain text view is showing: no table, picture, pager, page view or
-- reading view sits over the buffer.
plainTextShowing :: Editor -> Bool
plainTextShowing ed =
  isNothing (edCsv ed) && isNothing (edImage ed) && isNothing (edPager ed)
    && isNothing (edPageView ed) && isNothing (edRtf ed) && isNothing (edPdf ed)
    && isNothing (edSheets ed) && isNothing (edDocx ed)

-- | Is the active document the Terminal Activity report, shown as text?
reportActive :: Editor -> Bool
reportActive ed = edPath ed == Just reportPath && plainTextShowing ed

-- | Is the Terminal Activity report open (active or not)?
reportOpen :: Editor -> Bool
reportOpen ed = edPath ed == Just reportPath || any ((== Just reportPath) . docPath) (edBefore ed ++ edAfter ed)

-- | The header item under a column of the header row, if any.
termHeaderHitAt :: Editor -> Int -> Maybe HeaderItem
termHeaderHitAt ed col = case headerHit (termHeaderSegs ed) col of
  Just HInfo -> Nothing
  other      -> other

-- | Is a picture what the text area shows (an image, an SVG, a PDF page in
-- either layout)?
pictureShown :: Editor -> Bool
pictureShown ed = isJust (activePicture ed) || pageStripOn ed

-- | Does a drag over the PDF page view select text (the select tool)?
pdfSelectTool :: Editor -> Bool
pdfSelectTool ed = pageViewOn ed && maybe False ((== PageDragSelect) . pvDrag) (edPageView ed)

------------------------------------------------------------------------------
-- The hint bar (nano-style, the bottom row)

-- | One entry of the hint bar: the key as shown, what it does, and the key
-- a left click on it presses ('Nothing': a gesture or a group of keys,
-- drawn but inert). The click goes through the hub's 'dispatchKey' like the
-- key itself, so every guard the key meets (read-only views, a picture
-- being written, the completion popup, the crop frame) applies to it too.
data Hint = Hint
  { hintKey   :: !String
  , hintLabel :: !String
  , hintPress :: !(Maybe Key)
  } deriving (Eq, Show)

-- | Is a move or copy running that Esc could still stop (not already
-- stopping)?
fileOpStoppable :: Editor -> Bool
fileOpStoppable ed = maybe False (not . forCancelling) (edFileOp ed)

-- | The hint bar's entries for what has the focus and what the active
-- document shows. The renderer draws them and the mouse presses them, both
-- through 'hintLayout'.
hintItems :: Editor -> [Hint]
hintItems ed =
  let items = case (edFocus ed, readerCommands ed, surfaceHints ed) of
        (FEdit, cs@(_:_), hs@(first:more)) ->
          let marks = [Hint (Cmd.shortcut c) (Cmd.hint c) (Just (Cmd.key c)) | c <- cs
                      , Cmd.action c `elem` [MAToggleMark,MANextMark]]
          in if isJust (edImage ed) then hs ++ marks else first : marks ++ more
        (_,_,hs) -> hs
  in case edSearch ed of
       Just ss | edFocus ed == FEdit, ssTotal ss > 0, isNothing (edQuickLook ed)
               , isNothing (edInline ed) ->
         Hint "F7" ("Results(" ++ show (ssTotal ss) ++ ")") (Just (KFn 7 noMods)) : items
       _ -> items

surfaceHints :: Editor -> [Hint]
surfaceHints ed
  -- The terminal panel: what the editor keeps for itself while the child
  -- has the keyboard (everything else is the child's).
  | edFocus ed == FTerm =
      let spec = cfgTermKey (edConfig ed)
          mt = activeTerm (edTerm ed)
          dead = maybe False termDead mt
          hasSel = maybe False (isJust . tmSel) mt
      in [ k (keySpecShort spec) "Editor" (keySpecKey spec) ]
         ++ (if dead then [ k "\x21b5" "Restart" KEnter, k "^D" "Close" (KCtrlChar 'd') ] else [])
         ++ [ k "S+PgUp" "Scroll" (KPageUp shiftOnly), k "S+PgDn" "Down" (KPageDown shiftOnly) ]
         ++ [ k "^C" "Copy" (KCtrlChar 'c') | hasSel ]
         ++ [ k "^PgDn" "NextTerm" (KPageDown ctrlOnly) | termCount (edTerm ed) > 1 ]
         -- (a full-screen program gets F10 itself: 'Cmedit.EditorTerm.termF10Child')
         ++ [ menu | not (maybe False (\t -> termAlive t && vtAltActive (tmScreen t)) mt) ]
  | edFocus ed == FSearch =
      maybe id (\ss -> if ssShowReplace ss
                         then (++ [k "A+R" "ReplaceAll" (KAltChar 'r'), k "^\x21b5" "ReplaceFile" KModEnter]) else id) (edSearch ed)
      [ k "\x21b5" "Search/Open" KEnter, k "Tab" "Field" KTab, inert "\x2191\x2193" "Move"
      , inert "\x2190\x2192" "Fold", k "A+C" "Case" (KAltChar 'c'), k "A+W" "Word" (KAltChar 'w')
      , k "A+X" "Regex" (KAltChar 'x'), k "A+D" "InDocs" (KAltChar 'd'), k "A+H" "Replace" (KAltChar 'h')
      , k "Esc" "Editor" KEsc ]
  | edFocus ed == FExplorer =
      [ k "Esc" "Stop" KEsc | fileOpEscStops ed ]
      ++ [ k "Esc" (xferStopLabel ed) KEsc | xferEscCancels ed ] ++
      [ inert "\x2191\x2193" "Move", k "\x21b5" "Open" KEnter, k "Ins" "New" (KInsert noMods)
      , k "F2" "Rename" (KFn 2 noMods), k "Del" "Delete" (KDelete noMods)
      , k "^X" "Cut" (KCtrlChar 'x'), k "^C" "Copy" (KCtrlChar 'c') ]
      ++ [ k "^V" "Paste" (KCtrlChar 'v') | isJust (edFileClip ed) ] ++
      [ k "." "Hidden" (KChar '.'), k "^B" "Editor" (KCtrlChar 'b'), menu ]
  -- The folder view: its path field, its search field, or its grid.
  -- Quick Look (plan 0050, section 4a): it takes every key while it shows.
  -- Over the details list (section 4b) the up and down arrows are named:
  -- a row is one entry there.
  | Just (ql, qdv) <- activeQuickLook ed =
      let pages = QL.qlPagesKnown ql
          (prevK, nextK) | DV.dvDetails qdv = (k "\x2191" "Prev" (KArrow DUp noMods), k "\x2193" "Next" (KArrow DDown noMods))
                         | otherwise = (k "\x2190" "Prev" (KArrow DLeft noMods), k "\x2192" "Next" (KArrow DRight noMods))
      in [ k "Space" "Close" (KChar ' '), prevK, nextK
         , k "\x21b5" "Open" KEnter ]
         ++ (case pages of
               Just n | n > 1 -> [ k "PgUp" "PrevPage" (KPageUp noMods), k "PgDn" "NextPage" (KPageDown noMods) ]
               _ -> [])
         ++ [ k "Esc" "Close" KEsc, menu ]
  -- A name being edited in place (plan 0050, section 5).
  | Just (ie, _) <- activeInline ed =
      [ k "\x21b5" (if IE.ieIsNew ie then "Create" else "Rename") KEnter, k "Esc" "Cancel" KEsc
      , k "^A" "SelectAll" (KCtrlChar 'a'), k "^V" "Paste" (KCtrlChar 'v'), menu ]
  | Just dv <- edDirView ed, Just pf <- dvPathField dv =
      [ k "Tab" "Complete" KTab, k "\x21b5" "Go" KEnter ]
      ++ [ k "\x2193" "List" (KArrow DDown noMods) | null (pfCands pf) ]
      ++ [ k "Esc" (if null (pfCands pf) then "Cancel" else "CloseList") KEsc, menu ]
  | Just dv <- edDirView ed, Just ds <- dvSearch dv, dsFocus ds =
      [ k "\x21b5" "Open" KEnter, k "\x2193" "Results" (KArrow DDown noMods), k "Esc" "Close" KEsc, menu ]
  | Just dv <- edDirView ed =
      let mc = DV.dvMarkCount dv
          multi = mc > 1
          hasMarks = mc > 0
          -- Esc clears marks first, closes the search next, and only then
          -- stops a running move or copy, else a transfer ('fileOpEscStops',
          -- 'xferEscCancels', 'handleDirViewKey'): one Esc button at most
      in [ k "Esc" "Stop" KEsc | fileOpEscStops ed ]
         ++ [ k "Esc" (xferStopLabel ed) KEsc | xferEscCancels ed ] ++
         [ inert "\x2190\x2191\x2192\x2193" "Move", k "\x21b5" "Open" KEnter ]
         ++ [ k "Space" "QuickLook" (KChar ' ') | isJust (DV.dvSelected dv) ]
         ++ [ k "Bksp" "Up" KBackspace ]
         ++ [ k "A+\x2190" "Back" (KArrow DLeft noMods { modAlt = True }) | navCanBack ed ]
         ++ [ k "^L" "Path" (KCtrlChar 'l'), k "/" "Search" (KChar '/'), k "^A" "All" (KCtrlChar 'a') ]
         ++ [ k "Esc" "Clear" KEsc | hasMarks ]
         -- (plan 0050, section 4b: the order, the other layout; zoom is the
         -- grid's). Before the clipboard keys, which every file manager
         -- shares, so a 120-cell row still shows them next to Space QuickLook.
         -- (search results keep their relevance order: no Sort there;
         -- Ctrl+1 / Ctrl+2 only where the terminal can send them, under
         -- the kitty keyboard protocol: View and the menus switch anywhere)
         ++ [ k "A+S" "Sort" (KAltChar 's') | not (DV.dvSearching dv) ]
         -- (without that protocol the same switch is a button for the
         -- mouse, a picture for a key: a click presses the key all the same)
         ++ (if DV.dvDetails dv then [ k (if edKittyKeys ed then "^1" else "\x229e") "Grid" (KCtrlChar '1') ]
             else [ k (if edKittyKeys ed then "^2" else "\x2630") "Details" (KCtrlChar '2') ]
                  ++ [ k "+" "Bigger" (KChar '+'), k "-" "Smaller" (KChar '-') ])
         ++ [ k "^X" "Cut" (KCtrlChar 'x'), k "^C" "Copy" (KCtrlChar 'c') ]
         ++ [ k "^V" "Paste" (KCtrlChar 'v') | isJust (edFileClip ed) ]
         ++ [ k "." "Hidden" (KChar '.') ]
         ++ [ k "Ins" "New" (KInsert noMods) ]
         ++ [ k "F2" "Rename" (KFn 2 noMods) | not multi ]
         ++ [ k "Del" "Delete" (KDelete noMods), menu ]
  | isJust (edPager ed) =
      [ k "^G" "GoToLine" (KCtrlChar 'g'), inert "Shift+Up/Down" "Select"
      , k "^C" "Copy" (KCtrlChar 'c'), close, menu ]
  | pageStripOn ed =
      [ k "PgDn" "Scroll" (KPageDown noMods), k "]" "NextPage" (KChar ']'), inert "+-" "Zoom"
      , k "W" "FitPage" (KChar 'w'), k "S" (if selTool then "Zoom" else "Select") (KChar 's') ]
      ++ [ k "^C" "Copy" (KCtrlChar 'c') | hasSel ] ++
      [ k "^G" "GoToPage" (KCtrlChar 'g'), k "A+T" "Text" (KAltChar 't'), menu ]
  | pageViewOn ed =
      [ k "PgDn" "Page" (KPageDown noMods), inert "+-" "Zoom", k "W" "FitWidth" (KChar 'w')
      , k "S" (if selTool then "Zoom" else "Select") (KChar 's') ]
      ++ [ k "^C" "Copy" (KCtrlChar 'c') | hasSel ] ++
      [ k "^G" "GoToPage" (KCtrlChar 'g'), k "A+T" "Text" (KAltChar 't'), menu ]
  | isJust (edPdf ed) =
      [ inert "[ ]" "Page", k "^G" "GoToPage" (KCtrlChar 'g'), k "^F" "Find" (KCtrlChar 'f')
      , k "F3" "FindNext" (KFn 3 noMods), k "^C" "Copy" (KCtrlChar 'c'), open, quit, menu ]
  -- The container reading views are read-only, so the editing hints below
  -- would all be lies. What they offer instead is what they can do: turn
  -- the unit they are divided into, and show the archive underneath.
  | isJust (edSheets ed) =
      [ inert "[ ]" "Sheet", k "^G" "GoToSheet" (KCtrlChar 'g'), k "^C" "Copy" (KCtrlChar 'c')
      , k "A+T" "Archive" (KAltChar 't'), open, close, quit, menu ]
  -- The formatted view, whether it came from .rtf markup or from a
  -- container. Both scroll and select; only the way *out* of them differs,
  -- so only that hint does.
  | Just rd <- edRtf ed =
      [ inert "[ ]" "Chapter" | Rtf.rtfSectionCount rd > 0 ] ++
      [ k "^G" "GoTo" (KCtrlChar 'g') | Rtf.rtfSectionCount rd > 0 ] ++
      [ inert "\x2191\x2193" "Scroll", inert "drag" "Select", k "^F" "Find" (KCtrlChar 'f')
      , k "^C" "Copy" (KCtrlChar 'c')
      , k "A+T" (if isJust (edDocx ed) then "Pages" else if Rtf.rtfDerived rd then "Archive" else "Markup") (KAltChar 't')
      , open, close, quit, menu ]
  | otherwise = case edImage ed of
      Just idoc | editingImage ed, isJust (adCrop (idAnno idoc)) ->
        -- (all but ^S fit 80 columns: Alt+drag is how to turn a frame with
        -- no room outside its corners)
        [ inert "drag" "Frame", inert "A+drag" "Turn", inert "[]{}" "Rotate", inert "\x2190\x2192" "Move"
        , k "Bksp" "Reset" KBackspace, k "\x21b5" "Apply" KEnter, k "Esc" "Cancel" KEsc, save
        , inert "wheel" "Zoom" ]
      Just idoc | editingImage ed ->
        let ad = idAnno idoc
            p  = edAnnoPrefs ed
            hasSrc = isJust (adSrc ad)
            ctxKey = k "S+F10" "Menu" (KFn 10 noMods { modShift = True })
            undoK  = k "^Z" "Undo" (KCtrlChar 'z')
            doneK  = k "E" "Done" (KChar 'e')
            toolsK = k "Tab" "Tools" KTab
            pickK  = k "G" "Source" (KChar 'g')
        in case adDraft ad of
          Just DText{} ->
            [ k "\x21b5" "Place" KEnter, k "S+\x21b5" "NewLine" KModEnter, k "Bksp" "Erase" KBackspace
            , k "Esc" "Cancel" KEsc, inert "Arrows" "Move caret" ]
          _ | apSampling p -> [inert "click" "Pick colour", k "Esc" "Cancel" KEsc]
          _ | adPickSrc ad ->
            [ inert "click" "Set source", k "Esc" "Cancel" KEsc ]
          _ | isJust (adSelected ad) ->
            [ inert "drag" "Move",toolsK,k "J" "Duplicate" (KChar 'j'),k "Del" "Delete" (KDelete noMods)
            , inert "wheel" "Resize", k "W" "Swap" (KChar 'w'),undoK,save,doneK ]
          _ | apTool p `elem` [TMove,TEraser,TBlur,TPixelate] ->
            [ inert (if apTool p == TEraser then "click" else "drag") (case apTool p of
                TMove -> "Move"; TEraser -> "Erase"; TBlur -> "Blur"; _ -> "Pixelate")
            , toolsK, k "V" "Move" (KChar 'v'),k "D" "Erase" (KChar 'd'),k "B" "Blur" (KChar 'b')
            , k "I" "Pixelate" (KChar 'i'),undoK,save,doneK ]
          _ | apTool p == TText ->
            [ inert "click" "Type", inert "^click" "Edit text", toolsK, undoK, save, doneK ]
          _ | apTool p == TClone ->
            if hasSrc
              then [ inert "drag" "Clone", toolsK, pickK, k "Bksp" "Clear" KBackspace
                   , inert "wheel" "Size", inert "^wheel" "Zoom", undoK, ctxKey, save, doneK ]
              else [ inert "A+click" "Set source", toolsK, pickK, inert "wheel" "Size", inert "^wheel" "Zoom"
                   , undoK, ctxKey, save, doneK ]
          _ | apTool p == THeal ->
            if hasSrc
              then [ inert "drag" "Heal: from source", toolsK, pickK, k "Bksp" "Auto" KBackspace
                   , inert "wheel" "Size", inert "^wheel" "Zoom", undoK, save, doneK ]
              else [ inert "drag" "Heal: auto", toolsK, inert "A+click" "Sample", pickK
                   , inert "wheel" "Size", inert "^wheel" "Zoom", undoK, save, doneK ]
          _ ->
            [ inert "drag" "Draw", toolsK, inert "PMLAROTNSH" "Tool", k "X" "Crop" (KChar 'x'), k "C" "Colour" (KChar 'c')
            , inert "wheel" "Size", inert "^wheel" "Zoom", k "F" "Fill" (KChar 'f'), undoK
            , save, doneK, k "^C" "Copy" (KCtrlChar 'c') ]
      Just idoc | isNothing (idVec idoc) ->
        [ k "E" "Edit" (KChar 'e') | imageEditable ed ] ++
        [ k "a" (picViewHint ed idoc) (KChar 'a'), k "^C" "CopyImage" (KCtrlChar 'c') ] ++
        [ save | edModified ed ] ++
        [ open, close, quit, menu, inert "+-" "Zoom", k "0" "Fit" (KChar '0') ]
      Just idoc ->
        [ k "a" (picViewHint ed idoc) (KChar 'a'), inert "+-" "Zoom", k "0" "Fit" (KChar '0'), open, close
        , k "^PgUp" "PrevFile" (KPageUp noMods { modCtrl = True }), quit, menu ]
      Nothing -> case edCsv ed of
        -- a read-only table (a read-only file, the table @cmd | cmedit -@
        -- shows) refuses every editing key and plain Save: its buttons
        -- are what it does answer
        Just _ | edReadOnly ed ->
          [ inert "\x2191\x2193\x2190\x2192" "Move", k "Tab" "Next" KTab, k "^C" "Copy" (KCtrlChar 'c')
          , k "^F" "Find" (KCtrlChar 'f'), k "F3" "FindNext" (KFn 3 noMods)
          , k "^S+S" "SaveAs" (KCtrlShiftChar 's'), k "A+T" "Text" (KAltChar 't'), close, menu ]
        Just _ ->
          [ k "Enter" "Edit" KEnter, k "Tab" "Next" KTab, inert "A+\x2191\x2193" "Row"
          , inert "A+S+\x2190\x2192" "Col", k "^Del" "DelRow" (KDelete noMods { modCtrl = True })
          , k "A+Bksp" "DelCol" (KAltChar '\DEL'), save, k "A+T" "Text" (KAltChar 't') ]
        Nothing | reportActive ed ->
          -- the keys of the Terminal Activity report ('Cmedit.EditorTerm.reportKey')
          [ k "\x21b5" "Jump" KEnter, k "r" "Rerun" (KChar 'r'), k "c" "CopyCmd" (KChar 'c')
          , k "k" "Interrupt" (KChar 'k'), k "K" "Kill" (KChar 'K'), k "e" "CSV" (KChar 'e')
          , k "^F" "Find" (KCtrlChar 'f'), close, menu ]
        Nothing ->
          [ save, open, k "^F" "Find" (KCtrlChar 'f'), k "^G" "Go To" (KCtrlChar 'g')
          , k "^Z" "Undo" (KCtrlChar 'z'), k "^X" "Cut" (KCtrlChar 'x'), k "^V" "Paste" (KCtrlChar 'v')
          , quit, menu ]
  where
    k key lbl press = Hint key lbl (Just press)
    inert key lbl = Hint key lbl Nothing
    menu  = k "F10" "Menu" (KFn 10 noMods)
    open  = k "^O" "Open" (KCtrlChar 'o')
    close = k "^W" "Close" (KCtrlChar 'w')
    quit  = k "^Q" "Quit" (KCtrlChar 'q')
    save  = k "^S" "Save" (KCtrlChar 's')
    selTool = maybe False ((== PageDragSelect) . pvDrag) (edPageView ed)
    hasSel = maybe False (isJust . pvSel) (edPageView ed)

-- | Does Esc go to the running transfer (plan 0051)? Only where the hint
-- bar offers it: the folder view as the active document with its grid
-- holding the keys (no marks to clear, no search or path field open), or
-- the explorer; never with a dialog, menu, breadcrumb list or popup up,
-- during a drag, or while a move or copy that Esc stops first runs
-- ('fileOpStoppable'; the next Esc then reaches the transfer), and not
-- again once cancelling. Esc anywhere else (a text document, a dialog) is
-- that place's own. The one order, in the folder view: marks, search /
-- path field, the move or copy, the transfer, a cut (folder-view.md).
xferEscCancels :: Editor -> Bool
xferEscCancels ed =
  xuBusy x && not (xuCancelling x) && not (fileOpStoppable ed) && workEscContext ed
  where x = edXfer ed

-- | The hint for that Esc. An upload's stop lands only once the file
-- arriving now is in: the protocol has no flow control, so kitty queues
-- the file's data (up to 100 MB of it) ahead of the key or click, and the
-- editor reads the Esc only after that data (plan 0051, "Speed and
-- stopping"). A download's stop is read at once.
xferStopLabel :: Editor -> String
xferStopLabel ed = if xuUpload (edXfer ed) then "StopAfterFile" else "StopTransfer"

-- | Where the hint bar's entries go on a row @width@ cells wide: from column
-- 1, the key, a space, the label, then two spaces; measured in cells
-- ('strCells': the arrows and @↵@ are one cell, a wide glyph two). Each
-- entry comes with its first column and the cells of it that are drawn:
-- an entry the row cuts keeps only what shows, and one starting past the
-- edge is left out. The renderer draws exactly these and 'hintHit' presses
-- exactly these, so the two cannot disagree.
hintLayout :: Int -> [Hint] -> [(Int, Int, Hint)]
hintLayout width = go 1
  where
    go _ [] = []
    go col (h : rest)
      | col >= width = []
      | otherwise =
          let full = strCells (hintKey h) + 1 + strCells (hintLabel h)
          in (col, min full (width - col), h) : go (col + full + 2) rest

-- | The key a click at column @col@ of a @width@-cell hint row presses: an
-- entry with a key to press, over a cell of it that is drawn, and only when
-- the whole key text is drawn (a cut @F1@ of @F10@ would say the wrong key).
hintHit :: Int -> [Hint] -> Int -> Maybe Key
hintHit width hs col =
  case [ p | (c, w, h) <- hintLayout width hs, Just p <- [hintPress h]
           , col >= c, col < c + w, c + strCells (hintKey h) <= width ] of
    (p : _) -> Just p
    []      -> Nothing

-- | Does the hint bar take a press now? It shows; the focus is one whose
-- keys it lists and that dispatches keys itself (the editor, the search
-- view, the explorer: over a menu, a dialog or the Open browser a click on
-- it is a click elsewhere, as on the status bar); and no drag owns the
-- mouse (a stroke, a pan, a selection or a zoom box released over the bar
-- ends there without pressing anything, and the pointer does not promise
-- otherwise).
hintsTakeMouse :: Editor -> Bool
hintsTakeMouse ed =
  edShowHints ed
    && edFocus ed `elem` [FEdit, FSearch, FExplorer, FTerm]
    && isNothing (edCtxMenu ed)
    && isNothing (tpDrag (edTerm ed))
    && isNothing (edLoading ed) && isNothing (edImageBusy ed)
    && not (edMouseSelecting ed || edSidebarDrag ed || edScrollDrag ed || edHScrollDrag ed)
    && isNothing (edPanDrag ed) && isNothing (edCsvColDrag ed) && isNothing (edCsvRowDrag ed)
    && isNothing (edToolsDrag ed) && not (editDragging ed)
    && maybe True (isNothing . idDrag) (activePicture ed)
    && maybe True (isNothing . pvBox) (edPageView ed)

-- | The key a mouse event presses on the hint bar: a left press (not a
-- motion report) on a hint that has one, while the bar takes the mouse.
hintPressAt :: Editor -> MouseEvent -> Maybe Key
hintPressAt ed me
  | mePressed me, not (meDrag me), meButton me == MBLeft
  , hintsTakeMouse ed, meRow me == loHintRow lo =
      hintHit (loCols lo) (hintItems ed) (meCol me)
  | otherwise = Nothing
  where lo = computeLayout ed

-- | Can the picture be dragged around (Ctrl+drag, middle drag)? When it is
-- zoomed in, and always in the PDF fit-width column (which scrolls).
picturePannable :: Editor -> Bool
picturePannable ed = pageStripOn ed || maybe False (isJust . idCrop) (activePicture ed)

tabWidthOf :: Editor -> Int
tabWidthOf = cfgTabWidth . edConfig

currentLine :: Editor -> Text
currentLine ed = getLine' (posLine (edCursor ed)) (edBuffer ed)

-- | A title string for the terminal window.
windowTitle :: Editor -> String
windowTitle ed =
  let name = activeDocName ed
      dirty = if edModified ed then "* " else ""
  in dirty ++ name ++ " - CMeDit"

-- | What a document is called in the title, the Window menu and the status
-- line: its file name, a folder view's folder (with a trailing slash), or
-- @untitled@.
activeDocName :: Editor -> String
activeDocName ed = docNameOf (edPath ed) (edDirView ed)

docName :: Document -> String
docName d = docNameOf (docPath d) (docDirView d)

docNameOf :: Maybe FilePath -> Maybe DirView -> String
docNameOf (Just p) _ = takeFileName p
docNameOf Nothing (Just dv) = dirViewName (dvPath dv)
docNameOf Nothing Nothing = "untitled"

-- | A folder's name as a document title: @src/@, or @/@ for the root.
dirViewName :: FilePath -> String
dirViewName p = case takeFileName (dropTrailingSep p) of
  "" -> "/"
  n  -> n ++ "/"
  where dropTrailingSep q = if length q > 1 && last q == '/' then init q else q

------------------------------------------------------------------------------
-- Layout

data Layout = Layout
  { loRows       :: !Int
  , loCols       :: !Int
  , loMenuRow    :: !Int
  , loTextTop    :: !Int
  , loTextHeight :: !Int
  , loTextLeft   :: !Int        -- ^ Absolute column where the document content begins (sidebar + gutter).
  , loTextWidth  :: !Int
  , loGutter     :: !Int
  , loContentLeft :: !Int       -- ^ Absolute column where the document area (gutter included) begins = sidebar width.
  , loHBarRow    :: !(Maybe Int) -- ^ Row of the horizontal scrollbar, directly above the status row, when one is reserved (see 'computeLayout'). The reservation is content-independent so the layout can't oscillate.
  , loVBarW      :: !Int        -- ^ Columns reserved on the right for the vertical scrollbar: 1 when @scrollbar-vertical@ is on, 0 when off. Config-static like 'loHBarRow', so it can't oscillate with content either.
  , loStatusRow  :: !Int
  , loHintRow    :: !Int
  , loToolRow    :: !(Maybe Int) -- ^ Image edit mode's toolbar row, directly above the picture, while it shows ('editingImage'); the picture fits the rows below it.
  , loPanelTop   :: !Int         -- ^ The terminal panel's header row: directly below the document area (its horizontal scrollbar included), directly above the status bar.
  , loPanelH     :: !Int         -- ^ The terminal panel's rows, header included; 0 when it is hidden or the window has no room for it. It spans the full width, under the explorer too.
  , loTermGutter :: !Int         -- ^ Columns left of the terminal grid for command-block marks: 1 once a terminal runs a shell with the integration loaded ('tmInteg', known at spawn, before its first prompt), so the width never moves when marks arrive.
  } deriving (Show)

computeLayout :: Editor -> Layout
computeLayout ed =
  let (rows, cols) = edSize ed
      menuH   = if edShowMenu ed then 1 else 0
      statusH = if edShowStatus ed then 1 else 0
      hintH   = if edShowHints ed then 1 else 0
      nLines  = case edPager ed of
                  Just pg -> pgLineCount pg     -- the buffer is empty in paged view
                  Nothing -> lineCount (edBuffer ed)
      sideW   = sidebarWidth ed
      avail   = max 1 (cols - sideW)
      -- The image, formatted-RTF and PDF views use the full width: none has
      -- buffer lines to number (a laid-out row number moves with the window
      -- width and means nothing in the file).
      gutter  = if isJust (edImage ed) || isJust (edRtf ed) || isJust (edPdf ed) || isJust (edDirView ed) then 0
                else if edShowLineNumbers ed
                  then max 4 (length (show nLines) + 2)
                  else 0
      -- The terminal panel takes its rows from the bottom of the area
      -- between the menu bar and the status bar, leaving the document at
      -- least 'minDocRows' ('panelRows').
      availH  = rows - menuH - statusH - hintH
      panelH  = panelRows (cfgTermHeight (edConfig ed)) availH (edTerm ed)
      -- Image edit mode's toolbar takes the first row of the picture's area,
      -- only while it shows: the picture fits what is left.
      toolH   = if editingImage ed && not (searchViewActive ed) && availH - panelH >= 2
                   && isNothing (floatingToolsSize ed textW (availH - panelH))
                  then 1 else 0
      textTop = menuH + toolH
      textH0  = availH - panelH - toolH
      -- Reserve one row directly above the status bar for the horizontal
      -- scrollbar, when the config enables it, the search view isn't showing,
      -- the active view can actually scroll sideways (CSV, or plain text that
      -- isn't an image and isn't word-wrapped), and there is still >= 1 text
      -- row left after the reservation. Like the vertical bar's reserved
      -- column this is content-INdependent (mode + config only), so the wrap
      -- width can never oscillate with content.
      -- The formatted RTF and PDF views wrap to the window, so they never
      -- scroll sideways and take no horizontal bar (like an image, unlike the
      -- pager).
      wantHBar = cfgScrollBarH (edConfig ed)
                   && not (searchViewActive ed)
                   && (isJust (edCsv ed)
                       || (isNothing (edImage ed) && isNothing (edRtf ed) && isNothing (edPdf ed) && isNothing (edDirView ed)
                           && (isJust (edPager ed) || not (edWordWrap ed))))
                   && textH0 - 1 >= 1
      barH    = if wantHBar then 1 else 0
      textH   = max 1 (textH0 - barH)
      -- The terminal's rightmost column is reserved for the vertical
      -- scrollbar only when the config enables it (drawn only when the
      -- content overflows, but the reservation itself is config-static —
      -- never content-dependent — so the word-wrap width can't oscillate
      -- with the content height).
      vbarW   = if cfgScrollBarV (edConfig ed) then 1 else 0
      textW   = max 1 (avail - gutter - vbarW)
  in Layout
       { loRows = rows, loCols = cols
       , loMenuRow = 0
       , loTextTop = textTop
       , loTextHeight = textH
       , loTextLeft = sideW + gutter
       , loTextWidth = textW
       , loGutter = gutter
       , loContentLeft = sideW
       , loHBarRow = if wantHBar then Just (textTop + textH) else Nothing
       , loVBarW = vbarW
       , loStatusRow = textTop + textH + barH + panelH
       , loHintRow = textTop + textH + barH + panelH + statusH
       , loToolRow = if toolH > 0 then Just menuH else Nothing
       , loPanelTop = textTop + textH + barH
       , loPanelH = panelH
       , loTermGutter = if panelH > 0 && any tmInteg (tpTerms (edTerm ed)) then 1 else 0
       }

pageSize :: Editor -> Int
pageSize ed = max 1 (loTextHeight (computeLayout ed) - 1)

------------------------------------------------------------------------------
-- Scrollbar geometry (shared by the renderer and mouse hit-testing)

-- | The vertical scrollbar for the current main view, when its content
-- overflows: @(column, top row, height, total rows, window start)@. The bar
-- lives in the terminal's reserved rightmost column. Buffer lines stand in
-- for visual rows under word wrap (an approximation that keeps huge wrapped
-- files O(1) here).
scrollBarInfo :: Editor -> Maybe (Int, Int, Int, Int, Int)
scrollBarInfo ed
  | isJust (edImage ed) = Nothing
  -- The page view's bar measures pages: each page is one track's worth of
  -- rows, so the thumb is one page long and sits at the current page
  -- ('scrollBarTo' maps a click back the same way).
  -- The fit-width layout scrolls continuously, so its bar does too: the
  -- document is measured in text rows (pages counted equal, which is exact
  -- for the usual one-size document and O(1) on a thousand pages), the
  -- thumb is the view's share of it.
  | pageStripOn ed, cfgScrollBarV (edConfig ed), Just (_, _, g, a, _) <- stripState ed =
      let lo = computeLayout ed
          h = loTextHeight lo
          rowPx = fromIntegral (sgViewH g) / fromIntegral (max 1 h) :: Double
          unit = fromIntegral (St.pageHeightPx g (fst a) + sgGap g)
          total = max (h + 1) (round (fromIntegral (sgPages g) * unit / max 1 rowPx))
          -- scaled so the thumb meets the bottom exactly at the document's end
          end = max 1e-9 (St.anchorFraction g (St.maxAnchor g))
          win = round (min 1 (St.anchorFraction g a / end) * fromIntegral (total - h))
      in if h > 0 then Just (loCols lo - 1, loTextTop lo, h, total, max 0 (min (total - h) win)) else Nothing
  | pageViewOn ed, cfgScrollBarV (edConfig ed), Just pv <- edPageView ed =
      let lo = computeLayout ed
          h = loTextHeight lo
      in if pvPages pv > 1 && h > 0
           then Just (loCols lo - 1, loTextTop lo, h, pvPages pv * h, (pvPage pv - 1) * h)
           else Nothing
  | not (cfgScrollBarV (edConfig ed)) = Nothing
  | otherwise =
      let lo = computeLayout ed
          h = loTextHeight lo
          bar total win
            | total > h = Just (loCols lo - 1, loTextTop lo, h, total, win)
            | otherwise = Nothing
      in if searchViewActive ed
           then case edSearch ed of
                  Just ss -> bar (length (S.resultRows ss)) (ssTop ss)
                  Nothing -> Nothing
           else case edCsv ed of
             Just v  -> bar (Csv.nRows v) (csvTop v)
             -- The folder view scrolls by tile rows: one track's worth of
             -- rows per tile row ('scrollBarTo' maps a click back the same way).
             Nothing | Just dv <- edDirView ed ->
               let g = dirGrid ed dv
                   rowsAll = (DV.dvShownCount dv + DV.grCols g - 1) `div` DV.grCols g
               in if rowsAll > DV.grRows g
                    then Just (loCols lo - 1, loTextTop lo, h, max (h + 1) (rowsAll * h `div` max 1 (DV.grRows g)), DV.dvTop dv * h `div` max 1 (DV.grRows g))
                    else Nothing
             Nothing -> case edRtf ed of
               -- The formatted view scrolls over laid-out rows, which is
               -- exactly what the bar measures here (no wrapped-line proxy
               -- needed: the layout already is the visual rows).
               Just rd -> bar (Rtf.rtfLineCount rd) (rdTop rd)
               Nothing -> case edPdf ed of
                 Just pd -> bar (Pdf.pdfLineCount pd) (pdTop pd)
                 Nothing -> bar (lineCount (edBuffer ed)) (edTop ed)

-- | Thumb placement within a bar: @(thumbTop, thumbLen)@ for a @h@-row track
-- showing a @total@-row document scrolled to @win@.
scrollThumb :: Int -> Int -> Int -> (Int, Int)
scrollThumb h total win =
  let thumbLen = max 1 (min h (h * h `div` max 1 total))
      maxTop = max 1 (total - h)
      pos = (win * (h - thumbLen) + maxTop `div` 2) `div` maxTop
  in (max 0 (min (h - thumbLen) pos), thumbLen)

-- | Map a click at track offset @rel@ back to a window start (the inverse of
-- 'scrollThumb', so clicking where the thumb would be for row N goes to N).
scrollTrackTarget :: Int -> Int -> Int -> Int
scrollTrackTarget h total rel =
  let thumbLen = max 1 (min h (h * h `div` max 1 total))
      denom = max 1 (h - thumbLen)
      maxTop = max 0 (total - h)
  in max 0 (min maxTop (rel * maxTop `div` denom))

-- | The horizontal scrollbar for the plain-text view, when its content
-- overflows the visible width (or is already scrolled sideways):
-- @(row, x0, trackWidth, totalWidth, offset)@. The bar lives on 'loHBarRow',
-- spanning the scrollable region — which starts at 'loTextLeft' (so it excludes
-- the sidebar and gutter) and stops one column short of the vertical bar's
-- reserved rightmost column ('loVBarW'), or runs to the last column when the
-- vertical bar is disabled. @offset@ is 'edLeft' (already display-cell
-- granular) and @totalWidth@ is the widest display width among the currently
-- visible buffer lines. That widest-line figure is an approximation, the
-- horizontal analogue of the vertical bar's buffer-lines-as-visual-rows proxy:
-- a line longer than 4096 chars contributes its plain character count instead
-- of a tab-expanded display width, so a megabyte-long minified line can't
-- dominate a frame. 'scrollThumb'/'scrollTrackTarget' are reused for the thumb
-- math (orientation-agnostic: track width plays @h@, total width plays @total@,
-- offset plays @win@).
hScrollBarInfo :: Editor -> Maybe (Int, Int, Int, Int, Int)
hScrollBarInfo ed = case loHBarRow lo of
  Nothing               -> Nothing
  Just row | Just v <- edCsv ed ->
    -- CSV: the row-number gutter is pinned, so the bar spans only the
    -- scrollable column region. Everything is measured in display cells (each
    -- column costs its effective width + 1 for the trailing separator); the
    -- offset carries the sub-column 'csvXOff'. Viewport mirrors 'csvViewportFor'.
    let gut        = csvGutterWidthFor v
        x0         = loContentLeft lo + gut
        trackWidth = loCols lo - loVBarW lo - x0
        effs       = Csv.columnWidths v
        viewport   = max 1 (loCols lo - loContentLeft lo - gut - loVBarW lo)
        totalWidth = sum (map (+ 1) effs)
        offset     = sum (map (+ 1) (take (csvLeft v) effs)) + csvXOff v
    in if trackWidth >= 1 && (totalWidth > viewport || offset > 0)
         then Just (row, x0, trackWidth, totalWidth, offset)
         else Nothing
  Just _ ->
    let tabw     = tabWidthOf ed
        top      = edTop ed
        h        = loTextHeight lo
        lastLine = min (lineCount (edBuffer ed) - 1) (top + h - 1)
        widest   = maximum (0 : [ lineDispWidth tabw (getLine' i (edBuffer ed))
                                | i <- [top .. lastLine] ])
    in hScrollBarInfoFor ed lo widest
  where lo = computeLayout ed

-- | Display width of one buffer line, matching the 4096-char cap used by
-- 'hScrollBarInfo' so a megabyte-long minified line cannot dominate a frame.
lineDispWidth :: Int -> Text -> Int
lineDispWidth tabw ln
  | T.length ln > 4096 = T.length ln
  | otherwise          = colToDisplay tabw (T.length ln) ln

-- | Horizontal scrollbar geometry for plain-text mode given a precomputed
-- @widest@ visible line display width. Shared by 'hScrollBarInfo' and
-- "Cmedit.Render"'s cached renderer so the thumb math is never duplicated.
hScrollBarInfoFor :: Editor -> Layout -> Int -> Maybe (Int, Int, Int, Int, Int)
hScrollBarInfoFor ed lo widest = case loHBarRow lo of
  Nothing -> Nothing
  Just row ->
    let x0         = loTextLeft lo
        trackWidth = loCols lo - loVBarW lo - x0
        viewport   = loTextWidth lo
        totalWidth = max (edLeft ed + viewport) widest
    in if trackWidth >= 1 && (totalWidth > viewport || edLeft ed > 0)
         then Just (row, x0, trackWidth, totalWidth, edLeft ed)
         else Nothing

------------------------------------------------------------------------------
-- File explorer panel geometry

-- Default expanded width of the explorer panel (cells), before clamping.
defaultExplorerWidth :: Int
defaultExplorerWidth = 30

-- Narrowest the panel may be dragged before it should collapse instead.
minExplorerWidth :: Int
minExplorerWidth = 16

-- | Current on-screen width (cells) of the explorer sidebar: 0 when no folder
-- is open, 1 when collapsed to a strip, else the clamped expanded width. The
-- rightmost column is the draggable divider.
sidebarWidth :: Editor -> Int
sidebarWidth ed = case edExplorer ed of
  Nothing -> 0
  Just _
    | edExpCollapsed ed -> min 1 (max 0 (cols - 1))
    | otherwise         -> min (max 1 (cols - 8)) (clampExplorerWidth (edSize ed) (edExpWidth ed))
  where (_, cols) = edSize ed

-- Keep an expanded width within sensible bounds for the terminal size, leaving
-- room for the text area.
clampExplorerWidth :: (Int, Int) -> Int -> Int
clampExplorerWidth (_, cols) w =
  let maxw = max minExplorerWidth (cols - 20)
  in max minExplorerWidth (min maxw w)

-- Visible tree rows in the panel (height minus the one-row header).
explorerTreeHeight :: Editor -> Int
explorerTreeHeight ed = max 1 (loTextHeight (computeLayout ed) - 1)

-- Column of the close (✕) button on the panel header, and the collapse («).
explorerCloseCol :: Layout -> Int
explorerCloseCol lo = loContentLeft lo - 2

explorerCollapseCol :: Layout -> Int
explorerCollapseCol lo = loContentLeft lo - 4

-- | The open workspace folder, if there is one.
explorerRoot :: Editor -> Maybe FilePath
explorerRoot ed = fnPath . brRoot <$> edExplorer ed

-- Display name for the open folder (its base name, or the path for the FS root).
explorerRootName :: Editor -> String
explorerRootName ed = case edExplorer ed of
  Nothing -> ""
  Just br -> let p = fnPath (brRoot br); nm = takeFileName p in if null nm then p else nm

-- | The decoration for a file path, if a document for it is open: whether it is
-- the active document, has unsaved edits, and/or changed on disk. Used by the
-- explorer panel to mark open/dirty/stale files.
fileMarkFor :: Editor -> FilePath -> Maybe FileMark
fileMarkFor ed path
  | edPath ed == Just path = Just (FileMark True (edModified ed) (edDiskChanged ed))
  | otherwise = firstJust (map fromDoc (edBefore ed ++ edAfter ed))
  where
    fromDoc d
      | docPath d == Just path = Just (FileMark False (docModified d) (docDiskChanged d))
      | otherwise              = Nothing

firstJust :: [Maybe a] -> Maybe a
firstJust = foldr orElse Nothing where orElse (Just x) _ = Just x; orElse Nothing y = y

------------------------------------------------------------------------------
-- Background file loading (spinner shown while a big file loads off-thread)

-- | Braille spinner frames cycled by the driver's tick while loading.
spinnerFrames :: [Char]
spinnerFrames = "\x280b\x2819\x2839\x2838\x283c\x2834\x2826\x2827\x2807\x280f"

-- | Enter the "loading" state for a file (shows the spinner overlay). The name
-- is what is displayed; the frame counter starts at 0.
beginLoading :: String -> Editor -> Editor
beginLoading name ed = ed { edLoading = Just (name, 0), edStatus = "" }

-- | Advance the spinner animation one frame (driver tick).
-- | Advance the About-box wordmark animation one frame (a no-op once it has
-- settled, so the event loop's tick timer stops re-arming).
tickAbout :: Editor -> Editor
tickAbout ed
  | aboutAnimating ed = ed { edAboutTick = edAboutTick ed + 1 }
  | otherwise         = ed

-- | The About dialog is open and its animation has not finished yet.
aboutAnimating :: Editor -> Bool
aboutAnimating ed =
  maybe False ((== DKAbout) . dlgKind) (edDialog ed) && edAboutTick ed < aboutTotalFrames

tickLoading :: Editor -> Editor
tickLoading ed = case edLoading ed of
  Just (nm, f) -> ed { edLoading = Just (nm, f + 1) }
  Nothing      -> ed

-- | Leave the loading state (the load finished or failed).
endLoading :: Editor -> Editor
endLoading ed = ed { edLoading = Nothing }

-- | Hard cap on the size of a file we will open. Larger files are refused (they
-- can't be edited without hanging / exhausting memory). Binary files of any size
-- are refused separately by 'Cmedit.TextBuffer.looksBinary'.
maxOpenBytes :: Integer
maxOpenBytes = 100 * 1024 * 1024

-- | At or above this size a file shows its size in the explorer tree.
sizeLabelThreshold :: Integer
sizeLabelThreshold = 1024 * 1024

-- | Compact byte size for the explorer tree, e.g. @"512"@, @"3K"@, @"52M"@,
-- @"1.2G"@ (kept to at most 4 characters).
shortSize :: Integer -> String
shortSize n
  | n < 1024            = show n
  | n < 1024 * 1024     = show (n `div` 1024) ++ "K"
  | n < 1024*1024*1024  = mag (1024*1024) "M"
  | otherwise           = mag (1024*1024*1024) "G"
  where
    mag unit suf =
      let whole = n `div` unit
          tenth = (n * 10 `div` unit) `mod` 10
      in if whole < 10 then show whole ++ "." ++ show tenth ++ suf
                       else show whole ++ suf

-- | Human-readable byte size for messages, e.g. @"52.4 MB"@.
humanSize :: Integer -> String
humanSize = FO.humanSize

------------------------------------------------------------------------------
-- Effects

data Effect
  = EffCopy !Text          -- ^ Place text on the system clipboard.
  | EffPaste               -- ^ Request the clipboard contents (driver replies via 'applyPaste').
  | EffPasteMenu !Int !Int -- ^ Read the clipboard for a Paste menu anchored at (row, col); driver replies via 'pasteMenuReady'.
  | EffSaveTo !FilePath    -- ^ Write the buffer to a path.
  | EffOpen !FilePath      -- ^ Load a file (driver replies via 'setLoaded' or 'setError').
  | EffOpenMany ![FilePath]
    -- ^ Open a bounded batch of files sequentially through the driver's queue
    --   so async 'JLoad' jobs do not cancel one another.
  | EffCancelOpenQueue
    -- ^ Stop opening any remaining files queued by 'EffOpenMany' (Esc while loading).
  | EffRevert !FilePath    -- ^ Reload a file in place, discarding edits (driver replies via 'revertLoaded').
  | EffStatFile !FilePath  -- ^ Stat a path to refresh the stale-on-disk flag (driver replies via 'noteDiskMtime').
  | EffSetTitle !String    -- ^ Update the terminal title.
  | EffBell                -- ^ Ring the terminal bell.
  | EffBrowse !(Maybe FilePath) -- ^ Open the file browser near a path (driver replies via 'startBrowser').
  | EffListDir !FilePath   -- ^ List a directory for the browser (driver replies via 'browserLoaded').
  | EffExplorerOpen !FilePath -- ^ Open a directory as the workspace folder (driver replies via 'explorerStart').
  | EffExplorerList !FilePath -- ^ List a directory for the explorer panel (driver replies via 'explorerLoaded').
  | EffExplorerReveal !FilePath
    -- ^ Expand ancestors under the explorer root and select a path (without
    --   taking focus), when an ancestor directory is not yet loaded in the tree.
  | EffDirPeek !Int !FilePath
    -- ^ List a folder's names for the folder view's path field or a
    --   breadcrumb list (plan 0050, section 3): the driver replies via
    --   'dirPeekLanded' with the generation, which drops a stale answer.
  | EffDirResolve !ResolveFor !Int !FilePath
    -- ^ Where does this typed path lead (a folder, a file, nothing)? Replied
    --   via 'dirResolved', by generation.
  | EffDirViewList !FilePath !Bool
    -- ^ List a folder for the folder view (driver replies via 'dirViewLoaded');
    --   the flag asks for the folder to be revealed and selected in the
    --   explorer too, when it is open and the folder is under its root.
  | EffCreatePath !FilePath   -- ^ Create a file (or, with a trailing @/@, a directory); the driver refreshes the explorer.
  | EffRenamePath !FilePath !FilePath -- ^ Rename/move a file or directory on disk.
  | EffDeletePath !FilePath   -- ^ Delete a file (or a directory recursively).
  | EffDeletePaths ![FilePath] -- ^ Delete multiple files or directories (recursively) and refresh once.
  | EffDuplicatePath !FilePath -- ^ Copy a file beside itself under a free 'duplicateName'.
  | EffInlineCommit !InlineCommit -- ^ Rename or create what a folder view's inline name edit says (plan 0050, section 5); the driver answers with 'Cmedit.Editor.inlineCommitted' or 'inlineRefused'.
  | EffPlanFileOp !OpMode ![FilePath] !FilePath !Bool
    -- ^ Move or copy these paths into a folder (plan 0050): the driver looks
    --   at the destination and replies via 'fileOpPlanned' with the plan
    --   (the flag: it came from a cut clipboard).
  | EffRunFileOp !Int !Plan
    -- ^ Carry out an answered plan as background run @n@; progress and the
    --   result come back through 'fileOpProgress' / 'fileOpFinished'.
  | EffCancelFileOp !Int  -- ^ Ask run @n@ to stop (cooperatively; its report says what was done).
  | EffXferDownload ![FilePath] !String
    -- ^ Send these files and folders to the terminal's computer, into that
    --   folder there (kitty file transfer, plan 0051; driver replies via
    --   'xferStatus' and 'xferDone').
  | EffXferUpload ![String] !FilePath
    -- ^ Fetch these paths from the terminal's computer into this folder.
  | EffXferCancel             -- ^ Cancel the running transfer (Esc).
  | EffXferDropCheck ![String] !FilePath
    -- ^ A paste of absolute paths in the folder view: if none exists here,
    --   offer to upload them into the folder ('xferDropOffer').
  | EffStopSearch !Int
  | EffStartSearch !SearchReq -- ^ Kick off a background workspace search (driver streams results back).
  | EffFindDefs !DefReq    -- ^ Kick off a background go-to-definition scan (driver streams sites back via 'defFound'/'defDone').
  | EffStopQuick
  | EffQuickOpen !Int !FilePath -- ^ Start a quick-open file walk (gen, root); driver replies via 'quickOpenSeed'/'quickFilesFound'/'quickDone'.
  | EffReplaceOnDisk !ReplaceReq -- ^ Rewrite closed files on disk for a large Replace All (driver replies via 'replaceDone').
  | EffStageReplace !ReplaceReq -- ^ Open the closed files, apply the replacement in-buffer (unsaved), reveal them (driver replies via 'stageReplaceDone').
  | EffSaveAll               -- ^ Save every open document that has unsaved changes (driver replies via 'savedAll').
  | EffOpenUrl !String       -- ^ Open a URL in the system browser (fire-and-forget; driver reports a missing opener via 'setError').
  | EffSaveConfig !Config    -- ^ Write the user config file (comment-preserving) and report via the status line.
  | EffDetectLinters         -- ^ Re-probe which linters are installed (driver replies via 'lintersDetected').
  | EffPagerFill !FilePath !Int !Int
      -- ^ Read @count@ lines of a paged (too-large-to-load) file starting at a
      --   line number, for the read-only viewer (driver replies via
      --   'pagerFilled'). Bounded by construction — a few screens — so this is
      --   a seek and a short read, not a file slurp.
  | EffLintNow               -- ^ Run an immediate lint pass of the active document, save-time tools included (driver runs 'lintRequest' True and replies via 'lintResults'); emitted on save completion / settings change.
  | EffSaveAs !FilePath
    -- ^ Save As was confirmed with this path. Whether the path already exists
    -- is the driver's to find out: it answers with 'askOverwrite' when the
    -- save would replace some /other/ file, and 'saveAsTo' when it would not.
  | EffExportTo !FilePath !Text
    -- ^ Write this text to this path: what Save As means in a view that has no
    -- buffer to save. Distinct from 'EffSaveTo' on purpose — that one writes
    -- /the document/ and marks it saved at the path it wrote, and neither is
    -- right here. An export is a copy of what is on screen; the workbook (or
    -- PDF, or e-book) it came from stays exactly where it was, unmodified and
    -- still the open document.
  | EffDropJournals ![FilePath]
    -- ^ Delete these journal files (names, not paths — the directory is the
    -- driver's). Emitted by the recovery dialog's Discard button. Routine
    -- removal — a save, a close, a document edited back to unmodified — needs
    -- no effect: the driver derives the set of journals that /should/ exist
    -- from the editor after every batch ('journalableDoc') and deletes the
    -- rest, so no save or close path can forget to say so.
  | EffAdoptJournals ![FilePath]
    -- ^ Take responsibility for these existing journal files: the recovery
    -- dialog's Recover button, whose documents are now open and modified.
    -- Until a journal is adopted the driver will not delete it, which is
    -- exactly what "Keep for later" means — it emits nothing at all.
  | EffListSessions
    -- ^ Re-read the session directory for the File menu's recent-sessions
    -- section (driver replies via 'sessionsListed'). One @listDirectory@ and at
    -- most 'sessionDirMax' small parses; the summaries carry no file list, so
    -- the restore re-reads the session at the moment it acts.
  | EffRestoreSession !FilePath
    -- ^ Restore the session in this file /onto the live editor/: open its
    -- folder, open its files (already-open paths switch rather than duplicate),
    -- seat the recorded cursors, then run the changed-files comparison. A
    -- driver round trip rather than a pure toggle, because restoring is file IO
    -- by definition — and it runs the same code path as the startup restore.
    -- It adds; it never closes, so it needs no unsaved-changes prompt.
  | EffImageOut !ImageOut
    -- ^ Flatten the active picture's annotations into its pixels and write
    -- the result: to a file as PNG or JPEG, or to the clipboard as PNG. A
    -- driver job (render, encode, write); the driver replies via
    -- 'imageWritten'. Not 'EffSaveTo', which writes a text buffer, nor
    -- 'EffExportTo', which writes text.
  | EffImageOutCancel !Int
    -- ^ Esc while picture write (or crop) @n@ runs: stop it, if it has not
    -- started writing yet (the driver answers 'imageOutCancelled' or, once
    -- the file or the clipboard is being written, 'imageOutCancelLate'). A
    -- cancelled write never touches the file; a cancelled crop is never
    -- applied.
  | EffCropImage !CropReq
    -- ^ Apply a crop to the active picture: flatten its annotations into
    -- its pixels and cut the frame out of them, on a driver job (it is a
    -- pass over every pixel). The driver replies via 'cropResult' with the
    -- new base picture. Input is held meanwhile ('edImageBusy'), Esc cancels
    -- (through 'EffImageOutCancel', the same number space as writes).
  | EffRetouchImage !RetouchReq
    -- ^ Apply a clone/heal/spot stroke to the active picture's base pixels
    -- on a driver job ('applyRetouch'). The driver replies via 'retouchDone'
    -- with @(beforePatch, afterPatch)@. Input is held meanwhile and Esc cancels.
  | EffTransformImage !TransformReq
    -- ^ Apply a whole-picture turn, flip or resize on a driver job. The
    -- driver replies via 'transformDone' with the new base picture. Input is
    -- held meanwhile and Esc cancels.
  | EffUndoStep !UndoReq
    -- ^ Execute heavy pixel work for an undo or redo step (large turn or
    -- patch application) on a cancellable driver job. Replies via
    -- 'undoStepDone'.
  | EffContainerView !FilePath !Bool
    -- ^ Re-read a ZIP container into the other of its two views and install it
    -- over the active document: 'True' for the archive listing, 'False' for
    -- the rendered document. Reading is IO and the file is on disk either way,
    -- so this is a round trip rather than a pure toggle — which also means the
    -- driver re-sniffs, and a container that has since become unreadable
    -- lands on the listing by the usual fallback rather than by a special case.
  -- The terminal panel (plan 0046). Terminals are addressed by 'tmId'; the
  -- driver keeps one pseudo-terminal per id and drops anything addressed
  -- to an id it no longer has.
  | EffTermSpawn !Int !FilePath !FilePath !(Int, Int)
    -- ^ Start terminal @id@: the program (empty: @$SHELL@, else @/bin/sh@)
    -- in a directory (empty: cmedit's own) on a grid of (rows, cols). The
    -- driver answers 'termSpawned' or 'termSpawnFailed', then streams the
    -- child's output through 'termOutput' and its end through 'termExited'.
  | EffTermWrite !Int !BS.ByteString   -- ^ Bytes for terminal @id@'s child (keys, pastes, emulator replies).
  | EffTermResize !Int !(Int, Int)     -- ^ The grid of terminal @id@ is now (rows, cols): tell the pty.
  | EffTermSignal !Int !PtySignal      -- ^ Signal terminal @id@'s foreground job.
  | EffTermClose !Int                  -- ^ Hang terminal @id@ up and forget it (its tab is already gone).
  | EffTermBusy !TermAsk
    -- ^ Ask which live terminals are running a command (their foreground
    -- process group is not the shell's) before a quit or a close; the
    -- driver answers 'termBusyAnswer' with their ids.
  | EffHostSplit !FilePath
    -- ^ Ask the terminal cmedit runs in (tmux, zellij, WezTerm, kitty,
    -- Windows Terminal) to split its window and start a shell in this
    -- directory; the driver reports what happened on the status line.
  | EffTermMarks !Int ![(Int, ShellMark)]
    -- ^ Shell-integration marks of terminal @id@, with their absolute
    -- lines, in stream order. The pure side has no clock: the driver stamps
    -- them (sampling the process tree first when a command is ending) and
    -- answers 'Cmedit.EditorTerm.termMarks'.
  | EffTermReport
    -- ^ The Terminal Activity report was opened, or its terminals changed:
    -- regenerate it now ('Cmedit.EditorTerm.reportRefresh' with the
    -- driver's clock) rather than at the next tick.
  | EffTermNotify !Text !Bool
    -- ^ A long command ended. The text, and whether the status bar already
    -- shows it (the panel was hidden or without the keys). The driver adds
    -- the desktop notification, and the status line when it was not shown,
    -- only while the window is unfocused.
  | EffTermSample !Int
    -- ^ Sample terminal @id@'s process tree now (a signal was sent: what
    -- it did should show without waiting for the timer).
  -- The panel's coupling to the editor (plan 0046 §6, phase H2).
  | EffCtlReply !Int !CtlResp !Bool
    -- ^ Answer control-socket connection @n@ (a @cmedit@ inside a
    -- terminal); with 'True' the driver closes it after.
  | EffTermLink !LinkReq
    -- ^ Resolve a link in a terminal's output against its directory: the
    -- driver answers a hover with 'termLinkResolved' and opens what an
    -- open names ('openMatch' for a file, the browser for a URL).
  | EffTermErrors !Bool !Int !(Maybe Text) !FilePath ![TermErr]
    -- ^ Locations read from terminal @id@'s output (the command, its
    -- directory): the driver keeps those naming a file that exists (at most
    -- 'maxErrPaths' distinct paths are looked at), made absolute, and
    -- answers 'termErrorsResolved'. 'True': the user asked (Terminal ▸
    -- Errors from Output), so finding no file says so; 'False': the scan
    -- after a command finished, which never touches the status line for
    -- nothing found.
  | EffFilter !Int !String !Text !FilePath
    -- ^ Filter Selection Through Command: generation, the command (run by
    -- the system shell), the text for its standard input, the directory;
    -- the driver answers 'filterDone' off the main thread.
  deriving (Show)

-- | What an 'EffTermBusy' question is for.
data TermAsk
  = AskQuit          -- ^ Exit: confirm when anything is running.
  | AskClose !Int    -- ^ Close this terminal: confirm when it is running something.
  deriving (Eq, Show)

-- | Where 'EffImageOut' sends the picture.
data ImageTarget
  = ToFile !FilePath !SaveFmt !Bool
    -- ^ Path, format, and whether the document becomes that file (Save As)
    -- rather than a save to its own path.
  | ToClipboard
  deriving (Eq, Show)

-- | One picture write: where, the picture model it is of (its epoch: a
-- Revert or a crop in between makes a new one), and the picture it contains
-- (its base's crop id and its annotations' ids, 'savedKey': they become the
-- saved point when it lands).
data ImageOut = ImageOut
  { imoTarget :: !ImageTarget
  , imoEpoch  :: !Int
  , imoState  :: !(Int, Seq Int)
  , imoReq    :: !Int
    -- ^ This request's number ('edImageReq'). Only a result carrying the
    -- number 'edImageBusy' waits for is applied: one for a cancelled or an
    -- earlier request is dropped, never mistaken for the current one.
  } deriving (Eq, Show)

-- | One crop to apply ('EffCropImage'): the request number (shared with
-- picture writes: 'edImageBusy' waits for it), the picture model it is of,
-- the frame (as it shows: 'cropEffective', in source pixels), and what to do
-- once it is applied (the action that asked for it: Save, Save As, Copy, or
-- leaving the mode; 'Nothing' for Apply itself).
data CropReq = CropReq
  { crReq   :: !Int
  , crEpoch :: !Int
  , crFrame :: !Frame
  , crThen  :: !(Maybe MenuAction)
  } deriving (Eq, Show)

-- | One retouch stroke to apply ('EffRetouchImage'): shares the request
-- number space and busy gate ('edImageBusy') with writes and crops.
data RetouchReq = RetouchReq
  { rtReq       :: !Int
  , rtEpoch     :: !Int
  , rtBrush     :: !Brush          -- ^ Brush in full-resolution source pixels (driver divides by 'idDen').
  , rtPts       :: ![Pt]           -- ^ Stroke polyline in full-resolution source pixels, drawing order.
  , rtOp        :: !RetouchOp      -- ^ Op with offset in full-resolution source pixels.
  , rtLabel     :: !StepLabel      -- ^ 'LblClone' or 'LblHeal'.
  , rtCommitSrc :: !(Maybe RetouchSrc) -- ^ Aligned source committed to 'adSrc' only when the stroke lands.
  } deriving (Eq, Show)

-- | A retouch stroke drawn while an earlier retouch job was still running,
-- queued to run next once the in-flight job lands.
data QueuedRetouch = QueuedRetouch
  { qrBrush     :: !Brush
  , qrPts       :: ![Pt]
  , qrOp        :: !RetouchOp
  , qrLabel     :: !StepLabel
  , qrCommitSrc :: !(Maybe RetouchSrc)
  } deriving (Eq, Show)

-- | Maximum number of retouch strokes queued behind an in-flight retouch job.
maxRetouchQueue :: Int
maxRetouchQueue = 8

-- | Is the active busy job a retouch stroke (so rapid follow-up strokes can
-- draw and queue behind it)?
isRetouchBusy :: Editor -> Bool
isRetouchBusy ed =
  case (edImageBusy ed, edRetouchBusy ed) of
    (Just b, Just r) -> ibReq b == rtReq r
    _                -> False

-- | The effective retouch source after any in-flight and queued retouch
-- strokes land (without mutating 'adSrc' prematurely before they succeed).
effectiveRetouchSrc :: Editor -> Maybe RetouchSrc
effectiveRetouchSrc ed = case Seq.viewr (edRetouchQueue ed) of
  _ Seq.:> lastQ -> qrCommitSrc lastQ
  Seq.EmptyR -> case edRetouchBusy ed of
    Just r | isRetouchBusy ed -> rtCommitSrc r
    _                         -> activeAnno ed >>= adSrc

-- | One whole-picture transform to apply ('EffTransformImage'): turn, flip,
-- or resize, sharing the request number space and busy gate.
data TransformReq = TransformReq
  { trReq     :: !Int
  , trEpoch   :: !Int
  , trOp      :: !TransformOp
  , trFlatten :: !Bool         -- ^ Flatten committed annotations into the base first.
  } deriving (Eq, Show)

-- | One heavy undo or redo step to run on a background job ('EffUndoStep').
data UndoReq = UndoReq
  { urReq    :: !Int
  , urEpoch  :: !Int
  , urIsUndo :: !Bool
  , urLabel  :: !StepLabel
  , urWork   :: !UndoWork
  } deriving (Show)

-- | A picture write in progress ('edImageBusy').
data ImageBusy = ImageBusy
  { ibReq  :: !Int    -- ^ The request it waits for ('imoReq').
  , ibNote :: !Text   -- ^ What the status bar says meanwhile.
  } deriving (Eq, Show)

-- | What the driver did with an encoded picture ('EffImageOut').
data ImageWritten
  = WroteFile !Int !(Maybe DiskTime)  -- ^ Bytes written, the file's new mtime.
  | WroteClipboard !ImageCopyOutcome  -- ^ What the clipboard helper said.
  deriving (Show)

-- | The closed-file part of a workspace Replace All: which files to rewrite on
-- disk (open files are edited in their buffers by the pure layer first).
data ReplaceReq = ReplaceReq
  { rrGen       :: !Int
  , rrTerm      :: !Text
  , rrRepl      :: !Text
  , rrCase      :: !Bool
  , rrWord      :: !Bool
  , rrRegex     :: !Bool
  , rrPaths     :: ![FilePath]  -- ^ closed files to rewrite on disk.
  , rrOpenCount :: !Int         -- ^ occurrences already replaced in open buffers (for the summary).
  } deriving (Show)

noEff :: Editor -> (Editor, [Effect])
noEff e = (e, [])

-- | Is this a CSV/TSV file (by extension)?
isCsvPath :: FilePath -> Bool
isCsvPath p = map toLower (takeExtension p) `elem` [".csv", ".tsv"]

isCsvFile :: Editor -> Bool
isCsvFile ed = maybe False isCsvPath (edPath ed)

-- | Is this a Rich Text Format file (by extension)? RTF is text, so the file
-- opens and edits as its markup like any other; the extension is what decides
-- whether the formatted view is offered for it.
isRtfPath :: FilePath -> Bool
isRtfPath p = map toLower (takeExtension p) == ".rtf"

-- | Is this an e-book? Used to pick the /unit/ a workspace search reports a
-- match in: a spine chapter rather than a paragraph number.
isEpubPath :: FilePath -> Bool
isEpubPath p = map toLower (takeExtension p) == ".epub"

isRtfFile :: Editor -> Bool
isRtfFile ed = maybe False isRtfPath (edPath ed)

-- | Is this a ZIP-based archive (by extension)? Archives are /detected/ by
-- magic bytes ("Cmedit.Zip"), so this is not what opens the listing view; it
-- is the cheap by-name test for the places that only need a good guess — the
-- explorer's colouring, the listing's syntax lexer, and the Save As seed,
-- which must not offer to overwrite an archive with its own table of contents.
isArchivePath :: FilePath -> Bool
isArchivePath p = drop 1 (map toLower (takeExtension p)) `elem` Zip.archiveExtensions

csvDelimForPath :: FilePath -> Char
csvDelimForPath p = if map toLower (takeExtension p) == ".tsv" then '\t' else ','

csvDelimOf :: Editor -> Char
csvDelimOf ed = maybe ',' csvDelimForPath (edPath ed)

setStatus :: Text -> Editor -> Editor
setStatus s ed = ed { edStatus = s }
-- (never inlined: each inlined copy builds a whole 'Editor', kilobytes of
-- code at every one of its hundreds of call sites: plan 0046 §8)
{-# NOINLINE setStatus #-}

-- | The active document's cursor as a text position (a CSV table maps its
-- current cell back to the underlying text), for recording into the recents.
activeCursorPos :: Editor -> Pos
activeCursorPos ed = case edCsv ed of
  Just v  -> let (l, c) = Csv.cellTextPos v (Csv.csvCurRow v) (Csv.csvCurCol v) in Pos l c
  Nothing -> edCursor ed

docCursorPos :: Document -> Pos
docCursorPos d = case docCsv d of
  Just v  -> let (l, c) = Csv.cellTextPos v (Csv.csvCurRow v) (Csv.csvCurCol v) in Pos l c
  Nothing -> docCursor d

openAbout :: Editor -> Editor
openAbout ed = openDialog (mkAbout aboutText) ed { edAboutTick = 0 }

openHelp :: Editor -> Editor
openHelp ed = openDialog (mkHelp helpDialogText) ed

openDialog :: Dialog -> Editor -> Editor
openDialog d ed =
  let img' = case edImage ed of
        Just idoc | isNothing (idVec idoc), isJust (adHover (idAnno idoc)) ->
          Just idoc { idAnno = annoTouchHover (idAnno idoc) { adHover = Nothing } }
        other -> other
  in ed { edDialog = Just d, edChoiceDrop = Nothing, edFocus = FDialog, edMenu = closedMenu, edImage = img' }

-- Closing a menu returns to the editor (menu actions operate on the document),
-- leaving the search view if it was showing behind the dropdown.
leaveMenu :: Editor -> Editor
leaveMenu ed = ed { edFocus = if termWantsFocus ed then FTerm else FEdit, edMenu = closedMenu, edSearchMode = False }

-- Closing a dialog returns to whatever was underneath it: the search view when a
-- dialog was raised over it (e.g. the Replace All confirmation), the terminal
-- panel when it was raised from there, else the editor.
closeDialog :: Editor -> Editor
closeDialog ed = ed { edDialog = Nothing, edChoiceDrop = Nothing
                    , edDeleteTargets = []
                    , edFocus = if edSearchMode ed then FSearch
                                else if termWantsFocus ed then FTerm else FEdit }

-- | Should keys go back to the terminal panel once an overlay raised from it
-- closes? It had the focus last ('tpFocused') and still shows.
termWantsFocus :: Editor -> Bool
termWantsFocus ed = tpFocused (edTerm ed) && termShowing ed

-- | Is the terminal panel on screen (visible and given rows by the layout)?
termShowing :: Editor -> Bool
termShowing ed = tpVisible (edTerm ed) && loPanelH (computeLayout ed) > 0

-- | The grid the layout gives the terminals: (rows, cols) under the
-- panel's header, the scroll-bar column kept like the document's and the
-- command-mark gutter ('loTermGutter') left of it.
termGridOf :: Layout -> Maybe (Int, Int)
termGridOf lo
  | loPanelH lo < 2 = Nothing
  | otherwise = Just (loPanelH lo - 1, max 1 (loCols lo - loVBarW lo - loTermGutter lo))

------------------------------------------------------------------------------
-- Dialog body layout (shared with the renderer and used for mouse hit-testing)

-- A flat description of the dialog body, one entry per row.
-- A field row carries (fieldIndex, lineWithinField, visibleHeight): a multi-line
-- Find/Replace value occupies 'fieldVisH' consecutive rows and scrolls within
-- them, just like a tall cell in the table view. A 'DRChoice' carries the choice
-- index; a 'DRHeader' carries a section-header label drawn above a choice group.
data DRow
  = DRMsg Text | DRField !Int !Int !Int | DROption Int
  | DRHeader !Text | DRChoice !Int
  | DRNote !Text                  -- ^ A dimmed note line drawn under the preceding 'DRChoice' (a choice's 'chNote').
  | DRBlank
  | DRButtons ![(Int, Text)]      -- ^ One row of buttons: (button index, label) pairs (see 'buttonRows').

-- On-screen height of a field: its line count capped at the table view's cap, so
-- a multi-line value shows up to 'Csv.maxCellLines' rows (taller ones scroll).
fieldVisH :: Field -> Int
fieldVisH f = max 1 (min Csv.maxCellLines (Csv.cellLineCount (fText f)))

dialogRows :: Dialog -> [DRow]
dialogRows d =
  msgRows ++ fieldRows ++ optionRows ++ choiceRows ++ hintRows
    -- A blank line above the buttons, and between wrapped button rows.
    ++ DRBlank : intersperse DRBlank (map DRButtons (buttonRows d))
  where
    msgLines = if T.null (T.strip (dlgMessage d)) then [] else T.splitOn "\n" (dlgMessage d)
    msgRows  = map DRMsg msgLines
    fieldRows = if null (dlgFields d) then []
                else DRBlank : concat
                       [ let h = fieldVisH f in [ DRField i li h | li <- [0 .. h - 1] ]
                       | (i, f) <- zip [0 ..] (dlgFields d) ]
    optionRows = map DROption [0 .. length (dlgOptions d) - 1]
    -- A choice row, optionally preceded by its section header (with a blank
    -- separator above it — except when that header is the very first body row).
    precedes  = not (null msgRows && null fieldRows && null optionRows)
    choiceRows = concat
      [ headerRows i c ++ [DRChoice i] ++ noteRows c | (i, c) <- zip [0 ..] (dlgChoices d) ]
    noteRows c = case chNote c of Just n | not (T.null n) -> [DRNote n]; _ -> []
    headerRows i c = case chHeader c of
      Nothing -> []
      Just h  -> [ DRBlank | precedes || i > 0 ] ++ [DRHeader h]
    -- One contextual-help line for the focused choice, below the rows.
    hintRows = case focusedChoice d of
      Just ci | ci < length (dlgChoices d)
              , let ht = chHint (dlgChoices d !! ci)
              , not (T.null ht) -> [DRMsg ht]
      _ -> []

-- | The dialog's buttons split into rows: buttons fill a row greedily until
-- adding another would push the drawn width past 'buttonRowMaxW', then wrap.
-- Most dialogs fit one row; the theme picker's six themes plus Cancel don't,
-- and wrapping keeps the box inside an 80-column terminal. Shared by the
-- renderer, mouse hit-testing and 'dialogGeom' so all three agree.
buttonRows :: Dialog -> [[(Int, Text)]]
buttonRows d = go (zip [0 ..] (dlgButtons d))
  where
    go [] = [[]]   -- no buttons still draws one (empty) row, like the old layout
    go bs = case splitRow 0 bs of (row, rest) -> row : if null rest then [] else go rest
    splitRow _ [] = ([], [])
    splitRow w ((i, b) : rest)
      | w > 0 && w + bw > buttonRowMaxW = ([], (i, b) : rest)   -- a lone over-wide button still gets a row
      | otherwise = case splitRow (w + bw + 1) rest of
          (row, more) -> ((i, b) : row, more)
      where bw = T.length b + 4

-- The width cap one button row fills before wrapping ('buttonRows'). Chosen so
-- a wrapped dialog (cap + borders + padding) still fits 80 columns.
buttonRowMaxW :: Int
buttonRowMaxW = 72

-- Row index (within dialogRows) at which field @fi@'s first line is drawn.
fieldRowIndex :: Dialog -> Int -> Int
fieldRowIndex d fi =
  let msgLines = if T.null (T.strip (dlgMessage d)) then [] else T.splitOn "\n" (dlgMessage d)
      above    = sum [ fieldVisH f | f <- take fi (dlgFields d) ]
  in length msgLines + 1 + above   -- +1 for the DRBlank preceding the fields

-- | Derived vertical scroll for a dialog whose body overflows the terminal.
-- Given @visible@ (the number of body rows the box can show — geometry height
-- minus the two border rows), return the top 'dialogRows' index to draw from so
-- the row carrying the focused element stays on screen. Deterministic from
-- @(dlgFocus, rows)@ — the dialog carries no scroll state. Returns 0 when
-- everything fits; otherwise the minimal scroll clamped to
-- @[0, totalRows - visible]@ that keeps the focused row (and, for a focused
-- choice with a note, its note row) visible, and reaches the buttons row when
-- focus is on the buttons. Shared by 'Cmedit.Editor.handleDialogMouse' and the
-- renderer so clicks and drawing agree on the same offset.
dialogScroll :: Int -> Dialog -> Int
dialogScroll visible d
  | visible <= 0 || total <= visible = 0
  | otherwise = max 0 (min maxScroll (min flo desired))
  where
    rows      = dialogRows d
    total     = length rows
    maxScroll = total - visible
    (flo, fhi) = focusSpan d rows
    desired    = max 0 (fhi - visible + 1)

-- The (first, last) 'dialogRows' index that must be visible for the currently
-- focused element: the field's line span, a single option/choice row (plus its
-- note row when present), or the buttons row.
focusSpan :: Dialog -> [DRow] -> (Int, Int)
focusSpan d rows
  | Just b <- focusedButton d = single (indexWhere (isButtonRowOf b))
  | Just ci <- focusedChoice d =
      let i = indexWhere (isChoice ci)
          j = if i + 1 < length rows && isNote (rows !! (i + 1)) then i + 1 else i
      in (i, j)
  | oi >= 0 && oi < length (dlgOptions d) = single (indexWhere (isOption oi))
  | Just fi <- focusedField d =
      let i = indexWhere (isField fi)
          h = fieldVisH (dlgFields d !! fi)
      in (i, i + h - 1)
  | otherwise = (0, 0)
  where
    oi = dlgFocus d - length (dlgFields d)
    single i = (i, i)
    indexWhere p = case [ k | (k, r) <- zip [0 ..] rows, p r ] of
                     (k : _) -> k
                     []      -> max 0 (length rows - 1)
    isButtonRowOf b (DRButtons bs) = any ((== b) . fst) bs
    isButtonRowOf _ _              = False
    isChoice ci (DRChoice j) = j == ci; isChoice _ _ = False
    isOption oi' (DROption j) = j == oi'; isOption _ _ = False
    isField fi' (DRField j 0 _) = j == fi'; isField _ _ = False
    isNote (DRNote _) = True; isNote _ = False

------------------------------------------------------------------------------
-- Choice-row geometry (shared by the renderer and mouse hit-testing).

choiceIndent :: Int
choiceIndent = 2   -- two-space indent before the label

choiceGap :: Int
choiceGap = 3      -- gap between the widest label and the value picker

-- Width of the label column: the widest choice label (so values line up).
choiceLabelColW :: Dialog -> Int
choiceLabelColW d = maximum (0 : map (T.length . chLabel) (dlgChoices d))

-- Width of the value field: the widest value of any choice (sizes the box so
-- no value ever overflows it).
choiceValueColW :: Dialog -> Int
choiceValueColW d =
  maximum (0 : [ T.length v | c <- dlgChoices d, v <- chValues c ])

-- Absolute row, left, height, width and first item, shared with mouse input.
-- The list covers rows inside Settings so opening it never changes scroll.
choiceDropdown :: Editor -> Dialog -> Int -> Maybe (Int,Int,Int,Int,Int)
choiceDropdown ed d ix = do
  guard (dlgKind d == DKSettings)
  ci <- focusedChoice d
  choice <- case drop ci (dlgChoices d) of c:_ -> Just c; _ -> Nothing
  let vals = chValues choice
      (y,x,h,w) = dialogGeom ed d (computeLayout ed)
      row = fst (focusSpan d (dialogRows d)) - dialogScroll (h-2) d
      below = h-3-row
      n = minimum [8,length vals,max row below]
      start = max 0 (min (length vals-n) (ix - n `div` 2))
  guard (vals /= ["off","on"] && ix >= 0 && ix < length vals && n >= 1
         && graphicalChoices ed w h)
  pure (y+1+row+(if below >= n then 1 else -n),x+1,n,w-2,start)

graphicalChoices :: Editor -> Int -> Int -> Bool
graphicalChoices ed w h = case edCellPx ed of
  Just (cw,ch) -> cfgTextRender (edConfig ed) && edGfxKitty ed
    && cw >= 4 && ch >= 8 && w >= 16 && h >= 4 && fitsPixelCap maxMenuPixels (cw*w) (ch*h)
  Nothing -> False

-- On narrow graphical cards keep the clickable controls inside the box.
choiceControlCols :: Int -> Dialog -> Choice -> (Int,Int,Int)
choiceControlCols w d c
  | w >= 16 =
      let end = min close (w-5)
          start = max 3 (end-(close-open))
      in (start,start+2,end)
  | otherwise = cols
  where
    cols@(open,_,close) = choiceCols d c

-- Column offsets of one choice row's value token, relative to the dialog
-- body's inner-left (the renderer's origin), shared with mouse hit-testing:
-- (openGuillemet, valueStart, closeGuillemet). The token @\x2039 value \x203a@
-- is compact and right-aligned to the row's right edge — the \x2039 hugs the
-- value rather than floating at a fixed column, so short values don't leave
-- a gulf inside the guillemets; the \x203a and the value's right edge never
-- move while cycling.
choiceCols :: Dialog -> Choice -> (Int, Int, Int)
choiceCols d c = (open, open + 2, close)
  where
    close = choiceRowWidth d - 1
    open  = close - 3 - curLen
    curLen = case drop (chIx c) (chValues c) of
               (v : _) | chIx c >= 0 -> T.length v
               _                     -> 0

-- Full drawn width of a choice row (indent + label + gap + "\x2039 v \x203a").
choiceRowWidth :: Dialog -> Int
choiceRowWidth d = choiceIndent + choiceLabelColW d + choiceGap + choiceValueColW d + 4

-- (y, x, height, width) of the dialog box on screen.
dialogGeom :: Editor -> Dialog -> Layout -> (Int, Int, Int, Int)
dialogGeom _ d lo =
  let cols = loCols lo; rows = loRows lo
      contentW = maximum (20 : map rowWidth (dialogRows d)
                            ++ [textCells (dlgTitle d) + 2]
                            ++ [aboutCanvasMinW | dlgKind d == DKAbout]
                            ++ [helpCanvasMinW | dlgKind d == DKHelp])
      w = min (cols - 2) (max 30 (contentW + 4))
      rs = dialogRows d
      h = min (rows - 2) (length rs + 2)
      x = (cols - w) `div` 2
      y = max 1 ((rows - h) `div` 2)
  in (y, x, h, w)
  where
    rowWidth (DRMsg m) = textCells m
    rowWidth (DRField i 0 _) = fieldLineWidth (dlgFields d !! i)  -- size once, on line 0
    rowWidth (DRField {})    = 0
    rowWidth (DROption i) = T.length (fst (dlgOptions d !! i)) + 4
    rowWidth (DRHeader h') = T.length h'
    rowWidth (DRChoice _)  = choiceRowWidth d
    rowWidth (DRNote n)    = 2 + choiceIndent + textCells n   -- indented under its choice row
    rowWidth DRBlank = 0
    rowWidth (DRButtons bs) = sum [ T.length b + 4 | (_, b) <- bs ] + 2

-- The field box grows to fit its widest line; longer lines scroll horizontally.
fieldLineWidth :: Field -> Int
fieldLineWidth (Field lbl t _) =
  let widest = maximum (0 : map textCells (T.splitOn (T.pack "\n") t))
  in textCells lbl + 1 + max 20 (widest + 2)

-- The leading blank lines are the canvas the animated wordmark is drawn on
-- (the renderer overlays 'Cmedit.About.aboutFrameCells' there); the version
-- and copyright lines are hand-centred under it.
aboutText :: Text
aboutText = T.intercalate "\n" $
  replicate aboutCanvasH "" ++
  [ ""
  , center ("version " <> versionText)
  , ""
  , "A fast, modeless terminal editor: menus, mouse and"
  , "the real system clipboard, find & replace in files,"
  , "CSV tables and syntax highlighting \x2014 and it saves"
  , "files back exactly as it found them, no surprises."
  , ""
  , center "\x00a9 2026 Benjamin Marsh \x2014 GPL-3.0-only"
  ]
  where center t = T.replicate (max 0 ((51 - T.length t) `div` 2)) " " <> t

-- (from "Cmedit.Help", the same source as @--version@)
versionText :: Text
versionText = T.pack versionNumber

------------------------------------------------------------------------------
-- Search

-- | The search fold. One definition ('Cmedit.Search.normCase'), because it is
-- length-preserving on purpose and a second copy here was not: replace maps
-- offsets found in the folded text back onto the original.
normCase :: Bool -> Text -> Text
normCase = S.normCase

isWordCh :: Char -> Bool
isWordCh c = isAlphaNum c || c == '_'

hasNewline :: Text -> Bool
hasNewline = T.any (== '\n')

-- Collapse newlines to a glyph so a multi-line search term fits the one-line
-- status bar (a raw '\n' would corrupt the rendered row).
flat1 :: Text -> Text
flat1 = T.replace (T.pack "\n") (T.pack "\x21B5")

-- Render a non-negative count with thousands separators (12999 -> "12,999").
groupThousands :: Int -> String
groupThousands n = reverse (intercalate "," (chunk3 (reverse (show (max 0 n)))))
  where chunk3 [] = []
        chunk3 xs = let (a, b) = splitAt 3 xs in a : chunk3 b

------------------------------------------------------------------------------
-- Workspace-wide find / replace (the "Search" view; F4 / F6)
--
-- The panel occupies the main content area (to the right of the explorer, if
-- one is open). It is drawn whenever 'edSearchMode' is set — which stays true
-- while a menu or dialog overlays it, so the menu bar and the Replace All
-- confirmation appear *over* the results; interaction is gated on focus FSearch.
-- 'edSearch' persists across hide/show so opening a result and returning finds
-- the results intact. The
-- directory walk / file reads are IO (in "Cmedit.App"), which streams results
-- back through 'searchSeed' / 'searchFileFound' / 'searchProgress' / 'searchDone'
-- — the same effect/callback round-trip used for the browser and file loads.

-- | Is the search view the active main view (drawn instead of the document)?
-- Keyed off 'edSearchMode' rather than focus, so it stays drawn while a menu or
-- dialog overlays it (menus and confirm dialogs then appear *over* the results).
searchViewActive :: Editor -> Bool
searchViewActive ed = edSearchMode ed && isJust (edSearch ed)

-- | Where focus should land when a panel (explorer, dialog…) hands control back
-- to the main content area: the search view when it is the one showing, else
-- the editor. Focusing FEdit while the search view covers the document would
-- leave keystrokes editing an invisible buffer.
contentFocus :: Editor -> Focus
contentFocus ed = if searchViewActive ed then FSearch else FEdit

-- | Is a background search currently running (used to animate the spinner)?
searchRunning :: Editor -> Bool
searchRunning ed = maybe False ssRunning (edSearch ed)

-- | (top, left, height, width) of the search view's on-screen region.
searchRegion :: Layout -> (Int, Int, Int, Int)
searchRegion lo = (loTextTop lo, loContentLeft lo, loTextHeight lo, max 1 (loCols lo - loContentLeft lo - loVBarW lo))

-- Best-guess root directory to search: the open folder, else the active file's
-- directory, else the current directory (the driver canonicalises it).
guessRoot :: Editor -> FilePath
guessRoot ed = case edExplorer ed of
  Just br -> fnPath (brRoot br)
  Nothing -> case edPath ed of
    Just p  -> takeDirectory p
    Nothing -> "."

-- Relative path of @p@ under canonical root @root@, if it is under it.
relativeTo :: FilePath -> FilePath -> Maybe FilePath
relativeTo root p =
  let r = if "/" `isSuffixOf` root then root else root ++ "/"
  in if r `isPrefixOf` p then Just (drop (length r) p)
     else if root == p then Just (takeFileName p) else Nothing

docText :: Document -> Text
docText = bufferToText LF False . currentBuffer

-- Only at an explicit snapshot boundary. Parked tables also own their
-- contents, while workbook sheets must never replace the original file.
currentBuffer :: Document -> Buffer
currentBuffer d = case docCsv d of
  Just v | isNothing (docSheets d) -> fromText (Csv.csvToText v)
  _ -> docBuffer d

isPlainDoc :: Document -> Bool
-- Note an RTF document counts as plain whichever view it is showing: unlike
-- CSV (whose buffer goes stale) and image/pager/PDF (which have no buffer),
-- the formatted view is derived from a buffer that stays live and
-- authoritative, so workspace replace and the other buffer consumers are
-- correct on it. The view re-derives itself when the buffer moves under it
-- ('refreshRtf').
-- A container-derived formatted view (DOCX, EPUB) is /not/ plain, for the
-- opposite reason: it has no buffer at all.
isPlainDoc d = isNothing (docCsv d) && not (bufferlessImage (docImage d)) && isNothing (docPager d)
                 && isNothing (docPdf d) && isNothing (docSheets d)
                 && not (maybe False Rtf.rtfDerived (docRtf d))

plural :: Int -> String
plural n = if n == 1 then "" else "s"

------------------------------------------------------------------------------
-- Navigation history (Alt+Left / Alt+Right)

maxNavStops :: Int
maxNavStops = 100

-- A jump within the same file only earns a history stop when it moves at
-- least this many lines — F3-stepping through nearby matches shouldn't flood
-- the trail, but Ctrl+End across a big file should be undoable.
navFarLines :: Int
navFarLines = 20

readerCommands :: Editor -> [Cmd.Command]
readerCommands ed
  | editingImage ed || isJust (edDirView ed) = []
  | otherwise = marks ++ zoom
  where
    reader = isJust (edPager ed) || isJust (edImage ed) || isJust (edPdf ed) || isJust (edRtf ed)
    marks | reader, Just path <- edPath ed, not (isPseudoPath path) = Cmd.marks
          | otherwise = []
    zoom | isJust (edImage ed) = Cmd.zoom ++ [Cmd.width]
         | pageViewOn ed = Cmd.zoom
         | otherwise = []

-- Locations use source units and a small offset inside the unit. Searching
-- paragraph starts is logarithmic even on book-length documents.
readingPlace :: Editor -> Maybe Reading.Place
readingPlace ed
  | pageViewOn ed, Just pv <- edPageView ed =
      Just $! if pageStripOn ed
        then Reading.Strip (pvAnchor pv) (fixed (pvOff pv)) (fixed (pvZoom pv)) (fixed (pvPanX pv))
        else Reading.Page (pvPage pv)
  | Just pd <- edPdf ed =
      let page = Pdf.pdfCurrentPage pd
      in Just $! Reading.PdfText page (pdTop pd - Pdf.pdfPageLine page pd)
  | Just rd <- edRtf ed, Just (_,_,_,starts) <- rdCache rd =
      let top = rdTop rd
          findPar !lo !hi
            | lo + 1 >= hi = lo
            | otherwise = let mid = (lo+hi) `div` 2 in
                if Seq.index starts mid <= top then findPar mid hi else findPar lo mid
          i = findPar 0 (Seq.length starts)
      in Just $! Reading.Paragraph (i+1) (top - fromMaybe 0 (Seq.lookup i starts))
  | Just pg <- edPager ed = Just $! Reading.LogLine (pgCursor pg) (pgTop pg) (pgLeft pg)
  | Just im <- edImage ed =
      let (w,h) = imageDims im
          (x,y,a,b) = imageCrop im
      in Just $! Reading.Picture w h x y a b
  | otherwise = Nothing
  where fixed x = round (x * 1000000)

rememberReading :: Editor -> Editor
rememberReading ed
  | Just p <- edPath ed, not (isPseudoPath p), Just loc <- readingPlace ed =
      ed { edReading = Reading.remember p loc (edReading ed) }
  | otherwise = ed

currentStop :: Editor -> NavStop
currentStop ed = case edDirView ed of
  Just dv ->
    let !folder = forceStr (dvPath dv)
        !sel = fmap (forceStr . DV.dePath) (DV.dvSelected dv)
        !nd = NavDir (edDocId ed) folder sel (dvTop dv)
    in NavStop Nothing origin context (Just nd)
  Nothing -> NavStop (edPath ed) (activeCursorPos ed) context Nothing
  where
    context = let !ctx = NavContext (edDocId ed) (edDocSeq ed) (edTop ed) (edLeft ed) (edSelAnchor ed) surface
              in Just ctx
    surface
      | searchViewActive ed, Just ss <- edSearch ed = NavResults (ssGen ss) (ssCursor ss) (ssTop ss)
      | edFocus ed == FExplorer, Just n <- edExplorer ed >>= Br.selectedNode = NavExplorer (fnPath n)
      | edFocus ed == FTerm = NavTerminal
      | Just v <- edCsv ed, isNothing (edSheets ed) =
          NavTable (Csv.csvCurRow v) (Csv.csvCurCol v) (Csv.csvTop v) (Csv.csvLeft v) (Csv.csvSelAnchor v)
      | isJust (edImage ed) || isJust (edPdf ed) || isJust (edRtf ed)
        || isJust (edPager ed) || isJust (edSheets ed) = let !loc = readingPlace ed in NavReader loc
      | otherwise = NavText
    -- (a copy, so a stop never pins the listing it was taken from)
    forceStr str = let !c = foldr seq () str in c `seq` str

-- | Two stops at the same place: the same document position, or the same folder
-- in the same folder view (wherever its selection was).
sameSpot :: NavStop -> NavStop -> Bool
sameSpot a b = case (nsDir a, nsDir b) of
  (Just x, Just y) -> ndDoc x == ndDoc y && ndFolder x == ndFolder y
  (Nothing, Nothing) -> a == b
  _ -> False

-- | Can Back (Forward) go anywhere: is a stop on the trail one it would
-- not skip? (Lights the header's buttons and the Back hint.)
navCanBack, navCanFwd :: Editor -> Bool
navCanBack ed = any (`navStopLive` ed) (edNavBack ed)
navCanFwd ed = any (`navStopLive` ed) (edNavFwd ed)

-- | A stop Back or Forward can still reach: a folder stop while its folder
-- view is open or one can be opened; an untitled stop only from that
-- untitled buffer; a file stop always.
navStopLive :: NavStop -> Editor -> Bool
navStopLive (NavStop _ _ _ (Just nd)) ed =
  (edGfxCaps ed && cfgFolderView (edConfig ed))
  || (isJust (edDirView ed) && (edDocId ed == ndDoc nd || fmap dvPath (edDirView ed) == Just (ndFolder nd)))
  || any (\d -> case docDirView d of
                  Just dv -> docDocId d == ndDoc nd || dvPath dv == ndFolder nd
                  Nothing -> False) (edBefore ed ++ edAfter ed)
navStopLive (NavStop Nothing _ (Just (NavContext ident _ _ _ _ _)) _) ed =
  (edPath ed == Nothing && isNothing (edDirView ed) && edDocId ed == ident)
    || any (\d -> docPath d == Nothing && isNothing (docDirView d) && docDocId d == ident)
           (edBefore ed ++ edAfter ed)
navStopLive (NavStop Nothing _ _ _) ed = isNothing (edPath ed) && isNothing (edDirView ed)
navStopLive _ _ = True

-- | Is Follow Terminal Folder on (a menu's toggle for this session, else
-- the config)?
followTermOn :: Editor -> Bool
followTermOn ed = fromMaybe (cfgFolderFollowTerm (edConfig ed)) (edFollowOn ed)

-- | Push the current location onto the Back trail (dropping the forward
-- trail, like a browser). A stop at the same place as the newest one
-- replaces it, so a folder view's refreshes and re-selections never stack
-- duplicates.
pushNavHere :: Editor -> Editor
pushNavHere ed =
  let cur = currentStop ed
      back = case Seq.viewl (edNavBack ed) of
        s Seq.:< rest | sameSpot s cur -> rest
        _ -> edNavBack ed
  in ed { edNavBack = pushHist maxNavStops cur back, edNavFwd = Seq.empty }

-- | Record the current location before jumping to @(tpath, tpos)@ — but only
-- when the jump is "far" (a different file, or 'navFarLines'+ lines away).
-- Leaving a folder view is always far: every jump from it goes elsewhere.
-- Starting a new jump invalidates the forward trail, like a browser.
pushNavIfFar :: Maybe FilePath -> Pos -> Editor -> Editor
pushNavIfFar tpath tpos ed
  | isJust (edDirView ed) || searchViewActive ed = pushNavHere ed
  | not isFar = ed
  | (s Seq.:< _) <- Seq.viewl (edNavBack ed), s == cur = ed { edNavFwd = Seq.empty }
  | otherwise = ed { edNavBack = pushHist maxNavStops cur (edNavBack ed)
                   , edNavFwd = Seq.empty }
  where
    cur = currentStop ed
    isFar = tpath /= edPath ed
              || abs (posLine tpos - posLine (activeCursorPos ed)) >= navFarLines

------------------------------------------------------------------------------
-- Linting (external-linter diagnostics; the pure spine)

-- | Number of non-lint editing rows in 'Cmedit.EditorEdit.settingsSpec' — the
-- lint rows are appended after them: row 'nEditingSettings' is the master
-- "Linting" switch and rows @nEditingSettings+1 ..@ are one per 'linters'
-- entry, in table order. A Spec test keeps this constant in step with the spec.
nEditingSettings :: Int
nEditingSettings = 28

-- | The 'linters' entry a Settings dialog choice row maps to, if it is a
-- per-linter row (the master switch and the editing rows return 'Nothing').
-- | The first of the terminal panel's Settings rows, after the lint rows
-- (shell, panel height, scrollback, shell integration, key; see
-- 'termSettingsRows').
termSettingsBase :: Int
termSettingsBase = nEditingSettings + 1 + length linters

-- | The terminal rows' choices, shared by 'settingsSpec' (what a row shows)
-- and the hub's @applySettingRow@ (what picking a value sets).
termShellChoices :: [FilePath]
termShellChoices = ["", "bash", "zsh", "fish", "sh"]

termHeightChoices :: [Double]
termHeightChoices = [0.2, 0.25, 0.3, 0.4, 0.5]

termScrollbackChoices :: [Int]
termScrollbackChoices = [1000, 5000, 10000, 50000, 100000]

termNotifyChoices :: [Int]
termNotifyChoices = [0, 5, 10, 30, 60, 300]

termKeyChoices :: [KeySpec]
termKeyChoices = [KSCtrl '`', KSAlt '`', KSCtrl '\\']

-- | Index of the nearest choice (for values set by hand in the config file).
nearestIx :: (a -> Double) -> [a] -> a -> Int
nearestIx f xs x = snd (minimum [ (abs (f c - f x), i) | (i, c) <- zip [0 ..] xs ])

linterForSettingsRow :: Int -> Maybe Linter
linterForSettingsRow i
  | j >= 0 && j < length linters = Just (linters !! j)
  | otherwise                    = Nothing
  where j = i - nEditingSettings - 1

-- | Is a given linter enabled in the config (falling back to its default)?
lintOnOf :: Config -> LinterId -> Bool
lintOnOf cfg lid = maybe (linDefaultOn (linterById lid)) id (lookup lid (cfgLintOn cfg))

-- | The contextual hint and always-visible availability note for a per-linter
-- Settings row, derived from the detected availability. Built by 'mkSettings'
-- and refreshed in place by 'lintersDetected'.
lintRowHintNote :: LintAvail -> Linter -> (Text, Maybe Text)
lintRowHintNote av l = case lookup (linId l) av of
  Just (Just (_, ver)) ->
    -- "" until the Settings dialog's own probe answers (detection never runs
    -- a tool; see 'Cmedit.Lint.mayFetchTool')
    let shown = if null ver then "installed" else ver
    in ( T.pack (linName l ++ " " ++ shown ++ " \x2014 external linter.")
       , Just (T.pack ("\x2713 " ++ shown)) )
  _ ->
    ( "Not installed."
    , Just (T.pack ("\x2717 not installed \x2014 " ++ linInstall l)) )

-- | A pending lint run: which tools to run against the active document, the
-- buffer text to feed them, and the working directory to run them in. Built by
-- 'lintRequest'; carried out by the driver ("Cmedit.App").
data LintReq = LintReq
  { lrPath :: !FilePath                                 -- ^ display path (also the tool's --stdin-filename).
  , lrText :: Text                                      -- ^ full buffer text (LF joins). Deliberately lazy:
                                                        --   the multi-MB join must be forced on the forked
                                                        --   runner thread, not the event loop.
  , lrCwd  :: !FilePath                                 -- ^ workspace root if the file is under it, else the file's directory.
  , lrRuns :: ![(LinterId, FilePath, [String], Bool)]   -- ^ (id, executable, args, feed-stdin?) per tool to run.
  } deriving (Eq, Show)

-- | Build the lint request for the active document, or 'Nothing' when nothing
-- should run. @onSave@ includes the save-time-only tools ('linStdin' False,
-- e.g. pyright). Gating: master switch on, the active doc is plain text (not
-- CSV/image), it has a real on-disk path (untitled and the @cmedit://@ manual
-- pseudo-path are skipped) and is not loading. The run list keeps each matching
-- linter that is enabled and detected as installed and either feeds stdin or is
-- a save-time run; a superseded linter (flake8) is dropped when its superseder
-- (ruff) is in the final list.
lintRequest :: Bool -> Editor -> Maybe LintReq
lintRequest onSave ed
  | not (cfgLint cfg)                        = Nothing
  | isJust (edCsv ed) || isJust (edImage ed) = Nothing
  | isJust (edLoading ed)                    = Nothing
  | Just path <- edPath ed
  , not ("cmedit://" `isPrefixOf` path)
  , let runs = buildRuns path
  , not (null runs)
  = Just LintReq { lrPath = path
                 , lrText = bufferToText LF False (edBuffer ed)
                 , lrCwd  = cwdFor path
                 , lrRuns = runs }
  | otherwise = Nothing
  where
    cfg = edConfig ed
    buildRuns path =
      let cand = [ (l, exe)
                 | l <- lintersForPath path
                 , lintOnOf cfg (linId l)
                 , Just (Just (exe, _)) <- [lookup (linId l) (edLintAvail ed)]
                 , linStdin l || onSave ]
          ids  = map (linId . fst) cand
          keep (l, _) = maybe True (`notElem` ids) (linSupersededBy l)
      in [ (linId l, exe, linArgs l path, linStdin l) | (l, exe) <- filter keep cand ]
    cwdFor path = case edExplorer ed of
      Just br -> let root = fnPath (brRoot br)
                 in if isJust (relativeTo root path) then root else takeDirectory path
      Nothing -> takeDirectory path

-- | (errors, warnings+info) among the active document's diagnostics.
diagCounts :: Editor -> (Int, Int)
diagCounts ed = (length errs, length rest)
  where (errs, rest) = partition ((== SevError) . dgSev) (edDiags ed)

-- | The display names of the tools that produced the active document's
-- diagnostics, in catalogue order (so "ruff" sorts before "pyright"
-- consistently). ASCII only — the status bar's zone offsets assume
-- 1 char = 1 cell.
diagToolNames :: Editor -> [String]
diagToolNames ed = [ linName l | l <- linters ++ [Lint.terminalSource], linId l `elem` tools ]
  where tools = map dgTool (edDiags ed)

-- | Would Find ▸ Next Problem (F8) ever have anything to jump to for the
-- active document? True when diagnostics are already showing, or when linting
-- is on and some enabled, installed linter covers the file's type
-- (save-time-only tools count, hence the @True@). Gates the menu entry.
nextProblemAvailable :: Editor -> Bool
nextProblemAvailable ed = not (null (edDiags ed)) || isJust (lintRequest True ed)

-- | The diagnostic whose squiggle covers the cursor, if any (for the status
-- bar's cursor-on-problem message).
diagUnderCursor :: Editor -> Maybe Diag
diagUnderCursor ed =
  let Pos l c = edCursor ed
  in diagAt l c (getLine' l (edBuffer ed)) (edDiags ed)

-- | Driver callback for 'EffDetectLinters': record the detected availability.
-- If a Settings dialog is open, refresh its per-linter rows' hint\/note in place
-- (preserving 'dlgFocus' and every 'chIx').
lintersDetected :: LintAvail -> Editor -> Editor
lintersDetected av ed = ed { edLintAvail = av, edDialog = fmap patch (edDialog ed) }
  where
    patch dlg
      | dlgKind dlg == DKSettings =
          dlg { dlgChoices = [ patchRow i c | (i, c) <- zip [0 ..] (dlgChoices dlg) ] }
      | otherwise = dlg
    patchRow i c = case linterForSettingsRow i of
      Just l  -> let (h, note) = lintRowHintNote av l in c { chHint = h, chNote = note }
      Nothing -> c

-- | Driver callback for a completed lint pass: install the diagnostics on the
-- document with matching path (the active one, else a zipper doc). Generation
-- staleness is checked driver-side before this is called.
lintResults :: FilePath -> [Diag] -> Editor -> Editor
lintResults path ds ed
  | edPath ed == Just path = ed { edDiags = keepTerm (edDiags ed) }
  | otherwise = ed { edBefore = map upd (edBefore ed), edAfter = map upd (edAfter ed) }
  where upd doc = if docPath doc == Just path then doc { docDiags = keepTerm (docDiags doc) } else doc
        -- locations read from the terminal panel are its to replace
        keepTerm old = case filter ((== Lint.LTerminal) . dgTool) old of
          [] -> ds
          ts -> sortOn (\d -> (dgLine d, dgCol d)) (ds ++ ts)

------------------------------------------------------------------------------
-- Crash-recovery journal (the pure spine; see "Cmedit.Journal" for the format)
--
-- The whole subsystem is one question asked per document — "is there unsaved
-- content here that a crash would lose, and is the copy on disk still the one
-- it holds?" — answered by 'journalableDoc' and the 'docJournalSeq' \/
-- 'docDocSeq' comparison. Everything else (when to ask, where to write) is the
-- driver's, exactly as it is for linting.

-- | Does this document have content a crash would lose? True only for a
-- document with a /live, writable, authoritative/ buffer that is modified.
--
-- The exclusions are all the same shape: a view with no buffer under it
-- (image, pager, PDF, workbook, container-derived DOCX\/EPUB) has nothing to
-- journal, and journalling the empty buffer beneath one would offer to
-- "recover" a document into nothing. A @cmedit:\/\/@ pseudo-path (the built-in
-- manual) is not a file, and a ZIP listing is read-only so it can never be
-- modified in the first place.
--
-- A CSV document /is/ journalled: its table is the live model and the line
-- buffer under it is stale, which is what 'journalTextOf' is for.
journalableDoc :: Document -> Bool
journalableDoc d =
  docModified d
    && not (bufferlessImage (docImage d)) && isNothing (docPager d) && isNothing (docPdf d)
    && isNothing (docSheets d)
    && not (maybe False Rtf.rtfDerived (docRtf d))
    && maybe True (not . ("cmedit://" `isPrefixOf`)) (docPath d)

-- | The body of this document's journal.
--
-- The one subtlety is CSV: in table view the grid is the document and
-- 'docBuffer' has not been re-serialised since the last save, so journalling
-- the buffer would journal stale text. This is 'Cmedit.EditorDoc.syncCsvToBuffer'\'s
-- rule applied per document — including the /inactive/ ones, which that
-- function (which only sees the active fields) cannot reach. Workbook grids
-- are exempt there and excluded here, for the same reason: an @.xlsx@ has no
-- buffer and no serialiser back to its own format.
journalTextOf :: Document -> Text
journalTextOf = J.bufferJournalText . currentBuffer

-- | The journal file /name/ for a document. The directory is the driver's.
journalKeyOf :: Document -> FilePath
journalKeyOf d = J.journalFileName (docPath d) (docDocId d)

------------------------------------------------------------------------------
-- Clean-exit snapshots (plan 0030 §2.7)
--
-- What makes "As You Left Them" possible. The /session/ file still never holds
-- content — 0025's privacy claim is unchanged: the session files are paths,
-- cursors, mtimes and counts. The content lives where content already lives,
-- @~\/.cache@ behind the @journal@ key, in the /existing journal format/, which
-- already carries exactly the fields a restore needs (path, baseline mtime,
-- EOL, BOM, final newline, read-only, cursor, text) and already has a parser, a
-- serialiser, a naming function and a test suite.

-- | Per-document snapshot cap. Measured in characters, like
-- 'journalPendingBytes' — a snapshot is written for /every/ open document
-- rather than only the modified ones, so it needs a tighter bound than the
-- journal's. A document over it gets no snapshot, the changed-files dialog says
-- so per file, and that file restores from disk.
maxSnapshotBytes :: Int
maxSnapshotBytes = 4 * 1024 * 1024

-- | Does this document get a clean-exit snapshot?
--
-- 'journalableDoc' minus its @docModified@ requirement (a snapshot records what
-- was open, not what was unsaved) and plus a real path (a snapshot is addressed
-- by the path a restore reopens; an untitled buffer has none, and its content
-- is the journal's business). The exclusions are the journal's, one for one:
-- a view with no buffer under it — image, pager, PDF, workbook,
-- container-derived DOCX\/EPUB — has nothing a user could have \"left\"
-- differently, and the manual's @cmedit:\/\/@ pseudo-path is not a file.
snapshotableDoc :: Document -> Bool
snapshotableDoc d =
  isJust (docPath d)
    && not (bufferlessImage (docImage d)) && isNothing (docPager d) && isNothing (docPdf d)
    && isNothing (docSheets d)
    && not (maybe False Rtf.rtfDerived (docRtf d))
    && maybe True (not . ("cmedit://" `isPrefixOf`)) (docPath d)

-- | The snapshot for one document, if it is worth taking and fits the cap:
-- the file name it goes under ('Cmedit.Journal.journalFileName', verbatim — the
-- snapshot /is/ a journal, so it is named like one) and the record.
--
-- A CSV is serialised through 'journalTextOf', exactly as its journal is: in
-- table view the grid is the document and the line buffer beneath it is stale.
snapshotOf :: Document -> Maybe (FilePath, Journal)
snapshotOf d
  | not (snapshotableDoc d)            = Nothing
  | T.length (jText j) > maxSnapshotBytes = Nothing
  | otherwise                          = Just (journalKeyOf d, j)
  where j = journalOf d

-- | The journal record for a document. 'docDiskMtime' is the baseline
-- recovery compares against, which is why it is the load\/save mtime and not
-- the file's mtime now.
journalOf :: Document -> Journal
journalOf d = Journal
  { jPath         = docPath d
  , jMtime        = docDiskMtime d
  , jEol          = docLineEnding d
  , jEnc          = docEncoding d
  , jFinalNewline = docFinalNewline d
  -- Recorded so recovery will not offer to write back somewhere the session
  -- itself could not; see 'Cmedit.Journal.canWriteBack'.
  , jReadOnly     = docReadOnly d
  , jCursor       = docCursorPos d
  , jText         = journalTextOf d
  }

------------------------------------------------------------------------------
-- IO-callback used after a system copy attempt

-- | Adjust the status line based on how a copy actually went.
confirmCopyOutcome :: CopyOutcome -> Editor -> Editor
confirmCopyOutcome outcome ed = case outcome of
  CopiedSystem -> ed
  UseOsc52     -> ed   -- the driver emits OSC52; keep the existing status
  CopyFailed   -> ed { edStatus = "Clipboard unavailable (copied internally)" }
