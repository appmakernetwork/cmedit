-- | View restrictions shared by menu discovery and action execution.
module Cmedit.EditorCapabilities where

import Data.Maybe (isJust, isNothing)
import qualified Data.Text as T
import Cmedit.EditorState
import Cmedit.Menu
import qualified Cmedit.Rtf as Rtf

lineOpActions :: [MenuAction]
lineOpActions = [ MADuplicateLine, MAMoveLineUp, MAMoveLineDown, MADeleteLine
                , MAJoinLines, MAToggleComment ]

-- The in-file find actions that don't apply to a read-only image (there's no
-- text to search or line to jump to). Workspace Find/Replace in Files still do.
imageDisabledFind :: [MenuAction]
imageDisabledFind = [MAFind, MAFindNext, MAFindPrev, MAReplace, MAGoToLine, MAGoToDef, MAGoToBracket, MANextProblem, MAPrevProblem]

-- | Actions refused in an SVG's picture view, on top of 'imageDisabledFind':
-- they would edit the buffer under the picture through a cursor and a
-- selection it does not show.
svgPictureDisabled :: [MenuAction]
svgPictureDisabled = [MACut, MAPaste, MADelete, MASelectAll, MACopy, MACycleLineEnding, MAToggleBom]

svgSourceNote :: T.Text
svgSourceNote = "Picture view \x2014 Alt+T edits the SVG source"

-- | The same, for the paged read-only view — except 'MAGoToLine', which is
-- exactly what a viewer of a multi-gigabyte log is for. In-file *search* needs
-- a streaming matcher over the file rather than a buffer scan; until that
-- exists it is honestly absent rather than quietly broken.
pagerDisabledFind :: [MenuAction]
pagerDisabledFind = [MAFind, MAFindNext, MAFindPrev, MAReplace, MAGoToDef, MAGoToBracket, MANextProblem, MAPrevProblem]

-- | Actions that make no sense in the PDF reading view.
--
-- Note what is /not/ here. Find, Find Next/Previous, Copy and Select All all
-- work: the view has its own selection over the laid-out text and its own
-- matcher over the same lines (`pdfFindWith`), because looking something up
-- and pasting the answer elsewhere is most of what a PDF gets opened for.
-- Go To is reinterpreted as \"go to page\" (see 'gotoLine'). What is left out
-- is everything that would have to *write*: there is no buffer under this
-- view, so Cut, Paste, Delete and Replace have nothing to act on. Go to
-- Definition and the diagnostics jump want a source file, and bracket
-- matching wants the file's own text rather than a reflow of it.
-- | Actions with nothing to act on in the folder view: it has no buffer, no
-- text and no file of its own (Find and Copy are reinterpreted instead; see
-- 'runActionCore').
dirViewDisabledActions :: [MenuAction]
dirViewDisabledActions =
  [ MASave, MASaveAs, MARevert, MAUndo, MARedo, MADelete
  , MAFindNext, MAFindPrev, MAReplace, MAGoToDef, MAGoToBracket
  , MANextProblem, MAPrevProblem, MAToggleWordWrap, MAToggleLineNumbers, MAToggleWhitespace
  , MACycleLineEnding, MAToggleBom ] ++ lineOpActions

pdfDisabledActions :: [MenuAction]
pdfDisabledActions =
  [ MAReplace, MAGoToDef, MAGoToBracket, MANextProblem, MAPrevProblem
  , MACut, MAPaste, MADelete
  -- Undo and Redo stay for the RTF view, whose buffer is live and whose
  -- edits are real; here there is no buffer for them to move at all.
  , MAUndo, MARedo ]

-- | Actions that make no sense while the formatted RTF view is showing.
--
-- Everything here addresses the /buffer/ — the markup — through a cursor and
-- selection the formatted view does not have: a find would highlight a match
-- in text that is not on screen, and a paste would edit the markup invisibly.
-- The buffer is still the document and Save still writes it; the way to reach
-- it is Alt+T. (Undo and Redo are deliberately absent: they act on the buffer
-- and the view re-derives from it, so their effect is visible and coherent.)
rtfDisabledActions :: [MenuAction]
rtfDisabledActions =
  -- Find is deliberately NOT here, though it was until the workspace search
  -- learned to look inside documents. It searches the laid-out text the view
  -- is showing ('rtfFindWith'), the way the PDF view's has always done, and
  -- the hit becomes the selection — which is what makes finding and copying
  -- out of a read-only document compose. Replace stays: there is no
  -- serialiser back to any of these formats.
  [ MAReplace, MAGoToLine, MAGoToDef
  , MAGoToBracket, MANextProblem, MAPrevProblem
  -- Copy and Select All are deliberately absent: the view has its own
  -- selection over the laid-out text ('handleRtfMouse'), and copying out of a
  -- document you are reading is most of what that selection is for.
  , MACut, MAPaste, MADelete ]

