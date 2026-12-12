{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The editor model and its pure update function. All editing, navigation,
-- selection, menu and dialog logic lives here as pure transformations of
-- 'Editor'. Anything that needs the outside world (clipboard, files, quitting)
-- is requested by returning an 'Effect' for the IO driver in "Cmedit.App" to
-- carry out.
module Cmedit.Editor
  ( -- * State
    Editor(..)
  , Config(..)
  , PageViewMode(..)
  , PageFit(..)
  , PageDrag(..)
  , defaultConfig
  , Focus(..)
  , EditKind(..)
  , NavStop(..)
  , NavDir(..)
  , currentStop
  , sameSpot
  , pushNavHere
  , UndoState(..)
  , Document(..)
  , newEditor
  , addDocument
  , fileCount
  , fileIndex
  , switchToFile
  , findOpenIndex
  , entriesFor
    -- * Recent files
  , touchRecent
  , recordRecent
  , recentsForPersist
  , recentMenuPaths
    -- * Session restore
  , sessionForPersist
  , sessionShape
  , seedSessionPos
    -- * Image view mode
  , ImageDoc(..)
  , mkImageDoc
  , imageLoaded
  , imageLoadedNew
  , addImageDocument
  , Decoded(..)
  , fullDecode
  , pictureSample
  , renderPicture
  , jpegOpenDen
  , imageNeedDen
  , ImgWant(..)
  , imageRefineWant
  , imageRedecoded
  , imageScaleNote
  , maxImageRefines
  , parkImage
  , parkDoc
    -- * Paged view (files too large to load)
  , PagerDoc(..)
  , pagerLoaded
  , pagerLoadedNew
  , addPagerDocument
  , pagerFilled
  , pagerFillRequest
  , pagerActive
  , pagerHeight
    -- * Folder view (plan 0047)
  , DirView(..)
  , DirEntry(..)
  , DirSearch(..)
  , openFolderView
  , addFolderViewFirst
  , dirPendingResolved
  , dirViewLoaded
  , dirViewListed
  , dirViewsToday
  , newDirViewFor
  , dirSortStatus
  , dirSetLayout
  , dirSortKey
  , dirTotalsStatus
  , dirViewGo
  , openPathField
  , closePathField
  , pathFieldTab
  , pathFieldSubmit
  , dirPeekLanded
  , dirResolved
  , followTermCwd
  , followTermOn
  , followHeld
  , followPendingStep
  , dirViewListFailed
  , navCanBack
  , navCanFwd
  , openCrumbDrop
  , dirCrumbs
  , childToward
  , pathCandGeom
  , CrumbDrop(..)
  , mkCtxMenu
  , navBack, resumeReading, readingPlace, rememberReading, seekReading
  , navFwd
  , toggleFollowTerm
  , dirViewPaths
  , selectInDirView
  , selectPathsInDirView
  , ensureDirViewLoaded
  , pruneDirSearchPaths
  , DV.maxDirMultiOpen
  , folderViewAllowed
  , dirGrid
  , dirOverlayActive
  , dirPixelCtxGeom
  , dirPixelCtxMenu
  , dirOccluders
  , menuOccluders
  , quickLookPixels
  , activeQuickLook
  , quickLookGeom
  , quickLookWant
  , quickLookShown
  , quickLookPicture
  , quickLookLanded
  , quickLookStep
    -- * Naming in place, type-ahead, git badges (plan 0050, section 5)
  , inlineRenameStart
  , inlineNewStart
  , inlineCommitted
  , inlineRefused
  , inlineGone
  , inlineStep
  , activeInline
  , inlineFieldRect
  , TypeAhead(..)
  , activeTypeAhead
  , typeAheadDue
  , typeAheadExpire
  , typeAheadUs
  , gitLanded
  , gitWant
  , gitBadgeOf
  , clearGitMarks
  , workEscContext
  , fileOpEscStops
  , chromeOverlayActive, textOverlayActive
  , textOccluders
  , TextGfxGeom(..)
  , textGfxGeom
  , textZoomMin
  , textZoomMax
  , textZoomPercent
  , textZoomBy
  , textZoomReset
  , scrollTextPx
  , textVisHeight
  , textVisWidth
  , textPixelMouseWanted
  , ProseVisItem(..)
  , proseModeActive
  , proseMetricsFor
  , proseHideSyntaxFor
  , proseLineVisualRows
  , proseLineTotalHeight
  , proseViewportItems
  , proseViewportRows
  , proseHitTest
  , textFontLabel
  , dirTilePixels
  , rectsOverlap
  , dirCtxEntries
  , activeDocName
  , docName
  , dirViewDisabledActions
  , handleDirViewKey
    -- * Moving and copying files (plan 0050)
  , FileOpRun(..)
  , TileLook(..)
  , dirTileLook
  , dirDropTile
  , dirDropCrumb
  , explorerDropRow
  , dragTarget
  , dropTargetAt
  , fileOpPlanned
  , fileOpProgress
  , fileOpFinished
  , dragScrolling
  , dragTick
  , startFileOp
  , replacedDocIds
  , settleReplacedDocs
    -- * File transfer over the tty (kitty, plan 0051)
  , xferAvailable
  , xferNeedsKitty
  , setXferCaps
  , xferStarted
  , xferStartedAs
  , xferStatus
  , xferDone
  , xferDropOffer
  , xferEscCancels
  , xferStopLabel
    -- * Formatted RTF view
  , RtfDoc(..)
  , toggleRtf
    -- * Vector pictures (SVG)
  , toggleSvg
  , enterSvg
  , svgParseWant
  , svgParsed
  , SvgWant(..)
  , fontsReady
  , vecCellsFailed
  , leaveSvgIfRenamed
  , trimVecScenes
    -- * PDF page view
  , PageView(..)
  , PageScene(..)
  , PageWant(..)
  , pageViewOn
  , activePicture
  , modPicture
  , activePicVec
  , togglePageView
  , enterPageView
  , pdfTurnTo
  , pdfPageWant
  , pdfPrefetchWant
  , pdfPageParsed
  , pdfCapsArrived
  , newPageView
  , dropPageScenes
  , pdfSourcePages
  , pdfPageSize
    -- * DOCX page view (plan 0043)
  , DocxState(..)
  , PageGoal(..)
  , PageSrc(..)
  , pageSrc
  , pageSrcSize
  , pageSrcLabel
  , pageSrcReady
  , docxPageOn
  , newDocxState
  , docxPageSize
  , docxSectSizes
  , DocWant(..)
  , DocxParsed(..)
  , docxDocLoaded
  , restoreDocxView
  , complexScript
  , charScript
  , docxDocLoadedNew
  , addDocxDocument
  , docxLayoutWant
  , docxModelParsed
  , docxPaged
  , docxLayoutFailed
  , docxStale
  , docxRepaginate
  , docxFontsReady
  , docxLiveEnvs
  , docUsesTotals
  , docxGoToPage
  , pageViewEnd
  , resolveGoal
  , setGoal
  , pageForOrd
  , reflowParOrd
  , parForOrd
  , trimDocxModels
  , docxKeepModels
  , docxKeepBytes
  , pageCount
  , pdfPan
  , pdfZoomCentre
  , pageStatus
  , trimPageCache
  , pdfNextPageFit
  , handlePdfPageKey
    -- ** Fit width, and the select tool
  , PageBoxSel(..)
  , pageStripOn
  , stripState
  , stripCellPx
  , stripPixel
  , stripGeomOf
  , stripSync
  , stripSet
  , stripOverlayActive
  , stripCellGrid
  , stripHighlights
  , stripScreenReady
  , stripTileKeys
  , stripSceneOf
  , stripVisiblePages
  , stripCellRect
  , stripScroll
  , stripScrollRows
  , stripGoPage
  , stripZoomTo
  , pdfTileWants
  , pdfTileRendered
  , pdfGlyphsArrived
  , pdfGlyphWant
  , panStarts
  , beginPan
  , panDragMove
  , picturePannable
  , pictureShown
  , pdfSelectTool
  , pdfPageNear
  , togglePageFit
  , togglePageDrag
  , pdfBoxPages
  , boxSelection
  , pdfSelectPage
  , pdfCopyBox
  , pdfSelHighlights
  , picHighlightsSub
  , picSceneToSub
  , selFillRGB
  , bandRGB
  , pageStatusFor
  , vecCellWant
  , vecCellKey
  , vecCellsRendered
  , vecTruncatedNote
  , svgBufferLooksSvg
  , mkVectorDoc
  , imageDims
  , wheelZoom
  , cellRectToCrop
  , fitCropToView
  , activeVec
  , bufferlessImage
  , isSvgPath
  , isSvgFile
  , enterRtf
  , refreshRtf
  , rtfActive
  , rtfHeight
  , isRtfPath
  , isEpubPath
  , isRtfFile
    -- * PDF reading view
  , PdfDoc(..)
  , pdfLoaded
  , pdfLoadedNew
  , addPdfDocument
  , refreshPdf
  , pdfActive
  , pdfHeight
    -- * Container reading views (DOCX / EPUB / XLSX)
  , RtfOrigin(..)
  , Workbook(..)
  , containerDocLoaded
  , containerDocLoadedNew
  , addContainerDoc
  , workbookLoaded
  , workbookLoadedNew
  , addWorkbookDocument
  , goToSheetIn
  , containerViewActive
  , containerListing
  , isContainerPath
  , isArchivePath
  , refreshImage
  , imageCrop
  , imageAnim
  , imageKittyAnim
  , imageTickUs, imageCaretKey, tickImageCaret
  , tickImage
    -- * Terminal-reported appearance (driver callbacks)
  , resolvedTheme
  , syncTermTheme
  , themeChoices
  , themeIndex
  , themeLabel
  , settingsSpec
  , openSettings
  , applySettingRow
  , setDetectedDark
  , setStatsLine
  , setCellPx
  , cellAspect
  , cellPxKey
  , imageFitCap
  , setGfxCaps
  , imageOverlayActive
  , imageOverlayWanted
  , PicView(..)
  , picView
  , picPixels
  , nextPicView
  , setPicView
  , cyclePicView
  , picViewName
  , picViewHint
  , tickVecClock
  , pointerShapeFor
  , pointerShapeAt
  , Hint(..)
  , hintItems
  , hintLayout
  , hintHit
  , hintPressAt
  , hintsTakeMouse
  , urlAtMouse
    -- * Layout (shared with the renderer)
  , Layout(..)
  , computeLayout
  , DRow(..)
  , dialogRows
  , buttonRows
  , dialogGeom
  , dialogScroll
  , fieldRowIndex
  , fieldLineWidth
  , fieldVisH
  , choiceCols, choiceDropdown, choiceControlCols
  , choiceLabelColW
  , choiceValueColW
  , choiceIndent
  , choiceRowWidth
  , choiceChanged
    -- * Effects
  , Effect(..)
  , TermAsk(..)
    -- * The terminal panel (plan 0046)
  , module Cmedit.TermPanel
  , module Cmedit.TermCouple
  , module Cmedit.EditorTerm
  , module Cmedit.EditorCouple
  , ctlRequest
  , coupleSync
  , ctlDismiss
  , csvReadOnlyDisabled
  , termShowing
  , termWantsFocus
  , termGridOf
  , termHeaderSegs
  , termHeaderHitAt
  , termSettingsBase
  , isPseudoPath
  , reportActive
  , reportOpen
    -- * Bounded histories (undo/redo, navigation, input recall)
  , maxUndo
  , maxNavStops
  , pushHist
    -- * Driving the model
  , update
  , resize
  , openManual
  , doClose
    -- * IO callbacks (results handed back by the driver)
  , setLoaded
  , setLoadedNew
  , revertLoaded
  , noteDiskMtime
  , noteDiskMtimes
  , autoReloadWant
  , autoReloaded
  , autoReloadFailed
  , onSaved
  , setError
  , setStatus
  , applyPaste
  , confirmCopyOutcome
  , startBrowser
  , browserLoaded
  , browserBox
  , browserTreeHeight
    -- * File explorer panel (workspace sidebar)
  , FileMark(..)
  , explorerStart
  , explorerLoaded
  , explorerTreeHeight
  , explorerRootName
  , explorerRoot
  , explorerCloseCol
  , explorerCollapseCol
  , fileMarkFor
  , sidebarWidth
    -- * Explorer file management (driver callbacks)
  , fileOpDone
  , selectInExplorer
  , renamePaths
    -- * Workspace search panel
  , ReplaceReq(..)
  , searchViewActive
  , searchRunning
  , searchRegion
  , searchSeed
  , searchFileFound
  , searchProgress
  , searchDone, searchFailed
  , searchTick
  , searchOpenDocs
  , replaceDone
  , addStagedDoc
  , stageReplaceDone
  , modifiedDocPaths
  , modifiedDocsToSave
  , saveAll
  , savedAll, savedBuffers
  , applyPendingJump
  , applyPendingDoc
  , openDocMatch
  , runReplaceAll
  , rtfDisabledActions
  , SearchCtl(..)
  , findLineCtls
  , searchFieldValueCol
  , replaceAllLabel
  , replaceSubst
    -- * Go to Definition
  , goToDefinition
  , defFound
  , defDone
  , defPickGeom
  , defPickViewH
    -- * Quick open (Ctrl+P)
  , quickOpenSeed
  , quickFilesFound
  , quickDone, finishQuick, quickFailed, reconcileWalk
  , quickOpenGeom
  , quickOpenViewH
    -- * Word completion (Ctrl+Space)
  , Complete(..)
  , completeGeom
    -- * Explorer context menu (right-click)
  , CtxMenu(..)
  , CtxEntry(..)
  , CtxAction(..)
  , ctxMenuGeom
  , duplicateName
  , pasteMenuReady
    -- * Background file loading (spinner)
  , beginLoading
  , tickLoading
  , endLoading
  , spinnerFrames
    -- * About-box animation
  , openAbout
  , tickAbout
  , aboutAnimating
  , maxOpenBytes
  , sizeLabelThreshold
  , shortSize
  , humanSize
    -- * Queries used by the renderer
  , getSelection
  , currentLine
  , liveFindTerm
  , liveMatchSpans
  , liveCellMatch
  , bracketPair
  , scrollBarInfo
  , hScrollBarInfo
  , hScrollBarInfoFor
  , lineDispWidth
  , scrollThumb
  , StatusZone(..)
  , statusRightInfo
    -- * Linting (diagnostics spine)
  , LintReq(..)
  , lintRequest
  , lintersDetected
  , lintResults
  , diagCounts
  , diagToolNames
  , nextProblemAvailable
  , diagUnderCursor
  , jumpNextDiag
    -- * Crash-recovery journal (the pure spine; IO lives in "Cmedit.App")
  , RecoverItem(..)
  , journalableDoc
  , journalKeyOf
  , journalOf
  , journalTextOf
  , journalLiveKeys
  , journalRequests
  , journalFingerprint
  , journalsWritten
  , journalPendingBytes
  , journalDelayUs
  , journalMinDelayUs
  , journalMaxDelayUs
  , journalBudgetBps
  , seedJournalIds
  , openRecoverDialog
  , recoverJournals
    -- * Clean-exit snapshots and the changed-files prompt (plan 0030)
  , ChangedFile(..)
  , ChangeVerdict(..)
  , sessionChangeVerdict
  , maxSnapshotBytes
  , snapshotableDoc
  , snapshotOf
  , snapshotRequests
  , openSessionChangedDialog
  , installSessionSnapshots
  , afterSessionChanged
    -- * Sessions (the pure spine; the files live in "Cmedit.App")
  , SessionSummary(..)
  , sessionMenuMax
  , sessionMenuList
  , sessionMenuLabel
  , sessionMenuEntries
  , addSessionEntries
  , assignSessionMnemonics
  , sessionsListed
  , applySaveFixups
  , tabWidthOf
  , windowTitle
  , lineSegs
  , segIndexOf
  , visualOffset
  , dropdownGeom
  , menuBarSlots
  , menuShown
  , syncCsvToBuffer
  , csvGutterWidthFor
  , csvBorderColAt
  , csvRowLayout
  , csvRowExpandable
  , csvRowMarkerAt
  , csvColStartX
    -- * Pure helpers exposed for testing
  , replaceAllText
  , replaceAllStatus
  , runAction
  , doFind
  , findAgain
  , openFind
  , exportSuggestion
  , saveAsRefusal
  , saveAsDialogFlow
  , saveAsTo
  , askOverwrite
  , exportOverSourceMsg
  , isPlainDoc
  , openGoTo
  , gotoLine
  , captureDoc
    -- * Image edit mode
  , imageEditable
  , editingImage
  , activeAnno
  , annoFontWanted
  , annoFontLoaded
  , pictureBox
  , pointerSrc
  , toggleImageEdit
  , imageSave
  , imageSaveAsFlow
  , copyPicture
  , imageOutDone
  , imageCopied
  , pictureSeed
  , pictureTarget
  , ImageOut(..)
  , ImageTarget(..)
  , ImageBusy(..)
  , ImageWritten(..)
  , imageOutResult
  , imageOutCurrent
  , imageOutCancelled
  , imageOutCancelLate
  , editCanvasLive
  , toolsBox
  , editDragging
  , editSettle
  , saveAllDocs
  , cropping
  , cropResult
  , CropReq(..)
  , RetouchReq(..)
  , QueuedRetouch(..)
  , maxRetouchQueue
  , isRetouchBusy
  , effectiveRetouchSrc
  , TransformReq(..)
  , UndoReq(..)
  , RetouchApplied(..)
  , retouchResult
  , retouchDone
  , transformDone
  , undoStepDone
  , imageBase
  , transformImage
  , openResizeDialog
  , setAnnoHover
  , clearAnnoHover
  , setRetouchSource
  , clearRetouchSource
  , armPickSource
  , pickColorAt
  , openImageCtxMenu
  , imageCtxEntries
  , ctxMenuClampTop
  , syncResizeDialog
  , validateResizeDims
  , validateResizeDimsFor
  ) where

import Data.Char (isAlpha, isAlphaNum, isAsciiUpper, isSpace, isDigit)
import Data.Foldable (foldl', toList)
import Data.List (find, findIndex, intercalate, isPrefixOf, isSuffixOf, sortBy)
import Data.Ord (comparing)
import Data.Sequence (Seq, (|>))
import qualified Data.Sequence as Seq
import qualified Data.Set as Set
import Data.Maybe (fromMaybe, isJust, isNothing, listToMaybe, mapMaybe)
import Data.Char (toLower)
import Data.Text (Text)
import qualified Data.Text as T
import System.FilePath (makeRelative, takeDirectory, takeExtension, takeFileName, (</>))

import Data.Array (Array)

import Cmedit.Types
import qualified Cmedit.Reading as Reading
import Cmedit.History (pushHist)
import Cmedit.Pager (PagerDoc(..))
import Cmedit.DirView (DirView(..), DirEntry(..), DirSearch(..), Header(..), Crumb(..), HeaderHit(..))
import Cmedit.DirNav (PathField(..))
import Cmedit.QuickLook (QuickLook(..), QLWant(..), QLResult(..), QLGeom(..))
import qualified Cmedit.QuickLook as QL
import Cmedit.InlineEdit (InlineEdit(..), InlineCommit(..))
import qualified Cmedit.InlineEdit as IE
import Cmedit.GitStatus (GitResult(..))
import Control.Monad (guard)
import qualified Cmedit.DirNav as DN
import qualified Cmedit.DirView as DV
import Cmedit.FileOps (Plan(..), PlanItem(..), Progress(..), DropTarget(..), DropWhere(..))
import qualified Cmedit.FileOps as FO
import qualified Cmedit.Pager as Pg
import Cmedit.Rtf (RtfDoc(..), RtfOrigin(..))
import qualified Cmedit.Rtf as Rtf
import Cmedit.Xlsx (Workbook(..))
import qualified Cmedit.Xlsx as Xlsx
import Cmedit.Pdf (PdfDoc(..))
import qualified Cmedit.Pdf as Pdf
import qualified Cmedit.PageStrip as St
import Cmedit.TextBuffer
import Cmedit.Width (colToDisplay, displayToCol, inputWindow, strCells, takeCells, textCells, wrapLine)
import Cmedit.ConfigFile
  ( Config(..), ThemeName(..), PageViewMode(..), PageFit(..), PageDrag(..), FolderSort(..), FolderLayout(..), defaultConfig, RecentEntry(..)
  , maxRecentEntries, maxHistoryEntries, SessionSummary(..) )
import Cmedit.Menu
import qualified Cmedit.Commands as Cmd
import Cmedit.Dialog
import Cmedit.FileXfer (XferUi(..), parsePastePaths, parsePathList, remoteDest, maxDropPaths)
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
import Cmedit.Clipboard (CopyOutcome(..))
import Cmedit.ImageEdit
  ( Anno(..), Shape(..), AnnoDoc(..), AnnoPrefs(..), Draft(..), Tool(..), TbItem(..), CropDraft(..), RetouchSrc(..), RetouchApplied(..)
  , moveTextLine, applyTextControl, textPx, setSize, textSizeFactor
  , toolForKey, toolIsRetouch, toolHasBrush, toolName, toolKey, palette, pickColor, cycleColor
  , paletteRects, paletteWidth, ColourSlot(..), chooseColour, slotColour, colourHSV, spectrumColour
  , resizeAnno, imageSwatches, sampleCompositedRgb, fontOf
  , CropDrag(..), stepSize, colorName, rgbHex, parseHexColor, toolbarHit, maxTextChars, cropKey, cropBarOf
  , cropGrab, cropHandleTol, cropPending, annoTouch, annoTouchHover, canUndo, canRedo, nextUndoLabel, nextRedoLabel )
import Cmedit.ImageCrop (Handle(..))
import Cmedit.ImageTransform (Turn(..), TransformOp(..))
import Cmedit.Geom (Pt(..))
import Cmedit.Image (Image(..), ImgMode(..), renderImage, viewFit)
import Cmedit.Link (urlSpans)
import Cmedit.Syntax (HlCache, CommentSyntax(..), langComment, langForPath)
import Cmedit.Lint (Linter(..), Diag(..), linters)
import Cmedit.CtlProto (CtlReq)

import Cmedit.EditorState
import Cmedit.EditorEdit
import Cmedit.EditorDoc
import Cmedit.EditorCapabilities
import Cmedit.EditorPicker
import Cmedit.EditorReader (readerAction)
import Cmedit.EditorSave (saveConflict)
import Cmedit.EditorFind
import Cmedit.EditorTerm
import Cmedit.EditorCouple
import Cmedit.TermPanel
import Cmedit.TermCouple


-- | Keys while viewing an image. Image-specific keys are handled here; global
-- shortcuts (open/close/quit/menus/help) are delegated so the user is never
-- trapped, and text-editing keys are swallowed (the doc is read-only).
handleImageKey :: Key -> ImageDoc -> Editor -> (Editor, [Effect])
handleImageKey key idoc ed
  | isNothing (idVec idoc), adOn (idAnno idoc) = handleImageEditKey key idoc ed
handleImageKey key idoc ed = case key of
  -- An SVG's picture sits over its editable source: the keys that would edit
  -- the buffer behind it say where the source is instead.
  KCtrlChar c | isVec, c `elem` ("xvkhacdj_/ " :: String) -> noEff ed { edStatus = svgSourceNote }
  KPaste _ | isVec -> noEff ed { edStatus = svgSourceNote }
  -- E: edit the picture (where the terminal can show it in pixels).
  KChar c | not isVec, c == 'e' || c == 'E' -> toggleImageEdit ed
  -- a: pixels, ASCII, colour (just the two cell styles without pixels)
  KChar c | c == 'a' || c == 'A' -> noEff (cyclePicView ed)
  KChar '=' -> runAction MAZoomIn ed
  KChar 'W' -> runAction MAImageWidth ed
  KArrow dir m | m == noMods, isJust (idCrop idoc) -> noEff (case dir of
    DLeft -> pdfPan (-0.1) 0 ed
    DRight -> pdfPan 0.1 0 ed
    DUp -> pdfPan 0 (-0.1) ed
    DDown -> pdfPan 0 0.1 ed)
  KMouse me   -> noEff (handleImageMouse me idoc ed)
  -- Esc: zoom back out to the whole image if zoomed in, else normal Esc.
  KEsc | isJust (idCrop idoc) -> noEff (refreshImage (zoomFull ed))
  KCtrlChar _ -> handleEditKey key ed
  KAltChar _  -> handleEditKey key ed
  KFn _ _     -> handleEditKey key ed
  -- Alt+Left/Right navigation history works from the image view too.
  KArrow _ m | hasAlt m -> handleEditKey key ed
  -- Ctrl+PgUp/PgDn switch files, as everywhere.
  KPageUp m   | hasCtrl m -> handleEditKey key ed
  KPageDown m | hasCtrl m -> handleEditKey key ed
  KEsc        -> handleEditKey key ed
  KChar _ | isVec -> noEff ed { edStatus = svgSourceNote }
  KEnter  | isVec -> noEff ed { edStatus = svgSourceNote }
  -- Ctrl+Shift+S: a picture's Save As writes a PNG or JPEG of it.
  KCtrlShiftChar _ | not isVec -> handleEditKey key ed
  _           -> noEff ed
  where isVec = isJust (idVec idoc)

-- | Keys in image edit mode (see "Cmedit.ImageEdit"). While a message is being
-- typed the printable keys are its text; otherwise single letters pick the
-- tool, the colour and the size, as in a paint program. Everything global
-- (menus, Ctrl shortcuts, file switching) still goes through
-- 'handleEditKey', whose Ctrl+Z / Ctrl+C / Ctrl+S reach the picture's own
-- actions in 'runAction'.
handleImageEditKey :: Key -> ImageDoc -> Editor -> (Editor, [Effect])
handleImageEditKey key idoc ed = case adDraft (idAnno idoc) of
  Just d@DText{} -> let
    txt = drText d
    pos = drCursor d
    (before,after) = T.splitAt pos txt
    updateDraft new = noEff (modAnno (\a -> annoTouch a { adDraft = Just new }) ed)
    put t i = updateDraft d { drText = t, drCursor = i, drGoalX = Nothing }
    move i = put txt (max 0 (min (T.length txt) i))
    vertical delta = case fontOf (edAnnoFont ed) of
      Just f -> updateDraft (moveTextLine f (edAnnoPrefs ed) delta d)
      Nothing -> noEff ed
    insert t = let chunk = pasteForMessage (maxTextChars - T.length txt) t
               in put (before <> chunk <> after) (pos + T.length chunk)
    in case key of
    KChar c | messageChar c -> insert (T.singleton c)
            | otherwise     -> noEff ed
    KModEnter     -> insert "\n"
    KCtrlChar 'j' -> insert "\n"
    KEnter        -> noEff ((annoCommitDraft ed) { edStatus = "" })
    KBackspace    -> put (T.dropEnd 1 before <> after) (max 0 (pos-1))
    KDelete _     -> put (before <> T.drop 1 after) pos
    KEsc          -> noEff ((annoCancelDraft ed) { edStatus = "" })
    KCtrlChar 'z' -> noEff ((annoCancelDraft ed) { edStatus = "" })
    KPaste t      -> insert t
    KMouse me     -> handleImageEditMouse me idoc ed
    KTab          -> noEff ed
    KArrow dir m | not (hasAlt m) -> case dir of
      DLeft -> move (pos-1)
      DRight -> move (pos+1)
      DUp -> vertical (-1)
      DDown -> vertical 1
    KHome m -> move (if hasCtrl m then 0 else T.length (fst (T.breakOnEnd "\n" before)))
    KEnd m -> move (if hasCtrl m then T.length txt else pos + T.length (T.takeWhile (/= '\n') after))
    -- Anything else places the message first, then does what it does.
    _ -> let ed1 = annoCommitText ed
         in case edImage ed1 of
              Just idoc1 -> handleImageEditKey key idoc1 ed1
              Nothing    -> noEff ed1
  _ | Just _ <- adCrop (idAnno idoc) -> case key of
    -- Setting a crop: the frame's keys. Everything global still works;
    -- the drawing keys wait until the crop is applied or cancelled.
    KMouse me -> handleImageEditMouse me idoc ed
    KChar c | c `elem` ("[" :: String) -> noEff (cropRotateAct (-10) ed)
            | c `elem` ("]" :: String) -> noEff (cropRotateAct 10 ed)
            | c `elem` ("{" :: String) -> noEff (cropRotateAct (-1) ed)
            | c `elem` ("}" :: String) -> noEff (cropRotateAct 1 ed)
            | toLower c == cropKey -> cropApply Nothing ed
            | c == 'e' || c == 'E' -> toggleImageEdit ed
            | c == '+' || c == '=' -> noEff (clearAnnoHover (pdfZoomCentre True ed))
            | c == '-' || c == '_' -> noEff (clearAnnoHover (pdfZoomCentre False ed))
            | c == '0' -> noEff ((refreshImage (zoomFull ed)) { edStatus = "Zoom reset to fit" })
            | otherwise -> noEff ed { edStatus = "Setting a crop \x2014 Enter applies it, Esc cancels it" }
    KEnter     -> cropApply Nothing ed
    KEsc       -> noEff (cropCancel ed)
    KBackspace -> noEff (cropResetAct ed)
    KArrow dir m | not (hasAlt m) ->
      let step = if modShift m then 10 else 1
          (dx, dy) = case dir of
            DUp -> (0, -step); DDown -> (0, step); DLeft -> (-step, 0); DRight -> (step, 0)
      in noEff (cropMoveAct dx dy ed)
    KFn 10 m | modShift m -> noEff (openImageCtxMenuAtCenter ed)
    KCtrlChar _      -> handleEditKey key ed
    KCtrlShiftChar _ -> handleEditKey key ed
    KAltChar _       -> handleEditKey key ed
    KFn _ _          -> handleEditKey key ed
    KArrow _ m | hasAlt m -> handleEditKey key ed
    _ -> noEff ed
  _ -> case key of
    KMouse me -> handleImageEditMouse me idoc ed
    KEsc | apSampling p -> noEff (setAnnoPrefs p { apSampling = False } ed)
    KEsc | isJust (apPicker p) || apTextOpen p, not (editDragging ed) -> noEff (closeToolCard ed)
    KChar c | toLower c == 'w' -> noEff (swapColours ed)
    KDelete _ | selected -> noEff (editSelected TEraser (const Nothing) ed)
    KChar 'j' | selected -> noEff (duplicateSelected ed)
    KEsc | selected -> noEff (modAnno (\a -> annoTouch a { adSelected = Nothing, adDraft = Nothing }) ed)
    KTab | not (editDragging ed) ->
      let e = closeToolCard (clearAnnoHover ed) { edToolsVisible = isNothing (toolsBox ed) }
      in if edToolsVisible e && isNothing (toolsBox e)
           then noEff ed { edStatus = "Tools need a larger image viewport" }
           else noEff e
    KChar c | toLower c == cropKey -> noEff (cropBegin ed)
    KChar c | Just t <- toolForKey c -> toolbarItemClick (TbTool t) (closeToolCard ed)
    KChar 'g' -> noEff (armPickSource ed)
    KChar 'G' -> noEff (armPickSource ed)
    KBackspace
      | toolIsRetouch (apTool p) || isJust (adSrc (idAnno idoc)) || adPickSrc (idAnno idoc) ->
          noEff (clearRetouchSource ed)
      | otherwise -> noEff ed
    KChar 'f' -> toggleFill
    KChar 'F' -> toggleFill
    KChar 'c' -> colour (apColor (cycleColor 1 p { apColor = slotColour p }))
    KChar 'C' -> colour (apColor (cycleColor (-1) p { apColor = slotColour p }))
    KChar d | d >= '1' && d <= '8' -> colour (palette !! (fromEnum d - fromEnum '1'))
    KChar '9' | Just c <- apCustom p -> colour c
    KChar '#' -> noEff (openAnnoColor ed)
    KChar '[' -> size (-1)
    KChar ']' -> size 1
    KChar c | c == '+' || c == '=' -> noEff (clearAnnoHover (pdfZoomCentre True ed))
    KChar c | c == '-' || c == '_' -> noEff (clearAnnoHover (pdfZoomCentre False ed))
    KChar '0' -> noEff ((refreshImage (zoomFull ed)) { edStatus = "Zoom reset to fit" })
    KChar c | c == 'e' || c == 'E' -> toggleImageEdit ed
    -- Esc cancels pick-source mode or drops a drag in progress, else leaves the mode.
    KEsc | adPickSrc (idAnno idoc) ->
             noEff ((modAnno (\a -> annoTouchHover (annoTouch a { adPickSrc = False })) ed) { edStatus = "Pick source cancelled" })
         | isJust (adDraft (idAnno idoc)) -> noEff (annoCancelDraft ed)
         | otherwise -> toggleImageEdit ed
    KFn 10 m | modShift m -> noEff (openImageCtxMenuAtCenter ed)
    KCtrlChar _      -> handleEditKey key ed
    KCtrlShiftChar _ -> handleEditKey key ed
    KAltChar _       -> handleEditKey key ed
    KFn _ _          -> handleEditKey key ed
    KArrow _ m | hasAlt m -> handleEditKey key ed
    _ -> noEff ed
  where
    p = edAnnoPrefs ed
    selected = isJust (adSelected (idAnno idoc)) && not (editDragging ed)
    toggleFill = noEff (annoRestyle (fillToggled p) ed)
    colour c = noEff (annoRestyle (chooseColour c p) ed)
    size d = noEff (annoStepSize d ed)

-- | What a paste adds to a message being typed: at most @room@ characters,
-- the line breaks kept and every other control character (C0, DEL, C1)
-- dropped. Cut to size before it is copied, so a huge paste is never held
-- whole (the copy detaches the piece kept from the paste's buffer).
pasteForMessage :: Int -> Text -> Text
pasteForMessage room t = T.copy (T.take (max 0 room) (T.filter ok t))
  where ok c = c == '\n' || messageChar c

-- | A character a message may hold (besides its line breaks): none of the
-- C0 controls, DEL or the C1 controls.
messageChar :: Char -> Bool
messageChar c = c >= ' ' && c /= '\DEL' && not (c >= '\x80' && c < '\xa0')

-- | Step the brush/stroke size along the accelerating ladder ('stepSize') and
-- show the size in picture pixels on the status bar (even when clamped).
annoStepSize :: Int -> Editor -> Editor
annoStepSize d ed
  | apTool (edAnnoPrefs ed) == TText = applyLetters (stepSize d (edAnnoPrefs ed)) ed
  | Just (_,box) <- activeAnno ed >>= adSelected =
      (editSelected TMove (Just . resizeAnno (d>0) box) ed) { edStatus = "Resized drawing" }
annoStepSize d ed =
  let p' = stepSize d (edAnnoPrefs ed)
  in (setAnnoPrefs p' ed) { edStatus = T.pack ("Size " ++ show (apSize p') ++ " px") }

-- | Apply a new colour, size or fill, saying what it now is. A message being
-- typed takes it at once ('setAnnoPrefs').
annoRestyle :: AnnoPrefs -> Editor -> Editor
annoRestyle p' ed =
  let p = edAnnoPrefs ed
      msg | apFill p' /= apFill p = if apFill p' then "Boxes and ovals are filled"
                                                 else "Boxes and ovals are outlined"
          | apSize p' /= apSize p = T.pack ("Size " ++ show (apSize p') ++ " px")
          | apSecondary p /= apSecondary p', apColor p == apColor p' = "Secondary: " <> colorName (apSecondary p')
          | otherwise             = "Colour: " <> colorName (apColor p')
      e = setAnnoPrefs p' ed
      e' | apColor p /= apColor p', isJust (activeAnno ed >>= adSelected) =
             editSelected TMove (\a -> Just a { anColor = apColor p' }) e
         | otherwise = e
  in e' { edStatus = msg }

fillToggled :: AnnoPrefs -> AnnoPrefs
fillToggled p = p { apFill = not (apFill p) }

-- | What a tool does, for the status line when it is picked.
toolHelp :: Maybe RetouchSrc -> Tool -> Text
toolHelp msrc t = case t of
  TMove -> "Move: drag a drawing, J duplicates, Delete removes"
  TEraser -> "Eraser: click a drawing to remove it"
  TBlur -> "Blur: drag a rectangle, [ ] adjusts radius"
  TPixelate -> "Pixelate: drag a rectangle, [ ] adjusts block size"
  TPen     -> "Pen \x2014 drag to draw freehand"
  TMarker  -> "Marker \x2014 drag across what to highlight"
  TLine    -> "Line \x2014 drag from end to end; Ctrl or Shift keeps it to 45\x00B0"
  TArrow   -> "Arrow \x2014 drag from the tail to the point; Ctrl or Shift keeps it to 45\x00B0"
  TRect    -> "Box \x2014 drag from corner to corner; F fills it, Ctrl or Shift makes a square"
  TEllipse -> "Oval \x2014 drag across its box; F fills it, Ctrl or Shift makes a circle"
  TText    -> "Text \x2014 click to type, Ctrl+click to edit, click T again for properties"
  TCounter -> "Number \x2014 each click places the next number"
  TClone   -> case msrc of
    Just _  -> "Clone (source set) \x2014 drag to stamp; Alt+click or G moves source, Backspace clears"
    Nothing -> "Clone \x2014 Alt+click (or G then click, or right-click) to set source, then drag"
  THeal    -> case msrc of
    Just _  -> "Heal: from source \x2014 drag to blend from source; Backspace returns to auto"
    Nothing -> "Heal: auto \x2014 drag over a blemish, or Alt+click / G to sample a source"

-- | The custom-colour dialog, seeded with the current colour.
openAnnoColor :: Editor -> Editor
openAnnoColor ed = openDialog (mkAnnoColor (rgbHex (slotColour (edAnnoPrefs ed)))) ed

closeToolCard :: Editor -> Editor
closeToolCard ed = ed { edAnnoPrefs = (edAnnoPrefs ed) { apTextOpen = False, apPicker = Nothing, apSampling = False, apSamples = Seq.empty } }

swapColours :: Editor -> Editor
swapColours ed =
  let p = edAnnoPrefs ed
  in annoRestyle (pickColor (apSecondary p) p { apSecondary = apColor p }) ed

-- The palette T is also a disclosure button. Unlike choosing a different
-- tool, opening or closing its controls must never place a pending label.
toggleTextPanel :: Editor -> Editor
toggleTextPanel ed
  | apTextOpen p = closeToolCard ed
  | otherwise =
      let e = (closeToolCard ed) { edToolsVisible = True }
          opened = e { edAnnoPrefs = (edAnnoPrefs e) { apTextOpen = True } }
      in case toolsBox opened of
        Just (_,_,w,_) | w > paletteWidth -> opened
        _ -> ed { edStatus = "Text properties need a 30-column image viewport" }
  where p = edAnnoPrefs ed

-- Text selected with Move can be restyled without retyping it. The shape
-- carries the saved style, independent of the session's next text label.
selectedText :: Editor -> Maybe Anno
selectedText ed = do
  ad <- activeAnno ed
  (i,_) <- adSelected ad
  a <- Seq.lookup i (adItems ad)
  case anShape a of
    SText{} -> Just a
    _ -> Nothing

applyLetters :: AnnoPrefs -> Editor -> Editor
applyLetters p ed =
  let old = edAnnoPrefs ed
      restyle a = case anShape a of
        SText at txt _ ->
          let w = if apSize p == apSize old then anWidth a else textPx (apSize p)
          in Just a { anShape = SText at txt (apLetters p), anWidth = w }
        _ -> Just a
      e = setAnnoPrefs p ed
  in if isJust (selectedText ed) then editSelected TText restyle e else e

paletteClick :: TbItem -> Editor -> (Editor,[Effect])
paletteClick it ed = case it of
  TbTool TText | apTool p == TText -> noEff (toggleTextPanel ed)
               | Just a <- selectedText ed, SText _ _ style <- anShape a ->
                   let prefs = (setSize (round (anWidth a / textSizeFactor)) p)
                                   { apTool = TText, apLetters = style, apColor = anColor a }
                   in noEff (toggleTextPanel ed { edAnnoPrefs = prefs })
  TbText control -> noEff (applyLetters p { apLetters = applyTextControl control (apLetters p) } ed)
  TbTextSize d -> noEff (annoStepSize d ed)
  TbSizeDown -> noEff (annoStepSize (-1) ed)
  TbSizeUp -> noEff (annoStepSize 1 ed)
  TbSlot slot | apPicker p == Just slot -> noEff (closeToolCard ed)
              | Just doc <- edImage ed ->
                  let !cs = imageSwatches (idImage doc)
                      e = ed { edAnnoPrefs = p { apTextOpen = False, apPicker = Just slot, apSamples = cs } }
                  in case toolsBox e of
                    Just (_,_,w,_) | w > paletteWidth -> noEff e
                    _ -> noEff (openAnnoColor e)
  TbSwap -> noEff (swapColours ed)
  TbPickerClose -> noEff (closeToolCard ed)
  TbHex -> noEff (openAnnoColor ed)
  TbSample -> noEff ed { edAnnoPrefs = p { apSampling = True }, edStatus = "Click the picture to sample a colour, Esc cancels" }
  TbSwatch c -> noEff (annoRestyle (chooseColour c p) ed)
  TbSep -> noEff ed
  TbSize -> noEff ed
  _ -> toolbarItemClick it (closeToolCard ed)
  where p = edAnnoPrefs ed

-- | The mouse in image edit mode: the toolbar row, the wheel (plain wheel
-- adjusts brush/stroke size, Ctrl+wheel zooms anchored at the pointer; in crop
-- mode plain and Ctrl+wheel zoom and Alt+wheel turns the frame), and the left
-- button drawing on the picture. Nothing here reaches the text handlers.
--
-- A drag in progress comes first, wherever the pointer is: its release over
-- the toolbar row (or anywhere else) still ends it, and nothing else reacts
-- until it has ended ('dispatchKey' routes every mouse event here meanwhile).
handleImageEditMouse :: MouseEvent -> ImageDoc -> Editor -> (Editor, [Effect])
handleImageEditMouse me idoc ed
  | dragging, isWheel = noEff ed
  | dragging, meDrag me =
      -- a motion with no button held means the release was lost (it
      -- happened outside the window): finish there
      if meButton me == MBLeft then noEff (dragTo ed) else releaseAt ed
  | dragging, not (mePressed me) = releaseAt ed
  | dragging = noEff ed      -- another button pressed mid-drag
  | apSampling (edAnnoPrefs ed), pressL, onPicture, inArea =
      let c = sampleCompositedRgb (fontOf (edAnnoFont ed)) (idImage idoc) (idDen idoc) (toList (adItems ad)) pt
      in noEff (annoRestyle (chooseColour c (edAnnoPrefs ed) { apSampling = False }) ed)
  | apSampling (edAnnoPrefs ed) = noEff ed
  | Just tr <- loToolRow lo, meRow me == tr =
      let ed' = clearAnnoHover ed
      in if pressL then toolbarClick (meCol me - loTextLeft lo) ed'
         else if isWheel && not croppingNow && not (modCtrl (meMods me)) && not (modAlt (meMods me))
           then noEff (annoStepSize (if meButton me == MBWheelUp then 1 else -1) ed')
           else noEff ed'
  -- Right-click on the canvas opens the image-edit context menu (anchored
  -- at the click, with point actions when clicking on the picture itself).
  | pressR, inArea =
      let mpt = if onPicture && not croppingNow then Just pt else Nothing
      in noEff (openImageCtxMenu (meRow me) (meCol me) mpt ed)
  -- Alt+wheel turns a crop frame a tenth of a degree a notch.
  | isWheel, inArea, croppingNow, modAlt (meMods me) =
      noEff (cropRotateAct (if meButton me == MBWheelUp then -1 else 1) ed)
  -- In crop mode there is no size: plain wheel and Ctrl+wheel zoom.
  -- Outside crop mode, Ctrl+wheel zooms anchored at the pointer.
  | isWheel, inArea, croppingNow || modCtrl (meMods me) =
      let ed1 = wheelZoom (meButton me == MBWheelUp) row col ed
          ed2 = case (edImage ed1, activeAnno ed) of
            (Just idoc1, Just ad0) | isJust (adHover ad0), not croppingNow
                                   , toolHasBrush (apTool (edAnnoPrefs ed1)) ->
              let (pt1, _) = pointerSrc ed1 idoc1 me
                  (cx1, cy1, cw1, ch1) = imageCrop idoc1
                  Pt x1 y1 = pt1
                  onPic1 = x1 >= fromIntegral cx1 && x1 <= fromIntegral (cx1 + cw1)
                           && y1 >= fromIntegral cy1 && y1 <= fromIntegral (cy1 + ch1)
              in if onPic1 then setAnnoHover pt1 ed1 else clearAnnoHover ed1
            _ -> ed1
      in noEff ed2
  -- Plain wheel over the picture adjusts brush/stroke size along the ladder.
  | isWheel, inArea =
      noEff (annoStepSize (if meButton me == MBWheelUp then 1 else -1) ed)
  | isWheel =
      noEff (clearAnnoHover ed)
  -- (Alt+press turns the frame: 'cropGrab'.)
  | pressL, croppingNow = if inArea then noEff (cropPressAct (modAlt (meMods me)) pt scale ed) else noEff ed
  -- Outside crop, Alt+click sets the Clone/Heal sample source (Photoshop convention).
  | pressL, modAlt (meMods me) =
      if inArea && onPicture
        then let ed1 = setRetouchSource pt ed
                 ed2 = if edHoverSeen ed1 && toolHasBrush (apTool (edAnnoPrefs ed1))
                         then setAnnoHover pt ed1
                         else ed1
             in noEff ed2
        else noEff (clearAnnoHover ed)
  | pressL, inArea, onPicture, modCtrl (meMods me), apTool (edAnnoPrefs ed) == TText =
      noEff (annoReopenText pt scale ed)
  | pressL, inArea, onPicture = noEff (annoPress pt scale snap (if apTextOpen (edAnnoPrefs ed) then ed else closeToolCard ed))
  | pressL = noEff (clearAnnoHover ed)
  -- Pointer motion with no button held: preview the brush footprint on brush tools.
  | hoverMotion =
      if inArea && onPicture && not croppingNow && not (adPickSrc ad) && toolHasBrush (apTool (edAnnoPrefs ed))
        then noEff (setAnnoHover pt ed)
        else noEff (clearAnnoHover ed)
  | otherwise = noEff ed
  where
    lo = computeLayout ed
    row = meRow me - loTextTop lo
    col = meCol me - loTextLeft lo
    inArea = row >= 0 && row < loTextHeight lo && col >= 0 && col < loTextWidth lo
    pressL = mePressed me && not (meDrag me) && meButton me == MBLeft
    pressR = mePressed me && not (meDrag me) && meButton me == MBRight
    hoverMotion = meDrag me && meButton me == MBNone
    (pt, scale) = pointerSrc ed idoc me
    (cx, cy, cw, ch) = imageCrop idoc
    onPicture = let Pt x y = pt
                in x >= fromIntegral cx && x <= fromIntegral (cx + cw)
                   && y >= fromIntegral cy && y <= fromIntegral (cy + ch)
    snap = modShift (meMods me) || modCtrl (meMods me)
    isWheel = meButton me == MBWheelUp || meButton me == MBWheelDown
    ad = idAnno idoc
    croppingNow = isJust (adCrop ad)
    cropDrag = maybe False (isJust . cdDrag) (adCrop ad)
    drawDrag = case adDraft ad of
      Just DDrag{}    -> True
      Just DRetouch{} -> True
      _               -> False
    dragging = drawDrag || cropDrag
    dragTo = if cropDrag then cropDragAct snap pt else annoDragTo pt snap
    releaseAt e
      | cropDrag = noEff (cropReleaseAct snap pt e)
      | otherwise =
          let (e1, effs) = annoRelease pt snap e
              e2 = if edHoverSeen e1 && inArea && onPicture && toolHasBrush (apTool (edAnnoPrefs e1))
                     then setAnnoHover pt e1
                     else clearAnnoHover e1
          in (e2, effs)

-- | End a drag on the picture where it is (its release was lost): a stroke,
-- retouch stroke, or shape is committed; a crop frame stays where it was dragged.
editEndDrag :: Editor -> (Editor, [Effect])
editEndDrag ed = case activeAnno ed >>= adCrop of
  Just cd | isJust (cdDrag cd) -> noEff (editSettle ed)
  _ -> case activeAnno ed >>= adDraft of
    Just d@DRetouch{} -> retouchApply d ed
    _                 -> noEff (annoCommitDraft ed)

-- | Mouse handling on the edit canvas while a retouch job is already running:
-- lets the user draw and queue follow-up Clone/Heal/Spot strokes (up to
-- 'maxRetouchQueue') without dropping rapid dabs.
handleRetouchBusyMouse :: MouseEvent -> ImageDoc -> Editor -> (Editor, [Effect])
handleRetouchBusyMouse me idoc ed
  | editDragging ed =
      if mePressed me && not (meDrag me) && meButton me == MBLeft
        then let (ed1, effs1) = editEndDrag ed
                 (ed2, effs2) = handleRetouchBusyMouse me idoc ed1
             in (ed2, effs1 ++ effs2)
        else handleImageEditMouse me idoc ed
  | mePressed me && not (meDrag me) && meButton me == MBLeft && not (modAlt (meMods me))
  , inPic = handleImageEditMouse me idoc ed
  | meDrag me && meButton me == MBNone = handleImageEditMouse me idoc ed
  | otherwise = noEff ed
  where
    lo = computeLayout ed
    inPic = meRow me >= loTextTop lo && meRow me < loTextTop lo + loTextHeight lo
            && meCol me >= loTextLeft lo && meCol me < loTextLeft lo + loTextWidth lo

-- | A click on the image edit toolbar, @x@ cells from its left end. Tools and
-- actions place a message being typed first; the colour, size and fill
-- restyle it instead.
toolbarClick :: Int -> Editor -> (Editor, [Effect])
toolbarClick x ed = case toolbarHit (loTextWidth (computeLayout ed)) p (activeAnno ed >>= cropBarOf) x of
  Nothing -> noEff ed
  Just (TbTool TText) -> paletteClick (TbTool TText) ed
  Just it -> toolbarItemClick it (closeToolCard ed)
  where p = edAnnoPrefs ed

toolbarItemClick :: TbItem -> Editor -> (Editor, [Effect])
toolbarItemClick it ed = case it of
    TbTool t   ->
      let ed2 = setAnnoPrefs p { apTool = t } ed1
          ed3 = if not (toolIsRetouch t) && maybe False adPickSrc (activeAnno ed2)
                  then modAnno (\a -> annoTouch a { adPickSrc = False }) ed2
                  else ed2
      in noEff ed3 { edStatus = toolHelp (activeAnno ed3 >>= adSrc) t }
    TbCrop     -> noEff (cropBegin ed1)
    TbFill     -> noEff (annoRestyle (fillToggled p) ed)
    TbSwatch c -> noEff (annoRestyle (pickColor c p) ed)
    TbCustom   -> case apCustom p of
      Just c | c /= apColor p -> noEff (annoRestyle (pickColor c p) ed)
      _                       -> noEff (openAnnoColor ed)
    TbSizeDown -> noEff (annoStepSize (-1) ed)
    TbSizeUp   -> noEff (annoStepSize 1 ed)
    TbUndo     -> runAction MAUndo ed   -- (drops a message being typed)
    TbRedo     -> runAction MARedo ed1
    TbCopy     -> runAction MACopy ed1
    TbSave     -> runAction MASave ed1
    TbDone     -> toggleImageEdit ed1
    TbRotL     -> noEff (cropRotateAct (-10) ed)
    TbRotR     -> noEff (cropRotateAct 10 ed)
    TbCropReset -> noEff (cropResetAct ed)
    TbApply    -> cropApply Nothing ed
    TbCancel   -> noEff (cropCancel ed)
    _          -> noEff ed
  where
    p = edAnnoPrefs ed
    ed1 = annoCommitText ed

-- | Driver callback: what became of a crop ('EffCropImage'), installed by
-- 'cropDone'. The action that had the crop applied first (Save, Save As,
-- Copy, Done: 'cropFirst') then carries on as if it had just been asked.
cropResult :: CropReq -> Either String Image -> Editor -> (Editor, [Effect])
cropResult cr res ed = case cropDone cr res ed of
  (ed1, Just a)  -> runAction a ed1
  (ed1, Nothing) -> noEff ed1

-- | The picture's own Edit and File actions (see 'runAction'): undo and redo
-- its annotations, copy it, save it. A picture has no text, so the text
-- actions say what Copy does instead.
pictureAction :: MenuAction -> Editor -> (Editor, [Effect])
pictureAction a ed = case a of
  MAUndo   -> annoUndoAct ed
  MARedo   -> annoRedoAct ed
  MACopy   -> copyPicture ed
  MASave   -> imageSave ed
  MASaveAs -> imageSaveAs ed
  MACropImage          -> needEdit (noEff . cropBegin)
  MARotateCCW          -> needEdit (transformImage (OpTurn TurnCCW))
  MARotateCW           -> needEdit (transformImage (OpTurn TurnCW))
  MARotate180          -> needEdit (transformImage (OpTurn Turn180))
  MAFlipH              -> needEdit (transformImage (OpTurn FlipH))
  MAFlipV              -> needEdit (transformImage (OpTurn FlipV))
  MAResizeImage        -> needEdit openResizeDialog
  MAClearRetouchSource -> needEdit (noEff . clearRetouchSource)
  _        -> noEff ed { edStatus = "A picture has no text \x2014 Ctrl+C copies the picture" }
  where
    needEdit go
      | editingImage ed = go ed
      | otherwise       = noEff ed { edStatus = "Press E to enter image edit mode first" }

-- | Whole-picture image edit actions in the Edit menu (pruned unless editing a picture).
imageEditMenuActions :: [MenuAction]
imageEditMenuActions =
  [ MACropImage, MARotateCCW, MARotateCW, MARotate180
  , MAFlipH, MAFlipV, MAResizeImage, MAClearRetouchSource ]

-- | The actions 'pictureAction' answers for a bitmap picture.
pictureActions :: [MenuAction]
pictureActions =
  [MAUndo, MARedo, MACopy, MASave, MASaveAs, MACut, MAPaste, MASelectAll, MADelete]
    ++ imageEditMenuActions

-- | Keys in the paged read-only view of a too-large file.
--
-- Navigation only: there is no buffer to edit, and the file is far too big to
-- turn into one, so editing keys are swallowed rather than silently doing
-- nothing surprising. Global shortcuts (menus, window switching, quit, the
-- navigation history) still reach 'handleEditKey', exactly as in the image
-- view. Every branch ends with 'withPagerFill', which asks the driver for more
-- lines when the viewport has moved outside the window currently in memory.
handlePagerKey :: Key -> PagerDoc -> Editor -> (Editor, [Effect])
handlePagerKey key pg ed = case key of
  KArrow DUp m | hasShift m -> extend (-1)
  KArrow DDown m | hasShift m -> extend 1
  KPageUp m | hasShift m -> extend (-h)
  KPageDown m | hasShift m -> extend h
  KEsc | isJust (pgAnchor pg) -> go pg { pgAnchor = Nothing }
  KChar ' ' -> move h
  KChar ']' -> move h
  KChar '[' -> move (-h)
  KArrow DDown _   -> move 1
  KArrow DUp _     -> move (-1)
  KArrow DRight _  -> scrollH 8
  KArrow DLeft _   -> scrollH (-8)
  KPageDown _      -> move h
  KPageUp _        -> move (-h)
  KHome m | hasCtrl m -> go (Pg.pagerTop h pg)
  KEnd m  | hasCtrl m -> go (Pg.pagerBottom h pg)
  KHome _          -> go pg { pgLeft = 0 }
  KMouse me
    | meButton me == MBWheelDown -> go (Pg.pagerScroll h 3 pg)
    | meButton me == MBWheelUp   -> go (Pg.pagerScroll h (-3) pg)
    | mePressed me && meButton me == MBLeft ->
        let lo = computeLayout ed
            row = meRow me - loTextTop lo
        in if row >= 0 && row < h then if hasShift (meMods me) || meDrag me
                                  then extend (pgTop pg + row - pgCursor pg)
                                  else go (Pg.pagerMoveTo h (pgTop pg + row) pg)
                                  else withPagerFill (noEff ed)
    | otherwise -> withPagerFill (noEff ed)
  -- Editing is impossible here; say so once rather than appearing to work.
  KChar _     -> readOnlyNote
  KEnter      -> readOnlyNote
  KBackspace  -> readOnlyNote
  KDelete _   -> readOnlyNote
  KTab        -> readOnlyNote
  KPaste _    -> readOnlyNote
  _           -> withPagerFill (handleEditKey key ed)
  where
    h = max 1 (pagerHeight ed)
    go pg' = withPagerFill (noEff ed { edPager = Just pg' })
    move d = go (Pg.pagerMoveBy h d pg)
    extend d =
      let anchor = fromMaybe (pgCursor pg) (pgAnchor pg)
          target = max (anchor-127) (min (anchor+127) (pgCursor pg+d))
      in go (Pg.pagerMoveTo h target pg) { pgAnchor = Just anchor }
    scrollH d = go pg { pgLeft = max 0 (pgLeft pg + d) }
    readOnlyNote =
      withPagerFill (noEff ed { edStatus = "File is too large to edit \x2014 read-only paged view" })

-- | Keys in the formatted RTF view. A reader's view: it scrolls, and nothing
-- else touches it. Editing keys are swallowed with a note pointing at Alt+T
-- rather than silently editing markup the view is not showing, and everything
-- unhandled falls through to 'handleEditKey' so the global shortcuts (menus,
-- file switching, the explorer, workspace search) keep working.
handleRtfKey :: Key -> RtfDoc -> Editor -> (Editor, [Effect])
handleRtfKey key rd ed = case key of
  -- An e-book is divided into chapters, so it can be turned by them — the
  -- same keys the PDF view turns pages with. A document with no sections
  -- (an .rtf, a .docx) falls through to the read-only note below.
  KChar '[' | secs -> go (Rtf.rtfPrevSection h rd)
  KChar ']' | secs -> go (Rtf.rtfNextSection h rd)
  KChar 'p' | secs -> go (Rtf.rtfPrevSection h rd)
  KChar 'n' | secs -> go (Rtf.rtfNextSection h rd)
  -- Plain movement scrolls the *window*, which is what a reader's view is
  -- for, and deliberately leaves any selection alone so you can scroll to see
  -- the rest of what you highlighted. Shift+movement moves the caret and
  -- extends the selection, the way it does everywhere else.
  KArrow d m | hasShift m -> extend (arrowMove d)
  KArrow DDown _  -> scroll 1
  KArrow DUp _    -> scroll (-1)
  KArrow DLeft _  -> noEff ed
  KArrow DRight _ -> noEff ed
  KPageDown m | hasShift m -> extend (pageMove h)
  KPageUp m   | hasShift m -> extend (pageMove (-h))
  KChar ' '       -> scroll h
  KPageDown _     -> scroll h
  KPageUp _       -> scroll (-h)
  KHome m | hasShift m, hasCtrl m -> extend Rtf.rtfCaretTop
          | hasShift m            -> extend Rtf.rtfCaretHome
  KEnd m  | hasShift m, hasCtrl m -> extend Rtf.rtfCaretBottom
          | hasShift m            -> extend Rtf.rtfCaretEnd
  KHome _         -> go (Rtf.rtfGoTop rd)
  KEnd _          -> go (Rtf.rtfGoBottom h rd)
  -- Esc drops the selection (there is nothing else for it to cancel here).
  KEsc | isJust (Rtf.rtfSelection rd) -> go (Rtf.rtfClearSel rd)
  KMouse me
    | meButton me == MBWheelDown -> scroll 3
    | meButton me == MBWheelUp   -> scroll (-3)
    -- Everything else in the text area selects. The chrome that *does* take
    -- mouse input (menu bar, explorer, status zones, both scrollbars) is
    -- matched by 'dispatchKey' before it ever gets here, so what is left is a
    -- press, drag or release on the rendered document. It must never fall
    -- through to 'handleEditKey', which would drag a selection through the
    -- invisible markup buffer instead of this one.
    | otherwise -> noEff (handleRtfMouse me rd ed)
  -- The formatted view is a projection; typing belongs to the markup.
  KChar _     -> readOnlyNote
  KEnter      -> readOnlyNote
  KModEnter   -> readOnlyNote
  KBackspace  -> readOnlyNote
  KDelete _   -> readOnlyNote
  KTab        -> readOnlyNote
  KBackTab    -> readOnlyNote
  KPaste _    -> readOnlyNote
  _           -> handleEditKey key ed
  where
    h = max 1 (rtfHeight ed)
    secs = Rtf.rtfSectionCount rd > 0
    go rd' = noEff ed { edRtf = Just rd' }
    scroll d = go (Rtf.rtfScroll h d rd)
    -- A caret move brings the window with it, since the point of moving the
    -- caret is to see where it went.
    extend f = go (Rtf.rtfScrollToCaret h (Rtf.rtfExtendTo f rd))
    arrowMove d = case d of
      DUp    -> Rtf.rtfCaretUp
      DDown  -> Rtf.rtfCaretDown
      DLeft  -> Rtf.rtfCaretLeft
      DRight -> Rtf.rtfCaretRight
    pageMove n p = iterate (if n < 0 then Rtf.rtfCaretUp else Rtf.rtfCaretDown) p !! abs n
    readOnlyNote
      | Rtf.rtfDerived rd = noEff ed { edStatus = T.pack (containerRefusal ed) }
      | otherwise =
          noEff ed { edStatus = "Formatted view is read-only \x2014 Alt+T edits the RTF markup" }

-- | Mouse in the formatted view: select text to copy out of it.
--
-- Character for character the PDF view's ('handlePdfMouse'), because the two
-- views are the same reader over the same laid-out-line coordinates — double
-- click takes a word, triple a line, Shift+click extends what is there, and
-- 'edMouseSelecting' is set for the duration so the chrome's "not while a
-- selection drag is in progress" guards hold off. A plain click deliberately
-- leaves no caret behind: with no selection this view shows no cursor, so a
-- stray click should leave no trace.
handleRtfMouse :: MouseEvent -> RtfDoc -> Editor -> Editor
handleRtfMouse me rd ed
  | mePressed me && not (meDrag me) =
      case meClicks me of
        n | n >= 3    -> put (uncurry Rtf.rtfSelectRange (Rtf.rtfLineRange pos rd) rd)
          | n == 2    -> put (uncurry Rtf.rtfSelectRange (Rtf.rtfWordRange pos rd) rd)
          | hasShift (meMods me), isJust (rdAnchor rd) ->
              put (rd { rdCaret = Rtf.rtfClampPos rd pos })
          | otherwise ->
              (put (Rtf.rtfSelectRange pos pos rd)) { edMouseSelecting = True }
  | meDrag me && edMouseSelecting ed = put rd { rdCaret = Rtf.rtfClampPos rd pos }
  -- Release: a click that never moved leaves anchor == caret, which reads as
  -- no selection; drop the anchor so no cursor is drawn for it.
  | otherwise =
      (put (if isJust (Rtf.rtfSelection rd) then rd else Rtf.rtfClearSel rd))
        { edMouseSelecting = False }
  where
    lo = computeLayout ed
    pos = Rtf.rtfPosAtCell (tabWidthOf ed)
            (rdTop rd + (meRow me - loTextTop lo))
            (meCol me - loTextLeft lo) rd
    put rd' = ed { edRtf = Just rd' }

-- | Keys in the PDF reading view. A reader's view like the formatted RTF one,
-- with the addition PDF brings and no other view has: the document is divided
-- into pages, so it can be navigated by them ('[' and ']', and Go To, which
-- means \"page\" here rather than \"line\").
handlePdfKey :: Key -> PdfDoc -> Editor -> (Editor, [Effect])
handlePdfKey key _ ed | pageViewOn ed, Just pv <- edPageView ed = handlePdfPageKey key pv ed
handlePdfKey key pd ed = case key of
  -- Plain movement scrolls the *window*, which is what this view is for; it
  -- deliberately leaves any selection alone, so you can scroll to see the
  -- rest of what you highlighted. Shift+movement moves the caret and extends
  -- the selection, the way it does everywhere else.
  KArrow d m | hasShift m -> extend (arrowMove d)
  KArrow DDown _  -> scroll 1
  KArrow DUp _    -> scroll (-1)
  KArrow DLeft _  -> noEff ed
  KArrow DRight _ -> noEff ed
  KPageDown m | hasShift m -> extend (pageMove h)
  KPageUp m   | hasShift m -> extend (pageMove (-h))
  KChar ' '       -> scroll h
  KPageDown _     -> scroll h
  KPageUp _       -> scroll (-h)
  KHome m | hasShift m, hasCtrl m -> extend Pdf.pdfCaretTop
          | hasShift m            -> extend Pdf.pdfCaretHome
  KEnd m  | hasShift m, hasCtrl m -> extend Pdf.pdfCaretBottom
          | hasShift m            -> extend Pdf.pdfCaretEnd
  KHome _         -> go (Pdf.pdfGoTop pd)
  KEnd _          -> go (Pdf.pdfGoBottom h pd)
  KChar ']'       -> go (Pdf.pdfNextPage h pd)
  KChar '['       -> go (Pdf.pdfPrevPage h pd)
  KChar 'n'       -> go (Pdf.pdfNextPage h pd)
  KChar 'p'       -> go (Pdf.pdfPrevPage h pd)
  -- Esc drops the selection (there is nothing else for it to cancel here).
  KEsc | isJust (Pdf.pdfSelection pd) -> go (Pdf.pdfClearSel pd)
  KMouse me
    | meButton me == MBWheelDown -> scroll 3
    | meButton me == MBWheelUp   -> scroll (-3)
    | otherwise -> noEff (handlePdfMouse me pd ed)
  -- Nothing here is editable: there is no buffer under this view at all.
  KChar _     -> readOnlyNote
  KEnter      -> readOnlyNote
  KModEnter   -> readOnlyNote
  KBackspace  -> readOnlyNote
  KDelete _   -> readOnlyNote
  KTab        -> readOnlyNote
  KBackTab    -> readOnlyNote
  KPaste _    -> readOnlyNote
  _           -> handleEditKey key ed
  where
    h = max 1 (pdfHeight ed)
    go pd' = noEff ed { edPdf = Just pd' }
    scroll d = go (Pdf.pdfScroll h d pd)
    -- A caret move brings the window with it, since the point of moving the
    -- caret is to see where it went.
    extend f = go (Pdf.pdfScrollToCaret h (Pdf.pdfExtendTo f pd))
    arrowMove d = case d of
      DUp    -> Pdf.pdfCaretUp
      DDown  -> Pdf.pdfCaretDown
      DLeft  -> Pdf.pdfCaretLeft
      DRight -> Pdf.pdfCaretRight
    pageMove n p = iterate (if n < 0 then Pdf.pdfCaretUp else Pdf.pdfCaretDown) p !! abs n
    readOnlyNote = noEff ed { edStatus = "PDF view is read-only \x2014 [ and ] turn the page" }

-- | Keys in the PDF page view. One scheme, chosen so that every key does
-- the obvious thing at the fit and the zoomed view gets panning:
--
-- * pages: PgDn/PgUp, Space, @]@/@[@ (and @n@/@p@), Home/End for the first
--   and last page, Ctrl+G for any page; at the fit the arrows turn pages too;
-- * zoom: @+@/@-@ about the centre, Ctrl+wheel about the pointer, drag a
--   rectangle to zoom into it; once zoomed the plain wheel zooms about the
--   pointer as in the image view, and the arrows pan by a tenth of the view;
--   @0@, Esc or a click go back to the fit;
-- * at the fit the plain wheel turns pages (down = next);
-- * Alt+T reads the text (reflow view, same page), where Ctrl+F and Ctrl+C
--   live: both are sent there from here.
handlePdfPageKey :: Key -> PageView -> Editor -> (Editor, [Effect])
handlePdfPageKey key pv ed
  | pvFit pv == PageFitWidth = handlePageStripKey key pv ed
  | otherwise = case key of
  KPageDown _     -> turn 1
  KPageUp _       -> turn (-1)
  KChar ' '       -> turn 1
  KChar ']'       -> turn 1
  KChar '['       -> turn (-1)
  KChar 'n'       -> turn 1
  KChar 'p'       -> turn (-1)
  KHome _         -> noEff (pdfTurnTo 1 ed)
  KEnd _          -> noEff (pageViewEnd ed)
  KArrow d _
    | zoomed -> noEff (case d of
                         DLeft  -> pdfPan (-0.1) 0 ed
                         DRight -> pdfPan 0.1 0 ed
                         DUp    -> pdfPan 0 (-0.1) ed
                         DDown  -> pdfPan 0 0.1 ed)
    | otherwise -> turn (if d == DLeft || d == DUp then -1 else 1)
  KChar '+'       -> noEff (pdfZoomCentre True ed)
  KChar '='       -> noEff (pdfZoomCentre True ed)
  KChar '-'       -> noEff (pdfZoomCentre False ed)
  KChar '0'       -> noEff (refreshImage (zoomFull ed))
  KEsc | isJust (pvSel pv) -> noEff (clearSel ed)
  KEsc | zoomed   -> noEff (refreshImage (zoomFull ed))
  KChar c | c == 'w' || c == 'W' -> noEff (togglePageFit ed)
  KChar c | c == 's' || c == 'S' -> noEff (togglePageDrag ed)
  KChar c | c == 'a' || c == 'A' -> noEff (cyclePicView ed)
  KMouse me
    | meButton me == MBWheelUp || meButton me == MBWheelDown ->
        let down = meButton me == MBWheelDown
            lo = computeLayout ed
            row = meRow me - loTextTop lo
            col = meCol me - loTextLeft lo
        in if modCtrl (meMods me) || zoomed
             then noEff (wheelZoom (not down) row col ed)
             else turn (if down then 1 else -1)
    -- The select tool owns the drag (switching tools mid-drag ends it:
    -- 'togglePageDrag').
    | pvDrag pv == PageDragSelect -> noEff (pdfBoxMouse me ed)
    | otherwise -> noEff (handleImageMouse me (pvPic pv) ed)
  KChar _     -> readOnlyNote
  KEnter      -> readOnlyNote
  KBackspace  -> readOnlyNote
  KDelete _   -> readOnlyNote
  KTab        -> readOnlyNote
  KPaste _    -> readOnlyNote
  _           -> handleEditKey key ed
  where
    zoomed = isJust (idCrop (pvPic pv))
    turn d = noEff (pdfTurnTo (pvPage pv + d) ed)
    readOnlyNote = noEff ed { edStatus = "Page view \x2014 PgUp/PgDn turn pages, +/- zoom, W fit width, S select, Alt+T for the text" }
    clearSel e = e { edPageView = Just pv { pvSel = Nothing }, edStatus = "" }

-- | Keys in the fit-width layout of the page view: the pages are one
-- continuous column, so movement /scrolls/ (by rows, by screens, to a page's
-- top) instead of turning:
--
-- * Up/Down and the wheel scroll a few rows; PgDn/PgUp and Space a screen
--   (two rows of overlap); @]@/@[@ (and @n@/@p@) go to the next/previous
--   page's top; Home/End to the document's ends; Ctrl+G to any page;
-- * @+@/@-@ zoom about the centre, Ctrl+wheel about the pointer, @0@ (or a
--   click, or Esc) back to the width; zoomed past the view, Left/Right pan
--   (otherwise they turn pages, as at the fit);
-- * a drag zooms into its box or selects the text in it (S switches);
-- * W goes back to one page fitted in the window.
handlePageStripKey :: Key -> PageView -> Editor -> (Editor, [Effect])
handlePageStripKey key pv ed = case key of
  KPageDown _     -> noEff (stripScrollScreen 1 ed)
  KPageUp _       -> noEff (stripScrollScreen (-1) ed)
  KChar ' '       -> noEff (stripScrollScreen 1 ed)
  KChar ']'       -> page 1
  KChar '['       -> page (-1)
  KChar 'n'       -> page 1
  KChar 'p'       -> page (-1)
  KHome _         -> noEff (stripGoStart ed)
  KEnd _          -> noEff (stripGoEnd ed)
  KArrow DDown _  -> noEff (stripScrollRows 2 ed)
  KArrow DUp _    -> noEff (stripScrollRows (-2) ed)
  KArrow DLeft _  | stripPannable ed -> noEff (stripPan (-0.1) ed)
                  | otherwise -> page (-1)
  KArrow DRight _ | stripPannable ed -> noEff (stripPan 0.1 ed)
                  | otherwise -> page 1
  KChar '+'       -> noEff (stripZoomStep True (stripCentre ed) ed)
  KChar '='       -> noEff (stripZoomStep True (stripCentre ed) ed)
  KChar '-'       -> noEff (stripZoomStep False (stripCentre ed) ed)
  KChar '0'       -> noEff (stripZoomTo 1 (stripCentre ed) ed)
  KEsc | isJust (pvBox pv) -> noEff ed { edPageView = Just pv { pvBox = Nothing }, edMouseSelecting = False }
       | isJust (pvSel pv) -> noEff ed { edPageView = Just pv { pvSel = Nothing }, edStatus = "" }
       | pvZoom pv /= 1 -> noEff (stripZoomTo 1 (stripCentre ed) ed)
  KChar c | c == 'w' || c == 'W' -> noEff (togglePageFit ed)
  KChar c | c == 's' || c == 'S' -> noEff (togglePageDrag ed)
  KChar c | c == 'a' || c == 'A' -> noEff (cyclePicView ed)
  KMouse me
    | meButton me == MBWheelUp || meButton me == MBWheelDown ->
        let down = meButton me == MBWheelDown
            lo = computeLayout ed
            at = stripCellCentre ed (meRow me - loTextTop lo) (meCol me - loTextLeft lo)
        in if modCtrl (meMods me)
             then noEff (stripZoomStep (not down) at ed)
             else noEff (stripScrollRows (if down then 3 else -3) ed)
    | otherwise -> noEff (pdfBoxMouse me ed)
  KChar _     -> readOnlyNote
  KEnter      -> readOnlyNote
  KBackspace  -> readOnlyNote
  KDelete _   -> readOnlyNote
  KTab        -> readOnlyNote
  KPaste _    -> readOnlyNote
  _           -> handleEditKey key ed
  where
    page d = noEff (stripGoPage (pvPage pv + d) ed)
    readOnlyNote = noEff ed { edStatus = "Fit width \x2014 scroll or PgDn through the pages, ] next page, +/- zoom, W fit page, S select" }

-- | Mouse in the PDF view: select text to copy out of it.
--
-- Press, drag and release are the text view's ('mouseText'), and for the same
-- reasons — double-click takes a word, triple-click a line, and
-- 'edMouseSelecting' is set for the duration so the chrome's mouse guards
-- (\"not while a selection drag is in progress\") hold off. What is different
-- is that a plain click does *not* leave a caret behind: with no selection
-- this view shows no cursor, so a stray click should leave no trace.
handlePdfMouse :: MouseEvent -> PdfDoc -> Editor -> Editor
handlePdfMouse me pd ed
  | mePressed me && not (meDrag me) =
      case meClicks me of
        n | n >= 3    -> put (uncurry Pdf.pdfSelectRange (Pdf.pdfLineRange pos pd) pd)
          | n == 2    -> put (uncurry Pdf.pdfSelectRange (Pdf.pdfWordRange pos pd) pd)
          -- Shift+click extends the selection that is already there.
          | hasShift (meMods me), isJust (pdAnchor pd) ->
              put (pd { pdCaret = Pdf.pdfClampPos pd pos })
          | otherwise ->
              (put (Pdf.pdfSelectRange pos pos pd)) { edMouseSelecting = True }
  | meDrag me && edMouseSelecting ed = put pd { pdCaret = Pdf.pdfClampPos pd pos }
  -- Release: a click that never moved leaves anchor == caret, which reads as
  -- no selection; drop the anchor so no cursor is drawn for it.
  | otherwise =
      (put (if isJust (Pdf.pdfSelection pd) then pd else Pdf.pdfClearSel pd))
        { edMouseSelecting = False }
  where
    lo = computeLayout ed
    pos = Pdf.pdfPosAtCell (tabWidthOf ed)
            (pdTop pd + (meRow me - loTextTop lo))
            (meCol me - loTextLeft lo) pd
    put pd' = ed { edPdf = Just pd' }

-- | Attach a window-fill request to a paged-view result, if the viewport has
-- moved off what is loaded. The read is a seek plus a few screens, so it
-- resolves within the same event-loop iteration, before the frame is drawn.
withPagerFill :: (Editor, [Effect]) -> (Editor, [Effect])
withPagerFill (ed, effs) = case pagerFillRequest ed of
  Just (path, from, n) -> (ed, effs ++ [EffPagerFill path from n])
  Nothing              -> (ed, effs)

-- | Mouse on the image view: left-drag selects a rectangle that becomes the new
-- (zoomed) view; a single click — or Esc — snaps back to the whole image.
handleImageMouse :: MouseEvent -> ImageDoc -> Editor -> Editor
handleImageMouse me idoc ed
  -- the wheel zooms around the pointer (inside the picture's area, and not
  -- in the middle of a drag-to-zoom)
  | meButton me == MBWheelUp || meButton me == MBWheelDown =
      if inArea && isNothing (idDrag idoc)
        then wheelZoom (meButton me == MBWheelUp) row col ed
        else ed
  -- press: begin a drag if inside the image area
  | mePressed me && not (meDrag me) && meButton me == MBLeft =
      if inArea then modImage (\d -> d { idDrag = Just (row, col, row, col) }) ed else ed
  -- motion while a drag is active: grow the rectangle (clamped to the area)
  | meDrag me, Just (ar, ac, _, _) <- idDrag idoc =
      modImage (\d -> d { idDrag = Just (ar, ac, clampRow row, clampCol col) }) ed
  -- release: commit the rectangle (zoom) or treat as a click (reset)
  | not (mePressed me) && isJust (idDrag idoc) = finishImageDrag idoc ed
  | otherwise = ed
  where
    lo   = computeLayout ed
    rows = loTextHeight lo
    cols = loTextWidth lo
    row  = meRow me - loTextTop lo
    col  = meCol me - loTextLeft lo
    inArea = row >= 0 && row < rows && col >= 0 && col < cols
    clampRow r = max 0 (min (rows-1) r)
    clampCol c = max 0 (min (cols-1) c)

finishImageDrag :: ImageDoc -> Editor -> Editor
finishImageDrag idoc ed =
  case idDrag idoc of
    Nothing -> ed
    Just (ar, ac, br, bc) ->
      let r0 = min ar br; r1 = max ar br; c0 = min ac bc; c1 = max ac bc
          ed1 = modImage (\d -> d { idDrag = Nothing }) ed
      in refreshImage $
         if (r1 - r0) >= 1 && (c1 - c0) >= 1
           then modImage (\d -> d { idCrop = Just (fitCropToView ed idoc (cellRectToCrop ed idoc (r0,c0,r1,c1))) }) ed1
           else modImage (\d -> d { idCrop = Nothing }) ed1   -- a click: zoom out fully

-- | Entries for a menu: the dynamic open-files list for the Window menu,
-- otherwise the static definition. Used by both navigation and rendering.
entriesFor :: Editor -> Int -> [MenuEntry]
entriesFor ed mi
  | isWindowMenu mi = windowEntries ed
  -- Sessions are spliced first so the recents land *below* them (both splices
  -- insert immediately above the Settings…/Exit tail), and the mnemonic
  -- allocator runs last, over the finished list, which is the only place it can
  -- see which letters the static items and the numbered recents have claimed.
  | isFileMenu mi   = assignSessionMnemonics
                        (addRecentEntries ed
                          (addSessionEntries ed (pruneEntries ed (entriesOf mi))))
  | otherwise       = pruneEntries ed (entriesOf mi) ++ results ++ readers

  where
    readers | any (\case MEItem _ _ MAPageFit -> True; _ -> False) (entriesOf mi)
            , cs@(_:_) <- readerCommands ed = MESep : map Cmd.entry cs
            | otherwise = []
    results | any (\case MEItem _ _ MAFindInFiles -> True; _ -> False) (entriesOf mi)
            , Just ss <- edSearch ed, ssTotal ss > 0 =
                map Cmd.entry Cmd.results
            | otherwise = []

-- Hide context-dependent items: the File menu's "Revert" unless the active file
-- can be reverted, the View menu's "Table View" unless the active file is a CSV,
-- and the Edit menu's "Delete" unless there is a selection.
pruneEntries :: Editor -> [MenuEntry] -> [MenuEntry]
pruneEntries ed = map (coupleRelabel ed . relabelEntry ed)
                    . dropDirView . dropFolderView . dropGraphicsMode . dropProseMode
                    . dropRevert . dropCloseFolder . dropSaveAll . dropImageFind . dropDelete
                    . dropNextProblem . dropLineOps . dropFileProps . dropToggles . dropTV
                    . dropEditImage . dropImageEditActions . dropPictureText . dropTerm . dropCsvReadOnly
  where
    -- The folder view prunes what it refuses ('dirViewDisabledActions').
    dropDirView es
      | isJust (edDirView ed) = tidySeps (filter (\case MEItem _ _ a -> a `notElem` dirViewDisabledActions; _ -> True) es)
      | otherwise = es
    -- View > Folder View only where it can show (a pixel terminal).
    dropFolderView es
      | edGfxCaps ed = dropFollow es
      | otherwise = dropFollow (filter (\case MEItem _ _ MAFolderView -> False; _ -> True) es)
    -- Follow Terminal Folder, and the folder view's order and layout (plan
    -- 0050, section 4b), only mean something with a folder view in front.
    dropFollow es
      | isJust (edDirView ed) = es
      | otherwise = filter (\case MEItem _ _ a -> a /= MAFollowTerminal && a `notElem` folderViewActions; _ -> True) es
    -- View > Full Graphics Mode only on Kitty terminals with known cell pixels.
    dropGraphicsMode es
      | edGfxKitty ed && isJust (edCellPx ed) = es
      | otherwise = filter (\case MEItem _ _ MAToggleGraphicsMode -> False; _ -> True) es
    -- View > Prose View only on Kitty/GUI plain-text documents.
    dropProseMode es
      | edGfxKitty ed && isJust (edCellPx ed)
          && isNothing (edImage ed) && isNothing (edDirView ed)
          && isNothing (edPager ed) && isNothing (edRtf ed)
          && isNothing (edPdf ed) && isNothing (edCsv ed) = es
      | otherwise = filter (\case MEItem _ _ MAToggleProseMode -> False; _ -> True) es
    -- A read-only table: nothing that writes a cell ('csvReadOnlyDisabled').
    dropCsvReadOnly es
      | csvReadOnly ed = tidySeps (filter (\case MEItem _ _ a -> a `notElem` csvReadOnlyDisabled; _ -> True) es)
      | otherwise = es
    -- The terminal panel's entries that mean nothing now (no terminal, one
    -- terminal, a hidden panel, no pseudo-terminals) and the H2/H3 slots.
    dropTerm = tidySeps . filter (\case MEItem _ _ a | a `elem` termActions || a == MAFilterSelection -> termEntryWanted ed a
                                        _ -> True)
    -- Edit Image exists only where it can work: a bitmap picture on a
    -- terminal that shows pixels.
    dropEditImage es
      | imageEditable ed = es
      | otherwise = tidySeps (filter (\e -> case e of MEItem _ _ MAEditImage -> False; _ -> True) es)
    -- Whole-picture transforms and Crop live in the Edit menu only while
    -- image edit mode is active.
    dropImageEditActions es
      | editingImage ed = es
      | otherwise = tidySeps (filter keep es)
      where keep (MEItem _ _ a) = a `notElem` imageEditMenuActions
            keep MESep          = True
    -- A picture has no text to cut, paste or select ('pictureAction').
    dropPictureText es
      | bufferlessImage (edImage ed) = tidySeps (filter keep es)
      | otherwise = es
      where keep (MEItem _ _ a) = a `notElem` [MACut, MAPaste, MASelectAll]
            keep MESep          = True
    -- Next Problem only appears when it could have something to jump to:
    -- diagnostics are showing, or linting is on with an enabled, installed
    -- linter covering the active file's type.
    dropNextProblem es
      | nextProblemAvailable ed || termProblemsAvailable ed = es
      | otherwise = filter (\e -> case e of MEItem _ _ a -> a `notElem` [MANextProblem, MAPrevProblem]; _ -> True) es
    -- Line ending / BOM are meaningless for a read-only image or a PDF.
    dropFileProps es
      | isJust (edImage ed) || isJust (edPager ed) || isJust (edPdf ed)
        || containerViewActive ed = tidySeps (filter keep es)
      | otherwise = es
      where keep (MEItem _ _ a) = a `notElem` [MACycleLineEnding, MAToggleBom]
            keep MESep          = True
    -- Line operations act on the text buffer, which is stale/absent in the
    -- table and image views and is not what the formatted RTF view shows —
    -- hide the whole group there.
    dropLineOps es
      | isJust (edCsv ed) || isJust (edImage ed) || isJust (edPager ed)
        || isJust (edRtf ed) || isJust (edPdf ed) = tidySeps (filter keep es)
      | otherwise = es
      where keep (MEItem _ _ a) = a `notElem` lineOpActions
            keep MESep          = True
    -- Each view-mode entry survives only for the file type it applies to.
    dropTV = dropViewModes unwantedMode
    unwantedMode a = case a of
      MAToggleRtf   -> not (isRtfFile ed)
      MAToggleSvg   -> not (isSvgFile ed || isJust (activeVec ed))
      MATogglePageView -> isNothing (pageSrc ed) || isNothing (edPageView ed)
      MAPageFit -> not (pageViewOn ed)
      MAPageDrag -> not (pageViewOn ed)
      MAArchiveView -> not (containerViewActive ed || containerListing ed)
      -- A workbook keeps the freeze-header row (it is a view setting, and a
      -- spreadsheet has a header row more often than a CSV does) and loses
      -- the two that write: the table toggle has no text to toggle to, and
      -- sorting would rearrange a grid nothing can save.
      MAToggleFreezeHeader -> not (isCsvFile ed || isJust (edSheets ed))
      _             -> not (isCsvFile ed)
    -- In the read-only image view there is no text to search: drop the in-file
    -- Find / Replace / Go to Line entries (workspace Find/Replace in Files stay).
    dropImageFind es
      | isJust (edImage ed) || isJust (edPager ed) || isJust (edRtf ed)
        || isJust (edPdf ed) =
          let es' = filter keep es
          in if length es' == length es then es else tidySeps es'
      | otherwise = es
      where disabled | isJust (edPager ed) = pagerDisabledFind
                     | isJust (edRtf ed)   = rtfDisabledActions
                     | isJust (edPdf ed)   = pdfDisabledActions
                     | otherwise           = imageDisabledFind
            keep (MEItem _ _ a) = a `notElem` disabled || goToUnitOK a ed
            keep MESep          = True
    -- Save All only appears when more than one file is open and something is
    -- unsaved (there's nothing to "save all" of a single file).
    dropSaveAll es
      | fileCount ed > 1 && not (null (saveAllDocs ed)) = es
      | otherwise = filter (\e -> case e of MEItem _ _ MASaveAll -> False; _ -> True) es
    dropCloseFolder es
      | isJust (edExplorer ed) = es
      | otherwise = filter (\e -> case e of MEItem _ _ MACloseFolder -> False; _ -> True) es
    -- In the table view, and in the formatted RTF view (which does its own
    -- wrapping and has no gutter), the text-rendering toggles do nothing.
    dropToggles es = if isJust (edCsv ed) || isJust (edRtf ed) || isJust (edPdf ed)
                       then dropTextToggles es else es
    dropDelete es
      | isJust (getSelection ed) = es
      | otherwise = filter (\e -> case e of MEItem _ _ MADelete -> False; _ -> True) es
    dropRevert es
      | revertAvailable ed = es
      | otherwise = filter (\e -> case e of MEItem _ _ MARevert -> False; _ -> True) es

-- Drop the text-only View toggles (word wrap, line numbers, whitespace), plus a
-- separator left dangling at the end. Used in table view, where they're inert.
dropTextToggles :: [MenuEntry] -> [MenuEntry]
dropTextToggles es = dropTrailingSep (filter (not . isTextToggle) es)
  where
    isTextToggle (MEItem _ _ a) =
      a == MAToggleWordWrap || a == MAToggleLineNumbers || a == MAToggleWhitespace
    isTextToggle _ = False
    dropTrailingSep xs = case reverse xs of
      (MESep : rest) -> reverse rest
      _              -> xs

-- Rewrite value-carrying menu labels to show the document's current setting.
relabelEntry :: Editor -> MenuEntry -> MenuEntry
relabelEntry ed e = case e of
  -- The terminal panel's key is whatever @terminal-key@ says.
  MEItem lbl _ MAToggleTerminal -> MEItem lbl (T.pack (keySpecLabel (cfgTermKey (edConfig ed)))) MAToggleTerminal
  MEItem lbl _ MAOpenTerminal -> MEItem lbl (T.pack (keySpecLabel (cfgTermKey (edConfig ed)))) MAOpenTerminal
  -- (it keeps Maximise's letter: "Restore Panel" would need one of its
  -- own, and the menu has none left for it)
  MEItem _ acc MAMaximiseTerminal | tpMax (edTerm ed) -> MEItem "Un&maximise Panel" acc MAMaximiseTerminal
  -- The keys the Terminal menu shows are the panel's own, taken only
  -- while it has the keys ('tpFocused' outlives the menu): from the
  -- document Ctrl+PgUp/PgDn turn files and the report is plain F9.
  MEItem lbl _ a | a `elem` [MANextTerminal, MAPrevTerminal], not inPanel -> MEItem lbl "" a
  MEItem lbl _ a | a `elem` [MATermPrevCmd, MATermNextCmd], not inPanel || termF10Child ed -> MEItem lbl "" a
  MEItem lbl _ MATermActivity | inPanel -> MEItem lbl "Shift+F9" MATermActivity
  -- (Ctrl+Shift+` is only told from Ctrl+` by the kitty keyboard protocol)
  MEItem lbl _ MANewTerminal | not (edKittyKeys ed) -> MEItem lbl "" MANewTerminal
  -- A picture's Copy copies the picture (with its annotations).
  MEItem _ acc MACopy | bufferlessImage (edImage ed) -> MEItem "&Copy Image" acc MACopy
  -- The folder view's Cut, Copy and Paste are files (plan 0050).
  MEItem _ acc MACut | isJust (edDirView ed) -> MEItem "Cu&t Files" acc MACut
  MEItem _ acc MACopy | isJust (edDirView ed) -> MEItem "&Copy Files" acc MACopy
  MEItem _ acc MAPaste | isJust (edDirView ed) -> MEItem "&Paste Files" acc MAPaste
  MEItem _ acc MAEditImage | editingImage ed -> MEItem "Done Ed&iting" acc MAEditImage
  MEItem _ acc MATogglePageView | pageViewOn ed -> MEItem "&Reflow View" acc MATogglePageView
  MEItem _ acc MAPageFit | pageStripOn ed -> MEItem "Fit Pa&ge" acc MAPageFit
  MEItem _ acc MAPageDrag | maybe False ((== PageDragSelect) . pvDrag) (edPageView ed) -> MEItem "Drag &Zooms" acc MAPageDrag
  -- One action, two meanings: in the PDF view Go To takes a page number (see
  -- 'gotoLine'), so the menu has to say so — the dialog already does.
  MEItem _ acc MAGoToLine | isJust (edPdf ed) || docxPageOn ed ->
    MEItem "&Go to Page\x2026" acc MAGoToLine
  -- And two more units for the same one action: a workbook's sheets, an
  -- e-book's chapters.
  MEItem _ acc MAGoToLine | isJust (edSheets ed) ->
    MEItem "&Go to Sheet\x2026" acc MAGoToLine
  -- The folder view's Go To is a typed path (plan 0050, section 3).
  MEItem _ _ MAGoToLine | isJust (edDirView ed) ->
    MEItem "&Go to Folder\x2026" "Ctrl+L" MAGoToLine
  MEItem _ acc MAFollowTerminal ->
    MEItem (if followTermOn ed then "Fo&llow Terminal Folder: on" else "Fo&llow Terminal Folder: off") acc MAFollowTerminal
  -- The folder view's order and layout (plan 0050, section 4b): the layout
  -- row says what it switches to, the order in use its direction.
  -- (Ctrl+1 / Ctrl+2 reach us only under the kitty keyboard protocol)
  MEItem _ _ MAFolderLayout | Just dv <- edDirView ed, DV.dvDetails dv ->
    MEItem "&Grid View" (layoutKey "Ctrl+1") MAFolderLayout
  MEItem lbl _ MAFolderLayout -> MEItem lbl (layoutKey "Ctrl+2") MAFolderLayout
  MEItem lbl _ a | Just dv <- edDirView ed, Just k <- folderSortOf a ->
    MEItem lbl (sortArrow dv k) a
  MEItem _ acc MAFolderDirsFirst | Just dv <- edDirView ed ->
    MEItem (if dvDirsFirst dv then "Folders &First: on" else "Folders &First: off") acc MAFolderDirsFirst
  MEItem _ acc MAGoToLine | Just rd <- edRtf ed, Rtf.rtfSectionCount rd > 0 ->
    MEItem "&Go to Chapter\x2026" acc MAGoToLine
  -- One entry, both directions: from the rendered document it offers the
  -- archive, from the archive it offers the document back.
  MEItem _ acc MAArchiveView | containerListing ed ->
    MEItem "&Document View" acc MAArchiveView
  -- A DOCX with a page view spends Alt+T on page ↔ reflow; the archive is
  -- still a menu item away, without the accelerator.
  MEItem lbl _ MAArchiveView | isJust (edDocx ed), isJust (edPageView ed) ->
    MEItem lbl "" MAArchiveView
  -- Save As is an export in the buffer-less views, and says so.
  MEItem _ acc MASaveAs | isJust (edSheets ed) ->
    MEItem "&Export Sheet as CSV\x2026" acc MASaveAs
  MEItem _ acc MASaveAs | reportActive ed ->
    MEItem "Save a Cop&y\x2026" acc MASaveAs
  MEItem _ acc MASaveAs | isJust (exportSuggestion ed) ->
    MEItem "&Export as Text\x2026" acc MASaveAs
  MEItem _ acc MACycleLineEnding ->
    MEItem (T.pack ("Line E&ndings: " ++ eolName (edLineEnding ed))) acc MACycleLineEnding
  MEItem _ acc MAToggleBom ->
    MEItem (T.pack ("&UTF-8 BOM: " ++ (if edEncoding ed == Utf8Bom then "on" else "off"))) acc MAToggleBom
  MEItem _ acc MAToggleTheme ->
    MEItem (T.pack ("The&me: " ++ themeLabel (cfgTheme (edConfig ed)) ++ "\x2026")) acc MAToggleTheme
  MEItem _ acc MAToggleGraphicsMode ->
    MEItem (T.pack ("Full &Graphics Mode: " ++ (if cfgTextRender (edConfig ed) then "on" else "off"))) acc MAToggleGraphicsMode
  MEItem _ acc MAToggleProseMode ->
    MEItem (T.pack ("Prose &View: " ++ (if cfgProseMode (edConfig ed) then "on" else "off"))) acc MAToggleProseMode
  _ -> e
  where inPanel = tpFocused (edTerm ed) && termShowing ed
        layoutKey k = T.pack (layoutKeyFor ed k)

-- | A layout shortcut's label (plan 0050, section 4b): Ctrl+1 and Ctrl+2
-- are told from 1 and 2 only under the kitty keyboard protocol, so
-- elsewhere the menus show none (as for Ctrl+Shift+`).
layoutKeyFor :: Editor -> String -> String
layoutKeyFor ed k = if edKittyKeys ed then k else ""

-- The Edit menu's line-operation group (hidden outside the plain-text view).
-- Drop leading, trailing and consecutive separators (after entries were removed).
tidySeps :: [MenuEntry] -> [MenuEntry]
tidySeps es = reverse (dropWhile isSep (reverse (collapse (dropWhile isSep es))))
  where
    isSep MESep = True
    isSep _     = False
    collapse (MESep : rest@(MESep : _)) = collapse rest
    collapse (x : rest)                 = x : collapse rest
    collapse []                         = []

-- Remove the view-mode entries at the head of the View menu that do not apply
-- to this file — the table group (Table View, Freeze Header, Sort) and the
-- formatted-RTF entry — and, if that empties the group, the separator after
-- it. These actions only appear at the head of the View menu.
dropViewModes :: (MenuAction -> Bool) -> [MenuEntry] -> [MenuEntry]
dropViewModes unwanted es = case span isModeItem es of
  ([], _)   -> es                          -- not the View menu; leave it alone
  (kept, rest) ->
    let kept' = filter (\e -> case e of MEItem _ _ a -> not (unwanted a); _ -> True) kept
    in case (kept', rest) of
         ([], MESep : rest') -> rest'       -- nothing left: drop the separator too
         _                   -> kept' ++ rest
  where
    isModeItem (MEItem _ _ a) = a `elem` viewModeActions
    isModeItem _              = False

viewModeActions :: [MenuAction]
viewModeActions =
  [MAToggleCsv, MAToggleFreezeHeader, MASortColumn, MAToggleRtf, MAToggleSvg, MATogglePageView, MAPageFit, MAPageDrag, MAArchiveView]

windowEntries :: Editor -> [MenuEntry]
windowEntries ed =
  [ MEItem (T.pack (mark k ++ show (k + 1) ++ " " ++ dirty m ++ lbl)) "" (MASwitchFile k)
  | (k, (lbl, m)) <- zip [0 ..] (openDocInfo ed) ] ++
  map Cmd.entry Cmd.windows
  where
    active = length (edBefore ed)
    mark k = if k == active then "\x2713 " else "  "    -- active file
    dirty m = if m then "\x25cf " else "  "             -- unsaved changes (●)

-- The open files in order, each as (display name, has-unsaved-changes). The
-- active file's flag is the live 'edModified'; the rest use their snapshots.
openDocInfo :: Editor -> [(String, Bool)]
openDocInfo ed =
  map docInfo (edBefore ed) ++ [(activeLabel, edModified ed)] ++ map docInfo (edAfter ed)
  where
    docInfo d = (docName d, docModified d)
    activeLabel = activeDocName ed

------------------------------------------------------------------------------
-- Menu actions

runAction :: MenuAction -> Editor -> (Editor, [Effect])
runAction a ed0 =
  let (edR, effsR) = runActionCore a ed0
      (edF, effsF) = syncTermFocusReport (syncTermTheme (syncTermFocus edR))
  in (edF, effsF ++ effsR)

runActionCore :: MenuAction -> Editor -> (Editor, [Effect])
runActionCore a ed0 =
  -- Every action (menu, palette, shortcut, toolbar) settles a picture's
  -- drawing in progress first: a message being typed is placed, so Save,
  -- Close, Exit or a switch of file count it ('editSettle'). Undo is the
  -- exception: it drops the message ('annoUndoAct').
  let ed1 = (if a == MAUndo then id else editSettle) (leaveMenu ed0)
      -- From the terminal panel, a terminal action keeps the keys there and
      -- Copy/Paste act on the terminal; any other command is about the
      -- document, so the keys go back to it.
      ed = if edFocus ed1 == FTerm && a `notElem` (termActions ++ termKeepActions)
             then ed1 { edFocus = docFocus ed1 } else ed1
      originFocus = if edFocus ed0 == FMenu then edPickerOrigin ed0 else edFocus ed0
      navOrigin = ed { edFocus = originFocus, edSearchMode = edSearchMode ed0 }
      picker = ed { edPickerOrigin = originFocus, edSearchMode = edSearchMode ed0 }
  in if a `elem` coupleActions then coupleAction a ed
     else if a `elem` termActions then termAction a ed
     -- With errors read from terminal output, Next/Previous Problem walks
     -- them from any view (it opens their files), not only from text.
     else if a `elem` [MANextProblem, MAPrevProblem] && termProblemsAvailable ed
       then problemJump (if a == MANextProblem then 1 else -1) ed
     else if a == MAExit then workQuitGate ed
     else if edFocus ed == FTerm && a == MACopy then termCopy ed
     else if edFocus ed == FTerm && a == MAPaste then (ed, [EffPaste])
     else if bufferlessImage (edImage ed) && a `elem` pictureActions
       -- A bitmap picture's Undo/Redo are its annotations', its Copy and
       -- Save write the picture (keyboard shortcuts included).
       then pictureAction a ed
     else if isJust (edImage ed) && a `elem` imageDisabledFind
       -- In-file find is meaningless on a read-only image (also blocks the
       -- keyboard shortcuts Ctrl+F/R/G and F3, which bypass the pruned menu).
       then noEff ed { edStatus = "Not available in image view" }
     -- An SVG's picture view sits over a live, editable buffer: anything
     -- that would edit it through a cursor and selection the picture does not
     -- show is refused (Undo/Redo stay: their effect re-derives the picture).
     else if isJust (activeVec ed) && a `elem` svgPictureDisabled
       then noEff ed { edStatus = svgSourceNote }
     -- The folder view: nothing that addresses a buffer or a file's content.
     -- Find is its search field; Cut, Copy and Paste are files (plan 0050);
     -- Select All marks every file and folder (never ".."), never the hidden buffer.
     else if a `elem` [MAFind, MACut, MACopy, MAPaste, MASelectAll, MAGoToLine] && isJust (edDirView ed) then dirFindCopy a ed
     -- Alt+S (Sort by Column) is the folder view's next order (plan 0050, 4b).
     else if a == MASortColumn && isJust (edDirView ed) then dirSortKey DV.dvCycleSort ed
     else if isJust (edDirView ed) && a `elem` dirViewDisabledActions
       then noEff ed { edStatus = "Not available in the folder view" }
     else if isJust (edPager ed) && a `elem` pagerDisabledFind
       then noEff ed { edStatus = "Not available in the paged view of a large file" }
     else if isJust (edPager ed) && a `elem` [MASave, MASaveAll, MARevert]
       then noEff ed { edStatus = "This file is open read-only (too large to edit)" }
     -- As above, this also makes the keyboard shortcuts (Ctrl+F/R/G/X/V, F3)
     -- inert while the formatted view is showing, not just the pruned menu.
     else if isJust (edRtf ed) && a `elem` rtfDisabledActions && not (goToUnitOK a ed)
       then noEff ed { edStatus = if containerViewActive ed
                                    then T.pack (containerRefusal ed)
                                    else "Not available in the formatted view \x2014 Alt+T edits the RTF markup" }
     -- The page view draws the page and keeps no text model of its own, so
     -- finding goes to the reflow view (on the same page) and runs there,
     -- which is where the hit can be shown and copied; copying says where.
     else if pageViewOn ed && a `elem` [MAFind, MAFindNext, MAFindPrev]
       then runAction a (togglePageView ed)
     -- The page view's text is the select tool's (S, then drag a box).
     else if pageViewOn ed && a == MACopy
       then pdfCopyBox ed
     else if pageViewOn ed && a == MASelectAll
       then noEff (pdfSelectPage ed)
     else if pageViewOn ed && a `elem` [MACut, MAPaste]
       then noEff ed { edStatus = "The page view is read-only \x2014 Ctrl+C copies the text selected with S and a drag" }
     else if isJust (edPdf ed) && a `elem` pdfDisabledActions
       then noEff ed { edStatus = "Not available in the PDF view" }
     else if isJust (edPdf ed) && a `elem` [MASave, MASaveAll, MARevert]
       then noEff ed { edStatus = "A PDF is open read-only \x2014 this view cannot write one" }
     -- A container reading view has no buffer under it and no serialiser back
     -- to the format, so the same guard applies — and, for a workbook, to the
     -- table actions that would edit the grid. Guarding here and not only in
     -- 'pruneEntries' is what makes the keyboard shortcuts inert too.
     -- A DOCX's pages are laid out from the file, so its Revert re-reads the
     -- document view (the driver re-sniffs, as Alt+T from the listing does):
     -- what a page view refused with "changed on disk" offers.
     else if isJust (edDocx ed) && a == MARevert
       then case edPath ed of
              Just p -> (ed { edStatus = "Reading the document again\x2026" }, [EffContainerView p False])
              Nothing -> noEff ed
     else if containerViewActive ed && a `elem` containerDisabledActions
       then noEff ed { edStatus = T.pack (containerRefusal ed) }
     -- The table view of a read-only document: the shortcuts are inert
     -- like the pruned menu entries.
     else if csvReadOnly ed && a `elem` csvReadOnlyDisabled
       then noEff ed { edStatus = "File is read-only" }
     else case a of
       MANew        -> noEff (newFileFlow ed)
       MAToggleTerminal -> termAction a ed
       MAOpenTerminal -> termAction a ed
       MANewTerminal -> termAction a ed
       MACloseTerminal -> termAction a ed
       MANextTerminal -> termAction a ed
       MAPrevTerminal -> termAction a ed
       MAMaximiseTerminal -> termAction a ed
       MAHideTerminal -> termAction a ed
       MAClearScrollback -> termAction a ed
       MATermInterrupt -> termAction a ed
       MATermKill -> termAction a ed
       MATermTerminate -> termAction a ed
       MATermPause -> termAction a ed
       MATermResume -> termAction a ed
       MATermActivity -> termAction a ed
       MAHostSplit -> termAction a ed
       MATermPrevCmd -> termAction a ed
       MATermNextCmd -> termAction a ed
       MATermSendSelection -> coupleAction a ed
       MATermOpenOutput -> coupleAction a ed
       MATermOpenScrollback -> coupleAction a ed
       MATermErrors -> coupleAction a ed
       MATermRerun -> coupleAction a ed
       MAFilterSelection -> coupleAction a ed
       MAOpen       -> openBrowser ed
       MAToggleMark -> readerAction a ed
       MANextMark   -> readerAction a ed
       MAPrevMark   -> readerAction a ed
       MAZoomIn     -> readerAction a ed
       MAZoomOut    -> readerAction a ed
       MAZoomReset  -> readerAction a ed
       MAImageWidth -> readerAction a ed
       MAQuickOpen  -> openQuickOpen picker
       MAPalette    -> openPalette picker
       MASwitcher   -> openSwitcher picker
       MALastFile   -> case lastWindow ed of
         Just i -> runAction (MASwitchFile i) navOrigin
         Nothing -> noEff ed { edStatus = "No other open files" }
       MAReturnResults -> resumeResults ed
       MANextResult -> stepResult True ed
       MAPrevResult -> stepResult False ed
       MAOpenFolder -> openBrowserWith True ed
       MACloseFolder -> closeFolderFlow ed
       MASave       -> save ed
       MASaveAs     -> noEff (saveAsDialogFlow ed)
       MASaveAll    -> saveAll ed
       MARevert     -> revert ed
       MACloseFile  -> ensureDirViewLoaded (closeFlow ed)
       MAExit       -> quit ed
       MAUndo       -> noEff (undo ed)
       MARedo       -> noEff (redo ed)
       MACut        -> cut ed
       MACopy       -> copy ed
       MAPaste      -> (ed, [EffPaste])
       MADelete     -> noEff (deleteForwardOrSel ed)
       MASelectAll  -> noEff (selectAll ed)
       MADuplicateLine -> noEff (duplicateLinesDir True ed)
       MAMoveLineUp    -> noEff (moveLines (-1) ed)
       MAMoveLineDown  -> noEff (moveLines 1 ed)
       MADeleteLine    -> noEff (deleteLines ed)
       MAJoinLines     -> noEff (joinLines ed)
       MAToggleComment -> noEff (toggleComment ed)
       MAFind       -> noEff (openFind ed)
       MAFindNext   -> noEff (findAgain True ed)
       MAFindPrev   -> noEff (findAgain False ed)
       MAReplace    -> noEff (openReplace ed)
       MAFindInFiles    -> openSearchPanel False ed
       MAReplaceInFiles -> openSearchPanel True ed
       MAGoToDef    -> goToDefinition (edCursor ed) ed
       MAGoToLine   -> noEff (openGoTo ed)
       MAGoToBracket -> noEff (gotoBracket ed)
       MANavBack    -> navSync (navBack navOrigin)
       MANavFwd     -> navSync (navFwd navOrigin)
       MAToggleWordWrap    -> noEff (toggleWrap ed)
       MAToggleLineNumbers -> noEff (ensureVisible ed { edShowLineNumbers = not (edShowLineNumbers ed)
                                                      , edStatus = "" })
       MAToggleWhitespace  -> noEff ed { edShowWhitespace = not (edShowWhitespace ed) }
       MAToggleCsv  -> noEff (toggleCsv ed)
       MAToggleRtf  -> noEff (toggleRtf ed)
       MAToggleSvg  -> noEff (toggleSvg ed)
       MATogglePageView -> noEff (togglePageView ed)
       MAPageFit -> noEff (togglePageFit ed)
       MAPageDrag -> noEff (togglePageDrag ed)
       MAArchiveView -> archiveViewFlow ed
       MAToggleFreezeHeader -> noEff (toggleFreezeHeader ed)
       MASortColumn -> noEff (sortCsvColumn ed)
       MACycleLineEnding -> noEff (cycleLineEnding ed)
       MAToggleBom       -> noEff (toggleBom ed)
       MAToggleTheme     -> noEff (openDialog
                              (mkTheme (themeIndex (cfgTheme (edConfig ed)))) ed)
       MASettings        -> (openSettings ed, [EffDetectLinters])
       MANextProblem     -> problemJump 1 ed
       MAPrevProblem     -> problemJump (-1) ed
       MAToggleExplorer -> toggleExplorer ed
       MAFolderView -> folderViewAction ed
       MAFollowTerminal -> toggleFollowTerm ed
       MAFolderLayout -> case edDirView ed of
         Just dv -> dirSetLayout (if DV.dvDetails dv then FolderGrid else FolderDetails) ed
         Nothing -> noEff ed { edStatus = "Not a folder view" }
       MAFolderSortReverse -> dirSortKey DV.dvReverseSort ed
       MAFolderDirsFirst -> dirSortKey DV.dvToggleDirsFirst ed
       MAFolderSortName -> dirSortKey (DV.dvSortBy' FolderSortName) ed
       MAFolderSortDate -> dirSortKey (DV.dvSortBy' FolderSortDate) ed
       MAFolderSortSize -> dirSortKey (DV.dvSortBy' FolderSortSize) ed
       MAFolderSortType -> dirSortKey (DV.dvSortBy' FolderSortType) ed
       MAToggleGraphicsMode ->
         let on' = not (cfgTextRender (edConfig ed))
             cfg' = (edConfig ed) { cfgTextRender = on' }
             ed1 = ed { edConfig = cfg'
                      , edTextZoom = if on' then edTextZoom ed else 0
                      , edScrollPx = 0
                      , edStatus = if on'
                                     then T.pack ("Full graphics mode: on (" ++ textFontLabel (cfgTextFont cfg') ++ ")")
                                     else "Full graphics mode: off (terminal cells)"
                      }
         in noEff (ensureVisible ed1)
       MAToggleProseMode ->
         let on' = not (cfgProseMode (edConfig ed))
             cfg' = (edConfig ed)
                      { cfgProseMode  = on'
                      , cfgTextRender = if on' then True else cfgTextRender (edConfig ed)
                      }
             ed1 = ed { edConfig = cfg'
                      , edScrollPx = 0
                      , edStatus = if on'
                                     then "Prose view: on (proportional CMeDit Fine)"
                                     else "Prose view: off (monospace)"
                      }
         in noEff (ensureVisible ed1)
       MASwitchFile k
         | k >= 0, k < fileCount ed, k /= fileIndex ed - 1 ->
             ensureDirViewLoaded (switchToFile k (pushNavHere navOrigin))
         | otherwise -> noEff ed
       MARecentFile k -> case drop k (recentMenuPaths ed) of
                           (p : _) -> (pushNavIfFar (Just p) origin ed, [EffOpen p])
                           []      -> noEff ed
       -- A driver round trip, not a pure toggle: restoring is file IO by
       -- definition, and it runs the same code path the startup restore does.
       MARestoreSession k -> case drop k (sessionMenuList ed) of
                               (s : _) -> (ed, [EffRestoreSession (sumFile s)])
                               []      -> noEff ed
       MANextFile   -> cycleWindow 1 navOrigin
       MAPrevFile   -> cycleWindow (-1) navOrigin
       MAAbout      -> noEff (openAbout ed)
       MAHelp       -> noEff (openHelp ed)
       MAManual     -> noEff (openManual ed)
       MAEditImage   -> toggleImageEdit ed
       MACropImage          -> noEff ed { edStatus = "Only available while editing a picture" }
       MARotateCCW          -> noEff ed { edStatus = "Only available while editing a picture" }
       MARotateCW           -> noEff ed { edStatus = "Only available while editing a picture" }
       MARotate180          -> noEff ed { edStatus = "Only available while editing a picture" }
       MAFlipH              -> noEff ed { edStatus = "Only available while editing a picture" }
       MAFlipV              -> noEff ed { edStatus = "Only available while editing a picture" }
       MAResizeImage        -> noEff ed { edStatus = "Only available while editing a picture" }
       MAClearRetouchSource -> noEff ed { edStatus = "Only available while editing a picture" }
       MANop        -> noEff ed

-- | Actions run from the panel that leave the keys with it.
termKeepActions :: [MenuAction]
termKeepActions = [MACopy, MAPaste, MAAbout, MAHelp, MASettings, MAToggleTheme, MAPalette, MAExit]

toggleWrap :: Editor -> Editor
toggleWrap ed = ed { edWordWrap = not (edWordWrap ed)
                   , edStatus = if edWordWrap ed then "Word wrap off" else "Word wrap on" }

------------------------------------------------------------------------------
-- Settings dialog (File ▸ Settings…, Ctrl+,)

-- | Open the Settings dialog. The session toggles (word wrap, line numbers,
-- whitespace, CSV freeze) are reconciled *into* the config first, so the
-- rows show what the editor is actually doing right now — and Save persists
-- exactly what is on screen. The reconciled config is stashed so
-- Cancel\/Esc can put everything back.
openSettings :: Editor -> Editor
openSettings ed =
  let cfg = (edConfig ed) { cfgWordWrap       = edWordWrap ed
                          , cfgLineNumbers    = edShowLineNumbers ed
                          , cfgShowWhitespace = edShowWhitespace ed
                          , cfgFreezeHeader   = edFreezeHeader ed }
  in openDialog (mkSettings (edLintAvail ed) cfg) ed { edConfig = cfg, edSettingsStash = Just cfg }

-- | Interpret row @k@ of 'settingsSpec' set to value index @v@: update the
-- config AND the live session state, so every change is visible behind the
-- dialog immediately. Cancel re-applies the stashed config through this same
-- function, so apply and revert cannot disagree.
applySettingRow :: Int -> Int -> Editor -> Editor
applySettingRow k v ed = case k of
  0 -> ensureVisible (upd (\c -> c { cfgTabWidth = v + 1 }) ed)
  1 -> upd (\c -> c { cfgTabsToSpaces = on }) ed
  2 -> upd (\c -> c { cfgAutoIndent = on }) ed
  3 -> syncTermTheme (upd (\c -> c { cfgTheme = themeChoices !! min v (length themeChoices - 1) }) ed)
  4 -> ensureVisible ((upd (\c -> c { cfgWordWrap = on }) ed) { edWordWrap = on })
  5 -> ensureVisible ((upd (\c -> c { cfgLineNumbers = on }) ed) { edShowLineNumbers = on })
  6 -> (upd (\c -> c { cfgShowWhitespace = on }) ed) { edShowWhitespace = on }
  -- The scrollbars change the text area's width/height, so re-anchor the
  -- scroll like the wrap/line-number rows (csvPut when in table mode).
  7 -> rescroll (upd (\c -> c { cfgScrollBarV = on }) ed)
  8 -> rescroll (upd (\c -> c { cfgScrollBarH = on }) ed)
  9 -> upd (\c -> c { cfgTrimTrailingWs = on }) ed
  10 -> upd (\c -> c { cfgEnsureFinalNl = on }) ed
  11 -> let ed1 = (upd (\c -> c { cfgFreezeHeader = on }) ed) { edFreezeHeader = on }
        in maybe ed1 (\vw -> csvPut vw ed1) (edCsv ed1)   -- re-scroll under the new freeze
  -- Journalling is driver-side (the write-behind timer reads edConfig), so
  -- there is no session mirror to update here.
  12 -> upd (\c -> c { cfgJournal = on }) ed
  -- Likewise startup-only: nothing in this session reads it again.
  13 -> upd (\c -> c { cfgRestoreSession = on }) ed
  -- Read when an SVG is opened; nothing already open changes view.
  14 -> upd (\c -> c { cfgSvgPicture = on }) ed
  -- Likewise read when a PDF is opened.
  15 -> upd (\c -> c { cfgPdfView = [PageViewAuto, PageViewPage, PageViewReflow] !! max 0 (min 2 v) }) ed
  -- Read when a PDF is opened, like the row above.
  16 -> upd (\c -> c { cfgPdfFit = if on then PageFitWidth else PageFitPage }) ed
  17 -> upd (\c -> c { cfgPdfDrag = if on then PageDragSelect else PageDragZoom }) ed
  -- Read when a DOCX is opened, like the PDF rows.
  18 -> upd (\c -> c { cfgDocxView = [PageViewAuto, PageViewPage, PageViewReflow] !! max 0 (min 2 v) }) ed
  -- Read by the driver on its next freshness poll.
  19 -> upd (\c -> c { cfgAutoReload = on }) ed
  -- Read when a folder is opened; a folder view already open stays.
  20 -> upd (\c -> c { cfgFolderView = on }) ed
  -- Takes effect on the next frame: the labels are redrawn either way.
  21 -> upd (\c -> c { cfgFolderFont = on }) ed
  -- Read at the shell's next cd.
  -- (a menu's session toggle gives way to what Settings says)
  22 -> (upd (\c -> c { cfgFolderFollowTerm = on }) ed) { edFollowOn = Nothing }
  -- The driver's next frame starts (or stops asking for) the status.
  23 -> let ed1 = upd (\c -> c { cfgFolderGit = on }) ed
        in if on then ed1 else clearGitMarks ed1
  -- The folder view's layout and order (plan 0050, section 4b): read when a
  -- folder view opens; views already open keep their own.
  24 -> upd (\c -> c { cfgFolderLayout = if on then FolderDetails else FolderGrid }) ed
  25 -> upd (\c -> c { cfgFolderSort = toEnum (max 0 (min 3 v)) }) ed
  26 -> upd (\c -> c { cfgFolderSortDesc = on }) ed
  27 -> upd (\c -> c { cfgFolderDirsFirst = on }) ed
  _ | k == nEditingSettings ->                           -- master linting switch
    let ed1 = upd (\c -> c { cfgLint = on }) ed
    -- Off means no future pass will ever clear diagnostics, so drop them
    -- everywhere now (active doc and zipper) — squiggles must not outlive
    -- the feature being disabled.
    in if on then ed1
       else ed1 { edDiags = []
                , edBefore = map (\d -> d { docDiags = [] }) (edBefore ed1)
                , edAfter  = map (\d -> d { docDiags = [] }) (edAfter ed1) }
  _ | k > nEditingSettings, k - nEditingSettings - 1 < length linters ->  -- one row per linter
        let lid = linId (linters !! (k - nEditingSettings - 1))
            ed1 = upd (\c -> c { cfgLintOn = setLintOn lid on (cfgLintOn c) }) ed
        -- Turning a linter off immediately drops its squiggles on the active
        -- doc; zipper docs refresh on their next lint pass.
        in if on then ed1 else ed1 { edDiags = filter ((/= lid) . dgTool) (edDiags ed1) }
  -- The terminal rows. A value the row cannot show (a path, a key set by
  -- hand) is "custom", or the nearest choice: picking that, or Cancel
  -- re-applying it, leaves the config file's value alone.
  _ | k == termSettingsBase ->
        if v < length termShellChoices && v /= ixOfRow k (edConfig ed)
          then upd (\c -> c { cfgTermShell = termShellChoices !! v }) ed else ed
    | k == termSettingsBase + 1 ->
        if v /= ixOfRow k (edConfig ed)
          then relayout ((upd (\c -> c { cfgTermHeight = termHeightChoices !! max 0 (min 4 v) }) ed)
                           { edTerm = (edTerm ed) { tpHeight = Nothing } }) else ed
    | k == termSettingsBase + 2 ->
        if v /= ixOfRow k (edConfig ed)
          then upd (\c -> c { cfgTermScrollback = termScrollbackChoices !! max 0 (min 4 v) }) ed else ed
    | k == termSettingsBase + 3 -> upd (\c -> c { cfgTermIntegration = on }) ed
    | k == termSettingsBase + 4 ->
        if v < length termKeyChoices && v /= ixOfRow k (edConfig ed)
          then upd (\c -> c { cfgTermKey = termKeyChoices !! v }) ed else ed
    | k == termSettingsBase + 5 ->
        if v /= ixOfRow k (edConfig ed)
          then upd (\c -> c { cfgTermNotifyAfter = termNotifyChoices !! max 0 (min 5 v) }) ed else ed
  _ -> ed
  where
    ixOfRow r c = case drop r settingsSpec of
      ((_, _, _, ixOf, _) : _) -> ixOf c
      [] -> 0
    on = v == 1
    upd f e = e { edConfig = f (edConfig e) }
    rescroll e = maybe (ensureVisible e) (\vw -> csvPut vw e) (edCsv e)
    setLintOn lid b = map (\(i, x) -> if i == lid then (i, b) else (i, x))

-- | Esc or the Cancel button: re-apply the stashed config row by row (the
-- one code path settings changes ever travel), then close.
cancelSettings :: Editor -> Editor
cancelSettings ed =
  let restored = case edSettingsStash ed of
        Nothing  -> ed
        Just cfg -> foldl (\e (k, (_, _, _, ixOf, _)) -> applySettingRow k (ixOf cfg) e)
                          ed (zip [0 ..] settingsSpec)
  in cancelDialog restored { edSettingsStash = Nothing }

-- | Alt+S / View \x25b8 Sort by Column: sort the table rows by the current
-- column — ascending first, descending when already ascending. Respects the
-- frozen header row.
sortCsvColumn :: Editor -> Editor
sortCsvColumn ed = case edCsv ed of
  Nothing
    | isCsvFile ed -> ed { edStatus = "Sorting works in the table view (Alt+T to switch)" }
    | otherwise    -> ed { edStatus = "Sorting works in CSV table view" }
  Just v
    | edReadOnly ed -> ed { edStatus = "File is read-only" }
    | Csv.nRows v < 2 -> ed { edStatus = "Nothing to sort" }
    | otherwise ->
        let c = csvCurCol v
            keepHdr = edFreezeHeader ed
            asc = not (Csv.sortedAscBy c keepHdr v)
            v' = Csv.sortByColumn c asc keepHdr v
        in (csvMod v' ed)
             { edStatus = T.pack ("Sorted by " ++ Csv.colLabel c
                                  ++ (if asc then " ascending" else " descending")) }

-- Toggle pinning the first table row so the header stays visible while scrolling.
toggleFreezeHeader :: Editor -> Editor
toggleFreezeHeader ed =
  let ed1 = ed { edFreezeHeader = not (edFreezeHeader ed)
               , edStatus = if edFreezeHeader ed then "Header row unfrozen" else "Header row frozen" }
  in case edCsv ed1 of
       Just v  -> csvPut v ed1     -- re-scroll under the new freeze setting
       Nothing -> ed1

------------------------------------------------------------------------------
-- The update entry point

update :: Key -> Editor -> (Editor, [Effect])
-- A load or a picture write holds the document's input (below), not the
-- terminal panel's: what is typed into a shell must reach it (Ctrl+C at a
-- command that hangs, most of all) whatever the document is doing.
update key ed
  | docHeld ed, Just (ed1, effs1) <- termHeldKey key ed =
      let (ed', effsF) = syncTermFocusReport (syncTermFocus ed1)
      in (ed', effsF ++ effs1)
-- While a file is loading in the background, swallow input so nothing races the
-- load (the driver applies the result and clears the flag). Resize/EOF are
-- handled by the driver before reaching here, so they still work.
update _ ed | edQuitting ed, isJust (edSaving ed) = noEff ed
update KEsc ed | isJust (edLoading ed) = (ed, [EffCancelOpenQueue])
update _ ed | isJust (edLoading ed) = noEff ed
-- Likewise while a picture is being written (Save, Save As, Copy Image): the
-- document it is encoding must not change under it. Esc stops it.
update k ed0 | isJust (edImageBusy ed0) =
  let ed = noteHoverSeen k ed0
  in case k of
    KEsc         -> imageOutCancel ed
    KFocus False -> noEff (clearAnnoHover ed)
    KMouse me | not (editDragging ed), isJust (toolsAt ed (meRow me) (meCol me)) -> noEff ed
    KMouse me | isRetouchBusy ed, editCanvasLive ed, toolIsRetouch (apTool (edAnnoPrefs ed))
              , Just idoc <- edImage ed, isNothing (idVec idoc)
              , not (meButton me `elem` [MBWheelUp, MBWheelDown, MBRight]) ->
        handleRetouchBusyMouse me idoc ed
    _    -> noEff ed
-- An over-long paste arrives truncated (the parser caps it rather than letting
-- the terminal choose how much memory to hand us). Normalise it to a plain
-- paste here so every consumer — buffer, dialog field, CSV cell, search field —
-- keeps working, and say so on the status line rather than silently losing text.
update (KPasteTruncated t) ed =
  let (ed', effs) = update (KPaste t) ed
  in (setStatus "Paste was too large \x2014 only the first part was inserted" ed', effs)
update key ed0 =
  let ed = noteHoverSeen key ed0 in
  -- The formatted RTF view is derived from the buffer, so it is re-derived
  -- after every key rather than at the handful of sites that could move the
  -- buffer under it (Undo/Redo fall through to 'handleEditKey', a staged
  -- workspace replace lands from the driver, ...). Both checks inside
  -- 'refreshRtf' are O(1) when nothing changed — a pointer comparison and an
  -- Int comparison — and it is a no-op when the view is not showing.
  --
  -- 'refreshPdf' rides along for a narrower reason: nothing can edit a PDF, so
  -- only the *width* it was laid out for can move under it — but that width
  -- has more sources than the handful of sites that call 'relayout' (turning
  -- the scrollbar off in Settings changes it by a column). Its cache key
  -- comparison is as cheap, so it goes here rather than being chased.
  --
  -- A vector picture's cell raster rides along for the same reason as the
  -- PDF's width (a Settings change moves the text area under it): its check
  -- is a layout and a key comparison, and it is skipped for everything else.
  let refreshVecView e = if isJust (activePicVec e) then refreshImage (leaveSvgIfRenamed e) else e
      (ed1, effs1) = fmapEd (syncTermTheme . syncTermFocus . enforceAnnoHover . refreshVecView . refreshPdf . refreshRtf) (dispatchKey key ed)
      (ed2, effsF) = syncTermFocusReport ed1
      -- a followed move held while the user was busy lands once they are not
      (ed3, effsP) = followPendingStep (quickLookStep ed2)
      -- a name edited in place is committed when the keys go elsewhere
      (ed', effsI) = inlineStep ed3
      effs = effsF ++ effs1 ++ effsP ++ effsI
  -- When a menu has just been opened, refresh the active file's stale-on-disk
  -- flag so the File menu can offer Revert if the file changed underneath us —
  -- and, for the File menu specifically, re-read the sessions directory, for the
  -- same reason: another instance may have exited since we last looked.
      menuOpened = edFocus ed /= FMenu && edFocus ed' == FMenu
      opened     = [ EffStatFile p | menuOpened, Just p <- [edPath ed'] ]
                     ++ [ EffListSessions | menuOpened
                                          , isFileMenu (msMenuIx (edMenu ed')) ]
      next = if menuOpened then ed' { edPickerOrigin = edFocus ed } else ed'
      result | isJust (apPicker (edAnnoPrefs next)) || apTextOpen (edAnnoPrefs next)
             , not (editingImage next) || cropping next || edPath ed /= edPath next = closeToolCard next
             | otherwise = next
  in if isJust (edSaving ed) && any saveConflict effs
       then noEff ed { edStatus = "Wait for Save All to finish" }
       else (result, effs ++ opened)
  where fmapEd f (e, es) = (f e, es)

-- | Record that the terminal reports buttonless mouse motion (?1003). Until
-- it has, a click or release never leaves a brush outline behind: nothing
-- would ever move it.
noteHoverSeen :: Key -> Editor -> Editor
noteHoverSeen (KMouse me) ed
  | meDrag me && meButton me == MBNone && not (edHoverSeen ed) = ed { edHoverSeen = True }
noteHoverSeen _ ed = ed

-- | Clear the image-edit brush hover state whenever the canvas is no longer
-- live (menu/dialog/context-menu/panel open, edit mode exited), crop mode is
-- active, the active tool has no brush, or a non-canvas drag is running.
-- O(1) no-op when 'adHover' is already 'Nothing'.
enforceAnnoHover :: Editor -> Editor
enforceAnnoHover ed = case activeAnno ed of
  Just ad | isJust (adHover ad)
          , not (editCanvasLive ed)
            || (isJust (edImageBusy ed) && not (isRetouchBusy ed))
            || isJust (edCtxMenu ed)
            || isJust (edComplete ed)
            || isJust (adCrop ad)
            || not (toolHasBrush (apTool (edAnnoPrefs ed)))
            || isJust (edPanDrag ed)
            || edSidebarDrag ed
            || edScrollDrag ed
            || edHScrollDrag ed
    -> clearAnnoHover ed
  _ -> ed

-- Resolve SGR pixel reports and ordinary cell-centre clicks identically
-- for both the initial press and subsequent motion outside the card.
toolPointer :: Editor -> MouseEvent -> Int -> Int -> (Int,Int)
toolPointer ed me r c =
  let (cw,ch) = cellPxKey ed
  in case mePx me of
       Just (a,b) -> (a-c*cw,b-r*ch)
       Nothing -> ((meCol me-c)*cw+cw `div` 2,(meRow me-r)*ch+ch `div` 2)

-- Preview the colour in the wells and picker. Only release enters a recent
-- colour or recolours an annotation, so one gesture has one undo step.
colourDrag :: Bool -> MouseEvent -> TbItem -> AnnoPrefs -> Editor -> (Editor,[Effect])
colourDrag preview me it original ed
  | Just (r,c,cols,rows) <- toolsBox ed
  , let (cw,ch) = cellPxKey ed
  , (x,y,w,h,_,_) : _ <- [z | z@(_,_,_,_,key,_) <- paletteRects cols rows cw ch original, key == it] =
      let (px,py) = toolPointer ed me r c
          frac i n = max 0 (min 1 (fromIntegral i / fromIntegral (max 1 (n-1))))
          u = frac (px-x) w
          v = frac (py-y) h
          chosen = slotColour original
          colour = case it of
            TbHue ->
              let (_,s,b) = colourHSV chosen
                  hue = spectrumColour TbHue chosen u 0
              in if s == 0 || b == 0 then hue else spectrumColour TbField hue s (1-b)
            _ -> spectrumColour TbField chosen u v
          prefs = chooseColour colour original
      in if preview
           then noEff ed { edAnnoPrefs = prefs { apRecent = apRecent original }
                         , edToolsDrag = Just (PickToolColour it original) }
           else noEff (annoRestyle prefs (stopToolDrag ed))
  | otherwise = noEff (stopToolDrag ed)

stopToolDrag :: Editor -> Editor
stopToolDrag ed = case edToolsDrag ed of
  Just (PickToolColour _ p) -> ed { edToolsDrag = Nothing, edAnnoPrefs = p }
  _ -> ed { edToolsDrag = Nothing }

dispatchKey :: Key -> Editor -> (Editor, [Effect])
-- Terminal focus reports are the driver's cue to refresh disk state; focus-out
-- also clears any hovered image-edit brush outline so it does not stay frozen
-- while the terminal is unfocused, without disturbing focus/menus/dialogs.
dispatchKey (KFocus False) ed = termWindowFocus False (setImageCaretHidden True (clearAnnoHover (stopToolDrag ed)))
dispatchKey (KFocus True)  ed = termWindowFocus True (setImageCaretHidden False ed)
-- Terminal query replies are likewise consumed by the driver; if one slips
-- through to the pure model it means nothing here.
dispatchKey (KReply _) ed = noEff ed
-- A grabbed title bar owns motion even over the hint bar or explorer.
dispatchKey key ed
  | Just (PickToolColour it original) <- edToolsDrag ed = case key of
      KEsc -> noEff (stopToolDrag ed)
      KMouse me
        | meButton me `elem` [MBWheelUp,MBWheelDown] -> noEff ed
        | mePressed me && not (meDrag me) -> dispatchKey key (stopToolDrag ed)
        | otherwise -> colourDrag (meDrag me && meButton me == MBLeft) me it original ed
      _ -> dispatchKey key (stopToolDrag ed)
  | Just (MoveTools (dy,dx) origin) <- edToolsDrag ed =
      let stop = ed { edToolsDrag = Nothing }
          lo = computeLayout ed
      in case key of
        KEsc -> noEff stop { edToolsPos = origin }
        KMouse me | mePressed me && not (meDrag me) && meButton me == MBLeft -> dispatchKey key stop
                  | meButton me `elem` [MBWheelUp, MBWheelDown] -> noEff ed
                  | otherwise ->
                      let pos = (meRow me - loTextTop lo - dy, meCol me - loTextLeft lo - dx)
                          moved = ed { edToolsPos = pos }
                      in case toolsBox moved of
                        Just (r,c,_,_) -> noEff moved
                          { edToolsPos = (r - loTextTop lo,c - loTextLeft lo)
                          , edToolsDrag = if meDrag me && meButton me == MBLeft then edToolsDrag ed else Nothing }
                        Nothing -> noEff stop
        _ -> dispatchKey key stop
-- The explorer's right-click menu captures everything while it is up.
dispatchKey key ed
  | Just cm <- edCtxMenu ed = handleCtxMenuKey key cm ed
-- A press on a folder-view tile owns the mouse until its release (a click,
-- or a drag of files to a folder: plan 0050); Esc cancels the drag.
dispatchKey key ed
  | Just fd <- edFileDrag ed = fileDragKey key fd ed
-- A transfer over the tty runs in the background (plan 0051): Esc in the
-- folder view or the explorer cancels it, unless something closer takes the
-- Esc ('xferEscCancels': marks, a search or path field, a drag, a move or
-- copy Esc stops first; it is also when the hint bar offers it, and a click
-- on that hint arrives here through 'hintPressAt').
dispatchKey KEsc ed
  | xferEscCancels ed = xferCancel ed
-- An image edit drag owns the mouse until the button comes up, wherever the
-- pointer goes (over the toolbar, the explorer, the bars): nothing else may
-- open, focus or scroll mid-stroke. A fresh left press means the release
-- was lost (outside the window): the stroke ends where it was, and the press
-- is handled as usual.
dispatchKey key ed
  | KMouse me <- key, editDragging ed, Just idoc <- edImage ed =
      if mePressed me && not (meDrag me) && meButton me == MBLeft
        then let (ed1, effs1) = editEndDrag ed
                 (ed2, effs2) =
                   if isRetouchBusy ed1
                     then handleRetouchBusyMouse me idoc ed1
                     else if isJust (edImageBusy ed1)
                       then noEff ed1
                       else dispatchKey key ed1
             in (ed2, effs1 ++ effs2)
        else handleImageEditMouse me idoc ed
-- A panel-width drag swallows all mouse events until release, whatever the focus.
dispatchKey key ed
  | KMouse me <- key, edSidebarDrag ed = noEff (sidebarDragMove me ed)
-- So does a terminal-panel gesture (its edge, a selection, its scroll bar).
dispatchKey key ed
  | KMouse me <- key, termDragging ed = termDragMove me ed
-- And a press forwarded to a terminal's child (vim with mouse=a) owns the
-- mouse until its release, which the child must get wherever it happens.
dispatchKey key ed
  | KMouse me <- key, isJust (tpChildPress (edTerm ed)) = case termChildDrag me ed of
      Right r  -> r
      Left ed1 -> dispatchKey key ed1
-- A scrollbar-thumb drag swallows mouse events until release, likewise.
dispatchKey key ed
  -- A pan drag over a picture owns the mouse until it ends, wherever the
  -- pointer goes (like the scroll-bar drag).
  | KMouse me <- key, Just at <- edPanDrag ed = noEff (panDragMove me at ed)
  | KMouse me <- key, not (edScrollDrag ed || edHScrollDrag ed)
  , Just (y,x) <- toolsAt ed (meRow me) (meCol me) =
      let e = clearAnnoHover ed
          click = meButton me == MBLeft && mePressed me && not (meDrag me)
      in if isJust (edImageBusy ed) then noEff e else case () of
        _ | click && y == 0 && x < paletteWidth - 3 -> noEff e { edToolsDrag = Just (MoveTools (y,x) (edToolsPos e)) }
          | click && y == 0 && x < paletteWidth -> noEff (closeToolCard e) { edToolsVisible = False }
          | Just (r0,c0,cols,rows) <- toolsBox e
          , click || meButton me == MBNone
          , let (cw,ch) = cellPxKey e
                (px,py) = toolPointer e me r0 c0
          , (_,_,_,_,it,_) : _ <- [z | z@(cx,ry,n,m,_,_) <- paletteRects cols rows cw ch (edAnnoPrefs e),
                                      px >= cx, px < cx+n, py >= ry, py < ry+m] ->
              case it of
                TbTool TText | not click, apTool (edAnnoPrefs e) == TText -> noEff e { edStatus = "Click T to toggle text properties" }
                TbTool t | not click -> noEff e { edStatus = toolName t <> " (" <> T.singleton (toolKey t) <> ")" }
                _ | not click -> noEff e
                  | it == TbHue || it == TbField -> colourDrag True me it (edAnnoPrefs e) e
                  | otherwise -> paletteClick it e
          | meButton me == MBWheelUp -> noEff (annoStepSize 1 e)
          | meButton me == MBWheelDown -> noEff (annoStepSize (-1) e)
          | otherwise -> noEff e
  | KMouse me <- key, edFocus ed == FEdit, panStarts me ed = noEff (beginPan me ed)
  | KMouse me <- key, edScrollDrag ed = noEff (scrollDragMove me ed)
-- A horizontal scrollbar-thumb drag swallows mouse events until release too.
dispatchKey key ed
  | KMouse me <- key, edHScrollDrag ed = noEff (hScrollDragMove me ed)
-- A CSV column-width drag (grabbed on a header border) swallows the mouse too.
dispatchKey key ed
  | KMouse me <- key, Just c <- edCsvColDrag ed = noEff (csvColDragMove me c ed)
-- So does a CSV row-height drag (grabbed on a tall row's gutter handle).
dispatchKey key ed
  | KMouse me <- key, Just r <- edCsvRowDrag ed = noEff (csvRowDragMove me r ed)
-- A left press on a hint in the bottom bar presses its key: the key is
-- dispatched as if typed, so it meets every guard the key would. Releases,
-- motion and presses elsewhere on the row go on as before ('hintPressAt';
-- the drags above own the mouse first, so one released over the bar ends
-- without pressing a hint).
dispatchKey key ed
  | KMouse me <- key, Just k <- hintPressAt ed me = dispatchKey k ed
-- The mouse's Back and Forward buttons (8 and 9) are Go Back and Go Forward
-- wherever the history applies; over the terminal panel they are the
-- panel's (a program tracking the mouse gets them), and under a dialog or
-- an open menu they do nothing. Their releases are nothing either.
dispatchKey key ed
  | KMouse me <- key, meButton me `elem` [MBBack, MBForward] = navButtonMouse me ed
-- The terminal panel's keys that work from the document, the search view,
-- the explorer and the panel alike: the toggle (Ctrl+` by default) and a new
-- terminal (Ctrl+Shift+`). And the mouse over the panel goes to the panel,
-- unless a text selection drag in the document owns it.
dispatchKey key ed
  | edFocus ed `elem` termKeyFoci, isTermToggle ed key = termToggle ed
  | edFocus ed `elem` termKeyFoci, key == KCtrlShiftChar '`' = termAction MANewTerminal ed
  -- The Terminal Activity report: F9, and Shift+F9 everywhere (in the
  -- panel plain F9 is the child's: htop and mc use it).
  | KFn 9 m <- key, edFocus ed `elem` termKeyFoci, not (modCtrl m), not (modAlt m)
  , modShift m || edFocus ed /= FTerm = runAction MATermActivity ed
  -- (the completion popup is drawn over the panel when the text area is
  -- too short for it: a click on one of its rows is the popup's)
  | KMouse me <- key, edFocus ed `elem` termKeyFoci, not (edMouseSelecting ed)
  , inTermPanel ed me, not (overCompletePopup me ed) = termMouse me ed
dispatchKey key ed
  | edFocus ed `elem` [FEdit,FSearch,FExplorer], isNothing (edComplete ed), isNothing (edQuickLook ed)
  , isNothing (edInline ed), not (editDragging ed) =
      case key of
        _ | Just act <- Cmd.lookupKey key Cmd.windows -> runAction act ed
          | Just act <- Cmd.lookupKey key Cmd.results -> runAction act ed
          | edFocus ed == FEdit, Just act <- Cmd.lookupKey key (readerCommands ed) -> runAction act ed
        KCtrlShiftChar 'p' -> runAction MAPalette ed
        KAltChar '.' -> cycleWindow 1 ed
        KAltChar ',' -> cycleWindow (-1) ed
        KAltChar c | c >= '1' && c <= '9' -> handleAlt c ed
        KArrow DLeft m | hasAlt m && not (hasShift m) -> runAction MANavBack ed
        KArrow DRight m | hasAlt m && not (hasShift m) -> runAction MANavFwd ed
        KPageUp m | hasCtrl m -> runAction MAPrevFile ed
        KPageDown m | hasCtrl m -> runAction MANextFile ed
        _ -> dispatchFocused key ed
  | otherwise = dispatchFocused key ed

dispatchFocused :: Key -> Editor -> (Editor, [Effect])
dispatchFocused key ed = case edFocus ed of
  -- The terminal panel: the menu bar stays reachable (F10, and the mouse),
  -- a press elsewhere hands the keys back to whatever it lands on, the
  -- wheel scrolls what is under the pointer and leaves the keys here, and
  -- every other key is the child's.
  FTerm | KMouse me <- key -> termOutsideMouse me ed
        -- Shift+F10: the header's menu (signals, the report)
        | KFn 10 m <- key, modShift m -> noEff (termCtxAtHeader ed)
        -- (a full-screen program gets F10: 'termF10Child')
        | KFn 10 _ <- key, not (termF10Child ed) -> noEff (enterMenu ed)
        | otherwise -> handleTermKey key ed
  -- The Find/Replace dialogs keep a live match count in their message line;
  -- any key other than Up/Down ends a history-browsing run.
  FDialog  -> let prevDlg = edDialog ed
                  (ed', effs) = handleDialogKey key ed
                  ed'' = case key of
                    KArrow DUp _   -> ed'
                    KArrow DDown _ -> ed'
                    _              -> ed' { edHistPos = Nothing }
                  -- The seeded-term "replace on first keystroke" window closes
                  -- after any key at all, but not after an event nobody
                  -- pressed: the release of the click that opened the
                  -- dialog from a menu, the pointer moving, the wheel, a
                  -- focus change, a resize, a terminal's reply.
                  ed3 = case edDialog ed'' of
                    Just d' | dlgPristine d', not (passiveEvent key) -> ed'' { edDialog = Just d' { dlgPristine = False } }
                    _ -> ed''
              in (syncResizeDialog prevDlg (refreshFindCount ed3), effs)
  FMenu    -> handleMenuKey key ed
  FBrowser -> handleBrowserKey key ed
  FDefPick -> handleDefPickKey key ed
  FQuickOpen -> handleQuickOpenKey key ed
  FExplorer -> handleExplorerKey key ed
  -- A press on the menu bar opens a menu over the search view (it stays drawn).
  FSearch | KMouse me <- key, menuBarPress ed me -> noEff (mouseMenuBar (meCol me) ed)
  -- A press in the explorer panel routes there even while the search view is up.
  FSearch | KMouse me <- key, not (edMouseSelecting ed), inExplorerRegion ed me -> explorerMouse me ed
  -- A press on the scrollbar column jumps/drags the results.
  FSearch | KMouse me <- key, scrollBarPress ed me -> noEff (scrollBarClick me ed)
  FSearch  -> handleSearchKey key ed
  -- A press on the menu bar opens a menu regardless of the FEdit sub-mode (text
  -- or CSV table), so it has to be handled before the text/CSV mouse split.
  FEdit | KMouse me <- key, menuBarPress ed me -> noEff (mouseMenuBar (meCol me) ed)
  -- A press in the explorer panel routes to it (and focuses it) even from FEdit,
  -- unless a text selection drag is in progress (don't hijack it mid-drag).
  FEdit | KMouse me <- key, not (edMouseSelecting ed), inExplorerRegion ed me -> explorerMouse me ed
  -- A press on the status bar's Ln/Col, INS/OVR, encoding or line-ending cells
  -- acts on that property (handled before the text/CSV/image split so it works
  -- in every document mode).
  FEdit | KMouse me <- key, not (edMouseSelecting ed), statusBarPress ed me -> statusClick (meCol me) ed
  -- A press on the scrollbar column jumps there and starts a thumb drag
  -- (before the text/CSV split so it works in both).
  FEdit | KMouse me <- key, not (edMouseSelecting ed), scrollBarPress ed me -> noEff (scrollBarClick me ed)
  -- A press on the horizontal scrollbar row jumps there and starts a drag.
  FEdit | KMouse me <- key, not (edMouseSelecting ed), hScrollBarPress ed me -> noEff (hScrollBarClick me ed)
  -- The Ctrl+Space completion popup captures keys while it is up.
  FEdit | Just cp <- edComplete ed -> handleCompleteKey key cp ed
  -- The folder view (plan 0047) has no buffer and no other view under it.
  FEdit | Just dv <- edDirView ed -> handleDirViewKey key dv ed
  -- Image view is a separate mode (like CSV) and takes priority over text/CSV.
  FEdit | Just idoc <- edImage ed -> handleImageKey key idoc ed
  FEdit | Just pg <- edPager ed    -> handlePagerKey key pg ed
        -- a DOCX's page view is a mode of its reflow view, so it comes first
        | docxPageOn ed, Just pv <- edPageView ed -> handlePdfPageKey key pv ed
        | Just rd <- edRtf ed      -> handleRtfKey key rd ed
        | Just pd <- edPdf ed      -> handlePdfKey key pd ed
  FEdit    -> case edCsv ed of
                Just v  -> handleCsvKey key v ed
                -- the Terminal Activity report's own keys (Enter, r, c, k, K, e)
                Nothing | Just r <- reportKey key ed -> r
                Nothing -> handleEditKey key ed

-- | A press of the mouse's Back or Forward button ('dispatchKey').
navButtonMouse :: MouseEvent -> Editor -> (Editor, [Effect])
navButtonMouse me ed
  | edFocus ed `elem` termKeyFoci, not (edMouseSelecting ed), inTermPanel ed me = termMouse me ed
  | not (mePressed me) || meDrag me = noEff ed
  | edFocus ed `notElem` [FEdit, FExplorer, FSearch, FTerm] = noEff ed
  | meButton me == MBBack = runAction MANavBack ed
  | otherwise = runAction MANavFwd ed

-- | Handle a terminal resize: record the new size and re-clamp scrolling. The
-- image view re-scales to the new size, and the reflowing views (RTF, PDF)
-- re-wrap to the new width — all three are keyed on the size, so this is a
-- comparison when nothing moved.
resize :: (Int, Int) -> Editor -> Editor
resize size ed = clearAnnoHover (refreshPdf (refreshRtf (refreshImage (ensureVisible ed { edSize = size }))))

------------------------------------------------------------------------------
-- Edit-mode key handling

handleEditKey :: Key -> Editor -> (Editor, [Effect])
handleEditKey key ed0 = editKey key ed
  where
    -- Any keystroke dismisses the link-hover status hint; mouse events
    -- manage it themselves in 'handleMouse'.
    ed | KMouse _ <- key         = ed0
       | isJust (edHoverUrl ed0) = ed0 { edHoverUrl = Nothing }
       | otherwise               = ed0

editKey :: Key -> Editor -> (Editor, [Effect])
editKey key ed = case key of
  -- Global shortcuts
  KCtrlChar 'q' -> runAction MAExit ed
  KCtrlChar ',' -> runAction MASettings ed
  KCtrlChar 's' -> runAction MASave ed
  KCtrlChar 'o' -> runAction MAOpen ed
  KCtrlChar 'n' -> runAction MANew ed
  KCtrlChar 'p' -> runAction MAQuickOpen ed
  KCtrlChar 'w' -> runAction MACloseFile ed
  KCtrlChar 'z' -> runAction MAUndo ed
  KCtrlChar 'y' -> runAction MARedo ed
  KCtrlChar 'x' -> runAction MACut ed
  KCtrlChar 'c' -> runAction MACopy ed
  KCtrlChar 'v' -> runAction MAPaste ed
  KCtrlChar 'a' -> runAction MASelectAll ed
  KCtrlChar 'f' -> runAction MAFind ed
  KCtrlChar 'r' -> runAction MAReplace ed
  KCtrlChar 'g' -> runAction MAGoToLine ed
  KCtrlChar 'b' -> runAction MAToggleExplorer ed -- show / focus / collapse the explorer
  KCtrlChar 'k' -> cut ed                       -- nano-style cut line
  KCtrlChar 'l' -> runAction MAGoToLine ed
  KCtrlChar 'h' -> noEff (deleteWordLeft ed)    -- Ctrl+Backspace (^H): delete word back
  KCtrlChar 'd' -> runAction MADuplicateLine ed
  KCtrlChar 'j' -> runAction MAJoinLines ed     -- only reachable under the Kitty protocol (legacy ^J is Enter); Alt+J is the portable binding
  KCtrlChar '_' -> runAction MAToggleComment ed -- legacy Ctrl+/ arrives as ^_ (0x1f)
  KCtrlChar '/' -> runAction MAToggleComment ed -- Kitty-protocol Ctrl+/
  KCtrlChar ']' -> runAction MAGoToBracket ed   -- jump to matching bracket
  KCtrlChar ' ' -> noEff (startComplete ed)     -- word completion popup
  KCtrlChar '=' | textOverlayActive ed -> noEff (textZoomBy 1 ed)
  KCtrlChar '+' | textOverlayActive ed -> noEff (textZoomBy 1 ed)
  KCtrlChar '-' | textOverlayActive ed -> noEff (textZoomBy (-1) ed)
  KCtrlChar '0' | textOverlayActive ed -> noEff (textZoomReset ed)

  -- Ctrl+Shift+F/H kept as aliases for terminals that pass them through; the
  -- primary bindings are F4/F6 below (many terminals grab Ctrl+Shift+letter).
  KCtrlShiftChar 'f' -> runAction MAFindInFiles ed     -- workspace-wide find
  KCtrlShiftChar 'h' -> runAction MAReplaceInFiles ed  -- workspace-wide replace
  KCtrlShiftChar 's' -> runAction MASaveAs ed          -- Ctrl+Shift+S: Save As
  KCtrlShiftChar 'k' -> runAction MADeleteLine ed      -- Ctrl+Shift+K: delete line
  KCtrlShiftChar 'p' -> runAction MAPalette ed         -- Ctrl+Shift+P: command palette
  KCtrlShiftChar _   -> noEff ed

  KFn 1 _ -> runAction MAHelp ed
  KFn 3 m | hasShift m -> runAction MAFindPrev ed
          | otherwise  -> runAction MAFindNext ed
  KFn 4 _ -> runAction MAFindInFiles ed     -- workspace-wide find
  KFn 6 _ -> runAction MAReplaceInFiles ed  -- workspace-wide replace
  KFn 8 m | modShift m -> runAction MAPrevProblem ed
          | otherwise  -> runAction MANextProblem ed     -- jump to the next linter diagnostic
  -- Shift+F10 over a selection is the right-click menu, from the keyboard.
  KFn 10 m | modShift m, plainTextShowing ed, hasSelection ed -> noEff (textCtxAtCursor ed)
  KFn 10 _ -> noEff (enterMenu ed)
  KFn 12 _ -> goToDefinition (edCursor ed) ed   -- Sublime's Goto Definition key

  KAltChar c -> handleAlt c ed

  -- Navigation
  KArrow DLeft  m | hasCtrl m -> noEff (moveHoriz (hasShift m) (\e -> wordLeft (edCursor e) (edBuffer e)) ed)
                  | hasAlt m, not (hasShift m) -> navBack ed    -- Alt+Left: go back
                  | otherwise -> noEff (moveHoriz (hasShift m) (\e -> moveLeft (edCursor e) (edBuffer e)) ed)
  KArrow DRight m | hasCtrl m -> noEff (moveHoriz (hasShift m) (\e -> wordRight (edCursor e) (edBuffer e)) ed)
                  | hasAlt m, not (hasShift m) -> navFwd ed     -- Alt+Right: go forward
                  | otherwise -> noEff (moveHoriz (hasShift m) (\e -> moveRight (edCursor e) (edBuffer e)) ed)
  KArrow DUp    m | hasCtrl m -> noEff (scrollLine (-1) ed)
                  | hasAlt m, hasShift m -> noEff (duplicateLinesDir False ed)  -- copy line up
                  | hasAlt m  -> noEff (moveLines (-1) ed)
                  | otherwise -> noEff (moveVert (hasShift m) (-1) ed)
  KArrow DDown  m | hasCtrl m -> noEff (scrollLine 1 ed)
                  | hasAlt m, hasShift m -> noEff (duplicateLinesDir True ed)   -- copy line down
                  | hasAlt m  -> noEff (moveLines 1 ed)
                  | otherwise -> noEff (moveVert (hasShift m) 1 ed)

  KHome m | hasCtrl m -> noEff (moveHoriz (hasShift m) (const docStart)
                                  (pushNavIfFar (edPath ed) docStart ed))
          | otherwise -> noEff (moveHoriz (hasShift m) (\e -> smartHome e) ed)
  KEnd  m | hasCtrl m -> noEff (moveHoriz (hasShift m) (\e -> docEnd (edBuffer e))
                                  (pushNavIfFar (edPath ed) (docEnd (edBuffer ed)) ed))
          | otherwise -> noEff (moveHoriz (hasShift m) (\e -> lineEnd (edCursor e) (edBuffer e)) ed)

  KPageUp   m | hasCtrl m -> runAction MAPrevFile ed
              | otherwise -> noEff (moveVert (hasShift m) (negate (pageSize ed)) ed)
  KPageDown m | hasCtrl m -> runAction MANextFile ed
              | otherwise -> noEff (moveVert (hasShift m) (pageSize ed) ed)

  KDelete m | hasCtrl m -> noEff (deleteWordRight ed)      -- Ctrl+Delete: delete word forward
            | otherwise -> noEff (deleteForwardOrSel ed)
  KInsert _ -> noEff ed { edOverwrite = not (edOverwrite ed)
                        , edStatus = if edOverwrite ed then "Insert mode" else "Overwrite mode" }

  -- Editing
  KEnter      -> noEff (newline ed)
  KModEnter   -> noEff (newline ed)         -- Ctrl/Shift+Enter behaves as a normal newline here
  KTab        -> noEff (insertTab ed)
  KBackTab    -> noEff (outdentSelection ed)
  KBackspace  -> noEff (backspace ed)
  KChar c     -> noEff (typeChar c ed)
  KPaste s    -> noEff (applyPaste s ed)

  KEsc        -> noEff (clearSel ed { edStatus = "" })
  -- Ctrl+Click on a URL opens it in the system browser; on anything else it
  -- looks up the identifier's definition. Right-click on a URL opens it too:
  -- with mouse reporting on, terminals rarely forward link clicks to their
  -- own OSC 8 handling, so the editor opens its links itself. A right-click
  -- on the text selection (a URL inside it included) is the Cut/Copy/Paste menu
  -- instead, and leaves the selection as it is.
  KMouse me
    | mePressed me, not (meDrag me), meButton me == MBRight
    , onTextSelection me ed -> noEff (openTextCtxMenu (meRow me) (meCol me) ed)
    | mePressed me, not (meDrag me), meButton me == MBLeft, modCtrl (meMods me)
    , Just url <- urlAtMouse me ed -> openLink url ed
    | mePressed me, not (meDrag me), meButton me == MBLeft, modCtrl (meMods me)
    , Just pos <- textClickPos me ed -> goToDefinition pos ed
    | mePressed me, not (meDrag me), meButton me == MBRight
    , Just url <- urlAtMouse me ed -> openLink url ed
    -- A right-click on the caret itself (the first right-click put it there)
    -- offers Paste, once the driver has looked at the clipboard.
    | mePressed me, not (meDrag me), meButton me == MBRight
    , onTextCaret me ed -> (ed, [EffPasteMenu (meRow me) (meCol me)])
  KMouse me   -> noEff (handleMouse me ed)
  _           -> noEff ed

handleAlt :: Char -> Editor -> (Editor, [Effect])
-- Alt+Shift+letter arrives as the capital (legacy terminals send ESC and
-- the capital; 'Input.otherKey' maps kitty's the same way since plan 0050
-- section 4b). Only the folder view's Alt+Shift+S means something of its
-- own; every other capital does what its letter does, as kitty's Alt+Shift
-- combinations did before.
handleAlt c ed
  | isAsciiUpper c, not (c == 'S' && isJust (edDirView ed)) = handleAlt (toLower c) ed
handleAlt c ed = case c of
  'z' -> runAction MAToggleWordWrap ed
  'l' -> runAction MAToggleLineNumbers ed
  -- Alt+T is "show this file as the thing it describes": the table for a CSV,
  -- the document for an RTF, the archive listing (or back) for a container.
  -- A file is at most one of those.
  -- A showing SVG picture is checked first, by the view and not the name: a
  -- picture whose file was renamed (to .rtf, .csv, ...) must still be able
  -- to go back to its text.
  't' | isJust (activeVec ed) -> runAction MAToggleSvg ed
      -- (a DOCX's page view first: its archive listing stays in the View menu)
      | isJust (pageSrc ed) && isJust (edPageView ed) -> runAction MATogglePageView ed
      | containerViewActive ed || containerListing ed -> runAction MAArchiveView ed
      | isRtfFile ed -> runAction MAToggleRtf ed
      | isSvgFile ed -> runAction MAToggleSvg ed
      | otherwise    -> runAction MAToggleCsv ed
  's' -> runAction MASortColumn ed
  -- (the folder view's order the other way round; legacy terminals send
  -- Alt+Shift+S as ESC S, and 'Input.otherKey' maps kitty's the same way)
  'S' | isJust (edDirView ed) -> runAction MAFolderSortReverse ed
  'j' -> runAction MAJoinLines ed
  '.' -> runAction MANextFile ed
  ',' -> runAction MAPrevFile ed
  '\DEL' -> noEff (deleteWordLeft ed)
  -- Route through the menu action so the switch lands in the navigation history.
  d | d >= '1' && d <= '9' -> runAction (MASwitchFile (fromEnum d - fromEnum '1')) ed
  _ -> case menuAccelShown ed c of
         Just i  -> noEff ed { edFocus = FMenu
                             , edMenu = MenuState i True (firstSelectable (entriesFor ed i)) }
         Nothing -> noEff ed

-- | Where the terminal panel's global keys work.
termKeyFoci :: [Focus]
termKeyFoci = [FEdit, FSearch, FExplorer, FTerm]

-- | Is this mouse event over the completion popup (which the document
-- shows only while it has the keys)?
overCompletePopup :: MouseEvent -> Editor -> Bool
overCompletePopup me ed = case edComplete ed of
  Just cp | edFocus ed == FEdit ->
    let (y, x, h, w) = completeGeom ed cp
    in meRow me >= y && meRow me < y + h && meCol me >= x && meCol me < x + w
  _ -> False

-- | A key or mouse event for the terminal panel while the document's input
-- is held ('docHeld': a background load, a picture being written).
-- 'Nothing' leaves it to the holds in 'update', which swallow it. The
-- panel gets: its toggle (in and out: the only way back to Esc, which
-- stops a picture write, is to leave the panel); with the keys there,
-- every key that is the child's ('handleTermKey': typing, Ctrl+C, the
-- scrollback keys) and the window's focus reports; the mouse over its
-- grid (focus, selection, the wheel, the child's own mouse) and its
-- gestures. Not: anything that would open a document, a menu or a dialog
-- under the hold (the header's buttons, the report, a link's Ctrl+Click,
-- F10).
termHeldKey :: Key -> Editor -> Maybe (Editor, [Effect])
termHeldKey key ed
  | edFocus ed `notElem` termKeyFoci || isJust (edCtxMenu ed) = Nothing
  | KMouse me <- key = heldMouse me
  | isTermToggle ed key = Just (termToggle ed)
  | edFocus ed /= FTerm || not (termShowing ed) = Nothing
  | otherwise = case key of
      KFocus b -> Just (termWindowFocus b (if b then ed else clearAnnoHover ed))
      KFn 9 m | modShift m -> Nothing
      KFn 10 m | modShift m || not (termF10Child ed) -> Nothing
      KCtrlShiftChar '`' -> Nothing
      KResize -> Nothing
      KReply _ -> Nothing
      _ -> Just (handleTermKey key ed)
  where
    lo = computeLayout ed
    heldMouse me
      | termDragging ed = Just (termDragMove me ed)
      | isJust (tpChildPress (edTerm ed)) = case termChildDrag me ed of
          Right r  -> Just r
          Left ed1 -> termHeldKey key ed1
      | edMouseSelecting ed || not (inTermPanel ed me) || meRow me == loPanelTop lo = Nothing
      -- a link's Ctrl+Click would open a file under the hold
      | mePressed me, not (meDrag me), meButton me == MBLeft, modCtrl (meMods me) = Nothing
      | otherwise = Just (termMouse me ed)

-- | A mouse event outside the panel while it has the keys: a press is a
-- press on whatever is there (which takes the keys); the wheel scrolls what
-- is under the pointer and the keys stay in the panel; motion and releases
-- change nothing.
termOutsideMouse :: MouseEvent -> Editor -> (Editor, [Effect])
termOutsideMouse me ed
  | meButton me `elem` [MBWheelUp, MBWheelDown, MBWheelLeft, MBWheelRight] =
      let df = docFocus ed
          (ed1, effs) = dispatchKey (KMouse me) ed { edFocus = df }
      in (if edFocus ed1 == df then ed1 { edFocus = FTerm } else ed1, effs)
  | mePressed me && not (meDrag me) = dispatchKey (KMouse me) ed { edFocus = docFocus ed }
  | otherwise = noEff ed

enterMenu :: Editor -> Editor
enterMenu ed = ed { edFocus = FMenu
                  , edMenu = MenuState (msMenuIx (edMenu ed)) False 0
                  , edStatus = "" }

------------------------------------------------------------------------------
-- Menu-mode key handling

handleMenuKey :: Key -> Editor -> (Editor, [Effect])
handleMenuKey key ed =
  let ms = edMenu ed in case key of
    KEsc            -> noEff (closeQuickOpen ed { edMenu = closedMenu })
    KArrow DLeft _  -> noEff (menuLeft ed)
    KArrow DRight _ -> noEff (menuRight ed)
    KArrow DUp _    -> noEff (menuUp ed)
    KArrow DDown _  -> noEff (menuDown ed)
    KHome _         -> noEff ed { edMenu = ms { msItemIx = firstSelectable (entriesFor ed (msMenuIx ms)), msOpen = True } }
    KEnter          -> menuActivate ed
    KFn 10 _        -> handleMenuKey KEsc ed
    KMouse me       -> handleMenuMouse me ed
    KAltChar c      -> handleAlt c ed
    -- Keyboard shortcuts shown in the menus keep working while a menu is open.
    KCtrlChar _      -> handleEditKey key (leaveMenu ed)
    KCtrlShiftChar _ -> handleEditKey key (leaveMenu ed)
    KFn _ _          -> handleEditKey key (leaveMenu ed)
    -- A letter activates the item with that mnemonic (e.g. x -> Exit).
    KChar c         -> menuMnemonic c ed
    _               -> noEff ed

-- Activate a menu item by its mnemonic letter, or (when only the bar is
-- focused) open the menu whose title starts with that letter.
menuMnemonic :: Char -> Editor -> (Editor, [Effect])
menuMnemonic c ed =
  let ms = edMenu ed in
  if msOpen ms
    then case mnemonicItemIn (entriesFor ed (msMenuIx ms)) c of
           Just j -> case drop j (entriesFor ed (msMenuIx ms)) of
                       (MEItem _ _ act : _) -> runAction act ed
                       _                    -> noEff ed
           Nothing -> noEff ed
    else case menuAccelShown ed c of
           Just i  -> noEff ed { edMenu = MenuState i True (firstSelectable (entriesFor ed i)) }
           Nothing -> noEff ed

menuLeft :: Editor -> Editor
menuLeft ed =
  let ms = edMenu ed
      i' = stepShownMenu ed (-1) (msMenuIx ms)
  in ed { edMenu = ms { msMenuIx = i', msItemIx = firstSelectable (entriesFor ed i') } }

menuRight :: Editor -> Editor
menuRight ed =
  let ms = edMenu ed
      i' = stepShownMenu ed 1 (msMenuIx ms)
  in ed { edMenu = ms { msMenuIx = i', msItemIx = firstSelectable (entriesFor ed i') } }

menuDown :: Editor -> Editor
menuDown ed =
  let ms = edMenu ed
      es = entriesFor ed (msMenuIx ms)
      sel = selectableIndices es
  in if not (msOpen ms)
       then ed { edMenu = ms { msOpen = True, msItemIx = firstSelectable es } }
       else ed { edMenu = ms { msItemIx = nextIn sel (msItemIx ms) } }

menuUp :: Editor -> Editor
menuUp ed =
  let ms = edMenu ed
      es = entriesFor ed (msMenuIx ms)
      sel = selectableIndices es
  in if not (msOpen ms)
       then ed { edMenu = ms { msOpen = True, msItemIx = lastDef 0 sel } }
       else ed { edMenu = ms { msItemIx = prevIn sel (msItemIx ms) } }

nextIn :: [Int] -> Int -> Int
nextIn [] x = x
nextIn xs x = case dropWhile (<= x) xs of (y : _) -> y; [] -> head xs

prevIn :: [Int] -> Int -> Int
prevIn [] x = x
prevIn xs x = case reverse (takeWhile (< x) xs) of (y : _) -> y; [] -> last xs

lastDef :: a -> [a] -> a
lastDef d [] = d
lastDef _ xs = last xs

menuActivate :: Editor -> (Editor, [Effect])
menuActivate ed =
  let ms = edMenu ed in
  if not (msOpen ms)
    then noEff ed { edMenu = ms { msOpen = True, msItemIx = firstSelectable (entriesFor ed (msMenuIx ms)) } }
    else case drop (msItemIx ms) (entriesFor ed (msMenuIx ms)) of
           (MEItem _ _ act : _) -> runAction act ed
           _                    -> noEff ed

------------------------------------------------------------------------------
-- Dialog-mode key handling

-- | A choice row's value changed (keyboard or mouse): give the dialog's kind
-- a chance to react (a Settings dialog would apply the setting live). All
-- current kinds just store the updated dialog; the @case@ is the extension
-- point for a later @DKSettings@.
choiceChanged :: Int -> Dialog -> Editor -> Editor
choiceChanged _ci d ed = case dlgKind d of
  DKSettings
    | (c : _) <- drop _ci (dlgChoices d)
    -> applySettingRow _ci (chIx c) ed { edDialog = Just d }
  _ -> ed { edDialog = Just d }

-- Cycle the focused choice's value by @dir@ and route it through 'choiceChanged'.
cycleFocusedChoice :: Int -> Dialog -> Editor -> (Editor, [Effect])
cycleFocusedChoice dir d ed = case focusedChoice d of
  Just ci -> noEff (choiceChanged ci (cycleChoice ci dir d) ed)
  Nothing -> noEff ed

handleDialogKey :: Key -> Editor -> (Editor, [Effect])
handleDialogKey key ed = case edDialog ed of
  Nothing -> noEff (ed { edFocus = FEdit })
  Just d | Just ix <- edChoiceDrop ed, Just ci <- focusedChoice d
         , Just (y,x,h,w,start) <- choiceDropdown ed d ix ->
    let count = length (chValues (dlgChoices d !! ci))
        move i = noEff ed { edChoiceDrop = Just (i `mod` count) }
        closed = ed { edChoiceDrop = Nothing }
        pick i = noEff (choiceChanged ci (setChoiceIx ci i d) closed)
    in case key of
      KEsc -> noEff closed
      KEnter -> pick ix
      KChar ' ' -> pick ix
      KArrow DDown _ -> move (ix+1)
      KArrow DUp _ -> move (ix-1)
      KHome _ -> move 0
      KEnd _ -> move (count-1)
      KMouse me | mePressed me, meButton me == MBWheelDown -> move (ix+1)
                | mePressed me, meButton me == MBWheelUp -> move (ix-1)
                | mePressed me, meButton me == MBLeft, not (meDrag me) ->
                    if meRow me >= y && meRow me < y+h && meCol me >= x && meCol me < x+w
                      then pick (start+meRow me-y) else noEff closed
                | otherwise -> noEff ed
      _ | passiveEvent key -> noEff ed
        | otherwise -> handleDialogKey key closed
  Just _ | isJust (edChoiceDrop ed) -> handleDialogKey key ed { edChoiceDrop = Nothing }
  Just d  -> case key of
    KArrow DDown m | modAlt m, Just ci <- focusedChoice d
                   , let ix = chIx (dlgChoices d !! ci), isJust (choiceDropdown ed d ix) ->
                       noEff ed { edChoiceDrop = Just ix }
    KEsc | dlgKind d == DKSettings -> noEff (cancelSettings ed)
         | otherwise                 -> noEff (cancelDialog ed)
    KTab        -> noEff ed { edDialog = Just (focusNext d) }
    KBackTab    -> noEff ed { edDialog = Just (focusPrev d) }
    -- Up/Down: move within a multi-line field first; then recall input
    -- history in the Find/Replace fields; else move dialog focus.
    KArrow DUp _   | Just d' <- fieldLineUp d   -> noEff ed { edDialog = Just d' }
                   | isJust (histFieldOf ed d)  -> noEff (histRecall 1 ed)
                   | otherwise                  -> noEff ed { edDialog = Just (focusPrev d) }
    KArrow DDown _ | Just d' <- fieldLineDown d -> noEff ed { edDialog = Just d' }
                   | isJust (edHistPos ed)      -> noEff (histRecall (-1) ed)
                   | otherwise                  -> noEff ed { edDialog = Just (focusNext d) }
    -- On a choice row Left/Right cycle its value (wrapping); elsewhere they
    -- move within a field or shift dialog focus.
    KArrow DLeft _  | isJust (focusedField d)  -> noEff ed { edDialog = Just (fieldLeft d) }
                    | isJust (focusedChoice d) -> cycleFocusedChoice (-1) d ed
                    | otherwise -> noEff ed { edDialog = Just (focusPrev d) }
    KArrow DRight _ | isJust (focusedField d)  -> noEff ed { edDialog = Just (fieldRight d) }
                    | isJust (focusedChoice d) -> cycleFocusedChoice 1 d ed
                    | otherwise -> noEff ed { edDialog = Just (focusNext d) }
    KHome _     -> noEff ed { edDialog = Just (fieldHome d) }
    KEnd _      -> noEff ed { edDialog = Just (fieldEnd d) }
    KBackspace  -> noEff ed { edDialog = Just (fieldBackspace d) }
    KCtrlChar 'h' -> noEff ed { edDialog = Just (fieldDeleteWordLeft d) }
    KDelete _   -> noEff ed { edDialog = Just (fieldDelete d) }
    -- Space on a choice row cycles it forward (like Enter); on an option it
    -- toggles the checkbox.
    KChar ' ' | isJust (focusedChoice d) -> cycleFocusedChoice 1 d ed
    KChar ' ' | not (isJust (focusedField d)) && not (focusIsButton d)
                  -> noEff ed { edDialog = Just (toggleOption d) }
    -- A pristine seeded term behaves like a selected value: the first typed
    -- character replaces it (the flag is cleared by the dispatch wrapper).
    KChar c | dlgPristine d, focusedField d == Just 0
                -> noEff ed { edDialog = Just (setFieldText 0 (T.singleton c) d) }
    KChar c     -> noEff ed { edDialog = Just (fieldInsert c d) }
    KPaste s    -> noEff ed { edDialog = Just (foldl (flip fieldInsert) d (T.unpack s)) }
    KCtrlChar 'v' -> (ed, [EffPaste])                                -- paste clipboard into the focused field
    KModEnter   -> noEff ed { edDialog = Just (fieldInsert '\n' d) }  -- Shift/Ctrl+Enter: newline in field
    -- Enter on a choice row cycles forward (these rows are played with, not
    -- confirmed); the buttons stay reachable with Tab/Down for confirming.
    KEnter      | isJust (focusedChoice d) -> cycleFocusedChoice 1 d ed
                | otherwise                -> confirmDialog d ed
    KMouse me   -> handleDialogMouse me ed
    _           -> noEff ed

-- A click inside a dialog: fire a button, focus a field, or toggle an option.
handleDialogMouse :: MouseEvent -> Editor -> (Editor, [Effect])
handleDialogMouse me ed = case edDialog ed of
  Nothing -> noEff ed
  Just d
    | not (mePressed me) || meButton me /= MBLeft -> noEff ed
    | otherwise ->
        let lo = computeLayout ed
            (y, x, h, w) = dialogGeom ed d lo
            inside = meRow me >= y && meRow me < y + h && meCol me >= x && meCol me < x + w
            -- An informational dialog (a single dismiss button, e.g. the binary-file
            -- warning or About — plus Help, whose second button only opens the
            -- Manual) closes when you click anywhere off it; a multi-button
            -- confirm stays modal so a stray click can't answer it.
            dismissable = length (dlgButtons d) <= 1 || dlgKind d == DKHelp
            rs = dialogRows d
            innerX = x + 2; innerW = w - 4
            -- The body scrolls when it overflows (the settings list on a short
            -- terminal): offset the clicked row by the same derived scroll the
            -- renderer draws with.
            scroll = dialogScroll (h - 2) d
            rowIx = meRow me - (y + 1) + scroll
        in if not inside
             then if dismissable then noEff (cancelDialog ed) else noEff ed
             else if rowIx < 0 || rowIx >= length rs
             then noEff ed
             else case rs !! rowIx of
               DRButtons bs -> case hitDialogButton bs innerX innerW (meCol me) of
                                 Just b  -> dispatchDialog (dlgKind d) b d ed
                                 Nothing -> noEff ed
               DRField fi li visH -> noEff ed { edDialog = Just (clickField fi li visH innerX innerW (meCol me) d) }
               DROption oi -> noEff ed { edDialog = Just (toggleOption (setFocus (length (dlgFields d) + oi) d)) }
               DRChoice ci -> noEff (clickChoice ci innerX (meCol me) d ed)
               -- A note line belongs to the choice above it: clicking it just
               -- focuses that choice (find the nearest preceding DRChoice).
               DRNote _    -> case [ ci | DRChoice ci <- reverse (take rowIx rs) ] of
                                (ci : _) -> noEff ed { edDialog = Just
                                              (setFocus (length (dlgFields d) + length (dlgOptions d) + ci) d) }
                                []       -> noEff ed
               _           -> noEff ed

-- A click on a choice row: focus it, and — deriving the guillemet columns from
-- the same shared 'choiceCols' geometry the renderer draws with — cycle the
-- value backward on '\x2039' (or left of the value) and forward on the value or
-- '\x203a'. A click on the label just focuses. Cycles route through
-- 'choiceChanged'. In graphical Settings the value opens its list, while
-- the arrows and on/off switches still cycle immediately.
clickChoice :: Int -> Int -> Int -> Dialog -> Editor -> Editor
clickChoice ci innerX clickCol d ed =
  let base   = length (dlgFields d) + length (dlgOptions d)
      focused = setFocus (base + ci) d
      (open, valStart, close) =
        let (_,_,h,w) = dialogGeom ed d (computeLayout ed)
            cols = if graphicalChoices ed w h then choiceControlCols w else choiceCols
        in cols d (dlgChoices d !! ci)
      rel = clickCol - innerX
      ix = chIx (dlgChoices d !! ci)
  in if rel >= valStart && rel < close && isJust (choiceDropdown ed focused ix)
       then ed { edDialog = Just focused, edChoiceDrop = Just ix }
       else if rel >= open && rel < valStart
       then choiceChanged ci (cycleChoice ci (-1) focused) ed   -- \x2039 / left of value
       else if rel >= valStart && rel <= close
       then choiceChanged ci (cycleChoice ci 1 focused) ed      -- value / \x203a
       else ed { edDialog = Just focused }                      -- label: just focus

-- Focus a field and place its cursor at the clicked cell. We map the clicked
-- screen column/line back to a text (line, column) using the same vertical
-- (winTop) and horizontal (off) scrolling the renderer applied to this field, so
-- the cursor lands on exactly the character that was clicked.
clickField :: Int -> Int -> Int -> Int -> Int -> Int -> Dialog -> Dialog
clickField fi li visH innerX innerW clickCol d =
  let f          = dlgFields d !! fi
      labelW     = textCells (fLabel f) + 1
      valStart   = innerX + labelW
      valW       = max 1 (innerW - labelW)
      focusedNow = focusedField d == Just fi
      (cl, cc)   = Csv.cursorLineCol (fText f) (fCur f)
      winTop     = if focusedNow && cl >= visH then cl - visH + 1 else 0
      textLine   = winTop + li
      lineStr    = case drop textLine (T.splitOn (T.pack "\n") (fText f)) of
                     (l : _) -> T.unpack l
                     []      -> ""
      off        = if focusedNow && textLine == cl then fst (inputWindow valW cc lineStr) else 0
      -- Cells back to characters: a wide glyph is two cells and one step.
      textCol    = off + length (takeCells (max 0 (clickCol - valStart)) (drop off lineStr))
  in fieldSetCursorLineCol textLine textCol (setFocus fi d)

-- Index of the button under display column @c@ on one button row (a
-- 'buttonRows' slice), mirroring the renderer's layout ("  label  " padding,
-- one space between buttons, centred).
hitDialogButton :: [(Int, Text)] -> Int -> Int -> Int -> Maybe Int
hitDialogButton btns innerX innerW c =
  let total = sum [ T.length b + 4 | (_, b) <- btns ] + (length btns - 1)
      start = innerX + max 0 ((innerW - total) `div` 2)
      go _ [] = []
      go col ((i, b) : rest) = let lab = T.length b + 4 in (i, col, col + lab) : go (col + lab + 1) rest
  in case [ i | (i, lo', hi') <- go start btns, c >= lo', c < hi' ] of
       (i : _) -> Just i
       []      -> Nothing

-- | A control-socket request (a @cmedit@ in a terminal), with what is over
-- the document closed first ('ctlDismiss').
ctlRequest :: Int -> CtlReq -> Editor -> (Editor, [Effect])
ctlRequest = ctlRequestWith ctlDismiss

-- | The coupling's derived state after a batch (the driver's
-- 'Cmedit.EditorCouple.coupleSyncWith', with 'ctlDismiss' for a queued open).
coupleSync :: Editor -> (Editor, [Effect])
coupleSync = coupleSyncWith ctlDismiss

-- | Before a control-socket open switches documents: a dialog is closed as
-- Esc would close it (Settings puts back what it previewed, a prompt is
-- cancelled), and the menus, the Open browser and the popups go, so
-- nothing is left drawn over the new document with no way to reach it.
ctlDismiss :: Editor -> Editor
ctlDismiss ed0 =
  let ed1 = case edDialog ed0 of
        Just d | dlgKind d == DKSettings -> cancelSettings ed0
               | otherwise -> cancelDialog ed0
        Nothing -> ed0
      ed2 = if isJust (edBrowser ed1) then closeBrowser ed1 else ed1
  in ed2 { edMenu = closedMenu, edCtxMenu = Nothing, edComplete = Nothing, edQuickOpen = Nothing
         , edDefPick = Nothing, edSearchMode = False
         , edFocus = if edFocus ed2 `elem` [FMenu, FDialog, FBrowser, FDefPick, FQuickOpen, FSearch]
                       then FEdit else edFocus ed2 }

cancelDialog :: Editor -> Editor
cancelDialog ed =
  let base = (clearQuitState (closeDialog ed)) { edPendingClose = False, edStatus = "" }
  in case dlgKind <$> edDialog ed of
       -- The explorer's file-management prompts hand focus back to the panel.
       Just k | k `elem` [DKNewPath, DKRename, DKConfirmDelete, DKFileOpReport] -> backToExplorer base
              | k `elem` [DKXferDownload, DKXferUpload, DKXferDrop] ->
                  backToExplorer base { edXfer = (edXfer base) { xuTargets = [], xuDrop = [] } }
       Just DKFileClash -> cancelFileClash ed
       -- Esc out of the recovery prompt is "Keep for later": the journals are
       -- untouched (nothing has adopted them), and the offer is dropped so the
       -- buffers it was holding are not retained for the whole session.
       Just DKRecover -> base { edRecover = [] }
       -- Esc out of the changed-files prompt is "Latest on Disk": the files are
       -- already open at their newest state, so the default answer *is* the
       -- no-op — which is the correct property for a prompt that appears rarely
       -- and unpredictably. Any queued journal recovery then takes the screen.
       Just DKSessionChanged -> afterSessionChanged base
       _ -> base

-- Enter pressed: pick the focused button (or the primary one).
confirmDialog :: Dialog -> Editor -> (Editor, [Effect])
confirmDialog d ed =
  let btn = fromMaybe 0 (focusedButton d)
  in dispatchDialog (dlgKind d) btn d ed

dispatchDialog :: DialogKind -> Int -> Dialog -> Editor -> (Editor, [Effect])
dispatchDialog kind btn d ed = case kind of
  DKOpen
    | btn == 0 -> let p = T.unpack (T.strip (fieldValue 0 d))
                  in if null p then noEff (cancelDialog ed)
                     else (pushNavIfFar (Just p) origin (closeDialog ed), [EffOpen p])
    | otherwise -> noEff (cancelDialog ed)
  -- A picture's Save As: the name chooses PNG or JPEG. Naming the picture's
  -- own file is a Ctrl+S (which asks before replacing an original).
  DKSaveAs
    | btn == 0, bufferlessImage (edImage ed) ->
        let p = T.unpack (T.strip (fieldValue 0 d))
        in if null p then noEff (cancelDialog ed)
           else case pictureTarget p of
                  Left msg -> noEff ed { edStatus = msg }
                  Right p' | Just p' == edPath ed -> imageSave (closeDialog ed)
                           | otherwise -> (closeDialog ed, [EffSaveAs p'])
  DKSaveAs
    | btn == 0 -> let p = T.unpack (T.strip (fieldValue 0 d))
                  in if null p then noEff (cancelDialog ed)
                     -- Exporting over the file the view came from would
                     -- destroy it; the driver repeats this check on the
                     -- canonical path, for a spelling this one misses.
                     else if isJust (exportSuggestion ed) && Just p == edPath ed
                       then noEff (closeDialog ed) { edStatus = exportOverSourceMsg }
                     -- Whether the target exists is IO, so the save itself
                     -- waits for the driver: 'saveAsTo' or 'askOverwrite'.
                     else (closeDialog ed, [EffSaveAs p])
    | otherwise -> noEff (cancelDialog ed)
  DKGoToLine
    | btn == 0 -> noEff (gotoLine (fieldValue 0 d) (closeDialog ed))
    | otherwise -> noEff (cancelDialog ed)
  DKFilterCmd
    | btn == 0 -> filterRun (fieldValue 0 d) ed
    | otherwise -> noEff (cancelDialog ed)
  DKNewPath
    | btn == 0, name <- T.unpack (T.strip (fieldValue 0 d)), not (null name)
    , Just dir <- explorerTargetDir ed
    -> (backToExplorer (closeDialog ed), [EffCreatePath (dir ++ "/" ++ name)])
    | otherwise -> noEff (backToExplorer (cancelDialog ed))
  DKRename
    | btn == 0, name <- T.unpack (T.strip (fieldValue 0 d)), not (null name)
    , Just (old, _) <- opsSelected ed
    , let new = takeDirectory old ++ "/" ++ name
    , new /= old
    -> (backToExplorer (closeDialog ed), [EffRenamePath old new])
    | otherwise -> noEff (backToExplorer (cancelDialog ed))
  DKFileClash -> fileClashAnswer btn d ed
  DKFileOpReport -> noEff (backToExplorer (closeDialog ed))
  DKConfirmQuitFileOp
    | btn == 0 -> quitStoppingWork (closeDialog ed)
    | otherwise -> noEff (cancelDialog ed)
  DKConfirmDelete
    | btn == 0 -> case edDeleteTargets ed of
        [p] ->
          let ed1 = if edOpsFromDir ed then clearDirMarks ed else ed
          in (backToExplorer (closeDialog ed1), [EffDeletePath p])
        ps@(_ : _ : _) ->
          let ed1 = if edOpsFromDir ed then clearDirMarks ed else ed
          in (backToExplorer (closeDialog ed1), [EffDeletePaths ps])
        [] -> noEff (backToExplorer (closeDialog ed))
    | otherwise -> noEff (backToExplorer (cancelDialog ed))
  DKXferDownload
    | btn == 0 -> case remoteDest (T.unpack (fieldValue 0 d)) of
        Left msg -> noEff ed { edStatus = T.pack msg }
        Right dest ->
          let x = edXfer ed
              ed1 = ed { edXfer = x { xuDest = T.copy (fieldValue 0 d), xuTargets = [] } }
          in if null (xuTargets x) then noEff (backToExplorer (cancelDialog ed1))
             else (backToExplorer (closeDialog ed1), [EffXferDownload (xuTargets x) dest])
    | otherwise -> noEff (cancelDialog ed)
  DKXferUpload
    | btn == 0 -> case parsePathList (fieldValue 0 d) of
        Left msg -> noEff ed { edStatus = T.pack msg }
        Right [] -> noEff ed { edStatus = "Type the paths to upload, such as ~/Pictures/photo.jpg" }
        Right ps
          | length ps > maxDropPaths ->
              noEff ed { edStatus = T.pack ("At most " ++ show maxDropPaths ++ " paths at a time") }
          | otherwise -> (backToExplorer (closeDialog ed), [EffXferUpload ps (xuInto (edXfer ed))])
    | otherwise -> noEff (cancelDialog ed)
  DKXferQuit
    | btn == 0 -> quitStoppingWork (closeDialog ed)
    | otherwise -> noEff (cancelDialog ed)
  DKXferDrop
    | btn == 0, ps@(_ : _) <- xuDrop (edXfer ed) ->
        (backToExplorer (closeDialog ed { edXfer = (edXfer ed) { xuDrop = [] } }), [EffXferUpload ps (xuInto (edXfer ed))])
    | otherwise -> noEff (cancelDialog ed)
  DKFind
    | btn == 0 -> noEff (doFind (closeDialog (storeSearch d ed)))
    | otherwise -> noEff (cancelDialog ed)
  DKReplace
    | btn == 0 -> noEff (replaceOne (closeDialog (storeReplace d ed)))
    | btn == 1 -> noEff (replaceAll (closeDialog (storeReplace d ed)))
    | otherwise -> noEff (cancelDialog ed)
  DKConfirmQuit  -> confirmQuitSeq btn ed
  DKConfirmQuitAll -> case btn of
    0 -> (closeDialog ed, [EffSaveAll])   -- Save All, then quit (savedAll continues the quit)
    1 -> noEff ((clearQuitState (closeDialog ed)) { edQuit = True })   -- Discard All and quit
    _ -> noEff (cancelDialog ed)           -- Cancel: abort the quit
  DKConfirmSaveAll
    | btn == 0  -> (closeDialog ed, [EffSaveAll])   -- confirmed Save All
    | otherwise -> noEff (cancelDialog ed)
  DKConfirmClose -> confirmClose btn ed
  DKConfirmQuitTerm  -> termConfirm kind btn ed
  DKConfirmCloseTerm -> termConfirm kind btn ed
  DKConfirmKillTerm  -> termConfirm kind btn ed
  DKConfirmCloseFolder
    | btn == 0  -> noEff (closeFolder (closeDialog ed))
    | otherwise -> noEff (cancelDialog ed)
  DKConfirmRevert
    | btn == 0  -> case edPath ed of
                     Just p | not (isPseudoPath p) -> (closeDialog ed, [EffRevert p])
                     _ -> noEff (cancelDialog ed)
    | otherwise -> noEff (cancelDialog ed)
  DKConfirmOverwrite
    | btn == 0, Just p <- edSaveAsTarget ed -> saveAsTo p (closeDialog ed)
    | otherwise -> noEff (cancelDialog ed) { edSaveAsTarget = Nothing }
  DKConfirmImageSave -> case btn of
    0 -> imageReplaceConfirmed (closeDialog ed)
    1 -> noEff (imageSaveAsFlow (closeDialog ed))
    _ -> noEff (cancelDialog ed)
  DKAnnoColor
    | btn == 0 -> case parseHexColor (fieldValue 0 d) of
        Just c  -> noEff (annoRestyle (chooseColour c (edAnnoPrefs ed)) (closeDialog ed))
        Nothing -> noEff ed { edStatus = "Not a colour \x2014 type #rgb or #rrggbb, e.g. #ff8800" }
    | otherwise -> noEff (cancelDialog ed)
  DKImageResize
    | btn == 0, Just idoc <- edImage ed, isNothing (idVec idoc) ->
        case validateResizeDimsFor idoc (fieldValue 0 d) (fieldValue 1 d) of
          Left err -> noEff ed { edStatus = err }
          Right (rw, rh) -> transformImage (OpResize rw rh) (closeDialog ed)
    | otherwise -> noEff (cancelDialog ed)
  DKConfirmReplaceAll
    | btn == 0  -> case edSearch ed of
                     Just ss -> doReplace (S.replaceablePaths ss) (closeDialog ed)
                     Nothing -> noEff (closeDialog ed)
    | otherwise -> noEff (cancelDialog ed)
  -- The startup recovery prompt. Recover installs the journals as unsaved
  -- documents and adopts their files (so saving or closing one removes it);
  -- Discard deletes them; Keep for later emits nothing at all, which is
  -- precisely what leaves them alone — the driver only ever removes journals
  -- it has taken responsibility for.
  DKRecover -> case btn of
    0 -> (recoverJournals ed, [EffAdoptJournals keys])
    1 -> ( answered (T.pack ("Discarded " ++ show (length keys)
                             ++ " recovered file" ++ plural (length keys)))
         , [EffDropJournals keys] )
    _ -> noEff (answered "Kept the unsaved changes \x2014 you will be asked again next time")
    where
      keys = map riKey (edRecover ed)
      answered s = (closeDialog ed { edRecover = [] }) { edStatus = s }
  -- Files moved on disk while this session was closed. Button 0 is always the
  -- no-op — "Latest on Disk", or the single "OK" when no snapshot is usable —
  -- because the files are already open at their newest state. Button 1, when it
  -- exists, installs the session's own copies as modified, unsaved buffers.
  -- Either answer then lets the queued journal-recovery prompt through.
  DKSessionChanged -> case btn of
    1 | length (dlgButtons d) > 1 ->
        noEff (afterSessionChanged (installSessionSnapshots (closeDialog ed)))
    _ -> noEff (afterSessionChanged (closeDialog ed))
  DKAbout   -> noEff (closeDialog ed)
  DKHelp
    | btn == 0  -> noEff (openManual (closeDialog ed))
    | otherwise -> noEff (cancelDialog ed)
  DKTheme
    | btn < length themeChoices
                -> noEff (applyTheme (themeChoices !! btn) (closeDialog ed))
    | otherwise -> noEff (cancelDialog ed)
  DKSettings
    | btn == 0  -> ( closeDialog ed { edSettingsStash = Nothing }
                   , [EffSaveConfig (edConfig ed)] )   -- Save: persist what's on screen
    | otherwise -> noEff (cancelSettings ed)           -- Cancel: revert live changes
  DKMessage -> noEff (closeDialog ed)

storeSearch :: Dialog -> Editor -> Editor
storeSearch d ed = pushFindHist (fieldValue 0 d)
                     ed { edSearchTerm = fieldValue 0 d
                        , edSearchCase = optionValue 0 d
                        , edSearchWord = optionValue 1 d }

storeReplace :: Dialog -> Editor -> Editor
storeReplace d ed = pushReplHist (fieldValue 1 d) $ pushFindHist (fieldValue 0 d)
                      ed { edSearchTerm = fieldValue 0 d
                         , edReplaceTerm = fieldValue 1 d
                         , edSearchCase = optionValue 0 d }

-- One step of the multi-file quit sequence.
confirmQuitSeq :: Int -> Editor -> (Editor, [Effect])
confirmQuitSeq btn ed = case btn of
  0 -> -- Save this file, then continue to the next unsaved one (via onSaved,
       -- or a picture's 'imageOutDone').
    let ed1 = closeDialog ed
    in if bufferlessImage (edImage ed1) then imageSave ed1 else case edPath ed1 of
         Just p | not (isPseudoPath p) -> (ed1, [EffSaveTo p])
         _                             -> noEff (saveAsDialogFlow ed1)
  1 -> -- Don't Save: mark this file discarded and move on.
    noEff (quitStep (closeDialog ed) { edDiscard = True })
  _ -> -- Cancel: abort the whole quit.
    noEff (cancelDialog ed)

-- Confirm dialog for closing a single file (Ctrl+W).
confirmClose :: Int -> Editor -> (Editor, [Effect])
confirmClose btn ed = case btn of
  0 -> let ed1 = (closeDialog ed) { edPendingClose = True }
       in if bufferlessImage (edImage ed1) then imageSave ed1 else case edPath ed1 of
            Just p | not (isPseudoPath p) -> (ed1, [EffSaveTo p])
            _                             -> noEff (saveAsDialogFlow ed1)
  1 -> ensureDirViewLoaded (doClose (closeDialog ed))
  _ -> noEff (cancelDialog ed)

------------------------------------------------------------------------------
-- Mouse

-- A genuine left-button press on the menu bar (not a release or a drag — a
-- motion event also sets mePressed, differing only in its final byte). Handled
-- before the text/CSV split so brushing the bar mid-click can't toggle a menu.
menuBarPress :: Editor -> MouseEvent -> Bool
menuBarPress ed me =
  edShowMenu ed && mePressed me && not (meDrag me) && meButton me == MBLeft
    && meRow me == loMenuRow (computeLayout ed)

-- A left press on the scrollbar column, while a bar is showing.
scrollBarPress :: Editor -> MouseEvent -> Bool
scrollBarPress ed me = case scrollBarInfo ed of
  Just (x, top, h, _, _) ->
    mePressed me && meButton me == MBLeft && not (meDrag me)
      && meCol me == x && meRow me >= top && meRow me < top + h
  Nothing -> False

-- Jump so the thumb lands under the click, and begin a drag.
scrollBarClick :: MouseEvent -> Editor -> Editor
scrollBarClick me ed = (scrollBarTo (meRow me) ed) { edScrollDrag = True }

-- Continue / finish a thumb drag (any release ends it).
scrollDragMove :: MouseEvent -> Editor -> Editor
scrollDragMove me ed
  | not (mePressed me) = ed { edScrollDrag = False }
  | otherwise          = scrollBarTo (meRow me) ed

-- Scroll whichever view owns the bar to the track position at @row@.
scrollBarTo :: Int -> Editor -> Editor
scrollBarTo row ed = case scrollBarInfo ed of
  Nothing -> ed
  Just (_, top, h, total, _) ->
    let target = scrollTrackTarget h total (max 0 (min (h - 1) (row - top)))
    in if searchViewActive ed
         then case edSearch ed of
                Just ss -> ed { edSearch = Just ss { ssTop = target } }
                Nothing -> ed
         -- (the page view's bar measures pages: see 'scrollBarInfo'; it is
         -- checked before the reflow view a DOCX's page view sits beside)
         else if pageStripOn ed then case stripState ed of
           Just (_, _, g, _, pan) ->
             let end = St.anchorFraction g (St.maxAnchor g)
             in stripSet g (St.fractionAnchor g (end * fromIntegral target / fromIntegral (max 1 (total - h)))) pan ed
           Nothing -> ed
         else if pageViewOn ed then pdfTurnTo (target `div` max 1 h + 1) ed
         else case edCsv ed of
           Just v  -> csvPut (Csv.clearSel
                        (Csv.setCursor (min (Csv.nRows v - 1) target) (csvCurCol v) v)) ed
           -- (the folder view's bar measures tile rows, 'h / grRows' track
           -- rows each: see 'scrollBarInfo')
           Nothing | Just dv <- edDirView ed ->
             let g = dirGrid ed dv
                 rowT = target * DV.grRows g `div` max 1 h
             in ed { edDirView = Just (DV.dvScrollBy g (rowT - dvTop dv) dv) }
           -- Mirror the view split in 'scrollBarInfo': the formatted RTF view
           -- scrolls its own laid-out rows, not the buffer's lines.
           Nothing -> case edRtf ed of
             Just rd -> ed { edRtf = Just (Rtf.rtfClamp (rtfHeight ed) rd { rdTop = target }) }
             Nothing -> case edPdf ed of
               Just pd -> ed { edPdf = Just (Pdf.pdfClamp (pdfHeight ed) pd { pdTop = target }) }
               Nothing -> scrollLine (target - edTop ed) ed

-- A left press on the horizontal scrollbar row, while a bar is showing.
hScrollBarPress :: Editor -> MouseEvent -> Bool
hScrollBarPress ed me = case hScrollBarInfo ed of
  Just (row, x0, trackWidth, _, _) ->
    mePressed me && meButton me == MBLeft && not (meDrag me)
      && meRow me == row && meCol me >= x0 && meCol me < x0 + trackWidth
  Nothing -> False

-- Jump so the thumb lands under the click, and begin a horizontal drag.
hScrollBarClick :: MouseEvent -> Editor -> Editor
hScrollBarClick me ed = (hScrollBarTo (meCol me) ed) { edHScrollDrag = True }

-- Continue / finish a horizontal thumb drag (any release ends it).
hScrollDragMove :: MouseEvent -> Editor -> Editor
hScrollDragMove me ed
  | not (mePressed me) = ed { edHScrollDrag = False }
  | otherwise          = hScrollBarTo (meCol me) ed

-- Scroll the text view horizontally to the track position at @col@. View-only:
-- unlike 'scrollCol' this never pulls the cursor along (exactly like the
-- vertical bar's 'scrollLine'-based jump via 'scrollBarTo'), so the cursor may
-- go offscreen — do NOT run 'ensureVisible' here, it would snap back.
hScrollBarTo :: Int -> Editor -> Editor
hScrollBarTo col ed = case hScrollBarInfo ed of
  Nothing -> ed
  Just (_, x0, trackWidth, totalWidth, _) ->
    let rel    = max 0 (min (trackWidth - 1) (col - x0))
        target = scrollTrackTarget trackWidth totalWidth rel
    in case edCsv ed of
         -- CSV: write the sub-column scroll (csvLeft, csvXOff) straight into the
         -- view, bypassing csvPut/ensureVisible — after a long drag the cursor
         -- cell is off-screen, so ensureVisible would snap the view back.
         Just v  -> ed { edCsv = Just (Csv.hScrollTo target v) }
         Nothing -> ed { edLeft = target }

handleMouse :: MouseEvent -> Editor -> Editor
handleMouse me ed
  -- Ctrl+wheel zooms text in Kitty graphical text mode.
  | meButton me == MBWheelUp, modCtrl (meMods me), textOverlayActive ed   = textZoomBy 1 ed
  | meButton me == MBWheelDown, modCtrl (meMods me), textOverlayActive ed = textZoomBy (-1) ed
  -- Shift+wheel (and true horizontal wheels) pan sideways; plain wheel scrolls.
  | meButton me == MBWheelUp, hasShift (meMods me)   = scrollCol (-6) ed
  | meButton me == MBWheelDown, hasShift (meMods me) = scrollCol 6 ed
  | meButton me == MBWheelLeft  = scrollCol (-6) ed
  | meButton me == MBWheelRight = scrollCol 6 ed
  | meButton me == MBWheelUp, Just g <- textGfxGeom ed =
      scrollTextPx (-(max 4 ((tggCh g * 3) `div` 2))) ed
  | meButton me == MBWheelDown, Just g <- textGfxGeom ed =
      scrollTextPx (max 4 ((tggCh g * 3) `div` 2)) ed
  | meButton me == MBWheelUp   = scrollLine (-3) ed
  | meButton me == MBWheelDown = scrollLine 3 ed
  | otherwise =
      let lo = computeLayout ed
          row = meRow me
          col = meCol me
          -- Track the hovered URL for the status hint (and the driver's
          -- hand pointer); only touch the record when it actually changes.
          hu = urlAtMouse me ed
          ed' = if hu == edHoverUrl ed then ed else ed { edHoverUrl = hu }
          inTextArea = case textGfxGeom ed' of
            Just g | edTextZoom ed' /= 0 || edScrollPx ed' /= 0 ->
              let (pxX, pxY) = fromMaybe
                    (col * tggCellW g + tggCellW g `div` 2, row * tggCellH g + tggCellH g `div` 2)
                    (mePx me)
                  textLeftPx = tggVpLeftPx g + loGutter lo * tggCw g
              in pxY >= tggVpTopPx g && pxY < tggVpTopPx g + tggVpHPx g
                   && pxX >= textLeftPx && pxX < tggVpLeftPx g + tggVpWPx g
            _ -> row >= loTextTop lo && row < loTextTop lo + loTextHeight lo
                   && col >= loTextLeft lo
      in if inTextArea
             then mouseText me lo ed'
             -- A drag-select released outside the text (past the bottom onto
             -- the status bar, in the gutter, over the explorer) still ends:
             -- 'edMouseSelecting' gates the chrome's mouse guards, so left
             -- set it kills the explorer and the scroll bars until the next
             -- click in the text.
             else if edMouseSelecting ed' && not (mePressed me)
               then ed' { edMouseSelecting = False, edSelAnchor = dropEmptySel ed' }
               else ed'

-- The buffer position (and display column) under a mouse event in the text
-- area — shared by click/drag handling and Ctrl+Click go-to-definition.
-- In Kitty graphical text mode with zoom or smooth sub-cell scroll, maps
-- SGR-Pixels coordinates ('mePx') through 'textGfxGeom'.
mouseBufPos :: MouseEvent -> Layout -> Editor -> (Pos, Int)
mouseBufPos me lo ed
  | proseModeActive ed, Just g <- textGfxGeom ed =
      let (pxX, pxY) = fromMaybe
            (meCol me * tggCellW g + tggCellW g `div` 2, meRow me * tggCellH g + tggCellH g `div` 2)
            (mePx me)
      in case proseHitTest ed pxX pxY of
           Just p@(Pos _ c) -> (p, c)
           Nothing          -> (edCursor ed, posCol (edCursor ed))
  | otherwise =
  let (vrow, vcol) = case textGfxGeom ed of
        Just g | edTextZoom ed /= 0 || edScrollPx ed /= 0 || isJust (mePx me) ->
          let (pxX, pxY) = fromMaybe
                (meCol me * tggCellW g + tggCellW g `div` 2, meRow me * tggCellH g + tggCellH g `div` 2)
                (mePx me)
              textLeftPx = tggVpLeftPx g + loGutter lo * tggCw g
              vr = max 0 ((pxY - tggVpTopPx g + edScrollPx ed) `div` max 1 (tggCh g))
              vc = max 0 ((pxX - textLeftPx) `div` max 1 (tggCw g))
          in (vr, vc)
        _ -> (meRow me - loTextTop lo, max 0 (meCol me - loTextLeft lo))
  in if edWordWrap ed
       then let (l, seg) = visualRowToLineSeg ed (edTop ed) vrow
            in (posInSeg ed l seg vcol, vcol)
       else let line = edTop ed + vrow
                l = max 0 (min (lineCount (edBuffer ed) - 1) line)
                d = max 0 (edLeft ed + vcol)
                c = displayToCol (tabWidthOf ed) d (getLine' l (edBuffer ed))
            in (Pos l c, d)

-- | The http(s) URL under a mouse position in the text area, if any: the
-- cell maps to a buffer position exactly where a click would land, then the
-- recognizer spans of that line decide. Past-end-of-line positions clamp to
-- the cursor-after-last-char column, which no span contains, so hovering the
-- void right of a URL does not count. Shared by Ctrl+Click / right-click
-- opening, the hover pointer shape and the status-bar hint. Table and image
-- views have no text to scan.
urlAtMouse :: MouseEvent -> Editor -> Maybe Text
urlAtMouse me ed
  | isJust (edCsv ed) || isJust (edImage ed) = Nothing
  | otherwise = do
      Pos l c <- textClickPos me ed
      (_, _, u) <- find (\(s, e, _) -> c >= s && c < e)
                        (urlSpans (getLine' l (edBuffer ed)))
      pure u

-- | 'pointerShapeFor' with the link upgrade layered on: a hand over a URL in
-- the plain edit view (the editor opens it on Ctrl+Click or right-click).
-- Overlay/panel focus states keep pointerShapeFor's own shapes.
pointerShapeAt :: MouseEvent -> Editor -> String
pointerShapeAt me ed
  -- A load, or a picture write or crop holding input: "wait" everywhere,
  -- before any of the shapes below says what a press would do.
  | isJust (edLoading ed) || isJust (edImageBusy ed) = pointerShapeFor ed (meRow me) (meCol me)
  -- Over the terminal's grid, the shape its program asked for (OSC 22).
  | edFocus ed `elem` [FEdit, FTerm], Just shape <- termPointerAt me ed = shape
  | edFocus ed == FEdit, isJust (urlAtMouse me ed) = "pointer"
  -- Over a picture that can be dragged around, holding Ctrl (or the middle
  -- button) turns the pointer into the hand that will grab it.
  | isNothing (edPanDrag ed), edFocus ed == FEdit, picturePannable ed
  , (modCtrl (meMods me) && not (editingImage ed)) || meButton me == MBMiddle
  , meRow me >= loTextTop lo, meRow me < loTextTop lo + loTextHeight lo
  , meCol me >= loTextLeft lo, meCol me < loTextLeft lo + loTextWidth lo = "grab"
  -- Dragging the crop frame: the shape of what the drag took hold of, the
  -- whole way, wherever the pointer goes (a turn sweeps over edges and the
  -- inside; the drag owns the mouse).
  | Just idoc <- edImage ed, Just cd <- adCrop (idAnno idoc), editCanvasLive ed
  , Just g <- cdDrag cd = case cgHandle g of
      Just HTurn -> "grabbing"
      h -> cropHandleShape h
  -- Setting a crop: what a press would take hold of ('cropGrab', the same
  -- decision the press makes; the frame turns at most 45°, so the upright
  -- shapes still point the right way). Turning has no standard pointer:
  -- the open hand ("grab", closing to "grabbing" while it turns) says
  -- "take hold of it here and drag", as Excalidraw's rotate handle does.
  | Just idoc <- edImage ed, Just cd <- adCrop (idAnno idoc), editCanvasLive ed
  , meRow me >= loTextTop lo, meRow me < loTextTop lo + loTextHeight lo
  , meCol me >= loTextLeft lo, meCol me < loTextLeft lo + loTextWidth lo =
      let (pt, scale) = pointerSrc ed idoc me
          tol = cropHandleTol (fromMaybe (8, 16) (edCellPx ed))
      in case cropGrab (modAlt (meMods me)) tol scale (imageCrop idoc) pt cd of
           Just (Just HTurn) -> "grab"
           Just h -> cropHandleShape h
           Nothing -> "crosshair"
  -- Image edit mode outside crop: retouch source-pick target or Clone-without-source cue.
  | Just idoc <- edImage ed, editingImage ed, isNothing (adCrop (idAnno idoc)), editCanvasLive ed
  , meRow me >= loTextTop lo, meRow me < loTextTop lo + loTextHeight lo
  , meCol me >= loTextLeft lo, meCol me < loTextLeft lo + loTextWidth lo =
      let ad = idAnno idoc
          t  = apTool (edAnnoPrefs ed)
      in if adPickSrc ad || modAlt (meMods me)
           then "cell"
           else if t == TClone && isNothing (adSrc ad)
             then "not-allowed"
             else "crosshair"
  | otherwise = pointerShapeFor ed (meRow me) (meCol me)
  where lo = computeLayout ed

-- The pointer over (or dragging) a crop frame's handle: 'Nothing' draws a
-- new frame.
cropHandleShape :: Maybe Handle -> String
cropHandleShape h = case h of
  Just HMove -> "move"
  Just (HSide sx sy)
    | sx /= 0 && sy /= 0 -> if sx == sy then "nwse-resize" else "nesw-resize"
    | sx /= 0            -> "ew-resize"
    | otherwise          -> "ns-resize"
  Just HTurn -> "grab"
  Nothing -> "crosshair"

-- | Open an http(s) URL via the driver, noting it on the status line (the
-- hover hint is dropped so the note shows through until the next motion).
openLink :: Text -> Editor -> (Editor, [Effect])
openLink url ed =
  ( ed { edStatus = T.append "Opening " url, edHoverUrl = Nothing }
  , [EffOpenUrl (T.unpack url)] )

-- The buffer position under a mouse event, when it falls in the text area.
textClickPos :: MouseEvent -> Editor -> Maybe Pos
textClickPos me ed =
  let lo = computeLayout ed
  in if meRow me >= loTextTop lo && meRow me < loTextTop lo + loTextHeight lo
        && meCol me >= loTextLeft lo
       then Just (fst (mouseBufPos me lo ed))
       else Nothing

mouseText :: MouseEvent -> Layout -> Editor -> Editor
mouseText me lo ed =
  let (pos, dcol) = mouseBufPos me lo ed
  in if mePressed me && not (meDrag me)
       then case meClicks me of
              n | n >= 3    -> selectRange (lineRangeAt pos (edBuffer ed)) ed   -- triple: line
                | n == 2    -> selectRange (wordRangeAt pos (edBuffer ed)) ed   -- double: word
                | otherwise -> ensureVisible ed { edCursor = pos, edSelAnchor = Just pos
                                                , edDesiredCol = dcol, edMouseSelecting = True }
       else if meDrag me && edMouseSelecting ed
         then ensureVisible ed { edCursor = pos, edDesiredCol = dcol }
         -- Release (or a stray event): a plain click leaves anchor == cursor;
         -- drop that empty selection so the next keystroke just inserts.
         else ed { edMouseSelecting = False, edSelAnchor = dropEmptySel ed }

-- Select a (start, end) range, putting the cursor at the end (used by
-- double/triple-click word/line selection).
selectRange :: (Pos, Pos) -> Editor -> Editor
selectRange (a, e) ed = ensureVisible ed
  { edSelAnchor = Just a, edCursor = e, edMouseSelecting = False
  , edDesiredCol = colToDisplay (tabWidthOf ed) (posCol e) (getLine' (posLine e) (edBuffer ed))
  , edStatus = "" }

-- Discard a zero-width selection (anchor sitting on the cursor).
dropEmptySel :: Editor -> Maybe Pos
dropEmptySel ed = case edSelAnchor ed of
  Just a | a == edCursor ed -> Nothing
  other                     -> other

-- Map a visual row in the viewport to a (buffer line, segment) under wrap.
visualRowToLineSeg :: Editor -> Int -> Int -> (Int, (Int, Int))
visualRowToLineSeg ed top vrow0 = go top (max 0 vrow0)
  where
    n = lineCount (edBuffer ed)
    go l vrow
      | l >= n = let l' = n - 1 in (l', last (lineSegs ed l'))
      | otherwise =
          let segs = lineSegs ed l
              k = length segs
          in if vrow < k then (l, segs !! vrow) else go (l + 1) (vrow - k)

mouseMenuBar :: Int -> Editor -> Editor
mouseMenuBar col ed =
  case menuHitTest ed col of
    Just i  -> ed { edFocus = FMenu, edMenu = MenuState i True (firstSelectable (entriesFor ed i)) }
    Nothing -> ed

-- | Is top-level menu @i@ on the bar now? The Terminal menu appears once a
-- terminal of ours exists (File ▸ Open Terminal Panel and View ▸ Terminal
-- start one), and always where there are no pseudo-terminals, since there it
-- holds the host split alone. Every other menu is always shown.
menuShown :: Editor -> Int -> Bool
menuShown ed i = not (isTerminalMenu i) || termCount tp > 0 || not (tpAvailable tp)
  where tp = edTerm ed

-- | The menus on the bar with their starting columns: @(index, column,
-- menu)@, laid out as " File  Edit  ... " (one leading space, a space either
-- side of each title, one between). The renderer ('Cmedit.Render.drawMenuBar'),
-- the hit test and the dropdown's placement all read this.
menuBarSlots :: Editor -> [(Int, Int, Menu)]
menuBarSlots ed = go 1 [ im | im@(i, _) <- zip [0 ..] menuBar, menuShown ed i ]
  where
    go _ [] = []
    go col ((i, m) : rest) = (i, col, m) : go (col + T.length (menuTitleDisp m) + 3) rest

-- | Alt+letter: the menu with that mnemonic, if it is on the bar.
menuAccelShown :: Editor -> Char -> Maybe Int
menuAccelShown ed c = case menuAccelFor c of
  Just i | menuShown ed i -> Just i
  _ -> Nothing

-- | The next menu on the bar to the right (@1@) or left (@-1@) of @i@,
-- wrapping around.
stepShownMenu :: Editor -> Int -> Int -> Int
stepShownMenu ed d i =
  let n = length menuBar
      cands = [ j | k <- [1 .. n], let j = (i + d * k) `mod` n, menuShown ed j ]
  in case cands of
       (j : _) -> j
       []      -> i

-- Map an x position on the menu bar to a menu index, matching the renderer's
-- layout.
menuHitTest :: Editor -> Int -> Maybe Int
menuHitTest ed x =
  listToMaybe [ i | (i, col, m) <- menuBarSlots ed
                  , x >= col, x < col + T.length (menuTitleDisp m) + 2 ]

-- Starting column of menu i on the bar (matches drawMenuBar / menuHitTest).
menuStartCol :: Editor -> Int -> Int
menuStartCol ed target = case [ col | (i, col, _) <- menuBarSlots ed, i == target ] of
  (col : _) -> col
  []        -> 1

-- | Geometry of the currently-open dropdown: @(y0, x0, height, innerWidth)@.
-- Shared by the renderer and mouse hit-testing so they never disagree.
dropdownGeom :: Editor -> (Int, Int, Int, Int)
dropdownGeom ed =
  let lo = computeLayout ed
      cols = loCols lo
      mi = msMenuIx (edMenu ed)
      entries = entriesFor ed mi
      labelW = maximum (1 : [ textCells (fst (parseMnemonic l)) | MEItem l _ _ <- entries ])
      accelW = maximum (0 : [ T.length a | MEItem _ a _ <- entries ])
      innerW = labelW + 2 + accelW + 2
      x0 = min (menuStartCol ed mi) (max 0 (cols - innerW - 2))
      y0 = loMenuRow lo + 1
      h = length entries + 2
  in (y0, x0, h, innerW)

-- Mouse handling while a menu is focused: clicking the bar switches menus,
-- clicking a dropdown item activates it, clicking elsewhere closes the menu.
handleMenuMouse :: MouseEvent -> Editor -> (Editor, [Effect])
handleMenuMouse me ed
  | not (mePressed me) || meDrag me = noEff ed   -- act on presses only, not releases/drags
  | meButton me /= MBLeft = noEff ed
  | edShowMenu ed && row == loMenuRow lo =
      case menuHitTest ed col of
        Just i  -> noEff ed { edFocus = FMenu
                            , edMenu = MenuState i True (firstSelectable (entriesFor ed i)) }
        Nothing -> noEff (leaveMenu ed)
  | msOpen (edMenu ed) =
      let (y0, x0, h, innerW) = dropdownGeom ed
          entries = entriesFor ed (msMenuIx (edMenu ed))
          itemRow = row - (y0 + 1)
          inBox = row >= y0 + 1 && row < y0 + h - 1
                  && col >= x0 && col <= x0 + innerW + 1
      in if inBox && itemRow >= 0 && itemRow < length entries
           then case entries !! itemRow of
                  MEItem _ _ act -> runAction act (ed { edMenu = (edMenu ed) { msItemIx = itemRow } })
                  MESep          -> noEff ed
           else noEff (leaveMenu ed)
  | otherwise = noEff (leaveMenu ed)
  where
    lo = computeLayout ed
    row = meRow me
    col = meCol me

------------------------------------------------------------------------------
-- File browser (the Open dialog)

-- Box geometry for the browser: (y, x, height, width).
browserBox :: Editor -> (Int, Int, Int, Int)
browserBox ed =
  let (rows, cols) = edSize ed
      w = max 30 (min (cols - 4) 80)
      h = max 8 (min (rows - 2) 30)
      x = max 0 ((cols - w) `div` 2)
      y = max 1 ((rows - h) `div` 2)
  in (y, x, h, w)

-- Number of visible tree rows (height minus borders, header and footer).
browserTreeHeight :: Editor -> Int
browserTreeHeight ed = let (_, _, h, _) = browserBox ed in max 1 (h - 4)

-- Open the file browser, requesting a listing of the starting directory. In
-- pick-folder mode (@pick@), Enter on a directory opens it as the workspace.
openBrowser :: Editor -> (Editor, [Effect])
openBrowser = openBrowserWith False

openBrowserWith :: Bool -> Editor -> (Editor, [Effect])
openBrowserWith pick ed =
  ( (leaveMenu ed) { edFocus = FBrowser, edBrowser = Nothing, edDialog = Nothing
                   , edBrowserPick = pick, edStatus = "" }
  , [EffBrowse hint] )
  where
    -- Start at the open folder (if any), else near the active file.
    hint = firstJust [ fnPath . brRoot <$> edExplorer ed, takeDirectory <$> edPath ed ]

-- | Driver callback: the starting (or re-rooted) directory has been listed.
startBrowser :: FilePath -> [Entry] -> Editor -> Editor
startBrowser dir entries ed =
  ed { edBrowser = Just (Br.scrollInto (browserTreeHeight ed) (Br.mkBrowser dir entries))
     , edFocus = FBrowser }

-- | Driver callback: a directory was listed in response to an expand request.
browserLoaded :: FilePath -> [Entry] -> Editor -> Editor
browserLoaded path entries ed = case edBrowser ed of
  Nothing -> ed
  Just br -> ed { edBrowser = Just (Br.scrollInto (browserTreeHeight ed)
                                      (mergeKeepSel path entries br)) }

-- Install a fresh listing, keeping loaded/expanded subtrees and re-anchoring
-- the selection to the same path (a refresh may add or remove rows above it).
mergeKeepSel :: FilePath -> [Entry] -> Browser -> Browser
mergeKeepSel path entries br =
  let br' = Br.mergeChildren path entries br
  in case Br.selectedNode br of
       Just n  -> Br.selectPath (fnPath n) br'
       Nothing -> br'

closeBrowser :: Editor -> Editor
closeBrowser ed = ed { edBrowser = Nothing, edBrowserPick = False, edFocus = FEdit, edStatus = "" }

handleBrowserKey :: Key -> Editor -> (Editor, [Effect])
handleBrowserKey key ed = case edBrowser ed of
  Nothing -> case key of
    KEsc -> noEff (closeBrowser ed)
    _    -> noEff ed                         -- still loading
  Just br ->
    let th = browserTreeHeight ed
        upd b = noEff ed { edBrowser = Just (Br.scrollInto th b) }
    in case key of
         KEsc            -> noEff (closeBrowser ed)
         KArrow DUp _    -> upd (Br.moveSel (-1) br)
         KArrow DDown _  -> upd (Br.moveSel 1 br)
         KPageUp _       -> upd (Br.moveSel (negate th) br)
         KPageDown _     -> upd (Br.moveSel th br)
         KHome _         -> upd (Br.setSel 0 br)
         KEnd _          -> upd (Br.setSel (Br.rowCount br - 1) br)
         KArrow DRight _ -> browserExpand br ed
         KArrow DLeft _  -> browserCollapse br ed
         KEnter          -> browserActivate br ed
         KBackspace      -> rerootBrowser (Br.parentDir br) ed
         KChar '.'       -> upd (Br.toggleHidden br)
         KChar c         -> upd (Br.typeAhead c br)
         KMouse me       -> browserMouse me br ed
         _               -> noEff ed

-- Expand the selected directory (loading it if necessary), enter a "..", or
-- do nothing for a file.
browserExpand :: Browser -> Editor -> (Editor, [Effect])
browserExpand br ed = case Br.selectedNode br of
  Just n
    | fnParent n -> rerootBrowser (fnPath n) ed
    -- Always re-list on expand (cached children show instantly; the fresh
    -- listing merges in) so a directory that changed behind our back is
    -- correct the moment it is opened.
    | fnIsDir n ->
        ( ed { edBrowser = Just (Br.scrollInto (browserTreeHeight ed) (Br.expandSelected br)) }
        , [EffListDir (fnPath n)] )
    | otherwise -> noEff ed
  Nothing -> noEff ed

-- Collapse an expanded directory, otherwise move to the parent row (or re-root
-- upward when already at the top level).
browserCollapse :: Browser -> Editor -> (Editor, [Effect])
browserCollapse br ed = case Br.selectedNode br of
  Just n
    | fnIsDir n && fnExpanded n ->
        noEff ed { edBrowser = Just (Br.scrollInto (browserTreeHeight ed) (Br.collapseSelected br)) }
    | otherwise ->
        let parentPath = takeDirectory (fnPath n)
            rows = Br.visibleRows br
        in case [ i | (i, (_, m)) <- zip [0 ..] rows, fnPath m == parentPath ] of
             (i : _) -> noEff ed { edBrowser = Just (Br.scrollInto (browserTreeHeight ed) (Br.setSel i br)) }
             []      -> rerootBrowser (Br.parentDir br) ed
  Nothing -> rerootBrowser (Br.parentDir br) ed

-- Enter: open a file, toggle a directory, or follow "..". In pick-folder mode,
-- Enter on a directory opens it as the workspace folder instead of expanding.
browserActivate :: Browser -> Editor -> (Editor, [Effect])
browserActivate br ed = case Br.selectedNode br of
  Just n
    | fnParent n -> rerootBrowser (fnPath n) ed
    | edBrowserPick ed && fnIsDir n -> (closeBrowser ed, [EffExplorerOpen (fnPath n)])
    | fnIsDir n && fnExpanded n ->
        noEff ed { edBrowser = Just (Br.scrollInto (browserTreeHeight ed) (Br.collapseSelected br)) }
    | fnIsDir n ->   -- expand: always re-list so the listing is never stale
        ( ed { edBrowser = Just (Br.scrollInto (browserTreeHeight ed) (Br.expandSelected br)) }
        , [EffListDir (fnPath n)] )
    | otherwise -> (pushNavIfFar (Just (fnPath n)) origin (closeBrowser ed), [EffOpen (fnPath n)])
  Nothing -> noEff ed

rerootBrowser :: FilePath -> Editor -> (Editor, [Effect])
rerootBrowser dir ed = (ed, [EffBrowse (Just dir)])

browserMouse :: MouseEvent -> Browser -> Editor -> (Editor, [Effect])
browserMouse me br ed
  | meButton me == MBWheelUp   = noEff ed { edBrowser = Just (Br.scrollInto th (Br.moveSel (-3) br)) }
  | meButton me == MBWheelDown = noEff ed { edBrowser = Just (Br.scrollInto th (Br.moveSel 3 br)) }
  | mePressed me && meButton me == MBLeft =
      let (y, _, _, _) = browserBox ed
          treeTop = y + 2
          row = brTop br + (meRow me - treeTop)
      in if meRow me >= treeTop && meRow me < treeTop + th && row < Br.rowCount br
           then if row == brSelected br
                  then browserActivate br ed
                  else noEff ed { edBrowser = Just (Br.scrollInto th (Br.setSel row br)) }
           else noEff ed
  | otherwise = noEff ed
  where th = browserTreeHeight ed

------------------------------------------------------------------------------
-- File explorer panel (the persistent workspace sidebar)

-- | Driver callback: a folder was opened (or re-rooted). Builds the panel tree,
-- focuses it, and drops the modal browser if it was up.
explorerStart :: FilePath -> [Entry] -> Editor -> Editor
explorerStart dir entries ed =
  let ed1 = ed { edExplorer = Just (Br.mkBrowserNoParent dir entries)
               , edExpCollapsed = False, edFocus = FExplorer
               , edBrowser = Nothing, edBrowserPick = False
               , edStatus = T.pack ("Folder: " ++ takeFileName dir) }
      th  = explorerTreeHeight ed1
  in relayout ed1 { edExplorer = fmap (Br.scrollInto th) (edExplorer ed1) }

-- | Driver callback: a directory in the panel was listed (lazy expand).
explorerLoaded :: FilePath -> [Entry] -> Editor -> Editor
explorerLoaded path entries ed = case edExplorer ed of
  Nothing -> ed
  Just br -> ed { edExplorer = Just (Br.scrollInto (explorerTreeHeight ed)
                                       (mergeKeepSel path entries br)) }

-- | Ctrl+B / View ▸ Explorer: open a folder if none is open, otherwise toggle
-- the panel between expanded-and-focused, expanded-and-blurred, and collapsed.
toggleExplorer :: Editor -> (Editor, [Effect])
toggleExplorer ed
  | Nothing <- edExplorer ed = openBrowserWith True ed
  | edExpCollapsed ed        = noEff (expandExplorer ed)
  | edFocus ed == FExplorer  = noEff (relayout ed { edFocus = contentFocus ed })
  | otherwise                = noEff ed { edFocus = FExplorer }

expandExplorer :: Editor -> Editor
expandExplorer ed = relayout ed { edExpCollapsed = False, edFocus = FExplorer, edStatus = "" }

collapseExplorer :: Editor -> Editor
collapseExplorer ed = relayout ed { edExpCollapsed = True, edFocus = contentFocus ed
                                  , edSidebarDrag = False, edStatus = "Explorer collapsed" }

-- Prompt before discarding the open folder (the panel's ✕ button / menu).
closeFolderFlow :: Editor -> (Editor, [Effect])
closeFolderFlow ed
  | isJust (edExplorer ed) =
      noEff (openDialog (mkConfirm DKConfirmCloseFolder "Close Folder"
        (T.pack ("Stop using " ++ explorerRootName ed ++ " as the open folder?"))
        ["Close Folder", "Cancel"]) ed)
  | otherwise = noEff ed { edStatus = "No folder is open" }

closeFolder :: Editor -> Editor
closeFolder ed = relayout ed { edExplorer = Nothing, edExpCollapsed = False
                             , edSidebarDrag = False, edFocus = contentFocus ed
                             , edStatus = "Folder closed" }

handleExplorerKey :: Key -> Editor -> (Editor, [Effect])
handleExplorerKey key ed = case edExplorer ed of
  Nothing -> noEff ed { edFocus = FEdit }
  Just br ->
    let th = explorerTreeHeight ed
        upd b = syncDirIfMoved br (Br.scrollInto th b) ed
    in case key of
         -- Esc stops a running move or copy first, then leaves the panel
         KEsc | fileOpEscStops ed -> fileOpCancel ed
              | otherwise -> noEff ed { edFocus = contentFocus ed, edStatus = "" }
         KArrow DUp _    -> upd (Br.moveSel (-1) br)
         KArrow DDown _  -> upd (Br.moveSel 1 br)
         KPageUp _       -> upd (Br.moveSel (negate th) br)
         KPageDown _     -> upd (Br.moveSel th br)
         KHome _         -> upd (Br.setSel 0 br)
         KEnd _          -> upd (Br.setSel (Br.rowCount br - 1) br)
         KArrow DRight _ -> explorerExpand br ed
         KArrow DLeft _  -> explorerCollapseSel br ed
         KEnter          -> explorerActivate br ed
         -- File management: create / rename / delete the selected entry.
         KInsert _       -> noEff (explorerNewPrompt ed)
         KCtrlChar 'n'   -> noEff (explorerNewPrompt ed)
         KFn 2 _         -> noEff (explorerRenamePrompt ed)
         -- Shift+F10: the selected row's context menu, from the keyboard.
         KFn 10 m | modShift m -> noEff (explorerCtxAtSel br ed)
         KDelete _       -> noEff (explorerDeletePrompt ed)
         -- Files to and from the file clipboard (plan 0050), shared with the
         -- folder view.
         KCtrlChar c | c `elem` ("xcv" :: String) -> explorerClipKey c ed
         KChar '.'       -> upd (Br.toggleHidden br)
         KChar c         -> upd (Br.typeAhead c br)
         KMouse me
           | inExplorerRegion ed me -> explorerMouse me ed
           | menuBarPress ed me     -> noEff (mouseMenuBar (meCol me) (ed { edFocus = contentFocus ed }))
           | otherwise              -> dispatchKey key (ed { edFocus = contentFocus ed })
         -- Ctrl+B from within the panel: expand a collapsed strip (focus
         -- stays here), else blur back to the editor (runAction's leaveMenu
         -- would otherwise reset focus before toggleExplorer sees it).
         KCtrlChar 'b'
           | edExpCollapsed ed -> noEff (expandExplorer ed)
           | otherwise -> noEff (relayout ed { edFocus = contentFocus ed, edStatus = "" })
         -- Global shortcuts keep working from the panel; route them through the
         -- active document's own handler so CSV/image keys (e.g. undo) are right.
         KCtrlChar _      -> delegateActive key ed
         KCtrlShiftChar _ -> delegateActive key ed
         KAltChar _       -> delegateActive key ed
         KFn _ _          -> delegateActive key ed
         _                -> noEff ed

-- Hand a key to whichever handler the active document uses (text / CSV / image).
delegateActive :: Key -> Editor -> (Editor, [Effect])
delegateActive key ed = case edImage ed of
  Just idoc -> handleImageKey key idoc ed
  Nothing   -> case edCsv ed of
                 Just v  -> handleCsvKey key v ed
                 Nothing -> handleEditKey key ed

-- Right arrow / expand: show the (possibly cached) children immediately and
-- always request a fresh listing — the merge on arrival keeps loaded subtrees,
-- so a directory that changed on disk is correct the moment it is opened.
explorerExpand :: Browser -> Editor -> (Editor, [Effect])
explorerExpand br ed = case Br.selectedNode br of
  Just n
    | fnIsDir n ->
        ( ed { edExplorer = Just (Br.scrollInto (explorerTreeHeight ed) (Br.expandSelected br)) }
        , [EffExplorerList (fnPath n)] )
    | otherwise -> noEff ed
  Nothing -> noEff ed

-- Left arrow: collapse an expanded directory, else jump to the parent row.
explorerCollapseSel :: Browser -> Editor -> (Editor, [Effect])
explorerCollapseSel br ed = case Br.selectedNode br of
  Just n
    | fnIsDir n && fnExpanded n ->
        noEff ed { edExplorer = Just (Br.scrollInto (explorerTreeHeight ed) (Br.collapseSelected br)) }
    | otherwise ->
        let parentPath = takeDirectory (fnPath n)
            rows = Br.visibleRows br
        in case [ i | (i, (_, m)) <- zip [0 ..] rows, fnPath m == parentPath ] of
             (i : _) -> syncDirToExplorer ed { edExplorer = Just (Br.scrollInto (explorerTreeHeight ed) (Br.setSel i br)) }
             []      -> noEff ed
  Nothing -> noEff ed

-- Enter / activate: toggle a directory, or open a file. Focus follows the
-- loaded document (text/CSV hands focus to the editor via 'setLoaded'); an
-- image keeps the focus here in the panel ('imageLoaded'), so we don't force
-- FEdit at activation time — the load callback decides once the type is known.
explorerActivate :: Browser -> Editor -> (Editor, [Effect])
explorerActivate br ed = case Br.selectedNode br of
  Just n
    | fnIsDir n && fnExpanded n ->
        noEff ed { edExplorer = Just (Br.scrollInto (explorerTreeHeight ed) (Br.collapseSelected br)) }
    | fnIsDir n ->   -- expand: always re-list so the listing is never stale
        ( ed { edExplorer = Just (Br.scrollInto (explorerTreeHeight ed) (Br.expandSelected br)) }
        , [EffExplorerList (fnPath n)] )
    | otherwise -> ( pushNavIfFar (Just (fnPath n)) origin ed
                   , [EffOpen (fnPath n)] )
  Nothing -> noEff ed

------------------------------------------------------------------------------
-- Explorer file management (New / Rename / Delete)

-- The directory a new entry belongs in: the selected directory, the selected
-- file's parent, or the workspace root. From the folder view: the selected
-- folder when the menu was opened on it, else the folder showing.
explorerTargetDir :: Editor -> Maybe FilePath
explorerTargetDir ed
  | edOpsFromDir ed = do
      dv <- edDirView ed
      pure $ case DV.dvSelected dv of
        Just e | edDirCtxTile ed, deIsDir e, not (deParent e) -> dePath e
        _ -> dvPath dv
  | otherwise = do
      br <- edExplorer ed
      pure $ case Br.selectedNode br of
        Just n | fnIsDir n -> fnPath n
               | otherwise -> takeDirectory (fnPath n)
        Nothing -> fnPath (brRoot br)

explorerSelectedNode :: Editor -> Maybe FileNode
explorerSelectedNode ed = edExplorer ed >>= Br.selectedNode

-- | What the file-management prompts act on: (path, is a directory). The
-- explorer's selected row, or the folder view's selected tile (never the
-- parent tile) when the folder view raised them.
opsSelected :: Editor -> Maybe (FilePath, Bool)
opsSelected ed
  | edOpsFromDir ed = case edDirView ed >>= DV.dvSelected of
      Just e | not (deParent e) -> Just (dePath e, deIsDir e)
      _ -> Nothing
  | otherwise = fmap (\n -> (fnPath n, fnIsDir n)) (explorerSelectedNode ed)

-- | Insert / Ctrl+N in the explorer: prompt for a new file (or folder, with a
-- trailing @/@) inside the selected directory.
explorerNewPrompt :: Editor -> Editor
explorerNewPrompt ed = opsNewPrompt ed { edOpsFromDir = False }

opsNewPrompt :: Editor -> Editor
opsNewPrompt ed = case explorerTargetDir ed of
  Nothing  -> ed
  Just dir -> openDialog (mkNewPath (T.pack dir)) ed

-- | F2 in the explorer: rename the selected entry.
explorerRenamePrompt :: Editor -> Editor
explorerRenamePrompt ed = opsRenamePrompt ed { edOpsFromDir = False }

-- | Clear multi-select marks on the active folder view, if any.
clearDirMarks :: Editor -> Editor
clearDirMarks ed = case edDirView ed of
  Nothing -> ed
  Just dv -> ed { edDirView = Just (DV.dvClearMarks dv) }

-- | Targets for Delete: all marked entries in the folder view (when acting
-- from the folder view with marks), else the single selected entry.
opsDeleteTargets :: Editor -> [(FilePath, Bool)]
opsDeleteTargets ed
  | edOpsFromDir ed, Just dv <- edDirView ed =
      case DV.dvMarkedEntries dv of
        es@(_ : _) -> [ (dePath e, deIsDir e) | e <- es ]
        [] -> maybe [] (: []) (opsSelected ed)
  | otherwise = maybe [] (: []) (opsSelected ed)

opsRenamePrompt :: Editor -> Editor
opsRenamePrompt ed
  | edOpsFromDir ed, Just dv <- edDirView ed, DV.dvMarkCount dv > 1 =
      ed { edStatus = "Select a single item to rename" }
  | otherwise = case opsSelected ed of
      Nothing -> ed { edStatus = "Nothing selected to rename" }
      Just (p, _) -> openDialog (mkRename (T.pack (takeFileName p))) ed

-- | Delete in the explorer: confirm, then remove the selected entry.
explorerDeletePrompt :: Editor -> Editor
explorerDeletePrompt ed = opsDeletePrompt ed { edOpsFromDir = False }

opsDeletePrompt :: Editor -> Editor
opsDeletePrompt ed = case opsDeleteTargets ed of
  [] -> ed { edStatus = "Nothing selected to delete" }
  [(p, isDir)] ->
    let what = takeFileName p
        msg | isDir     = "Delete the folder " ++ what ++ " and everything in it?"
            | otherwise = "Delete " ++ what ++ "?"
        !snap = [p]
    in length p `seq` (openDialog (setFocus 1 (mkConfirm DKConfirmDelete "Delete"
         (T.pack (msg ++ "\nThis cannot be undone.")) ["Delete", "Cancel"])) ed)
         { edDeleteTargets = snap }
  xs ->
    let n = length xs
        shown = take 5 [ takeFileName p ++ (if d then "/" else "") | (p, d) <- xs ]
        more = n - length shown
        names = intercalate ", " shown
                ++ (if more > 0 then ", and " ++ show more ++ " more" else "")
        dirCount = length [ () | (_, True) <- xs ]
        dirNote | dirCount == 0 = ""
                | dirCount == 1 = ", including 1 folder and everything in it"
                | otherwise     = ", including " ++ show dirCount ++ " folders and everything in them"
        msg = "Delete " ++ show n ++ " items" ++ dirNote ++ "?\n"
              ++ names ++ "\nThis cannot be undone."
        !snap = map fst xs
        !forced = foldr (\fp acc -> length fp `seq` acc) () snap
    in forced `seq` (openDialog (setFocus 1 (mkConfirm DKConfirmDelete "Delete"
         (T.pack msg) ["Delete", "Cancel"])) ed)
         { edDeleteTargets = snap }

-- Cancel/close for the file-management dialogs returns focus to the panel,
-- or to the folder view when that is where they were raised.
backToExplorer :: Editor -> Editor
backToExplorer ed
  | edOpsFromDir ed, isJust (edDirView ed) = ed { edFocus = FEdit }
  | isJust (edExplorer ed) = ed { edFocus = FExplorer }
  | otherwise              = ed

-- | Driver callback after a create/rename/delete: report it and put focus
-- back on the explorer.
fileOpDone :: String -> Editor -> Editor
fileOpDone msg = backToExplorer . setStatus (T.pack msg)

-- | Re-anchor the explorer selection onto a (created/renamed) path.
selectInExplorer :: FilePath -> Editor -> Editor
selectInExplorer path ed = case edExplorer ed of
  Nothing -> ed
  Just br -> ed { edExplorer = Just (Br.scrollInto (explorerTreeHeight ed)
                                       (Br.selectPath path br)) }

-- | After a rename or a move on disk, rewrite the paths of open documents
-- (and the recents, the navigation history, the file clipboard and folder
-- views showing the folder or one inside it) that pointed at the old name —
-- including everything under a renamed directory. A save then writes to the
-- new place instead of recreating the old one. The caller re-lists folder
-- views that moved ('dirViewPaths').
renamePaths :: FilePath -> FilePath -> Editor -> Editor
renamePaths old new ed = ed
  { edPath = fmap rew (edPath ed)
  , edBefore = map rewDoc (edBefore ed)
  , edAfter = map rewDoc (edAfter ed)
  , edRecent = [ e { rePath = rew (rePath e) } | e <- edRecent ed ]
  , edReading = Reading.renamePaths rew (edReading ed)
  , edWindowTrail = fmap (\(p,i) -> (fmap rew p,i)) (edWindowTrail ed)
  , edNavBack = fmap rewStop (edNavBack ed)
  , edNavFwd  = fmap rewStop (edNavFwd ed)
  , edDirView = fmap (DV.dvRetarget old new) (edDirView ed)
  , edFileClip = fmap (FO.clipRename old new) (edFileClip ed)
  }
  where
    rewContext (NavContext ident rev t l a (NavExplorer p)) = NavContext ident rev t l a (NavExplorer (rew p))
    rewContext ctx = ctx
    rewStop st = st { nsContext = fmap rewContext (nsContext st), nsPath = fmap rew (nsPath st)
                    , nsDir = fmap (\nd -> nd { ndFolder = rew (ndFolder nd), ndSel = fmap rew (ndSel nd) }) (nsDir st) }
    rew p | p == old = new
          | (old ++ "/") `isPrefixOf` p = new ++ drop (length old) p
          | otherwise = p
    rewDoc d = d { docPath = fmap rew (docPath d), docDirView = fmap (DV.dvRetarget old new) (docDirView d) }

-- Is a mouse event inside the panel's on-screen region (rows of the text area,
-- columns of the sidebar)?
inExplorerRegion :: Editor -> MouseEvent -> Bool
inExplorerRegion ed me =
  isJust (edExplorer ed) &&
  let lo = computeLayout ed
  in meRow me >= loTextTop lo && meRow me < loTextTop lo + loTextHeight lo
     && meCol me >= 0 && meCol me < loContentLeft lo

-- A mouse event known to be over the panel: scroll, drag the divider, hit a
-- header button, focus, expand a collapsed strip, or select/open a tree row.
explorerMouse :: MouseEvent -> Editor -> (Editor, [Effect])
explorerMouse me ed0 = case edExplorer ed of
  Nothing -> noEff ed
  Just br
    | meButton me == MBWheelUp   ->
        syncDirIfMoved br (Br.scrollInto th (Br.moveSel (-3) br)) ed
    | meButton me == MBWheelDown ->
        syncDirIfMoved br (Br.scrollInto th (Br.moveSel 3 br)) ed
    -- Right-click on a tree row: select it and offer what can be done to it.
    | mePressed me, not (meDrag me), meButton me == MBRight
    , not (edExpCollapsed ed), meCol me < cl - 1
    , Just idx <- rowAt, idx < Br.rowCount br ->
        let (ed1, effs) = syncDirIfMoved br (Br.setSel idx br) ed { edFocus = FExplorer }
        in (openCtxMenu (meRow me) (meCol me) ed1, effs)
    | not (mePressed me) || meButton me /= MBLeft -> noEff ed
    | edExpCollapsed ed          -> noEff (expandExplorer ed)
    | meCol me == cl - 1         -> noEff ed { edSidebarDrag = True, edFocus = FExplorer }
    | meRow me == ptop ->
        if meCol me == explorerCloseCol lo then closeFolderFlow ed
        else if meCol me == explorerCollapseCol lo then noEff (collapseExplorer ed)
        else noEff ed { edFocus = FExplorer }
    | otherwise ->
        let idx = brTop br + (meRow me - (ptop + 1))
        in if meRow me >= ptop + 1 && idx >= 0 && idx < Br.rowCount br
             then let oldP = fmap fnPath (Br.selectedNode br)
                      br' = Br.setSel idx br
                      isDir = maybe False fnIsDir (Br.selectedNode br')
                      (ed1, effs1) = explorerActivate br' (ed { edExplorer = Just br', edFocus = FExplorer })
                  in if isDir && fmap fnPath (Br.selectedNode br') /= oldP
                       then let (ed2, effs2) = syncDirToExplorer ed1 in (ed2, effs1 ++ effs2)
                       else (ed1, effs1)
             else noEff ed { edFocus = FExplorer }
  where
    ed   = clearAnnoHover ed0
    lo   = computeLayout ed
    cl   = loContentLeft lo
    ptop = loTextTop lo
    th   = explorerTreeHeight ed
    rowAt | meRow me >= ptop + 1 = fmap (\b -> brTop b + (meRow me - (ptop + 1))) (edExplorer ed)
          | otherwise            = Nothing

------------------------------------------------------------------------------
-- Explorer context menu (right-click, or Shift+F10 on the selection)

-- What the menu offers for the selected entry. Reload appears only for a file
-- that is open (there is nothing to reload otherwise); Duplicate only for
-- files; Refresh only for a directory whose listing is showing.
ctxEntriesFor :: Editor -> FileNode -> [CtxEntry]
ctxEntriesFor ed n
  | fnIsDir n =
      cancelItems ++
      [ CtxItem (if fnExpanded n then "Collapse" else "Expand") "Enter" CxToggleDir ]
      ++ [ CtxItem "Open in Folder View" "" CxFolderView | folderViewAllowed ed ]
      ++ [ CtxItem "Refresh" "" CxRefresh | fnExpanded n ]
      ++ [ CtxSep ] ++ clipItems
      ++ [ CtxItem "Paste into Folder" "Ctrl+V" CxFilePasteInto | hasClip ]
      ++ [ CtxSep
         , CtxItem "New File or Folder\x2026" "Ins" CxNew
         , CtxItem "Rename\x2026" "F2" CxRename
         , CtxItem "Delete\x2026" "Del" CxDelete
         , CtxSep ] ++ xferGroup ed True (Just "Upload into Folder\x2026") ++ copyItems
  | otherwise =
      cancelItems ++
      [ CtxItem "Open" "Enter" CxOpen ]
      ++ [ CtxItem "Reload from Disk" "" CxReload | isJust (fileMarkFor ed (fnPath n)) ]
      ++ [ CtxSep ] ++ clipItems
      ++ [ CtxItem "Paste" "Ctrl+V" CxFilePaste | hasClip ]
      ++ [ CtxSep
         , CtxItem "New File or Folder\x2026" "Ins" CxNew
         , CtxItem "Rename\x2026" "F2" CxRename
         , CtxItem "Duplicate" "" CxDuplicate
         , CtxItem "Delete\x2026" "Del" CxDelete
         , CtxSep ] ++ xferGroup ed True (Just "Upload Here\x2026") ++ copyItems
  where
    copyItems = [ CtxItem "Copy Path" "" CxCopyPath
                , CtxItem "Copy Relative Path" "" CxCopyRelPath ]
    hasClip = isJust (edFileClip ed)
    clipItems | fnParent n = []
              | otherwise = [ CtxItem "Cut" "Ctrl+X" CxFileCut, CtxItem "Copy" "Ctrl+C" CxFileCopy ]
    cancelItems = workCancelItems ed

-- | The rows that stop background file work, at the top of the explorer's
-- and the folder view's menus while it runs, then a separator: Cancel Move
-- or Copy (plan 0050) and Cancel Transfer (plan 0051). Each names Esc only
-- when Esc would stop it: a move or copy goes first, so with both running
-- the transfer's row has no key until the run is stopping
-- ('xferEscCancels').
workCancelItems :: Editor -> [CtxEntry]
workCancelItems ed
  | null rows = []
  | otherwise = rows ++ [CtxSep]
  where
    -- (the menu is open when its rows are chosen: what Esc does once it
    -- has closed, by the one predicate the hint bar uses)
    shut = ed { edCtxMenu = Nothing }
    rows = [ CtxItem "Cancel Move or Copy" (if fileOpEscStops shut then "Esc" else "") CxCancelFileOp | isJust (edFileOp ed) ]
           ++ [ CtxItem "Cancel Transfer" (if xferEscCancels shut then "Esc" else "") CxXferCancel
              | xferAvailable ed, xuBusy (edXfer ed) ]

-- | Open the context menu for the explorer's selected entry, anchored at a
-- screen cell.
openCtxMenu :: Int -> Int -> Editor -> Editor
openCtxMenu row col ed = case explorerSelectedNode ed of
  Nothing -> ed
  Just n  -> ed { edCtxMenu = Just (mkCtxMenu row col (ctxEntriesFor ed n)), edStatus = ""
                , edOpsFromDir = False }

-- Shift+F10: anchor the menu on the selected row itself.
explorerCtxAtSel :: Browser -> Editor -> Editor
explorerCtxAtSel br ed =
  let lo  = computeLayout ed
      row = loTextTop lo + 1 + (brSelected br - brTop br)
  in openCtxMenu row (min 4 (max 0 (loContentLeft lo - 2))) ed

handleCtxMenuKey :: Key -> CtxMenu -> Editor -> (Editor, [Effect])
handleCtxMenuKey key cm ed = case key of
  KEsc           -> noEff closed
  KArrow DUp _   -> noEff (step (-1))
  KArrow DDown _ -> noEff (step 1)
  KPageUp _      -> noEff (scrollBy (-max 1 (vis - 1)))
  KPageDown _    -> noEff (scrollBy (max 1 (vis - 1)))
  KHome _        -> noEff (put (head (items ++ [0])))
  KEnd _         -> noEff (put (last (0 : items)))
  KEnter         -> activate (cxSel cm)
  -- a breadcrumb list: Left and Right open the next separator's along the
  -- path (plan 0050, section 3)
  KArrow DLeft _ | Just cd <- cxDrop cm, cdSep cd > 0 -> openCrumbDrop (cdSep cd - 1) closed
  KArrow DRight _ | Just cd <- cxDrop cm, Just dv <- edDirView ed
                  , cdSep cd + 1 < length (dirCrumbs ed dv) -> openCrumbDrop (cdSep cd + 1) closed
  -- type-ahead: the next row whose label starts with the letter
  KChar c | not (isSpace c) ->
    let lc = toLower c
        order = [ i | k <- [1 .. length es], let i = (cxSel cm + k) `mod` max 1 (length es), i `elem` items ]
        starts i = case drop i es of
          (CtxItem l _ _ : _) -> fmap (toLower . fst) (T.uncons l) == Just lc
          _ -> False
    in case filter starts order of
         (i : _) -> noEff (put i)
         [] -> noEff ed
  KMouse me
    | meButton me == MBWheelUp   -> noEff (scrollBy (-3))
    | meButton me == MBWheelDown -> noEff (scrollBy 3)
    -- Hovering highlights; a release (of the press that opened it) is nothing.
    | not (mePressed me) || meDrag me || meButton me == MBNone ->
        noEff (maybe ed put (hit me))
    | meButton me == MBLeft, Just i <- hit me -> activate i
    | meButton me == MBLeft, inBox me, meRow me == y0, top > 0 ->
        noEff (scrollBy (-1))
    | meButton me == MBLeft, inBox me, meRow me == y0 + h - 1, top + vis < length es ->
        noEff (scrollBy 1)
    | inBox me  -> noEff ed                      -- a separator or the border
    -- A press anywhere else dismisses; a right-press on another tree row,
    -- or on the text selection, moves the menu there in one gesture.
    | meButton me == MBRight, inExplorerRegion closed me -> explorerMouse me closed
    | meButton me == MBRight, onTextSelection me closed ->
        noEff (openTextCtxMenu (meRow me) (meCol me) closed)
    | meButton me == MBRight, editingImage closed, Just idoc <- edImage closed ->
        handleImageEditMouse me idoc closed
    | otherwise -> noEff closed
  -- Everything else is eaten ('ctxMenuGeom' re-clamps after a resize).
  _              -> noEff ed
  where
    closed = ed { edCtxMenu = Nothing }
    es     = cxEntries cm
    items  = [ i | (i, CtxItem {}) <- zip [0 ..] es ]
    (y0, x0, h, innerW) = ctxMenuGeom ed cm
    vis    = max 1 (h - 2)
    maxTop = max 0 (length es - vis)
    top    = max 0 (min maxTop (cxTop cm))
    put i  = ed { edCtxMenu = Just (ctxMenuClampTop ed cm { cxSel = i }) }
    step d = case items of
      [] -> ed
      _  -> let k = length (takeWhile (/= cxSel cm) items)
            in put (items !! ((k + d) `mod` length items))
    scrollBy d =
      let top' = max 0 (min maxTop (top + d))
          visItems = [ i | i <- items, i >= top', i < top' + vis ]
          sel' = if cxSel cm `elem` visItems
                   then cxSel cm
                   else case visItems of
                          (i : _) -> i
                          []      -> cxSel cm
      in ed { edCtxMenu = Just cm { cxTop = top', cxSel = sel' } }
    inBox me = meRow me >= y0 && meRow me < y0 + h
               && meCol me >= x0 && meCol me <= x0 + innerW + 1
    hit me | inBox me
           , let rowOff = meRow me - (y0 + 1)
           , rowOff >= 0 && rowOff < vis
           , let i = top + rowOff
           , i `elem` items = Just i
           | otherwise = Nothing
    activate i = case drop i es of
      (CtxItem _ _ act : _) -> runCtxAction act closed
      _                     -> noEff ed

-- Carry out a context-menu row. The text rows are the Edit menu's actions
-- (so every per-view and read-only guard in 'runAction' applies); the rest
-- act on the explorer's selection with the same prompts the panel's keys
-- raise.
runCtxAction :: CtxAction -> Editor -> (Editor, [Effect])
runCtxAction CxCut  ed = runAction MACut ed
runCtxAction CxCopy ed = runAction MACopy ed
runCtxAction CxPaste ed = runAction MAPaste ed
runCtxAction (CxAction a)    ed = runAction a ed
runCtxAction (CxSetSource p) ed = noEff (setRetouchSource p ed)
runCtxAction CxClearSource   ed = noEff (clearRetouchSource ed)
runCtxAction (CxPickColor p) ed = noEff (pickColorAt p ed)
runCtxAction CxCropApply     ed = cropApply Nothing ed
runCtxAction CxCropReset     ed = noEff (cropResetAct ed)
runCtxAction CxCropCancel    ed = noEff (cropCancel ed)
runCtxAction act ed
  | edOpsFromDir ed, Just dv <- edDirView ed = runDirCtxAction act dv ed
runCtxAction act ed = case (edExplorer ed, explorerSelectedNode ed) of
  (Just br, Just n) ->
    let path = fnPath n
        copied t = (ed, [EffCopy (T.pack t)])
    in case act of
      CxOpen        -> explorerActivate br ed
      CxToggleDir   -> explorerActivate br ed
      CxRefresh     -> (ed, [EffExplorerList path])
      -- Reload is Revert on that file: bring it to the front first (Revert
      -- acts on the active document), and let Revert ask before it discards
      -- unsaved edits.
      CxReload      -> case findOpenIndex path ed of
                         Just k  -> runAction MARevert (switchToFile k ed)
                         Nothing -> noEff ed { edStatus = "Not open: nothing to reload" }
      CxNew         -> noEff (explorerNewPrompt ed)
      CxRename      -> noEff (explorerRenamePrompt ed)
      CxDelete      -> noEff (explorerDeletePrompt ed)
      CxDuplicate
        | fnIsDir n -> noEff ed { edStatus = "Only files can be duplicated" }
        | otherwise -> (ed, [EffDuplicatePath path])
      CxCopyPath    -> copied path
      CxCopyRelPath -> copied (maybe path (\r -> makeRelative r path) (explorerRoot ed))
      CxFolderView  -> openFolderView path ed
      CxFileCut     -> explorerClipKey 'x' ed
      CxFileCopy    -> explorerClipKey 'c' ed
      CxFilePaste   -> explorerClipKey 'v' ed
      CxFilePasteInto -> explorerClipKey 'v' ed
      CxCancelFileOp -> fileOpCancel ed
      CxDownload    -> noEff (xferDownloadPrompt [(path, fnIsDir n)] ed)
      CxUpload      -> noEff (maybe ed (\d -> xferUploadPrompt d ed) (explorerTargetDir ed))
      CxXferCancel  -> xferCancel ed
      _             -> noEff ed
  _ -> noEff ed


------------------------------------------------------------------------------
-- Folder view (plan 0047): keys, mouse, search and the context menu. The
-- model and its geometry are "Cmedit.DirView"; the document lifecycle is in
-- "Cmedit.EditorDoc" ('openFolderView', 'dirViewGo', 'dirViewLoaded').

------------------------------------------------------------------------------
-- The folder view's order, layout and totals (plan 0050, section 4b). The
-- order and the columns are "Cmedit.DirView"'s; here are the keys, menus
-- and status that drive them.

-- | The View menu's folder-view rows (pruned elsewhere).
folderViewActions :: [MenuAction]
folderViewActions =
  [ MAFolderLayout, MAFolderSortName, MAFolderSortDate, MAFolderSortSize, MAFolderSortType
  , MAFolderSortReverse, MAFolderDirsFirst ]

-- | The order a Sort by row picks.
folderSortOf :: MenuAction -> Maybe FolderSort
folderSortOf a = case a of
  MAFolderSortName -> Just FolderSortName
  MAFolderSortDate -> Just FolderSortDate
  MAFolderSortSize -> Just FolderSortSize
  MAFolderSortType -> Just FolderSortType
  _ -> Nothing

-- | A Sort by row's key hint: the direction of the order in use, nothing
-- on the others.
sortArrow :: DirView -> FolderSort -> Text
sortArrow dv k
  | dvSortBy dv /= k = ""
  | dvSortDesc dv = "\x2193"
  | otherwise = "\x2191"

-- | Change the active folder view's order (a menu row, Alt+S, a column
-- header) and say what it is now. The selection and the marks stay on
-- their entries; the selection stays on screen.
dirSortKey :: (DirView -> DirView) -> Editor -> (Editor, [Effect])
dirSortKey f ed = case edDirView ed of
  Nothing -> noEff ed { edStatus = "Not a folder view" }
  Just dv -> let dv' = f dv
             in noEff (dirScrollInto ed { edDirView = Just dv', edStatus = T.pack (dirSortStatus dv') })

-- | "Sorted by date modified, newest first (folders first)".
dirSortStatus :: DirView -> String
dirSortStatus dv =
  let dirWord = case (dvSortBy dv, dvSortDesc dv) of
        (FolderSortDate, d) -> if d then "newest first" else "oldest first"
        (FolderSortSize, d) -> if d then "largest first" else "smallest first"
        (_, d) -> if d then "Z to A" else "A to Z"
      extra | DV.dvSearching dv = " (search results keep their relevance order)"
            | dvDirsFirst dv = " (folders first)"
            | otherwise = ""
  in "Sorted by " ++ DV.sortName (dvSortBy dv) ++ ", " ++ dirWord ++ extra

-- | Switch the active folder view to the grid or the details list (Ctrl+1,
-- Ctrl+2, the menus), keeping the first entry that showed at the top and
-- the selection on screen.
dirSetLayout :: FolderLayout -> Editor -> (Editor, [Effect])
dirSetLayout l ed = case edDirView ed of
  Nothing -> noEff ed { edStatus = "Not a folder view" }
  Just dv
    | dvLayout dv == l -> noEff ed
    | otherwise ->
        let first = dvTop dv * DV.grCols (dirGrid ed dv)
            dv1 = DV.dvSetLayout l dv
            dv2 = dv1 { dvTop = first `div` max 1 (DV.grCols (dirGrid ed dv1)) }
        in noEff (dirScrollInto ed { edDirView = Just dv2
                                   , edStatus = if l == FolderDetails then "Details view (Ctrl+1 for the grid)"
                                                else "Grid view (Ctrl+2 for details)" })

-- | Do two @(row, col, width, height)@ cell rectangles overlap?
rectsOverlap :: (Int, Int, Int, Int) -> (Int, Int, Int, Int) -> Bool
rectsOverlap (r1, c1, w1, h1) (r2, c2, w2, h2) =
  w1 > 0 && h1 > 0 && w2 > 0 && h2 > 0
  && r1 < r2 + h2 && r2 < r1 + h1 && c1 < c2 + w2 && c2 < c1 + w1

-- | Cell rectangles @(row, col, width, height)@ of cell-mode menus currently
-- drawn over the screen (cell context menus and menu-bar dropdowns). The
-- folder view's own graphical context menu sits above tiles at z=1 (or paints
-- after sixel tiles) and does not occlude them.
dirOccluders :: Editor -> [(Int, Int, Int, Int)]
dirOccluders ed = menuOccluders ed ++ qlOcc
  where
    -- Quick Look's panel covers the grid (plan 0050, section 4a): the tiles
    -- under it go, like those under a cell menu, and come back on close
    qlOcc = case activeQuickLook ed of
      Just _ -> let g = quickLookGeom ed in [ (qgRow g, qgCol g, qgW g, qgH g) | qgW g > 0, qgH g > 0 ]
      Nothing -> []

-- | 'dirOccluders' without Quick Look's panel: the cell menus over the
-- screen, which Quick Look's own picture gives way to as well.
menuOccluders :: Editor -> [(Int, Int, Int, Int)]
menuOccluders ed = ctxOcc ++ dropOcc ++ candOcc
  where
    -- the path field's candidate list (cells, over the first tile row)
    candOcc = case edDirView ed of
      Just dv | Just pf <- dvPathField dv, not (null (pfCands pf)) -> clip (pathCandGeom ed dv pf)
      _ -> []
    (rows, cols) = edSize ed
    clip (y0, x0, w0, h0) =
      let r0 = max 0 y0; c0 = max 0 x0
          r1 = min rows (y0 + h0); c1 = min cols (x0 + w0)
      in [ (r0, c0, c1 - c0, r1 - r0) | r1 > r0 && c1 > c0 ]
    ctxOcc = case edCtxMenu ed of
      Just cm | not (dirPixelCtxMenu ed) ->
        let (y0, x0, h, innerW) = ctxMenuGeom ed cm
        in clip (y0, x0, innerW + 2, h)
      _ -> []
    dropOcc
      | edFocus ed == FMenu && msOpen (edMenu ed) =
          let (y0, x0, h, innerW) = dropdownGeom ed
          in clip (y0, x0, innerW + 2, h)
      | otherwise = []

-- | Does a folder-view tile with cell box @tileBox@ render with pixel
-- graphics this frame (rather than falling back to cell glyph + terminal
-- text)? Shared by "Cmedit.Render" and "Cmedit.DirOverlay" so a tile is never
-- both blank-for-pixels and unplaced.
-- | Cell rectangles @(row, col, width, height)@ of partial popups currently
-- drawn over the plain-text editor (context menu, menu-bar dropdown,
-- autocomplete popup). "Cmedit.TextOverlay" unplaces strips on rows
-- overlapping any of these while keeping their images resident in Kitty.
textOccluders :: Editor -> [(Int, Int, Int, Int)]
textOccluders ed = ctxOcc ++ dropOcc ++ compOcc
  where
    (rows, cols) = edSize ed
    clip (y0, x0, w0, h0) =
      let r0 = max 0 y0; c0 = max 0 x0
          r1 = min rows (y0 + h0); c1 = min cols (x0 + w0)
      in [ (r0, c0, c1 - c0, r1 - r0) | r1 > r0 && c1 > c0 ]
    ctxOcc = case edCtxMenu ed of
      Just cm ->
        let (y0, x0, h, innerW) = ctxMenuGeom ed cm
        in clip (y0, x0, innerW + 2, h)
      Nothing -> []
    dropOcc
      | edFocus ed == FMenu && msOpen (edMenu ed) =
          let (y0, x0, h, innerW) = dropdownGeom ed
          in clip (y0, x0, innerW + 2, h)
      | otherwise = []
    compOcc
      | edFocus ed == FEdit, Just cp <- edComplete ed =
          let (y, x, h, w) = completeGeom ed cp
          in clip (y, x, w, h)
      | otherwise = []

dirTilePixels :: Editor -> (Int, Int, Int, Int) -> Bool
dirTilePixels ed =
  let !active = dirOverlayActive ed
      !occ    = if active then dirOccluders ed else []
      -- a tile too narrow for its picture box (a sliver of an area) is cells
      fits = case edDirView ed of
        Just dv | active -> DV.iconFits (dirGrid ed dv)
        _ -> const True
  in \tileBox -> active && fits tileBox && not (any (rectsOverlap tileBox) occ)

-- | Sync the explorer panel to the folder view's focused tile (without taking
-- keyboard focus). Expands and selects purely when all ancestors under the
-- explorer root are already loaded; otherwise emits 'EffExplorerReveal' so
-- the driver loads the missing ancestors. Never triggers explorer-to-dir sync.
syncExplorerToDir :: Editor -> (Editor, [Effect])
syncExplorerToDir ed = case (edDirView ed, edExplorer ed) of
  (Just dv, Just br)
    | Just e <- DV.dvSelected dv
    , not (deParent e) ->
        let p = dePath e
            root = fnPath (brRoot br)
        in if not (Br.isUnderDir root p)
             then noEff ed
             else if fmap fnPath (Br.selectedNode br) == Just p
               then noEff ed
               else let ancs = Br.ancestorDirs root p
                        allLoaded = all (\d -> maybe False (isJust . fnChildren) (Br.nodeAt d br)) ancs
                    in if allLoaded
                         then let br1 = foldl' (flip Br.expandAt) br ancs
                                  br2 = Br.scrollInto (explorerTreeHeight ed) (Br.selectPath p br1)
                              in noEff ed { edExplorer = Just br2 }
                         else (ed, [EffExplorerReveal p])
  _ -> noEff ed

-- | Store updated explorer tree @br'@ and sync the active folder view if the
-- explorer's selected path moved from @br@.
syncDirIfMoved :: Browser -> Browser -> Editor -> (Editor, [Effect])
syncDirIfMoved br br' ed =
  let ed1 = ed { edExplorer = Just br' }
  in if fmap fnPath (Br.selectedNode br') /= fmap fnPath (Br.selectedNode br)
       then syncDirToExplorer ed1
       else noEff ed1

-- | Sync the active folder view (when visible) to the explorer's selected row,
-- without taking focus from the explorer or re-triggering explorer sync. An
-- entry in the folder already showing is selected directly; one in another
-- folder switches the view to its parent folder via 'EffDirViewList' with
-- @reveal = False@ and selects the entry once the listing lands.
syncDirToExplorer :: Editor -> (Editor, [Effect])
syncDirToExplorer ed = case (edDirView ed, explorerSelectedNode ed) of
  (Just dv, Just n)
    | not (fnParent n) ->
        let p = fnPath n
            parent = takeDirectory p
        in if dvPath dv == parent
             then if not (dvLoaded dv)
                    then noEff ed { edDirView = Just dv { dvKeep = Just p } }
                    else let dv0 = if DV.dvSearching dv then DV.dvSearchClose dv else dv
                             dv1 = DV.dvClearMarks (DV.dvSelectPath p dv0)
                         in noEff (dirScrollInto ed { edDirView = Just dv1 })
             else ( ed { edDirView = Just (DV.dvGo parent (Just p) dv) }
                  , [EffDirViewList parent False] )
  _ -> noEff ed

-- | An event that is not the user doing something to what has the focus:
-- a mouse release or motion (no button down: a plain move), the wheel, focus
-- in or out, a resize, a terminal's reply, bytes nobody understood. A
-- dialog's "the first key replaces the seeded value" stays armed through
-- these ('dlgPristine').
passiveEvent :: Key -> Bool
passiveEvent key = case key of
  KMouse me -> not (mePressed me) || (meDrag me && meButton me == MBNone)
               || meButton me `elem` [MBWheelUp, MBWheelDown, MBWheelLeft, MBWheelRight]
  KFocus _ -> True
  KResize -> True
  KReply _ -> True
  KUnknown _ -> True
  _ -> False

handleDirViewKey :: Key -> DirView -> Editor -> (Editor, [Effect])
handleDirViewKey key dv ed
  | Just (ie, _) <- activeInline ed, not (ieBusy ie) = inlineKey key ie dv ed
  -- one Esc does one thing: while a type-ahead shows, Esc only ends it
  | KEsc <- key, isJust (activeTypeAhead ed) = noEff ed { edTypeAhead = Nothing }
  | endsTypeAhead key, isJust (edTypeAhead ed) = handleDirViewKey key dv ed { edTypeAhead = Nothing }
  | Just (ql, _) <- activeQuickLook ed = quickLookKey key ql dv ed
  | Just pf <- dvPathField dv, not (isMouseKey key) = pathFieldKey key pf dv ed
  | Just ds <- dvSearch dv, dsFocus ds, not (isMouseKey key) = dirSearchKey key ds dv ed
  | otherwise = case key of
      KMouse me -> dirViewMouse me dv ed
      KArrow DUp m    | hasAlt m   -> dirUp dv ed
      -- Alt+Down: the list of this folder's subfolders (its breadcrumb's
      -- trailing separator); Left/Right there move along the path.
      KArrow DDown m  | hasAlt m   -> openCrumbDrop (length (dirCrumbs ed dv) - 1) ed
      KArrow DLeft m  | hasAlt m   -> handleEditKey key ed
      KArrow DRight m | hasAlt m   -> handleEditKey key ed
      KArrow DLeft m  | modShift m -> ext (-1)
      KArrow DRight m | modShift m -> ext 1
      KArrow DUp m    | modShift m -> ext (negate cols)
      KArrow DDown m  | modShift m -> ext cols
      KArrow DLeft _  -> mv (-1)
      KArrow DRight _ -> mv 1
      KArrow DUp _    -> mv (negate cols)
      KArrow DDown _  -> mv cols
      KPageUp m   | hasCtrl m  -> handleEditKey key ed
      KPageDown m | hasCtrl m  -> handleEditKey key ed
      KPageUp m   | modShift m -> ext (negate (cols * DV.grRows g))
      KPageDown m | modShift m -> ext (cols * DV.grRows g)
      KPageUp _       -> mv (negate (cols * DV.grRows g))
      KPageDown _     -> mv (cols * DV.grRows g)
      KHome m | modShift m -> extTo 0
      KEnd m  | modShift m -> extTo (DV.dvShownCount dv - 1)
      KHome _         -> selTo 0
      KEnd _          -> selTo (DV.dvShownCount dv - 1)
      KEnter          -> dirActivate dv ed
      KBackspace      -> dirUp dv ed
      -- while a type-ahead runs, a space (and . + = -) is part of the name;
      -- on its own, Space is Quick Look
      KChar c | c /= '/', isJust (activeTypeAhead ed) -> typeAheadKey c dv ed
      KChar '/'       -> dirSearchOpen dv ed
      KCtrlChar 'f'   -> dirSearchOpen dv ed
      KCtrlChar 'a'   -> put (DV.dvSelectAll dv)
      KChar '.'       -> put (DV.dvToggleHidden dv)
      KChar '+'       -> put (DV.dvZoomBy 1 dv)
      KChar '='       -> put (DV.dvZoomBy 1 dv)
      KChar '-'       -> put (DV.dvZoomBy (-1) dv)
      KFn 5 _         -> (ed, [EffDirViewList (dvPath dv) False])
      KFn 2 _         -> inlineRenameStart (fromDir ed)
      KDelete _       -> noEff (opsDeletePrompt (fromDir ed))
      KInsert _       -> inlineNewStart False (fromDir ed)
      KCtrlShiftChar 'n' -> inlineNewStart True (fromDir ed)
      KFn 10 m | modShift m -> noEff (dirCtxAtSel dv ed)
      -- Esc: marks first, then the search, then a running move or copy
      -- (not one already stopping), then a cut
      KEsc | not (Set.null (dvMarks dv)) -> noEff ed { edDirView = Just (DV.dvClearMarks dv), edStatus = "" }
           | isJust (dvSearch dv)        -> put (DV.dvSearchClose dv)
           | fileOpEscStops ed           -> fileOpCancel ed
           | Just ed' <- cancelCut ed    -> noEff ed'
           | otherwise                   -> noEff ed { edStatus = "" }
      KChar ' '       -> quickLookOpen dv ed
      KChar c         -> typeAheadKey c dv ed
      KCtrlChar c | c `elem` ("xcv" :: String) -> dirClipKey c dv ed
      -- the grid and the details list (plan 0050, section 4b)
      KCtrlChar '1'    -> dirSetLayout FolderGrid ed
      KCtrlChar '2'    -> dirSetLayout FolderDetails ed
      KCtrlChar _      -> handleEditKey key ed
      KCtrlShiftChar _ -> handleEditKey key ed
      KAltChar _       -> handleEditKey key ed
      KFn _ _          -> handleEditKey key ed
      KPaste t | Just r <- dirDropPaste t dv ed -> r
      _                -> noEff ed
  where
    g = dirGrid ed dv
    cols = DV.grCols g
    put dv' = noEff (dirScrollInto ed { edDirView = Just dv' })
    putSync dv' = syncExplorerToDir (dirScrollInto ed { edDirView = Just dv' })
    mv d = putSync (DV.dvClearMarks (DV.dvMove d dv))
    selTo i = putSync (DV.dvClearMarks (DV.dvSetSel i dv))
    ext d = putSync (DV.dvSelectRange (dvSel dv + d) dv)
    extTo i = putSync (DV.dvSelectRange i dv)

------------------------------------------------------------------------------
-- Quick Look (plan 0050, section 4a). The model and geometry are
-- "Cmedit.QuickLook"; the driver makes the preview ("Cmedit.Preview") from
-- 'quickLookWant' and folds it in with 'quickLookLanded'.

-- | Space (or the context menu): Quick Look at the selected tile.
quickLookOpen :: DirView -> Editor -> (Editor, [Effect])
quickLookOpen dv ed = case DV.dvSelected dv of
  Nothing -> noEff ed { edStatus = "Nothing to look at" }
  Just e ->
    let !gen = edQuickLookGen ed + 1
        !ql = QL.newQuickLook (edDocId ed) (dvPath dv) e gen
    in noEff ed { edQuickLook = Just ql, edQuickLookGen = gen, edStatus = "" }

quickLookClose :: Editor -> Editor
quickLookClose ed = ed { edQuickLook = Nothing }

-- | Keys while Quick Look shows. Space (unless a type-ahead is running,
-- which it continues) and Esc close it (it is the nearest
-- thing, so its Esc comes before marks, the search and stopping work);
-- the arrows, Home/End and type-ahead step the selection and the preview
-- follows ('quickLookStep'); PgUp/PgDn turn a PDF's pages; Enter opens the
-- file (closing the preview). Any other key closes it and does what it
-- does in the grid: so Alt+S / Alt+Shift+S (sort) and Ctrl+1 / Ctrl+2 (the
-- layout, plan 0050 section 4b) close it and act, the same rule as F5,
-- Ctrl+A or Delete. (The View menu's and the empty area's entries act
-- under an open panel, as a menu over it leaves it be; the preview keeps
-- its file, which a re-sort keeps selected.) A key that opens the menu bar
-- (F10, an Alt+letter menu key) keeps the panel under the menu, as a click
-- on the bar does. Over the details list the arrows step one row, one entry.
quickLookKey :: Key -> QuickLook -> DirView -> Editor -> (Editor, [Effect])
quickLookKey key ql dv ed = case key of
  KMouse me -> quickLookMouse me ql dv ed
  KEsc -> noEff (quickLookClose ed)
  -- (a space in the middle of a type-ahead is part of the name, as in the
  -- grid: plan 0050, sections 4a and 5 together)
  KChar ' ' | isJust (activeTypeAhead ed) -> step
            | otherwise -> noEff (quickLookClose ed)
  KEnter -> dirActivate dv (quickLookClose ed)
  KArrow _ m | not (hasAlt m), not (modShift m), not (hasCtrl m) -> step
  KHome m | noMod m -> step
  KEnd m | noMod m -> step
  KPageDown m | noMod m -> page 1
  KPageUp m | noMod m -> page (-1)
  KChar c | c /= ' ' -> step
  KReply _ -> noEff ed
  _ -> keepForMenu (handleDirViewKey key dv (quickLookClose ed))
  where
    -- F10 (or an Alt+letter menu key) opens the menu bar over the panel,
    -- which stays, as a click on the bar does; everything else closed it.
    keepForMenu r@(e1, effs)
      | edFocus e1 == FMenu, edFocus ed /= FMenu = (e1 { edQuickLook = Just ql }, effs)
      | otherwise = r
    noMod m = not (hasAlt m) && not (modShift m) && not (hasCtrl m)
    -- the grid's own handling moves the selection; Quick Look follows it
    step = handleDirViewKey key dv (quickLookClose ed) `withQL` ql
    page d = case QL.qlTurnPage d ql of
      Just ql' -> noEff ed { edQuickLook = Just ql' }
      Nothing -> noEff ed
    withQL (e, effs) q = (e { edQuickLook = Just q }, effs)

-- | The mouse while Quick Look shows: the wheel steps, a press outside the
-- panel (or on its close button) closes it, a double click in it opens
-- the file. Nothing else reaches the grid under it.
quickLookMouse :: MouseEvent -> QuickLook -> DirView -> Editor -> (Editor, [Effect])
quickLookMouse me ql dv ed
  | meButton me == MBWheelUp = stepBy (-1)
  | meButton me == MBWheelDown = stepBy 1
  | not (mePressed me) || meDrag me = noEff ed
  | not inPanel = noEff (quickLookClose ed)
  | meButton me == MBLeft, meRow me == qgRow g, meCol me >= QL.qlCloseCol g, meCol me < QL.qlCloseCol g + 3 =
      noEff (quickLookClose ed)
  | meButton me == MBLeft, meClicks me >= 2 = dirActivate dv (quickLookClose ed)
  | meButton me == MBRight = noEff (quickLookClose ed)
  | otherwise = noEff ed
  where
    g = quickLookGeom ed
    inPanel = meRow me >= qgRow g && meRow me < qgRow g + qgH g
              && meCol me >= qgCol g && meCol me < qgCol g + qgW g
    stepBy d =
      let dv' = DV.dvClearMarks (DV.dvMove d dv)
          (e1, effs) = syncExplorerToDir (dirScrollInto ed { edDirView = Just dv' })
      in (e1 { edQuickLook = Just ql }, effs)

-- | Driver callback: the preview for request @w@ was made.
quickLookLanded :: QLResult -> Editor -> Editor
quickLookLanded r ed = case edQuickLook ed of
  Just ql -> let !ql' = QL.qlLanded (quickLookWant ed) r ql in ed { edQuickLook = Just ql' }
  Nothing -> ed

-- | Quick Look's picture is drawn in pixels this frame: pixels are up and
-- no cell menu covers it. Shared by "Cmedit.Render" (which leaves its cells
-- blank) and "Cmedit.DirOverlay" (which places it).
quickLookPixels :: Editor -> Maybe ((Int, Int, Int, Int), (Int, Int), QLWant)
quickLookPixels ed = do
  guard (dirOverlayActive ed)
  p@(rect, _, _) <- quickLookPicture ed
  guard (not (any (rectsOverlap rect) (menuOccluders ed)))
  pure p

------------------------------------------------------------------------------
-- Naming in place (plan 0050, section 5). The field model and the name rules
-- are "Cmedit.InlineEdit"; the driver renames or creates on commit
-- ('EffInlineCommit') and answers with 'inlineCommitted' or 'inlineRefused'.

-- | What the status line says while a name is edited.
inlineHelp :: Bool -> Text
inlineHelp isNew =
  if isNew then "Type a name \x00b7 Enter creates it \x00b7 Esc cancels (nothing is created)"
  else "Type a new name \x00b7 Enter renames \x00b7 Esc cancels"

-- What starting an edit closes first: Quick Look, the path field, a
-- type-ahead, a stale edit of another view.
closeForInline :: Editor -> Editor
closeForInline ed =
  let ed1 = closePathField (quickLookClose ed) { edTypeAhead = Nothing }
  in case edInline ed1 of
       Just ie | not (ieBusy ie) -> dropPhantoms Nothing ed1 { edInline = Nothing }
       _ -> ed1

-- | F2 or Rename…: the selected tile's name becomes a field in its label, a
-- file's stem selected. A search hit (it lies in another folder) keeps the
-- dialog; several marked tiles cannot be renamed at once.
inlineRenameStart :: Editor -> (Editor, [Effect])
inlineRenameStart ed0 = case edDirView ed of
  Nothing -> noEff ed
  Just dv
    | DV.dvMarkCount dv > 1 -> noEff ed { edStatus = "Select a single item to rename" }
    | DV.dvSearching dv -> noEff (opsRenamePrompt (fromDir ed))
    | Just e <- DV.dvSelected dv, not (deParent e), not (DV.dvIsPhantom e dv) ->
        let !ie = IE.newRenameEdit (edDocId ed) (dvPath dv) (dePath e) (deIsDir e)
        in noEff (dirScrollInto ed { edInline = Just ie, edStatus = inlineHelp False, edFocus = FEdit })
    | otherwise -> noEff ed { edStatus = "Nothing selected to rename" }
  where ed = closeForInline ed0

-- | New File (Ins) or New Folder (Ctrl+Shift+N): a placeholder tile where
-- the item will land, its suggested name selected in a field. Nothing is
-- created until the name is committed, so Esc leaves nothing behind.
inlineNewStart :: Bool -> Editor -> (Editor, [Effect])
inlineNewStart isDir ed0 = case edDirView ed of
  Nothing -> noEff ed
  Just dv0
    | not (dvLoaded dv0) -> noEff ed { edStatus = "The folder is still being read" }
    | otherwise ->
        let dv = DV.dvClearMarks (if isJust (dvSearch dv0) then DV.dvSearchClose dv0 else dv0)
            names = [ T.unpack (deName e) | e <- toList (dvEntries dv) ]
            name = IE.defaultNewName isDir names
            restore = case DV.dvSelected dv of
              Just e | not (deParent e) -> Just (dePath e)
              _ -> Nothing
            !dv' = DV.dvAddPhantom name isDir dv
            !ie = IE.newCreateEdit (edDocId ed) (dvPath dv) (dvPath dv </> name) isDir restore
        in noEff (dirScrollInto ed { edDirView = Just dv', edInline = Just ie
                                   , edStatus = inlineHelp True, edFocus = FEdit })
  where ed = closeForInline ed0

modInline :: (InlineEdit -> InlineEdit) -> Editor -> Editor
modInline f ed = case edInline ed of
  Just ie -> let !ie' = f ie in ed { edInline = Just ie' }
  Nothing -> ed

-- | Take every placeholder tile away (the active view's and the zipper's),
-- the selection going back to @restore@ where it was on the placeholder.
dropPhantoms :: Maybe FilePath -> Editor -> Editor
dropPhantoms restore ed =
  let dropDv dv = if isJust (dvPhantom dv) then DV.dvDropPhantom restore dv else dv
      dropDoc d = case docDirView d of
        Just dv | isJust (dvPhantom dv) -> d { docDirView = Just (dropDv dv) }
        _ -> d
  in ed { edDirView = fmap dropDv (edDirView ed)
        , edBefore = map dropDoc (edBefore ed), edAfter = map dropDoc (edAfter ed) }

-- | Esc: the edit ends and nothing changes (a new item was never created).
inlineCancel :: Editor -> Editor
inlineCancel ed = case edInline ed of
  Nothing -> ed
  Just ie -> dirScrollInto (dropPhantoms (ieRestore ie) ed { edInline = Nothing, edStatus = "" })

-- | Enter (or a click elsewhere): commit the name. A name the rules refuse
-- keeps the field open and says why; the same name again just ends the
-- edit; otherwise the driver renames or creates ('EffInlineCommit').
-- @leaving@: the keys went elsewhere, so a refused name ends the edit
-- (with the reason in the status line) rather than keeping it.
inlineCommitWith :: Bool -> Editor -> (Editor, [Effect])
inlineCommitWith leaving ed = case edInline ed of
  Nothing -> noEff ed
  Just ie | ieBusy ie -> noEff ed
  Just ie | not (IE.ieIsNew ie), IE.ieUnchanged ie -> noEff ed { edInline = Nothing, edStatus = "" }
  Just ie -> case IE.validateName (IE.ieText ie) of
    Left why
      | leaving -> noEff (inlineCancel ed) { edStatus = (if IE.ieIsNew ie then "Nothing created: " else "Not renamed: ") <> why }
      | otherwise -> noEff (modInline (\i -> i { ieNote = why }) ed) { edStatus = why }
    Right name -> case ieTarget ie of
      IE.IERename old
        | IE.ieUnchanged ie -> noEff ed { edInline = Nothing, edStatus = "" }
        | otherwise ->
            let !new = takeDirectory old </> name
            in (modInline (\i -> i { ieBusy = True, ieNote = "" }) ed, [EffInlineCommit (ICRename old new)])
      IE.IENew ->
        let !path = ieDir ie </> name
        in (modInline (\i -> i { ieBusy = True, ieNote = "" }) ed, [EffInlineCommit (ICCreate path (ieIsDir ie))])

inlineCommit :: Editor -> (Editor, [Effect])
inlineCommit = inlineCommitWith False

-- | Driver callback: the rename or creation was done. The edit ends and the
-- placeholder goes (the driver re-lists and selects the result).
inlineCommitted :: Editor -> Editor
inlineCommitted ed = dropPhantoms Nothing ed { edInline = Nothing }

-- | Driver callback: the rename or creation failed (a name taken, no
-- permission, a name the file system refuses). The field stays open with
-- the reason when it is still the one being typed in; an edit the keys
-- have left ends, and the status says why.
inlineRefused :: Text -> Editor -> Editor
inlineRefused why ed = case edInline ed of
  Nothing -> ed { edStatus = why }
  Just ie
    | Just _ <- activeInline ed, edFocus ed == FEdit, isNothing (edCtxMenu ed), isNothing (edDialog ed) ->
        (modInline (\i -> i { ieBusy = False, ieNote = why }) ed) { edStatus = why }
    | otherwise ->
        (inlineCancel ed) { edStatus = (if IE.ieIsNew ie then "Could not create it: " else "Could not rename it: ") <> why }

-- | The edit ends because what it named went away (renamed or deleted by
-- something else, the folder gone): nothing is renamed, the status says so.
inlineGone :: Text -> Editor -> Editor
inlineGone why ed = case edInline ed of
  Nothing -> ed { edStatus = why }
  Just _ -> (inlineCancel ed) { edStatus = why }

-- | Keys while a name is edited: typing replaces the selection; the arrows,
-- Home/End and Ctrl+Left/Right move (Shift extends); Backspace, Delete,
-- Ctrl+W/Ctrl+H, Ctrl+U and Ctrl+K edit; Ctrl+A or F2 selects all; Ctrl+Z
-- puts the name back as it was; Ctrl+C/X/V are the field's text, never
-- files. Only Enter or Tab (or a click elsewhere in the folder view)
-- commits, and Esc cancels. F10 opens the menu bar with the edit kept (its
-- Edit menu works on the field). Every other key does nothing while a name
-- is being typed: a stray chord never renames a file to half a name.
inlineKey :: Key -> InlineEdit -> DirView -> Editor -> (Editor, [Effect])
inlineKey key ie dv ed = case key of
  KMouse me -> inlineMouse me ie dv ed
  KEsc -> noEff (inlineCancel ed)
  KEnter -> inlineCommit ed
  KModEnter -> inlineCommit ed
  KTab -> inlineCommit ed
  KBackTab -> inlineCommit ed
  KChar c -> edit (IE.ieInsertText (T.singleton c))
  KPaste t -> edit (IE.ieInsertText (IE.cleanPaste t))
  KBackspace -> edit IE.ieBackspace
  KDelete _ -> edit IE.ieDelete
  KCtrlChar 'h' -> edit IE.ieDeleteWordLeft
  KCtrlChar 'w' -> edit IE.ieDeleteWordLeft
  KCtrlChar 'u' -> edit IE.ieKillToStart
  KCtrlChar 'k' -> edit IE.ieKillToEnd
  KCtrlChar 'a' -> edit IE.ieSelectAll
  KCtrlChar 'z' -> noEff (modInline IE.ieRestoreOriginal ed) { edStatus = inlineHelp (IE.ieIsNew ie) }
  KCtrlChar 'v' -> (ed, [EffPaste])
  KCtrlChar 'c' -> (ed, [EffCopy copied])
  KCtrlChar 'x' -> (edit' (IE.ieCutSelection . selAllIfNone), [EffCopy copied])
  KArrow DLeft m | not (hasAlt m) -> edit ((if hasCtrl m then IE.ieWordLeft else IE.ieMoveLeft) (modShift m))
  KArrow DRight m | not (hasAlt m) -> edit ((if hasCtrl m then IE.ieWordRight else IE.ieMoveRight) (modShift m))
  KArrow DUp m | not (hasAlt m) -> edit (IE.ieMoveHome (modShift m))
  KArrow DDown m | not (hasAlt m) -> edit (IE.ieMoveEnd (modShift m))
  KHome m -> edit (IE.ieMoveHome (modShift m))
  KEnd m -> edit (IE.ieMoveEnd (modShift m))
  KFn 2 _ -> edit IE.ieSelectAll
  -- the menu bar: the edit waits ('inlineStep'), and Edit > Cut, Copy,
  -- Paste and Select All act on the field ('dirFindCopy')
  KFn 10 m | not (modShift m) -> handleEditKey key ed
  _ -> noEff ed
  where
    f = ieField ie
    copied = let t = IE.ieSelectedText f in if T.null t then IE.iefText f else t
    selAllIfNone x = if IE.ieHasSelection x then x else IE.ieSelectAll x
    edit' g = modInline (\i -> i { ieField = g (ieField i), ieNote = "" }) ed { edStatus = inlineHelp (IE.ieIsNew ie) }
    edit g = noEff (edit' g)

-- | The mouse while a name is edited: a click in the field places the
-- caret (a double click selects the whole name); a press anywhere else
-- commits the name, as Finder and Explorer do, and then does what it does
-- (unless the name was refused: the field stays and says why); the wheel
-- scrolls the grid, the field riding on its tile.
inlineMouse :: MouseEvent -> InlineEdit -> DirView -> Editor -> (Editor, [Effect])
inlineMouse me ie dv ed
  | meButton me `elem` [MBWheelUp, MBWheelDown] = dirViewMouse me dv ed
  | not (mePressed me) || meDrag me = noEff ed
  | Just (fr, fc, fw) <- inlineFieldRect ed, meRow me == fr, meCol me >= fc, meCol me < fc + fw, meButton me == MBLeft =
      if meClicks me >= 2 then noEff (modInline (\i -> i { ieField = IE.ieSelectAll (ieField i) }) ed)
      else let f = ieField ie
               s = T.unpack (IE.iefText f)
               (off, _) = inputWindow fw (IE.iefCur f) s
               k = off + displayToColS (meCol me - fc) (drop off s)
           in noEff (modInline (\i -> i { ieField = IE.ieSetCaret k (ieField i) }) ed)
  | otherwise =
      let (ed1, effs1) = inlineCommit ed
      in case edInline ed1 of
           Just i | not (ieBusy i) -> (ed1, effs1)
           _ -> let (ed2, effs2) = handleDirViewKey (KMouse me) (fromMaybe dv (edDirView ed1)) ed1
                in (ed2, effs1 ++ effs2)
  where
    -- the character under cell @x@ of a string's cells
    displayToColS x str = go 0 0 str
      where
        go !i !w (c : cs) | w + strCells [c] > x = i
                          | otherwise = go (i + 1) (w + strCells [c]) cs
        go i _ [] = i

-- | After every key. Nothing ever commits a name but Enter, Tab or a click
-- in the folder view. While the keys are elsewhere with the same folder
-- still in front (a menu, a dialog, the explorer, the terminal panel), the
-- edit waits and takes the keys again when the grid has them back. When
-- another document or another folder comes to the front, the edit is
-- cancelled (nothing renamed or created) and the status says so. A
-- placeholder with no edit behind it goes.
inlineStep :: Editor -> (Editor, [Effect])
inlineStep ed = case edInline ed of
  Nothing -> case edDirView ed of
    Just dv | isJust (dvPhantom dv) -> noEff (dropPhantoms Nothing ed)
    _ -> noEff ed
  Just ie
    | ieBusy ie -> noEff ed
    | Just _ <- activeInline ed -> noEff ed
    | otherwise ->
        noEff (inlineCancel ed) { edStatus = if IE.ieIsNew ie then "Nothing was created: the folder view moved on"
                                             else "Not renamed: the folder view moved on" }

------------------------------------------------------------------------------
-- Type-ahead (plan 0050, section 5): letters typed in quick succession go to
-- the first name starting with them; the counts line shows what was typed
-- until 'typeAheadUs' passes without a key (the driver's kept timer calls
-- 'typeAheadExpire').

typeAheadKey :: Char -> DirView -> Editor -> (Editor, [Effect])
typeAheadKey c dv ed =
  let prev = maybe "" taText (activeTypeAhead ed)
      typed = T.takeEnd 64 (T.snoc prev c)
      !gen = edTypeAheadGen ed + 1
      dv0 = DV.dvClearMarks dv
      (dv', ok) = case DV.dvTypeAheadText typed dv0 of
        Just d -> (d, True)
        Nothing -> (dv0, False)
      !ta = TypeAhead (edDocId ed) (T.copy typed) ok
  in syncExplorerToDir (dirScrollInto ed { edDirView = Just dv', edTypeAhead = Just ta, edTypeAheadGen = gen })

-- | The driver's timer for type-ahead generation @gen@ fired: the typed
-- text is forgotten (and leaves the counts line) unless a newer key came.
typeAheadExpire :: Int -> Editor -> Editor
typeAheadExpire gen ed
  | gen == edTypeAheadGen ed, isJust (edTypeAhead ed) = ed { edTypeAhead = Nothing }
  | otherwise = ed

-- | Does this key end a type-ahead (anything but a letter, a reply or
-- pointer motion)?
endsTypeAhead :: Key -> Bool
endsTypeAhead k = case k of
  KChar _ -> False
  KReply _ -> False
  KFocus _ -> False
  KResize -> False
  KUnknown _ -> False
  KMouse me -> mePressed me && not (meDrag me)
  _ -> True

------------------------------------------------------------------------------
-- Git status badges (plan 0050, section 5): the driver runs @git status@
-- for the folder in front ("Cmedit.GitStatus") and folds the answer in.

-- | A status for @path@ landed: every folder view showing it takes it.
gitLanded :: FilePath -> GitResult -> Editor -> Editor
gitLanded path res ed =
  let gm = case res of
        GitOk m -> Just m
        _ -> Nothing
      upd dv = DV.dvSetGit path gm dv
      updDoc d = d { docDirView = fmap upd (docDirView d) }
  in ed { edDirView = fmap upd (edDirView ed)
        , edBefore = map updDoc (edBefore ed), edAfter = map updDoc (edAfter ed) }

-- | Forget every view's badges (the setting was turned off).
clearGitMarks :: Editor -> Editor
clearGitMarks ed =
  let upd dv = if isJust (dvGit dv) then dv { dvGit = Nothing, dvSeq = dvSeq dv + 1 } else dv
      updDoc d = d { docDirView = fmap upd (docDirView d) }
  in ed { edDirView = fmap upd (edDirView ed)
        , edBefore = map updDoc (edBefore ed), edAfter = map updDoc (edAfter ed) }

-- | The folder whose git status the driver should have: the folder view in
-- front, once listed, while the setting is on. A search filtering the tiles
-- does not change the folder, so the badges (keyed by name) stay valid.
gitWant :: Editor -> Maybe FilePath
gitWant ed = do
  guard (cfgFolderGit (edConfig ed))
  dv <- edDirView ed
  guard (dvLoaded dv)
  pure (dvPath dv)

-- | The folder view's function keys, for its fields too: F5 refreshes, F2
-- renames the selected tile, Shift+F10 is its context menu.
dirFnKey :: Key -> (DirView, Editor) -> Maybe (Editor, [Effect])
dirFnKey key (dv, ed) = case key of
  KFn 5 _ -> Just (ed, [EffDirViewList (dvPath dv) False])
  KFn 2 _ -> Just (inlineRenameStart (fromDir ed))
  KFn 10 m | modShift m -> Just (noEff (dirCtxAtSel dv ed))
  _ -> Nothing

-- | Back or Forward, then the explorer shows the tile selected (when the
-- folder view was restored in place; a re-listing reveals it itself).
navSync :: (Editor, [Effect]) -> (Editor, [Effect])
navSync (e, effs) = case edDirView e of
  Just dv | dvLoaded dv, not (any (\case EffDirViewList {} -> True; _ -> False) effs) ->
    let (e1, effs1) = syncExplorerToDir e in (e1, effs ++ effs1)
  _ -> (e, effs)

isMouseKey :: Key -> Bool
isMouseKey (KMouse _) = True
isMouseKey _ = False

-- The editor with the file-management prompts and context menu acting on the
-- folder view's selection.
fromDir :: Editor -> Editor
fromDir ed = ed { edOpsFromDir = True }

-- | Open the selected tile(s): with multiple tiles marked, opens every marked
-- file (folders are skipped); otherwise a folder (or the parent tile) moves
-- the view there and a file opens as a document of its own (the folder view
-- stays open behind it).
dirActivate :: DirView -> Editor -> (Editor, [Effect])
dirActivate dv ed
  | marked <- DV.dvMarkedEntries dv, length marked > 1 =
      case [ dePath e | e <- marked, not (deIsDir e) ] of
        [] -> noEff ed { edStatus = "Select a single folder to open it" }
        files@(f0 : _)
          | length files > DV.maxDirMultiOpen ->
              noEff ed { edStatus = T.pack ("Too many files selected (" ++ show (length files)
                                            ++ "; limit is " ++ show DV.maxDirMultiOpen ++ ")") }
          | otherwise ->
              ( pushNavIfFar (Just f0) origin ed { edStatus = "" }, [EffOpenMany files] )
  | otherwise = case DV.dvSelected dv of
      Nothing -> noEff ed
      Just e
        | deParent e -> dirViewGo (dePath e) (Just (dvPath dv)) ed
        | deIsDir e  -> dirViewGo (dePath e) Nothing ed
        | otherwise  -> ( pushNavIfFar (Just (dePath e)) origin ed { edStatus = "" }, [EffOpen (dePath e)] )

-- | Backspace / Alt+Up: the parent folder, with the folder we left selected.
dirUp :: DirView -> Editor -> (Editor, [Effect])
dirUp dv ed =
  let up = takeDirectory (dvPath dv)
  in if up == dvPath dv then noEff ed { edStatus = "Already at the top of the filesystem" }
     else dirViewGo up (Just (dvPath dv)) ed

-- | Ctrl+C: the marked tiles' paths (newline-separated) or the selected tile's
-- path to the clipboard.
dirCopyPath :: DirView -> Editor -> (Editor, [Effect])
dirCopyPath dv ed = case DV.dvMarkedEntries dv of
  es@(_ : _ : _) -> (ed, [EffCopy (T.intercalate "\n" [ T.pack (dePath e) | e <- es ])])
  [e]            -> (ed, [EffCopy (T.pack (dePath e))])
  []             -> case DV.dvSelected dv of
    Just e | not (deParent e) -> (ed, [EffCopy (T.pack (dePath e))])
    _ -> (ed, [EffCopy (T.pack (dvPath dv))])

-- | Focus the search field (opening it, and starting the walk behind it,
-- if needed). The walk is the Ctrl+P picker's, rooted at the folder; its
-- generation is the picker's counter, so whichever was asked for last owns
-- the walk ('quickFilesFound' routes the results by generation).
dirSearchOpen :: DirView -> Editor -> (Editor, [Effect])
dirSearchOpen dv ed = case dvSearch dv of
  Just ds ->
    let !ds' = ds { dsFocus = True }
        dv' = DV.dvClearMarks dv { dvSearch = Just ds' }
    in noEff ed { edDirView = Just dv', edStatus = "" }
  Nothing ->
    let gen = edQuickGen ed + 1
    in ( ed { edQuickGen = gen, edDirView = Just (DV.dvSearchStart gen dv), edStatus = "" }
       , [EffQuickOpen gen (dvPath dv)] )

-- | Keys while the path field shows (plan 0050, section 3). Typing edits
-- it; Tab completes (a second Tab lists the matches, more Tabs or the
-- arrows pick one); Enter goes where it leads; Esc closes the list, then
-- the field. The arrows move the caret unless the list shows.
pathFieldKey :: Key -> PathField -> DirView -> Editor -> (Editor, [Effect])
pathFieldKey key pf _dv ed = case key of
  KEsc | listing -> put DN.pfCloseCands
       | otherwise -> noEff (closePathField ed)
  KEnter -> pathFieldSubmit ed
  KTab -> pathFieldTab 1 ed
  KBackTab -> pathFieldTab (-1) ed
  KArrow DDown _ | listing -> pathFieldTab 1 ed
                 | otherwise -> pathFieldTab 1 ed { edDirView = fmap ambig (edDirView ed) }
  KArrow DUp _ | listing -> pathFieldTab (-1) ed
  KPageDown _ | listing -> pathFieldTab DN.pathCandRows ed
  KPageUp _ | listing -> pathFieldTab (negate DN.pathCandRows) ed
  KArrow DLeft _  -> edit S.fieldLeft
  KArrow DRight _ -> edit S.fieldRight
  KHome _         -> edit S.fieldHome
  KEnd _          -> edit S.fieldEnd
  KBackspace      -> edit S.fieldBackspace
  KCtrlChar 'h'   -> edit S.fieldDeleteWordLeft
  KCtrlChar 'w'   -> edit S.fieldDeleteWordLeft
  KCtrlChar 'u'   -> edit (const (S.mkField ""))
  KDelete _       -> edit S.fieldDelete
  KChar c         -> edit (S.fieldInsert c)
  KPaste t        -> edit (\f -> foldl (flip S.fieldInsert) f (filter (\c -> c /= '\n' && c /= '\r') (T.unpack t)))
  -- Ctrl+L again selects nothing new: the field is already there.
  KCtrlChar 'l'    -> noEff ed
  KCtrlChar 'g'    -> noEff ed
  -- The clipboard keys are the field's text, never the folder's files.
  KCtrlChar 'v'    -> (ed, [EffPaste])
  KCtrlChar 'c'    -> (ed, [EffCopy (T.pack (DN.pfText pf))])
  KCtrlChar 'x'    -> (modPathField (DN.pfEdit (const (S.mkField ""))) ed, [EffCopy (T.pack (DN.pfText pf))])
  KCtrlChar 'a'    -> noEff ed
  KCtrlChar _      -> handleEditKey key (closePathField ed)
  KCtrlShiftChar _ -> handleEditKey key (closePathField ed)
  KAltChar _       -> handleEditKey key (closePathField ed)
  -- F5, F2, Shift+F10 keep their folder-view meanings
  KFn _ _          -> let ed1 = closePathField ed
                      in fromMaybe (handleEditKey key ed1) (dirFnKey key =<< fmap (\d -> (d, ed1)) (edDirView ed1))
  _ -> noEff ed
  where
    listing = not (null (pfCands pf))
    put f = noEff (modPathField f ed)
    edit f = put (DN.pfEdit f)
    -- (Down with no list: list the matches at once, as a second Tab would)
    ambig d = d { dvPathField = fmap (\p -> p { pfAmbig = True }) (dvPathField d) }

-- | Keys while the search field has them. Typing re-ranks the hits; the
-- arrows and Enter act on the hits, the way the Ctrl+P picker's do.
dirSearchKey :: Key -> DirSearch -> DirView -> Editor -> (Editor, [Effect])
dirSearchKey key ds dv ed = case key of
  KEsc
    | T.null (DV.dvQuery dv) -> put (DV.dvSearchClose dv)
    | otherwise -> put (DV.dvSearchClose dv)
  KCtrlChar 'f'   -> put (DV.dvSearchClose dv)
  KEnter
    | DV.dvSearching dv -> dirActivate dv ed
    | otherwise -> noEff ed
  KTab            -> toGrid 0
  KArrow DDown _  -> toGrid (if DV.dvSearching dv then 0 else 0)
  KPageDown _     -> toGrid 0
  KArrow DLeft _  -> edit S.fieldLeft
  KArrow DRight _ -> edit S.fieldRight
  KHome _         -> edit S.fieldHome
  KEnd _          -> edit S.fieldEnd
  KBackspace      -> edit S.fieldBackspace
  KCtrlChar 'h'   -> edit S.fieldDeleteWordLeft
  KDelete _       -> edit S.fieldDelete
  KChar c         -> edit (S.fieldInsert c)
  KPaste s        -> edit (\f -> foldl (flip S.fieldInsert) f (filter (\c -> c /= '\n' && c /= '\r') (T.unpack s)))
  -- The clipboard keys are the query's text, never the folder's files.
  KCtrlChar 'v'   -> (ed, [EffPaste])
  KCtrlChar 'c'   -> (ed, [EffCopy (DV.dvQuery dv)])
  KCtrlChar 'x'   -> (dirScrollInto ed { edDirView = Just (DV.dvSearchEdit (const (S.mkField "")) dv) }, [EffCopy (DV.dvQuery dv)])
  KCtrlChar 'a'   -> noEff ed
  KCtrlChar '1'   -> dirSetLayout FolderGrid ed
  KCtrlChar '2'   -> dirSetLayout FolderDetails ed
  KCtrlChar _      -> handleEditKey key ed
  KCtrlShiftChar _ -> handleEditKey key ed
  KAltChar _       -> handleEditKey key ed
  -- F5, F2, Shift+F10 keep their folder-view meanings
  KFn _ _          -> fromMaybe (handleEditKey key ed) (dirFnKey key (dv, ed))
  _ -> noEff ed
  where
    put dv' = noEff (dirScrollInto ed { edDirView = Just dv' })
    edit f = put (DV.dvSearchEdit f dv)
    -- Down/Tab hand the keys to the hits (the field stays, with its query).
    toGrid _ = syncExplorerToDir (dirScrollInto ed { edDirView = Just dv { dvSearch = Just ds { dsFocus = False } } })

-- | The mouse over the folder view's text area.
dirViewMouse :: MouseEvent -> DirView -> Editor -> (Editor, [Effect])
dirViewMouse me dv ed
  | Just pf <- dvPathField dv, not (null (pfCands pf))
  , meButton me `elem` [MBWheelUp, MBWheelDown] =
      let n = length (pfCands pf)
          vis = min n DN.pathCandRows
          d = if meButton me == MBWheelUp then -3 else 3
          top = max 0 (min (n - vis) (pfCandTop pf + d))
      in noEff (modPathField (\p -> p { pfCandTop = top }) ed)
  | meButton me == MBWheelUp, modCtrl (meMods me)   = put (DV.dvZoomBy 1 dv)
  | meButton me == MBWheelDown, modCtrl (meMods me) = put (DV.dvZoomBy (-1) dv)
  | meButton me == MBWheelUp   = noEff ed { edDirView = Just (DV.dvScrollBy g (-1) dv) }
  | meButton me == MBWheelDown = noEff ed { edDirView = Just (DV.dvScrollBy g 1 dv) }
  | not (mePressed me) || meDrag me = noEff ed
  -- The path field's candidate list (plan 0050, section 3): a click puts
  -- the candidate in the field, a double click goes there.
  | Just pf <- dvPathField dv, not (null (pfCands pf)), Just k <- candAt pf =
      if meButton me == MBLeft
        then let ed1 = modPathField (DN.pfSetCand k) ed
             in if meClicks me >= 2 then pathFieldSubmit ed1
                else noEff (modPathField (\p -> DN.pfCloseCands p { pfAmbig = False }) ed1)
        else noEff ed
  -- The header bar: Back and Forward, the breadcrumbs and their
  -- separators (each a list of subfolders), the path field in their place
  -- while it shows, the search field, the zoom buttons.
  | meRow me == loTextTop lo, meButton me == MBLeft =
      case DV.headerHit hd (if isJust (dvPathField dv) then [] else crumbs) (meCol me) of
        HitBack -> runAction MANavBack ed
        HitForward -> runAction MANavFwd ed
        HitSearch -> let ed1 = closePathField ed
                     in dirSearchOpen (fromMaybe dv (edDirView ed1)) ed1
        HitZoomOut -> put (DV.dvZoomBy (-1) dv)
        HitZoomIn -> put (DV.dvZoomBy 1 dv)
        HitCrumb k | c <- crumbs !! k, crPath c /= dvPath dv ->
          dirViewGo (crPath c) (childOnPath (crPath c)) ed
        HitSep k -> openCrumbDrop k ed
        HitCrumbBar | isNothing (dvPathField dv) -> noEff (openPathField ed)
                    | otherwise -> noEff ed
        _ -> noEff (unsearch ed)
  -- A press anywhere else closes the path field (and does what it does).
  | Just _ <- dvPathField dv, meButton me `elem` [MBLeft, MBRight] =
      dirViewMouse me (dv { dvPathField = Nothing }) (closePathField ed)
  -- The details list's column headers sort (plan 0050, section 4b): another
  -- column in its natural direction, the same one reversed.
  | DV.grDetails g, meRow me == DV.detailsHeaderRow g, meButton me == MBLeft =
      case DV.detailColAt (DV.detailColsFor dv g) (meCol me) >>= DV.colSort of
        Just k | DV.dvSearching dv -> noEff (unsearch ed) { edStatus = "Search results keep their relevance order" }
               | otherwise -> dirSortKey (DV.dvSortBy' k) (unsearch ed)
        Nothing -> noEff (unsearch ed)
  | meRow me < DV.grTop g = noEff (unsearch ed)
  | Just i <- DV.tileAt g (dvTop dv) (DV.dvShownCount dv) (meRow me, meCol me) =
      let dv0 = unfocus dv
          entry = Seq.lookup i (DV.dvShown dv0)
      in case meButton me of
           -- Ctrl+click toggles a mark; Shift+click selects a range from the
           -- anchor; a plain click clears marks and selects one tile; a plain
           -- double-click on the selected tile opens it. Every press but a
           -- double click may also become a drag of files (plan 0050): of the
           -- marked set when the pressed tile is marked, else of that tile
           -- (the parent tile is never dragged). What a click does to the
           -- marks waits for the release when the press could still drag the
           -- marked set, so the set is there to drag.
           MBLeft | modCtrl (meMods me), Just e <- entry, not (deParent e) ->
                    let paths = if DV.dvIsMarked e dv0 then DV.dvSelectionPaths dv0 else [dePath e]
                    in noEff (beginTileDrag me (dePath e) paths (FO.PressToggle (dePath e)) ed { edDirView = Just dv0 })
                  | modCtrl (meMods me) ->
                    let dv' = DV.dvToggleMark i dv0
                    in syncExplorerToDir (dirScrollInto ed { edDirView = Just dv' })
                  | modShift (meMods me) ->
                    let dv' = DV.dvSelectRange i dv0
                        (ed1, effs) = syncExplorerToDir (dirScrollInto ed { edDirView = Just dv' })
                        paths = case entry of
                          Just e | DV.dvIsMarked e dv' -> DV.dvSelectionPaths dv'
                                 | not (deParent e) -> [dePath e]
                          _ -> []
                    in case entry of
                         Just e | not (null paths) -> (beginTileDrag me (dePath e) paths FO.PressNone ed1, effs)
                         _ -> (ed1, effs)
                  | meClicks me >= 2 && dvSel dv == i ->
                    let dv' = DV.dvClearMarks (DV.dvSetSel i dv0)
                    in dirActivate dv' ed { edDirView = Just dv' }
                  | Just e <- entry, DV.dvIsMarked e dv0 ->
                    noEff (beginTileDrag me (dePath e) (DV.dvSelectionPaths dv0) (FO.PressSelect (dePath e)) ed { edDirView = Just dv0 })
                  | otherwise ->
                    let dv' = DV.dvClearMarks (DV.dvSetSel i dv0)
                        (ed1, effs) = syncExplorerToDir (dirScrollInto ed { edDirView = Just dv' })
                    in case entry of
                         Just e | not (deParent e) -> (beginTileDrag me (dePath e) [dePath e] FO.PressNone ed1, effs)
                         _ -> (ed1, effs)
           -- Right-click on a marked tile keeps the set; on an unmarked tile
           -- replaces the set with that tile.
           MBRight ->
             let keepMarks = maybe False (`DV.dvIsMarked` dv0) (Seq.lookup i (DV.dvShown dv0))
                 dv' = (if keepMarks then id else DV.dvClearMarks) (DV.dvSetSel i dv0)
                 (ed1, effs) = syncExplorerToDir ed { edDirView = Just dv' }
             in (openDirCtxMenu (meRow me) (meCol me) True ed1, effs)
           _ -> noEff ed { edDirView = Just (DV.dvSetSel i dv0) }
  -- The empty part of the grid: right-click opens the folder's menu; plain
  -- left-click clears multi-select marks.
  | meButton me == MBRight = noEff (openDirCtxMenu (meRow me) (meCol me) False (unsearch ed))
  | meButton me == MBLeft = noEff ed { edDirView = Just (DV.dvClearMarks (unfocus dv)) }
  | otherwise = noEff (unsearch ed)
  where
    lo = computeLayout ed
    g = dirGrid ed dv
    hd = DV.headerGeom (loTextLeft lo) (loTextWidth lo)
    crumbs = DV.crumbsFor (edHomeDir ed) (dvPath dv) (hdCrumbW hd)
    put dv' = noEff (dirScrollInto ed { edDirView = Just dv' })
    candAt pf =
      let (r, c, w, h) = pathCandGeom ed dv pf
          k = pfCandTop pf + (meRow me - r)
      in if meRow me >= r && meRow me < r + h && meCol me >= c && meCol me < c + w && k < length (pfCands pf)
           then Just k else Nothing
    unfocus d = case dvSearch d of
      Just ds -> d { dvSearch = Just ds { dsFocus = False } }
      Nothing -> d
    unsearch e = e { edDirView = Just (unfocus dv) }
    -- Going up the crumbs selects the folder we came from.
    childOnPath p =
      let rest = drop (length (addSep p)) (dvPath dv)
      in if addSep p `isPrefixOf` dvPath dv && not (null rest)
           then Just (addSep p ++ takeWhile (/= '/') rest) else Nothing
    addSep p = if "/" `isSuffixOf` p then p else p ++ "/"

-- | What the folder view's context menu offers: with multiple tiles marked,
-- only multi-entry actions (Open, Delete, Copy Path, Copy Relative Path);
-- for a single tile, the explorer's entries for that kind; for the empty
-- grid, the folder's own.
dirCtxEntries :: Editor -> DirView -> Bool -> [CtxEntry]
dirCtxEntries ed dv onTile
  | onTile, DV.dvMarkCount dv > 1 =
      cancelItems ++
      [ CtxItem "Open" "Enter" CxOpen
      , CtxSep ] ++ clipItems ++
      [ CtxItem "Delete\x2026" "Del" CxDelete
      , CtxSep ] ++ xferGroup ed True Nothing ++ copyItems
  | otherwise = case DV.dvSelected dv of
      Just e | onTile, deParent e ->
          cancelItems ++ [ CtxItem "Open" "Enter" CxOpen ] ++ pasteInto
      Just e | onTile, deIsDir e ->
          cancelItems ++
          [ CtxItem "Open" "Enter" CxOpen
          , CtxItem "Quick Look" "Space" CxQuickLook
          , CtxSep ] ++ clipItems ++ pasteInto ++
          [ CtxSep
          , CtxItem "New File or Folder\x2026" "Ins" CxNew
          , CtxItem "Rename\x2026" "F2" CxRename
          , CtxItem "Delete\x2026" "Del" CxDelete
          , CtxSep ] ++ xferGroup ed True (Just "Upload into Folder\x2026") ++ copyItems ++ termItems False
      Just e | onTile ->
          cancelItems ++
          [ CtxItem "Open" "Enter" CxOpen
          , CtxItem "Quick Look" "Space" CxQuickLook ]
          ++ [ CtxItem "Reload from Disk" "" CxReload | isJust (fileMarkFor ed (dePath e)) ]
          ++ [ CtxSep ] ++ clipItems ++ pasteHere
          ++ [ CtxSep ]
          ++ (if DV.dvSearching dv then [] else newItems)
          ++ [ CtxItem "Rename\x2026" "F2" CxRename
             , CtxItem "Duplicate" "" CxDuplicate
             , CtxItem "Delete\x2026" "Del" CxDelete
             , CtxSep ] ++ xferGroup ed True Nothing ++ copyItems
      _ ->
          cancelItems ++ pasteHere ++ [ CtxSep | hasClip ] ++
          newItems ++
          [ CtxItem "Refresh" "F5" CxRefresh
          , CtxItem (if dvShowHidden dv then "Hide Hidden Files" else "Show Hidden Files") "." CxToggleHidden
          , CtxItem "Search in Folder\x2026" "/" CxSearchFolder
          , CtxItem "Go to Folder\x2026" "Ctrl+L" (CxAction MAGoToLine)
          , CtxSep ] ++ viewItems ++ xferGroup ed False (Just "Upload Here\x2026") ++
          [ CtxItem "Copy Path" "" CxCopyPath ] ++ termItems True
  where
    -- (plan 0050, section 3) a terminal in this folder (or the tile's), and
    -- the switch that makes the folder view follow the terminal's cd
    termItems folderMenu =
      [ CtxSep | tpAvailable (edTerm ed) ] ++
      [ CtxItem "Open Terminal Here" "" CxTermHere | tpAvailable (edTerm ed) ] ++
      [ CtxItem "Follow Terminal Folder" (if followTermOn ed then "on" else "off") CxFollowTerm
      | folderMenu, tpAvailable (edTerm ed) ]
    copyItems = [ CtxItem "Copy Path" "" CxCopyPath
                , CtxItem "Copy Relative Path" "" CxCopyRelPath ]
    hasClip = isJust (edFileClip ed)
    -- Cut and Copy put the files on the file clipboard (plan 0050); Paste
    -- shows only when it holds something.
    clipItems = [ CtxItem "Cut" "Ctrl+X" CxFileCut
                , CtxItem "Copy" "Ctrl+C" CxFileCopy ]
    pasteHere = [ CtxItem "Paste" "Ctrl+V" CxFilePaste | hasClip ]
    pasteInto = [ CtxItem "Paste into Folder" "" CxFilePasteInto | hasClip ]
    cancelItems = workCancelItems ed
    -- named in place (plan 0050, section 5); a folder tile's own menu keeps
    -- the dialog, which creates inside that folder. Ctrl+Shift+N reaches
    -- us apart from Ctrl+N only through the kitty keyboard protocol, so the
    -- shortcut is shown only when the terminal speaks it.
    newItems = [ CtxItem "New File" "Ins" CxNewFile
               , CtxItem "New Folder" (if edKittyKeys ed then "Ctrl+Shift+N" else "") CxNewFolder ]
    -- (plan 0050, section 4b; no submenus: a flat group, the order in use
    -- showing its direction, picking it again reverses it)
    viewItems =
      [ if DV.dvDetails dv then CtxItem "Grid View" (T.pack (layoutKeyFor ed "Ctrl+1")) (CxAction MAFolderLayout)
                           else CtxItem "Details View" (T.pack (layoutKeyFor ed "Ctrl+2")) (CxAction MAFolderLayout) ]
      ++ [ CtxItem ("Sort by " <> l) (sortArrow dv k) (CxAction a)
         | (l, k, a) <- [ ("Name", FolderSortName, MAFolderSortName), ("Date Modified", FolderSortDate, MAFolderSortDate)
                        , ("Size", FolderSortSize, MAFolderSortSize), ("Type", FolderSortType, MAFolderSortType) ] ]
      ++ [ CtxItem "Folders First" (if dvDirsFirst dv then "on" else "off") (CxAction MAFolderDirsFirst)
         , CtxSep ]

------------------------------------------------------------------------------
-- File transfer over the tty (kitty's OSC 5113, plan 0051). The sessions run
-- in the driver ("Cmedit.XferEngine"); the hub has the menu rows, the
-- dialogs, Esc, the paste of dropped files and the driver's callbacks.

-- | The terminal speaks kitty's file transfer protocol (the driver mirrors
-- 'Cmedit.Caps.supportsFileTransfer'; never true on a silent terminal).
xferAvailable :: Editor -> Bool
xferAvailable = xuOK . edXfer

setXferCaps :: Bool -> Editor -> Editor
setXferCaps ok ed
  | xuOK (edXfer ed) == ok = ed
  | otherwise = ed { edXfer = (edXfer ed) { xuOK = ok } }

-- | A context menu's transfer rows and the separator after them: nothing
-- when the terminal cannot transfer or while one runs (Cancel Transfer is
-- then at the menu's top, 'workCancelItems'), else Download (when @down@)
-- and the upload row labelled @up@.
xferGroup :: Editor -> Bool -> Maybe Text -> [CtxEntry]
xferGroup ed down up
  | not (xferAvailable ed) = []
  | xuBusy (edXfer ed) = []
  | null rows = []
  | otherwise = rows ++ [CtxSep]
  where
    rows = [ CtxItem "Download to This Computer\x2026" "" CxDownload | down ]
           ++ [ CtxItem l "" CxUpload | Just l <- [up] ]

-- | Download to This Computer: ask where, for these (path, is a folder).
xferDownloadPrompt :: [(FilePath, Bool)] -> Editor -> Editor
xferDownloadPrompt targets ed
  | not (xferAvailable ed) = ed { edStatus = xferNeedsKitty }
  | xuBusy (edXfer ed) = ed { edStatus = "A transfer is already running (Esc cancels it)" }
  | null targets = ed { edStatus = "Nothing selected to download" }
  | otherwise = openDialog (mkXferDownload (xuDest (edXfer ed)) what)
                  ed { edXfer = (edXfer ed) { xuTargets = map fst targets } }
  where
    what = case targets of
      [(p, isDir)] -> T.pack (takeFileName p) <> (if isDir then " and everything in it" else "")
      _ -> let n = length targets
               nd = length (filter snd targets)
           in T.pack (show n) <> " items" <> (if nd > 0 then " (folders with everything in them)" else "")

-- | Upload Here: ask for the paths on the terminal's computer.
xferUploadPrompt :: FilePath -> Editor -> Editor
xferUploadPrompt into ed
  | not (xferAvailable ed) = ed { edStatus = xferNeedsKitty }
  | xuBusy (edXfer ed) = ed { edStatus = "A transfer is already running (Esc cancels it)" }
  | otherwise = openDialog (mkXferUpload (T.pack into)) ed { edXfer = (edXfer ed) { xuInto = into } }

xferNeedsKitty :: Text
xferNeedsKitty = "Transfers need kitty 0.30 or later as the terminal"

-- | Ask the running transfer to stop (Esc, Cancel Transfer). Once asked,
-- Esc is an ordinary Esc again until the session ends.
xferCancel :: Editor -> (Editor, [Effect])
xferCancel ed
  | not (xuBusy (edXfer ed)) || xuCancelling (edXfer ed) = noEff ed
  | otherwise = ( ed { edStatus = "Cancelling the transfer\x2026"
                     , edXfer = (edXfer ed) { xuCancelling = True } }
                , [EffXferCancel] )

-- | A paste in the folder view that is nothing but absolute paths: what
-- dropping files from the desktop on the terminal types. With a terminal
-- that transfers, the driver checks whether they exist here; only if none
-- does is an upload offered ('xferDropOffer'). Anything else is no drop.
dirDropPaste :: Text -> DirView -> Editor -> Maybe (Editor, [Effect])
dirDropPaste t dv ed
  | not (xferAvailable ed) = Nothing
  | otherwise = case parsePastePaths t of
      Nothing -> Nothing
      Just ps
        | xuBusy (edXfer ed) -> Just (noEff ed { edStatus = "A transfer is already running (Esc cancels it)" })
        | otherwise -> Just (ed, [EffXferDropCheck ps (dvPath dv)])

-- | Driver callback: dropped paths that are not on this machine. Asks once.
xferDropOffer :: [String] -> FilePath -> Editor -> Editor
xferDropOffer ps into ed
  | isJust (edDialog ed) || xuBusy (edXfer ed) || null ps = ed
  | otherwise =
      let n = length ps
          names = T.intercalate ", " (map (T.pack . takeFileName . dropWhileEnd' ) (take 3 ps))
                  <> (if n > 3 then ", \x2026" else "")
          -- ("items": what a path names on the terminal's side, file or
          -- folder, is not known before the transfer asks about it)
          msg = "Upload " <> T.pack (show n) <> (if n == 1 then " item" else " items") <> " here?\n"
                <> names <> "\nfrom the computer your terminal runs on, into " <> T.pack into
          -- closing it returns the keys to the folder view the drop landed on
          fromDir = edFocus ed == FEdit && isJust (edDirView ed)
      in setFocus 0 (mkConfirm DKXferDrop "Upload" msg ["Upload", "Cancel"]) `openDialog`
           ed { edXfer = (edXfer ed) { xuDrop = map (T.unpack . T.copy . T.pack) ps, xuInto = into }
              , edOpsFromDir = fromDir }
  where dropWhileEnd' = reverse . dropWhile (== '/') . reverse

-- | Driver callbacks: a session started, progress, the end.
xferStarted :: Text -> Editor -> Editor
xferStarted = xferStartedAs False

-- | 'xferStarted', saying whether the session is an upload ('xuUpload').
xferStartedAs :: Bool -> Text -> Editor -> Editor
xferStartedAs up msg ed =
  ed { edXfer = (edXfer ed) { xuBusy = True, xuCancelling = False, xuUpload = up }, edStatus = msg }

xferStatus :: Text -> Editor -> Editor
xferStatus msg ed
  | xuBusy (edXfer ed) = ed { edStatus = msg }
  | otherwise = ed

xferDone :: Bool -> Text -> Editor -> Editor
xferDone _ok msg ed = ed { edXfer = (edXfer ed) { xuBusy = False, xuCancelling = False, xuUpload = False }, edStatus = msg }

-- | Open the folder view's context menu at a screen cell; @onTile@ says the
-- press was on the selected tile (else it is the folder's menu).
openDirCtxMenu :: Int -> Int -> Bool -> Editor -> Editor
openDirCtxMenu row col onTile ed = case edDirView ed of
  Nothing -> ed
  Just dv -> ed { edCtxMenu = Just (mkCtxMenu row col (dirCtxEntries ed dv onTile))
                , edOpsFromDir = True, edDirCtxTile = onTile, edStatus = "" }

-- | Shift+F10: the selected tile's menu, anchored on the tile.
dirCtxAtSel :: DirView -> Editor -> Editor
dirCtxAtSel dv ed =
  let g = dirGrid ed dv
  in case DV.tileRect g (dvTop dv) (dvSel dv) of
       Just (r, c, _, _) | DV.grDetails g -> openDirCtxMenu r (c + 6) True ed
       Just (r, c, w, h) -> openDirCtxMenu (r + h - 2) (c + w `div` 2) True ed
       Nothing -> let lo = computeLayout ed in openDirCtxMenu (loTextTop lo + 2) (loTextLeft lo + 2) False ed

-- | Find, Cut, Copy, Paste and Select All in the folder view: the search
-- field, the selected files to the file clipboard (their paths to the text
-- clipboard too), the file clipboard into the folder, and marking all
-- non-parent tiles (never the hidden buffer).
dirFindCopy :: MenuAction -> Editor -> (Editor, [Effect])
dirFindCopy a ed
  -- a name being edited in place: the Edit menu works on its text
  | Just (ie, dv) <- activeInline ed, not (ieBusy ie) = case a of
      MAPaste -> (ed, [EffPaste])
      MACopy -> inlineKey (KCtrlChar 'c') ie dv ed
      MACut -> inlineKey (KCtrlChar 'x') ie dv ed
      MASelectAll -> inlineKey (KCtrlChar 'a') ie dv ed
      _ -> noEff ed
  | otherwise = case edDirView ed of
  Just _  | a == MAGoToLine  -> noEff (openPathField ed)
  Just dv | a == MAFind      -> dirSearchOpen dv ed
          | a == MASelectAll -> noEff (dirScrollInto ed { edDirView = Just (DV.dvSelectAll dv) })
          | a == MACut       -> dirClipKey 'x' dv ed
          | a == MAPaste     -> dirClipKey 'v' dv ed
          | otherwise        -> dirClipKey 'c' dv ed
  Nothing -> noEff ed

-- | Follow Terminal Folder (View menu, the folder's context menu): flip it
-- for this session (@folder-follow-terminal@ sets where it starts). Turned
-- on, the folder view follows at once if the shell has said where it is.
toggleFollowTerm :: Editor -> (Editor, [Effect])
toggleFollowTerm ed0 =
  let on = not (followTermOn ed0)
      ed = ed0 { edFollowOn = Just on, edFollowPending = Nothing
               , edStatus = if on then "The folder view follows the terminal's folder" else "The folder view no longer follows the terminal" }
  in case activeTerm (edTerm ed) of
       Just t | on, tmCwdOsc t -> let (e1, effs) = followTermCwd (tmCwdHost t) (tmCwd t) ed in (e1 { edStatus = edStatus ed }, effs)
       _ -> noEff ed

-- | View > Folder View: the open folder, else the active file's folder.
folderViewAction :: Editor -> (Editor, [Effect])
folderViewAction ed
  | not (edGfxCaps ed) = noEff ed { edStatus = "The folder view needs a terminal that draws pictures (kitty graphics or sixel)" }
  | Just r <- explorerRoot ed = openFolderView r ed
  | Just p <- edPath ed = openFolderView (takeDirectory p) ed
  | Just dv <- edDirView ed = openFolderView (dvPath dv) ed
  | otherwise = noEff ed { edStatus = "Open a folder or a file first" }

-- | Carry out a folder-view context-menu row.
runDirCtxAction :: CtxAction -> DirView -> Editor -> (Editor, [Effect])
runDirCtxAction act dv ed0 =
  let ed = ed0 { edOpsFromDir = True }
      onTile = edDirCtxTile ed0
      marked = if onTile then DV.dvMarkedEntries dv else []
      multi = length marked > 1
      sel = if onTile then DV.dvSelected dv else Nothing
      copied t = (ed, [EffCopy (T.pack t)])
      tilePaths ms = if multi then map dePath marked
                     else [ dePath e | Just e <- [ms], not (deParent e) ]
      base = fromMaybe (dvPath dv) (explorerRoot ed)
      target = maybe (dvPath dv) dePath sel
  in case act of
       CxOpen        -> dirActivate dv ed
       CxQuickLook   -> quickLookOpen dv ed
       CxToggleDir   -> dirActivate dv ed
       CxRefresh     -> (ed, [EffDirViewList (dvPath dv) False])
       CxToggleHidden -> noEff (dirScrollInto ed { edDirView = Just (DV.dvToggleHidden dv) })
       CxSearchFolder -> dirSearchOpen dv ed
       CxReload      -> case findOpenIndex target ed of
                          Just k  -> runAction MARevert (switchToFile k ed)
                          Nothing -> noEff ed { edStatus = "Not open: nothing to reload" }
       CxNew         -> noEff (opsNewPrompt ed { edDirCtxTile = onTile })
       CxNewFile     -> inlineNewStart False ed
       CxNewFolder   -> inlineNewStart True ed
       CxRename      -> inlineRenameStart ed
       CxDelete      -> noEff (opsDeletePrompt ed)
       CxDuplicate
         | multi     -> noEff ed { edStatus = "Select a single file to duplicate" }
         | otherwise -> case sel of
                          Just e | not (deIsDir e) -> (ed, [EffDuplicatePath (dePath e)])
                          _ -> noEff ed { edStatus = "Only files can be duplicated" }
       CxCopyPath
         | multi     -> (ed, [EffCopy (T.intercalate "\n" [ T.pack (dePath e) | e <- marked ])])
         | otherwise -> copied target
       CxCopyRelPath
         | multi     -> (ed, [EffCopy (T.intercalate "\n" [ T.pack (makeRelative base (dePath e)) | e <- marked ])])
         | otherwise -> copied (makeRelative base target)
       CxFileCut     -> setFileClip FO.ClipCut (tilePaths sel) ed
       CxFileCopy    -> setFileClip FO.ClipCopy (tilePaths sel) ed
       CxFilePaste   -> pasteFileClip (dvPath dv) ed
       CxFilePasteInto -> case sel of
                          Just e | deIsDir e || deParent e -> pasteFileClip (dePath e) ed
                          _ -> pasteFileClip (dvPath dv) ed
       CxCancelFileOp -> fileOpCancel ed
       CxGoFolder p
         | p == dvPath dv -> noEff ed     -- (the folder showing: nothing to do)
         | otherwise -> dirViewGo p Nothing ed
       CxNone        -> noEff ed
       CxTermHere    -> let dir = case sel of
                                    Just e | deIsDir e, not (deParent e) -> dePath e
                                    _ -> dvPath dv
                        in newTerminalIn dir ed
       CxFollowTerm  -> toggleFollowTerm ed
       CxDownload    -> noEff (xferDownloadPrompt (opsDeleteTargets ed) ed)
       CxUpload      -> noEff (maybe ed (\d -> xferUploadPrompt d ed) (explorerTargetDir ed))
       CxXferCancel  -> xferCancel ed
       _             -> noEff ed

------------------------------------------------------------------------------
-- Moving and copying files (plan 0050): the file clipboard, paste, the clash
-- dialog, the background run's progress and result, and drag and drop. The
-- rules are "Cmedit.FileOps"; the IO is "Cmedit.FileCopy", run by the driver.

-- | Cut or Copy files: the clipboard holds them (a cut draws them dimmed
-- until pasted), and their paths go on the text clipboard too, one per line,
-- so pasting into a document still gives paths.
setFileClip :: FO.ClipMode -> [FilePath] -> Editor -> (Editor, [Effect])
setFileClip mode paths ed = case FO.mkFileClip mode paths of
  Nothing -> noEff ed { edStatus = "Nothing selected" }
  Just c ->
    let n = FO.clipCount c
        what = case FO.fcPaths c of
          [p] -> "\x201c" ++ takeFileName p ++ "\x201d"
          _ -> show n ++ " items"
        msg = case mode of
          FO.ClipCut -> what ++ " cut \x2014 Ctrl+V in a folder to move " ++ (if n == 1 then "it" else "them") ++ ", Esc to cancel"
          FO.ClipCopy -> what ++ " copied \x2014 Ctrl+V in a folder to paste"
    in ( ed { edFileClip = Just c, edStatus = T.pack msg }
       , [EffCopy (T.intercalate "\n" (map T.pack (FO.fcPaths c)))] )

-- | Paste the file clipboard into @dest@.
pasteFileClip :: FilePath -> Editor -> (Editor, [Effect])
pasteFileClip dest ed = case edFileClip ed of
  Nothing -> noEff ed { edStatus = "Nothing to paste: cut or copy files first (Ctrl+X, Ctrl+C)" }
  Just c ->
    let mode = if FO.fcMode c == FO.ClipCut then FO.OpMove else FO.OpCopy
    in startFileOp mode (FO.fcPaths c) dest (FO.fcMode c == FO.ClipCut) ed

-- | Move or copy @srcs@ into @dest@ (a paste or a drop): refused when a
-- folder would go into itself, a no-op when a move finds everything already
-- there, else the driver looks at the destination ('EffPlanFileOp').
startFileOp :: FO.OpMode -> [FilePath] -> FilePath -> Bool -> Editor -> (Editor, [Effect])
startFileOp mode srcs0 dest fromClip ed
  | isJust (edFileOp ed) = noEff ed { edStatus = "A move or copy is still running (Esc cancels it)" }
  | null srcs = noEff ed { edStatus = "Nothing to " <> T.pack (map toLower (FO.opVerb mode)) }
  | Just why <- FO.pasteRefusal mode srcs dest = noEff ed { edStatus = T.pack why }
  | mode == FO.OpMove, all (FO.alreadyThere dest) srcs =
      noEff ed { edStatus = T.pack ("Already in \x201c" ++ takeFileName dest ++ "\x201d") }
  | otherwise = (ed { edStatus = "" }, [EffPlanFileOp mode srcs dest fromClip])
  where srcs = FO.pruneNested srcs0

-- | The driver looked at the destination: ask about each clash, then run.
fileOpPlanned :: Plan -> Bool -> Editor -> (Editor, [Effect])
fileOpPlanned pl fromClip ed
  | isJust (edFileOp ed) = noEff ed { edStatus = "A move or copy is still running (Esc cancels it)" }
  | otherwise = case FO.pendingClashes pl of
      (i : rest) ->
        let it = plItems pl !! i
            labels = map resolutionLabel (FO.clashChoices it) ++ ["Cancel"]
            opts = [ (T.pack ("Do the same for the other " ++ show (length rest)
                              ++ (if length rest == 1 then " clash" else " clashes")), False)
                   | not (null rest) ]
            d = setFocus (length opts)
                  (Dialog DKFileClash "Name Already Taken" [] opts [] labels 0
                     (FO.clashMessage pl i <> openDocsNote (FO.plDest pl </> piName it) ed) False)
        in noEff (openDialog d ed) { edFilePlan = Just (pl, fromClip) }
      [] -> fileOpBegin pl fromClip ed

-- What the clash dialog adds when the item in the way is open in the
-- editor (or holds open files): Replace keeps unsaved edits, in an untitled
-- document ('settleReplacedDocs').
openDocsNote :: FilePath -> Editor -> Text
openDocsNote p ed =
  let ds = [ d | d <- allOpenDocs ed, Just q <- [docPath d], FO.sameOrUnder p q ]
      dirty = any docModified ds
  in T.pack $ case ds of
       [] -> ""
       [d] | docPath d == Just p ->
         "\n\x201c" ++ takeFileName p ++ "\x201d is open in the editor"
         ++ (if dirty then " with unsaved changes: Replace keeps them, in an untitled document." else ".")
       _ -> "\n" ++ show (length ds) ++ " files in it are open in the editor"
            ++ (if dirty then ", with unsaved changes: Replace keeps those, in untitled documents." else ".")

-- | Before a run's moves are applied to open documents: the ids of the
-- documents at or under the paths a Replace deleted.
replacedDocIds :: [FilePath] -> Editor -> [Int]
replacedDocIds reps ed =
  [ docDocId d | d <- allOpenDocs ed, Just p <- [docPath d], any (`FO.sameOrUnder` p) reps ]

-- | After a run's moves were applied: settle the documents of what a Replace
-- deleted (ids from 'replacedDocIds'), so no stale buffer can later write
-- over the new file. One with unsaved edits becomes an untitled document
-- (the edits kept, its path dropped); an unmodified one whose path a moved
-- document now has is closed (two documents never share a path); any other
-- is left to the disk poll, which reloads it like any file changed on disk.
-- Returns how many were made untitled.
settleReplacedDocs :: [Int] -> Editor -> (Editor, Int)
settleReplacedDocs ids ed0 = foldl' step (ed0, 0) ids
  where
    step (ed, n) i = case [ d | d <- allOpenDocs ed, docDocId d == i ] of
      (d : _)
        | docModified d -> (onDoc i (\x -> x { docPath = Nothing }) (\e -> e { edPath = Nothing }) ed, n + 1)
        | length [ () | x <- allOpenDocs ed, docPath x == docPath d ] > 1 -> (closeDocId i ed, n)
      _ -> (ed, n)
    onDoc i f g ed
      | edDocId ed == i = g ed
      | otherwise = ed { edBefore = map (\x -> if docDocId x == i then f x else x) (edBefore ed)
                       , edAfter = map (\x -> if docDocId x == i then f x else x) (edAfter ed) }
    closeDocId i ed
      | edDocId ed == i = doClose ed
      | otherwise = ed { edBefore = filter ((/= i) . docDocId) (edBefore ed)
                       , edAfter = filter ((/= i) . docDocId) (edAfter ed) }

resolutionLabel :: FO.Resolution -> Text
resolutionLabel r = case r of
  FO.RReplace -> "Replace"
  FO.RKeepBoth -> "Keep Both"
  FO.RSkip -> "Skip"
  FO.RNone -> "OK"

-- | A clash dialog's button: answer the clash (and the rest, when asked),
-- then the next clash or the run.
fileClashAnswer :: Int -> Dialog -> Editor -> (Editor, [Effect])
fileClashAnswer btn d ed = case edFilePlan ed of
  Just (pl, fromClip)
    | (i : _) <- FO.pendingClashes pl
    , let choices = FO.clashChoices (plItems pl !! i)
    , btn >= 0, btn < length choices ->
        let pl' = FO.resolveClash i (choices !! btn) (optionValue 0 d) pl
        in fileOpPlanned pl' fromClip (backToExplorer (closeDialog ed { edFilePlan = Nothing }))
  _ -> noEff (cancelFileClash ed)

-- | Cancel (or Esc) at the clash dialog: nothing is moved or copied, and a
-- cut clipboard stays.
cancelFileClash :: Editor -> Editor
cancelFileClash ed =
  (backToExplorer (closeDialog ed)) { edFilePlan = Nothing, edStatus = "Paste cancelled: nothing was moved or copied" }

-- | Start the run: the status line shows its progress from here on.
fileOpBegin :: Plan -> Bool -> Editor -> (Editor, [Effect])
fileOpBegin pl fromClip ed =
  let gen = edFileOpGen ed + 1
      n = length [ () | it <- plItems pl, piRes it /= FO.RSkip ]
      prog = FO.emptyProgress { prItemsTotal = n }
      run = FileOpRun gen (plMode pl) prog False
      -- a cut is used up by its paste (a cancelled clash dialog keeps it)
      clip' = if fromClip && plMode pl == FO.OpMove then Nothing else edFileClip ed
  in ( ed { edFileOp = Just run, edFileOpGen = gen, edFileClip = clip'
          , edStatus = FO.progressText (plMode pl) prog }
     , [EffRunFileOp gen pl] )

-- | Progress of run @gen@ (stale runs are ignored).
fileOpProgress :: Int -> Progress -> Editor -> Editor
fileOpProgress gen p ed = case edFileOp ed of
  Just r | forGen r == gen ->
    ed { edFileOp = Just r { forProgress = p }
       , edStatus = if forCancelling r then "Cancelling\x2026" else FO.progressText (forMode r) p }
  _ -> ed

-- | Run @gen@ finished (the driver has re-listed the folders, retargeted
-- open documents and selected what landed): say how it went. A failure is
-- an error box only while the folder view or the explorer has the keys
-- (where the paste was made) and nothing else is up; anywhere else (typing
-- in a document or a terminal, a dialog or menu open) it goes to the status
-- line, as the run may end long after the paste. Closing the box gives the
-- keys back to where they were ('DKFileOpReport', 'backToExplorer').
fileOpFinished :: Int -> Either String String -> Editor -> Editor
fileOpFinished gen msg ed = case edFileOp ed of
  Just r | forGen r == gen ->
    let ed1 = ed { edFileOp = Nothing }
        inFiles = edFocus ed1 == FExplorer || (edFocus ed1 == FEdit && isJust (edDirView ed1))
        quiet = isJust (edDialog ed1) || isJust (edCtxMenu ed1) || not inFiles
    in case msg of
         Right ok -> ed1 { edStatus = T.pack ok }
         Left err | quiet || "Cancelled" `isPrefixOf` err -> ed1 { edStatus = T.pack err }
                  | otherwise ->
                      let d = (mkMessage "Move or Copy" (T.pack err)) { dlgKind = DKFileOpReport }
                      in (openDialog d ed1) { edOpsFromDir = edFocus ed1 == FEdit, edStatus = "" }
  _ -> ed

-- | The quit gate for background file work: a move or copy (plan 0050)
-- and a transfer over the tty (plan 0051, unless already cancelling). One
-- question covers whichever run, or both; then the terminals' gate. The
-- driver's exit waits for a stopped run ('App.stopFileOp'), so a Replace in
-- flight puts the original back, and for the transfer's cancel to be
-- acknowledged ('App.xferShutdown'). Both are bounded.
workQuitGate :: Editor -> (Editor, [Effect])
workQuitGate ed = case (edFileOp ed, xferRunning) of
  (Just r, False) ->
    let verbing = FO.opVerbing (forMode r)
        msg = verbing ++ " files is still running. Quitting stops it:\n"
              ++ "what is done stays done, nothing is left half-copied,\n"
              ++ "and a file being replaced is put back."
    in ask DKConfirmQuitFileOp "Move or Copy Running" (T.pack msg) ["Stop and Quit", "Cancel"]
  (Just r, True) ->
    let verbing = FO.opVerbing (forMode r)
        msg = verbing ++ " files and a file transfer are still running.\n"
              ++ "Quitting stops both: what is done stays done, nothing is left\n"
              ++ "half-copied, and a file being replaced is put back."
    in ask DKConfirmQuitFileOp "Move or Copy Running" (T.pack msg) ["Stop and Quit", "Cancel"]
  (Nothing, True) ->
    ask DKXferQuit "File Transfer" "A file transfer is running. Quitting stops it. Quit anyway?" ["Quit", "Cancel"]
  (Nothing, False) -> termQuitGate ed
  where
    xferRunning = xuBusy (edXfer ed) && not (xuCancelling (edXfer ed))
    ask k title msg bs = noEff (openDialog (mkConfirm k title msg bs) ed)

-- | "Stop and Quit" / "Quit" in either question: a transfer's cancel goes
-- out now, while the screen is live (the exit then only waits briefly for
-- the terminal to acknowledge it); a move or copy is stopped by the exit
-- itself, so one that a later prompt (unsaved documents, running terminals)
-- cancels keeps going. Then the rest of the quit as usual.
quitStoppingWork :: Editor -> (Editor, [Effect])
quitStoppingWork ed =
  let (ed1, effs1) = xferCancel ed
      (ed2, effs2) = termQuitGate ed1
  in (ed2, effs1 ++ effs2)

-- | Esc while a run goes: ask it to stop (its report says what was done).
fileOpCancel :: Editor -> (Editor, [Effect])
fileOpCancel ed = case edFileOp ed of
  Just r | not (forCancelling r) ->
    (ed { edFileOp = Just r { forCancelling = True }, edStatus = "Cancelling\x2026" }, [EffCancelFileOp (forGen r)])
  _ -> noEff ed

-- | Ctrl+X / Ctrl+C / Ctrl+V in the folder view.
dirClipKey :: Char -> DirView -> Editor -> (Editor, [Effect])
dirClipKey c dv ed = case c of
  'x' -> setFileClip FO.ClipCut (DV.dvSelectionPaths dv) (fromDir ed)
  'c' -> case DV.dvSelectionPaths dv of
           [] -> dirCopyPath dv ed       -- nothing selected: the folder's own path, as before
           ps -> setFileClip FO.ClipCopy ps (fromDir ed)
  _ -> pasteFileClip (dvPath dv) (fromDir ed)

-- | The explorer's selected row as a clipboard source (never the parent row).
explorerSelPaths :: Editor -> [FilePath]
explorerSelPaths ed = [ fnPath n | Just n <- [explorerSelectedNode ed], not (fnParent n) ]

-- | Ctrl+X / Ctrl+C / Ctrl+V in the explorer: the selected row; a paste goes
-- into the selected folder, or the selected file's folder.
explorerClipKey :: Char -> Editor -> (Editor, [Effect])
explorerClipKey c ed0 =
  let ed = ed0 { edOpsFromDir = False }
  in case c of
       'x' -> setFileClip FO.ClipCut (explorerSelPaths ed) ed
       'c' -> setFileClip FO.ClipCopy (explorerSelPaths ed) ed
       _ -> maybe (noEff ed) (`pasteFileClip` ed) (explorerTargetDir ed)

-- | Esc in the folder view with nothing else to clear: a cut is called off.
cancelCut :: Editor -> Maybe Editor
cancelCut ed = case edFileClip ed of
  Just c | FO.fcMode c == FO.ClipCut -> Just ed { edFileClip = Nothing, edStatus = "Cut cancelled" }
  _ -> Nothing

------------------------------------------------------------------------------
-- Drag and drop

-- | A left press on the tile @press@ starts a press that a release turns
-- into a click (@click@: its deferred part) unless the pointer moved off
-- that tile, when it is a drag of @paths@.
beginTileDrag :: MouseEvent -> FilePath -> [FilePath] -> FO.PressAction -> Editor -> Editor
beginTileDrag me press paths click ed =
  ed { edFileDrag = Just (FO.dragBegin (meRow me, meCol me) (Just press) paths click) }

-- | The mouse while a press on a tile is held (it owns the mouse until the
-- button comes up, wherever the pointer goes). Every way out clears it.
fileDragMouse :: MouseEvent -> FO.FileDrag -> Editor -> (Editor, [Effect])
fileDragMouse me fd ed
  -- the wheel scrolls what is under the pointer: the explorer (without
  -- moving its selection, which would move the folder view) or the grid
  | meButton me `elem` [MBWheelUp, MBWheelDown] =
      let d = if meButton me == MBWheelUp then -1 else 1
          scroll = if inExplorerRegion ed me then explorerScrollDrag d else dirScrollDrag d
      in noEff (dragRetarget (scroll ed) { edFileDrag = Just fd { FO.fdAt = at } })
  -- the button came up: a click, a drop, or a cancel
  | not (mePressed me) =
      dragEnd (FO.dragRelease at ctrl (dropTargetAt ed at) (tilePathAt ed at) fd) ed { edFileDrag = Nothing }
  -- motion with the button held
  | meDrag me, meButton me == MBLeft =
      let fd' = FO.dragMotion at ctrl (dropTargetAt ed at) fd
      in noEff ed { edFileDrag = Just fd', edStatus = if FO.fdActive fd' then dragStatus fd' else edStatus ed }
  -- buttonless motion: the release was lost (outside the window)
  | meDrag me = noEff (dragLost fd ed)
  -- a fresh press: the release was lost; end the drag and take the press
  | otherwise = dispatchKey (KMouse me) (dragLost fd ed)
  where
    at = (meRow me, meCol me)
    ctrl = modCtrl (meMods me)

-- A drag whose release never came: a click that never moved still clicks.
dragLost :: FO.FileDrag -> Editor -> Editor
dragLost fd ed
  | FO.fdActive fd = ed { edFileDrag = Nothing, edStatus = "Drag cancelled" }
  | otherwise = fst (dragEnd (FO.EndClick (FO.fdClick fd)) ed { edFileDrag = Nothing })

-- | Keys while a press is held: Esc cancels the drag; anything else ends it
-- (as cancelled) and goes on as usual.
fileDragKey :: Key -> FO.FileDrag -> Editor -> (Editor, [Effect])
fileDragKey key fd ed = case key of
  KMouse me -> fileDragMouse me fd ed
  KEsc -> noEff ed { edFileDrag = Nothing, edStatus = if FO.fdActive fd then "Drag cancelled" else edStatus ed }
  KResize -> dispatchKey key ed { edFileDrag = Nothing }
  _ -> dispatchKey key ed { edFileDrag = Nothing, edStatus = if FO.fdActive fd then "Drag cancelled" else edStatus ed }

-- | How a press ended. A deferred click finds its tile by path: if a
-- re-list took it away meanwhile, the click does nothing.
dragEnd :: FO.DragEnd -> Editor -> (Editor, [Effect])
dragEnd end ed = case (end, edDirView ed) of
  (FO.EndClick FO.PressNone, _) -> noEff ed
  (FO.EndClick (FO.PressSelect p), Just dv) | Just i <- shownIndex p dv ->
    syncExplorerToDir (dirScrollInto ed { edDirView = Just (DV.dvClearMarks (DV.dvSetSel i dv)) })
  (FO.EndClick (FO.PressToggle p), Just dv) | Just i <- shownIndex p dv ->
    syncExplorerToDir (dirScrollInto ed { edDirView = Just (DV.dvToggleMark i dv) })
  (FO.EndClick _, _) -> noEff ed
  (FO.EndDrop mode paths dest, _) -> startFileOp mode paths dest False (fromDir ed)
  (FO.EndCancel, _) -> noEff ed { edStatus = "Drag cancelled: drop on a folder, the .. tile, a breadcrumb or an explorer folder" }

-- | The status line while dragging: what a drop here would do.
dragStatus :: FO.FileDrag -> Text
dragStatus fd =
  let n = length (FO.fdPaths fd)
      what = case FO.fdPaths fd of
        [p] -> "\x201c" ++ takeFileName p ++ "\x201d"
        _ -> show n ++ " items"
      mode = if FO.fdCopy fd then FO.OpCopy else FO.OpMove
  in T.pack $ case FO.fdTarget fd of
       Just t -> FO.opVerb mode ++ " " ++ what ++ " to \x201c" ++ nameOf (dtPath t) ++ "\x201d"
                 ++ (if FO.fdCopy fd then "" else " (hold Ctrl to copy)")
       Nothing -> "Drag " ++ what ++ " onto a folder to " ++ map toLower (FO.opVerb mode)
                  ++ (if FO.fdCopy fd then "" else " (Ctrl copies)") ++ " \x00b7 Esc cancels"
  where nameOf p = let n = takeFileName p in if null n then p else n

-- | The folder a drop at a screen cell would go into: a folder tile or the
-- parent tile, a breadcrumb (the "…" one included), or a folder row of the
-- explorer. Whether the drop is allowed is 'FO.dropAllowed''s call.
dropTargetAt :: Editor -> (Int, Int) -> Maybe DropTarget
dropTargetAt ed (row, col)
  | Just br <- edExplorer ed, not (edExpCollapsed ed)
  , row >= loTextTop lo + 1, row < loTextTop lo + loTextHeight lo
  , col >= 0, col < loContentLeft lo - 1 =
      let idx = brTop br + (row - (loTextTop lo + 1))
      in case drop idx (Br.visibleRows br) of
           ((_, n) : _) | fnIsDir n, idx >= 0, row - (loTextTop lo + 1) < explorerTreeHeight ed ->
             Just (DropTarget (fnPath n) (DropExplorer idx))
           _ -> Nothing
  | Just dv <- edDirView ed, col >= loTextLeft lo, col < loTextLeft lo + loTextWidth lo =
      let hd = DV.headerGeom (loTextLeft lo) (loTextWidth lo)
          crumbs = DV.crumbsFor (edHomeDir ed) (dvPath dv) (hdCrumbW hd)
          g = dirGrid ed dv
      in if row == loTextTop lo
           then case [ (k, c) | (k, c) <- zip [0 ..] crumbs
                              , let x = col - hdCrumbCol hd, x >= crCol c, x < crCol c + crW c ] of
                  ((k, c) : _) -> Just (DropTarget (crPath c) (DropCrumb k))
                  [] -> Nothing
           else case DV.tileAt g (dvTop dv) (DV.dvShownCount dv) (row, col) of
                  Just i | Just e <- Seq.lookup i (DV.dvShown dv), deIsDir e || deParent e ->
                    Just (DropTarget (dePath e) (DropTile i))
                  _ -> Nothing
  | otherwise = Nothing
  where lo = computeLayout ed

-- The index in 'dvShown' of the tile for a path (never the parent tile).
shownIndex :: FilePath -> DirView -> Maybe Int
shownIndex p dv = Seq.findIndexL (\e -> dePath e == p && not (deParent e)) (DV.dvShown dv)

-- The path of the folder-view tile at a screen cell, if any.
tilePathAt :: Editor -> (Int, Int) -> Maybe FilePath
tilePathAt ed (row, col) = case edDirView ed of
  Just dv | row > loTextTop lo ->
    let g = dirGrid ed dv
    in case DV.tileAt g (dvTop dv) (DV.dvShownCount dv) (row, col) of
         Just i | Just e <- Seq.lookup i (DV.dvShown dv) -> Just (dePath e)
         _ -> Nothing
  _ -> Nothing
  where lo = computeLayout ed

-- Scroll the explorer by @d@ steps of three rows, leaving its selection.
explorerScrollDrag :: Int -> Editor -> Editor
explorerScrollDrag d ed = case edExplorer ed of
  Just br ->
    let th = explorerTreeHeight ed
        top = max 0 (min (Br.rowCount br - th) (brTop br + 3 * d))
    in ed { edExplorer = Just br { brTop = top } }
  Nothing -> ed

-- Recompute the drop target after the grid moved under a still pointer.
dragRetarget :: Editor -> Editor
dragRetarget ed = case edFileDrag ed of
  Just fd | FO.fdActive fd ->
    let fd' = FO.dragMotion (FO.fdAt fd) (FO.fdCopy fd) (dropTargetAt ed (FO.fdAt fd)) fd
    in ed { edFileDrag = Just fd', edStatus = dragStatus fd' }
  _ -> ed

-- Scroll the folder view's grid by @d@ rows without moving the selection.
dirScrollDrag :: Int -> Editor -> Editor
dirScrollDrag d ed = case edDirView ed of
  Just dv -> ed { edDirView = Just (DV.dvScrollTop (dirGrid ed dv) d dv) }
  Nothing -> ed

-- | Which way an active drag held near the top or the bottom of the grid
-- scrolls it (0: it does not). The top band is the counts line and the
-- first row of cells of the grid; the bottom band the grid's last row of
-- cells and anything below it in the text area.
dragScrollDir :: Editor -> Int
dragScrollDir ed = case (edFileDrag ed, edDirView ed) of
  (Just fd, Just dv) | FO.fdActive fd ->
    let lo = computeLayout ed
        g = dirGrid ed dv
        (row, col) = FO.fdAt fd
        bottom = DV.grTop g + DV.grRows g * DV.grTileH g - 1
        inCols = col >= loTextLeft lo && col < loTextLeft lo + loTextWidth lo
    in if not inCols then 0
       else if row > loTextTop lo && row <= DV.grTop g then -1
       else if row >= bottom && row < loTextTop lo + loTextHeight lo then 1
       else 0
  _ -> 0

-- | Is a drag waiting on the auto-scroll timer?
dragScrolling :: Editor -> Bool
dragScrolling ed = dragScrollDir ed /= 0

-- | The auto-scroll timer fired: one row, and the target under the pointer
-- again.
dragTick :: Editor -> Editor
dragTick ed = case dragScrollDir ed of
  0 -> ed
  d -> dragRetarget (dirScrollDrag d ed)

------------------------------------------------------------------------------
-- Image-edit context menu (right-click on the canvas, or Shift+F10)

-- | Entries for the image-edit context menu, pruned to the active context
-- (crop mode vs normal edit mode, available undo/redo with step labels,
-- point actions when opened at a picture coordinate, and clear source when
-- one is set).
imageCtxEntries :: Maybe Pt -> Editor -> [CtxEntry]
imageCtxEntries mpt ed = case activeAnno ed of
  Nothing -> []
  Just ad -> case adCrop ad of
    Just cd ->
      let cropActs
            | cropPending cd =
                [ CtxItem "Apply Crop"  "Enter" CxCropApply
                , CtxItem "Reset Crop"  "Bksp"  CxCropReset
                , CtxItem "Cancel Crop" "Esc"   CxCropCancel ]
            | otherwise =
                [ CtxItem "Cancel Crop" "Esc" CxCropCancel ]
      in joinGroups [ cropActs
                    , [ CtxItem "Done Editing" "E" (CxAction MAEditImage) ] ]
    Nothing ->
      let histGroup =
            [ CtxItem (maybe "Undo" ("Undo " <>) (nextUndoLabel ad))
                      "Ctrl+Z" (CxAction MAUndo)
            | canUndo ad ]
            ++
            [ CtxItem (maybe "Redo" ("Redo " <>) (nextRedoLabel ad))
                      "Ctrl+Y" (CxAction MARedo)
            | canRedo ad ]
          pointGroup =
            [ CtxItem "Set Source Here" "Alt+Click" (CxSetSource pt) | Just pt <- [mpt] ]
            ++
            [ CtxItem "Clear Source" "Bksp" CxClearSource | isJust (adSrc ad) ]
            ++
            [ CtxItem "Pick Colour Here" "" (CxPickColor pt) | Just pt <- [mpt] ]
          xformGroup =
            [ CtxItem "Crop / Straighten\x2026" "X" (CxAction MACropImage)
            , CtxItem "Rotate Left 90\x00B0"    ""  (CxAction MARotateCCW)
            , CtxItem "Rotate Right 90\x00B0"   ""  (CxAction MARotateCW)
            , CtxItem "Rotate 180\x00B0"        ""  (CxAction MARotate180)
            , CtxItem "Flip Horizontal"          ""  (CxAction MAFlipH)
            , CtxItem "Flip Vertical"            ""  (CxAction MAFlipV)
            , CtxItem "Resize\x2026"            ""  (CxAction MAResizeImage)
            ]
          outGroup =
            [ CtxItem "Copy Image"     "Ctrl+C"       (CxAction MACopy)
            , CtxItem "Save"           "Ctrl+S"       (CxAction MASave)
            , CtxItem "Save As\x2026" "Ctrl+Shift+S" (CxAction MASaveAs)
            ]
          doneGroup =
            [ CtxItem "Done Editing" "E" (CxAction MAEditImage) ]
      in joinGroups [histGroup, pointGroup, xformGroup, outGroup, doneGroup]
  where
    joinGroups gs = case filter (not . null) gs of
      []       -> []
      (g : gs') -> concat (g : map (CtxSep :) gs')

-- | Open the image-edit context menu anchored at screen cell @(row, col)@,
-- with @mpt@ holding the source-pixel coordinate under the pointer when
-- opened by a right-click on the picture.
openImageCtxMenu :: Int -> Int -> Maybe Pt -> Editor -> Editor
openImageCtxMenu row col mpt ed0 =
  let ed = clearAnnoHover (annoCommitText ed0)
      es = imageCtxEntries mpt ed
  in if null es then ed
     else ed { edCtxMenu = Just (mkCtxMenu row col es), edStatus = "", edOpsFromDir = False }

-- | Shift+F10 in image edit mode: open the context menu anchored in the
-- upper-middle of the picture area.
openImageCtxMenuAtCenter :: Editor -> Editor
openImageCtxMenuAtCenter ed =
  let lo  = computeLayout ed
      row = loTextTop lo + max 0 (loTextHeight lo `div` 4)
      col = loTextLeft lo + max 0 (loTextWidth lo `div` 3)
  in openImageCtxMenu row col Nothing ed

------------------------------------------------------------------------------
-- Text-area context menu (right-click on the selection, or Shift+F10)


-- | A mouse event lands on the text selection (end exclusive) in the plain
-- text view. A click right of a line's end clamps to that end, so it counts
-- when the selection runs on past the line break.
onTextSelection :: MouseEvent -> Editor -> Bool
onTextSelection me ed
  | edFocus ed /= FEdit || not (plainTextShowing ed) = False
  | otherwise = case (getSelection ed, textClickPos me ed) of
      (Just (a, b), Just p) -> posLE a p && posLE p b && p /= b
      _                     -> False

-- | A mouse event lands on the caret, with no selection, in an editable
-- plain text view. A click right of a line's end clamps to that end, so
-- with the caret at the end of a line the whole void beyond it counts.
onTextCaret :: MouseEvent -> Editor -> Bool
onTextCaret me ed =
  edFocus ed == FEdit && plainTextShowing ed && not (edReadOnly ed)
    && not (hasSelection ed) && isNothing (edCtxMenu ed)
    && textClickPos me ed == Just (edCursor ed)

-- | The driver's reply to 'EffPasteMenu': the clipboard's contents. Opens
-- the one-row Paste menu if there is something to paste and the caret
-- context still holds (no selection, plain editable text, no menu up).
pasteMenuReady :: Int -> Int -> Text -> Editor -> Editor
pasteMenuReady row col clip ed
  | edFocus ed /= FEdit || not (plainTextShowing ed) || edReadOnly ed
    || hasSelection ed || isJust (edCtxMenu ed) = ed
  | T.null clip = ed { edStatus = "Clipboard is empty" }
  | otherwise = ed { edCtxMenu = Just (mkCtxMenu row col [CtxItem "Paste" "Ctrl+V" CxPaste])
                   , edStatus = "", edHoverUrl = Nothing, edOpsFromDir = False }

-- | Open the Cut/Copy/Paste menu over the text selection, anchored at a
-- screen cell. Paste replaces the selection, as Ctrl+V does. Cut and Paste
-- are left off a read-only buffer rather than offered and refused.
openTextCtxMenu :: Int -> Int -> Editor -> Editor
openTextCtxMenu row col ed =
  let es = [ CtxItem "Cut" "Ctrl+X" CxCut | not (edReadOnly ed) ]
           ++ [ CtxItem "Copy" "Ctrl+C" CxCopy ]
           ++ [ CtxItem "Paste" "Ctrl+V" CxPaste | not (edReadOnly ed) ]
  in ed { edCtxMenu = Just (mkCtxMenu row col es), edStatus = "", edHoverUrl = Nothing, edOpsFromDir = False }

-- Shift+F10: anchor the menu at the caret, kept inside the text area when
-- the caret has scrolled out of view.
textCtxAtCursor :: Editor -> Editor
textCtxAtCursor ed =
  let lo = computeLayout ed
      (r, c) = posScreenCell ed (edCursor ed)
      row = max (loTextTop lo) (min (loTextTop lo + loTextHeight lo - 1) r)
      col = max (loTextLeft lo) (min (loTextLeft lo + loTextWidth lo - 1) c)
  in openTextCtxMenu row col ed

-- Update the panel width / collapse state from a divider drag.
sidebarDragMove :: MouseEvent -> Editor -> Editor
sidebarDragMove me ed
  | not (mePressed me) = ed { edSidebarDrag = False }       -- release ends the drag
  | meCol me <= 2      = collapseExplorer ed                -- dragged to the far left
  | otherwise = relayout ed { edExpWidth = clampExplorerWidth (edSize ed) (meCol me + 1)
                            , edExpCollapsed = False }

handleSearchKey :: Key -> Editor -> (Editor, [Effect])
-- (Alt+Shift+letter arrives as the capital, from kitty as from legacy
-- terminals: the panel's toggles answer it as before)
handleSearchKey (KAltChar c) ed | isAsciiUpper c = handleSearchKey (KAltChar (toLower c)) ed
handleSearchKey key ed = case edSearch ed of
  Nothing -> noEff ed { edFocus = FEdit }
  Just ss ->
    let onField = isJust (S.focusedField ss)
        onButton = S.focusedReplaceAll ss          -- the Replace All button is focused
        h = searchResultsHeight ss ed
        setSS f = noEff ed { edSearch = Just (S.scrollInto h (f ss)) }
        editField g = case S.focusedField ss of
          Just SFFind    -> setSS (\s -> s { ssFind    = g (ssFind s) })
          Just SFReplace -> setSS (\s -> s { ssReplace = g (ssReplace s) })
          Just SFInclude -> setSS (\s -> s { ssInclude = g (ssInclude s) })
          Just SFExclude -> setSS (\s -> s { ssExclude = g (ssExclude s) })
          Nothing        -> noEff ed
    in case key of
      KEsc            -> noEff (closeSearchView ed)
      KFn 4 _            -> openSearchPanel False ed
      KFn 6 _            -> openSearchPanel True ed   -- reveal the Replace row
      KCtrlShiftChar 'f' -> openSearchPanel False ed
      KCtrlShiftChar 'h' -> openSearchPanel True ed
      KCtrlChar 's'   -> runAction MASave ed
      KCtrlChar 'q'   -> runAction MAExit ed
      KCtrlChar 'p'   -> runAction MAQuickOpen ed
      KCtrlChar 'b'   -> toggleExplorer ed
      -- Open the menu bar over the search view (it stays drawn behind).
      KFn 10 _        -> noEff (enterMenu ed)
      KFn 1 _         -> runAction MAHelp ed

      KTab            -> setSS (searchNextField 1)
      KBackTab        -> setSS (searchNextField (-1))
      KArrow DUp _    -> setSS (S.moveCursor (-1))
      KArrow DDown _  -> setSS (S.moveCursor 1)
      KPageUp _       -> setSS (S.moveCursor (negate h))
      KPageDown _     -> setSS (S.moveCursor h)

      KArrow DLeft _
        | onField     -> editField S.fieldLeft
        | otherwise   -> setSS searchCollapseOrParent
      KArrow DRight _
        | onField     -> editField S.fieldRight
        | otherwise   -> setSS searchExpandOrInto

      KHome _ | onField   -> editField S.fieldHome
              | otherwise -> setSS (S.setCursorResultRow 0)
      KEnd _  | onField   -> editField S.fieldEnd
              | otherwise -> setSS (S.setCursorResultRow (length (S.resultRows ss) - 1))

      KBackspace | onField -> editField S.fieldBackspace
      KCtrlChar 'h' | onField -> editField S.fieldDeleteWordLeft
      KDelete _ | onField    -> editField S.fieldDelete
                | otherwise  -> setSS searchDismissSelected

      KChar ' ' | onButton    -> runReplaceAll ed         -- Space activates the focused button
                | not onField -> searchActivate ed ss     -- Space toggles/opens like Enter
      KChar c   | onField     -> editField (S.fieldInsert c)
      KPaste s  | onField     -> editField (\f -> foldl (flip S.fieldInsert) f (filter (/= '\n') (T.unpack s)))

      KAltChar 'c' -> runSearch ed { edSearch = Just (S.clampCursor ss { ssCase = not (ssCase ss) }) }
      KAltChar 'w' -> runSearch ed { edSearch = Just (S.clampCursor ss { ssWord = not (ssWord ss) }) }
      KAltChar 'x' -> runSearch ed { edSearch = Just (S.clampCursor ss { ssRegex = not (ssRegex ss) }) }
      KAltChar 'd' -> runSearch ed { edSearch = Just (S.clampCursor ss { ssDocs = not (ssDocs ss) }) }
      KAltChar 'r' | ssShowReplace ss -> runReplaceAll ed
      KAltChar 'h' -> noEff ed { edSearch = Just (S.clampCursor ss { ssShowReplace = not (ssShowReplace ss) }) }
      -- Any other Alt+letter opens its menu (over the search view, which stays up).
      KAltChar c   -> case menuAccelShown ed c of
                        Just i  -> noEff ed { edFocus = FMenu
                                            , edMenu = MenuState i True (firstSelectable (entriesFor ed i)) }
                        Nothing -> noEff ed

      -- Ctrl/Shift+Enter: replace all (from a field/button) or just this file
      -- (from a result row) — so you can apply the replacement file-by-file.
      KModEnter
        | not (ssShowReplace ss) -> runSearch ed
        | onField || onButton    -> runReplaceAll ed
        | otherwise              -> runReplaceFile ed
      KEnter
        | onButton  -> runReplaceAll ed       -- Enter on the focused Replace All button
        | onField   -> runSearch ed
        | otherwise -> searchActivate ed ss

      KMouse me    -> handleSearchMouse me ed
      _            -> noEff ed

-- Move focus to the next/previous header control (Tab): the input fields and,
-- when shown, the Replace All button. From a result row, Tab returns to them.
-- The header items are the prefix of 'focusItems', so their positions coincide
-- with the cursor index.
searchNextField :: Int -> SearchState -> SearchState
searchNextField dir ss =
  let n   = length (S.headerItems ss)
      cur = if ssCursor ss < n then ssCursor ss else 0
      nxt = ((cur + dir) `mod` n + n) `mod` n
  in ss { ssCursor = nxt }

-- Left on a result row: collapse an expanded file, or hop to the file header.
searchCollapseOrParent :: SearchState -> SearchState
searchCollapseOrParent ss = case S.selectedRow ss of
  Just (SRFile fi) | maybe False (not . frCollapsed) (Seq.lookup fi (ssResults ss)) -> S.toggleFileCollapsed fi ss
  Just (SRMatch fi _) -> fileHeaderRow fi ss
  _ -> ss

-- Right on a result row: expand a collapsed file, or step into its first match.
searchExpandOrInto :: SearchState -> SearchState
searchExpandOrInto ss = case S.selectedRow ss of
  Just (SRFile fi) -> case Seq.lookup fi (ssResults ss) of
    Just fr | frCollapsed fr           -> S.toggleFileCollapsed fi ss
            | not (null (frMatches fr)) -> moveToRow (SRMatch fi 0) ss
    _ -> ss
  _ -> ss

fileHeaderRow :: Int -> SearchState -> SearchState
fileHeaderRow fi = moveToRow (SRFile fi)

moveToRow :: SRow -> SearchState -> SearchState
moveToRow r ss = case findIndex (== r) (S.resultRows ss) of
  Just k  -> S.setCursorResultRow k ss
  Nothing -> ss

-- Return to the retained list without re-seeding Find from a selection.
resumeResults :: Editor -> (Editor, [Effect])
resumeResults ed = case edSearch ed of
  Just ss | ssTotal ss > 0 ->
    noEff ed { edFocus = FSearch, edSearchMode = True, edStatus = ""
             , edSearch = Just (S.scrollInto (searchResultsHeight ss ed) ss) }
  _ -> openSearchPanel False ed

-- Walk the visible match rows (respect collapsed groups), wrapping once.
stepResult :: Bool -> Editor -> (Editor, [Effect])
stepResult forward ed = case edSearch ed of
  Just ss | S.staleResults ss -> resumeResults ed
  Just ss ->
    let hits = [i | (i, SRMatch _ _) <- zip [0..] (S.resultRows ss)]
        ordered = if forward then hits else reverse hits
        after i = maybe True (\k -> if forward then i > k else i < k) (S.cursorRowInResults ss)
    in case filter after ordered ++ ordered of
         [] -> noEff ed { edStatus = "No visible workspace matches" }
         i:_ -> searchActivate ed (S.scrollInto (searchResultsHeight ss ed) (S.setCursorResultRow i ss))
  _ -> resumeResults ed

-- Enter/Space on a result row: toggle a file, or open a match.
searchActivate :: Editor -> SearchState -> (Editor, [Effect])
searchActivate original ss
  | S.staleResults ss = resumeResults original
  | otherwise = activateResult (original { edSearch = Just ss }) ss

activateResult :: Editor -> SearchState -> (Editor, [Effect])
activateResult ed ss = case S.selectedRow ss of
  Just (SRFile fi) -> noEff ed { edSearch = Just (S.clampCursor (S.toggleFileCollapsed fi ss)) }
  Just (SRMatch fi mi) ->
    case Seq.lookup fi (ssResults ss) of
      Just fr -> case drop mi (frMatches fr) of
        -- A document match is addressed by unit, not by line: open the reading
        -- view at that page/chapter/sheet and let it find the term there.
        (m : _) | Just (unit, _) <- mUnit m ->
                    let earlier = sum [length (mCols hit) | hit <- take mi (frMatches fr)
                                      , fmap fst (mUnit hit) == Just unit]
                    in openDocMatch (frPath fr) unit (S.searchActiveTerm ss) ed { edPendingOrdinal = earlier }
        (m : _) -> let (c, len) = case mCols m of ((c0, l0) : _) -> (c0, l0); [] -> (0, 0)
                   in openMatch (frPath fr) (mLine m) c len ed
        _ -> noEff ed
      _ -> noEff ed
  Nothing -> noEff ed

-- Delete on a result row: drop that file (or match line) from the results view.
searchDismissSelected :: SearchState -> SearchState
searchDismissSelected ss = case S.selectedRow ss of
  Just (SRFile fi) ->
    let fr = Seq.lookup fi (ssResults ss)
    in S.clampCursor ss { ssResults = Seq.deleteAt fi (ssResults ss)
                        , ssTotal = ssTotal ss - maybe 0 S.fileMatchCount fr }
  Just (SRMatch fi mi) ->
    case Seq.lookup fi (ssResults ss) of
      Just fr | mi < length (frMatches fr) ->
        let lost = length (mCols (frMatches fr !! mi))
            ms'  = dropIndex mi (frMatches fr)
        in S.clampCursor ss
             { ssResults = if null ms' then Seq.deleteAt fi (ssResults ss)
                                       else Seq.adjust (\f -> f { frMatches = ms' }) fi (ssResults ss)
             , ssTotal = ssTotal ss - lost }
      _ -> ss
  Nothing -> ss

dropIndex :: Int -> [a] -> [a]
dropIndex i xs = [ x | (j, x) <- zip [0 ..] xs, j /= i ]

------------------------------------------------------------------------------
-- Search-view mouse handling

handleSearchMouse :: MouseEvent -> Editor -> (Editor, [Effect])
handleSearchMouse me ed = case edSearch ed of
  Nothing -> noEff ed
  Just ss
    -- Shift+wheel / a horizontal wheel pans the (clipped) result snippets.
    | meButton me == MBWheelUp, hasShift (meMods me)
        -> noEff ed { edSearch = Just ss { ssLeft = max 0 (ssLeft ss - 8) } }
    | meButton me == MBWheelDown, hasShift (meMods me)
        -> noEff ed { edSearch = Just ss { ssLeft = min maxPan (ssLeft ss + 8) } }
    | meButton me == MBWheelLeft  -> noEff ed { edSearch = Just ss { ssLeft = max 0 (ssLeft ss - 8) } }
    | meButton me == MBWheelRight -> noEff ed { edSearch = Just ss { ssLeft = min maxPan (ssLeft ss + 8) } }
    | meButton me == MBWheelUp   -> noEff ed { edSearch = Just ss { ssTop = max 0 (ssTop ss - 3) } }
    | meButton me == MBWheelDown ->
        let maxTop = max 0 (length (S.resultRows ss) - 1)
        in noEff ed { edSearch = Just ss { ssTop = min maxTop (ssTop ss + 3) } }
    | not (mePressed me) || meButton me /= MBLeft || meDrag me -> noEff ed
    | otherwise ->
        let (top, left, h, w) = searchRegion (computeLayout ed)
            relRow = meRow me - top
            hls = S.headerLines ss
            hh = length hls
        in if relRow < 0 || relRow >= h then noEff ed
           else if relRow < hh
             then headerClick (hls !! relRow) (meCol me) left w ss ed
             else let k = ssTop ss + (relRow - hh)
                  in if k >= 0 && k < length (S.resultRows ss)
                       then searchActivate ed (S.setCursorResultRow k ss)
                       -- A click on the empty area below the results leaves
                       -- the search view and returns to the document (like
                       -- Esc; the results are kept for next time).
                       else noEff (closeSearchView ed)
  where
    maxPan = 2000   -- snippets are clipped anyway; just bound the pan

-- A click on one of the fixed header lines.
headerClick :: HLine -> Int -> Int -> Int -> SearchState -> Editor -> (Editor, [Effect])
headerClick hl clickCol left w ss ed = case hl of
  HLFind -> case findCtlAt clickCol left w of
    Just CtlCase       -> runSearch ed { edSearch = Just (ss { ssCase = not (ssCase ss) }) }
    Just CtlWord       -> runSearch ed { edSearch = Just (ss { ssWord = not (ssWord ss) }) }
    Just CtlRegex      -> runSearch ed { edSearch = Just (ss { ssRegex = not (ssRegex ss) }) }
    Just CtlDocs       -> runSearch ed { edSearch = Just (ss { ssDocs = not (ssDocs ss) }) }
    Just CtlReplToggle -> noEff ed { edSearch = Just (S.clampCursor ss { ssShowReplace = not (ssShowReplace ss) }) }
    _                  -> focusFieldAt SFFind clickCol left ss ed
  HLReplace  -> if clickReplaceAll clickCol left w
                  then runReplaceAll ed
                  else focusFieldAt SFReplace clickCol left ss ed
  HLInclude  -> focusFieldAt SFInclude clickCol left ss ed
  HLExclude  -> focusFieldAt SFExclude clickCol left ss ed
  _          -> noEff ed

findCtlAt :: Int -> Int -> Int -> Maybe SearchCtl
findCtlAt clickCol left w =
  case [ ctl | (c, s, ctl) <- findLineCtls left w, clickCol >= c, clickCol < c + length s ] of
    (ctl : _) -> Just ctl
    []        -> Nothing

clickReplaceAll :: Int -> Int -> Int -> Bool
clickReplaceAll clickCol left w =
  let start = left + w - length replaceAllLabel
  in clickCol >= start && clickCol < start + length replaceAllLabel

focusFieldAt :: SearchField -> Int -> Int -> SearchState -> Editor -> (Editor, [Effect])
focusFieldAt f clickCol left ss ed =
  let valStart = left + searchFieldValueCol
      cur = max 0 (clickCol - valStart)
      place fld = let n = T.length (sfText fld) in fld { sfCur = min n cur }
      ss1 = S.setCursorField f ss
      ss2 = case f of
              SFFind    -> ss1 { ssFind    = place (ssFind ss1) }
              SFReplace -> ss1 { ssReplace = place (ssReplace ss1) }
              SFInclude -> ss1 { ssInclude = place (ssInclude ss1) }
              SFExclude -> ss1 { ssExclude = place (ssExclude ss1) }
  in noEff ed { edSearch = Just (S.clampCursor ss2) }

------------------------------------------------------------------------------
-- Go to Definition (F12 / Ctrl+Click / Find menu)

-- | Look up where the identifier at @pos@ is defined, across every supported
-- language in the workspace. Opens the picker dialog immediately — seeded from
-- the open documents' (possibly unsaved) buffers — and streams definition
-- sites found on disk into it as the background scan reports them.
goToDefinition :: Pos -> Editor -> (Editor, [Effect])
goToDefinition pos ed
  | isJust (edImage ed) || isJust (edCsv ed) =
      noEff ed { edStatus = "Go to Definition works in text files" }
  | otherwise =
      let (a, b) = wordRangeAt pos (edBuffer ed)
          name = textInRange a b (edBuffer ed)
      in if not (isIdentName name)
           then noEff ed { edStatus = "No identifier here to look up" }
           else
             let gen  = edDefGen ed + 1
                 root = guessRoot ed
                 dp   = D.dpAddItems (defSeedItems name ed) (D.newDefPick gen name root)
             in ( ed { edDefGen = gen, edDefPick = Just dp
                     , edFocus = FDefPick, edMenu = closedMenu, edStatus = "" }
                , [EffFindDefs (DefReq gen name root (openPathsList ed))] )

-- A lookup target must look like an identifier (not a number or punctuation).
isIdentName :: Text -> Bool
isIdentName t = case T.uncons t of
  Just (c, _) -> isAlpha c || c == '_'
  Nothing     -> False

-- Definition sites in the open documents' buffers, so unsaved edits are seen
-- (the background scan skips these paths — they are handed to it as dfSkip).
defSeedItems :: Text -> Editor -> [DefItem]
defSeedItems name ed =
  [ DefItem p ln c l (T.copy (T.take 2000 line))
  | d <- allOpenDocs ed
  , isPlainDoc d
  , Just p  <- [docPath d]
  , Just lg <- [D.langOf p]
  , (ln, line) <- zip [0 ..] (T.lines (bufferToText LF False (docBuffer d)))
  , (c, l) <- take 1 (D.defLineCols lg name line)
  ]

-- | Driver callback: one file's definition sites arrived from the scan.
defFound :: Int -> FileResult -> Editor -> Editor
defFound gen fr ed = case edDefPick ed of
  Just dp | dpGen dp == gen ->
    let items = [ DefItem (frPath fr) (mLine m) c l (mText m)
                | m <- frMatches fr, (c, l) <- take 1 (mCols m) ]
    in ed { edDefPick = Just (D.dpAddItems items dp) }
  _ -> ed

-- | Driver callback: the definition scan finished.
defDone :: Int -> Editor -> Editor
defDone gen ed = case edDefPick ed of
  Just dp | dpGen dp == gen -> ed { edDefPick = Just dp { dpRunning = False } }
  _ -> ed

-- | Geometry of the picker dialog: @(top, left, height, width)@. The list
-- grows with the streamed results up to most of the screen. Shared by the
-- renderer and mouse hit-testing.
defPickGeom :: Editor -> (Int, Int, Int, Int)
defPickGeom ed =
  let (rows, cols) = edSize ed
      n  = maybe 0 (length . dpItems) (edDefPick ed)
      w  = max 40 (min 96 (cols - 4))
      vh = max 1 (min (max 1 n) (max 3 (rows - 9)))
      h  = vh + 3   -- title border row + list + footer + bottom border
      x  = max 0 ((cols - w) `div` 2)
      y  = max 1 ((rows - h) `div` 2)
  in (y, x, h, w)

-- Rows available for the item list inside the picker box.
defPickViewH :: Editor -> Int
defPickViewH ed = let (_, _, h, _) = defPickGeom ed in max 1 (h - 3)

closeDefPick :: Editor -> Editor
closeDefPick ed = ed { edDefPick = Nothing, edFocus = FEdit }

-- Open the selected definition site (via the same pending-jump machinery as a
-- search result, so it works for open, closed and still-loading files).
defPickOpen :: DefPick -> Editor -> (Editor, [Effect])
defPickOpen dp ed = case drop (dpSel dp) (dpItems dp) of
  (it : _) -> openMatch (diPath it) (diLine it) (diCol it) (diLen it) (closeDefPick ed)
  []       -> noEff (closeDefPick ed)   -- Enter with no results dismisses

handleDefPickKey :: Key -> Editor -> (Editor, [Effect])
handleDefPickKey key ed = case edDefPick ed of
  Nothing -> noEff ed { edFocus = FEdit }
  Just dp ->
    let vh = defPickViewH ed
        put d = noEff ed { edDefPick = Just d }
    in case key of
      KEsc           -> noEff (closeDefPick ed)
      KEnter         -> defPickOpen dp ed
      KArrow DUp _   -> put (D.dpMoveSel (-1) vh dp)
      KArrow DDown _ -> put (D.dpMoveSel 1 vh dp)
      KPageUp _      -> put (D.dpMoveSel (negate vh) vh dp)
      KPageDown _    -> put (D.dpMoveSel vh vh dp)
      KHome _        -> put (D.dpSelTo 0 vh dp)
      KEnd _         -> put (D.dpSelTo (length (dpItems dp) - 1) vh dp)
      KMouse me      -> defPickMouse me dp ed
      _              -> noEff ed

-- Wheel scrolls the list, a click on a row opens that site, a click anywhere
-- off the box dismisses the picker (like the single-button dialogs).
defPickMouse :: MouseEvent -> DefPick -> Editor -> (Editor, [Effect])
defPickMouse me dp ed
  | meButton me == MBWheelUp   = scrollBy (-3)
  | meButton me == MBWheelDown = scrollBy 3
  | not (mePressed me) || meButton me /= MBLeft || meDrag me = noEff ed
  | insideList =
      let k = dpTop dp + (meRow me - listTop)
      in if k < length (dpItems dp)
           then defPickOpen dp { dpSel = k } ed
           else noEff ed
  | insideBox = noEff ed
  | otherwise = noEff (closeDefPick ed)
  where
    (y, x, h, w) = defPickGeom ed
    vh = max 1 (h - 3)
    listTop = y + 1
    insideBox  = meRow me >= y && meRow me < y + h && meCol me >= x && meCol me < x + w
    insideList = insideBox && meRow me >= listTop && meRow me < listTop + vh
    scrollBy d =
      let maxTop = max 0 (length (dpItems dp) - vh)
      in noEff ed { edDefPick = Just dp { dpTop = max 0 (min maxTop (dpTop dp + d)) } }

handleCompleteKey :: Key -> Complete -> Editor -> (Editor, [Effect])
handleCompleteKey key cp ed = case key of
  KEsc           -> noEff (closeComplete ed)
  KEnter         -> accept
  KTab           -> accept
  KArrow DUp _   -> noEff (moveSel (-1))
  KArrow DDown _ -> noEff (moveSel 1)
  KCtrlChar ' '  -> noEff (moveSel 1)          -- repeat Ctrl+Space cycles
  KChar ch | isWordCh ch -> noEff (renarrowComplete (typeChar ch ed))
  KBackspace     -> noEff (renarrowComplete (backspace ed))
  KMouse me      -> completeMouse me cp ed
  -- Anything else dismisses the popup and applies as a normal key.
  _              -> handleEditKey key (closeComplete ed)
  where
    accept = case drop (cpSel cp) (cpItems cp) of
      (w : _) -> noEff (acceptWord (cpStart cp) w ed)
      []      -> noEff (closeComplete ed)
    moveSel d =
      let n = length (cpItems cp)
          sel = (cpSel cp + d + n) `mod` max 1 n
          vh = min completeVisRows n
          top | sel < cpTop cp = sel
              | sel >= cpTop cp + vh = sel - vh + 1
              | otherwise = cpTop cp
      in ed { edComplete = Just cp { cpSel = sel, cpTop = top } }

completeMouse :: MouseEvent -> Complete -> Editor -> (Editor, [Effect])
completeMouse me cp ed
  | meButton me == MBWheelUp || meButton me == MBWheelDown =
      let d = if meButton me == MBWheelUp then -3 else 3
          n = length (cpItems cp)
          vh = min completeVisRows n
          maxTop = max 0 (n - vh)
      in noEff ed { edComplete = Just cp { cpTop = max 0 (min maxTop (cpTop cp + d)) } }
  | mePressed me && not (meDrag me) && meButton me == MBLeft =
      let (y, x, h, w) = completeGeom ed cp
          inside = meRow me >= y && meRow me < y + h && meCol me >= x && meCol me < x + w
          k = cpTop cp + (meRow me - y)
      in if inside && k < length (cpItems cp)
           then noEff (acceptWord (cpStart cp) (cpItems cp !! k) ed)
           else handleEditKey (KMouse me) (closeComplete ed)
  | otherwise = noEff ed

handleCsvKey :: Key -> CsvView -> Editor -> (Editor, [Effect])
handleCsvKey key v ed
  | isJust (edSheets ed) = handleSheetKey key v ed
  | edReadOnly ed        = handleCsvReadOnly key v ed
  | Csv.isEditing v      = handleCsvEdit key v ed
  | otherwise            = handleCsvNav key v ed

-- | Keys in the table view of a read-only document (a read-only file,
-- @cmd | cmedit -@'s table): navigation, selection, copy, find and the
-- drags are 'handleCsvNav''s; every key that would change a cell is
-- swallowed with a note, as in a workbook ('handleSheetKey'). A cell edit
-- somehow open (a double click starts one) is dropped. The menus are
-- pruned of the same ('csvReadOnlyDisabled') and 'runAction' refuses them.
handleCsvReadOnly :: Key -> CsvView -> Editor -> (Editor, [Effect])
handleCsvReadOnly key v0 ed0 =
  let v = if Csv.isEditing v0 then Csv.cancelEdit v0 else v0
      ed = if Csv.isEditing v0 then csvPut v ed0 else ed0
      readOnlyNote = noEff ed { edStatus = "File is read-only" }
  in case key of
       KChar _         -> readOnlyNote
       KEnter          -> readOnlyNote
       KModEnter       -> readOnlyNote
       KBackspace      -> readOnlyNote
       KDelete _       -> readOnlyNote
       KPaste _        -> readOnlyNote
       KFn 2 _         -> readOnlyNote
       KAltChar '\DEL' -> readOnlyNote           -- delete column
       KCtrlChar 'x'   -> readOnlyNote
       KCtrlChar 'v'   -> readOnlyNote
       KCtrlChar 'z'   -> readOnlyNote
       KCtrlChar 'y'   -> readOnlyNote
       KArrow _ m | hasAlt m -> readOnlyNote      -- Alt+arrows insert/delete rows and columns
       KMouse _ ->
         -- a double click would open the cell for editing
         let (ed1, effs) = handleCsvNav key v ed
         in case edCsv ed1 of
              Just v1 | Csv.isEditing v1 -> (csvPut (Csv.cancelEdit v1) ed1, effs)
              _ -> (ed1, effs)
       _ -> handleCsvNav key v ed

-- | Keys in an open workbook's grid ("Cmedit.Xlsx").
--
-- The grid /is/ the CSV table view, so navigation, selection, copy, the column
-- drags and both scroll bars come from 'handleCsvNav' unchanged. What this
-- adds is the two things a workbook needs and a CSV file does not: sheets to
-- turn (@[@ and @]@, as the PDF view turns pages), and a read-only wall in
-- front of every key that would change a cell — swallowed with a note rather
-- than left to appear to work on a grid that can never be written back.
handleSheetKey :: Key -> CsvView -> Editor -> (Editor, [Effect])
handleSheetKey key v ed = case key of
  KChar '['       -> sheet (-1)
  KChar ']'       -> sheet 1
  -- Editing.
  KChar _         -> readOnlyNote
  KEnter          -> readOnlyNote
  KModEnter       -> readOnlyNote
  KBackspace      -> readOnlyNote
  KDelete _       -> readOnlyNote
  KPaste _        -> readOnlyNote
  KFn 2 _         -> readOnlyNote
  KAltChar '\DEL' -> readOnlyNote           -- delete column
  KCtrlChar 'x'   -> readOnlyNote
  KCtrlChar 'v'   -> readOnlyNote
  KCtrlChar 'z'   -> readOnlyNote
  KCtrlChar 'y'   -> readOnlyNote
  KCtrlChar 'g'   -> runAction MAGoToLine ed -- "Go to Sheet", in this view
  KCtrlChar 's'   -> runAction MASave ed     -- refused, and says why
  KArrow _ m | hasAlt m -> readOnlyNote      -- Alt+arrows insert/delete rows and columns
  _               -> handleCsvNav key v ed
  where
    sheet d = case edSheets ed of
      Just wb -> noEff (goToSheetIn (Xlsx.wbIdx wb + d) (csvPut v ed))
      Nothing -> noEff ed
    readOnlyNote = noEff ed { edStatus = T.pack (containerRefusal ed) }

handleCsvNav :: Key -> CsvView -> Editor -> (Editor, [Effect])
handleCsvNav key v ed = case key of
  KCtrlChar 'q' -> runAction MAExit ed
  KCtrlChar 's' -> save ed
  KCtrlShiftChar 's' -> runAction MASaveAs ed   -- (the read-only note and the hint bar name this key)
  KCtrlChar 'o' -> runAction MAOpen ed
  KCtrlChar 'n' -> runAction MANew ed
  KCtrlChar 'p' -> runAction MAQuickOpen ed
  KCtrlChar 'w' -> runAction MACloseFile ed
  KFn 10 _      -> noEff (enterMenu ed)
  KFn 1 _       -> runAction MAHelp ed
  KCtrlChar 'f' -> runAction MAFind ed
  KCtrlChar 'r' -> runAction MAReplace ed  -- shows a "use text mode" message in table view
  KCtrlChar 'b' -> runAction MAToggleExplorer ed
  KFn 3 m | hasShift m -> runAction MAFindPrev ed
          | otherwise  -> runAction MAFindNext ed
  KFn 4 _ -> runAction MAFindInFiles ed
  KFn 6 _ -> runAction MAReplaceInFiles ed
  KFn 8 m -> runAction (if hasShift m then MAPrevProblem else MANextProblem) ed
  KCtrlChar 'z' -> noEff (csvModUndo (Csv.undo v) ed)
  KCtrlChar 'y' -> noEff (csvModUndo (Csv.redo v) ed)
  -- Copy/cut use the rectangular selection (a mini-CSV) or just the cell.
  KCtrlChar 'c' -> (csvPut v ed, [EffCopy (Csv.copyText v)])
  KCtrlChar 'x' -> (csvMod (Csv.clearSelCells v) ed, [EffCopy (Csv.copyText v)])
  KCtrlChar 'v' -> (csvPut v ed, [EffPaste])
  -- Shift+nav grows a rectangular selection; plain/ctrl nav collapses it.
  KArrow d m | hasAlt m, d `elem` [DLeft,DRight], not (hasShift m) -> handleEditKey key ed
             | hasAlt m  -> noEff (csvStruct d (Csv.clearSel v) ed)
             | hasCtrl m -> noEff (nav m (csvJump d))
             | otherwise -> noEff (nav m (Csv.moveCursor d))
  KTab          -> noEff (csvPut (Csv.clearSel (Csv.nextCellTab False v)) ed)
  KBackTab      -> noEff (csvPut (Csv.clearSel (Csv.nextCellTab True v)) ed)
  KHome m | hasCtrl m -> noEff (nav m (Csv.moveToTop . Csv.moveToHomeRow))
          | otherwise -> noEff (nav m Csv.moveToHomeRow)
  KEnd m  | hasCtrl m -> noEff (nav m (Csv.moveToBottom . Csv.moveToEndRow))
          | otherwise -> noEff (nav m Csv.moveToEndRow)
  KPageUp m     -> noEff (nav m (Csv.pageMove (negate (csvPageSize ed))))
  KPageDown m   -> noEff (nav m (Csv.pageMove (csvPageSize ed)))
  KEnter        -> noEff (csvPut (Csv.beginEdit v) ed)
  KModEnter    -> noEff (csvPut (Csv.beginEdit v) ed)
  KFn 2 _       -> noEff (csvPut (Csv.beginEdit v) ed)
  KDelete m | hasCtrl m -> noEff (csvMod (Csv.clearSel (Csv.deleteRow v)) ed)
            | otherwise -> noEff (csvMod (Csv.clearSelCells v) ed)   -- clear selected cell(s)
  KBackspace    -> noEff (csvMod (Csv.clearSelCells v) ed)
  KAltChar '\DEL' -> noEff (csvMod (Csv.clearSel (Csv.deleteCol v)) ed)  -- Alt+Backspace: delete column
  KChar ch      -> noEff (csvMod (Csv.beginEditFresh ch v) ed)   -- typing changes the cell now
  KAltChar c    -> handleAlt c ed
  KMouse me     -> noEff (csvMouse me v ed)
  KEsc          -> noEff ((csvPut (Csv.clearSel v) ed) { edStatus = "" })
  _             -> noEff ed
  where
    -- Apply a movement, extending the selection with Shift, else collapsing it.
    nav m move = csvPut (if hasShift m then Csv.withSel move v else Csv.clearSel (move v)) ed

handleCsvEdit :: Key -> CsvView -> Editor -> (Editor, [Effect])
handleCsvEdit key v ed = case key of
  KEsc           -> noEff (csvPut (Csv.cancelEdit v) ed)
  KEnter         -> noEff (csvMod (Csv.moveCursor DDown (Csv.commitEdit v)) ed)
  KModEnter     -> noEff (csvMod (Csv.editInsert '\n' v) ed)   -- newline within the cell
  KTab           -> noEff (csvMod (Csv.nextCellTab False (Csv.commitEdit v)) ed)
  KBackTab       -> noEff (csvMod (Csv.nextCellTab True (Csv.commitEdit v)) ed)
  -- Within a multi-line cell, Up/Down move between its lines; at the top/bottom
  -- line they commit and move to the cell above/below.
  KArrow DUp _   -> case Csv.editLineUp v of
                      Just v' -> noEff (csvPut v' ed)
                      Nothing -> noEff (csvMod (Csv.moveCursor DUp (Csv.commitEdit v)) ed)
  KArrow DDown _ -> case Csv.editLineDown v of
                      Just v' -> noEff (csvPut v' ed)
                      Nothing -> noEff (csvMod (Csv.moveCursor DDown (Csv.commitEdit v)) ed)
  KArrow DLeft _ -> noEff (csvPut (Csv.editLeft v) ed)
  KArrow DRight _ -> noEff (csvPut (Csv.editRight v) ed)
  KHome _        -> noEff (csvPut (Csv.editHome v) ed)
  KEnd _         -> noEff (csvPut (Csv.editEnd v) ed)
  KBackspace     -> noEff (csvMod (Csv.editBackspace v) ed)
  KDelete _      -> noEff (csvMod (Csv.editDelete v) ed)
  KChar ch       -> noEff (csvMod (Csv.editInsert ch v) ed)
  KPaste s       -> noEff (csvMod (T.foldl' (\vv c -> if c == '\n' then vv else Csv.editInsert c vv) v s) ed)
  -- Global shortcuts still work mid-edit; the grid is already live, so a save
  -- captures the in-progress edit even without pressing Enter first.
  KFn 10 _       -> noEff (enterMenu ed)
  KCtrlChar 's'  -> save ed
  KCtrlChar 'q'  -> runAction MAExit ed
  KCtrlChar 'w'  -> runAction MACloseFile ed
  KCtrlChar 'b'  -> runAction MAToggleExplorer ed
  KAltChar c     -> handleAlt c ed        -- Alt+T toggle / Alt+letter menus (grid is live)
  KMouse me      -> noEff (csvMouse me v ed)
  _              -> noEff ed

-- Map a mouse click to a cell.
csvMouse :: MouseEvent -> CsvView -> Editor -> Editor
csvMouse me v ed
  -- Shift+wheel / a horizontal wheel steps the cell cursor across columns.
  | meButton me == MBWheelUp, hasShift (meMods me)   = csvPut (Csv.clearSel (Csv.moveCursor DLeft v)) ed
  | meButton me == MBWheelDown, hasShift (meMods me) = csvPut (Csv.clearSel (Csv.moveCursor DRight v)) ed
  | meButton me == MBWheelLeft  = csvPut (Csv.clearSel (Csv.moveCursor DLeft v)) ed
  | meButton me == MBWheelRight = csvPut (Csv.clearSel (Csv.moveCursor DRight v)) ed
  | meButton me == MBWheelUp   = csvPut (Csv.pageMove (-3) v) ed
  | meButton me == MBWheelDown = csvPut (Csv.pageMove 3 v) ed
  -- A press on a column border in the header row grabs it for a width drag
  -- (like the explorer divider); a double-click there re-fits the column.
  | mePressed me && meButton me == MBLeft && not (meDrag me)
  , let lo0 = computeLayout ed
  , meRow me == loTextTop lo0
  , Just c <- csvBorderColAt v (meCol me - loContentLeft lo0) =
      if meClicks me >= 2
        then (csvPut (Csv.resetColWidth c v) ed)
               { edStatus = T.pack ("Column " ++ Csv.colLabel c ++ " width: auto") }
        else ed { edCsvColDrag = Just c }
  -- A press on a tall row's gutter handle grabs it for a height drag; a
  -- double-click toggles between fully expanded (as far as the screen
  -- allows) and the automatic, capped height.
  | mePressed me && meButton me == MBLeft && not (meDrag me)
  , Just (r, sl) <- csvRowMarkerAt ed v (meRow me) (meCol me) =
      if meClicks me >= 2
        then if Csv.rowHeight v r > Csv.autoRowHeight v r
          then (csvPut (Csv.resetRowHeight r v) ed)
                 { edStatus = T.pack ("Row " ++ show (r + 1) ++ " height: auto") }
          else let lo = computeLayout ed
                   room = loTextTop lo + loTextHeight lo - sl
                   v' = Csv.setRowHeight r (min (Csv.rowLineCount v r) room) v
               in (csvPut v' ed) { edStatus = rowHeightMsg v' r }
        else ed { edCsvRowDrag = Just r }
  | mePressed me && meButton me == MBLeft =
      let lo = computeLayout ed
          cl = loContentLeft lo
          gut = csvGutterWidthFor v
          top = loTextTop lo + 1
          off = meRow me - top
          frozen = edFreezeHeader ed && Csv.nRows v > 0
          h0 = if frozen then Csv.rowHeight v 0 else 0
          row | frozen && off < h0 = 0                              -- clicked the pinned row
              | otherwise          = Csv.rowAtLineOffset v (off - h0)
          col   = csvColAtX v gut (meCol me - cl)
          valid = meRow me >= top && meRow me < loTextTop lo + loTextHeight lo
                    && meCol me >= cl + gut && row < Csv.nRows v
      in if not valid then ed
         else if meDrag me
           then csvPut (Csv.withSel (Csv.setCursor row col) v) ed     -- drag grows the selection
           else let v' = Csv.clearSel (Csv.setCursor row col (Csv.commitEdit v))
                in csvPut (if meClicks me >= 2 then Csv.beginEdit v' else v') ed  -- double-click edits
  | otherwise = ed

-- Resize the grabbed column from a header-border drag. The width follows the
-- pointer directly (border x − column start x); 'csvPut' is deliberately not
-- called per move so the horizontal scroll can't shift under the pointer —
-- the release re-clamps the scroll around the final geometry.
csvColDragMove :: MouseEvent -> Int -> Editor -> Editor
csvColDragMove me c ed = case edCsv ed of
  Nothing -> ed { edCsvColDrag = Nothing }
  Just v
    | not (mePressed me) -> (csvPut v ed) { edCsvColDrag = Nothing }
    | otherwise -> case csvColStartX v c of
        Nothing -> ed { edCsvColDrag = Nothing }        -- column scrolled away
        Just x0 ->
          let lo = computeLayout ed
              v' = Csv.setColWidth c (meCol me - (loContentLeft lo + x0)) v
              w' = Csv.columnWidths v' !! c
          in ed { edCsv = Just v'
                , edStatus = T.pack ("Column " ++ Csv.colLabel c ++ " width: " ++ show w') }

-- Resize the grabbed row from a gutter-handle drag: the handle follows the
-- pointer, so the height is (pointer row − the row's first line + 1), clamped
-- to the data area and, by 'Csv.rowHeight', to the row's content. As with the
-- column drag, 'csvPut' waits for the release so the vertical scroll can't
-- move the row out from under the pointer mid-drag.
csvRowDragMove :: MouseEvent -> Int -> Editor -> Editor
csvRowDragMove me r ed = case edCsv ed of
  Nothing -> ed { edCsvRowDrag = Nothing }
  Just v
    -- Released back at the automatic height: drop the override rather than
    -- keep one that says nothing.
    | not (mePressed me) ->
        let v' = if Csv.rowHeight v r <= Csv.autoRowHeight v r then Csv.resetRowHeight r v else v
        in (csvPut v' ed) { edCsvRowDrag = Nothing }
    | otherwise ->
        let lo = computeLayout ed
        in case find (\(r', _, _) -> r' == r) (csvRowLayout (edFreezeHeader ed) v lo) of
             Nothing -> ed { edCsvRowDrag = Nothing }       -- row scrolled away
             Just (_, sl, _) ->
               let dataEnd = loTextTop lo + loTextHeight lo
                   h  = max 1 (min (dataEnd - sl) (meRow me - sl + 1))
                   v' = Csv.setRowHeight r h v
               in ed { edCsv = Just v', edStatus = rowHeightMsg v' r }

-- "Row 7 height: 5 of 12 lines" — the status line while sizing a row.
rowHeightMsg :: CsvView -> Int -> Text
rowHeightMsg v r = T.pack ("Row " ++ show (r + 1) ++ " height: " ++ show (Csv.rowHeight v r)
                           ++ " of " ++ show (Csv.rowLineCount v r) ++ " lines")

-- Which column index a screen x falls in, given the gutter width. The
-- accumulator starts at -csvXOff so a click in the partially clipped leftmost
-- column still resolves to that column.
csvColAtX :: CsvView -> Int -> Int -> Int
csvColAtX v gut x =
  let ws = Csv.columnWidths v
      go c acc
        | c >= length ws = max 0 (length ws - 1)
        | x < gut + acc + (ws !! c) + 1 = c
        | otherwise = go (c + 1) (acc + (ws !! c) + 1)
  in go (csvLeft v) (negate (csvXOff v))

------------------------------------------------------------------------------
-- Quick open key handling (kept in the hub: picking a command runs runAction)

------------------------------------------------------------------------------
-- Quick open (Ctrl+P / File ▸ Go to File…)

cycleWindow :: Int -> Editor -> (Editor, [Effect])
cycleWindow delta ed
  | fileCount ed <= 1 = noEff ed { edStatus = "No other open files" }
  | otherwise = runAction (MASwitchFile ((fileIndex ed - 1 + delta) `mod` fileCount ed)) ed

-- The direct toggle normally needs just one lookup. Avoid building
-- labels and sorting every other document to retrieve a single index.
lastWindow :: Editor -> Maybe Int
lastWindow ed =
  let docs = otherWindows ed
      lookupKey key = fst <$> find (\(_,d) -> windowKey (docPath d) (docDocId d) == key) docs
  in case mapMaybe lookupKey (toList (edWindowTrail ed)) of
       i:_ -> Just i
       [] -> fst <$> listToMaybe docs

otherWindows :: Editor -> [(Int,Document)]
otherWindows ed =
  let !active = fileIndex ed - 1
  in [(i,d) | (i,d) <- zip [0..] (allOpenDocs ed), i /= active]

switchRows :: Editor -> [(Text, MenuAction)]
switchRows ed =
  let trail = toList (edWindowTrail ed)
      order (_,d) = fromMaybe maxNavStops (findIndex (== windowKey (docPath d) (docDocId d)) trail)
      docs = otherWindows ed
      icon d | isJust (docDirView d) = "▸ "
             | isJust (docCsv d) = "▦ "
             | isJust (docImage d) = "◩ "
             | isJust (docPdf d) || isJust (docRtf d) = "¶ "
             | otherwise = "≡ "
      parent d = maybe (maybe "" (takeDirectory . dvPath) (docDirView d)) takeDirectory (docPath d)
      label i d = T.pack ((if docModified d then "● " else "  ") ++ icon d ++ docName d
                      ++ "  " ++ parent d ++ "  #" ++ show (i+1))
  in [(label i d, MASwitchFile i) | (i,d) <- sortBy (comparing order) docs]

openSwitcher :: Editor -> (Editor, [Effect])
openSwitcher ed = case switchRows ed of
  [] -> noEff ed { edStatus = "No other open files" }
  rows ->
    let qo = Q.newQuickOpen (-2) "" [] rows
    in noEff ed { edQuickOpen = Just (Q.qoRescore qo { qoWindows = True, qoRunning = False })
                , edFocus = FQuickOpen, edMenu = closedMenu, edStatus = "" }

-- | Open (or toggle away) the fuzzy go-to-file picker over the workspace.
openQuickOpen :: Editor -> (Editor, [Effect])
openQuickOpen ed
  | isJust (edQuickOpen ed), edFocus ed == FQuickOpen = noEff (closeQuickOpen ed)
  | otherwise =
      let gen = edQuickGen ed + 1
          root = guessRoot ed
      in ( ed { edQuickGen = gen
                          , edQuickOpen = Just (Q.newQuickOpen gen root [] (paletteCommands ed))
                          , edFocus = FQuickOpen, edMenu = closedMenu, edStatus = "" }
         , [EffQuickOpen gen root] )

-- | Ctrl+Shift+P / Help ▸ Command Palette: quick open pre-seeded with the
-- @>@ prefix, so it starts in command mode.
openPalette :: Editor -> (Editor, [Effect])
openPalette ed =
  let qo = Q.newQuickOpen (-1) (guessRoot ed) [] (paletteCommands ed)
  in noEff ed { edQuickOpen = Just (Q.qoEditField (S.fieldInsert '>') qo { qoRunning = False })
              , edFocus = FQuickOpen, edMenu = closedMenu, edStatus = "" }

-- | Every command reachable from the menus, as searchable palette rows:
-- "Menu: Item (accel)". Built from 'entriesFor', so context pruning and the
-- dynamic labels (line endings, theme, recents…) carry over.
paletteCommands :: Editor -> [(Text, MenuAction)]
paletteCommands ed =
  [ (row, act)
  | (mi, m) <- zip [0 ..] menuBar
  , MEItem lbl accel act <- entriesFor ed mi
  , act `notElem` [MANop, MAQuickOpen, MAPalette]   -- opening the palette from itself is noise
  , let title = menuTitleDisp m
        disp  = fst (parseMnemonic lbl)
        row   = title <> ": " <> disp
                  <> (if T.null accel then "" else "  (" <> accel <> ")")
  ]

-- Open the selected match (through EffOpen, so already-open files switch and
-- the recents cursor restore applies) — or, in command mode, run the picked
-- menu action.
quickOpenPick :: QuickOpen -> Editor -> (Editor, [Effect])
quickOpenPick qo ed
  | Q.qoCommandMode qo = case Q.qoPickedCommand qo of
      Just act -> runAction act (closeQuickOpen ed)
      Nothing  -> noEff (closeQuickOpen ed)
quickOpenPick qo ed = case drop (qoSel qo) (qoMatches qo) of
  ((_, rel, _) : _) ->
    let p = qoRoot qo ++ "/" ++ T.unpack rel
    in (pushNavIfFar (Just p) origin (closeQuickOpen ed), [EffOpen p])
  [] -> noEff (closeQuickOpen ed)

handleQuickOpenKey :: Key -> Editor -> (Editor, [Effect])
handleQuickOpenKey key ed = case edQuickOpen ed of
  Nothing -> noEff ed { edFocus = contentFocus ed }
  Just qo ->
    let vh = quickOpenViewH ed
        put q = noEff ed { edQuickOpen = Just q }
        edit f =
          let next = Q.qoEditField f qo
              gen = edQuickGen ed + 1
          in if qoGen qo == -1 && not (Q.qoCommandMode next)
             then (ed { edQuickGen = gen, edQuickOpen = Just next { qoRunning = True, qoGen = gen } }
                  , [EffQuickOpen gen (qoRoot qo)])
             else put next
    in case key of
      KCtrlTab | qoWindows qo -> put (Q.qoSelTo ((qoSel qo + 1) `mod` max 1 (length (qoMatches qo))) vh qo)
      KEsc            -> noEff (closeQuickOpen ed)
      KCtrlChar 'p'   -> noEff (closeQuickOpen ed)          -- Ctrl+P toggles
      KEnter          -> quickOpenPick qo ed
      KArrow DUp _    -> put (Q.qoMoveSel (-1) vh qo)
      KArrow DDown _  -> put (Q.qoMoveSel 1 vh qo)
      KPageUp _       -> put (Q.qoMoveSel (negate vh) vh qo)
      KPageDown _     -> put (Q.qoMoveSel vh vh qo)
      KArrow DLeft _  -> put qo { qoField = S.fieldLeft (qoField qo) }
      KArrow DRight _ -> put qo { qoField = S.fieldRight (qoField qo) }
      KHome _         -> put qo { qoField = S.fieldHome (qoField qo) }
      KEnd _          -> put qo { qoField = S.fieldEnd (qoField qo) }
      KBackspace      -> edit S.fieldBackspace
      KCtrlChar 'h'   -> edit S.fieldDeleteWordLeft
      KDelete _       -> edit S.fieldDelete
      KChar c         -> edit (S.fieldInsert c)
      KPaste s        -> edit (\f -> foldl (flip S.fieldInsert) f (filter (/= '\n') (T.unpack s)))
      KMouse me       -> quickOpenMouse me qo ed
      _               -> noEff ed

-- Wheel scrolls, a click on a row opens it, a click on the box focuses it,
-- and a click anywhere off the box dismisses (like the definition picker).
quickOpenMouse :: MouseEvent -> QuickOpen -> Editor -> (Editor, [Effect])
quickOpenMouse me qo ed
  | meButton me == MBWheelUp   = scrollBy (-3)
  | meButton me == MBWheelDown = scrollBy 3
  | not (mePressed me) || meButton me /= MBLeft || meDrag me = noEff ed
  | insideList =
      let k = qoTop qo + (meRow me - listTop)
      in if k < length (qoMatches qo)
           then quickOpenPick qo { qoSel = k } ed
           else noEff ed
  | insideBox = noEff ed
  | otherwise = noEff (closeQuickOpen ed)
  where
    (y, x, h, w) = quickOpenGeom ed
    vh = max 1 (h - 4)
    listTop = y + 2
    insideBox  = meRow me >= y && meRow me < y + h && meCol me >= x && meCol me < x + w
    insideList = insideBox && meRow me >= listTop && meRow me < listTop + vh
    scrollBy d =
      let maxTop = max 0 (length (qoMatches qo) - vh)
      in noEff ed { edQuickOpen = Just qo { qoTop = max 0 (min maxTop (qoTop qo + d)) } }

