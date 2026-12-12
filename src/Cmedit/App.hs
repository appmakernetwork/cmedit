{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | The IO driver: terminal setup/teardown, a threaded input reader, a
-- SIGWINCH-driven resize, the main event loop, and turning 'Effect's into
-- real-world actions (clipboard, files). The pure model lives in
-- "Cmedit.Editor"; this module is the thin shell around it.
module Cmedit.App
  ( run
  , runGui
  , termGfxFirstId
  , termGfxLastId
  , convertFiles
    -- * Exposed for testing
  , convertPath
  , abbreviateHome
  , detectLinters
  , asyncThresholdFor
  , streamPng
  , LoadOutcome(..)
  , readDocxModel
  , decodePageImages
  , planDecode
  , imageHeaderDims
  , fallbackRequest
  , fallbackCandidates
  , maxPagePictures
  , DeleteOutcome(..)
  , deleteOnePath
  , formatDeleteReport
  , dirListGenCurrent
  , shouldRevealAfterList
  , planFileOp
  , previewEnvFor
  , docPreviewText
  ) where

import Control.Concurrent (ThreadId, forkIO, forkOn, getNumCapabilities, killThread, myThreadId)
import Control.Concurrent.MVar (MVar, newMVar, newEmptyMVar, modifyMVar, modifyMVar_, readMVar, tryPutMVar, putMVar, takeMVar)
import Control.Concurrent.STM
import GHC.Conc (getNumProcessors, setNumCapabilities)
import Control.Exception (AsyncException(..), ErrorCall, SomeException, SomeAsyncException, fromException, evaluate, bracket, bracket_, catch, finally, handle, mask_, throwIO, try)
import Control.Applicative ((<|>))
import Control.Monad (filterM, foldM, forM, forM_, unless, void, when)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Lazy as BL
import Cmedit.ChromeGfx (renderTools, withPixelMenu, modalFrame)
import Data.ByteString.Builder (Builder, toLazyByteString, byteString, char7, hPutBuilder)
import Data.Foldable (toList, foldl')
import Data.IORef
import Data.List (dropWhileEnd, isPrefixOf, isSuffixOf, nub, sort, sortOn)
import Data.Containers.ListUtils (nubOrd)
import Data.Ord (Down(..))
import qualified Data.Map.Strict as M
import qualified Data.Sequence as Seq
import qualified Data.IntMap.Strict as IM
import Data.Maybe (catMaybes, fromMaybe, isJust, isNothing, listToMaybe, mapMaybe)
import Data.Time.Clock (NominalDiffTime, UTCTime, diffUTCTime, getCurrentTime)
import Data.Time.Calendar (Day)
import Data.Time.LocalTime (getTimeZone, timeZoneMinutes)
import qualified Data.Set as Set
import Data.Word (Word8)
import Data.Array.Unboxed (UArray)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.Encoding.Error as TEE
import qualified Data.Text.IO as TIO
import GHC.Clock (getMonotonicTime)
import GHC.Stats
import Text.Printf (printf)
import Text.Read (readMaybe)
import System.Directory
  ( XdgDirectory(XdgCache)
  , canonicalizePath, copyFile, createDirectory, createDirectoryIfMissing, doesDirectoryExist, doesFileExist, doesPathExist
  , findExecutable, getCurrentDirectory, getFileSize, getHomeDirectory
  , getModificationTime, getPermissions, readable, searchable
  , getXdgDirectory, listDirectory, pathIsSymbolicLink
  , removeDirectoryRecursive, removeFile, renameDirectory, renameFile, renamePath )
import System.FilePath ((</>), isPathSeparator, makeRelative, takeDirectory, takeExtension, takeFileName)
import System.Exit (exitFailure)
import System.IO
import System.IO.Error (isDoesNotExistError, isPermissionError, isAlreadyExistsError, isFullError, mkIOError, alreadyExistsErrorType, doesNotExistErrorType, ioeGetErrorType, ioeGetErrorString)
import GHC.IO.Exception (IOErrorType(InvalidArgument, InappropriateType))
import System.Process
  ( CreateProcess(..), StdStream(CreatePipe), proc
  , terminateProcess, waitForProcess, withCreateProcess )
import System.Mem (performMajorGC)
import System.Timeout (timeout)

import Cmedit.About (aboutTickUs)
import Cmedit.Ansi
import Cmedit.Browser (Browser(..), FileNode(..))
import qualified Cmedit.Browser as Br
import Cmedit.Caps
import Cmedit.Clipboard
import Cmedit.ConfigFile
  ( RecentEntry(..), ThemeName(..), loadRecentFile, saveRecentFile
  , loadHistoryFile, saveHistoryFile, configFilePath, updateConfigText
  , Session(..), SessionFile(..), SessionSummary(..), RestorePlan(..), planRestore
  , loadSessionFrom, saveSessionTo, sessionFilePath, sessionsDirPath
  , summarizeSession, newestSession, sessionDirMax, maxSessionFiles )
import Cmedit.Definition (DefReq(..))
import qualified Cmedit.Definition as D
import Cmedit.Deflate (zlibCompressFast)
import Cmedit.Editor
import Cmedit.ReadingFile
import Cmedit.WorkspaceJobs
import Cmedit.EditorSave (Written, finishBatch)
import Cmedit.GitStatus (GitResult(..), GitMarks(..), gitStatusWith, findGit)
import Cmedit.InlineEdit (InlineCommit(..), RenameCheck(..), renameCheck)
import Cmedit.TermTypes (ProcSnapshot, ShellMark(..))
import Cmedit.Gfx
import Cmedit.Image (Image, imgW, imgH, imgPix, sniffImage, decodeFrames, decodeJPEGScaled, decodeJPEGStored, jpegDims, jpegStoredDims, jpegFitScale, scaleRGBA, jpegCostHint, decodePNGParts, pngParRetry, decodeImage, reduceImage)
import System.IO.Unsafe (unsafeInterleaveIO)
import Data.Bits (shiftL, (.|.))
import Cmedit.Jobs (JobTable, newJobTable, startJobIn, cancelJobIn, runningJob, forkBackground)
import Cmedit.JxlPar (workerCap)
import Cmedit.FontProvider (FontProvider, newFontProvider, startFontDiscovery, providerFiles, facesForQueries, fontFor, fontForClass, allocFaceKey)
import Cmedit.Font (Font, parseFont, fontFamily, fontBold, fontWeight, fontItalic, fontItalicAngle, fontNumGlyphs, glyphForChar)
import qualified Cmedit.PdfRender as PR
import qualified Cmedit.PdfObj as PO
import Cmedit.Raster (RenderStats(..))
import Cmedit.Scene (Scene(..), Cmd)
import Cmedit.Svg (SvgEnv(..), defaultSvgEnv, parseSvg, parseSvgText, svgFontQueries, svgExternalRefs, sniffSvg)
import Cmedit.SvgTree (decodeSvgBytes)
import Cmedit.VecView (VecDoc(..), VecKey(..), SceneSize, rasterVec, rasterNoteList, measureScene, imageRGBA, keepPreviousPlacement, vecBudget, vecDims, vecTruncatedText)
import Cmedit.Geom (Rect(..), Pt(..), scaleA, translateA, composeA)
import Cmedit.ImageEdit
  ( AnnoDoc(..), AnnoPrefs(..), AnnoFont(..), LetterFamily(..), Anno(..), Shape(..), Draft(..), BaseImg(..), UndoWork(..), SaveFmt(..)
  , RetouchApplied(..), emptyAnnoDoc, annoPinned, displayItems, annoItemsKey, retouchHardness, retouchSyncPixelsMax, toolIsRetouch, retouchSourcePin
  , annosCmds, cropView, renderLayers, compositeBS, flattenOnto, fontOf, annoNeedsFont
  , hasDraftLayer, hasDraftLayerFor, hasHoverBrush, hoverPreviewSpec, staticDraftLayerCmds, textCaretCmds, hoverLayerCmdGroups
  , draftLayerCmds, brushOutlineCmds, brushSpriteImage, crosshairSpriteImage, clipHoverPlace
  , cropRGBA, rgbaHasTransparent, hoverCellBoxes, mergeCellBoxes
  , retouchStrokePreviewTiles, retouchPatchPreviewTiles, pendingRetouchCmds
  , applyRetouchOnPresented, applyPatchToBaseWith, applyTurnToBaseWith
  , presentedCmds, presentedTilesFor, presentedTileRect, presentedTile, assembleRegion )
import Cmedit.ImageCrop (Frame(..), cropOutSize, rotateCrop)
import Cmedit.ImageRetouch
  ( Brush(..), Patch(..), RetouchOp(..), LiveClonePreview, maxBrushRadius
  , PixelSource(..), imagePixelSource, clonePreviewFrom, newLiveClonePreviewFrom
  , extendLiveClonePreview, liveClonePreviewPatch, liveClonePreviewScale, liveClonePreviewBytes )
import qualified Cmedit.ImageTransform as IT
import Cmedit.ImageEncode (encodePng, encodeJpeg, defaultJpegQuality)
import Cmedit.PageStrip (StripGeom(..), Piece(..), TileKey(..), TileBits(..), HlRect(..))
import qualified Cmedit.PageStrip as St
import Cmedit.Pager (PagerDoc(..))
import Cmedit.DirOverlay (DirDrv(..), newDirDrv, ThumbKey, dirThumbWants, dirThumbArrived, dirOverlay, padCentre, qlCached, qlArrived, qlSession)
import Cmedit.TextOverlay (TextDrv(..), newTextDrv, textFontWanted, loadTextFaces, textOverlayFrame)
import Cmedit.TextStrip (TextFaceSet(..), builtinTextFaces)
import Cmedit.FineFont (fineFont, fineBoldFont, fineItalicFont, fineBoldItalicFont)
import Cmedit.GuiPlatform
  ( GuiBackend(..), GuiRawEvent(..), guiSupported, guiOpen, guiClose
  , guiGetSize, guiSetTitle, guiPresentRect, guiPollEvent )
import Cmedit.GuiSurface
  ( GuiSurfaceState, emptyGuiSurfaceState, renderGuiWithRaster, GuiRaster(..), RasterKey(..), guiEventToKey )
import Cmedit.DirView (DirEntry(..), Grid(..), dvShown, maxDirEntries)
import qualified Cmedit.DirView as DV
import Cmedit.DirNav (DirResolve(..), ResolveFor(..))
import qualified Cmedit.FileOps as FO
import qualified Cmedit.FileCopy as FC
import Cmedit.FileCopy (DeleteOutcome(..), deleteOnePath)
import Cmedit.Thumb (Thumb(..), thumbnailFile, resizeRGBA)
import Cmedit.Preview (PreviewEnv(..), ArchiveOpener(..), DocPreview(..), docThumbable, heavyDocThumb, docThumbnail, quickLookLoad)
import Cmedit.QuickLook (QuickLook(..), QLWant(..), QLResult(..))
import qualified Cmedit.QuickLook as QL
import Cmedit.XferEngine (XferDrv(..), XferMsg(..), XferResult(..), XferIO, DownloadReq(..), UploadReq(..), newXferDrv, routeXferReply, xferIOFor, newSessionId, runDownload, runUpload)
import qualified Cmedit.Pager as Pg
import Cmedit.PageGlyph (PageGlyph)
import qualified Cmedit.PageGlyph as PG
import Cmedit.Pdf (PdfDoc(..))
import qualified Cmedit.Pdf as Pdf
import qualified Cmedit.DocText as DocText
import qualified Cmedit.Docx as Docx
import qualified Cmedit.DocModel as DM
import qualified Cmedit.DocLayoutTypes as DL
import qualified Cmedit.DocLayout as DLay
import qualified Cmedit.DocPaint as DPaint
import qualified Cmedit.DocxParse as DParse
import qualified Cmedit.Opc as Opc
import qualified Cmedit.TextShape as TS
import qualified Cmedit.FontSys as FS
import qualified Cmedit.Epub as Epub
import qualified Cmedit.Odf as Odf
import qualified Cmedit.Csv as Csv
import qualified Cmedit.Xlsx as Xlsx
import qualified Cmedit.Rtf as Rtf
import Cmedit.Input
import Cmedit.Journal (Journal(..))
import qualified Cmedit.Journal as J
import Cmedit.Lint
  ( LinterId, Linter(..), Diag(..), LintAvail
  , linters, linterById, parseLintOutput, maxDiagsPerFile, mayFetchTool, versionUnchecked )
import Cmedit.Render
import Cmedit.Search (SearchReq(..), FileResult(..))
import qualified Cmedit.Search as S
import qualified Cmedit.Zip as Z
import qualified Cmedit.QuickOpen as Q
import Cmedit.Term
import Cmedit.TermDrv
import Cmedit.VtScreen (vtCursorColor, vtCursorShape, vtImage, vtViewPlaces)
import Cmedit.VtImage (GfxPiece(..), VtImg(..), VtPlace(..), cropScale, drawnPlaces, placePieces)
import qualified Data.Array as A
import Cmedit.TextBuffer
import Cmedit.Types
import qualified Cmedit.Reading as Reading

-- | Run the editor: open any named files, then loop until the user quits.
-- @cfgWarns@ are problems found in the user's config file, surfaced on the
-- status line once the screen is up. @restoreFlag@ is @--restore@.
run :: Config -> [String] -> [FilePath] -> Bool -> Bool -> Bool -> IO ()
run cfg cfgWarns files readOnly statsOnExit restoreFlag = do
  inTty  <- hIsTerminalDevice stdin
  outTty <- hIsTerminalDevice stdout
  if not (inTty && outTty)
    then hPutStrLn stderr "cmedit: stdin and stdout must be a terminal"
    else runTui cfg cfgWarns files readOnly statsOnExit restoreFlag

runTui :: Config -> [String] -> [FilePath] -> Bool -> Bool -> Bool -> IO ()
runTui cfg cfgWarns files readOnly statsOnExit restoreFlag = do
  -- Configure the handles BEFORE entering raw mode. GHC's hSetBuffering /
  -- hSetEcho snapshot the current terminal state and restore it when the
  -- standard handles are finalised at exit; if we entered raw mode first, that
  -- snapshot would be the raw state and GHC would "restore" the terminal to
  -- raw, leaving it unusable after we quit. Doing it first means GHC snapshots
  -- the pristine state, and our own restore agrees with it.
  configureHandles
  -- Give the RTS a few real cores (it defaults to one capability, which would
  -- serialise the search walker's worker pool), but cap it well below the
  -- machine so a broad workspace search can't monopolise the box.
  procs <- getNumProcessors
  setNumCapabilities (max 1 (min 4 (procs - 1)))
  -- Enter raw mode (capturing pristine attributes) and always restore them on
  -- the way out, even if an async signal interrupts the loop.
  drvDone <- bracket setRawMode restoreTermAttrs $ \_ -> do
    size <- getTerminalSize
    recents <- loadRecentFile
    (findHist, replHist) <- loadHistoryFile
    -- --restore always restores; the config key only does so for a start with
    -- nothing named, since naming files is itself a statement about what to open.
    let restoreReq = if restoreFlag then Just True
                     else if cfgRestoreSession cfg && null files then Just False
                     else Nothing
    ed0'' <- buildInitialEditor cfg recents size files readOnly restoreReq
    -- The on-disk history is a plain list; the editor keeps it in a bounded
    -- Seq (see Cmedit.History), so convert at this boundary only.
    let ed0' = ed0'' { edFindHist = Seq.fromList findHist
                     , edReplHist = Seq.fromList replHist }
    -- Config-file problems beat the welcome text (the user should fix them),
    -- but not a real load message.
    let ed0 = case cfgWarns of
                (w : _) | edStatus ed0' == "" || T.isPrefixOf "Welcome" (edStatus ed0') ->
                  setStatus (T.pack ("config: " ++ w
                              ++ (case length cfgWarns of
                                    1 -> ""
                                    n -> " (+" ++ show (n - 1) ++ " more)"))) ed0'
                _ -> ed0'
    -- Before the first frame, in plan 0030 §2.8's precedence order: the restore
    -- has already happened (inside 'buildInitialEditor'), so first the
    -- changed-files prompt for whatever moved on disk while the session was
    -- closed, and then — last — the journal recovery prompt, which
    -- 'openRecoverDialog' queues behind it when both apply. A journal is unsaved
    -- content from a session that died; a snapshot is saved content from one
    -- that ended tidily, and when both speak for a file the unsaved edits win.
    --
    -- The snapshot GC runs unconditionally, unlike the journal scan: cleaning up
    -- @~/.cache@ must not depend on the key that fills it.
    gcSnapshotDirs
    journalDir <- journalDirPath
    sessions0 <- listSessions
    let ed0C = openSessionChangedDialog (sessionsListed sessions0 ed0)
    ed0J <- if cfgJournal cfg then startupJournals journalDir ed0C else pure ed0C
    -- The kernel often knows the terminal's pixel size (ws_xpixel/ws_ypixel);
    -- when it does, the image view gets the true cell aspect ratio from the
    -- first frame. The XTWINOPS replies refine or supply it later.
    ed0Px0 <- applyTerminalPixels ed0J
    -- Nothing of the terminal panel is restored: its shells start on demand.
    let ed0Px = ed0Px0 { edTerm = (edTerm ed0Px0) { tpAvailable = ptySupported } }
    editorRef <- newIORef ed0Px
    prevRef   <- newIORef (Nothing :: Maybe Screen)
    titleRef  <- newIORef ""
    q         <- newTQueueIO
    loadQ     <- newTQueueIO
    searchQ   <- newTQueueIO
    searchGen <- newTVarIO 0
    defGen    <- newTVarIO 0
    dirMtimes <- newIORef M.empty
    focused   <- newIORef True
    recentsRef <- newIORef (map rePath (edRecent ed0))
    sessionRef <- newIORef (sessionShape ed0Px)
    -- Persist the *initial* shape too, not just changes to it. The baseline
    -- above makes 'maybePersistSession' write only when the shape moves, so a
    -- session whose shape never moves after startup would otherwise write
    -- nothing at all — and a SIGKILL would then leave the /previous/ session's
    -- file for @--restore@ to trust.
    _ <- persistSession ed0Px
    quickGen  <- newTVarIO 0
    capsRef   <- newIORef defaultCaps
    pointerRef <- newIORef ("default", Nothing)
    themeRef  <- newIORef (Nothing :: Maybe (Word8, Word8, Word8))
    gfxRef    <- newIORef (Nothing :: Maybe GfxKey)
    sixelBoxRef <- newIORef Nothing
    gfxProbeRef  <- newIORef Nothing
    gfxProbedRef <- newIORef False
    gfxTmpRef    <- newIORef (0, 0, Seq.empty)
    renderCacheRef <- newIORef emptyRenderCache
    lintGen   <- newTVarIO 0
    lintFpRef <- newIORef (lintFingerprint ed0Px)
    lintAvRef <- newIORef (edLintAvail ed0Px)
    lintRunRef <- newIORef Nothing
    lintLastRef <- newIORef 0
    journalsRef <- newIORef Set.empty
    journalFpRef <- newIORef (journalFingerprint ed0Px)
    journalWarnRef <- newIORef False
    journalLastRef <- newIORef 0
    journalRunRef <- newIORef False
    journalGate <- newMVar True
    jobsRef <- newJobTable
    stats <- newDrvStats
    vecDrv <- newVecDrv
    imgDecRef <- newIORef Nothing
    reloadRef <- newIORef RIdle
    termDrv <- newTermDrv
    dirDrv <- newDirDrv
    textDrv <- newTextDrv
    dirViewMtimes <- newIORef M.empty
    dirListGenRef <- newIORef (0, M.empty)
    openQueueRef  <- newIORef []
    fileOpRef     <- newIORef Nothing
    xferDrv <- newXferDrv
    gitRef <- newIORef =<< newGitDrv
    termGfxRef <- newIORef emptyTermGfxOut
    annoDrv <- EditDrv <$> newIORef pixelMouseOff <*> newIORef False <*> newIORef Nothing
                       <*> newIORef emptyHoverDrv <*> newIORef Nothing <*> newIORef Nothing <*> newIORef Nothing
                       <*> newIORef Nothing <*> newIORef Nothing <*> newIORef (0, []) <*> newIORef Nothing <*> newIORef Nothing <*> newTVarIO (0, OutDone)
    let drv = Drv loadQ searchQ searchGen defGen dirMtimes focused recentsRef sessionRef quickGen
                  capsRef pointerRef themeRef gfxRef sixelBoxRef gfxProbeRef gfxProbedRef gfxTmpRef renderCacheRef
                  lintGen lintFpRef lintAvRef lintRunRef
                  lintLastRef journalDir journalsRef journalFpRef journalWarnRef
                  journalLastRef journalRunRef journalGate stats jobsRef vecDrv imgDecRef reloadRef
                  annoDrv termDrv dirDrv textDrv dirViewMtimes dirListGenRef openQueueRef fileOpRef xferDrv gitRef Nothing termGfxRef
    src       <- mkHandleSource stdin
    clickRef  <- newIORef (ClickState 0 (-1) (-1) 0)
    mainTid   <- myThreadId

    -- SIGWINCH pushes a resize event; terminating signals interrupt the loop.
    installResizeHandler (atomically (writeTQueue q KResize))
    installInterruptHandlers mainTid

    -- Background reader: parse keys and enqueue them.
    void $ forkIO $ readerLoop src q clickRef (adrMouse annoDrv) xferDrv
    -- Probe which external linters are installed (off the main thread; the
    -- result arrives as an SMLintAvail message). The root, when a workspace
    -- folder was opened, lets node-local tools in node_modules/.bin be found.
    forkDetectLinters drv False (explorerRoot ed0Px)
    bracket_
      (enterScreen ed0)
      (leaveScreen `finally` cleanupGfxLocal drv)
      ((do fillPagerNow drv editorRef      -- a paged file named on the command line
           renderNow drv editorRef prevRef titleRef
           -- Discovery competes with the first frame for IO and CPU.
           startFontDiscovery (vdrFonts vecDrv) (atomically (writeTQueue searchQ SMFontsReady))
           -- on the way out, with the screen still live: a move or copy is
           -- told to stop first so it winds down while a transfer's cancel
           -- is written and acknowledged (both bounded; 'stopFileOp' then
           -- waits for the run below)
           eventLoop editorRef prevRef titleRef q drv src
             `finally` (signalFileOpStop drv `finally` (xferShutdown drv `finally` gitShutdown drv)))
        -- Always record the recents and the session (both with final cursor
        -- positions) and the find/replace history on the way out — including
        -- SIGTERM/SIGHUP.
        `finally` (do -- first: a move or copy in flight stops cleanly (a
                      -- Replace puts the original back) before the process ends
                      stopFileOp drv
                      closeAllTerms termDrv
                      edF <- readIORef editorRef
                      saveRecentFile (recentsForPersist edF)
                      saveReading (edReading (rememberReading edF))
                      stamp <- persistSession edF
                      saveHistoryFile (toList (edFindHist edF))
                                      (toList (edReplHist edF))
                      -- After the session write, so the stamp the snapshot set
                      -- carries is the value that landed in the session file.
                      -- Gated on 'edQuit' like the journal drop: this block also
                      -- runs on SIGTERM/SIGHUP, and only a real quit is the
                      -- clean exit a snapshot claims to be.
                      when (edQuit edF) (writeSnapshots edF stamp)
                      dropJournalsOnExit drv edF))
    pure drv
  -- After the terminal attributes are restored: printed in raw mode the
  -- lines stair-step, since a bare LF no longer returns the carriage.
  when statsOnExit (reportStats drvDone)

-- | Run the editor inside an optional native GUI window (Wayland / X11 / Win32,
-- plan 0049 Phase 3), sharing 'ProseStrip', 'TextStrip', 'ChromeGfx', and the
-- full 'App.hs' event loop, effects, jobs, linters, sessions, and journals
-- directly over an RGBA pixel surface with zero Kitty encoding overhead.
runGui :: Config -> [String] -> [FilePath] -> Bool -> Bool -> Bool -> IO ()
runGui cfg cfgWarns files readOnly statsOnExit restoreFlag = do
  unless guiSupported $ do
    hPutStrLn stderr "cmedit: --gui is not supported on this platform"
    exitFailure
  procs <- getNumProcessors
  setNumCapabilities (max 1 (min 4 (procs - 1)))
  mBack <- guiOpen 1080 720 "CMeDit"
  case mBack of
    Nothing -> do
      hPutStrLn stderr "cmedit: --gui could not connect to a Wayland or X11 display"
      exitFailure
    Just backend -> do
      let cellPx@(cw, ch) = (10, 20)
      drvDone <- bracket (pure backend) (\_ -> guiClose) $ \_ -> do
        (w0, h0) <- guiGetSize
        let !winW0 = max 320 w0
            !winH0 = max 200 h0
            size = (max 10 (winH0 `div` ch), max 20 (winW0 `div` cw))
            cfgGui = cfg { cfgTextRender = True }
        recents <- loadRecentFile
        (findHist, replHist) <- loadHistoryFile
        let restoreReq = if restoreFlag then Just True
                         else if cfgRestoreSession cfgGui && null files then Just False
                         else Nothing
        ed0'' <- buildInitialEditor cfgGui recents size files readOnly restoreReq
        let ed0' = ed0'' { edFindHist = Seq.fromList findHist
                         , edReplHist = Seq.fromList replHist }
        let ed0 = case cfgWarns of
                    (w : _) | edStatus ed0' == "" || T.isPrefixOf "Welcome" (edStatus ed0') ->
                      setStatus (T.pack ("config: " ++ w
                                  ++ (case length cfgWarns of
                                        1 -> ""
                                        n -> " (+" ++ show (n - 1) ++ " more)"))) ed0'
                    _ -> ed0'
        gcSnapshotDirs
        journalDir <- journalDirPath
        sessions0 <- listSessions
        let ed0C = openSessionChangedDialog (sessionsListed sessions0 ed0)
        ed0J <- if cfgJournal cfgGui then startupJournals journalDir ed0C else pure ed0C
        let ed0Px = setCellPx cellPx
                  $ setGfxCaps True False False
                  $ ed0J { edTerm = (edTerm ed0J) { tpAvailable = ptySupported }
                         , edKittyKeys = True, edGuiWindow = True }
        editorRef <- newIORef ed0Px
        prevRef   <- newIORef (Nothing :: Maybe Screen)
        titleRef  <- newIORef ""
        q         <- newTQueueIO
        loadQ     <- newTQueueIO
        searchQ   <- newTQueueIO
        searchGen <- newTVarIO 0
        defGen    <- newTVarIO 0
        dirMtimes <- newIORef M.empty
        focused   <- newIORef True
        recentsRef <- newIORef (map rePath (edRecent ed0))
        sessionRef <- newIORef (sessionShape ed0Px)
        _ <- persistSession ed0Px
        quickGen  <- newTVarIO 0
        let guiCaps = defaultCaps
              { tcKittyGfx   = True
              , tcPixelMouse = True
              }
        capsRef   <- newIORef guiCaps
        pointerRef <- newIORef ("default", Nothing)
        themeRef  <- newIORef (Nothing :: Maybe (Word8, Word8, Word8))
        termGfxRef <- newIORef emptyTermGfxOut
        gfxRef    <- newIORef (Nothing :: Maybe GfxKey)
        sixelBoxRef <- newIORef Nothing
        gfxProbeRef  <- newIORef Nothing
        gfxProbedRef <- newIORef True
        gfxTmpRef    <- newIORef (0, 0, Seq.empty)
        renderCacheRef <- newIORef emptyRenderCache
        lintGen   <- newTVarIO 0
        lintFpRef <- newIORef (lintFingerprint ed0Px)
        lintAvRef <- newIORef (edLintAvail ed0Px)
        lintRunRef <- newIORef Nothing
        lintLastRef <- newIORef 0
        journalsRef <- newIORef Set.empty
        journalFpRef <- newIORef (journalFingerprint ed0Px)
        journalWarnRef <- newIORef False
        journalLastRef <- newIORef 0
        journalRunRef <- newIORef False
        journalGate <- newMVar True
        jobsRef <- newJobTable
        stats <- newDrvStats
        vecDrv <- newVecDrv
        imgDecRef <- newIORef Nothing
        reloadRef <- newIORef RIdle
        termDrv <- newTermDrv
        dirDrv <- newDirDrv
        textDrv <- newTextDrv
        dirViewMtimes <- newIORef M.empty
        dirListGenRef <- newIORef (0, M.empty)
        openQueueRef  <- newIORef []
        fileOpRef     <- newIORef Nothing
        xferDrv <- newXferDrv
        gitRef <- newIORef =<< newGitDrv
        winPxRef  <- newIORef (winW0, winH0)
        surfRef   <- newIORef emptyGuiSurfaceState
        exposeRef <- newIORef False
        let guiDrv = GuiDrv backend cellPx winPxRef surfRef exposeRef
        annoDrv <- EditDrv <$> newIORef pixelMouseOff <*> newIORef False <*> newIORef Nothing
                           <*> newIORef emptyHoverDrv <*> newIORef Nothing <*> newIORef Nothing <*> newIORef Nothing
                           <*> newIORef Nothing <*> newIORef Nothing <*> newIORef (0, []) <*> newIORef Nothing <*> newIORef Nothing <*> newTVarIO (0, OutDone)
        let drv = Drv loadQ searchQ searchGen defGen dirMtimes focused recentsRef sessionRef quickGen
                      capsRef pointerRef themeRef gfxRef sixelBoxRef gfxProbeRef gfxProbedRef gfxTmpRef renderCacheRef
                      lintGen lintFpRef lintAvRef lintRunRef
                      lintLastRef journalDir journalsRef journalFpRef journalWarnRef
                      journalLastRef journalRunRef journalGate stats jobsRef vecDrv imgDecRef reloadRef
                      annoDrv termDrv dirDrv textDrv dirViewMtimes dirListGenRef openQueueRef fileOpRef xferDrv gitRef (Just guiDrv) termGfxRef
        clickRef  <- newIORef (ClickState 0 (-1) (-1) 0)
        mainTid   <- myThreadId
        installInterruptHandlers mainTid
        readerTid <- forkIO $ guiReaderLoop cellPx winPxRef exposeRef clickRef q
        forkDetectLinters drv False (explorerRoot ed0Px)
        startFontDiscovery (vdrFonts vecDrv) (atomically (writeTQueue searchQ SMFontsReady))
        let dummySrc = ByteSource (pure Nothing) (\_ -> pure Nothing) (pure BS.empty) (\_ -> pure ())
        ((do -- A folder named at startup opens as a folder view, as at
             -- runTui's DA1 fence; the window's capabilities are known
             -- up front, including native folder pixels.
             do ed <- readIORef editorRef
                let (ed1, effs) = dirPendingResolved ed
                ed2 <- performEffects drv effs ed1
                writeIORef editorRef ed2
             fillPagerNow drv editorRef
             renderNow drv editorRef prevRef titleRef
             -- as 'runTui': a move or copy is told to stop and the git
             -- badge job's process is killed on the way out (no transfer
             -- can run in the window: no XTVERSION, so 'xferAvailable' is off)
             eventLoop editorRef prevRef titleRef q drv dummySrc
               `finally` (signalFileOpStop drv `finally` (xferShutdown drv `finally` gitShutdown drv)))
          `finally` (do killThread readerTid
                        stopFileOp drv
                        closeAllTerms termDrv
                        edF <- readIORef editorRef
                        saveRecentFile (recentsForPersist edF)
                        saveReading (edReading (rememberReading edF))
                        stamp <- persistSession edF
                        saveHistoryFile (toList (edFindHist edF))
                                        (toList (edReplHist edF))
                        when (edQuit edF) (writeSnapshots edF stamp)
                        dropJournalsOnExit drv edF))
        pure drv
      when statsOnExit (reportStats drvDone)

guiReaderLoop :: (Int, Int) -> IORef (Int, Int) -> IORef Bool -> IORef ClickState -> TQueue Key -> IO ()
guiReaderLoop cellPx winPxRef exposeRef clickRef q = go
  where
    go = do
      mev <- guiPollEvent 25
      case mev of
        Nothing -> go
        Just GeClose      -> atomically (writeTQueue q (KUnknown []))
        Just GeDisconnect -> atomically (writeTQueue q (KUnknown []))
        Just (GeResize w h) -> do
          writeIORef winPxRef (max 64 w, max 64 h)
          writeIORef exposeRef True
          atomically (writeTQueue q KResize)
          go
        Just GeExpose -> do
          writeIORef exposeRef True
          atomically (writeTQueue q KResize)
          go
        Just ev -> do
          case guiEventToKey cellPx ev of
            Just k0 -> do
              k <- annotateClicks clickRef k0
              atomically (writeTQueue q k)
            Nothing -> pure ()
          go

-- Construct the starting editor. Directory arguments open as the workspace
-- folder (the explorer panel); file arguments are loaded (the first becomes the
-- active document, the rest join the open-files list).
--
-- @restoreReq@ is 'Just' when a session restore was asked for (the flag inside
-- says whether it was asked for explicitly, which decides whether "there was no
-- session" is worth saying). The restore runs /first/, so files named on the
-- command line open on top of it and end up active — the argument you typed is
-- what you wanted to look at.
buildInitialEditor :: Config -> [RecentEntry] -> (Int, Int) -> [FilePath] -> Bool
                   -> Maybe Bool -> IO Editor
buildInitialEditor cfg recents size args readOnly restoreReq = do
  library <- loadReading
  tagged <- mapM (\a -> (,) a <$> doesDirectoryExist a) args
  let dirs  = [ a | (a, True)  <- tagged ]
      files = [ a | (a, False) <- tagged ]
      base0 = (newEditor size cfg) { edStatus = "Welcome to CMeDit \x2014 press F1 for help"
                                   , edRecent = recents, edReading = library }
  base1 <- case restoreReq of
             Nothing       -> pure base0
             Just explicit -> restoreSession explicit base0
  base2 <- loadInitialFiles cfg base1 files readOnly
  home <- either (const Nothing) Just <$> (try getHomeDirectory :: IO (Either SomeException FilePath))
  host <- hostName
  let base = base2 { edHomeDir = home, edHostName = host }
  case dirs of
    []       -> pure base
    (d0 : _) -> do
      cpath   <- canonicalizeSafe d0
      entries <- listEntries cpath
      let ed = explorerStart cpath entries base
          -- The folder view waits for the capability replies: whether the
          -- terminal draws pixels is not known yet ('dirPendingResolved').
          ed' = if cfgFolderView cfg then ed { edDirPending = Just cpath } else ed
      -- Keep editing focus when files were also opened; else focus the panel.
      pure (if null files then ed' else ed' { edFocus = FEdit })

-- Load the file arguments (no directories) into the starting editor. The
-- persisted recents are already installed, so opening a remembered file
-- restores its cursor.
loadInitialFiles :: Config -> Editor -> [FilePath] -> Bool -> IO Editor
loadInitialFiles cfg base files readOnly =
  case files of
    [] -> pure base
    (f0 : rest) -> do
      -- Store canonical paths so re-opening the same file (e.g. via the browser,
      -- which yields absolute paths) is recognised as already-open.
      f0' <- canonicalizeSafe f0
      -- setLoadedNew is setLoaded on a pristine editor, so this is the ordinary
      -- startup; after a restore it opens a new document (or switches to the
      -- restored one) instead of overwriting what was just put back.
      ed0' <- openPath setLoadedNew imageLoadedNew f0' base
      let ed1 = if readOnly then ed0' { edReadOnly = True } else ed0'
      foldM (addOne cfg) ed1 rest

-- 2nd+ files named on the command line; silently skip binary/too-large ones.
addOne :: Config -> Editor -> FilePath -> IO Editor
addOne cfg e f0 = do
  f <- canonicalizeSafe f0
  o <- classifyFileWith (cfgPagedView cfg) f
  pure $ case o of
    OutText p lr  -> addDocument p lr e
    OutImage p im -> addImageDocument p im e
    OutPaged pg   -> addPagerDocument pg e
    OutPdf p pd   -> addPdfDocument p pd e
    OutDoc p rd   -> addContainerDoc p rd e
    OutDocx p rd pm mt cx -> addDocxDocument p rd pm mt cx e
    OutBook p wb  -> addWorkbookDocument p wb e
    OutError _    -> e

-- | Reopen the last session: the workspace folder if it is still a directory,
-- then every recorded file that still exists, each through the ordinary
-- 'classifyFileWith' guards — so an image, a workbook, a PDF or a file that grew
-- past 'maxOpenBytes' lands in the view it would land in today, not the one it
-- was in last week. Files that are gone are skipped and counted; nothing here
-- is ever an error, because a session is a convenience and its absence must
-- not stand between the user and an editor.
--
-- Runs before the journal scan, deliberately: recovery patches documents that
-- are already open ('recoverJournals'), so restoring first is what makes a
-- crashed session come back whole rather than as two copies of each file.
-- @--restore@ (and @restore-session@) are __cwd-scoped__ (plan 0030 §2.3): the
-- session for @$PWD@ if there is one, otherwise the most recently written
-- session of any kind, which is what preserves the muscle memory 0025 built for
-- anyone who has always typed @cmedit --restore@ from their home directory. A
-- cwd that is /inside/ a workspace but not its root deliberately does not match:
-- an ancestor walk would guess, and would guess wrongly on nested repositories.
restoreSession :: Bool -> Editor -> IO Editor
restoreSession explicit ed0 = do
  found <- findRestoreSession
  case found of
    Nothing -> pure (nothingToRestore ed0)
    Just (_, s, exact) -> do
      (ed1, n, total, folderOK) <- applySession s ed0
      if n == 0 && not folderOK
        then pure (nothingToRestore ed0)
        else do
          -- Naming the folder is what makes the fallback non-astonishing — a
          -- restore that silently produced another project's files is the bug
          -- this plan opened with. An exact cwd match needs no such note (it is
          -- the directory you are standing in), and the folderless session has
          -- no folder to name.
          note <- if exact then pure "" else sessionOriginNote (seFolder s)
          edC <- sessionChangedPass s ed1 { edStatus = restoredMsg n total <> note }
          -- Restored files mean there is something to edit; the panel is context.
          pure (if n > 0 then edC { edFocus = FEdit } else edC)
  where
    nothingToRestore ed
      | explicit  = ed { edStatus = "No previous session to restore" }
      | otherwise = ed        -- the config key asked quietly; leave the welcome

-- | The wording every restore shares: a full one says so, a partial one counts.
restoredMsg :: Int -> Int -> T.Text
restoredMsg n total
  | n == total = "Session restored"
  | otherwise  = T.pack ("Restored " ++ show n ++ " of " ++ show total ++ " file"
                         ++ (if total == 1 then "" else "s"))

-- | \" from ~\/work\/website\" for a session that was found by the fallback
-- rather than by the cwd. Empty for the folderless session, which has no folder
-- to name.
sessionOriginNote :: Maybe FilePath -> IO T.Text
sessionOriginNote Nothing  = pure ""
sessionOriginNote (Just f) = do
  home <- try getHomeDirectory :: IO (Either SomeException FilePath)
  pure (T.pack (" from " ++ either (const f) (`abbreviateHome` f)
                              (home :: Either SomeException FilePath)))

-- | @~\/work\/website@ for a folder under the home directory, and the path
-- unchanged for anything else.
--
-- The remainder has to begin at a path separator. A plain prefix test makes
-- @\/home\/ben@ a prefix of @\/home\/benjamin\/site@ and abbreviates it to
-- @~jamin\/site@ — a folder nobody has, in the one message whose whole job is
-- to say which folder the session came from. Pure, so it is a unit test rather
-- than a property of whoever's @$HOME@ the suite runs under.
abbreviateHome :: FilePath -> FilePath -> FilePath
abbreviateHome home f
  | null h    = f
  | otherwise = case splitAt (length h) f of
      (pre, rest) | pre == h, null rest || isPathSeparator (head rest) -> '~' : rest
      _                                                               -> f
  where h = dropWhileEnd isPathSeparator home

-- | Install a session onto an editor: the workspace folder if it is still a
-- directory, then every recorded file that still exists, each through the
-- ordinary 'classifyFileWith' guards — so an image, a workbook, a PDF or a file that
-- grew past 'maxOpenBytes' lands in the view it would land in /today/, not the
-- one it was in last week. Files that are gone are skipped and counted; nothing
-- here is ever an error, because a session is a convenience and its absence must
-- not stand between the user and an editor.
--
-- Shared by the startup restore and the File menu's ('EffRestoreSession'), which
-- is the point: the menu route must not be a second, subtly different restore.
-- It __adds; it never closes__ — files already open stay open and an already-open
-- path switches to the open copy rather than duplicating it — so it needs no
-- unsaved-changes prompt of its own.
--
-- Returns (editor, files opened, files recorded, folder was restored).
applySession :: Session -> Editor -> IO (Editor, Int, Int, Bool)
applySession s ed0 = do
  flags <- mapM (doesFileExist . sfPath) (seFiles s)
  let plan = planRestore flags s
  (edF, folderOK) <- restoreFolder (seFolder s) ed0
  edD <- foldM openRestored edF (rpFiles plan)
  -- 'planRestore' decides *which* recorded file is active, as an index into the
  -- session's own surviving list. Translating that to a path before switching is
  -- load-bearing for the menu route: a restore onto a live editor is a union, so
  -- the session's index and the merged open-files list's index are different
  -- numbers, and switching by the raw index would land on whatever happened to
  -- be open at that position.
  let wanted = case drop (rpActive plan) (rpFiles plan) of
                 (f : _) -> findOpenIndex (sfPath f) edD
                 []      -> Nothing
  pure ( maybe edD (`switchToFile` edD) wanted
       , length (rpFiles plan), rpRecorded plan, folderOK )
  where
    openRestored ed e = do
      ed' <- openPath setLoadedNew imageLoadedNew (sfPath e) ed
      pure (seedSessionPos (sfPath e) (Pos (sfLine e) (sfCol e)) ed')

-- The recorded workspace folder, if it is still a directory. Same installation
-- path as File ▸ Open Folder, so the panel comes back in the same state.
restoreFolder :: Maybe FilePath -> Editor -> IO (Editor, Bool)
restoreFolder Nothing ed = pure (ed, False)
restoreFolder (Just dir) ed = do
  isDir <- doesDirectoryExist dir
  if not isDir then pure (ed, False) else do
    cpath   <- canonicalizeSafe dir
    entries <- listEntries cpath
    pure (explorerStart cpath entries ed, True)

------------------------------------------------------------------------------
-- Per-workspace sessions: where the files are, and which one a restore finds
-- (plan 0030 §§2.1–2.3)
--
-- One session file per workspace folder, named by 'J.sessionFileName' — so
-- given a canonical $PWD the file's /name/ is computable and the cwd lookup is
-- one 'doesFileExist' and one read. Only the File menu, which genuinely wants
-- all of them, lists the directory.
--
-- The invariant everything below reasons from is 0025's, unchanged: __a session
-- file describes what is actually open, at the moment it was written.__ Nothing
-- derives, merges or reconciles; the file is a photograph. The live session
-- persists to the key of its /current/ folder, re-evaluated on every write, so
-- opening a folder mid-session sends the next write to the new key and leaves
-- the previous key's file exactly as its last write left it — a restorable past
-- session, which is a feature: closing a folder is the most common way a session
-- ends without the process ending.

-- | Where a session with this workspace folder lives. 'Nothing' is the
-- folderless session, which stays at 0025's @~\/.config\/cmedit\/session@ — not
-- migrated, not duplicated, not deleted: a folderless session is a real session,
-- it needs a key, and the file 0025 already writes is the obvious key for it.
sessionPathFor :: Maybe FilePath -> IO FilePath
sessionPathFor Nothing  = sessionFilePath
sessionPathFor (Just f) = (\d -> d </> J.sessionFileName f) <$> sessionsDirPath

-- | Persist the editor's session under its /current/ folder's key, stamped now,
-- and hold the sessions directory to its cap. Returns the @closed:@ value
-- written, which is what a snapshot set's @stamp@ has to equal to be usable.
--
-- @closed:@ is written on every write, not only at exit, so its exact meaning is
-- \"when this file was last written\". For a session that ended, the exit write
-- is the last one and it reads as \"closed at\"; for one that was killed it is
-- the last shape change, which is the honest answer and the same thing every
-- other field is saying. Writing it only on exit would leave a crashed session
-- undated, and dating it would then need the stat the field exists to avoid.
persistSession :: Editor -> IO Integer
persistSession ed = do
  now <- getCurrentTime
  let stamp = J.diskTimeToPicos now
      s     = (sessionForPersist ed) { seClosed = Just stamp }
  path <- sessionPathFor (seFolder s)
  saveSessionTo path s
  capSessionsDir
  pure stamp

-- | Hold @~\/.config\/cmedit\/sessions@ to 'sessionDirMax' files, evicting by
-- @closed:@ oldest-first. This one is in @~\/.config@ rather than @~\/.cache@,
-- so the eviction is conservative and silent — and it can never touch the
-- folderless @session@ file, which is not in this directory at all.
--
-- The listing is cheap and happens on every session write; the parses happen
-- only when the directory is actually over the cap.
capSessionsDir :: IO ()
capSessionsDir = void (try go :: IO (Either SomeException ()))
  where
    go = do
      dir <- sessionsDirPath
      exists <- doesDirectoryExist dir
      when exists $ do
        names <- filter J.isSessionFileName <$> listDirectory dir
        when (length names > sessionDirMax) $ do
          stamped <- forM names $ \n -> do
            ms <- loadSessionFrom (dir </> n)
            pure (n, ms >>= seClosed)
          -- Oldest first; an unstamped v1 file (Nothing) sorts first and is
          -- therefore evicted before anything that knows when it was written.
          let ordered = sortOn snd stamped
          mapM_ (\(n, _) -> void (try (removeFile (dir </> n))
                                    :: IO (Either SomeException ())))
                (take (length names - sessionDirMax) ordered)

-- | Every readable session, summarised for the File menu. One listing and at
-- most 'sessionDirMax' small parses; the summaries carry no file list, so a
-- restore re-reads the session at the moment it acts.
listSessions :: IO [SessionSummary]
listSessions = either (const []) id <$> (try go :: IO (Either SomeException [SessionSummary]))
  where
    go = do
      legacy <- sessionFilePath
      dir    <- sessionsDirPath
      names  <- do e <- doesDirectoryExist dir
                   if e then listDirectory dir else pure []
      let paths = legacy : [ dir </> n
                           | n <- take sessionDirMax (sort (filter J.isSessionFileName names)) ]
      mapMaybe id <$> forM paths (\p -> fmap (summarizeSession p) <$> loadSessionFrom p)

-- | The session a @--restore@ should reopen: the cwd's own if there is one,
-- otherwise the most recently written of any kind (including the folderless
-- one). The 'Bool' says which of the two happened, because only the fallback
-- needs to say where its answer came from.
findRestoreSession :: IO (Maybe (FilePath, Session, Bool))
findRestoreSession = do
  cwd  <- canonicalizeSafe =<< getCurrentDirectory
  own  <- sessionPathFor (Just cwd)
  mine <- loadSessionFrom own
  case mine of
    Just s  -> pure (Just (own, s, True))
    Nothing -> do
      sums <- listSessions
      case newestSession sums of
        Just best -> fmap (\s -> (sumFile best, s, False))
                       <$> loadSessionFrom (sumFile best)
        Nothing   -> pure Nothing

------------------------------------------------------------------------------
-- Clean-exit snapshots and the changed-files comparison (plan 0030 §§2.6–2.7)
--
-- __The session file still never holds content.__ 0025's privacy claim is
-- unchanged and unqualified: @~\/.config\/cmedit\/sessions\/*@ are paths,
-- cursors, mtimes and counts. The content lives where content already lives —
-- @~\/.cache@, 0700, behind the @journal@ key — in the /existing journal
-- format/, which already carries exactly the fields needed and already has a
-- parser, a serialiser, a naming function and a test suite.

-- | @~\/.cache\/cmedit\/snapshots@.
snapshotsDirPath :: IO FilePath
snapshotsDirPath = (</> "snapshots") <$> getXdgDirectory XdgCache "cmedit"

-- | The snapshot directory for one session key.
snapshotDirFor :: Maybe FilePath -> IO FilePath
snapshotDirFor mf = (</> J.sessionKeyName mf) <$> snapshotsDirPath

-- | The one-line file inside a snapshot directory holding the @closed:@ value
-- of the session it belongs to.
stampFileName :: FilePath
stampFileName = "stamp"

-- Ceiling on the whole snapshots directory, evicting oldest-first. Half the
-- journal's, because snapshots are written for every open document rather than
-- only the modified ones and the loss when one is evicted is smaller — the file
-- on disk is still there.
snapshotDirCapBytes :: Integer
snapshotDirCapBytes = 128 * 1024 * 1024

-- | Write this session's snapshot set. Clean exit only, and only behind the
-- @journal@ key: there is exactly one privacy story, and it is that content is
-- cached in @~\/.cache@ when @journal = on@.
--
-- The directory is replaced wholesale so a snapshot set is always internally
-- consistent and never half-updated. POSIX @rename()@ cannot replace a
-- non-empty directory, so the replace is write-@.new@ / remove-old /
-- rename-into-place rather than one atomic step — and that is fine __because
-- the stamp check already invalidates any partial state__: the @stamp@ file is
-- written __last__ inside @.new@, so a set that never got one, or got an older
-- one, is simply not offered. A crash between the remove and the rename leaves
-- the key with no snapshots at all, which degrades exactly as a crashed session
-- does.
writeSnapshots :: Editor -> Integer -> IO ()
writeSnapshots ed stamp
  | not (cfgJournal (edConfig ed)) = pure ()
  | otherwise = void (try go :: IO (Either SomeException ()))
  where
    go = do
      base <- snapshotsDirPath
      ensureJournalDir base            -- same 0700 discipline; same reason
      let dir = base </> J.sessionKeyName (explorerRoot ed)
          new = dir ++ ".new"
      removeDirIfPresent new           -- a stale one from a crash mid-write
      createDirectoryIfMissing True new
      forM_ (snapshotRequests ed) $ \(name, j) ->
        BS.writeFile (new </> name) (J.serializeJournal j)
      writeFile (new </> stampFileName) (show stamp ++ "\n")
      removeDirIfPresent dir
      renameDirectory new dir

removeDirIfPresent :: FilePath -> IO ()
removeDirIfPresent d = do
  e <- doesDirectoryExist d
  when e (void (try (removeDirectoryRecursive d) :: IO (Either SomeException ())))

-- | Does this snapshot directory belong to the session that is being restored?
--
-- __The stamp is what stops a stale snapshot set being offered, and it closes a
-- real hole.__ \"Crash sessions have no snapshots\" is not automatically true:
-- a clean exit at T1 writes snapshots stamped T1, and a second session under the
-- same key that is SIGKILLed at T2 leaves the session file saying @closed: T2@
-- with no snapshots written. Without this check every mtime comparison would be
-- made against T2's record while the offered content came from T1 — silently
-- restoring /older/ content than the session describes. Requiring
-- @stamp == closed:@ makes \"a crashed session has no snapshots\" fall out as a
-- consequence rather than as a rule someone has to remember to enforce.
--
-- A v1 session has no @closed:@ at all, so it can never match: correct, since it
-- also predates snapshots entirely.
snapshotStampOK :: FilePath -> Maybe Integer -> IO Bool
snapshotStampOK _ Nothing = pure False
snapshotStampOK dir (Just want) = do
  -- Strict and byte-wise: a lazy 'readFile' keeps the handle open until the
  -- GC gets to it, and decodes outside the 'try', so a corrupt stamp was an
  -- uncaught exception at startup rather than "no snapshots".
  r <- try (BS.readFile (dir </> stampFileName))
  pure $ case r :: Either SomeException BS.ByteString of
    Right bs -> readMaybe (map (toEnum . fromIntegral) (BS.unpack (BS.takeWhile (/= 10) bs))) == Just want
    Left _   -> False

-- | One file's snapshot from a (stamp-verified) snapshot directory.
--
-- The @path:@ header is checked against the path we asked for, not just the
-- file name: the name is a hash, and the identity that matters is what the
-- record says about itself — the same rule journal recovery follows.
readSnapshot :: FilePath -> FilePath -> IO (Maybe Journal)
readSnapshot dir path = do
  let f = dir </> J.journalFileName (Just path) 0
  r <- try $ do
    ok <- doesFileExist f
    if not ok then pure Nothing else do
      sz <- getFileSize f
      if sz > maxOpenBytes then pure Nothing else do
        bs <- BS.readFile f
        pure $ case J.parseJournal bs of
          Just j | jPath j == Just path -> Just j
          _                             -> Nothing
  pure (either (const Nothing) id (r :: Either SomeException (Maybe Journal)))

-- | After a restore: stat the restored paths and compare each against the mtime
-- the session recorded. It has just opened them, so this is nearly free and
-- mostly cache-warm.
--
-- Files that differ moved __while the session was closed__ — which the ◆
-- machinery cannot show, because ◆ compares against a baseline taken at load and
-- the load just happened. The verdict itself is the pure
-- 'sessionChangeVerdict'; this only supplies its three inputs.
sessionChangedPass :: Session -> Editor -> IO Editor
sessionChangedPass s ed = do
  dir <- snapshotDirFor (seFolder s)
  ok  <- if cfgJournal (edConfig ed) then snapshotStampOK dir (seClosed s)
                                     else pure False
  items <- fmap (mapMaybe id) $ forM (seFiles s) $ \f -> do
    now <- fileMtime (sfPath f)
    let nowP = J.diskTimeToPicos <$> now
    -- Only read a snapshot for a file that actually moved: the whole set is
    -- bounded, but there is no reason to read what nobody will be offered.
    snap <- if ok && isJust (sfMtime f) && isJust nowP && sfMtime f /= nowP
              then readSnapshot dir (sfPath f)
              else pure Nothing
    pure $ case sessionChangeVerdict (sfMtime f) nowP (isJust snap) of
      CVUnchanged -> Nothing
      _           -> Just (ChangedFile (sfPath f) snap)
  pure ed { edSessionChanged = items }

-- | Startup housekeeping for @~\/.cache\/cmedit\/snapshots@, beside
-- 'gcJournalDir' and with the same discipline: one listing, bounded stats,
-- delete before read.
--
--   * stray @.new@ directories (a crash between write and rename) go
--     unconditionally;
--   * a snapshot directory whose __session file no longer exists__ is
--     unreachable and goes — the twin of 'journalIsOrphan', and cheaper, because
--     the test is a filename computation rather than a parse;
--   * anything over the directory cap goes, oldest first;
--   * anything older than 'journalMaxAgeSecs' goes, matching the journal so
--     there is one number to remember.
--
-- Run unconditionally, /not/ behind @journal@: housekeeping that only happens
-- when caching is switched on would leave a user who switched it off with the
-- cache they switched it off to avoid.
gcSnapshotDirs :: IO ()
gcSnapshotDirs = void (try go :: IO (Either SomeException ()))
  where
    go = do
      base <- snapshotsDirPath
      exists <- doesDirectoryExist base
      when exists $ do
        names <- listDirectory base
        forM_ (filter (".new" `isSuffixOf`) names) (removeDirIfPresent . (base </>))
        legacy   <- sessionFilePath
        sessDir  <- sessionsDirPath
        let keys = [ n | n <- names, not (".new" `isSuffixOf` n) ]
        stats <- fmap (mapMaybe id) $ forM keys $ \n -> do
          r <- try $ do
            isDir <- doesDirectoryExist (base </> n)
            if not isDir then pure Nothing else do
              live <- doesFileExist (if n == J.sessionKeyName Nothing
                                       then legacy
                                       else sessDir </> (n ++ J.sessionExtension))
              sz <- dirSizeBounded (base </> n)
              mt <- getModificationTime (base </> n)
              pure (Just (n, live, sz, mt))
          pure (either (const Nothing) id
                  (r :: Either SomeException (Maybe (FilePath, Bool, Integer, UTCTime))))
        -- Unreachable first: no session file can ever address these again.
        forM_ [ n | (n, False, _, _) <- stats ] (removeDirIfPresent . (base </>))
        now <- getCurrentTime
        let live0   = [ x | x@(_, True, _, _) <- stats ]
            byAge   = sortOn (\(_, _, _, mt) -> mt) live0
            overCap = evict (sum [ sz | (_, _, sz, _) <- byAge ]) byAge
            evict total ((n, _, sz, _) : rest)
              | total > snapshotDirCapBytes = n : evict (total - sz) rest
            evict _ _ = []
            tooOld  = [ n | (n, _, _, mt) <- byAge
                          , realToFrac (diffUTCTime now mt) > journalMaxAgeSecs ]
        forM_ (overCap ++ tooOld) (removeDirIfPresent . (base </>))

-- One snapshot directory's size. Bounded by construction: a set holds at most
-- 'maxSessionFiles' entries plus the stamp.
dirSizeBounded :: FilePath -> IO Integer
dirSizeBounded d = do
  names <- listDirectory d
  sum <$> forM (take (maxSessionFiles + 1) names) (\n ->
    either (const 0) id <$> (try (getFileSize (d </> n))
                               :: IO (Either SomeException Integer)))

-- | Refresh the status bar's live counters when @debug-stats@ is on (and clear
-- them if it was just turned off). Returns whether anything changed, so the
-- caller only repaints when it must.
refreshStatsLine :: Drv -> IORef Editor -> IO Bool
refreshStatsLine drv editorRef = do
  ed <- readIORef editorRef
  if not (cfgDebugStats (edConfig ed))
    then if isJust (edStats ed)
           then modifyIORef' editorRef (setStatsLine Nothing) >> pure True
           else pure False
    else do
      let st = drvStats drv
      frames <- readIORef (stFrames st)
      totMs  <- readIORef (stFrameMs st)
      maxMs  <- readIORef (stFrameMax st)
      jobs   <- readIORef (stJobs st)
      enabled <- getRTSStatsEnabled
      live <- if enabled
                then (\s -> gcdetails_live_bytes (gc s) `div` (1024 * 1024)) <$> getRTSStats
                else pure 0
      let avg = if frames == 0 then 0 else totMs / fromIntegral frames
          txt = T.pack (printf "f %.1f/%.0fms %dMB j%d" avg maxMs live jobs)
      if edStats ed == Just txt
        then pure False
        else modifyIORef' editorRef (setStatsLine (Just txt)) >> pure True

-- | The @--stats-on-exit@ summary, printed to stderr after the terminal has
-- been restored. Everything here is a counter read or an RTS stat, so it costs
-- nothing during the session — and it turns "it felt slower after a while" into
-- numbers someone can act on.
reportStats :: Drv -> IO ()
reportStats drv = do
  let st = drvStats drv
  now    <- getMonotonicTime
  keys   <- readIORef (stKeys st)
  frames <- readIORef (stFrames st)
  totMs  <- readIORef (stFrameMs st)
  maxMs  <- readIORef (stFrameMax st)
  jobs   <- readIORef (stJobs st)
  killed <- readIORef (stKilled st)
  lints  <- readIORef (stLints st)
  idle   <- readIORef (stIdleGcs st)
  opened <- readIORef (stOpened st)
  gfxP   <- readIORef (stGfxPlaces st)
  gfxB   <- readIORef (stGfxBytes st)
  gfxM   <- readIORef (stGfxMode st)
  caps   <- readIORef (drvCaps drv)
  enabled <- getRTSStatsEnabled
  rts <- if enabled then Just <$> getRTSStats else pure Nothing
  let secs = now - stStart st
      hh   = floor (secs / 3600) :: Int
      mm   = floor ((secs - fromIntegral hh * 3600) / 60) :: Int
      ss   = floor (secs - fromIntegral hh * 3600 - fromIntegral mm * 60) :: Int
      mb b = show (b `div` (1024 * 1024)) ++ " MB"
      avgMs = if frames == 0 then 0 else totMs / fromIntegral frames
      r1 = printf "cmedit: session %dh%02dm%02ds, %d keys, %d frames (avg %.2fms, max %.0fms)"
                  hh mm ss keys frames avgMs maxMs :: String
      r2 = case rts of
             Nothing -> "        (build with +RTS -T for memory figures)"
             Just s  -> printf "        live %s, peak %s, allocated %s, %d major GCs (%.0fms total)"
                          (mb (gcdetails_live_bytes (gc s))) (mb (max_live_bytes s))
                          (mb (allocated_bytes s)) (major_gcs s)
                          (fromIntegral (gc_elapsed_ns s) / 1e6 :: Double)
      r3 = printf "        %d files opened, %d background jobs (%d cancelled), %d lint passes, %d idle collections"
                  opened jobs killed lints idle :: String
      gfxMode :: String
      gfxMode
        | not (null gfxM)                     = gfxM
        | tcKittyGfx caps && tcKittyShm caps  = "kitty shm"
        | tcKittyGfx caps && tcKittyZlib caps = "kitty zlib"
        | tcKittyGfx caps                     = "kitty inline"
        | tcSixel caps                        = "sixel"
        | otherwise                           = "cells"
      fmtBytes :: Integer -> String
      fmtBytes b
        | b >= 1024 * 1024 = printf "%.2f MB" (fromIntegral b / (1024 * 1024) :: Double)
        | b >= 1024        = printf "%.1f KB" (fromIntegral b / 1024 :: Double)
        | otherwise        = show b ++ " B"
      r4 :: [String]
      r4 = [ printf "        %d graphics placements (%s sent, %s)" gfxP (fmtBytes gfxB) gfxMode
           | gfxP > 0 || gfxB > 0 ]
      rGui :: [String]
      rGui = case drvGui drv of
        Just gd -> ["        native GUI backend: " ++ show (gdBackend gd)]
        Nothing -> []
  mapM_ (hPutStrLn stderr) ([r1, r2, r3] ++ r4 ++ rGui)

------------------------------------------------------------------------------
-- Terminal screen lifecycle

enterScreen :: Editor -> IO ()
enterScreen ed = do
  emit $ pushTitle   -- save the user's title so ours can be popped off on exit
           <> enterAltScreen <> enableMouse <> enableBracketedPaste <> enableKittyKeys
           <> enableFocusEvents
           <> hideCursor <> clearScreen <> setTitle (windowTitle ed)
           -- Capability probes: background colour (theme=auto), pixel
           -- geometry (image aspect), XTVERSION (SGR fingerprint), kitty
           -- graphics, the REP behaviour probe, SGR-Pixels mouse reports
           -- (DECRQM 1016, for image edit mode), and DA1 (sixel; also a fence
           -- every terminal answers). Replies arrive interleaved with keys
           -- and are decoded to KReply events; a terminal that answers none
           -- of them simply keeps every fallback behaviour.
           <> queryBg <> queryPalette <> queryCellPx <> queryTextPx <> queryVersion
           <> kittyGfxProbe <> kittyZlibProbe <> repProbe <> queryPixelMouse <> queryKittyKeys <> queryDA1
  hFlush stdout

leaveScreen :: IO ()
leaveScreen = do
  emit $ resetSgr <> kittyGfxDeleteAll <> resetCursorColor <> setPointerShape "default" <> cursorStyleDefault
           <> disableFocusEvents <> disableKittyKeys <> disableBracketedPaste
           <> disableMouse <> showCursor <> leaveAltScreen <> popTitle
  hFlush stdout

emit :: Builder -> IO ()
emit = hPutBuilder stdout

------------------------------------------------------------------------------
-- Input reader thread

-- Last left-button press: monotonic time, cell, and accumulated click count.
data ClickState = ClickState !Double !Int !Int !Int

-- Max gap between presses (at the same cell) to count as a multi-click.
doubleClickSecs :: Double
doubleClickSecs = 0.4

readerLoop :: ByteSource -> TQueue Key -> IORef ClickState -> IORef PixelMouse -> XferDrv -> IO ()
readerLoop src0 q clickRef pixRef xd = go
  where
    -- while a transfer is live its replies' ESC gets longer to be followed
    src = stretchWaits (readTVarIO (xdLive xd)) xferEscWaitMs src0
    go = do
      -- No parse error may end this thread: it is the only reader, and
      -- without it the editor stays on screen and deaf. (Never the empty
      -- 'KUnknown', which is the EOF sentinel.)
      k0 <- (nextKey src >>= evaluate)
              `catch` \(_ :: ErrorCall) -> pure (KUnknown [0])
      -- SGR-Pixels reports (image edit mode) become cells here, for every
      -- handler; the pixels ride along in 'mePx' ('pixelMouseStep').
      k1 <- atomicModifyIORef' pixRef (\pm -> pixelMouseStep pm k0)
      k  <- annotateClicks clickRef k1
      case k of
        -- a file transfer reply goes straight to the running transfer (or
        -- nowhere): hundreds a second, none of them the loop's business
        KReply (TrFileTransfer p) -> routeXferReply xd p
        _ -> atomically (writeTQueue q k)
      case k of
        KUnknown [] -> pure ()    -- EOF
        _           -> go

-- Tag a left-button press with its click count (2 = double, 3 = triple) by
-- comparing its time and cell to the previous press; everything else passes
-- through. Terminals don't report click counts, so we time them ourselves.
annotateClicks :: IORef ClickState -> Key -> IO Key
annotateClicks ref k = case k of
  KMouse me | mePressed me && not (meDrag me) && meButton me == MBLeft -> do
    now <- getMonotonicTime
    ClickState lt lr lc ln <- readIORef ref
    let sameSpot = meRow me == lr && meCol me == lc
        n | now - lt <= doubleClickSecs && sameSpot = if ln >= 3 then 1 else ln + 1
          | otherwise                               = 1
    writeIORef ref (ClickState now (meRow me) (meCol me) n)
    pure (KMouse me { meClicks = n })
  _ -> pure k

------------------------------------------------------------------------------
-- Driver context (queues + shared state the effect handlers need)

data Drv = Drv
  { drvLoadQ     :: !(TQueue LoadOutcome)
  , drvSearchQ   :: !(TQueue SearchMsg)
  , drvSearchGen :: !(TVar Int)       -- ^ id of the newest search; the walker bails when it changes.
  , drvDefGen    :: !(TVar Int)       -- ^ id of the newest definition scan (independent of searches).
  , drvDirMtimes :: !(IORef (M.Map FilePath UTCTime))  -- ^ Each listed dir's mtime at listing time (for the freshness poll).
  , drvFocused   :: !(IORef Bool)     -- ^ Terminal focus, if the terminal reports it (defaults True).
  , drvRecents   :: !(IORef [FilePath])  -- ^ Paths of the recents list as last persisted (order matters).
  , drvSession   :: !(IORef SessionShape) -- ^ The session shape as last persisted; a change rewrites the file.
  , drvQuickGen  :: !(TVar Int)       -- ^ id of the newest quick-open walk (independent of searches).
  , drvCaps      :: !(IORef TermCaps) -- ^ What the startup probes learned about the terminal.
  , drvPointer   :: !(IORef (String, Maybe MouseEvent))
      -- ^ The last OSC 22 pointer shape emitted (hover hint), and the last
      --   mouse event, so a key that changes what a drag would do (S, W, a
      --   zoom) re-shapes the pointer where it already is.
  , drvTheme     :: !(IORef (Maybe (Word8, Word8, Word8))) -- ^ The cursor colour (OSC 12) last set: the theme's, or the one the terminal panel's program asked for while the panel has the keys.
  , drvGfx       :: !(IORef (Maybe GfxKey))    -- ^ The pixel-image placement currently on screen, if any.
  , drvSixelBox  :: !(IORef (Maybe (Int, Int, Int, Int)))
      -- ^ The cells (top, left, width, height) the single-picture sixel
      --   placement on screen covers, if 'gfxOverlay' placed one: when the
      --   next placement covers other cells (a crop, a zoom, an undo) or
      --   none, 'renderNow' repaints these ('damageRect'), since sixel
      --   pixels outlive the blank cells under them.
  , drvGfxProbe  :: !(IORef (Maybe (KittyLocalKind, String, Double)))
      -- ^ Active i=32 local-transport probe object, unlinked on error, timeout or exit.
  , drvGfxProbed :: !(IORef Bool)              -- ^ True once the i=32 local-transport probe has been sent.
  , drvGfxTmp    :: !(IORef (Int, Int, Seq.Seq (Int, KittyLocalKind, String, Int)))
      -- ^ Bounded teardown ring of recent local shm/temp objects:
      --   @(nextBatchId, totalBytes, entries)@ where each entry is
      --   @(batchId, kind, name, byteLen)@. Unlinked on exit; older batches
      --   evict once the ring exceeds 256 entries or 64 MiB.
  , drvRenderCache :: !(IORef RenderCache)
      -- ^ Pure viewport row cache threaded across consecutive frames (plan 0042).
  , drvLintGen   :: !(TVar Int)       -- ^ id of the newest lint pass; a stale runner's result is dropped.
  , drvLintFp    :: !(IORef LintFp)   -- ^ Last-seen lint fingerprint; the debounce arms when it changes.
  , drvLintAvail :: !(IORef LintAvail) -- ^ Driver copy of detected linters (the runner reads it; the editor's copy drives the pure side).
  , drvLintRun   :: !(IORef (Maybe (Int, ThreadId)))
      -- ^ The lint pass currently in flight, if any: (generation, runner).
      --   Starting a pass kills the previous one — see 'startLintRun'.
  , drvLintLast  :: !(IORef Double)   -- ^ Monotonic time the last pass started (rate floor).
  , drvJournalDir :: !FilePath        -- ^ @~\/.cache\/cmedit\/journal@; resolved once, created (0700) on first write.
  , drvJournals  :: !(IORef (Set.Set FilePath))
      -- ^ Journal file names this session is responsible for: the ones it has
      --   written, plus any the recovery dialog adopted. Nothing outside this
      --   set is ever deleted, which is what makes "Keep for later" mean it.
  , drvJournalFp :: !(IORef JournalFp) -- ^ Last-seen journal fingerprint; the write-behind arms when it changes.
  , drvJournalWarned :: !(IORef Bool)  -- ^ A journal write has already failed and been reported; don't nag every 2 s.
  , drvJournalLast :: !(IORef Double)  -- ^ Monotonic time the last write-behind pass started (the size-scaled rate floor).
  , drvJournalRun  :: !(IORef Bool)
      -- ^ A write-behind pass is in flight. Set on the event-loop thread
      --   /before/ the fork and cleared by the worker's @finally@, which is why
      --   it is this and not a lookup in 'drvJobs': that table is written after
      --   'forkIO' returns, so a job that finished first would leave an entry
      --   nothing ever clears — harmless for a search, permanent here.
  , drvJournalGate :: !(MVar Bool)
      -- ^ Serialises every mutation of 'drvJournals' — and every rename of a
      --   journal into place — against the sweep, and carries the one bit that
      --   says whether journal writes are still wanted at all. See
      --   'withJournalGate': it is what keeps a write that is in flight from
      --   resurrecting the journal of a document that was saved (or of a
      --   session that has just quit) while the bytes were being written.
  , drvStats     :: !DrvStats        -- ^ Session counters for @--stats-on-exit@.
  , drvJobs      :: !(JobTable JobKind)
      -- ^ At most one background job of each kind. Starting one cancels the
      --   previous: the generation counters already made a superseded result be
      --   dropped, but the work itself carried on — a retyped search term left
      --   the old walk reading files nobody would look at.
  , drvVec       :: !VecDrv            -- ^ Vector-picture jobs, fonts and overlay rasters.
  , drvImgDecode :: !(IORef (Maybe ImgWant))
      -- ^ The finer JPEG decode in flight ('imageUpkeep'): not re-requested
      --   while it runs, cleared only by the result for the same request.
  , drvReload    :: !(IORef ReloadState)
      -- ^ Where the automatic reload of the active file stands ('maybeAutoReload').
  , drvEdit      :: !EditDrv
      -- ^ Image edit mode's driver state.
  , drvTerm      :: !TermDrv
      -- ^ The terminal panel's ptys and their reader threads ("Cmedit.TermDrv").
  , drvDir       :: !DirDrv
      -- ^ The folder view's thumbnails, icon rasters and what it has on the
      --   terminal ("Cmedit.DirOverlay").
  , drvText      :: !TextDrv
      -- ^ Optional Kitty graphical text strip cache and placements
      --   ("Cmedit.TextOverlay", plan 0049).
  , drvDirViewMtimes :: !(IORef (M.Map FilePath UTCTime))
      -- ^ Each folder view's folder's mtime when last listed, for the
      --   freshness poll (apart from the explorer's 'drvDirMtimes', which a
      --   folder showing in both would otherwise fool).
  , drvDirListGen :: !(IORef (Int, M.Map FilePath Int))
      -- ^ Monotonic folder-listing generation counter and latest generation
      --   per folder path; 'SMDirListed' drops stale generations.
  , drvOpenQueue  :: !(IORef [FilePath])
      -- ^ Remaining paths queued by 'EffOpenMany', opened sequentially as
      --   each previous load settles so async 'JLoad' jobs do not cancel each other.
  , drvFileOpCancel :: !(IORef (Maybe (Int, IORef Bool, MVar ())))
      -- ^ The running move or copy (plan 0050): its run number, the flag
      --   its job polls between steps and chunks ('EffCancelFileOp' sets it),
      --   and a signal filled when the job has ended ('stopFileOp' waits).
  , drvXfer       :: !XferDrv
      -- ^ kitty file transfers over the tty (plan 0051): the session's reply
      --   queue, its output to the loop, its cancel flag.
  , drvGit        :: !(IORef GitDrv)
      -- ^ The folder view's git status runs (plan 0050, section 5).
  , drvGui        :: !(Maybe GuiDrv)
      -- ^ Present when running in the optional native GUI window backend
      --   (@--gui@, plan 0049 Phase 3).
  , drvTermGfx   :: !(IORef TermGfxOut)
      -- ^ The terminal panel's pictures as they are on the real terminal ('termGfxOverlay').
  }

-- | The driver's half of the folder view's git badges: whether git is
-- installed (looked for once), what was last asked for (the folder, its
-- listing generation, and 'gdBump'), and the work tree's index, whose
-- mtime the freshness poll watches (a commit or an add in a terminal
-- changes it, and nothing in the folder's own mtime says so).
data GitDrv = GitDrv
  { gdExe   :: !(Maybe (Maybe FilePath))
  , gdKey   :: !(Maybe (FilePath, Int, Int))
  , gdBump  :: !Int
  , gdIndex :: !(Maybe (FilePath, Maybe UTCTime))
  , gdDone  :: !(Maybe (MVar ()))
      -- ^ Filled when the latest run's job has ended, its git stopped
      --   included ('gitShutdown' waits for it at exit).
  , gdRoots :: !(IORef (Set.Set FilePath))
      -- ^ The repository roots this session has already run a status of
      --   (written by the jobs, so its own ref): only a root's first
      --   status may be retried after a timeout ('gitStatusWith').
  }

newGitDrv :: IO GitDrv
newGitDrv = GitDrv Nothing Nothing 0 Nothing Nothing <$> newIORef Set.empty

-- | True the first time a repository root is asked about, remembering it.
-- (At most 'maxGitRoots' are remembered; past that it starts over, which
-- at worst allows one more retry per root.)
firstGitStatus :: IORef (Set.Set FilePath) -> FilePath -> IO Bool
firstGitStatus ref root = atomicModifyIORef' ref $ \seen ->
  if Set.member root seen then (seen, False)
  else (Set.insert root (if Set.size seen >= maxGitRoots then Set.empty else seen), True)

maxGitRoots :: Int
maxGitRoots = 256

-- | Native GUI window state owned by 'Drv' in @--gui@ mode.
data GuiDrv = GuiDrv
  { gdBackend :: !GuiBackend
  , gdCellPx  :: !(Int, Int)
  , gdWinPx   :: !(IORef (Int, Int))
  , gdSurf    :: !(IORef GuiSurfaceState)
  , gdExpose  :: !(IORef Bool)
  }

-- The tools float above both the draft and brush sprites. Cache one raster
-- (encoded on sixel) so moving only changes the kitty placement or repaints
-- the two small sixel rectangles. The image/export buffers never see it.
data ToolsLayer = ToolsLayer
  { tlBox :: !(Int,Int,Int,Int)
  , tlKey :: !(Bool,Int,Int,Int,Int,AnnoPrefs)
  , tlBytes :: !BS.ByteString
  }

toolsOverlay :: Drv -> TermCaps -> Editor -> Bool -> Bool
             -> IO (Maybe Builder, [(Int,Int,Int,Int)])
toolsOverlay drv caps ed wiped hoverChanged = do
  let ref = adrTools (drvEdit drv)
      iid = 99998
      kitty = tcKittyGfx caps
      box = toolsBox ed
  old <- readIORef ref
  let moved = fmap tlBox old /= box
      damage = [tlBox t | Just t <- [old], not kitty, moved || wiped]
      remove = if kitty && isJust old && not wiped then Just (kittyDeleteImage iid) else Nothing
      clear = writeIORef ref Nothing >> pure (remove,damage)
  case (box,edCellPx ed) of
    (Just rect@(r,c,cols,rows),Just (cw,ch)) -> do
      let w = cols*cw
          h = rows*ch
          prefs = edAnnoPrefs ed
          key = (kitty,cw,ch,cols,rows,prefs)
          same = fmap tlKey old == Just key
          bytes = case old of
            Just t | same -> Just (tlBytes t)
            _ -> do
              rgba <- renderTools cols rows cw ch prefs
              pure $ if kitty then rgba else BL.toStrict (toLazyByteString (sixelEncode w h rgba))
      case bytes of
        Nothing -> clear
        Just bs -> do
          writeIORef ref $! Just $! ToolsLayer rect key bs
          if same && not moved && not wiped && (kitty || not hoverChanged)
            then pure (Nothing,[])
            else if kitty then do
              up <- if same && not wiped then pure (kittyDeletePlacements iid) else do
                batch <- beginGfxBatch drv
                pay <- encodeKittyFrame drv batch caps bs ZlibUntried
                pure (fromMaybe mempty remove <> kittyTransmit iid (w,h) pay)
              pure (Just (up <> kittyPlaceCellsCrop iid 1 (r,c) (cols,rows) (0,0,w,h) 4),[])
            else pure (Just (moveTo r c <> byteString bs),damage)
    _ -> clear

-- Repaint only the intersection with the picture. damageRect takes care of
-- the margins and of transparent pixels. A new base already covers this area.
restoreTools :: Drv -> Editor -> Bool -> [(Int,Int,Int,Int)] -> IO (Maybe Builder)
restoreTools drv ed False [(r,c,w,h)] = do
  screen <- readIORef (adrSixelScreen (drvEdit drv))
  pure $ case screen of
    Nothing -> Nothing
    Just sc ->
      let (cw,ch) = overlayCellPx ed
          left = max c (sscCol sc)
          top = max r (sscRow sc)
          x = (left - sscCol sc)*cw
          y = (top - sscRow sc)*ch
          pw = min (sscW sc - x) ((c+w-left)*cw)
          ph = min (sscH sc - y) ((r+h-top)*ch)
      in if pw <= 0 || ph <= 0 then Nothing else
           Just $ sixelPlace (top,left) (pw,ph) (cropRGBA (sscW sc) (sscH sc) (sscRgba sc) x y pw ph)
restoreTools _ _ _ _ = pure Nothing

-- | The driver's half of image edit mode (the model is "Cmedit.ImageEdit").
data EditDrv = EditDrv
  { adrMouse :: !(IORef PixelMouse)
      -- ^ SGR-Pixels mouse reports (mode 1016), shared with the reader
      --   thread: the main thread says what it asked for and the cell size
      --   ('pixelMouseUpkeep'), the reader follows the terminal's DECRPM
      --   replies and turns pixel reports into cells ('pixelMouseStep').
  , adrFontAsked :: !(IORef Bool)
      -- ^ The text face has been looked for ('annoFontUpkeep'; once a session).
  , adrDraft :: !(IORef (Maybe DraftLayer))
      -- ^ Kitty: the drawing in progress on screen, as a layer of its own
      --   over the picture ('editDraftOverlay'): the picture's epoch, the
      --   annotation generation, tile count and resident caret placements.
  , adrHover :: !(IORef HoverDrv)
      -- ^ Kitty: cached resident brush-outline and source-crosshair sprites
      --   and their current placements ('editHoverOverlay'), so hover motion
      --   re-places without re-rasterising or re-uploading pixels.
  , adrBase :: !(IORef (Maybe (GfxKey, BS.ByteString)))
      -- ^ Sixel: the last payload's picture with its committed annotations,
      --   before the drawing in progress is burned in, so each step of a
      --   drag repaints from it instead of re-rendering every annotation.
      --   Held only while image edit mode shows ('editBaseUpkeep').
  , adrSixelScreen :: !(IORef (Maybe SixelScreenCache))
      -- ^ Sixel: the last pre-hover payload placed on screen (picture +
      --   committed annotations + any static pin/pending retouch), so hover
      --   motion repaints only the old and new bounding boxes ('sixelHoverOverlay').
  , adrSixelHover :: !(IORef (Maybe SixelHoverState))
      -- ^ Sixel: the hover footprint currently drawn on screen (epoch, gens,
      --   and cell boxes relative to the picture's top-left cell).
  , adrPreview :: !(IORef (Maybe PreviewCache))
      -- ^ Incremental live clone preview buffer for the active drag, reused
      --   across pointer motion events so each step is O(r^2) rather than
      --   re-rasterising the whole stroke.
  , adrPending :: !(IORef (Maybe (PendingKey, [(Int, Int, Image)])))
      -- ^ The preview tiles of the strokes waiting for a retouch job (the
      --   one running and the queue), sourced from the presented image: they
      --   do not change while the user draws the next stroke, so a motion
      --   event re-uses them instead of re-rasterising each stroke.
  , adrPendingPatches :: !(IORef (Int, [(StrokeFP, Patch)]))
      -- ^ Frozen small base-resolution preview patches for pending Clone/Heal
      --   strokes (keyed by picture epoch and stroke fingerprint), snapshotted
      --   from 'adrPreview' when a drag ends so the live preview can go; moved
      --   to the new epoch when an earlier stroke lands ('rekeyPresentedIO').
  , adrPresented :: !(IORef (Maybe PresentedCache))
      -- ^ Tiles of the presented picture (base composited with committed
      --   annotations at base resolution) that live retouch previews have
      --   read, rendered on demand ('presentedSourceIO'); never the whole
      --   picture. Re-keyed, not rebuilt, when a stroke lands
      --   ('rekeyPresentedIO'); dropped when no Clone/Heal drag or pending
      --   stroke needs it, or edit mode ends.
  , adrTools :: !(IORef (Maybe ToolsLayer))
  , adrOut :: !(TVar (Int, OutPhase))
      -- ^ The latest picture write ('EffImageOut'): its request number and
      --   how far it got. The gate between Esc and the write: the job
      --   commits to writing and Esc cancels in one transaction each, so a
      --   cancelled write never touches the file and a write that has begun
      --   is never reported as cancelled.
  }

-- | Everything the kitty extreme-zoom brush fallback's tiles (display radius
-- > 250 px) are drawn from: cell size, picture box (x0, y0, w, h), crop
-- origin, view scale (x, y), hover point and radius. An equal key means the
-- tiles on the terminal are already right, so the frame emits nothing.
data HoverFallbackKey = HoverFallbackKey !Int !Int !Int !Int !Int !Int !Int !Int !Double !Double !Pt !Double
  deriving (Eq)

-- | Kitty hover brush resident state ('editHoverOverlay').
data HoverBrushState
  = BrushNone
  | BrushSprite !(Int, Int, Int, Int, Int, Int) !(Maybe (Int, Int, Int, Int, Int, Int))
    -- ^ Resident brush sprite at 'hoverBrushImgId': (qRx, qRy, halfX, halfY, sw, sh)
    --   and its current placement (ax, ay, srcX, srcY, srcW, srcH).
  | BrushFallback !HoverFallbackKey !Int
    -- ^ Extreme-zoom clipped fallback tiles uploaded at 'hoverFallbackImgId' 0 .. n-1.

-- | Kitty hover sprite cache ('editHoverOverlay').
data HoverDrv = HoverDrv
  { hdBrush      :: !HoverBrushState
    -- ^ Resident brush sprite or extreme-zoom fallback tiles.
  , hdCrossUp    :: !Bool
    -- ^ Whether 'hoverCrossImgId' (27x27 crosshair) is currently resident.
  , hdCrossPlace :: !(Maybe (Int, Int, Int, Int, Int, Int))
    -- ^ Current placement of 'hoverCrossImgId': (ax, ay, srcX, srcY, srcW, srcH).
  }

emptyHoverDrv :: HoverDrv
emptyHoverDrv = HoverDrv BrushNone False Nothing

-- | Sixel pre-hover screen buffer cached while editing ('sixelHoverOverlay').
data SixelScreenCache = SixelScreenCache
  { sscKey  :: !GfxKey
  , sscRow  :: !Int
  , sscCol  :: !Int
  , sscW    :: !Int
  , sscH    :: !Int
  , sscRgba :: !BS.ByteString
  }

-- | Sixel hover footprint currently painted over the picture ('sixelHoverOverlay').
data SixelHoverState = SixelHoverState
  { shEpoch    :: !Int
  , shGen      :: !Int
  , shHoverGen :: !Int
  , shOrigin   :: !(Int, Int)
    -- ^ Picture top-left @(row, col)@ when 'shBoxes' were painted.
  , shBoxes    :: ![(Int, Int, Int, Int)]
  }

shAbsBoxes :: SixelHoverState -> [(Int, Int, Int, Int)]
shAbsBoxes st =
  let (r0, c0) = shOrigin st
  in [ (r0 + dr, c0 + dc, dCols, dRows) | (dr, dc, dCols, dRows) <- shBoxes st ]

-- | The presented picture's tiles read so far ('adrPresented'), keyed by
-- @(idEpoch, idDen, annoItemsKey, isJust font)@. A tile is 'Nothing' when no
-- drawing paints in it (the base's pixels serve).
data PresentedCache = PresentedCache
  { prKey     :: !(Int, Int, (Int, Int), Bool)
  , prBounded :: [(Maybe Rect, Cmd)]   -- ^ The drawings' commands with their bounds (lazy: built on first use).
  , prTiles   :: !(M.Map (Int, Int) (Maybe (UArray Int Word8)))
  , prBytes   :: !Int
  }

-- | Most bytes of rendered tiles 'adrPresented' holds; past it the cache
-- starts again (a 4 MP Clone reads at most 8 MP, 32 MiB).
presentedCacheBytes :: Int
presentedCacheBytes = 64 * 1024 * 1024

-- | Released buffers worth a major collection before a retouch or undo job
-- allocates ('performMajorGC' costs 15-50 ms on the event loop).
releasedGcBytes :: Int
releasedGcBytes = 32 * 1024 * 1024

-- | Cached incremental live clone preview state for the active retouch drag.
data PreviewCache = PreviewCache
  { pcEpoch :: !Int
  , pcDen   :: !Int
  , pcAnno  :: !(Int, Int)
  , pcFont  :: !Bool
  , pcRad   :: !Double
  , pcOff   :: !(Double, Double)
  , pcFirst :: !Pt
  , pcCount :: !Int
  , pcLive  :: !LiveClonePreview
  }

-- | A picture write's progress ('adrOut').
data OutPhase
  = OutEncoding   -- ^ Flattening and encoding: Esc may still stop it.
  | OutWriting    -- ^ Committed: the file (or the clipboard) is being written.
  | OutCancelled  -- ^ Stopped by Esc before it wrote anything.
  | OutDone       -- ^ Nothing in flight.
  deriving (Eq, Show)

-- | The automatic reload's progress on the active document's file.
data ReloadState
  = RIdle
  | RSettling !FilePath !(Maybe DiskTime) !(Maybe Integer)
      -- ^ Seen changed but not yet quiet: the mtime and size it had then.
  | RLoading !FilePath
      -- ^ A 'JReload' read is in flight for this path.
  | RGaveUp !FilePath !(Maybe DiskTime)
      -- ^ This version of the file does not reload as text (binary now, or
      --   too big); Revert is the way. Retried only once the mtime moves,
      --   and only from the poll, so keystrokes never re-stat it.

-- | Cheap session counters. Bumped with 'modifyIORef'' at a handful of sites
-- and read once, at exit, by @--stats-on-exit@ — the single most useful thing
-- to attach to a bug report about a long session, and it needs no UI.
data DrvStats = DrvStats
  { stKeys    :: !(IORef Int)      -- ^ Key events applied.
  , stFrames  :: !(IORef Int)      -- ^ Frames rendered.
  , stFrameMs :: !(IORef Double)   -- ^ Total time spent rendering.
  , stFrameMax :: !(IORef Double)  -- ^ Slowest single frame.
  , stJobs    :: !(IORef Int)      -- ^ Background jobs started.
  , stKilled  :: !(IORef Int)      -- ^ Background jobs cancelled by a newer one.
  , stLints   :: !(IORef Int)      -- ^ Lint passes started.
  , stIdleGcs :: !(IORef Int)      -- ^ Idle collections performed.
  , stOpened    :: !(IORef Int)      -- ^ Files opened.
  , stGfxPlaces :: !(IORef Int)      -- ^ Pixel-graphics placements emitted.
  , stGfxBytes  :: !(IORef Integer)  -- ^ Total graphics escape bytes emitted.
  , stGfxMode   :: !(IORef String)   -- ^ Transport mode actually used on the last placement.
  , stStart     :: !Double           -- ^ Monotonic start time.
  }

newDrvStats :: IO DrvStats
newDrvStats = DrvStats
  <$> newIORef 0 <*> newIORef 0 <*> newIORef 0 <*> newIORef 0 <*> newIORef 0
  <*> newIORef 0 <*> newIORef 0 <*> newIORef 0 <*> newIORef 0
  <*> newIORef 0 <*> newIORef 0 <*> newIORef ""
  <*> getMonotonicTime

bump :: (DrvStats -> IORef Int) -> Drv -> IO ()
bump f drv = modifyIORef' (f (drvStats drv)) (+ 1)

-- | Kinds of background work the driver supervises. At most one of each runs;
-- the input reader and the main loop are deliberately not in this list.
data JobKind = JSaveAll | JSearch | JDefs | JQuickOpen | JLoad | JReplace | JJournal
             | JSvgParse   -- ^ An SVG document → scene (with its font and image loads).
             | JVecCells   -- ^ A vector picture's cell-resolution raster.
             | JVecGfx     -- ^ A vector picture's pixel-overlay raster.
             | JPageRender -- ^ The page view's current page → scene (a PDF's page, or a DOCX's laid out and painted).
             | JPagePrefetch -- ^ A neighbouring page → scene, while the view is idle.
             | JDocLayout  -- ^ A DOCX's parse, fonts and pagination, streaming checkpoints.
             | JVecGfxPrefetch -- ^ The next page's overlay raster, while the view is idle.
             | JImgDecode  -- ^ A finer decode of a reduced JPEG, for a zoom that needs it.
             | JStripTile !Int -- ^ One band of a page for the PDF fit-width layout (several slots run at once).
             | JDirList        -- ^ Async folder view directory listing (at most one in flight; latest wins).
             | JDirPeek        -- ^ The folder view's path field and breadcrumb lists: a listing or Enter's check (latest wins).
             | JDirFollow      -- ^ Follow Terminal Folder's check of the shell's new directory (latest wins).
             | JDirThumb !Int  -- ^ A folder view thumbnail (several slots run at once).
             | JQuickLook      -- ^ The folder view's Quick Look preview (plan 0050, section 4a; latest wins).
             | JFileOp         -- ^ A move or copy of files (plan 0050; one at a time, cancelled cooperatively).
             | JPdfGlyphs  -- ^ A PDF page's positioned characters, for the select tool.
             | JReload     -- ^ An automatic reload's read of a file that changed on disk.
             | JImgExport  -- ^ An edited picture flattened and encoded (Save, Save As, Copy Image).
             | JImgCrop    -- ^ A crop: the picture's annotations flattened in, the frame cut out.
             | JImgRetouch -- ^ A Clone or Heal stroke applied to the picture's base pixels.
             | JImgTransform -- ^ A whole-picture turn, flip, or resize.
             | JAnnoFont   -- ^ The face image edit mode's text is drawn with.
             | JXfer       -- ^ A kitty file transfer session (plan 0051; one at a time).
             | JGit        -- ^ The folder view's git status (plan 0050, section 5; latest wins).
             | JTextFont   -- ^ The monospace family Kitty graphical text strips draw with.
  deriving (Eq, Ord, Show)

-- | The driver's half of the vector-picture view (plan 0034). Everything here
-- is bookkeeping for background jobs; the pure model holds the scene and the
-- cell raster, and the overlay rasters live here because only the driver
-- emits them.
data VecDrv = VecDrv
  { vdrFonts    :: !FontProvider
  , vdrParse    :: !(IORef (Maybe SvgWant))
      -- ^ The parse in flight: not re-requested while it runs.
  , vdrCells    :: !(IORef (Maybe VecKey))   -- ^ The cell raster in flight.
  , vdrGfxReq   :: !(IORef (Maybe VecKey))   -- ^ The overlay raster in flight.
  , vdrGfx      :: !(IORef [(VecKey, Maybe VecRaster)])
      -- ^ The last 'vecGfxCacheSize' overlay rasters (Nothing: refused, so it
      --   is not retried for this key). Bounded by count and so by bytes: each
      --   raw buffer is at most 'maxGfxPixels' pixels.
  , vdrSceneGen :: !(IORef Int)              -- ^ Session-unique scene ids.
  , vdrPage     :: !(IORef (Maybe PageWant))  -- ^ The current-page parse in flight.
  , vdrPrefetch :: !(IORef (Maybe PageWant))  -- ^ The neighbouring-page parse in flight.
  , vdrGfxPre   :: !(IORef (Maybe VecKey))    -- ^ The next page's overlay raster in flight.
  , vdrWheelAt  :: !(IORef Double)            -- ^ When the wheel last turned a PDF page (rate limit).
  , vdrTiles    :: !(IORef (M.Map Int TileKey)) -- ^ The fit-width layout's band jobs in flight, by slot.
  , vdrStrip    :: !(IORef StripOut)            -- ^ What the fit-width layout has put on the terminal.
  , vdrGlyphs   :: !(IORef (Maybe PageWant))     -- ^ The character extraction in flight.
  , vdrDocLayout :: !(IORef (Maybe DocWant))     -- ^ The DOCX pagination in flight ('JDocLayout').
  , vdrDocEnv   :: !(IORef (M.Map (FilePath, Int) DocEnv))
  , vdrViewMemo :: !(IORef (M.Map FilePath (Bool, Bool, Int, Int)))
    -- ^ A DOCX's view (page view on, chosen by hand, page, reflow top) as it
    --   was when it left for its archive listing or was reverted, restored
    --   when it comes back ('restoreDocxView'). At most 'viewMemoMax'.
    -- ^ The layout environment of every open DOCX whose model is in memory,
    --   by (path, page-view epoch): not in the editor state, because its
    --   faces are records of closures (plan 0043 §4.1). Evicted exactly when
    --   the model is ('docxLiveEnvs'), since an unforced memo in it holds the
    --   model too.
  }

-- | A DOCX's driver-side layout environment (its faces pin at most
-- 'TS.maxDocFaces' programs and 'TS.maxDocFaceBytes', 'buildDocEnv').
data DocEnv = DocEnv
  { deEnv     :: DL.LayoutEnv
  , deMembers :: !(M.Map T.Text Z.ZipEntry)
    -- ^ The archive entries of the members the model names (pictures, SVGs,
    --   embedded fonts), from the parse's one read of the central directory:
    --   a page job or a re-pagination reads them without listing the archive
    --   again (review #4 S7). Only these, not the whole directory: an
    --   archive may have 400 000 members.
  }

-- | The terminal's side of the PDF fit-width layout and of the select
-- tool's highlight layer: which bands are uploaded (kitty image ids), where
-- each is placed now, what composite was last sent (sixel, or kitty without
-- a known cell size), and the highlight layer on screen. Every frame
-- compares what it wants against this and emits only the difference, which
-- for a scroll step on kitty is a few dozen bytes per band.
data StripOut = StripOut
  { soIds    :: !(M.Map TileKey Int)
  , soPlaced :: !(M.Map Int ((Int, Int), (Int, Int), (Int, Int, Int, Int)))
  , soNextId :: !Int
  , soFrame  :: !(Maybe String)   -- ^ The composite's identity (shown), when one is up.
  , soHl     :: !(Maybe [HlRect]) -- ^ The highlight layer's rectangles (absolute device pixels), when one is up.
  , soHlUp   :: !Bool             -- ^ The highlight swatches are uploaded.
  , soSixBox :: !(Maybe (Int, Int, Int, Int))
    -- ^ The cells (top, left, width, height) a sixel composite on screen
    --   covers: when none covers them next frame (a menu, cells chosen with
    --   @a@, the single-page layout), 'renderNow' repaints them
    --   ('damageRect'), since sixel pixels outlive the cells under them
    --   (the gaps between pages are blank cells in both frames).
  }

emptyStripOut :: StripOut
emptyStripOut = StripOut M.empty M.empty stripFirstId Nothing Nothing False Nothing

-- | Kitty image ids of the fit-width layout's bands (the single-picture
-- overlay is id 1, a client-driven animation 1..n), and of the highlight.
stripFirstId :: Int
stripFirstId = 100000

-- | Worker-side compression cache for a vector overlay raster: distinguishes
-- "not tried yet" from "tried and incompressible" so the UI thread never
-- re-runs compression on an incompressible raster.
data ZlibCache
  = ZlibUntried
  | ZlibSkip
  | ZlibReady !BS.ByteString

-- | A cached vector overlay raster: raw RGBA plus worker-computed zlib state.
data VecRaster = VecRaster
  { vrRaw  :: !BS.ByteString
  , vrZlib :: !ZlibCache
  }

-- | Overlay rasters kept: the one on screen and the one before it (so
-- zooming back out by a notch re-places without re-rendering).
vecGfxCacheSize :: Int
vecGfxCacheSize = 3

newVecDrv :: IO VecDrv
newVecDrv = do
  fp <- newFontProvider
  VecDrv fp <$> newIORef Nothing <*> newIORef Nothing <*> newIORef Nothing
            <*> newIORef [] <*> newIORef 0
            <*> newIORef Nothing <*> newIORef Nothing <*> newIORef Nothing
            <*> newIORef 0 <*> newIORef M.empty <*> newIORef emptyStripOut <*> newIORef Nothing
            <*> newIORef Nothing <*> newIORef M.empty <*> newIORef M.empty

-- | What the driver watches to decide a fresh lint pass is due: the active
-- document path, its edit counter, and the linting configuration/availability.
-- Any change re-arms the debounce (see 'lintFingerprint').
type LintFp = (Maybe FilePath, Int, Bool, Bool, [(LinterId, Bool)], LintAvail)

-- | Fingerprint the lint-relevant state. Changes here (an edit, switching
-- files, toggling a linter, or detection completing) re-arm the debounce.
lintFingerprint :: Editor -> LintFp
lintFingerprint ed =
  -- The CSV flag matters: toggling table view -> text view changes neither
  -- path nor edit counter, but the buffer re-syncs from the table and the
  -- diags need a fresh pass (lintRequest is Nothing while in table mode).
  ( edPath ed, edEditSeq ed, isJust (edCsv ed)
  , cfgLint cfg, cfgLintOn cfg, edLintAvail ed )
  where cfg = edConfig ed

-- | What the driver watches to decide the crash-recovery journals are out of
-- date: the config key plus, per document that would lose content in a crash,
-- its journal name and its own edit counter. See 'Editor.journalFingerprint'.
type JournalFp = (Bool, [(FilePath, Int)])

-- | Identity of an on-screen kitty/sixel placement: re-emitted only when any
-- part of this changes (or after a full redraw invalidated the terminal).
data GfxKey = GfxKey
  { gkPath :: !(Maybe FilePath)
  , gkCrop :: !(Int, Int, Int, Int)
  , gkGeom :: !(Int, Int, Int, Int)     -- ^ (top, left, tw, th) of the text area.
  , gkPx   :: !(Int, Int)               -- ^ Cell pixel size in effect.
  , gkKind :: !GfxKind
  , gkScene :: !Int                     -- ^ A vector picture's scene id (0 for a bitmap): a re-parse re-places.
  , gkEpoch :: !Int                     -- ^ The picture model ('idEpoch'): a crop, or undoing one, re-places.
  , gkDen   :: !Int                     -- ^ The bitmap's decode scale ('idDen'): a refined decode re-places.
  , gkHl    :: ![HlRect]                -- ^ Sixel only: highlights burned into the payload
                                        --   (absolute device pixels): the rubber band of a
                                        --   drag, the PDF select tool's lines. Kitty draws
                                        --   them as a layer of their own ('hlOverlay').
  , gkAnno  :: !(Int, Int, Bool)        -- ^ A bitmap's committed annotations ('annoItemsKey')
                                        --   and whether the text face is in: a change re-places.
  , gkDraft :: !Int                     -- ^ Sixel only: the generation of the drawing in progress,
                                        --   burned into the payload (-1: none). Kitty draws it as
                                        --   a layer of its own ('editDraftOverlay').
  , gkFrame :: !Int                     -- ^ Displayed animation frame. Static under
                                        --   real kitty (the terminal loops natively);
                                        --   the editor's tick steps it elsewhere —
                                        --   a cheap placement swap on static-kitty
                                        --   terminals, a full re-place on sixel.
  } deriving (Eq, Show)

-- | Persist the recent-files list when its path set/order changed (opens,
-- closes and saves reorder it; cursor moves alone do not, so this is not a
-- per-keystroke write). Final positions are written once more on exit.
maybePersistRecents :: Drv -> IORef Editor -> IO ()
maybePersistRecents drv editorRef = do
  ed <- readIORef editorRef
  let paths = map rePath (edRecent ed)
  old <- readIORef (drvRecents drv)
  when (paths /= old) $ do
    saveRecentFile (recentsForPersist ed)
    writeIORef (drvRecents drv) paths

-- | The open folder, the open documents in order, and which is active — what
-- the session file records apart from cursor positions.
type SessionShape = (Maybe FilePath, [FilePath], Int)

-- | Persist the session when its shape changed, on exactly the recents' terms:
-- opening, closing and switching files rewrite the file; typing and moving the
-- cursor do not. Positions are written once more on exit — but writing during
-- the session is what makes @--restore@ useful after a SIGKILL, which is the
-- case that has no exit at all.
maybePersistSession :: Drv -> IORef Editor -> IO ()
maybePersistSession drv editorRef = do
  ed <- readIORef editorRef
  let shape = sessionShape ed
  old <- readIORef (drvSession drv)
  when (shape /= old) $ do
    -- The key is re-evaluated here, from the folder in the shape that just
    -- changed: opening a folder mid-session sends this write to the new key and
    -- leaves the old key's file as its last write left it.
    _ <- persistSession ed
    -- forced: the comparison above stops at the first difference, and an
    -- unevaluated component holds the editor it came from
    writeIORef (drvSession drv) $! forceShape shape
  where
    forceShape sh@(f, ps, i) = maybe () (\x -> length x `seq` ()) f `seq` sum (map length ps) `seq` i `seq` sh

-- | Collapse a run of consecutive drag events (same button) to its last one.
--
-- A terminal reporting motion can deliver dozens of drag events per batch; only
-- the final position matters, since each simply moves the selection end. The
-- intermediate ones cost a full pure update each and change nothing that is
-- ever displayed. Presses, releases and any other key break the run.
coalesceDrags :: [Key] -> [Key]
coalesceDrags (KMouse a : rest@(KMouse b : _))
  | meDrag a && meDrag b && meButton a == meButton b = coalesceDrags rest
coalesceDrags (k : ks) = k : coalesceDrags ks
coalesceDrags []       = []

-- | Collapse consecutive no-button hover motions in image edit mode while
-- preserving every left-drag point for freehand/retouch strokes.
coalesceHover :: [Key] -> [Key]
coalesceHover (KMouse a : rest@(KMouse b : _))
  | meDrag a && meDrag b && meButton a == MBNone && meButton b == MBNone = coalesceHover rest
coalesceHover (k : ks) = k : coalesceHover ks
coalesceHover []       = []

-- A message from a background search/replace worker to the main loop.
data SearchMsg
  = SMFile     !Int !FileResult   -- ^ gen, one file's disk matches.
  | SMSaveProgress !Int
  | SMSaveDone ![Written] !(Maybe String)
  | SMSearchError !Int !String
  | SMProgress !Int !Int          -- ^ gen, files scanned so far.
  | SMDone     !Int !Bool         -- ^ gen, whether the global cap was hit.
  | SMReplaceDone !Int            -- ^ total occurrences replaced (open + on-disk).
  | SMStaged !ReplaceReq ![(FilePath, LoadResult)]
      -- ^ Files read for a staged Replace All; the loop applies the (pure)
      --   staging and reveals them.
  | SMDefFile  !Int !FileResult   -- ^ def-gen, one file's definition sites.
  | SMDefDone  !Int               -- ^ def-gen, the definition scan finished.
  | SMQuickFiles !Int ![FilePath] -- ^ quick-gen, a batch of workspace-relative file paths.
  | SMQuickError !Int !String
  | SMQuickDone  !Int !Bool             -- ^ quick-gen, the quick-open walk finished.
  | SMLint       !Int !FilePath ![Diag]  -- ^ lint-gen, one file's diagnostics (empty list clears old squiggles).
  | SMLintAvail  !LintAvail       -- ^ detected linter availability (from the startup / on-demand probe).
  | SMSvgParsed  !SvgWant !Int !Bool !(Either String (Scene, SceneSize, [String]))
      -- ^ An SVG parse finished: the request it answers, the scene id it was
      --   given, whether it ran before font discovery finished, and the
      --   scene with its notes (or why there is none).
  | SMFontsReady
      -- ^ System-font discovery finished.
  | SMVecCells   !VecKey !(Maybe (Image, Bool, [String]))
      -- ^ A cell raster finished (Nothing: refused or failed); the flag says
      --   the budget ran out.
  | SMVecGfx     !Bool !VecKey !(Maybe (VecRaster, [String]))
      -- ^ (whether it was a prefetch)
  | SMPageParsed !PageWant !Int !Bool !(Either String (Scene, SceneSize, [String]))
      -- ^ A PDF page's scene: the request, its scene id, drawn before fonts
      --   were known, the scene and its notes.
  | SMDocParsed !DocWant DocEnv !DocxParsed
      -- ^ A DOCX pagination parsed its package and built its layout
      --   environment (which the driver keeps; the model goes to the editor).
  | SMDocPaged  !DocWant !Int ![DL.PageStart] !Bool
      -- ^ Checkpoints, from the given index on; whether the last is the end.
  | SMDocFailed !DocWant !String
      -- ^ The pagination could not run (the file changed, it would not parse).
  | SMDocStale  !DocWant !Int
      -- ^ A page job laid this page out and did not arrive at the next checkpoint.
  | SMPageGlyphs !PageWant ![PageGlyph]
      -- ^ A PDF page's positioned characters, for the select tool (empty
      --   when there are none or they could not be read).
  | SMStripTile !TileKey !(Maybe TileBits) !Bool
      -- ^ A band of the fit-width layout (Nothing: it could not be drawn),
      --   and whether its drawing ran out of budget.
      -- ^ An overlay raster finished, as the RGBA payload to place.
  | SMDirListed !Int !FilePath ![DV.ListItem] !(Maybe Day) !(Maybe DiskTime) !(Maybe (Maybe FilePath))
  | SMDirListFailed !Int !FilePath !String   -- ^ The folder view's listing failed: why (gone, unreadable).
  | SMGitStatus !(FilePath, Int, Int) !GitResult  -- ^ A folder's git status (the request it answers: 'gdKey').
  | SMDirPeek !Int !FilePath !(Either String [(String, Bool)])
  | SMDirResolved !ResolveFor !Int !DirResolve
      -- ^ An async folder-view listing finished: generation, path, entries,
      --   directory mtime, and @Just expSel@ if the folder should be revealed
      --   in the explorer provided the explorer's selection is still @expSel@.
  | SMFileOpProgress !Int !FO.Progress
      -- ^ A move or copy's progress (run number; throttled by the job).
  | SMFileOpDone !Int !FO.Plan !FO.OpReport
      -- ^ A move or copy finished, was cancelled, or failed item by item.
  | SMDirThumb !ThumbKey !(Maybe BS.ByteString)
  | SMQuickLook !QLWant !QLResult !(Maybe BS.ByteString)
      -- ^ A Quick Look preview was made for this request (its picture's
      --   RGBA when it has one).
      -- ^ A folder view thumbnail, padded to its box (Nothing: the file has
      --   none it can show, so its icon stays).
  | SMImgDecoded !ImgWant !(Either String Image)
      -- ^ A finer JPEG decode finished (or why there is none).
  | SMJournal    ![(FilePath, Int)] !Int
      -- ^ A write-behind pass finished: the journals that now hold their
      --   document's content as of the given edit counter, and how many writes
      --   failed. Journals that were skipped because the document had been
      --   saved meanwhile are in neither number.
  | SMImageOut   !ImageOut !(Either String ImageWritten)
      -- ^ A picture write's outcome ('EffImageOut'): written to its file or
      --   the clipboard, or why not. Applied only if it is the request input
      --   is waiting for ('imageOutResult').
  | SMCropped    !CropReq !(Either String Image)
      -- ^ A crop's new base picture ('EffCropImage'), or why there is none.
      --   Applied only if it is the request input is waiting for ('cropResult').
  | SMRetouched  !RetouchReq !(Either String RetouchApplied)
      -- ^ A Clone/Heal stroke's before/after patches, pre-patched base and any baked annotations ('EffRetouchImage'), or why it failed.
  | SMTransformed !TransformReq !(Either String Image)
      -- ^ A whole-picture turn/flip/resize result ('EffTransformImage'), or why it failed.
  | SMUndoStep !UndoReq !(Either String BaseImg)
      -- ^ Heavy undo/redo step result ('EffUndoStep'), or why it failed.
  | SMAnnoFont   !(Maybe AnnoFont)
  | SMTextFont   !(Maybe TextFaceSet)
      -- ^ The face image edit mode's text is drawn with (Nothing: none found).
  | SMReloaded   !FilePath !(Maybe DiskTime) !(Maybe LoadOutcome)
      -- ^ An automatic reload's read finished ('maybeAutoReload'): the mtime
      --   it was started for, and what the file now opens as, or Nothing when
      --   it changed or vanished while it was being read (tried again).

------------------------------------------------------------------------------
-- Main loop

-- One thing the loop woke up for.
data LoopAction = GotKey !Key | GotLoad !LoadOutcome | GotSearch !SearchMsg | GotTerm !TermMsg
                | GotXfer !XferMsg
                | Tick | FsTick | ImgTick | LintTick | JournalTick | IdleTick | StatTick | SyncTick
                | TypeAheadTick !Int | CaretTick !(Int,Int)

-- Spinner animation interval (µs) while a background file load is in progress.
spinnerDelayUs :: Int
spinnerDelayUs = 100000

-- Interval (µs) between filesystem freshness passes. Each pass is a handful of
-- stat calls (open files + expanded explorer directories) — far cheaper than a
-- keystroke; directories are re-listed only when their mtime actually moved.
fsPollDelayUs :: Int
fsPollDelayUs = 2000000

-- | An automatic reload waits until the file has stopped changing, so it never
-- installs a file caught half-written: its mtime must be at least this old,
-- or unchanged (with its size) since the previous look.
reloadQuietS :: NominalDiffTime
reloadQuietS = 0.5

-- | How soon (µs) the poll looks again at a changed file that was not yet
-- quiet, instead of the full 'fsPollDelayUs'.
reloadRecheckUs :: Int
reloadRecheckUs = 300000

-- Debounce (µs) between the last edit and running the linters, so a burst of
-- keystrokes triggers a single lint pass once typing settles.
lintDebounceUs :: Int
lintDebounceUs = 500000

-- Minimum (µs) between the starts of two lint passes. The debounce alone has no
-- rate limit: typing in 600 ms bursts starts a pass per burst, each spawning
-- external processes over the whole buffer. A pass that would start too soon is
-- deferred, not dropped — the debounce re-arms and it runs when the floor lifts.
lintMinIntervalUs :: Int
lintMinIntervalUs = 2000000

-- Write-behind delay (µs) between the last edit and journalling the documents
-- that have unsaved changes. Two seconds of active typing costs one write of a
-- few KB, which is nothing next to what the linter already does — and the
-- upper bound on what a crash can take with it.
--
-- It is the *floor* of the pure 'journalDelayUs', which spaces the passes
-- further apart when the buffers being rewritten are large enough for the
-- traffic to matter. Every ordinary file sits exactly here.
journalDebounceUs :: Int
journalDebounceUs = journalMinDelayUs

-- Hard cap (µs) on any one linter invocation; a tool that hangs is terminated
-- and yields no diagnostics rather than wedging the runner thread.
lintTimeoutUs :: Int
lintTimeoutUs = 10000000

-- Hard cap (µs) on a whole lint pass, however many tools it runs.
lintPassTimeoutUs :: Int
lintPassTimeoutUs = 20000000

-- Quiet period (µs) after which the editor runs one major collection so the
-- heap left behind by a big transient (a CSV parse, a workspace search, a
-- closed document) is actually collected and handed back.
--
-- Without it nothing is ever collected while the user is reading rather than
-- typing: the mutator stops allocating, so no GC is scheduled, so the process
-- keeps the high-water mark of everything it has ever opened — measured
-- 2.5 GB still resident after opening *and closing* a 32 MB CSV. Fires at most
-- once per idle period (it re-arms only when something happens), so a session
-- left open overnight costs exactly one collection.
idleGcDelayUs :: Int
idleGcDelayUs = 30000000

eventLoop :: IORef Editor -> IORef (Maybe Screen) -> IORef String
          -> TQueue Key -> Drv -> ByteSource -> IO ()
eventLoop editorRef prevRef titleRef q drv _src = do
  pollT0 <- registerDelay fsPollDelayUs
  idle0  <- armIdle
  tickRef <- newIORef Nothing
  imgRef  <- newIORef Nothing
  caretRef <- newIORef Nothing
  taRef   <- newIORef Nothing
  runLoop tickRef imgRef caretRef taRef pollT0 Nothing Nothing idle0
  where
    loadQ   = drvLoadQ drv
    searchQ = drvSearchQ drv
    -- Arm the idle-collection timer. Re-armed by every branch that does work,
    -- so it only fires after a genuinely quiet stretch.
    armIdle = Just <$> registerDelay idleGcDelayUs
    -- The loop carries four software timers: 'pollT' (filesystem freshness),
    -- 'mlint' (the lint debounce, armed when the lint fingerprint changes),
    -- 'mjour' (the crash-recovery journal write-behind, armed the same way)
    -- and 'midle' (the idle collection, disarmed once it has fired).
    -- The animation timers live in refs, not in the loop's arguments,
    -- and are *kept* across iterations: a timer re-created on every wake-up
    -- never fires while events arrive faster than its delay, and with mouse
    -- motion reporting on, moving the pointer over an animated image (or
    -- holding a key during a load) froze it. One is replaced only once it
    -- has fired or its delay has changed, and dropped when nothing animates.
    keepTimer ref want = case want of
      Nothing -> writeIORef ref Nothing >> pure Nothing
      Just us -> do
        cur <- readIORef ref
        case cur of
          Just (us', tv) | us' == (us :: Int) -> pure (Just tv)
          _ -> do tv <- registerDelay us
                  writeIORef ref (Just (us, tv))
                  pure (Just tv)
    -- A changed generation restarts the interval. Mouse motion and other
    -- unrelated wake-ups reuse the existing timer.
    generationTimer ref delay token = case token of
      Nothing -> writeIORef ref Nothing >> pure Nothing
      Just g -> do
        cur <- readIORef ref
        case cur of
          Just (g',_) | g' == g -> pure cur
          _ -> do
            tv <- registerDelay delay
            let armed = Just (g,tv)
            writeIORef ref armed
            pure armed
    runLoop tickRef imgRef caretRef taRef pollT0' mlint0 mjour0 midle0 = loop pollT0' mlint0 mjour0 midle0
     where
     loop pollT mlint mjour midle = do
      -- While a file is loading or a search is running, arm a timer so the
      -- spinner animates; otherwise block purely on input / load / search results.
      beforeWalk <- readIORef editorRef
      owner <- readTVarIO (drvQuickGen drv)
      ed0 <- case reconcileWalk owner beforeWalk of
        (_, []) -> pure beforeWalk
        (next, effects) -> do
          ready <- performEffects drv effects next
          writeIORef editorRef ready
          pure ready
      -- Animate only when something is visibly moving: a file load spinner, a
      -- running search whose panel is on screen, or the About-box wordmark
      -- (which ticks faster, and stops re-arming once it has settled).
      -- A file drag held near the top or the bottom of the folder view's grid
      -- scrolls it on the same timer (plan 0050).
      mtick <- keepTimer tickRef $
                 if isJust (edLoading ed0) || (searchRunning ed0 && searchViewActive ed0)
                   then Just spinnerDelayUs
                   else if dragScrolling ed0 then Just dragScrollUs
                   else if aboutAnimating ed0 then Just aboutTickUs else Nothing
      -- A separate timer steps an animated image when the editor drives the
      -- animation (half-block cells or a sixel placement; a kitty terminal
      -- loops natively so 'imageTickUs' is Nothing there). Armed with the
      -- current frame's own delay, and not at all once nothing is animating —
      -- a still image costs nothing, like the settled About box.
      mimg <- keepTimer imgRef (imageTickUs ed0)
      -- The folder view's type-ahead text clears a second after the last
      -- letter: one timer per generation of it (each letter is a new one),
      -- kept across wake-ups like the others.
      mta <- generationTimer taRef typeAheadUs (typeAheadDue ed0)
      focused <- readIORef (drvFocused drv)
      mcaret <- generationTimer caretRef 600000 (if focused then imageCaretKey ed0 else Nothing)
      -- The terminal panel's process sampler and the Terminal Activity
      -- report's clock: one timer, armed only while a terminal lives or
      -- the report is the active document ("Cmedit.TermDrv").
      mstat <- termSchedule (drvTerm drv) (termSampleWants ed0) (reportActive ed0) (reportInterval ed0)
      -- Synchronized-output (?2026) hold timeout: one kept timer, armed only
      -- while a terminal holds ?2026 so the live screen paints after ~150 ms
      -- even if no further output arrives.
      msync <- syncSchedule (drvTerm drv) (termSyncDue ed0)
      action <- atomically $
                (GotLoad   <$> readTQueue loadQ)
        `orElse` (GotSearch <$> readTQueue searchQ)
        `orElse` (GotKey    <$> readTQueue q)
        `orElse` (GotTerm   <$> readTBQueue (tdQueue (drvTerm drv)))
        `orElse` (GotXfer   <$> readTQueue (xdOut (drvXfer drv)))
        `orElse` (case mtick of
                    Just tv -> readTVar tv >>= check >> pure Tick
                    Nothing -> retry)
        `orElse` (case mimg of
                    Just tv -> readTVar tv >>= check >> pure ImgTick
                    Nothing -> retry)
        `orElse` (case mcaret of
                    Just (g,tv) -> readTVar tv >>= check >> pure (CaretTick g)
                    Nothing -> retry)
        `orElse` (case mta of
                    Just (g, tv) -> readTVar tv >>= check >> pure (TypeAheadTick g)
                    Nothing -> retry)
        `orElse` (case mlint of
                    Just tv -> readTVar tv >>= check >> pure LintTick
                    Nothing -> retry)
        `orElse` (case mjour of
                    Just tv -> readTVar tv >>= check >> pure JournalTick
                    Nothing -> retry)
        `orElse` (case mstat of
                    Just tv -> readTVar tv >>= check >> pure StatTick
                    Nothing -> retry)
        `orElse` (case msync of
                    Just tv -> readTVar tv >>= check >> pure SyncTick
                    Nothing -> retry)
        `orElse` (case midle of
                    Just tv -> readTVar tv >>= check >> pure IdleTick
                    Nothing -> retry)
        `orElse` (readTVar pollT >>= check >> pure FsTick)
      case action of
        -- A background load finished: install it, apply any pending result-jump,
        -- and drop the spinner.
        GotLoad o -> do
          modifyIORef' editorRef (applyPendingDoc . applyPendingJump . endLoading . applyOutcome setLoadedNew imageLoadedNew o)
          edQ <- readIORef editorRef >>= drainOpenQueue drv
          writeIORef editorRef edQ
          syncTermSize
          fillPagerNow drv editorRef
          maybePersistRecents drv editorRef
          maybePersistSession drv editorRef
          case o of
            OutText p _  -> notifyUnfocused drv ("Finished loading " ++ takeFileName p)
            OutImage p _ -> notifyUnfocused drv ("Finished loading " ++ takeFileName p)
            OutPaged pg  -> notifyUnfocused drv ("Finished indexing " ++ takeFileName (pgPath pg))
            OutPdf p _   -> notifyUnfocused drv ("Finished reading " ++ takeFileName p)
            OutDoc p _   -> notifyUnfocused drv ("Finished reading " ++ takeFileName p)
            OutDocx p _ _ _ _ -> notifyUnfocused drv ("Finished reading " ++ takeFileName p)
            OutBook p _  -> notifyUnfocused drv ("Finished reading " ++ takeFileName p)
            OutError _   -> pure ()
          renderNow drv editorRef prevRef titleRef
          -- A load installed a fresh buffer (fingerprint changed): (re-)arm lint.
          mlint' <- maybeArmLint mlint
          mjour' <- maybeArmJournal mjour
          idle' <- armIdle
          loop pollT mlint' mjour' idle'
        -- A streamed search/replace result: drain the whole backlog and fold it
        -- in before a *single* repaint — a broad search (a common word over a huge
        -- tree) floods thousands of results, and repainting per result would peg
        -- the terminal and freeze the UI. Only repaint when the panel is on screen.
        GotSearch msg -> do
          rest <- atomically (flushTQueue searchQ)
          let msgs = msg : rest
          mapM_ handleSearchMsg msgs
          -- A picture write that settled lets a control-socket open that
          -- waited for it go ('ctlBusy' counts 'edImageBusy').
          ctlWaited <- ctlQueued <$> readIORef editorRef
          when ctlWaited (coupleUpkeep (maxCtlConns + 1))
          ed <- readIORef editorRef
          -- A picture save that was the last step of a quit ends the session.
          if edQuit ed then pure () else do
            -- A lint result for the active file, or fresh availability while the
            -- settings dialog is open, must repaint even when no panel is shown.
            let lintRepaint = any (lintAffectsView ed) msgs
                fileOpMsg = any isFileOpMsg msgs
            when (searchViewActive ed || edFocus ed == FDefPick || edFocus ed == FQuickOpen
                    || lintRepaint || ctlWaited || fileOpMsg) $
              renderNow drv editorRef prevRef titleRef
            -- Detection completing (SMLintAvail) changes the fingerprint, which
            -- arms the initial lint for a file opened before any keystroke.
            mlint' <- maybeArmLint mlint
            mjour' <- maybeArmJournal mjour
            idle' <- armIdle
            loop pollT mlint' mjour' idle'
        -- Advance the spinner(s) / About animation one frame.
        Tick -> do
          writeIORef tickRef Nothing
          modifyIORef' editorRef (dragTick . tickLoading . searchTick . tickAbout)
          renderNow drv editorRef prevRef titleRef
          armIdle >>= loop pollT mlint mjour
        -- A blink does not count as user activity or delay idle collection.
        CaretTick g -> do
          writeIORef caretRef Nothing
          modifyIORef' editorRef (tickImageCaret g)
          renderNow drv editorRef prevRef titleRef
          loop pollT mlint mjour midle
        TypeAheadTick g -> do
          writeIORef taRef Nothing
          modifyIORef' editorRef (typeAheadExpire g)
          renderNow drv editorRef prevRef titleRef
          armIdle >>= loop pollT mlint mjour
        -- Advance only if the editor still owns playback.
        ImgTick -> do
          writeIORef imgRef Nothing
          modifyIORef' editorRef tickImage
          renderNow drv editorRef prevRef titleRef
          armIdle >>= loop pollT mlint mjour
        -- The debounce fired: run the linters for the active document (if any
        -- still apply) and disarm the timer.
        LintTick -> do
          started <- fireLint
          -- Deferred by the rate floor: keep the timer armed so it runs shortly.
          mlint' <- if started then pure Nothing
                               else Just <$> registerDelay lintMinIntervalUs
          armIdle >>= loop pollT mlint' mjour
        -- The write-behind fired: journal every modified document whose
        -- journal is out of date, then disarm (the next edit re-arms). A pass
        -- that could not start because the previous one is still writing is
        -- deferred, not dropped — the same bargain 'LintTick' strikes.
        JournalTick -> do
          started <- writeJournals drv editorRef
          mjour' <- if started then pure Nothing
                               else Just <$> registerDelay journalDebounceUs
          armIdle >>= loop pollT mlint mjour'
        -- The editor has been quiet: collect once, so a transient spike (a
        -- parsed table, a finished search, a closed document) is released
        -- instead of held for the rest of the session. Not re-armed — the next
        -- thing that happens arms it again.
        IdleTick -> do
          bump stIdleGcs drv
          performMajorGC
          loop pollT mlint mjour Nothing
        -- Periodic filesystem freshness pass; repaint only if it changed anything.
        FsTick -> do
          sweepExpiredGfxProbe drv
          changed <- pollFs drv editorRef
          -- a commit or an add in a terminal moves the index: badges again
          gitPoll drv
          gitUpkeep drv editorRef
          settling <- maybeAutoReload True drv editorRef
          -- The live counters ride the freshness poll rather than arming a
          -- timer of their own: a 2 s cadence is plenty for a diagnostic, and
          -- with the key off this is one Bool test every two seconds.
          statsChanged <- refreshStatsLine drv editorRef
          when (changed || statsChanged) $ renderNow drv editorRef prevRef titleRef
          -- A quiet poll is not activity: keep the idle timer running so a
          -- 2-second poll can never starve the idle collection.
          midle' <- if changed then armIdle else pure midle
          registerDelay (if settling then reloadRecheckUs else fsPollDelayUs)
            >>= \pt -> loop pt mlint mjour midle'
        -- The sampler's timer: read the process trees that are due, fold
        -- them into the terminals' statistics, regenerate the report if it
        -- is the active document. Repaint only what can have changed: the
        -- header's figures while a command runs, the report, a note. Like a
        -- quiet poll this is not activity, so the idle timer is left alone.
        StatTick -> do
          edS <- readIORef editorRef
          termTick (drvTerm drv) (termSampleWants edS) (reportActive edS)
          syncPaused
          regen <- reportUpkeep False
          ed <- readIORef editorRef
          when (regen || edStatus ed /= edStatus edS) $
            renderNow drv editorRef prevRef titleRef
          loop pollT mlint mjour midle
        -- Synchronized-output (?2026) timeout: release expired frame holds
        -- and repaint the live screen even when no more output arrived.
        SyncTick -> do
          clearSyncTimer (drvTerm drv)
          now <- getMonotonicTime
          ed0 <- readIORef editorRef
          let ed1 = termExpireSync now ed0
          writeIORef editorRef ed1
          when (termShowing ed1) $ renderNow drv editorRef prevRef titleRef
          loop pollT mlint mjour midle
        -- Terminal output: fold in what is queued (up to a byte budget, so a
        -- flood still repaints), send the emulator's replies, repaint once.
        GotTerm m -> do
          msgs <- drainTermMsgs (drvTerm drv) m
          now <- getMonotonicTime
          edBefore <- readIORef editorRef
          forM_ msgs $ \msg -> do
            ed <- readIORef editorRef
            ed' <- case msg of
              TMOut tid bs -> let (e1, effs) = termOutputAt now tid bs ed in performEffects drv effs e1
              TMExit tid st -> do
                clearPausedTerm (drvTerm drv) tid
                -- marks still waiting for a sample fold without it (the
                -- shell has gone), before the exit
                waiting <- takeAllMarks (drvTerm drv) tid
                edM <- foldM (\e (c, ms) -> let (e1, effs) = termMarks c tid Nothing ms e in performEffects drv effs e1)
                             ed waiting
                clk <- termClock (drvTerm drv)
                pure (termExited tid st (termSetClock clk edM))
              TMNote t -> pure (setStatus t ed)
              TMCtl cid req -> let (e1, effs) = ctlRequest cid req ed in performEffects drv effs e1
              TMFilter gen res -> pure (filterDone gen res ed)
              -- a tree the sampler read: folded unless its shell has gone
              -- (a restart, a close); a final one lets its marks fold
              TMSample key tid pid final msn -> do
                live <- sampleLanded (drvTerm drv) tid pid
                -- (and the shell still runs: a sample taken before its
                -- exit is not folded after it)
                let running = any ((== tid) . swId) (termSampleWants ed)
                if not live then pure ed else do
                  clk <- termClock (drvTerm drv)
                  ed1 <- case msn of
                    Just sn | not final, running -> let (e1, effs) = termSample clk tid sn ed in performEffects drv effs e1
                    _ -> pure ed
                  pumpMarks drv tid (if final then Just (key, msn) else Nothing) ed1
              TMLink req found -> case (lkAct req, found, lkTarget req) of
                (LinkHover, _, _) -> pure (termLinkResolved req found ed)
                (LinkOpen, Just fp, LinkPath _ ml mc) ->
                  let (e1, effs) = openLinkedFile fp ml mc ed in performEffects drv effs e1
                (LinkOpen, _, LinkPath p _ _) ->
                  pure (setStatus (T.pack ("No file " ++ p ++ (if null (lkCwd req) then "" else " in " ++ lkCwd req))) ed)
                _ -> pure ed
              -- an automatic scan that finds no file leaves the status
              -- line alone: it may be saying how the command went
              TMErrors manual tid cmd errs found -> pure (termErrorsFound manual tid cmd errs found ed)
            writeIORef editorRef ed'
          syncTermSize
          syncPaused
          regen <- reportUpkeep (any isExit msgs)
          ed <- readIORef editorRef
          -- Repaint whenever something on screen can have changed, the panel
          -- hidden or not: a file the socket opened, an edit a filter made,
          -- the problem count, a note (a few counters and the status line,
          -- never a walk of a document).
          -- A batch of samples alone changes the panel only while a
          -- command runs (the header's figures; an idle shell shows its
          -- directory), so an idle shell's refresh does not repaint.
          let shown = if all isSample msgs then any swBusy (termSampleWants ed) || any swBusy (termSampleWants edBefore)
                      else True
          when ((termShowing ed && shown) || any isNote msgs || regen || visibleSig ed /= visibleSig edBefore) $
            renderNow drv editorRef prevRef titleRef
          -- A file opened through the socket or a buffer a filter rewrote is
          -- a new fingerprint: lint and the journal follow, as after a key.
          if any isDocMsg msgs
            then do
              mlint' <- maybeArmLint mlint
              mjour' <- maybeArmJournal mjour
              armIdle >>= loop pollT mlint' mjour'
            -- the sampler's results are not activity (like its tick): they
            -- leave the idle collection's timer alone
            else if all isSample msgs then loop pollT mlint mjour midle
            else armIdle >>= loop pollT mlint mjour
        -- A file transfer's commands and progress (plan 0051). Its bytes go
        -- out here, between frames, so they never split a frame's sequences;
        -- at most 'xferWriteBudget' a pass, so keys are read in between.
        GotXfer m -> do
          changed <- xferPump drv editorRef m
          when changed $ renderNow drv editorRef prevRef titleRef
          if changed then armIdle >>= loop pollT mlint mjour else loop pollT mlint mjour midle
        -- A key: drain everything else already queued and apply the whole batch
        -- before a single repaint (so held keys / fast typing never lag).
        GotKey k -> do
          syncPaused
          rest <- atomically (flushTQueue q)
          -- (while editing a picture, keep every button-drag step for freehand
          -- strokes, but still coalesce no-button hover motions so a burst draws once)
          edNow <- readIORef editorRef
          keep <- applyBatch ((if editingImage edNow then coalesceHover else coalesceDrags) (k : rest))
          if keep
            then do
              syncTermSize
              -- A resize (or any path that moved the paged view without going
              -- through its key handler) may need a different window.
              fillPagerNow drv editorRef
              maybePersistRecents drv editorRef
              maybePersistSession drv editorRef
              -- Switching to a document flagged stale while it was inactive
              -- (or a focus-in's poll) can start its reload now; a file not
              -- yet quiet brings the next poll forward.
              settling <- maybeAutoReload False drv editorRef
              pollT' <- if settling then registerDelay reloadRecheckUs else pure pollT
              -- The Terminal Activity report, when this batch switched to it
              -- (or it is due anyway).
              _ <- reportUpkeep False
              renderNow drv editorRef prevRef titleRef
              -- Edits/undo/redo/file-switch changed the fingerprint → debounce.
              mlint' <- maybeArmLint mlint
              mjour' <- maybeArmJournal mjour
              idle' <- armIdle
              loop pollT' mlint' mjour' idle'
            else pure ()   -- quit or EOF: stop the loop

    isNote (TMOut _ _) = False
    isNote (TMExit _ _) = False
    isNote TMSample{} = False
    isNote TMLink{} = False
    isNote _ = True
    isExit (TMExit _ _) = True
    isExit _ = False
    isDocMsg (TMCtl _ _) = True
    isDocMsg (TMFilter _ _) = True
    isDocMsg (TMLink r _) = lkAct r == LinkOpen   -- a click's file opened
    isDocMsg _ = False
    isSample TMSample{} = True
    isSample _ = False
    -- What a repaint after terminal messages must notice besides the panel:
    -- the document shown and its text, its problems, the focus and the
    -- overlays, the status line.
    visibleSig e = ( edDocId e, edDocSeq e, edEditSeq e, length (edDiags e), fileCount e
                   , (edFocus e, isJust (edDialog e), isJust (edLoading e)), edStatus e )
    -- Regenerate the Terminal Activity report from the driver's clock when
    -- it is the active document and due (or @force@: its terminals
    -- changed). 'True' when it did.
    reportUpkeep force = do
      ed <- readIORef editorRef
      want <- reportWanted (drvTerm drv) (reportActive ed) (fromMaybe 1 (reportInterval ed)) force
      case want of
        Nothing -> pure False
        Just fresh -> do
          clk <- termClock (drvTerm drv)
          writeIORef editorRef $! reportRefresh fresh clk ed
          reportDone (drvTerm drv)
          pure True
    -- Each pty follows the panel's grid (a resize, a drag of its edge, a
    -- maximise): once per batch, not per key.
    syncTermSize = do
      ed <- readIORef editorRef
      let (ed1, effs) = termSyncSize ed
      performEffects drv effs ed1 >>= writeIORef editorRef
      coupleUpkeep (maxCtlConns + 1)
    -- The coupling's derived state: a waiting client's tab, the next queued
    -- control-socket open once nothing loads, the problem list's share of
    -- the errors read from output. An open that settled at once (a small
    -- file, text) lets the next queued one go now; one that loads in the
    -- background waits for its 'GotLoad'.
    coupleUpkeep :: Int -> IO ()
    coupleUpkeep n = do
      ed <- readIORef editorRef
      let (ed2, effs2) = coupleSync ed
      ed3 <- performEffects drv effs2 ed2
      writeIORef editorRef ed3
      when (n > 1 && ctlQueued ed3 && length (pcCtlQueue (couple ed3)) < length (pcCtlQueue (couple ed))) $
        coupleUpkeep (n - 1)
    syncPaused = do
      gone <- prunePaused (drvTerm drv)
      unless (null gone) $
        modifyIORef' editorRef (\e -> foldl (\acc tid -> termPaused tid Nothing acc) e gone)

    handleSearchMsg msg = case msg of
      SMSaveProgress n -> modifyIORef' editorRef (\e -> e { edSaving = fmap (\(_,total) -> (n,total)) (edSaving e) })
      SMSaveDone written failure -> do
        e <- readIORef editorRef
        let (saved, effects) = finishBatch written failure e
            (next, more) = if null written then (saved, []) else rerunOnSave saved
        unless (null written) $ modifyIORef' (drvGit drv) (\g -> g { gdBump = gdBump g + 1 })
        performEffects drv (effects ++ more) next >>= writeIORef editorRef
      SMSearchError gen err -> modifyIORef' editorRef (searchFailed gen err)
      SMFile gen fr     -> modifyIORef' editorRef (searchFileFound gen fr)
      SMProgress gen n  -> modifyIORef' editorRef (searchProgress gen n)
      SMDone gen trunc  -> do
        modifyIORef' editorRef (searchDone gen trunc)
        cur <- readTVarIO (drvSearchGen drv)
        when (gen == cur) $ do
          ed <- readIORef editorRef
          let n = maybe 0 (S.ssTotal) (edSearch ed)
          notifyUnfocused drv ("Search finished: " ++ show n
                               ++ " match" ++ (if n == 1 then "" else "es"))
      SMDefFile gen fr  -> modifyIORef' editorRef (defFound gen fr)
      SMDefDone gen     -> modifyIORef' editorRef (defDone gen)
      SMQuickFiles gen ps -> modifyIORef' editorRef (quickFilesFound gen (map T.pack ps))
      SMQuickError gen err -> modifyIORef' editorRef (quickFailed gen err)
      SMQuickDone gen capped -> modifyIORef' editorRef (finishQuick gen capped)
      -- Staged Replace All: apply the replacement to each file that was read,
      -- then reveal the now-dirty documents in the explorer.
      SMStaged req loaded -> do
        ed0' <- readIORef editorRef
        let subst = replaceSubst (rrCase req) (rrWord req) (rrRegex req) (rrTerm req) (rrRepl req)
            (edStaged, staged) =
              foldl (\(e, c) (p, lr) -> let (e', k) = addStagedDoc p lr subst e
                                        in (e', c + k)) (ed0', 0) loaded
        edRevealed <- revealInExplorer (modifiedDocPaths edStaged) edStaged
        writeIORef editorRef (stageReplaceDone (rrOpenCount req + staged)
                                (endLoading edRevealed))
      SMReplaceDone tot -> do
        ed <- readIORef editorRef
        let (ed1, effs) = replaceDone tot (endLoading ed)
        ed2 <- performEffects drv effs ed1
        writeIORef editorRef ed2
        notifyUnfocused drv ("Replace All finished: " ++ show tot
                             ++ " occurrence" ++ (if tot == 1 then "" else "s"))
      -- A finished lint pass: install its diagnostics on the matching document,
      -- but only if this runner is still the current one (a newer edit may have
      -- superseded it).
      SMLint gen path ds -> do
        cur <- readTVarIO (drvLintGen drv)
        when (gen == cur) (modifyIORef' editorRef (lintResults path ds))
      -- The linter-availability probe finished: keep a driver copy for the
      -- runner and fold it into the editor (refreshes the Settings notes too).
      SMLintAvail av -> do
        writeIORef (drvLintAvail drv) av
        modifyIORef' editorRef (lintersDetected av)
      -- Vector pictures: a parse or a raster landed. Each clears its own
      -- in-flight marker only if it is the request still in flight, so a
      -- superseded result never lets a duplicate of the newer one start.
      SMSvgParsed w sid fontless res -> do
        let v = drvVec drv
        atomicModifyIORef' (vdrParse v) (\cur -> (if cur == Just w then Nothing else cur, ()))
        modifyIORef' editorRef (svgParsed w sid fontless res)
      SMFontsReady -> modifyIORef' editorRef fontsReady
      SMVecCells k res -> do
        let v = drvVec drv
        atomicModifyIORef' (vdrCells v) (\cur -> (if cur == Just k then Nothing else cur, ()))
        case res of
          Just (img, ex, notes) -> modifyIORef' editorRef (vecCellsRendered k img ex notes)
          -- recorded against its key, so it is not asked for again every frame
          Nothing -> modifyIORef' editorRef (vecCellsFailed k)
      SMVecGfx pre k res -> do
        let v = drvVec drv
        atomicModifyIORef' (if pre then vdrGfxPre v else vdrGfxReq v)
          (\cur -> (if cur == Just k then Nothing else cur, ()))
        ed <- readIORef editorRef
        -- Only a raster of a scene still showing (or, for a prefetch, still
        -- cached beside it) may take a cache slot: a late result for a closed
        -- or re-parsed document must not evict the entry that is on screen.
        let showing = fmap vdSceneId (activePicVec ed) == Just (vkScene k)
            cached = maybe False (any ((== vkScene k) . psSceneId . snd) . pvScenes) (edPageView ed)
        when (showing || (pre && cached)) $ do
          modifyIORef' (vdrGfx v) (\c -> take vecGfxCacheSize ((k, fmap fst res) : filter ((/= k) . fst) c))
          when (isNothing res && not pre) $
            modifyIORef' editorRef (setStatus "The pixel view of this picture could not be drawn \x2014 showing cells")
          -- the rasteriser's notes (images over its memory cap, a truncated
          -- drawing), deduplicated against our own wording ('rasterNoteList')
          case res of
            Just (_, notes@(_ : _)) | showing -> modifyIORef' editorRef (setStatus (T.intercalate "; " (map T.pack notes)))
            _ -> pure ()
      SMDirListed gen path entries today mt mRevealExp -> do
        (_, genMap) <- readIORef (drvDirListGen drv)
        when (dirListGenCurrent path gen genMap) $ do
          modifyIORef' (drvDirViewMtimes drv) (maybe (M.delete path) (M.insert path) mt)
          ed <- readIORef editorRef
          let ed1 = dirViewListed path today entries ed
          ed2 <- if shouldRevealAfterList mRevealExp path ed1
                   then revealInExplorerPath True path ed1
                   else pure ed1
          writeIORef editorRef ed2
      SMDirListFailed gen path why -> do
        (_, genMap) <- readIORef (drvDirListGen drv)
        when (dirListGenCurrent path gen genMap) $ do
          modifyIORef' (drvDirViewMtimes drv) (M.delete path)
          ed <- readIORef editorRef
          let (ed', effs) = dirViewListFailed path why ed
          ed'' <- performEffects drv effs ed'
          writeIORef editorRef ed''
      SMDirPeek gen dir res -> modifyIORef' editorRef (dirPeekLanded gen dir res)
      SMGitStatus k@(dir, _, _) res -> do
        gd <- readIORef (drvGit drv)
        when (gdKey gd == Just k) $ do
          case res of
            GitOk gm -> do
              mt <- gitIndexTime (gmIndex gm)
              writeIORef (drvGit drv) $! gd { gdIndex = Just (gmIndex gm, mt) }
            _ -> writeIORef (drvGit drv) $! gd { gdIndex = Nothing }
          modifyIORef' editorRef (gitLanded dir res)
      SMDirResolved for gen res -> do
        ed <- readIORef editorRef
        let (ed', effs) = dirResolved for gen res ed
        ed'' <- performEffects drv effs ed'
        writeIORef editorRef ed''
      SMDirThumb k res -> dirThumbArrived (drvDir drv) k res
      SMQuickLook w r px -> do
        qlArrived (drvDir drv) w r px
        modifyIORef' editorRef (quickLookLanded r)
      SMFileOpProgress gen p -> modifyIORef' editorRef (fileOpProgress gen p)
      SMFileOpDone gen pl rep -> do
        ed <- readIORef editorRef
        ed' <- fileOpSettled drv gen pl rep ed
        writeIORef editorRef ed'
      SMImgDecoded w res -> do
        atomicModifyIORef' (drvImgDecode drv) (\cur -> (if cur == Just w then Nothing else cur, ()))
        modifyIORef' editorRef (imageRedecoded w res)
      SMPageParsed w sid fontless res -> do
        let v = drvVec drv
        atomicModifyIORef' (vdrPage v) (\cur -> (if cur == Just w then Nothing else cur, ()))
        atomicModifyIORef' (vdrPrefetch v) (\cur -> (if cur == Just w then Nothing else cur, ()))
        modifyIORef' editorRef (pdfPageParsed w sid fontless res)
      SMPageGlyphs w glyphs -> do
        atomicModifyIORef' (vdrGlyphs (drvVec drv)) (\cur -> (if cur == Just w then Nothing else cur, ()))
        modifyIORef' editorRef (pdfGlyphsArrived w glyphs)
      -- DOCX pagination. The environment is kept here, under the request's
      -- key, before the model reaches the editor, so a page job can never
      -- see a model without its environment ('docxUpkeep' evicts both).
      SMDocParsed w de dp -> do
        modifyIORef' (vdrDocEnv (drvVec drv)) (M.insert (dwPath w, dwEpoch w) de)
        modifyIORef' editorRef (docxModelParsed w dp)
      SMDocPaged w start cps done -> do
        when done $ atomicModifyIORef' (vdrDocLayout (drvVec drv)) (\cur -> (if cur == Just w then Nothing else cur, ()))
        modifyIORef' editorRef (docxPaged w start cps done)
      SMDocFailed w err -> do
        atomicModifyIORef' (vdrDocLayout (drvVec drv)) (\cur -> (if cur == Just w then Nothing else cur, ()))
        modifyIORef' editorRef (docxLayoutFailed w err)
      SMDocStale w page -> modifyIORef' editorRef (docxStale w page)
      SMStripTile k res cut -> do
        let v = drvVec drv
        atomicModifyIORef' (vdrTiles v) (\m -> (M.filter (/= k) m, ()))
        modifyIORef' editorRef (pdfTileRendered k res)
        when cut $ modifyIORef' editorRef (setStatus (T.pack vecTruncatedText))
      -- A finished write-behind pass. The model is told which journals now
      -- hold which version, so a document edited while its journal was being
      -- written stays stale and is rewritten by the next tick.
      -- A picture write finished (the job wrote it: 'EffImageOut'). A result
      -- for a request input no longer waits for is dropped by the model.
      SMImageOut out res -> do
        ed <- readIORef editorRef
        when (imageOutCurrent out ed) $ do
          let (ed1, effs) = imageOutResult out res ed
          ed' <- performEffects drv effs ed1
          writeIORef editorRef ed'
      SMCropped cr res -> do
        ed <- readIORef editorRef
        let (ed1, effs) = cropResult cr res ed
        ed' <- performEffects drv effs ed1
        writeIORef editorRef ed'
      SMRetouched rr res -> do
        ed <- readIORef editorRef
        let (ed1, effs) = retouchResult rr res ed
        rekeyPresentedIO drv rr res ed ed1
        ed' <- performEffects drv effs ed1
        writeIORef editorRef ed'
      SMTransformed tr res -> modifyIORef' editorRef (transformDone tr res)
      SMUndoStep ur res -> modifyIORef' editorRef (undoStepDone ur res)
      SMAnnoFont mf -> modifyIORef' editorRef (annoFontLoaded mf)
      SMTextFont mf -> writeIORef (tdFaces (drvText drv)) $! mf
      SMReloaded path mt res -> do
        let next = case res of
              Just (OutText _ _) -> RIdle
              Just _             -> RGaveUp path mt
              Nothing            -> RIdle
        atomicModifyIORef' (drvReload drv) (\st -> (case st of RLoading p | p == path -> next; _ -> st, ()))
        modifyIORef' editorRef $ case res of
          Nothing              -> id
          Just (OutText p lr)  -> autoReloaded p lr
          Just _               -> autoReloadFailed path
      SMJournal done failed -> do
        unless (null done) (modifyIORef' editorRef (journalsWritten done))
        when (failed > 0) $ do
          warned <- readIORef (drvJournalWarned drv)
          unless warned $ do
            writeIORef (drvJournalWarned drv) True
            modifyIORef' editorRef
              (setStatus (T.pack ("Cannot write the crash-recovery journal in "
                                  ++ drvJournalDir drv ++ " \x2014 saving is unaffected")))

    -- Does a search-queue message need a repaint even when no search panel is
    -- shown? Only a lint result for the active file, or fresh availability while
    -- the Settings dialog is open.
    lintAffectsView ed m = case m of
      SMLint _ path _ -> edPath ed == Just path
      SMLintAvail _   -> isJust (edDialog ed)
      -- Only the one-off "cannot write the journal" note is visible; a
      -- successful pass changes nothing on screen.
      SMJournal _ failed -> failed > 0
      -- These change the open documents and clear the loading overlay, so they
      -- must repaint whatever is on screen.
      SMStaged _ _    -> True
      SMReplaceDone _ -> True
      -- A picture landed: the frame shows it (or re-places the overlay).
      SMSvgParsed {}  -> True
      SMVecCells {}   -> True
      SMVecGfx {}     -> True
      SMPageParsed {} -> True
      SMStripTile {}  -> True
      SMPageGlyphs {} -> True
      SMDocParsed {}  -> True
      SMDocPaged {}   -> True
      SMDocFailed {}  -> True
      SMDocStale {}   -> True
      SMImgDecoded {} -> True
      SMDirListed {}  -> True
      SMDirListFailed {} -> True
      SMGitStatus {}  -> True
      SMDirPeek {}    -> True
      SMDirResolved {} -> True
      SMDirThumb {}   -> True
      SMQuickLook {}  -> True
      SMFontsReady    -> True
      SMReloaded {}   -> True
      SMImageOut {}   -> True
      SMCropped {}     -> True
      SMRetouched {}   -> True
      SMTransformed {} -> True
      SMUndoStep {}    -> True
      SMAnnoFont {}    -> True
      SMTextFont {}    -> True
      _               -> False

    -- Re-arm the lint debounce when the fingerprint changed since last time
    -- (an edit, a file switch, a config toggle, or detection completing).
    -- Skipped while a background load is pending — the fingerprint will change
    -- again once the load installs, which arms it then. Re-arming simply drops
    -- the previous timer and starts a fresh one — that IS the debounce.
    maybeArmLint mlint = do
      ed <- readIORef editorRef
      if isJust (edLoading ed)
        then pure mlint
        else do
          let fp = lintFingerprint ed
          old <- readIORef (drvLintFp drv)
          if fp == old
            then pure mlint
            else do
              writeIORef (drvLintFp drv) fp
              Just <$> registerDelay lintDebounceUs

    -- Journal upkeep after a batch, in two halves.
    --
    -- The *removals* happen here and now, not on the timer: a journal exists
    -- to be recovered, and one left behind after its document was saved or
    -- closed would offer stale content at the next startup. They are derived
    -- rather than announced — 'journalLiveKeys' says which documents would
    -- still lose content in a crash, and anything else this session wrote is
    -- deleted — so there is no save, close, revert or undo path that can
    -- forget to drop a journal, because none of them has to know journals
    -- exist. When nothing has changed this is a set difference and no syscall.
    --
    -- The *writes* are debounced exactly like the lint pass: arm on a changed
    -- fingerprint, and re-arming simply replaces the pending timer.
    --
    -- The one wrinkle is size. A pass rewrites whole buffers, so for a large
    -- one the passes have to be spaced further apart than 2 s
    -- ('journalDelayUs') or the traffic to ~/.cache is measured in tens of
    -- MB/s. But a *debounce* cannot be lengthened to do that: each keystroke
    -- replaces the pending timer, so a 20 s debounce under steady typing would
    -- push the write out for as long as the typing lasted and journal nothing
    -- at all. So the long interval is applied as a rate floor instead — the
    -- shape 'lintMinIntervalUs' already uses:
    --
    --   * the first write after a quiet period still lands one debounce after
    --     the last edit, so a big file is protected as promptly as a small one;
    --   * a timer that is already pending is left alone rather than pushed out,
    --     so continuous typing cannot starve the write;
    --   * and a fresh timer is armed no sooner than one interval after the
    --     previous pass started, which is what bounds the traffic.
    maybeArmJournal mjour = do
      ed <- readIORef editorRef
      sweepJournals drv ed
      let fp = journalFingerprint ed
      old <- readIORef (drvJournalFp drv)
      if fp == old
        then pure mjour
        else do
          writeIORef (drvJournalFp drv) fp
          let iv = journalDelayUs (journalPendingBytes ed)
          if iv <= journalDebounceUs
            then Just <$> registerDelay journalDebounceUs   -- ordinary sizes: a plain debounce
            else case mjour of
              Just _  -> pure mjour        -- already due; typing must not defer it
              Nothing -> do
                now  <- getMonotonicTime
                prev <- readIORef (drvJournalLast drv)
                let dueIn = round ((prev + fromIntegral iv / 1e6 - now) * 1e6)
                Just <$> registerDelay (max journalDebounceUs dueIn)

    -- Run the debounced lint pass for the active document (edit-time tools).
    -- Returns False when the rate floor deferred it, so the caller re-arms.
    fireLint = do
      ed <- readIORef editorRef
      case lintRequest False ed of
        Nothing  -> pure True
        Just req -> do
          now  <- getMonotonicTime
          prev <- readIORef (drvLintLast drv)
          if now - prev < fromIntegral lintMinIntervalUs / 1e6
            then pure False
            else do writeIORef (drvLintLast drv) now
                    startLintRun drv req
                    pure True

    -- Apply each key in order (side effects still run per key). Returns False to
    -- stop the loop (quit or EOF) without a trailing render.
    applyBatch [] = pure True
    applyBatch (k : ks) = case k of
      KUnknown [] -> pure False              -- EOF: exit
      KResize     -> do
        case drvGui drv of
          Just gd -> do
            (winW, winH) <- readIORef (gdWinPx gd)
            let (cw, ch) = gdCellPx gd
                sz = (max 10 (winH `div` ch), max 20 (winW `div` cw))
            modifyIORef' editorRef (setCellPx (cw, ch) . resize sz)
          Nothing -> do
            sz <- getTerminalSize
            modifyIORef' editorRef (resize sz)
            -- Pixel geometry may have changed with the size (or a font change).
            readIORef editorRef >>= applyTerminalPixels >>= writeIORef editorRef
        writeIORef prevRef Nothing           -- a resize forces a full redraw
        applyBatch ks
      -- Terminal focus tracking: on focus-in, run a freshness pass right away —
      -- background changes (a git pull in another window) show up the moment
      -- the user comes back, without the poll having to run while we're away.
      -- The background-colour query re-runs too, so theme=auto follows a
      -- system light/dark switch made while we were away.
      KFocus f    -> do
        writeIORef (drvFocused drv) f
        when f $ do
          void (pollFs drv editorRef)
          when (isNothing (drvGui drv)) $ do
            emit (queryBg <> queryPalette)
            hFlush stdout
        ed <- readIORef editorRef
        let (ed1, effs) = update (KFocus f) ed
        performEffects drv effs ed1 >>= writeIORef editorRef
        applyBatch ks
      -- A reply to one of our startup queries: fold it into the caps /
      -- editor state. Never reaches the pure update.
      KReply rep  -> do
        applyReplyIO drv editorRef rep
        applyBatch ks
      _ -> do
        bump stKeys drv
        ed <- readIORef editorRef
        -- A wheel notch that would turn a PDF page (the page view at the
        -- fit, no Ctrl) is held to one turn per 'wheelPageGapS': a trackpad
        -- flick sends dozens of notches, and each would otherwise turn a page.
        dropIt <- case k of
          KMouse me | wheelTurnsPage me ed -> do
            now <- getMonotonicTime
            lastT <- readIORef (vdrWheelAt (drvVec drv))
            if now - lastT < wheelPageGapS then pure True
              else writeIORef (vdrWheelAt (drvVec drv)) now >> pure False
          _ -> pure False
        if dropIt then applyBatch ks else do
         let (ed1, effs) = update k ed
         ed2 <- performEffects drv effs ed1
         writeIORef editorRef ed2
         -- Hover feedback: the pointer shape for whatever the mouse is over,
         -- in the state this event left (a press that starts a pan is already
         -- a grabbing hand), re-asked after keys too, at the last place the
         -- mouse was. Emitted only on transitions; plain terminals ignore it.
         (old, lastMe) <- readIORef (drvPointer drv)
         let me' = case k of KMouse me -> Just me; _ -> lastMe
         case me' of
           Just me -> do
             let shape = pointerShapeAt me ed2
             writeIORef (drvPointer drv) (shape, me')
             when (shape /= old && isNothing (drvGui drv)) $ emit (setPointerShape shape)   -- flushed with the batch's repaint
           Nothing -> pure ()
         if edQuit ed2 then pure False else applyBatch ks

------------------------------------------------------------------------------
-- Terminal replies / capabilities

-- | Read the kernel's idea of the terminal pixel size and derive the cell
-- geometry from it. Terminals that leave ws_xpixel/ws_ypixel at zero keep
-- whatever the editor already knows (the XTWINOPS replies fill it in, or the
-- image view keeps the classic 2:1 assumption).
applyTerminalPixels :: Editor -> IO Editor
applyTerminalPixels ed = do
  mpx <- getTerminalPixels
  let (rows, cols) = edSize ed
  pure $ case mpx of
    Just (x, y) | rows > 0, cols > 0, x >= cols, y >= rows ->
      setCellPx (min maxCellPx (x `div` cols), min maxCellPx (y `div` rows)) ed
    _ -> ed

-- | Upper bound on a reported cell size in pixels (guards against hostile
-- XTWINOPS replies and integer overflow in pixel-buffer calculations).
maxCellPx :: Int
maxCellPx = 512

-- | Fold a terminal reply into the capability record and, where it carries
-- editor-visible state (background colour, pixel geometry), the editor.
applyReplyIO :: Drv -> IORef Editor -> TermReply -> IO ()
applyReplyIO drv editorRef rep = do
  -- Only honour a positive shm reply when we actually issued an i=32 probe.
  accept <- case rep of
    TrKittyShm True -> readIORef (drvGfxProbed drv)
    _               -> pure True
  when accept (modifyIORef' (drvCaps drv) (applyReply rep))
  -- Mirror pixel-graphics support into the editor so the renderer can drop the
  -- half-block fallback under a real placement (kept in step with 'wantGfx').
  caps' <- readIORef (drvCaps drv)
  modifyIORef' editorRef
    (pdfCapsArrived . setGfxCaps (tcKittyGfx caps')
                (maybe False supportsKittyAnim (tcVersion caps'))
                (tcSixel caps'))
  -- kitty's file transfer protocol: offered only once XTVERSION named a
  -- kitty that has it (plan 0051)
  modifyIORef' editorRef (setXferCaps (maybe False supportsFileTransfer (tcVersion caps')))
  case rep of
    -- theme=auto: dark or light follows the reported background.
    TrBgColor r g b -> do
      modifyIORef' editorRef (setDetectedDark (isDarkRgb r g b))
      -- the folder view's opaque (sixel) labels paint the default background
      writeIORef (ddTermBg (drvDir drv)) $! Just (r, g, b)
      writeIORef (tdTermBg (drvText drv)) $! Just (r, g, b)
    -- Cell pixel size, directly (XTWINOPS 16) …
    TrCellPx h w | w > 0 && h > 0 ->
      modifyIORef' editorRef (setCellPx (min maxCellPx w, min maxCellPx h))
    -- … or derived from the text-area size (XTWINOPS 14) when nothing better
    -- is known (the ioctl and the 16t reply both take precedence).
    TrTextPx h w -> modifyIORef' editorRef $ \ed ->
      let (rows, cols) = edSize ed
      in if isNothing (edCellPx ed) && rows > 0 && cols > 0 && w >= cols && h >= rows
           then setCellPx (min maxCellPx (w `div` cols), min maxCellPx (h `div` rows)) ed
           else ed
    -- Once kitty graphics is confirmed, probe whether the terminal shares
    -- local shared memory / temp storage with us (i=32). Never sent to
    -- terminals that did not answer i=31, so non-kitty sessions create zero
    -- shm/temp objects.
    TrKittyGfx True -> probeKittyLocal drv
    -- DA1 is the fence: every probe that will be answered has been. A folder
    -- named at startup opens as a folder view now if the terminal draws
    -- pixels (plan 0047).
    TrDA1 _ -> do
      ed <- readIORef editorRef
      let (ed1, effs) = dirPendingResolved ed
      ed2 <- performEffects drv effs ed1
      writeIORef editorRef ed2
    -- Unlink the probe on any i=32 reply (ENOENT is harmless if the terminal
    -- already unlinked it; guards against terminals that reply OK without unlinking).
    TrKittyShm _ -> unlinkPendingProbe drv
    -- The kitty keyboard protocol is in force: Ctrl+` (the terminal panel's
    -- default key) no longer arrives as Ctrl+Space's NUL.
    TrKittyKeys _ -> modifyIORef' editorRef (\e -> e { edKittyKeys = True })
    _ -> pure ()

------------------------------------------------------------------------------
-- File transfer over the tty (kitty's OSC 5113, plan 0051)

-- | Start a transfer session as the 'JXfer' job. Refused unless the
-- terminal named itself a kitty that has the protocol (the hub only offers
-- it then; this is the driver's own check, so no OSC 5113 byte ever reaches
-- another terminal) and unless no other session runs.
startXfer :: Drv -> T.Text -> (XferIO -> String -> IO XferResult) -> Editor -> IO Editor
startXfer drv verb run ed = do
  caps <- readIORef (drvCaps drv)
  let xd = drvXfer drv
  live <- readTVarIO (xdLive xd)
  if not (maybe False supportsFileTransfer (tcVersion caps))
    then pure (setStatus xferNeedsKitty ed)
    else if live then pure (setStatus "A transfer is already running (Esc cancels it)" ed)
    else do
      sid <- newSessionId xd
      gen <- atomically $ do
        writeTVar (xdCancel xd) False
        _ <- flushTBQueue (xdIn xd)
        writeTVar (xdLive xd) True
        modifyTVar' (xdGen xd) (+ 1)
        readTVar (xdGen xd)
      startJob drv JXfer $ do
        r <- trySync (run (xferIOFor xd gen) sid)
        let res = either (\e -> XferResult False (T.pack ("The " ++ T.unpack verb ++ " failed: " ++ takeWhile (/= '\n') (show e))) [] Nothing) id r
        -- replies stop being queued before the end is posted
        atomically $ do
          writeTVar (xdLive xd) False
          _ <- flushTBQueue (xdIn xd)
          writeQ (XmDone gen res)
       `finally` atomically (writeTVar (xdLive xd) False >> void (flushTBQueue (xdIn xd)))
      pure (xferStartedAs (verb == "upload") ("Starting the " <> verb <> "\x2026") ed)
  where writeQ = writeTQueue (xdOut (drvXfer drv))

-- | Most bytes of transfer output written per loop pass.
xferWriteBudget :: Int
xferWriteBudget = 65536

-- | Fold a transfer message, and whatever else is queued up to the write
-- budget, into the tty and the editor. True when the screen may differ.
xferPump :: Drv -> IORef Editor -> XferMsg -> IO Bool
xferPump drv editorRef m0 = go m0 0 False
  where
    xd = drvXfer drv
    go m written changed = do
      (written', changed') <- case m of
        XmOut bs -> do
          emit (byteString bs)
          hFlush stdout
          pure (written + BS.length bs, changed)
        XmStatus g t -> do
          cur <- readTVarIO (xdGen xd)
          when (g == cur) $ modifyIORef' editorRef (xferStatus t)
          pure (written, g == cur)
        XmDone g res -> do
          -- the end of a session older than the current one (a new one
          -- started before it was folded in) refreshes, and says nothing
          cur <- readTVarIO (xdGen xd)
          ed0 <- readIORef editorRef
          ed1 <- foldM (\e d -> refreshExplorerDir drv d e) ed0 (xrRefresh res)
          if g /= cur then writeIORef editorRef ed1 else do
            let ed2 = maybe ed1 (\p -> selectInDirView p (selectInExplorer p ed1)) (xrSelect res)
            writeIORef editorRef (xferDone (xrOk res) (xrMsg res) ed2)
            notifyUnfocused drv (T.unpack (xrMsg res))
          pure (written, True)
      if written' >= xferWriteBudget then pure changed' else do
        next <- atomically (tryReadTQueue (xdOut xd))
        maybe (pure changed') (\m' -> go m' written' changed') next

-- | On the way out: a session still running is cancelled, and its output
-- (the cancel) is written while it waits for kitty's acknowledgement, so no
-- reply is left to land in the shell after we have gone. Quitting asks
-- first and sends the cancel while the screen is still live
-- ('DKXferQuit'), so this is normally over at once; at most
-- 'xferShutdownSecs'.
xferShutdownSecs :: Double
xferShutdownSecs = 2

xferShutdown :: Drv -> IO ()
xferShutdown drv = do
  let xd = drvXfer drv
  live <- readTVarIO (xdLive xd)
  when live $ do
    atomically (writeTVar (xdCancel xd) True)
    t0 <- getMonotonicTime
    let pump = do
          now <- getMonotonicTime
          if now - t0 > xferShutdownSecs then pure () else do
            tv <- registerDelay 200000
            m <- atomically $ (Just <$> readTQueue (xdOut xd)) `orElse` (readTVar tv >>= check >> pure Nothing)
            case m of
              Just (XmOut bs) -> emit (byteString bs) >> hFlush stdout >> pump
              Just (XmDone _ _) -> pure ()
              _ -> do
                still <- readTVarIO (xdLive xd)
                if still then pump else pure ()
    pump `catch` \(_ :: SomeException) -> pure ()
    -- The kill itself is bounded too: 'killThread' waits until the job can
    -- take the exception, and a job inside a safe foreign call (a write
    -- the kernel is holding) takes it only when the call returns. Killed
    -- from a thread of its own, the exit waits for it at most
    -- 'xferKillWaitUs' and goes on; the process ending ends the job.
    killed <- newEmptyMVar
    _ <- forkIO (cancelJob drv JXfer `finally` putMVar killed ())
    _ <- timeout xferKillWaitUs (takeMVar killed)
    pure ()

-- | How long the exit waits for the transfer job to take its kill.
xferKillWaitUs :: Int
xferKillWaitUs = 500000

-- | At exit, stop a git status run still going (a repository whose
-- configuration includes a FIFO blocks git until its timeout): the job is
-- killed, which stops git's process group ('Term.killProcessTree': TERM,
-- then KILL after 0.3 s), and the exit waits for that at most
-- 'gitKillWaitUs'. The kill is sent from a thread of its own, like the
-- transfer's, so the exit never waits on it longer.
gitShutdown :: Drv -> IO ()
gitShutdown drv = do
  gd <- readIORef (drvGit drv)
  case gdDone gd of
    Nothing -> pure ()
    Just done -> do
      -- (a job already gone, or killed before it started and so never
      -- filling 'done', has no git left to wait for)
      running <- runningJob (drvJobs drv) JGit
      when running $ do
        _ <- forkIO (cancelJob drv JGit)
        _ <- timeout gitKillWaitUs (readMVar done)
        pure ()

-- | How long the exit waits for a git run to be stopped (longer than the
-- TERM-to-KILL grace, so a git that ignores TERM is killed before the exit).
gitKillWaitUs :: Int
gitKillWaitUs = 600000

------------------------------------------------------------------------------
-- Git status badges (plan 0050, section 5)

-- | Ask for the folder in front's git status when what it was last asked
-- for is out of date: another folder, a new listing of it (a refresh, a
-- file operation, the freshness poll), a save, or the index moved. One job
-- ('JGit', latest wins: a superseded run's git is stopped); nothing at all
-- when git is not installed. Called each frame; costs a map lookup when
-- nothing changed.
gitUpkeep :: Drv -> IORef Editor -> IO ()
gitUpkeep drv editorRef = do
  ed <- readIORef editorRef
  case gitWant ed of
    -- (forgotten, so coming back, or turning the setting on again, asks anew)
    Nothing -> do
      gd <- readIORef (drvGit drv)
      when (isJust (gdKey gd)) $ writeIORef (drvGit drv) $! gd { gdKey = Nothing }
    Just dir -> do
      gd <- readIORef (drvGit drv)
      (_, genMap) <- readIORef (drvDirListGen drv)
      let !k = (dir, M.findWithDefault 0 dir genMap, gdBump gd)
      when (gdKey gd /= Just k) $ do
        exe <- case gdExe gd of
          Just e -> pure e
          Nothing -> either (const Nothing) id <$> trySync findGit
        writeIORef (drvGit drv) $! gd { gdExe = Just exe, gdKey = Just k }
        case exe of
          Nothing -> pure ()
          Just git -> do
            done <- newEmptyMVar
            modifyIORef' (drvGit drv) (\g -> g { gdDone = Just done })
            startJob drv JGit $ (`finally` putMVar done ()) $ guardJob (const (pure ())) $ do
              res <- gitStatusWith (firstGitStatus (gdRoots gd)) git dir
              atomically (writeTQueue (drvSearchQ drv) (SMGitStatus k res))

-- | The freshness poll's look at the work tree's index (one stat).
gitPoll :: Drv -> IO ()
gitPoll drv = do  -- (the index file and its last mtime)
  gd <- readIORef (drvGit drv)
  case gdIndex gd of
    Nothing -> pure ()
    Just (root, mt0) -> do
      mt <- gitIndexTime root
      when (mt /= mt0) $
        writeIORef (drvGit drv) $! gd { gdIndex = Just (root, mt), gdBump = gdBump gd + 1 }

gitIndexTime :: FilePath -> IO (Maybe UTCTime)
gitIndexTime index = either (const Nothing) Just <$> trySync (getModificationTime index)

-- | Post a desktop notification (OSC 9) — but only when the terminal is
-- unfocused; a user watching the screen doesn't need to be pinged.
notifyUnfocused :: Drv -> String -> IO ()
notifyUnfocused drv msg = do
  focused <- readIORef (drvFocused drv)
  unless (focused || isJust (drvGui drv)) $ do
    emit (notify msg)
    hFlush stdout

------------------------------------------------------------------------------
-- Filesystem freshness (the explorer / stale-file poll)

-- | One freshness pass: refresh the stale-on-disk flags of all open documents
-- (the ◆ markers and Revert follow them) and re-list any expanded explorer
-- directory whose mtime moved since it was listed, merging the fresh listing
-- in without disturbing expansion or selection. Returns True when anything
-- visible may have changed. Skipped while a background load is pending
-- (nothing should race the install) or while the terminal is unfocused (the
-- focus-in event runs a pass immediately instead).
pollFs :: Drv -> IORef Editor -> IO Bool
pollFs drv editorRef = do
  ed      <- readIORef editorRef
  focused <- readIORef (drvFocused drv)
  if isJust (edLoading ed) || not focused
    then pure False
    else do
      -- Open documents: newer on disk than the recorded baseline?
      let paths = [ p | Just p <- edPath ed : map docPath (edBefore ed ++ edAfter ed) ]
      stats <- forM paths (\p -> (,) p <$> fileMtime p)
      let ed1 = noteDiskMtimes stats ed
          flagsChanged =
            (edDiskChanged ed1, map docDiskChanged (edBefore ed1 ++ edAfter ed1))
              /= (edDiskChanged ed, map docDiskChanged (edBefore ed ++ edAfter ed))
      -- Explorer: re-list expanded directories whose mtime moved.
      (ed2, relisted) <- case edExplorer ed1 of
        Nothing -> pure (ed1, False)
        Just br -> do
          seen <- readIORef (drvDirMtimes drv)
          (edN, seen', hit) <- foldM checkDir (ed1, seen, False) (Br.expandedDirPaths br)
          writeIORef (drvDirMtimes drv) seen'
          pure (edN, hit)
      -- Folder views: re-list a folder whose mtime moved; a new local date
      -- turns today's times in details rows into dates (plan 0050, 4b).
      seenV <- readIORef (drvDirViewMtimes drv)
      ed2' <- if null (dirViewPaths ed2) then pure ed2
              else maybe ed2 (`dirViewsToday` ed2) <$> localToday
      (ed3, seenV', relistedV) <- foldM checkView (ed2', seenV, False) (dirViewPaths ed2')
      writeIORef (drvDirViewMtimes drv) seenV'
      writeIORef editorRef ed3
      pure (flagsChanged || relisted || relistedV)
  where
    checkView (e, seen, hit) d = do
      mt <- dirMtimeHiRes d
      case (mt, M.lookup d seen) of
        (Just now, Just old) | old /= now -> do
          void (bumpDirListGen drv d)
          (entries, today) <- either (const ([], Nothing)) id <$> listItemsE d
          pure (dirViewListed d today entries e, M.insert d now seen, True)
        (Just now, Nothing) -> pure (e, M.insert d now seen, hit)
        _ -> pure (e, seen, hit)
    checkDir (e, seen, hit) d = do
      mt <- dirMtimeHiRes d
      case mt of
        Nothing  -> pure (e, M.delete d seen, hit)   -- gone; its parent's re-list drops the node
        Just now -> case M.lookup d seen of
          Just old | old == now -> pure (e, seen, hit)
          Nothing  ->                                -- first sighting: record the baseline only
            pure (e, M.insert d now seen, hit)
          _        -> do                             -- changed: fold in a fresh listing
            entries <- listEntries d
            pure (explorerLoaded d entries e, M.insert d now seen, True)

-- | Start the automatic reload of the active document when it wants one
-- ('autoReloadWant') and its file has gone quiet ('reloadQuietS'). Returns
-- True while the file is still changing, so the loop looks again after
-- 'reloadRecheckUs' rather than a full poll interval. The read runs as a
-- 'JReload' job and posts 'SMReloaded'; 'autoReloaded' re-checks everything
-- on arrival, so typing meanwhile wins over the reload.
maybeAutoReload :: Bool -> Drv -> IORef Editor -> IO Bool
maybeAutoReload fromPoll drv editorRef = do
  ed <- readIORef editorRef
  st <- readIORef (drvReload drv)
  case autoReloadWant ed of
    Nothing -> do
      case st of RSettling {} -> writeIORef (drvReload drv) RIdle; _ -> pure ()
      pure False
    Just p -> case st of
      RLoading q | q == p -> pure False
      RGaveUp q _ | q == p, not fromPoll -> pure False
      _ -> do
        mt  <- fileMtime p
        sz  <- fileSizeSafe p
        now <- getCurrentTime
        let seenBefore = case st of
              RSettling q m z -> q == p && m == mt && z == sz
              _               -> False
            quiet = seenBefore || maybe False (\t -> diffUTCTime now t >= reloadQuietS) mt
            gaveUp = case st of
              RGaveUp q m -> q == p && m == mt
              _           -> False
        case (mt, sz) of
          _ | gaveUp -> pure False
          -- Gone (or a size we cannot know): nothing to reload from. Deletion
          -- never sets the flag; this is a file replaced and then removed.
          (Nothing, _) -> writeIORef (drvReload drv) RIdle >> pure False
          (_, Nothing) -> writeIORef (drvReload drv) RIdle >> pure False
          (Just _, Just n)
            -- Grown past what opens as text: the paged view's index pass
            -- would read it all. Leave it flagged for Revert.
            | n > maxOpenBytes -> do
                writeIORef (drvReload drv) (RGaveUp p mt)
                modifyIORef' editorRef (autoReloadFailed p)
                pure False
            | not quiet -> do
                writeIORef (drvReload drv) (RSettling p mt sz)
                pure True
            | otherwise -> do
                writeIORef (drvReload drv) (RLoading p)
                let paged = cfgPagedView (edConfig ed)
                startJob drv JReload $ do
                  r   <- trySync (classifyFileWith paged p)
                  mt1 <- fileMtime p
                  -- A change during the read would pair new bytes with the
                  -- old mtime or the reverse; drop it and let the poll see
                  -- the newer mtime and try again. A read that threw is
                  -- dropped the same way: something must clear 'RLoading'.
                  let res = case r of
                        Right o@(OutText _ lr)
                          | isJust mt1 && mt1 == mt && lrMtime lr == mt -> Just o
                          | otherwise -> Nothing
                        Right o -> Just o
                        Left _  -> Nothing
                  atomically (writeTQueue (drvSearchQ drv) (SMReloaded p mt res))
                pure False

-- Re-list one explorer directory right now (after a create/rename/delete),
-- keeping the poll's mtime baseline in step.
refreshExplorerDir :: Drv -> FilePath -> Editor -> IO Editor
refreshExplorerDir drv dir ed0 = do
  -- (a folder view showing the folder is re-listed too; bump its listing
  -- generation so any older in-flight async listing is dropped on arrival)
  ed <- if dir `elem` dirViewPaths ed0
          then do void (bumpDirListGen drv dir)
                  mt <- dirMtimeHiRes dir
                  modifyIORef' (drvDirViewMtimes drv) (maybe (M.delete dir) (M.insert dir) mt)
                  (entries, today) <- either (const ([], Nothing)) id <$> listItemsE dir
                  pure (dirViewListed dir today entries ed0)
          else pure ed0
  if isNothing (edExplorer ed) then pure ed else do
      recordDirMtime drv dir
      entries <- listEntries dir
      pure (explorerLoaded dir entries ed)

-- | A drag's auto-scroll: one tile row per tick while it is held at an edge.
dragScrollUs :: Int
dragScrollUs = 150000

isFileOpMsg :: SearchMsg -> Bool
isFileOpMsg m = case m of
  SMSaveProgress {} -> True
  SMSaveDone {} -> True
  SMFileOpProgress {} -> True
  SMFileOpDone {} -> True
  _ -> False

-- | Look at a paste's destination for 'fileOpPlanned': its names, what
-- each clashing one is, and each source's kind (links count as files: they
-- travel as links). The destination is canonicalised, and the refusal of a
-- folder into itself is checked again on canonical paths, so a link to a
-- folder inside a source cannot slip one into itself.
planFileOp :: FO.OpMode -> [FilePath] -> FilePath -> IO (Either String FO.Plan)
planFileOp mode srcs0 dest0 = do
  dest <- canonicalizeSafe dest0
  srcs <- forM srcs0 $ \p -> do
    d <- canonicalizeSafe (takeDirectory p)
    pure (d </> takeFileName p)
  isDir <- either (const False) id <$> trySync (doesDirectoryExist dest)
  if not isDir then pure (Left (takeFileName dest ++ " is not a folder")) else
    case FO.pasteRefusal mode srcs dest of
      Just why -> pure (Left why)
      Nothing -> do
        names <- either (const []) id <$> trySync (listDirectory dest)
        let existing = Set.fromList names
        kinds <- forM srcs $ \p -> do
          k <- statKind p
          pure (p, k)
        clashKinds <- forM [ n | (p, Just _) <- kinds, let n = takeFileName p, Set.member n existing ] $ \n -> do
          k <- statKind (dest </> n)
          pure (n, fromMaybe FO.KFile k)
        let kindOf n = fromMaybe FO.KFile (lookup n clashKinds)
        pure (Right (FO.buildPlan mode dest existing kindOf kinds))
  where
    statKind p = do
      l <- trySync (pathIsSymbolicLink p)
      case l of
        Right True -> pure (Just FO.KFile)
        Right False -> do
          st <- statEntry p
          pure $ case st of
            Nothing -> Nothing
            Just EntryDir -> Just FO.KDir
            Just _ -> Just FO.KFile
        Left _ -> pure Nothing

-- | Start an answered plan as background run @gen@: one 'JFileOp' job
-- (never two: the hub refuses a paste while one runs), progress posted at
-- most every 'fileOpProgressUs', the result always posted, even when the
-- job dies, so the status line cannot stay on "Moving…".
runFileOp :: Drv -> Int -> FO.Plan -> IO ()
runFileOp drv gen pl = do
  flag <- newIORef False
  ended <- newEmptyMVar
  writeIORef (drvFileOpCancel drv) (Just (gen, flag, ended))
  lastPost <- newIORef (0 :: Double)
  let steps = FO.finalSteps pl
      skipped = FO.plSkipped pl + length [ () | it <- FO.plItems pl, FO.piRes it == FO.RSkip ]
      post m = atomically (writeTQueue (drvSearchQ drv) m)
      progress p = do
        now <- getMonotonicTime
        t0 <- readIORef lastPost
        when (now - t0 >= fileOpProgressSecs) $ do
          writeIORef lastPost now
          post (SMFileOpProgress gen p)
      env = FC.defaultEnv { FC.envCancel = readIORef flag, FC.envProgress = progress }
      missing = [ (p, FO.IOFailed "no longer exists") | p <- FO.plMissing pl ]
      finish res cancelled left = post (SMFileOpDone gen pl (FO.OpReport (FO.plMode pl) (FO.plDest pl)
                                                               (res ++ missing) skipped cancelled left))
  -- the first progress line only after a moment: a small paste never flashes one
  t <- getMonotonicTime
  writeIORef lastPost (t - fileOpProgressSecs + fileOpFirstSecs)
  startJob drv JFileOp $ (do
    r <- try (FC.runSteps env (FO.plMode pl) steps)
    case r of
      Right (res, cancelled, left) -> finish res cancelled left
      Left e -> do
        finish [ (FO.stSrc st, FO.IOFailed (takeWhile (/= '\n') (show (e :: SomeException)))) | st <- steps ] False []
        throwIO e)
    `finally` tryPutMVar ended ()

-- | On the way out (a quit, SIGTERM, SIGHUP): ask a running move or copy
-- to stop and wait for it, at most 'fileOpStopWaitUs'. Cancellation is
-- checked every chunk, so a copy stops within a moment and a Replace in
-- flight puts the original back; only a delete already under way (the
-- aside after a finished Replace, a source after a cross-device move) can
-- outlast the wait.
stopFileOp :: Drv -> IO ()
stopFileOp drv = do
  cur <- readIORef (drvFileOpCancel drv)
  case cur of
    Nothing -> pure ()
    Just (_, flag, ended) -> do
      writeIORef flag True
      _ <- timeout fileOpStopWaitUs (readMVar ended)
      pure ()

-- | Ask a running move or copy to stop without waiting (the exit raises
-- the flag before the transfer shutdown, so the two wind down together).
signalFileOpStop :: Drv -> IO ()
signalFileOpStop drv =
  readIORef (drvFileOpCancel drv) >>= mapM_ (\(_, flag, _) -> writeIORef flag True)

fileOpStopWaitUs :: Int
fileOpStopWaitUs = 10000000

fileOpProgressSecs, fileOpFirstSecs :: Double
fileOpProgressSecs = 0.1
fileOpFirstSecs = 0.3

-- | A run finished: folders it touched are re-listed (folder views and the
-- explorer), open documents and folder views follow what moved (so a save
-- writes to the new place), search results drop what left, what landed is
-- selected in a folder view showing the destination, and the hub reports.
fileOpSettled :: Drv -> Int -> FO.Plan -> FO.OpReport -> Editor -> IO Editor
fileOpSettled drv gen pl rep ed0
  | maybe True ((/= gen) . forGen) (edFileOp ed0) = pure ed0
  | otherwise = do
      cur <- readIORef (drvFileOpCancel drv)
      when (fmap (\(g, _, _) -> g) cur == Just gen) $ writeIORef (drvFileOpCancel drv) Nothing
      let done = [ (src, dst) | (src, FO.IODone dst) <- FO.orResults rep ]
          moved = if FO.orMode rep == FO.OpMove then done else []
          dest = FO.plDest pl
          -- what a Replace deleted: the destinations of replacing items that landed
          replacing = Set.fromList [ FO.stSrc st | st <- FO.finalSteps pl, FO.stReplace st ]
          replaced = [ dst | (src, dst) <- done, Set.member src replacing ]
          -- their open documents, found before the moved ones take paths
          stale = replacedDocIds replaced ed0
      -- documents (and folder views) follow what moved; then the replaced
      -- files' documents are settled (no two documents share a path)
      let ed1a = foldl' (\e (src, dst) -> renamePaths src dst e) ed0 moved
          (ed1, untitled) = settleReplacedDocs stale ed1a
          ed2 = pruneDirSearchPaths (map fst moved) ed1
          dirs = Set.toList (Set.fromList (dest : map (takeDirectory . fst) moved))
      ed3 <- foldM (\e d -> refreshExplorerDir drv d e) ed2 dirs
      -- folder views that now show a moved folder (or one inside it)
      let movedDirs = [ dst | (_, dst) <- moved ]
          views = [ p | p <- dirViewPaths ed3, any (`FO.sameOrUnder` p) movedDirs, p `notElem` dirs ]
      ed4 <- foldM (\e d -> refreshExplorerDir drv d e) ed3 views
      let landed = map snd done
          ed5 = selectPathsInDirView dest landed ed4
          ed6 = case landed of
                  (p : _) | edFocus ed5 == FExplorer || isNothing (edDirView ed5) -> selectInExplorer p ed5
                  _ -> ed5
      let note | untitled == 0 = ""
               | untitled == 1 = "; the replaced file's unsaved edits are kept in an untitled document"
               | otherwise = "; the replaced files' unsaved edits are kept in " ++ show untitled ++ " untitled documents"
          msg = either (Left . (++ note)) (Right . (++ note)) (FO.opReportText rep)
      pure (fileOpFinished gen msg ed6)

-- How many "-copy" names Duplicate tries before giving up.
maxDuplicateTries :: Int
maxDuplicateTries = 999

dropTrailingSlash :: FilePath -> FilePath
dropTrailingSlash = reverse . dropWhile (== '/') . reverse

-- A short, readable reason for a failed file operation.
fsOpError :: SomeException -> String
fsOpError = show

-- | Why an inline rename or creation failed, in words for the status line
-- and the field's note (the field already shows the name).
inlineOpError :: SomeException -> String
inlineOpError e = case fromException e of
  Just ioe
    | isAlreadyExistsError ioe -> "that name is taken"
    | isPermissionError ioe -> "permission denied"
    | isDoesNotExistError ioe -> "it is no longer there"
    | isFullError ioe -> "the disk is full"
    | otherwise -> case ioeGetErrorType ioe of
        InvalidArgument -> "the file system does not allow that name"
        InappropriateType -> "the file system does not allow that name"
        _ -> ioeGetErrorString ioe
  Nothing -> show e

-- Hi-res mtime for the directory poll: seconds-only granularity would miss a
-- change landing within the same second the directory was listed.
-- getModificationTime keeps sub-second precision where the OS provides it.
dirMtimeHiRes :: FilePath -> IO (Maybe UTCTime)
dirMtimeHiRes path = either (const Nothing) Just <$> trySync (getModificationTime path)

-- Remember a directory's mtime at the moment it is (re-)listed, so the poll
-- has a baseline. Recorded *before* the listing is taken: a change racing the
-- listing then still bumps the mtime past the baseline and is caught next pass.
recordDirMtime :: Drv -> FilePath -> IO ()
recordDirMtime drv d = do
  mt <- dirMtimeHiRes d
  modifyIORef' (drvDirMtimes drv) (maybe (M.delete d) (M.insert d) mt)

------------------------------------------------------------------------------
-- Effects

-- | Fold terminal @tid@'s waiting shell marks into its statistics, in
-- order, as far as they can go: a batch that ends a running command waits
-- for its last sample, asked of the sampler here and handed back as
-- @landed@ (its key and snapshot) when it arrives; any batch waits while a
-- sample of the terminal asked earlier has not landed, so samples and
-- marks fold in the order they were taken.
pumpMarks :: Drv -> Int -> Maybe (Int, Maybe ProcSnapshot) -> Editor -> IO Editor
pumpMarks drv tid landed ed = do
  let td = drvTerm drv
      fold clk msn marks = do
        popMarks td tid
        let (e1, effs) = termMarks clk tid msn marks ed
        performEffects drv effs e1 >>= pumpMarks drv tid Nothing
  mh <- marksHead td tid
  case mh of
    Nothing -> pure ed
    Just (clk, marks, Just k) -> case landed of
      Just (k', msn) | k == k' -> fold clk msn marks
      _ -> pure ed
    Just (clk, marks, Nothing) -> do
      out <- samplesPending td tid
      let busy = any (\w -> swId w == tid && swBusy w) (termSampleWants ed)
          ends = or [ True | (_, MarkDone _) <- marks ]
          starts = or [ True | (_, MarkExec _ _) <- marks ]
      if out > 0 then pure ed
      else if ends && (busy || starts) then do
        mk <- requestFinalSample td tid
        case mk of
          Just k -> ed <$ awaitMarks td tid k
          Nothing -> fold clk Nothing marks
      else fold clk Nothing marks

performEffects :: Drv -> [Effect] -> Editor -> IO Editor
performEffects _ [] ed = pure ed
performEffects drv (e : es) ed = perform drv e ed >>= performEffects drv es

perform :: Drv -> Effect -> Editor -> IO Editor
perform drv eff ed = case eff of
  EffCopy txt -> do
    outcome <- copyToClipboard txt
    case outcome of
      UseOsc52 -> when (isNothing (drvGui drv)) (emit (osc52Copy txt) >> hFlush stdout)
      _        -> pure ()
    pure (confirmCopyOutcome outcome ed)

  EffPaste -> do
    mt <- pasteFromClipboard
    let txt = fromMaybe (edClipboard ed) mt
    if edFocus ed == FTerm
      then let (ed1, effs) = termPasteText txt ed in performEffects drv effs ed1
      else pure (applyPaste txt ed)

  EffTermSpawn tid shell dir grid -> do
    r <- spawnTerm (drvTerm drv) (SpawnOpts (cfgTermIntegration (edConfig ed))) tid shell dir grid
    pure $ case r of
      Right st ->
        let ed1 = termStarted tid (startPid st) (startProg st) (startDir st) (startNonce st) ed
        in maybe ed1 (`setStatus` ed1) (startNote st)
      Left why -> termSpawnFailed tid why ed

  -- Queued for the terminal's writer thread: the loop never waits on a
  -- child that does not read. Past 'termInputCap' waiting, it is dropped.
  EffTermWrite tid bs -> do
    r <- writeTerm (drvTerm drv) tid bs
    pure $ case r of
      Nothing -> ed
      Just waiting -> setStatus (T.pack ("Terminal input dropped: the program has not read the "
                                         ++ showMiB waiting ++ " sent before")) ed
    where showMiB n = show ((n + 512 * 1024) `div` (1024 * 1024)) ++ " MiB"
  EffTermResize tid sz@(rows, cols) ->
    -- with the pixels when the real terminal said how big a cell is
    let px = maybe (0, 0) (\(cw, ch) -> (cols * cw, rows * ch)) (edCellPx ed)
    in ed <$ resizeTerm (drvTerm drv) tid sz px
  EffTermSignal tid sig -> do
    out <- signalTerm (drvTerm drv) tid sig
    let ed1 = maybe ed (\mp -> termPaused tid mp ed) (soPaused out)
    pure (maybe ed1 (`setStatus` ed1) (soNote out))
  EffTermClose tid -> ed <$ closeTerm (drvTerm drv) tid
  -- Shell marks: the driver's clock now, and the last sample of a command
  -- that is ending (one process-tree read per command, never per output
  -- chunk), read by the sampler's worker; the fold waits for it
  -- ('pumpMarks').
  EffTermMarks tid marks -> do
    clk <- termClock (drvTerm drv)
    queueMarks (drvTerm drv) tid clk marks
    pumpMarks drv tid Nothing ed
  EffTermSample tid -> ed <$ termSampleSoon (drvTerm drv) tid
  EffTermReport
    | reportActive ed -> do
        clk <- termClock (drvTerm drv)
        reportDone (drvTerm drv)
        pure (reportRefresh True clk ed)
    | otherwise -> pure ed
  -- A long command ended: the desktop notification (and the status line,
  -- if the pure side did not already show it) while the window is unfocused.
  EffTermNotify msg shown -> do
    focused <- readIORef (drvFocused drv)
    if focused then pure ed else do
      notifyUnfocused drv (T.unpack msg)
      pure (if shown then ed else setStatus msg ed)

  EffTermBusy ask -> do
    let ids = case ask of
          AskQuit -> liveTermIds ed
          AskClose tid -> [tid]
    busy <- busyTerms (drvTerm drv) ids
    let (ed1, effs) = termBusyAnswer ask busy ed
    performEffects drv effs ed1

  -- The coupling (plan 0046 §6): the control socket's answers, links and
  -- errors read from output resolved against the terminal's directory,
  -- Filter Selection Through Command.
  EffCtlReply cid resp close -> ed <$ ctlReply (drvTerm drv) cid resp close

  EffTermLink req -> case lkTarget req of
    LinkUrl u -> performEffects drv [EffOpenUrl (T.unpack u)] ed
    -- looked up off this thread (a path on a dead mount would stall the
    -- keys); the answer is a 'TMLink'
    LinkPath p _ _ -> ed <$ resolveLinkJob (drvTerm drv) req (lkCwd req) p

  -- Each distinct path once, at most 'maxErrPaths' of them, looked up off
  -- this thread; the answer is a 'TMErrors'.
  EffTermErrors manual tid cmd cwd errs ->
    ed <$ resolveErrorsJob (drvTerm drv) manual tid cmd cwd errs (termErrPaths errs)

  EffFilter gen cmd input dir -> ed <$ runFilter (drvTerm drv) gen cmd input dir

  EffHostSplit dir -> do
    started <- startHostSplit (drvTerm drv) dir
    pure (if started then setStatus "Opening a pane in the host terminal..." ed
          else setStatus "No host to split: run cmedit inside tmux, zellij, WezTerm, kitty or Windows Terminal" ed)

  -- The same read as Paste, only to learn whether there is anything to
  -- offer; choosing Paste from the menu reads again (EffPaste).
  EffPasteMenu row col -> do
    mt <- pasteFromClipboard
    pure (pasteMenuReady row col (fromMaybe (edClipboard ed) mt) ed)

  EffOpenUrl url -> do
    ok <- openUrl url
    pure (if ok then ed
          else setError "Cannot open link: no opener found (xdg-open)" ed)

  EffSaveTo path -> do
    -- If the active document is in CSV table mode, flush the table to the
    -- line buffer first so what we write matches what is shown; then apply
    -- the configured save-time cleanups (trim whitespace / final newline).
    let ed' = applySaveFixups (syncCsvToBuffer ed)
    res <- saveFile path (edEncoding ed') (edLineEnding ed') (edFinalNewline ed') (edBuffer ed')
    case res of
      Right (n, mt) -> do
        -- (a saved file can change its folder's git badges)
        modifyIORef' (drvGit drv) (\g -> g { gdBump = gdBump g + 1 })
        let (ed1, effs) = onSaved n mt ed'   -- effs includes EffLintNow
            (ed2, effs2) = rerunOnSave ed1      -- Terminal ▸ Rerun on Save
        performEffects drv (effs ++ effs2) ed2
      Left err      -> pure (setError err ed')

  -- Save As, once the dialog has a path. Two things here need the disk: an
  -- existing file is replaced only after 'DKConfirmOverwrite' says so (unless
  -- it is the document's own file, which Ctrl+S would overwrite unasked
  -- anyway), and an export may never land on the file its view came from,
  -- however the path was spelled.
  EffSaveAs path -> do
    exists <- either (const False) id <$>
                (try (doesFileExist path) :: IO (Either SomeException Bool))
    own <- case edPath ed of
      -- An archive's buffer is its listing, so even its own path is not its
      -- own file in the sense that matters: saving there replaces the archive.
      Just p | exists, not (isArchivePath p) ->
        (==) <$> canonicalizeSafe p <*> canonicalizeSafe path
      _               -> pure False
    if | own && isJust (exportSuggestion ed) -> pure ed { edStatus = exportOverSourceMsg }
       -- A picture's own file, however it was spelled: that is Ctrl+S, which
       -- asks before an original is replaced.
       | own && bufferlessImage (edImage ed) -> let (ed1, effs) = imageSave ed in performEffects drv effs ed1
       | exists && not own -> pure (askOverwrite path ed)
       | otherwise -> let (ed1, effs) = saveAsTo path ed in performEffects drv effs ed1

  -- Save As in a view with no buffer: write a copy of what is on screen and
  -- leave the open document alone. Deliberately not 'onSaved' — nothing about
  -- the workbook or PDF this came from has been saved, and marking it so would
  -- be a lie the modified flag then carried around.
  -- Flatten the picture's annotations into its pixels and encode it, on a
  -- job (a large picture takes a while); 'SMImageOut' brings the bytes back
  -- to the loop, which writes them. Input is held meanwhile ('edImageBusy').
  EffImageOut out -> let
      what = case imoTarget out of
        ToFile p _ _ -> "Could not save " ++ takeFileName p ++ ": "
        ToClipboard  -> ""
      refuse why = let (ed1, effs) = imageOutResult out (Left (what ++ why)) ed
                   in performEffects drv effs ed1
    in case edImage ed of
    Just idoc | isNothing (idVec idoc), idEpoch idoc == imoEpoch out -> do
      let annos = toList (adItems (idAnno idoc))
          font = fontOf (edAnnoFont ed)
          img = idImage idoc
          (w, h) = (imgW img, imgH img)
          -- annotations are in full-resolution pixels; a reduced decode is
          -- written at its own size
          den = fromIntegral (max 1 (idDen idoc)) :: Double
          view = scaleA (1 / den) (1 / den)
          encode pix = case imoTarget out of
            ToFile _ SaveJpeg _ -> encodeJpeg w h defaultJpegQuality pix
            _                   -> encodePng w h pix
          gate = adrOut (drvEdit drv)
          req = imoReq out
          post r = atomically (writeTQueue (drvSearchQ drv) (SMImageOut out r))
      -- text and number badges are drawn with the face: never write them
      -- without it
      if any annoNeedsFont annos && isNothing font
        then refuse "there is no font to draw the text and numbers with"
        else do
          atomically (writeTVar gate (req, OutEncoding))
          -- Flatten and encode (Esc may stop this: nothing is touched yet),
          -- then commit, then write. The commit and Esc's cancel are one
          -- transaction each ('OutPhase'), so a cancelled request never
          -- writes and a committed one is always reported. The write runs
          -- here too, off the event loop: the clipboard helper or a slow
          -- disk cannot freeze the screen.
          startJob drv JImgExport $ do
            r <- trySync (evaluate (flattenOnto font view w h (imgPix img) annos >>= encode))
            case r of
              Left e -> post (Left (what ++ show e))
              Right (Left err) -> post (Left (what ++ err))
              Right (Right bs) -> do
                go <- BS.length bs `seq` atomically (do
                  (q, ph) <- readTVar gate
                  if q == req && ph == OutEncoding
                    then writeTVar gate (q, OutWriting) >> pure True
                    else pure False)
                when go $ do
                  res <- trySync $ case imoTarget out of
                    ToFile path _ _ -> fmap (\(n, mt) -> WroteFile n mt) <$> saveBytes path bs
                    ToClipboard -> Right . WroteClipboard <$> copyImageToClipboard bs
                  atomically (writeTVar gate (req, OutDone))
                  post $ case res of
                    Left e -> Left (what ++ show e)
                    Right (Left err) -> Left (what ++ err)
                    Right (Right wr) -> Right wr
          pure ed
    _ -> refuse "the picture changed before it could be written"

  -- Apply a crop: flatten the annotations into the picture's pixels and
  -- cut the frame out of them, on a job ('JImgCrop'). 'SMCropped' brings the
  -- new picture back; input is held meanwhile ('edImageBusy'). Esc stops it
  -- through the same gate as a write (it never reaches a writing phase, so
  -- a cancel always wins and the result, if it comes, is dropped).
  EffCropImage cr -> case edImage ed of
    Just idoc | isNothing (idVec idoc), idEpoch idoc == crEpoch cr -> do
      let annos = toList (adItems (idAnno idoc))
          font = fontOf (edAnnoFont ed)
          img = idImage idoc
          (w, h) = (imgW img, imgH img)
          dd = max 1 (idDen idoc)
          den = fromIntegral dd :: Double
          view = scaleA (1 / den) (1 / den)
          f = crFrame cr
          -- the frame in the decoded pixels (at 1/den): its centre and half
          -- size, and the output at the decode's scale of the cut's size
          (fw, fh) = cropOutSize f
          out = ((fw + dd - 1) `div` dd, (fh + dd - 1) `div` dd)
          gate = adrOut (drvEdit drv)
          post r = atomically (writeTQueue (drvSearchQ drv) (SMCropped cr r))
      writeIORef (adrPresented (drvEdit drv)) Nothing
      atomically (writeTVar gate (crReq cr, OutEncoding))
      startJob drv JImgCrop $ do
        r <- trySync $ do
          let res = do
                pix <- flattenOnto font view w h (imgPix img) annos
                rotateCrop img { imgPix = pix } (frCx f / den, frCy f / den)
                           (fromIntegral fw / (2 * den), fromIntegral fh / (2 * den)) out (frDeci f)
          case res of
            Left e -> pure (Left e)
            Right o -> imgPix o `seq` pure (Right o)
        post (either (Left . show) id r)
      pure ed
    _ -> let (ed1, effs) = cropResult cr (Left "the picture changed before the crop could be applied") ed
         in performEffects drv effs ed1

  -- Apply a Clone or Heal stroke to the presented picture on a background job
  -- ('JImgRetouch'), baking only the annotations that paint where the stroke
  -- writes (and those under them they overlap). Uses the same 'adrOut' gate
  -- as export/crop so Esc cancels.
  EffRetouchImage rr -> case edImage ed of
    Just idoc | isNothing (idVec idoc), idEpoch idoc == rtEpoch rr -> do
      let img   = idImage idoc
          den   = max 1 (idDen idoc)
          items = adItems (idAnno idoc)
          font  = fontOf (edAnnoFont ed)
          gate  = adrOut (drvEdit drv)
          post r = atomically (writeTQueue (drvSearchQ drv) (SMRetouched rr r))
      -- Snapshot this stroke's small preview patch so the overlay stays
      -- flicker-free while the job runs, then let its live preview go
      -- (unless it is a queued stroke starting while the next one is being
      -- dragged: the preview is that drag's). The presented tiles stay
      -- (bounded, and re-keyed when the stroke lands); a collection is worth
      -- its pause only if a big preview was let go.
      freezeRetouchPreviewIO drv font idoc (rtBrush rr) (rtPts rr) (rtOp rr)
      released <- case adDraft (idAnno idoc) of
        Just DRetouch{} -> pure 0
        _               -> dropLivePreviewIO drv
      when (released >= releasedGcBytes) performMajorGC
      atomically (writeTVar gate (rtReq rr, OutEncoding))
      startJob drv JImgRetouch $ do
        r <- trySync $ case applyRetouchOnPresented font img den items (rtBrush rr) (rtPts rr) (rtOp rr) of
          Left e -> pure (Left e)
          Right ra@(RetouchApplied bs as img' baked rects) ->
            foldr (seq . pPix) () bs `seq` foldr (seq . pPix) () as `seq` imgPix img'
              `seq` Seq.length baked `seq` length rects `seq` pure (Right ra)
        post (either (Left . show) id r)
      pure ed
    _ -> let (ed1, effs) = retouchResult rr (Left "the picture changed before the retouch could be applied") ed
         in performEffects drv effs ed1

  -- Apply a whole-picture turn, flip, or resize on a background job
  -- ('JImgTransform'), flattening vector annotations first when requested.
  EffTransformImage tr -> case edImage ed of
    Just idoc | isNothing (idVec idoc), idEpoch idoc == trEpoch tr -> do
      let annos = toList (adItems (idAnno idoc))
          font = fontOf (edAnnoFont ed)
          img = idImage idoc
          (w, h) = (imgW img, imgH img)
          dd = max 1 (idDen idoc)
          den = fromIntegral dd :: Double
          view = scaleA (1 / den) (1 / den)
          gate = adrOut (drvEdit drv)
          post r = atomically (writeTQueue (drvSearchQ drv) (SMTransformed tr r))
      writeIORef (adrPresented (drvEdit drv)) Nothing
      atomically (writeTVar gate (trReq tr, OutEncoding))
      startJob drv JImgTransform $ do
        r <- trySync $ do
          let res = do
                base <- if trFlatten tr && not (null annos)
                          then do
                            pix <- flattenOnto font view w h (imgPix img) annos
                            Right img { imgPix = pix }
                          else Right img
                case trOp tr of
                  IT.OpTurn t       -> IT.applyTurn t base
                  IT.OpResize rw rh -> IT.resize rw rh base
          case res of
            Left e -> pure (Left e)
            Right o -> imgPix o `seq` pure (Right o)
        post (either (Left . show) id r)
      pure ed
    _ -> pure (transformDone tr (Left "the picture changed before the transform could be applied") ed)

  -- Execute heavy pixel work for an undo/redo step on a background job
  -- ('JImgTransform'), sharing the 'adrOut' gate so Esc cancels cleanly.
  EffUndoStep ur -> case edImage ed of
    Just idoc | isNothing (idVec idoc), idEpoch idoc == urEpoch ur -> do
      let base = imageBase idoc
          gate = adrOut (drvEdit drv)
          post r = atomically (writeTQueue (drvSearchQ drv) (SMUndoStep ur r))
      released <- dropPresentedIO drv
      when (released >= releasedGcBytes) performMajorGC
      atomically (writeTVar gate (urReq ur, OutEncoding))
      startJob drv JImgTransform $ do
        r <- trySync $ do
          let res = case urWork ur of
                UWApplyPatch pat mFrames -> applyPatchToBaseWith pat mFrames base
                UWApplyTurn  t   mFrames -> applyTurnToBaseWith  t   mFrames base
          case res of
            Left e   -> pure (Left e)
            Right b' -> imgPix (biImage b') `seq` pure (Right b')
        post (either (Left . show) id r)
      pure ed
    _ -> pure (undoStepDone ur (Left "the picture changed before the step could be applied") ed)

  -- Esc while a picture write, crop, retouch or transform runs: stop it if it
  -- has not begun writing (then nothing was touched); once it has, it finishes
  -- and is reported.
  EffImageOutCancel req -> do
    let gate = adrOut (drvEdit drv)
    stopped <- atomically $ do
      (q, ph) <- readTVar gate
      if q == req && ph == OutEncoding
        then writeTVar gate (q, OutCancelled) >> pure True
        else pure False
    if stopped
      then do
        cancelJob drv JImgExport
        cancelJob drv JImgCrop
        cancelJob drv JImgRetouch
        cancelJob drv JImgTransform
        pure (imageOutCancelled req ed)
      else do
        -- not encoding: writing (it will report), or already finished with
        -- its result queued; either way the result settles it
        (q, ph) <- readTVarIO gate
        pure $ if q == req && ph == OutWriting then imageOutCancelLate req ed
               else ed

  EffExportTo path txt -> do
    res <- saveFile path Utf8 Cmedit.TextBuffer.LF True (fromText txt)
    pure $ case res of
       Right (n, _) -> ed { edStatus = T.pack ("Exported " ++ show n ++ " bytes to " ++ path) }
       Left err     -> setError err ed

  EffOpen path -> do
    writeIORef (drvOpenQueue drv) []
    fst <$> startOpenOne drv path ed

  EffOpenMany paths -> do
    writeIORef (drvOpenQueue drv) paths
    drainOpenQueue drv ed

  EffCancelOpenQueue -> do
    dropped <- atomicModifyIORef' (drvOpenQueue drv) (\q -> ([], length q))
    pure (if dropped > 0
            then ed { edStatus = T.pack ("Cancelled remaining " ++ show dropped ++ " file opens") }
            else ed)

  -- Reload the active file in place, discarding unsaved edits (the Revert
  -- command). Goes through the same magic-byte sniff as opening.
  EffRevert path -> openPath revertLoaded imageLoaded path ed

  EffStatFile path -> do
    mt <- fileMtime path
    pure (noteDiskMtime mt ed)

  EffListSessions -> flip sessionsListed ed <$> listSessions

  -- File ▸ a past session. The same code path as the startup restore, on the
  -- live editor: the folder opens (so the explorer follows), each recorded path
  -- goes through 'openPath', so an already-open one switches to the open copy
  -- rather than duplicating it, the recorded cursors are seated, and the
  -- changed-files comparison then runs. __Journal recovery does not re-run__ —
  -- it is a startup scan whose whole premise is "a previous run of this editor
  -- died", and re-running it mid-session would offer journals this session wrote.
  EffRestoreSession path -> do
    ms <- loadSessionFrom path
    case ms of
      Nothing -> pure ed { edStatus = "That session could not be read" }
      Just s -> do
        (ed1, n, total, folderOK) <- applySession s ed
        -- A menu restore always says whose session it was: it is a union with
        -- whatever was already open, so naming what arrived is the whole of the
        -- feedback.
        note <- sessionOriginNote (seFolder s)
        let msg | n > 0     = restoredMsg n total <> note
                | folderOK  = "Opened that session's folder" <> note
                | otherwise = "Nothing left to restore from that session"
        edC <- sessionChangedPass s ed1 { edStatus = msg }
        pure (openSessionChangedDialog (if n > 0 then edC { edFocus = FEdit } else edC))

  EffBrowse mhint -> do
    dir0 <- case mhint of
              Just p | not (null p) -> pure p
              _                     -> getCurrentDirectory
    dir <- canonicalizeSafe dir0
    entries <- listEntries dir
    pure (startBrowser dir entries ed)

  EffListDir path -> do
    entries <- listEntries path
    pure (browserLoaded path entries ed)

  EffExplorerOpen path -> do
    cpath   <- canonicalizeSafe path
    recordDirMtime drv cpath
    entries <- listEntries cpath
    -- A new workspace root may bring node-local linters into scope (or take
    -- some out): re-probe availability against it.
    forkDetectLinters drv False (Just cpath)
    let ed1 = explorerStart cpath entries ed
    -- On a pixel terminal the folder also opens as a folder view (plan 0047).
    if folderViewAllowed ed1
      then let (ed2, effs) = openFolderView cpath ed1 in performEffects drv effs ed2
      else pure ed1

  EffExplorerList path -> do
    recordDirMtime drv path
    entries <- listEntries path
    pure (explorerLoaded path entries ed)

  EffExplorerReveal path -> revealInExplorerPath False path ed

  -- The folder view's listing (plan 0047), run asynchronously as a single
  -- supervised 'JDirList' job so a burst of moves (e.g. arrowing across
  -- folders in the explorer) keeps only the latest target in flight and
  -- cancels superseded listings. Stale results are dropped by generation
  -- ('drvDirListGen') and path ('dirViewLoaded').
  EffDirViewList path reveal -> do
    gen <- bumpDirListGen drv path
    let !mRevealExp = if reveal
                        then Just (edExplorer ed >>= fmap fnPath . Br.selectedNode)
                        else Nothing
    startJob drv JDirList $ guardJob (const (pure ())) $ do
      mt <- dirMtimeHiRes path
      res <- listItemsE path
      atomically $ writeTQueue (drvSearchQ drv) $ case res of
        Right (entries, today) -> SMDirListed gen path entries today mt mRevealExp
        Left why -> SMDirListFailed gen path why
    pure ed

  -- The folder view's path field and breadcrumb lists (plan 0050, section
  -- 3): a folder's names, listed off the event loop (latest wins; the hub
  -- drops an answer by generation), at most 'maxDirEntries' names and one more to show the cut.
  EffDirPeek gen dir -> do
    startJob drv JDirPeek $ guardJob (const (pure ())) $ do
      res <- peekListing dir
      atomically (writeTQueue (drvSearchQ drv) (SMDirPeek gen dir res))
    pure ed
  EffDirResolve for gen path -> do
    startJob drv (if for == ForFollow then JDirFollow else JDirPeek) $ guardJob (const (pure ())) $ do
      res <- resolveTyped path
      atomically (writeTQueue (drvSearchQ drv) (SMDirResolved for gen res))
    pure ed

  -- Explorer file management. Each op runs, then the affected directory is
  -- re-listed immediately (the freshness poll would catch it anyway, but the
  -- user is looking right at it).
  EffCreatePath raw -> do
    let isDir = "/" `isPrefixOf` reverse raw    -- trailing slash
        path  = if isDir then dropTrailingSlash raw else raw
    r <- try $ if isDir
           then createDirectoryIfMissing True path
           else do
             createDirectoryIfMissing True (takeDirectory path)
             fileThere <- doesFileExist path
             dirThere  <- doesDirectoryExist path
             when (fileThere || dirThere) $
               ioError (userError (takeFileName path ++ " already exists"))
             BS.writeFile path BS.empty
    case r :: Either SomeException () of
      Left e   -> pure (setError (fsOpError e) ed)
      Right () -> do
        cpath <- canonicalizeSafe path
        ed1 <- refreshExplorerDir drv (takeDirectory cpath) ed
        let ed2 = selectInDirView cpath (selectInExplorer cpath
                    (fileOpDone ("Created " ++ takeFileName path) ed1))
        -- A new file opens straight away so you can start typing.
        if isDir then pure ed2 else openPath setLoadedNew imageLoadedNew cpath ed2

  EffRenamePath old new -> do
    -- rename(2) replaces an existing destination without a word, so a rename
    -- onto a taken name is refused, as creating one is. (A change of case
    -- only is the same file on a case-insensitive filesystem.)
    taken <- if T.toLower (T.pack old) == T.toLower (T.pack new) then pure False
             else either (const False) id <$>
                    (try (doesPathExist new) :: IO (Either SomeException Bool))
    r <- try (if taken then ioError (userError (takeFileName new ++ " already exists"))
              else renamePath old new)
    case r :: Either SomeException () of
      Left e   -> pure (setError (fsOpError e) ed)
      Right () -> do
        cnew <- canonicalizeSafe new
        ed1 <- refreshExplorerDir drv (takeDirectory old) ed
        ed2 <- if takeDirectory cnew == takeDirectory old
                 then pure ed1 else refreshExplorerDir drv (takeDirectory cnew) ed1
        pure (selectInDirView cnew (selectInExplorer cnew
                (fileOpDone ("Renamed to " ++ takeFileName new)
                   (renamePaths old cnew ed2))))

  EffDeletePath path   -> deletePaths drv [path] ed

  -- The folder view's inline rename and New File / New Folder (plan 0050,
  -- section 5). Nothing is created until the name is committed, so a
  -- cancelled new item leaves nothing to remove. A taken name is refused
  -- (rename(2) would replace it; the check is an lstat, so a dangling link
  -- counts as taken), as is anything the file system refuses; the hub keeps
  -- the field open with the reason.
  EffInlineCommit ic -> case ic of
    ICRename old new -> do
      -- Free: renamed with a rename that never replaces. The same file
      -- under a name differing only in case (a case-insensitive file
      -- system; device and inode, or Windows' file index, say so): a
      -- plain rename, nothing else can be there. Anything else is taken,
      -- including a distinct file whose name differs only in case.
      r <- trySync $ do
        oldId <- pathIdentity old
        newId <- pathIdentity new
        when (isNothing oldId) $ ioError (mkIOError doesNotExistErrorType "rename" Nothing (Just old))
        -- (the same identity: is the new spelling an entry of its own, a
        -- second hard link, or the old entry through a case-insensitive
        -- file system?)
        listed <- if isJust newId && newId == oldId
                    then elem (takeFileName new) <$> listDirectory (takeDirectory new)
                    else pure False
        case renameCheck (takeFileName old) (takeFileName new) oldId newId listed of
          RenameFree -> renameNoReplaceSafe old new
          RenameSameFile -> renamePathSafe old new
          RenameTaken -> ioError (mkIOError alreadyExistsErrorType "rename" Nothing (Just new))
      case r of
        Left e
          | Just ioe <- fromException e, isDoesNotExistError ioe ->
              pure (inlineGone (T.pack (takeFileName old ++ " is no longer there; nothing was renamed")) ed)
          | otherwise -> pure (inlineRefused (T.pack (inlineOpError e)) ed)
        Right () -> do
          cnew <- canonicalizeSafe new
          ed1 <- refreshExplorerDir drv (takeDirectory old) (inlineCommitted ed)
          ed2 <- if takeDirectory cnew == takeDirectory old
                   then pure ed1 else refreshExplorerDir drv (takeDirectory cnew) ed1
          pure (selectInDirView cnew (selectInExplorer cnew
                  (fileOpDone ("Renamed to " ++ takeFileName new)
                     (renamePaths old cnew ed2))))
    ICCreate path isDir -> do
      r <- trySync $ do
        there <- statEntry path
        when (isJust there) $ ioError (mkIOError alreadyExistsErrorType "create" Nothing (Just path))
        if isDir then createDirectory path
          else bracket (rawCreateNew path) rawClose (\_ -> pure ())
      case r of
        Left e
          | Just ioe <- fromException e, isDoesNotExistError ioe ->
              pure (inlineGone "The folder is no longer there; nothing was created" ed)
          | otherwise -> pure (inlineRefused (T.pack (inlineOpError e)) ed)
        Right () -> do
          cpath <- canonicalizeSafe path
          ed1 <- refreshExplorerDir drv (takeDirectory cpath) (inlineCommitted ed)
          pure (selectInDirView cpath (selectInExplorer cpath
                  (fileOpDone ("Created " ++ takeFileName path) ed1)))

  -- Moving and copying files (plan 0050). The plan looks at the
  -- destination (a listing and a stat per clash: cheap, so inline); the run
  -- is a background job reporting progress and its result over the queue.
  EffPlanFileOp mode srcs dest fromClip -> do
    r <- planFileOp mode srcs dest
    case r of
      Left why -> pure ed { edStatus = T.pack why }
      Right pl -> let (ed1, effs) = fileOpPlanned pl fromClip ed in performEffects drv effs ed1
  EffRunFileOp gen pl -> do
    runFileOp drv gen pl
    pure ed
  EffCancelFileOp gen -> do
    cur <- readIORef (drvFileOpCancel drv)
    case cur of
      Just (g, flag, _) | g == gen -> writeIORef flag True
      _ -> pure ()
    pure ed
  EffDeletePaths paths -> deletePaths drv paths ed

  -- Duplicate a file beside itself under the first free "-copy" name. Only a
  -- regular file: copying a pipe or a device would read it forever.
  EffDuplicatePath path -> do
    r <- try $ do
      regular <- isRegularFile path
      when (not regular) $ ioError (userError (takeFileName path ++ " is not a regular file"))
      let pick n
            | n > maxDuplicateTries = ioError (userError "too many copies already")
            | otherwise = do
                let cand = duplicateName n path
                taken <- doesPathExist cand
                if taken then pick (n + 1) else pure cand
      dest <- pick (1 :: Int)
      copyFile path dest
      pure dest
    case r :: Either SomeException FilePath of
      Left e     -> pure (setError (fsOpError e) ed)
      Right dest -> do
        ed1 <- refreshExplorerDir drv (takeDirectory dest) ed
        pure (selectInDirView dest (selectInExplorer dest
                (fileOpDone ("Duplicated as " ++ takeFileName dest) ed1)))

  EffXferDownload srcs dest -> startXfer drv "download"
    (\io sid -> runDownload io sid (DownloadReq srcs dest)) ed
  EffXferUpload specs into -> startXfer drv "upload"
    (\io sid -> runUpload io sid (UploadReq specs into)) ed
  EffXferCancel -> do
    live <- readTVarIO (xdLive (drvXfer drv))
    when live $ atomically (writeTVar (xdCancel (drvXfer drv)) True)
    pure ed
  -- dropped paths: an upload is offered only when none of them is here
  EffXferDropCheck ps into -> do
    here <- mapM (\p -> either (const False) id <$> trySync (doesPathExist p)) ps
    pure (if or here then ed else xferDropOffer ps into ed)

  EffSetTitle t -> do
    case drvGui drv of
      Just _  -> guiSetTitle t
      Nothing -> emit (setTitle t) >> hFlush stdout
    pure ed

  EffBell -> do
    when (isNothing (drvGui drv)) (emit (char7 '\BEL') >> hFlush stdout)
    pure ed

  -- One supervised job streams open buffers first, then the tree.
  -- Both phases use the same generation and cancellation boundary.
  EffStopSearch gen -> do
    atomically (writeTVar (drvSearchGen drv) gen)
    cancelJob drv JSearch
    pure ed
  EffStartSearch req -> do
    canonRoot <- canonicalizeSafe (sqRoot req)
    let req' = req { sqRoot = canonRoot }
        gen = sqGen req
        q = drvSearchQ drv
        alive = (gen ==) <$> readTVarIO (drvSearchGen drv)
        post msg = atomically (writeTQueue q msg)
    atomically (writeTVar (drvSearchGen drv) gen)
    startJob drv JSearch $ do
      outcome <- trySync $ do
        capped <- streamOpen alive (post . SMFile gen) (searchOpenDocs canonRoot req' ed)
        if capped then post (SMDone gen True) else runWalker q (drvSearchGen drv) req'
      case outcome of
        Left err -> post (SMSearchError gen (show err))
        Right () -> pure ()
    pure (searchSeed gen canonRoot [] ed)

  -- Start a quick-open walk: canonicalise the root, seed the recents-first
  -- ordering, then stream the tree's files back in batches.
  EffStopQuick -> do
    atomically (writeTVar (drvQuickGen drv) 0)
    cancelJob drv JQuickOpen
    pure ed
  EffQuickOpen gen root -> do
    canonRoot <- canonicalizeSafe root
    atomically (writeTVar (drvQuickGen drv) gen)
    let post msg = atomically (writeTQueue (drvSearchQ drv) msg)
    startJob drv JQuickOpen $ do
      r <- trySync (runQuickWalker (post . SMQuickFiles gen) (post . SMQuickDone gen) (drvQuickGen drv) gen canonRoot)
      case r of
        Left err -> post (SMQuickError gen (show err))
        Right () -> pure ()
    pure (quickOpenSeed gen canonRoot ed)

  -- Kick off a background go-to-definition scan (the pure layer has already
  -- seeded the picker from the open documents' buffers).
  EffFindDefs req -> do
    canonRoot <- canonicalizeSafe (dfRoot req)
    atomically (writeTVar (drvDefGen drv) (dfGen req))
    startJob drv JDefs (runDefWalker (drvSearchQ drv) (drvDefGen drv) req { dfRoot = canonRoot })
    pure ed

  -- Rewrite the closed files for a large workspace Replace All, then report the total.
  -- Rewriting hundreds of files is not something to do on the main thread: it
  -- froze the editor for the whole operation, with no spinner and no way to
  -- repaint. Forked and supervised like the walkers; the result arrives as a
  -- message.
  EffReplaceOnDisk req -> do
    let subst = replaceSubst (rrCase req) (rrWord req) (rrRegex req) (rrTerm req) (rrRepl req)
    startJob drv JReplace $ handle (replaceFailed drv req) $ do
      diskCount <- foldM (\acc p -> do
                            r <- replaceInFile p subst
                            pure (acc + either (const 0) id r)) 0 (rrPaths req)
      atomically (writeTQueue (drvSearchQ drv) (SMReplaceDone (rrOpenCount req + diskCount)))
    pure (beginLoading "Replace All" ed)

  -- Staged Replace All: open each closed file with the replacement applied (as an
  -- unsaved document), then expand the explorer so the changed files are visible.
  -- Staged Replace All: the *reads* go to a background thread (they are the
  -- slow part and they touch no editor state); the staging itself is pure and
  -- happens in the event loop when the results land.
  EffStageReplace req -> do
    startJob drv JReplace $ handle (replaceFailed drv req) $ do
      loaded <- forM (rrPaths req) $ \p -> do
        ebs <- try (BS.readFile p) :: IO (Either SomeException BS.ByteString)
        pure $ case ebs of
          Right bs | not (looksBinary bs) -> Just (p, loadFromBytes False Nothing bs)
          _                               -> Nothing
      atomically (writeTQueue (drvSearchQ drv) (SMStaged req [ x | Just x <- loaded ]))
    pure (beginLoading "Replace All" ed)

  -- Save every open document that has unsaved changes (File ▸ Save All).
  EffSaveAll | isJust (edSaving ed) || isJust (edFileOp ed) ->
    pure (setError "Wait for the current file operation to finish" ed)
  EffSaveAll -> do
    let !total = length (saveAllDocs ed)
        post msg = atomically (writeTQueue (drvSearchQ drv) msg)
    startJob drv JSaveAll $ do
      result <- trySync (writeBatch (post . SMSaveProgress) ed)
      case result of
        Right (written, err) -> post (SMSaveDone written err)
        Left err -> post (SMSaveDone [] (Just (show err)))
    pure ed { edSaving = Just (0,total) }

  -- Write the user config file (from the Settings dialog), preserving the
  -- user's comments/layout. Any IO failure (e.g. a read-only config dir) turns
  -- into a status-line error rather than a crash.
  EffSaveConfig cfg -> do
    r <- try $ do
      path <- configFilePath
      current <- do
        exists <- doesFileExist path
        if exists then TIO.readFile path else pure T.empty
      createDirectoryIfMissing True (takeDirectory path)
      TIO.writeFile path (updateConfigText cfg current)
      pure path
    case r :: Either SomeException FilePath of
      Left e     -> pure (setError (fsOpError e) ed)
      Right path -> pure (setStatus (T.pack ("Settings saved to " ++ path)) ed)

  -- Re-probe which linters are installed (e.g. after opening the Settings
  -- dialog); the result arrives as an SMLintAvail message.
  EffDetectLinters -> do
    forkDetectLinters drv True (explorerRoot ed)
    pure ed

  -- Run an immediate lint pass of the active document (save-time tools too),
  -- bypassing the debounce. Emitted by pure sites that want fresh diagnostics.
  -- Refill the paged view's window. A seek plus a few screens: it resolves
  -- inside this event-loop iteration, before the frame is drawn.
  EffPagerFill path from n -> case edPager ed of
    Just pg | pgPath pg == path -> do
      lns <- Pg.readPagerWindow pg from n
      pure (pagerFilled from lns ed)
    _ -> pure ed

  EffLintNow -> do
    forkLintNow drv ed
    pure ed

  -- The recovery dialog's Discard: delete the journals outright. They were
  -- never adopted, so the sweep would have left them alone forever.
  -- Under the gate like every other mutation of 'drvJournals', so a write-behind
  -- pass running at the same moment cannot rename one of these back in.
  EffDropJournals names -> do
    withJournalGate drv $ \_ -> do
      mapM_ (removeJournalFile (drvJournalDir drv)) names
      modifyIORef' (drvJournals drv) (`Set.difference` Set.fromList names)
    pure ed

  -- The recovery dialog's Recover: the journals now belong to open documents,
  -- so take responsibility for removing them when those documents are saved
  -- or closed. (Keep for later emits nothing, which is what keeps them.)
  EffAdoptJournals names -> do
    withJournalGate drv $ \_ ->
      modifyIORef' (drvJournals drv) (Set.union (Set.fromList names))
    pure ed

  -- Swap a container between its rendered view and its archive listing. The
  -- in-place installers are the right ones here (not the -New variants): the
  -- file is already open and this replaces the view of it, so switching to
  -- "the already-open copy" would be a no-op that never showed the other view.
  EffContainerView path listing -> do
    -- A DOCX remembers which of its views was showing, and where, across the
    -- round trip (Revert, or the archive listing and back): the new opening
    -- otherwise starts wherever docx-view says, on page 1.
    when (edPath ed == Just path) $ case (edDocx ed, edPageView ed, edRtf ed) of
      (Just _, Just pv, Just rd) ->
        modifyIORef' (vdrViewMemo (drvVec drv))
          (M.insert path (pvOn pv, pvManual pv, pvPage pv, rdTop rd) . M.filterWithKey (\k _ -> k /= path) . trimMemo)
      _ -> pure ()
    memo <- M.lookup path <$> readIORef (vdrViewMemo (drvVec drv))
    o <- if listing then zipOutcome path else archiveOutcome path
    pure $ case o of
       OutText p lr -> setLoaded p lr ed
       OutDoc  p rd -> containerDocLoaded p rd ed
       -- (a Revert of a DOCX comes this way too, and stays in the page view
       -- if that is where it was)
       OutDocx p rd pm mt cx -> case memo of
         Just (on, manual, page, top) -> restoreDocxView on manual page top (docxDocLoaded p rd pm mt cx ed)
         Nothing -> docxDocLoaded p rd pm mt cx ed
       OutBook p wb -> workbookLoaded p wb ed
       OutError msg -> setError msg ed
       -- An archive can produce none of these; if the file has been replaced
       -- on disk by something else entirely, say so rather than guess.
       _            -> setError (takeFileName path ++ ": not an archive any more") ed

------------------------------------------------------------------------------
-- Linting (external-linter integration)

-- | Probe linter availability off the main thread and post the result back as
-- an 'SMLintAvail' message. @versions@: also ask each tool for its version
-- (only for the Settings dialog, which shows them; see 'detectLinters').
forkDetectLinters :: Drv -> Bool -> Maybe FilePath -> IO ()
forkDetectLinters drv versions mroot =
  void $ forkBackground $ do
    av <- detectLinters versions mroot
    atomically (writeTQueue (drvSearchQ drv) (SMLintAvail av))

-- | Detect which linters are installed. For each catalogue entry: look the
-- executable up on @PATH@; on a miss, and if the tool ships as a node package,
-- try @\<root\>/node_modules/.bin/\<cmd\>@, then a Yarn Plug'n'Play workspace
-- ('findYarnPnp').
--
-- __Detection executes nothing.__ Availability is a @PATH@ lookup and file
-- tests, because what is on @PATH@ is often a package-runner shim (a
-- @pyright@ that is @exec corepack yarn pyright@, PyPI's @pyright@ wrapper),
-- and running one is a download: detection used to run every tool's
-- @--version@ at startup, so opening a PDF in an empty folder left a Yarn
-- that corepack had fetched in @~\/.cache@. Only with @versions@ (the
-- Settings dialog, which shows them) is a found tool asked for its version,
-- and even then not one 'mayFetchTool' recognises as a shim (it is listed as
-- installed, with 'versionUnchecked' for a label). The first output line is
-- the version label; @""@ if the probe fails (the tool still counts as
-- installed). The exception is a PnP pseudo-executable: there a silent probe
-- means the bootstrap could not resolve the tool, i.e. the workspace doesn't
-- depend on it, so it counts as not installed; without @versions@ it counts as
-- installed until the Settings probe says otherwise.
detectLinters :: Bool -> Maybe FilePath -> IO LintAvail
detectLinters versions mroot = forM linters $ \l -> do
  mexe <- findExecutable (linCmd l)
  resolved <- case mexe of
    Just exe -> pure (Just exe)
    Nothing
      | linNodeTool l, Just root <- mroot -> do
          let cand = root </> "node_modules" </> ".bin" </> linCmd l
          there <- doesFileExist cand
          if there then pure (Just cand) else findYarnPnp root
      | otherwise -> pure Nothing
  case resolved of
    Nothing  -> pure (linId l, Nothing)
    Just exe | not versions -> pure (linId l, Just (exe, ""))
    Just exe -> do
      shim <- toolMayFetch exe
      if shim then pure (linId l, Just (exe, versionUnchecked)) else do
        let (pexe, pargs) = toolCommand (linCmd l) exe ["--version"]
        mver <- runToolCapture pexe pargs "." Nothing
        case mver of
          Just t | (v : _) <- T.lines t, not (T.null v)
            -> pure (linId l, Just (exe, T.unpack v))
          _ | takeFileName exe == pnpMarker -> pure (linId l, Nothing)
            | otherwise -> pure (linId l, Just (exe, ""))

-- | 'mayFetchTool' for a found executable: its canonical path (a global
-- @yarn@ is a symlink into corepack) and its first 4 KiB. A PnP
-- pseudo-executable runs the workspace's own zipped cache through @node@,
-- which fetches nothing.
toolMayFetch :: FilePath -> IO Bool
toolMayFetch exe
  | takeFileName exe == pnpMarker = pure False
  | otherwise = do
      real <- either (\(_ :: SomeException) -> exe) id <$> try (canonicalizePath exe)
      hd <- either (\(_ :: SomeException) -> BS.empty) id
              <$> try (withBinaryFile real ReadMode (\h -> BS.hGet h 4096))
      pure (mayFetchTool real (map (toEnum . fromIntegral) (BS.unpack hd)))

-- | The CommonJS entry point of a Yarn Plug'n'Play workspace, and the marker
-- 'toolCommand' recognises a PnP pseudo-executable by.
pnpMarker :: FilePath
pnpMarker = ".pnp.cjs"

-- | Yarn Plug'n'Play workspaces have no @node_modules@ tree to find tools in:
-- packages stay zipped under @.yarn/cache@ and resolve through
-- @\<root\>/.pnp.cjs@. When that file exists (and @node@ is on PATH to run
-- the 'toolCommand' bootstrap), hand back the @.pnp.cjs@ path as the tool's
-- pseudo-executable. Whether the workspace actually depends on the tool is
-- settled by the @--version@ probe in 'detectLinters' — the bootstrap fails
-- to resolve the tool otherwise.
findYarnPnp :: FilePath -> IO (Maybe FilePath)
findYarnPnp root = do
  let pnp = root </> pnpMarker
  there <- doesFileExist pnp
  if not there
    then pure Nothing
    else do
      mnode <- findExecutable "node"
      pure (pnp <$ mnode)

-- | Translate a linter's detected "executable" into the real program + args
-- to spawn. A detected path that is a workspace's @.pnp.cjs@ (from
-- 'findYarnPnp') is not an executable at all: the tool runs through @node@
-- with a bootstrap that initialises Plug'n'Play, resolves the tool's bin
-- script inside Yarn's zipped cache, and hands over argv. Anything else runs
-- as-is.
toolCommand :: String -> FilePath -> [String] -> (FilePath, [String])
toolCommand cmd exe args
  | takeFileName exe == pnpMarker = ("node", ["-e", pnpBootstrapJs, exe, cmd] ++ args)
  | otherwise = (exe, args)

-- | The @node -e@ bootstrap 'toolCommand' runs a tool through in a Yarn PnP
-- workspace: argv is @\<pnp.cjs path\> \<tool name\> \<tool args...\>@. It
-- initialises PnP (patching the CJS loader and fs so zipped packages load),
-- registers the ESM loader when present (project configs are often @.mjs@),
-- resolves the tool's @bin@ script via its @package.json@ — requiring the
-- resolved file directly, because tools like eslint 9 no longer list their
-- bin in the package's @exports@ map — and rewrites argv so the tool sees a
-- normal @node \<bin\> \<args\>@ invocation.
pnpBootstrapJs :: String
pnpBootstrapJs = unlines
  [ "const path=require('path'),fs=require('fs');"
  , "const {register}=require('module'),{pathToFileURL}=require('url');"
  , "const pnpPath=process.argv[1],tool=process.argv[2];"
  , "const pnp=require(pnpPath);pnp.setup();"
  , "const loader=path.join(path.dirname(pnpPath),'.pnp.loader.mjs');"
  , "if(register&&fs.existsSync(loader))register(pathToFileURL(loader));"
  , "const pj=pnp.resolveRequest(tool+'/package.json',path.dirname(pnpPath)+path.sep);"
  , "let bin=require(pj).bin;if(typeof bin!=='string')bin=bin[tool];"
  , "const binPath=path.join(path.dirname(pj),bin);"
  , "process.argv=[process.argv[0],binPath,...process.argv.slice(3)];"
  , "if(binPath.endsWith('.mjs'))import(pathToFileURL(binPath).href);else require(binPath);"
  ]

-- | Run an immediate lint pass of the active document, save-time tools
-- included (used on save completion and 'EffLintNow'). No debounce.
-- | An immediate pass (save completion, 'EffLintNow'). Deliberately bypasses
-- the rate floor — the user just asked for it — but records the time so the
-- debounced path does not immediately start another.
forkLintNow :: Drv -> Editor -> IO ()
forkLintNow drv ed = case lintRequest True ed of
  Nothing  -> pure ()
  Just req -> do
    getMonotonicTime >>= writeIORef (drvLintLast drv)
    startLintRun drv req

-- | Bump the lint generation and fork a runner for this request. The new
-- generation supersedes any in-flight pass (its result is dropped).
-- | A replace job died (an IO error, or a newer replace cancelled it). Post the
-- completion message anyway: it is what clears the loading overlay, and an
-- overlay that outlives its job would leave the editor swallowing input.
replaceFailed :: Drv -> ReplaceReq -> SomeException -> IO ()
replaceFailed drv req _ =
  atomically (writeTQueue (drvSearchQ drv) (SMReplaceDone (rrOpenCount req)))

-- | Fork a supervised background job, cancelling any previous job of the same
-- kind. The job removes itself from the table when it finishes.
startJob :: Drv -> JobKind -> IO () -> IO ()
startJob drv kind act = do
  -- "Cmedit.Jobs" forks the job unmasked: a superseded job must die at once,
  -- not when it has finished (see that module's header).
  killed <- startJobIn (drvJobs drv) kind act
  bump stJobs drv
  when killed (bump stKilled drv)

-- | Cancel a running job whose result nobody wants any more.
cancelJob :: Drv -> JobKind -> IO ()
cancelJob drv kind = do
  killed <- cancelJobIn (drvJobs drv) kind
  when killed (bump stKilled drv)

------------------------------------------------------------------------------
-- Vector pictures: background parse and raster jobs (plan 0034)

-- | Start whatever the vector picture needs that is not already in flight:
-- a parse when the buffer moved past the scene ('svgParseWant'), a cell
-- raster the pure model could not afford synchronously ('vecCellWant').
-- Called at the top of every frame, so a request follows the state that is
-- about to be drawn and nothing has to remember to ask. Cheap when there is
-- nothing to do: two IORef reads.
vectorUpkeep :: Drv -> IORef Editor -> IO ()
vectorUpkeep drv editorRef = do
  ed <- readIORef editorRef
  caps <- readIORef (drvCaps drv)
  let v = drvVec drv
  -- The parse. A request no longer wanted (the document closed or switched,
  -- the picture left for its source) is cancelled, not left to run.
  pendP <- readIORef (vdrParse v)
  case svgParseWant ed of
    Just w | isNothing (edLoading ed) ->
      when (pendP /= Just w) $ do
        writeIORef (vdrParse v) (Just w)
        -- The text is handed over as a thunk over the (immutable) buffer, so
        -- joining a large document's lines happens on the job, not here.
        startSvgParse drv w (bufferToText Cmedit.TextBuffer.LF False (edBuffer ed))
    Just _ -> pure ()
    Nothing -> when (isJust pendP) $ do
      writeIORef (vdrParse v) Nothing
      cancelJob drv JSvgParse
  -- The cell raster, likewise.
  pendC <- readIORef (vdrCells v)
  case vecCellWant ed of
    Just (k, sc) ->
      when (pendC /= Just k) $ do
        writeIORef (vdrCells v) (Just k)
        startVecCells drv k sc
    Nothing -> when (isJust pendC) $ do
      writeIORef (vdrCells v) Nothing
      cancelJob drv JVecCells
  -- The overlay raster: requested here, placed by 'gfxOverlay' once it is in
  -- the cache. Whether it is in the cache is mirrored into the editor, which
  -- is what lets the renderer keep the cell picture until it is.
  pendG <- readIORef (vdrGfxReq v)
  cache <- readIORef (vdrGfx v)
  ready <- case vecGfxTarget caps (withPixelMenu ed) of
    Just (_, vk, sc, _) -> case lookup vk cache of
      Just r -> pure (isJust r)
      Nothing -> do
        when (pendG /= Just vk) $ do
          writeIORef (vdrGfxReq v) (Just vk)
          startVecGfx drv vk sc
        pure False
    Nothing -> do
      when (isJust pendG) $ do
        writeIORef (vdrGfxReq v) Nothing
        cancelJob drv JVecGfx
      pure False
  when (edVecGfxReady ed /= ready) $
    modifyIORef' editorRef (\e -> e { edVecGfxReady = ready })
  docxUpkeep drv editorRef
  pdfPageUpkeep drv editorRef caps ready
  stripUpkeep drv editorRef
  glyphUpkeep drv editorRef

-- | The select tool's characters for the page(s) on screen
-- ('pdfGlyphWant'): a second pass over the page's content, so it runs on a
-- job of its own after the picture's parse, never delaying a page turn.
glyphUpkeep :: Drv -> IORef Editor -> IO ()
glyphUpkeep drv editorRef = do
  ed <- readIORef editorRef
  let v = drvVec drv
  pend <- readIORef (vdrGlyphs v)
  parsing <- readIORef (vdrPage v)
  envs <- readIORef (vdrDocEnv v)
  case pdfGlyphWant ed of
    -- A DOCX page's characters come with its scene; this is only for a page
    -- whose scene is in but whose characters were dropped: laid out and
    -- painted again, without its pictures (they place no characters).
    Just w | isNothing parsing, pend /= Just w, Just dx <- edDocx ed ->
      case (dxModel dx, Seq.lookup (pwPage w - 1) (dxPages dx), M.lookup (pwPath w, pwEpoch w) envs) of
        (Just dm, Just cp, Just de) -> do
          let post gs = atomically (writeTQueue (drvSearchQ drv) (SMPageGlyphs w gs))
          startJob drv JPdfGlyphs $ guardJob (const (post [])) $ do
            r <- trySync $ do
              let env = deEnv de
                  (pl, _) = DLay.layoutPage env dm cp
                  gs = snd (DPaint.paintPage (docxPaintEnv dx env M.empty M.empty) dm pl)
              _ <- evaluate (forceGlyphs gs)
              pure gs
            post (either (const []) id r)
          writeIORef (vdrGlyphs v) (Just w)
        _ -> pure ()
    Just w | isNothing parsing, pend /= Just w ->
      case edPdf ed >>= \pd -> Pdf.pdfPageSource pd (pwPage w) of
        Nothing -> modifyIORef' editorRef (pdfGlyphsArrived w [])
        Just (file, dict) -> do
          let post gs = atomically (writeTQueue (drvSearchQ drv) (SMPageGlyphs w gs))
          startJob drv JPdfGlyphs $ guardJob (const (post [])) $ do
            r <- trySync $ do
              let gs = Pdf.pdfPageGlyphs file dict
              _ <- evaluate (foldl' (\acc gl -> acc + PG.pgX0 gl + fromIntegral (T.length (PG.pgText gl))) (0 :: Double) gs)
              pure gs
            post (either (const []) id r)
          writeIORef (vdrGlyphs v) (Just w)
    Just _ -> pure ()
    Nothing -> when (isJust pend) $ do
      writeIORef (vdrGlyphs v) Nothing
      cancelJob drv JPdfGlyphs

-- | The PDF fit-width layout's bands: the most wanted ones ('pdfTileWants':
-- on screen first, then below, then above) on a few job slots at once (one
-- band is 20–250 ms, and the first screen is several), each slot cancelled
-- as soon as its band falls out of the wanted window, so a fast scroll
-- never queues work for pages already left behind.
stripUpkeep :: Drv -> IORef Editor -> IO ()
stripUpkeep drv editorRef = do
  ed <- readIORef editorRef
  let v = drvVec drv
  n <- stripSlots
  slots <- readIORef (vdrTiles v)
  let wants = take (3 * n) (pdfTileWants ed)
      wantKeys = map fst wants
  forM_ (M.toList slots) $ \(slot, k) -> when (k `notElem` wantKeys) $ do
    cancelJob drv (JStripTile slot)
    modifyIORef' (vdrTiles v) (M.delete slot)
  slots' <- readIORef (vdrTiles v)
  let inflight = M.elems slots'
      free = [ i | i <- [0 .. n - 1], M.notMember i slots' ]
      todo = [ w | w@(k, _) <- wants, k `notElem` inflight ]
  forM_ (zip free todo) $ \(slot, (k, sc)) -> startStripTile drv slot k sc

-- | Band jobs that may run at once: the capabilities beside the UI thread's,
-- at most three.
stripSlots :: IO Int
stripSlots = do
  c <- getNumCapabilities
  pure (max 1 (min 3 (c - 1)))

-- | Rasterise one band off the event-loop thread, its RGBA forced (and,
-- for a remote kitty that takes compressed payloads, compressed) here.
startStripTile :: Drv -> Int -> TileKey -> Scene -> IO ()
startStripTile drv slot k sc = do
  let v = drvVec drv
      post r = atomically (writeTQueue (drvSearchQ drv) (SMStripTile k (fmap fst r) (maybe False snd r)))
  startJob drv (JStripTile slot) $ guardJob (const (post Nothing)) $ do
    caps <- readIORef (drvCaps drv)
    r <- trySync $ case St.renderTile vecBudget sc k of
      Nothing -> pure Nothing
      Just (tb, st) -> do
        _ <- evaluate (BS.length (tbRGBA tb))
        z <- if tcKittyGfx caps && not (tcKittyShm caps) && tcKittyZlib caps && BS.length (tbRGBA tb) >= 16384
               then case zlibCompressFast (tbRGBA tb) of
                      Just zb -> Just <$> evaluate zb
                      Nothing -> pure Nothing
               else pure Nothing
        pure (Just (tb { tbZlib = z }, rsExhausted st))
    post (either (const Nothing) id r)
  modifyIORef' (vdrTiles v) (M.insert slot k)

-- | The folder view's thumbnails (plan 0047): keep a few jobs making the
-- ones the visible tiles (then the next screenful) still lack, cancelling a
-- job whose tile has scrolled away or whose folder was left. A thumbnail is
-- made at the tile's picture box, padded to it, and posted as 'SMDirThumb'.
dirUpkeep :: Drv -> IORef Editor -> IO ()
dirUpkeep drv editorRef = do
  ed <- readIORef editorRef
  let dd = drvDir drv
  wants <- dirThumbWants dd ed
  slots <- readIORef (ddInFlight dd)
  n <- stripSlots
  -- (a running job stays wanted while its key is still among the tiles)
  let showing = case edDirView ed of
        Just dv -> let g = dirGrid ed dv
                       (cw, ch) = grCellPx g
                       bw = grIconW g * cw; bh = grIconH g * ch
                   in [ (dePath e, fromMaybe (-1) (deSize e), bw, bh)
                      | e <- foldr (:) [] (Seq.take (3 * grCols g * grRows g) (Seq.drop (dvTop dv * grCols g) (dvShown dv))) ]
        Nothing -> []
  forM_ (M.toList slots) $ \(slot, k) -> when (k `notElem` showing) $ do
    cancelJob drv (JDirThumb slot)
    modifyIORef' (ddInFlight dd) (M.delete slot)
  slots' <- readIORef (ddInFlight dd)
  let free = [ i | i <- [0 .. n - 1], M.notMember i slots' ]
      -- WebP, JPEG XL and GIF have no reduced decode: a large one costs a
      -- second and a full-size picture's memory, so one at a time.
      heavyBusy = any (\(p, _, _, _) -> heavyThumb p) (M.elems slots')
      -- (not 'previewEnv': the parsed PDF Quick Look keeps is its own, and
      -- a thumbnail job must neither use it nor clear it from its thread)
      env = previewEnvFor (vdrFonts (drvVec drv))
      pick _ [] = []
      pick busy (w@((p, _, _, _), _) : ws)
        | heavyThumb p = if busy then pick busy ws else w : pick True ws
        | otherwise = w : pick busy ws
  forM_ (zip free (pick heavyBusy wants)) $ \(slot, (k@(_, _, bw, bh), path)) -> do
    let post r = atomically (writeTQueue (drvSearchQ drv) (SMDirThumb k r))
    modifyIORef' (ddInFlight dd) (M.insert slot k)
    startJob drv (JDirThumb slot) $ guardJob (const (post Nothing)) $ do
      -- documents (plan 0050, section 4a): a page, a cover, a package's
      -- preview, a text file's mini page; pictures as before
      r <- if docThumbable path then docThumbnail env bw bh path else thumbnailFile bw bh path
      case r of
        Right th -> do
          let bytes = padCentre (thW th) (thH th) bw bh (thRGBA th)
          _ <- evaluate (BS.length bytes)
          post (Just bytes)
        Left _ -> post Nothing

-- | A thumbnail whose decode is a full one, or a document page that is
-- parsed and drawn (see 'dirUpkeep').
heavyThumb :: FilePath -> Bool
heavyThumb p = T.unpack (T.toLower (T.pack (takeExtension p))) `elem` [".webp", ".jxl", ".gif"]
               || heavyDocThumb p

------------------------------------------------------------------------------
-- Quick Look and document thumbnails (plan 0050, section 4a)

-- | Quick Look's half of the upkeep: when the panel lacks the answer for
-- what it wants ('quickLookWant'), serve it from the cache or start the
-- job (the one in flight for something else is cancelled); a job nobody
-- wants any more is cancelled.
quickLookUpkeep :: Drv -> IORef Editor -> IO ()
quickLookUpkeep drv editorRef = do
  ed <- readIORef editorRef
  let dd = drvDir drv
      want = quickLookWant ed
      have = fmap qrWant (edQuickLook ed >>= qlResult)
  -- answers and the parsed PDF live as long as their session (a closed
  -- panel keeps nothing: up to 64 MB of pictures could not be hit again)
  qlSession dd (qlGen . fst <$> activeQuickLook ed)
  flight <- readIORef (ddQLFlight dd)
  case want of
    Just w | have /= Just w -> do
      hit <- qlCached dd w
      case hit of
        Just (r, _) -> do
          when (isJust flight) $ do
            writeIORef (ddQLFlight dd) Nothing
            cancelJob drv JQuickLook
          modifyIORef' editorRef (quickLookLanded r)
        Nothing | flight == Just w -> pure ()
                | otherwise -> do
          let post (r, px) = atomically (writeTQueue (drvSearchQ drv) (SMQuickLook w r px))
              env = previewEnv drv
          startJob drv JQuickLook $ guardJob (\e -> post (failed w e, Nothing)) $ do
            res <- quickLookLoad env w
            post res
          writeIORef (ddQLFlight dd) $! Just w
    _ -> when (isJust flight) $ do
      writeIORef (ddQLFlight dd) Nothing
      cancelJob drv JQuickLook
      -- the job may have kept its parsed PDF between the session check
      -- above and the kill; it is dead now, so this check is the last word
      qlSession dd (qlGen . fst <$> activeQuickLook ed)
  where
    failed w e = QLResult w (QL.QBError (T.pack ("Cannot preview: " ++ e))) [] Nothing Nothing Nothing

-- | What the preview loaders borrow from the driver ("Cmedit.Preview").
previewEnv :: Drv -> PreviewEnv
previewEnv drv = (previewEnvFor (vdrFonts (drvVec drv))) { pePdfKeep = Just (ddQLPdf (drvDir drv)) }

-- | 'previewEnv' over a font provider (the tests make their own).
previewEnvFor :: FontProvider -> PreviewEnv
previewEnvFor fp = PreviewEnv
  { peArchive = ArchiveOpener (\budget path body -> do
      d <- archiveDir path
      case d of
        Left e -> pure (Left e)
        Right (_, _, es) -> withArchive budget path es (body (map Z.zeName es)))
  , pePdfFonts = \needs -> do
      mfiles <- providerFiles 3000000 fp
      case mfiles of
        Nothing -> pure []
        Just files -> do
          got <- forM needs (\q -> (,) q <$> fontFor fp files q)
          pure [ (q, f) | (q, Just f) <- got ]
  , peDocxPage = docxFirstPage fp
  , peDocText = docPreviewText
  , pePdfKeep = Nothing
  }

-- | A Word document's first page, laid out and painted as the page view
-- would (its fonts through the provider, its pictures decoded), for a
-- thumbnail or Quick Look. Bounded by the page view's own caps.
docxFirstPage :: FontProvider -> FilePath -> IO (Either String Scene)
docxFirstPage fp path = do
  mt <- fileMtimeSync path
  pm <- readDocxModelIn path mt
  case pm of
    Left e -> pure (Left e)
    Right (dm, fonts, members) -> do
      (de, _, _, _) <- buildDocEnv fp members dm fonts
      let env = deEnv de
          (pl, _) = DLay.layoutPage env dm (DLay.initialPageStart dm)
      (images, svgs, _) <- decodePageImagesIn path (deMembers de) (DL.pageImages pl)
      let penv = DL.PaintEnv
            { DL.peEnv = env
            , DL.peImage = \r -> M.lookup (DM.imPart r) images
            , DL.peSvg = \r -> DM.imSvgPart r >>= \p -> M.lookup p svgs
            , DL.peTotalPages = Nothing
            , DL.peSectPages = const Nothing }
          (sc, _) = DPaint.paintPage penv dm pl
      _ <- measureScene sc
      pure (Right sc)

-- | What a document's reading view shows, as text for Quick Look: through
-- 'classifyFileWith', like the workspace search's document text, so the
-- preview is the view's own text.
docPreviewText :: FilePath -> IO (Either String DocPreview)
docPreviewText path = do
  o <- trySync (classifyFileWith False path)
  pure $ case o of
    Left e -> Left (takeWhile (/= '\n') (show e))
    Right out -> case out of
      OutDoc _ rd -> paras rd
      OutDocx _ rd _ _ _ -> paras rd
      OutPdf _ pd -> Right (DocParas (T.lines (Pdf.pdfPlainText pd)) [])
      OutBook _ wb -> case Seq.lookup 0 (wbSheets wb) of
        Nothing -> Left "this workbook has no sheets"
        Just v ->
          let nr = min 200 (Csv.nRows v); nc = min 40 (Csv.nCols v)
              rows = [ [ Csv.cellAt r c v | c <- [0 .. nc - 1] ] | r <- [0 .. nr - 1] ]
              n = Xlsx.wbCount wb
              name = fromMaybe T.empty (Seq.lookup 0 (wbNames wb))
          in Right (DocTable rows ([ "sheet 1 of " <> T.pack (show n) | n > 1 ]
                                   ++ [ "\x201c" <> name <> "\x201d" | not (T.null name) ]
                                   ++ [ T.pack (show (Csv.nRows v)) <> " rows" ]))
      OutText p lr | isRtfPath p -> paras (Rtf.mkRtfDoc 0 (bufLines (lrBuffer lr)))
      OutError e -> Left e
      _ -> Left "no reading view for this file"
  where
    paras rd = Right (DocParas (take 2000 (T.lines (Rtf.rtfPlainText rd)))
                               [T.pack (show (Rtf.rtfParCount rd) ++ " paragraphs")])

-- | The bitmap image view's half of the upkeep: a finer decode of a reduced
-- JPEG when the view needs one ('imageRefineWant'), unless that request is
-- already in flight; a request no longer wanted (the document went
-- inactive, closed or was reverted, or the zoom came back) is cancelled.
-- While it runs, the coarse picture (and its placement) stays on screen.
imageUpkeep :: Drv -> IORef Editor -> IO ()
imageUpkeep drv editorRef = do
  ed <- readIORef editorRef
  pend <- readIORef (drvImgDecode drv)
  case imageRefineWant ed of
    Just w -> when (pend /= Just w) (startImgDecode drv w)
    Nothing -> when (isJust pend) $ do
      writeIORef (drvImgDecode drv) Nothing
      cancelJob drv JImgDecode

-- | Re-read a JPEG and decode it at the finer scale a zoom asked for, off
-- the event-loop thread, the pixels forced here. The view holds no bytes,
-- hence the re-read, and the re-read is also the check that the file still
-- holds the picture it was opened from: a file whose mtime is not the one
-- the picture was opened with (checked before the read and again after it,
-- so a write in between is caught too) or whose frame size differs is
-- refused, and the model then stays at its scale ('imageRedecoded'). The
-- in-flight marker is written only once the job has started.
startImgDecode :: Drv -> ImgWant -> IO ()
startImgDecode drv w = do
  let post res = atomically (writeTQueue (drvSearchQ drv) (SMImgDecoded w res))
      changed = Left "the file has changed since it was opened"
  startJob drv JImgDecode $ guardJob (post . Left) $ do
    r <- trySync $ do
      mt0 <- fileMtimeSync (iwPath w)
      if mt0 /= iwMtime w then pure changed else do
        bs <- BS.readFile (iwPath w)
        mt1 <- fileMtimeSync (iwPath w)
        if mt1 /= iwMtime w || jpegDims bs /= Just (iwFull w)
          then pure changed
          else case decodeJPEGScaled (iwDen w) bs of
            Left e -> pure (Left e)
            Right img -> Right <$> evaluate img   -- strict fields: the pixels are built here
    post (either (Left . takeWhile (/= '\n') . show) id r)
  writeIORef (drvImgDecode drv) (Just w)

-- | The PDF page view's half of 'vectorUpkeep': the current page's scene,
-- then, once everything for it is settled, the neighbours' (prefetch) and
-- the next page's overlay raster, so PgDn lands on a picture already made.
-- Every request not wanted any more is cancelled, and a prefetch that the
-- user has just turned to is promoted rather than started again.
pdfPageUpkeep :: Drv -> IORef Editor -> TermCaps -> Bool -> IO ()
pdfPageUpkeep drv editorRef caps gfxReady = do
  ed <- readIORef editorRef
  let v = drvVec drv
  pendP <- readIORef (vdrPage v)
  pendF <- readIORef (vdrPrefetch v)
  -- The current page.
  let want = pdfPageWant ed
  case want of
    Just w
      | pendF == Just w -> pure ()      -- the prefetch already under way is this page
      | pendP /= Just w -> startPageParse drv JPageRender (vdrPage v) w ed
      | otherwise -> pure ()
    Nothing -> when (isJust pendP) $ do
      writeIORef (vdrPage v) Nothing
      cancelJob drv JPageRender
  -- Current-page work comes first. While any of it is pending (the page's
  -- parse, its cell raster, its overlay) a prefetch is cancelled, not merely
  -- not started: with few capabilities a prefetch competing for the CPU
  -- would delay the page on screen. A prefetch that /is/ the current page
  -- (just turned to) is the current page's work and keeps running.
  pendP' <- readIORef (vdrPage v)
  pendC <- readIORef (vdrCells v)
  pendG <- readIORef (vdrGfxReq v)
  let promoted = isJust pendF && pendF == want
      busy = isJust pendP' || isJust pendC || isJust pendG || promoted
             || (imageOverlayWanted ed && not gfxReady)
             || (pageStripOn ed && not (stripScreenReady ed))
      stillWanted w = case edPageView ed of
        Just pv -> pageViewOn ed && edPath ed == Just (pwPath w) && pvEpoch pv == pwEpoch w
                     && pdfPageNear ed (pwPage w)
                     && isNothing (lookup (pwPage w) (pvScenes pv))
        Nothing -> False
  case pendF of
    Just w | not promoted && (busy || not (stillWanted w)) -> do
      writeIORef (vdrPrefetch v) Nothing
      cancelJob drv JPagePrefetch
    _ -> pure ()
  pendF' <- readIORef (vdrPrefetch v)
  when (not busy && isNothing pendF') $ case pdfPrefetchWant ed of
    Just w -> startPageParse drv JPagePrefetch (vdrPrefetch v) w ed
    Nothing -> pure ()
  -- The next page's overlay, at exactly the key the turn will look up:
  -- computed from the cached scene and the current placement geometry
  -- ('pdfNextPageFit'), never by simulating the turn (which ran the next
  -- page's synchronous cell raster on every frame).
  pendGP <- readIORef (vdrGfxPre v)
  cache <- readIORef (vdrGfx v)
  let next = do
        (sid, sc, crop@(_, _, cw, ch)) <- pdfNextPageFit ed
        key <- wantGfx caps ed
        let cellPx = case gkPx key of (0, 0) -> (8, 16); p -> p
            (_, _, _, _, pxW, pxH) = gfxFitVector (gkKind key) cellPx (gkGeom key) (cw, ch)
        pure (VecKey sid crop pxW pxH, sc)
  case next of
    Just (vk, sc) | not busy, gfxReady, isNothing (lookup vk cache) ->
      when (pendGP /= Just vk) $ do
        writeIORef (vdrGfxPre v) (Just vk)
        startVecGfxPre drv vk sc
    Just (vk, _) | not busy, pendGP == Just vk -> pure ()
    _ -> when (isJust pendGP) $ do
      writeIORef (vdrGfxPre v) Nothing
      cancelJob drv JVecGfxPrefetch

-- | The shortest gap between two page turns by the wheel.
wheelPageGapS :: Double
wheelPageGapS = 0.12

-- | Would this mouse event turn a PDF page (see 'handlePdfPageKey')?
wheelTurnsPage :: MouseEvent -> Editor -> Bool
wheelTurnsPage me ed =
  (meButton me == MBWheelUp || meButton me == MBWheelDown)
    && pageViewOn ed && edFocus ed == FEdit && not (modCtrl (meMods me))
    && maybe False (isNothing . idCrop) (activePicture ed)

-- | Run a job's body, and if it dies of an asynchronous exception other than
-- a kill (a stack or heap overflow), report that through @failed@ so the
-- request's in-flight marker is cleared and the failure shown; otherwise the
-- view would wait for that result forever. A kill (a newer request, a
-- cancellation) is let through: nobody is waiting for that result.
guardJob :: (String -> IO ()) -> IO () -> IO ()
guardJob failed body = body `catch` \(e :: SomeException) ->
  case fromException e of
    Just ThreadKilled -> throwIO e
    _ -> failed (takeWhile (/= '\n') (show e))

-- | Render one PDF page to a scene off the event-loop thread: the pure
-- pre-pass lists the substitute fonts the page needs ('pageFontNeeds'),
-- they are loaded through the font provider (waiting up to 3 s for the
-- startup discovery), and only then is the pure 'renderPage' called. The
-- scene is forced here, so no lazily built path is evaluated on the UI
-- thread. The in-flight marker is written only once a job has started; a
-- page with no dictionary is answered at once with a failure.
startPageParse :: Drv -> JobKind -> IORef (Maybe PageWant) -> PageWant -> Editor -> IO ()
startPageParse drv kind marker w ed | isJust (edDocx ed) = startDocxPage drv kind marker w ed
startPageParse drv kind marker w ed = case edPdf ed >>= \pd -> Pdf.pdfPageSource pd (pwPage w) of
  Nothing -> atomically (writeTQueue (drvSearchQ drv) (SMPageParsed w 0 False (Left "the page is missing from the file")))
  Just (file, dict) -> do
    let v = drvVec drv
        post sid fl res = atomically (writeTQueue (drvSearchQ drv) (SMPageParsed w sid fl res))
    startJob drv kind $ guardJob (post 0 False . Left) $ do
      r <- trySync $ do
        let (needs, fu1) = PR.pageFontNeeds file PO.fuelDefault dict
        (fonts, fontless) <- if null needs then pure ([], False) else do
          mfiles <- providerFiles 3000000 (vdrFonts v)
          case mfiles of
            Nothing -> pure ([], True)
            Just files -> do
              got <- forM needs (\q -> (,) q <$> fontFor (vdrFonts v) files q)
              pure ([ (q, f) | (q, Just f) <- got ], False)
        let env = PR.defaultRenderEnv { PR.reFonts = \q -> lookup q fonts, PR.reAnnotations = True }
            (sc, _) = PR.renderPage env file fu1 dict
        sz <- measureScene sc
        pure ((sc, sz, scNotes sc), fontless)
      sid <- atomicModifyIORef' (vdrSceneGen v) (\n -> (n + 1, n + 1))
      let (res, fl) = case r of
            Left e -> (Left (takeWhile (/= '\n') (show e)), False)
            Right (x, f) -> (Right x, f)
      post sid fl res
    writeIORef marker (Just w)

------------------------------------------------------------------------------
-- DOCX page view: the layout job and the page jobs (plan 0043 §5.2)
--
-- The driver is where a Word document's pages come from. The parser, the
-- shaper, the typesetter and the painter are pure ("Cmedit.DocxParse",
-- "Cmedit.TextShape", "Cmedit.DocLayout", "Cmedit.DocPaint"); this reads the
-- archive, loads the fonts, decodes the pictures and runs them on jobs. Two
-- kinds: one pagination per document in flight ('JDocLayout'), streaming
-- checkpoints into the editor, and the page jobs the PDF page view already
-- has ('JPageRender', 'JPagePrefetch', the glyph job), which for a DOCX lay
-- out one page from its checkpoint and paint it.

-- | The DOCX half of 'vectorUpkeep': evict every layout environment whose
-- model the editor no longer holds, and keep the active document's
-- pagination running while it is wanted ('docxLayoutWant'): started when
-- the want appears or changes, cancelled when it goes (a document switch, so
-- the job of a document nobody is looking at stops; coming back starts one
-- that resumes from the last checkpoint).
docxUpkeep :: Drv -> IORef Editor -> IO ()
docxUpkeep drv editorRef = do
  ed <- readIORef editorRef
  let v = drvVec drv
      live = Set.fromList (docxLiveEnvs ed)
  envs <- readIORef (vdrDocEnv v)
  when (any (`Set.notMember` live) (M.keys envs)) $
    writeIORef (vdrDocEnv v) $! M.filterWithKey (\k _ -> Set.member k live) envs
  pend <- readIORef (vdrDocLayout v)
  case docxLayoutWant ed of
    Just w | pend /= Just w -> startDocLayout drv w ed
    Just _ -> pure ()
    Nothing -> when (isJust pend) $ do
      writeIORef (vdrDocLayout v) Nothing
      cancelJob drv JDocLayout

-- | How many DOCX views 'vdrViewMemo' remembers.
viewMemoMax :: Int
viewMemoMax = 16

trimMemo :: M.Map FilePath a -> M.Map FilePath a
trimMemo m = if M.size m >= viewMemoMax then M.empty else m

-- | How often the pagination posts its checkpoints, after the first page
-- (which is posted at once, so page 1 shows without waiting for the rest).
docxBatchPages :: Int
docxBatchPages = 10

-- | The words every DOCX job refuses a changed file with.
docxChangedMsg :: String
docxChangedMsg = "the file has changed on disk \x2014 Revert to reload"

-- Is the file still the one the document view was read from?
docxSameFile :: FilePath -> Maybe DiskTime -> IO Bool
docxSameFile path mt = (== mt) <$> fileMtimeSync path

-- | 'Cmedit.TextBuffer.fileMtime' for the jobs: a stat that fails is
-- 'Nothing', but an asynchronous exception (the job being cancelled) is
-- re-thrown, so a cancelled job dies instead of concluding "changed on disk".
fileMtimeSync :: FilePath -> IO (Maybe DiskTime)
fileMtimeSync path = either (const Nothing) Just <$> trySync (getModificationTime path)

-- | Start (or restart) a DOCX's pagination: check the file, parse the package
-- unless the model is in memory, load the faces and build the layout
-- environment unless that is in memory too, then unfold 'DLay.layoutPage'
-- from the last checkpoint the view has (from page 1 when it has none). The
-- in-flight marker is written once the job has started.
startDocLayout :: Drv -> DocWant -> Editor -> IO ()
startDocLayout drv w ed = case edDocx ed of
  Nothing -> pure ()
  Just dx -> do
    let v = drvVec drv
        post m = atomically (writeTQueue (drvSearchQ drv) m)
        path = dwPath w
        have = Seq.length (dxPages dx)
        lastCp = Seq.lookup (have - 1) (dxPages dx)
    envs <- readIORef (vdrDocEnv v)
    let cached = (,) <$> dxModel dx <*> M.lookup (path, dwEpoch w) envs
    startJob drv JDocLayout $ guardJob (post . SMDocFailed w) $ do
      r <- trySync $ do
        same <- docxSameFile path (dxMtime dx)
        if not same then pure (Left docxChangedMsg) else do
          got <- case cached of
            Just (dm, de) -> pure (Right (dm, deEnv de))
            Nothing -> do
              pm <- case dxModel dx of
                Just dm -> fmap (\(fonts, mem) -> (dm, fonts, mem)) <$> readDocxFonts path (dxMtime dx) dm
                Nothing -> readDocxModelIn path (dxMtime dx)
              case pm of
                Left e -> pure (Left e)
                Right (dm, fonts, members) -> do
                  (de, fontless, notes, faceBytes) <- buildDocEnv (vdrFonts v) members dm fonts
                  -- the whole-model walk and the notes on this thread, not the UI's
                  !totals <- evaluate (docUsesTotals dm)
                  let allNotes = DM.dmNotes dm ++ notes
                  _ <- evaluate (sum (map length allNotes))
                  post (SMDocParsed w de (DocxParsed dm fontless totals allNotes faceBytes))
                  pure (Right (dm, deEnv de))
          case got of
            Left e -> pure (Left e)
            Right (dm, env) -> do
              docxPaginate post w env dm have lastCp
              pure (Right ())
      case r of
        Left e -> post (SMDocFailed w (takeWhile (/= '\n') (show e)))
        Right (Left msg) -> post (SMDocFailed w msg)
        Right (Right ()) -> pure ()
    -- (forced: an unevaluated want holds the editor it was computed from)
    writeIORef (vdrDocLayout v) $! Just $! w

-- | The unfold of the layout, posting checkpoints: the first page's at once
-- (and, for a fresh document, the first page itself, which needs no layout),
-- then every 'docxBatchPages' pages, each forced before it is posted (the
-- contract's strictness rule: a checkpoint that crossed to the UI thread as a
-- thunk would be computed there). The editor appends only checkpoints that
-- advance; this loop stops at the first that does not, and at the page cap.
docxPaginate :: (SearchMsg -> IO ()) -> DocWant -> DL.LayoutEnv -> DM.DocModel -> Int -> Maybe DL.PageStart -> IO ()
docxPaginate post w env dm have lastCp = case lastCp of
  Nothing -> do
    let p1 = DLay.initialPageStart dm
    _ <- evaluate (p1 == p1)
    post (SMDocPaged w 0 [p1] False)
    go 1 p1 [] 0
  Just cp -> go have cp [] 0
  where
    cap = DL.lcMaxPages (DL.leCaps env)
    -- @n@: checkpoints the editor has (or has been posted); @acc@: the batch
    -- being built (reversed), @k@ its length
    go :: Int -> DL.PageStart -> [DL.PageStart] -> Int -> IO ()
    go !n !cp acc !k = do
      let nxt = snd (DLay.layoutPage env dm cp)
      case nxt of
        Just c | DL.pageStartAdvances cp c, DL.psPage c <= cap -> do
          _ <- evaluate (c == c)
          let acc' = c : acc
              k' = k + 1
              -- the second page's checkpoint goes out at once too: with it,
              -- page 1 is known not to be the last
              flush = k' >= docxBatchPages || n == 1
          if flush
            then post (SMDocPaged w n (reverse acc') False) >> go (n + k') c [] 0
            else go n c acc' k'
        -- the end (or a layout that broke its progress contract, which
        -- the editor notes; or the page cap)
        _ -> post (SMDocPaged w n (reverse acc) True)

-- | Read a DOCX's parts and parse them (plan 0043 §3.13): the members
-- 'DParse.docxPartsToRead' lists, in its order, each under
-- 'Z.maxMemberBytes' (the reader's own cap) and all of them under
-- 'DM.maxDocXmlBytes', stopping at the first that would pass it; then the
-- embedded fonts the model names, under 'DM.maxEmbeddedFonts' and
-- 'DM.maxEmbeddedFontBytes', de-obfuscated. The file's mtime is checked again
-- after the reads, so a write in the middle is caught. The model is forced
-- here, on the job.
readDocxModel :: FilePath -> Maybe DiskTime -> IO (Either String (DM.DocModel, [(DM.EmbeddedFont, BS.ByteString)]))
readDocxModel path mt = fmap (\(dm, fonts, _) -> (dm, fonts)) <$> readDocxModelIn path mt

-- | 'readDocxModel', with the archive entries of the members the model names
-- ('modelMembers'), for the layout environment to keep.
readDocxModelIn :: FilePath -> Maybe DiskTime -> IO (Either String (DM.DocModel, [(DM.EmbeddedFont, BS.ByteString)], M.Map T.Text Z.ZipEntry))
readDocxModelIn path mt = do
  d <- archiveDir path
  case d of
    Left e -> pure (Left e)
    Right (_, _, es) -> do
      let names = map Z.zeName es
          idx = entryIndex es
          budget = 2 * toInteger (DM.maxDocXmlBytes + DM.maxEmbeddedFontBytes) + 16 * 1024 * 1024
      r <- withArchiveIdx budget path idx $ \get -> do
        let readParts !_ !_ acc [] = pure acc
            readParts !total !count acc (nm : rest)
              | M.member nm acc = readParts total count acc rest   -- (already read)
              | count >= DM.maxDocParts = pure acc
              | otherwise = do
                  e <- get nm
                  case e of
                    Right bs | total + BS.length bs <= DM.maxDocXmlBytes ->
                      readParts (total + BS.length bs) (count + 1) (M.insert nm bs acc) rest
                    Right _ -> pure acc             -- the aggregate cap: stop here
                    Left _ -> readParts total (count + 1) acc rest
            lower = T.toLower . T.dropWhile (== '/')
        -- The content types and the package relationships are read first;
        -- with them in hand the rest of the order is the resolver's
        -- ('DParse.docxPartsToReadWith'), so a body by another name (and no
        -- relationships of its own) is ranked as the body. They are tried
        -- under their usual spelling (a lookup in the reader's index) and
        -- looked for case-insensitively only if absent: ranking every member
        -- just to find the top two cost 0.6 s on a 400 000-member archive.
        first0 <- readParts 0 (0 :: Int) M.empty ["[Content_Types].xml", "_rels/.rels"]
        first <- if M.size first0 == 2 then pure first0
                 else readParts 0 (0 :: Int) first0
                        (take 2 [ n | n <- names, lower n `elem` ["[content_types].xml", "_rels/.rels"] ])
        let firstOf l = listToMaybe [ bs | (n, bs) <- M.toList first, lower n == l ]
            used0 = sum (map BS.length (M.elems first))
            order = DParse.docxPartsToReadWith names (firstOf "_rels/.rels") (firstOf "[content_types].xml")
        parts <- readParts used0 (M.size first) first order
        let pkg = DParse.Package { DParse.pkgMembers = names, DParse.pkgRead = \n -> M.lookup n parts }
            dm = DParse.parseDocx pkg
        _ <- evaluate (DM.forceDocModel dm)
        fonts <- readEmbeddedFonts get dm
        let !members = modelMembers idx dm
        pure (dm, fonts, members)
      same <- docxSameFile path mt
      pure $ if not same then Left docxChangedMsg else r

-- | The archive entries of the members a model names: every picture (raster
-- and SVG) of every story, and every embedded font.
modelMembers :: M.Map T.Text Z.ZipEntry -> DM.DocModel -> M.Map T.Text Z.ZipEntry
modelMembers idx dm =
  let stories = DM.dmBlocks dm : IM.elems (DM.dmHdrFtrs dm) ++ IM.elems (DM.dmFootnotes dm) ++ IM.elems (DM.dmEndnotes dm)
      refs = concatMap DM.storyImages stories
      wanted = Set.fromList ([ DM.imPart r | r <- refs ] ++ [ p | r <- refs, Just p <- [DM.imSvgPart r] ]
                             ++ map DM.efPart (DM.dmEmbedded dm))
  in M.restrictKeys idx wanted

-- | The embedded fonts a model names, read, de-obfuscated, under
-- 'DM.maxEmbeddedFonts' and 'DM.maxEmbeddedFontBytes'.
readEmbeddedFonts :: MemberReader -> DM.DocModel -> IO [(DM.EmbeddedFont, BS.ByteString)]
readEmbeddedFonts get dm = go 0 [] (take DM.maxEmbeddedFonts (DM.dmEmbedded dm))
  where
    go :: Int -> [(DM.EmbeddedFont, BS.ByteString)] -> [DM.EmbeddedFont] -> IO [(DM.EmbeddedFont, BS.ByteString)]
    go !_ acc [] = pure (reverse acc)
    go !total acc (ef : rest) = do
      e <- get (DM.efPart ef)
      case e >>= maybe (Left "") Right . Opc.deobfuscateFont (DM.efKey ef) of
        Right bs | total + BS.length bs <= DM.maxEmbeddedFontBytes ->
          go (total + BS.length bs) ((ef, bs) : acc) rest
        _ -> go total acc rest

-- | Just the embedded fonts of a model already in memory, for a layout
-- environment rebuilt under a new epoch (a re-pagination keeps the model,
-- not the environment; without its embedded faces the second pagination
-- would lay out in substitutes). The mtime is checked after the reads.
readDocxFonts :: FilePath -> Maybe DiskTime -> DM.DocModel -> IO (Either String ([(DM.EmbeddedFont, BS.ByteString)], M.Map T.Text Z.ZipEntry))
readDocxFonts path mt dm = do
  -- (the directory is listed again here: the environment that held the
  -- members is the one being replaced)
  d <- archiveDir path
  case d of
    Left e -> pure (Left e)
    Right (_, _, es) -> do
      let members = modelMembers (entryIndex es) dm
      r <- if null (DM.dmEmbedded dm) then pure (Right [])
           else withArchiveIdx (2 * toInteger DM.maxEmbeddedFontBytes + 1024 * 1024) path members (\get -> readEmbeddedFonts get dm)
      same <- docxSameFile path mt
      pure $ if not same then Left docxChangedMsg else fmap (\fs -> (fs, members)) r

-- | The faces a document's text needs ('TS.docFaceNeeds'), loaded and
-- arranged into its 'TS.FaceTable', and the layout environment over it.
--
-- Each key's chain is its own face first (an embedded font of that family
-- and style, then the substitutes 'TS.faceRequests' lists, through the
-- provider), then a fallback for each kind of character the key's text has
-- and that face may lack (CJK, mathematics, symbols and other scripts), each
-- only where 'TS.CharNeeds' says so. Every combination of (program,
-- synthetic bold, synthetic italic, symbol font) gets its own 'TS.FaceId'
-- from the provider's key space. The per-document caps count font programs:
-- past 'TS.maxDocFaces' or 'TS.maxDocFaceBytes', a key gets only what is
-- already loaded, and a note says so. The table's version is 0 when font
-- discovery had not finished (the pagination is redone when it has).
buildDocEnv :: FontProvider -> M.Map T.Text Z.ZipEntry -> DM.DocModel -> [(DM.EmbeddedFont, BS.ByteString)] -> IO (DocEnv, Bool, [String], Int)
buildDocEnv fp members dm embedded = do
  mfiles <- providerFiles 5000000 fp
  let files = fromMaybe [] mfiles
      fontless = isNothing mfiles
  -- embedded programs, each with a program key of its own
  emb <- fmap concat $ forM embedded $ \(ef, bs) -> case parseFont bs of
    Right f -> do
      mk <- allocFaceKey fp
      pure [ (ef, (k, f, BS.length bs)) | Just k <- [mk] ]
    Left _ -> pure []
  st <- newIORef (FaceBuild IM.empty M.empty M.empty IM.empty 0 [])
  let -- register one face of one program; Nothing past the caps
      face :: TS.FaceKey -> Bool -> (Int, Font, Int) -> IO (Maybe TS.FaceId)
      face key own (prog, f, bytes) = do
        b <- readIORef st
        let isNew = IM.notMember prog (fbPrograms b)
            overCap = isNew && (IM.size (fbPrograms b) >= TS.maxDocFaces || fbBytes b + bytes > TS.maxDocFaceBytes)
        if overCap
          then do
            modifyIORef' st (\x -> x { fbNotes = addNote "font limit reached: some text uses a fallback face" (fbNotes x) })
            pure Nothing
          else do
            let fam = T.toLower (T.strip (fontFamily f))
                substitute = not own || fam /= TS.fkFamily key
                sb = TS.fkBold key && not (fontBold f || fontWeight f >= 600)
                si = TS.fkItalic key && not (fontItalic f || abs (fontItalicAngle f) > 0.5)
                sym = if substitute then FS.symbolFontOf (TS.fkFamily key) else Nothing
                combo = (prog, sb, si, fmap show sym)
            case M.lookup combo (fbIds b) of
              Just fid -> pure (Just fid)
              Nothing -> do
                mk <- allocFaceKey fp
                case mk of
                  Nothing -> pure Nothing
                  Just k -> do
                    let fid = TS.FaceId k
                        df = TS.DocFace { TS.dfId = fid, TS.dfFont = f, TS.dfProgram = prog
                                        , TS.dfSubstitute = substitute, TS.dfSynthBold = sb
                                        , TS.dfSynthItalic = si, TS.dfSymbols = sym, TS.dfBytes = bytes }
                    modifyIORef' st $ \x -> x
                      { fbFaces = IM.insert k df (fbFaces x)
                      , fbIds = M.insert combo fid (fbIds x)
                      , fbPrograms = IM.insert prog bytes (fbPrograms x)
                      , fbBytes = if isNew then fbBytes x + bytes else fbBytes x }
                    pure (Just fid)
      -- a system face: the provider's key is the program
      sysFace key mf = case mf of
        Just (prog, f) -> face key False (prog, f, estFontBytes f)
        Nothing -> pure Nothing
      firstJustM [] = pure Nothing
      firstJustM (a : as) = a >>= maybe (firstJustM as) (pure . Just)
      ownFace key = case [ x | (ef, x) <- emb, TS.mkFaceKey (DM.efFamily ef) (DM.efBold ef) (DM.efItalic ef) == key ]
                      ++ [ x | (ef, x) <- emb, T.toLower (T.strip (DM.efFamily ef)) == TS.fkFamily key ] of
        (x : _) -> face key True x
        [] -> if null files then pure Nothing
              else firstJustM [ fontFor fp files q >>= sysFace key | q <- TS.faceRequests dm key ]
      classes needs = [ (c, probe) | (n, c, probe) <- [ (TS.needCJK, FS.ClsCJKSans, Just '\x4E2D')
                                                    , (TS.needMath, FS.ClsMath, Just '\x2211')
                                                    , (TS.needSymbol, FS.ClsSans, Just '\x2022')
                                                    , (TS.needOther, FS.ClsSans, Nothing) ]
                                   , TS.hasNeed needs n ]
      -- A fallback face for one kind of character: the class's candidates
      -- ('fallbackCandidates', which do not start from the run's own family
      -- unless that family is of the class), loaded one at a time, the first
      -- that is not the key's own program and has a glyph for the probe
      -- character. Asking for the class "as Liberation Sans" used to return
      -- Liberation Sans, so CJK text set in a Latin run drew nothing at all.
      classFace own key (cls, probe)
        | null files = pure Nothing
        | otherwise = firstJustM
            [ do m <- fontForClass fp [p] cls (fallbackRequest cls key)
                 case m of
                   Just (prog, f) | Just prog /= own
                                  , maybe True (\c -> isJust (glyphForChar f c)) probe -> sysFace key m
                   _ -> pure Nothing
            | p <- fallbackCandidates files cls key ]
  forM_ (TS.docFaceNeeds dm) $ \(key, needs) -> do
    mine <- ownFace key
    b0 <- readIORef st
    let ownDf = mine >>= \(TS.FaceId k) -> IM.lookup k (fbFaces b0)
        ownProg = fmap TS.dfProgram ownDf
        ownHas c = maybe False (\df -> isJust (glyphForChar (TS.dfFont df) c)) ownDf
        missingNote cls = case cls of
          FS.ClsCJKSans -> "no installed font has the Chinese, Japanese or Korean characters"
          FS.ClsMath -> "no installed font has the mathematical symbols"
          _ -> "no installed font has some of the characters"
    fbs <- mapM (classFace ownProg key) (classes needs)
    -- say so when a kind of character has no face at all (its text cannot
    -- be drawn), unless the key's own face is the one that carries it
    forM_ (zip (classes needs) fbs) $ \((cls, probe), r) -> case (r, probe) of
      (Nothing, Just c) | not (null files), not (ownHas c) ->
        modifyIORef' st (\x -> x { fbNotes = addNote (missingNote cls) (fbNotes x) })
      _ -> pure ()
    let chain = dedupe (catMaybes (mine : fbs))
    case mine of
      Nothing | not (null files) ->
        modifyIORef' st (\x -> x { fbNotes = addNote (T.unpack (TS.fkFamily key) ++ ": no face found") (fbNotes x) })
      _ -> pure ()
    modifyIORef' st (\x -> x { fbChains = M.insert key chain (fbChains x) })
  -- the last resort: the document's own default face, then a generic sans
  -- and serif, so every lookup ends somewhere
  let dk = TS.runFaceKey (DM.dmDefaultRun dm) DM.SlotAscii
  lr <- sequence [ ownFace dk, classFace Nothing dk (FS.ClsSans, Just 'a'), classFace Nothing dk (FS.ClsSerif, Just 'a') ]
  b <- readIORef st
  let ft = TS.FaceTable
        { TS.ftFaces = fbFaces b, TS.ftChains = fbChains b
        , TS.ftLastResort = dedupe (catMaybes lr)
        , TS.ftVersion = if fontless then 0 else 1
        , TS.ftNotes = reverse (fbNotes b) }
      env = DLay.mkLayoutEnv ft dm
  _ <- evaluate (IM.size (TS.ftFaces ft))
  -- the distinct font programs it pins, for the editor's parking budget
  pure (DocEnv env members, fontless, TS.ftNotes ft, sum (IM.elems (fbPrograms b)))
  where
    dedupe = nub
    addNote n ns = if n `elem` ns || length ns >= 8 then ns else n : ns

-- | The request for a key's fallback face of a class: the run's family is
-- kept only when it is itself of that class (a CJK family for a CJK
-- fallback), so the candidates are the class's own faces and not the family
-- the run already names; bold and italic carry over.
fallbackRequest :: FS.FontClass -> TS.FaceKey -> FS.FontRequest
fallbackRequest cls key =
  let (famN, _, _) = FS.parseFamilyName (TS.fkFamily key)
      famCls = FS.classifyFamily famN
      cjk c = c == FS.ClsCJKSans || c == FS.ClsCJKSerif
      keep = famCls == cls || (cjk cls && cjk famCls)
  in (FS.fontRequest (if keep then TS.fkFamily key else T.empty))
       { FS.frBold = TS.fkBold key, FS.frItalic = TS.fkItalic key }

-- | The font files to try, in order, for a key's fallback face of a class
-- (at most eight: each is loaded and probed in turn).
fallbackCandidates :: [FilePath] -> FS.FontClass -> TS.FaceKey -> [FilePath]
fallbackCandidates files cls key = take 8 (FS.substituteForClass files cls (fallbackRequest cls key))

-- The face table under construction.
data FaceBuild = FaceBuild
  { fbFaces    :: !(IM.IntMap TS.DocFace)
  , fbIds      :: !(M.Map (Int, Bool, Bool, Maybe String) TS.FaceId)   -- ^ (program, synthetic bold, synthetic italic, symbol font)
  , fbChains   :: !(M.Map TS.FaceKey [TS.FaceId])
  , fbPrograms :: !(IM.IntMap Int)   -- ^ Program key → its size.
  , fbBytes    :: !Int
  , fbNotes    :: ![String]
  }

-- | A system font program's size, for the per-document byte cap, estimated
-- from its glyph count (the provider does not say, and a stat would need the
-- path it chose): about 300 bytes a glyph, which puts a CJK face of 65 000
-- glyphs at its true ~20 MB.
estFontBytes :: Font -> Int
estFontBytes f = max 16384 (300 * fontNumGlyphs f)

-- | Lay out and paint one page of a DOCX off the event-loop thread: check
-- the file, run 'DLay.layoutPage' from the page's checkpoint and check that
-- it arrives at the next one (plan §5.1: skipped for the last known page
-- while the pagination is still going), decode only the pictures this page
-- places ('DL.pageImages'), paint, force and measure the scene. Posts the
-- scene and the page's characters (the select tool's: the painter makes
-- them), and a mismatch on its own message. A page the view cannot draw yet
-- (no model, no environment, no checkpoint) is not started; 'pageSrcReady'
-- keeps such requests from being made.
startDocxPage :: Drv -> JobKind -> IORef (Maybe PageWant) -> PageWant -> Editor -> IO ()
startDocxPage drv kind marker w ed = case edDocx ed of
  Just dx | Just dm <- dxModel dx, Just cp <- Seq.lookup (pwPage w - 1) (dxPages dx) -> do
    let v = drvVec drv
        post m = atomically (writeTQueue (drvSearchQ drv) m)
        dw = DocWant (pwPath w) (pwEpoch w)
    envs <- readIORef (vdrDocEnv v)
    case M.lookup (pwPath w, pwEpoch w) envs of
      Nothing -> pure ()
      Just de -> do
        startJob drv kind $ guardJob (post . SMPageParsed w 0 False . Left) $ do
          r <- trySync $ do
            same <- docxSameFile (pwPath w) (dxMtime dx)
            if not same then pure (Left docxChangedMsg) else do
              let env = deEnv de
                  (pl, nxt) = DLay.layoutPage env dm cp
                  stale = docxCheckpointStale dx (pwPage w) nxt
              (images, svgs, imgNotes) <- decodePageImagesIn (pwPath w) (deMembers de) (DL.pageImages pl)
              same' <- docxSameFile (pwPath w) (dxMtime dx)
              if not same' then pure (Left docxChangedMsg) else do
                let penv = docxPaintEnv dx env images svgs
                    (sc0, gs) = DPaint.paintPage penv dm pl
                    sc = sc0 { scNotes = nubOrd (scNotes sc0 ++ imgNotes) }
                sz <- measureScene sc
                _ <- evaluate (forceGlyphs gs)
                pure (Right (sc, sz, gs, stale))
          sid <- atomicModifyIORef' (vdrSceneGen v) (\n -> (n + 1, n + 1))
          case r of
            Left e -> post (SMPageParsed w sid False (Left (takeWhile (/= '\n') (show e))))
            Right (Left msg) -> post (SMPageParsed w sid False (Left msg))
            Right (Right (sc, sz, gs, stale)) -> do
              when stale (post (SMDocStale dw (pwPage w)))
              post (SMPageParsed w sid False (Right (sc, sz, scNotes sc)))
              post (SMPageGlyphs w gs)
        writeIORef marker (Just w)
  _ -> pure ()

-- | Did laying out page @n@ from its checkpoint fail to arrive where the
-- pagination said the next page starts? (Unknown for the last known page
-- while the pagination continues; for the document's last page, the layout
-- must say it is the last.)
docxCheckpointStale :: DocxState -> Int -> Maybe DL.PageStart -> Bool
docxCheckpointStale dx n nxt = case Seq.lookup n (dxPages dx) of
  Just c -> nxt /= Just c
  Nothing | dxDone dx -> isJust nxt
          | otherwise -> False

-- | What the painter needs beside the page: the environment it was laid out
-- with, the decoded pictures, and the page counts once they are known.
docxPaintEnv :: DocxState -> DL.LayoutEnv -> M.Map T.Text Image -> M.Map T.Text Scene -> DL.PaintEnv
docxPaintEnv dx env images svgs = DL.PaintEnv
  { DL.peEnv = env
  , DL.peImage = \r -> M.lookup (DM.imPart r) images
  , DL.peSvg = \r -> DM.imSvgPart r >>= \p -> M.lookup p svgs
  , DL.peTotalPages = if dxDone dx then Just (Seq.length (dxPages dx)) else Nothing
  , DL.peSectPages = \s -> if dxDone dx then Just (length [ () | c <- toList (dxPages dx), DL.psSect c == s ]) else Nothing }

-- Force a page's characters (their fields are strict).
forceGlyphs :: [PageGlyph] -> Double
forceGlyphs = foldl' (\acc gl -> acc + PG.pgX0 gl + fromIntegral (T.length (PG.pgText gl))) 0

-- | Decode the pictures one page places (plan §5.3): each member once
-- (memoised by name, at the largest box it is placed in), a JPEG at the
-- coarsest 'decodeJPEGScaled' scale that still covers its box at
-- 'docxImageDpi' (or at its own size, if smaller), everything within
-- 'DM.maxImagePixels' a picture (reduced to fit) and 'DM.maxPageImagePixels'
-- a page (past which a picture is left out, to be drawn as a labelled
-- placeholder). An SVG member is parsed with external references disabled.
-- Whole members: cropping and opacity are the painter's.
decodePageImages :: FilePath -> [(DM.ImageRef, DM.Twip64, DM.Twip64)] -> IO (M.Map T.Text Image, M.Map T.Text Scene, [String])
decodePageImages path refs
  | null refs = pure (M.empty, M.empty, [])
  | otherwise = do
      d <- archiveDir path
      case d of
        Left e -> pure (M.empty, M.empty, ["pictures not read: " ++ e])
        Right (_, _, es) -> decodePageImagesIn path (entryIndex es) refs

-- | 'decodePageImages' over the member entries the layout environment keeps
-- ('deMembers'): no listing of the archive per page.
decodePageImagesIn :: FilePath -> M.Map T.Text Z.ZipEntry -> [(DM.ImageRef, DM.Twip64, DM.Twip64)] -> IO (M.Map T.Text Image, M.Map T.Text Scene, [String])
decodePageImagesIn path idx refs
  | null refs = pure (M.empty, M.empty, [])
  | otherwise = do
          let rasters = M.toList (M.fromListWith maxBox [ (DM.imPart r, (w, h)) | (r, w, h) <- refs, not (T.null (DM.imPart r)) ])
              svgParts = nubOrd [ p | (r, _, _) <- refs, Just p <- [DM.imSvgPart r] ]
              maxBox (a, b) (c, e) = (max a c, max b e)
              budget = toInteger (8 * DM.maxPageImagePixels)
          r <- withArchiveIdx budget path idx $ \get -> do
            svgs <- fmap M.fromList $ fmap concat $ forM svgParts $ \p -> do
              e <- get p
              pure [ (p, sc) | Right bs <- [e], Right sc <- [parseSvg defaultSvgEnv { seResolve = const Nothing } bs] ]
            let overBudget = "pictures past this page's memory budget are not shown"
                go !_ acc notes [] = pure (acc, notes)
                go !used acc notes ((nm, (bw, bh)) : rest)
                  -- the budget is spent: nothing more is read or decoded,
                  -- and the rest are placeholders
                  | DM.maxPageImagePixels - used < minUsefulPixels = pure (acc, overBudget : notes)
                  | otherwise = do
                      e <- get nm
                      case e of
                        Left _ -> go used acc ("a picture is missing from the file" : notes) rest
                        Right bs -> case planDecode bs (boxPixels bw bh) of
                          Left err -> go used acc (("a picture could not be decoded: " ++ err) : notes) rest
                          -- decided from the header, before any decoding:
                          -- a picture that would not fit what is left is skipped
                          Right (Just px, _) | used + px > DM.maxPageImagePixels ->
                            go used acc (overBudget : notes) rest
                          Right (_, dec) -> case dec of
                            Left err -> go used acc (("a picture could not be decoded: " ++ err) : notes) rest
                            Right img -> do
                              let px = imgW img * imgH img
                              if used + px > DM.maxPageImagePixels
                                then go used acc (overBudget : notes) rest
                                else do
                                  _ <- evaluate img
                                  go (used + px) (M.insert nm img acc) notes rest
                (kept, dropped) = splitAt maxPagePictures rasters
            (imgs, notes) <- go 0 M.empty
                               [ "only the first " ++ show maxPagePictures ++ " pictures of a page are shown" | not (null dropped) ]
                               kept
            pure (imgs, svgs, nubOrd notes)
          pure (either (\e -> (M.empty, M.empty, ["pictures not read: " ++ e])) id r)

-- A PNG's width and height from its IHDR chunk.
pngHeaderDims :: BS.ByteString -> Maybe (Int, Int)
pngHeaderDims bs
  | BS.length bs >= 24, BS.take 8 bs == BS.pack [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]
  , BS.take 4 (BS.drop 12 bs) == BS.pack [0x49, 0x48, 0x44, 0x52] =
      let be32 o = foldl' (\a i -> a * 256 + fromIntegral (BS.index bs (o + i))) 0 [0 .. 3]
      in Just (be32 16, be32 20)
  | otherwise = Nothing

-- | The resolution a picture is decoded at, at most: enough to zoom a little
-- past the page without the pixels showing, far below a photograph's own.
docxImageDpi :: Double
docxImageDpi = 600

-- A placed box's size in pixels at 'docxImageDpi'.
boxPixels :: DM.Twip64 -> DM.Twip64 -> (Int, Int)
boxPixels w h =
  let px t = max 1 (ceiling (DM.twip64ToPt (max 0 t) / 72 * docxImageDpi))
  in (px w, px h)

-- | Distinct picture members one page decodes. A page placing more shows the
-- rest as placeholders: each member costs a read and a header sniff even
-- when the pixel budget refuses it, and a file is free to name thousands.
maxPagePictures :: Int
maxPagePictures = 64

-- | Below this much of the page's pixel budget left, nothing more is read.
minUsefulPixels :: Int
minUsefulPixels = 4096

-- | Plan the decode of a picture for a box of @(tw, th)@ pixels: a JPEG at
-- the coarsest scale that still covers the box (and holds at most
-- 'DM.maxImagePixels'), as stored, without its EXIF turn (Word draws the
-- stored pixels and turns a picture by its drawing: 'decodeJPEGStored');
-- anything else whole, reduced by whole factors until it fits the cap.
-- Returns the pixels the result will have when the header says (so the
-- caller can refuse it against its budget /before/ decoding), and the
-- decode itself, lazily.
planDecode :: BS.ByteString -> (Int, Int) -> Either String (Maybe Int, Either String Image)
planDecode bs (tw, th) = case jpegStoredDims bs of
  Just (iw, ih) ->
    let fits den = (iw `div` den) * (ih `div` den) <= DM.maxImagePixels
        covers den = iw `div` den >= min iw tw && ih `div` den >= min ih th
        dens = [ den | den <- [8, 4, 2, 1], fits den ]
    in case [ den | den <- dens, covers den ] ++ reverse dens of
         (den : _) -> Right (Just ((iw `div` den) * (ih `div` den)), decodeJPEGStored den bs)
         [] -> Left "too large to decode"
  Nothing -> case imageHeaderDims bs of
    -- one past the page's whole budget is refused outright (the decoder's
    -- own cap is larger)
    Just (w, h) | w > 1000000 || h > 1000000 || w * h > DM.maxPageImagePixels -> Left "too large to decode"
                | w <= 0 || h <= 0 -> Left "a picture with no area"
                | otherwise ->
                    let k = reductionFor (w * h)
                    in if k > 16 then Left "too large to decode"
                       else Right (Just ((w `div` k) * (h `div` k)), reduced)
    Nothing -> Right (Nothing, reduced)
  where
    reduced = do
      img <- decodeImage bs
      let k = reductionFor (imgW img * imgH img)
      if k > 16 then Left "too large to decode" else pure (reduceImage k img)
    reductionFor px = head ([ k' | k' <- [1 .. 16], px `div` (k' * k') <= DM.maxImagePixels ] ++ [17])

-- | A picture's width and height from its header, for the formats that put
-- it at a fixed place: PNG (IHDR), GIF (the logical screen) and BMP (the
-- info header; a negative height is a top-down bitmap). JPEG has its own
-- ('jpegDims'); anything else answers 'Nothing' and is decoded to find out
-- (within the decoder's own pixel cap).
imageHeaderDims :: BS.ByteString -> Maybe (Int, Int)
imageHeaderDims bs
  | Just d <- pngHeaderDims bs = Just d
  | BS.length bs >= 10, BS.take 3 bs == BS.pack [0x47, 0x49, 0x46] = Just (le 6 2, le 8 2)
  | BS.length bs >= 26, BS.take 2 bs == BS.pack [0x42, 0x4D] =
      let h = le 22 4
          h' = if h >= 2 ^ (31 :: Int) then 2 ^ (32 :: Int) - h else h
      in Just (le 18 4, h')
  | otherwise = Nothing
  where le o n = foldr (\i a -> a * 256 + fromIntegral (BS.index bs (o + i))) 0 [0 .. n - 1]

-- | 'startVecGfx' for the next page, as a prefetch.
startVecGfxPre :: Drv -> VecKey -> Scene -> IO ()
startVecGfxPre drv k sc = startJob drv JVecGfxPrefetch $
  guardJob (const (atomically (writeTQueue (drvSearchQ drv) (SMVecGfx True k Nothing)))) $ do
  caps <- readIORef (drvCaps drv)
  r <- trySync $ case rasterVec sc (vkCrop k) (vkW k) (vkH k) of
    Nothing -> pure Nothing
    Just (img, st) -> do
      vr <- buildVecRaster caps (imageRGBA img)
      pure (Just (vr, rasterNoteList st))
  atomically (writeTQueue (drvSearchQ drv) (SMVecGfx True k (either (const Nothing) id r)))

-- | The overlay the active vector picture wants this frame, if any: its
-- placement key, its raster key, the scene, and the fitted placement
-- @(row, col, cols, rows, pxW, pxH)@ ('gfxFitVector': the payload is sized
-- to the display, never to the virtual crop).
vecGfxTarget :: TermCaps -> Editor -> Maybe (GfxKey, VecKey, Scene, (Int, Int, Int, Int, Int, Int))
vecGfxTarget caps ed = do
  key <- wantGfx caps ed
  vd <- activePicVec ed
  sc <- vdScene vd
  let (_, _, cw, ch) = gkCrop key
      cellPx = case gkPx key of (0, 0) -> (8, 16); p -> p
      fit@(_, _, _, _, pxW, pxH) = gfxFitVector (gkKind key) cellPx (gkGeom key) (cw, ch)
  pure (key, VecKey (vdSceneId vd) (gkCrop key) pxW pxH, sc, fit)

-- | Parse an SVG off the event-loop thread: the pure pre-pass lists the
-- fonts and external images the document needs, they are loaded (fonts
-- through the provider's bounded cache, waiting up to 3 s for the startup
-- discovery; images local-only and size-capped), and only then is the pure
-- parser called with a pure environment. The scene is forced here, so none
-- of its lazily built paths or glyph outlines is evaluated on the UI thread.
startSvgParse :: Drv -> SvgWant -> T.Text -> IO ()
startSvgParse drv w txt = startJob drv JSvgParse $
  guardJob (\e -> atomically (writeTQueue (drvSearchQ drv) (SMSvgParsed w 0 False (Left e)))) $ do
  let path = swPath w
  let v = drvVec drv
  r <- trySync $ do
    let env0 = defaultSvgEnv
        qs = svgFontQueries env0 txt
        refs = svgExternalRefs txt
    -- Nothing from 'providerFiles' means discovery has not finished: draw
    -- without fonts for now, and say so in the result, so that the picture is
    -- redrawn when 'SMFontsReady' arrives (a 'Just []' is final: no fonts).
    (fonts, fontless) <- if null qs then pure (const Nothing, False) else do
      mfiles <- providerFiles 3000000 (vdrFonts v)
      case mfiles of
        Nothing -> pure (const Nothing, True)
        Just [] -> pure (const Nothing, False)
        Just files -> (\f -> (f, False)) <$> facesForQueries (vdrFonts v) files qs
    imgs <- loadSvgRefs (takeDirectory path) refs
    let env = env0 { seFonts = fonts, seResolve = \h -> M.lookup h imgs }
    case parseSvgText env txt of
      Left e -> pure (Left e)
      Right sc -> do
        sz <- measureScene sc
        pure (Right ((sc, sz, scNotes sc), fontless))
  sid <- atomicModifyIORef' (vdrSceneGen v) (\n -> (n + 1, n + 1))
  let (res, fl) = case r of
        Left e -> (Left (takeWhile (/= '\n') (show e)), False)
        Right (Left e) -> (Left e, False)
        Right (Right (x, f)) -> (Right x, f)
  atomically (writeTQueue (drvSearchQ drv) (SMSvgParsed w sid fl res))

-- | Most external images one SVG may pull in, each and in total.
maxSvgRefs :: Int
maxSvgRefs = 16

maxSvgRefBytes, maxSvgRefTotal :: Integer
maxSvgRefBytes = 16 * 1024 * 1024
maxSvgRefTotal = 64 * 1024 * 1024

-- | Read an SVG's external image references: local files only (no scheme
-- other than @file:@, never the network), relative ones against the
-- document's directory, each and all of them size-capped. What cannot be
-- read is simply absent; the front-end notes "external image not available".
loadSvgRefs :: FilePath -> [T.Text] -> IO (M.Map T.Text BS.ByteString)
loadSvgRefs dir refs = go (take maxSvgRefs refs) 0 M.empty
  where
    go [] _ acc = pure acc
    go (h : hs) used acc = case localPath h of
      Nothing -> go hs used acc
      Just p -> do
        r <- trySync $ do
          sz <- getFileSize p
          if sz > maxSvgRefBytes || used + sz > maxSvgRefTotal then pure Nothing
            else Just . (,) sz <$> BS.readFile p
        case r of
          Right (Just (sz, bs)) -> go hs (used + sz) (M.insert h bs acc)
          _ -> go hs used acc
    localPath h0 =
      let h = T.unpack (fromMaybe h0 (T.stripPrefix "file://" h0))
      in if null h || "//" `isPrefixOf` h || hasScheme h then Nothing
         else Just (if isAbsolutePath h then h else dir </> h)
    hasScheme h = case break (== ':') h of
      (pre, ':' : _) -> length pre > 1 && all (\c -> c `elem` ['a' .. 'z'] || c `elem` ['A' .. 'Z']) pre
      _ -> False
    isAbsolutePath h = case h of
      ('/' : _) -> True
      ('\\' : _) -> True
      (_ : ':' : _) -> True    -- a Windows drive letter
      _ -> False

-- | Rasterise a vector picture's cell raster off the event-loop thread.
startVecCells :: Drv -> VecKey -> Scene -> IO ()
startVecCells drv k sc = startJob drv JVecCells $
  guardJob (const (atomically (writeTQueue (drvSearchQ drv) (SMVecCells k Nothing)))) $ do
  r <- trySync (evaluate (rasterVec sc (vkCrop k) (vkW k) (vkH k)))
  let res = case r of
        Right (Just (img, st)) -> Just (img, rsExhausted st, rasterNoteList st)
        _ -> Nothing
  atomically (writeTQueue (drvSearchQ drv) (SMVecCells k res))

-- | Rasterise a vector picture's overlay at exactly the placement's pixel
-- size and crop, off the event-loop thread, and pack it as the RGBA payload
-- the kitty/sixel encoders take (that copy is done here too).
startVecGfx :: Drv -> VecKey -> Scene -> IO ()
startVecGfx drv k sc = startJob drv JVecGfx $
  guardJob (const (atomically (writeTQueue (drvSearchQ drv) (SMVecGfx False k Nothing)))) $ do
  caps <- readIORef (drvCaps drv)
  r <- trySync $ case rasterVec sc (vkCrop k) (vkW k) (vkH k) of
    Nothing -> pure Nothing
    Just (img, st) -> do
      vr <- buildVecRaster caps (imageRGBA img)
      pure (Just (vr, rasterNoteList st))
  atomically (writeTQueue (drvSearchQ drv) (SMVecGfx False k (either (const Nothing) id r)))

-- Force the RGBA payload on the worker thread and, when remote kitty @o=z@
-- is active (and local shm is not), pre-compress it here so 'renderNow' only
-- emits already-compressed bytes.
buildVecRaster :: TermCaps -> BS.ByteString -> IO VecRaster
buildVecRaster caps rgba = do
  _ <- evaluate (BS.length rgba)
  zc <- if tcKittyGfx caps && not (tcKittyShm caps) && tcKittyZlib caps && BS.length rgba >= 16384
          then case zlibCompressFast rgba of
                 Just z  -> evaluate (BS.length z) >> pure (ZlibReady z)
                 Nothing -> pure ZlibSkip
          else pure ZlibUntried
  pure (VecRaster rgba zc)

-- | Start a lint pass, cancelling whatever was in flight.
--
-- The generation counter already made a superseded pass's *result* be dropped,
-- but the work still ran: with a slow tool (a Yarn PnP bootstrap, pyright, a
-- large eslint project) and a 500 ms debounce, a burst-pause-burst typing
-- rhythm could leave a handful of external processes running at once, each
-- handed the whole buffer on stdin. Killing the previous runner is safe because
-- every tool runs under 'withCreateProcess' in 'runToolCapture', so unwinding
-- closes the pipes, terminates the child and reaps it.
startLintRun :: Drv -> LintReq -> IO ()
startLintRun drv req = mask_ $ do
  gen <- atomically $ do
           modifyTVar' (drvLintGen drv) (+ 1)
           readTVar (drvLintGen drv)
  prev <- readIORef (drvLintRun drv)
  bump stLints drv
  forM_ prev $ \(_, tid) -> killThread tid
  tid <- forkIO (runLinters (drvSearchQ drv) (drvLintGen drv) gen req
                   `finally` clearIfCurrent gen)
  writeIORef (drvLintRun drv) (Just (gen, tid))
  where
    -- Only clear the slot if it still describes this pass: a newer pass may
    -- have replaced it (and killed us) before the exception arrived.
    clearIfCurrent gen = atomicModifyIORef' (drvLintRun drv) $ \cur ->
      case cur of
        Just (g, _) | g == gen -> (Nothing, ())
        _                      -> (cur, ())

-- | Run each tool of a request in turn, parse its output, and post the merged
-- diagnostics as one 'SMLint'. Bails between tools if a newer pass superseded
-- this one; posts even an empty list (so stale squiggles clear).
runLinters :: TQueue SearchMsg -> TVar Int -> Int -> LintReq -> IO ()
runLinters outQ genVar gen req = do
    -- Bound the whole pass, not just each tool: a file matching three linters
    -- could otherwise hold a slot for 3 x lintTimeoutUs.
    perTool <- fromMaybe [] <$> timeout lintPassTimeoutUs (goRuns (lrRuns req) [])
    cur <- readTVarIO genVar
    when (gen == cur) $ do
      let merged = take maxDiagsPerFile
                     $ sortOn (\d -> (dgLine d, dgCol d)) (concat perTool)
      atomically (writeTQueue outQ (SMLint gen (lrPath req) merged))
  where
    goRuns [] acc = pure (reverse acc)
    goRuns ((lid, exe, args, feed) : rest) acc = do
      cur <- readTVarIO genVar
      if gen /= cur
        then pure (reverse acc)   -- superseded: stop early (result is dropped anyway)
        else do
          -- Node tools run from the file's own directory, not the workspace
          -- root: ESLint 9's flat-config lookup (and stylelint's) searches
          -- UPWARD from the cwd, and real projects keep those configs in
          -- subtrees (e.g. ui/eslint.config.mjs) — from the file's dir the
          -- upward search finds nested and root configs alike. Python tools
          -- keep the root cwd (.flake8 lives there; ruff resolves from the
          -- --stdin-filename path and doesn't care).
          let l = linterById lid
              dir = if linNodeTool l
                      then takeDirectory (lrPath req) else lrCwd req
              (pexe, pargs) = toolCommand (linCmd l) exe args
          mout <- runToolCapture pexe pargs dir
                    (if feed then Just (lrText req) else Nothing)
          let ds = maybe [] (parseLintOutput lid (lrPath req)) mout
          goRuns rest (ds : acc)

-- | Run an external tool capturing its stdout. The CWD is set; stdin is a pipe
-- we feed (when 'Just') then close, or close immediately (never inherited — the
-- terminal is in raw mode and some tools would hang on an open inherited
-- stdin). Stdout is read strictly and lenient-decoded; stderr is piped but not
-- read; exit codes are ignored. The whole run is bounded by 'lintTimeoutUs' —
-- on timeout the process is terminated and 'Nothing' returned — and any
-- exception collapses to 'Nothing'.
runToolCapture :: FilePath -> [String] -> FilePath -> Maybe T.Text -> IO (Maybe T.Text)
runToolCapture exe args dir mstdin = handle onErr $
  -- 'withCreateProcess' guarantees the pipe handles are closed and the child
  -- reaped even on the timeout / exception paths — important because linting
  -- runs often and leaked fds would accumulate over a session.
  withCreateProcess
    (proc exe args) { cwd = Just dir, std_in = CreatePipe
                     , std_out = CreatePipe, std_err = CreatePipe
                     }
    $ \mIn mOut mErr ph -> handleCancel ph $ do
        -- Feed stdin from its own thread and drain stderr concurrently: the
        -- child interleaves reads/writes across all three pipes, so doing
        -- either sequentially deadlocks once a ~64K pipe buffer fills (a big
        -- buffer in, or a chatty tool's stderr) — and a block before the
        -- timeout wrapper would wedge this thread forever. Both helpers
        -- swallow their own exceptions (EPIPE when the child exits early,
        -- handles closed by withCreateProcess after a timeout).
        case mIn of
          Just hin -> void $ forkIO $ handle ignoreErr $ do
            case mstdin of
              Just t  -> hSetBinaryMode hin True >> BS.hPutStr hin (TE.encodeUtf8 t)
              Nothing -> pure ()
            hClose hin
          Nothing -> pure ()
        case mErr of
          Just herr -> void $ forkIO $ handle ignoreErr $
            hSetBinaryMode herr True >> void (BS.hGetContents herr)
          Nothing -> pure ()
        res <- timeout lintTimeoutUs $ do
          out <- case mOut of
            Just hout -> do
              hSetBinaryMode hout True
              bs <- BS.hGetContents hout          -- strict: drains stdout fully
              pure (TE.decodeUtf8With TEE.lenientDecode bs)
            Nothing -> pure T.empty
          _ <- waitForProcess ph
          pure out
        case res of
          Just out -> pure (Just out)
          Nothing  -> stopChild ph >> pure Nothing
  where
    -- A newer pass killed this thread: terminate the child rather than leave it
    -- finishing work nobody will read. Only the child itself — signalling its
    -- process group was tried and rejected, because with 'create_group' off the
    -- signal can reach the caller's own group (the user's shell), and the one
    -- case it would help is narrow: a linter that is a shell wrapper whose
    -- grandchild outlives it.
    handleCancel ph act = act `catch` \e -> do
      stopChild ph
      throwIO (e :: SomeException)
    stopChild ph = do
      _ <- try (terminateProcess ph) :: IO (Either SomeException ())
      pure ()
    onErr :: SomeException -> IO (Maybe T.Text)
    onErr _ = pure Nothing
    ignoreErr :: SomeException -> IO ()
    ignoreErr _ = pure ()

-- The result of reading and classifying a file, before it touches the editor.
data LoadOutcome
  = OutText  !FilePath !LoadResult
  | OutImage !FilePath !Decoded          -- ^ Frames + delays (ms), a singleton for a still; a large JPEG reduced ('jpegOpenDen').
  | OutPaged !PagerDoc                   -- ^ Too large for a buffer: the read-only paged view.
  | OutPdf   !FilePath !PdfDoc           -- ^ A PDF, already extracted into its reading view.
  | OutDoc   !FilePath !RtfDoc           -- ^ An EPUB or ODT, already mapped onto the formatted reading view.
  | OutDocx  !FilePath !RtfDoc !(IM.IntMap Int) !(Maybe DiskTime) !(Maybe String)
      -- ^ A DOCX: its reflow view, each reflow paragraph's canonical
      --   ordinal (for Alt+T to the page view), and the file's mtime, which
      --   every page-view job checks the file against; and a script the page
      --   view cannot lay out, when the text has one ('complexScript').
  | OutBook  !FilePath !Workbook         -- ^ An XLSX, already mapped onto the read-only grid.
  | OutError !String

-- Read and classify a path without touching the editor. Refuses files that are
-- too large or binary (so a huge blob can never be decoded into millions of junk
-- lines and hang the app), decodes images by magic bytes, and otherwise decodes
-- text. A missing path becomes a new empty buffer (so opening a not-yet-created
-- file still works). This runs on the main thread for small files and on a
-- background thread for large ones.
-- The paged view for over-large files is switchable off (@pagedOK@, the
-- @paged-view@ config key).
classifyFileWith :: Bool -> FilePath -> IO LoadOutcome
classifyFileWith pagedOK path = do
  exists <- doesFileExist path
  regular <- if exists then isRegularFile path else pure True
  hdr8 <- if exists && regular then readHead path 8 else pure Nothing
  let hdr4 = BS.take 4 <$> hdr8
  if not exists
    then pure (OutText path emptyLoadResult)  -- new file
    -- A pipe or a device (`cmedit <(git diff)`, /dev/zero) passes for a file
    -- but is a *stream*: every read consumes it and its size reads as zero.
    -- The sniffing reads below would each eat a piece of it and the size
    -- guard would wave an endless one through, so it gets exactly one read,
    -- capped where the guard would have stopped a file.
    else if not regular then do
      let cap = fromIntegral maxOpenBytes + 1
      ebs <- try (withBinaryFile path ReadMode (\h -> BS.hGet h cap))
               :: IO (Either SomeException BS.ByteString)
      case ebs of
        Left e -> pure (OutError (show e))
        Right bs
          | BS.length bs >= cap ->
              pure (OutError (takeFileName path ++ ": too large to open (limit "
                              ++ humanSize maxOpenBytes ++ ")"))
          -- read-only: there is nothing at this path to save back to
          | otherwise -> classifyBytes True path bs
    -- Archives are sniffed before anything else reads the file. They are
    -- binary, so the refusal below would otherwise be the whole story, and
    -- they can be arbitrarily large, so the size check must not see them
    -- either: 'zipOutcome' never reads more than the table of contents.
    else if maybe False Z.zipMagic hdr4 then archiveOutcome path else do
      msz <- fileSizeSafe path
      case msz of
        -- Too large for a buffer. Rather than refusing outright, offer the
        -- read-only paged view — the common case behind this refusal is a log
        -- or a dump that the user wants to *look* at (see Cmedit.Pager). A
        -- binary blob of that size is still refused: the index pass would be a
        -- pointless scan of a file nothing can display.
        Just sz | sz > maxOpenBytes -> do
          hdr <- readHead path 8192
          if not pagedOK || maybe True looksBinary hdr
            then pure (OutError (takeFileName path ++ ": too large to open ("
                                 ++ humanSize sz ++ ", limit " ++ humanSize maxOpenBytes ++ ")"))
            else do
              r <- Pg.buildPagerIndex path sz
              pure $ case r of
                Left err -> OutError (takeFileName path ++ ": " ++ err)
                Right pg -> OutPaged pg
        _ -> do
          -- A PNG is decoded straight off the handle when it can be, so
          -- the file is never resident beside its picture; any doubt about
          -- that read falls back to reading the whole file, as always.
          streamed <- if maybe False ((== Just "PNG") . sniffImage) hdr8
                           && maybe False (>= pngStreamBytes) msz
                        then streamPng path else pure Nothing
          case streamed of
            Just o -> pure o
            Nothing -> do
              ebs <- try (BS.readFile path) :: IO (Either SomeException BS.ByteString)
              case ebs of
                Left e   -> pure (OutError (show e))
                Right bs -> classifyBytes False path bs

-- | Open a regular file that starts with the PNG signature without ever
-- holding all of it: the 'LoadOutcome' 'classifyBytes' would give for its
-- bytes, or Nothing when this read cannot vouch for that (the caller then
-- reads the whole file the ordinary way, which settles every such case
-- exactly as before). The point is the peak: the file used to be resident
-- for the whole decode beside the picture it expands into (21 MB beside
-- 67 MB for a 4096x4096 photo).
--
-- One sequential pass, in 'pngReadBlock' reads. The chunks before the first
-- IDAT are walked eagerly (IHDR, PLTE and tRNS are all a decoder needs
-- before the image data); from there the walk continues lazily, as the
-- decoder pulls IDAT payloads, which arrive as slices of the reads and are
-- consumed as a stream ('decodePNGParts', 'Cmedit.Inflate.inflateIntoSegs'),
-- so each read is collected once the decoder is past it. The decode is
-- forced here, while the handle is open: pure code never meets a read.
--
-- The walk follows 'Cmedit.Image.pngChunks' (where it stops, which chunks
-- count). Its answer differs from that one only if IHDR, PLTE or tRNS
-- appears after the first IDAT (a later one wins there) or no IHDR precedes
-- it; after the decode the rest of the chunk table is walked, by headers, to
-- rule that out. That, a read that fails or comes up short, a file whose
-- size or mtime moved while it was read, or a decode that asks to be run
-- again ('pngParRetry'), makes the attempt Nothing.
streamPng :: FilePath -> IO (Maybe LoadOutcome)
streamPng path = do
  -- ('trySync': a kill aimed at the loading thread must end it, not turn
  -- into a second, whole-file decode of a picture nobody is waiting for.)
  r <- trySync (withBinaryFile path ReadMode go)
  pure (either (const Nothing) id r)
  where
    go h = do
      size <- fromIntegral <$> hFileSize h
      mt0 <- fileMtime path
      bad <- newIORef False          -- a read failed or came up short
      late <- newIORef False         -- IHDR/PLTE/tRNS after the first IDAT
      cur <- newIORef (0 :: Int, BS.empty)
      let -- The read holding byte o (sequential reads, so mostly the current one).
          blockAt o = do
            (b0, b) <- readIORef cur
            if o >= b0 && o < b0 + BS.length b then pure (b0, b) else do
              let want = min pngReadBlock (size - o)
              hSeek h AbsoluteSeek (fromIntegral o)
              b' <- BS.hGet h want
              when (BS.length b' < want) (writeIORef bad True)
              writeIORef cur (o, b')
              pure (o, b')
          -- n bytes from o, short only if a read was (and then marked bad).
          bytes o n
            | n <= 0 = pure BS.empty
            | otherwise = do
                (b0, b) <- blockAt o
                let avail = b0 + BS.length b - o
                    piece = BS.take n (BS.drop (o - b0) b)
                if avail <= 0 then pure BS.empty
                  else if n <= avail then pure piece
                  else (piece <>) <$> bytes (o + avail) (n - avail)
          header pos = do
            hdr <- bytes pos 8
            pure (be32At hdr 0, BS.unpack (BS.take 4 (BS.drop 4 hdr)))
          -- Up to the first IDAT, eagerly.
          prefix pos ihdr plte trns
            | pos + 8 > size = pure (Nothing, ihdr, plte, trns)
            | otherwise = do
                (clen, ctype) <- header pos
                let dstart = pos + 8; next = dstart + clen + 4
                if dstart + clen > size then pure (Nothing, ihdr, plte, trns)
                  else case map (toEnum . fromIntegral) ctype :: String of
                    "IHDR" -> do
                      c <- bytes dstart (min clen 13)
                      prefix next (Just (be32At c 0, be32At c 4, byteAt c 8, byteAt c 9, byteAt c 12)) plte trns
                    "PLTE" -> bytes dstart clen >>= \c -> prefix next ihdr (BS.copy c) trns
                    "tRNS" -> bytes dstart clen >>= \c -> prefix next ihdr plte (BS.copy c)
                    "IDAT" -> pure (Just pos, ihdr, plte, trns)
                    "IEND" -> pure (Nothing, ihdr, plte, trns)
                    _      -> prefix next ihdr plte trns
      walkPos <- newIORef (Nothing :: Maybe Int)   -- where the lazy walk stands
      let -- From the first IDAT on, lazily: the payload slices of every IDAT.
          chunks pos = unsafeInterleaveIO (step pos)
          step pos
            | pos + 8 > size = writeIORef walkPos Nothing >> pure []
            | otherwise = do
                (clen, ctype) <- header pos
                let dstart = pos + 8; next = dstart + clen + 4
                if dstart + clen > size then writeIORef walkPos Nothing >> pure []
                  else case map (toEnum . fromIntegral) ctype :: String of
                    "IDAT" -> writeIORef walkPos (Just next) >> payload dstart clen next
                    "IEND" -> writeIORef walkPos Nothing >> pure []
                    t | t `elem` ["IHDR", "PLTE", "tRNS"] ->
                          writeIORef late True >> writeIORef walkPos Nothing >> pure []
                      | otherwise -> step next
          payload o n next
            | n <= 0 = step next
            | otherwise = do
                (b0, b) <- blockAt o
                let avail = b0 + BS.length b - o
                    m = min n avail
                if avail <= 0 then writeIORef bad True >> pure [] else do
                  rest <- unsafeInterleaveIO (payload (o + m) (n - m) next)
                  pure (BS.take m (BS.drop (o - b0) b) : rest)
          -- After the decode: the chunk headers the decoder never pulled.
          tailWalk pos budget
            | pos + 8 > size = pure ()
            | budget <= (0 :: Int) = writeIORef bad True
            | otherwise = do
                hSeek h AbsoluteSeek (fromIntegral pos)
                hdr <- BS.hGet h 8
                if BS.length hdr < 8 then writeIORef bad True else do
                  let clen = be32At hdr 0
                      next = pos + 8 + clen + 4
                  if pos + 8 + clen > size then pure () else
                    case map (toEnum . fromIntegral) (BS.unpack (BS.take 4 (BS.drop 4 hdr))) :: String of
                      "IEND" -> pure ()
                      t | t `elem` ["IHDR", "PLTE", "tRNS"] -> writeIORef late True
                        | otherwise -> tailWalk next (budget - 1)
      (firstIdat, mihdr, plte, trns) <- prefix 8 Nothing BS.empty BS.empty
      result <- case (firstIdat, mihdr) of
        (_, Nothing) -> pure Nothing            -- an IHDR may yet follow: not ours to say
        (Nothing, Just ih) -> replayable <$> force (decodePNGParts True (ih, plte, trns, []))
        (Just p0, Just ih) -> do
          -- The walk stands at the first IDAT until the decoder pulls
          -- something (it may reject the picture without reading any).
          writeIORef walkPos (Just p0)
          idats <- chunks p0
          d <- force (decodePNGParts True (ih, plte, trns, idats))
          writeIORef cur (0, BS.empty)
          readIORef walkPos >>= maybe (pure ()) (\p -> tailWalk p 100000)
          pure (replayable d)
      failed <- (||) <$> readIORef bad <*> readIORef late
      size1 <- hFileSize h
      mt1 <- fileMtime path
      pure $ case result of
        Just d | not failed, fromIntegral size1 == size, mt1 == mt0 -> Just $ case d of
          Left err  -> OutError (takeFileName path ++ ": " ++ err)
          Right img -> OutImage path (fullDecode [(img, 0)]) { dcMtime = mt1, dcStream = False }
        _ -> Nothing
    -- The decoder asking to be run again without its parallel stage: the
    -- payloads it was given were this handle's reads, consumed and gone,
    -- so nothing here can be replayed. The attempt is Nothing, and the
    -- whole-file read decodes the file from its bytes.
    replayable d = case d of
      Left err | err == pngParRetry -> Nothing
      _ -> Just d
    force d = case d of
      Left err -> evaluate (length err) >> pure d
      Right img -> evaluate (imgW img) >> pure d
    byteAt c i = if i >= 0 && i < BS.length c then fromIntegral (BS.index c i) else 0 :: Int
    be32At c i = (byteAt c i `shiftL` 24) .|. (byteAt c (i + 1) `shiftL` 16)
                 .|. (byteAt c (i + 2) `shiftL` 8) .|. byteAt c (i + 3)

-- | The size from which a PNG is read as a stream ('streamPng'). Below it the
-- whole-file read costs less than what streaming leaves resident beside the
-- picture (the reads still alive at a collection, about 5-9 MB, plus about
-- 1 MB that does not depend on the file), measured: a 15 MB file peaks 6 MB
-- lower streamed, a 21 MB one 12 MB lower, and files under 4 MB 1-3 MB
-- higher.
pngStreamBytes :: Integer
pngStreamBytes = 8 * 1024 * 1024

-- | 'streamPng''s read size: what the decoder holds of the file at a time is
-- about this plus its window ('Cmedit.Inflate.streamWindow'); small enough
-- that the reads still alive at a collection (and so promoted) stay small.
pngReadBlock :: Int
pngReadBlock = 128 * 1024

-- | Classify a file's bytes, already read: an image, a PDF, a refused binary,
-- or text. @forceRO@ marks the text read-only whatever the path's permissions
-- say (a stream has nothing to save back to).
classifyBytes :: Bool -> FilePath -> BS.ByteString -> IO LoadOutcome
classifyBytes forceRO path bs = case sniffImage bs of
  Just fmt -> do
    mt <- fileMtime path
    pure (either (\err -> OutError (takeFileName path ++ ": " ++ err))
                 (\dc -> OutImage path dc { dcMtime = mt, dcStream = forceRO }) (decodeForView (not forceRO) fmt bs))
  Nothing
    -- Sniffed before the binary refusal, exactly like an image: a
    -- PDF is binary by nature, so that refusal would otherwise be
    -- the only thing that ever happened to one.
    | Pdf.sniffPdf bs ->
        pure (either (\err -> OutError (takeFileName path ++ ": " ++ err))
                     (OutPdf path) (Pdf.parsePdf bs))
    -- A compressed SVG is binary on disk; it opens as its decompressed
    -- markup, read-only (Save would otherwise write text over the gzip
    -- stream). The picture view is derived from that text like any SVG's.
    | isSvgPath path, BS.take 2 bs == BS.pack [0x1f, 0x8b], sniffSvg bs ->
        case decodeSvgBytes bs of
          Left err -> pure (OutError (takeFileName path ++ ": " ++ err))
          Right txt -> do
            mt <- fileMtime path
            pure (OutText path (loadFromBytes True mt (TE.encodeUtf8 txt)))
    | looksBinary bs ->
        pure (OutError (takeFileName path ++ ": binary file ("
                        ++ humanSize (fromIntegral (BS.length bs))
                        ++ ") \x2014 cannot be edited"))
    | otherwise -> do
        ro <- if forceRO then pure True else not <$> canWrite path
        mt <- fileMtime path
        pure (OutText path (loadFromBytes ro mt bs))

-- | Decode an image for the image view. A JPEG opens at the reduced scale
-- 'jpegOpenDen' picks from its frame header alone (the coarsest that still
-- covers any placement), so a 28 MP photo costs a quarter of its decode and
-- a sixteenth of its memory; a zoom that needs more asks for a finer decode
-- later ('imageUpkeep'), which re-reads the file. A stream (@rereadable@
-- False: a pipe, a device) cannot be read twice, so it decodes as finely as
-- the size limits allow, as it did before reduced decoding existed. Every
-- other format decodes at full size.
decodeForView :: Bool -> String -> BS.ByteString -> Either String Decoded
decodeForView rereadable "JPEG" bs
  | Just full <- jpegDims bs =
      let den = if rereadable then jpegOpenDen full else jpegFitScale full
      in (\img -> Decoded [(img, 0)] full den Nothing (not rereadable)) <$> decodeJPEGScaled den bs
decodeForView _ _ bs = fullDecode <$> decodeFrames bs

-- | Whether a path that exists is a regular file, as opposed to a pipe or a
-- device. Portable by construction: 'hFileSize' refuses anything that is not
-- one, and asking does not consume a stream. A file that cannot be opened at
-- all counts as regular, so it reaches the ordinary read and its error.
isRegularFile :: FilePath -> IO Bool
isRegularFile path = do
  r <- try (withBinaryFile path ReadMode (\h -> try (hFileSize h)))
         :: IO (Either SomeException (Either SomeException Integer))
  pure $ case r of
    Right (Left _) -> False
    _              -> True

-- | Top up the paged view's window if the viewport has moved off what is
-- loaded. Cheap: a pure 'pagerFillRequest' query, and when it does fire, a seek
-- plus a few screens' worth of lines. Called wherever the view can move without
-- passing through its own key handler — startup, a background load landing, a
-- resize.
fillPagerNow :: Drv -> IORef Editor -> IO ()
fillPagerNow _drv ref = do
  modifyIORef' ref resumeReading
  ed <- readIORef ref
  case pagerFillRequest ed of
    Nothing -> pure ()
    Just (path, from, n) -> case edPager ed of
      Just pg | pgPath pg == path -> do
        lns <- Pg.readPagerWindow pg from n
        modifyIORef' ref (pagerFilled from lns)
      _ -> pure ()

------------------------------------------------------------------------------
-- Crash-recovery journal (the IO half; the decisions are in "Cmedit.Journal"
-- and the pure spine at 'journalRequests' / 'journalLiveKeys')
--
-- Nothing here may endanger a real file. Every path in this section is inside
-- one directory of our own, the save path is not touched by any of it, and a
-- failure at any point is a status-line note — never a dialog, never a block,
-- never a reason a save does not happen. That is why every operation below is
-- wrapped in 'try' and its result thrown away.

-- | @~\/.cache\/cmedit\/journal@ (respecting @XDG_CACHE_HOME@). Resolved once
-- at startup; the directory itself is created lazily, on the first write.
journalDirPath :: IO FilePath
journalDirPath = (</> "journal") <$> getXdgDirectory XdgCache "cmedit"

-- Journals for files that no longer exist are removed once they are this old.
-- An untitled journal has no file to check, so age alone retires it.
journalMaxAgeSecs :: Double
journalMaxAgeSecs = 30 * 24 * 3600

-- Ceiling on the whole journal directory, evicting oldest-first. Without it a
-- long-lived @~/.cache@ could accumulate every buffer ever left unsaved.
journalDirCapBytes :: Integer
journalDirCapBytes = 256 * 1024 * 1024

-- | Create the journal directory if it isn't there, restricted to its owner.
--
-- The 0700 is not decoration: these files hold the /content/ of whatever was
-- being edited, and @~/.cache@ is not private by default under a permissive
-- umask. 'setPrivateMode' is the platform layer's (a no-op on Windows, whose
-- profile directory is already per-user).
ensureJournalDir :: FilePath -> IO ()
ensureJournalDir dir = do
  createDirectoryIfMissing True dir
  setPrivateMode dir

-- | Hold the journal gate: the mutual exclusion that every mutation of
-- 'drvJournals', and every rename of a journal into place, runs under.
--
-- The flag it carries is "are journal writes still wanted", which
-- 'dropJournalsOnExit' clears. Held for a rename and a couple of set
-- operations and never across the serialisation or the bulk write, so a
-- background writer cannot make the event loop wait on it for more than
-- microseconds.
withJournalGate :: Drv -> (Bool -> IO a) -> IO a
withJournalGate drv act =
  modifyMVar (drvJournalGate drv) (\open -> (,) open <$> act open)

-- What became of one journal write. A skip is not a failure: it means the
-- document stopped being worth journalling while we were writing it.
data JournalOutcome = JWrote | JSkipped | JFailed
  deriving (Eq)

-- | Write one journal atomically: a temp file beside it, then a rename — the
-- same discipline 'saveFile' uses, so a crash mid-write leaves the previous
-- journal intact rather than a half one. The temp file is deliberately not
-- named @.cmj@, so the startup scan can never mistake it for a journal.
--
-- The rename is where the liveness re-check lives (see 'writeJournals'): the
-- bytes were serialised from a document that may since have been saved, closed
-- or reverted, and putting the file in place then would leave a journal for a
-- document nothing will ever sweep — the next startup would offer to "recover"
-- work the user had already saved.
writeJournalFile :: Drv -> IORef Editor -> FilePath -> FilePath -> Journal
                 -> IO JournalOutcome
writeJournalFile drv editorRef dir name j = do
  let path = dir </> name
      tmp  = path ++ ".tmp"
  r <- try $ do
    BS.writeFile tmp (J.serializeJournal j)
    withJournalGate drv $ \open -> do
      ed <- readIORef editorRef
      if open && name `elem` journalLiveKeys ed
        then do renameFile tmp path
                modifyIORef' (drvJournals drv) (Set.insert name)
                pure JWrote
        else do discard tmp
                pure JSkipped
  pure $ case r :: Either SomeException JournalOutcome of
    Left _  -> JFailed
    Right o -> o
  where discard t = void (try (removeFile t) :: IO (Either SomeException ()))

-- | The debounced write-behind: journal every modified document whose journal
-- is out of date, and tell the pure model which ones now hold current content.
--
-- The pass runs on a background thread. The reason is size: a journal is a
-- whole buffer, and for a 40 MB one the serialisation and the write together
-- cost ~100 ms (measured — and the serialisation is the larger half, which is
-- why the fork happens /before/ it: 'journalRequests' hands over unforced
-- records and the writer is what forces them). On the event-loop thread that
-- is a stall between frames, which plan 0011 §4 said this feature must never
-- be. Returns False if a pass is still in flight, so the caller re-arms rather
-- than starting a second writer over the same temp files.
--
-- Backgrounding introduces exactly two races, and 'withJournalGate' closes
-- both:
--
--   * __The document is saved while its journal is being written.__ The sweep
--     runs on the event-loop thread and cannot delete a file that does not
--     exist yet, so the /writer/ re-checks 'journalLiveKeys' under the gate
--     immediately before the rename and drops the temp file instead if the
--     answer changed. Sweep and rename exclude each other, so whichever runs
--     second sees the other's work: rename-then-sweep leaves the name in
--     'drvJournals' for the sweep to delete, and sweep-then-rename finds the
--     document no longer live. (The unlocked fast path in 'sweepJournals' is
--     safe for the same reason — missing an insert there means the writer's
--     own check is what handles it.)
--   * __The session quits while a journal is being written__, which would put
--     a journal back after 'dropJournalsOnExit' had removed it, and offer it
--     at the next startup. Quitting closes the gate; a writer that finds it
--     closed discards.
--
-- The completion travels back through the search queue like every other
-- background result, carrying the edit counter each record captured rather
-- than the document's counter now — see 'journalsWritten'.
--
-- A failure is reported once and then kept quiet: the condition (an unwritable
-- cache directory, a full disk) will not fix itself in two seconds, and a
-- status line that says so on every tick would be worse than useless.
writeJournals :: Drv -> IORef Editor -> IO Bool
writeJournals drv editorRef = do
  busy <- readIORef (drvJournalRun drv)
  if busy
    then pure False
    else do
      ed <- readIORef editorRef
      let reqs = journalRequests ed
      unless (null reqs) $ do
        getMonotonicTime >>= writeIORef (drvJournalLast drv)
        writeIORef (drvJournalRun drv) True
        startJob drv JJournal
          (journalPass drv editorRef reqs
             `finally` writeIORef (drvJournalRun drv) False)
      pure True

-- | One write-behind pass, on its own thread. Forcing each 'Journal' — which
-- is where a CSV table is serialised and a buffer is flattened and encoded —
-- happens here, inside 'writeJournalFile', not on the caller's thread.
journalPass :: Drv -> IORef Editor -> [(FilePath, Int, Journal)] -> IO ()
journalPass drv editorRef reqs = do
  let dir = drvJournalDir drv
  made <- try (ensureJournalDir dir) :: IO (Either SomeException ())
  outs <- forM reqs $ \(name, sq, j) -> case made of
            Left _  -> pure (JFailed, (name, sq))
            Right _ -> do o <- writeJournalFile drv editorRef dir name j
                          pure (o, (name, sq))
  let done   = [ p | (JWrote, p) <- outs ]
      failed = length [ () | (JFailed, _) <- outs ]
  unless (null done && failed == 0) $
    atomically (writeTQueue (drvSearchQ drv) (SMJournal done failed))

-- | Delete every journal this session is responsible for that no longer
-- describes anything recoverable. Called after each batch; a set difference
-- and, almost always, no syscall at all.
sweepJournals :: Drv -> Editor -> IO ()
sweepJournals drv ed = do
  mine0 <- readIORef (drvJournals drv)
  -- The overwhelmingly common case: this session has written no journal, so
  -- there is nothing that could need removing, nothing to compute, and no
  -- reason to touch the gate. A background write that lands between this read
  -- and the next batch is covered by its own liveness check at rename time.
  unless (Set.null mine0) $ withJournalGate drv $ \_ -> do
    mine <- readIORef (drvJournals drv)
    let stale = mine `Set.difference` Set.fromList (journalLiveKeys ed)
    unless (Set.null stale) $ do
      mapM_ (removeJournalFile (drvJournalDir drv)) (Set.toList stale)
      modifyIORef' (drvJournals drv) (`Set.difference` stale)

-- | Teardown: remove this session's journals — but only if the user actually
-- quit.
--
-- This runs from the same @finally@ that persists the recents, which also runs
-- when a terminating signal tore us down. That distinction is the whole point:
-- a SIGHUP is an SSH connection dropping, which is precisely the case the
-- journal exists for, and deleting the journals there would defeat the
-- feature in its headline scenario. 'edQuit' is set only by a quit flow, and
-- a quit flow has already asked about (and been told to discard) every unsaved
-- change — so it is the one exit after which there is nothing left to recover.
--
-- Closing the gate is what makes this final even with a write in flight: a
-- writer that has serialised a journal but not yet renamed it into place finds
-- the gate shut and throws its temp file away, instead of recreating a journal
-- the user has just been asked about and chosen to discard.
dropJournalsOnExit :: Drv -> Editor -> IO ()
dropJournalsOnExit drv edF = when (edQuit edF) $ do
  mine <- modifyMVar (drvJournalGate drv) $ \_ -> do
            ms <- readIORef (drvJournals drv)
            writeIORef (drvJournals drv) Set.empty
            pure (False, ms)
  mapM_ (removeJournalFile (drvJournalDir drv)) (Set.toList mine)

removeJournalFile :: FilePath -> FilePath -> IO ()
removeJournalFile dir name = do
  r <- try (removeFile (dir </> name)) :: IO (Either SomeException ())
  pure (either (const ()) id r)

-- | The startup pass: collect the journal directory, then offer whatever is
-- left over from a previous session.
--
-- Order matters. Garbage collection runs first so the scan never reads a
-- journal that is about to be thrown away, and the size cap runs before
-- anything is read so a runaway cache cannot be slurped into memory on the way
-- to being deleted. Reading is capped per journal at 'maxOpenBytes', the same
-- limit that governs opening the file it came from.
--
-- Every step is best-effort: this runs before the first frame, and no state of
-- the cache directory may stop the editor from starting.
startupJournals :: FilePath -> Editor -> IO Editor
startupJournals dir ed = do
  r <- try (scan) :: IO (Either SomeException [RecoverItem])
  let items = either (const []) id r
  -- Seed the untitled numbering past every journal still on disk — recovered
  -- or kept — so a fresh untitled buffer cannot be numbered over one of them.
  pure . openRecoverDialog items
       . seedJournalIds (mapMaybe (J.untitledIndexOf . riKey) items) $ ed
  where
    scan = do
      exists <- doesDirectoryExist dir
      if not exists then pure [] else do
        names <- listDirectory dir
        gcJournalDir dir names
        survivors <- filterM (doesFileExist . (dir </>))
                             (filter J.isJournalFileName names)
        mapMaybe id <$> mapM (readRecoverItem dir) survivors

-- One journal file, if it is one we can use and its document is worth
-- offering back.
readRecoverItem :: FilePath -> FilePath -> IO (Maybe RecoverItem)
readRecoverItem dir name = do
  r <- try $ do
    sz <- getFileSize (dir </> name)
    if sz > maxOpenBytes then pure Nothing else do
      bs <- BS.readFile (dir </> name)
      case J.parseJournal bs of
        Nothing -> pure Nothing
        Just j  -> do
          -- The journal's own baseline is what it was written against; this is
          -- the file's mtime *now*, which is the other half of the question.
          now <- maybe (pure Nothing) fileMtime (jPath j)
          pure (Just (RecoverItem name (J.classifyJournal j now) j))
  pure $ case r :: Either SomeException (Maybe RecoverItem) of
    Left _  -> Nothing
    Right x -> x

-- | Bounded housekeeping over the journal directory: one listing, one stat per
-- entry, and at most one read per journal that survives both rules.
--
--   * Anything over the directory cap goes, oldest first. Size is checked
--     before content is, so this never has to read what it is deleting.
--   * A journal older than 'journalMaxAgeSecs' whose file is gone (or which
--     never had one) goes: it describes work that can no longer be placed.
--     A recent one is kept however hopeless it looks — the journal may be the
--     only surviving copy, which is exactly when it earns its keep.
--   * Stray @.tmp@ files (a crash between write and rename) go unconditionally.
gcJournalDir :: FilePath -> [FilePath] -> IO ()
gcJournalDir dir names = do
  forM_ (filter (".tmp" `isSuffixOf`) names) (removeJournalFile dir)
  stats <- fmap (mapMaybe id) $ forM (filter J.isJournalFileName names) $ \n -> do
    r <- try (do sz <- getFileSize (dir </> n)
                 mt <- getModificationTime (dir </> n)
                 pure (n, sz, mt))
    pure (either (const Nothing) Just (r :: Either SomeException (FilePath, Integer, UTCTime)))
  -- Oldest first, so the eviction order and the age test read the same way.
  let byAge = sortOn (\(_, _, mt) -> mt) stats
      overCap = evict (sum [ sz | (_, sz, _) <- byAge ]) byAge
      evict total ((n, sz, _) : rest)
        | total > journalDirCapBytes = n : evict (total - sz) rest
      evict _ _ = []
  mapM_ (removeJournalFile dir) overCap
  now <- getCurrentTime
  forM_ [ x | x@(n, _, _) <- byAge, n `notElem` overCap ] $ \(n, _, mt) ->
    when (realToFrac (diffUTCTime now mt) > journalMaxAgeSecs) $ do
      orphan <- journalIsOrphan (dir </> n)
      when orphan (removeJournalFile dir n)

-- Does this (old) journal describe a file that is no longer there — or no file
-- at all? Only asked of journals past the age limit, so the read is rare.
journalIsOrphan :: FilePath -> IO Bool
journalIsOrphan path = do
  r <- try $ do
    bs <- BS.readFile path
    case J.parseJournal bs >>= jPath of
      Nothing -> pure True                   -- untitled, and long past its day
      Just p  -> not <$> doesFileExist p
  pure (either (const True) id (r :: Either SomeException Bool))

------------------------------------------------------------------------------
-- Command-line conversion
--
-- Every reading view in this editor turns some awkward format into text a
-- terminal can show; the same work makes it a converter, and a converter is
-- what you want when the terminal is not there. @cmedit paper.pdf > paper.txt@
-- writes the text to stdout and one line about it to stderr, which is the only
-- arrangement that works with a redirect: the description has to go somewhere
-- other than the thing being redirected.
--
-- No flag is needed because the editor cannot run without a terminal on stdout
-- anyway, so a redirected stdout can only mean this. (@--convert@ forces it
-- when stdout /is/ a terminal, for a quick look.)

-- | Convert each named file to text (or CSV) on stdout, describing each on
-- stderr. Returns 'False' if any of them could not be converted.
convertFiles :: Config -> Int -> [FilePath] -> IO Bool
convertFiles cfg sheetNo paths = do
  hSetBinaryMode stdout True
  -- The descriptions carry arrows and quotes, and stderr's encoding follows
  -- the locale — which under LANG=C would make writing one an exception
  -- rather than a message.
  hSetEncoding stderr utf8
  results <- forM paths $ \path -> do
    r <- convertPath cfg sheetNo path
    case r of
       Left err -> hPutStrLn stderr ("cmedit: " ++ err) >> pure False
       Right (txt, desc) -> do
         BS.hPutStr stdout (TE.encodeUtf8 txt)
         hFlush stdout
         -- After the write, so the line describes something that happened.
         hPutStrLn stderr desc
         pure True
  pure (and results)

-- | One file's converted text, and a line describing what was read and what
-- came out of it.
--
-- The formats each go to whatever plainly holds them: a spreadsheet is CSV, a
-- document is text. An image has no text and says so rather than emitting
-- nothing; a file too large for a buffer is /already/ text, and saying so
-- beats spending a gigabyte of reading to copy it.
convertPath :: Config -> Int -> FilePath -> IO (Either String (T.Text, String))
convertPath cfg sheetNo path = do
  isDir  <- doesDirectoryExist path
  exists <- doesFileExist path
  -- A missing path is a new empty buffer to the editor, which is exactly right
  -- there and exactly wrong here: there is nothing to convert, and reporting
  -- "0 characters" for a typo would be worse than saying so.
  if | isDir      -> pure (Left (nm ++ " is a directory"))
     | not exists -> pure (Left (nm ++ ": no such file"))
     | otherwise  -> convertOutcome <$> classifyFileWith (cfgPagedView cfg) path
  where
    nm = takeFileName path

    convertOutcome o = case o of
      OutError e   -> Left e
      OutImage _ _ -> Left (nm ++ " is an image \x2014 there is no text in it to convert")
      OutPaged _   -> Left (nm ++ " is already plain text, and too large to load \x2014 use cat")
      OutPdf _ pd  -> ok (Pdf.pdfPlainText pd)
                         ("PDF, " ++ count (Pdf.pdfPageCount pd) "page")
      OutDoc _ rd  -> ok (Rtf.rtfPlainText rd)
                         (T.unpack (originName (rdOrigin rd)) ++ ", "
                          ++ count (Rtf.rtfParCount rd) "paragraph")
      OutDocx _ rd _ _ _ -> ok (Rtf.rtfPlainText rd)
                         (T.unpack (originName (rdOrigin rd)) ++ ", "
                          ++ count (Rtf.rtfParCount rd) "paragraph")
      OutBook _ wb -> book wb
      OutText p lr
        -- An .rtf is text on disk, so it arrives as a buffer of markup — and
        -- markup is the one thing nobody redirecting this wants.
        | isRtfPath p ->
            let rd = Rtf.mkRtfDoc 0 (bufLines (lrBuffer lr))
            in ok (Rtf.rtfPlainText rd)
                  ("RTF document, " ++ count (Rtf.rtfParCount rd) "paragraph")
        | otherwise ->
            let txt = bufferToText Cmedit.TextBuffer.LF (lrFinalNewline lr) (lrBuffer lr)
                what | isArchivePath p = "archive listing"
                     | otherwise       = "text"
            in ok txt what

    ok txt what = Right (txt, nm ++ ": " ++ what ++ " \x2192 " ++ produced txt)
    produced txt = count (T.length txt) "character"
    count n unit = show n ++ " " ++ unit ++ (if n == 1 then "" else "s")

    originName org = case org of
      RtfFromContainer f -> f
      RtfFromBuffer      -> T.pack "document"

    -- A CSV holds one table, so a workbook converts one sheet — the first
    -- unless told otherwise, and the description says which and how to get
    -- the rest. Emitting all of them would produce something that is not a
    -- CSV at all.
    book wb =
      let n = Xlsx.wbCount wb
          k = max 0 (min (n - 1) (sheetNo - 1))
      in case Seq.lookup k (wbSheets wb) of
           Nothing -> Left (nm ++ " has no sheets")
           Just v  ->
             let txt = Csv.csvToText v
                 name = maybe T.empty id (Seq.lookup k (wbNames wb))
                 more | n > 1 = "  (of " ++ show n ++ "; --sheet N for the others)"
                      | otherwise = ""
             in Right ( txt
                      , nm ++ ": workbook, sheet " ++ show (k + 1) ++ " \x201c"
                        ++ T.unpack name ++ "\x201d \x2192 "
                        ++ count (Csv.nRows v) "row" ++ ", "
                        ++ count (Csv.nCols v) "column" ++ " as CSV" ++ more )

-- | Decode a document to searchable text for the workspace search's
-- "search in documents" option, or 'Nothing' if it is not one after all.
--
-- It goes through 'classifyFileWith', which is the point: the text searched is
-- byte-for-byte the text the reading view would show, so a hit is always
-- something the user can then see. Reimplementing a lighter-weight extraction
-- here would be faster and would eventually disagree with the view, which is
-- the one failure this feature cannot afford — a search that finds a phrase the
-- reader cannot then find is worse than one that never looked.
--
-- Runs on a grep worker, never on the main thread.
extractDocFile :: FilePath -> IO (Maybe DocText.DocExtract)
extractDocFile path = do
  o <- try (classifyFileWith False path) :: IO (Either SomeException LoadOutcome)
  pure $ case o of
    Left _   -> Nothing
    Right ok -> case ok of
      OutPdf  _ pd -> Just (DocText.extractPdf pd)
      OutDoc  _ rd -> Just (DocText.extractRtf (rtfKindOf path) rd)
      OutDocx _ rd _ _ _ -> Just (DocText.extractRtf (rtfKindOf path) rd)
      OutBook _ wb -> Just (DocText.extractBook wb)
      -- An .rtf is text on disk, so it arrives as a buffer of markup; the
      -- searchable document is what parsing that markup yields, exactly as in
      -- 'convertPath'.
      OutText p lr
        | isRtfPath p -> Just (DocText.extractRtf S.DKWord
                                 (Rtf.mkRtfDoc 0 (bufLines (lrBuffer lr))))
      -- Anything else means the container did not map to a reading view and
      -- fell back to its archive listing. Searching that would report matches
      -- on the names of members inside the file, which is not what "search in
      -- documents" promises, so it is skipped.
      _ -> Nothing
  where
    rtfKindOf p = if isEpubPath p then S.DKBook else S.DKWord

-- | Read at most @n@ bytes from the front of a file (for magic-number and
-- binary sniffing without slurping).
readHead :: FilePath -> Int -> IO (Maybe BS.ByteString)
readHead path n = do
  r <- try (withBinaryFile path ReadMode (\h -> BS.hGet h n))
         :: IO (Either SomeException BS.ByteString)
  pure (either (const Nothing) Just r)

-- | Read at most @n@ bytes from an absolute offset. The ZIP reader needs the
-- /end/ of a file whose front it must never touch, which is the one place a
-- seek buys something a whole-file read cannot.
readAt :: FilePath -> Integer -> Int -> IO (Maybe BS.ByteString)
readAt _    _   n | n <= 0 = pure (Just BS.empty)
readAt path off n = do
  -- trySync: a job killed in the middle of a read must die, not carry on
  -- with "no bytes" (and post a result built from that)
  r <- trySync (withBinaryFile path ReadMode
                  (\h -> hSeek h AbsoluteSeek (max 0 off) >> BS.hGet h n))
  pure (either (const Nothing) Just r)

-- | Read an archive's table of contents: the two short reads, whatever the
-- archive's size. The tail holds the end-of-central-directory record; that
-- record points at the central directory. Nothing is decompressed here, so an
-- archive whose members are encrypted reads exactly like one whose members are
-- not.
archiveDir :: FilePath -> IO (Either String (Integer, Z.Eocd, [Z.ZipEntry]))
archiveDir path = do
  msz <- fileSizeSafe path
  case msz of
    Nothing -> pure (Left "cannot measure the archive")
    Just sz -> do
      let tlen = fromInteger (min (toInteger Z.eocdSearchBytes) sz)
      mtl <- readAt path (sz - toInteger tlen) tlen
      case mtl of
        Nothing -> pure (Left "cannot read the end of the archive")
        Just tl -> case Z.findEocd tl (sz - toInteger (BS.length tl)) of
          Left err -> pure (Left err)
          Right ec -> do
            mcd <- readAt path (Z.ecCdOff ec)
                     (fromInteger (min Z.maxCentralBytes (Z.ecCdSize ec)))
            pure $ case mcd of
              Nothing -> Left "cannot read the archive's central directory"
              Just cd -> fmap ((,,) sz ec) (Z.parseCentral (Z.ecPrefix ec) cd)

-- | Turn a ZIP archive into its read-only listing document ("Cmedit.Zip").
--
-- The result is an ordinary 'OutText' outcome, which is the point: from here
-- on the listing is just a read-only buffer, and every installer, view and
-- key handler downstream needs to know nothing about archives.
zipOutcome :: FilePath -> IO LoadOutcome
zipOutcome path = listingOutcome path Nothing

-- The listing, optionally prefaced with why a reading view was not shown
-- instead. That preface is the whole graceful floor: every failure anywhere in
-- the container readers below lands here, so a damaged @.docx@ opens as its
-- table of contents and says what went wrong, rather than refusing.
listingOutcome :: FilePath -> Maybe String -> IO LoadOutcome
listingOutcome path mnote = do
  mt <- fileMtime path
  r  <- archiveDir path
  pure $ case r of
    Left err -> bad err
    Right (sz, ec, es) ->
      let txt = Z.zipListing (takeFileName path) sz es (Z.ecComment ec)
          txt' = case mnote of
                   Nothing -> txt
                   Just n  -> T.pack ("\x26a0 " ++ n ++ "\n\n") <> txt
      in OutText path
           (LoadResult (fromText txt') Cmedit.TextBuffer.LF Utf8 True True mt)
  where bad msg = OutError (takeFileName path ++ ": " ++ msg)

------------------------------------------------------------------------------
-- Container reading views (DOCX / EPUB / XLSX)
--
-- The shape of all three: read the table of contents (cheap, and needed for
-- the listing anyway), decide from the /member names/ which format this is,
-- then extract and map only the members that format actually needs. Nothing
-- reads the archive as a whole, so a 1 GB @.docx@ full of photographs costs
-- the members its text lives in and no more.
--
-- Every failure returns @Left@ and every @Left@ becomes the listing plus a
-- note. That is deliberate and is the same shape as the image view's
-- half-block fallback: the floor is always something the user can look at.

-- | An archive, as the best view of it we can build: the rendered document
-- when the container is one we read, otherwise its listing.
archiveOutcome :: FilePath -> IO LoadOutcome
archiveOutcome path = do
  r <- archiveDir path
  case r of
    Left err -> pure (OutError (takeFileName path ++ ": " ++ err))
    Right (_, _, es) -> do
      let names = map Z.zeName es
      out <- fmap (either (Just . Left) id) $ withArchive Z.maxArchiveBytes path es $ \get ->
        if | Just _ <- Docx.docxBodyMember names -> do
               -- The body is the part the shared resolver names (plan 0043
               -- §4.3), the same one the page view's parser reads, so a
               -- crafted package cannot show different documents in the two.
               rels <- either (const Nothing) Just <$> get "_rels/.rels"
               ct   <- either (const Nothing) Just <$> get "[Content_Types].xml"
               case Docx.docxBodyResolve names rels ct of
                 Just body -> Just <$> docxOutcome path get body
                 Nothing   -> pure Nothing
           | Xlsx.isXlsx names                      -> Just <$> xlsxOutcome path get
           | Epub.isEpub names                      -> Just <$> epubOutcome path get
           | Odf.isOdf names                        -> Just <$> odfOutcome path get
           | otherwise                              -> pure Nothing
      case out of
        Nothing          -> listingOutcome path Nothing
        Just (Right o)   -> pure o
        Just (Left note) -> listingOutcome path (Just note)

-- Open the archive once and hand the body a \"read this member\" function.
-- Once, because an e-book's chapters are one member each and re-opening the
-- file per chapter would turn a book into a few hundred opens.
--
-- The byte budget is the caller's: an open of the reading view spends
-- 'Z.maxArchiveBytes' (charged by 'readMember', the bytes read plus the bytes
-- they became), a page-view job its own. A failure to open or read the file
-- at all is a @Left@; anything the body decides is its own result (the
-- reading-view open's @Nothing@ means \"not a container we read\").
withArchive :: Integer -> FilePath -> [Z.ZipEntry]
            -> (MemberReader -> IO a)
            -> IO (Either String a)
withArchive budget path es = withArchiveIdx budget path (entryIndex es)

-- | One name index for an archive's entries: a member lookup is a map
-- lookup, not a walk of the central directory (a 400 000-entry archive made
-- every read O(entries)); the first entry of a name wins, as 'Z.findEntry'
-- would have it.
entryIndex :: [Z.ZipEntry] -> M.Map T.Text Z.ZipEntry
entryIndex es = M.fromListWith (\_ old -> old) [ (Z.zeName e, e) | e <- es ]

-- | 'withArchive' over an index already built (a page job's, kept with the
-- layout environment: 'deMembers').
withArchiveIdx :: Integer -> FilePath -> M.Map T.Text Z.ZipEntry
               -> (MemberReader -> IO a)
               -> IO (Either String a)
withArchiveIdx budget path idx act = do
  -- One budget for the whole open, spent by every member read from here on.
  left <- newIORef budget
  r <- trySync (withBinaryFile path ReadMode (\h -> act (readMember left h idx)))
  pure (either (\e -> Left (takeWhile (/= '\n') (show e))) Right r)

-- Extract one member by name. Two seeks: the local header (whose name and
-- extra lengths are its own, not the central directory's — see
-- 'Cmedit.Zip.localDataOffset') and then the data.
--
-- Every read is charged to the archive's budget — the bytes read plus the
-- bytes they became — and refused once it is gone. Nothing else stops a file
-- naming the same member any number of times.
readMember :: IORef Integer -> Handle -> M.Map T.Text Z.ZipEntry -> T.Text -> IO (Either String BS.ByteString)
readMember budget h idx nm = case M.lookup nm idx of
  Nothing -> pure (Left ("the archive has no \"" ++ T.unpack nm ++ "\""))
  Just e  -> do
    left <- readIORef budget
    if left <= 0 then pure (Left "the archive asks for more to be read than a document needs") else do
     -- trySync, not try: a kill is not a read error (the job must die
     -- rather than treat the member as missing and post what it has)
     r <- trySync $ do
      hSeek h AbsoluteSeek (max 0 (Z.zeOffset e))
      hdr <- BS.hGet h Z.localHeaderBytes
      case Z.localDataOffset hdr of
        Left err   -> pure (Left err)
        Right skip -> do
          hSeek h AbsoluteSeek (max 0 (Z.zeOffset e) + toInteger skip)
          -- A member written with a data descriptor can record no compressed
          -- size; reading the cap is what lets it still be read.
          let want | Z.zePacked e > 0 = min Z.maxMemberBytes (Z.zePacked e)
                   | otherwise        = Z.maxMemberBytes
          raw <- BS.hGet h (fromInteger want)
          let out = Z.memberBytes e raw
              -- Forcing the result here is what makes the charge honest:
              -- the inflating has happened by the time it is counted.
              used = toInteger (BS.length raw) + either (const 0) (toInteger . BS.length) out
          modifyIORef' budget (subtract (max 1 used))
          pure out
     pure (either (\ex -> Left (show ex)) id r)

type MemberReader = T.Text -> IO (Either String BS.ByteString)

-- | A Word document: one member, one mapping, and the formatted view.
docxOutcome :: FilePath -> MemberReader -> T.Text -> IO (Either String LoadOutcome)
docxOutcome path get body = do
  r <- stable (2 :: Int)
  case r of
    Left err -> pure (Left err)
    Right (bs, mt) -> do
      let (pars, ords, cut) = Docx.docxParsIndexed bs
          -- a body of pictures and shapes and no text still has pages
          pictures = any (\pat -> not (BS.null (snd (BS.breakSubstring pat bs)))) ["<w:drawing", "<w:pict", "<w:object"]
          note | cut       = "truncated \x2014 only part of the document is shown"
               | Seq.null pars = "no text, only pictures and shapes \x2014 Alt+T shows the pages"
               | otherwise = T.empty
          !script = complexScript pars
      pure $ if Seq.null pars && not pictures
           then Left "this document has no readable text"
           else Right (OutDocx path
                        (Rtf.mkRtfDocFrom (RtfFromContainer "DOCX") Seq.empty note pars) ords mt script)
  where
    -- The mtime every page-view job checks against is the one the body was
    -- read under: stat before and after the read, and read again (once) if
    -- the file moved in between, rather than pair new bytes with an old
    -- baseline or the other way round.
    stable n = do
      mt0 <- fileMtimeSync path
      e <- get body
      mt1 <- fileMtimeSync path
      case e of
        Left err -> pure (Left err)
        Right bs | mt0 == mt1 -> pure (Right (bs, mt1))
                 | n > 1 -> stable (n - 1)
                 | otherwise -> pure (Left "the file kept changing while it was being read")

-- | An e-book: container to package document to spine, then a chapter at a
-- time. Chapters become the formatted view's sections, so @[@ and @]@ turn
-- them and Go To reads a chapter number.
--
-- A chapter that cannot be read is /skipped/ rather than fatal: a book with
-- one damaged file is still a book. Running out of the character budget stops
-- the walk and says so, which is the same bargain the other readers make with
-- their caps.
epubOutcome :: FilePath -> MemberReader -> IO (Either String LoadOutcome)
epubOutcome path get = do
  mc <- get Epub.containerPath
  case mc of
    Left err -> pure (Left err)
    Right cbs -> case Epub.epubOpfPath cbs of
      Nothing  -> pure (Left "this e-book's container names no package document")
      Just opf -> do
        mo <- get opf
        case mo of
          Left err -> pure (Left err)
          Right obs -> do
            let base  = T.dropWhileEnd (== '/') (fst (T.breakOnEnd "/" opf))
                hrefs = take Epub.maxEpubChapters (Epub.epubSpine base obs)
            (chs, cut, skipped) <- readChapters get hrefs
            let pars  = Seq.fromList (concatMap (toList . snd) chs)
                sects = Seq.fromList (zip (scanl (+) 0 (map (Seq.length . snd) chs))
                                          (map fst chs))
                title = Epub.epubTitle obs
                note  = T.intercalate "; " (
                          [ "truncated \x2014 only part of the book is shown" | cut ]
                          -- A chapter the archive could not give us is skipped
                          -- rather than fatal, but silence about it would leave
                          -- a book quietly missing pages.
                          ++ [ T.pack (show skipped) <> " chapter"
                               <> (if skipped == 1 then "" else "s") <> " unreadable"
                             | skipped > 0 ]
                          ++ [ t | let t = title, not (T.null t) ])
            pure $ if Seq.null pars
                     then Left "this e-book has no readable chapters"
                     else Right (OutDoc path
                                  (Rtf.mkRtfDocFrom (RtfFromContainer "EPUB") sects note pars))

-- Walk the spine, stopping at the character budget. Titles come from each
-- chapter's own <title>, falling back to its first line of text and then to
-- its file name — because a chapter list of "part0007.xhtml" helps nobody.
--
-- Returns the chapters, whether the budget cut the walk short, and how many
-- the archive could not give us: a missing chapter is skipped rather than
-- fatal (a book with one damaged file is still a book) but it is /counted/,
-- because a reader who is quietly missing pages should be told.
readChapters :: MemberReader -> [T.Text]
             -> IO ([(T.Text, Seq.Seq Rtf.RtfPar)], Bool, Int)
--
-- Two budgets stop the walk, and both say so. Characters of text that came
-- out ('Epub.maxEpubChars') is the one a real book could conceivably meet;
-- bytes of markup that went in ('Epub.maxEpubBytes') is the one that bounds
-- the work, because a chapter can be sixteen megabytes with no text in it and
-- a spine can name it five thousand times.
readChapters get = go 0 0 0 []
  where
    go _ _ !bad acc [] = pure (reverse acc, False, bad)
    go !n !bytes !bad acc (hf : rest)
      | n >= Epub.maxEpubChars || bytes >= Epub.maxEpubBytes = pure (reverse acc, True, bad)
      | otherwise = do
          r <- get hf
          case r of
            Left _   -> go n bytes (bad + 1) acc rest
            Right bs ->
              let ps = Epub.htmlPars bs
                  bytes' = bytes + BS.length bs
              -- An empty chapter is not an unreadable one: plenty of books
              -- have a cover page whose whole content is an image.
              in if Seq.null ps
                   then go n bytes' bad acc rest
                   else do
                     -- Forced before the chapter's bytes go out of scope: a
                     -- lazy title is a thunk holding all sixteen megabytes
                     -- of them, once per chapter of the book.
                     title <- evaluate (chapterTitle bs hf ps)
                     go (n + parsChars ps) bytes' bad ((title, ps) : acc) rest

parsChars :: Seq.Seq Rtf.RtfPar -> Int
parsChars = sum . map (sum . map (T.length . Rtf.rrText) . Rtf.rpRuns) . toList

chapterTitle :: BS.ByteString -> T.Text -> Seq.Seq Rtf.RtfPar -> T.Text
chapterTitle bs href ps
  | not (T.null t)     = T.take 60 t
  | not (T.null first) = T.take 60 first
  | otherwise          = T.takeWhileEnd (/= '/') href
  where
    t     = T.strip (Epub.htmlTitle bs)
    first = case toList ps of
              (p : _) -> T.strip (T.concat (map Rtf.rrText (Rtf.rpRuns p)))
              []      -> T.empty

-- | An OpenDocument file: one member for both kinds, and the kind decided by
-- what is inside @\<office:body\>@ rather than by the extension or the
-- @mimetype@ member — which repackaging tools drop.
--
-- Both branches land on views that already exist: a text document is the
-- formatted view a @.docx@ uses, a spreadsheet is the grid an @.xlsx@ uses,
-- and a presentation or drawing is neither and falls through to the listing.
odfOutcome :: FilePath -> MemberReader -> IO (Either String LoadOutcome)
odfOutcome path get = do
  r <- get Odf.odfContentPath
  pure $ case r of
    Left err -> Left err
    Right bs -> case Odf.odfKind bs of
      Nothing -> Left "this OpenDocument file is not a document or a spreadsheet"
      Just Odf.OdfText ->
        let (pars, cut) = Odf.odfPars bs
            note | cut       = "truncated \x2014 only part of the document is shown"
                 | otherwise = T.empty
        in if Seq.null pars
             then Left "this document has no readable text"
             else Right (OutDoc path
                          (Rtf.mkRtfDocFrom (RtfFromContainer "ODT") Seq.empty note pars))
      Just Odf.OdfSheet ->
        let (sheets, cut) = Odf.odfSheets bs
            (filled, computed, unsupported) = Xlsx.resolveFormulas sheets
            note = T.intercalate "; " (
                     [ T.pack (show computed) <> " formulas computed" | computed > 0 ]
                     ++ [ T.pack (show unsupported) <> " not computed" | unsupported > 0 ]
                     ++ [ "some sheets truncated" | cut ]
                     -- Unlike an .xlsx, an .ods stores each cell's *displayed*
                     -- text, so the number formats are already applied and
                     -- there is nothing to warn about.
                     ++ [ "as shown by the spreadsheet" ])
        in if null filled
             then Left "this spreadsheet has no sheets"
             else Right (OutBook path (Xlsx.mkWorkbook filled note))

-- | A workbook: the sheet list in tab order, each sheet's member found through
-- the relationship table, all of them mapped to grids.
xlsxOutcome :: FilePath -> MemberReader -> IO (Either String LoadOutcome)
xlsxOutcome path get = do
  mw <- get Xlsx.workbookPath
  case mw of
    Left err -> pure (Left err)
    Right wbs -> do
      rels <- either (const []) Xlsx.relTargets <$> get "xl/_rels/workbook.xml.rels"
      strs <- either (const Seq.empty) Xlsx.sharedStrings <$> get "xl/sharedStrings.xml"
      let refs = Xlsx.sheetRefs wbs
      -- The sheets share one cell budget ('Xlsx.maxWorkbookCells'): each is
      -- read under what the ones before it left, and once that is nothing
      -- the rest are not read at all. Each grid is forced as it is built, so
      -- the count is real and the sheet's XML is not held while the next one
      -- is read.
      cellsLeft <- newIORef Xlsx.maxWorkbookCells
      sheets <- forM (zip [0 ..] (take maxSheets refs)) $ \(k, (nm, _)) -> do
        left <- readIORef cellsLeft
        if left <= 0 then pure (nm, Seq.empty, M.empty, True) else do
          r <- get (Xlsx.sheetMemberPath refs rels k)
          case r of
            Left _   -> pure (nm, Seq.empty, M.empty, False)
            Right bs -> do
              let (g, fs, cut) = Xlsx.sheetGridWithin left strs bs
              used <- evaluate (foldl' (\ !a r -> foldl' (\ !b c -> b + Xlsx.cellCost c) a r) 0 g)
              _ <- evaluate (M.size fs)
              modifyIORef' cellsLeft (subtract used)
              pure (nm, g, fs, cut)
      -- Formulas the file answered for itself are already in the grid; this
      -- fills in only the ones it left blank (a library-written workbook), and
      -- says how many it could and could not do.
      let (filled, computed, unsupported) =
            Xlsx.resolveFormulas [ (nm, g, fs) | (nm, g, fs, _) <- sheets ]
          cut = any (\(_, _, _, c) -> c) sheets
          -- The news first, the standing caveat last: the status line is
          -- clipped where the right-hand zones begin, and what a reader most
          -- needs to know is which numbers on screen cmedit worked out itself.
          note = T.intercalate "; " (
                   [ T.pack (show computed) <> " formulas computed" | computed > 0 ]
                   ++ [ T.pack (show unsupported) <> " not computed" | unsupported > 0 ]
                   ++ [ "some sheets truncated" | cut ]
                   ++ [ "only the first " <> T.pack (show maxSheets) <> " sheets"
                      | length refs > maxSheets ]
                   -- Stated rather than guessed at: see "Cmedit.Xlsx".
                   ++ [ "cached values, no number formats" ])
      pure $ if null sheets
               then Left "this workbook has no sheets"
               else Right (OutBook path (Xlsx.mkWorkbook filled note))
  where
    -- Excel itself is bounded only by memory here; a workbook with thousands
    -- of sheets is generated, not authored, and every one of them is a grid
    -- this would materialise.
    maxSheets = 256

-- Apply a load outcome to the editor via the matching pure installer.
applyOutcome :: (FilePath -> LoadResult -> Editor -> Editor)
             -> (FilePath -> Decoded -> Editor -> Editor)
             -> LoadOutcome -> Editor -> Editor
applyOutcome installText installImage o ed = case o of
  OutText p lr  -> installText p lr ed
  OutImage p im -> installImage p im ed
  -- Paged and PDF documents have no "already open" subtlety worth a second
  -- installer: both are read-only, so switching to an open copy is the only
  -- sane result.
  OutPaged pg   -> pagerLoadedNew pg ed
  OutPdf p pd   -> pdfLoadedNew p pd ed
  OutDoc p rd   -> containerDocLoadedNew p rd ed
  OutDocx p rd pm mt cx -> docxDocLoadedNew p rd pm mt cx ed
  OutBook p wb  -> workbookLoadedNew p wb ed
  OutError msg  -> setError msg ed

-- Open a path synchronously (used at startup and for Revert). The interactive
-- Open path (EffOpen) loads large files on a background thread instead.
openPath :: (FilePath -> LoadResult -> Editor -> Editor)
         -> (FilePath -> Decoded -> Editor -> Editor)
         -> FilePath -> Editor -> IO Editor
openPath installText installImage path ed =
  flip (applyOutcome installText installImage) ed
    <$> classifyFileWith (cfgPagedView (edConfig ed)) path

-- Files larger than this (but within 'maxOpenBytes') load on a background thread
-- with a spinner, so the UI stays responsive; smaller ones load inline.
asyncThresholdBytes :: Integer
asyncThresholdBytes = 2 * 1024 * 1024

-- | The same threshold for images, which is far lower because bytes on disk say
-- nothing about an image's decode cost: a 603 KiB JPEG expands to 5 MB of RGBA
-- and takes over a second of pure computation — a second of frozen editor, with
-- no spinner, under the file-size rule.
imageAsyncBytes :: Integer
imageAsyncBytes = 64 * 1024

-- | A JPEG whose frame has more pixels than this, or that has more than one
-- scan, loads on the background thread at any file size, as a JPEG XL does.
-- A small file can be a big picture (a 657-byte one can declare 6300x6300),
-- and below 'imageAsyncBytes' only the header says so. One scan of up to 4
-- MP is at most about one decode's work, a tenth of a second or so here even
-- for a hostile file with four components, which is what the inline path
-- can afford; more scans may revisit every block up to
-- @jpegVisitsPerBlock@ times before "Cmedit.Image" refuses them, which is
-- seconds at that size, so those go to the background whatever the size.
jpegAsyncPixels :: Int
jpegAsyncPixels = 4 * 1000 * 1000

-- | The size above which this file loads on the background thread. A file
-- that opens into a view that has to *decode* it (an image, a PDF) pays for
-- its content, not its size, so it crosses at 'imageAsyncBytes'; a JPEG XL
-- crosses at any size, since its compression ratios are such that a 47 KB
-- file can be a 16-megapixel picture taking seconds to decode, and so does
-- a JPEG whose header says it is big or multi-scan ('jpegAsyncPixels').
asyncThresholdFor :: FilePath -> IO Integer
asyncThresholdFor path = do
  -- (never sniffed from a stream: the read would consume its first kilobyte)
  regular <- isRegularFile path
  r <- if regular
         then try (withBinaryFile path ReadMode (\h -> do
                start <- BS.hGet h 1024
                -- A JPEG's frame header can sit behind tens of kilobytes of
                -- metadata; reading up to the threshold covers every file the
                -- answer matters for (a larger one crosses on size anyway).
                if sniffImage start == Just "JPEG"
                  then (start <>) <$> BS.hGet h (fromIntegral imageAsyncBytes - 1024)
                  else pure start))
         else pure (Right BS.empty)
         :: IO (Either SomeException BS.ByteString)
  -- An archive is here for the container reading views: listing one is two
  -- short reads, but rendering a .docx or an .epub inflates members and maps
  -- their XML, which is decode cost by any measure. Sniffing cannot tell the
  -- two apart from the first kilobyte, so every archive crosses at the lower
  -- threshold; the cost of being wrong is a spinner nobody sees.
  pure $ case r of
    -- An SVG's load is a text decode, but its picture is a parse and a
    -- raster: big ones load on the background thread like images, and the
    -- parse is a background job either way.
    _ | isSvgPath path -> imageAsyncBytes
    Right bs | sniffImage bs == Just "JPEG XL" -> -1
             | Just (px, scans) <- jpegCostHint bs
             , sniffImage bs == Just "JPEG" && (px > jpegAsyncPixels || scans > 1) -> -1
             | isJust (sniffImage bs) || Pdf.sniffPdf bs || Z.zipMagic bs -> imageAsyncBytes
    _ -> asyncThresholdBytes

-- | Format the outcome of deleting one or more snapshotted paths. Returns
-- @Right msg@ when all succeeded, or @Left err@ (for 'setError') when any
-- path failed or was already missing.
formatDeleteReport :: [(FilePath, DeleteOutcome)] -> Either String String
formatDeleteReport results =
  let total   = length results
      okCount = length [ () | (_, DelOk) <- results ]
      fails   = [ (takeFileName p, r)
                | (p, o) <- results
                , Just r <- [case o of
                               DelOk      -> Nothing
                               DelMissing -> Just "no longer exists"
                               DelErr e   -> Just e] ]
  in case fails of
       [] -> case results of
               [(p, _)] -> Right ("Deleted " ++ takeFileName p)
               _        -> Right ("Deleted " ++ show okCount ++ " items")
       ((x, reason) : more) ->
         let extra = if null more then "" else " (+" ++ show (length more) ++ " more)"
         in Left ("Deleted " ++ show okCount ++ " of " ++ show total
                  ++ "; could not delete " ++ x ++ ": " ++ reason ++ extra)

-- | Delete every snapshotted path without stopping on errors, refresh each
-- unique parent directory once, prune deleted/missing paths from folder-view
-- search results, and report the outcome.
deletePaths :: Drv -> [FilePath] -> Editor -> IO Editor
deletePaths drv paths ed = do
  results <- forM paths $ \path -> do
    o <- deleteOnePath path
    pure (path, o)
  let gone = [ p | (p, o) <- results, o == DelOk || o == DelMissing ]
      dirs = Set.toList (Set.fromList (map takeDirectory paths))
  ed1 <- foldM (\e d -> refreshExplorerDir drv d e) ed dirs
  let ed2 = pruneDirSearchPaths gone ed1
  pure $ case formatDeleteReport results of
    Right msg -> fileOpDone msg ed2
    Left err  -> setError err ed2

-- | Open one file (inline if below 'asyncThresholdFor', else on 'JLoad').
-- Returns @(ed', isAsync)@.
startOpenOne :: Drv -> FilePath -> Editor -> IO (Editor, Bool)
startOpenOne drv path ed = do
  bump stOpened drv
  cpath <- canonicalizeSafe path
  msz <- fileSizeSafe cpath
  asyncBar <- asyncThresholdFor cpath
  case msz of
    Just sz | sz > asyncBar -> do
      startJob drv JLoad (classifyFileWith (cfgPagedView (edConfig ed)) cpath
                            >>= atomically . writeTQueue (drvLoadQ drv))
      pure (beginLoading (takeFileName cpath) ed, True)
    _ -> do
      ed' <- applyPendingDoc . applyPendingJump . flip (applyOutcome setLoadedNew imageLoadedNew) ed
               <$> classifyFileWith (cfgPagedView (edConfig ed)) cpath
      pure (ed', False)

-- | Pump 'drvOpenQueue' until either empty or an async 'JLoad' starts.
drainOpenQueue :: Drv -> Editor -> IO Editor
drainOpenQueue drv = go
  where
    go ed = do
      next <- atomicModifyIORef' (drvOpenQueue drv) $ \q -> case q of
        []       -> ([], Nothing)
        (p : ps) -> (ps, Just p)
      case next of
        Nothing -> pure ed
        Just p  -> do
          (ed', isAsync) <- startOpenOne drv p ed
          if isAsync then pure ed' else go ed'

-- | A folder's names and whether each is a folder, for the path field and
-- the breadcrumb lists: at most 'maxDirEntries' (sorted), forced here so no
-- lazy listing reaches the event loop; 'Left' says why it cannot be read.
peekListing :: FilePath -> IO (Either String [(String, Bool)])
peekListing dir = do
  r <- trySync (listDirectory dir)
  case r of
    Left e -> pure (Left ("Cannot read " ++ dir ++ ": " ++ ioReason e))
    Right names -> do
      -- (one past the cap, so the hub can say the listing was cut)
      ents <- forM (take (maxDirEntries + 1) (sort names)) $ \n -> do
        d <- either (const False) id <$> trySync (doesDirectoryExist (dir </> n))
        let !n' = forceStr n
        pure (n', d)
      let !k = length ents
      k `seq` pure (Right ents)
  where forceStr x = foldr seq () x `seq` x

-- | Where a typed path leads (canonical): a folder that can be opened, a
-- file (or anything else) that exists, or why not. Read access is asked of
-- the system ('getPermissions'), not found by listing the folder.
resolveTyped :: FilePath -> IO DirResolve
resolveTyped p = do
  ex <- trySync (doesPathExist p)
  case ex of
    Right True -> do
      c <- canonicalizeSafe p
      isD <- trySync (doesDirectoryExist c)
      case isD of
        Right True -> do
          perm <- trySync (getPermissions c)
          pure $ case perm of
            Right pm | readable pm && searchable pm -> ResolvedDir c
            Right _ -> ResolveFailed (T.pack ("Cannot open " ++ c ++ ": permission denied"))
            Left e -> ResolveFailed (T.pack ("Cannot open " ++ c ++ ": " ++ ioReason e))
        _ -> pure (ResolvedFile c)
    Right False -> do
      -- (a folder above it that cannot be searched hides it: say so)
      let parent = takeDirectory p
      pperm <- trySync (getPermissions parent)
      pure $ case pperm of
        Right pm | not (searchable pm) -> ResolveFailed (T.pack ("Cannot look inside " ++ parent ++ ": permission denied"))
        _ -> ResolveFailed (T.pack ("No such file or folder: " ++ p))
    Left e -> pure (ResolveFailed (T.pack ("Cannot open " ++ p ++ ": " ++ ioReason e)))

-- | A short reason for a failed file-system call.
ioReason :: SomeException -> String
ioReason e = case fromException e of
  Just ioe | isPermissionError ioe -> "permission denied"
           | isDoesNotExistError ioe -> "it does not exist"
  _ -> takeWhile (/= '\n') (show e)

-- | Bump the monotonic folder-listing generation counter for @path@.
bumpDirListGen :: Drv -> FilePath -> IO Int
bumpDirListGen drv path = atomicModifyIORef' (drvDirListGen drv) $ \(n, m) ->
  let !n' = n + 1
      !m' = M.insert path n' m
  in ((n', m'), n')

-- | Is @gen@ still the latest folder-listing generation for @path@?
dirListGenCurrent :: FilePath -> Int -> M.Map FilePath Int -> Bool
dirListGenCurrent path gen genMap = M.lookup path genMap == Just gen

-- | Should a finished folder listing reveal @path@ in the explorer? Only when
-- requested (@Just wantExpSel@), the folder view is still showing @path@, and
-- the explorer's selection has not been moved by the user since the request.
shouldRevealAfterList :: Maybe (Maybe FilePath) -> FilePath -> Editor -> Bool
shouldRevealAfterList Nothing _ _ = False
shouldRevealAfterList (Just wantExpSel) path ed =
  fmap dvPath (edDirView ed) == Just path
  && (edExplorer ed >>= fmap fnPath . Br.selectedNode) == wantExpSel

-- List a directory for the file browser as (fullPath, isDirectory, size) tuples
-- (size is Nothing for directories). Unreadable directories yield an empty
-- listing rather than an error. Uses 'trySync' so a killed 'JDirList' stops
-- instead of posting an empty listing, and bounds work to @maxDirEntries + 1@
-- (enough for 'DirView.dirLoaded' to detect truncation).
listEntries :: FilePath -> IO [(FilePath, Bool, Maybe Integer)]
listEntries dir = either (const []) id <$> listEntriesE dir

-- | 'listEntries', saying why a folder could not be listed (the folder view
-- reports it, and Back skips a folder that has gone: plan 0050, section 3).
listEntriesE :: FilePath -> IO (Either String [(FilePath, Bool, Maybe Integer)])
listEntriesE dir = do
  r <- trySync (listDirectory dir)
  case r of
    Left e -> do
      there <- either (const False) id <$> trySync (doesDirectoryExist dir)
      pure (Left (if there then "Cannot read " ++ dir ++ ": " ++ ioReason e
                  else "Folder no longer exists: " ++ dir))
    Right names -> fmap Right $ forM (take (maxDirEntries + 1) (sort names)) $ \n -> do
      let p = dir </> n
      isd <- doesDirectoryExist p
      sz  <- if isd then pure Nothing else fileSizeSafe p
      pure (p, isd, sz)

-- | Expand the explorer tree so the given (changed) files become visible: load
-- any not-yet-listed ancestor directories, expand them, and select the first
-- file. Used after a staged Replace All so the user can walk the dirty files.
revealInExplorer :: [FilePath] -> Editor -> IO Editor
revealInExplorer paths ed = case edExplorer ed of
  Nothing  -> pure ed
  Just br0 -> do
    let root    = fnPath (brRoot br0)
        targets = filter (Br.isUnderDir root) paths
    br1 <- foldM (revealPath root) br0 targets
    let br2 = case targets of (p : _) -> Br.selectPath p br1; [] -> br1
        th  = explorerTreeHeight ed
    pure ed { edExplorer = Just (Br.scrollInto th br2) }

-- | Reveal @path@ in the explorer panel (without taking keyboard focus) when
-- @path@ is under the workspace root. With @expandSelf = True@ (folder-view
-- navigation into a directory), @path@ itself is expanded too; with @False@
-- (selection sync to a tile), only strict ancestors are expanded.
revealInExplorerPath :: Bool -> FilePath -> Editor -> IO Editor
revealInExplorerPath expandSelf path ed = case edExplorer ed of
  Nothing -> pure ed
  Just br0 -> do
    let root = fnPath (brRoot br0)
    if not (Br.isUnderDir root path) then pure ed else do
      br1 <- revealPath root br0 (if expandSelf then path </> "_" else path)
      let br2 = Br.selectPath path br1
      pure ed { edExplorer = Just (Br.scrollInto (explorerTreeHeight ed) br2) }

-- | The folder view's listing (plan 0050, section 4b): 'listEntriesE' with
-- each entry's date and its local UTC offset, from one 'listStat' per
-- entry, and the local date it was read on. The same names, order and cap.
-- Runs in a job ('JDirList'), and synchronously for the re-lists after file
-- operations and the freshness poll as before (one stat per entry, down
-- from the two 'listEntries' takes).
listItemsE :: FilePath -> IO (Either String ([DV.ListItem], Maybe Day))
listItemsE dir = do
  r <- trySync (listDirectory dir)
  case r of
    Left e -> do
      there <- either (const False) id <$> trySync (doesDirectoryExist dir)
      pure (Left (if there then "Cannot read " ++ dir ++ ": " ++ ioReason e
                  else "Folder no longer exists: " ++ dir))
    Right names -> do
      items <- forM (take (maxDirEntries + 1) (sort names)) $ \n -> do
        let p = dir </> n
        st <- listStat p
        case st of
          Just (isd, sz, mt) -> do
            tz <- either (const 0) timeZoneMinutes <$> trySync (getTimeZone mt)
            let !item = DV.ListItem p isd (if isd then Nothing else Just sz) (Just mt) tz
            pure item
          Nothing -> pure (DV.ListItem p False Nothing Nothing 0)
      today <- localToday
      pure (Right (items, today))

-- | Today's local date, if the clock and the zone can be read.
localToday :: IO (Maybe Day)
localToday = do
  r <- trySync $ do
    now <- getCurrentTime
    tz <- getTimeZone now
    pure $! DV.localDayOf (timeZoneMinutes tz) now
  pure (either (const Nothing) Just r)

-- Ensure every ancestor directory of @p@ (under @root@) is loaded and expanded.
-- Only missing ancestors are listed, and each listing is capped by 'maxDirEntries'.
revealPath :: FilePath -> Browser -> FilePath -> IO Browser
revealPath root br0 p = foldM ensure br0 (Br.ancestorDirs root p)
  where
    ensure br dir = case Br.nodeAt dir br of
      Just n | isNothing (fnChildren n) -> do    -- not listed yet: load then expand
        entries <- listEntries dir
        pure (Br.fillChildren dir entries br)
      Just _  -> pure (Br.expandAt dir br)        -- already loaded: just expand
      Nothing -> pure br                          -- parent not loaded (shouldn't happen going shallow→deep)

-- The size of a file in bytes, or Nothing if it can't be stat'd.
fileSizeSafe :: FilePath -> IO (Maybe Integer)
fileSizeSafe p = do
  -- (trySync: archiveDir runs on jobs, which a kill must stop)
  r <- trySync (getFileSize p)
  pure (either (const Nothing) Just r)

canonicalizeSafe :: FilePath -> IO FilePath
canonicalizeSafe p = do
  r <- try (canonicalizePath p) :: IO (Either SomeException FilePath)
  case r of
    Left _ -> pure p
    Right c
      | c == p -> pure c
      -- A process substitution (@/dev/fd/63@) resolves to a name like
      -- @pipe:[4711]@ that exists nowhere; keep the path that can be opened.
      | otherwise -> do
          okC <- try (doesPathExist c) :: IO (Either SomeException Bool)
          okP <- try (doesPathExist p) :: IO (Either SomeException Bool)
          let yes = either (const False) id
          pure (if not (yes okC) && yes okP then p else c)

------------------------------------------------------------------------------
-- Background workspace-search walker

-- | The workspace term search: a 'runScan' whose matcher is the user's query
-- (compiled once; an invalid regex yields no matches at all).
runWalker :: TQueue SearchMsg -> TVar Int -> SearchReq -> IO ()
runWalker q genRef req = runScan ScanSpec
  { scRoot       = sqRoot req
  , scInclude    = sqInclude req
  , scExclude    = sqExclude req
  , scSkip       = sqSkip req
  , scAlive      = (gen ==) <$> readTVarIO genRef
  , scMatcherFor = const (either (const Nothing) (Just . S.matcherLine)
                            (S.compileMatcher (sqCase req) (sqWord req) (sqRegex req) (sqTerm req)))
  , scEmit       = \fr -> atomically (writeTQueue q (SMFile gen fr))
  , scProgress   = \n -> atomically (writeTQueue q (SMProgress gen n))
  , scDone       = \n trunc -> do atomically (writeTQueue q (SMProgress gen n))
                                  atomically (writeTQueue q (SMDone gen trunc))
  , scDocs       = sqDocs req
  }
  where gen = sqGen req

-- | A background go-to-definition scan: walk only the file formats we can
-- detect definitions in, matching each line against the language's definition
-- shapes for the requested identifier.
runDefWalker :: TQueue SearchMsg -> TVar Int -> DefReq -> IO ()
runDefWalker q genRef req = runScan ScanSpec
  { scRoot       = dfRoot req
  , scInclude    = D.defExtensionGlobs
  , scExclude    = []
  , scSkip       = dfSkip req
  , scAlive      = (gen ==) <$> readTVarIO genRef
  , scMatcherFor = \path -> (\lg -> D.defLineCols lg (dfName req)) <$> D.langOf path
  , scEmit       = \fr -> atomically (writeTQueue q (SMDefFile gen fr))
  , scProgress   = \_ -> pure ()
  , scDone       = \_ _ -> atomically (writeTQueue q (SMDefDone gen))
  , scDocs       = False   -- definitions live in source, not in documents.
  }
  where gen = dfGen req

-- | What a tree scan needs: where to walk, what to skip, how to match a file's
-- lines (per path, so the definition scan can pick a matcher by language), and
-- where results go. Emission callbacks are only invoked while 'scAlive'.
data ScanSpec = ScanSpec
  { scRoot       :: FilePath
  , scInclude    :: [String]
  , scExclude    :: [String]
  , scSkip       :: [FilePath]
  , scAlive      :: IO Bool
  , scMatcherFor :: FilePath -> Maybe (T.Text -> [(Int, Int)])
  , scEmit       :: FileResult -> IO ()
  , scProgress   :: Int -> IO ()
  , scDone       :: Int -> Bool -> IO ()   -- ^ files scanned, hit a cap.
  , scDocs       :: Bool
    -- ^ Also decode documents (PDF, Word\/OpenDocument, workbook, e-book) and
    -- search their text. Off for the definition scan, which is looking for
    -- source code, and off by default for term search — decoding one document
    -- costs what grepping a hundred source files costs.
  }

-- | Recursively scan the tree under the root, grep matching text files, and
-- stream results back. It stays cheap on huge trees: it prunes
-- hidden/heavy/excluded directories, skips symlinks (no loops), skips
-- over-large files and binaries (by extension without opening them, otherwise
-- by NUL-sniffing the first block before reading the rest), throttles progress
-- updates, stops accumulating once the global match cap is reached, and bails
-- the moment a newer scan supersedes it ('scAlive' turns False). The walk
-- itself is one thread that feeds candidate paths through a bounded queue to a
-- small pool of grep workers (at most 4, one per capability) so the
-- read+decode+match cost runs in parallel without saturating the box.
runScan :: ScanSpec -> IO ()
runScan spec = do
  scannedRef <- newIORef (0 :: Int)
  capRef     <- newIORef (0 :: Int, 0 :: Int)   -- (matches, files with matches)
  truncRef   <- newIORef False
  pathQ      <- newTBQueueIO 512                -- bounds the walker's lead
  doneVar    <- newTVarIO (0 :: Int)
  nWorkers   <- max 1 . min 4 <$> getNumCapabilities
  let alive = scAlive spec

      bumpScanned = do
        n <- atomicModifyIORef' scannedRef (\c -> (c + 1, c + 1))
        when (n `mod` 128 == 0) $ do
          ok <- alive
          when ok $ scProgress spec n

      -- Read a candidate, bailing before the bulk read when the first block
      -- says binary — a media/object-heavy tree costs one small read per file
      -- instead of a full slurp of every blob under the size cap.
      readTextFile path =
        try (withBinaryFile path ReadMode $ \h -> do
               hdr <- BS.hGet h 8192
               if looksBinary hdr
                 then pure Nothing
                 else Just . (hdr <>) <$> BS.hGetContents h)
          :: IO (Either SomeException (Maybe BS.ByteString))

      -- Publish one file's matches, if there is room under the caps.
      --
      -- Reserving room is atomic (workers race for it) and stops once the match
      -- cap OR the result-file cap is reached, so both a match-dense and a
      -- spread-thin (1-per-file) broad search terminate promptly instead of
      -- scanning the whole tree. Forcing cnt runs the whole scan HERE, on this
      -- worker — never lazily on the UI thread when the result is rendered.
      emitResult path ms ftrunc cnt kind = unless (null ms) $ do
        won <- cnt `seq` atomicModifyIORef' capRef $ \(total, files) ->
                 if total >= S.maxTotalMatches || files >= S.maxResultFiles
                   then ((total, files), False)
                   else ((total + cnt, files + 1), True)
        if won
          then do
            ok <- alive
            when ok $ scEmit spec (FileResult path ms False ftrunc kind)
          else atomicWriteIORef truncRef True

      -- A document is decoded rather than read: same matcher and the same caps,
      -- but the text comes from the reading view's own extraction and each
      -- match is addressed by a page/chapter/sheet rather than a line number.
      grepDoc path = case scMatcherFor spec path of
        Nothing      -> pure ()
        Just matcher -> do
          mdx <- extractDocFile path
          case mdx of
            Nothing -> pure ()
            Just dx ->
              let (ms, ftrunc, cnt) = DocText.docMatches matcher dx
              in emitResult path ms ftrunc cnt (Just (DocText.dxKind dx))

      grepFile path
        | scDocs spec && S.documentExtension path = grepDoc path
        | otherwise = do
            ebs <- readTextFile path
            case ebs of
              Right (Just bs) | Just matcher <- scMatcherFor spec path -> do
                let lr  = loadFromBytes False Nothing bs
                    txt = bufferToText Cmedit.TextBuffer.LF False (lrBuffer lr)
                    (ms, ftrunc, cnt) = S.fileMatchesWith matcher txt
                emitResult path ms ftrunc cnt Nothing
              _ -> pure ()   -- unreadable, binary, or no matcher for this file

      -- A grep worker: drain candidate paths until the end-of-walk sentinel.
      -- Once superseded or capped it keeps draining (cheaply) so the walker
      -- never blocks forever on a full queue.
      worker = do
        next <- atomically (readTBQueue pathQ)
        case next of
          Nothing -> atomically (modifyTVar' doneVar (+ 1))
          Just path -> do
            ok     <- alive
            capped <- readIORef truncRef
            when (ok && not capped) $
              -- A worker must survive any per-file surprise, or the walker's
              -- end-of-search wait on the pool would never finish.
              void (try (bumpScanned >> grepFile path)
                      :: IO (Either SomeException ()))
            worker

      walk dir = do
        go <- alive
        capped <- readIORef truncRef
        when (go && not capped) $ do
          names <- listDirNames dir
          forM_ names $ \name -> do
            keepGoing <- alive
            stillOK   <- not <$> readIORef truncRef
            when (keepGoing && stillOK) $ do
              let path = dir </> name
              mst <- statEntry path
              case mst of
                Nothing         -> pure ()
                Just EntryOther -> pure ()                             -- skip symlinks (avoid loops)
                Just EntryDir   -> unless (S.dirPruned (scExclude spec) name) (walk path)
                Just (EntryFile sz) -> do
                      let rel = makeRelative (scRoot spec) path
                          -- A document is admitted on the document rules
                          -- instead of the text ones: it is binary by
                          -- extension (that is why it needs decoding at all),
                          -- and its size cap is the larger one.
                          isDoc = scDocs spec && S.documentExtension name
                          sized = if isDoc then sz <= S.maxDocBytesToSearch
                                           else sz <= S.maxFileBytesToSearch
                                                && not (S.binaryExtension name)
                      when (sized
                            && S.pathIncluded (scInclude spec) (scExclude spec) rel
                            && path `notElem` scSkip spec) $
                        atomically (writeTBQueue pathQ (Just path))

  -- The pool is bracketed: if this walk is cancelled (a newer search
  -- superseded it), the workers must go with it — they would otherwise sit on
  -- the queue forever, and the end-of-walk wait below would never complete.
  bracket (forM [1 .. nWorkers] (\j -> workerCap (j - 1) >>= \c -> forkOn c worker))
          (mapM_ killThread)
          $ \_ -> do
    walk (scRoot spec)
    forM_ [1 .. nWorkers] $ \_ -> atomically (writeTBQueue pathQ Nothing)
    atomically (readTVar doneVar >>= \d -> check (d == nWorkers))
  ok <- alive
  when ok $ do
    n     <- readIORef scannedRef
    trunc <- readIORef truncRef
    scDone spec n trunc

------------------------------------------------------------------------------
-- Rendering

renderNow :: Drv -> IORef Editor -> IORef (Maybe Screen) -> IORef String -> IO ()
renderNow drv editorRef prevRef titleRef = do
  tStart <- getMonotonicTime
  modifyIORef' editorRef resumeReading
  vectorUpkeep drv editorRef
  imageUpkeep drv editorRef
  dirUpkeep drv editorRef
  quickLookUpkeep drv editorRef
  gitUpkeep drv editorRef
  ed0 <- readIORef editorRef
  annoFontUpkeep drv ed0
  prev <- readIORef prevRef
  caps <- readIORef (drvCaps drv)
  textFontUpkeep drv caps ed0
  -- Refresh the highlight-state cache and keep the refreshed editor, so the
  -- lexer states computed for this frame carry over to the next one.
  rc0 <- readIORef (drvRenderCache drv)
  let highlighted = refreshHighlight ed0
      ed = withPixelMenu highlighted
      !(scr, !rc1) = renderEditorCached rc0 ed
  writeIORef editorRef highlighted
  writeIORef (drvRenderCache drv) $! rc1
  case drvGui drv of
    Just gd -> do
      let theme = resolvedTheme ed
      lastTitle <- readIORef titleRef
      let title = windowTitle ed
      when (title /= lastTitle) $ do
        writeIORef titleRef title
        guiSetTitle title
      mFaces0 <- readIORef (tdFaces (drvText drv))
      let mFaces = case mFaces0 of
            Just f  -> Just f
            Nothing -> builtinTextFaces
      winPx@(winW, winH) <- readIORef (gdWinPx gd)
      case mFaces of
        Just faces -> do
          gs0    <- readIORef (gdSurf gd)
          expose <- atomicModifyIORef' (gdExpose gd) (\e -> (False, e))
          let frame@(back,_,_) = modalFrame (Just faces) ed scr
          raster <- nativePageRaster drv caps back
          (gs1, rgba, mDirty) <- renderGuiWithRaster (Just (drvDir drv)) raster gs0 faces frame (themeCursorColor theme) winPx
          writeIORef (gdSurf gd) $! gs1
          unless (BS.null rgba) $
            if expose
              then void (guiPresentRect rgba winW winH 0 0 winW winH)
              else case mDirty of
                     Just (dx, dy, dw, dh) -> void (guiPresentRect rgba winW winH dx dy dw dh)
                     Nothing               -> pure ()
        Nothing -> pure ()
      writeIORef prevRef (Just scr)
      tEnd <- getMonotonicTime
      let st = drvStats drv
          ms = (tEnd - tStart) * 1000
      modifyIORef' (stFrames st) (+ 1)
      modifyIORef' (stFrameMs st) (+ ms)
      modifyIORef' (stFrameMax st) (max ms)
    Nothing -> renderTuiFrame drv tStart ed scr prev prevRef titleRef caps

-- The window shares the asynchronous page and SVG raster jobs. Supply
-- viewport pixels lazily so the compositor can reuse its last frame.
nativePageRaster :: Drv -> TermCaps -> Editor -> IO (Maybe GuiRaster)
nativePageRaster drv caps ed
  | stripOverlayActive ed, Just (_,pv,g,a,pan) <- stripState ed =
      let lo = computeLayout ed
          pieces = St.visiblePieces g a
          keysOf k = [ key | pc <- pieces, pcPage pc == k
                           , key <- St.tilesFor g pan False (stripSceneOf pv) pc 0 (sgViewH g) ]
          present = [ k | pc <- pieces, k <- keysOf (pcPage pc), M.member k (pvTiles pv) ]
          hls = stripHighlights ed
          key = Pages (St.colWidth g) pan pieces present hls
          rect = (loTextLeft lo*cw,loTextTop lo*ch,sgViewW g,sgViewH g)
          pixels = St.composeView g pan pieces (flip M.lookup (pvTiles pv)) keysOf hls Nothing
      in pure (Just (GuiRaster key rect pixels))
  | edVecGfxReady ed, Just (_,vk,_,(row,col,cols,rows,pw,ph)) <- vecGfxTarget caps ed = do
      cache <- readIORef (vdrGfx (drvVec drv))
      pure $ do
        Just vr <- lookup vk cache
        let w = cols*cw; h = rows*ch
            hls = pictureHighlights caps ed
            pixels | (pw,ph) == (w,h) = vrRaw vr
                   | otherwise = resizeRGBA (vrRaw vr) pw ph w h
        pure (GuiRaster (Vector vk hls) (col*cw,row*ch,w,h)
                (burnHighlights ed (row,col) (w,h) hls pixels))
  | otherwise = pure Nothing
  where (cw,ch) = overlayCellPx ed

renderTuiFrame :: Drv -> Double -> Editor -> Screen -> Maybe Screen -> IORef (Maybe Screen) -> IORef String -> TermCaps -> IO ()
renderTuiFrame drv tStart inputEd inputScr prev prevRef titleRef caps = do
  loadedFaces <- readIORef (tdFaces (drvText drv))
  let frame@(ed,scr,_) = modalFrame (loadedFaces <|> builtinTextFaces) inputEd inputScr
  -- Theme-matched cursor colour (OSC 12), or the terminal panel program's
  -- while the panel has the keys; re-emitted only when it changes.
  lastCol <- readIORef (drvTheme drv)
  shapePart <- cursorShapePart (drvTerm drv) $
    if edFocus ed == FTerm then vtCursorShape . displayScreen <$> activeTerm (edTerm ed) else Nothing
  let theme = resolvedTheme ed
      wantCol = case activeTerm (edTerm ed) of
        Just t | edFocus ed == FTerm, Just c <- vtCursorColor (displayScreen t) -> c
        _ -> themeCursorColor theme
      cursorColorPart
        | lastCol == Just wantCol = mempty
        | otherwise               = setCursorColor wantCol
  writeIORef (drvTheme drv) (Just wantCol)
  -- Update the window title only when it changes.
  lastTitle <- readIORef titleRef
  let title = windowTitle ed
      titlePart = if title == lastTitle then mempty else setTitle title
  when (title /= lastTitle) (writeIORef titleRef title)
  -- Pixel-image overlay (kitty graphics / sixel), when the terminal supports
  -- one and the image view is unobstructed; re-placed only when its identity
  -- changes or a full redraw invalidated the terminal's copy.
  gkBefore <- readIORef (drvGfx drv)
  sixBefore <- readIORef (drvSixelBox drv)
  overlay0 <- gfxOverlay drv caps ed (isNothing prev)
  gkAfter <- readIORef (drvGfx drv)
  sixAfter <- readIORef (drvSixelBox drv)
  -- The PDF fit-width layout's bands, then the highlight layer (a drag's
  -- rubber band, the select tool's lines) over whichever picture is up.
  -- Either is told when the single-picture overlay just deleted every image.
  -- (an animation's placement swap deletes nothing; every other placement
  -- the single-picture overlay emits starts with a delete-all)
  let swapOnly = case (gkBefore, gkAfter) of
        (Just a, Just b) -> a { gkFrame = gkFrame b } == b
        _ -> False
      wiped = isNothing prev || (isJust overlay0 && not swapOnly)
  stripSixBefore <- soSixBox <$> readIORef (vdrStrip (drvVec drv))
  stripPart <- stripOverlay drv caps ed wiped
  -- The folder view's tiles (plan 0047); a sixel tile sent again has its
  -- cells repainted first, like the single picture's.
  dirBatch <- beginGfxBatch drv
  (dirPart, dirDmg) <- dirOverlay (drvDir drv) caps ed wiped
                         (\r -> rectChanged r prev scr)
                         (\bs _ _ -> encodeKittyFrame drv dirBatch caps bs ZlibUntried)
  stripSixAfter <- soSixBox <$> readIORef (vdrStrip (drvVec drv))
  -- A sixel picture re-placed over other cells (smaller after a crop or a
  -- zoom, or gone: cells chosen with @a@, a menu over the fit-width
  -- composite): its old pixels stay on the terminal's screen until the
  -- cells over them are written, and those cells may be blank in both
  -- frames, so the diff is told they are unknown. They are repainted, then
  -- the new placement (later in this frame) goes over its own cells.
  (sixelHoverPart, sixelHoverDmg, touchedTools) <- sixelHoverOverlay drv caps ed wiped
  (toolsPart, toolsDmg) <- toolsOverlay drv caps inputEd wiped touchedTools
  restorePart <- restoreTools drv ed wiped toolsDmg
  -- The terminal panel's pictures, over its grid.
  (termGfxPart, termGfxDmg) <- termGfxOverlay drv caps ed prev scr wiped
  let damage before after p = case before of
        Just old | after /= Just old -> damageRect old p
        _ -> p
      applyDmg p = foldr damageRect (damage stripSixBefore stripSixAfter (damage sixBefore sixAfter p)) (toolsDmg ++ sixelHoverDmg ++ dirDmg ++ termGfxDmg)
      prevDiff = fmap applyDmg prev
  hlPart <- hlOverlay drv caps ed wiped
  draftPart <- editDraftOverlay drv caps ed wiped
  hoverPart <- editHoverOverlay drv caps ed wiped
  pixPart <- pixelMouseUpkeep drv caps inputEd
  editBaseUpkeep drv ed
  textBatch <- beginGfxBatch drv
  (textPart, textActive, textCurCov) <-
    textOverlayFrame (drvText drv) caps frame (themeCursorColor theme) wiped
      (\bs _ _ -> do
         pay <- encodeKittyFrame drv textBatch caps bs ZlibUntried
         recordGfxStat drv (kittyPayloadWireBytes pay) (kittyPayloadMode pay)
         pure pay)
  let scrForFrame =
        if textActive
          then scr { scrHint   = Nothing
                   , scrCursor = if textCurCov then Nothing else scrCursor scr }
          else scr
      overlay = case catMaybes [overlay0,stripPart,hlPart,draftPart,hoverPart,restorePart,
                               sixelHoverPart,dirPart,textPart,termGfxPart,toolsPart] of
        [] -> Nothing
        parts -> Just (mconcat parts)
      (overlayPart, cursorFix) = case overlay of
        Nothing -> (mempty, mempty)
        Just b  ->
          -- Graphics emission moves the terminal cursor; restore the frame's.
          let cf = case scrCursor scrForFrame of
                     Just (r, c) -> moveTo r c <> showCursor
                     Nothing     -> hideCursor
          in (b, cf)
  -- The whole frame — diff, title, cursor colour, graphics — goes out inside
  -- one synchronized-output block so the terminal commits it atomically.
  emit (beginSync
          <> pixPart
          <> cursorColorPart
          <> shapePart
          <> renderFrame (renderCapsOf caps) prevDiff scrForFrame
          <> titlePart
          <> overlayPart
          <> cursorFix
          <> endSync)
  hFlush stdout
  writeIORef prevRef (Just scr)
  -- Session counters (read once by --stats-on-exit; two IORef bumps a frame).
  tEnd <- getMonotonicTime
  let st = drvStats drv
      ms = (tEnd - tStart) * 1000
  modifyIORef' (stFrames st) (+ 1)
  modifyIORef' (stFrameMs st) (+ ms)
  modifyIORef' (stFrameMax st) (max ms)

-- A visible cursor for a dark theme, a dark one for light backgrounds
-- (cherry blossom gets its raspberry accent, midnight its periwinkle,
-- graphite its blue).
themeCursorColor :: ThemeName -> (Word8, Word8, Word8)
themeCursorColor ThemeLight         = (0x20, 0x20, 0x20)
themeCursorColor ThemeFlashbang     = (0x1A, 0x1A, 0x1A)
themeCursorColor ThemeCherryBlossom = (0xA3, 0x12, 0x5F)
themeCursorColor ThemeMidnight      = (0x7A, 0xA2, 0xF7)
themeCursorColor ThemeGraphite      = (0x4F, 0xA6, 0xF5)
themeCursorColor _                  = (0xE8, 0xE8, 0xE8)

-- | The pixel-graphics overlay for this frame, if any output is needed:
-- 'Just' a builder that places (or deletes) the image, 'Nothing' when the
-- terminal state already matches. The cell-grid picture stays underneath as
-- the universal fallback, so this is purely an upgrade.
gfxOverlay :: Drv -> TermCaps -> Editor -> Bool -> IO (Maybe Builder)
gfxOverlay drv caps ed fullRedraw = do
  prevKey <- readIORef (drvGfx drv)
  let want = wantGfx caps ed
  case (prevKey, want) of
    (Nothing, Nothing) -> pure Nothing
    (Just _, Nothing) -> do
      -- The picture left the screen (doc switch, overlay opened, zoom drag):
      -- delete any kitty placement; a sixel one is simply painted over by
      -- the cell fallback as the diff repaints those cells (all of them:
      -- 'renderNow' repaints the cells it covered, 'drvSixelBox').
      writeIORef (drvGfx drv) Nothing
      writeIORef (drvSixelBox drv) Nothing
      pure (Just kittyGfxDeleteAll)
    (mprev, Just key)
      | mprev == Just key && not fullRedraw -> pure Nothing
      | isJust (activePicVec ed) -> vecPlacement drv caps ed mprev key
      | otherwise -> do
          -- When only the animation frame moved on a kitty placement whose
          -- frames are pre-uploaded (client-driven animation), swap the
          -- placement instead of re-transmitting; anything else re-places.
          let prevFrame = case mprev of
                Just prev | not fullRedraw
                          , prev { gkFrame = gkFrame key } == key
                          , gkKind key == GfxKitty
                          -> Just (gkFrame prev)
                _         -> Nothing
          writeIORef (drvGfx drv) (Just key)
          Just <$> placeGfxIO drv caps ed key prevFrame

------------------------------------------------------------------------------
-- Image edit mode's driver side

-- | Look for the face text annotations are drawn with, the first time
-- image edit mode shows ('annoFontWanted'), on a job: it may wait for the
-- system font walk. The answer comes back as 'SMAnnoFont'.
annoFontUpkeep :: Drv -> Editor -> IO ()
annoFontUpkeep drv ed = when (annoFontWanted ed) $ do
  let ref = adrFontAsked (drvEdit drv)
  asked <- readIORef ref
  unless asked $ do
    writeIORef ref True
    let fp = vdrFonts (drvVec drv)
    startJob drv JAnnoFont $ do
      -- Resolve a bounded set once. Keep the actual faces alive for every
      -- document so exporting mixed styles never depends on the current tool.
      let styles = [(False,False),(True,False),(False,True),(True,True)]
          bundled family fs = [(family,b,i,f) | ((b,i),Just f) <- zip styles fs]
          fine = bundled EditorFine [fineFont,fineBoldFont,fineItalicFont,fineBoldItalicFont]
          mono = case builtinTextFaces of
            Nothing -> []
            Just fs -> bundled EditorMono [Just (tfsReg fs),tfsBold fs,tfsItalic fs,tfsBoldItalic fs]
      embedded <- fmap catMaybes $ forM (fine ++ mono) $ \(family,b,i,f) -> do
        k <- allocFaceKey fp
        pure $! fmap (\key -> ((family,b,i),(key,f))) k
      result <- trySync $ do
        files <- fromMaybe [] <$> providerFiles 10000000 fp
        fmap catMaybes $ forM [(family,b,i) | family <- [SystemSans,SystemSerif], (b,i) <- styles] $
          \style@(family,b,i) -> do
            let serif = family == SystemSerif
                req = (FS.fontRequest (if serif then "serif" else "sans-serif"))
                        { FS.frBold = b, FS.frItalic = i, FS.frSerif = serif }
            face <- fontFor fp files req
            pure ((style,) <$> face)
      let faces = either (const []) id result ++ embedded
          mf = do
            (k,f) <- lookup (SystemSans,True,False) faces <|> lookup (EditorFine,True,False) faces
                     <|> listToMaybe (map snd faces)
            pure (AnnoFaces k f faces)
      atomically (writeTQueue (drvSearchQ drv) (SMAnnoFont mf))


-- | Load the system monospace family for optional Kitty graphical text strips
-- ('textFontWanted') on a background job thread; lands as 'SMTextFont'.
textFontUpkeep :: Drv -> TermCaps -> Editor -> IO ()
textFontUpkeep drv caps ed = when (textFontWanted caps ed) $ do
  let td = drvText drv
      wantSpec = cfgTextFont (edConfig ed)
  curSpec <- readIORef (tdFontSpec td)
  when (curSpec /= Just wantSpec) $ do
    writeIORef (tdFontSpec td) (Just wantSpec)
    let fp = vdrFonts (drvVec drv)
    startJob drv JTextFont $ do
      r <- trySync (loadTextFaces wantSpec fp)
      let mf = case r of
            Right x -> x
            Left _  -> Nothing
      atomically (writeTQueue (drvSearchQ drv) (SMTextFont mf))

-- | Pixel-precise pointer reports while image edit mode's canvas takes the
-- mouse ('editCanvasLive': not while a menu, a dialog or a panel has it),
-- or while the terminal panel's program asked for SGR-Pixels reports
-- ('termWantsPixels'), when the startup probe said the terminal can switch SGR-Pixels (1016) and
-- the cell size is known (the reader divides by it). Returns what to emit
-- with this frame: the switch, then a DECRQM for 1016 whose reply is the
-- reader's cue to read reports the new way ('pixelMouseStep'), so reports
-- already in flight are never mis-scaled. Everything but the canvas is
-- hit-tested in cells either way: the reader converts every report.
pixelMouseUpkeep :: Drv -> TermCaps -> Editor -> IO Builder
pixelMouseUpkeep drv caps ed = do
  let ref = adrMouse (drvEdit drv)
      want = (editCanvasLive ed || textPixelMouseWanted ed || termWantsPixels ed) && tcPixelMouse caps && isJust (edCellPx ed)
      cell = fromMaybe (0, 0) (edCellPx ed)
      (rows, cols) = edSize ed
  pm <- readIORef ref
  if pmWant pm == want && pmCell pm == cell && pmGrid pm == (cols, rows) then pure mempty else do
    atomicModifyIORef' ref (\p -> (p { pmWant = want, pmCell = cell, pmGrid = (cols, rows) }, ()))
    pure $ if pmWant pm == want then mempty   -- only the geometry moved
           else (if want then enablePixelMouse else disablePixelMouse) <> queryPixelMouse

-- | Sixel's cached base ('adrBase') is a whole payload's pixels: it serves
-- the drags of image edit mode and is let go as soon as the mode is not what
-- shows (left, another document, the picture closed).
editBaseUpkeep :: Drv -> Editor -> IO ()
editBaseUpkeep drv ed = unless (editingImage ed) $ do
  let e = drvEdit drv
  cur <- readIORef (adrBase e)
  when (isJust cur) (writeIORef (adrBase e) Nothing)
  curP <- readIORef (adrPresented e)
  when (isJust curP) (writeIORef (adrPresented e) Nothing)
  writeIORef (adrPendingPatches e) (0, [])
  scur <- readIORef (adrSixelScreen e)
  when (isJust scur) (writeIORef (adrSixelScreen e) Nothing)
  hcur <- readIORef (adrSixelHover e)
  when (isJust hcur) (writeIORef (adrSixelHover e) Nothing)

-- | Kitty image ids of the drawing-in-progress layer's tiles.
draftImgId :: Int -> Int
draftImgId i = 99970 + i

-- | Dedicated resident kitty image ids for the hover brush outline and source
-- crosshair sprites (placed/moved without re-transmitting pixels).
hoverBrushImgId, hoverCrossImgId :: Int
hoverBrushImgId = 99993
hoverCrossImgId = 99994

-- | Kitty image id for extreme-zoom hover brush fallback tile @i@ (tile 0
-- reuses 'hoverBrushImgId'; further bands take 99901.., below the draft
-- tiles' 99970.. and clear of the fit-width strip's 'stripFirstId'.. range).
-- A band holds 'bandPixels' (4 MP), so a picture box needs a handful at most.
hoverFallbackImgId :: Int -> Int
hoverFallbackImgId 0 = hoverBrushImgId
hoverFallbackImgId i = 99900 + i

-- | Pending (in-flight + queued) retouch strokes awaiting completion.
pendingRetouchList :: Editor -> [(Brush, [Pt], RetouchOp)]
pendingRetouchList ed =
  [ (rtBrush r, rtPts r, rtOp r) | Just r <- [edRetouchBusy ed], isRetouchBusy ed ]
  ++ [ (qrBrush q, qrPts q, qrOp q) | q <- toList (edRetouchQueue ed) ]

-- | Non-hover active draft layer on kitty (drag, text, crop, or pending retouch).
-- Hover brush outlines and idle source crosshairs are placed separately by
-- 'editHoverOverlay' so hover motion never re-transmits draft/pending tiles.
hasActiveDraftOverlay :: Editor -> AnnoDoc -> Bool
hasActiveDraftOverlay ed ad =
  hasDraftLayer ad || isRetouchBusy ed || not (Seq.null (edRetouchQueue ed))

-- | Non-hover overlay burned into the full sixel payload (drag, text, crop,
-- pending retouch, or stationary source pin). Hover footprints are patched
-- incrementally over 'adrSixelScreen' by 'sixelHoverOverlay'.
hasStaticSixelOverlay :: Editor -> AnnoDoc -> Bool
hasStaticSixelOverlay ed ad =
  hasActiveDraftOverlay ed ad
  || (adOn ad && toolIsRetouch (apTool (edAnnoPrefs ed)) && isJust (retouchSourcePin ad))

-- | What the pending strokes' preview tiles ('adrPending') were made for:
-- the picture's epoch and decode scale, the view (crop and box), the
-- committed annotations on them, whether the text face was there, and each
-- pending stroke (brush, op, point count and end points: a queued stroke
-- never changes, so this tells them apart).
type StrokeFP = (Brush, RetouchOp, Int, Maybe Pt, Maybe Pt)

strokeFP :: Brush -> [Pt] -> RetouchOp -> StrokeFP
strokeFP br pts op = (br, op, length pts, listToMaybe pts, listToMaybe (reverse pts))

type PendingKey = ( Int, Int, (Int, Int, Int, Int), Int, Int, (Int, Int), Bool
                  , [StrokeFP] )

-- | Store a frozen small preview 'Patch' for a pending Clone/Heal stroke in
-- 'adrPendingPatches', discarding entries from earlier epochs.
putPendingPatchIO :: Drv -> Int -> StrokeFP -> Patch -> IO ()
putPendingPatchIO drv ep fp pat = do
  let ref = adrPendingPatches (drvEdit drv)
  (oldEp, ps) <- readIORef ref
  let ps' = if oldEp == ep then (fp, pat) : filter ((/= fp) . fst) ps else [(fp, pat)]
  writeIORef ref (ep, ps')

-- | Snapshot a released Clone/Heal stroke's small preview 'Patch' from
-- 'adrPreview' (or, failing that, from the presented tiles around the
-- stroke) into 'adrPendingPatches', so the overlay keeps it while the job
-- runs and the queue waits.
freezeRetouchPreviewIO :: Drv -> Maybe AnnoFont -> ImageDoc -> Brush -> [Pt] -> RetouchOp -> IO ()
freezeRetouchPreviewIO drv mf idoc br pts op = case op of
  OpFilter{} -> pure ()
  OpSpot -> pure ()
  OpClone off -> go off
  OpHeal  off -> go off
  where
    ad   = idAnno idoc
    ep   = idEpoch idoc
    den  = max 1 (idDen idoc)
    denD = fromIntegral den :: Double
    aKey = annoItemsKey ad
    hasFont = isJust mf
    fp   = strokeFP br pts op
    scPt (Pt x y) = Pt (x / denD) (y / denD)
    go off = do
      (oldEp, ps) <- readIORef (adrPendingPatches (drvEdit drv))
      unless (oldEp == ep && isJust (lookup fp ps)) $ do
        mp <- readIORef (adrPreview (drvEdit drv))
        case mp of
          Just pc | pcEpoch pc == ep, pcDen pc == den
                  , pcAnno pc == aKey, pcFont pc == hasFont
                  , pcRad pc == brRadius br, pcOff pc == off
                  , Just (pcFirst pc) == listToMaybe pts
                  , length pts >= pcCount pc -> do
              forM_ (drop (pcCount pc) pts) (extendLiveClonePreview (pcLive pc) . scPt)
              pat <- liveClonePreviewPatch (pcLive pc)
              putPendingPatchIO drv ep fp pat
          _ -> do
            src <- presentedSourceIO drv mf idoc
            let !ptsImg = map scPt pts
                !rImg   = min maxBrushRadius (max 1.0 (brRadius br / denD))
                !brImg  = Brush rImg (brHardness br)
                !offImg = (fst off / denD, snd off / denD)
            r <- clonePreviewFrom src brImg ptsImg offImg
            case r of
              Right pat -> putPendingPatchIO drv ep fp pat
              Left _    -> pure ()

-- | The presented picture (base composited with committed annotations at
-- base resolution) as a 'PixelSource' for live retouch previews: each read
-- renders only the tiles it touches that are not cached yet ('presentedTile',
-- drawings culled per tile) and assembles just the rectangle asked for. With
-- no annotations it is the base itself, with no copy. Nothing here ever
-- flattens the whole picture.
presentedSourceIO :: Drv -> Maybe AnnoFont -> ImageDoc -> IO PixelSource
presentedSourceIO drv mf idoc
  | Seq.null (adItems ad) = do
      cur <- readIORef ref
      when (isJust cur) (writeIORef ref Nothing)
      pure (imagePixelSource img)
  | otherwise = do
      cur <- readIORef ref
      case cur of
        Just pc | prKey pc == key -> pure ()
        _ -> writeIORef ref (Just (PresentedCache key (presentedCmds mf view (toList (adItems ad))) M.empty 0))
      pure (PixelSource (imgW img) (imgH img) readRect)
  where
    ad   = idAnno idoc
    img  = idImage idoc
    dims = (imgW img, imgH img)
    ref  = adrPresented (drvEdit drv)
    !den = max 1 (idDen idoc)
    !denD = fromIntegral den :: Double
    view = scaleA (1 / denD) (1 / denD)
    !key = (idEpoch idoc, den, annoItemsKey ad, isJust mf)
    readRect x y w h = do
      ts <- forM (presentedTilesFor dims (x, y, w, h)) $ \ij -> do
        mb <- tileAt ij
        pure (fmap (\b -> (presentedTileRect dims ij, b)) mb)
      pure $! assembleRegion img (x, y, w, h) (catMaybes ts)
    -- A tile from the cache, or rendered and cached. A reader made for an
    -- earlier picture state renders without caching.
    tileAt ij = do
      cur <- readIORef ref
      case cur of
        Just pc | prKey pc == key -> case M.lookup ij (prTiles pc) of
          Just t -> pure t
          Nothing -> do
            let !t = either (const Nothing) id (presentedTile view (prBounded pc) img ij)
                !bytes = maybe 0 (\_ -> let (_, _, tw, th) = presentedTileRect dims ij in tw * th * 4) t
                !pc0 = if prBytes pc + bytes > presentedCacheBytes then pc { prTiles = M.empty, prBytes = 0 } else pc
            writeIORef ref (Just pc0 { prTiles = M.insert ij t (prTiles pc0), prBytes = prBytes pc0 + bytes })
            pure t
        _ -> pure $! either (const Nothing) id
                       (presentedTile view (presentedCmds mf view (toList (adItems ad))) img ij)

-- | Let the live preview of the drag that ended go ('adrPreview'),
-- returning the bytes it held.
dropLivePreviewIO :: Drv -> IO Int
dropLivePreviewIO drv = do
  let ref = adrPreview (drvEdit drv)
  cur <- readIORef ref
  writeIORef ref Nothing
  maybe (pure 0) (liveClonePreviewBytes . pcLive) cur

-- | Let the presented tiles go ('adrPresented'), returning the bytes they held.
dropPresentedIO :: Drv -> IO Int
dropPresentedIO drv = do
  let ref = adrPresented (drvEdit drv)
  cur <- readIORef ref
  writeIORef ref Nothing
  pure (maybe 0 prBytes cur)

-- | A retouch stroke landed: the presented picture changed only over the
-- result's 'raRects' (its write box and the drawings it baked), so the
-- cached presented tiles elsewhere stay valid. Re-key 'adrPresented' to the
-- new picture state, dropping only the tiles those rectangles touch, and
-- carry the queued strokes' frozen preview patches ('adrPendingPatches')
-- over to the new epoch so they keep showing until their own jobs land.
rekeyPresentedIO :: Drv -> RetouchReq -> Either String RetouchApplied -> Editor -> Editor -> IO ()
rekeyPresentedIO drv rr res edOld edNew = case (res, edImage edOld, edImage edNew) of
  (Right ra, Just old, Just new)
    | idEpoch old == rtEpoch rr, idEpoch new /= idEpoch old
    , isNothing (idVec new), idDen new == idDen old -> do
        let mf    = fontOf (edAnnoFont edNew)
            den   = max 1 (idDen new)
            denD  = fromIntegral den :: Double
            view  = scaleA (1 / denD) (1 / denD)
            dims  = (imgW (idImage new), imgH (idImage new))
            oldKey = (idEpoch old, den, annoItemsKey (idAnno old), isJust mf)
            newKey = (idEpoch new, den, annoItemsKey (idAnno new), isJust mf)
            touched ij = any (overlaps (presentedTileRect dims ij)) (raRects ra)
            overlaps (ax, ay, aw, ah) (bx, by, bw, bh) =
              ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah
            items' = adItems (idAnno new)
        cur <- readIORef (adrPresented (drvEdit drv))
        case cur of
          Just pc | prKey pc == oldKey, not (Seq.null items') -> do
            let (gone, kept) = M.partitionWithKey (\ij _ -> touched ij) (prTiles pc)
                !freed = sum [ maybe 0 (\_ -> let (_, _, tw, th) = presentedTileRect dims ij in tw * th * 4) t
                             | (ij, t) <- M.toList gone ]
            writeIORef (adrPresented (drvEdit drv))
              (Just (PresentedCache newKey (presentedCmds mf view (toList items')) kept (prBytes pc - freed)))
          Just _ -> writeIORef (adrPresented (drvEdit drv)) Nothing
          Nothing -> pure ()
        (ep, ps) <- readIORef (adrPendingPatches (drvEdit drv))
        when (ep == idEpoch old) $ do
          let landed = strokeFP (rtBrush rr) (rtPts rr) (rtOp rr)
          writeIORef (adrPendingPatches (drvEdit drv)) (idEpoch new, filter ((/= landed) . fst) ps)
  _ -> pure ()

-- | Compute display-resolution preview tiles for pending retouch strokes plus
-- the active Clone/Heal drag using the incremental 'LiveClonePreview' cache
-- ('adrPreview'), reading the presented picture tile by tile
-- ('presentedSourceIO') so drawings are copied and replaced as presented
-- without re-overlaying committed annotations over the tiles. Pending
-- strokes reuse their frozen small preview patches ('adrPendingPatches').
livePreviewTilesIO :: Drv -> Maybe AnnoFont -> ImageDoc -> (Int, Int, Int, Int) -> Int -> Int
                   -> Editor -> IO [(Int, Int, Image)]
livePreviewTilesIO drv mf idoc crop boxW boxH ed = do
  let pend = [ (br, pts, op, off)
             | (br, pts, op) <- pendingRetouchList ed
             , Just off <- [case op of { OpClone o -> Just o; OpHeal o -> Just o; _ -> Nothing }] ]
      aKey = annoItemsKey ad
      hasFont = isJust mf
      pkey = ( idEpoch idoc, den, crop, boxW, boxH, aKey, hasFont
             , [ strokeFP br pts op | (br, pts, op) <- pendingRetouchList ed ] )
      pendRef = adrPending (drvEdit drv)
      ppRef   = adrPendingPatches (drvEdit drv)
      presRef = adrPresented (drvEdit drv)
      draftOff = case adDraft ad of
        Just d@DRetouch{} -> case drROp d of
          OpClone off -> Just (d, off)
          OpHeal  off -> Just (d, off)
          _           -> Nothing
        _ -> Nothing
  if null pend && isNothing draftOff
    then do
      writeIORef pendRef Nothing
      writeIORef pRef Nothing
      writeIORef ppRef (0, [])
      writeIORef presRef Nothing
      pure []
    else do
      pendingTiles <-
        if null pend
          then writeIORef pendRef Nothing >> writeIORef ppRef (0, []) >> pure []
          else do
            cached <- readIORef pendRef
            case cached of
              Just (k, ts) | k == pkey -> pure ts
              _ -> do
                ts <- fmap concat $ forM pend $ \(br, pts, op, off) -> do
                  -- Snapshot from adrPreview if this stroke just transitioned
                  -- from an active drag into the retouch queue.
                  freezeRetouchPreviewIO drv mf idoc br pts op
                  (epP, ps) <- readIORef ppRef
                  let fp = strokeFP br pts op
                  case if epP == idEpoch idoc then lookup fp ps else Nothing of
                    Just pat -> pure (retouchPatchPreviewTiles pat den crop boxW boxH)
                    Nothing
                      | Seq.null (adItems ad) ->
                          pure (retouchStrokePreviewTiles (idImage idoc) den crop boxW boxH br pts off)
                      | imgW (idImage idoc) * imgH (idImage idoc) <= retouchSyncPixelsMax
                        || isJust draftOff -> do
                          src <- presentedSourceIO drv mf idoc
                          let !ptsImg = map scPt pts
                              !rImg   = min maxBrushRadius (max 1.0 (brRadius br / denD))
                              !brImg  = Brush rImg (brHardness br)
                              !offImg = (fst off / denD, snd off / denD)
                          r <- clonePreviewFrom src brImg ptsImg offImg
                          case r of
                            Right pat -> do
                              putPendingPatchIO drv (idEpoch idoc) fp pat
                              pure (retouchPatchPreviewTiles pat den crop boxW boxH)
                            Left _ -> pure []
                      | otherwise -> pure []
                writeIORef pendRef (Just (pkey, ts))
                pure ts
      draftTiles <- case draftOff of
        Just (d, off) -> activeTile aKey hasFont d off
        Nothing -> do
          -- the presented tiles stay for the pending strokes (re-keyed as they land)
          writeIORef pRef Nothing
          pure []
      pure (pendingTiles ++ draftTiles)
  where
    ad   = idAnno idoc
    den  = max 1 (idDen idoc)
    denD = fromIntegral den :: Double
    pRef = adrPreview (drvEdit drv)
    scPt (Pt x y) = Pt (x / denD) (y / denD)
    activeTile aKey hasFont d off@(dx, dy) =
      let !nPts   = drRNPts d
          !ptsRev = drRPts d
          !rImg   = min maxBrushRadius (max 1.0 (drRRadius d / denD))
          !brImg  = Brush rImg retouchHardness
          !offImg = (dx / denD, dy / denD)
      in case reverse ptsRev of
           [] -> writeIORef pRef Nothing >> pure []
           (pFirst : pRest) -> do
             mp <- readIORef pRef
             mLive <- case mp of
               Just pc | pcEpoch pc == idEpoch idoc, pcDen pc == den
                       , pcAnno pc == aKey, pcFont pc == hasFont
                       , pcRad pc == drRRadius d, pcOff pc == off
                       , pcFirst pc == pFirst, nPts >= pcCount pc -> do
                   let !delta = nPts - pcCount pc
                       !newPts = reverse (take delta ptsRev)
                   forM_ newPts (extendLiveClonePreview (pcLive pc) . scPt)
                   writeIORef pRef (Just pc { pcCount = nPts })
                   pure (Just (pcLive pc))
               _ -> do
                   src <- presentedSourceIO drv mf idoc
                   el <- newLiveClonePreviewFrom src brImg offImg (scPt pFirst)
                   case el of
                     Left _    -> writeIORef pRef Nothing >> pure Nothing
                     Right lcp -> do
                       forM_ pRest (extendLiveClonePreview lcp . scPt)
                       writeIORef pRef (Just (PreviewCache (idEpoch idoc) den aKey hasFont (drRRadius d) off pFirst nPts lcp))
                       pure (Just lcp)
             case mLive of
               Nothing  -> pure []
               Just lcp -> maybe [] (: []) <$> liveClonePreviewScale lcp den crop boxW boxH

-- | The drawing in progress (a drag, a message being typed) on kitty: drawn
-- over the picture as a layer of its own, clipped to the picture, so a drag
-- re-sends only that and never the picture under it. Re-drawn when the
-- annotation state's generation moves; gone with the draft. Sixel burns the
-- draft into its payload instead ('placeGfxIO').
data DraftLayer = DraftLayer !Int !Int !Int !Bool ![CaretTile]
-- Strict placement metadata only. No terminal payload or picture retained.
data CaretTile = CaretTile !Int !Int !Int !Int !Int

showCaretTile :: (Int,Int) -> CaretTile -> Builder
showCaretTile (cw,ch) (CaretTile i x y w h) =
  kittyPlaceAt i 1 (y `div` ch,x `div` cw) (x `mod` cw,y `mod` ch) (0,0,w,h) 3

editDraftOverlay :: Drv -> TermCaps -> Editor -> Bool -> IO (Maybe Builder)
editDraftOverlay drv caps ed wiped = do
  let ref = adrDraft (drvEdit drv)
  prev0 <- readIORef ref
  let prev = if wiped then Nothing else prev0   -- a delete-all took it already
      clearPrev = case prev of
        Just (DraftLayer _ _ n _ _) -> foldMap (kittyDeleteImage . draftImgId) [0 .. n - 1]
        Nothing        -> mempty
      want = case edImage ed of
        Just idoc | tcKittyGfx caps, isJust (edCellPx ed), imageOverlayWanted ed, not (edPixelMenu ed)
                  , isNothing (idVec idoc), hasActiveDraftOverlay ed (idAnno idoc) -> Just idoc
        _ -> Nothing
  case want of
    Nothing -> do
      writeIORef ref Nothing
      writeIORef (adrPreview (drvEdit drv)) Nothing
      writeIORef (adrPending (drvEdit drv)) Nothing
      writeIORef (adrPendingPatches (drvEdit drv)) (0, [])
      writeIORef (adrPresented (drvEdit drv)) Nothing
      pure (if isJust prev then Just clearPrev else Nothing)
    Just idoc
      | Just (DraftLayer ep g n wasUp tiles) <- prev
      , ep == idEpoch idoc, g == adGen (idAnno idoc) ->
          if wasUp == caretUp || null tiles then pure Nothing else do
            writeIORef ref (Just (DraftLayer ep g n caretUp tiles))
            pure $ Just $ if caretUp then foldMap (showCaretTile (overlayCellPx ed)) tiles
                          else foldMap (\(CaretTile i _ _ _ _) -> kittyDeletePlacements i) tiles
      | otherwise -> do
          let (cw, ch) = overlayCellPx ed
              ((bx, by, bw, bh), crop@(cx, cy, cwd, chd)) = pictureBox ed idoc
              boxW = max 1 (round bw); boxH = max 1 (round bh)
              x0 = round bx :: Int; y0 = round by :: Int
              view = scaleA (bw / fromIntegral (max 1 cwd)) (bh / fromIntegral (max 1 chd))
                       `composeA` translateA (fromIntegral (-cx)) (fromIntegral (-cy))
              scale = bw / fromIntegral (max 1 cwd)
              font  = fontOf (edAnnoFont ed)
          previewTiles <- livePreviewTilesIO drv font idoc crop boxW boxH ed
          let vecCmds = pendingRetouchCmds (edAnnoPrefs ed) (pendingRetouchList ed)
                        ++ staticDraftLayerCmds font (edAnnoPrefs ed) scale Nothing (idAnno idoc)
              (vecTiles, _) = renderLayers view boxW boxH vecCmds
              layered = map (\t -> (2 :: Int, t)) previewTiles ++ map (\t -> (3 :: Int, t)) vecTiles
          batchId <- beginGfxBatch drv
          parts <- forM (zip [0 ..] layered) $ \(i, (z, (x, y, img))) -> do
            pay <- encodeKittyFrame drv batchId caps (imageRGBA img) ZlibUntried
            let ax = x0 + x; ay = y0 + y
            pure (kittyTransmit (draftImgId i) (imgW img, imgH img) pay
                  <> kittyPlaceAt (draftImgId i) 1 (ay `div` ch, ax `div` cw) (ax `mod` cw, ay `mod` ch)
                                  (0, 0, imgW img, imgH img) z)
          let caret = textCaretCmds font (edAnnoPrefs ed) scale (idAnno idoc)
              (tiles,_) = renderLayers view boxW boxH caret
          entries <- forM (zip [length layered ..] tiles) $ \(i,(x,y,img)) -> do
            let !tile = CaretTile (draftImgId i) (x0+x) (y0+y) (imgW img) (imgH img)
            pay <- encodeKittyFrame drv batchId caps (imageRGBA img) ZlibUntried
            pure (tile, kittyTransmit (draftImgId i) (imgW img,imgH img) pay
                  <> if caretUp then showCaretTile (cw,ch) tile else mempty)
          let placements = foldr (\(tile,_) rest -> tile : rest) [] entries
              !n = length layered + length placements
              !layer = DraftLayer (idEpoch idoc) (adGen (idAnno idoc)) n caretUp placements
          writeIORef ref (Just layer)
          pure (Just (clearPrev <> mconcat parts <> foldMap snd entries))
  where
    caretUp = imageCaretVisible ed

imageCaretVisible :: Editor -> Bool
imageCaretVisible ed = isJust (imageCaretKey ed) && maybe False (not . adCaretHidden . idAnno) (edImage ed)

-- | Idle brush footprint outline and source crosshair on kitty: uploads the
-- circle and crosshair sprites once per radius and re-places them on hover
-- motion (~100 bytes/move, 0 rasterisation, never touching the picture or
-- committed annotations).
editHoverOverlay :: Drv -> TermCaps -> Editor -> Bool -> IO (Maybe Builder)
editHoverOverlay drv caps ed wiped = do
  let ref = adrHover (drvEdit drv)
      hasBrushRes BrushNone           = False
      hasBrushRes (BrushSprite _ _)   = True
      hasBrushRes (BrushFallback _ n) = n > 0
      delBrushImgs BrushNone           = mempty
      delBrushImgs (BrushSprite _ _)   = kittyDeleteImage hoverBrushImgId
      delBrushImgs (BrushFallback _ n) = foldMap (kittyDeleteImage . hoverFallbackImgId) [0 .. n - 1]
  hd0 <- readIORef ref
  let hd = if wiped then emptyHoverDrv else hd0
      preUsed = wiped && (hasBrushRes (hdBrush hd0) || hdCrossUp hd0)
      pre = if preUsed
              then delBrushImgs (hdBrush hd0)
                   <> (if hdCrossUp hd0 then kittyDeleteImage hoverCrossImgId else mempty)
              else mempty
      want = case edImage ed of
        Just idoc | tcKittyGfx caps, isJust (edCellPx ed), imageOverlayWanted ed, not (edPixelMenu ed)
                  , isNothing (idVec idoc) ->
          let ((bx, by, bw, bh), (cx, cy, cwd, chd)) = pictureBox ed idoc
              scX = bw / fromIntegral (max 1 cwd)
              scY = bh / fromIntegral (max 1 chd)
              sc  = (scX + scY) / 2
              (mBrush, mCross) = hoverPreviewSpec (edAnnoPrefs ed) (idDen idoc) (effectiveRetouchSrc ed) (idAnno idoc)
          in case (mBrush, mCross) of
               (Nothing, Nothing) -> Nothing
               _ -> Just (bx, by, bw, bh, cx, cy, scX, scY, sc, mBrush, mCross)
        _ -> Nothing
  case want of
    Nothing -> do
      let freeAll = not (editingImage ed)
          (delBrush, delBrushAct, brush') = case hdBrush hd of
            BrushNone -> (mempty, False, BrushNone)
            BrushSprite sp mp
              | freeAll   -> (kittyDeleteImage hoverBrushImgId, True, BrushNone)
              | isJust mp -> (kittyDeletePlacements hoverBrushImgId, True, BrushSprite sp Nothing)
              | otherwise -> (mempty, False, BrushSprite sp Nothing)
            BrushFallback _ n ->
              (delBrushImgs (hdBrush hd), n > 0, BrushNone)
          (delCross, delCrossAct, crossUp', crossPlace')
            | freeAll && hdCrossUp hd  = (kittyDeleteImage hoverCrossImgId, True, False, Nothing)
            | isJust (hdCrossPlace hd) = (kittyDeletePlacements hoverCrossImgId, True, hdCrossUp hd, Nothing)
            | otherwise                = (mempty, False, hdCrossUp hd, Nothing)
          emitted = preUsed || delBrushAct || delCrossAct
      writeIORef ref (HoverDrv brush' crossUp' crossPlace')
      pure (if emitted then Just (pre <> delBrush <> delCross) else Nothing)
    Just (bx, by, bw, bh, cx, cy, scX, scY, sc, mBrush, mCross) -> do
      let (cw, ch) = overlayCellPx ed
          x0 = round bx :: Int; y0 = round by :: Int
          boxW = max 1 (round bw :: Int); boxH = max 1 (round bh :: Int)
          view = scaleA scX scY `composeA` translateA (fromIntegral (-cx)) (fromIntegral (-cy))
          clipPlace sw sh halfX halfY =
            clipHoverPlace (x0, y0, boxW, boxH) (cx, cy) (scX, scY) (sw, sh, halfX, halfY)
          placeOf imgId (ax, ay, sx, sy, sw', sh') =
            kittyPlaceAt imgId 1 (ay `div` ch, ax `div` cw) (ax `mod` cw, ay `mod` ch) (sx, sy, sw', sh') 3
      (brushOut, brushChanged, brush') <- case mBrush of
        Nothing -> case hdBrush hd of
          BrushNone -> pure (mempty, False, BrushNone)
          BrushSprite sp mp
            | isJust mp -> pure (kittyDeletePlacements hoverBrushImgId, True, BrushSprite sp Nothing)
            | otherwise -> pure (mempty, False, BrushSprite sp Nothing)
          BrushFallback _ n ->
            pure (delBrushImgs (hdBrush hd), n > 0, BrushNone)
        Just (hp, r) ->
          let rx = max 0.5 (r * scX); ry = max 0.5 (r * scY)
          in if rx <= 250 && ry <= 250
               then do
                 let qRx = round (rx * 4) :: Int
                     qRy = round (ry * 4) :: Int
                 (upB, didUp, sp@(_, _, halfX, halfY, sw, sh), oldP) <- case hdBrush hd of
                   BrushSprite cur@(cRx, cRy, _, _, _, _) curP | cRx == qRx && cRy == qRy ->
                     pure (mempty, False, cur, curP)
                   prevBrush -> do
                     let (hx, hy, img) = brushSpriteImage rx ry
                         sw' = imgW img; sh' = imgH img
                     batchId <- beginGfxBatch drv
                     pay <- encodeKittyFrame drv batchId caps (imageRGBA img) ZlibUntried
                     let delOld = delBrushImgs prevBrush
                     pure (delOld <> kittyTransmit hoverBrushImgId (sw', sh') pay, True, (qRx, qRy, hx, hy, sw', sh'), Nothing)
                 let newP = clipPlace sw sh halfX halfY hp
                 if not didUp && newP == oldP
                   then pure (mempty, False, BrushSprite sp newP)
                   else
                     let delP = if not didUp && isJust oldP then kittyDeletePlacements hoverBrushImgId else mempty
                         plB  = maybe mempty (placeOf hoverBrushImgId) newP
                     in pure (upB <> delP <> plB, True, BrushSprite sp newP)
               else do
                 -- Extreme zoom-in fallback (> 250 px display radius): render all
                 -- clipped bands and cache by geometry + hover point + radius so
                 -- unchanged frames emit nothing and exit/wipe always frees them.
                 let !fk = HoverFallbackKey cw ch x0 y0 boxW boxH cx cy scX scY hp r
                 case hdBrush hd of
                   BrushFallback curFk curN | curFk == fk ->
                     pure (mempty, False, BrushFallback curFk curN)
                   prevBrush -> do
                     let (tiles, _) = renderLayers view boxW boxH (brushOutlineCmds sc hp r)
                         delOld = delBrushImgs prevBrush
                         n = length tiles
                     parts <- if null tiles
                       then pure []
                       else do
                         batchId <- beginGfxBatch drv
                         forM (zip [0 ..] tiles) $ \(i, (tx, ty, img)) -> do
                           pay <- encodeKittyFrame drv batchId caps (imageRGBA img) ZlibUntried
                           let iid = hoverFallbackImgId i
                               p   = (x0 + tx, y0 + ty, 0, 0, imgW img, imgH img)
                           pure (kittyTransmit iid (imgW img, imgH img) pay <> placeOf iid p)
                     let changed = hasBrushRes prevBrush || n > 0
                     pure (delOld <> mconcat parts, changed, BrushFallback fk n)
      (crossOut, crossChanged, crossUp', crossPlace') <- case mCross of
        Nothing ->
          let b = if isJust (hdCrossPlace hd) then kittyDeletePlacements hoverCrossImgId else mempty
          in pure (b, isJust (hdCrossPlace hd), hdCrossUp hd, Nothing)
        Just sp -> do
          let (cHalf, cImg) = crosshairSpriteImage
              cSide = imgW cImg
          (upC, didUp) <- if hdCrossUp hd
            then pure (mempty, False)
            else do
              batchId <- beginGfxBatch drv
              pay <- encodeKittyFrame drv batchId caps (imageRGBA cImg) ZlibUntried
              pure (kittyTransmit hoverCrossImgId (cSide, cSide) pay, True)
          let newP = clipPlace cSide cSide cHalf cHalf sp
          if not didUp && newP == hdCrossPlace hd
            then pure (mempty, False, True, newP)
            else
              let delP = if not didUp && isJust (hdCrossPlace hd) then kittyDeletePlacements hoverCrossImgId else mempty
                  plC  = maybe mempty (placeOf hoverCrossImgId) newP
              in pure (upC <> delP <> plC, True, True, newP)
      writeIORef ref (HoverDrv brush' crossUp' crossPlace')
      pure (if preUsed || brushChanged || crossChanged
              then Just (pre <> brushOut <> crossOut)
              else Nothing)

-- | Incremental sixel hover layer: repaints only the cell-aligned old and new
-- bounding boxes of the hover brush outline (and aligned source crosshair)
-- from the cached pre-hover screen buffer ('adrSixelScreen'), avoiding a full
-- picture re-encode on every hover motion. Returns any cell boxes that need
-- blanking via 'damageRect' before the sixel payload is emitted (including
-- previously painted hover boxes whenever they are discarded, so P2=1
-- transparency never leaves ghost brush pixels on transparent areas).
sixelHoverOverlay :: Drv -> TermCaps -> Editor -> Bool -> IO (Maybe Builder, [(Int, Int, Int, Int)], Bool)
sixelHoverOverlay drv caps ed wiped = do
  let hoverRef  = adrSixelHover (drvEdit drv)
      screenRef = adrSixelScreen (drvEdit drv)
  prev0 <- readIORef hoverRef
  let prev    = if wiped then Nothing else prev0
      wipeDmg = if wiped then maybe [] shAbsBoxes prev0 else []
  gkCur <- readIORef (drvGfx drv)
  case (gkCur, edImage ed) of
    (Just key, Just idoc)
      | tcSixel caps, not (tcKittyGfx caps), isJust (edCellPx ed), imageOverlayWanted ed
      , gkKind key == GfxSixel, isNothing (idVec idoc) -> do
          let ad = idAnno idoc
              needHover = hasHoverBrush (edAnnoPrefs ed) ad || imageCaretVisible ed
          if not needHover && isNothing prev
            then writeIORef hoverRef Nothing >> pure (Nothing, wipeDmg, False)
            else do
              let (cw, ch) = overlayCellPx ed
                  (_, _, gcw, gch) = gkCrop key
              mScreen <- readIORef screenRef
              sc <- case mScreen of
                Just s | sscKey s == key -> pure s
                _ -> do
                  -- Cold-cache fallback (e.g. tiny terminal with no toolbar row where
                  -- entering edit mode did not change GfxKey.gkGeom).
                  let (img, dcrop) = pictureSample idoc (gkCrop key)
                      cellPx = case gkPx key of (0, 0) -> (8, 16); p -> p
                      (top, left, tw, th) = gkGeom key
                      allowUpscale = isJust (idCrop idoc) || gkPx key == (0, 0)
                      (r0, c0, _, _, pxW0, pxH0) = gfxFit cellPx (top, left, tw, th) (gcw, gch) allowUpscale
                      annos = toList (displayItems ad)
                      font = fontOf (edAnnoFont ed)
                      base0 = scaleRGBA img dcrop pxW0 pxH0
                      base1 = if null annos then base0
                                else compositeBS pxW0 pxH0 base0
                                       (fst (renderLayers (cropView (gkCrop key) pxW0 pxH0) pxW0 pxH0 (annosCmds font annos)))
                      sc0 = SixelScreenCache key r0 c0 pxW0 pxH0 base1
                  when (editingImage ed) (writeIORef screenRef (Just sc0))
                  pure sc0
              let row = sscRow sc; col = sscCol sc; pxW = sscW sc; pxH = sscH sc; screenRgba = sscRgba sc
                  view = cropView (gkCrop key) pxW pxH
                  scX  = fromIntegral pxW / fromIntegral (max 1 gcw)
                  scY  = fromIntegral pxH / fromIntegral (max 1 gch)
                  scale = (scX + scY) / 2
                  newGroups = hoverLayerCmdGroups (edAnnoPrefs ed) (idDen idoc) scale (effectiveRetouchSrc ed) ad
                           ++ [textCaretCmds (fontOf (edAnnoFont ed)) (edAnnoPrefs ed) scale ad
                              | imageCaretVisible ed]
                  -- Only resend the panel when a brush patch paints over it.
                  touchesTools boxes = case toolsBox ed of
                    Nothing -> False
                    Just (r,c,w,h) -> any (\(dy,dx,bw,bh) ->
                      col+dx < c+w && col+dx+bw > c && row+dy < r+h && row+dy+bh > r) boxes
                  emitBox groups (dr, dc, dCols, dRows) =
                    let x0 = dc * cw; y0 = dr * ch
                        subW = min pxW ((dc + dCols) * cw) - x0
                        subH = min pxH ((dr + dRows) * ch) - y0
                    in if subW <= 0 || subH <= 0
                         then (mempty, [(row + dr, col + dc, dCols, dRows)])
                         else
                           let subBase = cropRGBA pxW pxH screenRgba x0 y0 subW subH
                               subView = translateA (fromIntegral (-x0)) (fromIntegral (-y0)) `composeA` view
                               tiles   = concatMap (fst . renderLayers subView subW subH) groups
                               patch   = compositeBS subW subH subBase tiles
                               dmg     = [ (row + dr, col + dc, dCols, dRows) | rgbaHasTransparent subBase ]
                           in (sixelPlace (row + dr, col + dc) (subW, subH) patch, dmg)
              if null newGroups
                then case prev of
                  Nothing -> writeIORef hoverRef Nothing >> pure (Nothing, wipeDmg, False)
                  Just st -> do
                    let outs = map (emitBox []) (shBoxes st)
                        extraDmg = if shOrigin st /= (row, col) then shAbsBoxes st else []
                    writeIORef hoverRef Nothing
                    pure (if null outs then Nothing else Just (foldMap fst outs), wipeDmg ++ extraDmg ++ concatMap snd outs, touchesTools (shBoxes st))
                else case prev of
                  Just st | shEpoch st == idEpoch idoc, shGen st == adGen ad, shHoverGen st == adHoverGen ad ->
                    pure (Nothing, [], False)
                  _ -> do
                    let newBoxes   = hoverCellBoxes view (cw, ch) (pxW, pxH) newGroups
                        oldBoxes   = maybe [] shBoxes prev
                        dirtyBoxes = mergeCellBoxes (oldBoxes ++ newBoxes)
                        outs       = map (emitBox newGroups) dirtyBoxes
                    writeIORef hoverRef (Just (SixelHoverState (idEpoch idoc) (adGen ad) (adHoverGen ad) (row, col) newBoxes))
                    pure (if null dirtyBoxes then Nothing else Just (foldMap fst outs), wipeDmg ++ concatMap snd outs, touchesTools dirtyBoxes)
    _ -> do
      when (isJust prev0) (writeIORef hoverRef Nothing)
      pure (Nothing, maybe [] shAbsBoxes prev0, False)

-- | The cell pixel size the overlay geometry uses (8×16 when unknown).
overlayCellPx :: Editor -> (Int, Int)
overlayCellPx = stripCellPx

-- | The highlights over the single picture (an image, an SVG, a PDF page
-- fitted in the window), in absolute device pixels: the rubber band of a
-- drag in progress (a zoom drag anywhere, the PDF select tool's), and the
-- PDF select tool's selected lines. Only while that picture's pixels are up:
-- otherwise the cells draw them ('Cmedit.Render').
pictureHighlights :: TermCaps -> Editor -> [HlRect]
pictureHighlights caps ed
  | pageStripOn ed || not (imageOverlayWanted ed) = []
  | otherwise = case activePicture ed of
      Nothing -> []
      Just pic ->
        let lo = computeLayout ed
            (cw, ch) = overlayCellPx ed
            lw = if cw >= 14 then 2 else 1
            cellBox (ar, ac, br, bc) =
              let r0 = min ar br; r1 = max ar br; c0 = min ac bc; c1 = max ac bc
              in Rect (fromIntegral ((loTextLeft lo + c0) * cw)) (fromIntegral ((loTextTop lo + r0) * ch))
                      (fromIntegral ((loTextLeft lo + c1 + 1) * cw)) (fromIntegral ((loTextTop lo + r1 + 1) * ch))
            moved (ar, ac, br, bc) = (ar, ac) /= (br, bc)
            band = [ HlRect (cellBox b) bandRGB 0.9 lw
                   | Just b <- [idDrag pic, edPageView ed >>= pvBox], moved b ]
            -- The placement's cell box, computed here as 'vecGfxTarget' does
            -- but not through it: 'wantGfx' asks this function for the sixel
            -- key's highlights, and 'vecGfxTarget' asks 'wantGfx'.
            kind = if tcKittyGfx caps then GfxKitty else GfxSixel
            crop@(_, _, cropW, cropH) = imageCrop pic
            px = case cellPxKey ed of (0, 0) -> (8, 16); p -> p
            fills = case idVec pic of
              Just vd | pageViewOn ed ->
                let (row, col, cols, rows, _, _) =
                      gfxFitVector kind px (loTextTop lo, loTextLeft lo, loTextWidth lo, loTextHeight lo) (cropW, cropH)
                    (cx, cy, cwv, chv) = crop
                    (vw, vh) = vecDims (vdSize vd)
                    (sw, sh) = vdSize vd
                    bx = fromIntegral (col * cw); by = fromIntegral (row * ch)
                    bw = fromIntegral (cols * cw); bh = fromIntegral (rows * ch)
                    fx x = bx + (x * fromIntegral vw / sw - fromIntegral cx) / fromIntegral (max 1 cwv) * bw
                    fy y = by + (y * fromIntegral vh / sh - fromIntegral cy) / fromIntegral (max 1 chv) * bh
                in [ HlRect (Rect (fx x0) (fy y0) (fx x1) (fy y1)) selFillRGB 0.35 0
                   | (k, Rect x0 y0 x1 y1) <- pdfSelHighlights ed, Just k == fmap pvPage (edPageView ed) ]
              _ -> []
        in clipHighlights ed (fills ++ band)

-- Hold highlights to the text area (a selected line scrolled half off the
-- top must not draw over the menu bar, nor a placement reach past the
-- screen's last row and scroll it).
clipHighlights :: Editor -> [HlRect] -> [HlRect]
clipHighlights ed hls =
  let lo = computeLayout ed
      (cw, ch) = overlayCellPx ed
      ax0 = fromIntegral (loTextLeft lo * cw); ay0 = fromIntegral (loTextTop lo * ch)
      ax1 = ax0 + fromIntegral (loTextWidth lo * cw); ay1 = ay0 + fromIntegral (loTextHeight lo * ch)
      clip hr = let Rect x0 y0 x1 y1 = hrRect hr
                    r = Rect (max ax0 x0) (max ay0 y0) (min ax1 x1) (min ay1 y1)
                in if rectOk r then Just hr { hrRect = r } else Nothing
      rectOk (Rect x0 y0 x1 y1) = x1 - x0 >= 1 && y1 - y0 >= 1
  in mapMaybe clip hls

-- | Burn highlights (absolute device pixels) into a sixel payload placed at
-- cell @(row, col)@: sixel has no layers, so the outline and the tint are
-- part of the picture, and a moving drag re-sends it.
burnHighlights :: Editor -> (Int, Int) -> (Int, Int) -> [HlRect] -> BS.ByteString -> BS.ByteString
burnHighlights _ _ _ [] bs = bs
burnHighlights ed (row, col) (pxW, pxH) hls bs =
  let (cw, ch) = overlayCellPx ed
      ox = fromIntegral (col * cw); oy = fromIntegral (row * ch)
      shift hr = let Rect x0 y0 x1 y1 = hrRect hr in hr { hrRect = Rect (x0 - ox) (y0 - oy) (x1 - ox) (y1 - oy) }
  in St.tintRGBA pxW pxH (map shift hls) bs

-- | Kitty images of the highlight layer: three solid swatches uploaded
-- once, from which every outline and fill is cut as a source rectangle at
-- its exact pixel size, so drawing a rubber band per mouse motion is a few
-- placements (a couple of hundred bytes), never an image.
hlLineH, hlLineV, hlFillImg :: Int
hlLineH = 99997
hlLineV = 99996
hlFillImg = 99995

hlSwatches :: [(Int, (Int, Int), (Word8, Word8, Word8), Double)]
hlSwatches =
  [ (hlLineH, (4096, 4), bandRGB, 0.9)
  , (hlLineV, (4, 4096), bandRGB, 0.9)
  , (hlFillImg, (256, 64), selFillRGB, 0.35) ]

-- | The highlight layer on kitty: whatever 'pictureHighlights' or (for the
-- fit-width layout) 'stripHighlights' wants, placed from the swatches, only
-- when it changes. Sixel burns them into its payload instead, and with no
-- known cell size the layer is not drawn (its pixels could not be placed).
hlOverlay :: Drv -> TermCaps -> Editor -> Bool -> IO (Maybe Builder)
hlOverlay drv caps ed wiped = do
  let v = drvVec drv
  so0 <- readIORef (vdrStrip v)
  let so = if wiped then so0 { soHl = Nothing, soHlUp = False } else so0
      -- (gone already after a delete-all; after a full redraw maybe not)
      pre = if wiped && soHlUp so0 then foldMap (\(i, _, _, _) -> kittyDeleteImage i) hlSwatches else mempty
      lo = computeLayout ed
      (cw, ch) = overlayCellPx ed
      kittyOk = tcKittyGfx caps && isJust (edCellPx ed)
      want
        | not kittyOk = []
        | pageStripOn ed = if stripOverlayActive ed && stripKittyTiles caps ed
                             then clipHighlights ed [ hr { hrRect = absR (hrRect hr) } | hr <- stripHighlights ed ]
                             else []
        | otherwise = pictureHighlights caps ed
      absR (Rect x0 y0 x1 y1) = let ox = fromIntegral (loTextLeft lo * cw); oy = fromIntegral (loTextTop lo * ch)
                                in Rect (x0 + ox) (y0 + oy) (x1 + ox) (y1 + oy)
      prev = fromMaybe [] (soHl so)
  if want == prev && (isJust (soHl so) || null want)
    then writeIORef (vdrStrip v) so >> pure (if wiped && soHlUp so0 then Just pre else Nothing)
    else do
      let clear = if null prev then mempty else foldMap (\(i, _, _, _) -> kittyDeletePlacements i) hlSwatches
      up <- if soHlUp so || null want then pure mempty else do
        batchId <- beginGfxBatch drv
        fmap mconcat $ forM hlSwatches $ \(i, (w, h), rgb, a) -> do
          let bytes = St.highlightImage w h [HlRect (Rect 0 0 (fromIntegral w) (fromIntegral h)) rgb a 0]
          pay <- encodeKittyFrame drv batchId caps bytes ZlibUntried
          pure (kittyTransmit i (w, h) pay)
      let pieces = concat (zipWith hlPieces [1 ..] want)
          places = mconcat [ kittyPlaceAt i pid (y `div` ch, x `div` cw) (x `mod` cw, y `mod` ch) (0, 0, w, h) 1
                           | (pid, (i, x, y, w, h)) <- zip [1 ..] pieces ]
      writeIORef (vdrStrip v) so { soHl = if null want then Nothing else Just want
                                 , soHlUp = soHlUp so || not (null want) }
      pure (Just (pre <> clear <> up <> places))
  where
    -- one highlight as swatch cuts: (image, x, y, w, h) in device pixels
    hlPieces :: Int -> HlRect -> [(Int, Int, Int, Int, Int)]
    hlPieces _ hr =
      let Rect fx0 fy0 fx1 fy1 = hrRect hr
          x0 = floor fx0; y0 = floor fy0; x1 = ceiling fx1; y1 = ceiling fy1
          lw = hrOutline hr
          tileH i x y w h = [ (i, xx, y, min 4096 (x + w - xx), h) | xx <- [x, x + 4096 .. x + w - 1] ]
          tileV i x y w h = [ (i, x, yy, w, min 4096 (y + h - yy)) | yy <- [y, y + 4096 .. y + h - 1] ]
          fill = [ (hlFillImg, xx, yy, min 256 (x1 - xx), min 64 (y1 - yy))
                 | yy <- [y0, y0 + 64 .. y1 - 1], xx <- [x0, x0 + 256 .. x1 - 1] ]
      in if lw <= 0 then fill
         else tileH hlLineH x0 y0 (x1 - x0) (min 4 lw) ++ tileH hlLineH x0 (y1 - min 4 lw) (x1 - x0) (min 4 lw)
              ++ tileV hlLineV x0 (y0 + lw) (min 4 lw) (max 0 (y1 - y0 - 2 * lw))
              ++ tileV hlLineV (x1 - min 4 lw) (y0 + lw) (min 4 lw) (max 0 (y1 - y0 - 2 * lw))

-- | Does the fit-width layout go to kitty as individually placed bands
-- (cell size known, so a band can be put at an exact pixel), rather than
-- as one composite?
stripKittyTiles :: TermCaps -> Editor -> Bool
stripKittyTiles caps ed = tcKittyGfx caps && isJust (edCellPx ed)

-- | The PDF fit-width layout on a pixel terminal. On kitty with a known
-- cell size each band is uploaded once (as its own image id) and placed at
-- its exact pixel with a source rectangle clipped to the view, so a scroll
-- step only moves placements; bands that leave the view lose their
-- placement, and bands the model has dropped are freed. Otherwise (sixel,
-- or kitty with no cell size to place pixels by) the view is composited
-- and sent whole when it changes, the highlights burned in. Leaving the
-- layout deletes everything it put up.
stripOverlay :: Drv -> TermCaps -> Editor -> Bool -> IO (Maybe Builder)
stripOverlay drv caps ed wiped = do
  let v = drvVec drv
  so0 <- readIORef (vdrStrip v)
  let so = if wiped then so0 { soIds = M.empty, soPlaced = M.empty, soFrame = Nothing } else so0
      -- after a delete-all they are gone; after a full redraw they may not be
      pre = if wiped then foldMap kittyDeleteImage (M.elems (soIds so0)) else mempty
      teardown = do
        writeIORef (vdrStrip v) so { soIds = M.empty, soPlaced = M.empty, soFrame = Nothing, soSixBox = Nothing }
        pure (Just (pre <> foldMap kittyDeleteImage (M.elems (soIds so))
              <> (if isJust (soFrame so) && tcKittyGfx caps then kittyDeleteImage 1 else mempty)))
  case stripState ed of
    Just (_, pv, g, a, pan) | stripOverlayActive ed, tcKittyGfx caps || tcSixel caps ->
      let lo = computeLayout ed
          top = loTextTop lo; left = loTextLeft lo
          pieces = St.visiblePieces g a
          keysOf k = [ key | pc <- pieces, pcPage pc == k, key <- St.tilesFor g pan False (stripSceneOf pv) pc 0 (sgViewH g) ]
          look k = M.lookup k (pvTiles pv)
      in if stripKittyTiles caps ed
        then do
          let (cw, ch) = overlayCellPx ed
              cl = St.colLeft g pan
              vis = [ (k, tb, ((top + y0 `div` ch, left + x0 `div` cw), (x0 `mod` cw, y0 `mod` ch), (x0 - sx0, y0 - sy0, x1 - x0, y1 - y0)))
                    | pc <- pieces, k <- keysOf (pcPage pc), Just tb <- [look k]
                    , let sx0 = cl + tkX k; sy0 = pcTop pc + tkY k
                          x0 = max 0 sx0; x1 = min (sgViewW g) (sx0 + tkW k)
                          y0 = max 0 sy0; y1 = min (sgViewH g) (sy0 + tkH k)
                    , x1 > x0, y1 > y0 ]
          -- a composite left over from before the cell size was known
          let dropComposite = if isJust (soFrame so) then kittyDeleteImage 1 else mempty
          batchId <- beginGfxBatch drv
          (ids, next, ups) <- foldM (\(m, n, acc) (k, tb, _) -> case M.lookup k m of
              Just _ -> pure (m, n, acc)
              Nothing -> do
                -- (the job compressed it when the terminal takes zlib; a band
                -- it could not shrink is not tried again on this thread)
                pay <- encodeKittyFrame drv batchId caps (tbRGBA tb) (maybe ZlibSkip ZlibReady (tbZlib tb))
                recordGfxStat drv (kittyPayloadWireBytes pay) (kittyPayloadMode pay)
                pure (M.insert k n m, n + 1, acc <> kittyTransmit n (tbW tb, tbH tb) pay))
            (soIds so, soNextId so, mempty) vis
          let placedNow = M.fromList [ (i, pl) | (k, _, pl) <- vis, Just i <- [M.lookup k ids] ]
              moves = mconcat [ kittyPlaceAt i 1 rc off src 0
                              | (i, pl@(rc, off, src)) <- M.toList placedNow, M.lookup i (soPlaced so) /= Just pl ]
              unplace = mconcat [ kittyDeletePlacements i | i <- M.keys (soPlaced so), M.notMember i placedNow ]
              -- bands the model no longer holds are freed on the terminal too
              (keep, gone) = M.partitionWithKey (\k _ -> M.member k (pvTiles pv)) ids
              free = foldMap kittyDeleteImage (M.elems gone)
          writeIORef (vdrStrip v) so { soIds = keep, soPlaced = M.filterWithKey (\i _ -> i `elem` M.elems keep) placedNow
                                     , soNextId = if next > 2000000000 then stripFirstId else next, soFrame = Nothing
                                     , soSixBox = Nothing }
          let out = pre <> dropComposite <> ups <> unplace <> moves <> free
              quiet = M.null gone && M.null (M.difference ids (soIds so)) && M.null (M.difference (soPlaced so) placedNow)
                      && all (\(i, pl) -> M.lookup i (soPlaced so) == Just pl) (M.toList placedNow)
                      && isNothing (soFrame so) && not wiped
          pure (if quiet then Nothing else Just out)
        else do
          let hls = stripHighlights ed
              present = [ k | pc <- pieces, k <- keysOf (pcPage pc), isJust (look k) ]
              frameKey = show (sgViewW g, sgViewH g, a, pan, St.colWidth g, present, hls, top, left, loTextWidth lo, loTextHeight lo)
          if soFrame so == Just frameKey then writeIORef (vdrStrip v) so >> pure Nothing else do
            let desk = if tcKittyGfx caps then Nothing else Just (0x3A, 0x3A, 0x3A)
                rgba = St.composeView g pan pieces look keysOf hls desk
                freeTiles = foldMap kittyDeleteImage (M.elems (soIds so))
            writeIORef (vdrStrip v) so { soIds = M.empty, soPlaced = M.empty, soFrame = Just frameKey
                                       , soSixBox = if tcKittyGfx caps then Nothing
                                                    else Just (top, left, loTextWidth lo, loTextHeight lo) }
            if tcKittyGfx caps
              then do
                batchId <- beginGfxBatch drv
                pay <- encodeKittyFrame drv batchId caps rgba ZlibUntried
                recordGfxStat drv (kittyPayloadWireBytes pay) (kittyPayloadMode pay)
                pure (Just (pre <> freeTiles <> kittyPlacePayload (top, left) (loTextWidth lo, loTextHeight lo) (sgViewW g, sgViewH g) pay))
              else do
                recordGfxStat drv (fromIntegral (BS.length rgba)) "sixel"
                pure (Just (sixelPlace (top, left) (sgViewW g, sgViewH g) rgba))
    _ | M.null (soIds so) && isNothing (soFrame so) -> writeIORef (vdrStrip v) so { soSixBox = Nothing } >> pure (if wiped && not (M.null (soIds so0)) then Just pre else Nothing)
      -- Covered for a moment (a menu, a dialog): the bands only lose their
      -- placements, so closing it re-places them without re-sending a pixel.
      | pageStripOn ed && isNothing (soFrame so) ->
          if M.null (soPlaced so) then writeIORef (vdrStrip v) so { soSixBox = Nothing } >> pure (if wiped then Just pre else Nothing)
          else do
            writeIORef (vdrStrip v) so { soPlaced = M.empty, soSixBox = Nothing }
            pure (Just (pre <> foldMap kittyDeletePlacements (M.keys (soPlaced so))))
      | otherwise -> teardown

------------------------------------------------------------------------------
-- The terminal panel's pictures

-- | What of the terminal panel's pictures is on the real terminal.
data TermGfxOut = TermGfxOut
  { tgUp     :: !(M.Map (Int, Int) Int)
    -- ^ (terminal id, picture key) to the kitty image id it was uploaded as.
  , tgPlaced :: !(M.Map (Int, Int) (Int, Int, GfxPiece, Int))
    -- ^ (kitty image id, placement id) to what is placed there: screen row,
    --   column, the piece, its layer.
  , tgNext   :: !Int
  , tgSix    :: ![((Int, Int, Int, Int), (Int, Int, GfxPiece))]
    -- ^ The sixel pieces painted: their cells (top, left, width, height) and
    --   identity (terminal id, picture key, piece).
  }

emptyTermGfxOut :: TermGfxOut
emptyTermGfxOut = TermGfxOut M.empty M.empty termGfxFirstId []

-- | Kitty image ids for the panel's pictures, @[termGfxFirstId,
-- termGfxLastId)@: clear of every other range (the fit-width strip's ends
-- at 2 000 000 000; text strips, chrome and popups 2 100 000 000 to
-- 2 400 000 000; folder menus 2 500 000 000 to 2 600 000 000, Quick Look
-- 2 700 000 000 to 2 800 000 000, folder tiles 3 000 000 000 to
-- 4 000 000 000). Allocation wraps within the range.
termGfxFirstId, termGfxLastId :: Int
termGfxFirstId = 2800000000
termGfxLastId  = 3000000000

-- | The pieces of the panel's pictures in view, at screen cells:
-- (terminal id, picture, screen row, screen column, piece, layer). Empty
-- unless the real terminal draws them ('termGfxActive').
termGfxWanted :: Editor -> [(Int, VtImg, Int, Int, GfxPiece, Int)]
termGfxWanted ed
  | not (termGfxActive ed) = []
  | otherwise = case (activeTerm (edTerm ed), termGridOf lo, edCellPx ed) of
      (Just t, Just (gRows, gCols), Just cell) ->
        let scr = displayScreen t
            top = loPanelTop lo + 1
            gut = loTermGutter lo
        in [ (tmId t, img, top + gpRow pc, gut + gpCol pc, pc, vpZ pl)
           | (vt, pl) <- drawnPlaces (gRows, gCols) (vtViewPlaces scr (displayScroll t))
           , Just img <- [vtImage scr (vpImg pl)]
           , pc <- placePieces cell (gRows, gCols) vt pl ]
      _ -> []
  where lo = computeLayout ed

-- | The panel's pictures on the real terminal. On kitty each picture is
-- uploaded once and its pieces are placements that move as the panel
-- scrolls (pictures whose terminal dropped them are freed). On sixel the
-- pieces are painted whenever anything about them or the cells under them
-- changed, the cells of the old ones repainted first (the damage returned).
-- @wiped@: a full redraw or another overlay's delete-all took ours away.
termGfxOverlay :: Drv -> TermCaps -> Editor -> Maybe Screen -> Screen -> Bool
               -> IO (Maybe Builder, [(Int, Int, Int, Int)])
termGfxOverlay drv caps ed prev scr wiped = do
  tg0 <- readIORef (drvTermGfx drv)
  let want = termGfxWanted ed
      pre = if wiped then foldMap kittyDeleteImage (M.elems (tgUp tg0)) else mempty
      tg = if wiped then tg0 { tgUp = M.empty, tgPlaced = M.empty, tgSix = [] } else tg0
      cell = fromMaybe (1, 1) (edCellPx ed)
  if | tcKittyGfx caps -> do
         (up, next, ups) <- foldM (\(m, n, acc) (tid, img, _, _, _, _) -> case M.lookup (tid, viKey img) m of
             Just _ -> pure (m, n, acc)
             Nothing -> do
               batchId <- beginGfxBatch drv
               pay <- encodeKittyFrame drv batchId caps (viRGBA img) ZlibUntried
               recordGfxStat drv (kittyPayloadWireBytes pay) (kittyPayloadMode pay)
               let n' = if n + 1 >= termGfxLastId then termGfxFirstId else n + 1
               pure (M.insert (tid, viKey img) n m, n', acc <> kittyTransmit n (viW img, viH img) pay))
           (tgUp tg, tgNext tg, mempty) want
         -- placement ids: 1, 2 ... per picture, in view order
         let numbered = snd (foldl' (\(cnt, acc) (tid, img, r, c, pc, z) ->
                          let k = (tid, viKey img)
                              p = M.findWithDefault 0 k cnt + 1
                          in (M.insert k p cnt, (k, p, (r, c, pc, z)) : acc)) (M.empty, []) want)
             desired = M.fromList [ ((kid, p), v) | (k, p, v) <- numbered, Just kid <- [M.lookup k up] ]
             places = mconcat
               [ if gpNative pc then kittyPlaceAt kid p (r, c) (gpOff pc) (gpSrc pc) z
                 else kittyPlaceCellsCrop kid p (r, c) (gpCols pc, gpRows pc) (gpSrc pc) z
               | ((kid, p), v@(r, c, pc, z)) <- M.toList desired, M.lookup (kid, p) (tgPlaced tg) /= Just v ]
             unplace = mconcat [ kittyDeletePlacement kid p | (kid, p) <- M.keys (tgPlaced tg), M.notMember (kid, p) desired ]
             -- a picture its terminal no longer has is freed here too
             alive (tid, key) = case [ t | t <- termList (edTerm ed), tmId t == tid ] of
               (t : _) -> isJust (vtImage (tmScreen t) key) || isJust (vtImage (displayScreen t) key)
               [] -> False
             (keep, gone) = M.partitionWithKey (\k _ -> alive k) up
             frees = foldMap kittyDeleteImage (M.elems gone)
             quiet = not wiped && M.null gone && M.size up == M.size (tgUp tg) && desired == tgPlaced tg
         writeIORef (drvTermGfx drv) $! tg { tgUp = keep, tgPlaced = desired, tgNext = next, tgSix = [] }
         pure (if quiet then Nothing else Just (pre <> ups <> unplace <> places <> frees), [])
     | tcSixel caps -> do
         let cur = [ ((r, c, gpCols pc, gpRows pc), (tid, viKey img, pc)) | (tid, img, r, c, pc, _) <- want ]
             touched (r, c, w, h) = case prev of
               Nothing -> True
               Just p | scrW p /= scrW scr || scrH p /= scrH scr -> True
                      | otherwise -> or [ scrCells p A.! i /= scrCells scr A.! i
                                        | rr <- [max 0 r .. min (scrH scr) (r + h) - 1]
                                        , cc <- [max 0 c .. min (scrW scr) (c + w) - 1]
                                        , let i = rr * scrW scr + cc ]
             same = not wiped && map snd cur == map snd (tgSix tg) && not (any (touched . fst) cur)
         if same then pure (Nothing, []) else do
           let (cw, ch) = cell
               out = mconcat [ sixelPlace (r, c) (gpCols pc * cw, gpRows pc * ch) (cropScale img pc cell)
                             | (tid, img, r, c, pc, _) <- want, let _ = tid ]
           unless (null want) $ recordGfxStat drv (fromIntegral (sum [ gpCols pc * gpRows pc * cw * ch * 4 | (_, _, _, _, pc, _) <- want ])) "sixel"
           writeIORef (drvTermGfx drv) $! tg { tgSix = cur }
           pure (if null want && null (tgSix tg) then Nothing else Just out, map fst (tgSix tg))
     | otherwise -> pure (Nothing, [])

-- Is a pixel placement wanted right now, and under what identity?
wantGfx :: TermCaps -> Editor -> Maybe GfxKey
wantGfx caps ed = do
  idoc <- activePicture ed
  kind <- if tcKittyGfx caps then Just GfxKitty
          else if tcSixel caps then Just GfxSixel
          else Nothing
  -- 'imageOverlayActive' decides *whether* a placement is wanted (image is the
  -- unobstructed content; any modal, menu or search view falls back to the cell
  -- picture beneath — explorer-panel focus is allowed since the panel sits left
  -- of the image). The renderer shares that predicate and blanks the cell area
  -- when it holds, so the two never disagree. Caps only pick the *kind* here.
  if not (imageOverlayWanted ed)
    then Nothing
    else let lo = computeLayout ed
         in Just GfxKey
              { gkPath = edPath ed
              , gkCrop = imageCrop idoc
              , gkGeom = (loTextTop lo, loTextLeft lo, loTextWidth lo, loTextHeight lo)
              , gkPx   = cellPxKey ed
              , gkKind = kind
              , gkScene = maybe 0 vdSceneId (idVec idoc)
              , gkEpoch = idEpoch idoc
              , gkDen = idDen idoc
              , gkHl = if kind == GfxSixel then pictureHighlights caps ed else []
              , gkAnno = case idVec idoc of
                  Nothing -> let (n, l) = annoItemsKey (idAnno idoc)
                             in (n, l, n /= 0 && isJust (fontOf (edAnnoFont ed)))
                  Just _  -> (0, -1, False)
              , gkDraft = case idVec idoc of
                  Nothing | kind == GfxSixel, hasStaticSixelOverlay ed (idAnno idoc) -> adGen (idAnno idoc)
                  _ -> -1
              , gkFrame = idFrame idoc
              }

-- A vector picture's placement: rasterised from the scene at exactly the
-- placement's pixel size and crop, on a background job ('JVecGfx'), and
-- placed once the raster is in the cache. While it renders, the previous
-- placement of the same document stays on screen (a zoom shows the old
-- pixels for a moment, never nothing); a placement belonging to some other
-- document is removed at once.
vecPlacement :: Drv -> TermCaps -> Editor -> Maybe GfxKey -> GfxKey -> IO (Maybe Builder)
vecPlacement drv caps ed mprev key = do
  cache <- readIORef (vdrGfx (drvVec drv))
  let target = vecGfxTarget caps ed
      look = case target of
        Just (_, vk, _, _) -> lookup vk cache
        Nothing -> Nothing
      failed = maybe False (isJust . vdError) (activePicVec ed)
      samePlace = case mprev of
        Just prev -> gkPath prev == gkPath key && gkGeom prev == gkGeom key
                     && gkPx prev == gkPx key && gkKind prev == gkKind key
        Nothing -> False
  case (target, look) of
    (Just (_, _, _, (row, col, cols, rows, pxW, pxH)), Just (Just vr)) -> do
      writeIORef (drvGfx drv) (Just key)
      case gkKind key of
        GfxKitty -> do
          writeIORef (drvSixelBox drv) Nothing
          batchId <- beginGfxBatch drv
          pay <- encodeKittyFrame drv batchId caps (vrRaw vr) (vrZlib vr)
          recordGfxStat drv (kittyPayloadWireBytes pay) (kittyPayloadMode pay)
          pure (Just (kittyPlacePayload (row, col) (cols, rows) (pxW, pxH) pay))
        GfxSixel -> do
          writeIORef (drvSixelBox drv) (Just (sixelFootprint key (row, col) (pxW, pxH)))
          recordGfxStat drv (fromIntegral (BS.length (vrRaw vr))) "sixel"
          pure (Just (sixelPlace (row, col) (pxW, pxH) (burnHighlights ed (row, col) (pxW, pxH) (gkHl key) (vrRaw vr))))
    -- Nothing to place yet (still rendering) or ever (refused, failed): the
    -- previous placement may stay up only while this one is genuinely on its
    -- way, and only at the same place ('keepPreviousPlacement'); otherwise a
    -- failed page would sit under the previous page's pixels indefinitely.
    _ | isNothing mprev -> pure Nothing
      | keepPreviousPlacement samePlace failed (fmap (const ()) <$> look) -> pure Nothing
      | otherwise -> do
          writeIORef (drvGfx drv) Nothing
          writeIORef (drvSixelBox drv) Nothing
          pure (Just kittyGfxDeleteAll)

-- | The cells a sixel picture placed at cell @(row, col)@, @pxW × pxH@
-- pixels drawn 1:1, covers: whole cells at the key's cell size, or the
-- whole text area when the cell size is unknown (the placement assumed one,
-- so its extent in cells is a guess).
sixelFootprint :: GfxKey -> (Int, Int) -> (Int, Int) -> (Int, Int, Int, Int)
sixelFootprint key (row, col) (pxW, pxH) = case gkPx key of
  (cw, ch) | cw > 0, ch > 0 -> (row, col, (pxW + cw - 1) `div` cw, (pxH + ch - 1) `div` ch)
  _ -> gkGeom key

-- Scale the cropped source to the fitted pixel size and emit the placement.
-- A multi-frame image on real kitty ('edGfxKittyAnim') uploads the whole
-- animation (each frame scaled to the same fitted resolution, bounded by
-- 'maxAnimGfxPixels' in total) and lets the terminal loop it; a terminal
-- that speaks only the static kitty protocol (Ghostty, WezTerm) gets the
-- frames pre-uploaded as separate image ids and the editor's tick swaps the
-- visible placement per frame — @prevFrame@ is 'Just' when the previous
-- placement was the same animation, so only the swap needs emitting. On
-- sixel the placement shows the current frame and the tick re-places it per
-- frame ('gkFrame' is in the key). A zoom crop on any kitty-protocol
-- terminal deliberately shows a still (see 'imageKittyAnim').
placeGfxIO :: Drv -> TermCaps -> Editor -> GfxKey -> Maybe Int -> IO Builder
placeGfxIO drv caps ed key prevFrame = case edImage ed of
  Nothing -> writeIORef (drvSixelBox drv) Nothing >> pure mempty
  Just idoc -> do
    let (_, _, cw, ch) = gkCrop key
        -- The fit is the full-resolution crop's; the pixels come from the
        -- decode, which for a reduced JPEG is smaller ('pictureSample').
        (img, dcrop@(_, _, dcw, dch)) = pictureSample idoc (gkCrop key)
        cellPx = case gkPx key of (0, 0) -> (8, 16); p -> p  -- unknown: assume 2:1
        (top, left, tw, th) = gkGeom key
        -- Fill (upscale) only when zoomed into a crop, or when the real cell
        -- pixel size is unknown so "native" is meaningless; otherwise a small
        -- image stays at 1:1 and centred. Matches 'imageFitCap' for the cell view.
        allowUpscale = isJust (idCrop idoc) || gkPx key == (0, 0)
        (row, col, cols, rows, pxW0, pxH0) = gfxFit cellPx (top, left, tw, th) (cw, ch) allowUpscale
        -- Kitty scales the payload into the cell box, so a payload is never
        -- larger than the decoded crop (an upscale would only cost bytes);
        -- sixel draws 1:1, so it keeps the fitted size and is upsampled.
        shrink = minimum [ 1.0, fromIntegral dcw / fromIntegral (max 1 pxW0)
                         , fromIntegral dch / fromIntegral (max 1 pxH0) ] :: Double
        -- Annotations are drawn at the size they are shown at, so a picture
        -- carrying them is sent at the fitted size, not shrunk to its decode.
        ad = if isNothing (idVec idoc) then idAnno idoc else emptyAnnoDoc
        annos = toList (displayItems ad)
        font = fontOf (edAnnoFont ed)
        (pxW, pxH)
          | gkKind key == GfxKitty, shrink < 1, null annos =
              (max 1 (min dcw (round (fromIntegral pxW0 * shrink))), max 1 (min dch (round (fromIntegral pxH0 * shrink))))
          | otherwise = (pxW0, pxH0)
        frames = idFrames idoc
        nFrames = length frames
        kittyAnim = gkKind key == GfxKitty && nFrames > 1 && isNothing (idCrop idoc)
                    && not (annoPinned ad)   -- an edited animation is a still
        -- the committed annotations painted over the scaled crop
        withAnnos rgba
          | null annos = rgba
          | otherwise = compositeBS pxW pxH rgba
              (fst (renderLayers (cropView (gkCrop key) pxW pxH) pxW pxH (annosCmds font annos)))
        -- sixel: non-hover draft layer (drag, text, crop, pending retouch, or
        -- stationary source pin); hover footprints are patched incrementally by
        -- 'sixelHoverOverlay' over the cached screen buffer ('adrSixelScreen').
        withDraft prevTiles rgba
          | hasStaticSixelOverlay ed ad =
              let (_, _, gcw, _) = gkCrop key
                  scale = fromIntegral pxW / fromIntegral (max 1 gcw)
                  vecCmds = pendingRetouchCmds (edAnnoPrefs ed) (pendingRetouchList ed)
                            ++ staticDraftLayerCmds font (edAnnoPrefs ed) scale (effectiveRetouchSrc ed) ad
                  vecTiles = fst (renderLayers (cropView (gkCrop key) pxW pxH) pxW pxH vecCmds)
              in compositeBS pxW pxH rgba (prevTiles ++ vecTiles)
          | otherwise = rgba
        -- 1-based image id of an animation frame in the client-driven scheme.
        frameId f = (f `mod` nFrames) + 1
        -- Shrink the common frame resolution so the whole upload fits the
        -- animation budget; kitty stretches the payload back into the cell box.
        animScale = min 1.0 (sqrt (fromIntegral maxAnimGfxPixels
                                   / fromIntegral (max 1 (pxW * pxH * length frames)))) :: Double
        apxW = max 1 (round (fromIntegral pxW * animScale))
        apxH = max 1 (round (fromIntegral pxH * animScale))
        animRaw = [ (scaleRGBA f (0, 0, imgW f, imgH f) apxW apxH, delay)
                  | (f, delay) <- frames ]
    -- Animations with more frames than the local shm ring budget cannot hold
    -- every frame in /dev/shm concurrently without risking self-eviction or
    -- flooding /dev/shm; fall back to o=z (or lazy raw t=d) instead.
    let animCaps
          | nFrames > maxGfxTmpCount = caps { tcKittyShm = False }
          | otherwise                = caps
        useAltTransport = tcKittyShm animCaps || tcKittyZlib animCaps
    writeIORef (drvSixelBox drv)
      (if gkKind key == GfxSixel then Just (sixelFootprint key (row, col) (pxW, pxH)) else Nothing)
    case gkKind key of
      GfxKitty
        | kittyAnim, edGfxKittyAnim ed, not useAltTransport -> do
            -- Plain kitty: keep animation frame scaling lazy so only one frame
            -- is live in heap at a time while hPutBuilder streams to stdout.
            let !wBytes = fromIntegral nFrames * kittyInlineWireBytes False (apxW * apxH * 4)
            recordGfxStat drv wBytes "kitty inline"
            pure (kittyPlaceAnim (row, col) (cols, rows) (apxW, apxH) animRaw)
        | kittyAnim, edGfxKittyAnim ed -> do
            batchId <- beginGfxBatch drv
            animPay <- forM animRaw $ \(bs, delay) -> do
              p <- encodeKittyFrame drv batchId animCaps bs ZlibUntried
              pure (p, delay)
            let !wBytes = sum [ kittyPayloadWireBytes p | (p, _) <- animPay ]
                !mode   = case animPay of
                            ((p, _) : _) -> kittyPayloadMode p
                            []           -> "kitty inline"
            recordGfxStat drv wBytes mode
            pure (kittyPlaceAnimPayload (row, col) (cols, rows) (apxW, apxH) animPay)
        | kittyAnim, Just pf <- prevFrame, pf /= gkFrame key -> do
            -- Same client-driven animation, next frame: the data is resident.
            modifyIORef' (stGfxBytes (drvStats drv)) (+ 48)
            pure (kittySwapFrame (row, col) (cols, rows)
                                 (Just (frameId pf)) (frameId (gkFrame key)))
        | kittyAnim, not useAltTransport -> do
            let !wBytes = fromIntegral nFrames * kittyInlineWireBytes False (apxW * apxH * 4)
            recordGfxStat drv wBytes "kitty inline"
            pure (kittyClientAnim (row, col) (cols, rows) (apxW, apxH)
                                  (gkFrame key `mod` nFrames) (map fst animRaw))
        | kittyAnim -> do
            batchId <- beginGfxBatch drv
            animPay <- forM animRaw $ \(bs, _) ->
              encodeKittyFrame drv batchId animCaps bs ZlibUntried
            let !wBytes = sum (map kittyPayloadWireBytes animPay)
                !mode   = case animPay of
                            (p : _) -> kittyPayloadMode p
                            []      -> "kitty inline"
            recordGfxStat drv wBytes mode
            pure (kittyClientAnimPayload (row, col) (cols, rows) (apxW, apxH)
                                         (gkFrame key `mod` nFrames) animPay)
        | otherwise -> do
            let rgba = withAnnos (scaleRGBA img dcrop pxW pxH)
            batchId <- beginGfxBatch drv
            pay <- encodeKittyFrame drv batchId caps rgba ZlibUntried
            recordGfxStat drv (kittyPayloadWireBytes pay) (kittyPayloadMode pay)
            pure (kittyPlacePayload (row, col) (cols, rows) (pxW, pxH) pay)
      GfxSixel -> do
        -- While editing, the picture with its committed annotations is
        -- kept, so a drag's every step burns only the draft into a copy.
        let baseKey = key { gkDraft = -1, gkHl = [] }
            baseRef = adrBase (drvEdit drv)
        cached <- readIORef baseRef
        base <- case cached of
          Just (k, bs) | k == baseKey -> pure bs
          _ -> do
            let bs = withAnnos (scaleRGBA img dcrop pxW pxH)
            writeIORef baseRef (if editingImage ed then Just (baseKey, bs) else Nothing)
            pure bs
        sixelPrevTiles <- if hasActiveDraftOverlay ed ad
                            then livePreviewTilesIO drv font idoc (gkCrop key) pxW pxH ed
                            else do
                              writeIORef (adrPreview (drvEdit drv)) Nothing
                              writeIORef (adrPending (drvEdit drv)) Nothing
                              writeIORef (adrPendingPatches (drvEdit drv)) (0, [])
                              writeIORef (adrPresented (drvEdit drv)) Nothing
                              pure []
        let rgba = burnHighlights ed (row, col) (pxW, pxH) (gkHl key) (withDraft sixelPrevTiles base)
        writeIORef (adrSixelScreen (drvEdit drv))
          (if editingImage ed then Just (SixelScreenCache key row col pxW pxH rgba) else Nothing)
        recordGfxStat drv (fromIntegral (pxW * pxH * 4)) "sixel"
        pure (sixelPlace (row, col) (pxW, pxH) rgba)

------------------------------------------------------------------------------
-- Kitty local-transport (t=s / t=t) and zlib (o=z) driver helpers (plan 0041)

localTransChar :: KittyLocalKind -> Char
localTransChar KittyLocalShm  = 's'
localTransChar KittyLocalTemp = 't'

-- | Send the i=32 local-transport probe once per session after kitty graphics
-- (i=31) is confirmed.
probeKittyLocal :: Drv -> IO ()
probeKittyLocal drv = do
  already <- readIORef (drvGfxProbed drv)
  unless already $ do
    writeIORef (drvGfxProbed drv) True
    mref <- mask_ $ do
      r <- writeKittyLocal (BS.pack [0, 0, 0, 255])
      forM_ r $ \(kind, name) -> do
        now <- getMonotonicTime
        writeIORef (drvGfxProbe drv) (Just (kind, name, now))
      pure r
    forM_ mref $ \(kind, name) -> do
      emit (kittyLocalProbe (localTransChar kind) name)
      hFlush stdout

-- | Unlink any still-tracked i=32 probe object immediately.
unlinkPendingProbe :: Drv -> IO ()
unlinkPendingProbe drv = do
  mp <- atomicModifyIORef' (drvGfxProbe drv) (\cur -> (Nothing, cur))
  forM_ mp $ \(kind, name, _) -> unlinkKittyLocal kind name

-- | Unlink an unanswered i=32 probe object once 2 s have elapsed (terminal
-- ignored the query silently).
sweepExpiredGfxProbe :: Drv -> IO ()
sweepExpiredGfxProbe drv = do
  mp <- readIORef (drvGfxProbe drv)
  forM_ mp $ \(_, _, createdAt) -> do
    now <- getMonotonicTime
    when (now - createdAt >= 2.0) (unlinkPendingProbe drv)

maxGfxTmpCount :: Int
maxGfxTmpCount = 256

maxGfxTmpBytes :: Int
maxGfxTmpBytes = 64 * 1024 * 1024

-- | Allocate a fresh upload batch id so all frames belonging to one
-- placement or animation share a batch and can never evict each other before
-- the builder is emitted.
beginGfxBatch :: Drv -> IO Int
beginGfxBatch drv = atomicModifyIORef' (drvGfxTmp drv) $ \(b, tot, q) ->
  let !b' = b + 1 in ((b', tot, q), b')

-- | Record a local placement object in the bounded teardown ring so clean
-- exit / SIGTERM / SIGHUP never leaves orphaned objects behind. When the ring
-- exceeds 'maxGfxTmpCount' entries or 'maxGfxTmpBytes' total bytes, objects
-- from strictly earlier batches (@eb < batchId@) are evicted and unlinked
-- immediately; objects from the in-flight batch are never evicted before their
-- escape sequence is written to stdout.
recordGfxTmp :: Drv -> Int -> KittyLocalKind -> String -> Int -> IO ()
recordGfxTmp drv batchId kind name sz = do
  evicted <- atomicModifyIORef' (drvGfxTmp drv) $ \(b, tot, q) ->
    let !q1   = q Seq.|> (batchId, kind, name, sz)
        !tot1 = tot + sz
        go !t acc s
          | Seq.length s <= maxGfxTmpCount && t <= maxGfxTmpBytes = (t, acc, s)
          | otherwise = case Seq.viewl s of
              (eb, ek, en, esz) Seq.:< rest
                | eb < batchId -> go (t - esz) ((ek, en) : acc) rest
              _ -> (t, acc, s)
        (tot', evs, q') = go tot1 [] q1
    in ((b, tot', q'), reverse evs)
  forM_ evicted $ \(ek, en) -> unlinkKittyLocal ek en

-- | Best-effort unlink of any remaining probe or placement objects on exit.
cleanupGfxLocal :: Drv -> IO ()
cleanupGfxLocal drv = do
  unlinkPendingProbe drv
  tmps <- atomicModifyIORef' (drvGfxTmp drv) (\(b, _, s) -> ((b, 0, Seq.empty), s))
  forM_ (toList tmps) $ \(_, kind, name, _) -> unlinkKittyLocal kind name

-- | Fast arithmetic wire-byte estimate for an inline kitty frame (avoids
-- materialising the whole base64 stream in heap just to count stats).
kittyInlineWireBytes :: Bool -> Int -> Integer
kittyInlineWireBytes isZ n =
  let !b64    = ((n + 2) `div` 3) * 4
      !chunks = max 1 ((n + 3071) `div` 3072)
      !hdr0   = if isZ then 56 else 52
  in fromIntegral (b64 + hdr0 + (chunks - 1) * 14)

kittyPayloadWireBytes :: KittyPayload -> Integer
kittyPayloadWireBytes = \case
  KpLocal _ name -> fromIntegral (62 + ((length name + 2) `div` 3) * 4)
  KpRaw bs       -> kittyInlineWireBytes False (BS.length bs)
  KpZlib bs      -> kittyInlineWireBytes True  (BS.length bs)

kittyPayloadMode :: KittyPayload -> String
kittyPayloadMode (KpLocal 's' _) = "kitty shm"
kittyPayloadMode (KpLocal 't' _) = "kitty temp"
kittyPayloadMode (KpLocal _   _) = "kitty local"
kittyPayloadMode (KpZlib _)      = "kitty zlib"
kittyPayloadMode (KpRaw _)       = "kitty inline"

recordGfxStat :: Drv -> Integer -> String -> IO ()
recordGfxStat drv nBytes mode = do
  let st = drvStats drv
  modifyIORef' (stGfxPlaces st) (+ 1)
  modifyIORef' (stGfxBytes st) (+ nBytes)
  -- forced whole: the mode is worked out from the payload, and a thunk
  -- left here kept the last picture's pixels until the stats were read
  foldr seq () mode `seq` writeIORef (stGfxMode st) mode

-- | Prepare one RGBA frame for kitty transmission according to negotiated
-- capabilities: local shm/temp (t=s / t=t) first, then RFC 1950 zlib (o=z)
-- when >= 16 KiB and compressible, else raw inline (t=d). Any local write
-- error falls back transparently so a placement never turns blank.
encodeKittyFrame :: Drv -> Int -> TermCaps -> BS.ByteString -> ZlibCache -> IO KittyPayload
encodeKittyFrame drv batchId caps rgba preZlib
  | tcKittyShm caps = do
      mref <- mask_ $ do
        r <- writeKittyLocal rgba
        forM_ r $ \(kind, name) -> recordGfxTmp drv batchId kind name (BS.length rgba)
        pure r
      case mref of
        Just (kind, name) -> pure (KpLocal (localTransChar kind) name)
        Nothing           -> pure (directPayload caps rgba preZlib)
  | otherwise = pure (directPayload caps rgba preZlib)
  where
    directPayload c bs zc
      | not (tcKittyZlib c) = KpRaw bs
      | ZlibReady z <- zc   = KpZlib z
      | ZlibSkip    <- zc   = KpRaw bs
      | BS.length bs >= 16384, Just z <- zlibCompressFast bs = KpZlib z
      | otherwise           = KpRaw bs