-- | Swap a container between its rendered reading view and its archive
-- listing (Alt+T, View \x25b8 Archive Contents).
--
-- A round trip through the driver rather than a pure toggle, because both
-- views are read from the file and neither is derived from the other: the
-- listing comes from the central directory, the document from a decompressed
-- member. That also means the driver re-sniffs, so a container that has been
-- replaced on disk since it was opened lands wherever it now belongs — and a
-- document view that can no longer be built falls back to the listing by the
-- ordinary rule rather than by a special case here.
archiveViewFlow :: Editor -> (Editor, [Effect])
archiveViewFlow ed = case edPath ed of
  Just p | containerViewActive ed ->
             (ed { edStatus = "Reading the archive\x2026" }, [EffContainerView p True])
         | containerListing ed ->
             (ed { edStatus = "Reading the document\x2026" }, [EffContainerView p False])
  _ -> noEff ed { edStatus = "This file has no archive view" }

-- | Actions refused in the table view of a read-only document (a read-only
-- file, the table @cmd | cmedit -@ shows): everything that would change a
-- cell or the table's order. Copy, Find and Go To work.
csvReadOnlyDisabled :: [MenuAction]
csvReadOnlyDisabled =
  [ MACut, MAPaste, MADelete, MAUndo, MARedo, MAReplace, MASortColumn ]

-- | Is a read-only document showing in the table view (a workbook has its
-- own, stricter, list)?
csvReadOnly :: Editor -> Bool
csvReadOnly ed = isJust (edCsv ed) && edReadOnly ed && isNothing (edSheets ed)

-- | Actions refused in a ZIP-container reading view (DOCX, EPUB, XLSX).
--
-- The two halves have the same cause. Everything that /writes/ is out because
-- there is no buffer under the view and no serialiser back to the format —
-- for the formatted half that is Cut\/Paste\/Delete\/Undo\/Redo (already
-- covered by 'rtfDisabledActions'), and for a workbook it is additionally the
-- grid actions, which would rearrange a table nothing can save. Save, Save All
-- and Revert are out for the same reason a PDF's are.
--
-- What is /not/ here matters as much: Copy, Find and Go To all work in the
-- workbook grid, and Find and Go To in the formatted view where the document
-- has chapters to go to ('goToUnitOK').
containerDisabledActions :: [MenuAction]
containerDisabledActions =
  [ MASave, MASaveAll, MARevert
  , MACut, MAPaste, MADelete, MAUndo, MARedo
  , MAReplace, MASortColumn, MAToggleCsv
  , MAGoToDef, MAGoToBracket, MANextProblem, MAPrevProblem ]

-- Why a container view refused, in its own terms.
containerRefusal :: Editor -> String
containerRefusal ed
  | isJust (edSheets ed) =
      "A workbook is open read-only \x2014 cmedit reads .xlsx but cannot write one"
  | isJust (edDocx ed) =
      "This document is open read-only \x2014 Alt+T shows its pages, View \x25b8 Archive Contents the archive"
  | otherwise =
      "This document is open read-only \x2014 Alt+T shows the archive it came from"

-- | Is this the Go To action in a view that /does/ have units to go to — an
-- e-book's chapters, a workbook's sheets?
--
-- Go To is in 'rtfDisabledActions' because a laid-out row number means nothing
-- in a reflowed document. That reasoning stops applying the moment the
-- document has chapters, which is exactly the reinterpretation
-- 'Cmedit.EditorDoc.gotoLine' makes.
goToUnitOK :: MenuAction -> Editor -> Bool
goToUnitOK MAGoToLine ed =
  isJust (edSheets ed) || docxPageOn ed || maybe False ((> 0) . Rtf.rtfSectionCount) (edRtf ed)
goToUnitOK _ _ = False
